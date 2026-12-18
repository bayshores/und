//! What the app knows about updates, for its windows to show: whether it
//! is looking, what it found, what it is doing, and why it stopped. The
//! work (the request, the download, the checks) runs on a background
//! thread of its own (`updates::check`, `updates::install`).

use std::sync::Arc;

use gpui::{App, BorrowAppContext, Global};
use semver::Version;

use super::fetch::{Downloader, Transport, UreqTransport};
use super::install::{self, How, Launch, Platform};
use super::release::{self, ChangelogEntry, Release};
use super::verify::{MacTools, SystemMacTools};
use super::{Done, UpdateError, World};
use crate::theme::ThemeStore;

/// What the Updates row and the notice show.
#[derive(Debug, Clone, PartialEq)]
pub enum Phase {
    /// Nothing looked yet in this run of the app.
    Idle,
    Checking,
    /// The newest version is the one running.
    UpToDate,
    /// A newer version, waiting for a yes.
    Available(Release),
    /// Downloading and checking, for this version.
    Installing(String),
    /// A `.deb` install: the command to run, for this version.
    Command(String, String),
    /// A look stopped, with the sentence that says why.
    Failed(String),
    /// An install stopped, with the sentence that says why. The notice
    /// shows it too.
    InstallFailed(String),
}

type Spawner = Arc<dyn Fn(&Launch) -> std::io::Result<()> + Send + Sync>;
type BusyCheck = Arc<dyn Fn() -> bool + Send + Sync>;

/// The updates of this app, as a global.
pub struct UpdateCenter {
    pub phase: Phase,
    /// The notice of an available version was dismissed in this run.
    pub dismissed: bool,
    pub current: Version,
    /// Releases fetched from GitHub in this run, newest-first.
    pub releases: Vec<Release>,
    /// An automatic install is waiting for a running scan or agent to finish.
    pub pending_auto_install: bool,
    auto_install_watcher_running: bool,
    platform: Platform,
    downloader: Downloader,
    mac: Arc<dyn MacTools>,
    launch: Spawner,
    busy: BusyCheck,
}

impl Global for UpdateCenter {}

impl UpdateCenter {
    /// The real one: this computer, GitHub, the Mac's own tools.
    pub fn real() -> Self {
        Self::with(
            Platform::detect(),
            Arc::new(UreqTransport::new()),
            Arc::new(SystemMacTools),
            Arc::new(|launch: &Launch| launch.spawn()),
        )
    }

    pub fn with(
        platform: Platform,
        transport: Arc<dyn Transport>,
        mac: Arc<dyn MacTools>,
        launch: Spawner,
    ) -> Self {
        Self {
            phase: Phase::Idle,
            dismissed: false,
            current: super::current_version(),
            releases: Vec::new(),
            pending_auto_install: false,
            auto_install_watcher_running: false,
            platform,
            downloader: Downloader::new(transport),
            mac,
            launch,
            busy: Arc::new(super::is_busy),
        }
    }

    #[cfg(test)]
    fn with_busy(mut self, busy: BusyCheck) -> Self {
        self.busy = busy;
        self
    }

    /// Whether the person may choose to install without being asked: only
    /// where the new app's signature is checked against Apple's chain.
    pub fn installs_by_itself(&self) -> bool {
        self.platform.installs_by_itself()
    }

    /// What the person gets to do about the version found.
    pub fn how(&self, release: &Release) -> How {
        self.platform.how_for(release)
    }

    /// Looking or installing: no second one starts.
    pub fn working(&self) -> bool {
        matches!(self.phase, Phase::Checking | Phase::Installing(_))
    }

    /// Merged changelog entries (live GitHub releases + bundled `CHANGELOG.md`),
    /// newest-first.
    pub fn changelog(&self, include_prereleases: bool) -> Vec<ChangelogEntry> {
        release::merged_changelog(
            &self.releases,
            &release::bundled_changelog(),
            include_prereleases,
        )
    }

    /// Whether an automatic update is waiting for busy work to finish.
    pub fn pending_auto_install(&self) -> bool {
        self.pending_auto_install
    }
}

fn now_seconds() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// Makes the center. Once the window is up and a day has passed since the
/// last look (and the person did not turn it off), und looks by itself.
pub fn start(cx: &mut App) {
    cx.set_global(UpdateCenter::real());
    let due = {
        let settings = &cx.global::<ThemeStore>().settings;
        super::due(settings, now_seconds())
    };
    if due {
        // A moment after the start, so the app opens first.
        cx.spawn(async move |cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_secs(20))
                .await;
            let _ = cx.update(|cx| check(cx, false));
        })
        .detach();
    }
    // The folders a Windows update was installed from, left in the
    // temporary folder by an earlier run, go now.
    cx.background_executor()
        .spawn(async {
            install::sweep_old_staging(
                &std::env::temp_dir(),
                std::time::Duration::from_secs(10 * 60),
            )
        })
        .detach();
}

/// The app at this place (a Mac's `und.app`, a Linux AppImage), if this
/// install can be replaced.
fn own_target(cx: &App) -> Option<std::path::PathBuf> {
    match &cx.global::<UpdateCenter>().platform {
        Platform::Mac { bundle } => Some(bundle.clone()),
        Platform::AppImage { path } => Some(path.clone()),
        _ => None,
    }
}

/// The first window was drawn: this app runs well. If an update waits to
/// hear it (`install::announce_start`), it tells the old app, which was
/// started it. Otherwise it is an ordinary start, and what an earlier update
/// left beside the app (the old app kept aside) goes now: the update
/// before this one has had a whole run to show it works.
pub fn window_drawn(cx: &mut App) {
    static DONE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if DONE.swap(true, std::sync::atomic::Ordering::SeqCst) {
        return;
    }
    crate::cli_tool::auto_sync_if_needed(cx);
    if !cx.has_global::<UpdateCenter>() {
        return;
    }
    let Some(target) = own_target(cx) else {
        return;
    };
    cx.background_executor()
        .spawn(async move {
            if install::update_waits(&target) {
                install::announce_start(&target);
            } else {
                install::clean_up_after(&target);
            }
        })
        .detach();
}

fn set_phase(cx: &mut App, phase: Phase) {
    cx.update_global::<UpdateCenter, _>(|center, _| center.phase = phase);
    cx.refresh_windows();
}

/// Looks at the list of releases. `by_hand` is the person's own click on
/// "Check now": it shows a version they said "Not now" to, and says "up
/// to date" or why it failed. The automatic look stays quiet for those.
pub fn check(cx: &mut App, by_hand: bool) {
    if cx.global::<UpdateCenter>().working() {
        return;
    }
    let settings = cx.global::<ThemeStore>().settings.clone();
    let (downloader, current) = {
        let center = cx.global::<UpdateCenter>();
        (center.downloader.clone(), center.current.clone())
    };
    cx.update_global::<UpdateCenter, _>(|center, _| {
        center.dismissed = false;
        center.pending_auto_install = false;
    });
    set_phase(cx, Phase::Checking);
    cx.spawn(async move |cx| {
        let result = cx
            .background_executor()
            .spawn(async move { super::check_all(&downloader, &current, &settings, !by_hand) })
            .await;
        let _ = cx.update(|cx| {
            // Whatever the answer, the look counts: once a day.
            cx.update_global::<ThemeStore, _>(|store, _| {
                store.set_last_update_check(now_seconds());
            });
            match result {
                Ok(mut outcome) => {
                    outcome.releases.sort_by(|a, b| b.version.cmp(&a.version));
                    cx.update_global::<UpdateCenter, _>(|center, _| {
                        center.releases = outcome.releases;
                    });
                    match outcome.available {
                        Some(release) => found(cx, release, by_hand),
                        None => set_phase(cx, Phase::UpToDate),
                    }
                }
                // An automatic look that fails says nothing at all.
                Err(_) if !by_hand => set_phase(cx, Phase::Idle),
                Err(error) => set_phase(cx, Phase::Failed(error.sentence())),
            }
        });
    })
    .detach();
}

const AUTO_INSTALL_RETRY_SECS: u64 = 15;

fn spawn_auto_install_watcher(cx: &mut App) {
    let already_running = cx.update_global::<UpdateCenter, _>(|center, _| {
        if center.auto_install_watcher_running {
            true
        } else {
            center.auto_install_watcher_running = true;
            false
        }
    });
    if already_running {
        return;
    }
    cx.spawn(async move |cx| loop {
        cx.background_executor()
            .timer(std::time::Duration::from_secs(AUTO_INSTALL_RETRY_SECS))
            .await;
        let keep_going = cx
            .update(|cx| {
                if !cx.has_global::<UpdateCenter>() {
                    return false;
                }
                if !cx.global::<UpdateCenter>().pending_auto_install {
                    cx.update_global::<UpdateCenter, _>(|center, _| {
                        center.auto_install_watcher_running = false;
                    });
                    return false;
                }
                retry_pending_auto_install(cx);
                let still_pending = cx.global::<UpdateCenter>().pending_auto_install;
                if !still_pending {
                    cx.update_global::<UpdateCenter, _>(|center, _| {
                        center.auto_install_watcher_running = false;
                    });
                }
                still_pending
            })
            .unwrap_or(false);
        if !keep_going {
            break;
        }
    })
    .detach();
}

/// If an automatic update was deferred while a scan or agent was running,
/// start installing it now that work is idle. Safe to call whenever a scan
/// or agent finishes.
pub fn retry_pending_auto_install(cx: &mut App) {
    if !cx.has_global::<UpdateCenter>() || !cx.has_global::<ThemeStore>() {
        return;
    }
    if !cx.global::<UpdateCenter>().pending_auto_install {
        return;
    }
    let (can_install, busy) = {
        let settings = &cx.global::<ThemeStore>().settings;
        let center = cx.global::<UpdateCenter>();
        let ok = settings.auto_install_updates
            && settings.auto_check_updates
            && center.installs_by_itself()
            && matches!(&center.phase, Phase::Available(release) if matches!(center.how(release), How::Install));
        (ok, center.busy.clone())
    };
    if !can_install {
        cx.update_global::<UpdateCenter, _>(|center, _| {
            center.pending_auto_install = false;
        });
        cx.refresh_windows();
        return;
    }
    if busy() {
        return;
    }
    install_now(cx);
}

/// A newer version was found: install it by itself if the person chose
/// that, and nothing works; if busy, wait until idle; otherwise wait for a yes.
fn found(cx: &mut App, release: Release, by_hand: bool) {
    let center = cx.global::<UpdateCenter>();
    // Only where the signature is checked: elsewhere it asks first.
    let auto =
        cx.global::<ThemeStore>().settings.auto_install_updates && center.installs_by_itself();
    let how = center.how(&release);
    let installs_itself = matches!(how, How::Install);
    let busy = center.busy.clone();
    set_phase(cx, Phase::Available(release));
    if auto && !by_hand && installs_itself {
        if !busy() {
            install_now(cx);
        } else {
            cx.update_global::<UpdateCenter, _>(|center, _| {
                center.pending_auto_install = true;
            });
            cx.refresh_windows();
            spawn_auto_install_watcher(cx);
        }
    }
}

/// "Install and restart".
pub fn install_now(cx: &mut App) {
    cx.update_global::<UpdateCenter, _>(|center, _| {
        center.pending_auto_install = false;
    });
    let Phase::Available(release) = cx.global::<UpdateCenter>().phase.clone() else {
        return;
    };
    let center = cx.global::<UpdateCenter>();
    let (platform, downloader, mac, launch, busy) = (
        center.platform.clone(),
        center.downloader.clone(),
        center.mac.clone(),
        center.launch.clone(),
        center.busy.clone(),
    );
    let system_root = std::path::PathBuf::from(
        std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into()),
    );
    let version = release.version.to_string();
    if let How::Command(command) = platform.how_for(&release) {
        set_phase(cx, Phase::Command(version, command));
        return;
    }
    if busy() {
        set_phase(cx, Phase::InstallFailed(UpdateError::Busy.sentence()));
        return;
    }
    set_phase(cx, Phase::Installing(version));
    cx.spawn(async move |cx| {
        let result = cx
            .background_executor()
            .spawn(async move {
                let staging = |target: Option<&std::path::Path>| install::make_staging(target);
                let wait = |target: &std::path::Path, secret: &str| {
                    install::wait_for_start(target, secret, std::time::Duration::from_secs(30))
                };
                let launch_it = |launch_this: &Launch| launch(launch_this);
                super::install(
                    &World {
                        downloader: &downloader,
                        platform: &platform,
                        mac: mac.as_ref(),
                        busy: busy.as_ref(),
                        launch: &launch_it,
                        wait_for_start: &wait,
                        system_root: &system_root,
                        staging: &staging,
                    },
                    &release,
                )
            })
            .await;
        let _ = cx.update(|cx| match result {
            Ok(Done::Restart) => cx.quit(),
            Ok(Done::Command(command)) => {
                let version = release_version(cx);
                set_phase(cx, Phase::Command(version, command));
            }
            Err(error) => set_phase(cx, Phase::InstallFailed(error.sentence())),
        });
    })
    .detach();
}

fn release_version(cx: &App) -> String {
    match &cx.global::<UpdateCenter>().phase {
        Phase::Installing(version) | Phase::Command(version, _) => version.clone(),
        _ => String::new(),
    }
}

/// "Not now": this version is not offered again by itself.
pub fn not_now(cx: &mut App) {
    if let Phase::Available(release) = cx.global::<UpdateCenter>().phase.clone() {
        cx.update_global::<ThemeStore, _>(|store, _| {
            store.set_skipped_update(Some(release.version.to_string()));
        });
    }
    cx.update_global::<UpdateCenter, _>(|center, _| {
        center.dismissed = true;
        center.pending_auto_install = false;
    });
    cx.refresh_windows();
}

/// A choice in the settings.
pub fn choose(cx: &mut App, choice: super::Choice) {
    cx.update_global::<ThemeStore, _>(|store, _| store.set_update_choice(choice));
    if matches!(
        choice,
        super::Choice::AutoInstall(false) | super::Choice::AutoCheck(false)
    ) && cx.has_global::<UpdateCenter>()
    {
        cx.update_global::<UpdateCenter, _>(|center, _| {
            center.pending_auto_install = false;
        });
    }
    cx.refresh_windows();
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::updates::fetch::fake::{Fake, Reply};
    use crate::updates::fetch::RELEASES_URL;
    use crate::updates::verify::fake::FakeMac;
    use gpui::TestAppContext;

    fn list(tag: &str) -> Vec<u8> {
        serde_json::to_vec(&serde_json::json!([
            {"tag_name": tag, "draft": false, "prerelease": false, "body": "new things", "assets": []}
        ]))
        .unwrap()
    }

    fn center(replies: &[(&str, Reply)], platform: Platform) -> (UpdateCenter, Arc<Fake>) {
        let fake = Fake::with(replies);
        let launched: Spawner = Arc::new(|_| Ok(()));
        let center = UpdateCenter::with(
            platform,
            fake.clone(),
            Arc::new(FakeMac::good("T")),
            launched,
        );
        (center, fake)
    }

    fn start_test(cx: &mut TestAppContext, center: UpdateCenter) {
        cx.update(|cx| {
            cx.set_global(ThemeStore::new(
                crate::theme::AppSettings::default(),
                crate::theme::ThemeMode::Dark,
                false,
            ));
            cx.set_global(center);
        });
    }

    fn phase(cx: &mut TestAppContext) -> Phase {
        cx.update(|cx| cx.global::<UpdateCenter>().phase.clone())
    }

    #[gpui::test]
    fn check_now_finds_a_newer_version_and_says_when_there_is_none(cx: &mut TestAppContext) {
        let _lock = crate::platform::motion_switch_lock();
        let newer = format!("v{}", Version::new(current_major(), 99, 0));
        let (c, fake) = center(
            &[(RELEASES_URL, Reply::Body(list(&newer)))],
            Platform::Windows,
        );
        start_test(cx, c);
        cx.update(|cx| check(cx, true));
        cx.run_until_parked();
        assert!(matches!(phase(cx), Phase::Available(_)), "{:?}", phase(cx));
        assert_eq!(
            fake.asked(),
            [RELEASES_URL],
            "only the list of releases is asked"
        );
        let saved = cx.update(|cx| cx.global::<ThemeStore>().settings.last_update_check);
        assert!(
            saved.is_some(),
            "the look is remembered, for the daily check"
        );

        let (c, _) = center(
            &[(RELEASES_URL, Reply::Body(list("v0.0.1")))],
            Platform::Windows,
        );
        start_test(cx, c);
        cx.update(|cx| check(cx, true));
        cx.run_until_parked();
        assert_eq!(phase(cx), Phase::UpToDate);
    }

    fn current_major() -> u64 {
        super::super::current_version().major
    }

    #[gpui::test]
    fn no_network_is_told_to_a_click_and_not_to_the_daily_look(cx: &mut TestAppContext) {
        let _lock = crate::platform::motion_switch_lock();
        let (c, _) = center(&[(RELEASES_URL, Reply::NoNetwork)], Platform::Windows);
        start_test(cx, c);
        cx.update(|cx| check(cx, true));
        cx.run_until_parked();
        match phase(cx) {
            Phase::Failed(said) => assert!(said.contains("check your internet"), "{said}"),
            other => panic!("{other:?}"),
        }
        cx.update(|cx| check(cx, false));
        cx.run_until_parked();
        assert_eq!(phase(cx), Phase::Idle);
    }

    #[gpui::test]
    fn not_now_is_remembered_and_the_daily_look_stays_quiet(cx: &mut TestAppContext) {
        let _lock = crate::platform::motion_switch_lock();
        let newer = format!("v{}", Version::new(current_major(), 99, 0));
        let (c, _) = center(
            &[(RELEASES_URL, Reply::Body(list(&newer)))],
            Platform::Windows,
        );
        start_test(cx, c);
        cx.update(|cx| check(cx, false));
        cx.run_until_parked();
        assert!(matches!(phase(cx), Phase::Available(_)));
        cx.update(not_now);
        let skipped = cx.update(|cx| cx.global::<ThemeStore>().settings.skipped_update.clone());
        assert_eq!(skipped, Some(format!("{}.99.0", current_major())));
        assert!(cx.update(|cx| cx.global::<UpdateCenter>().dismissed));
        // The next automatic look finds nothing to offer.
        cx.update(|cx| check(cx, false));
        cx.run_until_parked();
        assert_eq!(phase(cx), Phase::UpToDate);
        // A click on "Check now" shows it again.
        cx.update(|cx| check(cx, true));
        cx.run_until_parked();
        assert!(matches!(phase(cx), Phase::Available(_)));
    }

    #[gpui::test]
    fn a_deb_install_shows_its_command_and_downloads_nothing(cx: &mut TestAppContext) {
        let _lock = crate::platform::motion_switch_lock();
        let newer = format!("v{}", Version::new(current_major(), 99, 0));
        let (c, fake) = center(&[(RELEASES_URL, Reply::Body(list(&newer)))], Platform::Deb);
        start_test(cx, c);
        cx.update(|cx| check(cx, true));
        cx.run_until_parked();
        cx.update(install_now);
        match phase(cx) {
            Phase::Command(_, command) => {
                assert_eq!(command, "sudo apt install ./und-linux-x64.deb", "{command}")
            }
            other => panic!("{other:?}"),
        }
        assert_eq!(fake.asked(), [RELEASES_URL]);
    }

    #[gpui::test]
    fn the_automatic_install_is_off_unless_chosen(cx: &mut TestAppContext) {
        let _lock = crate::platform::motion_switch_lock();
        let newer = format!("v{}", Version::new(current_major(), 99, 0));
        let (c, _) = center(
            &[(RELEASES_URL, Reply::Body(list(&newer)))],
            Platform::Windows,
        );
        start_test(cx, c);
        cx.update(|cx| check(cx, false));
        cx.run_until_parked();
        assert!(
            matches!(phase(cx), Phase::Available(_)),
            "it asks first by default"
        );
    }

    fn busy_flag(initial: bool) -> (Arc<std::sync::atomic::AtomicBool>, BusyCheck) {
        let flag = Arc::new(std::sync::atomic::AtomicBool::new(initial));
        let reader = flag.clone();
        let check: BusyCheck = Arc::new(move || reader.load(std::sync::atomic::Ordering::SeqCst));
        (flag, check)
    }

    #[gpui::test]
    fn updates_wait_when_busy(cx: &mut TestAppContext) {
        let _lock = crate::platform::motion_switch_lock();
        let (_working, busy_check) = busy_flag(true);
        let newer = format!("v{}", Version::new(current_major(), 99, 0));
        let (c, fake) = center(
            &[(RELEASES_URL, Reply::Body(list(&newer)))],
            Platform::Mac {
                bundle: std::path::PathBuf::from("/Applications/und.app"),
            },
        );
        let c = c.with_busy(busy_check);
        cx.update(|cx| {
            let settings = crate::theme::AppSettings {
                auto_install_updates: true,
                ..crate::theme::AppSettings::default()
            };
            cx.set_global(ThemeStore::new(
                settings,
                crate::theme::ThemeMode::Dark,
                false,
            ));
            cx.set_global(c);
        });
        cx.update(|cx| check(cx, false));
        cx.run_until_parked();
        assert!(
            matches!(phase(cx), Phase::Available(_)),
            "auto-install defers while busy: {:?}",
            phase(cx)
        );
        assert!(
            cx.update(|cx| cx.global::<UpdateCenter>().pending_auto_install()),
            "deferred auto-install records pending state"
        );
        cx.update(install_now);
        assert!(
            !cx.update(|cx| cx.global::<UpdateCenter>().pending_auto_install()),
            "manual install_now clears pending state"
        );
        assert_eq!(
            phase(cx),
            Phase::InstallFailed(UpdateError::Busy.sentence())
        );
        assert_eq!(
            fake.asked(),
            [RELEASES_URL],
            "nothing is downloaded while busy"
        );
    }

    #[gpui::test]
    fn check_stores_sorted_releases_and_merges_changelog(cx: &mut TestAppContext) {
        let _lock = crate::platform::motion_switch_lock();
        let newer_ver = Version::new(current_major(), 99, 0);
        let pre_ver = Version::parse(&format!("{}.100.0-rc.1", current_major())).unwrap();
        let body = serde_json::to_vec(&serde_json::json!([
            {
                "tag_name": "v0.2.4",
                "draft": false,
                "prerelease": false,
                "body": "## What's new\n- Short note",
                "html_url": "https://github.com/bayshores/und/releases/tag/v0.2.4",
                "assets": []
            },
            {
                "tag_name": format!("v{pre_ver}"),
                "draft": false,
                "prerelease": true,
                "body": "## What's new\n- Preview release",
                "html_url": format!("https://github.com/bayshores/und/releases/tag/v{pre_ver}"),
                "assets": []
            },
            {
                "tag_name": format!("v{newer_ver}"),
                "draft": false,
                "prerelease": false,
                "body": "## What's new\n- Live changelog entry",
                "html_url": format!("https://github.com/bayshores/und/releases/tag/v{newer_ver}"),
                "assets": []
            }
        ]))
        .unwrap();
        let (c, _) = center(&[(RELEASES_URL, Reply::Body(body))], Platform::Windows);
        start_test(cx, c);

        cx.update(|cx| check(cx, true));
        cx.run_until_parked();

        let stored_tags: Vec<String> = cx.update(|cx| {
            cx.global::<UpdateCenter>()
                .releases
                .iter()
                .map(|r| r.tag.clone())
                .collect()
        });
        assert_eq!(
            stored_tags,
            [
                format!("v{pre_ver}"),
                format!("v{newer_ver}"),
                "v0.2.4".to_string()
            ]
        );

        let stable = cx.update(|cx| cx.global::<UpdateCenter>().changelog(false));
        assert_eq!(stable[0].version, newer_ver);
        assert_eq!(stable[0].sections[0].items, ["Live changelog entry"]);
        let v024 = stable
            .iter()
            .find(|e| e.version == Version::new(0, 2, 4))
            .unwrap();
        assert_eq!(
            v024.page.as_deref(),
            Some("https://github.com/bayshores/und/releases/tag/v0.2.4")
        );
        assert!(v024.date.is_some());

        let with_pre = cx.update(|cx| cx.global::<UpdateCenter>().changelog(true));
        assert_eq!(with_pre[0].version, pre_ver);
    }

    #[gpui::test]
    fn deferred_auto_install_fires_once_busy_clears_via_retry(cx: &mut TestAppContext) {
        let _lock = crate::platform::motion_switch_lock();
        let (working, busy_check) = busy_flag(true);
        let newer = format!("v{}", Version::new(current_major(), 99, 0));
        let (c, _) = center(
            &[(RELEASES_URL, Reply::Body(list(&newer)))],
            Platform::Mac {
                bundle: std::path::PathBuf::from("/Applications/und.app"),
            },
        );
        let c = c.with_busy(busy_check);
        cx.update(|cx| {
            let settings = crate::theme::AppSettings {
                auto_install_updates: true,
                ..crate::theme::AppSettings::default()
            };
            cx.set_global(ThemeStore::new(
                settings,
                crate::theme::ThemeMode::Dark,
                false,
            ));
            cx.set_global(c);
        });

        cx.update(|cx| check(cx, false));
        cx.run_until_parked();
        assert!(matches!(phase(cx), Phase::Available(_)));
        assert!(cx.update(|cx| cx.global::<UpdateCenter>().pending_auto_install()));

        // While still busy, retry is a quiet no-op.
        cx.update(retry_pending_auto_install);
        cx.run_until_parked();
        assert!(matches!(phase(cx), Phase::Available(_)));
        assert!(cx.update(|cx| cx.global::<UpdateCenter>().pending_auto_install()));

        // Once busy clears, retry triggers install_now immediately.
        working.store(false, std::sync::atomic::Ordering::SeqCst);
        cx.update(retry_pending_auto_install);
        cx.run_until_parked();
        assert!(!cx.update(|cx| cx.global::<UpdateCenter>().pending_auto_install()));
        match phase(cx) {
            Phase::InstallFailed(msg) => {
                assert_ne!(
                    msg,
                    UpdateError::Busy.sentence(),
                    "install should have started instead of failing with Busy"
                );
            }
            other => panic!("expected install attempt after busy cleared, got {other:?}"),
        }
    }

    #[gpui::test]
    fn deferred_auto_install_watcher_retries_after_timer_once_idle(cx: &mut TestAppContext) {
        let _lock = crate::platform::motion_switch_lock();
        let (working, busy_check) = busy_flag(true);
        let newer = format!("v{}", Version::new(current_major(), 99, 0));
        let (c, _) = center(
            &[(RELEASES_URL, Reply::Body(list(&newer)))],
            Platform::Mac {
                bundle: std::path::PathBuf::from("/Applications/und.app"),
            },
        );
        let c = c.with_busy(busy_check);
        cx.update(|cx| {
            let settings = crate::theme::AppSettings {
                auto_install_updates: true,
                ..crate::theme::AppSettings::default()
            };
            cx.set_global(ThemeStore::new(
                settings,
                crate::theme::ThemeMode::Dark,
                false,
            ));
            cx.set_global(c);
        });

        cx.update(|cx| check(cx, false));
        cx.run_until_parked();
        assert!(cx.update(|cx| cx.global::<UpdateCenter>().pending_auto_install()));

        // Still busy after one 15s interval: remains pending.
        cx.executor()
            .advance_clock(std::time::Duration::from_secs(AUTO_INSTALL_RETRY_SECS));
        cx.run_until_parked();
        assert!(matches!(phase(cx), Phase::Available(_)));
        assert!(cx.update(|cx| cx.global::<UpdateCenter>().pending_auto_install()));

        // Busy clears: next 15s watcher tick fires the install automatically.
        working.store(false, std::sync::atomic::Ordering::SeqCst);
        cx.executor()
            .advance_clock(std::time::Duration::from_secs(AUTO_INSTALL_RETRY_SECS));
        cx.run_until_parked();
        assert!(!cx.update(|cx| cx.global::<UpdateCenter>().pending_auto_install()));
        match phase(cx) {
            Phase::InstallFailed(msg) => assert_ne!(msg, UpdateError::Busy.sentence()),
            other => panic!("expected watcher to trigger install, got {other:?}"),
        }
    }

    #[gpui::test]
    fn pending_auto_install_clears_on_not_now_and_disabling_auto_choices(cx: &mut TestAppContext) {
        let _lock = crate::platform::motion_switch_lock();
        let newer = format!("v{}", Version::new(current_major(), 99, 0));

        for action in [0u8, 1, 2] {
            let (_working, busy_check) = busy_flag(true);
            let (c, _) = center(
                &[(RELEASES_URL, Reply::Body(list(&newer)))],
                Platform::Mac {
                    bundle: std::path::PathBuf::from("/Applications/und.app"),
                },
            );
            let c = c.with_busy(busy_check);
            cx.update(|cx| {
                let settings = crate::theme::AppSettings {
                    auto_install_updates: true,
                    ..crate::theme::AppSettings::default()
                };
                cx.set_global(ThemeStore::new(
                    settings,
                    crate::theme::ThemeMode::Dark,
                    false,
                ));
                cx.set_global(c);
            });
            cx.update(|cx| check(cx, false));
            cx.run_until_parked();
            assert!(
                cx.update(|cx| cx.global::<UpdateCenter>().pending_auto_install()),
                "case {action}"
            );

            match action {
                0 => cx.update(not_now),
                1 => cx.update(|cx| choose(cx, super::super::Choice::AutoInstall(false))),
                _ => cx.update(|cx| choose(cx, super::super::Choice::AutoCheck(false))),
            }
            assert!(
                !cx.update(|cx| cx.global::<UpdateCenter>().pending_auto_install()),
                "case {action} should clear pending_auto_install"
            );
        }
    }
}
