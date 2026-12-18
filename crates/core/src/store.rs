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

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};

use anyhow::{anyhow, bail, Result};
use rusqlite::{params, Connection, TransactionBehavior};

use crate::explain::{
    check_name, strip_controls, Arrangement, Explained, Feature, FeatureBody, NewFeature,
    RecipeEdits, ShownBy, Ways, Words,
};
use crate::extract::EXTRACTOR_VERSION;
use crate::home::{path_text, root_of, Home};
use crate::model::{Confidence, Edge, EdgeKind, Graph, GroupName, Node, NodeKind};
use crate::trust::{is_map_id, key_for_store, new_map_id, FromElsewhere, NotYours, PersonKey};
use crate::und_folder::{
    make_folder, open_database, refuse_links, remove, set_disk_wait, switch_to_wal, DiskWait,
    NoDiskWait,
};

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
    /// The `screens` table has the `label` column. When a map from before
    /// it cannot be given the column (another program kept it busy for
    /// longer than `BUSY_TIMEOUT`, or it cannot be written), it is read
    /// without it.
    screens_label: bool,
    /// The `screens` table has the unified visual artifact columns (`kind`,
    /// `caption`, `cell_ref`, `fallback_file`, `table_json`).
    screens_v2: bool,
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
            screens_label: true,
            screens_v2: true,
            wal,
            in_cache: crate::und_folder::is_cache_map_path(db_path),
        };

        // Upgrade older databases that predate `nodes.loc`.
        let has_loc = {
            let mut stmt = store.conn.prepare("PRAGMA table_info(nodes)")?;
            let cols: Vec<String> = stmt
                .query_map([], |row| row.get(1))?
                .collect::<rusqlite::Result<_>>()?;
            cols.iter().any(|col| col == "loc")
        };
        if !has_loc {
            store
                .conn
                .execute("ALTER TABLE nodes ADD COLUMN loc INTEGER", [])?;
            // The new column fills at the next scan, so it must write.
            store.forget_graph_hash()?;
        }

        // Upgrade older databases that predate `nodes.body_hash`. The
        // column is empty until the next scan, which writes every node
        // again; an empty hash means "not known", never "changed".
        let has_body_hash = {
            let mut stmt = store.conn.prepare("PRAGMA table_info(nodes)")?;
            let cols: Vec<String> = stmt
                .query_map([], |row| row.get(1))?
                .collect::<rusqlite::Result<_>>()?;
            cols.iter().any(|col| col == "body_hash")
        };
        if !has_body_hash {
            store
                .conn
                .execute("ALTER TABLE nodes ADD COLUMN body_hash TEXT", [])?;
            // The new column fills at the next scan, so it must write.
            store.forget_graph_hash()?;
        }

        // Upgrade older databases that predate `files` stat-cache columns.
        {
            let mut stmt = store.conn.prepare("PRAGMA table_info(files)")?;
            let cols: Vec<String> = stmt
                .query_map([], |row| row.get(1))?
                .collect::<rusqlite::Result<_>>()?;
            for (col, kind) in [
                ("size", "INTEGER"),
                ("mtime_ns", "INTEGER"),
                ("body_hashes", "TEXT"),
                ("symbols", "INTEGER"),
                ("imports", "INTEGER"),
            ] {
                if !cols.iter().any(|existing| existing == col) {
                    store
                        .conn
                        .execute(&format!("ALTER TABLE files ADD COLUMN {col} {kind}"), [])?;
                }
            }
        }

        // Upgrade a `screens` table from older schemas (`label`, unified visual columns).
        store.screens_label = store.give_screens_a_label()?;
        store.screens_v2 = store.upgrade_screens_visual_columns()?;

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

    /// One short text that stands for the files of the last scan: it
    /// changes when a file was added, removed or edited, and only then.
    /// A viewer compares it to know whether the map has to be drawn again.
    pub fn files_print(&self) -> Result<String> {
        let mut statement = self
            .conn
            .prepare("SELECT path, hash FROM files ORDER BY path")?;
        let mut rows = statement.query([])?;
        let mut hasher = blake3::Hasher::new();
        while let Some(row) = rows.next()? {
            let (path, hash): (String, String) = (row.get(0)?, row.get(1)?);
            hasher.update(path.as_bytes());
            hasher.update(&[0]);
            hasher.update(hash.as_bytes());
            hasher.update(&[0]);
        }
        Ok(hasher.finalize().to_hex().to_string())
    }

    /// Every cached file: path -> hash, facts, stat metadata, and body
    /// hashes. Empty while the cache is not this person's: a map someone
    /// else made, before this person's first scan of it.
    pub fn cached_files(&self) -> Result<HashMap<String, CachedFile>> {
        if !self.files_mine {
            return Ok(HashMap::new());
        }
        let mut statement = self.conn.prepare(
            "SELECT path, hash, facts, size, mtime_ns, body_hashes, symbols, imports FROM files",
        )?;
        let rows = statement.query_map([], |row| {
            let size: Option<i64> = row.get(3)?;
            let body_json: Option<String> = row.get(5)?;
            let symbols: Option<i64> = row.get(6)?;
            let imports: Option<i64> = row.get(7)?;
            Ok((
                row.get::<_, String>(0)?,
                CachedFile {
                    hash: row.get(1)?,
                    facts_json: row.get(2)?,
                    size: size.and_then(|s| u64::try_from(s).ok()),
                    mtime_ns: row.get(4)?,
                    body_hashes: body_json
                        .as_deref()
                        .and_then(|json| serde_json::from_str::<Vec<Option<String>>>(json).ok()),
                    symbols: symbols.and_then(|n| usize::try_from(n).ok()),
                    imports: imports.and_then(|n| usize::try_from(n).ok()),
                },
            ))
        })?;
        let mut cached = HashMap::new();
        for row in rows {
            let (path, file) = row?;
            cached.insert(path, file);
        }
        Ok(cached)
    }

    /// Lightweight per-file stat metadata without reading cached `facts` JSON.
    pub fn cached_file_stats(&self) -> Result<HashMap<String, CachedFileStat>> {
        if !self.files_mine {
            return Ok(HashMap::new());
        }
        let mut statement = self.conn.prepare(
            "SELECT path, lang, size, mtime_ns, body_hashes IS NOT NULL, symbols, imports FROM files",
        )?;
        let rows = statement.query_map([], |row| {
            let size: Option<i64> = row.get(2)?;
            let symbols: Option<i64> = row.get(5)?;
            let imports: Option<i64> = row.get(6)?;
            Ok((
                row.get::<_, String>(0)?,
                CachedFileStat {
                    lang: row.get(1)?,
                    size: size.and_then(|s| u64::try_from(s).ok()),
                    mtime_ns: row.get(3)?,
                    has_body_hashes: row.get(4)?,
                    symbols: symbols.and_then(|n| usize::try_from(n).ok()),
                    imports: imports.and_then(|n| usize::try_from(n).ok()),
                },
            ))
        })?;
        let mut cached = HashMap::new();
        for row in rows {
            let (path, file) = row?;
            cached.insert(path, file);
        }
        Ok(cached)
    }

    /// Cached line count and stat metadata for every non-code file.
    pub fn cached_other_files(&self) -> Result<HashMap<String, CachedOtherFile>> {
        if !self.files_mine {
            return Ok(HashMap::new());
        }
        let mut statement = self
            .conn
            .prepare("SELECT path, size, mtime_ns, loc FROM other_files")?;
        let rows = statement.query_map([], |row| {
            let size: i64 = row.get(1)?;
            let loc: Option<i64> = row.get(3)?;
            Ok((
                row.get::<_, String>(0)?,
                CachedOtherFile {
                    size: u64::try_from(size).unwrap_or(0),
                    mtime_ns: row.get(2)?,
                    loc: loc.and_then(|n| u32::try_from(n).ok()),
                },
            ))
        })?;
        let mut cached = HashMap::new();
        for row in rows {
            let (path, file) = row?;
            cached.insert(path, file);
        }
        Ok(cached)
    }

    /// Save the result of a scan in one transaction: either all of it is
    /// written or none of it. The transaction takes the write lock at its
    /// start (immediate), so another und program that is writing makes
    /// this one wait for the busy timeout, instead of failing halfway.
    ///
    /// The next scan makes all of it again, so in WAL mode this commit
    /// does not wait for the disk (`DiskWait::Normal`).
    ///
    /// While the file cache is not this person's (`files_mine`), the scan
    /// read every file again (`cached_files` was empty), so `changed`
    /// holds every file: the old cache is replaced as a whole and sealed
    /// as this person's.
    pub fn save_scan(
        &mut self,
        changed: &[FileToSave],
        removed: &[String],
        graph: &Graph,
    ) -> Result<()> {
        let converted: Vec<CachedCodeToSave<'_>> = changed
            .iter()
            .map(|f| CachedCodeToSave {
                path: f.path,
                hash: f.hash,
                lang: f.lang,
                facts_json: f.facts_json.as_str(),
                size: None,
                mtime_ns: None,
                body_hashes_json: None,
                symbols: None,
                imports: None,
            })
            .collect();
        self.save_scan_cached(
            &ScanCacheSave {
                changed: &converted,
                stat_updates: &[],
                removed,
                other_changed: &[],
                other_removed: &[],
                scan_started_ns: None,
                scan_summary_json: None,
            },
            graph,
        )
    }

    /// Record only that a scan checked every file and found nothing changed.
    pub fn touch_scan_time(&mut self, scan_started_ns: Option<i64>) -> Result<()> {
        let write = |conn: &mut Connection| -> Result<()> {
            let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
            tx.execute(
                "INSERT INTO meta (key, value) VALUES (?1, ?2)
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                params!["scanned_at", now_millis().to_string()],
            )?;
            if let Some(started_ns) = scan_started_ns {
                tx.execute(
                    "INSERT INTO meta (key, value) VALUES (?1, ?2)
                     ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                    params!["scan_started_ns", started_ns.to_string()],
                )?;
            }
            tx.commit()?;
            Ok(())
        };
        if !self.wal {
            return write(&mut self.conn);
        }
        let mut no_wait = NoDiskWait::start(&mut self.conn)?;
        let saved = write(no_wait.conn());
        let back = no_wait.end();
        saved?;
        back
    }

    /// Save a scan along with file stat-cache metadata so unchanged rescans
    /// can skip reading files and avoid rewriting nodes and edges.
    pub fn save_scan_cached(&mut self, cache: &ScanCacheSave<'_>, graph: &Graph) -> Result<()> {
        // A scan where nothing changed makes the same map again. Writing
        // it takes most of the scan's time on a big project, so only the
        // time of the scan (and any lightweight stat-cache updates) is
        // written then. Only in the person's own map, with a file cache
        // of their own: the hash in a map that came with a project proves
        // nothing.
        let hash = graph_hash(graph)?;
        if self.mine
            && self.files_mine
            && cache.changed.is_empty()
            && cache.removed.is_empty()
            && self.meta(GRAPH_HASH)?.as_deref() == Some(hash.as_str())
        {
            if cache.stat_updates.is_empty()
                && cache.other_changed.is_empty()
                && cache.other_removed.is_empty()
                && cache.scan_started_ns.is_none()
                && cache.scan_summary_json.is_none()
            {
                return self.set_meta("scanned_at", &now_millis().to_string());
            }
            if !self.wal {
                return Self::write_stat_updates(&mut self.conn, cache);
            }
            let mut no_wait = NoDiskWait::start(&mut self.conn)?;
            let saved = Self::write_stat_updates(no_wait.conn(), cache);
            let back = no_wait.end();
            saved?;
            return back;
        }
        let replace = (!self.files_mine).then(|| self.files_seal.clone());
        // What was written about a file that is gone goes too, but only in
        // the person's own map: in another one, nothing is deleted.
        let prune = self.mine && !self.unbound;
        let saved = if self.wal {
            let mut no_wait = NoDiskWait::start(&mut self.conn)?;
            let saved = Self::write_scan(no_wait.conn(), cache, graph, &hash, &replace, prune);
            let back = no_wait.end();
            saved.and(back)
        } else {
            Self::write_scan(&mut self.conn, cache, graph, &hash, &replace, prune)
        };
        saved?;
        if let Some(seal) = replace {
            self.files_mine = seal.is_some();
        }
        Ok(())
    }

    fn apply_cache_stat_updates(tx: &Connection, cache: &ScanCacheSave<'_>) -> Result<()> {
        if !cache.stat_updates.is_empty() {
            let mut update = tx.prepare(
                "UPDATE files
                 SET size = ?1, mtime_ns = ?2, body_hashes = ?3, symbols = ?4, imports = ?5
                 WHERE path = ?6",
            )?;
            for item in cache.stat_updates {
                let size = i64::try_from(item.size).ok();
                let symbols = i64::try_from(item.symbols).ok();
                let imports = i64::try_from(item.imports).ok();
                update.execute(params![
                    size,
                    item.mtime_ns,
                    item.body_hashes_json,
                    symbols,
                    imports,
                    item.path
                ])?;
            }
        }
        if !cache.other_changed.is_empty() {
            let mut upsert = tx.prepare(
                "INSERT INTO other_files (path, size, mtime_ns, loc) VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT(path) DO UPDATE SET
                     size = excluded.size, mtime_ns = excluded.mtime_ns, loc = excluded.loc",
            )?;
            for item in cache.other_changed {
                let size = i64::try_from(item.size).unwrap_or(i64::MAX);
                upsert.execute(params![
                    item.path,
                    size,
                    item.mtime_ns,
                    item.loc.map(i64::from)
                ])?;
            }
        }
        if !cache.other_removed.is_empty() {
            let mut delete = tx.prepare("DELETE FROM other_files WHERE path = ?1")?;
            for path in cache.other_removed {
                delete.execute(params![path])?;
            }
        }
        Ok(())
    }

    fn write_scan_summary(tx: &Connection, summary_json: Option<&str>) -> Result<()> {
        match summary_json {
            Some(json) => {
                tx.execute(
                    "INSERT INTO meta (key, value) VALUES (?1, ?2)
                     ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                    params!["scan_summary", json],
                )?;
            }
            None => {
                tx.execute("DELETE FROM meta WHERE key = 'scan_summary'", [])?;
            }
        }
        Ok(())
    }

    fn write_stat_updates(conn: &mut Connection, cache: &ScanCacheSave<'_>) -> Result<()> {
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        Self::apply_cache_stat_updates(&tx, cache)?;
        tx.execute(
            "INSERT INTO meta (key, value) VALUES (?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params!["scanned_at", now_millis().to_string()],
        )?;
        if let Some(started_ns) = cache.scan_started_ns {
            tx.execute(
                "INSERT INTO meta (key, value) VALUES (?1, ?2)
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                params!["scan_started_ns", started_ns.to_string()],
            )?;
        }
        Self::write_scan_summary(&tx, cache.scan_summary_json)?;
        tx.commit()?;
        Ok(())
    }

    /// `replace`: the old file cache is deleted first, and with a seal,
    /// the new one is sealed as this person's.
    fn write_scan(
        conn: &mut Connection,
        cache: &ScanCacheSave<'_>,
        graph: &Graph,
        hash: &str,
        replace: &Option<Option<String>>,
        prune: bool,
    ) -> Result<()> {
        #[cfg(test)]
        tests::in_write_scan(conn)?;
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        {
            if let Some(seal) = replace {
                tx.execute("DELETE FROM files", [])?;
                tx.execute("DELETE FROM other_files", [])?;
                tx.execute(
                    "DELETE FROM meta WHERE key IN ('scan_started_ns', 'scan_summary')",
                    [],
                )?;
                if let Some(seal) = seal {
                    tx.execute(
                        "INSERT INTO meta (key, value) VALUES ('files_seal', ?1)
                         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                        params![seal],
                    )?;
                }
            }
            let mut upsert = tx.prepare(
                "INSERT INTO files
                     (path, hash, lang, facts, size, mtime_ns, body_hashes, symbols, imports)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
                 ON CONFLICT(path) DO UPDATE SET
                     hash = excluded.hash,
                     lang = excluded.lang,
                     facts = excluded.facts,
                     size = excluded.size,
                     mtime_ns = excluded.mtime_ns,
                     body_hashes = excluded.body_hashes,
                     symbols = excluded.symbols,
                     imports = excluded.imports",
            )?;
            for file in cache.changed {
                let size = file.size.and_then(|s| i64::try_from(s).ok());
                let symbols = file.symbols.and_then(|n| i64::try_from(n).ok());
                let imports = file.imports.and_then(|n| i64::try_from(n).ok());
                upsert.execute(params![
                    file.path,
                    file.hash,
                    file.lang,
                    file.facts_json,
                    size,
                    file.mtime_ns,
                    file.body_hashes_json,
                    symbols,
                    imports,
                ])?;
            }
            let mut delete = tx.prepare("DELETE FROM files WHERE path = ?1")?;
            for path in cache.removed {
                delete.execute(params![path])?;
            }
            Self::apply_cache_stat_updates(&tx, cache)?;
            // What was written about a file that is gone goes too, but only in
            // the person's own map: in another one, nothing is deleted.
            if prune {
                tx.execute(
                    "DELETE FROM summaries WHERE path NOT IN (SELECT path FROM files)",
                    [],
                )?;
                tx.execute(
                    "DELETE FROM lessons WHERE path NOT IN (SELECT path FROM files)",
                    [],
                )?;
            }

            // The graph is rebuilt from scratch on every scan.
            tx.execute("DELETE FROM nodes", [])?;
            tx.execute("DELETE FROM edges", [])?;
            let mut insert_node = tx.prepare(
                "INSERT INTO nodes (id, kind, subkind, name, path, start_line, end_line,
                                    parent, exported, signature, doc, loc, body_hash)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
            )?;
            for node in &graph.nodes {
                insert_node.execute(params![
                    node.id,
                    node.kind.as_str(),
                    node.subkind,
                    node.name,
                    node.path,
                    node.start_line,
                    node.end_line,
                    node.parent,
                    node.exported,
                    node.signature,
                    node.doc,
                    node.loc,
                    node.body_hash,
                ])?;
            }
            let mut insert_edge = tx.prepare(
                "INSERT INTO edges (src, dst, kind, confidence, line) VALUES (?1, ?2, ?3, ?4, ?5)",
            )?;
            for edge in &graph.edges {
                insert_edge.execute(params![
                    edge.src,
                    edge.dst,
                    edge.kind.as_str(),
                    edge.confidence.as_str(),
                    edge.line,
                ])?;
            }
            // The server compares this value to know when to reload.
            let now = now_millis();
            // What the manifests and READMEs say. See `manifest.rs`.
            let facts = [
                ("scanned_at", now.to_string()),
                (GRAPH_HASH, hash.to_string()),
                ("manifests", serde_json::to_string(&graph.manifests)?),
                ("readmes", serde_json::to_string(&graph.readmes)?),
            ];
            for (key, value) in facts {
                tx.execute(
                    "INSERT INTO meta (key, value) VALUES (?1, ?2)
                     ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                    params![key, value],
                )?;
            }
            if let Some(started_ns) = cache.scan_started_ns {
                tx.execute(
                    "INSERT INTO meta (key, value) VALUES (?1, ?2)
                     ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                    params!["scan_started_ns", started_ns.to_string()],
                )?;
            }
            Self::write_scan_summary(&tx, cache.scan_summary_json)?;
        }
        tx.commit()?;
        Ok(())
    }

    // -----------------------------------------------------------------------
    // Queries
    // -----------------------------------------------------------------------

    /// The longest text `find_nodes` looks for at the end of an id.
    pub const LOOKUP_LIMIT: usize = 4096;

    /// Nodes whose id or name equals `text`. If nothing matches exactly,
    /// nodes whose id ends with `text` (so `shapes.ts` finds `src/shapes.ts`).
    pub fn find_nodes(&self, text: &str) -> Result<Vec<Node>> {
        let exact = self.select_nodes("WHERE id = ?1 OR name = ?1 ORDER BY id", text)?;
        if !exact.is_empty() {
            return Ok(exact);
        }
        // No id is this long, and SQLite refuses a longer LIKE pattern
        // with its own error.
        if text.len() > Self::LOOKUP_LIMIT {
            return Ok(Vec::new());
        }
        let pattern = format!("%{}", escape_like(text));
        self.select_nodes(
            "WHERE id LIKE ?1 ESCAPE '\\' ORDER BY id LIMIT 50",
            &pattern,
        )
    }

    /// The ids of up to `limit` functions, classes and files whose name
    /// holds `text`, any case, shortest name first: the names a person who
    /// typed `text` may have meant.
    pub fn names_holding(&self, text: &str, limit: usize) -> Result<Vec<String>> {
        let text = text.trim();
        // A name this short or this long would not narrow anything down.
        if text.chars().count() < 3 || text.len() > 200 {
            return Ok(Vec::new());
        }
        let pattern = format!("%{}%", escape_like(text));
        let mut statement = self.conn.prepare(
            "SELECT id FROM nodes WHERE name LIKE ?1 ESCAPE '\\'
               AND kind IN ('function', 'class', 'file')
             ORDER BY length(name), id LIMIT ?2",
        )?;
        let ids = statement
            .query_map(params![pattern, limit as i64], |row| row.get(0))?
            .collect::<rusqlite::Result<Vec<String>>>()?;
        Ok(ids)
    }

    fn select_nodes(&self, where_clause: &str, argument: &str) -> Result<Vec<Node>> {
        let sql = format!(
            "SELECT id, kind, subkind, name, path, start_line, end_line, parent, exported,
                    signature, doc, loc, body_hash
             FROM nodes {where_clause}"
        );
        let mut statement = self.conn.prepare(&sql)?;
        let rows = statement.query_map(params![argument], |row| {
            let kind: String = row.get(1)?;
            Ok(Node {
                id: row.get(0)?,
                kind: node_kind_from(&kind),
                subkind: row.get(2)?,
                name: row.get(3)?,
                path: row.get(4)?,
                start_line: row.get(5)?,
                end_line: row.get(6)?,
                parent: row.get(7)?,
                exported: row.get(8)?,
                signature: row.get(9)?,
                doc: row.get(10)?,
                summary: None,
                loc: row.get(11)?,
                body_hash: row.get(12)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// Edges of one kind that END at the node `id`.
    pub fn edges_into(&self, id: &str, kind: &str) -> Result<Vec<EdgeRow>> {
        self.select_edges("WHERE dst = ?1 AND kind = ?2 ORDER BY src", id, kind)
    }

    /// Edges of one kind that START at the node `id`.
    pub fn edges_out_of(&self, id: &str, kind: &str) -> Result<Vec<EdgeRow>> {
        self.select_edges("WHERE src = ?1 AND kind = ?2 ORDER BY line, dst", id, kind)
    }

    fn select_edges(&self, where_clause: &str, id: &str, kind: &str) -> Result<Vec<EdgeRow>> {
        let sql = format!("SELECT src, dst, kind, confidence, line FROM edges {where_clause}");
        let mut statement = self.conn.prepare(&sql)?;
        let rows = statement.query_map(params![id, kind], |row| {
            Ok(EdgeRow {
                src: row.get(0)?,
                dst: row.get(1)?,
                kind: row.get(2)?,
                confidence: row.get(3)?,
                line: row.get(4)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// Source file path -> the hash of its content at the last scan.
    /// The file of any node `id` on the map (function, class, file, notebook
    /// section, dataset, document, config, data), and the hash that file has
    /// now (empty string for non-code files without a `files` hash).
    /// `None` when the map has no such node.
    pub(crate) fn node_file(&self, id: &str) -> Result<Option<(String, String)>> {
        let mut statement = self.conn.prepare(
            "SELECT COALESCE(n.path, n.id), COALESCE(f.hash, '')
             FROM nodes n
             LEFT JOIN files f ON f.path = COALESCE(n.path, n.id)
             WHERE n.id = ?1 AND n.kind != 'module'",
        )?;
        let mut rows = statement.query(params![id])?;
        Ok(match rows.next()? {
            Some(row) => Some((row.get(0)?, row.get(1)?)),
            None => None,
        })
    }

    /// Adds `screens.label` to a table from before it. `false` when the
    /// table has no such column and cannot be given one now: then it is
    /// read without it.
    fn give_screens_a_label(&self) -> Result<bool> {
        let has_label = {
            let mut stmt = self.conn.prepare("PRAGMA table_info(screens)")?;
            let cols: Vec<String> = stmt
                .query_map([], |row| row.get(1))?
                .collect::<rusqlite::Result<_>>()?;
            cols.iter().any(|col| col == "label")
        };
        Ok(has_label
            || self
                .conn
                .execute("ALTER TABLE screens ADD COLUMN label TEXT", [])
                .is_ok())
    }

    /// Adds the unified visual-artifact columns (`kind`, `caption`, `cell_ref`,
    /// `fallback_file`, `table_json`) to an older `screens` table. Returns
    /// `false` if any column is missing and cannot be added (e.g. read-only DB).
    fn upgrade_screens_visual_columns(&self) -> Result<bool> {
        let cols: Vec<String> = {
            let mut stmt = self.conn.prepare("PRAGMA table_info(screens)")?;
            let found = stmt
                .query_map([], |row| row.get(1))?
                .collect::<rusqlite::Result<_>>()?;
            found
        };
        let specs = [
            (
                "kind",
                "ALTER TABLE screens ADD COLUMN kind TEXT NOT NULL DEFAULT 'ui_screen'",
            ),
            ("caption", "ALTER TABLE screens ADD COLUMN caption TEXT"),
            ("cell_ref", "ALTER TABLE screens ADD COLUMN cell_ref TEXT"),
            (
                "fallback_file",
                "ALTER TABLE screens ADD COLUMN fallback_file TEXT",
            ),
            (
                "table_json",
                "ALTER TABLE screens ADD COLUMN table_json TEXT",
            ),
        ];
        for (name, sql) in specs {
            if !cols.iter().any(|c| c == name) && self.conn.execute(sql, []).is_err() {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Stores a visual artifact's row (`screens::add` / `add_visual` / `add_table_visual`).
    pub(crate) fn add_screen(&self, screen: &crate::screens::Screen) -> Result<i64> {
        self.own()?;
        let id = self.insert_screen_row(screen)?;
        self.mark_changed()?;
        Ok(id)
    }

    fn insert_screen_row(&self, screen: &crate::screens::Screen) -> Result<i64> {
        if self.screens_label && self.screens_v2 {
            self.conn.execute(
                "INSERT INTO screens (
                     image_hash, function, file, file_hash, source, label, added_at,
                     kind, caption, cell_ref, fallback_file, table_json
                 )
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
                params![
                    screen.image_hash,
                    screen.function,
                    screen.file,
                    screen.file_hash,
                    screen.source.as_str(),
                    screen.label,
                    screen.added_at,
                    screen.kind.as_str(),
                    screen.caption,
                    screen.cell_ref,
                    screen.fallback_file,
                    screen.table_json,
                ],
            )?;
        } else {
            let needs_v2 = screen.kind != crate::screens::ArtifactKind::UiScreen
                || screen.caption.is_some()
                || screen.cell_ref.is_some()
                || screen.fallback_file.is_some()
                || screen.table_json.is_some();
            if needs_v2 {
                bail!("the screens table could not be upgraded to store visual artifacts");
            }
            if self.screens_label {
                self.conn.execute(
                    "INSERT INTO screens (image_hash, function, file, file_hash, source, label, added_at)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                    params![
                        screen.image_hash,
                        screen.function,
                        screen.file,
                        screen.file_hash,
                        screen.source.as_str(),
                        screen.label,
                        screen.added_at
                    ],
                )?;
            } else {
                self.conn.execute(
                    "INSERT INTO screens (image_hash, function, file, file_hash, source, added_at)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                    params![
                        screen.image_hash,
                        screen.function,
                        screen.file,
                        screen.file_hash,
                        screen.source.as_str(),
                        screen.added_at
                    ],
                )?;
            }
        }
        Ok(self.conn.last_insert_rowid())
    }

    /// Returns the subset of `ids` that exist as attachable (non-module) nodes
    /// in `nodes`, queried in batches to avoid N+1 lookups during sync.
    pub(crate) fn existing_attachable_nodes(&self, ids: &[&str]) -> Result<HashSet<String>> {
        let mut unique: Vec<&str> = Vec::new();
        let mut seen: HashSet<&str> = HashSet::new();
        for &id in ids {
            if seen.insert(id) {
                unique.push(id);
            }
        }
        let mut found = HashSet::new();
        for chunk in unique.chunks(200) {
            let placeholders = vec!["?"; chunk.len()].join(", ");
            let sql = format!(
                "SELECT id FROM nodes WHERE kind != 'module' AND id IN ({placeholders})"
            );
            let mut stmt = self.conn.prepare(&sql)?;
            let rows = stmt.query_map(rusqlite::params_from_iter(chunk.iter().copied()), |row| {
                row.get::<_, String>(0)
            })?;
            for row in rows {
                found.insert(row?);
            }
        }
        Ok(found)
    }

    /// True when `file` currently has at least one `notebook_output` row.
    pub(crate) fn has_notebook_visuals_for_file(&self, file: &str) -> Result<bool> {
        if !self.mine {
            return Ok(false);
        }
        let mut stmt = self.conn.prepare(
            "SELECT 1 FROM screens WHERE file = ?1 AND source = 'notebook_output' LIMIT 1",
        )?;
        let mut rows = stmt.query(params![file])?;
        Ok(rows.next()?.is_some())
    }

    /// True when `file` already has at least one `notebook_output` visual row
    /// stored with `file_hash`, so rescanning an unchanged notebook is a no-op.
    pub(crate) fn notebook_visuals_match_hash(&self, file: &str, file_hash: &str) -> Result<bool> {
        if !self.mine {
            return Ok(false);
        }
        let mut stmt = self.conn.prepare(
            "SELECT file_hash FROM screens WHERE file = ?1 AND source = 'notebook_output'",
        )?;
        let mut rows = stmt.query(params![file])?;
        let mut saw_any = false;
        while let Some(row) = rows.next()? {
            saw_any = true;
            let stored: String = row.get(0)?;
            if stored != file_hash {
                return Ok(false);
            }
        }
        Ok(saw_any)
    }

    fn collect_notebook_image_hashes(&self, file: &str) -> Result<Vec<String>> {
        let mut stmt = self.conn.prepare(
            "SELECT DISTINCT image_hash FROM screens
             WHERE file = ?1 AND source = 'notebook_output' AND image_hash != ''",
        )?;
        let rows = stmt.query_map(params![file], |row| row.get::<_, String>(0))?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    fn unreferenced_image_hashes(&self, candidates: Vec<String>) -> Result<Vec<String>> {
        if candidates.is_empty() {
            return Ok(Vec::new());
        }
        let mut stmt = self
            .conn
            .prepare("SELECT 1 FROM screens WHERE image_hash = ?1 LIMIT 1")?;
        let mut orphaned = Vec::new();
        for hash in candidates {
            let mut rows = stmt.query(params![&hash])?;
            if rows.next()?.is_none() {
                orphaned.push(hash);
            }
        }
        Ok(orphaned)
    }

    /// Atomically removes all automatically extracted `notebook_output` rows
    /// for `file` without touching user- or agent-added visuals, returning
    /// `(removed_count, orphaned_image_hashes)` where each returned hash is no
    /// longer referenced by any remaining row in `screens`.
    pub(crate) fn delete_notebook_visuals_for_file(
        &self,
        file: &str,
    ) -> Result<(usize, Vec<String>)> {
        self.own()?;
        let tx = ImmediateTx::begin(&self.conn)?;
        let old_hashes = self.collect_notebook_image_hashes(file)?;
        let removed = self.conn.execute(
            "DELETE FROM screens WHERE file = ?1 AND source = 'notebook_output'",
            params![file],
        )?;
        let orphaned = self.unreferenced_image_hashes(old_hashes)?;
        if removed > 0 {
            self.mark_changed()?;
        }
        tx.commit()?;
        Ok((removed, orphaned))
    }

    /// Removes all automatically extracted `notebook_output` rows for `file`
    /// without touching user- or agent-added visuals.
    pub(crate) fn remove_notebook_visuals_for_file(&self, file: &str) -> Result<usize> {
        self.delete_notebook_visuals_for_file(file)
            .map(|(removed, _)| removed)
    }

    /// Atomically replaces all `notebook_output` rows for `file` with `rows`
    /// in a single `BEGIN IMMEDIATE` transaction, returning any previous
    /// `image_hash` values that are no longer referenced by any remaining row.
    pub(crate) fn replace_notebook_visuals(
        &self,
        file: &str,
        rows: &[crate::screens::Screen],
    ) -> Result<Vec<String>> {
        self.own()?;
        let tx = ImmediateTx::begin(&self.conn)?;
        let old_hashes = self.collect_notebook_image_hashes(file)?;
        let removed = self.conn.execute(
            "DELETE FROM screens WHERE file = ?1 AND source = 'notebook_output'",
            params![file],
        )?;
        for screen in rows {
            self.insert_screen_row(screen)?;
        }
        let orphaned = self.unreferenced_image_hashes(old_hashes)?;
        if removed > 0 || !rows.is_empty() {
            self.mark_changed()?;
        }
        tx.commit()?;
        Ok(orphaned)
    }

    /// Every visual artifact row, oldest first; none in a map someone else
    /// made. Rows with a source und does not know are left out.
    pub(crate) fn screen_rows(&self) -> Result<Vec<crate::screens::Screen>> {
        if !self.mine {
            return Ok(Vec::new());
        }
        let sql = if self.screens_label && self.screens_v2 {
            "SELECT id, image_hash, function, file, file_hash, source, label, added_at,
                    kind, caption, cell_ref, fallback_file, table_json
             FROM screens ORDER BY id"
        } else if self.screens_label {
            "SELECT id, image_hash, function, file, file_hash, source, label, added_at,
                    'ui_screen', NULL, NULL, NULL, NULL
             FROM screens ORDER BY id"
        } else {
            "SELECT id, image_hash, function, file, file_hash, source, NULL, added_at,
                    'ui_screen', NULL, NULL, NULL, NULL
             FROM screens ORDER BY id"
        };
        let mut statement = self.conn.prepare(sql)?;
        let mut rows = statement.query([])?;
        let mut screens = Vec::new();
        while let Some(row) = rows.next()? {
            let id: i64 = row.get(0)?;
            let image_hash: String = row.get(1)?;
            let function: String = row.get(2)?;
            let file: String = row.get(3)?;
            let file_hash: String = row.get(4)?;
            let source: String = row.get(5)?;
            let label: Option<String> = row.get(6)?;
            let added_at: i64 = row.get(7)?;
            let kind_str: String = row.get(8)?;
            let caption: Option<String> = row.get(9)?;
            let cell_ref: Option<String> = row.get(10)?;
            let fallback_file: Option<String> = row.get(11)?;
            let table_json: Option<String> = row.get(12)?;
            let Some(source) = crate::screens::Source::from_name(&source) else {
                continue;
            };
            let kind = crate::screens::ArtifactKind::from_name(&kind_str).unwrap_or_default();
            screens.push(crate::screens::Screen {
                id,
                image_hash,
                function,
                file,
                file_hash,
                source,
                label: label.as_deref().and_then(crate::screens::label),
                added_at,
                image: PathBuf::new(),
                kind,
                caption: caption.as_deref().and_then(crate::screens::caption),
                cell_ref: cell_ref.as_deref().and_then(crate::screens::clean_cell_ref),
                fallback_file,
                table_json,
            });
        }
        Ok(screens)
    }

    /// Deletes the screenshot row `id`; `false` when there was none.
    pub(crate) fn remove_screen(&self, id: i64) -> Result<bool> {
        self.own()?;
        let removed = self
            .conn
            .execute("DELETE FROM screens WHERE id = ?1", params![id])?;
        if removed > 0 {
            self.mark_changed()?;
        }
        Ok(removed > 0)
    }

    pub fn file_hashes(&self) -> Result<HashMap<String, String>> {
        let mut statement = self.conn.prepare("SELECT path, hash FROM files")?;
        let rows = statement.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?;
        Ok(rows.collect::<rusqlite::Result<HashMap<_, _>>>()?)
    }

    /// Stored content hash of one source file from the last scan, if any.
    pub fn file_hash(&self, path: &str) -> Result<Option<String>> {
        let mut statement = self
            .conn
            .prepare("SELECT hash FROM files WHERE path = ?1")?;
        let mut rows = statement.query(params![path])?;
        Ok(match rows.next()? {
            Some(row) => Some(row.get(0)?),
            None => None,
        })
    }

    /// File path -> its AI-written description. Only descriptions written
    /// for the file as it is now: a changed file has none.
    pub fn summaries(&self) -> Result<HashMap<String, String>> {
        if !self.mine {
            return Ok(HashMap::new());
        }
        let mut statement = self.conn.prepare(
            "SELECT s.path, s.summary FROM summaries s
             JOIN files f ON f.path = s.path AND f.hash = s.hash",
        )?;
        let rows = statement.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?;
        Ok(rows.collect::<rusqlite::Result<HashMap<_, _>>>()?)
    }

    /// Group key -> the name an AI gave that group of files.
    pub fn group_names(&self) -> Result<BTreeMap<String, GroupName>> {
        if !self.mine {
            return Ok(BTreeMap::new());
        }
        let mut statement = self
            .conn
            .prepare("SELECT key, name, about FROM group_names")?;
        let rows = statement.query_map([], |row| {
            Ok((
                row.get(0)?,
                GroupName {
                    name: row.get(1)?,
                    about: row.get(2)?,
                },
            ))
        })?;
        Ok(rows.collect::<rusqlite::Result<BTreeMap<_, _>>>()?)
    }

    /// Save names of groups of files, and drop the names of groups that
    /// no longer exist (`current` holds the keys of the groups there are).
    pub fn save_group_names(
        &mut self,
        names: &[(String, GroupName)],
        current: &BTreeSet<String>,
    ) -> Result<()> {
        self.own()?;
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        {
            let mut upsert = tx.prepare(
                "INSERT INTO group_names (key, name, about) VALUES (?1, ?2, ?3)
                 ON CONFLICT(key) DO UPDATE SET name = excluded.name, about = excluded.about",
            )?;
            for (key, name) in names {
                upsert.execute(params![key, name.name, name.about])?;
            }
            let mut keys = tx.prepare("SELECT key FROM group_names")?;
            let stored: Vec<String> = keys
                .query_map([], |row| row.get(0))?
                .collect::<rusqlite::Result<_>>()?;
            let mut delete = tx.prepare("DELETE FROM group_names WHERE key = ?1")?;
            for key in stored.iter().filter(|key| !current.contains(*key)) {
                delete.execute(params![key])?;
            }
        }
        tx.commit()?;
        self.mark_changed()
    }

    /// Save descriptions as (path, hash of the file they describe, text).
    pub fn save_summaries(&mut self, summaries: &[(String, String, String)]) -> Result<()> {
        self.own()?;
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        {
            let mut upsert = tx.prepare(
                "INSERT INTO summaries (path, hash, summary) VALUES (?1, ?2, ?3)
                 ON CONFLICT(path) DO UPDATE SET hash = excluded.hash, summary = excluded.summary",
            )?;
            for (path, hash, summary) in summaries {
                upsert.execute(params![path, hash, summary])?;
            }
        }
        tx.commit()?;
        self.mark_changed()
    }

    /// Save the lesson for one file (JSON), tied to the file's content.
    pub fn save_lesson(&self, path: &str, hash: &str, lesson: &str) -> Result<()> {
        self.own()?;
        self.conn.execute(
            "INSERT INTO lessons (path, hash, lesson) VALUES (?1, ?2, ?3)
             ON CONFLICT(path) DO UPDATE SET hash = excluded.hash, lesson = excluded.lesson",
            params![path, hash, lesson],
        )?;
        self.mark_changed()
    }

    /// The lesson for a file (JSON), if one was written for the file as
    /// it is now.
    pub fn lesson(&self, path: &str) -> Result<Option<String>> {
        if !self.mine {
            return Ok(None);
        }
        let mut statement = self.conn.prepare(
            "SELECT l.lesson FROM lessons l
             JOIN files f ON f.path = l.path AND f.hash = l.hash WHERE l.path = ?1",
        )?;
        let mut rows = statement.query(params![path])?;
        Ok(match rows.next()? {
            Some(row) => Some(row.get(0)?),
            None => None,
        })
    }

    /// File path -> its lesson (JSON), for files unchanged since it was written.
    pub fn lessons(&self) -> Result<HashMap<String, String>> {
        if !self.mine {
            return Ok(HashMap::new());
        }
        let mut statement = self.conn.prepare(
            "SELECT l.path, l.lesson FROM lessons l
             JOIN files f ON f.path = l.path AND f.hash = l.hash",
        )?;
        let rows = statement.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?;
        Ok(rows.collect::<rusqlite::Result<HashMap<_, _>>>()?)
    }

    // -----------------------------------------------------------------------
    // Features a coding agent found (see `explain.rs`)
    // -----------------------------------------------------------------------

    /// Note that an agent was started for this project, and return the
    /// number of the run. `estimate` is the number of tokens und expects
    /// it to use. Until `finish_explain_run` the run reads as stopped, so
    /// a run that never ends (und was closed) is counted as stopped.
    pub fn start_explain_run(
        &self,
        agent: &str,
        agent_version: Option<&str>,
        estimate: u64,
    ) -> Result<i64> {
        self.own()?;
        self.conn.execute(
            "INSERT INTO explain_runs (agent, agent_version, started_at, estimate, outcome)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![
                agent,
                agent_version,
                now_ms(),
                estimate as i64,
                RunOutcome::Stopped.as_str()
            ],
        )?;
        Ok(self.conn.last_insert_rowid())
    }

    /// Note how a run ended, and how many tokens it used: `used_exact` is
    /// true when the agent reported the number, false when und counted it
    /// from the text.
    pub fn finish_explain_run(
        &self,
        run: i64,
        outcome: RunOutcome,
        used: Option<u64>,
        used_exact: bool,
    ) -> Result<()> {
        self.conn.execute(
            "UPDATE explain_runs SET finished_at = ?2, outcome = ?3, used = ?4, used_exact = ?5
             WHERE run = ?1",
            params![
                run,
                now_ms(),
                outcome.as_str(),
                used.map(|used| used as i64),
                used_exact
            ],
        )?;
        Ok(())
    }

    /// The tokens agents used on this project so far, over all runs.
    pub fn explain_tokens_used(&self) -> Result<u64> {
        if !self.mine {
            return Ok(0);
        }
        let used: i64 = self.conn.query_row(
            "SELECT COALESCE(SUM(used), 0) FROM explain_runs",
            [],
            |row| row.get(0),
        )?;
        Ok(used.max(0) as u64)
    }

    /// How the most recent agent run ended (`explain_runs.outcome`), or
    /// `None` when no run is recorded or the map is not the person's own.
    pub fn last_explain_outcome(&self) -> Result<Option<RunOutcome>> {
        if !self.mine {
            return Ok(None);
        }
        let outcome: Option<String> = self
            .conn
            .prepare("SELECT outcome FROM explain_runs ORDER BY run DESC LIMIT 1")?
            .query_map([], |row| row.get::<_, String>(0))?
            .next()
            .transpose()?;
        Ok(outcome.as_deref().and_then(RunOutcome::from_name))
    }

    /// Every stored feature, in the order of the picture (`place`), with
    /// the user's own changes (`feature_edits`) applied over the agent's
    /// words, and the files that changed since the agent's answer was
    /// checked in `stale_files`. A feature stays when a file changes; it
    /// is only marked.
    pub fn features(&self) -> Result<Vec<Feature>> {
        if !self.mine {
            return Ok(Vec::new());
        }
        let mut statement = self.conn.prepare(
            "SELECT key, name, about, place, body, agent, made_at, run FROM features
             ORDER BY place, key",
        )?;
        let rows = statement.query_map([], |row| {
            let body: String = row.get(4)?;
            Ok(Feature {
                key: row.get(0)?,
                name: row.get(1)?,
                about: row.get(2)?,
                place: row.get::<_, i64>(3)?.max(0) as usize,
                // A body und cannot read (edited by hand) counts as empty,
                // so the feature is shown without functions, not wrongly.
                body: serde_json::from_str(&body).unwrap_or_default(),
                agent: row.get(5)?,
                made_at: row.get(6)?,
                run: row.get(7)?,
                files: Vec::new(),
                stale_files: Vec::new(),
                edited: Vec::new(),
                hidden: false,
                gone: false,
            })
        })?;
        let mut features = rows.collect::<rusqlite::Result<Vec<_>>>()?;
        let by_key: HashMap<String, usize> = features
            .iter()
            .enumerate()
            .map(|(at, feature)| (feature.key.clone(), at))
            .collect();

        let mut statement = self.conn.prepare(
            "SELECT ff.key, ff.path, ff.hash, f.hash FROM feature_files ff
             LEFT JOIN files f ON f.path = ff.path ORDER BY ff.key, ff.path",
        )?;
        let rows = statement.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, Option<String>>(3)?,
            ))
        })?;
        for row in rows {
            let (key, path, hash, now) = row?;
            let Some(&at) = by_key.get(&key) else {
                continue;
            };
            if now.as_deref() != Some(hash.as_str()) {
                features[at].stale_files.push(path.clone());
            }
            features[at].files.push(path);
        }

        let mut statement = self
            .conn
            .prepare("SELECT key, field, value FROM feature_edits ORDER BY key, field")?;
        let rows = statement.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
            ))
        })?;
        for row in rows {
            let (key, field, value) = row?;
            let Some(&at) = by_key.get(&key) else {
                continue;
            };
            let feature = &mut features[at];
            // Cleaned on the way out too: a `.und` folder can come with a
            // project someone else made.
            match field.as_str() {
                "name" => {
                    let name = clean_person_text(&value);
                    if check_name(&name).is_err() {
                        continue;
                    }
                    feature.name = name;
                }
                "about" => feature.about = clean_person_text(&value),
                "hidden" if value == "1" => feature.hidden = true,
                _ => continue,
            }
            feature.edited.push(field);
        }
        self.apply_moves(&mut features, &by_key)?;
        // Gone: it names functions, and none of them is in the map now.
        let mut in_map = self.conn.prepare("SELECT 1 FROM nodes WHERE id = ?1")?;
        for feature in &mut features {
            let mut any = false;
            for id in &feature.body.functions {
                if in_map.exists(params![id])? {
                    any = true;
                    break;
                }
            }
            feature.gone = !feature.body.functions.is_empty() && !any;
        }
        Ok(features)
    }

    /// The person's moves (`function_moves`) over the agent's features: a
    /// moved function leaves every other feature and joins the end of its
    /// target's; its file joins the target's `files`, and its
    /// `stale_files` when the file changed since the move. A feature it
    /// left keeps the file only while another of its functions, stops or
    /// notes sits in it. Ways and notes stay as the agent wrote them. A
    /// move whose function or feature is gone does nothing.
    fn apply_moves(&self, features: &mut [Feature], by_key: &HashMap<String, usize>) -> Result<()> {
        let mut statement = self.conn.prepare(
            "SELECT m.function, m.feature, m.hash, n.path, f.hash FROM function_moves m
             JOIN nodes n ON n.id = m.function AND n.kind = 'function'
             LEFT JOIN files f ON f.path = n.path
             ORDER BY m.function",
        )?;
        let rows = statement.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, Option<String>>(3)?,
                row.get::<_, Option<String>>(4)?,
            ))
        })?;
        // (feature, file) pairs that may have lost their last reason.
        let mut left: BTreeSet<(usize, String)> = BTreeSet::new();
        for row in rows {
            let (function, key, hash, path, now) = row?;
            let (Some(&target), Some(path)) = (by_key.get(&key), path) else {
                continue;
            };
            for (at, feature) in features.iter_mut().enumerate() {
                if at != target && feature.body.functions.contains(&function) {
                    feature.body.functions.retain(|id| id != &function);
                    left.insert((at, path.clone()));
                }
            }
            let feature = &mut features[target];
            if !feature.body.functions.contains(&function) {
                feature.body.functions.push(function);
            }
            // A file the target was itself checked with as it is now (an
            // update of the target saw the moved function) is not out of
            // date because the move is older.
            let checked_now = feature.files.contains(&path) && !feature.stale_files.contains(&path);
            insert_sorted(&mut feature.files, &path);
            if now.as_deref() != Some(hash.as_str()) && !checked_now {
                insert_sorted(&mut feature.stale_files, &path);
            }
        }
        if left.is_empty() {
            return Ok(());
        }
        let mut path_of = self.conn.prepare("SELECT path FROM nodes WHERE id = ?1")?;
        let mut paths: HashMap<String, Option<String>> = HashMap::new();
        for (at, path) in left {
            let body = &features[at].body;
            let ids = body
                .functions
                .iter()
                .chain(body.way.iter().map(|stop| &stop.at))
                .chain(body.notes.iter().map(|note| &note.at));
            let mut still_used = false;
            for id in ids {
                if !paths.contains_key(id) {
                    let found = path_of
                        .query_map(params![id], |row| row.get::<_, Option<String>>(0))?
                        .next()
                        .transpose()?
                        .flatten();
                    paths.insert(id.clone(), found);
                }
                if paths[id].as_deref() == Some(path.as_str()) {
                    still_used = true;
                    break;
                }
            }
            if !still_used {
                let feature = &mut features[at];
                feature.files.retain(|file| file != &path);
                feature.stale_files.retain(|file| file != &path);
            }
        }
        Ok(())
    }

    /// Give a feature the person's own name, which wins over the agent's
    /// from then on, also when the agent answers again with the feature's
    /// key. `None` or an empty name takes the person's name away, so the
    /// agent's is shown again. The name follows the rules of an agent's
    /// name and must differ from every other shown feature's.
    pub fn rename_feature(&self, key: &str, name: Option<&str>) -> Result<()> {
        self.own()?;
        self.stored_feature(key)?;
        let name = name.map(clean_person_text).unwrap_or_default();
        if name.is_empty() {
            self.conn.execute(
                "DELETE FROM feature_edits WHERE key = ?1 AND field = 'name'",
                params![key],
            )?;
            return self.mark_changed();
        }
        check_name(&name).map_err(|reason| anyhow!(reason.replacen("its name", "the name", 1)))?;
        let taken = self.features()?.into_iter().find(|other| {
            other.key != key && !other.hidden && other.name.to_lowercase() == name.to_lowercase()
        });
        if let Some(other) = taken {
            bail!("another feature is already called {}", other.name);
        }
        self.conn.execute(
            "INSERT INTO feature_edits (key, field, value) VALUES (?1, 'name', ?2)
             ON CONFLICT(key, field) DO UPDATE SET value = excluded.value",
            params![key, name],
        )?;
        self.mark_changed()
    }

    /// Hide a feature from the picture, or show it again. A hidden
    /// feature stays stored and is listed in `Explained::hidden`.
    pub fn hide_feature(&self, key: &str, hidden: bool) -> Result<()> {
        self.own()?;
        if hidden {
            self.stored_feature(key)?;
            self.conn.execute(
                "INSERT INTO feature_edits (key, field, value) VALUES (?1, 'hidden', '1')
                 ON CONFLICT(key, field) DO UPDATE SET value = excluded.value",
                params![key],
            )?;
        } else {
            self.conn.execute(
                "DELETE FROM feature_edits WHERE key = ?1 AND field = 'hidden'",
                params![key],
            )?;
        }
        self.mark_changed()
    }

    /// Move a function of the map to the feature `to_key`, over what the
    /// agent said. Moving it back to the only feature the agent put it in
    /// removes the move.
    pub fn move_function(&self, function: &str, to_key: &str) -> Result<()> {
        self.own()?;
        let path: Option<String> = self
            .conn
            .prepare("SELECT path FROM nodes WHERE id = ?1 AND kind = 'function'")?
            .query_map(params![function], |row| row.get::<_, Option<String>>(0))?
            .next()
            .transpose()?
            .flatten();
        let Some(path) = path else {
            bail!("there is no function {function} on the map");
        };
        self.stored_feature(to_key)?;
        // The features the agent put the function in.
        let mut statement = self.conn.prepare("SELECT key, body FROM features")?;
        let rows = statement.query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })?;
        let mut agent_keys: Vec<String> = Vec::new();
        for row in rows {
            let (key, body) = row?;
            let body: FeatureBody = serde_json::from_str(&body).unwrap_or_default();
            if body.functions.iter().any(|id| id == function) {
                agent_keys.push(key);
            }
        }
        if agent_keys == [to_key] {
            self.conn.execute(
                "DELETE FROM function_moves WHERE function = ?1",
                params![function],
            )?;
        } else {
            let hash: String = self
                .conn
                .prepare("SELECT hash FROM files WHERE path = ?1")?
                .query_map(params![path], |row| row.get::<_, String>(0))?
                .next()
                .transpose()?
                .unwrap_or_default();
            self.conn.execute(
                "INSERT INTO function_moves (function, feature, hash) VALUES (?1, ?2, ?3)
                 ON CONFLICT(function) DO UPDATE SET
                     feature = excluded.feature, hash = excluded.hash",
                params![function, to_key, hash],
            )?;
        }
        self.mark_changed()
    }

    /// The moves the person made: (function id, key of the feature it was
    /// moved to), by function id. A move whose function or feature is gone
    /// is left out, as `features` leaves it out.
    pub fn function_moves(&self) -> Result<Vec<(String, String)>> {
        if !self.mine {
            return Ok(Vec::new());
        }
        let mut statement = self.conn.prepare(
            "SELECT m.function, m.feature FROM function_moves m
             JOIN nodes n ON n.id = m.function AND n.kind = 'function'
             JOIN features f ON f.key = m.feature
             ORDER BY m.function",
        )?;
        let rows = statement.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// An error unless the agent's answer stored a feature with `key`.
    fn stored_feature(&self, key: &str) -> Result<()> {
        let found: i64 = self.conn.query_row(
            "SELECT COUNT(*) FROM features WHERE key = ?1",
            params![key],
            |row| row.get(0),
        )?;
        if found == 0 {
            bail!("there is no feature with the key {key}");
        }
        Ok(())
    }

    /// Everything an agent wrote about the project, as one value, or
    /// `None` when no feature is stored. The recipe is checked again
    /// against the features; a missing or broken one is replaced by the
    /// default recipe, so the picture never depends on it.
    pub fn explained(&self) -> Result<Option<Explained>> {
        let features = self.features()?;
        if features.is_empty() {
            return Ok(None);
        }
        let first_agent = features[0].agent.clone();
        // Hidden features leave the picture and the recipe; with the lead
        // hidden, the first shown feature in the order leads.
        let (hidden, features): (Vec<Feature>, Vec<Feature>) =
            features.into_iter().partition(|feature| feature.hidden);
        // So do features whose code is gone from the map; they come back
        // when it does.
        let (gone, features): (Vec<Feature>, Vec<Feature>) =
            features.into_iter().partition(|feature| feature.gone);
        let recipe = self
            .meta("explain_recipe")?
            .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok());
        let (recipe, recipe_edited) = self.recipe_with_edits(recipe, &features)?;
        let agent = match self.meta("explain_agent")? {
            Some(agent) => agent,
            None => first_agent,
        };
        Ok(Some(Explained {
            agent,
            summary: self.meta("explain_summary")?.unwrap_or_default(),
            features,
            recipe,
            hidden,
            gone,
            recipe_edited,
        }))
    }

    /// The agent's stored recipe with the person's fields put over it one
    /// by one, then checked and completed against the shown features.
    /// Returns the recipe and the names of the fields that are the
    /// person's: a `lead` that is gone or hidden is not.
    fn recipe_with_edits(
        &self,
        agent: Option<serde_json::Value>,
        features: &[Feature],
    ) -> Result<(crate::explain::Recipe, Vec<String>)> {
        let edits = self.recipe_edits()?;
        if edits.is_empty() {
            let recipe = crate::explain::stored_recipe(agent.as_ref(), features);
            return Ok((recipe, Vec::new()));
        }
        // A recipe und cannot read counts as none: the person's fields
        // then go over und's default.
        let mut raw = match agent {
            Some(serde_json::Value::Object(raw)) => raw,
            _ => serde_json::Map::new(),
        };
        let mut edited = Vec::new();
        if let Some(arrangement) = edits.arrangement {
            raw.insert("arrangement".into(), arrangement.as_str().into());
            edited.push("arrangement".to_string());
        }
        if let Some(order) = &edits.order {
            raw.insert("order".into(), order.clone().into());
            edited.push("order".to_string());
        }
        if let Some(lead) = &edits.lead {
            if features.iter().any(|feature| &feature.key == lead) {
                raw.insert("lead".into(), lead.as_str().into());
                edited.push("lead".to_string());
            } else {
                raw.remove("lead");
            }
        }
        if let Some(ways) = edits.ways {
            raw.insert("ways".into(), ways.as_str().into());
            edited.push("ways".to_string());
        }
        let raw = serde_json::Value::Object(raw);
        let recipe = crate::explain::stored_recipe(Some(&raw), features);
        Ok((recipe, edited))
    }

    /// The recipe fields the person chose for this project. A value that
    /// is not one und knows counts as not chosen: a `.und` folder can come
    /// with a project someone else made.
    pub fn recipe_edits(&self) -> Result<RecipeEdits> {
        if !self.mine {
            return Ok(RecipeEdits::default());
        }
        let Some(text) = self.meta("recipe_edits")? else {
            return Ok(RecipeEdits::default());
        };
        let Ok(serde_json::Value::Object(raw)) = serde_json::from_str(&text) else {
            return Ok(RecipeEdits::default());
        };
        let key = |value: &serde_json::Value| {
            value
                .as_str()
                .map(clean_person_text)
                .filter(|key| !key.is_empty())
        };
        Ok(RecipeEdits {
            arrangement: raw
                .get("arrangement")
                .and_then(|value| serde_json::from_value::<Arrangement>(value.clone()).ok()),
            order: raw.get("order").and_then(|value| {
                value
                    .as_array()
                    .map(|keys| keys.iter().filter_map(key).collect())
            }),
            lead: raw.get("lead").and_then(key),
            // Stored as "off" or "lines"; the first version stored a bool.
            ways: match raw.get("ways") {
                Some(serde_json::Value::String(name)) => Ways::from_name(name),
                Some(serde_json::Value::Bool(lines)) => {
                    Some(if *lines { Ways::Lines } else { Ways::Off })
                }
                _ => None,
            },
        })
    }

    /// Store the recipe fields the person chose; a field left `None` is the
    /// agent's again. The agent's own recipe is not changed.
    pub fn set_recipe_edits(&self, edits: &RecipeEdits) -> Result<()> {
        self.own()?;
        if edits.is_empty() {
            self.remove_meta("recipe_edits")?;
            return self.mark_changed();
        }
        let mut raw = serde_json::Map::new();
        if let Some(arrangement) = edits.arrangement {
            raw.insert("arrangement".into(), arrangement.as_str().into());
        }
        if let Some(order) = &edits.order {
            raw.insert("order".into(), order.clone().into());
        }
        if let Some(lead) = &edits.lead {
            raw.insert("lead".into(), lead.as_str().into());
        }
        if let Some(ways) = edits.ways {
            raw.insert("ways".into(), ways.as_str().into());
        }
        let raw = crate::json_order::sorted(serde_json::Value::Object(raw));
        self.set_meta("recipe_edits", &raw.to_string())?;
        self.mark_changed()
    }

    /// Which picture the map shows first. Not chosen (or a value und does
    /// not know): the picture by feature when features are stored, else
    /// the building of folders. Whether "where it runs" can be shown is
    /// the caller's to check (`ShownBy::offered`).
    pub fn shown_by(&self) -> Result<ShownBy> {
        if !self.mine {
            return Ok(ShownBy::Folder);
        }
        if let Some(shown_by) = self
            .meta("shown_by")?
            .and_then(|text| ShownBy::from_name(&text))
        {
            return Ok(shown_by);
        }
        let features: i64 = self
            .conn
            .query_row("SELECT COUNT(*) FROM features", [], |row| row.get(0))?;
        Ok(if features > 0 {
            ShownBy::WhatItDoes
        } else {
            ShownBy::Folder
        })
    }

    pub fn set_shown_by(&self, shown_by: ShownBy) -> Result<()> {
        self.own()?;
        self.set_meta("shown_by", shown_by.as_str())?;
        self.mark_changed()
    }

    /// The words the agent is asked to write in; `Plain` unless the person
    /// chose otherwise.
    pub fn words(&self) -> Result<Words> {
        if !self.mine {
            return Ok(Words::Plain);
        }
        Ok(self
            .meta("explain_words")?
            .and_then(|text| Words::from_name(&text))
            .unwrap_or_default())
    }

    /// Choose the words for the next questions to the agent. The stored
    /// features keep the words they were written in.
    pub fn set_words(&self, words: Words) -> Result<()> {
        self.own()?;
        self.set_meta("explain_words", words.as_str())
    }

    /// Replace the stored features with a checked answer, in one
    /// transaction. A feature whose words, place, body and files are the
    /// same as stored keeps its row as it is (its `made_at` and `run`
    /// too), so storing the same answer twice changes nothing. Features
    /// the answer no longer has are removed; the user's own edits stay.
    pub(crate) fn save_features(
        &mut self,
        run: i64,
        agent: &str,
        summary: &str,
        recipe_json: &str,
        features: &[NewFeature],
    ) -> Result<()> {
        self.own()?;
        let made_at = now_ms();
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        {
            // What is stored now: key -> (name, about, place, body, agent),
            // and key -> its files with their hashes.
            type Row = (String, String, i64, String, String);
            let mut select =
                tx.prepare("SELECT key, name, about, place, body, agent FROM features")?;
            let stored: HashMap<String, Row> = select
                .query_map([], |row| {
                    Ok((
                        row.get(0)?,
                        (
                            row.get(1)?,
                            row.get(2)?,
                            row.get(3)?,
                            row.get(4)?,
                            row.get(5)?,
                        ),
                    ))
                })?
                .collect::<rusqlite::Result<_>>()?;
            let mut select = tx.prepare("SELECT key, path, hash FROM feature_files")?;
            let mut stored_files: HashMap<String, BTreeSet<(String, String)>> = HashMap::new();
            let rows = select.query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                ))
            })?;
            for row in rows {
                let (key, path, hash) = row?;
                stored_files.entry(key).or_default().insert((path, hash));
            }

            let mut upsert = tx.prepare(
                "INSERT INTO features (key, name, about, place, body, agent, made_at, run)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
                 ON CONFLICT(key) DO UPDATE SET
                     name = excluded.name, about = excluded.about, place = excluded.place,
                     body = excluded.body, agent = excluded.agent,
                     made_at = excluded.made_at, run = excluded.run",
            )?;
            let mut delete_files = tx.prepare("DELETE FROM feature_files WHERE key = ?1")?;
            let mut insert_file =
                tx.prepare("INSERT INTO feature_files (key, path, hash) VALUES (?1, ?2, ?3)")?;
            let no_files = BTreeSet::new();
            for feature in features {
                let row: Row = (
                    feature.name.clone(),
                    feature.about.clone(),
                    feature.place as i64,
                    feature.body.clone(),
                    agent.to_string(),
                );
                let files: BTreeSet<(String, String)> = feature.files.iter().cloned().collect();
                if stored.get(&feature.key) == Some(&row)
                    && stored_files.get(&feature.key).unwrap_or(&no_files) == &files
                {
                    continue;
                }
                upsert.execute(params![
                    feature.key,
                    row.0,
                    row.1,
                    row.2,
                    row.3,
                    row.4,
                    made_at,
                    run
                ])?;
                delete_files.execute(params![feature.key])?;
                for (path, hash) in &files {
                    insert_file.execute(params![feature.key, path, hash])?;
                }
            }

            let keep: BTreeSet<&str> = features.iter().map(|f| f.key.as_str()).collect();
            let mut delete = tx.prepare("DELETE FROM features WHERE key = ?1")?;
            for key in stored.keys().filter(|key| !keep.contains(key.as_str())) {
                delete.execute(params![key])?;
            }
            tx.execute(
                "DELETE FROM feature_files WHERE key NOT IN (SELECT key FROM features)",
                [],
            )?;
            for (key, value) in [
                ("explain_summary", summary),
                ("explain_recipe", recipe_json),
                ("explain_agent", agent),
            ] {
                tx.execute(
                    "INSERT INTO meta (key, value) VALUES (?1, ?2)
                     ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                    params![key, value],
                )?;
            }
        }
        tx.commit()?;
        self.mark_changed()
    }

    /// Store a feature's body with its checked way and notes, and tie it
    /// to the files they point at. A file the feature already points at
    /// keeps the hash it was checked with.
    pub(crate) fn save_way(
        &mut self,
        key: &str,
        body: &str,
        files: &[(String, String)],
    ) -> Result<()> {
        self.own()?;
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute(
            "UPDATE features SET body = ?2 WHERE key = ?1",
            params![key, body],
        )?;
        {
            let mut insert = tx.prepare(
                "INSERT OR IGNORE INTO feature_files (key, path, hash) VALUES (?1, ?2, ?3)",
            )?;
            for (path, hash) in files {
                insert.execute(params![key, path, hash])?;
            }
        }
        tx.commit()?;
        self.mark_changed()
    }

    /// Store a checked update of one feature, in one transaction: its
    /// body, the agent's sentence when the answer had a good one, the run
    /// and the time, and its files with the hashes they have now (the
    /// old ones are dropped, so the feature is no longer out of date).
    /// Its key, name and place stay as they are, and so do the user's
    /// edits.
    pub(crate) fn save_update(
        &mut self,
        key: &str,
        about: Option<&str>,
        body: &str,
        files: &[(String, String)],
        run: i64,
    ) -> Result<()> {
        self.own()?;
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let changed = tx.execute(
            "UPDATE features SET body = ?2, about = COALESCE(?3, about), run = ?4, made_at = ?5
             WHERE key = ?1",
            params![key, body, about, run, now_ms()],
        )?;
        if changed == 0 {
            anyhow::bail!("there is no feature with the key {key}");
        }
        tx.execute("DELETE FROM feature_files WHERE key = ?1", params![key])?;
        {
            let mut insert =
                tx.prepare("INSERT INTO feature_files (key, path, hash) VALUES (?1, ?2, ?3)")?;
            for (path, hash) in files {
                insert.execute(params![key, path, hash])?;
            }
        }
        tx.commit()?;
        self.mark_changed()
    }

    /// Tell an open map that there is something new to show.
    pub fn mark_changed(&self) -> Result<()> {
        self.set_meta("scanned_at", &now_ms().to_string())
    }

    /// Load the whole graph into memory.
    pub fn load_graph(&self) -> Result<Graph> {
        let mut nodes = self.select_nodes("WHERE ?1 = ?1 ORDER BY id", "")?;
        let mut summaries = self.summaries()?;
        for node in &mut nodes {
            node.summary = summaries.remove(&node.id);
        }
        let mut statement = self
            .conn
            .prepare("SELECT src, dst, kind, confidence, line FROM edges")?;
        let rows = statement.query_map([], |row| {
            let kind: String = row.get(2)?;
            let confidence: String = row.get(3)?;
            Ok(Edge {
                src: row.get(0)?,
                dst: row.get(1)?,
                kind: edge_kind_from(&kind),
                confidence: if confidence == "inferred" {
                    Confidence::Inferred
                } else {
                    Confidence::Exact
                },
                line: row.get(4)?,
            })
        })?;
        let edges = rows.collect::<rusqlite::Result<Vec<_>>>()?;
        let json = |key: &str| -> Result<Option<String>> { self.meta(key) };
        Ok(Graph {
            nodes,
            edges,
            group_names: self.group_names()?,
            manifests: json("manifests")?
                .and_then(|text| serde_json::from_str(&text).ok())
                .unwrap_or_default(),
            readmes: json("readmes")?
                .and_then(|text| serde_json::from_str(&text).ok())
                .unwrap_or_default(),
        })
    }

    pub fn counts(&self) -> Result<(usize, usize)> {
        let nodes: i64 = self
            .conn
            .query_row("SELECT COUNT(*) FROM nodes", [], |r| r.get(0))?;
        let edges: i64 = self
            .conn
            .query_row("SELECT COUNT(*) FROM edges", [], |r| r.get(0))?;
        Ok((nodes as usize, edges as usize))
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

/// The time now, in milliseconds since 1970.
/// Text the person wrote, as stored and as read back: control signs and
/// terminal escape codes removed, whitespace collapsed.
fn clean_person_text(raw: &str) -> String {
    strip_controls(raw)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// Add `item` to a sorted list unless it is there.
fn insert_sorted(list: &mut Vec<String>, item: &str) {
    if let Err(at) = list.binary_search_by(|probe| probe.as_str().cmp(item)) {
        list.insert(at, item.to_string());
    }
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

fn node_kind_from(text: &str) -> NodeKind {
    match text {
        "module" => NodeKind::Module,
        "document" => NodeKind::Document,
        "config" => NodeKind::Config,
        "function" => NodeKind::Function,
        "class" => NodeKind::Class,
        "data" => NodeKind::Data,
        _ => NodeKind::File,
    }
}

fn edge_kind_from(text: &str) -> EdgeKind {
    match text {
        "contains" => EdgeKind::Contains,
        "calls" => EdgeKind::Calls,
        "renders" => EdgeKind::Renders,
        "inherits" => EdgeKind::Inherits,
        "implements" => EdgeKind::Implements,
        "tested_by" => EdgeKind::TestedBy,
        "requests" => EdgeKind::Requests,
        "reads" => EdgeKind::Reads,
        "writes" => EdgeKind::Writes,
        _ => EdgeKind::Imports,
    }
}

/// In a SQL `LIKE` pattern, `%` and `_` are wildcards. Escape them so that
/// the user's text is matched literally.
fn escape_like(text: &str) -> String {
    text.replace('\\', "\\\\")
        .replace('%', "\\%")
        .replace('_', "\\_")
}

/// The key in `meta` of the hash of the map that was written last.
const GRAPH_HASH: &str = "graph_hash";

/// A hash of everything `write_scan` writes of `graph`, made without a
/// copy of the map in memory.
fn graph_hash(graph: &Graph) -> Result<String> {
    let mut hasher = blake3::Hasher::new();
    // A new und may write the same map in another way: it writes once.
    hasher.update(concat!("und ", env!("CARGO_PKG_VERSION"), "\n").as_bytes());
    serde_json::to_writer(&mut hasher, graph)?;
    Ok(hasher.finalize().to_hex().to_string())
}

fn now_millis() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A text longer than any id finds nothing, instead of SQLite's error
    /// about a pattern that is too complex.
    #[test]
    fn a_text_longer_than_any_id_finds_nothing() {
        let db = std::env::temp_dir().join(format!("und-long-lookup-{}.db", std::process::id()));
        let _ = std::fs::remove_file(&db);
        let store = Store::open(&db).unwrap();
        assert!(store.find_nodes(&"a".repeat(100_000)).unwrap().is_empty());
        assert!(store
            .find_nodes(&"a".repeat(Store::LOOKUP_LIMIT))
            .unwrap()
            .is_empty());
        drop(store);
        for suffix in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(format!("{}{suffix}", db.display()));
        }
    }

    /// A map from before `screens.label` that cannot be written (here a
    /// connection that may only read) is read without the column.
    #[test]
    fn screens_without_the_label_are_read_when_it_cannot_be_added() {
        let db = std::env::temp_dir().join(format!("und-store-label-{}.db", std::process::id()));
        let _ = std::fs::remove_file(&db);
        let writer = Connection::open(&db).unwrap();
        writer
            .execute_batch(
                "CREATE TABLE screens (
                     id INTEGER PRIMARY KEY AUTOINCREMENT, image_hash TEXT NOT NULL,
                     function TEXT NOT NULL, file TEXT NOT NULL, file_hash TEXT NOT NULL,
                     source TEXT NOT NULL, added_at INTEGER NOT NULL);
                 INSERT INTO screens (image_hash, function, file, file_hash, source, added_at)
                 VALUES ('ab', 'src/a.ts#f', 'src/a.ts', 'cd', 'agent', 1);",
            )
            .unwrap();
        drop(writer);
        let reader =
            Connection::open_with_flags(&db, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
        let mut store = Store {
            conn: reader,
            path: db.clone(),
            mine: true,
            home_from: None,
            key: PersonKey::random(),
            unbound: false,
            files_mine: true,
            files_seal: None,
            screens_label: true,
            screens_v2: false,
            wal: false,
            in_cache: false,
        };
        store.screens_label = store.give_screens_a_label().unwrap();
        assert!(!store.screens_label);
        let rows = store.screen_rows().unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].label, None);
        assert_eq!(rows[0].function, "src/a.ts#f");
        assert_eq!(rows[0].kind, crate::screens::ArtifactKind::UiScreen);
        drop(store);
        let _ = std::fs::remove_file(&db);
    }

    /// A writable v1 `screens` table (with `label`, before unified visual
    /// artifact columns) upgrades seamlessly on open and preserves existing rows.
    #[test]
    fn v1_screens_table_upgrades_to_unified_visual_columns_cleanly() {
        let db = fresh_db("upgrade-screens-v2");
        let key = PersonKey::random();
        // First create a genuine owned/sealed database, then replace `screens`
        // with the older v1 8-column schema and one legacy row.
        drop(Store::open_as(&db, &key).unwrap());
        let conn = Connection::open(&db).unwrap();
        conn.execute_batch(
            "DROP TABLE screens;
             CREATE TABLE screens (
                 id INTEGER PRIMARY KEY AUTOINCREMENT, image_hash TEXT NOT NULL,
                 function TEXT NOT NULL, file TEXT NOT NULL, file_hash TEXT NOT NULL,
                 source TEXT NOT NULL, label TEXT, added_at INTEGER NOT NULL);
             INSERT INTO screens (image_hash, function, file, file_hash, source, label, added_at)
             VALUES ('ab', 'src/a.ts#f', 'src/a.ts', 'cd', 'person', NULL, 42);",
        )
        .unwrap();
        drop(conn);

        let store = Store::open_as(&db, &key).unwrap();
        assert!(store.is_mine());
        assert!(store.screens_v2);
        let rows = store.screen_rows().unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].kind, crate::screens::ArtifactKind::UiScreen);
        assert_eq!(rows[0].caption, None);
        assert_eq!(rows[0].function, "src/a.ts#f");
        drop(store);
        remove_db(&db);
    }

    /// A rename that fails part way moves nothing: the map, its `-wal`
    /// and its `-shm` stay together where they were (#465).
    #[test]
    fn a_map_is_moved_aside_whole_or_not_at_all() {
        let dir = std::env::temp_dir().join(format!("und-aside-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let db = dir.join("graph.db");
        for (suffix, text) in [("", "map"), ("-wal", "wal"), ("-shm", "shm")] {
            std::fs::write(dir.join(format!("graph.db{suffix}")), text).unwrap();
        }
        let names = || {
            let mut names: Vec<String> = std::fs::read_dir(&dir)
                .unwrap()
                .flatten()
                .map(|entry| entry.file_name().to_string_lossy().to_string())
                .collect();
            names.sort();
            names
        };
        // The `-shm` cannot move: the two before it come back.
        let fail_shm = |from: &Path, to: &Path| {
            if from.to_string_lossy().ends_with("-shm") {
                Err(std::io::Error::other("held open"))
            } else {
                std::fs::rename(from, to)
            }
        };
        assert!(move_aside_with(&db, &fail_shm).is_err());
        assert_eq!(names(), ["graph.db", "graph.db-shm", "graph.db-wal"]);
        assert_eq!(
            std::fs::read_to_string(dir.join("graph.db-wal")).unwrap(),
            "wal"
        );
        // The map itself cannot move (Windows, while it is open): nothing moved.
        let fail_map = |from: &Path, to: &Path| {
            if from == db.as_path() {
                Err(std::io::Error::other("held open"))
            } else {
                std::fs::rename(from, to)
            }
        };
        assert!(move_aside_with(&db, &fail_map).is_err());
        assert_eq!(names(), ["graph.db", "graph.db-shm", "graph.db-wal"]);
        // When all can move, all three move together.
        let aside = move_aside(&db).unwrap().unwrap();
        let name = aside.file_name().unwrap().to_string_lossy().to_string();
        assert_eq!(
            names(),
            [name.clone(), format!("{name}-shm"), format!("{name}-wal")]
        );
        assert_eq!(
            std::fs::read_to_string(format!("{}-wal", aside.display())).unwrap(),
            "wal"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn every_connection_waits_for_the_busy_timeout_of_the_store() {
        let db = std::env::temp_dir().join(format!("und-store-busy-{}.db", std::process::id()));
        for suffix in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(format!("{}{suffix}", db.display()));
        }
        let store = Store::open(&db).unwrap();
        let waits: i64 = store
            .conn
            .query_row("PRAGMA busy_timeout", [], |row| row.get(0))
            .unwrap();
        assert_eq!(waits, BUSY_TIMEOUT.as_millis() as i64);
        for suffix in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(format!("{}{suffix}", db.display()));
        }
    }

    use std::cell::Cell;

    use crate::und_folder::{disk_wait, NO_WAL};

    thread_local! {
        /// The disk wait `write_scan` ran with, on this thread.
        static SEEN: Cell<Option<DiskWait>> = const { Cell::new(None) };
        /// How the next `write_scan` on this thread ends: 0 as it should,
        /// 1 with an error, 2 with a panic.
        static SCAN_ENDS: Cell<u8> = const { Cell::new(0) };
    }

    /// Called at the start of `write_scan`.
    pub(super) fn in_write_scan(conn: &Connection) -> Result<()> {
        SEEN.set(Some(disk_wait(conn)?));
        match SCAN_ENDS.replace(0) {
            1 => bail!("a scan that fails"),
            2 => panic!("a scan that panics"),
            _ => Ok(()),
        }
    }

    fn fresh_db(name: &str) -> PathBuf {
        let db = std::env::temp_dir().join(format!("und-store-{name}-{}.db", std::process::id()));
        remove_db(&db);
        db
    }

    fn remove_db(db: &Path) {
        for suffix in ["", "-wal", "-shm", "-lock"] {
            let _ = std::fs::remove_file(format!("{}{suffix}", db.display()));
        }
    }

    /// The scan runs without the disk wait, and every other write waits
    /// again right after it: on a new database and on one opened again.
    #[test]
    fn only_the_scan_does_not_wait_for_the_disk() {
        let db = fresh_db("wait");
        for number in 0..2 {
            let mut store = Store::open(&db).unwrap();
            assert!(store.wal);
            assert_eq!(disk_wait(&store.conn).unwrap(), DiskWait::Full);
            SEEN.set(None);
            // Another map each time: the same map is not written again.
            store.save_scan(&[], &[], &map_number(number)).unwrap();
            assert_eq!(SEEN.get(), Some(DiskWait::Normal));
            assert_eq!(disk_wait(&store.conn).unwrap(), DiskWait::Full);
        }
        remove_db(&db);
    }

    /// A map that differs from any other by its number.
    fn map_number(number: usize) -> Graph {
        let mut graph = Graph::default();
        graph.readmes.insert(String::new(), format!("map {number}"));
        graph
    }

    /// A scan that makes the same map again writes only its time; a
    /// changed map, or a changed file, is written in full.
    #[test]
    fn the_same_map_is_not_written_again() {
        let db = fresh_db("same-map");
        let mut store = Store::open(&db).unwrap();
        let scanned = |store: &Store| store.meta("scanned_at").unwrap().unwrap();
        SEEN.set(None);
        store.save_scan(&[], &[], &map_number(1)).unwrap();
        assert!(SEEN.take().is_some(), "the first map is written");
        let first = scanned(&store);
        std::thread::sleep(std::time::Duration::from_millis(5));
        store.save_scan(&[], &[], &map_number(1)).unwrap();
        assert!(SEEN.take().is_none(), "the same map is written again");
        assert_ne!(scanned(&store), first, "the time of the scan is kept");
        store.save_scan(&[], &[], &map_number(2)).unwrap();
        assert!(SEEN.take().is_some(), "a changed map is not written");
        store
            .save_scan(&[], &["src/gone.ts".to_string()], &map_number(2))
            .unwrap();
        assert!(SEEN.take().is_some(), "a removed file is not written");
        drop(store);
        remove_db(&db);
    }

    /// A scan that fails or panics leaves the wait on for what comes next.
    #[test]
    fn a_failed_scan_leaves_the_disk_wait_on() {
        let db = fresh_db("wait-fail");
        let mut store = Store::open(&db).unwrap();
        SCAN_ENDS.set(1);
        assert!(store.save_scan(&[], &[], &map_number(1)).is_err());
        assert_eq!(SEEN.get(), Some(DiskWait::Normal));
        assert_eq!(disk_wait(&store.conn).unwrap(), DiskWait::Full);
        SCAN_ENDS.set(2);
        let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            store.save_scan(&[], &[], &map_number(2))
        }));
        assert!(panicked.is_err());
        assert_eq!(disk_wait(&store.conn).unwrap(), DiskWait::Full);
        drop(store);
        remove_db(&db);
    }

    /// The writes of what a scan cannot make again wait for the disk, also
    /// right after a scan.
    #[test]
    fn words_screens_and_features_wait_for_the_disk() {
        let db = fresh_db("wait-words");
        let mut store = Store::open(&db).unwrap();
        assert!(store.is_mine());
        let graph = Graph::default();
        store.save_scan(&[], &[], &graph).unwrap();
        store.set_meta("shown_by", "feature").unwrap();
        assert_eq!(disk_wait(&store.conn).unwrap(), DiskWait::Full);
        store.save_scan(&[], &[], &graph).unwrap();
        let screen = crate::screens::Screen {
            id: 0,
            image_hash: "ab".to_string(),
            function: "src/a.ts#f".to_string(),
            file: "src/a.ts".to_string(),
            file_hash: "cd".to_string(),
            source: crate::screens::Source::Person,
            label: None,
            added_at: 1,
            image: PathBuf::new(),
            kind: crate::screens::ArtifactKind::UiScreen,
            caption: None,
            cell_ref: None,
            fallback_file: None,
            table_json: None,
        };
        store.add_screen(&screen).unwrap();
        assert_eq!(disk_wait(&store.conn).unwrap(), DiskWait::Full);
        store.save_scan(&[], &[], &graph).unwrap();
        store.save_features(1, "agent", "about", "{}", &[]).unwrap();
        assert_eq!(disk_wait(&store.conn).unwrap(), DiskWait::Full);
        drop(store);
        remove_db(&db);
    }

    /// Where SQLite cannot use WAL, nothing skips the disk wait: a commit
    /// that does not wait could break the whole file there.
    #[test]
    fn without_wal_every_commit_waits_for_the_disk() {
        let db = fresh_db("no-wal");
        NO_WAL.set(true);
        let mut store = Store::open(&db).unwrap();
        NO_WAL.set(false);
        assert!(!store.wal);
        let mode: String = store
            .conn
            .query_row("PRAGMA journal_mode", [], |row| row.get(0))
            .unwrap();
        assert_eq!(mode, "delete");
        assert_eq!(disk_wait(&store.conn).unwrap(), DiskWait::Full);
        SEEN.set(None);
        store.save_scan(&[], &[], &Graph::default()).unwrap();
        assert_eq!(SEEN.get(), Some(DiskWait::Full));
        assert_eq!(disk_wait(&store.conn).unwrap(), DiskWait::Full);
        drop(store);
        remove_db(&db);
    }

    /// SQLite keeps another mode, without an error, when WAL is not
    /// possible (here a database in memory): `switch_to_wal` says so.
    #[test]
    fn switch_to_wal_reads_the_mode_sqlite_kept() {
        let conn = Connection::open_in_memory().unwrap();
        assert!(!switch_to_wal(&conn).unwrap());
    }

    #[test]
    fn the_print_of_the_files_changes_with_a_file_and_only_then() {
        let db = std::env::temp_dir().join(format!("und-store-print-{}.db", std::process::id()));
        for suffix in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(format!("{}{suffix}", db.display()));
        }
        let mut store = Store::open(&db).unwrap();
        let graph = Graph::default();
        fn file<'a>(path: &'a str, hash: &'a str) -> FileToSave<'a> {
            FileToSave {
                path,
                hash,
                lang: "typescript",
                facts_json: "{}".to_string(),
            }
        }
        store
            .save_scan(&[file("a.ts", "1"), file("b.ts", "2")], &[], &graph)
            .unwrap();
        let first = store.files_print().unwrap();
        // A scan that found nothing new: the same print.
        store.save_scan(&[], &[], &graph).unwrap();
        assert_eq!(store.files_print().unwrap(), first);
        // An edited file, then a removed one: a new print each time.
        store.save_scan(&[file("a.ts", "3")], &[], &graph).unwrap();
        let edited = store.files_print().unwrap();
        assert_ne!(edited, first);
        store.save_scan(&[], &["b.ts".to_string()], &graph).unwrap();
        assert_ne!(store.files_print().unwrap(), edited);

        drop(store);
        for suffix in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(format!("{}{suffix}", db.display()));
        }
    }

    #[test]
    fn persists_node_loc_and_renders_edges_and_migrates_legacy_db() {
        let db = std::env::temp_dir().join(format!("und-store-loc-{}.db", std::process::id()));
        for suffix in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(format!("{}{suffix}", db.display()));
        }

        // Simulate a legacy database whose `nodes` table predates `loc`.
        {
            let conn = Connection::open(&db).unwrap();
            conn.execute_batch(
                "CREATE TABLE nodes (
                    id TEXT PRIMARY KEY, kind TEXT NOT NULL, subkind TEXT,
                    name TEXT NOT NULL, path TEXT, start_line INTEGER, end_line INTEGER,
                    parent TEXT, exported INTEGER NOT NULL, signature TEXT, doc TEXT
                );",
            )
            .unwrap();
        }

        let mut store = Store::open(&db).unwrap();
        let graph = Graph {
            nodes: vec![
                Node {
                    id: "src/App.tsx".to_string(),
                    kind: NodeKind::File,
                    subkind: Some("typescript".to_string()),
                    name: "App.tsx".to_string(),
                    path: Some("src/App.tsx".to_string()),
                    start_line: None,
                    end_line: None,
                    parent: None,
                    exported: false,
                    signature: None,
                    doc: None,
                    summary: None,
                    loc: Some(42),
                    body_hash: None,
                },
                Node {
                    id: "src/Button.tsx".to_string(),
                    kind: NodeKind::File,
                    subkind: Some("typescript".to_string()),
                    name: "Button.tsx".to_string(),
                    path: Some("src/Button.tsx".to_string()),
                    start_line: None,
                    end_line: None,
                    parent: None,
                    exported: false,
                    signature: None,
                    doc: None,
                    summary: None,
                    loc: Some(15),
                    body_hash: None,
                },
            ],
            edges: vec![Edge {
                src: "src/App.tsx".to_string(),
                dst: "src/Button.tsx".to_string(),
                kind: EdgeKind::Renders,
                confidence: Confidence::Exact,
                line: Some(10),
            }],
            ..Graph::default()
        };
        store.save_scan(&[], &[], &graph).unwrap();
        let loaded = store.load_graph().unwrap();
        assert_eq!(loaded.nodes[0].loc, Some(42));
        assert_eq!(loaded.nodes[1].loc, Some(15));
        assert_eq!(loaded.edges[0].kind, EdgeKind::Renders);

        for suffix in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(format!("{}{suffix}", db.display()));
        }
    }

    #[test]
    fn concurrent_scans_on_a_fresh_project_all_succeed_and_keep_one_valid_seal() {
        let base = std::env::temp_dir().join(format!("und-concurrent-scan-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        for round in 0..5 {
            let root = base.join(format!("round-{round}"));
            std::fs::create_dir_all(root.join("src")).unwrap();
            std::fs::write(
                root.join("src/math.ts"),
                "export function add(a: number, b: number) { return a + b; }\n",
            )
            .unwrap();
            std::fs::write(
                root.join("src/app.ts"),
                "import { add } from './math';\nexport function run() { return add(1, 2); }\n",
            )
            .unwrap();
            let barrier = std::sync::Barrier::new(6);
            let errors: Vec<String> = std::thread::scope(|scope| {
                let handles: Vec<_> = (0..6)
                    .map(|_| {
                        scope.spawn(|| {
                            barrier.wait();
                            crate::scan(&crate::ScanOptions {
                                root: root.clone(),
                                db_path: None,
                                force: true,
                            })
                            .map(|_| ())
                            .map_err(|err| format!("{err:#}"))
                        })
                    })
                    .collect();
                handles
                    .into_iter()
                    .filter_map(|handle| handle.join().unwrap().err())
                    .collect()
            });
            assert!(
                errors.is_empty(),
                "round {round} had scan errors: {errors:?}"
            );
            let store = Store::open(&Store::default_path(&root)).unwrap();
            assert!(store.is_mine(), "round {round} lost ownership seal");
            assert!(
                !store.find_nodes("add").unwrap().is_empty(),
                "round {round} missing scanned nodes"
            );
        }
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn concurrent_opens_on_a_fresh_database_all_succeed_and_share_one_seal() {
        let base = std::env::temp_dir().join(format!("und-concurrent-open-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let key = PersonKey::random();
        for round in 0..10 {
            let db = base.join(format!("round-{round}/.und/graph.db"));
            let barrier = std::sync::Barrier::new(8);
            let results: Vec<Result<(bool, Option<String>), String>> =
                std::thread::scope(|scope| {
                    let handles: Vec<_> = (0..8)
                        .map(|_| {
                            scope.spawn(|| {
                                barrier.wait();
                                Store::open_as(&db, &key)
                                    .and_then(|store| Ok((store.is_mine(), store.meta("map_id")?)))
                                    .map_err(|err| format!("{err:#}"))
                            })
                        })
                        .collect();
                    handles.into_iter().map(|h| h.join().unwrap()).collect()
                });
            let mut ids = BTreeSet::new();
            for result in results {
                let (mine, id) = result.unwrap_or_else(|err| panic!("round {round} failed: {err}"));
                assert!(mine, "round {round} opened as not mine");
                ids.insert(id.expect("round has map_id"));
            }
            assert_eq!(
                ids.len(),
                1,
                "round {round} produced multiple map_ids: {ids:?}"
            );
            let store = Store::open_as(&db, &key).unwrap();
            assert!(store.is_mine(), "round {round} final check failed");
        }
        let _ = std::fs::remove_dir_all(&base);
    }
}
