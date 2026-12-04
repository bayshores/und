//! Putting a verified update in place: which kind of install this is,
//! which file of a release belongs to it, and how each kind replaces
//! itself.
//!
//! Nothing here is run by the tests on this computer's own apps: the Mac
//! replacement works on any two folders, and the tests give it folders
//! made in a temporary place.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use super::release::{Asset, Release};
use super::UpdateError;

/// What kind of und this is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Platform {
    /// A Mac app: the folder `und.app` that is running.
    Mac {
        bundle: PathBuf,
    },
    Windows,
    /// An AppImage: the file that was started.
    AppImage {
        path: PathBuf,
    },
    /// Installed with apt: und does not replace it.
    Deb,
    /// Not an install und can update, and why, in a few words.
    Other(String),
}

/// What the app can do about an update.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum How {
    /// Download it, check it and put it in place.
    Install,
    /// Say this command, which the person runs.
    Command(String),
    /// Nothing: the reason in one sentence.
    Unavailable(String),
}

impl Platform {
    /// This computer and this running app.
    pub fn detect() -> Platform {
        let exe = std::env::current_exe().unwrap_or_default();
        Self::detect_with(
            std::env::consts::OS,
            std::env::consts::ARCH,
            &exe,
            std::env::var_os("APPIMAGE"),
            std::env::var_os("APPDIR"),
        )
    }

    /// `detect`, with the facts given.
    pub fn detect_with(
        os: &str,
        arch: &str,
        exe: &Path,
        appimage: Option<OsString>,
        appdir: Option<OsString>,
    ) -> Platform {
        match os {
            "macos" => match exe
                .ancestors()
                .find(|path| path.extension().is_some_and(|ext| ext == "app"))
            {
                Some(bundle) => Platform::Mac {
                    bundle: bundle.to_path_buf(),
                },
                None => Platform::Other("this copy of und is not an app".to_string()),
            },
            "windows" if arch == "x86_64" => Platform::Windows,
            "linux" if arch == "x86_64" => {
                let appimage = own_appimage(exe, appimage, appdir);
                match appimage {
                    Some(path) => Platform::AppImage { path },
                    None if exe.starts_with("/usr") || exe.starts_with("/opt") => Platform::Deb,
                    None => Platform::Other(
                        "this copy of und was not installed by a package".to_string(),
                    ),
                }
            }
            _ => Platform::Other("there is no update file for this kind of computer".to_string()),
        }
    }

    /// The names the file of version `version` (no leading `v`) can have
    /// on a release, newest name first. Earlier releases used names with
    /// the version and target in them; newer releases use plain names.
    pub fn asset_names(&self, version: &str) -> Vec<String> {
        match self {
            Platform::Mac { .. } => vec![
                "und-mac.dmg".to_string(),
                format!("und_{version}_universal.dmg"),
            ],
            Platform::Windows => vec![
                "und-windows-x64.msi".to_string(),
                format!("und-gpui_{version}_x64_en-US.msi"),
            ],
            Platform::AppImage { .. } => vec![
                "und-linux-x64.AppImage".to_string(),
                format!("und-gpui_{version}_x86_64.AppImage"),
            ],
            Platform::Deb => vec![
                "und-linux-x64.deb".to_string(),
                format!("und-gpui_{version}_amd64.deb"),
            ],
            Platform::Other(_) => Vec::new(),
        }
    }

    /// Picks this install's file from `release`, trying the plain name
    /// first and falling back to the older name.
    pub fn asset_in<'a>(&self, release: &'a Release) -> Option<&'a Asset> {
        let version = release.version.to_string();
        self.asset_names(&version)
            .into_iter()
            .find_map(|name| release.asset(&name))
    }

    /// Whether und may install an update without asking, when the person
    /// chose that. Only on a Mac, where the new app's signature is checked
    /// against Apple's chain. The release's checksum list comes from the
    /// same place as the file, so on Windows and Linux it shows that the
    /// download is whole, not who made it: those ask first.
    pub fn installs_by_itself(&self) -> bool {
        matches!(self, Platform::Mac { .. })
    }

    /// What the app can do about `release`, using the `.deb` name that
    /// `release` actually carries when falling back to an older release.
    pub fn how_for(&self, release: &Release) -> How {
        match self {
            Platform::Mac { .. } | Platform::Windows | Platform::AppImage { .. } => How::Install,
            Platform::Deb => {
                let name = self
                    .asset_in(release)
                    .map(|asset| asset.name.as_str())
                    .unwrap_or("und-linux-x64.deb");
                How::Command(format!("sudo apt install ./{name}"))
            }
            Platform::Other(why) => How::Unavailable(why.clone()),
        }
    }
}

/// The AppImage this program runs from, if it really is one of ours.
///
/// A program started from inside another AppImage inherits `APPIMAGE`, and
/// the variable can be set by hand, so it is not trusted alone. The file
/// is taken only when this program runs from the folder the AppImage
/// runtime mounted (`APPDIR`, which is `.mount_...` in the temporary
/// folder), the file is a plain file (no link) that starts like an
/// AppImage (`AI` and the number 2 at byte 8), and its name starts with
/// `und`.
fn own_appimage(
    exe: &Path,
    appimage: Option<OsString>,
    appdir: Option<OsString>,
) -> Option<PathBuf> {
    use std::path::Component;
    let (image, appdir) = (PathBuf::from(appimage?), PathBuf::from(appdir?));
    let plain = |path: &Path| {
        path.is_absolute() && !path.components().any(|part| part == Component::ParentDir)
    };
    if !plain(&image) || !plain(&appdir) || !plain(exe) {
        return None;
    }
    // Where the runtime mounts: `/tmp/.mount_XXXXXX`, or in `$TMPDIR`.
    let mounted = appdir
        .file_name()
        .is_some_and(|name| name.to_string_lossy().starts_with(".mount_"))
        && appdir
            .parent()
            .is_some_and(|parent| parent == Path::new("/tmp") || parent == std::env::temp_dir());
    if !mounted || !exe.starts_with(&appdir) {
        return None;
    }
    let named = image
        .file_name()
        .is_some_and(|name| name.to_string_lossy().starts_with("und"));
    let is_file = std::fs::symlink_metadata(&image).is_ok_and(|meta| meta.is_file());
    if !named || !is_file || !has_appimage_magic(&image) {
        return None;
    }
    Some(image)
}

/// An ELF file with `AI\x02` at byte 8: the mark of an AppImage.
fn has_appimage_magic(path: &Path) -> bool {
    use std::io::Read;
    let mut head = [0u8; 11];
    std::fs::File::open(path)
        .and_then(|mut file| file.read_exact(&mut head))
        .is_ok()
        && head[..4] == *b"\x7fELF"
        && head[8..11] == *b"AI\x02"
}

/// A program to start.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Launch {
    pub program: String,
    pub args: Vec<String>,
}

impl Launch {
    /// Starts it, and does not wait for it.
    pub fn spawn(&self) -> std::io::Result<()> {
        std::process::Command::new(&self.program)
            .args(&self.args)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .map(|_| ())
    }
}

/// How to open the Mac app again as a new instance.
pub fn open_mac(bundle: &Path) -> Launch {
    Launch {
        program: "/usr/bin/open".to_string(),
        args: vec!["-n".to_string(), bundle.display().to_string()],
    }
}

/// How to run the downloaded installer on Windows: the system's own
/// `msiexec` by its full path, started by itself (no `cmd.exe` between,
/// which would not wait for it), with the file, a progress window and no
/// restart of the computer. The folder the file came in is removed by the
/// next start of the app (`sweep_old_staging`), when the installer is long
/// done with it.
pub fn run_msi(system_root: &Path, msi: &Path) -> Launch {
    Launch {
        program: system_root
            .join("System32")
            .join("msiexec.exe")
            .display()
            .to_string(),
        args: vec![
            "/i".to_string(),
            msi.display().to_string(),
            "/passive".to_string(),
            "/norestart".to_string(),
        ],
    }
}

/// Removes the folders of earlier updates in `temp` (`.und-update-...`)
/// that were last changed more than `age` ago. The Windows installer
/// runs from one and cannot remove it itself.
pub fn sweep_old_staging(temp: &Path, age: std::time::Duration) {
    let Ok(entries) = std::fs::read_dir(temp) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if !name.starts_with(".und-update-") {
            continue;
        }
        let old = entry
            .metadata()
            .and_then(|meta| meta.modified())
            .ok()
            .and_then(|changed| changed.elapsed().ok())
            .is_some_and(|since| since >= age);
        if old {
            let path = entry.path();
            let _ = match entry.file_type() {
                Ok(kind) if kind.is_dir() => std::fs::remove_dir_all(&path),
                _ => std::fs::remove_file(&path),
            };
        }
    }
}

/// What a mark is called: after the app it is for, so two apps do not
/// answer each other.
fn mark_of(kind: &str, target: &Path) -> PathBuf {
    let name = target
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    target
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .join(format!(".und-update-{kind}-{name}"))
}

/// The mark the old app leaves before it starts the new one: "an update
/// waits to hear that you started". It holds a secret (the nonce) and the
/// path of the app it waits for.
pub fn waiting_mark(target: &Path) -> PathBuf {
    mark_of("waiting", target)
}

/// The mark a new app leaves when it runs well. It holds the secret of the
/// waiting mark, which only an app that read it can write.
pub fn started_mark(target: &Path) -> PathBuf {
    mark_of("started", target)
}

/// A secret that nothing else makes the same: random numbers of the
/// system, the time and the process.
fn nonce() -> String {
    use std::hash::{BuildHasher, Hasher};
    let part = || {
        let mut hasher = std::collections::hash_map::RandomState::new().build_hasher();
        hasher.write_u32(std::process::id());
        hasher.write_u128(
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos()),
        );
        hasher.finish()
    };
    format!("{:016x}{:016x}", part(), part())
}

/// The old app starts waiting for the new one at `target`: it leaves the
/// waiting mark. Returns the secret the new app must bring back.
pub fn begin_update(target: &Path) -> std::io::Result<String> {
    let secret = nonce();
    let _ = std::fs::remove_file(started_mark(target));
    std::fs::write(
        waiting_mark(target),
        format!("{secret}\n{}", target.display()),
    )?;
    Ok(secret)
}

/// Called by the app when its first window is drawn: it runs well. When an
/// update waits for the app at `target` (`waiting_mark`), it leaves the
/// started mark with the secret in it and takes the waiting one away. The
/// waiting mark must name this very app, by its path. Without an update
/// waiting it does nothing, so an ordinary start writes nothing next to the
/// app. `false` when nothing was waiting.
pub fn announce_start(target: &Path) -> bool {
    let waiting = waiting_mark(target);
    let Ok(text) = std::fs::read_to_string(&waiting) else {
        return false;
    };
    let mut lines = text.lines();
    let (secret, path) = (
        lines.next().unwrap_or_default(),
        lines.next().unwrap_or_default(),
    );
    if secret.is_empty() || Path::new(path) != target {
        return false;
    }
    let written = std::fs::write(started_mark(target), secret).is_ok();
    let _ = std::fs::remove_file(waiting);
    written
}

/// Whether an update waits to hear from the app at `target`.
pub fn update_waits(target: &Path) -> bool {
    waiting_mark(target).exists()
}

/// Waits up to `patience` for the started mark of `target` to hold
/// `secret`. `true` when it does.
pub fn wait_for_start(target: &Path, secret: &str, patience: std::time::Duration) -> bool {
    let mark = started_mark(target);
    let deadline = std::time::Instant::now() + patience;
    loop {
        if std::fs::read_to_string(&mark).is_ok_and(|text| text == secret) {
            let _ = std::fs::remove_file(&mark);
            return true;
        }
        if std::time::Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
}

/// Takes both marks away (an update that was put back).
pub fn forget_marks(target: &Path) {
    let _ = std::fs::remove_file(waiting_mark(target));
    let _ = std::fs::remove_file(started_mark(target));
}

/// A name that no other run of the app picks.
fn unique() -> String {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    format!("{}-{nanos}", std::process::id())
}

/// The folder an update is downloaded into and checked in, made beside
/// `target` (so the final move is on one disk) or, with no target, in the
/// temporary folder. Its name starts with `.und-update-`.
pub fn make_staging(target: Option<&Path>) -> Result<PathBuf, UpdateError> {
    let base = match target.and_then(Path::parent) {
        Some(parent) => parent.to_path_buf(),
        None => std::env::temp_dir(),
    };
    let dir = base.join(format!(".und-update-{}", unique()));
    make_private_dir(&dir).map_err(|error| {
        if error.kind() == std::io::ErrorKind::PermissionDenied || error.raw_os_error() == Some(30)
        {
            UpdateError::ReadOnly
        } else {
            UpdateError::Io(error.to_string())
        }
    })?;
    Ok(dir)
}

/// A new folder only the person can open.
#[cfg(unix)]
fn make_private_dir(dir: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::DirBuilderExt;
    std::fs::DirBuilder::new().mode(0o700).create(dir)
}

#[cfg(not(unix))]
fn make_private_dir(dir: &Path) -> std::io::Result<()> {
    std::fs::create_dir(dir)
}

/// Whether the folder that holds `target` can be changed: a read-only
/// disk, a disk image, or a place the app was moved to by the system for
/// safety are not.
pub fn can_replace(target: &Path) -> Result<(), UpdateError> {
    if target.to_string_lossy().contains("/AppTranslocation/") {
        return Err(UpdateError::ReadOnly);
    }
    let parent = target.parent().ok_or(UpdateError::ReadOnly)?;
    let probe = parent.join(format!(".und-write-test-{}", unique()));
    match std::fs::File::create(&probe) {
        Ok(_) => {
            let _ = std::fs::remove_file(&probe);
            Ok(())
        }
        Err(_) => Err(UpdateError::ReadOnly),
    }
}

/// The old app after a replacement, kept aside until the new one runs.
#[derive(Debug, PartialEq, Eq)]
pub struct Replaced {
    pub bundle: PathBuf,
    pub aside: PathBuf,
}

impl Replaced {
    /// Puts the old app back, if the new one could not be started.
    pub fn roll_back(&self) -> std::io::Result<()> {
        let broken = self
            .bundle
            .with_file_name(format!(".und-broken-{}", unique()));
        std::fs::rename(&self.bundle, &broken)?;
        match std::fs::rename(&self.aside, &self.bundle) {
            Ok(()) => {
                let _ = std::fs::remove_dir_all(&broken);
                Ok(())
            }
            Err(error) => {
                let _ = std::fs::rename(&broken, &self.bundle);
                Err(error)
            }
        }
    }
}

/// Puts `new` where the app `old` is, and keeps `old` aside (renamed in
/// its own folder). Both must be on one disk: `new` is in a staging
/// folder made beside `old`. If the second move fails the first is undone,
/// so the old app is where it was.
pub fn replace_bundle(old: &Path, new: &Path) -> Result<Replaced, UpdateError> {
    let name = old
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "und.app".to_string());
    let aside = old.with_file_name(format!("{name}.old-{}", unique()));
    std::fs::rename(old, &aside).map_err(|error| UpdateError::Io(error.to_string()))?;
    if let Err(error) = std::fs::rename(new, old) {
        // Undo the first move.
        let _ = std::fs::rename(&aside, old);
        return Err(UpdateError::Io(error.to_string()));
    }
    Ok(Replaced {
        bundle: old.to_path_buf(),
        aside,
    })
}

/// Deletes what an update left beside the running app: the old app that
/// was kept aside and staging folders. Run once the new app has started.
pub fn clean_up_after(bundle: &Path) {
    let Some(parent) = bundle.parent() else {
        return;
    };
    let name = bundle
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    let Ok(entries) = std::fs::read_dir(parent) else {
        return;
    };
    for entry in entries.flatten() {
        let found = entry.file_name().to_string_lossy().into_owned();
        let ours = found.starts_with(&format!("{name}.old-"))
            || found.starts_with(".und-update-")
            || found.starts_with(".und-broken-");
        // Never anything that is not a plain folder or file there: a link
        // is removed as a link, not followed.
        if ours {
            let path = entry.path();
            let _ = match entry.file_type() {
                Ok(kind) if kind.is_dir() => std::fs::remove_dir_all(&path),
                _ => std::fs::remove_file(&path),
            };
        }
    }
}

/// Puts a downloaded AppImage in place of the one that is running: made
/// runnable, then moved over it in one step, so the file is always whole.
/// The old one is kept aside, like the Mac app, until the new one runs.
#[cfg(unix)]
pub fn replace_appimage(new: &Path, old: &Path) -> Result<Replaced, UpdateError> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(new, std::fs::Permissions::from_mode(0o755))
        .map_err(|error| UpdateError::Io(error.to_string()))?;
    replace_bundle(old, new)
}

#[cfg(not(unix))]
pub fn replace_appimage(_: &Path, _: &Path) -> Result<Replaced, UpdateError> {
    Err(UpdateError::Unavailable("this is not Linux".to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("und-install-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn app(dir: &Path, name: &str, mark: &str) -> PathBuf {
        let app = dir.join(name);
        std::fs::create_dir_all(app.join("Contents")).unwrap();
        std::fs::write(app.join("Contents/marker"), mark).unwrap();
        app
    }

    fn mark(app: &Path) -> String {
        std::fs::read_to_string(app.join("Contents/marker")).unwrap()
    }

    #[test]
    fn each_kind_of_install_is_told_by_where_it_runs() {
        let exe = Path::new("/Applications/und.app/Contents/MacOS/und-gpui");
        assert_eq!(
            Platform::detect_with("macos", "aarch64", exe, None, None),
            Platform::Mac {
                bundle: PathBuf::from("/Applications/und.app")
            }
        );
        assert!(matches!(
            Platform::detect_with(
                "macos",
                "aarch64",
                Path::new("/tmp/target/debug/und-gpui"),
                None,
                None
            ),
            Platform::Other(_)
        ));
        assert_eq!(
            Platform::detect_with("windows", "x86_64", Path::new("C:/und/und.exe"), None, None),
            Platform::Windows
        );
        assert!(matches!(
            Platform::detect_with("windows", "aarch64", Path::new("C:/und.exe"), None, None),
            Platform::Other(_)
        ));
        assert_eq!(
            Platform::detect_with(
                "linux",
                "x86_64",
                Path::new("/usr/bin/und-gpui"),
                None,
                None
            ),
            Platform::Deb
        );
        assert!(matches!(
            Platform::detect_with("linux", "x86_64", Path::new("/home/x/und-gpui"), None, None),
            Platform::Other(_)
        ));
    }

    /// An AppImage file: an ELF file with `AI` and 2 at byte 8.
    fn write_appimage(path: &Path) {
        let mut bytes = b"\x7fELF\x02\x01\x01\x00AI\x02".to_vec();
        bytes.extend_from_slice(&[0; 32]);
        std::fs::write(path, bytes).unwrap();
    }

    fn linux(exe: &str, image: &Path, appdir: &str) -> Platform {
        Platform::detect_with(
            "linux",
            "x86_64",
            Path::new(exe),
            Some(image.to_path_buf().into_os_string()),
            Some(appdir.into()),
        )
    }

    #[test]
    fn an_appimage_is_taken_only_when_this_program_runs_from_its_own_mount() {
        let dir = temp("appimage-detect");
        let image = dir.join("und-linux-x64.AppImage");
        write_appimage(&image);
        let appdir = "/tmp/.mount_undAbC123";
        let exe = "/tmp/.mount_undAbC123/usr/bin/und-gpui";
        assert_eq!(
            linux(exe, &image, appdir),
            Platform::AppImage {
                path: image.clone()
            }
        );
        // Older AppImage names still match as well.
        let legacy_image = dir.join("und-gpui_0.2.0_x86_64.AppImage");
        write_appimage(&legacy_image);
        assert_eq!(
            linux(exe, &legacy_image, appdir),
            Platform::AppImage { path: legacy_image }
        );

        // Started from inside another AppImage: this program does not run
        // from the mount the variables name.
        assert!(matches!(
            linux("/tmp/.mount_other99/usr/bin/tool", &image, appdir),
            Platform::Other(_)
        ));
        // From a place that is no mount of the runtime.
        assert!(matches!(
            linux("/home/x/mine/usr/bin/und-gpui", &image, "/home/x/mine"),
            Platform::Other(_)
        ));
        assert!(matches!(
            linux("/tmp/und/usr/bin/und-gpui", &image, "/tmp/und"),
            Platform::Other(_)
        ));
        // A way out of the mount with `..`.
        assert!(matches!(
            linux("/tmp/.mount_undAbC123/../evil/und-gpui", &image, appdir),
            Platform::Other(_)
        ));
        // No APPDIR, or no APPIMAGE.
        assert!(matches!(
            Platform::detect_with(
                "linux",
                "x86_64",
                Path::new(exe),
                Some(image.clone().into_os_string()),
                None
            ),
            Platform::Other(_)
        ));
        assert!(matches!(
            Platform::detect_with("linux", "x86_64", Path::new(exe), None, Some(appdir.into())),
            Platform::Other(_)
        ));
        // Not an AppImage: no magic, or a name that is not ours.
        let plain = dir.join("und-notes.txt");
        std::fs::write(&plain, "hello hello hello").unwrap();
        assert!(matches!(linux(exe, &plain, appdir), Platform::Other(_)));
        let other = dir.join("firefox.AppImage");
        write_appimage(&other);
        assert!(matches!(linux(exe, &other, appdir), Platform::Other(_)));
        // A missing file, and a short file.
        assert!(matches!(
            linux(exe, &dir.join("und-gone.AppImage"), appdir),
            Platform::Other(_)
        ));
        let short = dir.join("und-short.AppImage");
        std::fs::write(&short, "AI").unwrap();
        assert!(matches!(linux(exe, &short, appdir), Platform::Other(_)));
        // A relative path.
        assert!(matches!(
            linux(exe, Path::new("und.AppImage"), appdir),
            Platform::Other(_)
        ));
        // A link, even to a real AppImage.
        #[cfg(unix)]
        {
            let link = dir.join("und-link.AppImage");
            std::os::unix::fs::symlink(&image, &link).unwrap();
            assert!(matches!(linux(exe, &link, appdir), Platform::Other(_)));
        }
        // A deb install keeps being a deb, whatever the variables say.
        assert_eq!(
            Platform::detect_with(
                "linux",
                "x86_64",
                Path::new("/usr/bin/und-gpui"),
                Some(image.into_os_string()),
                Some(appdir.into())
            ),
            Platform::Deb
        );
    }

    #[test]
    fn each_install_has_its_own_file_and_a_deb_only_gets_a_command() {
        let mac = Platform::Mac {
            bundle: PathBuf::from("/Applications/und.app"),
        };
        assert_eq!(
            mac.asset_names("0.3.0"),
            ["und-mac.dmg", "und_0.3.0_universal.dmg"]
        );
        assert_eq!(
            Platform::Windows.asset_names("0.3.0"),
            ["und-windows-x64.msi", "und-gpui_0.3.0_x64_en-US.msi"]
        );
        let appimage = Platform::AppImage {
            path: PathBuf::from("/x"),
        };
        assert_eq!(
            appimage.asset_names("0.3.0"),
            ["und-linux-x64.AppImage", "und-gpui_0.3.0_x86_64.AppImage"]
        );
        assert_eq!(
            Platform::Deb.asset_names("0.3.0"),
            ["und-linux-x64.deb", "und-gpui_0.3.0_amd64.deb"]
        );
        assert!(Platform::Other("why".to_string())
            .asset_names("0.3.0")
            .is_empty());

        // `asset_in` and `how_for` prefer the clean name and fall back to the older name.
        let make_release = |names: &[&str]| Release {
            version: semver::Version::new(0, 3, 0),
            tag: "v0.3.0".to_string(),
            prerelease: false,
            notes: String::new(),
            assets: names
                .iter()
                .map(|name| Asset {
                    name: (*name).to_string(),
                    url: format!(
                        "https://github.com/bayshores/und/releases/download/v0.3.0/{name}"
                    ),
                    size: 10,
                })
                .collect(),
            page: String::new(),
        };
        let empty = make_release(&[]);
        assert_eq!(mac.how_for(&empty), How::Install);
        assert_eq!(
            Platform::Deb.how_for(&empty),
            How::Command("sudo apt install ./und-linux-x64.deb".to_string())
        );
        assert!(matches!(
            Platform::Other("why".to_string()).how_for(&empty),
            How::Unavailable(_)
        ));
        assert!(mac.asset_in(&empty).is_none());

        let clean = make_release(&["und-mac.dmg", "und-linux-x64.deb"]);
        assert_eq!(mac.asset_in(&clean).unwrap().name, "und-mac.dmg");
        assert_eq!(
            Platform::Deb.how_for(&clean),
            How::Command("sudo apt install ./und-linux-x64.deb".to_string())
        );
        let legacy = make_release(&["und_0.3.0_universal.dmg", "und-gpui_0.3.0_amd64.deb"]);
        assert_eq!(
            mac.asset_in(&legacy).unwrap().name,
            "und_0.3.0_universal.dmg"
        );
        assert_eq!(
            Platform::Deb.how_for(&legacy),
            How::Command("sudo apt install ./und-gpui_0.3.0_amd64.deb".to_string())
        );
        let both = make_release(&["und_0.3.0_universal.dmg", "und-mac.dmg"]);
        assert_eq!(mac.asset_in(&both).unwrap().name, "und-mac.dmg");
    }

    #[test]
    fn the_windows_installer_is_the_systems_own_and_started_by_itself() {
        let launch = run_msi(
            Path::new("C:/Windows"),
            Path::new("C:/Temp/.und-update-1/und.msi"),
        );
        assert_eq!(launch.program, "C:/Windows/System32/msiexec.exe");
        assert_eq!(
            launch.args,
            [
                "/i",
                "C:/Temp/.und-update-1/und.msi",
                "/passive",
                "/norestart"
            ]
        );
        let open = open_mac(Path::new("/Applications/und.app"));
        assert_eq!(open.program, "/usr/bin/open");
        assert_eq!(open.args, ["-n", "/Applications/und.app"]);
    }

    #[test]
    fn the_folders_of_old_updates_in_the_temporary_folder_are_swept_on_a_later_start() {
        let temp = temp("sweep");
        let old = temp.join(".und-update-1-2");
        std::fs::create_dir_all(&old).unwrap();
        std::fs::write(old.join("und.msi"), "msi").unwrap();
        let other = temp.join("keep-me");
        std::fs::create_dir_all(&other).unwrap();
        let file = temp.join(".und-update-lone");
        std::fs::write(&file, "x").unwrap();
        // A folder changed a moment ago may still be read by an installer.
        sweep_old_staging(&temp, std::time::Duration::from_secs(600));
        assert!(old.exists() && file.exists());
        // One that is old enough goes, and only ours.
        std::thread::sleep(std::time::Duration::from_millis(30));
        sweep_old_staging(&temp, std::time::Duration::from_millis(10));
        assert!(!old.exists() && !file.exists());
        assert!(other.exists());
    }

    #[test]
    fn the_new_app_answers_with_the_secret_and_only_for_the_app_it_is() {
        let dir = temp("mark");
        let app = dir.join("und.app");
        let other = dir.join("other.app");
        let patience = std::time::Duration::from_millis(100);
        // Marks are named after the app they are for.
        assert_ne!(started_mark(&app), started_mark(&other));
        assert!(started_mark(&app).to_string_lossy().ends_with("und.app"));
        assert!(!wait_for_start(&app, "x", patience));
        // An ordinary start, with no update waiting, writes nothing.
        assert!(!update_waits(&app));
        assert!(!announce_start(&app));
        assert!(!started_mark(&app).exists());
        // An update waits: the new app answers with the secret.
        let secret = begin_update(&app).unwrap();
        assert_eq!(secret.len(), 32);
        assert_ne!(
            secret,
            begin_update(&app).unwrap(),
            "a new secret each time"
        );
        let secret = begin_update(&app).unwrap();
        assert!(update_waits(&app));
        // Another app does not answer for it.
        assert!(!announce_start(&other));
        assert!(!started_mark(&other).exists());
        assert!(announce_start(&app));
        assert!(!update_waits(&app));
        // Only the right secret counts, and it is taken away once read.
        assert!(!wait_for_start(&app, "a guess", patience));
        assert!(wait_for_start(&app, &secret, patience));
        assert!(!started_mark(&app).exists());
        // A waiting mark that names another place is not answered.
        std::fs::write(waiting_mark(&app), format!("{secret}\n/elsewhere/und.app")).unwrap();
        assert!(!announce_start(&app));
        forget_marks(&app);
        assert!(!update_waits(&app));
        // What the update left, marks included, goes with the clean-up.
        std::fs::create_dir_all(&app).unwrap();
        begin_update(&app).unwrap();
        clean_up_after(&app);
        assert!(!update_waits(&app));
    }

    #[test]
    fn the_new_app_takes_the_old_ones_place_and_the_old_one_is_kept_aside() {
        let dir = temp("replace");
        let old = app(&dir, "und.app", "old");
        let staging = make_staging(Some(&old)).unwrap();
        let new = app(&staging, "und.app", "new");
        let replaced = replace_bundle(&old, &new).unwrap();
        assert_eq!(mark(&old), "new");
        assert_eq!(mark(&replaced.aside), "old");
        assert!(!new.exists());
        // Once the new one runs, what was left is cleaned up.
        clean_up_after(&old);
        assert!(!replaced.aside.exists());
        assert!(!staging.exists());
        assert_eq!(mark(&old), "new");
    }

    #[test]
    fn a_failed_replacement_leaves_the_old_app_where_it_was() {
        let dir = temp("rollback");
        let old = app(&dir, "und.app", "old");
        // The new app is not there: the second move fails.
        let missing = dir.join("nothing.app");
        let error = replace_bundle(&old, &missing).unwrap_err();
        assert!(matches!(error, UpdateError::Io(_)));
        assert_eq!(mark(&old), "old");
        let entries: Vec<String> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(entries, ["und.app"], "nothing was left beside it");
    }

    #[test]
    fn a_new_app_that_does_not_start_is_rolled_back_to_the_old_one() {
        let dir = temp("undo");
        let old = app(&dir, "und.app", "old");
        let staging = make_staging(Some(&old)).unwrap();
        let new = app(&staging, "und.app", "new");
        let replaced = replace_bundle(&old, &new).unwrap();
        assert_eq!(mark(&old), "new");
        replaced.roll_back().unwrap();
        assert_eq!(mark(&old), "old");
        assert!(!replaced.aside.exists());
    }

    #[cfg(unix)]
    #[test]
    fn an_app_in_a_folder_that_cannot_be_changed_is_not_replaced() {
        use std::os::unix::fs::PermissionsExt;
        let dir = temp("readonly");
        let old = app(&dir, "und.app", "old");
        assert!(can_replace(&old).is_ok());
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o555)).unwrap();
        let writable_anyway = std::fs::File::create(dir.join("probe")).is_ok();
        if !writable_anyway {
            assert_eq!(can_replace(&old), Err(UpdateError::ReadOnly));
            assert_eq!(make_staging(Some(&old)), Err(UpdateError::ReadOnly));
        }
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
        // The place the system moves a downloaded app to is no place to
        // update.
        assert_eq!(
            can_replace(Path::new(
                "/private/var/folders/x/AppTranslocation/ABC/d/und.app"
            )),
            Err(UpdateError::ReadOnly)
        );
        assert_eq!(can_replace(Path::new("/")), Err(UpdateError::ReadOnly));
    }

    #[cfg(unix)]
    #[test]
    fn an_appimage_is_replaced_in_one_step_and_made_runnable() {
        use std::os::unix::fs::PermissionsExt;
        let dir = temp("appimage");
        let old = dir.join("und.AppImage");
        std::fs::write(&old, "old").unwrap();
        let staging = make_staging(Some(&old)).unwrap();
        let new = staging.join("download");
        std::fs::write(&new, "new").unwrap();
        let replaced = replace_appimage(&new, &old).unwrap();
        assert_eq!(std::fs::read_to_string(&old).unwrap(), "new");
        assert_eq!(
            std::fs::metadata(&old).unwrap().permissions().mode() & 0o777,
            0o755
        );
        assert_eq!(std::fs::read_to_string(&replaced.aside).unwrap(), "old");
        assert!(!new.exists());
        // A download that is gone leaves the one that runs alone.
        assert!(replace_appimage(&staging.join("gone"), &old).is_err());
        assert_eq!(std::fs::read_to_string(&old).unwrap(), "new");
        replaced.roll_back().unwrap();
        assert_eq!(std::fs::read_to_string(&old).unwrap(), "old");
    }

    #[test]
    fn clean_up_leaves_other_files_alone() {
        let dir = temp("cleanup");
        let bundle = app(&dir, "und.app", "new");
        std::fs::write(dir.join("notes.txt"), "mine").unwrap();
        std::fs::create_dir_all(dir.join("und.app.old-1-2")).unwrap();
        std::fs::create_dir_all(dir.join(".und-update-3-4")).unwrap();
        std::fs::create_dir_all(dir.join("other.app.old-1-2")).unwrap();
        clean_up_after(&bundle);
        assert!(dir.join("notes.txt").exists());
        assert!(dir.join("other.app.old-1-2").exists());
        assert!(!dir.join("und.app.old-1-2").exists());
        assert!(!dir.join(".und-update-3-4").exists());
        assert!(bundle.exists());
    }
}
