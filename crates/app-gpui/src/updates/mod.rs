//! Updates from the app's settings: looking for a newer release of und on
//! GitHub, downloading its file for this computer, checking it, and
//! putting it in place.
//!
//! This code replaces the app, so it is built to refuse first:
//!
//! - Only HTTPS, only `api.github.com/repos/bayshores/und/releases` and the
//!   release files on `github.com`, which GitHub sends from its asset hosts
//!   (`fetch`). Every download has a size limit. Nothing is sent but the
//!   request for the list and the request for the files: no usage data.
//! - The file's sha256 must match the release's `SHA256SUMS` before
//!   anything else reads the file; a file that does not match is deleted
//!   (`verify::check_sum`).
//! - On a Mac, the new app must pass `codesign --verify --deep --strict`
//!   and carry the Team ID of the app that runs (`verify::check_app`).
//! - The new app takes the old one's place in one rename, and the old one
//!   goes only after the new one started (`install`).

pub mod center;
pub mod fetch;
pub mod install;
pub mod release;
pub mod verify;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use semver::Version;

use crate::theme::AppSettings;
use fetch::Downloader;
use install::{How, Launch, Platform};
use release::Release;
use verify::MacTools;

/// Why an update did not happen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpdateError {
    /// An address und may not ask for (the first 80 characters of it).
    Refused(String),
    /// A download longer than its limit.
    TooBig,
    NoNetwork,
    /// GitHub's answer was not what und needs.
    BadAnswer,
    Io(String),
    /// The release has no `SHA256SUMS` line for this file.
    NoChecksum(String),
    /// The file's sha256 is not the one in `SHA256SUMS`.
    BadChecksum(String),
    /// The Apple signature check failed, with what macOS said.
    Signature(String),
    /// The running app has no Team ID to compare with.
    UnsignedHere,
    /// The new app was started and did not come up; the old one is back.
    NotStarted,
    /// The checked file would not open (a disk image with no app in it).
    Unpack(String),
    /// The app lives where it cannot be replaced.
    ReadOnly,
    /// The release has no file for this computer.
    NoFile,
    /// An agent run or a scan is going on.
    Busy,
    Unavailable(String),
}

impl UpdateError {
    /// What the app says, as one plain sentence.
    pub fn sentence(&self) -> String {
        match self {
            UpdateError::Refused(_) => {
                "und would not download from that address, so nothing was installed.".to_string()
            }
            UpdateError::TooBig => {
                "the file was bigger than it should be, so it was deleted and nothing was installed."
                    .to_string()
            }
            UpdateError::NoNetwork => {
                "und could not reach GitHub, so check your internet and try again.".to_string()
            }
            UpdateError::BadAnswer => {
                "GitHub did not answer the way und expected, so try again later.".to_string()
            }
            UpdateError::Io(_) => {
                "und could not write the update to your disk, so nothing was installed."
                    .to_string()
            }
            UpdateError::NoChecksum(_) => {
                "the release has no checksum for this file, so it was not installed.".to_string()
            }
            UpdateError::BadChecksum(_) => {
                "the file did not match its checksum, so it was deleted and never opened."
                    .to_string()
            }
            UpdateError::Signature(_) => {
                "the new app is not signed by the same developer as this one, so it was deleted and not installed."
                    .to_string()
            }
            UpdateError::NotStarted => {
                "the new version did not start, so the old one was put back.".to_string()
            }
            UpdateError::UnsignedHere => {
                "this copy of und is not signed, so und cannot tell if the update is the real one."
                    .to_string()
            }
            UpdateError::Unpack(_) => {
                "the downloaded file would not open, so nothing was installed.".to_string()
            }
            UpdateError::ReadOnly => {
                "this copy of und is somewhere it cannot be changed, so move it to your Applications folder first."
                    .to_string()
            }
            UpdateError::NoFile => {
                "this release has no file for your computer yet.".to_string()
            }
            UpdateError::Busy => {
                "an agent or a scan is working, so und will update when it is done.".to_string()
            }
            UpdateError::Unavailable(why) => format!("{why}."),
        }
    }
}

/// One of the choices in the settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Choice {
    AutoCheck(bool),
    AutoInstall(bool),
    Prereleases(bool),
}

impl Choice {
    pub fn apply(self, settings: &mut AppSettings) {
        match self {
            Choice::AutoCheck(on) => settings.auto_check_updates = on,
            Choice::AutoInstall(on) => settings.auto_install_updates = on,
            Choice::Prereleases(on) => settings.include_prereleases = on,
        }
    }
}

/// The version of the running app.
pub fn current_version() -> Version {
    Version::parse(env!("CARGO_PKG_VERSION")).unwrap_or_else(|_| Version::new(0, 0, 0))
}

const A_DAY: u64 = 24 * 60 * 60;

/// Whether und looks for a newer version by itself now: the choice is on
/// and the last look was a day ago or more (or never).
pub fn due(settings: &AppSettings, now: u64) -> bool {
    settings.auto_check_updates
        && settings
            .last_update_check
            .is_none_or(|last| now.saturating_sub(last) >= A_DAY)
}

/// The full result of looking at GitHub's releases: all parsed releases
/// (newest-first) and the newest release worth offering, if any.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckOutcome {
    pub releases: Vec<Release>,
    pub available: Option<Release>,
}

/// Looks at the list of releases, returning all parsed releases (newest-first)
/// and the newest one newer than `current` that should be offered. A manual
/// look (`honor_not_now` false) shows a version the person said "Not now"
/// to; the automatic one does not.
pub fn check_all(
    downloader: &Downloader,
    current: &Version,
    settings: &AppSettings,
    honor_not_now: bool,
) -> Result<CheckOutcome, UpdateError> {
    let body = downloader.fetch_bytes(fetch::RELEASES_URL, fetch::MAX_LIST)?;
    let mut releases = release::parse_releases(&body).ok_or(UpdateError::BadAnswer)?;
    releases.sort_by(|a, b| b.version.cmp(&a.version));
    let found = release::newest(&releases, current, settings.include_prereleases);
    let available = found.filter(|release| {
        !(honor_not_now
            && settings.skipped_update.as_deref() == Some(release.version.to_string().as_str()))
    });
    Ok(CheckOutcome {
        releases,
        available,
    })
}

/// Looks at the list of releases for one newer than `current`. A manual
/// look (`honor_not_now` false) shows a version the person said "Not now"
/// to; the automatic one does not.
#[allow(dead_code)]
pub fn check(
    downloader: &Downloader,
    current: &Version,
    settings: &AppSettings,
    honor_not_now: bool,
) -> Result<Option<Release>, UpdateError> {
    check_all(downloader, current, settings, honor_not_now).map(|outcome| outcome.available)
}

/// How many agent runs and scans are going on in this program. No
/// update starts while this is more than 0.
static BUSY: AtomicUsize = AtomicUsize::new(0);

/// One run or scan going on. Held while it lasts.
pub struct Busy(());

/// Says that an agent run or a scan starts; the value says when it ends.
pub fn busy() -> Busy {
    BUSY.fetch_add(1, Ordering::SeqCst);
    Busy(())
}

impl Drop for Busy {
    fn drop(&mut self) {
        BUSY.fetch_sub(1, Ordering::SeqCst);
    }
}

/// Whether an agent run or a scan is going on now, in this app or in
/// another `und` process.
pub fn is_busy() -> bool {
    BUSY.load(Ordering::SeqCst) > 0
        || und_core::agents::running_count() > 0
        || und_core::other_process_working()
}

/// Everything an install needs from outside, so tests give their own.
pub struct World<'a> {
    pub downloader: &'a Downloader,
    pub platform: &'a Platform,
    pub mac: &'a dyn MacTools,
    /// Whether an agent run or a scan is going on (`is_busy`).
    pub busy: &'a dyn Fn() -> bool,
    /// Starts a program (`Launch::spawn`).
    pub launch: &'a dyn Fn(&Launch) -> std::io::Result<()>,
    /// Waits for the new app at a place to say it started, with the secret
    /// it was given (`install::wait_for_start`): `true` when it did,
    /// `false` when the patience ran out.
    pub wait_for_start: &'a dyn Fn(&Path, &str) -> bool,
    /// The folder of Windows itself (`%SystemRoot%`).
    pub system_root: &'a Path,
    /// Where the update is downloaded and checked: beside the app, or
    /// (the tests) in a folder given.
    pub staging: &'a dyn Fn(Option<&Path>) -> Result<PathBuf, UpdateError>,
}

/// What an install ended as.
#[derive(Debug, PartialEq, Eq)]
pub enum Done {
    /// The new version was started: this one quits now.
    Restart,
    /// The new version is not installed here: say the command.
    Command(String),
}

/// The folder an update goes next to: the app, or the AppImage.
fn target_of(platform: &Platform) -> Option<&Path> {
    match platform {
        Platform::Mac { bundle } => Some(bundle),
        Platform::AppImage { path } => Some(path),
        _ => None,
    }
}

/// Downloads the file of `release` for this computer into `staging`, and
/// checks it against the release's `SHA256SUMS`. The file is deleted when
/// it fails, and never opened.
pub fn download(
    downloader: &Downloader,
    release: &Release,
    platform: &Platform,
    staging: &Path,
) -> Result<PathBuf, UpdateError> {
    let asset = platform.asset_in(release).ok_or(UpdateError::NoFile)?;
    let name = asset.name.clone();
    let sums_asset = release
        .asset("SHA256SUMS")
        .ok_or_else(|| UpdateError::NoChecksum(name.clone()))?;
    if asset.size == 0 || asset.size > fetch::MAX_FILE {
        return Err(UpdateError::TooBig);
    }
    let sums_text = downloader.fetch_bytes(&sums_asset.url, fetch::MAX_SUMS)?;
    let sums: HashMap<String, String> = verify::parse_sums(&String::from_utf8_lossy(&sums_text));
    if !sums.contains_key(&name) {
        return Err(UpdateError::NoChecksum(name));
    }
    let file = staging.join(&name);
    let written = std::fs::File::create(&file)
        .map_err(|error| UpdateError::Io(error.to_string()))
        .and_then(|mut out| downloader.fetch(&asset.url, asset.size, &mut out));
    if let Err(error) = written {
        let _ = std::fs::remove_file(&file);
        return Err(error);
    }
    verify::check_sum(&file, &name, &sums)?;
    Ok(file)
}

/// The whole install of `release`: nothing happens while an agent or a
/// scan works, and a `.deb` install only gets its command.
pub fn install(world: &World, release: &Release) -> Result<Done, UpdateError> {
    if let How::Command(command) = world.platform.how_for(release) {
        return Ok(Done::Command(command));
    }
    if let How::Unavailable(why) = world.platform.how_for(release) {
        return Err(UpdateError::Unavailable(why));
    }
    if (world.busy)() {
        return Err(UpdateError::Busy);
    }
    let target = target_of(world.platform);
    if let Some(target) = target {
        install::can_replace(target)?;
    }
    let staging = (world.staging)(target)?;
    let result = install_in(world, release, &staging);
    // A failure leaves nothing behind. After a success the new app
    // removes what is left (`install::clean_up_after`) once it runs.
    if result.is_err() {
        let _ = std::fs::remove_dir_all(&staging);
    }
    result
}

fn install_in(world: &World, release: &Release, staging: &Path) -> Result<Done, UpdateError> {
    let file = download(world.downloader, release, world.platform, staging)?;
    // The last look before anything is replaced.
    if (world.busy)() {
        let _ = std::fs::remove_file(&file);
        return Err(UpdateError::Busy);
    }
    let spawn = |launch: &Launch| (world.launch)(launch);
    match world.platform {
        Platform::Mac { bundle } => {
            let app = world
                .mac
                .extract_app(&file, staging)
                .map_err(UpdateError::Unpack)?;
            let _ = std::fs::remove_file(&file);
            // A link named `und.app` in the image is no app.
            let is_folder = std::fs::symlink_metadata(&app).is_ok_and(|meta| meta.is_dir());
            if !is_folder {
                return Err(UpdateError::Unpack("und.app is not a folder".to_string()));
            }
            verify::check_app(world.mac, &app, bundle)?;
            let secret = install::begin_update(bundle)
                .map_err(|error| UpdateError::Io(error.to_string()))?;
            let replaced = install::replace_bundle(bundle, &app)?;
            let started = spawn(&install::open_mac(bundle)).is_ok()
                && (world.wait_for_start)(bundle, &secret);
            if !started {
                // The new app did not come up: the old one is put back.
                let _ = replaced.roll_back();
                install::forget_marks(bundle);
                return Err(UpdateError::NotStarted);
            }
            Ok(Done::Restart)
        }
        Platform::AppImage { path } => {
            let secret =
                install::begin_update(path).map_err(|error| UpdateError::Io(error.to_string()))?;
            let replaced = install::replace_appimage(&file, path)?;
            let launch = Launch {
                program: path.display().to_string(),
                args: Vec::new(),
            };
            if !(spawn(&launch).is_ok() && (world.wait_for_start)(path, &secret)) {
                let _ = replaced.roll_back();
                install::forget_marks(path);
                return Err(UpdateError::NotStarted);
            }
            Ok(Done::Restart)
        }
        Platform::Windows => {
            // `msiexec` is started by itself. The folder it reads the file
            // from is removed by a later start of the app, not by this one,
            // which quits at once (`install::sweep_old_staging`).
            let launch = install::run_msi(world.system_root, &file);
            spawn(&launch).map_err(|error| UpdateError::Io(error.to_string()))?;
            Ok(Done::Restart)
        }
        Platform::Deb | Platform::Other(_) => Err(UpdateError::NoFile),
    }
}

#[cfg(test)]
mod tests;
