//! A small web server that runs on this computer only.
//!
//! It serves two things:
//! - the web UI (the files of `ui/dist`, packed into the program)
//! - a JSON API under `/api/` that the UI calls
//!
//! The same server is used by `und serve` (opens a browser tab) and by the
//! desktop app (shows the page in its own window).

use std::io::Cursor;
use std::path::{Path, PathBuf};

use anyhow::{anyhow, Context, Result};
use rust_embed::RustEmbed;
use serde::Serialize;
use serde_json::json;
use tiny_http::{Header, Method, Request, Response, StatusCode};
use und_core::impact::{changes_since, Impact};
use und_core::store::Store;
use und_core::view::{GraphIndex, ROOT_VIEW};
use und_core::{scan, ScanOptions};

/// The built web UI. In a release build the files are inside the program.
/// In a debug build they are read from disk, so UI changes show at once.
/// `build.rs` sets `UND_UI_DIST` to the folder.
#[derive(RustEmbed)]
#[folder = "$UND_UI_DIST"]
struct Assets;

/// The port we try first. If it is taken, the system picks a free one.
pub const DEFAULT_PORT: u16 = 4310;

/// The whole web UI and its data as one HTML file that works without the
/// `und` program and without a network. `bundle_json` is the data
/// (`GraphIndex::bundle`, as JSON), `title` the name shown on the tab.
pub fn export_html(bundle_json: &str, title: &str) -> Result<String> {
    let asset = |name: &str| -> Result<String> {
        let file = Assets::get(name)
            .ok_or_else(|| anyhow!("the web page for `und serve` is missing from this build ({name}). Download und again."))?;
        Ok(String::from_utf8_lossy(&file.data).into_owned())
    };
    let mut page = asset("index.html")?;
    ensure_ui_built(&page)?;

    // Put each stylesheet and script into the page itself, in place of
    // the tag that would load it from a server.
    for name in Assets::iter() {
        let (open, close, replacement) = if name.ends_with(".css") {
            ("<link", ">", format!("<style>{}</style>", asset(&name)?))
        } else if name.ends_with(".js") {
            // `</script` inside the code would end the tag early.
            let code = asset(&name)?.replace("</script", "<\\/script");
            (
                "<script",
                "</script>",
                format!("<script type=\"module\">{code}</script>"),
            )
        } else {
            continue;
        };
        let Some(at) = page.find(name.as_ref()) else {
            continue;
        };
        let start = page[..at]
            .rfind(open)
            .ok_or_else(|| anyhow!("unexpected index.html"))?;
        let end = at
            + page[at..]
                .find(close)
                .ok_or_else(|| anyhow!("unexpected index.html"))?
            + close.len();
        page.replace_range(start..end, &replacement);
    }

    // Inside a script, `<` in the data is written as an escape, so no
    // text of the project can end the tag or start a new one.
    let data = bundle_json
        .replace('<', "\\u003c")
        .replace('\u{2028}', "\\u2028")
        .replace('\u{2029}', "\\u2029");
    let title = title.replace('&', "&amp;").replace('<', "&lt;");
    let page = page.replacen(
        "<title>und</title>",
        &format!("<title>{title} | und</title>"),
        1,
    );
    // The data goes in front of the program that reads it.
    let Some(at) = page.find("<script").or_else(|| page.find("</head>")) else {
        return Err(anyhow!("unexpected index.html"));
    };
    let mut page = page;
    page.insert_str(
        at,
        &format!("<script>window.__UND__ = {data};</script>\n    "),
    );
    Ok(page)
}

/// Checks that `index.html` is the built web UI rather than `build.rs`'s
/// placeholder page.
fn ensure_ui_built(page: &str) -> Result<()> {
    if page.contains("has not been built yet") {
        return Err(anyhow!(
            "the web page for `und export --format html` has not been built in this copy of und. run `pnpm install` and `pnpm build` in the `ui` folder, then build und again, or download a release build"
        ));
    }
    Ok(())
}

pub struct ServeOptions {
    /// The scanned project folder (used to read source files for display).
    pub root: PathBuf,
    pub db_path: PathBuf,
    /// `None` means: try `DEFAULT_PORT`, then any free port.
    pub port: Option<u16>,
}

pub struct Server {
    http: tiny_http::Server,
    port: u16,
    root: PathBuf,
    db_path: PathBuf,
    store: Store,
    /// The graph in memory, and the scan it was loaded from.
    loaded: Option<(String, GraphIndex)>,
}

type HttpResponse = Response<Cursor<Vec<u8>>>;

impl Server {
    /// Start listening. Does not handle requests yet; call `run` for that.
    pub fn bind(options: ServeOptions) -> Result<Server> {
        let root = options
            .root
            .canonicalize()
            .with_context(|| format!("the folder {} does not exist", options.root.display()))?;
        if !options.db_path.exists() {
            return Err(anyhow!(
                "no map found at {}. Run `und scan` first.",
                options.db_path.display()
            ));
        }
        let store = Store::open(&options.db_path)?;

        // 127.0.0.1 means "this computer only": other machines on the
        // network cannot reach the server.
        let listen = |port: u16| tiny_http::Server::http(("127.0.0.1", port));
        let http = match options.port {
            Some(port) => listen(port).map_err(|e| {
                anyhow!("could not use port {port}: {e}. Pick another port with --port.")
            })?,
            None => listen(DEFAULT_PORT)
                .or_else(|_| listen(0))
                .map_err(|e| anyhow!("could not open a local port: {e}"))?,
        };
        let port = http
            .server_addr()
            .to_ip()
            .map(|address| address.port())
            .ok_or_else(|| anyhow!("the server has no network address"))?;

        Ok(Server {
            http,
            port,
            root,
            db_path: options.db_path,
            store,
            loaded: None,
        })
    }

    pub fn url(&self) -> String {
        format!("http://127.0.0.1:{}/", self.port)
    }

    /// Handle requests until the program is stopped.
    pub fn run(mut self) -> Result<()> {
        loop {
            let request = self.http.recv()?;
            let response = self.handle(&request);
            // The browser may have gone away; that is not our problem.
            let _ = request.respond(response);
        }
    }

    fn handle(&mut self, request: &Request) -> HttpResponse {
        // A web page on another site could try to call this server through
        // the user's browser. Requests whose Host is not this computer are
        // refused, which blocks that trick ("DNS rebinding").
        if !self.host_is_local(request) {
            return text_response(403, "This server only answers requests made to 127.0.0.1.");
        }
        if *request.method() != Method::Get {
            return text_response(405, "Only GET is supported.");
        }

        let (path, query) = split_url(request.url());
        if let Some(endpoint) = path.strip_prefix("/api/") {
            return match self.api(endpoint, &query) {
                Ok(Some(body)) => json_response(200, body),
                Ok(None) => json_response(404, json!({ "error": "not found" }).to_string()),
                Err(error) => {
                    json_response(500, json!({ "error": format!("{error:#}") }).to_string())
                }
            };
        }
        static_response(&path)
    }

    fn host_is_local(&self, request: &Request) -> bool {
        let host = request
            .headers()
            .iter()
            .find(|header| header.field.equiv("Host"))
            .map(|header| header.value.as_str());
        host.is_some_and(is_local_host)
    }

    /// The graph, reloaded from the database if a new scan has happened.
    fn index(&mut self) -> Result<&GraphIndex> {
        let scan_id = self.store.meta("scanned_at")?.unwrap_or_default();
        let is_current = self
            .loaded
            .as_ref()
            .is_some_and(|(loaded_id, _)| *loaded_id == scan_id);
        if !is_current {
            let index = GraphIndex::new(self.store.load_graph()?);
            self.loaded = Some((scan_id, index));
        }
        Ok(&self.loaded.as_ref().expect("the graph was just loaded").1)
    }

    /// What changed since a commit and what uses it. The project is
    /// scanned again first, so the answer fits the files as they are now.
    fn impact(&mut self, since: &str) -> Result<Impact> {
        let changes = changes_since(&self.root, since)?;
        scan(&ScanOptions {
            root: self.root.clone(),
            db_path: Some(self.db_path.clone()),
            force: false,
        })?;
        Ok(self.index()?.impact(since, &changes))
    }

    /// Answer one API call. `Ok(None)` means "no such thing" (HTTP 404).
    fn api(&mut self, endpoint: &str, query: &[(String, String)]) -> Result<Option<String>> {
        let param = |name: &str| {
            query
                .iter()
                .find(|(key, _)| key == name)
                .map(|(_, value)| value.as_str())
        };
        if endpoint == "impact" {
            // A project without git, or a commit that does not exist, is
            // something to tell the user, not a failure of the server.
            return match self.impact(param("since").unwrap_or("HEAD")) {
                Ok(impact) => to_json(&impact),
                Err(error) => to_json(&json!({ "error": format!("{error:#}") })),
            };
        }
        let root = self.root.clone();
        let scanned_at = self.store.meta("scanned_at")?;
        let tour = self.store.meta("tour")?;
        let lesson = match (endpoint, param("path")) {
            ("lesson", Some(path)) => self.store.lesson(path)?,
            _ => None,
        };
        let index = self.index()?;

        match endpoint {
            "project" => to_json(&json!({
                "name": root.file_name().map(|n| n.to_string_lossy().to_string()),
                "root": root.display().to_string(),
                "scanned_at": scanned_at,
                "nodes": index.node_count(),
                "edges": index.edge_count(),
                "languages": index.languages(),
            })),
            // The first page: what the project is, its parts, its starts.
            "overview" => to_json(&index.overview()),
            "view" => match index.view(param("id").unwrap_or(ROOT_VIEW)) {
                Some(view) => to_json(&view),
                None => Ok(None),
            },
            "node" => match param("id").and_then(|id| index.node_detail(id)) {
                Some(detail) => to_json(&detail),
                None => Ok(None),
            },
            "search" => to_json(&index.search(param("q").unwrap_or(""), 30)),
            // The way from the start of the program to a node, with the
            // boxes of one view it passes.
            "route" => match param("to")
                .and_then(|to| index.route(to, param("view").unwrap_or(ROOT_VIEW)))
            {
                Some(route) => to_json(&route),
                None => Ok(None),
            },
            "tour" => to_json(&index.tour(tour.as_deref())),
            "rehearse" => {
                // Without a seed, every round asks different questions.
                let seed = param("seed")
                    .and_then(|seed| seed.parse().ok())
                    .unwrap_or_else(|| {
                        std::time::SystemTime::now()
                            .duration_since(std::time::UNIX_EPOCH)
                            .map(|d| d.as_nanos() as u64)
                            .unwrap_or(1)
                    });
                // Only files of the graph are read: see "source" below.
                let read = |path: &str| {
                    if index.has_file(path) {
                        read_source(&root, path)
                    } else {
                        None
                    }
                };
                to_json(&index.rehearse(5, seed, &read))
            }
            "lesson" => match lesson {
                // The lesson is stored as JSON already.
                Some(segments) => Ok(Some(segments)),
                // Most files have no lesson. That is an answer, not an error.
                None => Ok(Some("null".to_string())),
            },
            "source" => {
                let Some(path) = param("path") else {
                    return Ok(None);
                };
                // Only files that are in the graph can be read. This stops
                // requests for anything else on the disk.
                if !index.has_file(path) {
                    return Ok(None);
                }
                match read_source(&root, path) {
                    Some(text) => to_json(&json!({ "path": path, "text": text })),
                    None => Ok(None),
                }
            }
            _ => Ok(None),
        }
    }
}

/// True when a `Host` header names this computer only (`127.0.0.1`,
/// `localhost`, or `[::1]`), optionally followed by a numeric port.
fn is_local_host(host: &str) -> bool {
    let host = host.trim().to_ascii_lowercase();
    if let Some(rest) = host.strip_prefix('[') {
        let Some((bracketed, after)) = rest.split_once(']') else {
            return false;
        };
        let port_ok = after.is_empty()
            || after
                .strip_prefix(':')
                .is_some_and(|port| !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit()));
        return port_ok && bracketed == "::1";
    }
    let name = match host.rsplit_once(':') {
        Some((name, port)) if !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit()) => name,
        Some(_) => return false,
        None => host.as_str(),
    };
    matches!(name, "127.0.0.1" | "localhost")
}

fn read_source(root: &Path, path: &str) -> Option<String> {
    let bytes = std::fs::read(root.join(path)).ok()?;
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

fn to_json<T: Serialize>(value: &T) -> Result<Option<String>> {
    Ok(Some(serde_json::to_string(value)?))
}

// ---------------------------------------------------------------------------
// Responses
// ---------------------------------------------------------------------------

fn header(name: &str, value: &str) -> Header {
    Header::from_bytes(name.as_bytes(), value.as_bytes()).expect("header text is plain ASCII")
}

fn response(status: u16, content_type: &str, body: Vec<u8>) -> HttpResponse {
    Response::from_data(body)
        .with_status_code(StatusCode(status))
        .with_header(header("Content-Type", content_type))
        // Tell the browser not to guess a different file type.
        .with_header(header("X-Content-Type-Options", "nosniff"))
}

fn text_response(status: u16, message: &str) -> HttpResponse {
    response(
        status,
        "text/plain; charset=utf-8",
        message.as_bytes().to_vec(),
    )
}

fn json_response(status: u16, body: String) -> HttpResponse {
    response(status, "application/json; charset=utf-8", body.into_bytes())
        .with_header(header("Cache-Control", "no-store"))
}

/// Serve a file of the web UI. Unknown paths get the main page, because the
/// UI decides what to show from the address itself.
fn static_response(path: &str) -> HttpResponse {
    let name = path.trim_start_matches('/');
    let name = if name.is_empty() { "index.html" } else { name };
    let (name, file) = match Assets::get(name) {
        Some(file) => (name, file),
        None => match Assets::get("index.html") {
            Some(file) => ("index.html", file),
            None => return text_response(404, "The web UI is missing from this build."),
        },
    };
    let cache = if name.starts_with("assets/") {
        // Built files have a hash in their name, so they never change.
        "public, max-age=31536000, immutable"
    } else {
        "no-cache"
    };
    response(200, content_type_of(name), file.data.into_owned())
        .with_header(header("Cache-Control", cache))
}

fn content_type_of(name: &str) -> &'static str {
    match name.rsplit('.').next().unwrap_or("") {
        "html" => "text/html; charset=utf-8",
        "js" | "mjs" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "json" | "map" => "application/json; charset=utf-8",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "ico" => "image/x-icon",
        "woff2" => "font/woff2",
        "wasm" => "application/wasm",
        _ => "application/octet-stream",
    }
}

// ---------------------------------------------------------------------------
// URL parsing
// ---------------------------------------------------------------------------

/// Split `/api/view?id=a%2Fb` into the path and its decoded parameters.
fn split_url(url: &str) -> (String, Vec<(String, String)>) {
    let (path, query) = url.split_once('?').unwrap_or((url, ""));
    let query = query
        .split('&')
        .filter(|pair| !pair.is_empty())
        .map(|pair| {
            let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
            (percent_decode(key), percent_decode(value))
        })
        .collect();
    (percent_decode(path), query)
}

/// Undo URL encoding: `%2F` becomes `/`, `+` becomes a space.
fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'%' if i + 2 < bytes.len() => {
                let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).ok();
                match hex.and_then(|hex| u8::from_str_radix(hex, 16).ok()) {
                    Some(byte) => {
                        out.push(byte);
                        i += 3;
                        continue;
                    }
                    None => out.push(b'%'),
                }
            }
            b'+' => out.push(b' '),
            byte => out.push(byte),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn urls_are_split_and_decoded() {
        let (path, query) = split_url("/api/view?id=layer%3Aui%7Csrc%2Fa%2F&q=a+b");
        assert_eq!(path, "/api/view");
        assert_eq!(query[0], ("id".to_string(), "layer:ui|src/a/".to_string()));
        assert_eq!(query[1], ("q".to_string(), "a b".to_string()));
        assert_eq!(percent_decode("100%"), "100%");
        assert_eq!(percent_decode("%zz"), "%zz");
        assert_eq!(percent_decode("src%2Fa.ts%23f"), "src/a.ts#f");
    }

    #[test]
    fn the_offline_page_loads_nothing_and_keeps_project_text_inside_its_data() {
        // The web UI is built by a separate step. Without it, build.rs packs a
        // placeholder page instead, and there is no real page to check.
        let built = Assets::get("index.html").is_some_and(|page| {
            !String::from_utf8_lossy(&page.data).contains("has not been built yet")
        });
        if !built {
            return;
        }
        let page = export_html(r#"{"name":"</script><script>alert(1)</script>"}"#, "a<b>").unwrap();
        assert!(page.contains(
            r#"window.__UND__ = {"name":"\u003c/script>\u003cscript>alert(1)\u003c/script>"};"#
        ));
        assert!(page.contains("<title>a&lt;b> | und</title>"));
        for loads in ["src=\"", "href=\"./", "rel=\"stylesheet\""] {
            assert!(
                !page.contains(loads),
                "the page asks for another file: {loads}"
            );
        }
        assert!(page.contains("<style>"));
        // The data comes before the program that reads it.
        assert!(
            page.find("window.__UND__").unwrap() < page.find("<script type=\"module\">").unwrap()
        );
    }

    #[test]
    fn file_types_are_recognized() {
        assert_eq!(
            content_type_of("assets/app.js"),
            "text/javascript; charset=utf-8"
        );
        assert_eq!(content_type_of("index.html"), "text/html; charset=utf-8");
    }

    #[test]
    fn export_html_explains_when_web_ui_is_not_built() {
        let err = ensure_ui_built("<h1>The web UI has not been built yet</h1>")
            .unwrap_err()
            .to_string();
        assert!(
            err.contains("pnpm build") && err.contains("has not been built"),
            "got: {err}"
        );
        assert!(ensure_ui_built("<!doctype html><head></head>").is_ok());

        let built = Assets::get("index.html").is_some_and(|page| {
            !String::from_utf8_lossy(&page.data).contains("has not been built yet")
        });
        if !built {
            let err = export_html("{}", "demo").unwrap_err().to_string();
            assert!(
                err.contains("pnpm build") && err.contains("has not been built"),
                "got: {err}"
            );
        }
    }

    #[test]
    fn local_hosts_include_ipv6_loopback_with_and_without_a_port() {
        for allowed in [
            "127.0.0.1",
            "127.0.0.1:4310",
            "localhost",
            "LOCALHOST:4310",
            "[::1]",
            "[::1]:4310",
        ] {
            assert!(is_local_host(allowed), "expected local: {allowed}");
        }
        for refused in [
            "",
            "example.com",
            "example.com:4310",
            "127.0.0.1.evil.com",
            "127.0.0.1:abc",
            "127.0.0.1:",
            "[::1]:abc",
            "[::1]:",
            "[::1]extra",
            "[::2]",
            "::1",
        ] {
            assert!(!is_local_host(refused), "expected refused: {refused}");
        }
    }
}
