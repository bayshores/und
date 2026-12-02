//! Saves and loads everything in one SQLite file: `.und/graph.db`.
//!
//! Tables:
//! - `files`  the cache: facts of each source file, keyed by content hash
//! - `nodes`  the graph's nodes
//! - `edges`  the graph's edges
//! - `meta`   small settings such as the extractor version

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use rusqlite::{params, Connection};

use crate::extract::EXTRACTOR_VERSION;
use crate::model::{Confidence, Edge, EdgeKind, Graph, GroupName, Node, NodeKind};

/// Folder (inside the scanned project) that holds our data.
pub const DATA_DIR: &str = ".und";

pub struct Store {
    conn: Connection,
    path: PathBuf,
}

/// A file's cached facts, still as JSON text.
pub struct CachedFile {
    pub hash: String,
    pub facts_json: String,
}

/// A file whose facts were just extracted and must be saved.
pub struct FileToSave<'a> {
    pub path: &'a str,
    pub hash: &'a str,
    pub lang: &'a str,
    pub facts_json: String,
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
        if let Some(dir) = db_path.parent() {
            std::fs::create_dir_all(dir)
                .with_context(|| format!("could not create the folder {}", dir.display()))?;
            // Keep our data out of the user's git history.
            let ignore_file = dir.join(".gitignore");
            if dir.file_name().is_some_and(|n| n == DATA_DIR) && !ignore_file.exists() {
                let _ = std::fs::write(&ignore_file, "*\n");
            }
        }
        let conn = Connection::open(db_path)
            .with_context(|| format!("could not open the database {}", db_path.display()))?;
        conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             CREATE TABLE IF NOT EXISTS meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);
             CREATE TABLE IF NOT EXISTS files (
                 path TEXT PRIMARY KEY,
                 hash TEXT NOT NULL,
                 lang TEXT NOT NULL,
                 facts TEXT NOT NULL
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
                 loc INTEGER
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
             );",
        )?;

        let store = Store {
            conn,
            path: db_path.to_path_buf(),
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
        }

        // Facts made by an older extractor are no longer trusted.
        let current = EXTRACTOR_VERSION.to_string();
        if store.meta("extractor_version")?.as_deref() != Some(current.as_str()) {
            store.conn.execute("DELETE FROM files", [])?;
            store.set_meta("extractor_version", &current)?;
        }
        Ok(store)
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn meta(&self, key: &str) -> Result<Option<String>> {
        let mut statement = self.conn.prepare("SELECT value FROM meta WHERE key = ?1")?;
        let mut rows = statement.query(params![key])?;
        Ok(match rows.next()? {
            Some(row) => Some(row.get(0)?),
            None => None,
        })
    }

    pub fn set_meta(&self, key: &str, value: &str) -> Result<()> {
        self.conn.execute(
            "INSERT INTO meta (key, value) VALUES (?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![key, value],
        )?;
        Ok(())
    }

    pub fn remove_meta(&self, key: &str) -> Result<()> {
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

    /// Every cached file: path -> (hash, facts).
    pub fn cached_files(&self) -> Result<HashMap<String, CachedFile>> {
        let mut statement = self.conn.prepare("SELECT path, hash, facts FROM files")?;
        let rows = statement.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                CachedFile {
                    hash: row.get(1)?,
                    facts_json: row.get(2)?,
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
    /// written or none of it.
    pub fn save_scan(
        &mut self,
        changed: &[FileToSave],
        removed: &[String],
        graph: &Graph,
    ) -> Result<()> {
        let tx = self.conn.transaction()?;
        {
            let mut upsert = tx.prepare(
                "INSERT INTO files (path, hash, lang, facts) VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT(path) DO UPDATE SET
                     hash = excluded.hash, lang = excluded.lang, facts = excluded.facts",
            )?;
            for file in changed {
                upsert.execute(params![file.path, file.hash, file.lang, file.facts_json])?;
            }
            let mut delete = tx.prepare("DELETE FROM files WHERE path = ?1")?;
            for path in removed {
                delete.execute(params![path])?;
            }
            // What was written about a file that is gone goes too.
            tx.execute(
                "DELETE FROM summaries WHERE path NOT IN (SELECT path FROM files)",
                [],
            )?;
            tx.execute(
                "DELETE FROM lessons WHERE path NOT IN (SELECT path FROM files)",
                [],
            )?;

            // The graph is rebuilt from scratch on every scan.
            tx.execute("DELETE FROM nodes", [])?;
            tx.execute("DELETE FROM edges", [])?;
            let mut insert_node = tx.prepare(
                "INSERT INTO nodes (id, kind, subkind, name, path, start_line, end_line,
                                    parent, exported, signature, doc, loc)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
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
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_millis())
                .unwrap_or(0);
            // What the manifests and READMEs say. See `manifest.rs`.
            let facts = [
                ("scanned_at", now.to_string()),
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
        }
        tx.commit()?;
        Ok(())
    }

    // -----------------------------------------------------------------------
    // Queries
    // -----------------------------------------------------------------------

    /// Nodes whose id or name equals `text`. If nothing matches exactly,
    /// nodes whose id ends with `text` (so `shapes.ts` finds `src/shapes.ts`).
    pub fn find_nodes(&self, text: &str) -> Result<Vec<Node>> {
        let exact = self.select_nodes("WHERE id = ?1 OR name = ?1 ORDER BY id", text)?;
        if !exact.is_empty() {
            return Ok(exact);
        }
        let pattern = format!("%{}", escape_like(text));
        self.select_nodes(
            "WHERE id LIKE ?1 ESCAPE '\\' ORDER BY id LIMIT 50",
            &pattern,
        )
    }

    fn select_nodes(&self, where_clause: &str, argument: &str) -> Result<Vec<Node>> {
        let sql = format!(
            "SELECT id, kind, subkind, name, path, start_line, end_line, parent, exported,
                    signature, doc, loc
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
    pub fn file_hashes(&self) -> Result<HashMap<String, String>> {
        let mut statement = self.conn.prepare("SELECT path, hash FROM files")?;
        let rows = statement.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?;
        Ok(rows.collect::<rusqlite::Result<HashMap<_, _>>>()?)
    }

    /// File path -> its AI-written description. Only descriptions written
    /// for the file as it is now: a changed file has none.
    pub fn summaries(&self) -> Result<HashMap<String, String>> {
        let mut statement = self.conn.prepare(
            "SELECT s.path, s.summary FROM summaries s
             JOIN files f ON f.path = s.path AND f.hash = s.hash",
        )?;
        let rows = statement.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?;
        Ok(rows.collect::<rusqlite::Result<HashMap<_, _>>>()?)
    }

    /// Group key -> the name an AI gave that group of files.
    pub fn group_names(&self) -> Result<BTreeMap<String, GroupName>> {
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
        let tx = self.conn.transaction()?;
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
        let tx = self.conn.transaction()?;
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
        let mut statement = self.conn.prepare(
            "SELECT l.path, l.lesson FROM lessons l
             JOIN files f ON f.path = l.path AND f.hash = l.hash",
        )?;
        let rows = statement.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?;
        Ok(rows.collect::<rusqlite::Result<HashMap<_, _>>>()?)
    }

    /// Tell an open map that there is something new to show.
    pub fn mark_changed(&self) -> Result<()> {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(0);
        self.set_meta("scanned_at", &now.to_string())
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

#[cfg(test)]
mod tests {
    use super::*;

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
}
