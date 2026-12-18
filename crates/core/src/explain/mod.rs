//! What the user's own coding agent says the project does, checked
//! against the exact map.
//!
//! An agent finds the features of a project ("uploading a video") and
//! names the functions and requests each one uses. Its answer is a string
//! handed to `apply_features`. Every name in it is looked up in the map of
//! the last scan: a reference to nothing is dropped with a reason, and an
//! answer that is mostly about nothing is refused as a whole. What is left
//! is stored in `.und/graph.db`, tied to the content of each file it
//! points at, so a changed file marks only the features that use it.
//!
//! The AI only adds words on top of the exact map. Files, links and
//! requests are never written by it, and its words reach callers as one
//! value, `Explained`, never mixed into the exact facts.

use std::collections::{BTreeSet, HashMap};
use std::path::Path;

use anyhow::{bail, Result};
use serde::Serialize;

use crate::requests::requests_in_store;
use crate::store::Store;
use crate::view::GraphIndex;

mod ask;
mod change;
mod check;
mod facts;
mod job;
mod lesson;
mod lock;
mod parse;
mod recipe;
mod story;
mod task;
#[cfg(test)]
mod tests;
mod types;
mod update;
mod way;

pub use ask::{
    ask_answers_of, ask_task, ask_task_with_root, clear_ask_answers, parse_and_check_ask,
    save_ask_answer, AskAnchor, AskAnswer, ASK_HISTORY_LIMIT, ASK_META_KEY, ASK_TASK,
};
pub use change::{
    apply_change, change_estimate, change_explanation_of, change_hash, change_meta_key,
    change_task, ChangeExplanation, CHANGE_EXPLAIN_PREFIX, CHANGE_PART_LIMIT,
    CHANGE_PART_TEXT_LIMIT, CHANGE_SUMMARY_LIMIT, CHANGE_TASK,
};
pub(crate) use check::check_name;
pub use check::key_from_name;
use check::{
    check_answer, check_functions, check_requests, check_stage_entry, require_key, with_explain_run,
};
use facts::{normalize_path, Facts};
pub use job::{
    continue_estimate, missing_ways, stopped_missing_ways, Job, JobEvent, JobReport, Kind,
    ALREADY_RUNNING, CHANGED_FILES, CHANGE_TIMEOUT, FEATURES_TIMEOUT, LESSON_TIMEOUT,
    RECIPE_TIMEOUT, STOPPED_FOR_CHANGED_FILES, WAYS_AT_ONCE, WAY_TIMEOUT,
};
pub use lesson::{lesson_estimate, lesson_task, LESSON_TASK};
pub use lock::RunLock;
use parse::cut;
pub(crate) use parse::{clean_text, find_answer};
pub use parse::{strip_controls, ANSWER_LIMIT};
pub(crate) use recipe::stored_recipe;
pub use recipe::{
    apply_said_recipe, apply_said_recipe_in_run, default_recipe, recipe_task, SaidRecipe,
    RECIPE_TASK, SENTENCE_LIMIT,
};
pub use story::{
    project_story_of, save_project_story, stored_project_story, CHAPTERS_KEPT,
    CHAPTER_SUMMARY_LIMIT, CHAPTER_TITLE_LIMIT, PITCH_SENTENCE_LIMIT, STAGES_KEPT,
    STAGE_SUMMARY_LIMIT, STAGE_TITLE_LIMIT, STORY_META_KEY, STORY_WHAT_LIMIT,
};
pub use task::{
    estimate, features_task, features_task_within, pack_way_batches, way_task, ways_batch_task,
    Estimate, Task, ESTIMATE_LEAVES_OUT, FEATURES_TASK, FUNCTIONS_LISTED, FUNCTIONS_SHOWN,
    LINES_SHOWN, TASK_CHAR_LIMIT, WAYS_BATCH_TASK, WAYS_PER_BATCH, WAY_TASK,
};
pub(crate) use types::NewFeature;
pub use types::{
    Arrangement, Asker, Dropped, ExplainReport, Explained, Feature, FeatureBody, FeatureStage,
    Note, NoteKind, ProjectStory, Recipe, RecipeEdits, Refused, ShownBy, Stop, StoryChapter, Ways,
    Words,
};
pub use update::{
    apply_update, apply_update_in_run, gone_features, map_looks_different, update_estimate,
    update_task, MAP_LOOKS_DIFFERENT, UPDATE_TASK,
};
pub use way::{apply_way, apply_way_in_run, apply_ways_batch_in_run};

/// The longest sentence about a feature, in characters.
pub const ABOUT_LIMIT: usize = 280;
/// The longest sentence about the whole project, in characters.
pub const SUMMARY_LIMIT: usize = 300;
/// The longest name of an agent, in characters.
const AGENT_LIMIT: usize = 40;
/// How much of an item is quoted in the reason it was dropped.
const QUOTE_LIMIT: usize = 80;
/// The most dropped items `hand_in_text` lists one by one.
const DROPPED_LISTED: usize = 20;

/// Reads a JSON value from `Store::meta`, returning `Ok(None)` on unowned
/// maps, missing keys, or unreadable JSON.
pub(super) fn read_meta_json<T: serde::de::DeserializeOwned>(
    store: &Store,
    key: &str,
) -> Result<Option<T>> {
    if !store.is_mine() {
        return Ok(None);
    }
    let Some(raw) = store.meta(key)? else {
        return Ok(None);
    };
    Ok(serde_json::from_str(&raw).ok())
}

/// Persists a JSON value in `Store::meta` (refuses on unowned maps).
pub(super) fn write_meta_json<T: Serialize + ?Sized>(
    store: &Store,
    key: &str,
    value: &T,
) -> Result<()> {
    if !store.is_mine() {
        return Err(store.refusal());
    }
    store.set_meta(key, &serde_json::to_string(value)?)
}

// ---------------------------------------------------------------------------
// Applying an answer
// ---------------------------------------------------------------------------

/// Check the answer to "find the features" and store what is good, as a
/// run of its own (`explain_runs`, with no token counts). `agent` is the
/// agent's name for the mark. A refused answer stores nothing; the error
/// holds `Refused` with the reason, and the run is noted as refused.
pub fn apply_features(store: &mut Store, text: &str, agent: &str) -> Result<ExplainReport> {
    with_explain_run(
        store,
        agent,
        0,
        |_| None,
        |store, run| apply_features_in_run(store, text, agent, run),
    )
}

/// `apply_features` for a run the caller started with
/// `Store::start_explain_run` and finishes itself (with the tokens used).
/// A refused answer is an error that holds `Refused`.
pub fn apply_features_in_run(
    store: &mut Store,
    text: &str,
    agent: &str,
    run: i64,
) -> Result<ExplainReport> {
    let agent = agent_name(agent);
    if agent.is_empty() {
        bail!("the agent has no name");
    }
    let index = GraphIndex::new(store.load_graph()?);
    let requests = requests_in_store(&index, store)?;
    let hashes = store.file_hashes()?;
    let stored = store.features()?;
    let existing: BTreeSet<String> = stored.iter().map(|f| f.key.clone()).collect();
    let map = Facts::new(&index, &requests, &hashes);

    let mut checked = check_answer(text, &map, &existing).map_err(Refused)?;
    keep_ways(&mut checked.features, &stored, &hashes)?;
    let recipe_json = serde_json::to_string(&checked.recipe)?;
    store.save_features(
        run,
        &agent,
        &checked.summary,
        &recipe_json,
        &checked.features,
    )?;
    if let Some(story) = &checked.story {
        store.set_meta(STORY_META_KEY, &serde_json::to_string(story)?)?;
    } else {
        store.remove_meta(STORY_META_KEY)?;
    }
    if !checked.file_summaries.is_empty() {
        store.save_summaries(&checked.file_summaries)?;
    }
    if !checked.part_summaries.is_empty() {
        let mut merged = store.group_names()?;
        let mut keep_keys: BTreeSet<String> = merged.keys().cloned().collect();
        for (key, group_name) in &checked.part_summaries {
            merged.insert(key.clone(), group_name.clone());
            keep_keys.insert(key.clone());
        }
        let entries: Vec<(String, crate::model::GroupName)> = merged.into_iter().collect();
        store.save_group_names(&entries, &keep_keys)?;
    }
    let mut report = checked.report;
    report.run = run;
    Ok(report)
}

/// An agent's name as und stores it: a product name, so only control
/// signs and extra spaces go, cut to 40 characters.
fn agent_name(raw: &str) -> String {
    let name = strip_controls(raw);
    cut(
        &name.split_whitespace().collect::<Vec<_>>().join(" "),
        AGENT_LIMIT,
    )
}

/// Hand in an agent's answer to a task: answer A when `feature` is
/// `None`, else answer B for that feature. The answer is checked and
/// stored as one run, whose tokens are und's own count of the task text
/// and of the answer (`used_exact` false), because the agent ran the task
/// in its own session. Used by `und mcp`, and by `und explain` for an
/// answer pasted back. An unknown feature is an error and records no run.
pub fn hand_in(
    store: &mut Store,
    root: &Path,
    answer: &str,
    feature: Option<&str>,
    agent: &str,
) -> Result<ExplainReport> {
    let index = GraphIndex::new(store.load_graph()?);
    let task = match feature {
        None => {
            let requests = requests_in_store(&index, store)?;
            features_task(&index, &requests, store)?
        }
        Some(key) => way_task(&index, store, root, key)?,
    };
    let agent = match agent_name(agent) {
        name if name.is_empty() => "agent".to_string(),
        name => name,
    };
    let used = (task.input_tokens + task::tokens(answer)) as u64;
    with_explain_run(
        store,
        &agent,
        (task.input_tokens + task.answer_tokens) as u64,
        |_| Some(used),
        |store, run| match feature {
            None => apply_features_in_run(store, answer, &agent, run),
            Some(key) => apply_way_in_run(store, key, answer, run),
        },
    )
}

/// What an agent reads after handing in an answer (`hand_in`): what was
/// stored, what was dropped and why, and which task to do next. Plain
/// sentences, no internals. `feature` is the one the answer was for.
pub fn hand_in_text(
    store: &Store,
    report: &ExplainReport,
    feature: Option<&str>,
    asker: Asker,
) -> Result<String> {
    let features = store.features()?;
    let mut text = String::new();
    match feature {
        None => {
            let count = report.stored.len();
            let s = if count == 1 { "" } else { "s" };
            text.push_str(&format!(
                "Stored {count} feature{s}: {}.\n",
                report.stored.join(", ")
            ));
        }
        Some(key) => {
            let (stops, notes) = features
                .iter()
                .find(|f| f.key == key)
                .map_or((0, 0), |f| (f.body.way.len(), f.body.notes.len()));
            if stops == 0 {
                text.push_str(&format!(
                    "Stored no walk-through for {key}: a walk-through needs at least 2 good steps.\n"
                ));
            } else {
                text.push_str(&format!(
                    "Stored the walk-through for {key}: {stops} steps and {notes} notes.\n"
                ));
            }
        }
    }
    if !report.dropped.is_empty() {
        let count = report.dropped.len();
        let s = if count == 1 { "" } else { "s" };
        text.push_str(&format!("Dropped {count} item{s}, each with the reason:\n"));
        for item in report.dropped.iter().take(DROPPED_LISTED) {
            text.push_str(&format!("- {}: {}\n", item.what, item.reason));
        }
        if count > DROPPED_LISTED {
            text.push_str(&format!("- and {} more\n", count - DROPPED_LISTED));
        }
    }
    // The next feature without a way, after the one just handed in, so
    // a way that keeps failing is not asked for again and again.
    let after = feature
        .and_then(|key| features.iter().find(|f| f.key == key))
        .map(|f| f.place);
    let next = features.iter().find(|f| {
        f.body.way.is_empty() && !f.is_stale() && after.is_none_or(|place| f.place > place)
    });
    match (next, asker) {
        (Some(next), Asker::Mcp) => text.push_str(&format!(
            "Next: call explain_task with feature \"{}\", answer it, and hand the answer to explain_answer with the same feature.\n",
            next.key
        )),
        (Some(next), Asker::CommandLine) => text.push_str(&format!(
            "Next: run und explain --task --feature {key}, answer it, and hand the answer in with und explain --answer --feature {key}.\n",
            key = next.key
        )),
        (None, Asker::Mcp) => text.push_str("Done: every feature that could get a walk-through has one. Tell the person the project is explained in und.\n"),
        (None, Asker::CommandLine) => text.push_str("Done: every feature that could get a walk-through has one.\n"),
    }
    Ok(text)
}

/// A feature that comes back with the same functions and requests keeps
/// the way and notes stored for it (and their files), as long as none of
/// its files changed: they still fit the code.
fn keep_ways(
    features: &mut [NewFeature],
    stored: &[Feature],
    hashes: &HashMap<String, String>,
) -> Result<()> {
    for feature in features.iter_mut() {
        let Some(old) = stored.iter().find(|old| old.key == feature.key) else {
            continue;
        };
        let mut body: FeatureBody = serde_json::from_str(&feature.body)?;
        let same = old.body.functions == body.functions && old.body.requests == body.requests;
        if !same || old.is_stale() || (old.body.way.is_empty() && old.body.notes.is_empty()) {
            continue;
        }
        body.way = old.body.way.clone();
        body.notes = old.body.notes.clone();
        body.stages = old.body.stages.clone();
        feature.body = serde_json::to_string(&body)?;
        for path in &old.files {
            let known = feature.files.iter().any(|(p, _)| p == path);
            if let (false, Some(hash)) = (known, hashes.get(path)) {
                feature.files.push((path.clone(), hash.clone()));
            }
        }
        feature.files.sort();
    }
    Ok(())
}
