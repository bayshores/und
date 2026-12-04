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

/// Who signed an app: the Team ID and the identifier of its signature.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Signer {
    pub team: String,
    pub identifier: String,
}

/// What a Mac says about an app: the tools of `codesign` and `hdiutil`,
/// behind a trait so the rest can be tested with no Mac.
pub trait MacTools: Send + Sync {
    /// Who signed the app that runs (read from `codesign -dv`, which only
    /// ever reads the running app: it is not what proves the new one).
    fn signer_of(&self, app: &Path) -> Result<Option<Signer>, String>;
    /// `codesign --verify --deep --strict -R=<requirement>`: the app is
    /// whole, none of it was changed, and the signature meets the
    /// requirement. One call does both, so a text that says one thing and
    /// a signature that says another cannot differ.
    fn verify_meets(&self, app: &Path, requirement: &str) -> Result<(), String>;
    /// Opens the disk image read only, copies `und.app` out of it into
    /// `into`, and closes the image. Returns the copy.
    fn extract_app(&self, dmg: &Path, into: &Path) -> Result<std::path::PathBuf, String>;
}

/// The Team ID and the identifier in the text `codesign -dv --verbose=4`
/// prints. Only a Mac runs `codesign`; the tests read its text everywhere.
#[cfg(any(target_os = "macos", test))]
pub fn signer_from(output: &str) -> Option<Signer> {
    let value = |name: &str| {
        output
            .lines()
            .find_map(|line| line.trim().strip_prefix(name))
            .map(str::trim)
            .filter(|text| !text.is_empty() && *text != "not set")
            .map(str::to_string)
    };
    Some(Signer {
        team: value("TeamIdentifier=")?,
        identifier: value("Identifier=")?,
    })
}

/// The requirement a new app must meet: signed by Apple's chain for
/// Developer ID (the certificate Apple gives a developer to share an app
/// outside the Mac App Store), by the team that signed the running app,
/// with the running app's identifier, and notarized by Apple (a download
/// from GitHub carries no quarantine mark, so Gatekeeper never looks at
/// it: this is the only check). Both come from the running app:
/// nothing is written down in und. A Team ID has ten capital letters or
/// digits and an identifier only letters, digits, dots and dashes, so no
/// sign of the requirement's own language can be put into it.
pub fn requirement(signer: &Signer) -> Result<String, UpdateError> {
    let team_ok = signer.team.len() == 10
        && signer
            .team
            .bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit());
    let id_ok = !signer.identifier.is_empty()
        && signer.identifier.len() <= 128
        && signer
            .identifier
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-');
    if !team_ok || !id_ok {
        return Err(UpdateError::UnsignedHere);
    }
    Ok(format!(
        "anchor apple generic and certificate 1[field.1.2.840.113635.100.6.2.6] exists and certificate leaf[field.1.2.840.113635.100.6.1.13] exists and certificate leaf[subject.OU] = \"{}\" and identifier \"{}\" and notarized",
        signer.team, signer.identifier
    ))
}

/// Checks the new app: whole, signed by Apple's Developer ID chain, by
/// the team that signed the app that runs, and with its identifier.
pub fn check_app(
    tools: &dyn MacTools,
    new_app: &Path,
    running_app: &Path,
) -> Result<(), UpdateError> {
    let signer = match tools.signer_of(running_app) {
        Ok(Some(signer)) => signer,
        // A copy of und that is not signed has nothing to compare with.
        _ => return Err(UpdateError::UnsignedHere),
    };
    let requirement = requirement(&signer)?;
    tools
        .verify_meets(new_app, &requirement)
        .map_err(UpdateError::Signature)
}

/// The real tools, on a Mac.
pub struct SystemMacTools;

#[cfg(target_os = "macos")]
impl MacTools for SystemMacTools {
    fn signer_of(&self, app: &Path) -> Result<Option<Signer>, String> {
        let output = std::process::Command::new("/usr/bin/codesign")
            .args(["-dv", "--verbose=4"])
            .arg(app)
            .output()
            .map_err(|error| error.to_string())?;
        // `codesign -d` writes what it found to standard error.
        Ok(signer_from(&String::from_utf8_lossy(&output.stderr)))
    }

    fn verify_meets(&self, app: &Path, requirement: &str) -> Result<(), String> {
        // A requirement that starts with `=` is the text itself.
        let output = std::process::Command::new("/usr/bin/codesign")
            .args(["--verify", "--deep", "--strict", "-R"])
            .arg(format!("={requirement}"))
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

    fn extract_app(&self, dmg: &Path, into: &Path) -> Result<std::path::PathBuf, String> {
        use std::io::Write;
        use std::process::{Command, Stdio};
        let mount = into.join("mount");
        std::fs::create_dir_all(&mount).map_err(|error| error.to_string())?;
        // Release disk images carry the license text, so `hdiutil attach` asks
        // `Agree Y/N?` on standard input and refuses to mount when standard
        // input is closed. Sending `Y\n` answers that prompt without affecting
        // images that have no license.
        let mut child = Command::new("/usr/bin/hdiutil")
            .args([
                "attach",
                "-nobrowse",
                "-readonly",
                "-noautoopen",
                "-mountpoint",
            ])
            .arg(&mount)
            .arg(dmg)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|error| error.to_string())?;
        if let Some(mut stdin) = child.stdin.take() {
            let _ = stdin.write_all(b"Y\n");
        }
        let attach = child
            .wait_with_output()
            .map_err(|error| error.to_string())?;
        if !attach.status.success() {
            let _ = std::fs::remove_dir(&mount);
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
    fn signer_of(&self, _: &Path) -> Result<Option<Signer>, String> {
        Err("this is not a Mac".to_string())
    }
    fn verify_meets(&self, _: &Path, _: &str) -> Result<(), String> {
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

    /// A Mac with no Mac: who signed each app, and what the checks say.
    /// `verify_meets` reads the requirement it is given, as `codesign`
    /// does: the new app passes only when the requirement names the
    /// team and the identifier it is signed with.
    pub struct FakeMac {
        pub signature_ok: bool,
        pub new_team: String,
        pub new_identifier: String,
        pub running: Option<Signer>,
        /// Every call, in order.
        pub calls: Mutex<Vec<String>>,
        /// Whether `extract_app` finds an app in the image.
        pub extracts: bool,
    }

    impl FakeMac {
        pub fn good(team: &str) -> Self {
            Self {
                signature_ok: true,
                new_team: team.to_string(),
                new_identifier: "dev.und.app".to_string(),
                running: Some(Signer {
                    team: team.to_string(),
                    identifier: "dev.und.app".to_string(),
                }),
                calls: Mutex::new(Vec::new()),
                extracts: true,
            }
        }
    }

    impl MacTools for FakeMac {
        fn signer_of(&self, app: &Path) -> Result<Option<Signer>, String> {
            self.calls
                .lock()
                .unwrap()
                .push(format!("signer {}", app.display()));
            Ok(self.running.clone())
        }
        fn verify_meets(&self, app: &Path, requirement: &str) -> Result<(), String> {
            self.calls
                .lock()
                .unwrap()
                .push(format!("verify {}", app.display()));
            let names_us = requirement.contains(&format!("subject.OU] = \"{}\"", self.new_team))
                && requirement.contains(&format!("identifier \"{}\"", self.new_identifier));
            if self.signature_ok && names_us {
                Ok(())
            } else {
                Err("the signature does not meet the requirement".to_string())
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
            "{HELLO}  und-mac.dmg\n{HELLO} *und-cli-mac-apple-silicon\nnot a line\n{}  ../etc/passwd\n{HELLO}  sub/dir.txt\nzz{HELLO}  short\n",
            "a".repeat(64)
        );
        let sums = parse_sums(&text);
        assert_eq!(sums.len(), 2);
        assert_eq!(sums["und-mac.dmg"], HELLO);
        assert_eq!(sums["und-cli-mac-apple-silicon"], HELLO);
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
    fn the_signer_is_read_from_what_codesign_prints() {
        let said = "Executable=/Applications/und.app/Contents/MacOS/und\nIdentifier=dev.und.app\nTeamIdentifier=ABCDE12345\nSealed Resources version=2\n";
        assert_eq!(
            signer_from(said),
            Some(Signer {
                team: "ABCDE12345".to_string(),
                identifier: "dev.und.app".to_string()
            })
        );
        assert_eq!(signer_from("Identifier=x\nTeamIdentifier=not set\n"), None);
        assert_eq!(signer_from("nothing here"), None);
    }

    fn signer(team: &str, identifier: &str) -> Signer {
        Signer {
            team: team.to_string(),
            identifier: identifier.to_string(),
        }
    }

    #[test]
    fn the_requirement_names_apple_s_chain_the_team_and_the_identifier() {
        let text = requirement(&signer("ABCDE12345", "dev.und.app")).unwrap();
        assert_eq!(
            text,
            "anchor apple generic and certificate 1[field.1.2.840.113635.100.6.2.6] exists and certificate leaf[field.1.2.840.113635.100.6.1.13] exists and certificate leaf[subject.OU] = \"ABCDE12345\" and identifier \"dev.und.app\" and notarized"
        );
        // Nothing of the requirement's own language gets in through a name.
        for (team, id) in [
            ("ABCDE12345\" or anchor apple", "dev.und.app"),
            ("abcde12345", "dev.und.app"),
            ("ABC", "dev.und.app"),
            ("ABCDE12345", "dev.und.app\" or \"x"),
            ("ABCDE12345", ""),
            ("ABCDE12345", "a b"),
        ] {
            assert_eq!(
                requirement(&signer(team, id)),
                Err(UpdateError::UnsignedHere),
                "{team} {id}"
            );
        }
    }

    #[test]
    fn a_new_app_signed_by_the_same_team_and_name_passes() {
        let tools = FakeMac::good("ABCDE12345");
        assert!(check_app(
            &tools,
            Path::new("/Apps/.und-update-1/und.app"),
            Path::new("/Apps/und.app")
        )
        .is_ok());
        let calls = tools.calls.lock().unwrap().join(" | ");
        assert!(
            calls.contains("verify /Apps/.und-update-1/und.app"),
            "{calls}"
        );
        assert!(
            !calls.contains("signer /Apps/.und-update-1"),
            "the new app is not asked who signed it: {calls}"
        );
    }

    #[test]
    fn a_bad_signature_another_team_another_name_or_an_unsigned_copy_are_refused() {
        let new = Path::new("/Apps/.und-update-1/und.app");
        let running = Path::new("/Apps/und.app");
        let mut tools = FakeMac::good("ABCDE12345");
        tools.signature_ok = false;
        assert!(matches!(
            check_app(&tools, new, running),
            Err(UpdateError::Signature(_))
        ));
        // Signed by someone else (even with a forged text, the signature
        // is what is checked).
        let mut tools = FakeMac::good("ABCDE12345");
        tools.new_team = "ZZZZZ99999".to_string();
        assert!(matches!(
            check_app(&tools, new, running),
            Err(UpdateError::Signature(_))
        ));
        let mut tools = FakeMac::good("ABCDE12345");
        tools.new_identifier = "dev.other.app".to_string();
        assert!(matches!(
            check_app(&tools, new, running),
            Err(UpdateError::Signature(_))
        ));
        let mut tools = FakeMac::good("ABCDE12345");
        tools.running = None;
        assert_eq!(
            check_app(&tools, new, running),
            Err(UpdateError::UnsignedHere)
        );
        let mut tools = FakeMac::good("ABCDE12345");
        tools.running = Some(signer("short", "dev.und.app"));
        assert_eq!(
            check_app(&tools, new, running),
            Err(UpdateError::UnsignedHere)
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn extract_app_opens_disk_images_with_and_without_a_license() {
        use std::process::{Command, Stdio};

        let dir = temp("dmg-sla");
        let src = dir.join("src");
        std::fs::create_dir_all(src.join("und.app/Contents")).unwrap();
        std::fs::write(src.join("und.app/Contents/marker"), "v0.2.3").unwrap();

        let dmg = dir.join("und-test.dmg");
        let created = Command::new("/usr/bin/hdiutil")
            .args(["create", "-quiet", "-srcfolder"])
            .arg(&src)
            .args(["-format", "UDZO", "-volname", "und-test"])
            .arg(&dmg)
            .status()
            .unwrap();
        assert!(created.success(), "hdiutil create failed");

        // Plain disk image (no license prompt).
        let out_plain = dir.join("out-plain");
        std::fs::create_dir_all(&out_plain).unwrap();
        let extracted = SystemMacTools.extract_app(&dmg, &out_plain).unwrap();
        assert_eq!(
            std::fs::read_to_string(extracted.join("Contents/marker")).unwrap(),
            "v0.2.3"
        );
        assert!(!out_plain.join("mount").exists());

        // Embed a license resource matching what cargo-packager puts in release DMGs.
        let sla = dir.join("sla.xml");
        std::fs::write(
            &sla,
            r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>LPic</key>
  <array>
    <dict>
      <key>Attributes</key><string>0x0000</string>
      <key>Data</key><data>AAAAAgAAAAAAAAAAAAQAAA==</data>
      <key>ID</key><string>5000</string>
      <key>Name</key><string></string>
    </dict>
  </array>
  <key>STR#</key>
  <array>
    <dict>
      <key>Attributes</key><string>0x0000</string>
      <key>Data</key><data>AAYNRW5nbGlzaCB0ZXN0MQVBZ3JlZQhEaXNhZ3JlZQVQcmludAdTYXZlLi4ueklmIHlvdSBhZ3JlZSB3aXRoIHRoZSB0ZXJtcyBvZiB0aGlzIGxpY2Vuc2UsIGNsaWNrICJBZ3JlZSIgdG8gYWNjZXNzIHRoZSBzb2Z0d2FyZS4gIElmIHlvdSBkbyBub3QgYWdyZWUsIHByZXNzICJEaXNhZ3JlZS4i</data>
      <key>ID</key><string>5000</string>
      <key>Name</key><string>English buttons</string>
    </dict>
  </array>
  <key>TEXT</key>
  <array>
    <dict>
      <key>Attributes</key><string>0x0000</string>
      <key>Data</key><data>VGVzdCBsaWNlbnNlIHRleHQuCg==</data>
      <key>ID</key><string>5000</string>
      <key>Name</key><string>English</string>
    </dict>
  </array>
</dict>
</plist>
"#,
        )
        .unwrap();
        let embedded = Command::new("/usr/bin/hdiutil")
            .arg("udifrez")
            .arg(&dmg)
            .arg("-xml")
            .arg(&sla)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .unwrap();
        assert!(embedded.success(), "hdiutil udifrez failed");

        // Confirm the license prompt actually blocks a closed-stdin attach.
        let closed_mount = dir.join("closed-mount");
        std::fs::create_dir_all(&closed_mount).unwrap();
        let closed = Command::new("/usr/bin/hdiutil")
            .args([
                "attach",
                "-nobrowse",
                "-readonly",
                "-noautoopen",
                "-mountpoint",
            ])
            .arg(&closed_mount)
            .arg(&dmg)
            .stdin(Stdio::null())
            .output()
            .unwrap();
        assert!(
            !closed.status.success(),
            "expected SLA prompt to cancel attach with closed stdin"
        );

        // Now verify SystemMacTools answers the license prompt and extracts und.app.
        let out_sla = dir.join("out-sla");
        std::fs::create_dir_all(&out_sla).unwrap();
        let extracted_sla = SystemMacTools.extract_app(&dmg, &out_sla).unwrap();
        assert_eq!(
            std::fs::read_to_string(extracted_sla.join("Contents/marker")).unwrap(),
            "v0.2.3"
        );
        assert!(!out_sla.join("mount").exists());

        let _ = std::fs::remove_dir_all(&dir);
    }
}
