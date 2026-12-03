//! Deletes the stored screenshots of maps that und itself replaced.
//!
//! Screenshots live in the person's settings folder as
//! `screens/<map id>/<content hash>.png` (`screens`). Two copies of one
//! project share a map id, and a project may sit on a drive that is not
//! plugged in, so a missing folder proves nothing. The rule is: when in
//! doubt, keep.
//!
//! `screens.json`, beside the `screens` folder, lists, per map id, the project folders where und
//! listed or added that map's screenshots (`note_seen`), and when und
//! itself replaced the map in that folder (`note_retired`, from
//! `Store::start_fresh`). The images of an id are deleted only when every
//! folder listed for it was retired at least `WAIT_MS` ago, and each of
//! those folders is there now and holds a map with another id. A folder
//! that is missing, unreadable or still holds the id keeps the images, and
//! so does an id the list does not know.
//!
//! Kept forever, on purpose: the images of a project deleted or moved
//! without a fresh scan, of a project on a drive that is gone, of a
//! project whose `.und` folder was deleted, of a map whose screenshots und
//! never listed, and of map folders made before this list existed.
//!
//! One known loss: a copy of a project that was copied with its `.und`
//! folder and never opened in und is not on the list. When the original
//! is scanned with `--fresh`, the copy's screenshots go after `WAIT_MS`.

use std::collections::BTreeMap;
use std::fs::{File, OpenOptions};
use std::path::{Path, PathBuf};

use anyhow::Result;
use rusqlite::{config::DbConfig, Connection, OpenFlags};
use serde::{Deserialize, Serialize};

use crate::explain::strip_controls;
use crate::path_text;
use crate::screens::Shelf;
use crate::store::DATA_DIR;
use crate::trust::is_map_id;
use crate::und_folder::{is_link, read_plain, refuse_links, write_text};

/// How long after und replaced a map its images are kept.
pub const WAIT_MS: i64 = 30 * DAY_MS;
/// The most files one sweep deletes; the rest go in the next one.
pub const FILE_LIMIT: usize = 500;
/// A sweep runs at most once in this time.
pub const DAY_MS: i64 = 24 * 60 * 60 * 1000;
/// `screens.json` is small; a larger one is not und's and is not read.
const LIST_LIMIT: u64 = 4 << 20;
/// How often the list's lock is tried before und gives up for this time.
const LOCK_TRIES: u32 = 20;

#[derive(Debug, Default, Serialize, Deserialize)]
struct MapList {
    /// When the last sweep ran, in milliseconds since 1970.
    #[serde(default)]
    last_sweep: i64,
    #[serde(default)]
    maps: BTreeMap<String, MapEntry>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct MapEntry {
    /// Project folder -> what und knows of the map there.
    #[serde(default)]
    folders: BTreeMap<String, Place>,
}

#[derive(Debug, Default, Clone, Copy, Serialize, Deserialize)]
struct Place {
    /// When und last listed or added this map's screenshots here.
    #[serde(default)]
    seen: i64,
    /// When und itself replaced this map here (`und scan --fresh`).
    #[serde(default)]
    retired: Option<i64>,
}

fn list_path(shelf: &Shelf) -> PathBuf {
    shelf.folder().join("screens.json")
}

/// The list in `shelf`. `None` when it cannot be read as und wrote it:
/// then nothing is noted and nothing is deleted.
fn load(shelf: &Shelf) -> Option<MapList> {
    match read_plain(&list_path(shelf), LIST_LIMIT) {
        Ok(None) => Some(MapList::default()),
        Ok(Some(bytes)) => serde_json::from_slice(&bytes).ok(),
        Err(_) => None,
    }
}

fn save(shelf: &Shelf, list: &MapList) -> Result<()> {
    let text = serde_json::to_string_pretty(list)?;
    write_text(&list_path(shelf), &format!("{text}\n"))
}

/// The lock on `screens.json`, held from reading it to writing it, so
/// that a note made by one und is never lost to another writing the list
/// at the same time: a lost note could make a copy's map look gone.
struct ListLock {
    _file: File,
}

impl ListLock {
    /// `None` when another und holds the lock, or it cannot be taken:
    /// then the caller notes nothing and deletes nothing.
    ///
    /// The lock is tried a few times over `LOCK_TRIES` x 10 ms, never
    /// waited for: a program und starts holds a copy of the open file
    /// for a moment after it starts, and with it the lock.
    fn take(shelf: &Shelf) -> Option<ListLock> {
        let path = shelf.folder().join("screens.lock");
        let file = open_lock_file(&path, true).or_else(|| open_lock_file(&path, false))?;
        // Checked on the open file, so nothing can be swapped in between.
        if !file.metadata().ok()?.is_file() {
            return None;
        }
        for _ in 0..LOCK_TRIES {
            match file.try_lock() {
                Ok(()) => return Some(ListLock { _file: file }),
                Err(std::fs::TryLockError::WouldBlock) => {
                    std::thread::sleep(std::time::Duration::from_millis(10));
                }
                Err(std::fs::TryLockError::Error(_)) => return None,
            }
        }
        None
    }
}

/// Opens the lock file without following a link: made when it is
/// missing (`write`), or only read, for a settings folder und cannot
/// write.
fn open_lock_file(path: &Path, write: bool) -> Option<File> {
    if is_link(path) {
        return None;
    }
    let mut options = OpenOptions::new();
    options.read(true);
    if write {
        // Not truncated, and never written: the file only carries the lock.
        options.write(true).create(true).truncate(false);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW);
    }
    options.open(path).ok()
}

/// The project folder of the map at `db_path`, resolved, when the map is
/// the usual `<project>/.und/graph.db`.
fn project_of(db_path: &Path) -> Option<String> {
    let data = db_path.parent()?;
    if data.file_name()? != DATA_DIR {
        return None;
    }
    let project = data.parent()?.canonicalize().ok()?;
    Some(project.to_string_lossy().into_owned())
}

/// Notes that und listed or added the screenshots of `map` in the project
/// of `db_path`. Seen again after a retirement, the map is back there.
/// Never an error: the list only helps the sweep.
pub(crate) fn note_seen(shelf: &Shelf, map: &str, db_path: &Path, now: i64) {
    if !is_map_id(map) {
        return;
    }
    let Some(project) = project_of(db_path) else {
        return;
    };
    let Some(_lock) = ListLock::take(shelf) else {
        return;
    };
    let Some(mut list) = load(shelf) else {
        return;
    };
    let place = list
        .maps
        .entry(map.to_string())
        .or_default()
        .folders
        .entry(project)
        .or_default();
    // Written at most once a day per folder, so listing stays cheap.
    if place.retired.is_none() && place.seen > 0 && now.saturating_sub(place.seen) < DAY_MS {
        return;
    }
    *place = Place {
        seen: now,
        retired: None,
    };
    let _ = save(shelf, &list);
}

/// Notes that und replaced `map` in the project of `db_path`. Only a map
/// the list already knows there is noted. Never an error.
pub(crate) fn note_retired(shelf: &Shelf, map: &str, db_path: &Path, now: i64) {
    let Some(project) = project_of(db_path) else {
        return;
    };
    let Some(_lock) = ListLock::take(shelf) else {
        return;
    };
    let Some(mut list) = load(shelf) else {
        return;
    };
    let Some(place) = list
        .maps
        .get_mut(map)
        .and_then(|entry| entry.folders.get_mut(&project))
    else {
        return;
    };
    place.retired = Some(now);
    let _ = save(shelf, &list);
}

/// `Store::start_fresh` calls this before it moves aside the map at
/// `db_path`: the old map is noted as retired in the person's settings
/// folder. Nothing happens for a program that named no settings folder.
pub(crate) fn note_fresh(db_path: &Path) {
    if let Ok(Some(folder)) = crate::trust::settings_folder() {
        note_replaced(&Shelf::at(&folder), db_path, now_ms());
    }
}

/// Notes in `shelf` that und is about to replace the map at `db_path`
/// with a new one, at `now`. `note_fresh` with a shelf and a time named.
pub fn note_replaced(shelf: &Shelf, db_path: &Path, now: i64) {
    if let Some(old) = map_id_read_only(db_path) {
        note_retired(shelf, &old, db_path, now);
    }
}

/// The id of the map at `db_path`, read without writing or making
/// anything in its folder: none of `.und`, the database, its `-wal` and
/// `-shm` may be a link, and SQLite opens the file as immutable, so it
/// takes no lock and never touches `-wal` or `-shm`. A map whose id is
/// only in `-wal` reads as its older id or none: then it is kept. `None`
/// when it cannot be read.
fn map_id_read_only(db_path: &Path) -> Option<String> {
    refuse_links(db_path).ok()?;
    if !std::fs::symlink_metadata(db_path).ok()?.is_file() {
        return None;
    }
    // A URI needs the full path: `scan .` names a relative one.
    let full = db_path.canonicalize().ok()?;
    let conn = Connection::open_with_flags(
        immutable_uri(&full)?,
        OpenFlags::SQLITE_OPEN_READ_ONLY
            | OpenFlags::SQLITE_OPEN_URI
            | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .ok()?;
    for (setting, on) in [
        (DbConfig::SQLITE_DBCONFIG_DEFENSIVE, true),
        (DbConfig::SQLITE_DBCONFIG_TRUSTED_SCHEMA, false),
        (DbConfig::SQLITE_DBCONFIG_ENABLE_TRIGGER, false),
        (DbConfig::SQLITE_DBCONFIG_ENABLE_VIEW, false),
    ] {
        conn.set_db_config(setting, on).ok()?;
    }
    conn.query_row("SELECT value FROM meta WHERE key = 'map_id'", [], |row| {
        row.get::<_, String>(0)
    })
    .ok()
}

/// `file:<path>?mode=ro`, with the characters a URI reads
/// differently written as `%xx`. `None` for a path that is not text.
fn immutable_uri(path: &Path) -> Option<String> {
    let text = path.to_str()?;
    // Windows: `\\?\C:\a` and `C:\a` both become `/C:/a`.
    #[cfg(windows)]
    let text = {
        let text = text
            .strip_prefix(r"\\?\")
            .unwrap_or(text)
            .replace('\\', "/");
        if text.starts_with('/') {
            text
        } else {
            format!("/{text}")
        }
    };
    let mut uri = String::from("file:");
    for c in text.chars() {
        match c {
            '%' | '?' | '#' => uri.push_str(&format!("%{:02X}", c as u32)),
            c => uri.push(c),
        }
    }
    uri.push_str("?mode=ro&immutable=1");
    Some(uri)
}

pub(crate) fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |time| time.as_millis() as i64)
}

/// What one sweep removed, and what it could not.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Swept {
    pub maps: Vec<SweptMap>,
    /// One sentence per file or folder that could not be removed.
    pub failed: Vec<String>,
}

#[derive(Debug, PartialEq, Eq)]
pub struct SweptMap {
    pub map: String,
    /// The project folders where und had replaced the map.
    pub folders: Vec<String>,
    /// When und replaced it last, in milliseconds since 1970.
    pub retired: i64,
    pub files: usize,
}

impl Swept {
    /// One line per map, for the person, and one per failure.
    pub fn text(&self, now: i64) -> String {
        let mut out = String::new();
        for map in &self.maps {
            let days = now.saturating_sub(map.retired).max(0) / DAY_MS;
            let first = map.folders.first().map_or("a project", String::as_str);
            let copies = match map.folders.len().saturating_sub(1) {
                0 => String::new(),
                1 => " and 1 copy of it".to_string(),
                n => format!(" and {n} copies of it"),
            };
            out.push_str(&format!(
                "und removed {} stored {} of an older map of {}{copies}, which `und scan --fresh` replaced {days} {} ago\n",
                map.files,
                if map.files == 1 { "screenshot" } else { "screenshots" },
                shown(first),
                if days == 1 { "day" } else { "days" }
            ));
        }
        for failed in &self.failed {
            out.push_str(failed);
            out.push('\n');
        }
        out
    }
}

/// A path for a line of text: no escape codes or line breaks.
fn shown(text: &str) -> String {
    strip_controls(text).replace(['\n', '\r'], " ")
}

/// `sweep` when the last one ran a day ago or more, and the list can be
/// written; `None` otherwise.
/// A `last_sweep` in the future (a clock set back, or a hand-edited
/// file) counts as due.
pub fn sweep_if_due(shelf: &Shelf, now: i64) -> Option<Swept> {
    let _lock = ListLock::take(shelf)?;
    let mut list = load(shelf)?;
    let since = now.saturating_sub(list.last_sweep);
    if list.maps.is_empty() || (0..DAY_MS).contains(&since) {
        return None;
    }
    list.last_sweep = now;
    // A settings folder und cannot write gets no sweep that would only
    // fail, and none again at every scan.
    save(shelf, &list).ok()?;
    Some(sweep_locked(shelf, list, now))
}

/// Deletes the images of every map whose replacement is proven (see the
/// module's text), at most `FILE_LIMIT` files. Nothing when another und
/// is writing the list.
pub fn sweep(shelf: &Shelf, now: i64) -> Swept {
    let Some(_lock) = ListLock::take(shelf) else {
        return Swept::default();
    };
    match load(shelf) {
        Some(list) => sweep_locked(shelf, list, now),
        None => Swept::default(),
    }
}

/// `sweep`, with the list's lock held and the list read.
fn sweep_locked(shelf: &Shelf, mut list: MapList, now: i64) -> Swept {
    let mut swept = Swept::default();
    let screens = shelf.folder().join("screens");
    // `screens` must be a plain folder whose path reads as a plain path:
    // nothing is followed out of it.
    if !path_text::is_plain(&screens.to_string_lossy()) || is_link(&screens) {
        return swept;
    }
    let Ok(real_screens) = screens.canonicalize() else {
        return swept;
    };
    let mut budget = FILE_LIMIT;
    let ids: Vec<String> = list.maps.keys().cloned().collect();
    let mut changed = false;
    for id in ids {
        if budget == 0 {
            break;
        }
        let Some(retired) = proven_gone(&id, &list.maps[&id], now) else {
            continue;
        };
        let (files, done) = match empty_map_folder(&real_screens, &id, &mut budget) {
            Ok(result) => result,
            Err(sentence) => {
                swept.failed.push(sentence);
                continue;
            }
        };
        let folders = list.maps[&id].folders.keys().cloned().collect();
        if done {
            list.maps.remove(&id);
            changed = true;
        }
        if files > 0 {
            swept.maps.push(SweptMap {
                map: id,
                folders,
                retired,
                files,
            });
        }
    }
    if changed {
        if let Err(error) = save(shelf, &list) {
            swept.failed.push(format!(
                "und could not update {} ({}). it tries again after a later scan",
                shown(&list_path(shelf).to_string_lossy()),
                error.root_cause()
            ));
        }
    }
    swept
}

/// When und last replaced `id`, if every folder listed for it was
/// replaced by und at least `WAIT_MS` ago, and each is there now with a
/// map of another id. `None` (keep) in every other case.
fn proven_gone(id: &str, entry: &MapEntry, now: i64) -> Option<i64> {
    if !is_map_id(id) || entry.folders.is_empty() {
        return None;
    }
    let mut last = 0;
    for (project, place) in &entry.folders {
        let retired = place.retired?;
        if now.saturating_sub(retired) < WAIT_MS || !path_text::is_plain(project) {
            return None;
        }
        let db = Path::new(project).join(DATA_DIR).join("graph.db");
        if map_id_read_only(&db)? == id {
            return None;
        }
        last = last.max(retired);
    }
    Some(last)
}

/// Deletes up to `budget` images in `screens/<id>`, then the folder when
/// it is empty. Only plain files and links named `<64 hex>.png` directly
/// inside are deleted, a link by its own name; anything else is left, and
/// so is the folder then. The number deleted, and whether the folder is
/// gone.
fn empty_map_folder(
    real_screens: &Path,
    id: &str,
    budget: &mut usize,
) -> Result<(usize, bool), String> {
    let folder = real_screens.join(id);
    let folder_shown = || shown(&folder.to_string_lossy());
    let Ok(meta) = std::fs::symlink_metadata(&folder) else {
        // Already gone.
        return Ok((0, true));
    };
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return Err(format!(
            "{} is not a plain folder, so und left it as it is",
            folder_shown()
        ));
    }
    // The resolved folder must still be `screens/<id>`.
    let real = folder
        .canonicalize()
        .map_err(|error| format!("und could not look into {} ({error})", folder_shown()))?;
    if real.parent() != Some(real_screens) || real.file_name() != Some(id.as_ref()) {
        return Err(format!(
            "{} is not where und keeps screenshots, so und left it as it is",
            folder_shown()
        ));
    }
    let entries = std::fs::read_dir(&real)
        .map_err(|error| format!("und could not look into {} ({error})", folder_shown()))?;
    let mut removed = 0;
    let mut left = false;
    for entry in entries {
        let Ok(entry) = entry else {
            left = true;
            continue;
        };
        let name = entry.file_name();
        let path = real.join(&name);
        let named_right = name.to_str().is_some_and(is_image_name);
        let plain = std::fs::symlink_metadata(&path)
            .is_ok_and(|meta| meta.is_file() || meta.file_type().is_symlink());
        if !named_right || !plain {
            left = true;
            continue;
        }
        if *budget == 0 {
            return Ok((removed, false));
        }
        // `remove_file` deletes a link itself, never what it points at.
        if let Err(error) = std::fs::remove_file(&path) {
            let sentence = format!(
                "und could not remove {} ({error}). it tries again after a later scan",
                shown(&path.to_string_lossy())
            );
            return if removed > 0 {
                Ok((removed, false))
            } else {
                Err(sentence)
            };
        }
        removed += 1;
        *budget -= 1;
    }
    if left {
        return Ok((removed, false));
    }
    match std::fs::remove_dir(&real) {
        Ok(()) => Ok((removed, true)),
        // Emptied but still there: the next sweep removes it.
        Err(_) => Ok((removed, false)),
    }
}

fn is_image_name(name: &str) -> bool {
    name.strip_suffix(".png").is_some_and(|hash| {
        hash.len() == 64
            && hash
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_path_becomes_an_immutable_uri_that_reads_as_the_same_path() {
        #[cfg(unix)]
        assert_eq!(
            immutable_uri(Path::new("/a b/50%?#/.und/graph.db")).unwrap(),
            "file:/a b/50%25%3F%23/.und/graph.db?mode=ro&immutable=1"
        );
        #[cfg(windows)]
        {
            let uri = "file:/C:/a/.und/graph.db?mode=ro&immutable=1";
            assert_eq!(
                immutable_uri(Path::new(r"C:\a\.und\graph.db")).unwrap(),
                uri
            );
            assert_eq!(
                immutable_uri(Path::new(r"\\?\C:\a\.und\graph.db")).unwrap(),
                uri
            );
        }
    }
}
