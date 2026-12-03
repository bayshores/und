//! Putting a verified update in place: which kind of install this is,
//! which file of a release belongs to it, and how each kind replaces
//! itself.
//!
//! Nothing here is run by the tests on this computer's own apps: the Mac
//! replacement works on any two folders, and the tests give it folders
//! made in a temporary place.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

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
        )
    }

    /// `detect`, with the facts given.
    pub fn detect_with(os: &str, arch: &str, exe: &Path, appimage: Option<OsString>) -> Platform {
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
                let appimage = appimage.map(PathBuf::from).filter(|path| path.is_file());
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

    /// The name of the file of version `version` (no leading `v`) that
    /// belongs to this install.
    pub fn asset_name(&self, version: &str) -> Option<String> {
        match self {
            Platform::Mac { .. } => Some(format!("und_{version}_universal.dmg")),
            Platform::Windows => Some(format!("und-gpui_{version}_x64_en-US.msi")),
            Platform::AppImage { .. } => Some(format!("und-gpui_{version}_x86_64.AppImage")),
            Platform::Deb => Some(format!("und-gpui_{version}_amd64.deb")),
            Platform::Other(_) => None,
        }
    }

    pub fn how(&self, version: &str) -> How {
        match self {
            Platform::Mac { .. } | Platform::Windows | Platform::AppImage { .. } => How::Install,
            Platform::Deb => {
                How::Command(format!("sudo apt install ./und-gpui_{version}_amd64.deb"))
            }
            Platform::Other(why) => How::Unavailable(why.clone()),
        }
    }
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

/// How to run the downloaded installer on Windows: `msiexec` with the
/// file, a progress window and no restart of the computer.
pub fn run_msi(msi: &Path) -> Launch {
    Launch {
        program: "msiexec".to_string(),
        args: vec![
            "/i".to_string(),
            msi.display().to_string(),
            "/passive".to_string(),
            "/norestart".to_string(),
        ],
    }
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
            Platform::detect_with("macos", "aarch64", exe, None),
            Platform::Mac {
                bundle: PathBuf::from("/Applications/und.app")
            }
        );
        assert!(matches!(
            Platform::detect_with(
                "macos",
                "aarch64",
                Path::new("/tmp/target/debug/und-gpui"),
                None
            ),
            Platform::Other(_)
        ));
        assert_eq!(
            Platform::detect_with("windows", "x86_64", Path::new("C:/und/und.exe"), None),
            Platform::Windows
        );
        assert!(matches!(
            Platform::detect_with("windows", "aarch64", Path::new("C:/und.exe"), None),
            Platform::Other(_)
        ));
        assert_eq!(
            Platform::detect_with("linux", "x86_64", Path::new("/usr/bin/und-gpui"), None),
            Platform::Deb
        );
        let dir = temp("detect");
        let image = dir.join("und.AppImage");
        std::fs::write(&image, "x").unwrap();
        assert_eq!(
            Platform::detect_with(
                "linux",
                "x86_64",
                Path::new("/tmp/.mount_und123/usr/bin/und-gpui"),
                Some(image.clone().into_os_string())
            ),
            Platform::AppImage { path: image }
        );
        assert!(matches!(
            Platform::detect_with("linux", "x86_64", Path::new("/home/x/und-gpui"), None),
            Platform::Other(_)
        ));
    }

    #[test]
    fn each_install_has_its_own_file_and_a_deb_only_gets_a_command() {
        let mac = Platform::Mac {
            bundle: PathBuf::from("/Applications/und.app"),
        };
        assert_eq!(mac.asset_name("0.3.0").unwrap(), "und_0.3.0_universal.dmg");
        assert_eq!(
            Platform::Windows.asset_name("0.3.0").unwrap(),
            "und-gpui_0.3.0_x64_en-US.msi"
        );
        assert_eq!(
            Platform::AppImage {
                path: PathBuf::from("/x")
            }
            .asset_name("0.3.0")
            .unwrap(),
            "und-gpui_0.3.0_x86_64.AppImage"
        );
        assert_eq!(
            Platform::Deb.asset_name("0.3.0").unwrap(),
            "und-gpui_0.3.0_amd64.deb"
        );
        assert_eq!(mac.how("0.3.0"), How::Install);
        assert_eq!(
            Platform::Deb.how("0.3.0"),
            How::Command("sudo apt install ./und-gpui_0.3.0_amd64.deb".to_string())
        );
        assert!(matches!(
            Platform::Other("why".to_string()).how("0.3.0"),
            How::Unavailable(_)
        ));
        assert!(Platform::Other("why".to_string())
            .asset_name("0.3.0")
            .is_none());
    }

    #[test]
    fn the_windows_installer_runs_with_a_progress_window_and_no_restart() {
        let launch = run_msi(Path::new("C:/tmp/und.msi"));
        assert_eq!(launch.program, "msiexec");
        assert_eq!(
            launch.args,
            ["/i", "C:/tmp/und.msi", "/passive", "/norestart"]
        );
        let open = open_mac(Path::new("/Applications/und.app"));
        assert_eq!(open.program, "/usr/bin/open");
        assert_eq!(open.args, ["-n", "/Applications/und.app"]);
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
