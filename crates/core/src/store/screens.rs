//! Visual artifact (`screens` table) persistence and schema upgrades on `Store`.

use std::collections::HashSet;
use std::path::PathBuf;

use anyhow::{bail, Result};
use rusqlite::params;

use super::{table_columns, ImmediateTx, Store};

/// Schema capability of the `screens` table on this connection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ScreensSchema {
    /// Legacy table without `label` or v2 visual columns (read-only fallback).
    LegacyV0,
    /// Table with `label` but without v2 visual columns (read-only fallback).
    V1Label,
    /// Full unified visual artifact schema (`label` + `kind`/`caption`/`cell_ref`/
    /// `fallback_file`/`table_json`).
    V2Visuals,
}

const V2_VISUAL_COLUMNS: &[(&str, &str)] = &[
    ("label", "TEXT"),
    ("kind", "TEXT NOT NULL DEFAULT 'ui_screen'"),
    ("caption", "TEXT"),
    ("cell_ref", "TEXT"),
    ("fallback_file", "TEXT"),
    ("table_json", "TEXT"),
];

impl Store {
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

    /// Inspects `screens` once and atomically adds any missing columns (`label`
    /// plus unified visual columns) inside a single `BEGIN IMMEDIATE`
    /// transaction. On read-only or locked maps where migration cannot write,
    /// rolls back cleanly (never leaving half-migrated columns) and returns the
    /// exact readable legacy schema level.
    pub(super) fn upgrade_screens_schema(&self) -> Result<ScreensSchema> {
        let cols = table_columns(&self.conn, "screens")?;
        let has = |name: &str| cols.iter().any(|c| c == name);
        let missing: Vec<(&str, &str)> = V2_VISUAL_COLUMNS
            .iter()
            .copied()
            .filter(|(name, _)| !has(name))
            .collect();
        if missing.is_empty() {
            return Ok(ScreensSchema::V2Visuals);
        }
        let upgraded = (|| -> rusqlite::Result<()> {
            let tx = ImmediateTx::begin(&self.conn)?;
            for (name, def) in &missing {
                self.conn
                    .execute(&format!("ALTER TABLE screens ADD COLUMN {name} {def}"), [])?;
            }
            tx.commit()
        })();
        if upgraded.is_ok() {
            return Ok(ScreensSchema::V2Visuals);
        }
        Ok(if has("label") {
            ScreensSchema::V1Label
        } else {
            ScreensSchema::LegacyV0
        })
    }

    /// Stores a visual artifact's row (`screens::add` / `add_visual` / `add_table_visual`).
    pub(crate) fn add_screen(&self, screen: &crate::screens::Screen) -> Result<i64> {
        self.own()?;
        let id = self.insert_screen_row(screen)?;
        self.mark_changed()?;
        Ok(id)
    }

    fn insert_screen_row(&self, screen: &crate::screens::Screen) -> Result<i64> {
        match self.screens_schema {
            ScreensSchema::V2Visuals => {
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
            }
            ScreensSchema::V1Label | ScreensSchema::LegacyV0 => {
                let needs_v2 = screen.kind != crate::screens::ArtifactKind::UiScreen
                    || screen.caption.is_some()
                    || screen.cell_ref.is_some()
                    || screen.fallback_file.is_some()
                    || screen.table_json.is_some();
                if needs_v2 {
                    bail!("the screens table could not be upgraded to store visual artifacts");
                }
                if self.screens_schema == ScreensSchema::V1Label {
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
            let sql =
                format!("SELECT id FROM nodes WHERE kind != 'module' AND id IN ({placeholders})");
            let mut stmt = self.conn.prepare(&sql)?;
            let rows = stmt
                .query_map(rusqlite::params_from_iter(chunk.iter().copied()), |row| {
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
        let sql = match self.screens_schema {
            ScreensSchema::V2Visuals => {
                "SELECT id, image_hash, function, file, file_hash, source, label, added_at,
                        kind, caption, cell_ref, fallback_file, table_json
                 FROM screens ORDER BY id"
            }
            ScreensSchema::V1Label => {
                "SELECT id, image_hash, function, file, file_hash, source, label, added_at,
                        'ui_screen', NULL, NULL, NULL, NULL
                 FROM screens ORDER BY id"
            }
            ScreensSchema::LegacyV0 => {
                "SELECT id, image_hash, function, file, file_hash, source, NULL, added_at,
                        'ui_screen', NULL, NULL, NULL, NULL
                 FROM screens ORDER BY id"
            }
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
}
