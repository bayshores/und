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
//! `feature_files`, `explain_runs`, `feature_edits`; see `explain.rs`)
//! are kept apart from the exact facts above, so a caller always knows
//! which words an AI wrote.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use rusqlite::{params, Connection};

use crate::explain::{Explained, Feature, NewFeature};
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
             CREATE TABLE IF NOT EXISTS feature_edits (
                 key TEXT NOT NULL,
                 field TEXT NOT NULL,
                 value TEXT NOT NULL,
                 PRIMARY KEY (key, field)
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
        let used: i64 = self.conn.query_row(
            "SELECT COALESCE(SUM(used), 0) FROM explain_runs",
            [],
            |row| row.get(0),
        )?;
        Ok(used.max(0) as u64)
    }

    /// Every stored feature, in the order of the picture (`place`), with
    /// the user's own changes (`feature_edits`) applied over the agent's
    /// words, and the files that changed since the agent's answer was
    /// checked in `stale_files`. A feature stays when a file changes; it
    /// is only marked.
    pub fn features(&self) -> Result<Vec<Feature>> {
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
            match field.as_str() {
                "name" => feature.name = value,
                "about" => feature.about = value,
                _ => continue,
            }
            feature.edited.push(field);
        }
        Ok(features)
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
        let recipe = self
            .meta("explain_recipe")?
            .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok());
        let recipe = crate::explain::stored_recipe(recipe.as_ref(), &features);
        let agent = match self.meta("explain_agent")? {
            Some(agent) => agent,
            None => features[0].agent.clone(),
        };
        Ok(Some(Explained {
            agent,
            summary: self.meta("explain_summary")?.unwrap_or_default(),
            features,
            recipe,
        }))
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
        let made_at = now_ms();
        let tx = self.conn.transaction()?;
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
        let tx = self.conn.transaction()?;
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
}

/// The time now, in milliseconds since 1970.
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
