//! Whose map a `.und/graph.db` is.
//!
//! und keeps a project's map and the words an agent wrote about it inside
//! the project. A project that someone cloned or unpacked can come with a
//! `.und` folder another person made. The exact map is rebuilt by a scan,
//! but the agent's words, the person's choices and the cached facts would
//! be shown as this person's own.
//!
//! So each person has one random key, kept in their own settings folder
//! (`<config folder>/und/person-key`), never in a project. Each database
//! gets a random id when it is made, and a seal: the id hashed with the
//! person's key. A database is this person's when its seal fits their key.
//! A copied database carries its id and seal, but not the key.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};

/// The sentence und says about a database that someone else made.
pub const FOREIGN_MAP: &str =
    "this project came with a map that someone else made, so und shows none of the words in it";
/// The command that deletes such a map and makes the person's own.
pub const FRESH_COMMAND: &str = "und scan --fresh";

/// The file name of the key inside the settings folder.
const KEY_FILE: &str = "person-key";
/// The environment variable that replaces the settings folder. Not
/// documented for users: tests set it so they never touch the real one.
const SETTINGS_VARIABLE: &str = "UND_SETTINGS_DIR";

/// The error of a write that would put words into a database that someone
/// else made. Its text is `FOREIGN_MAP` and the command that starts fresh.
#[derive(Debug)]
pub struct NotYours;

impl std::fmt::Display for NotYours {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{FOREIGN_MAP}. Run `{FRESH_COMMAND}` to start a map of your own"
        )
    }
}

impl std::error::Error for NotYours {}

/// The sentence und says when a project's `.und` folder, or a file in it,
/// is a link to another place.
pub const LINKED_MAP: &str = "und does not open this project's map, because its .und folder or a file in it is a link to another place. Delete the .und folder, then scan again";

/// The error of opening a map through a link (`LINKED_MAP`). Nothing was
/// written.
#[derive(Debug)]
pub struct LinkedMap;

impl std::fmt::Display for LinkedMap {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(LINKED_MAP)
    }
}

impl std::error::Error for LinkedMap {}

/// One person's secret key: 32 random bytes.
#[derive(Clone, PartialEq, Eq)]
pub struct PersonKey([u8; 32]);

impl std::fmt::Debug for PersonKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("PersonKey(..)")
    }
}

impl PersonKey {
    /// The key of the person running und, from their settings folder,
    /// made there on first use. Without a settings folder, or with a key
    /// file und cannot read, a key for this process only: every database
    /// made before then reads as someone else's, and none is changed.
    pub fn of_this_person() -> PersonKey {
        let folder = std::env::var_os(SETTINGS_VARIABLE)
            .map(PathBuf::from)
            .or_else(|| dirs::config_dir().map(|dir| dir.join("und")));
        folder
            .and_then(|folder| PersonKey::in_folder(&folder).ok())
            .unwrap_or_else(PersonKey::random)
    }

    /// The key kept in `folder`, made there when there is none. A file
    /// that holds no key is left as it is, and is an error.
    pub fn in_folder(folder: &Path) -> Result<PersonKey> {
        let path = folder.join(KEY_FILE);
        if let Some(key) = read_key(&path)? {
            return Ok(key);
        }
        fs::create_dir_all(folder)
            .with_context(|| format!("could not create the folder {}", folder.display()))?;
        let key = PersonKey::random();
        let mut options = fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        match options.open(&path) {
            Ok(mut file) => {
                file.write_all(key.hex().as_bytes())?;
                Ok(key)
            }
            // Another und made it at the same moment: use theirs.
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                read_key(&path)?.context("the key file is being written")
            }
            Err(error) => {
                Err(error).with_context(|| format!("could not write the key {}", path.display()))
            }
        }
    }

    /// A new random key.
    pub fn random() -> PersonKey {
        let mut bytes = [0u8; 32];
        getrandom::fill(&mut bytes).expect("the system gives random bytes");
        PersonKey(bytes)
    }

    fn hex(&self) -> String {
        hex(&self.0)
    }

    /// The seal of a database id under this key.
    pub(crate) fn seal(&self, id: &str) -> String {
        blake3::keyed_hash(&self.0, format!("und map {id}").as_bytes())
            .to_hex()
            .to_string()
    }
}

/// The key in `path`: `None` when there is no file, an error when the file
/// holds something else.
fn read_key(path: &Path) -> Result<Option<PersonKey>> {
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => {
            return Err(error).with_context(|| format!("could not read {}", path.display()))
        }
    };
    let text = text.trim();
    let mut bytes = [0u8; 32];
    if text.len() != 64 || !is_hex(text) {
        anyhow::bail!("{} holds no key", path.display());
    }
    for (at, byte) in bytes.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&text[at * 2..at * 2 + 2], 16)?;
    }
    Ok(Some(PersonKey(bytes)))
}

/// A new random id for a database: 32 hex signs.
pub(crate) fn new_map_id() -> String {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).expect("the system gives random bytes");
    hex(&bytes)
}

/// True for a map id und could have made.
pub(crate) fn is_map_id(id: &str) -> bool {
    id.len() == 32 && is_hex(id)
}

fn is_hex(text: &str) -> bool {
    text.bytes()
        .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(test: &str) -> PathBuf {
        let folder = std::env::temp_dir().join(format!("und-trust-{test}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        folder
    }

    #[test]
    fn a_key_is_made_once_and_read_back() {
        let folder = folder("key");
        let key = PersonKey::in_folder(&folder).unwrap();
        assert_eq!(PersonKey::in_folder(&folder).unwrap(), key);
        assert_ne!(PersonKey::random(), key);
        let text = fs::read_to_string(folder.join(KEY_FILE)).unwrap();
        assert_eq!(text.len(), 64);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(folder.join(KEY_FILE))
                .unwrap()
                .permissions()
                .mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        let _ = fs::remove_dir_all(&folder);
    }

    #[test]
    fn a_broken_key_file_is_an_error_and_is_kept() {
        let folder = folder("broken");
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join(KEY_FILE), "not a key").unwrap();
        assert!(PersonKey::in_folder(&folder).is_err());
        assert_eq!(
            fs::read_to_string(folder.join(KEY_FILE)).unwrap(),
            "not a key"
        );
        let _ = fs::remove_dir_all(&folder);
    }

    #[test]
    fn seals_differ_by_key_and_by_id() {
        let a = PersonKey::random();
        let b = PersonKey::random();
        let id = new_map_id();
        assert!(is_map_id(&id));
        assert_eq!(a.seal(&id), a.seal(&id));
        assert_ne!(a.seal(&id), b.seal(&id));
        assert_ne!(a.seal(&id), a.seal(&new_map_id()));
        assert!(!is_map_id("../../etc"));
        assert!(!is_map_id(&"A".repeat(32)));
    }
}
