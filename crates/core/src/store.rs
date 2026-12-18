//! Saves and loads everything in one SQLite file: `.und/graph.db`.
//!
//! Tables:
//! - `files`  the cache: facts of each source file, keyed by content hash
//! - `nodes`  the graph's nodes
//! - `edges`  the graph's edges
//! - `meta`   small settings such as the extractor version
//!
//! Older tables for AI words (`summaries`, `lessons`, `group_names`) and
//! the tables of features a coding agent found (`features`,
//! `feature_files`, `explain_runs`; see `explain.rs`) and of the person's
//! own changes to them (`feature_edits`, `function_moves`)
//! are kept apart from the exact facts above, so a caller always knows
//! which words an AI wrote.

mod explain;
mod graph;
mod screens;
#[cfg(test)]
mod tests;

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use anyhow::{bail, Result};
use rusqlite::{params, Connection, TransactionBehavior};

use crate::explain::FeatureBody;
use crate::extract::EXTRACTOR_VERSION;
use crate::home::{path_text, root_of, Home};
use crate::trust::{is_map_id, key_for_store, new_map_id, FromElsewhere, NotYours, PersonKey};
use crate::und_folder::{
    make_folder, open_database, refuse_links, remove, set_disk_wait, switch_to_wal, DiskWait,
};

use screens::ScreensSchema;

/// The name a foreign map that `Store::start_fresh` replaced keeps, after the
/// name of the map file and a dot.
pub const ASIDE: &str = "from-someone";

/// The name a corrupt map that `Store::start_fresh` replaced keeps, after the
/// name of the map file and a dot.
pub const CORRUPT_ASIDE: &str = "corrupt";

/// True when `db_path` exists as a regular file and cannot be read as a
/// healthy SQLite database (for example, non-database bytes or a truncated or
/// damaged file).
fn is_corrupt_database(db_path: &Path) -> bool {
    let Ok(meta) = std::fs::symlink_metadata(db_path) else {
        return false;
    };
    if !meta.is_file() {
        return false;
    }
    let flags =
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let conn = match Connection::open_with_flags(db_path, flags) {
        Ok(conn) => conn,
        Err(err) => return crate::trust::is_broken_map(&err.into()),
    };
    match conn.query_row("PRAGMA quick_check(1)", [], |row| row.get::<_, String>(0)) {
        Ok(status) => status != "ok",
        Err(err) => crate::trust::is_broken_map(&err.into()),
    }
}

/// Moves the map at `db_path` and its `-wal` and `-shm` files to a name
/// no file has yet: `<name>.<label>-<seconds>`, with `-2`, `-3` and
/// so on after it when that is taken. A link is moved itself, never what
/// it points at. Returns the new path of the map, `None` when there was no
/// map.
///
/// All three move, or none: the map file first (on Windows another open
/// connection keeps it from moving, and then nothing has moved), and when
/// a later one cannot move, the ones moved already go back. A map split
/// from its `-wal` would lose its latest commits.
#[cfg_attr(not(test), allow(dead_code))]
fn move_aside(db_path: &Path) -> Result<Option<PathBuf>> {
    move_aside_as(db_path, ASIDE)
}

fn move_aside_as(db_path: &Path, label: &str) -> Result<Option<PathBuf>> {
    move_aside_with_label(db_path, label, &|from, to| std::fs::rename(from, to))
}

/// `move_aside`, with the rename given, so a test can make one fail.
#[cfg_attr(not(test), allow(dead_code))]
fn move_aside_with(
    db_path: &Path,
    rename: &dyn Fn(&Path, &Path) -> std::io::Result<()>,
) -> Result<Option<PathBuf>> {
    move_aside_with_label(db_path, ASIDE, rename)
}

fn move_aside_with_label(
    db_path: &Path,
    label: &str,
    rename: &dyn Fn(&Path, &Path) -> std::io::Result<()>,
) -> Result<Option<PathBuf>> {
    let with = |path: &Path, suffix: &str| {
        let mut name = path.as_os_str().to_owned();
        name.push(suffix);
        PathBuf::from(name)
    };
    let there = |path: &Path| std::fs::symlink_metadata(path).is_ok();
    if !["", "-wal", "-shm"]
        .iter()
        .any(|s| there(&with(db_path, s)))
    {
        return Ok(None);
    }
    let seconds = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_secs());
    let base = with(db_path, &format!(".{label}-{seconds}"));
    let mut aside = base.clone();
    let mut n = 1;
    while ["", "-wal", "-shm"].iter().any(|s| there(&with(&aside, s))) {
        n += 1;
        aside = with(&base, &format!("-{n}"));
    }
    let mut moved: Vec<(PathBuf, PathBuf)> = Vec::new();
    for suffix in ["", "-wal", "-shm"] {
        let from = with(db_path, suffix);
        if !there(&from) {
            continue;
        }
        let to = with(&aside, suffix);
        if let Err(error) = rename(&from, &to) {
            // Back where they were, the last one first.
            for (back_from, back_to) in moved.iter().rev() {
                let _ = rename(back_to, back_from);
            }
            bail!(
                "und could not move {} to {}, so it left the map as it was: {error}",
                from.display(),
                to.display()
            );
        }
        moved.push((from, to));
    }
    Ok(Some(aside))
}

/// Folder (inside the scanned project) that holds our data.
pub const DATA_DIR: &str = ".und";

/// Where und keeps a project's map.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MapLocation {
    /// Inside the project's `.und` folder (or an explicit `--db` path).
    InProject,
    /// Inside und's private cache folder because the project's `.und`
    /// folder could not be written. Holds the map file path.
    InCache(PathBuf),
}

impl MapLocation {
    /// True when the map lives in und's private cache folder.
    pub fn is_in_cache(&self) -> bool {
        matches!(self, MapLocation::InCache(_))
    }
}

/// The keys of `meta` whose values an agent or a person wrote (`und
/// enrich`'s tour among them). In a database someone else made they read
/// as missing and cannot be written.
const WORD_KEYS: [&str; 8] = [
    "explain_summary",
    "explain_recipe",
    "explain_agent",
    "recipe_edits",
    "shown_by",
    "explain_words",
    "tour",
    "words_dropped",
];

/// Prefix of `meta` keys that hold agent-written explanations of a diff.
const CHANGE_EXPLAIN_META_PREFIX: &str = "change_explain:";

fn is_word_key(key: &str) -> bool {
    WORD_KEYS.contains(&key) || key.starts_with(CHANGE_EXPLAIN_META_PREFIX)
}

/// How long a connection waits for another und program that is writing to
/// the same map, before it gives up with "database is busy". Set on every
/// connection in `Store::open`, and only there.
pub const BUSY_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10);

fn is_sqlite_busy(error: &anyhow::Error) -> bool {
    error.chain().any(|cause| {
        matches!(
            cause.downcast_ref::<rusqlite::Error>(),
            Some(rusqlite::Error::SqliteFailure(failure, _))
                if matches!(
                    failure.code,
                    rusqlite::ErrorCode::DatabaseBusy | rusqlite::ErrorCode::DatabaseLocked
                )
        )
    })
}

pub struct Store {
    conn: Connection,
    path: PathBuf,
    /// The database was made by the person running und (`trust.rs`).
    /// When not, what an agent or a person wrote in it reads as nothing,
    /// and nothing of the kind is written to it.
    mine: bool,
    /// The person's own map, made for the project in this folder, not
    /// here (`home.rs`): its old folder. Then `mine` is false until a
    /// scan finds that it is the same project.
    home_from: Option<String>,
    /// The key the map is judged with, to bind it to a new home.
    key: PersonKey,
    /// The person's own map sealed before maps had a home, in a project
    /// folder: the next scan binds it here only when it is this project's
    /// code (`settle_home`).
    unbound: bool,
    /// The file cache (`files`) was written by a scan of this person: in
    /// their own map always, in a map someone else made once their scan
    /// replaced the cache and sealed it (`files_seal`). Only then is it
    /// read (`cached_files`).
    files_mine: bool,
    /// The seal this person gives the file cache of this map, `None` for a
    /// map without an id.
    files_seal: Option<String>,
    /// Schema capability of the `screens` table on this connection.
    screens_schema: ScreensSchema,
    /// The file is in WAL mode. Only then may a commit skip waiting for
    /// the disk (`DiskWait`).
    wal: bool,
    /// The map lives in und's private cache folder because the project's
    /// `.und` folder could not be written.
    in_cache: bool,
}

/// A file's cached facts, still as JSON text, with stat metadata and
/// per-definition body hashes from the last scan that read it.
pub struct CachedFile {
    pub hash: String,
    pub facts_json: String,
    pub size: Option<u64>,
    pub mtime_ns: Option<i64>,
    pub body_hashes: Option<Vec<Option<String>>>,
    pub symbols: Option<usize>,
    pub imports: Option<usize>,
}

/// Lightweight per-file stat and summary counts used to check whether an
/// unchanged rescan can skip loading `files.facts` altogether.
pub struct CachedFileStat {
    pub lang: String,
    pub size: Option<u64>,
    pub mtime_ns: Option<i64>,
    pub has_body_hashes: bool,
    pub symbols: Option<usize>,
    pub imports: Option<usize>,
}

/// Cached line count and stat metadata for a non-code file.
pub struct CachedOtherFile {
    pub size: u64,
    pub mtime_ns: Option<i64>,
    pub loc: Option<u32>,
}

/// A file whose facts were just extracted and must be saved.
pub struct FileToSave<'a> {
    pub path: &'a str,
    pub hash: &'a str,
    pub lang: &'a str,
    pub facts_json: String,
}

/// A code file whose facts and stat cache entries must be inserted or replaced.
pub struct CachedCodeToSave<'a> {
    pub path: &'a str,
    pub hash: &'a str,
    pub lang: &'a str,
    pub facts_json: &'a str,
    pub size: Option<u64>,
    pub mtime_ns: Option<i64>,
    pub body_hashes_json: Option<&'a str>,
    pub symbols: Option<usize>,
    pub imports: Option<usize>,
}

/// Stat metadata, body hashes, and counts for a code file whose content hash
/// did not change.
pub struct CodeStatToSave<'a> {
    pub path: &'a str,
    pub size: u64,
    pub mtime_ns: Option<i64>,
    pub body_hashes_json: &'a str,
    pub symbols: usize,
    pub imports: usize,
}

/// Line count and stat metadata for a non-code file.
pub struct OtherFileToSave<'a> {
    pub path: &'a str,
    pub size: u64,
    pub mtime_ns: Option<i64>,
    pub loc: Option<u32>,
}

/// All cache updates computed by a scan.
pub struct ScanCacheSave<'a> {
    pub changed: &'a [CachedCodeToSave<'a>],
    pub stat_updates: &'a [CodeStatToSave<'a>],
    pub removed: &'a [String],
    pub other_changed: &'a [OtherFileToSave<'a>],
    pub other_removed: &'a [String],
    pub scan_started_ns: Option<i64>,
    pub scan_summary_json: Option<&'a str>,
}

/// One row of a query answer: an edge with both of its ends.
#[derive(Debug, Clone)]
pub struct EdgeRow {
    pub src: String,
    pub dst: String,
    pub kind: String,
    pub confidence: String,
    pub line: Option<u32>,
}

impl Store {
    /// The default database path for a project.
    pub fn default_path(root: &Path) -> PathBuf {
        root.join(DATA_DIR).join("graph.db")
    }

    /// Open the database, creating it (and its folder) if needed.
    pub fn open(db_path: &Path) -> Result<Store> {
        Store::open_as(db_path, &key_for_store()?).map_err(|error| {
            if crate::trust::is_read_only(&error) {
                crate::trust::ReadOnlyMap::at(db_path).into()
            } else if crate::trust::is_broken_map(&error) {
                crate::trust::BrokenMap.into()
            } else {
                error
            }
        })
    }

    /// Open the map of the project in `root`, creating it if needed. Uses
    /// `<root>/.und/graph.db` when writable; when the project folder, `.und`
    /// or `graph.db` is read-only, falls back to und's private cache folder
    /// (`<cache>/und/maps/<hash>/graph.db`). If the cache folder is not
    /// configured or is also read-only, returns `trust::ReadOnlyMap`.
    /// Symlinks (`trust::LinkedMap`) and corrupt writable maps
    /// (`trust::BrokenMap`) are still refused without falling back.
    pub fn open_for_project(root: &Path) -> Result<Store> {
        let project_db = Store::default_path(root);
        match Store::open(&project_db) {
            Ok(store) => Ok(store),
            Err(err) if crate::trust::is_read_only(&err) => {
                let cache_db = match crate::und_folder::cache_map_path(root, true) {
                    Ok(Some(path)) => path,
                    Ok(None) => return Err(err),
                    Err(cache_err) if crate::trust::is_read_only(&cache_err) => return Err(err),
                    Err(cache_err) => return Err(cache_err),
                };
                match Store::open(&cache_db) {
                    Ok(mut store) => {
                        store.in_cache = true;
                        Ok(store)
                    }
                    Err(cache_err) if crate::trust::is_read_only(&cache_err) => Err(err),
                    Err(cache_err) => Err(cache_err),
                }
            }
            Err(err) => Err(err),
        }
    }

    /// Open an existing map of the project in `root` without creating one:
    /// `<root>/.und/graph.db` when present and writable, or an existing
    /// cached map in und's private cache folder when `.und` cannot be
    /// written. Returns `Ok(None)` when the project has no map yet.
    pub fn open_existing_for_project(root: &Path) -> Result<Option<Store>> {
        let project_db = Store::default_path(root);
        refuse_links(&project_db)?;
        if std::fs::symlink_metadata(&project_db).is_ok() {
            return match Store::open(&project_db) {
                Ok(store) => Ok(Some(store)),
                Err(err) if crate::trust::is_read_only(&err) => {
                    let cache_db = match crate::und_folder::cache_map_path(root, false) {
                        Ok(Some(path)) => path,
                        Ok(None) => return Err(err),
                        Err(cache_err) if crate::trust::is_read_only(&cache_err) => {
                            return Err(err)
                        }
                        Err(cache_err) => return Err(cache_err),
                    };
                    if std::fs::symlink_metadata(&cache_db).is_err() {
                        return Ok(None);
                    }
                    match Store::open(&cache_db) {
                        Ok(mut store) => {
                            store.in_cache = true;
                            Ok(Some(store))
                        }
                        Err(cache_err) if crate::trust::is_read_only(&cache_err) => Err(err),
                        Err(cache_err) => Err(cache_err),
                    }
                }
                Err(err) => Err(err),
            };
        }
        if crate::und_folder::project_is_read_only(root)? {
            let Some(cache_db) = crate::und_folder::cache_map_path(root, false)? else {
                return Ok(None);
            };
            if std::fs::symlink_metadata(&cache_db).is_err() {
                return Ok(None);
            }
            return match Store::open(&cache_db) {
                Ok(mut store) => {
                    store.in_cache = true;
                    Ok(Some(store))
                }
                Err(cache_err) if crate::trust::is_read_only(&cache_err) => {
                    Err(crate::trust::ReadOnlyMap::at(&project_db).into())
                }
                Err(cache_err) => Err(cache_err),
            };
        }
        Ok(None)
    }

    /// Move the database at `db_path` aside and make a new, empty one of
    /// the person's own. A scan fills it. Nothing is deleted: the old map
    /// and its `-wal` and `-shm` files keep their contents under
    /// `graph.db.from-someone-<seconds since 1970>` (for a foreign/readable
    /// map, `ASIDE`) or `graph.db.corrupt-<seconds since 1970>` (for a
    /// broken or unreadable map, `CORRUPT_ASIDE`) in the same folder.
    pub fn start_fresh(db_path: &Path) -> Result<Store> {
        // Without the person's key, the new map would be no one's: move
        // nothing.
        let key = key_for_store()?;
        // Through a linked `.und`, the files moved would be elsewhere.
        refuse_links(db_path)?;
        let label = if is_corrupt_database(db_path) {
            CORRUPT_ASIDE
        } else {
            ASIDE
        };
        // The old map's screenshots may go later, once und can prove the
        // map is gone everywhere (`screen_sweep`).
        crate::screen_sweep::note_fresh(db_path);
        move_aside_as(db_path, label)?;
        Store::open_as(db_path, &key)
    }

    /// True when the person running und made this database. When false,
    /// the features, summaries, lessons, names and choices in it read as
    /// none, and `trust::NotYours` is the error of every write of them.
    pub fn is_mine(&self) -> bool {
        self.mine
    }

    /// True when the file cache (`files`, `other_files`) was written by
    /// this person's scan.
    pub(crate) fn files_are_mine(&self) -> bool {
        self.files_mine
    }

    /// True when this map can take the stat-only unchanged rescan path:
    /// owned here, sealed file cache, and not an unbound pre-home map.
    pub(crate) fn can_fast_rescan(&self) -> bool {
        self.mine && self.files_mine && !self.unbound
    }

    /// `Store::open` as the person with `key`.
    pub fn open_as(db_path: &Path, key: &PersonKey) -> Result<Store> {
        // Concurrent opens on a brand-new database can hit transient
        // SQLITE_BUSY/SQLITE_LOCKED during WAL journal-mode transition or
        // initial DDL where SQLite does not wait for `busy_timeout`. Retry
        // up to `BUSY_TIMEOUT`.
        let started = std::time::Instant::now();
        let mut wait = std::time::Duration::from_millis(10);
        loop {
            match Store::open_as_once(db_path, key) {
                Ok(store) => return Ok(store),
                Err(error) if is_sqlite_busy(&error) && started.elapsed() < BUSY_TIMEOUT => {
                    std::thread::sleep(wait);
                    wait = (wait * 2).min(std::time::Duration::from_millis(50));
                }
                Err(error) => return Err(error),
            }
        }
    }

    fn open_as_once(db_path: &Path, key: &PersonKey) -> Result<Store> {
        // A `.und` folder that came with a project could point und, through
        // a link, at any file of the person.
        if let Some(dir) = db_path.parent() {
            make_folder(dir)?;
        }
        let (conn, made_now, _open_lock) = open_database(db_path)?;
        // Before the first statement: switching to WAL is a write too.
        conn.busy_timeout(BUSY_TIMEOUT)?;
        set_disk_wait(&conn, DiskWait::Full)?;
        let wal = switch_to_wal(&conn)?;
        // Making the tables and the upgrades below can be done again: in
        // WAL mode they do not wait for the disk. See `DiskWait`.
        if wal {
            set_disk_wait(&conn, DiskWait::Normal)?;
        }
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);
             CREATE TABLE IF NOT EXISTS files (
                 path TEXT PRIMARY KEY,
                 hash TEXT NOT NULL,
                 lang TEXT NOT NULL,
                 facts TEXT NOT NULL,
                 size INTEGER,
                 mtime_ns INTEGER,
                 body_hashes TEXT,
                 symbols INTEGER,
                 imports INTEGER
             );
             CREATE TABLE IF NOT EXISTS other_files (
                 path TEXT PRIMARY KEY,
                 size INTEGER NOT NULL,
                 mtime_ns INTEGER,
                 loc INTEGER
             );
             CREATE TABLE IF NOT EXISTS nodes (
                 id TEXT PRIMARY KEY,
                 kind TEXT NOT NULL,
                 subkind TEXT,
                 name TEXT NOT NULL,
                 path TEXT,
                 start_line INTEGER,
                 end_line INTEGER,
                 parent TEXT,
                 exported INTEGER NOT NULL,
                 signature TEXT,
                 doc TEXT,
                 loc INTEGER,
                 body_hash TEXT
             );
             CREATE INDEX IF NOT EXISTS nodes_name ON nodes(name);
             CREATE INDEX IF NOT EXISTS nodes_parent ON nodes(parent);
             CREATE TABLE IF NOT EXISTS edges (
                 src TEXT NOT NULL,
                 dst TEXT NOT NULL,
                 kind TEXT NOT NULL,
                 confidence TEXT NOT NULL,
                 line INTEGER,
                 PRIMARY KEY (src, dst, kind)
             );
             CREATE INDEX IF NOT EXISTS edges_dst ON edges(dst, kind);
             CREATE TABLE IF NOT EXISTS summaries (
                 path TEXT PRIMARY KEY,
                 hash TEXT NOT NULL,
                 summary TEXT NOT NULL
             );
             CREATE TABLE IF NOT EXISTS lessons (
                 path TEXT PRIMARY KEY,
                 hash TEXT NOT NULL,
                 lesson TEXT NOT NULL
             );
             CREATE TABLE IF NOT EXISTS group_names (
                 key TEXT PRIMARY KEY,
                 name TEXT NOT NULL,
                 about TEXT
             );
             CREATE TABLE IF NOT EXISTS features (
                 key TEXT PRIMARY KEY,
                 name TEXT NOT NULL,
                 about TEXT NOT NULL,
                 place INTEGER NOT NULL,
                 body TEXT NOT NULL,
                 agent TEXT NOT NULL,
                 made_at INTEGER NOT NULL,
                 run INTEGER NOT NULL
             );
             CREATE TABLE IF NOT EXISTS feature_files (
                 key TEXT NOT NULL,
                 path TEXT NOT NULL,
                 hash TEXT NOT NULL,
                 PRIMARY KEY (key, path)
             );
             CREATE TABLE IF NOT EXISTS explain_runs (
                 run INTEGER PRIMARY KEY,
                 agent TEXT NOT NULL,
                 agent_version TEXT,
                 started_at INTEGER NOT NULL,
                 finished_at INTEGER,
                 estimate INTEGER NOT NULL,
                 used INTEGER,
                 used_exact INTEGER NOT NULL DEFAULT 0,
                 outcome TEXT NOT NULL
             );
             CREATE TABLE IF NOT EXISTS screens (
                 id INTEGER PRIMARY KEY AUTOINCREMENT,
                 image_hash TEXT NOT NULL,
                 function TEXT NOT NULL,
                 file TEXT NOT NULL,
                 file_hash TEXT NOT NULL,
                 source TEXT NOT NULL,
                 label TEXT,
                 added_at INTEGER NOT NULL,
                 kind TEXT NOT NULL DEFAULT 'ui_screen',
                 caption TEXT,
                 cell_ref TEXT,
                 fallback_file TEXT,
                 table_json TEXT
             );
             CREATE INDEX IF NOT EXISTS screens_file_source ON screens(file, source);
             CREATE TABLE IF NOT EXISTS feature_edits (
                 key TEXT NOT NULL,
                 field TEXT NOT NULL,
                 value TEXT NOT NULL,
                 PRIMARY KEY (key, field)
             );
             CREATE TABLE IF NOT EXISTS function_moves (
                 function TEXT PRIMARY KEY,
                 feature TEXT NOT NULL,
                 hash TEXT NOT NULL
             );",
        )?;

        let mut store = Store {
            conn,
            path: db_path.to_path_buf(),
            mine: false,
            home_from: None,
            key: key.clone(),
            unbound: false,
            files_mine: false,
            files_seal: None,
            screens_schema: ScreensSchema::V2Visuals,
            wal,
            in_cache: crate::und_folder::is_cache_map_path(db_path),
        };

        // Upgrade older databases that predate `nodes.loc` or `nodes.body_hash`.
        // The new columns fill at the next scan, so the cached graph hash is cleared.
        if ensure_columns(
            &store.conn,
            "nodes",
            &[("loc", "INTEGER"), ("body_hash", "TEXT")],
        )? {
            store.forget_graph_hash()?;
        }

        // Upgrade older databases that predate `files` stat-cache columns.
        ensure_columns(
            &store.conn,
            "files",
            &[
                ("size", "INTEGER"),
                ("mtime_ns", "INTEGER"),
                ("body_hashes", "TEXT"),
                ("symbols", "INTEGER"),
                ("imports", "INTEGER"),
            ],
        )?;

        // Atomically upgrade `screens` from older schemas (`label`, unified visual columns).
        store.screens_schema = store.upgrade_screens_schema()?;

        // Facts made by an older extractor are no longer trusted. Check and
        // update inside an immediate transaction so two concurrent opens
        // never clear files that the other just saved.
        let current = EXTRACTOR_VERSION.to_string();
        if store.meta("extractor_version")?.as_deref() != Some(current.as_str()) {
            let tx = store
                .conn
                .transaction_with_behavior(TransactionBehavior::Immediate)?;
            let stored: Option<String> = {
                let mut stmt =
                    tx.prepare("SELECT value FROM meta WHERE key = 'extractor_version'")?;
                let mut rows = stmt.query([])?;
                match rows.next()? {
                    Some(row) => Some(row.get(0)?),
                    None => None,
                }
            };
            if stored.as_deref() != Some(current.as_str()) {
                tx.execute("DELETE FROM files", [])?;
                tx.execute(
                    "INSERT INTO meta (key, value) VALUES ('extractor_version', ?1)
                     ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                    params![current],
                )?;
            }
            tx.commit()?;
        }
        // From here on, every commit waits until it is on the disk, except
        // the scan's own (`save_scan`): the words, edits, screenshots and
        // choices in this file cannot be made again by a scan.
        set_disk_wait(&store.conn, DiskWait::Full)?;
        store.mine = store.whose(key, made_now)?;
        store.files_seal = store
            .meta("map_id")?
            .filter(|id| is_map_id(id))
            .map(|id| key.seal_files(&id));
        store.files_mine = store.mine
            || (store.files_seal.is_some() && store.meta("files_seal")? == store.files_seal);
        Ok(store)
    }

    /// Reads `map_id`, `map_seal`, and `map_home` in a single query so callers
    /// always observe one consistent snapshot across concurrent seals/binds.
    fn seal_meta(conn: &Connection) -> Result<(Option<String>, Option<String>, Option<String>)> {
        let mut stmt = conn.prepare(
            "SELECT key, value FROM meta WHERE key IN ('map_id', 'map_seal', 'map_home')",
        )?;
        let mut rows = stmt.query([])?;
        let mut id = None;
        let mut seal = None;
        let mut home = None;
        while let Some(row) = rows.next()? {
            let key: String = row.get(0)?;
            let value: String = row.get(1)?;
            match key.as_str() {
                "map_id" => id = Some(value),
                "map_seal" => seal = Some(value),
                "map_home" => home = Some(value),
                _ => {}
            }
        }
        Ok((id, seal, home))
    }

    /// Whether the database is the person's with `key`: its seal fits. A
    /// database made before seals existed is sealed now when it holds
    /// nothing an agent or a person wrote in the explain tables, as every
    /// database of und 0.1.0; one that holds such words is not.
    fn whose(&mut self, key: &PersonKey, made_now: bool) -> Result<bool> {
        let judge_sealed =
            |this: &mut Self, id: &str, seal: &str, home_text: Option<&str>| -> Result<bool> {
                let Some(text) = home_text else {
                    // Sealed before maps had a home: the next scan binds it
                    // here when it is this project's code (`settle_home`).
                    let mine = key.seal(id) == seal;
                    this.unbound = mine && root_of(&this.path).is_some();
                    return Ok(mine);
                };
                if key.seal_home(id, text) != seal {
                    return Ok(false);
                }
                let (Some(home), Some(root)) = (Home::from_text(text), root_of(&this.path)) else {
                    return Ok(true);
                };
                if home.path == path_text(&root) {
                    return Ok(true);
                }
                // The folder moved, or the map was copied: the next scan
                // tells (`settle_home`); until then nothing of it shows.
                this.home_from = Some(home.path);
                Ok(false)
            };
        match Self::seal_meta(&self.conn)? {
            (Some(id), Some(seal), home_text) if is_map_id(&id) => {
                judge_sealed(self, &id, &seal, home_text.as_deref())
            }
            (None, None, _) => {
                // Take the write lock and re-read `map_id`/`map_seal` so two
                // concurrent opens on a brand-new database never race to
                // write mismatched seals or overwrite each other's id.
                let beside = if made_now {
                    Vec::new()
                } else {
                    self.beside_unknown_files()
                };
                let files_there = beside
                    .iter()
                    .any(|path| std::fs::symlink_metadata(path).is_ok());
                let tx = self
                    .conn
                    .transaction_with_behavior(TransactionBehavior::Immediate)?;
                match Self::seal_meta(&tx)? {
                    (Some(id), Some(seal), home_text) if is_map_id(&id) => {
                        drop(tx);
                        return judge_sealed(self, &id, &seal, home_text.as_deref());
                    }
                    (None, None, _) => {}
                    _ => return Ok(false),
                }
                let words: i64 = tx.query_row(
                    "SELECT (SELECT COUNT(*) FROM features) + (SELECT COUNT(*) FROM feature_edits)
                          + (SELECT COUNT(*) FROM function_moves)
                          + (SELECT COUNT(*) FROM explain_runs)
                          + (SELECT COUNT(*) FROM meta WHERE key IN ('explain_summary',
                             'explain_recipe', 'explain_agent', 'recipe_edits', 'shown_by',
                             'explain_words'))",
                    [],
                    |row| row.get(0),
                )?;
                if words > 0 {
                    return Ok(false);
                }
                if !made_now {
                    let old_words: i64 = tx.query_row(
                        "SELECT (SELECT COUNT(*) FROM summaries) + (SELECT COUNT(*) FROM lessons)
                              + (SELECT COUNT(*) FROM group_names)
                              + (SELECT COUNT(*) FROM meta WHERE key = 'tour' OR key LIKE 'change_explain:%')
                              + (SELECT COUNT(*) FROM screens)",
                        [],
                        |row| row.get(0),
                    )?;
                    tx.execute_batch(
                        "DELETE FROM files; DELETE FROM other_files; DELETE FROM summaries; DELETE FROM lessons;
                         DELETE FROM group_names; DELETE FROM meta WHERE key IN ('tour', 'scan_started_ns', 'scan_summary') OR key LIKE 'change_explain:%';
                         DELETE FROM screens;",
                    )?;
                    if old_words > 0 || files_there {
                        tx.execute(
                            "INSERT OR REPLACE INTO meta (key, value) VALUES ('words_dropped', '1')",
                            [],
                        )?;
                    }
                }
                let id = new_map_id();
                for (k, value) in [("map_seal", key.seal(&id)), ("map_id", id)] {
                    tx.execute(
                        "INSERT INTO meta (key, value) VALUES (?1, ?2)
                         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                        params![k, value],
                    )?;
                }
                tx.commit()?;
                for path in &beside {
                    // A link is removed itself; what it points at stays.
                    remove(path)?;
                }
                Ok(true)
            }
            _ => Ok(false),
        }
    }

    /// Binds the map with `id` to `home`: its home and seal are written.
    fn bind(&mut self, key: &PersonKey, id: &str, home: &Home) -> Result<()> {
        let text = home.text();
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        for (k, value) in [
            ("map_home", text.clone()),
            ("map_seal", key.seal_home(id, &text)),
        ] {
            tx.execute(
                "INSERT INTO meta (key, value) VALUES (?1, ?2)
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                params![k, value],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    /// The old folder of the person's own map that was made for another
    /// project folder than this one (`home.rs`); `None` otherwise. Its
    /// features, words, screenshots, trail and pins are then not shown,
    /// and nothing is written to it, until a scan finds that it is the
    /// same project or the person starts fresh.
    pub fn made_for_folder(&self) -> Option<&str> {
        self.home_from.as_deref()
    }

    /// The error of a write into a map that is not the person's own here:
    /// `FromElsewhere` for their map of another folder, else `NotYours`.
    pub fn refusal(&self) -> anyhow::Error {
        match &self.home_from {
            Some(folder) => FromElsewhere {
                folder: folder.clone(),
            }
            .into(),
            None => NotYours.into(),
        }
    }

    /// What the map named before a scan, to tell after it whether the
    /// project is the same one (`settle_home`): the places its features
    /// name, else its files. Empty unless the map was made for another
    /// folder.
    pub(crate) fn home_places(&self) -> Result<BTreeSet<String>> {
        let mut places = BTreeSet::new();
        if self.home_from.is_none() && !self.unbound {
            return Ok(places);
        }
        let mut statement = self.conn.prepare("SELECT body FROM features")?;
        let bodies = statement
            .query_map([], |row| row.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        for body in bodies {
            let body: FeatureBody = serde_json::from_str(&body).unwrap_or_default();
            places.extend(body.functions);
            places.extend(body.way.into_iter().map(|stop| stop.at));
            places.extend(body.notes.into_iter().map(|note| note.at));
        }
        if places.is_empty() {
            let mut statement = self
                .conn
                .prepare("SELECT id FROM nodes WHERE kind = 'file'")?;
            let files = statement
                .query_map([], |row| row.get::<_, String>(0))?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            places.extend(files);
        }
        Ok(places)
    }

    /// At the end of a scan of the project in `root`: the person's own map
    /// is bound to this folder (once, or when it moved). Their map of
    /// another folder becomes this folder's when it is the same project:
    /// git does not say otherwise, and at least half of `before` (what it
    /// named before the scan, `home_places`) is in the map now. Nothing is
    /// deleted either way.
    pub(crate) fn settle_home(&mut self, root: &Path, before: &BTreeSet<String>) -> Result<()> {
        if root_of(&self.path).map(|r| path_text(&r)) != Some(path_text(root)) {
            return Ok(());
        }
        let Some(id) = self.meta("map_id")?.filter(|id| is_map_id(id)) else {
            return Ok(());
        };
        let home = self
            .meta("map_home")?
            .and_then(|text| Home::from_text(&text));
        let found_here = |store: &Store| -> Result<bool> {
            let mut in_map = store.conn.prepare("SELECT 1 FROM nodes WHERE id = ?1")?;
            let mut found = 0;
            for place in before {
                if in_map.exists(params![place])? {
                    found += 1;
                }
            }
            Ok(found * 2 >= before.len())
        };
        if self.mine && self.unbound {
            // Sealed before maps had a home: bound here only when it is
            // this project's code. Else it was made for another project,
            // which nothing names.
            self.unbound = false;
            let key = self.key.clone();
            if found_here(self)? {
                return self.bind(&key, &id, &Home::of(root));
            }
            let unknown = Home {
                path: String::new(),
                git_root: None,
                git_sub: None,
            };
            self.bind(&key, &id, &unknown)?;
            self.mine = false;
            self.home_from = Some(String::new());
            return Ok(());
        }
        if self.mine {
            if home.is_some_and(|home| home.path == path_text(root)) {
                return Ok(());
            }
            let key = self.key.clone();
            return self.bind(&key, &id, &Home::of(root));
        }
        let (Some(home), Some(_)) = (home, &self.home_from) else {
            return Ok(());
        };
        // Once per scan: git first, then the code.
        let here = Home::of(root);
        let same = match home.same_in_git(&here) {
            Some(same) => same,
            None => found_here(self)?,
        };
        if same {
            let key = self.key.clone();
            self.bind(&key, &id, &here)?;
            self.mine = true;
            self.home_from = None;
        }
        Ok(())
    }

    /// Files next to an older database in `.und` that hold no map id and
    /// are deleted when that database is adopted (`whose`).
    fn beside_unknown_files(&self) -> Vec<PathBuf> {
        const BESIDE: [&str; 5] = [
            "trail.db",
            "trail.db-wal",
            "trail.db-shm",
            "pins.json",
            "understood.json",
        ];
        match self
            .path
            .parent()
            .filter(|dir| dir.file_name().is_some_and(|n| n == DATA_DIR))
        {
            Some(dir) => BESIDE.iter().map(|name| dir.join(name)).collect(),
            None => Vec::new(),
        }
    }

    /// True once after und sealed an older database and deleted the words
    /// `und enrich` had written into it; then `trust::DROPPED_WORDS` is
    /// the sentence to show.
    pub fn take_dropped_words(&self) -> Result<bool> {
        if !self.mine || self.meta("words_dropped")?.is_none() {
            return Ok(false);
        }
        self.remove_meta("words_dropped")?;
        Ok(true)
    }

    /// True when this map lives in und's private cache folder because the
    /// project's `.und` folder cannot be written.
    pub fn is_in_cache(&self) -> bool {
        self.in_cache
    }

    /// Where this map lives: inside the project (or an explicit `--db`
    /// path) or in und's private cache folder.
    pub fn map_location(&self) -> MapLocation {
        if self.in_cache {
            MapLocation::InCache(self.path.clone())
        } else {
            MapLocation::InProject
        }
    }

    /// True once for a map kept in und's private cache folder. After it
    /// returns `true`, later calls on the same cached map return `false`,
    /// so callers show `trust::CACHED_MAP_NOTICE` once per project.
    pub fn take_cache_notice(&self) -> Result<bool> {
        if !self.in_cache {
            return Ok(false);
        }
        if self.meta("cache_notice_shown")?.is_some() {
            return Ok(false);
        }
        self.set_meta("cache_notice_shown", "1")?;
        Ok(true)
    }

    /// An error unless the database is the person's own.
    fn own(&self) -> Result<()> {
        if self.mine {
            Ok(())
        } else {
            Err(self.refusal())
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn meta(&self, key: &str) -> Result<Option<String>> {
        if !self.mine && is_word_key(key) {
            return Ok(None);
        }
        let mut statement = self.conn.prepare("SELECT value FROM meta WHERE key = ?1")?;
        let mut rows = statement.query(params![key])?;
        Ok(match rows.next()? {
            Some(row) => Some(row.get(0)?),
            None => None,
        })
    }

    /// The next `save_scan` writes the map in full, also when it is the
    /// same map: after a change to how the nodes are kept.
    fn forget_graph_hash(&self) -> Result<()> {
        self.conn
            .execute("DELETE FROM meta WHERE key = ?1", params![GRAPH_HASH])?;
        Ok(())
    }

    pub fn has_graph_hash(&self) -> Result<bool> {
        Ok(self.meta(GRAPH_HASH)?.is_some())
    }

    pub fn set_meta(&self, key: &str, value: &str) -> Result<()> {
        if is_word_key(key) {
            self.own()?;
        }
        self.conn.execute(
            "INSERT INTO meta (key, value) VALUES (?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![key, value],
        )?;
        Ok(())
    }

    pub fn remove_meta(&self, key: &str) -> Result<()> {
        if is_word_key(key) {
            self.own()?;
        }
        self.conn
            .execute("DELETE FROM meta WHERE key = ?1", params![key])?;
        Ok(())
    }
}

/// How a run of an agent ended (`explain_runs.outcome`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunOutcome {
    /// The answer was checked and stored.
    Stored,
    /// The answer was checked and refused as a whole; nothing was stored.
    Refused,
    /// The run was stopped before it answered, or und was closed.
    Stopped,
    /// The agent could not be run, or it ended with an error.
    Failed,
}

impl RunOutcome {
    pub fn as_str(self) -> &'static str {
        match self {
            RunOutcome::Stored => "stored",
            RunOutcome::Refused => "refused",
            RunOutcome::Stopped => "stopped",
            RunOutcome::Failed => "failed",
        }
    }

    /// The stored name back; `None` for any other text.
    pub fn from_name(text: &str) -> Option<RunOutcome> {
        [
            RunOutcome::Stored,
            RunOutcome::Refused,
            RunOutcome::Stopped,
            RunOutcome::Failed,
        ]
        .into_iter()
        .find(|outcome| outcome.as_str() == text)
    }
}

/// RAII guard for a `BEGIN IMMEDIATE` transaction on a shared `&Connection`
/// (rolls back automatically on drop unless `commit` succeeds).
struct ImmediateTx<'a> {
    conn: &'a Connection,
    committed: bool,
}

impl<'a> ImmediateTx<'a> {
    fn begin(conn: &'a Connection) -> rusqlite::Result<Self> {
        conn.execute_batch("BEGIN IMMEDIATE")?;
        Ok(Self {
            conn,
            committed: false,
        })
    }

    fn commit(mut self) -> rusqlite::Result<()> {
        self.conn.execute_batch("COMMIT")?;
        self.committed = true;
        Ok(())
    }
}

impl Drop for ImmediateTx<'_> {
    fn drop(&mut self) {
        if !self.committed {
            let _ = self.conn.execute_batch("ROLLBACK");
        }
    }
}

/// Reads the column names of `table` via a single `PRAGMA table_info`.
fn table_columns(conn: &Connection, table: &str) -> Result<Vec<String>> {
    let mut stmt = conn.prepare(&format!("PRAGMA table_info({table})"))?;
    let cols = stmt
        .query_map([], |row| row.get(1))?
        .collect::<rusqlite::Result<Vec<String>>>()?;
    Ok(cols)
}

/// Adds any missing `(column, sql_type)` columns to `table` using a single
/// `PRAGMA table_info` lookup. Returns `true` if at least one column was added.
fn ensure_columns(conn: &Connection, table: &str, specs: &[(&str, &str)]) -> Result<bool> {
    let cols = table_columns(conn, table)?;
    let mut added = false;
    for (name, kind) in specs {
        if !cols.iter().any(|existing| existing == name) {
            conn.execute(&format!("ALTER TABLE {table} ADD COLUMN {name} {kind}"), [])?;
            added = true;
        }
    }
    Ok(added)
}

const GRAPH_HASH: &str = "graph_hash";

fn now_millis() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis())
}
