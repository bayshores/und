//! Detects, installs, updates, and removes the bundled `und` command line
//! tool from inside the desktop app.
//!
//! Detection and file operations run on a background thread so opening the
//! settings panel never blocks drawing. Everything that touches the OS,
//! `PATH`, or subprocesses sits behind [`CliEnv`], so unit tests and headless
//! UI tests run in isolated temporary folders without touching the user's
//! real `~/.local/bin` or Windows Registry.

use std::collections::HashSet;
use std::ffi::OsString;
use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use gpui::{App, BorrowAppContext, Global};
use semver::Version;

use crate::theme::ThemeStore;

/// Maximum time to wait for `<candidate> --version` before killing it.
const VERSION_TIMEOUT: Duration = Duration::from_secs(2);

/// Maximum bytes read from `<candidate> --version` stdout.
const VERSION_MAX_BYTES: u64 = 1024;

/// Shell snippet shown when `~/.local/bin` is missing from `PATH`.
pub const LOCAL_BIN_PATH_COMMAND: &str = r#"export PATH="$HOME/.local/bin:$PATH""#;

/// Homebrew upgrade command shown when Homebrew owns an older `und`.
pub const HOMEBREW_UPGRADE_COMMAND: &str = "brew upgrade und";

/// Cargo install command shown when Cargo owns an older `und`.
pub const CARGO_UPGRADE_COMMAND: &str = "cargo install und-cli";

/// How the running desktop app was installed, which decides where its bundled
/// `und` binary lives and how `Install` / `Update` / `Remove` work.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AppInstall {
    /// macOS `und.app` bundle: bundled CLI is `<bundle>/Contents/MacOS/und`.
    MacApp {
        bundle: PathBuf,
        bundled_cli: PathBuf,
    },
    /// Linux `.deb`: `apt` installs `/usr/bin/und` beside `/usr/bin/und-gpui`.
    LinuxDeb { bundled_cli: PathBuf },
    /// Linux `.AppImage`: bundled CLI is `$APPDIR/usr/bin/und`.
    LinuxAppImage {
        appdir: PathBuf,
        bundled_cli: PathBuf,
    },
    /// Windows `.msi`: `und.exe` sits beside `und-gpui.exe`.
    WindowsMsi {
        install_dir: PathBuf,
        bundled_cli: PathBuf,
    },
    /// Development checkout or an install without a bundled CLI.
    Unbundled,
}

impl AppInstall {
    /// Detects the install layout of the currently running app.
    pub fn detect() -> Self {
        let exe = std::env::current_exe().unwrap_or_default();
        Self::detect_with(
            std::env::consts::OS,
            &exe,
            std::env::var_os("APPIMAGE"),
            std::env::var_os("APPDIR"),
        )
    }

    /// Detects the install layout from explicit facts (for deterministic tests).
    pub fn detect_with(
        os: &str,
        exe: &Path,
        appimage: Option<OsString>,
        appdir: Option<OsString>,
    ) -> Self {
        match os {
            "macos" => match exe
                .ancestors()
                .find(|path| path.extension().is_some_and(|ext| ext == "app"))
            {
                Some(bundle) => {
                    let bundle = bundle.to_path_buf();
                    let bundled_cli = bundle.join("Contents").join("MacOS").join("und");
                    Self::MacApp {
                        bundle,
                        bundled_cli,
                    }
                }
                None => Self::Unbundled,
            },
            "linux" => {
                if let Some(dir) = appimage_mount_dir(exe, appimage, appdir) {
                    let bundled_cli = dir.join("usr").join("bin").join("und");
                    Self::LinuxAppImage {
                        appdir: dir,
                        bundled_cli,
                    }
                } else if exe.starts_with("/usr") || exe.starts_with("/opt") {
                    let bundled_cli = exe
                        .parent()
                        .unwrap_or_else(|| Path::new("/usr/bin"))
                        .join("und");
                    Self::LinuxDeb { bundled_cli }
                } else {
                    Self::Unbundled
                }
            }
            "windows" => {
                let Some(install_dir) = exe.parent() else {
                    return Self::Unbundled;
                };
                if is_cargo_target_dir(install_dir) {
                    return Self::Unbundled;
                }
                let bundled_cli = install_dir.join("und.exe");
                if bundled_cli.is_file() {
                    Self::WindowsMsi {
                        install_dir: install_dir.to_path_buf(),
                        bundled_cli,
                    }
                } else {
                    Self::Unbundled
                }
            }
            _ => Self::Unbundled,
        }
    }

    /// Whether this desktop app install carries a bundled `und` binary it can
    /// expose via `Install` / `Update`.
    pub fn can_manage(&self) -> bool {
        match self {
            Self::MacApp { bundled_cli, .. }
            | Self::LinuxAppImage { bundled_cli, .. }
            | Self::WindowsMsi { bundled_cli, .. } => bundled_cli.is_file(),
            Self::LinuxDeb { .. } | Self::Unbundled => false,
        }
    }
}

/// Returns the AppImage mount dir (`APPDIR`) when this executable runs from
/// inside it.
fn appimage_mount_dir(
    exe: &Path,
    appimage: Option<OsString>,
    appdir: Option<OsString>,
) -> Option<PathBuf> {
    let (_image, dir) = (PathBuf::from(appimage?), PathBuf::from(appdir?));
    let plain = |path: &Path| {
        path.is_absolute() && !path.components().any(|part| part == Component::ParentDir)
    };
    if !plain(&dir) || !plain(exe) {
        return None;
    }
    if exe.starts_with(&dir) {
        Some(dir)
    } else {
        None
    }
}

fn is_cargo_target_dir(dir: &Path) -> bool {
    let Some(name) = dir.file_name().and_then(|n| n.to_str()) else {
        return false;
    };
    if !matches!(name, "debug" | "release" | "deps") {
        return false;
    }
    dir.ancestors()
        .skip(1)
        .take(3)
        .any(|ancestor| ancestor.file_name().and_then(|n| n.to_str()) == Some("target"))
}

/// Who owns an existing `und` binary found on the computer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CliOwner {
    /// Managed by this desktop app (macOS symlink into `und.app`, Linux `.deb`
    /// `/usr/bin/und`, Linux AppImage copy in `~/.local/bin/und`, or Windows
    /// `.msi` install folder on user `Path`).
    AppManaged,
    /// Installed with Homebrew.
    Homebrew,
    /// Installed with Cargo (`~/.cargo/bin`).
    Cargo,
    /// Genuine `und` installed standalone (e.g. `install.sh` / `install.ps1`).
    Standalone,
    /// An unrelated program named `und` (did not print `und <semver>`).
    Other,
}

/// Details about a discovered `und` binary.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FoundCli {
    pub path: PathBuf,
    pub version: Option<Version>,
    pub owner: CliOwner,
    /// Whether the folder holding `path` is on the user's shell `PATH`.
    pub on_path: bool,
    /// Whether `path` lives inside `~/.local/bin` (so missing `PATH` should
    /// suggest adding `$HOME/.local/bin`).
    pub in_local_bin: bool,
}

/// Action currently running or triggered by a button click.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CliAction {
    Install,
    Update,
    Remove,
}

/// Current state of the command line tool section in settings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CliState {
    Checking,
    Working(CliAction),
    NotInstalled {
        can_install: bool,
    },
    UpToDate {
        found: FoundCli,
        can_remove: bool,
    },
    OutOfDate {
        found: FoundCli,
        installed: Version,
        can_update: bool,
    },
    OtherBinary {
        path: PathBuf,
    },
}

/// Abstraction over OS environment, `PATH`, Windows user `Path`, and running
/// `<candidate> --version` so all detection and mutation logic is testable in
/// temporary folders.
pub trait CliEnv: Send + Sync {
    fn os(&self) -> &str;
    fn home_dir(&self) -> Option<PathBuf>;
    fn cargo_home(&self) -> Option<PathBuf>;
    fn local_app_data(&self) -> Option<PathBuf>;
    fn path_dirs(&self) -> Vec<PathBuf>;
    /// Common install folders searched after `PATH` (e.g. `~/.local/bin`,
    /// `/opt/homebrew/bin`, `/usr/local/bin`, `~/.cargo/bin`).
    fn common_dirs(&self) -> Vec<PathBuf>;
    fn windows_user_path(&self) -> Option<String>;
    fn set_windows_user_path(&self, value: &str) -> Result<(), String>;
    fn run_version(&self, path: &Path) -> Option<String>;

    /// Whether a macOS `.app` bundle is running from a disk image or Gatekeeper
    /// AppTranslocation, where symlinking into the bundle would break later.
    fn is_disk_image_or_translocated(&self, bundle: &Path) -> bool {
        is_mac_dmg_or_translocated_path(bundle)
    }
}

/// Real OS environment implementation.
#[derive(Debug, Default)]
pub struct SystemCliEnv;

impl CliEnv for SystemCliEnv {
    fn os(&self) -> &str {
        std::env::consts::OS
    }

    fn home_dir(&self) -> Option<PathBuf> {
        dirs::home_dir()
    }

    fn cargo_home(&self) -> Option<PathBuf> {
        std::env::var_os("CARGO_HOME")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .or_else(|| self.home_dir().map(|home| home.join(".cargo")))
    }

    fn local_app_data(&self) -> Option<PathBuf> {
        std::env::var_os("LOCALAPPDATA")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .or_else(dirs::data_local_dir)
    }

    fn path_dirs(&self) -> Vec<PathBuf> {
        std::env::var_os("PATH")
            .map(|raw| std::env::split_paths(&raw).collect())
            .unwrap_or_default()
    }

    fn common_dirs(&self) -> Vec<PathBuf> {
        let mut dirs = Vec::new();
        if self.os() == "windows" {
            if let Some(dir) = self
                .local_app_data()
                .map(|dir| dir.join("Programs").join("und"))
            {
                dirs.push(dir);
            }
            if let Some(cargo_bin) = self.cargo_home().map(|dir| dir.join("bin")) {
                dirs.push(cargo_bin);
            }
        } else {
            if let Some(home) = self.home_dir() {
                dirs.push(home.join(".local").join("bin"));
            }
            dirs.push(PathBuf::from("/opt/homebrew/bin"));
            dirs.push(PathBuf::from("/usr/local/bin"));
            if let Some(cargo_bin) = self.cargo_home().map(|dir| dir.join("bin")) {
                dirs.push(cargo_bin);
            }
            if self.os() == "linux" {
                dirs.push(PathBuf::from("/usr/bin"));
            }
        }
        dirs
    }

    fn windows_user_path(&self) -> Option<String> {
        #[cfg(windows)]
        {
            read_windows_user_path_registry()
        }
        #[cfg(not(windows))]
        {
            None
        }
    }

    fn set_windows_user_path(&self, value: &str) -> Result<(), String> {
        #[cfg(windows)]
        {
            write_windows_user_path_registry(value)
        }
        #[cfg(not(windows))]
        {
            let _ = value;
            Err("Windows Path editing is only supported on Windows".to_string())
        }
    }

    fn run_version(&self, path: &Path) -> Option<String> {
        run_version_with_timeout(path, VERSION_TIMEOUT)
    }
}

#[cfg(windows)]
fn powershell_exe() -> PathBuf {
    let root = std::env::var_os("SystemRoot").unwrap_or_else(|| OsString::from(r"C:\Windows"));
    PathBuf::from(root)
        .join("System32")
        .join("WindowsPowerShell")
        .join("v1.0")
        .join("powershell.exe")
}

#[cfg(windows)]
fn read_windows_user_path_registry() -> Option<String> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let output = Command::new(powershell_exe())
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            "[Environment]::GetEnvironmentVariable('Path', 'User')",
        ])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    Some(
        String::from_utf8_lossy(&output.stdout)
            .trim_end_matches(['\r', '\n'])
            .to_string(),
    )
}

#[cfg(windows)]
fn write_windows_user_path_registry(value: &str) -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let status = Command::new(powershell_exe())
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            "[Environment]::SetEnvironmentVariable('Path', $env:UND_USER_PATH, 'User')",
        ])
        .env("UND_USER_PATH", value)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .status()
        .map_err(|err| format!("couldn't update your user PATH ({err})"))?;
    if status.success() {
        Ok(())
    } else {
        Err("couldn't update your user PATH".to_string())
    }
}

/// Runs `<path> --version` and returns stdout if it finishes within `timeout`
/// and exits with status 0. Kills the child if it hangs past `timeout`.
pub fn run_version_with_timeout(path: &Path, timeout: Duration) -> Option<String> {
    let mut cmd = Command::new(path);
    cmd.arg("--version")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let mut child = cmd.spawn().ok()?;
    let stdout = child.stdout.take()?;
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = stdout.take(VERSION_MAX_BYTES).read_to_end(&mut buf);
        let _ = tx.send(buf);
    });

    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    return None;
                }
                std::thread::sleep(Duration::from_millis(15));
            }
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    };

    if !status.success() {
        return None;
    }
    let remaining = deadline.saturating_duration_since(Instant::now());
    let bytes = rx
        .recv_timeout(remaining.max(Duration::from_millis(50)))
        .ok()?;
    String::from_utf8(bytes).ok()
}

/// Parses `und --version` output. Only accepts `und <semver>` so unrelated
/// programs named `und` are never mistaken for our CLI.
pub fn parse_und_version(stdout: &str) -> Option<Version> {
    let first = stdout
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())?;
    let mut parts = first.split_whitespace();
    let name = parts.next()?;
    let version = parts.next()?;
    if name != "und" || parts.next().is_some() {
        return None;
    }
    Version::parse(version).ok()
}

/// Returns true if `bundle` is running from a mounted disk image (`/Volumes/<vol>/und.app`)
/// or macOS Gatekeeper AppTranslocation.
pub fn is_mac_dmg_or_translocated_path(bundle: &Path) -> bool {
    if bundle
        .components()
        .any(|component| component.as_os_str() == "AppTranslocation")
    {
        return true;
    }
    if let Some(parent) = bundle.parent() {
        if parent.parent() == Some(Path::new("/Volumes")) {
            return true;
        }
    }
    bundle.ancestors().any(|ancestor| {
        ancestor.starts_with("/Volumes")
            && ancestor != Path::new("/Volumes")
            && ancestor
                .join("Applications")
                .symlink_metadata()
                .is_ok_and(|meta| meta.file_type().is_symlink())
    })
}

/// Adds `dir` to a semicolon-separated Windows `Path` string if not already
/// present (case-insensitive, ignoring trailing slashes).
pub fn add_windows_path_entry(existing: &str, dir: &str) -> String {
    let needle = normalize_windows_path_entry(dir);
    let mut entries: Vec<&str> = existing
        .split(';')
        .map(str::trim)
        .filter(|entry| !entry.is_empty())
        .collect();
    if entries
        .iter()
        .any(|entry| normalize_windows_path_entry(entry) == needle)
    {
        return entries.join(";");
    }
    entries.push(dir.trim());
    entries.join(";")
}

/// Removes only `dir` from a semicolon-separated Windows `Path` string
/// (case-insensitive, ignoring trailing slashes).
pub fn remove_windows_path_entry(existing: &str, dir: &str) -> String {
    let needle = normalize_windows_path_entry(dir);
    existing
        .split(';')
        .map(str::trim)
        .filter(|entry| !entry.is_empty() && normalize_windows_path_entry(entry) != needle)
        .collect::<Vec<_>>()
        .join(";")
}

/// Checks whether `dir` is present in a semicolon-separated Windows `Path`.
pub fn windows_path_contains(path_value: &str, dir: &str) -> bool {
    let needle = normalize_windows_path_entry(dir);
    path_value
        .split(';')
        .map(str::trim)
        .filter(|entry| !entry.is_empty())
        .any(|entry| normalize_windows_path_entry(entry) == needle)
}

fn normalize_windows_path_entry(entry: &str) -> String {
    entry
        .trim()
        .trim_end_matches(['\\', '/'])
        .to_ascii_lowercase()
}

fn binary_name(os: &str) -> &'static str {
    if os == "windows" {
        "und.exe"
    } else {
        "und"
    }
}

fn local_bin_dir(env: &dyn CliEnv) -> Option<PathBuf> {
    env.home_dir().map(|home| home.join(".local").join("bin"))
}

fn standalone_windows_dir(env: &dyn CliEnv) -> Option<PathBuf> {
    env.local_app_data()
        .map(|dir| dir.join("Programs").join("und"))
}

fn same_path(a: &Path, b: &Path, os: &str) -> bool {
    if os == "windows" {
        normalize_windows_path_entry(&a.to_string_lossy())
            == normalize_windows_path_entry(&b.to_string_lossy())
    } else if a == b {
        true
    } else {
        match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
            (Ok(ca), Ok(cb)) => ca == cb,
            _ => false,
        }
    }
}

fn is_path_in_dir(path: &Path, dir: &Path, os: &str) -> bool {
    if let Some(parent) = path.parent() {
        if same_path(parent, dir, os) {
            return true;
        }
    }
    if os == "windows" {
        let p = normalize_windows_path_entry(&path.to_string_lossy());
        let d = normalize_windows_path_entry(&dir.to_string_lossy());
        p.starts_with(&format!("{d}\\")) || p.starts_with(&format!("{d}/"))
    } else {
        path.starts_with(dir)
            || match (std::fs::canonicalize(path), std::fs::canonicalize(dir)) {
                (Ok(cp), Ok(cd)) => cp.starts_with(cd),
                _ => false,
            }
    }
}

fn looks_like_homebrew(path: &Path) -> bool {
    let lower = path
        .to_string_lossy()
        .replace('\\', "/")
        .to_ascii_lowercase();
    lower.contains("/cellar/und/") || lower.contains("/homebrew/") || lower.contains("/linuxbrew/")
}

fn looks_like_app_bundle_cli(path: &Path) -> bool {
    let parts: Vec<String> = path
        .components()
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect();
    if parts.len() < 4 {
        return false;
    }
    let n = parts.len();
    parts[n - 1] == "und"
        && parts[n - 2] == "MacOS"
        && parts[n - 3] == "Contents"
        && parts[n - 4].ends_with(".app")
}

/// Checks common shell rc files in `home` for an uncommented line that adds
/// `.local/bin` to `PATH`. This avoids false `PATH` warnings on macOS when the
/// app is started from Finder with a minimal process `PATH`.
pub fn shell_rc_has_local_bin(home: &Path) -> bool {
    const RC_FILES: &[&str] = &[
        ".zshrc",
        ".zprofile",
        ".zshenv",
        ".bashrc",
        ".bash_profile",
        ".profile",
        ".config/fish/config.fish",
    ];
    for rel in RC_FILES {
        let path = home.join(rel);
        let Ok(meta) = std::fs::metadata(&path) else {
            continue;
        };
        if !meta.is_file() || meta.len() > 256 * 1024 {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(&path) else {
            continue;
        };
        for line in text.lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() || trimmed.starts_with('#') {
                continue;
            }
            if trimmed.contains(".local/bin")
                && (trimmed.contains("PATH") || trimmed.contains("fish_add_path"))
            {
                return true;
            }
        }
    }
    false
}

/// Checks if `dir` is reachable on the user's shell `PATH`.
pub fn is_dir_on_shell_path(dir: &Path, env: &dyn CliEnv) -> bool {
    let os = env.os();
    if env
        .path_dirs()
        .iter()
        .any(|entry| same_path(entry, dir, os))
    {
        return true;
    }
    if os == "windows" {
        if let Some(user_path) = env.windows_user_path() {
            if windows_path_contains(&user_path, &dir.to_string_lossy()) {
                return true;
            }
        }
        return false;
    }
    if let (Some(home), Some(local_bin)) = (env.home_dir(), local_bin_dir(env)) {
        if same_path(dir, &local_bin, os) && shell_rc_has_local_bin(&home) {
            return true;
        }
    }
    false
}

/// Classifies who owns a candidate binary at `path`. When `is_und_binary` is
/// `false` (failed `und --version` or did not print `und <semver>`), returns
/// [`CliOwner::Other`] so unrelated programs are never overwritten.
pub fn classify_owner(
    path: &Path,
    is_und_binary: bool,
    install: &AppInstall,
    env: &dyn CliEnv,
    cli_managed_by_app: bool,
) -> CliOwner {
    if !is_und_binary {
        return CliOwner::Other;
    }
    let os = env.os();
    let link_target = std::fs::read_link(path).ok();
    let resolved = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());

    if looks_like_homebrew(path)
        || looks_like_homebrew(&resolved)
        || link_target.as_deref().is_some_and(looks_like_homebrew)
    {
        return CliOwner::Homebrew;
    }

    if let Some(cargo_bin) = env.cargo_home().map(|dir| dir.join("bin")) {
        if is_path_in_dir(path, &cargo_bin, os) || is_path_in_dir(&resolved, &cargo_bin, os) {
            return CliOwner::Cargo;
        }
    }

    match install {
        AppInstall::MacApp { bundled_cli, .. } => {
            if same_path(&resolved, bundled_cli, os)
                || link_target.as_deref().is_some_and(|target| {
                    same_path(target, bundled_cli, os) || looks_like_app_bundle_cli(target)
                })
            {
                return CliOwner::AppManaged;
            }
        }
        AppInstall::LinuxDeb { bundled_cli } => {
            if same_path(path, bundled_cli, os) || same_path(&resolved, bundled_cli, os) {
                return CliOwner::AppManaged;
            }
        }
        AppInstall::LinuxAppImage { .. } => {
            if cli_managed_by_app
                && local_bin_dir(env)
                    .is_some_and(|dir| same_path(path, &dir.join(binary_name(os)), os))
                && link_target.is_none()
            {
                return CliOwner::AppManaged;
            }
        }
        AppInstall::WindowsMsi { bundled_cli, .. } => {
            if same_path(path, bundled_cli, os) || same_path(&resolved, bundled_cli, os) {
                return CliOwner::AppManaged;
            }
        }
        AppInstall::Unbundled => {
            if link_target
                .as_deref()
                .is_some_and(looks_like_app_bundle_cli)
            {
                return CliOwner::AppManaged;
            }
        }
    }

    CliOwner::Standalone
}

/// Ordered candidate directories to search: `PATH` first, then Windows user
/// `Path`, then common install folders.
fn search_dirs(env: &dyn CliEnv) -> Vec<PathBuf> {
    let os = env.os();
    let mut dirs = Vec::new();
    let mut seen = HashSet::new();
    let mut push = |dir: PathBuf| {
        if dir.as_os_str().is_empty() {
            return;
        }
        let key = if os == "windows" {
            normalize_windows_path_entry(&dir.to_string_lossy())
        } else {
            dir.to_string_lossy().into_owned()
        };
        if seen.insert(key) {
            dirs.push(dir);
        }
    };

    for dir in env.path_dirs() {
        push(dir);
    }
    if os == "windows" {
        if let Some(user_path) = env.windows_user_path() {
            for entry in user_path
                .split(';')
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                push(PathBuf::from(entry));
            }
        }
    }
    for dir in env.common_dirs() {
        push(dir);
    }
    dirs
}

/// Detects the current CLI status against `install`, `env`, and `current`.
pub fn detect_state(
    install: &AppInstall,
    env: &dyn CliEnv,
    current: &Version,
    cli_managed_by_app: bool,
) -> CliState {
    let os = env.os();
    let bin = binary_name(os);
    let local_bin = local_bin_dir(env);

    for dir in search_dirs(env) {
        let candidate = dir.join(bin);
        let Ok(meta) = std::fs::symlink_metadata(&candidate) else {
            continue;
        };
        // Ignore a dangling symlink that used to point into an old `und.app`:
        // treat it as not installed so clicking Install repairs it cleanly.
        if meta.file_type().is_symlink()
            && !candidate.exists()
            && std::fs::read_link(&candidate)
                .ok()
                .as_deref()
                .is_some_and(looks_like_app_bundle_cli)
        {
            continue;
        }
        if meta.is_dir() {
            continue;
        }
        if !candidate.exists() {
            continue;
        }

        let version = env
            .run_version(&candidate)
            .as_deref()
            .and_then(parse_und_version);
        let owner = classify_owner(
            &candidate,
            version.is_some(),
            install,
            env,
            cli_managed_by_app,
        );
        let Some(installed) = version else {
            return CliState::OtherBinary { path: candidate };
        };

        let on_path = is_dir_on_shell_path(&dir, env);
        let in_local_bin = local_bin
            .as_deref()
            .is_some_and(|lb| same_path(&dir, lb, os));
        let found = FoundCli {
            path: candidate,
            version: Some(installed.clone()),
            owner,
            on_path,
            in_local_bin,
        };

        if installed < *current {
            let can_update = can_update_found(&found, install, env);
            return CliState::OutOfDate {
                found,
                installed,
                can_update,
            };
        }

        let can_remove = can_remove_found(&found, install, env);
        return CliState::UpToDate { found, can_remove };
    }

    CliState::NotInstalled {
        can_install: install.can_manage(),
    }
}

fn can_remove_found(found: &FoundCli, install: &AppInstall, env: &dyn CliEnv) -> bool {
    if found.owner != CliOwner::AppManaged {
        return false;
    }
    match install {
        AppInstall::MacApp { .. } | AppInstall::LinuxAppImage { .. } => local_bin_dir(env)
            .is_some_and(|dir| same_path(&found.path, &dir.join(binary_name(env.os())), env.os())),
        AppInstall::WindowsMsi { .. } => true,
        AppInstall::LinuxDeb { .. } | AppInstall::Unbundled => false,
    }
}

fn can_update_found(found: &FoundCli, install: &AppInstall, env: &dyn CliEnv) -> bool {
    if !install.can_manage() {
        return false;
    }
    match found.owner {
        CliOwner::AppManaged => true,
        CliOwner::Standalone => match install {
            AppInstall::MacApp { .. } | AppInstall::LinuxAppImage { .. } => local_bin_dir(env)
                .is_some_and(|dir| {
                    same_path(&found.path, &dir.join(binary_name(env.os())), env.os())
                }),
            AppInstall::WindowsMsi { .. } => standalone_windows_dir(env)
                .is_some_and(|dir| same_path(&found.path, &dir.join("und.exe"), env.os())),
            AppInstall::LinuxDeb { .. } | AppInstall::Unbundled => false,
        },
        CliOwner::Homebrew | CliOwner::Cargo | CliOwner::Other => false,
    }
}

/// Checks that `dest` is safe to write or overwrite: it must either not exist,
/// be a symlink pointing into an `und.app` bundle, or be a verified `und`
/// binary owned by the app or a standalone install (never Homebrew, Cargo, or
/// an unrelated program).
fn ensure_safe_to_replace(
    dest: &Path,
    install: &AppInstall,
    env: &dyn CliEnv,
    cli_managed_by_app: bool,
) -> Result<(), String> {
    let meta = match std::fs::symlink_metadata(dest) {
        Ok(meta) => meta,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(err) => return Err(format!("couldn't check {} ({err})", dest.display())),
    };
    if meta.is_dir() {
        return Err(format!(
            "a folder already exists at {}, so und left it alone",
            dest.display()
        ));
    }
    if meta.file_type().is_symlink()
        && std::fs::read_link(dest)
            .ok()
            .as_deref()
            .is_some_and(looks_like_app_bundle_cli)
    {
        return Ok(());
    }
    let version = env.run_version(dest).as_deref().and_then(parse_und_version);
    let owner = classify_owner(dest, version.is_some(), install, env, cli_managed_by_app);
    match owner {
        CliOwner::AppManaged | CliOwner::Standalone => Ok(()),
        CliOwner::Homebrew => Err(
            "this copy of und was installed with Homebrew, so run brew upgrade und instead"
                .to_string(),
        ),
        CliOwner::Cargo => Err(
            "this copy of und was installed with Cargo, so run cargo install und-cli instead"
                .to_string(),
        ),
        CliOwner::Other => Err(format!(
            "found another program at {}, so und left it alone",
            dest.display()
        )),
    }
}

fn temp_sibling(dest: &Path) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let name = format!(".und-cli-tmp-{}-{nanos}", std::process::id());
    dest.parent().unwrap_or_else(|| Path::new(".")).join(name)
}

#[cfg(unix)]
fn create_symlink_atomic(target: &Path, dest: &Path) -> Result<(), String> {
    let parent = dest
        .parent()
        .ok_or_else(|| "couldn't find the install folder".to_string())?;
    std::fs::create_dir_all(parent)
        .map_err(|err| format!("couldn't create {} ({err})", parent.display()))?;
    let tmp = temp_sibling(dest);
    std::os::unix::fs::symlink(target, &tmp)
        .map_err(|err| format!("couldn't create the command line link ({err})"))?;
    if let Err(err) = std::fs::rename(&tmp, dest) {
        let _ = std::fs::remove_file(&tmp);
        return Err(format!(
            "couldn't put the command line link in place ({err})"
        ));
    }
    Ok(())
}

#[cfg(not(unix))]
fn create_symlink_atomic(_target: &Path, _dest: &Path) -> Result<(), String> {
    Err("symbolic links are not supported on this system".to_string())
}

fn copy_executable_atomic(src: &Path, dest: &Path) -> Result<(), String> {
    let parent = dest
        .parent()
        .ok_or_else(|| "couldn't find the install folder".to_string())?;
    std::fs::create_dir_all(parent)
        .map_err(|err| format!("couldn't create {} ({err})", parent.display()))?;
    let tmp = temp_sibling(dest);
    std::fs::copy(src, &tmp).map_err(|err| {
        let _ = std::fs::remove_file(&tmp);
        format!("couldn't copy the command line tool ({err})")
    })?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if let Err(err) = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o755)) {
            let _ = std::fs::remove_file(&tmp);
            return Err(format!(
                "couldn't make the command line tool executable ({err})"
            ));
        }
    }
    if let Err(err) = std::fs::rename(&tmp, dest) {
        let _ = std::fs::remove_file(&tmp);
        return Err(format!("couldn't update the command line tool ({err})"));
    }
    Ok(())
}

/// Installs or updates the bundled `und` command line tool safely for the
/// current OS. Returns `Ok(true)` when the app now manages the CLI.
pub fn install_or_update(
    install: &AppInstall,
    env: &dyn CliEnv,
    cli_managed_by_app: bool,
) -> Result<bool, String> {
    match install {
        AppInstall::MacApp {
            bundle,
            bundled_cli,
        } => {
            if env.is_disk_image_or_translocated(bundle) {
                return Err(
                    "move und to Applications first, then install the command line tool"
                        .to_string(),
                );
            }
            if !bundled_cli.is_file() {
                return Err("couldn't find the command line tool inside this app".to_string());
            }
            let dest = local_bin_dir(env)
                .ok_or_else(|| "couldn't find your home folder".to_string())?
                .join("und");
            ensure_safe_to_replace(&dest, install, env, cli_managed_by_app)?;
            create_symlink_atomic(bundled_cli, &dest)?;
            Ok(true)
        }
        AppInstall::LinuxAppImage { bundled_cli, .. } => {
            if !bundled_cli.is_file() {
                return Err("couldn't find the command line tool inside this AppImage".to_string());
            }
            let dest = local_bin_dir(env)
                .ok_or_else(|| "couldn't find your home folder".to_string())?
                .join("und");
            ensure_safe_to_replace(&dest, install, env, cli_managed_by_app)?;
            copy_executable_atomic(bundled_cli, &dest)?;
            Ok(true)
        }
        AppInstall::WindowsMsi {
            install_dir,
            bundled_cli,
        } => {
            if !bundled_cli.is_file() {
                return Err("couldn't find und.exe beside the app".to_string());
            }
            // If an older standalone copy from install.ps1 exists in
            // %LOCALAPPDATA%\Programs\und\und.exe, remove it so it does not
            // shadow the bundled und.exe after updating user Path.
            if let Some(standalone_dir) = standalone_windows_dir(env) {
                if !same_path(&standalone_dir, install_dir, "windows") {
                    let standalone = standalone_dir.join("und.exe");
                    if standalone.is_file()
                        && env
                            .run_version(&standalone)
                            .as_deref()
                            .and_then(parse_und_version)
                            .is_some()
                    {
                        std::fs::remove_file(&standalone).map_err(|_| {
                            "close any running und command first, then try again".to_string()
                        })?;
                    }
                }
            }
            let existing = env.windows_user_path().unwrap_or_default();
            let dir_str = install_dir.to_string_lossy();
            let updated = add_windows_path_entry(&existing, &dir_str);
            env.set_windows_user_path(&updated)?;
            Ok(true)
        }
        AppInstall::LinuxDeb { .. } => Err(
            "this copy of und is managed by apt, so apt installs the command line tool".to_string(),
        ),
        AppInstall::Unbundled => {
            Err("this copy of und does not include the command line tool".to_string())
        }
    }
}

/// Removes an app-managed CLI link, AppImage copy, or Windows user `Path`
/// entry. Never removes Homebrew, Cargo, or unrelated binaries.
pub fn remove_managed(
    install: &AppInstall,
    env: &dyn CliEnv,
    cli_managed_by_app: bool,
) -> Result<(), String> {
    match install {
        AppInstall::MacApp { bundled_cli, .. } => {
            let dest = local_bin_dir(env)
                .ok_or_else(|| "couldn't find your home folder".to_string())?
                .join("und");
            let meta = match std::fs::symlink_metadata(&dest) {
                Ok(meta) => meta,
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(()),
                Err(err) => return Err(format!("couldn't check {} ({err})", dest.display())),
            };
            if !meta.file_type().is_symlink() {
                return Err(
                    "this copy of und is not managed by the desktop app, so und left it alone"
                        .to_string(),
                );
            }
            let target = std::fs::read_link(&dest)
                .map_err(|err| format!("couldn't read the command line link ({err})"))?;
            if same_path(&target, bundled_cli, env.os()) || looks_like_app_bundle_cli(&target) {
                std::fs::remove_file(&dest)
                    .map_err(|err| format!("couldn't remove {} ({err})", dest.display()))?;
                Ok(())
            } else {
                Err(
                    "this copy of und is not managed by the desktop app, so und left it alone"
                        .to_string(),
                )
            }
        }
        AppInstall::LinuxAppImage { .. } => {
            if !cli_managed_by_app {
                return Err(
                    "this copy of und is not managed by the desktop app, so und left it alone"
                        .to_string(),
                );
            }
            let dest = local_bin_dir(env)
                .ok_or_else(|| "couldn't find your home folder".to_string())?
                .join("und");
            let meta = match std::fs::symlink_metadata(&dest) {
                Ok(meta) => meta,
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(()),
                Err(err) => return Err(format!("couldn't check {} ({err})", dest.display())),
            };
            if meta.file_type().is_symlink() || !meta.is_file() {
                return Err(
                    "this copy of und is not managed by the desktop app, so und left it alone"
                        .to_string(),
                );
            }
            if env
                .run_version(&dest)
                .as_deref()
                .and_then(parse_und_version)
                .is_none()
            {
                return Err(format!(
                    "found another program at {}, so und left it alone",
                    dest.display()
                ));
            }
            std::fs::remove_file(&dest)
                .map_err(|err| format!("couldn't remove {} ({err})", dest.display()))?;
            Ok(())
        }
        AppInstall::WindowsMsi { install_dir, .. } => {
            let existing = env.windows_user_path().unwrap_or_default();
            let dir_str = install_dir.to_string_lossy();
            let updated = remove_windows_path_entry(&existing, &dir_str);
            env.set_windows_user_path(&updated)?;
            Ok(())
        }
        AppInstall::LinuxDeb { .. } | AppInstall::Unbundled => {
            Err("this copy of und cannot be removed from here".to_string())
        }
    }
}

/// On Linux AppImage startups (`window_drawn`), silently refreshes
/// `~/.local/bin/und` when the user previously installed it through the app
/// (`cli_managed_by_app == true`) and the running AppImage carries a newer
/// version. Returns `true` if the binary was updated.
pub fn auto_sync_appimage(
    install: &AppInstall,
    env: &dyn CliEnv,
    current: &Version,
    cli_managed_by_app: bool,
) -> bool {
    if !cli_managed_by_app {
        return false;
    }
    let AppInstall::LinuxAppImage { bundled_cli, .. } = install else {
        return false;
    };
    if !bundled_cli.is_file() {
        return false;
    }
    let Some(dest) = local_bin_dir(env).map(|dir| dir.join("und")) else {
        return false;
    };
    let Ok(meta) = std::fs::symlink_metadata(&dest) else {
        return false;
    };
    // Never follow or replace a symlink (could belong to Homebrew or the user).
    if meta.file_type().is_symlink() || !meta.is_file() {
        return false;
    }
    let Some(installed) = env
        .run_version(&dest)
        .as_deref()
        .and_then(parse_und_version)
    else {
        return false;
    };
    if installed >= *current {
        return false;
    }
    copy_executable_atomic(bundled_cli, &dest).is_ok()
}

/// Global GPUI state for the in-app CLI manager.
pub struct CliToolCenter {
    pub state: CliState,
    pub current: Version,
    pub error: Option<String>,
    install: AppInstall,
    env: Arc<dyn CliEnv>,
}

impl Global for CliToolCenter {}

impl CliToolCenter {
    /// Real system CLI manager.
    pub fn real() -> Self {
        Self::with(
            AppInstall::detect(),
            Arc::new(SystemCliEnv),
            crate::updates::current_version(),
        )
    }

    /// Testable constructor with an explicit install layout, environment, and
    /// running app version.
    pub fn with(install: AppInstall, env: Arc<dyn CliEnv>, current: Version) -> Self {
        Self {
            state: CliState::Checking,
            current,
            error: None,
            install,
            env,
        }
    }

    /// True while a check or install/update/remove is running.
    pub fn working(&self) -> bool {
        matches!(self.state, CliState::Checking | CliState::Working(_))
    }

    /// Plain lowercase status sentence shown on the `command line tool` row.
    pub fn status_line(&self) -> String {
        match &self.state {
            CliState::Checking => "checking the command line tool".to_string(),
            CliState::Working(CliAction::Install) => "installing the command line tool".to_string(),
            CliState::Working(CliAction::Update) => "updating the command line tool".to_string(),
            CliState::Working(CliAction::Remove) => "removing the command line tool".to_string(),
            CliState::NotInstalled { .. } => "the command line tool is not installed".to_string(),
            CliState::UpToDate { .. } => "the command line tool is up to date".to_string(),
            CliState::OutOfDate { installed, .. } => {
                format!(
                    "the command line tool is {installed} and {} is ready",
                    self.current
                )
            }
            CliState::OtherBinary { .. } => {
                "another program on your computer is already named und".to_string()
            }
        }
    }

    /// Primary clickable action button for the current state, if any.
    /// Returns `(element_id, sentence_case_label, action)`.
    pub fn primary_action(&self) -> Option<(&'static str, &'static str, CliAction)> {
        match &self.state {
            CliState::NotInstalled { can_install: true } => {
                Some(("cli-tool-install", "Install", CliAction::Install))
            }
            CliState::UpToDate {
                can_remove: true, ..
            } => Some(("cli-tool-remove", "Remove", CliAction::Remove)),
            CliState::OutOfDate {
                can_update: true, ..
            } => Some(("cli-tool-update", "Update", CliAction::Update)),
            _ => None,
        }
    }

    /// Plain lowercase instruction and monospace terminal command to show with
    /// a clickable `Copy` button, when applicable.
    pub fn command_hint(&self) -> Option<(&'static str, &'static str)> {
        match &self.state {
            CliState::OutOfDate { found, .. } => match found.owner {
                CliOwner::Homebrew => Some((
                    "this copy of und was installed with Homebrew, so run this in a terminal to update",
                    HOMEBREW_UPGRADE_COMMAND,
                )),
                CliOwner::Cargo => Some((
                    "this copy of und was installed with Cargo, so run this in a terminal to update",
                    CARGO_UPGRADE_COMMAND,
                )),
                _ if !found.on_path && found.in_local_bin => Some((
                    "add this folder to your shell PATH to run und in a terminal",
                    LOCAL_BIN_PATH_COMMAND,
                )),
                _ => None,
            },
            CliState::UpToDate { found, .. } if !found.on_path && found.in_local_bin => Some((
                "add this folder to your shell PATH to run und in a terminal",
                LOCAL_BIN_PATH_COMMAND,
            )),
            _ => None,
        }
    }

    /// Plain lowercase note for states that have no action button or command.
    pub fn note(&self) -> Option<String> {
        match &self.state {
            CliState::OtherBinary { path } => Some(format!(
                "found another program at {}, so und left it alone",
                path.display()
            )),
            CliState::NotInstalled { can_install: false } => {
                Some("this copy of und does not include the command line tool".to_string())
            }
            CliState::OutOfDate {
                found,
                can_update: false,
                ..
            } if !matches!(found.owner, CliOwner::Homebrew | CliOwner::Cargo) => {
                match &self.install {
                    AppInstall::LinuxDeb { .. } => Some(
                        "this copy of und was installed with apt, so update the app package to update it"
                            .to_string(),
                    ),
                    _ => Some(
                        "this copy of und does not include the command line tool".to_string(),
                    ),
                }
            }
            _ => None,
        }
    }
}

/// Registers [`CliToolCenter`] on app startup and starts the initial
/// background check.
pub fn start(cx: &mut App) {
    cx.set_global(CliToolCenter::real());
    refresh(cx);
}

/// Refreshes the detected CLI state on a background thread. No-op if a
/// mutating action is already in progress.
pub fn refresh(cx: &mut App) {
    let Some(center) = cx.try_global::<CliToolCenter>() else {
        return;
    };
    if matches!(center.state, CliState::Working(_)) {
        return;
    }
    let install = center.install.clone();
    let env = center.env.clone();
    let current = center.current.clone();
    let cli_managed = cx
        .try_global::<ThemeStore>()
        .is_some_and(|store| store.settings.cli_managed_by_app);
    cx.spawn(async move |cx| {
        let next = cx
            .background_executor()
            .spawn(async move { detect_state(&install, env.as_ref(), &current, cli_managed) })
            .await;
        let _ = cx.update(|cx| {
            if cx.has_global::<CliToolCenter>() {
                cx.update_global::<CliToolCenter, _>(|center, _| {
                    if !matches!(center.state, CliState::Working(_)) {
                        center.state = next;
                    }
                });
                cx.refresh_windows();
            }
        });
    })
    .detach();
}

/// Runs Linux AppImage startup auto-sync off the main thread (called from
/// `updates::center::window_drawn`).
pub fn auto_sync_if_needed(cx: &mut App) {
    let Some(center) = cx.try_global::<CliToolCenter>() else {
        return;
    };
    let cli_managed = cx
        .try_global::<ThemeStore>()
        .is_some_and(|store| store.settings.cli_managed_by_app);
    if !cli_managed {
        return;
    }
    let install = center.install.clone();
    if !matches!(install, AppInstall::LinuxAppImage { .. }) {
        return;
    }
    let env = center.env.clone();
    let current = center.current.clone();
    cx.spawn(async move |cx| {
        let updated = cx
            .background_executor()
            .spawn(async move { auto_sync_appimage(&install, env.as_ref(), &current, cli_managed) })
            .await;
        if updated {
            let _ = cx.update(refresh);
        }
    })
    .detach();
}

/// Runs `Install`, `Update`, or `Remove` on a background thread, updates
/// `AppSettings::cli_managed_by_app`, and refreshes `CliToolCenter`.
pub fn run_action(cx: &mut App, action: CliAction) {
    let Some(center) = cx.try_global::<CliToolCenter>() else {
        return;
    };
    if matches!(center.state, CliState::Working(_)) {
        return;
    }
    let install = center.install.clone();
    let env = center.env.clone();
    let current = center.current.clone();
    let cli_managed = cx
        .try_global::<ThemeStore>()
        .is_some_and(|store| store.settings.cli_managed_by_app);

    cx.update_global::<CliToolCenter, _>(|center, _| {
        center.state = CliState::Working(action);
        center.error = None;
    });
    cx.refresh_windows();

    cx.spawn(async move |cx| {
        let (result, managed_after) = cx
            .background_executor()
            .spawn(async move {
                let res = match action {
                    CliAction::Install | CliAction::Update => {
                        install_or_update(&install, env.as_ref(), cli_managed)
                    }
                    CliAction::Remove => {
                        remove_managed(&install, env.as_ref(), cli_managed).map(|()| false)
                    }
                };
                let managed_after = match &res {
                    Ok(managed) => *managed,
                    Err(_) => cli_managed,
                };
                let next_state = detect_state(&install, env.as_ref(), &current, managed_after);
                (res.map(|_| ()), (managed_after, next_state))
            })
            .await;

        let _ = cx.update(|cx| {
            let (managed_after, next_state) = managed_after;
            if result.is_ok() && cx.has_global::<ThemeStore>() {
                cx.update_global::<ThemeStore, _>(|store, _| {
                    store.set_cli_managed_by_app(managed_after);
                });
            }
            if cx.has_global::<CliToolCenter>() {
                cx.update_global::<CliToolCenter, _>(|center, _| {
                    center.state = next_state;
                    center.error = result.err();
                });
                cx.refresh_windows();
            }
        });
    })
    .detach();
}

#[cfg(test)]
pub(crate) mod test_support {
    use std::collections::HashMap;
    use std::sync::Mutex;

    use super::*;

    /// Isolated in-memory [`CliEnv`] backed by a temporary directory.
    /// Never reads or mutates the real `~/.local/bin` or Windows Registry.
    pub struct FakeCliEnv {
        pub os: String,
        pub home: PathBuf,
        pub cargo_home: PathBuf,
        pub local_app_data: PathBuf,
        pub path_dirs: Vec<PathBuf>,
        pub extra_common_dirs: Vec<PathBuf>,
        pub windows_user_path: Mutex<String>,
        pub versions: Mutex<HashMap<PathBuf, Option<String>>>,
        pub force_dmg_or_translocated: bool,
    }

    impl FakeCliEnv {
        pub fn new(os: &str, root: &Path) -> Self {
            let home = root.join("home");
            let cargo_home = home.join(".cargo");
            let local_app_data = root.join("localappdata");
            std::fs::create_dir_all(&home).unwrap();
            std::fs::create_dir_all(&local_app_data).unwrap();
            Self {
                os: os.to_string(),
                home,
                cargo_home,
                local_app_data,
                path_dirs: Vec::new(),
                extra_common_dirs: Vec::new(),
                windows_user_path: Mutex::new(String::new()),
                versions: Mutex::new(HashMap::new()),
                force_dmg_or_translocated: false,
            }
        }

        pub fn set_version(&self, path: impl Into<PathBuf>, output: Option<&str>) {
            let p = path.into();
            let canonical = std::fs::canonicalize(&p).unwrap_or_else(|_| p.clone());
            let mut map = self.versions.lock().unwrap();
            map.insert(p, output.map(str::to_string));
            map.insert(canonical, output.map(str::to_string));
        }

        pub fn user_path(&self) -> String {
            self.windows_user_path.lock().unwrap().clone()
        }
    }

    impl CliEnv for FakeCliEnv {
        fn os(&self) -> &str {
            &self.os
        }

        fn home_dir(&self) -> Option<PathBuf> {
            Some(self.home.clone())
        }

        fn cargo_home(&self) -> Option<PathBuf> {
            Some(self.cargo_home.clone())
        }

        fn local_app_data(&self) -> Option<PathBuf> {
            Some(self.local_app_data.clone())
        }

        fn path_dirs(&self) -> Vec<PathBuf> {
            self.path_dirs.clone()
        }

        fn common_dirs(&self) -> Vec<PathBuf> {
            let mut dirs = Vec::new();
            if self.os == "windows" {
                dirs.push(self.local_app_data.join("Programs").join("und"));
                dirs.push(self.cargo_home.join("bin"));
            } else {
                dirs.push(self.home.join(".local").join("bin"));
                dirs.push(self.cargo_home.join("bin"));
            }
            dirs.extend(self.extra_common_dirs.iter().cloned());
            dirs
        }

        fn windows_user_path(&self) -> Option<String> {
            Some(self.windows_user_path.lock().unwrap().clone())
        }

        fn set_windows_user_path(&self, value: &str) -> Result<(), String> {
            *self.windows_user_path.lock().unwrap() = value.to_string();
            Ok(())
        }

        fn run_version(&self, path: &Path) -> Option<String> {
            let map = self.versions.lock().unwrap();
            if let Some(reply) = map.get(path) {
                return reply.clone();
            }
            if let Ok(canon) = std::fs::canonicalize(path) {
                if let Some(reply) = map.get(&canon) {
                    return reply.clone();
                }
            }
            // Fall back to reading a fake version string written into the test file.
            std::fs::read_to_string(path).ok()
        }

        fn is_disk_image_or_translocated(&self, bundle: &Path) -> bool {
            self.force_dmg_or_translocated || is_mac_dmg_or_translocated_path(bundle)
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU64, Ordering};

    use super::test_support::FakeCliEnv;
    use super::*;

    static NEXT_ID: AtomicU64 = AtomicU64::new(0);

    struct TempRoot(PathBuf);

    impl TempRoot {
        fn new(name: &str) -> Self {
            let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
            let dir = std::env::temp_dir()
                .join(format!("und-cli-tool-{name}-{}-{id}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }

        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for TempRoot {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn write_fake_bin(path: &Path, version_output: &str) {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).unwrap();
        }
        std::fs::write(path, version_output).unwrap();
    }

    #[test]
    fn parse_und_version_accepts_only_exact_und_semver() {
        assert_eq!(
            parse_und_version("und 0.2.2\n"),
            Some(Version::new(0, 2, 2))
        );
        assert_eq!(
            parse_und_version("  und 0.3.0-rc.1  \r\n"),
            Some(Version::parse("0.3.0-rc.1").unwrap())
        );
        assert_eq!(parse_und_version("other 0.2.2\n"), None);
        assert_eq!(parse_und_version("und-cli 0.2.2\n"), None);
        assert_eq!(parse_und_version("und 0.2.2 extra\n"), None);
        assert_eq!(parse_und_version("und notaversion\n"), None);
        assert_eq!(parse_und_version(""), None);
    }

    #[test]
    fn mac_dmg_and_translocation_paths_are_rejected() {
        assert!(is_mac_dmg_or_translocated_path(Path::new(
            "/Volumes/und/und.app"
        )));
        assert!(is_mac_dmg_or_translocated_path(Path::new(
            "/Volumes/und 0.2.2/und.app"
        )));
        assert!(is_mac_dmg_or_translocated_path(Path::new(
            "/private/var/folders/ab/cd/T/AppTranslocation/1234/d/und.app"
        )));
        assert!(!is_mac_dmg_or_translocated_path(Path::new(
            "/Applications/und.app"
        )));
        assert!(!is_mac_dmg_or_translocated_path(Path::new(
            "/Users/alex/Applications/und.app"
        )));
        assert!(!is_mac_dmg_or_translocated_path(Path::new(
            "/Volumes/ExternalDrive/Applications/und.app"
        )));
    }

    #[cfg(unix)]
    #[test]
    fn mac_install_creates_symlink_and_refuses_dmg_or_translocation() {
        let root = TempRoot::new("mac-install");
        let bundle = root.path().join("Applications/und.app");
        let bundled_cli = bundle.join("Contents/MacOS/und");
        write_fake_bin(&bundled_cli, "und 0.2.2\n");

        let install = AppInstall::MacApp {
            bundle: bundle.clone(),
            bundled_cli: bundled_cli.clone(),
        };

        // Refuses when running from a disk image / AppTranslocation.
        let mut dmg_env = FakeCliEnv::new("macos", root.path());
        dmg_env.force_dmg_or_translocated = true;
        let err = install_or_update(&install, &dmg_env, false).unwrap_err();
        assert!(err.contains("move und to Applications"), "{err}");
        assert!(!dmg_env.home.join(".local/bin/und").exists());

        // Succeeds from Applications and creates symlink in ~/.local/bin/und.
        let env = FakeCliEnv::new("macos", root.path());
        let managed = install_or_update(&install, &env, false).unwrap();
        assert!(managed);

        let dest = env.home.join(".local/bin/und");
        assert_eq!(std::fs::read_link(&dest).unwrap(), bundled_cli);

        // Detection sees UpToDate, AppManaged, removable, and warns PATH is missing.
        let current = Version::new(0, 2, 2);
        let state = detect_state(&install, &env, &current, true);
        match &state {
            CliState::UpToDate { found, can_remove } => {
                assert_eq!(found.owner, CliOwner::AppManaged);
                assert!(*can_remove);
                assert!(!found.on_path, "~/.local/bin is not on PATH yet");
                assert!(found.in_local_bin);
            }
            other => panic!("expected UpToDate, got {other:?}"),
        }

        // Remove deletes only the app-managed symlink.
        remove_managed(&install, &env, true).unwrap();
        assert!(std::fs::symlink_metadata(&dest).is_err());
        assert!(bundled_cli.is_file(), "bundled binary inside app stays");
    }

    #[cfg(unix)]
    #[test]
    fn path_hint_disappears_when_local_bin_is_on_path_or_in_zshrc() {
        let root = TempRoot::new("path-hint");
        let bundle = root.path().join("Applications/und.app");
        let bundled_cli = bundle.join("Contents/MacOS/und");
        write_fake_bin(&bundled_cli, "und 0.2.2\n");
        let install = AppInstall::MacApp {
            bundle,
            bundled_cli,
        };
        let current = Version::new(0, 2, 2);

        let env = FakeCliEnv::new("macos", root.path());
        install_or_update(&install, &env, false).unwrap();

        // Not on PATH and no shell rc line -> shows PATH hint.
        let mut center = CliToolCenter::with(
            install.clone(),
            Arc::new(FakeCliEnv::new("macos", root.path())),
            current.clone(),
        );
        center.state = detect_state(&install, &env, &current, true);
        let hint = center.command_hint().expect("should show PATH hint");
        assert_eq!(hint.1, LOCAL_BIN_PATH_COMMAND);

        // Commented-out line in .zshrc does not count.
        std::fs::write(
            env.home.join(".zshrc"),
            "# export PATH=\"$HOME/.local/bin:$PATH\"\n",
        )
        .unwrap();
        center.state = detect_state(&install, &env, &current, true);
        assert!(center.command_hint().is_some());

        // Real export in .zshrc suppresses the hint.
        std::fs::write(
            env.home.join(".zshrc"),
            "export PATH=\"$HOME/.local/bin:$PATH\"\n",
        )
        .unwrap();
        center.state = detect_state(&install, &env, &current, true);
        assert!(center.command_hint().is_none());
    }

    #[cfg(unix)]
    #[test]
    fn homebrew_cargo_and_unrelated_binaries_are_never_overwritten() {
        let root = TempRoot::new("protection");
        let bundle = root.path().join("Applications/und.app");
        let bundled_cli = bundle.join("Contents/MacOS/und");
        write_fake_bin(&bundled_cli, "und 0.2.2\n");
        let install = AppInstall::MacApp {
            bundle,
            bundled_cli,
        };
        let current = Version::new(0, 2, 2);

        // 1. Homebrew older copy -> OutOfDate, cannot auto-update, shows brew upgrade und.
        let brew_dir = root.path().join("opt/homebrew/bin");
        let brew_bin = brew_dir.join("und");
        write_fake_bin(&brew_bin, "und 0.2.1\n");
        let mut brew_env = FakeCliEnv::new("macos", root.path());
        brew_env.path_dirs.push(brew_dir.clone());
        let state = detect_state(&install, &brew_env, &current, false);
        match &state {
            CliState::OutOfDate {
                found,
                installed,
                can_update,
            } => {
                assert_eq!(found.owner, CliOwner::Homebrew);
                assert_eq!(*installed, Version::new(0, 2, 1));
                assert!(!can_update);
            }
            other => panic!("expected OutOfDate Homebrew, got {other:?}"),
        }
        let mut center = CliToolCenter::with(install.clone(), Arc::new(brew_env), current.clone());
        center.state = state;
        assert_eq!(center.command_hint().unwrap().1, HOMEBREW_UPGRADE_COMMAND);

        // 2. Cargo older copy -> OutOfDate, cannot auto-update, shows cargo install und-cli.
        let root_cargo = TempRoot::new("cargo-protection");
        let mut cargo_env = FakeCliEnv::new("macos", root_cargo.path());
        let cargo_bin_dir = cargo_env.cargo_home.join("bin");
        let cargo_bin = cargo_bin_dir.join("und");
        write_fake_bin(&cargo_bin, "und 0.2.1\n");
        cargo_env.path_dirs.push(cargo_bin_dir);
        let state = detect_state(&install, &cargo_env, &current, false);
        match &state {
            CliState::OutOfDate {
                found,
                installed,
                can_update,
            } => {
                assert_eq!(found.owner, CliOwner::Cargo);
                assert_eq!(*installed, Version::new(0, 2, 1));
                assert!(!can_update);
            }
            other => panic!("expected OutOfDate Cargo, got {other:?}"),
        }
        let mut center = CliToolCenter::with(install.clone(), Arc::new(cargo_env), current.clone());
        center.state = state;
        assert_eq!(center.command_hint().unwrap().1, CARGO_UPGRADE_COMMAND);

        // 3. Unrelated binary at ~/.local/bin/und -> OtherBinary and install refuses to overwrite.
        let root_other = TempRoot::new("other-protection");
        let other_env = FakeCliEnv::new("macos", root_other.path());
        let foreign = other_env.home.join(".local/bin/und");
        write_fake_bin(&foreign, "some-other-tool 4.1.0\n");
        let state = detect_state(&install, &other_env, &current, false);
        assert!(matches!(state, CliState::OtherBinary { .. }), "{state:?}");
        let err = install_or_update(&install, &other_env, false).unwrap_err();
        assert!(err.contains("found another program"), "{err}");
        assert_eq!(
            std::fs::read_to_string(&foreign).unwrap(),
            "some-other-tool 4.1.0\n"
        );

        // 4. Candidate whose --version fails/times out (returns None) is also classified as Other.
        let timeout_env = FakeCliEnv::new("macos", root_other.path());
        timeout_env.set_version(&foreign, None);
        assert_eq!(
            classify_owner(&foreign, false, &install, &timeout_env, false),
            CliOwner::Other
        );
        assert!(matches!(
            detect_state(&install, &timeout_env, &current, false),
            CliState::OtherBinary { .. }
        ));
    }

    #[cfg(unix)]
    #[test]
    fn appimage_copy_and_startup_auto_sync_updates_only_managed_copies() {
        let root = TempRoot::new("appimage-sync");
        let appdir = root.path().join(".mount_und_v1");
        let bundled_v1 = appdir.join("usr/bin/und");
        write_fake_bin(&bundled_v1, "und 0.2.1\n");

        let install_v1 = AppInstall::LinuxAppImage {
            appdir: appdir.clone(),
            bundled_cli: bundled_v1,
        };
        let mut env = FakeCliEnv::new("linux", root.path());
        let local_bin = env.home.join(".local/bin");
        env.path_dirs.push(local_bin.clone());

        // Install v0.2.1 from AppImage -> copied to ~/.local/bin/und.
        let managed = install_or_update(&install_v1, &env, false).unwrap();
        assert!(managed);
        let installed_bin = local_bin.join("und");
        assert!(!std::fs::symlink_metadata(&installed_bin)
            .unwrap()
            .file_type()
            .is_symlink());
        assert_eq!(
            std::fs::read_to_string(&installed_bin).unwrap(),
            "und 0.2.1\n"
        );

        // Next launch is a newer AppImage v0.2.2.
        let appdir_v2 = root.path().join(".mount_und_v2");
        let bundled_v2 = appdir_v2.join("usr/bin/und");
        write_fake_bin(&bundled_v2, "und 0.2.2\n");
        let install_v2 = AppInstall::LinuxAppImage {
            appdir: appdir_v2,
            bundled_cli: bundled_v2,
        };
        let v2 = Version::new(0, 2, 2);

        // When cli_managed_by_app is false, auto-sync does nothing.
        assert!(!auto_sync_appimage(&install_v2, &env, &v2, false));
        assert_eq!(
            std::fs::read_to_string(&installed_bin).unwrap(),
            "und 0.2.1\n"
        );

        // When cli_managed_by_app is true, auto-sync refreshes ~/.local/bin/und to v0.2.2.
        assert!(auto_sync_appimage(&install_v2, &env, &v2, true));
        assert_eq!(
            std::fs::read_to_string(&installed_bin).unwrap(),
            "und 0.2.2\n"
        );

        // Running auto-sync again when already up to date is a no-op.
        assert!(!auto_sync_appimage(&install_v2, &env, &v2, true));

        // Detection now reports UpToDate and removable.
        let state = detect_state(&install_v2, &env, &v2, true);
        assert!(matches!(
            state,
            CliState::UpToDate {
                can_remove: true,
                ..
            }
        ));

        // Removing deletes the AppImage copy cleanly.
        remove_managed(&install_v2, &env, true).unwrap();
        assert!(!installed_bin.exists());
    }

    #[test]
    fn linux_deb_detects_package_managed_without_remove_button() {
        let root = TempRoot::new("linux-deb");
        let deb_bin_dir = root.path().join("usr/bin");
        let deb_bin = deb_bin_dir.join("und");
        write_fake_bin(&deb_bin, "und 0.2.2\n");

        let install = AppInstall::LinuxDeb {
            bundled_cli: deb_bin,
        };
        let mut env = FakeCliEnv::new("linux", root.path());
        env.path_dirs.push(deb_bin_dir);

        let state = detect_state(&install, &env, &Version::new(0, 2, 2), false);
        match state {
            CliState::UpToDate { found, can_remove } => {
                assert_eq!(found.owner, CliOwner::AppManaged);
                assert!(found.on_path);
                assert!(!can_remove, ".deb binary is owned by apt");
            }
            other => panic!("expected UpToDate .deb, got {other:?}"),
        }
    }

    #[test]
    fn windows_msi_adds_and_removes_only_its_own_user_path_entry() {
        let root = TempRoot::new("windows-msi");
        let install_dir = root.path().join("Program Files/und");
        let bundled_cli = install_dir.join("und.exe");
        write_fake_bin(&bundled_cli, "und 0.2.2\n");

        let install = AppInstall::WindowsMsi {
            install_dir: install_dir.clone(),
            bundled_cli: bundled_cli.clone(),
        };
        let env = FakeCliEnv::new("windows", root.path());
        *env.windows_user_path.lock().unwrap() = r"C:\Tools;C:\Users\Alex\bin".to_string();
        let current = Version::new(0, 2, 2);

        // Initially NotInstalled because install_dir is not on Path yet.
        assert_eq!(
            detect_state(&install, &env, &current, false),
            CliState::NotInstalled { can_install: true }
        );

        // Install adds install_dir to user Path without losing existing entries.
        assert!(install_or_update(&install, &env, false).unwrap());
        let after_install = env.user_path();
        assert!(after_install.starts_with(r"C:\Tools;C:\Users\Alex\bin;"));
        assert!(windows_path_contains(
            &after_install,
            &install_dir.to_string_lossy()
        ));

        // Detection now finds und.exe via user Path as UpToDate + removable.
        let state = detect_state(&install, &env, &current, true);
        assert!(matches!(
            state,
            CliState::UpToDate {
                found: FoundCli {
                    owner: CliOwner::AppManaged,
                    on_path: true,
                    ..
                },
                can_remove: true,
            }
        ));

        // Remove removes ONLY install_dir from user Path, keeping other entries and und.exe intact.
        remove_managed(&install, &env, true).unwrap();
        assert_eq!(env.user_path(), r"C:\Tools;C:\Users\Alex\bin");
        assert!(
            bundled_cli.is_file(),
            "MSI binary stays beside und-gpui.exe"
        );
    }

    #[test]
    fn windows_path_helpers_are_case_insensitive_and_deduplicate() {
        let added =
            add_windows_path_entry(r"C:\Tools;C:\Program Files\und\", r"c:\program files\und");
        assert_eq!(added, r"C:\Tools;C:\Program Files\und\");

        let removed = remove_windows_path_entry(
            r"C:\Tools;C:\Program Files\und\;D:\Bin",
            r"c:\program files\und",
        );
        assert_eq!(removed, r"C:\Tools;D:\Bin");
    }

    #[cfg(unix)]
    #[test]
    fn real_version_runner_parses_output_and_enforces_timeout() {
        use std::os::unix::fs::PermissionsExt;

        let root = TempRoot::new("runner");
        let good = root.path().join("good-und");
        std::fs::write(&good, "#!/bin/sh\necho 'und 0.2.2'\n").unwrap();
        std::fs::set_permissions(&good, std::fs::Permissions::from_mode(0o755)).unwrap();
        let out = run_version_with_timeout(&good, Duration::from_secs(2)).unwrap();
        assert_eq!(parse_und_version(&out), Some(Version::new(0, 2, 2)));

        let slow = root.path().join("slow-und");
        std::fs::write(&slow, "#!/bin/sh\nsleep 5\necho 'und 0.2.2'\n").unwrap();
        std::fs::set_permissions(&slow, std::fs::Permissions::from_mode(0o755)).unwrap();
        let started = Instant::now();
        assert!(run_version_with_timeout(&slow, Duration::from_millis(120)).is_none());
        assert!(started.elapsed() < Duration::from_secs(2));
    }
}
