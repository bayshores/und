//! The trail: a record of what a coding agent read, searched and edited
//! in a project, and of what it asked the map. A person reads it to see
//! what the agent did while they were not looking.
//!
//! It is kept in its own SQLite file, `.und/trail.db`, next to the map.
//! It names the map it was kept for, and is used only next to that map,
//! when the map is the person's own (`Trail::of_project`). Nothing in it
//! leaves the computer. It holds paths, tool names and
//! search words. It never holds what is inside a file, and it never
//! holds the text of a prompt.
//!
//! Events come from two places:
//! - the hooks of an agent (see `plugin/hooks/hooks.json`), which start
//!   `und trail record` with one event as JSON on standard input;
//! - `und mcp`, which records each question an agent asks the map.

use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result};
use rusqlite::{params, Connection, OptionalExtension};
use serde::Serialize;
use serde_json::Value;

use crate::store::DATA_DIR;
use crate::und_folder::{
    map_if_mine, open_database, remove, set_disk_wait, switch_to_wal, DiskWait,
};

/// The sentence und says when a project's agent trail (`.und/trail.db`)
/// cannot be read as a SQLite database: a file that is damaged or cut
/// short.
pub const BROKEN_TRAIL: &str = "the agent trail of this project, in .und/trail.db, is broken, so und cannot read it. run `und trail clear` to delete it and start fresh";

/// The error of a trail file that cannot be read as a SQLite database
/// (`BROKEN_TRAIL`). Does not wrap the SQLite error, so it is never
/// mistaken for a broken `graph.db` (`trust::is_broken_map`).
#[derive(Debug)]
pub struct BrokenTrail;

impl std::fmt::Display for BrokenTrail {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(BROKEN_TRAIL)
    }
}

impl std::error::Error for BrokenTrail {}

/// What `Trail::clear_project` deleted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClearTrail {
    /// Deleted this many recorded events from a working trail.
    Events(usize),
    /// Removed a broken `.und/trail.db` (and any `-wal`/`-shm` beside it).
    RemovedBroken,
}

fn map_broken<T>(result: Result<T>) -> Result<T> {
    result.map_err(|error| {
        if crate::trust::is_broken_map(&error) {
            BrokenTrail.into()
        } else {
            error
        }
    })
}

/// The longest text kept for a search or a question. Longer text is cut.
const DETAIL_CHARS: usize = 200;

/// What happened.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum TrailKind {
    /// The agent read a file.
    Read,
    /// The agent searched for text or for file names.
    Search,
    /// The agent changed or made a file.
    Edit,
    /// The agent asked the map a question (an und tool).
    Ask,
    /// The person sent the agent a prompt. Its text is not kept.
    Prompt,
    /// A session of the agent started.
    Start,
    /// The agent finished its answer and waits for the person.
    Stop,
    /// The session ended.
    End,
}

impl TrailKind {
    pub fn as_str(self) -> &'static str {
        match self {
            TrailKind::Read => "read",
            TrailKind::Search => "search",
            TrailKind::Edit => "edit",
            TrailKind::Ask => "ask",
            TrailKind::Prompt => "prompt",
            TrailKind::Start => "start",
            TrailKind::Stop => "stop",
            TrailKind::End => "end",
        }
    }

    fn from_text(text: &str) -> Option<TrailKind> {
        Some(match text {
            "read" => TrailKind::Read,
            "search" => TrailKind::Search,
            "edit" => TrailKind::Edit,
            "ask" => TrailKind::Ask,
            "prompt" => TrailKind::Prompt,
            "start" => TrailKind::Start,
            "stop" => TrailKind::Stop,
            "end" => TrailKind::End,
            _ => return None,
        })
    }
}

/// An event that is not stored yet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewEvent {
    /// The agent's own name for one run of it.
    pub session: String,
    /// Which program it is: `claude-code`, or the name an MCP client gave.
    pub agent: String,
    pub kind: TrailKind,
    /// The file or folder, relative to the project folder, with `/`.
    pub path: Option<String>,
    /// The words of a search, or the tool and name of a question.
    pub detail: Option<String>,
}

/// One stored event.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TrailEvent {
    /// Events are numbered in the order they were stored.
    pub id: i64,
    /// When, in milliseconds since 1970.
    pub at_ms: i64,
    pub session: String,
    pub agent: String,
    pub kind: TrailKind,
    pub path: Option<String>,
    pub detail: Option<String>,
}

/// One run of an agent, in short.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TrailSession {
    pub session: String,
    pub agent: String,
    pub first_ms: i64,
    pub last_ms: i64,
    pub events: usize,
    /// How many different files it read, and how many it edited.
    pub files_read: usize,
    pub files_edited: usize,
}

pub struct Trail {
    conn: Connection,
}

impl Trail {
    /// The default trail file of a project.
    pub fn default_path(root: &Path) -> PathBuf {
        root.join(DATA_DIR).join("trail.db")
    }

    /// True when the agent trail is turned off for `root` because its `.und`
    /// folder (or map file) is read-only.
    pub fn is_turned_off(root: &Path) -> Result<bool> {
        crate::und_folder::project_is_read_only(root)
    }

    /// The trail of the project in `root`, made when missing. `None`
    /// when und was never used on the project (it has no `.und` folder),
    /// or its map is not the person's own. A trail kept for another map,
    /// or for none, starts empty; the numbers of its events go on.
    pub fn of_project(root: &Path) -> Result<Option<Trail>> {
        let data = root.join(DATA_DIR);
        if !std::fs::symlink_metadata(&data).is_ok_and(|meta| meta.is_dir()) {
            return Ok(None);
        }
        let Some(map) = map_if_mine(root)? else {
            return Ok(None);
        };
        let trail = match Trail::open(&Trail::default_path(root)) {
            Ok(trail) => trail,
            Err(err) if crate::trust::is_read_only(&err) => return Ok(None),
            Err(err) => return Err(err),
        };
        map_broken((|| -> Result<()> {
            let kept_for: Option<String> = trail
                .conn
                .query_row(
                    "SELECT value FROM trail_meta WHERE key = 'map'",
                    [],
                    |row| row.get(0),
                )
                .optional()?;
            if kept_for.as_deref() != Some(map.as_str()) {
                let tx = trail.conn.unchecked_transaction()?;
                tx.execute("DELETE FROM events", [])?;
                tx.execute(
                    "INSERT OR REPLACE INTO trail_meta (key, value) VALUES ('map', ?1)",
                    params![map],
                )?;
                tx.commit()?;
            }
            Ok(())
        })())?;
        Ok(Some(trail))
    }

    /// Delete every recorded event of the project in `root`. When the
    /// project's own `.und/trail.db` is broken, remove the damaged file
    /// (and its `-wal`/`-shm` files) without touching `graph.db`. Does
    /// nothing when the project has no map of the person's own.
    pub fn clear_project(root: &Path) -> Result<ClearTrail> {
        let data = root.join(DATA_DIR);
        if !std::fs::symlink_metadata(&data).is_ok_and(|meta| meta.is_dir()) {
            return Ok(ClearTrail::Events(0));
        }
        if map_if_mine(root)?.is_none() {
            return Ok(ClearTrail::Events(0));
        }
        let remove_broken = || -> Result<ClearTrail> {
            let base = Trail::default_path(root);
            for suffix in ["", "-wal", "-shm"] {
                let mut file = base.as_os_str().to_owned();
                file.push(suffix);
                remove(Path::new(&file))?;
            }
            Ok(ClearTrail::RemovedBroken)
        };
        match Trail::of_project(root) {
            Ok(Some(trail)) => match trail.clear() {
                Ok(deleted) => Ok(ClearTrail::Events(deleted)),
                Err(error) if error.downcast_ref::<BrokenTrail>().is_some() => {
                    drop(trail);
                    remove_broken()
                }
                Err(error) => Err(error),
            },
            Ok(None) => Ok(ClearTrail::Events(0)),
            Err(error) if error.downcast_ref::<BrokenTrail>().is_some() => remove_broken(),
            Err(error) => Err(error),
        }
    }

    /// Open the trail file at `path`, creating it if needed, without
    /// asking whose it is (`of_project` does). The folder must exist: a
    /// trail is only kept for a project und was used on. No part of it is
    /// followed when it is a link.
    pub(crate) fn open(path: &Path) -> Result<Trail> {
        map_broken(Trail::open_inner(path))
    }

    fn open_inner(path: &Path) -> Result<Trail> {
        let (conn, _, _open_lock) = open_database(path)
            .with_context(|| format!("could not open the trail {}", path.display()))?;
        // Several hooks can write at the same moment: wait for each other.
        conn.busy_timeout(std::time::Duration::from_secs(2))?;
        set_disk_wait(&conn, DiskWait::Full)?;
        // Making the tables can be done again: in WAL mode it does not wait
        // for the disk. See `DiskWait`.
        if switch_to_wal(&conn)? {
            set_disk_wait(&conn, DiskWait::Normal)?;
        }
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS events (
                 id      INTEGER PRIMARY KEY AUTOINCREMENT,
                 at_ms   INTEGER NOT NULL,
                 session TEXT NOT NULL,
                 agent   TEXT NOT NULL,
                 kind    TEXT NOT NULL,
                 path    TEXT,
                 detail  TEXT
             );
             CREATE INDEX IF NOT EXISTS events_by_session ON events (session, id);
             CREATE TABLE IF NOT EXISTS trail_meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);",
        )?;
        // What the agents did cannot be scanned again: each event waits
        // until it is on the disk.
        set_disk_wait(&conn, DiskWait::Full)?;
        Ok(Trail { conn })
    }

    /// Store one event, with the time as it is now. Returns its number.
    pub fn record(&self, event: &NewEvent) -> Result<i64> {
        self.record_at(event, now_ms())
    }

    pub fn record_at(&self, event: &NewEvent, at_ms: i64) -> Result<i64> {
        map_broken((|| {
            self.conn.execute(
                "INSERT INTO events (at_ms, session, agent, kind, path, detail)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![
                    at_ms,
                    event.session,
                    event.agent,
                    event.kind.as_str(),
                    event.path,
                    event.detail.as_deref().map(cut),
                ],
            )?;
            Ok(self.conn.last_insert_rowid())
        })())
    }

    /// Every session, newest first.
    pub fn sessions(&self) -> Result<Vec<TrailSession>> {
        map_broken((|| {
            let mut statement = self.conn.prepare(
                "SELECT session,
                        (SELECT agent FROM events first WHERE first.session = e.session
                         ORDER BY first.id LIMIT 1),
                        MIN(at_ms), MAX(at_ms), COUNT(*),
                        COUNT(DISTINCT CASE WHEN kind = 'read' THEN path END),
                        COUNT(DISTINCT CASE WHEN kind = 'edit' THEN path END)
                 FROM events e GROUP BY session ORDER BY MAX(id) DESC",
            )?;
            let rows = statement.query_map([], |row| {
                Ok(TrailSession {
                    session: row.get(0)?,
                    agent: row.get(1)?,
                    first_ms: row.get(2)?,
                    last_ms: row.get(3)?,
                    events: row.get::<_, i64>(4)? as usize,
                    files_read: row.get::<_, i64>(5)? as usize,
                    files_edited: row.get::<_, i64>(6)? as usize,
                })
            })?;
            Ok(rows.collect::<rusqlite::Result<_>>()?)
        })())
    }

    /// The events of one session, in the order they happened.
    pub fn events(&self, session: &str) -> Result<Vec<TrailEvent>> {
        self.select("WHERE session = ?1 ORDER BY id", params![session])
    }

    /// The events stored after the event numbered `id`, of every
    /// session, oldest first. A viewer asks this again and again with
    /// the last number it saw.
    pub fn events_after(&self, id: i64) -> Result<Vec<TrailEvent>> {
        self.select("WHERE id > ?1 ORDER BY id", params![id])
    }

    /// The newest `limit` events of every session, oldest first. A
    /// viewer starts with these, then asks `events_after`.
    pub fn recent(&self, limit: usize) -> Result<Vec<TrailEvent>> {
        let mut events = self.select("ORDER BY id DESC LIMIT ?1", params![limit as i64])?;
        events.reverse();
        Ok(events)
    }

    /// The events where an agent changed or made a file, after the time
    /// `at_ms` (milliseconds since 1970), oldest first.
    pub fn edits_since(&self, at_ms: i64) -> Result<Vec<TrailEvent>> {
        self.select(
            "WHERE kind = 'edit' AND at_ms > ?1 ORDER BY id",
            params![at_ms],
        )
    }

    /// Delete every event.
    pub fn clear(&self) -> Result<usize> {
        map_broken(
            self.conn
                .execute("DELETE FROM events", [])
                .map_err(anyhow::Error::from),
        )
    }

    fn select(&self, rest: &str, values: impl rusqlite::Params) -> Result<Vec<TrailEvent>> {
        map_broken((|| {
            let mut statement = self.conn.prepare(&format!(
                "SELECT id, at_ms, session, agent, kind, path, detail FROM events {rest}"
            ))?;
            let rows = statement.query_map(values, |row| {
                let kind: String = row.get(4)?;
                Ok((
                    TrailEvent {
                        id: row.get(0)?,
                        at_ms: row.get(1)?,
                        session: row.get(2)?,
                        agent: row.get(3)?,
                        kind: TrailKind::Read,
                        path: row.get(5)?,
                        detail: row.get(6)?,
                    },
                    kind,
                ))
            })?;
            let mut events = Vec::new();
            for row in rows {
                let (mut event, kind) = row?;
                // A kind written by a newer und is skipped, not an error.
                if let Some(kind) = TrailKind::from_text(&kind) {
                    event.kind = kind;
                    events.push(event);
                }
            }
            Ok(events)
        })())
    }
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |time| time.as_millis() as i64)
}

/// The text, at most `DETAIL_CHARS` long and on one line.
fn cut(text: &str) -> String {
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if line.chars().count() <= DETAIL_CHARS {
        return line;
    }
    let mut short: String = line.chars().take(DETAIL_CHARS - 1).collect();
    short.push('…');
    short
}

/// `path` as the map writes it: relative to `root`, with `/`. `None`
/// for a path outside the project. A relative path is taken as it is.
///
/// `path` comes from an agent, and a hook may run before the person
/// allowed the agent's tool call: a path whose text names a network
/// place or a device (`path_text::is_plain`) is `None` before any file
/// call, so nothing is recorded for it.
pub fn path_in_project(root: &Path, path: &str) -> Option<String> {
    if !crate::path_text::is_plain(path) {
        return None;
    }
    let path = Path::new(path);
    let inside = if path.is_absolute() {
        match path.strip_prefix(root) {
            Ok(inside) => inside,
            // The agent may name the folder through a link (`/tmp` on
            // macOS is one). Compare the real folders then.
            Err(_) => {
                let real_root = root.canonicalize().ok()?;
                let parent = path.parent()?.canonicalize().ok()?;
                let inside = parent.strip_prefix(&real_root).ok()?;
                return clean(&inside.join(path.file_name()?));
            }
        }
    } else {
        path
    };
    clean(inside)
}

fn clean(path: &Path) -> Option<String> {
    let mut parts = Vec::new();
    for part in path.components() {
        match part {
            std::path::Component::Normal(name) => parts.push(name.to_str()?.to_string()),
            std::path::Component::CurDir => {}
            // `..` could lead out of the project.
            _ => return None,
        }
    }
    Some(parts.join("/"))
}

/// Reads one event as an agent's hook sends it. This is the JSON that
/// Claude Code gives a hook: `hook_event_name`, `session_id`, and for a
/// tool `tool_name` and `tool_input`.
///
/// `None` when there is nothing to record: an event of another kind, a
/// tool that touches no file, or a file outside the project.
pub fn event_from_hook(root: &Path, agent: &str, hook: &Value) -> Option<NewEvent> {
    let text = |value: &Value, key: &str| {
        value
            .get(key)
            .and_then(Value::as_str)
            .filter(|text| !text.is_empty())
            .map(str::to_string)
    };
    let session = text(hook, "session_id")?;
    let event = |kind, path, detail| {
        Some(NewEvent {
            session: session.clone(),
            agent: agent.to_string(),
            kind,
            path,
            detail,
        })
    };
    match hook.get("hook_event_name").and_then(Value::as_str)? {
        "SessionStart" => event(TrailKind::Start, None, text(hook, "source")),
        // The text of the prompt is left out on purpose.
        "UserPromptSubmit" => event(TrailKind::Prompt, None, None),
        "Stop" => event(TrailKind::Stop, None, None),
        "SessionEnd" => event(TrailKind::End, None, text(hook, "reason")),
        "PostToolUse" => {
            let input = hook.get("tool_input")?;
            let file = |key: &str| text(input, key).map(|path| path_in_project(root, &path));
            match hook.get("tool_name").and_then(Value::as_str)? {
                "Read" => event(TrailKind::Read, Some(file("file_path")??), None),
                "Edit" | "Write" | "MultiEdit" => {
                    event(TrailKind::Edit, Some(file("file_path")??), None)
                }
                "NotebookEdit" => event(TrailKind::Edit, Some(file("notebook_path")??), None),
                "Grep" | "Glob" => {
                    // Without a folder the search covers the project.
                    let folder = match file("path") {
                        Some(inside) => Some(inside?).filter(|path| !path.is_empty()),
                        None => None,
                    };
                    event(TrailKind::Search, folder, text(input, "pattern"))
                }
                _ => None,
            }
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn trail(name: &str) -> (Trail, PathBuf) {
        let dir = std::env::temp_dir().join(format!("und-trail-{name}-{}", std::process::id()));
        std::fs::remove_dir_all(&dir).ok();
        std::fs::create_dir_all(&dir).unwrap();
        (Trail::open(&dir.join("trail.db")).unwrap(), dir)
    }

    /// A project folder that is a full path on every system.
    fn root() -> PathBuf {
        PathBuf::from(if cfg!(windows) {
            "C:\\work\\shop"
        } else {
            "/work/shop"
        })
    }

    /// The full path of a file inside that project.
    fn at(inside: &str) -> String {
        root().join(inside).to_string_lossy().into_owned()
    }

    fn tool(session: &str, tool: &str, input: Value) -> Value {
        json!({
            "session_id": session,
            "hook_event_name": "PostToolUse",
            "cwd": at(""),
            "tool_name": tool,
            "tool_input": input,
        })
    }

    /// What the agents did cannot be scanned again: on every open, each
    /// event waits until it is on the disk.
    #[test]
    fn every_event_waits_for_the_disk() {
        let (trail, dir) = trail("wait");
        assert_eq!(
            crate::und_folder::disk_wait(&trail.conn).unwrap(),
            DiskWait::Full
        );
        drop(trail);
        let again = Trail::open(&dir.join("trail.db")).unwrap();
        assert_eq!(
            crate::und_folder::disk_wait(&again.conn).unwrap(),
            DiskWait::Full
        );
        std::fs::remove_dir_all(dir).ok();
    }

    /// Where SQLite cannot use WAL, the trail stays in its old mode and
    /// every commit waits for the disk.
    #[test]
    fn a_trail_without_wal_waits_for_the_disk() {
        crate::und_folder::NO_WAL.set(true);
        let (trail, dir) = trail("no-wal");
        crate::und_folder::NO_WAL.set(false);
        let mode: String = trail
            .conn
            .query_row("PRAGMA journal_mode", [], |row| row.get(0))
            .unwrap();
        assert_eq!(mode, "delete");
        assert_eq!(
            crate::und_folder::disk_wait(&trail.conn).unwrap(),
            DiskWait::Full
        );
        drop(trail);
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn one_event_in_gives_one_row_out() {
        let (trail, dir) = trail("one");
        let hook = tool("s1", "Read", json!({ "file_path": at("src/cart.ts") }));
        let event = event_from_hook(&root(), "claude-code", &hook).unwrap();
        trail.record_at(&event, 1000).unwrap();
        let events = trail.events("s1").unwrap();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].kind, TrailKind::Read);
        assert_eq!(events[0].path.as_deref(), Some("src/cart.ts"));
        assert_eq!(events[0].agent, "claude-code");
        assert_eq!(events[0].at_ms, 1000);
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn reads_every_kind_of_hook_event() {
        let root = root();
        let kind_of = |hook: Value| event_from_hook(&root, "claude-code", &hook).map(|e| e.kind);
        for (name, input) in [
            (
                "Edit",
                json!({ "file_path": at("a.ts"), "old_string": "x" }),
            ),
            ("Write", json!({ "file_path": at("a.ts"), "content": "x" })),
            ("NotebookEdit", json!({ "notebook_path": at("a.ipynb") })),
        ] {
            assert_eq!(
                kind_of(tool("s", name, input)),
                Some(TrailKind::Edit),
                "{name}"
            );
        }
        let search = event_from_hook(
            &root,
            "claude-code",
            &tool(
                "s",
                "Grep",
                json!({ "pattern": "loginRedirect", "path": at("src") }),
            ),
        )
        .unwrap();
        assert_eq!(search.kind, TrailKind::Search);
        assert_eq!(search.path.as_deref(), Some("src"));
        assert_eq!(search.detail.as_deref(), Some("loginRedirect"));
        // A search without a folder covers the whole project.
        let everywhere = event_from_hook(
            &root,
            "claude-code",
            &tool("s", "Glob", json!({ "pattern": "**/*.ts" })),
        )
        .unwrap();
        assert_eq!(everywhere.path, None);
        for (name, kind) in [
            ("SessionStart", TrailKind::Start),
            ("UserPromptSubmit", TrailKind::Prompt),
            ("Stop", TrailKind::Stop),
            ("SessionEnd", TrailKind::End),
        ] {
            let hook = json!({ "session_id": "s", "hook_event_name": name, "prompt": "secret" });
            let event = event_from_hook(&root, "claude-code", &hook).unwrap();
            assert_eq!(event.kind, kind);
            // The text of a prompt is never kept.
            assert_ne!(event.detail.as_deref(), Some("secret"));
        }
    }

    #[test]
    fn skips_what_is_broken_or_outside_the_project() {
        let root = root();
        let skipped = |hook: Value| event_from_hook(&root, "claude-code", &hook).is_none();
        // A file of another project, and a way out with `..`.
        assert!(skipped(tool(
            "s",
            "Read",
            json!({ "file_path": "/etc/passwd" })
        )));
        assert!(skipped(tool(
            "s",
            "Read",
            json!({ "file_path": "../other/a.ts" })
        )));
        assert!(skipped(tool(
            "s",
            "Grep",
            json!({ "pattern": "x", "path": "/etc" })
        )));
        // A tool that touches no file, and events with parts missing.
        assert!(skipped(tool("s", "Bash", json!({ "command": "ls" }))));
        assert!(skipped(tool("s", "Read", json!({}))));
        assert!(skipped(json!({ "hook_event_name": "Stop" })));
        assert!(skipped(json!({ "session_id": "s" })));
        assert!(skipped(json!("not an object")));
    }

    /// A path whose text names a network place or a device is left out
    /// before any file call, also when it would lie inside the project:
    /// `//work/shop/...` is the project's own folder to a unix system.
    #[test]
    fn a_network_or_device_path_is_skipped_by_its_text() {
        let root = root();
        let skipped = |path: &str| {
            let hook = tool("s", "Read", json!({ "file_path": path }));
            event_from_hook(&root, "claude-code", &hook).is_none()
        };
        for path in [
            "\\\\host\\share\\a.ts",
            "//host/share/a.ts",
            "\\\\?\\UNC\\host\\share\\a.ts",
            "\\\\.\\pipe\\x",
            "src/con.ts",
            "src/a.ts:stream",
        ] {
            assert!(skipped(path), "{path}");
            assert_eq!(path_in_project(&root, path), None, "{path}");
        }
        let doubled = format!("/{}", at("src/a.ts").replace('\\', "/"));
        assert!(skipped(&doubled), "{doubled}");
        let search = tool(
            "s",
            "Grep",
            json!({ "pattern": "x", "path": "\\\\host\\share" }),
        );
        assert!(event_from_hook(&root, "claude-code", &search).is_none());
        // The same file, named plainly, is recorded.
        assert!(!skipped(&at("src/a.ts")));
    }

    #[test]
    fn the_events_of_two_sessions_stay_apart() {
        let (trail, dir) = trail("two");
        let event = |session: &str, kind, path: &str| NewEvent {
            session: session.to_string(),
            agent: "claude-code".to_string(),
            kind,
            path: Some(path.to_string()),
            detail: None,
        };
        trail
            .record_at(&event("a", TrailKind::Read, "x.ts"), 10)
            .unwrap();
        trail
            .record_at(&event("b", TrailKind::Read, "y.ts"), 20)
            .unwrap();
        trail
            .record_at(&event("a", TrailKind::Edit, "x.ts"), 30)
            .unwrap();
        trail
            .record_at(&event("a", TrailKind::Read, "x.ts"), 40)
            .unwrap();

        let of_a: Vec<_> = trail.events("a").unwrap().iter().map(|e| e.kind).collect();
        assert_eq!(of_a, [TrailKind::Read, TrailKind::Edit, TrailKind::Read]);
        assert_eq!(trail.events("b").unwrap().len(), 1);

        // Newest first, with each file counted once.
        let sessions = trail.sessions().unwrap();
        assert_eq!(sessions[0].session, "a");
        assert_eq!((sessions[0].first_ms, sessions[0].last_ms), (10, 40));
        assert_eq!(sessions[0].events, 3);
        assert_eq!((sessions[0].files_read, sessions[0].files_edited), (1, 1));
        assert_eq!(sessions[1].session, "b");

        // A viewer that saw event 2 gets the two after it.
        assert_eq!(trail.events_after(2).unwrap().len(), 2);
        // A viewer that starts gets the newest ones, oldest first.
        let newest: Vec<i64> = trail.recent(3).unwrap().iter().map(|e| e.id).collect();
        assert_eq!(newest, [2, 3, 4]);
        assert_eq!(trail.clear().unwrap(), 4);
        assert!(trail.sessions().unwrap().is_empty());
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn a_long_search_is_cut_to_one_short_line() {
        let (trail, dir) = trail("cut");
        let long = format!("first\nsecond {}", "x".repeat(500));
        let event = NewEvent {
            session: "s".to_string(),
            agent: "claude-code".to_string(),
            kind: TrailKind::Search,
            path: None,
            detail: Some(long),
        };
        trail.record(&event).unwrap();
        let detail = trail.events("s").unwrap()[0].detail.clone().unwrap();
        assert_eq!(detail.chars().count(), DETAIL_CHARS);
        assert!(detail.starts_with("first second x") && detail.ends_with('…'));
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn a_broken_trail_reports_broken_trail_and_clear_project_removes_it() {
        let root = std::env::temp_dir().join(format!("und-broken-trail-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let db = crate::store::Store::default_path(&root);
        crate::store::Store::open(&db).unwrap();

        let trail_path = Trail::default_path(&root);
        std::fs::write(&trail_path, "not sqlite bytes").unwrap();

        let err = match Trail::of_project(&root) {
            Ok(_) => panic!("expected broken trail error"),
            Err(err) => err,
        };
        assert!(err.downcast_ref::<BrokenTrail>().is_some(), "{err:#}");
        assert!(!crate::trust::is_broken_map(&err), "{err:#}");

        assert_eq!(
            Trail::clear_project(&root).unwrap(),
            ClearTrail::RemovedBroken
        );
        assert!(!trail_path.exists());
        assert!(db.exists());

        // After clearing, a fresh trail works cleanly.
        let trail = Trail::of_project(&root).unwrap().unwrap();
        assert!(trail.sessions().unwrap().is_empty());

        // A corrupt trail next to a foreign map is never removed.
        std::fs::write(&trail_path, "foreign broken trail").unwrap();
        rusqlite::Connection::open(&db)
            .unwrap()
            .execute(
                "UPDATE meta SET value = ?1 WHERE key = 'map_seal'",
                [&"ab".repeat(32)],
            )
            .unwrap();
        assert_eq!(Trail::clear_project(&root).unwrap(), ClearTrail::Events(0));
        assert_eq!(
            std::fs::read_to_string(&trail_path).unwrap(),
            "foreign broken trail"
        );

        let _ = std::fs::remove_dir_all(&root);
    }
}
