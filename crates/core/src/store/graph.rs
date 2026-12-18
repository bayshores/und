//! Graph, scan-cache, node, and edge persistence on `Store`.

use std::collections::HashMap;

use anyhow::Result;
use rusqlite::{params, Connection, TransactionBehavior};

use crate::model::{Confidence, Edge, EdgeKind, Graph, Node, NodeKind};
use crate::und_folder::NoDiskWait;

use super::{
    now_millis, CachedCodeToSave, CachedFile, CachedFileStat, CachedOtherFile, EdgeRow, FileToSave,
    ScanCacheSave, Store, GRAPH_HASH,
};

impl Store {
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
        super::tests::in_write_scan(conn)?;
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

/// A hash of everything `write_scan` writes of `graph`, made without a
/// copy of the map in memory.
fn graph_hash(graph: &Graph) -> Result<String> {
    let mut hasher = blake3::Hasher::new();
    // A new und may write the same map in another way: it writes once.
    hasher.update(concat!("und ", env!("CARGO_PKG_VERSION"), "\n").as_bytes());
    serde_json::to_writer(&mut hasher, graph)?;
    Ok(hasher.finalize().to_hex().to_string())
}
