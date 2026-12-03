//! Checking a downloaded file before anything touches it: its sha256
//! against the release's `SHA256SUMS`, and on a Mac the Apple signature of
//! the new app and its Team ID against the running app's.

use std::collections::HashMap;
use std::io::Read;
use std::path::Path;

use sha2::{Digest, Sha256};

use super::UpdateError;

/// What the `SHA256SUMS` file of a release says: the hash of each file
/// by its name. A line is 64 hex digits, a space, a space or a star,
/// and the name (`sha256sum`'s own format). A line that is not that, or
/// a name with a folder in it, is left out.
pub fn parse_sums(text: &str) -> HashMap<String, String> {
    let mut sums = HashMap::new();
    for line in text.lines() {
        let Some((hash, rest)) = line.split_once(' ') else {
            continue;
        };
        let name = rest.strip_prefix(' ').or_else(|| rest.strip_prefix('*'));
        let Some(name) = name else { continue };
        if hash.len() != 64 || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
            continue;
        }
        if name.is_empty() || name.contains('/') || name.contains('\\') || name.contains("..") {
            continue;
        }
        sums.insert(name.to_string(), hash.to_ascii_lowercase());
    }
    sums
}

/// The sha256 of a file, as lowercase hex.
pub fn sha256_file(path: &Path) -> std::io::Result<String> {
    let mut file = std::fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0u8; 256 * 1024];
    loop {
        let count = file.read(&mut buffer)?;
        if count == 0 {
            break;
        }
        hasher.update(&buffer[..count]);
    }
    Ok(hasher
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect())
}

/// Checks `file` against the hash `sums` has for `name`. A file that
/// fails is deleted here, so nothing opens it by mistake.
pub fn check_sum(
    file: &Path,
    name: &str,
    sums: &HashMap<String, String>,
) -> Result<(), UpdateError> {
    let fail = |error: UpdateError| {
        let _ = std::fs::remove_file(file);
        error
    };
    let Some(want) = sums.get(name) else {
        return Err(fail(UpdateError::NoChecksum(name.to_string())));
    };
    match sha256_file(file) {
        Ok(got) if got == *want => Ok(()),
        Ok(_) => Err(fail(UpdateError::BadChecksum(name.to_string()))),
        Err(error) => Err(fail(UpdateError::Io(error.to_string()))),
    }
}

/// What a Mac says about an app: the tools of `codesign`, `spctl` and
/// `hdiutil`, behind a trait so the rest can be tested with no Mac.
pub trait MacTools: Send + Sync {
    /// The app is signed, whole, and none of it was changed
    /// (`codesign --verify --deep --strict`).
    fn verify_signature(&self, app: &Path) -> Result<(), String>;
    /// The Team ID the app is signed with, if it has one.
    fn team_id(&self, app: &Path) -> Result<Option<String>, String>;
    /// Gatekeeper's answer (`spctl --assess`): `Ok` when it accepts the
    /// app or cannot answer in this setting, `Err` when it refuses.
    fn assess(&self, app: &Path) -> Result<(), String>;
    /// Opens the disk image read only, copies `und.app` out of it into
    /// `into`, and closes the image. Returns the copy.
    fn extract_app(&self, dmg: &Path, into: &Path) -> Result<std::path::PathBuf, String>;
}

/// The Team ID in the text `codesign -dv --verbose=4` prints. Only a Mac
/// runs `codesign`; the tests read its text on every computer.
#[cfg(any(target_os = "macos", test))]
pub fn team_id_from(output: &str) -> Option<String> {
    output
        .lines()
        .find_map(|line| line.trim().strip_prefix("TeamIdentifier="))
        .map(str::trim)
        .filter(|id| !id.is_empty() && *id != "not set")
        .map(str::to_string)
}

/// Checks the new app: whole and signed, Gatekeeper not refusing it, and
/// signed with the same Team ID as the app that is running. The Team ID of
/// neither is written down in und: both are read.
pub fn check_app(
    tools: &dyn MacTools,
    new_app: &Path,
    running_app: &Path,
) -> Result<(), UpdateError> {
    tools
        .verify_signature(new_app)
        .map_err(UpdateError::Signature)?;
    let Some(theirs) = tools.team_id(new_app).map_err(UpdateError::Signature)? else {
        return Err(UpdateError::Signature(
            "the new app has no Team ID".to_string(),
        ));
    };
    let ours = match tools.team_id(running_app) {
        Ok(Some(id)) => id,
        // A copy of und that is not signed has nothing to compare with.
        _ => return Err(UpdateError::UnsignedHere),
    };
    if ours != theirs {
        return Err(UpdateError::TeamMismatch);
    }
    tools.assess(new_app).map_err(UpdateError::Signature)?;
    Ok(())
}

/// The real tools, on a Mac.
pub struct SystemMacTools;

#[cfg(target_os = "macos")]
impl MacTools for SystemMacTools {
    fn verify_signature(&self, app: &Path) -> Result<(), String> {
        let output = std::process::Command::new("/usr/bin/codesign")
            .args(["--verify", "--deep", "--strict"])
            .arg(app)
            .output()
            .map_err(|error| error.to_string())?;
        if output.status.success() {
            Ok(())
        } else {
            Err(String::from_utf8_lossy(&output.stderr)
                .lines()
                .next()
                .unwrap_or("codesign refused it")
                .to_string())
        }
    }

    fn team_id(&self, app: &Path) -> Result<Option<String>, String> {
        let output = std::process::Command::new("/usr/bin/codesign")
            .args(["-dv", "--verbose=4"])
            .arg(app)
            .output()
            .map_err(|error| error.to_string())?;
        // `codesign -d` writes what it found to standard error.
        Ok(team_id_from(&String::from_utf8_lossy(&output.stderr)))
    }

    fn assess(&self, app: &Path) -> Result<(), String> {
        let output = match std::process::Command::new("/usr/sbin/spctl")
            .args(["--assess", "--type", "execute"])
            .arg(app)
            .output()
        {
            Ok(output) => output,
            // Cannot run here: not a reason to refuse.
            Err(_) => return Ok(()),
        };
        // `spctl` says 3 when it rejects an app; any other failure is
        // that it could not answer.
        match output.status.code() {
            Some(0) => Ok(()),
            Some(3) => Err("macOS would not open the new app".to_string()),
            _ => Ok(()),
        }
    }

    fn extract_app(&self, dmg: &Path, into: &Path) -> Result<std::path::PathBuf, String> {
        use std::process::Command;
        let mount = into.join("mount");
        std::fs::create_dir_all(&mount).map_err(|error| error.to_string())?;
        let attach = Command::new("/usr/bin/hdiutil")
            .args([
                "attach",
                "-nobrowse",
                "-readonly",
                "-noautoopen",
                "-mountpoint",
            ])
            .arg(&mount)
            .arg(dmg)
            .output()
            .map_err(|error| error.to_string())?;
        if !attach.status.success() {
            return Err("the disk image would not open".to_string());
        }
        let copied = into.join("und.app");
        let result = Command::new("/usr/bin/ditto")
            .arg(mount.join("und.app"))
            .arg(&copied)
            .output()
            .map_err(|error| error.to_string())
            .and_then(|output| {
                if output.status.success() {
                    Ok(copied.clone())
                } else {
                    Err("und.app is not in the disk image".to_string())
                }
            });
        let _ = Command::new("/usr/bin/hdiutil")
            .args(["detach", "-force"])
            .arg(&mount)
            .output();
        let _ = std::fs::remove_dir(&mount);
        result
    }
}

#[cfg(not(target_os = "macos"))]
impl MacTools for SystemMacTools {
    fn verify_signature(&self, _: &Path) -> Result<(), String> {
        Err("this is not a Mac".to_string())
    }
    fn team_id(&self, _: &Path) -> Result<Option<String>, String> {
        Err("this is not a Mac".to_string())
    }
    fn assess(&self, _: &Path) -> Result<(), String> {
        Err("this is not a Mac".to_string())
    }
    fn extract_app(&self, _: &Path, _: &Path) -> Result<std::path::PathBuf, String> {
        Err("this is not a Mac".to_string())
    }
}

#[cfg(test)]
pub(crate) mod fake {
    use std::path::PathBuf;
    use std::sync::Mutex;

    use super::*;

    /// A Mac with no Mac: what each app is signed with, and what the
    /// checks say.
    pub struct FakeMac {
        pub signature_ok: bool,
        pub assess_ok: bool,
        pub new_team: Option<String>,
        pub running_team: Option<String>,
        /// Every call, in order.
        pub calls: Mutex<Vec<String>>,
        /// The app `extract_app` makes (a folder with a marker file).
        pub extracts: bool,
    }

    impl FakeMac {
        pub fn good(team: &str) -> Self {
            Self {
                signature_ok: true,
                assess_ok: true,
                new_team: Some(team.to_string()),
                running_team: Some(team.to_string()),
                calls: Mutex::new(Vec::new()),
                extracts: true,
            }
        }
    }

    impl MacTools for FakeMac {
        fn verify_signature(&self, app: &Path) -> Result<(), String> {
            self.calls
                .lock()
                .unwrap()
                .push(format!("verify {}", app.display()));
            if self.signature_ok {
                Ok(())
            } else {
                Err("a sealed resource is missing or invalid".to_string())
            }
        }
        fn team_id(&self, app: &Path) -> Result<Option<String>, String> {
            self.calls
                .lock()
                .unwrap()
                .push(format!("team {}", app.display()));
            if app.to_string_lossy().contains(".und-update-") {
                Ok(self.new_team.clone())
            } else {
                Ok(self.running_team.clone())
            }
        }
        fn assess(&self, _: &Path) -> Result<(), String> {
            self.calls.lock().unwrap().push("assess".to_string());
            if self.assess_ok {
                Ok(())
            } else {
                Err("macOS would not open the new app".to_string())
            }
        }
        fn extract_app(&self, _: &Path, into: &Path) -> Result<PathBuf, String> {
            self.calls.lock().unwrap().push("extract".to_string());
            if !self.extracts {
                return Err("und.app is not in the disk image".to_string());
            }
            let app = into.join("und.app");
            std::fs::create_dir_all(app.join("Contents")).map_err(|e| e.to_string())?;
            std::fs::write(app.join("Contents/marker"), "new").map_err(|e| e.to_string())?;
            Ok(app)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::fake::FakeMac;
    use super::*;

    fn temp(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("und-verify-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    const HELLO: &str = "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824";

    #[test]
    fn the_sums_file_is_read_line_by_line() {
        let text = format!(
            "{HELLO}  und_0.3.0_universal.dmg\n{HELLO} *und-aarch64-apple-darwin\nnot a line\n{}  ../etc/passwd\n{HELLO}  sub/dir.txt\nzz{HELLO}  short\n",
            "a".repeat(64)
        );
        let sums = parse_sums(&text);
        assert_eq!(sums.len(), 2);
        assert_eq!(sums["und_0.3.0_universal.dmg"], HELLO);
        assert_eq!(sums["und-aarch64-apple-darwin"], HELLO);
    }

    #[test]
    fn a_file_with_the_right_hash_passes_and_a_wrong_one_is_deleted() {
        let dir = temp("sum");
        let file = dir.join("hello");
        std::fs::write(&file, "hello").unwrap();
        assert_eq!(sha256_file(&file).unwrap(), HELLO);
        let mut sums = HashMap::new();
        sums.insert("hello".to_string(), HELLO.to_string());
        assert!(check_sum(&file, "hello", &sums).is_ok());
        assert!(file.exists());
        // Tampered with.
        std::fs::write(&file, "hellp").unwrap();
        assert_eq!(
            check_sum(&file, "hello", &sums),
            Err(UpdateError::BadChecksum("hello".to_string()))
        );
        assert!(!file.exists(), "a file that fails is deleted");
        // A file the sums do not name.
        std::fs::write(&file, "hello").unwrap();
        assert_eq!(
            check_sum(&file, "other", &sums),
            Err(UpdateError::NoChecksum("other".to_string()))
        );
        assert!(!file.exists());
    }

    #[test]
    fn the_team_id_is_read_from_what_codesign_prints() {
        let said = "Executable=/Applications/und.app/Contents/MacOS/und\nIdentifier=dev.und.app\nTeamIdentifier=ABCDE12345\nSealed Resources version=2\n";
        assert_eq!(team_id_from(said).as_deref(), Some("ABCDE12345"));
        assert_eq!(team_id_from("TeamIdentifier=not set\n"), None);
        assert_eq!(team_id_from("nothing here"), None);
    }

    #[test]
    fn a_new_app_signed_by_the_same_team_passes() {
        let tools = FakeMac::good("ABCDE12345");
        assert!(check_app(
            &tools,
            Path::new("/Apps/.und-update-1/und.app"),
            Path::new("/Apps/und.app")
        )
        .is_ok());
        let calls = tools.calls.lock().unwrap().join(" | ");
        assert!(
            calls.contains("verify") && calls.contains("assess"),
            "{calls}"
        );
    }

    #[test]
    fn a_bad_signature_a_different_team_and_an_unsigned_copy_are_refused() {
        let new = Path::new("/Apps/.und-update-1/und.app");
        let running = Path::new("/Apps/und.app");
        let mut tools = FakeMac::good("ABCDE12345");
        tools.signature_ok = false;
        assert!(matches!(
            check_app(&tools, new, running),
            Err(UpdateError::Signature(_))
        ));
        let mut tools = FakeMac::good("ABCDE12345");
        tools.new_team = Some("ZZZZZ99999".to_string());
        assert_eq!(
            check_app(&tools, new, running),
            Err(UpdateError::TeamMismatch)
        );
        let mut tools = FakeMac::good("ABCDE12345");
        tools.new_team = None;
        assert!(matches!(
            check_app(&tools, new, running),
            Err(UpdateError::Signature(_))
        ));
        let mut tools = FakeMac::good("ABCDE12345");
        tools.running_team = None;
        assert_eq!(
            check_app(&tools, new, running),
            Err(UpdateError::UnsignedHere)
        );
        let mut tools = FakeMac::good("ABCDE12345");
        tools.assess_ok = false;
        assert!(matches!(
            check_app(&tools, new, running),
            Err(UpdateError::Signature(_))
        ));
    }
}
