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
//!
//! After the person's first scan, the seal binds the project folder too
//! (`home.rs`), so the person's own map copied into another of their
//! projects is not shown there as that project's.
//!
//! A known limit: the seal binds the id and the folder only, so a
//! database the person made and then published (with its seal) reads as
//! theirs again when it comes back to the same folder, also after someone
//! else changed it. This is rare: und
//! writes `.und/.gitignore` holding `*`, so a `.und` folder is not
//! committed unless someone forces it.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};

use anyhow::{Context, Result};

/// The sentence und says once after it sealed an older map of the person
/// and deleted the words `und enrich` had written into it, or the trail,
/// pins and marks next to it.
pub const DROPPED_WORDS: &str = "this map was made by an older und. und kept the map and deleted what it could not check. that is the summaries, lessons and tour, your pins, the files you marked as understood and the agent trail. `und enrich-plan` prints a work list for an AI, and `und enrich-apply` stores the descriptions again";
/// The sentence und says about the person's own map that was made for
/// the project in `folder`, another folder than this one: a `.und` folder
/// copied from one project into another (`Store::made_for_folder`).
/// `folder` is empty when it is not known (a map sealed before maps had
/// a home). Control characters in it are written out, so a folder name
/// cannot steer the terminal.
pub fn from_elsewhere(folder: &str) -> String {
    let made_for = if folder.is_empty() {
        "another project".to_string()
    } else {
        let shown: String = folder
            .chars()
            .flat_map(|c| {
                if c.is_control() {
                    c.escape_default().collect::<Vec<_>>()
                } else {
                    vec![c]
                }
            })
            .collect();
        format!("the project in {shown}")
    };
    format!("this map was made for {made_for}, so und shows none of its features, screenshots, trail or pins here")
}

/// The error of a write into the person's own map that was made for
/// another folder (`from_elsewhere`). Nothing was written or deleted.
#[derive(Debug)]
pub struct FromElsewhere {
    pub folder: String,
}

impl std::fmt::Display for FromElsewhere {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{}. run `{FRESH_COMMAND}` to start a map of this folder's own; the old map is kept aside",
            from_elsewhere(&self.folder)
        )
    }
}

impl std::error::Error for FromElsewhere {}

/// The refusal of a change to a map someone else made, and what to do.
pub const NOT_YOURS: &str =
    "someone else made this map, so und changes nothing in it. run `und scan --fresh` to make your own";
/// The sentence the app says over the picture of a map someone else made.
pub const FOREIGN_MAP: &str =
    "someone else made the map in this project, so und shows it without their summaries, pins or agent trail";
/// The command that moves such a map aside and makes the person's own.
pub const FRESH_COMMAND: &str = "und scan --fresh";

/// The file name of the key inside the settings folder.
const KEY_FILE: &str = "person-key";
/// The environment variable that replaces the settings folder. Not
/// documented for users: tests set it so they never touch the real one.
const SETTINGS_VARIABLE: &str = "UND_SETTINGS_DIR";

/// The error of a write that would put words into a database that someone
/// else made. Its text is `NOT_YOURS`, with the command that starts fresh.
#[derive(Debug)]
pub struct NotYours;

impl std::fmt::Display for NotYours {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(NOT_YOURS)
    }
}

impl std::error::Error for NotYours {}

/// The sentence und says once when it keeps a project's map in its own
/// private cache folder because the project's `.und` folder cannot be
/// written.
pub const CACHED_MAP_NOTICE: &str = "und keeps this project's map in its own cache folder because it cannot write in the project, so pins and the agent trail are turned off here";

/// The sentence und says when pins cannot be used because this project's
/// `.und` folder is read-only.
pub const PINS_OFF_READ_ONLY: &str =
    "pins are turned off for this project because und cannot write in its .und folder";

/// The sentence und says when the agent trail cannot be used because this
/// project's `.und` folder is read-only.
pub const TRAIL_OFF_READ_ONLY: &str =
    "the agent trail is turned off for this project because und cannot write in its .und folder";

/// The error of changing pins for a project whose `.und` folder is read-only.
#[derive(Debug)]
pub struct PinsOffReadOnly;

impl std::fmt::Display for PinsOffReadOnly {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(PINS_OFF_READ_ONLY)
    }
}

impl std::error::Error for PinsOffReadOnly {}

/// The error of using the agent trail for a project whose `.und` folder is
/// read-only.
#[derive(Debug)]
pub struct TrailOffReadOnly;

impl std::fmt::Display for TrailOffReadOnly {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(TRAIL_OFF_READ_ONLY)
    }
}

impl std::error::Error for TrailOffReadOnly {}

/// The error of a map und cannot write because the project folder, its
/// `.und` folder or the map file is read-only. Nothing was written.
#[derive(Debug)]
pub struct ReadOnlyMap {
    /// What is read-only, in words: "the .und folder /a/b/.und".
    pub what: String,
}

impl ReadOnlyMap {
    /// What is read-only on the way to the map at `db_path`.
    pub fn at(db_path: &Path) -> ReadOnlyMap {
        let dir = db_path.parent().unwrap_or(Path::new("."));
        let what = if !dir.exists() {
            let project = dir.parent().unwrap_or(Path::new("."));
            format!("the project folder {}", project.display())
        } else if std::fs::metadata(db_path).is_ok_and(|meta| meta.permissions().readonly()) {
            format!("the map file {}", db_path.display())
        } else {
            format!("the .und folder {}", dir.display())
        };
        ReadOnlyMap { what }
    }
}

impl std::fmt::Display for ReadOnlyMap {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{} is read-only, and und needs to write the project's map in its .und folder. on the command line, `--db <path>` keeps the map somewhere else, like `und scan --db ~/und-maps/project.db`",
            self.what
        )
    }
}

impl std::error::Error for ReadOnlyMap {}

/// True when `error` says a file or folder could not be written: the
/// system refused it, or SQLite found the database or its folder
/// read-only.
pub fn is_read_only(error: &anyhow::Error) -> bool {
    error.chain().any(|cause| {
        cause.is::<ReadOnlyMap>()
            || cause
                .downcast_ref::<std::io::Error>()
                .is_some_and(|io| io.kind() == std::io::ErrorKind::PermissionDenied)
            || matches!(
                cause.downcast_ref::<rusqlite::Error>(),
                Some(rusqlite::Error::SqliteFailure(failure, _))
                    if failure.code == rusqlite::ErrorCode::ReadOnly
            )
    })
}

/// The sentence und says when a project's map cannot be read as a map:
/// a file that is not a database, or one that is cut short or damaged.
pub const BROKEN_MAP: &str = "The map of this project in its .und folder is broken, so und cannot read it. A copy that stopped halfway, a full disk, or another program can do that. Making a new map from the code will work, but the features, names, and notes kept in the old one are lost";

/// The error of a map that cannot be read as a map (`BROKEN_MAP`).
#[derive(Debug)]
pub struct BrokenMap;

impl std::fmt::Display for BrokenMap {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{BROKEN_MAP}. Run `{FRESH_COMMAND}` to make a new one.")
    }
}

impl std::error::Error for BrokenMap {}

/// True when `error` comes from a map file that is not a database, or
/// one that is damaged, also when SQLite only finds out after opening.
pub fn is_broken_map(error: &anyhow::Error) -> bool {
    error.chain().any(|cause| {
        cause.is::<BrokenMap>()
            || matches!(
                cause.downcast_ref::<rusqlite::Error>(),
                Some(rusqlite::Error::SqliteFailure(failure, _))
                    if matches!(
                        failure.code,
                        rusqlite::ErrorCode::NotADatabase | rusqlite::ErrorCode::DatabaseCorrupt
                    )
            )
    })
}

/// The sentence und says when a project's `.und` folder, or a file in it,
/// is a link to another place.
pub const LINKED_MAP: &str = "the .und folder of this project, or a file in it, is a link (a shortcut) to another place, so und did not open the map. delete the .und folder, then run `und scan`";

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

/// Set by `use_person_settings`.
static PERSON_SETTINGS: AtomicBool = AtomicBool::new(false);

/// Called once by a program (the command line, the MCP server, the app)
/// at its start: from then on maps are judged with the key in the
/// person's settings folder, which is made on first use. Without this
/// call (tests, other users of the library) und uses a key for this
/// process only and writes nothing outside what the caller names.
/// `UND_SETTINGS_DIR` replaces the folder in both cases.
pub fn use_person_settings() {
    PERSON_SETTINGS.store(true, Ordering::SeqCst);
}

/// True once a program has called `use_person_settings`.
pub(crate) fn using_person_settings() -> bool {
    PERSON_SETTINGS.load(Ordering::SeqCst)
}

/// The error of a program that cannot use the person's key. Nothing was
/// shown as someone else's, and nothing was deleted.
#[derive(Debug)]
pub struct NoKey {
    pub folder: PathBuf,
    pub reason: String,
}

impl std::fmt::Display for NoKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "und keeps a key in {} to tell your maps from other people's maps. it could not use that key because {}. und opens no map until that is fixed",
            self.folder.display(),
            self.reason
        )
    }
}

impl std::error::Error for NoKey {}

/// The person's own settings folder, where their key and their
/// screenshots are kept: `UND_SETTINGS_DIR` when set, else
/// `<config folder>/und` once a program called `use_person_settings`.
/// `None` for a library user or a test that named neither: then und
/// writes nothing there.
pub fn settings_folder() -> Result<Option<PathBuf>> {
    Ok(match std::env::var_os(SETTINGS_VARIABLE) {
        Some(folder) => Some(PathBuf::from(folder)),
        None if PERSON_SETTINGS.load(Ordering::SeqCst) => match dirs::config_dir() {
            Some(dir) => Some(dir.join("und")),
            None => {
                return Err(NoKey {
                    folder: PathBuf::from("the settings folder"),
                    reason: "this computer has no settings folder".to_string(),
                }
                .into())
            }
        },
        None => None,
    })
}

/// `error` as a reason after "because": its own sentence, with the
/// system's error in round brackets after it.
fn because(error: &anyhow::Error) -> String {
    let mut chain = error.chain();
    let first = chain.next().map(ToString::to_string).unwrap_or_default();
    let rest: Vec<String> = chain.map(ToString::to_string).collect();
    if rest.is_empty() {
        first
    } else {
        format!("{first} ({})", rest.join(", "))
    }
}

/// The key `Store::open` judges maps with: the person's (see
/// `use_person_settings`), or one for this process only.
pub(crate) fn key_for_store() -> Result<PersonKey> {
    static PROCESS: OnceLock<PersonKey> = OnceLock::new();
    static PERSON: Mutex<Option<PersonKey>> = Mutex::new(None);
    let Some(folder) = settings_folder()? else {
        return Ok(PROCESS.get_or_init(PersonKey::random).clone());
    };
    let mut person = PERSON
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(key) = person.as_ref() {
        return Ok(key.clone());
    }
    let key = PersonKey::in_folder(&folder).map_err(|error| NoKey {
        folder: folder.clone(),
        reason: because(&error),
    })?;
    *person = Some(key.clone());
    Ok(key)
}

/// One person's secret key: 32 random bytes.
#[derive(Clone, PartialEq, Eq)]
pub struct PersonKey([u8; 32]);

impl std::fmt::Debug for PersonKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("PersonKey(..)")
    }
}

impl PersonKey {
    /// The key kept in `folder`, made there when there is none. A file
    /// that holds no key, or a link, is left as it is and is an error. Two
    /// programs that make it at the same moment end with the same key: the
    /// key is written to a file of its own first and then linked into
    /// place without replacing one that is there.
    pub fn in_folder(folder: &Path) -> Result<PersonKey> {
        let path = folder.join(KEY_FILE);
        if let Some(key) = read_key(&path)? {
            return Ok(key);
        }
        fs::create_dir_all(folder)
            .with_context(|| format!("und could not make the folder {}", folder.display()))?;
        let key = PersonKey::random();
        let mut name = [0u8; 8];
        getrandom::fill(&mut name).expect("the system gives random bytes");
        let draft = folder.join(format!(".{KEY_FILE}-{}", hex(&name)));
        let mut options = fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let written = options.open(&draft).and_then(|mut file| {
            file.write_all(key.hex().as_bytes())?;
            file.sync_all()
        });
        if let Err(error) = written {
            let _ = fs::remove_file(&draft);
            return Err(error).with_context(|| format!("und could not write {}", path.display()));
        }
        let linked = fs::hard_link(&draft, &path);
        let _ = fs::remove_file(&draft);
        match linked {
            Ok(()) => Ok(key),
            // Another program made it first: use its key.
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                read_key(&path)?.with_context(|| format!("{} was deleted while und was reading it", path.display()))
            }
            // The draft was just written in this folder, so this refusal is
            // the file system's: some (FAT, exFAT, some network shares) have
            // no hard links. The standard library has no rename that never
            // replaces a file, so there is no second way.
            Err(error)
                if matches!(
                    error.kind(),
                    std::io::ErrorKind::Unsupported | std::io::ErrorKind::PermissionDenied
                ) =>
            {
                Err(anyhow::anyhow!(
                    "the drive the folder is on does not allow hard links, which und needs to make the key safely"
                ))
            }
            Err(error) => {
                Err(error).with_context(|| format!("und could not write {}", path.display()))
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

    /// The seal of a database id bound to the project folder `home`
    /// (`home::Home::text`): a copy in another folder does not fit it.
    pub(crate) fn seal_home(&self, id: &str, home: &str) -> String {
        blake3::keyed_hash(&self.0, format!("und map {id}\n{home}").as_bytes())
            .to_hex()
            .to_string()
    }

    /// The seal of the file cache of the database with `id`, written by
    /// a scan of this person into a map someone else made: the cached
    /// facts are then this person's own, though the map is not.
    pub(crate) fn seal_files(&self, id: &str) -> String {
        blake3::keyed_hash(&self.0, format!("und files {id}").as_bytes())
            .to_hex()
            .to_string()
    }
}

/// The key in `path`: `None` when there is no file, an error when the file
/// is a link or holds something else.
fn read_key(path: &Path) -> Result<Option<PersonKey>> {
    match fs::symlink_metadata(path) {
        Ok(meta) if !meta.is_file() => {
            anyhow::bail!("{} is a link or a folder, not a file", path.display())
        }
        Ok(_) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => {
            return Err(error).with_context(|| format!("und could not read {}", path.display()))
        }
    }
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => {
            return Err(error).with_context(|| format!("und could not read {}", path.display()))
        }
    };
    let text = text.trim();
    let mut bytes = [0u8; 32];
    if text.len() != 64 || !is_hex(text) {
        anyhow::bail!("{} does not hold a key that und wrote", path.display());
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
    fn two_programs_that_make_the_key_at_once_get_the_same_one() {
        for round in 0..5 {
            let folder = folder(&format!("race-{round}"));
            let keys: Vec<PersonKey> = std::thread::scope(|scope| {
                let makers: Vec<_> = (0..8)
                    .map(|_| scope.spawn(|| PersonKey::in_folder(&folder).unwrap()))
                    .collect();
                makers
                    .into_iter()
                    .map(|maker| maker.join().unwrap())
                    .collect()
            });
            assert!(keys.iter().all(|key| key == &keys[0]), "round {round}");
            assert_eq!(PersonKey::in_folder(&folder).unwrap(), keys[0]);
            let names: Vec<_> = fs::read_dir(&folder)
                .unwrap()
                .map(|e| e.unwrap().file_name())
                .collect();
            assert_eq!(names, [KEY_FILE], "no draft is left");
            let _ = fs::remove_dir_all(&folder);
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_key_file_that_is_a_link_is_refused() {
        let folder = folder("link");
        fs::create_dir_all(&folder).unwrap();
        let elsewhere = folder.join("elsewhere");
        std::os::unix::fs::symlink(&elsewhere, folder.join(KEY_FILE)).unwrap();
        assert!(PersonKey::in_folder(&folder).is_err());
        assert!(!elsewhere.exists(), "nothing written through the link");
        let _ = fs::remove_dir_all(&folder);
    }

    #[test]
    fn without_a_program_the_key_is_for_this_process_only() {
        // Tests never call `use_person_settings`.
        if std::env::var_os(SETTINGS_VARIABLE).is_none() {
            assert_eq!(key_for_store().unwrap(), key_for_store().unwrap());
        }
    }

    #[test]
    fn the_old_folder_cannot_steer_the_terminal() {
        let said = from_elsewhere("/work/\u{1b}[31mred");
        assert!(!said.contains('\u{1b}'), "{said}");
        assert!(said.contains("/work/\\u{1b}[31mred"), "{said}");
        assert!(from_elsewhere("").starts_with("this map was made for another project,"));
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
