//! Getting things from GitHub: which addresses und may ask, one request
//! at a time with no redirect followed by the transport, and the redirects
//! followed here, only to the hosts a release file really comes from.
//!
//! Only HTTPS is used. The list of releases comes from `api.github.com`
//! (`/repos/bayshores/und/releases`), a release file from `github.com`
//! (`/bayshores/und/releases/download/...`), and GitHub sends the file
//! itself from one of its two asset hosts. Every other address, at the
//! start or in a redirect, is refused before any request is made.

use std::io::Write;
use std::sync::Arc;

use ureq::http::Uri;

use super::UpdateError;

/// The list of releases.
pub const RELEASES_URL: &str = "https://api.github.com/repos/bayshores/und/releases?per_page=20";
/// The hosts a release file is sent from after `github.com` redirects.
const ASSET_HOSTS: [&str; 2] = [
    "release-assets.githubusercontent.com",
    "objects.githubusercontent.com",
];
const MAX_HOPS: usize = 5;
const MAX_URL: usize = 4096;
/// The sizes no answer may pass: the list of releases, the checksums.
pub const MAX_LIST: u64 = 2 * 1024 * 1024;
pub const MAX_SUMS: u64 = 64 * 1024;
/// The largest file und will download as an update.
pub const MAX_FILE: u64 = 600 * 1024 * 1024;

/// What a transport says about one request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Answer {
    pub status: u16,
    /// Where a redirect (3xx) points.
    pub location: Option<String>,
}

/// Why one request failed.
#[derive(Debug)]
pub enum FetchError {
    /// The body was longer than the limit.
    TooBig,
    /// No answer: no network, a timeout, a bad certificate.
    Network,
    /// The place the body goes to could not be written.
    Write(std::io::Error),
}

/// One request, made as it is asked and nothing more. A transport never
/// follows a redirect (`Downloader` does, with its checks), and writes the
/// body to `out` only for a 2xx answer, and only up to `limit` bytes.
pub trait Transport: Send + Sync {
    fn get(&self, url: &str, limit: u64, out: &mut dyn Write) -> Result<Answer, FetchError>;
}

/// Whether und may ask for `url`: as the first request (`hop` 0) or as a
/// redirect from another request (`hop` 1 and on).
pub fn check_url(url: &str, hop: usize) -> Result<(), UpdateError> {
    let refused = || UpdateError::Refused(url.chars().take(80).collect());
    if url.len() > MAX_URL || url.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Err(refused());
    }
    let uri: Uri = url.parse().map_err(|_| refused())?;
    if uri.scheme_str() != Some("https") {
        return Err(refused());
    }
    // No user name or password, and no port other than the HTTPS one.
    let authority = uri.authority().ok_or_else(refused)?;
    if authority.as_str().contains('@') || uri.port_u16().is_some_and(|port| port != 443) {
        return Err(refused());
    }
    let host = uri.host().ok_or_else(refused)?.to_ascii_lowercase();
    let path = uri.path();
    let release_file =
        host == "github.com" && path.starts_with("/bayshores/und/releases/download/");
    let list = host == "api.github.com" && path.starts_with("/repos/bayshores/und/releases");
    let asset_host = ASSET_HOSTS.contains(&host.as_str());
    let allowed = if hop == 0 {
        release_file || list
    } else {
        release_file || asset_host
    };
    // A path with `..` is never one of the above in spirit.
    if allowed && !path.split('/').any(|part| part == "..") {
        Ok(())
    } else {
        Err(refused())
    }
}

/// Fetches an address and follows its redirects, each one checked.
#[derive(Clone)]
pub struct Downloader {
    transport: Arc<dyn Transport>,
}

impl Downloader {
    pub fn new(transport: Arc<dyn Transport>) -> Self {
        Self { transport }
    }

    /// The body of `url` into `out`, at most `limit` bytes. When this
    /// fails, `out` holds no more than what was written before the limit
    /// was found, so a caller that writes to a file deletes it.
    pub fn fetch(&self, url: &str, limit: u64, out: &mut dyn Write) -> Result<(), UpdateError> {
        let mut at = url.to_string();
        for hop in 0..=MAX_HOPS {
            check_url(&at, hop)?;
            let answer = match self.transport.get(&at, limit, out) {
                Ok(answer) => answer,
                Err(FetchError::TooBig) => return Err(UpdateError::TooBig),
                Err(FetchError::Network) => return Err(UpdateError::NoNetwork),
                Err(FetchError::Write(error)) => return Err(UpdateError::Io(error.to_string())),
            };
            match answer.status {
                200..=299 => return Ok(()),
                301 | 302 | 303 | 307 | 308 => {
                    let Some(next) = answer.location else {
                        return Err(UpdateError::BadAnswer);
                    };
                    at = next;
                }
                _ => return Err(UpdateError::BadAnswer),
            }
        }
        Err(UpdateError::BadAnswer)
    }

    /// A small answer as bytes.
    pub fn fetch_bytes(&self, url: &str, limit: u64) -> Result<Vec<u8>, UpdateError> {
        let mut body = Vec::new();
        self.fetch(url, limit, &mut body)?;
        Ok(body)
    }
}

/// The transport that talks to GitHub: HTTPS only, no redirect followed,
/// the answers' sizes limited. It sends no cookies and a plain
/// `User-Agent` with no version or system in it.
pub struct UreqTransport {
    agent: ureq::Agent,
}

impl UreqTransport {
    pub fn new() -> Self {
        Self::with(true)
    }

    fn with(https_only: bool) -> Self {
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .max_redirects(0)
            .https_only(https_only)
            .http_status_as_error(false)
            .timeout_global(Some(std::time::Duration::from_secs(900)))
            .timeout_connect(Some(std::time::Duration::from_secs(20)))
            .user_agent("und-updater")
            .build()
            .into();
        Self { agent }
    }

    /// For the tests, which ask a server on this computer, without TLS.
    #[cfg(test)]
    pub(crate) fn plain_for_tests() -> Self {
        Self::with(false)
    }
}

impl Default for UreqTransport {
    fn default() -> Self {
        Self::new()
    }
}

impl Transport for UreqTransport {
    fn get(&self, url: &str, limit: u64, out: &mut dyn Write) -> Result<Answer, FetchError> {
        let mut response = self
            .agent
            .get(url)
            .header(
                "Accept",
                "application/vnd.github+json, application/octet-stream",
            )
            .call()
            .map_err(|_| FetchError::Network)?;
        let status = response.status().as_u16();
        let location = response
            .headers()
            .get("location")
            .and_then(|value| value.to_str().ok())
            .map(str::to_string);
        if !(200..=299).contains(&status) {
            return Ok(Answer { status, location });
        }
        // One byte more than the limit tells that the body is too long.
        let mut reader = response
            .body_mut()
            .with_config()
            .limit(limit.saturating_add(1))
            .reader();
        let mut written: u64 = 0;
        let mut buffer = vec![0u8; 64 * 1024];
        loop {
            let count =
                std::io::Read::read(&mut reader, &mut buffer).map_err(|_| FetchError::Network)?;
            if count == 0 {
                break;
            }
            written += count as u64;
            if written > limit {
                return Err(FetchError::TooBig);
            }
            out.write_all(&buffer[..count]).map_err(FetchError::Write)?;
        }
        Ok(Answer { status, location })
    }
}

#[cfg(test)]
pub(crate) mod fake {
    //! A transport with no network: addresses and what they answer.

    use std::collections::HashMap;
    use std::sync::Mutex;

    use super::*;

    #[derive(Clone)]
    pub enum Reply {
        Body(Vec<u8>),
        Redirect(String),
        Status(u16),
        NoNetwork,
    }

    #[derive(Default)]
    pub struct Fake {
        pub replies: Mutex<HashMap<String, Reply>>,
        /// Every address asked, in order.
        pub asked: Mutex<Vec<String>>,
    }

    impl Fake {
        pub fn with(replies: &[(&str, Reply)]) -> Arc<Fake> {
            let fake = Fake::default();
            for (url, reply) in replies {
                fake.replies
                    .lock()
                    .unwrap()
                    .insert(url.to_string(), reply.clone());
            }
            Arc::new(fake)
        }

        pub fn asked(&self) -> Vec<String> {
            self.asked.lock().unwrap().clone()
        }
    }

    impl Transport for Fake {
        fn get(&self, url: &str, limit: u64, out: &mut dyn Write) -> Result<Answer, FetchError> {
            self.asked.lock().unwrap().push(url.to_string());
            let reply = self.replies.lock().unwrap().get(url).cloned();
            match reply {
                Some(Reply::Body(body)) => {
                    if body.len() as u64 > limit {
                        return Err(FetchError::TooBig);
                    }
                    out.write_all(&body).map_err(FetchError::Write)?;
                    Ok(Answer {
                        status: 200,
                        location: None,
                    })
                }
                Some(Reply::Redirect(to)) => Ok(Answer {
                    status: 302,
                    location: Some(to),
                }),
                Some(Reply::Status(status)) => Ok(Answer {
                    status,
                    location: None,
                }),
                Some(Reply::NoNetwork) => Err(FetchError::Network),
                None => Ok(Answer {
                    status: 404,
                    location: None,
                }),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::fake::{Fake, Reply};
    use super::*;

    const FILE: &str =
        "https://github.com/bayshores/und/releases/download/v0.3.0/und_0.3.0_universal.dmg";
    const SENT: &str =
        "https://release-assets.githubusercontent.com/github-production-release-asset/1/abc?sp=r";

    #[test]
    fn only_the_list_and_the_release_files_may_be_asked_first() {
        assert!(check_url(RELEASES_URL, 0).is_ok());
        assert!(check_url(FILE, 0).is_ok());
        for bad in [
            "http://api.github.com/repos/bayshores/und/releases",
            "https://api.github.com/repos/someone/else/releases",
            "https://api.github.com/user",
            "https://github.com/someone/else/releases/download/v1/x",
            "https://github.com/bayshores/und/archive/main.zip",
            "https://evil.example/bayshores/und/releases/download/v1/x",
            "https://github.com.evil.example/bayshores/und/releases/download/v1/x",
            "https://user:pw@github.com/bayshores/und/releases/download/v1/x",
            "https://github.com:8443/bayshores/und/releases/download/v1/x",
            "https://github.com/bayshores/und/releases/download/../../../x",
            "ftp://github.com/bayshores/und/releases/download/v1/x",
            "https://github.com/bayshores/und/releases/download/v1/x y",
            "",
        ] {
            assert!(check_url(bad, 0).is_err(), "{bad}");
        }
        // An asset host is no place to start from.
        assert!(check_url(SENT, 0).is_err());
    }

    #[test]
    fn a_redirect_may_go_to_the_asset_hosts_and_nowhere_else() {
        assert!(check_url(SENT, 1).is_ok());
        assert!(check_url("https://objects.githubusercontent.com/x/y", 1).is_ok());
        assert!(check_url("https://evil.example/x", 1).is_err());
        assert!(check_url("https://githubusercontent.com/x", 1).is_err());
        assert!(check_url("https://api.github.com/user", 1).is_err());
        assert!(check_url("http://release-assets.githubusercontent.com/x", 1).is_err());
    }

    #[test]
    fn a_file_is_fetched_through_github_s_redirect() {
        let fake = Fake::with(&[
            (FILE, Reply::Redirect(SENT.to_string())),
            (SENT, Reply::Body(b"file".to_vec())),
        ]);
        let body = Downloader::new(fake.clone())
            .fetch_bytes(FILE, 100)
            .unwrap();
        assert_eq!(body, b"file");
        assert_eq!(fake.asked(), [FILE, SENT]);
    }

    #[test]
    fn a_redirect_to_another_host_is_refused_before_it_is_asked() {
        let fake = Fake::with(&[
            (
                FILE,
                Reply::Redirect("https://evil.example/file".to_string()),
            ),
            ("https://evil.example/file", Reply::Body(b"evil".to_vec())),
        ]);
        let error = Downloader::new(fake.clone())
            .fetch_bytes(FILE, 100)
            .unwrap_err();
        assert!(matches!(error, UpdateError::Refused(_)), "{error:?}");
        assert_eq!(fake.asked(), [FILE], "the other host was never asked");
        // Nor a redirect to plain http or one without a place.
        let fake = Fake::with(&[(FILE, Reply::Redirect("http://github.com/x".to_string()))]);
        assert!(Downloader::new(fake).fetch_bytes(FILE, 100).is_err());
    }

    #[test]
    fn redirects_that_go_round_end() {
        let fake = Fake::with(&[
            (FILE, Reply::Redirect(SENT.to_string())),
            (SENT, Reply::Redirect(SENT.to_string())),
        ]);
        let error = Downloader::new(fake.clone())
            .fetch_bytes(FILE, 100)
            .unwrap_err();
        assert_eq!(error, UpdateError::BadAnswer);
        assert!(fake.asked().len() <= MAX_HOPS + 1);
    }

    #[test]
    fn a_body_over_the_limit_is_refused() {
        let fake = Fake::with(&[(FILE, Reply::Body(vec![0u8; 101]))]);
        let error = Downloader::new(fake).fetch_bytes(FILE, 100).unwrap_err();
        assert_eq!(error, UpdateError::TooBig);
    }

    #[test]
    fn no_network_and_bad_answers_are_told_apart() {
        let fake = Fake::with(&[(FILE, Reply::NoNetwork)]);
        assert_eq!(
            Downloader::new(fake).fetch_bytes(FILE, 100).unwrap_err(),
            UpdateError::NoNetwork
        );
        let fake = Fake::with(&[(FILE, Reply::Status(500))]);
        assert_eq!(
            Downloader::new(fake).fetch_bytes(FILE, 100).unwrap_err(),
            UpdateError::BadAnswer
        );
        let fake = Fake::default();
        assert_eq!(
            Downloader::new(Arc::new(fake))
                .fetch_bytes(FILE, 100)
                .unwrap_err(),
            UpdateError::BadAnswer,
            "404"
        );
    }

    /// The real transport, asked of a server on this computer (no TLS, so
    /// only here): it follows no redirect and never passes the limit.
    #[test]
    fn the_real_transport_follows_no_redirect_and_keeps_to_the_limit() {
        let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
        let port = server.server_addr().to_ip().unwrap().port();
        let handle = std::thread::spawn(move || {
            for request in server.incoming_requests().take(3) {
                let response = match request.url() {
                    "/redirect" => tiny_http::Response::empty(302).with_header(
                        tiny_http::Header::from_bytes(
                            &b"Location"[..],
                            &b"http://127.0.0.1:1/x"[..],
                        )
                        .unwrap(),
                    ),
                    "/big" => {
                        let _ = request.respond(tiny_http::Response::from_data(vec![7u8; 5000]));
                        continue;
                    }
                    _ => tiny_http::Response::empty(404),
                };
                let _ = request.respond(response);
            }
        });
        let transport = UreqTransport::plain_for_tests();
        let base = format!("http://127.0.0.1:{port}");
        let mut sink = Vec::new();
        let answer = transport
            .get(&format!("{base}/redirect"), 100, &mut sink)
            .unwrap();
        assert_eq!(answer.status, 302);
        assert_eq!(answer.location.as_deref(), Some("http://127.0.0.1:1/x"));
        assert!(sink.is_empty());
        let mut sink = Vec::new();
        let error = transport
            .get(&format!("{base}/big"), 1000, &mut sink)
            .unwrap_err();
        assert!(matches!(error, FetchError::TooBig));
        assert!(sink.len() <= 1000);
        let mut sink = Vec::new();
        let answer = transport
            .get(&format!("{base}/missing"), 100, &mut sink)
            .unwrap();
        assert_eq!(answer.status, 404);
        handle.join().unwrap();
    }

    /// Asks GitHub for the real list of releases and the real checksums of
    /// the latest one, through the real transport and the real redirect.
    /// Not run with the others (it needs the internet): `cargo test -p
    /// und-app-gpui live_ -- --ignored`.
    #[test]
    #[ignore = "needs the internet"]
    fn live_github_answers_the_real_transport() {
        let downloader = Downloader::new(Arc::new(UreqTransport::new()));
        let list = downloader.fetch_bytes(RELEASES_URL, MAX_LIST).unwrap();
        let releases = crate::updates::release::parse_releases(&list).unwrap();
        assert!(!releases.is_empty());
        let latest = &releases[0];
        let sums = latest
            .asset("SHA256SUMS")
            .expect("a release has its checksums");
        let text = downloader.fetch_bytes(&sums.url, MAX_SUMS).unwrap();
        let parsed = crate::updates::verify::parse_sums(&String::from_utf8_lossy(&text));
        assert!(parsed.len() >= 5, "{parsed:?}");
    }

    /// The transport made for GitHub refuses plain http by itself.
    #[test]
    fn the_transport_for_github_refuses_plain_http() {
        let transport = UreqTransport::new();
        let mut sink = Vec::new();
        let error = transport
            .get("http://127.0.0.1:1/x", 100, &mut sink)
            .unwrap_err();
        assert!(matches!(error, FetchError::Network));
    }
}
