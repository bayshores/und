//! The cases of the update manager, with no network and no window: a
//! release list and its files kept in memory (`fetch::fake`), a Mac with no
//! Mac (`verify::fake`), and apps made in a temporary folder.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};

use serde_json::json;
use sha2::{Digest, Sha256};

use super::fetch::fake::{Fake, Reply};
use super::fetch::{Downloader, RELEASES_URL};
use super::install::{Launch, Platform};
use super::verify::fake::FakeMac;
use super::*;

/// The "busy" count is one for the whole program, so the tests that
/// install, and the one that sets it, take turns.
static TURNS: Mutex<()> = Mutex::new(());

fn turn() -> MutexGuard<'static, ()> {
    TURNS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

const BASE: &str = "https://github.com/bayshores/und/releases/download";
const SENT: &str =
    "https://release-assets.githubusercontent.com/github-production-release-asset/9/file";

fn sha(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn temp(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("und-updates-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// A release 0.3.0 as GitHub lists it, with `files` (name and bytes), the
/// checksums of those, and a fake internet that has all of it.
struct Shop {
    transport: Arc<Fake>,
    release: Release,
}

fn shop_with(files: &[(&str, &[u8])], sums_for: &[(&str, &[u8])], tag: &str) -> Shop {
    let mut assets = Vec::new();
    let mut replies: Vec<(String, Reply)> = Vec::new();
    for (name, bytes) in files {
        let url = format!("{BASE}/{tag}/{name}");
        assets.push(json!({"name": name, "browser_download_url": url, "size": bytes.len()}));
        replies.push((url, Reply::Body(bytes.to_vec())));
    }
    let sums: String = sums_for
        .iter()
        .map(|(name, bytes)| format!("{}  {name}\n", sha(bytes)))
        .collect();
    let sums_url = format!("{BASE}/{tag}/SHA256SUMS");
    assets
        .push(json!({"name": "SHA256SUMS", "browser_download_url": sums_url, "size": sums.len()}));
    replies.push((sums_url, Reply::Body(sums.into_bytes())));
    let list = json!([
        {"tag_name": tag, "draft": false, "prerelease": tag.contains('-'), "body": "## What is new\n- Updates from settings",
         "html_url": format!("https://github.com/bayshores/und/releases/tag/{tag}"), "assets": assets},
        {"tag_name": "v0.2.0", "draft": false, "prerelease": false, "body": "", "assets": []},
    ]);
    replies.push((
        RELEASES_URL.to_string(),
        Reply::Body(serde_json::to_vec(&list).unwrap()),
    ));
    let transport = Fake::with(
        &replies
            .iter()
            .map(|(url, reply)| (url.as_str(), reply.clone()))
            .collect::<Vec<_>>(),
    );
    let release = release::parse_releases(&serde_json::to_vec(&list).unwrap())
        .unwrap()
        .remove(0);
    Shop { transport, release }
}

fn shop(files: &[(&str, &[u8])]) -> Shop {
    shop_with(files, files, "v0.3.0")
}

fn settings() -> AppSettings {
    AppSettings::default()
}

fn current(text: &str) -> Version {
    Version::parse(text).unwrap()
}

// A newer version, the same version, a pre-release, "Not now", no network.

#[test]
fn a_newer_version_is_found_with_what_is_new() {
    let shop = shop(&[]);
    let downloader = Downloader::new(shop.transport.clone());
    let found = check(&downloader, &current("0.2.0"), &settings(), true)
        .unwrap()
        .unwrap();
    assert_eq!(found.version, Version::new(0, 3, 0));
    assert_eq!(
        release::whats_new(&found.notes, 5),
        ["Updates from settings"]
    );
    // The only address asked is the list of releases.
    assert_eq!(shop.transport.asked(), [RELEASES_URL]);
}

#[test]
fn check_all_returns_sorted_releases_alongside_availability() {
    let list = json!([
        {"tag_name": "v0.2.0", "draft": false, "prerelease": false, "body": "old", "assets": []},
        {"tag_name": "v0.3.0", "draft": false, "prerelease": false, "body": "## What's new\n- Newer", "assets": []},
        {"tag_name": "v0.2.4", "draft": false, "prerelease": false, "body": "mid", "assets": []},
    ]);
    let fake = Fake::with(&[(
        RELEASES_URL,
        Reply::Body(serde_json::to_vec(&list).unwrap()),
    )]);
    let downloader = Downloader::new(fake);

    let outcome = check_all(&downloader, &current("0.2.4"), &settings(), true).unwrap();
    let tags: Vec<&str> = outcome.releases.iter().map(|r| r.tag.as_str()).collect();
    assert_eq!(tags, ["v0.3.0", "v0.2.4", "v0.2.0"]);
    assert_eq!(
        outcome.available.as_ref().map(|r| r.tag.as_str()),
        Some("v0.3.0")
    );

    // Even when skipped or already up to date, check_all still returns the full sorted list.
    let skipped = AppSettings {
        skipped_update: Some("0.3.0".to_string()),
        ..settings()
    };
    let skipped_outcome = check_all(&downloader, &current("0.2.4"), &skipped, true).unwrap();
    assert_eq!(skipped_outcome.releases.len(), 3);
    assert_eq!(skipped_outcome.available, None);

    let up_to_date = check_all(&downloader, &current("0.3.0"), &settings(), true).unwrap();
    assert_eq!(up_to_date.releases.len(), 3);
    assert_eq!(up_to_date.available, None);
}

#[test]
fn the_same_version_is_not_offered() {
    let shop = shop(&[]);
    let downloader = Downloader::new(shop.transport.clone());
    assert_eq!(
        check(&downloader, &current("0.3.0"), &settings(), true),
        Ok(None)
    );
    assert_eq!(
        check(&downloader, &current("0.4.0"), &settings(), true),
        Ok(None)
    );
}

#[test]
fn a_pre_release_is_offered_only_when_the_setting_says_so() {
    let shop = shop_with(&[], &[], "v0.3.0-rc.1");
    let downloader = Downloader::new(shop.transport.clone());
    assert_eq!(
        check(&downloader, &current("0.2.0"), &settings(), true),
        Ok(None)
    );
    let with = AppSettings {
        include_prereleases: true,
        ..settings()
    };
    let found = check(&downloader, &current("0.2.0"), &with, true)
        .unwrap()
        .unwrap();
    assert_eq!(found.tag, "v0.3.0-rc.1");
}

#[test]
fn not_now_is_not_asked_again_for_that_version_but_a_manual_check_shows_it() {
    let shop = shop(&[]);
    let downloader = Downloader::new(shop.transport.clone());
    let said_not_now = AppSettings {
        skipped_update: Some("0.3.0".to_string()),
        ..settings()
    };
    assert_eq!(
        check(&downloader, &current("0.2.0"), &said_not_now, true),
        Ok(None)
    );
    assert!(check(&downloader, &current("0.2.0"), &said_not_now, false)
        .unwrap()
        .is_some());
    // A newer version than the one skipped is offered again.
    let older = AppSettings {
        skipped_update: Some("0.2.5".to_string()),
        ..settings()
    };
    assert!(check(&downloader, &current("0.2.0"), &older, true)
        .unwrap()
        .is_some());
}

#[test]
fn no_network_is_told_and_nothing_else_happens() {
    let fake = Fake::with(&[(RELEASES_URL, Reply::NoNetwork)]);
    let downloader = Downloader::new(fake);
    let error = check(&downloader, &current("0.2.0"), &settings(), true).unwrap_err();
    assert_eq!(error, UpdateError::NoNetwork);
    assert!(error.sentence().contains("check your internet"));
    // A rate limit or an answer that is no list is told too.
    let fake = Fake::with(&[(
        RELEASES_URL,
        Reply::Body(b"{\"message\":\"rate limit\"}".to_vec()),
    )]);
    assert_eq!(
        check(&Downloader::new(fake), &current("0.2.0"), &settings(), true),
        Err(UpdateError::BadAnswer)
    );
}

#[test]
fn und_looks_by_itself_once_a_day_and_only_when_it_may() {
    let now = 1_800_000_000;
    let mut s = settings();
    assert!(s.auto_check_updates, "on by default");
    assert!(!s.auto_install_updates, "asks first by default");
    assert!(due(&s, now), "never looked");
    s.last_update_check = Some(now - 60);
    assert!(!due(&s, now));
    s.last_update_check = Some(now - 24 * 3600);
    assert!(due(&s, now));
    s.auto_check_updates = false;
    assert!(!due(&s, now));
}

#[test]
fn the_choices_change_their_own_setting() {
    let mut s = settings();
    Choice::AutoCheck(false).apply(&mut s);
    Choice::AutoInstall(true).apply(&mut s);
    Choice::Prereleases(true).apply(&mut s);
    assert!(!s.auto_check_updates && s.auto_install_updates && s.include_prereleases);
}

// The install on each kind of computer.

const DMG: &str = "und-mac.dmg";

struct Lab {
    root: PathBuf,
    bundle: PathBuf,
    launched: RefCell<Vec<Launch>>,
    /// An agent or a scan is going on, for this lab only.
    working: std::cell::Cell<bool>,
    /// The new app starts but does not come up (it crashes at start).
    crashes: std::cell::Cell<bool>,
}

/// A "running app" in a temporary folder whose path says it is running.
fn lab(name: &str) -> Lab {
    let root = temp(name);
    let bundle = root.join("running").join("und.app");
    std::fs::create_dir_all(bundle.join("Contents")).unwrap();
    std::fs::write(bundle.join("Contents/marker"), "old").unwrap();
    Lab {
        root,
        bundle,
        launched: RefCell::new(Vec::new()),
        working: std::cell::Cell::new(false),
        crashes: std::cell::Cell::new(false),
    }
}

fn marker(app: &Path) -> String {
    std::fs::read_to_string(app.join("Contents/marker")).unwrap()
}

fn entries(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

fn run(
    shop: &Shop,
    platform: &Platform,
    mac: &FakeMac,
    lab: &Lab,
    launch_works: bool,
) -> Result<Done, UpdateError> {
    run_with_busy(shop, platform, mac, lab, launch_works, &|| {
        lab.working.get()
    })
}

fn run_with_busy(
    shop: &Shop,
    platform: &Platform,
    mac: &FakeMac,
    lab: &Lab,
    launch_works: bool,
    busy_check: &dyn Fn() -> bool,
) -> Result<Done, UpdateError> {
    let downloader = Downloader::new(shop.transport.clone());
    let launch = |launch: &Launch| {
        lab.launched.borrow_mut().push(launch.clone());
        if !launch_works {
            return Err(std::io::Error::other("no"));
        }
        // The new app, once it runs well, tells the old one
        // (`announce_start`), unless it crashes at start.
        if !lab.crashes.get() {
            install::announce_start(&lab.bundle);
        }
        Ok(())
    };
    let wait = |target: &Path, secret: &str| {
        install::wait_for_start(target, secret, std::time::Duration::from_millis(300))
    };
    let staging = |target: Option<&Path>| install::make_staging(target);
    install(
        &World {
            downloader: &downloader,
            platform,
            mac,
            busy: busy_check,
            launch: &launch,
            wait_for_start: &wait,
            system_root: Path::new("C:/Windows"),
            staging: &staging,
        },
        &shop.release,
    )
}

fn mac_platform(lab: &Lab) -> Platform {
    Platform::Mac {
        bundle: lab.bundle.clone(),
    }
}

#[test]
fn a_mac_update_replaces_the_app_in_place_and_starts_it() {
    let _turn = turn();
    let lab = lab("mac-good");
    let shop = shop(&[(DMG, b"disk image")]);
    let mac = FakeMac::good("TEAM123456");
    let done = run(&shop, &mac_platform(&lab), &mac, &lab, true).unwrap();
    assert_eq!(done, Done::Restart);
    assert_eq!(
        marker(&lab.bundle),
        "new",
        "the new app is where the old one was"
    );
    let launched = lab.launched.borrow();
    assert_eq!(launched.len(), 1);
    assert_eq!(launched[0].program, "/usr/bin/open");
    assert_eq!(launched[0].args, ["-n", &lab.bundle.display().to_string()]);
    // The old app waits aside until the new one runs, then it goes.
    let beside = entries(lab.bundle.parent().unwrap());
    assert!(
        beside.iter().any(|n| n.starts_with("und.app.old-")),
        "{beside:?}"
    );
    install::clean_up_after(&lab.bundle);
    assert_eq!(entries(lab.bundle.parent().unwrap()), ["und.app"]);
    // The checks ran, in order: who signed the app that runs, then the
    // new app against that signer, all before it was put in place.
    let calls = mac.calls.lock().unwrap().join(" | ");
    assert!(
        calls.find("extract") < calls.find("signer") && calls.find("signer") < calls.find("verify"),
        "{calls}"
    );
}

#[test]
fn a_tampered_file_is_deleted_and_never_opened() {
    let _turn = turn();
    let lab = lab("mac-tampered");
    // The release's checksum is for the real file; the one served differs.
    let shop = shop_with(
        &[(DMG, b"evil disk image")],
        &[(DMG, b"disk image")],
        "v0.3.0",
    );
    let mac = FakeMac::good("TEAM123456");
    let error = run(&shop, &mac_platform(&lab), &mac, &lab, true).unwrap_err();
    assert_eq!(error, UpdateError::BadChecksum(DMG.to_string()));
    assert!(error.sentence().contains("deleted and never opened"));
    assert_eq!(marker(&lab.bundle), "old");
    assert!(
        mac.calls.lock().unwrap().is_empty(),
        "no tool touched the file"
    );
    assert!(lab.launched.borrow().is_empty());
    assert_eq!(
        entries(lab.bundle.parent().unwrap()),
        ["und.app"],
        "nothing left behind"
    );
}

#[test]
fn a_bad_signature_another_developer_or_another_name_leaves_the_old_app_alone() {
    let _turn = turn();
    for case in 0..3 {
        let lab = lab(&format!("mac-sign-{case}"));
        let shop = shop(&[(DMG, b"disk image")]);
        let mut mac = FakeMac::good("TEAM123456");
        match case {
            0 => mac.signature_ok = false,
            1 => mac.new_team = "OTHER99999".to_string(),
            _ => mac.new_identifier = "dev.other.app".to_string(),
        }
        let error = run(&shop, &mac_platform(&lab), &mac, &lab, true).unwrap_err();
        assert!(
            matches!(error, UpdateError::Signature(_)),
            "{case}: {error:?}"
        );
        assert!(error
            .sentence()
            .contains("not signed by the same developer"));
        assert_eq!(marker(&lab.bundle), "old", "{case}");
        assert!(lab.launched.borrow().is_empty(), "{case}");
        assert_eq!(entries(lab.bundle.parent().unwrap()), ["und.app"], "{case}");
    }
}

#[test]
fn a_disk_image_with_no_app_in_it_is_not_installed() {
    let _turn = turn();
    let lab = lab("mac-empty");
    let shop = shop(&[(DMG, b"disk image")]);
    let mut mac = FakeMac::good("TEAM123456");
    mac.extracts = false;
    let error = run(&shop, &mac_platform(&lab), &mac, &lab, true).unwrap_err();
    assert!(matches!(error, UpdateError::Unpack(_)), "{error:?}");
    assert_eq!(marker(&lab.bundle), "old");
    assert_eq!(entries(lab.bundle.parent().unwrap()), ["und.app"]);
}

#[test]
fn a_copy_that_is_not_signed_cannot_vouch_for_an_update() {
    let _turn = turn();
    let lab = lab("mac-unsigned");
    let shop = shop(&[(DMG, b"disk image")]);
    let mut mac = FakeMac::good("TEAM123456");
    mac.running = None;
    assert_eq!(
        run(&shop, &mac_platform(&lab), &mac, &lab, true),
        Err(UpdateError::UnsignedHere)
    );
    assert_eq!(marker(&lab.bundle), "old");
}

#[test]
fn a_new_app_that_does_not_start_is_rolled_back() {
    let _turn = turn();
    let lab = lab("mac-norun");
    let shop = shop(&[(DMG, b"disk image")]);
    let mac = FakeMac::good("TEAM123456");
    let error = run(&shop, &mac_platform(&lab), &mac, &lab, false).unwrap_err();
    assert_eq!(error, UpdateError::NotStarted);
    assert_eq!(marker(&lab.bundle), "old", "the old app is back");
    assert_eq!(entries(lab.bundle.parent().unwrap()), ["und.app"]);
}

#[test]
fn a_new_app_that_crashes_at_start_is_rolled_back_when_it_never_reports() {
    let _turn = turn();
    let lab = lab("mac-crash");
    let shop = shop(&[(DMG, b"disk image")]);
    let mac = FakeMac::good("TEAM123456");
    lab.crashes.set(true);
    let error = run(&shop, &mac_platform(&lab), &mac, &lab, true).unwrap_err();
    assert_eq!(error, UpdateError::NotStarted);
    assert!(error.sentence().contains("old one was put back"));
    assert_eq!(marker(&lab.bundle), "old", "the old app is back");
    assert_eq!(
        lab.launched.borrow().len(),
        1,
        "the new app was started once"
    );
    assert!(
        entries(lab.bundle.parent().unwrap())
            .iter()
            .all(|name| !name.starts_with("und.app.old-")),
        "{:?}",
        entries(lab.bundle.parent().unwrap())
    );
}

#[test]
fn the_old_app_waits_for_the_new_one_to_say_it_runs() {
    let _turn = turn();
    let lab = lab("mac-waits");
    let shop = shop(&[(DMG, b"disk image")]);
    let mac = FakeMac::good("TEAM123456");
    // A mark left by an earlier start, or one that does not hold this
    // update's secret, does not count.
    std::fs::write(install::started_mark(&lab.bundle), "an old secret").unwrap();
    lab.crashes.set(true);
    assert_eq!(
        run(&shop, &mac_platform(&lab), &mac, &lab, true),
        Err(UpdateError::NotStarted)
    );
    assert!(!install::started_mark(&lab.bundle).exists());
    assert!(!install::waiting_mark(&lab.bundle).exists());
}

#[test]
fn a_redirect_to_another_host_is_refused_and_nothing_is_installed() {
    let _turn = turn();
    let lab = lab("redirect");
    let shop = shop(&[(DMG, b"disk image")]);
    shop.transport.replies.lock().unwrap().insert(
        format!("{BASE}/v0.3.0/{DMG}"),
        Reply::Redirect("https://evil.example/und.dmg".to_string()),
    );
    let mac = FakeMac::good("TEAM123456");
    let error = run(&shop, &mac_platform(&lab), &mac, &lab, true).unwrap_err();
    assert!(matches!(error, UpdateError::Refused(_)), "{error:?}");
    assert!(!shop
        .transport
        .asked()
        .iter()
        .any(|u| u.contains("evil.example")));
    assert_eq!(marker(&lab.bundle), "old");
    assert_eq!(entries(lab.bundle.parent().unwrap()), ["und.app"]);
}

#[test]
fn a_redirect_to_github_s_asset_host_works() {
    let _turn = turn();
    let lab = lab("redirect-ok");
    let shop = shop(&[(DMG, b"disk image")]);
    shop.transport.replies.lock().unwrap().insert(
        format!("{BASE}/v0.3.0/{DMG}"),
        Reply::Redirect(SENT.to_string()),
    );
    shop.transport
        .replies
        .lock()
        .unwrap()
        .insert(SENT.to_string(), Reply::Body(b"disk image".to_vec()));
    let mac = FakeMac::good("TEAM123456");
    assert_eq!(
        run(&shop, &mac_platform(&lab), &mac, &lab, true),
        Ok(Done::Restart)
    );
}

#[test]
fn a_file_bigger_than_the_release_says_is_refused_and_deleted() {
    let _turn = turn();
    let lab = lab("oversized");
    // GitHub lists 10 bytes; the server sends many more.
    let shop = shop_with(&[(DMG, b"disk image")], &[(DMG, b"disk image")], "v0.3.0");
    shop.transport
        .replies
        .lock()
        .unwrap()
        .insert(format!("{BASE}/v0.3.0/{DMG}"), Reply::Body(vec![1u8; 5000]));
    let mac = FakeMac::good("TEAM123456");
    let error = run(&shop, &mac_platform(&lab), &mac, &lab, true).unwrap_err();
    assert_eq!(error, UpdateError::TooBig);
    assert!(mac.calls.lock().unwrap().is_empty());
    assert_eq!(marker(&lab.bundle), "old");
    assert_eq!(
        entries(lab.bundle.parent().unwrap()),
        ["und.app"],
        "the half file is gone"
    );
}

#[test]
fn a_release_that_lists_a_file_over_the_largest_size_is_refused_before_it_downloads() {
    let _turn = turn();
    let lab = lab("huge");
    let mut shop = shop(&[(DMG, b"disk image")]);
    for asset in &mut shop.release.assets {
        if asset.name == DMG {
            asset.size = fetch::MAX_FILE + 1;
        }
    }
    let mac = FakeMac::good("TEAM123456");
    assert_eq!(
        run(&shop, &mac_platform(&lab), &mac, &lab, true),
        Err(UpdateError::TooBig)
    );
    assert!(!shop.transport.asked().iter().any(|u| u.ends_with(DMG)));
}

#[test]
fn a_release_without_a_checksum_for_the_file_is_not_installed() {
    let _turn = turn();
    let lab = lab("nosums");
    let shop = shop_with(&[(DMG, b"disk image")], &[("other.file", b"x")], "v0.3.0");
    let mac = FakeMac::good("TEAM123456");
    let error = run(&shop, &mac_platform(&lab), &mac, &lab, true).unwrap_err();
    assert_eq!(error, UpdateError::NoChecksum(DMG.to_string()));
    assert!(
        !shop.transport.asked().iter().any(|u| u.ends_with(DMG)),
        "never downloaded"
    );
    // And a release with no SHA256SUMS at all.
    let mut shop = shop_with(&[(DMG, b"disk image")], &[(DMG, b"disk image")], "v0.3.0");
    shop.release.assets.retain(|a| a.name != "SHA256SUMS");
    assert!(matches!(
        run(&shop, &mac_platform(&lab), &mac, &lab, true),
        Err(UpdateError::NoChecksum(_))
    ));
}

#[test]
fn a_release_with_no_file_for_this_computer_says_so() {
    let _turn = turn();
    let lab = lab("nofile");
    let shop = shop(&[("something-else.zip", b"x")]);
    let mac = FakeMac::good("TEAM123456");
    assert_eq!(
        run(&shop, &mac_platform(&lab), &mac, &lab, true),
        Err(UpdateError::NoFile)
    );
}

#[test]
fn nothing_is_installed_while_an_agent_or_a_scan_works() {
    let _turn = turn();
    let lab = lab("busy");
    let shop = shop(&[(DMG, b"disk image")]);
    let mac = FakeMac::good("TEAM123456");
    lab.working.set(true);
    let error = run(&shop, &mac_platform(&lab), &mac, &lab, true).unwrap_err();
    assert_eq!(error, UpdateError::Busy);
    assert!(shop.transport.asked().is_empty(), "not even a download");
    assert_eq!(marker(&lab.bundle), "old");
    lab.working.set(false);
    assert_eq!(
        run(&shop, &mac_platform(&lab), &mac, &lab, true),
        Ok(Done::Restart)
    );
}

const XPROC_ROLE_ENV: &str = "UND_UPDATES_XPROC_ROLE";
const XPROC_PROJECT_ENV: &str = "UND_UPDATES_XPROC_PROJECT";

#[test]
#[ignore]
fn xproc_worker_helper() {
    if std::env::var(XPROC_ROLE_ENV).ok().as_deref() != Some("worker") {
        return;
    }
    let project = PathBuf::from(std::env::var_os(XPROC_PROJECT_ENV).unwrap());
    let paused = std::sync::Once::new();
    und_core::scan_with_progress(
        &und_core::ScanOptions {
            root: project,
            db_path: None,
            force: false,
        },
        &|_| {
            paused.call_once(|| {
                use std::io::Write;
                let mut stdout = std::io::stdout();
                writeln!(stdout, "READY").unwrap();
                stdout.flush().unwrap();
                let mut line = String::new();
                let _ = std::io::stdin().read_line(&mut line);
            });
        },
    )
    .unwrap();
}

#[test]
#[ignore]
fn xproc_updater_helper() {
    use std::io::{BufRead, BufReader};
    use std::process::{Command, Stdio};

    if std::env::var(XPROC_ROLE_ENV).ok().as_deref() != Some("updater") {
        return;
    }
    assert!(
        !is_busy(),
        "isolated updater process should start idle before the worker starts"
    );

    let exe = std::env::current_exe().unwrap();
    let mut worker = Command::new(exe)
        .args([
            "--exact",
            "updates::tests::xproc_worker_helper",
            "--ignored",
            "--nocapture",
        ])
        .env(XPROC_ROLE_ENV, "worker")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .unwrap();

    let worker_in = worker.stdin.take().unwrap();
    let mut worker_out = BufReader::new(worker.stdout.take().unwrap());
    let mut line = String::new();
    loop {
        line.clear();
        let read = worker_out.read_line(&mut line).unwrap();
        assert!(read > 0, "worker exited before signaling READY");
        if line.trim() == "READY" {
            break;
        }
    }

    let lab = lab("xproc-busy");
    let shop = shop(&[(DMG, b"disk image")]);
    let mac = FakeMac::good("TEAM123456");

    assert!(
        is_busy(),
        "updater must see the scan running in the worker process"
    );
    let error = run_with_busy(&shop, &mac_platform(&lab), &mac, &lab, true, &is_busy).unwrap_err();
    assert_eq!(error, UpdateError::Busy);
    assert!(shop.transport.asked().is_empty(), "not even a download");
    assert_eq!(marker(&lab.bundle), "old");

    // Let the worker finish its scan and release the lock.
    drop(worker_in);
    let status = worker.wait().unwrap();
    assert!(status.success(), "worker exited with {status}");

    assert!(
        !is_busy(),
        "updater must see the worker process is no longer working"
    );
    assert_eq!(
        run_with_busy(&shop, &mac_platform(&lab), &mac, &lab, true, &is_busy),
        Ok(Done::Restart)
    );
    assert_eq!(marker(&lab.bundle), "new");
    let _ = std::fs::remove_dir_all(&lab.root);
}

#[test]
fn nothing_is_installed_while_another_process_works() {
    let cache = temp("xproc-cache");
    let project = temp("xproc-project");
    std::fs::write(project.join("lib.rs"), "pub fn alpha() -> i32 { 1 }\n").unwrap();

    let exe = std::env::current_exe().unwrap();
    let output = std::process::Command::new(exe)
        .args([
            "--exact",
            "updates::tests::xproc_updater_helper",
            "--ignored",
            "--nocapture",
        ])
        .env(und_core::work_lock::CACHE_DIR_ENV, &cache)
        .env(XPROC_ROLE_ENV, "updater")
        .env(XPROC_PROJECT_ENV, &project)
        .output()
        .unwrap();

    let _ = std::fs::remove_dir_all(&cache);
    let _ = std::fs::remove_dir_all(&project);

    assert!(
        output.status.success(),
        "cross-process updater test failed ({}):\nstdout:\n{}\nstderr:\n{}",
        output.status,
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr),
    );
}

#[cfg(unix)]
#[test]
fn an_app_on_a_read_only_place_is_not_replaced() {
    let _turn = turn();
    let lab = lab("readonly");
    let shop = shop(&[(DMG, b"disk image")]);
    let mac = FakeMac::good("TEAM123456");
    let writable_root = std::fs::File::create("/und-update-write-test").is_ok();
    if !writable_root {
        let platform = Platform::Mac {
            bundle: PathBuf::from("/und.app"),
        };
        assert_eq!(
            run(&shop, &platform, &mac, &lab, true),
            Err(UpdateError::ReadOnly)
        );
        assert!(shop.transport.asked().is_empty());
    } else {
        let _ = std::fs::remove_file("/und-update-write-test");
    }
}

#[test]
fn a_deb_install_only_gets_the_command() {
    let _turn = turn();
    let lab = lab("deb");
    let shop = shop(&[("und-linux-x64.deb", b"deb")]);
    let mac = FakeMac::good("TEAM123456");
    assert_eq!(
        run(&shop, &Platform::Deb, &mac, &lab, true),
        Ok(Done::Command(
            "sudo apt install ./und-linux-x64.deb".to_string()
        ))
    );
    assert!(shop.transport.asked().is_empty(), "nothing is downloaded");
    assert!(lab.launched.borrow().is_empty());

    // Older releases still get the matching legacy `.deb` filename.
    let legacy = self::shop(&[("und-gpui_0.3.0_amd64.deb", b"deb")]);
    assert_eq!(
        run(&legacy, &Platform::Deb, &mac, &lab, true),
        Ok(Done::Command(
            "sudo apt install ./und-gpui_0.3.0_amd64.deb".to_string()
        ))
    );
}

#[test]
fn windows_runs_the_checked_installer() {
    let _turn = turn();
    let lab = lab("windows");
    let name = "und-windows-x64.msi";
    let shop = shop(&[(name, b"msi")]);
    let mac = FakeMac::good("TEAM123456");
    assert_eq!(
        run(&shop, &Platform::Windows, &mac, &lab, true),
        Ok(Done::Restart)
    );
    let launched = lab.launched.borrow();
    // The system's own msiexec, started by itself: nothing in between that
    // would not wait for it.
    assert_eq!(launched[0].program, "C:/Windows/System32/msiexec.exe");
    assert!(!launched[0].program.contains("cmd"));
    assert_eq!(launched[0].args[0], "/i");
    assert_eq!(launched[0].args[2..], ["/passive", "/norestart"]);
    let msi = &launched[0].args[1];
    assert!(msi.ends_with(name), "{msi}");
    // The checked installer is still where the line says: this app does not
    // remove it, since it quits at once and the installer is not done.
    assert_eq!(std::fs::read(msi).unwrap(), b"msi");
    // A tampered installer is never run.
    let lab = self::lab("windows-bad");
    let shop = shop_with(&[(name, b"evil")], &[(name, b"msi")], "v0.3.0");
    let error = run(&shop, &Platform::Windows, &mac, &lab, true).unwrap_err();
    assert_eq!(error, UpdateError::BadChecksum(name.to_string()));
    assert!(lab.launched.borrow().is_empty());
}

#[cfg(unix)]
#[test]
fn an_appimage_replaces_itself_and_starts() {
    let _turn = turn();
    let root = temp("appimage");
    let image = root.join("und.AppImage");
    std::fs::write(&image, "old").unwrap();
    let lab = Lab {
        root,
        bundle: image.clone(),
        launched: RefCell::new(Vec::new()),
        working: std::cell::Cell::new(false),
        crashes: std::cell::Cell::new(false),
    };
    let name = "und-linux-x64.AppImage";
    let shop = shop(&[(name, b"new image")]);
    let mac = FakeMac::good("TEAM123456");
    let platform = Platform::AppImage {
        path: image.clone(),
    };
    assert_eq!(run(&shop, &platform, &mac, &lab, true), Ok(Done::Restart));
    assert_eq!(std::fs::read(&image).unwrap(), b"new image");
    assert_eq!(
        lab.launched.borrow()[0].program,
        image.display().to_string()
    );
    // Failing to start puts the old one back.
    std::fs::write(&image, "old").unwrap();
    let lab2 = Lab {
        root: lab.root.clone(),
        bundle: image.clone(),
        launched: RefCell::new(Vec::new()),
        working: std::cell::Cell::new(false),
        crashes: std::cell::Cell::new(false),
    };
    assert!(run(&shop, &platform, &mac, &lab2, false).is_err());
    assert_eq!(std::fs::read(&image).unwrap(), b"old");
    // And so does a new one that starts and crashes.
    let lab3 = Lab {
        root: lab.root.clone(),
        bundle: image.clone(),
        launched: RefCell::new(Vec::new()),
        working: std::cell::Cell::new(false),
        crashes: std::cell::Cell::new(true),
    };
    assert_eq!(
        run(&shop, &platform, &mac, &lab3, true),
        Err(UpdateError::NotStarted)
    );
    assert_eq!(std::fs::read(&image).unwrap(), b"old");
}

#[test]
fn legacy_release_asset_names_still_download_and_install() {
    let _turn = turn();
    // Mac legacy `.dmg`
    let lab_mac = lab("legacy-mac");
    let shop_mac = shop(&[("und_0.3.0_universal.dmg", b"dmg")]);
    let mac = FakeMac::good("TEAM123456");
    let platform = Platform::Mac {
        bundle: lab_mac.bundle.clone(),
    };
    assert_eq!(
        run(&shop_mac, &platform, &mac, &lab_mac, true),
        Ok(Done::Restart)
    );
    assert_eq!(marker(&lab_mac.bundle), "new");

    // Windows legacy `.msi`
    let lab_win = lab("legacy-win");
    let legacy_msi = "und-gpui_0.3.0_x64_en-US.msi";
    let shop_win = shop(&[(legacy_msi, b"msi")]);
    assert_eq!(
        run(&shop_win, &Platform::Windows, &mac, &lab_win, true),
        Ok(Done::Restart)
    );
    assert!(lab_win.launched.borrow()[0].args[1].ends_with(legacy_msi));
}

#[test]
fn only_a_mac_may_install_by_itself() {
    let mac = Platform::Mac {
        bundle: PathBuf::from("/Applications/und.app"),
    };
    assert!(mac.installs_by_itself());
    for other in [
        Platform::Windows,
        Platform::AppImage {
            path: PathBuf::from("/x/und.AppImage"),
        },
        Platform::Deb,
        Platform::Other("why".into()),
    ] {
        assert!(!other.installs_by_itself(), "{other:?}");
    }
}

#[test]
fn a_run_or_a_scan_going_on_counts_until_it_ends() {
    let working = busy();
    assert!(is_busy());
    drop(working);
}

#[test]
fn the_error_sentences_are_plain_sentences() {
    for error in [
        UpdateError::Refused("x".into()),
        UpdateError::TooBig,
        UpdateError::NoNetwork,
        UpdateError::BadAnswer,
        UpdateError::Io("x".into()),
        UpdateError::NoChecksum("x".into()),
        UpdateError::BadChecksum("x".into()),
        UpdateError::Signature("x".into()),
        UpdateError::UnsignedHere,
        UpdateError::NotStarted,
        UpdateError::Unpack("x".into()),
        UpdateError::ReadOnly,
        UpdateError::NoFile,
        UpdateError::Busy,
    ] {
        let said = error.sentence();
        assert!(said.ends_with('.'), "{said}");
        assert!(!said.contains(':'), "{said}");
        assert!(
            said.starts_with(|c: char| c.is_lowercase()) || said.starts_with("GitHub"),
            "{said}"
        );
    }
}
