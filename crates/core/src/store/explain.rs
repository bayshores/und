//! AI summaries, lessons, features, user edits, and explain-run persistence on `Store`.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use anyhow::{anyhow, bail, Result};
use rusqlite::{params, TransactionBehavior};

use crate::explain::{
    check_name, strip_controls, Arrangement, Explained, Feature, FeatureBody, NewFeature,
    RecipeEdits, ShownBy, Ways, Words,
};
use crate::model::GroupName;

use super::{RunOutcome, Store};

impl Store {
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
                crate::screen_sweep::now_ms(),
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
                crate::screen_sweep::now_ms(),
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
        let made_at = crate::screen_sweep::now_ms();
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
            params![key, body, about, run, crate::screen_sweep::now_ms()],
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
        self.set_meta("scanned_at", &crate::screen_sweep::now_ms().to_string())
    }
}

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
