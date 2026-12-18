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

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::Path;

use anyhow::{bail, Result};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::model::NodeKind;
use crate::requests::{requests_in_store, Requests};
use crate::store::{RunOutcome, Store};
use crate::view::GraphIndex;

mod ask;
mod change;
mod job;
mod lesson;
mod lock;
mod recipe;
mod task;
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
pub use job::{
    continue_estimate, missing_ways, stopped_missing_ways, Job, JobEvent, JobReport, Kind,
    ALREADY_RUNNING, CHANGED_FILES, CHANGE_TIMEOUT, FEATURES_TIMEOUT, LESSON_TIMEOUT,
    RECIPE_TIMEOUT, STOPPED_FOR_CHANGED_FILES, WAYS_AT_ONCE, WAY_TIMEOUT,
};
pub use lesson::{lesson_estimate, lesson_task, LESSON_TASK};
pub use lock::RunLock;
pub use recipe::{
    apply_said_recipe, apply_said_recipe_in_run, recipe_task, SaidRecipe, RECIPE_TASK,
    SENTENCE_LIMIT,
};
pub use task::{
    estimate, features_task, features_task_within, way_task, Estimate, Task, ESTIMATE_LEAVES_OUT,
    FEATURES_TASK, FUNCTIONS_LISTED, FUNCTIONS_SHOWN, LINES_SHOWN, TASK_CHAR_LIMIT, WAY_TASK,
};
pub use update::{
    apply_update, apply_update_in_run, gone_features, map_looks_different, update_estimate,
    update_task, MAP_LOOKS_DIFFERENT, UPDATE_TASK,
};
pub use way::{apply_way, apply_way_in_run};

/// The longest answer that is read, in bytes. A real answer is a few
/// thousand; anything far past that is not an answer.
pub const ANSWER_LIMIT: usize = 1 << 20;
/// How many `{` are tried as the start of the answer before giving up, so
/// chatter full of braces cannot make the search slow.
const STARTS_TRIED: usize = 64;
/// The most features kept from one answer. The task asks for 2 to 8.
const FEATURES_KEPT: usize = 16;
/// The most functions and requests kept for one feature.
const FUNCTIONS_KEPT: usize = 40;
const REQUESTS_KEPT: usize = 20;
/// The longest name of a feature, in characters and in words.
const NAME_LIMIT: usize = 40;
const NAME_WORDS: usize = 5;
/// The longest sentence about a feature, in characters.
pub const ABOUT_LIMIT: usize = 280;
/// The longest sentence about the whole project, in characters.
pub const SUMMARY_LIMIT: usize = 300;
/// The `Store::meta` key holding the project's `ProjectStory` JSON.
pub const STORY_META_KEY: &str = "explain_story";
/// Limits for `ProjectStory`, `StoryChapter`, and `FeatureStage`.
pub const STORY_WHAT_LIMIT: usize = 360;
pub const CHAPTER_TITLE_LIMIT: usize = 80;
pub const CHAPTER_SUMMARY_LIMIT: usize = 360;
pub const CHAPTERS_KEPT: usize = 5;
pub const PITCH_SENTENCE_LIMIT: usize = 240;
pub const STAGES_KEPT: usize = 5;
pub const STAGE_TITLE_LIMIT: usize = 80;
pub const STAGE_SUMMARY_LIMIT: usize = 280;
/// The longest name of an agent, in characters.
const AGENT_LIMIT: usize = 40;
/// The most functions a recipe may ask to show.
const SHOW_LIMIT: usize = 6;
/// How much of an item is quoted in the reason it was dropped.
const QUOTE_LIMIT: usize = 80;

// ---------------------------------------------------------------------------
// What is stored, and what callers read
// ---------------------------------------------------------------------------

/// How the picture groups the features. Only `Strips` is drawn in step 3;
/// the others are accepted and drawn as strips until step 4 draws them.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Arrangement {
    #[default]
    Strips,
    Islands,
    Building,
}

impl Arrangement {
    pub fn as_str(self) -> &'static str {
        match self {
            Arrangement::Strips => "strips",
            Arrangement::Islands => "islands",
            Arrangement::Building => "building",
        }
    }

    fn from_str(text: &str) -> Option<Arrangement> {
        match text {
            "strips" => Some(Arrangement::Strips),
            "islands" => Some(Arrangement::Islands),
            "building" => Some(Arrangement::Building),
            _ => None,
        }
    }
}

/// What the agent chose for the picture: it chooses, it never places or
/// paints. Every key and id in it was checked against the stored features
/// and the map, and it is complete: `order` holds every feature once,
/// `lead` is one of them, and `home` names a feature for every function
/// that two or more features cover. The choices are the agent's.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Recipe {
    pub arrangement: Arrangement,
    /// Feature keys, from the back of the picture to the front.
    pub order: Vec<String>,
    /// The feature the main key walks through, drawn in the accent look.
    pub lead: String,
    /// Function id -> the key of the feature it stands on, when more than
    /// one feature covers it.
    pub home: BTreeMap<String, String>,
    /// Up to 6 function ids that get a block although the exact picture
    /// leaves them out. Each is covered by some feature.
    pub show: Vec<String>,
    /// Whether each shown feature's way is drawn as a line. A recipe
    /// stored before this field existed reads as `Off`.
    #[serde(default)]
    pub ways: Ways,
}

/// How the ways through features are drawn.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Ways {
    /// Only the way of the feature being walked.
    #[default]
    Off,
    /// Each shown feature's way as a line from block to block, in the
    /// order of its stops, also when no feature is walked.
    Lines,
}

impl Ways {
    pub fn as_str(self) -> &'static str {
        match self {
            Ways::Off => "off",
            Ways::Lines => "lines",
        }
    }

    /// The stored name back; `None` for any other text.
    pub fn from_name(text: &str) -> Option<Ways> {
        [Ways::Off, Ways::Lines]
            .into_iter()
            .find(|ways| ways.as_str() == text)
    }
}

/// The recipe fields the person chose (`Store::set_recipe_edits`). Each
/// one set wins over the agent's recipe; the rest stay the agent's.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RecipeEdits {
    pub arrangement: Option<Arrangement>,
    /// Feature keys, from the back of the picture to the front. Keys that
    /// are gone are dropped and new features are added at the end.
    pub order: Option<Vec<String>>,
    /// A key that is gone or hidden falls back to the first in the order.
    pub lead: Option<String>,
    /// Whether each feature's way is drawn as a line.
    pub ways: Option<Ways>,
}

impl RecipeEdits {
    pub fn is_empty(&self) -> bool {
        self == &RecipeEdits::default()
    }
}

/// Which picture the map shows first for a project. The person's choice.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ShownBy {
    /// The picture by feature.
    #[default]
    WhatItDoes,
    /// The exact picture of web app and server.
    WhereItRuns,
    /// The building of folders.
    Folder,
}

impl ShownBy {
    pub fn as_str(self) -> &'static str {
        match self {
            ShownBy::WhatItDoes => "what-it-does",
            ShownBy::WhereItRuns => "where-it-runs",
            ShownBy::Folder => "folder",
        }
    }

    /// The stored name back; `None` for any other text.
    pub fn from_name(text: &str) -> Option<ShownBy> {
        [ShownBy::WhatItDoes, ShownBy::WhereItRuns, ShownBy::Folder]
            .into_iter()
            .find(|shown_by| shown_by.as_str() == text)
    }

    /// The choices offered: "where it runs" only for a project with a web
    /// app and a server (`has_parts`).
    pub fn offered(has_parts: bool) -> &'static [ShownBy] {
        if has_parts {
            &[ShownBy::WhatItDoes, ShownBy::WhereItRuns, ShownBy::Folder]
        } else {
            &[ShownBy::WhatItDoes, ShownBy::Folder]
        }
    }
}

/// The words the agent is asked to write in. The person's choice.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Words {
    /// For someone new to programming.
    #[default]
    Plain,
    /// For a programmer who is new to this project.
    Programmer,
}

impl Words {
    pub fn as_str(self) -> &'static str {
        match self {
            Words::Plain => "plain",
            Words::Programmer => "programmer",
        }
    }

    /// The stored name back; `None` for any other text.
    pub fn from_name(text: &str) -> Option<Words> {
        [Words::Plain, Words::Programmer]
            .into_iter()
            .find(|words| words.as_str() == text)
    }
}

/// One stop on the way through a feature (filled in by the second task).
/// `at` and `line` are checked against the map; `text` is the agent's.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Stop {
    /// A function or class id of the map.
    pub at: String,
    /// A line inside that function, counted from 1.
    pub line: u32,
    pub text: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum NoteKind {
    /// Something that looks broken.
    Warning,
    Fact,
}

/// A note about one line (filled in by the second task). `at` and `line`
/// are checked against the map; `kind` and `text` are the agent's.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Note {
    pub at: String,
    pub line: u32,
    pub kind: NoteKind,
    pub text: String,
}

/// One conceptual stage of a feature's walkthrough (3 to 5 per feature),
/// grouping lower-level line stops into a beginner-friendly mental model.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FeatureStage {
    pub title: String,
    pub summary: String,
    #[serde(default)]
    pub functions: Vec<String>,
    /// Half-open range `(start, end)` of indices into `FeatureBody::way`.
    #[serde(default)]
    pub stop_range: (usize, usize),
}

/// One macro narrative beat of the project's story (3 to 5 per project).
/// Every feature key and file path is checked against the map and features.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoryChapter {
    pub title: String,
    pub summary: String,
    #[serde(default)]
    pub features: Vec<String>,
    #[serde(default)]
    pub files: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub visual_hint: Option<String>,
}

/// The project's cohesive high-level story, written by the agent in Task A
/// (or synthesized from stored features for older `.und` caches).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectStory {
    /// 1 to 2 plain lowercase sentences explaining what the project does and
    /// what a user sees or gets out of it (at most 360 characters).
    #[serde(default)]
    pub what_it_is: String,
    /// 3 to 5 narrative beats walking through the project's main pieces.
    #[serde(default)]
    pub chapters: Vec<StoryChapter>,
    /// 3 plain conversational sentences ready to say out loud.
    #[serde(default)]
    pub pitch_30s: Vec<String>,
}

/// What a feature points at, stored as JSON in `features.body`. The ids
/// and requests are exact (each was found in the map when it was
/// stored); which of them belong to the feature is the agent's choice.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FeatureBody {
    /// Function, class or file ids of the map, in the agent's order.
    #[serde(default)]
    pub functions: Vec<String>,
    /// Requests of the scan, as `METHOD /path` with each part that
    /// changes written `*`. Empty for a project without a server.
    #[serde(default)]
    pub requests: Vec<String>,
    /// The way through the feature, empty until the second task.
    #[serde(default)]
    pub way: Vec<Stop>,
    #[serde(default)]
    pub notes: Vec<Note>,
    /// Conceptual stages grouping `way` stops into a layered walkthrough.
    /// Empty for older `.und` caches; call `effective_stages()` to auto-synthesize.
    #[serde(default)]
    pub stages: Vec<FeatureStage>,
}

impl FeatureBody {
    /// Returns the stored conceptual stages if present, or synthesizes 1 to 5
    /// sensible stages from `way` stops so older `.und` caches work out of the box.
    pub fn effective_stages(&self) -> Vec<FeatureStage> {
        if !self.stages.is_empty() {
            let max_len = self.way.len();
            return self
                .stages
                .iter()
                .map(|stage| {
                    let start = stage.stop_range.0.min(max_len);
                    let end = stage.stop_range.1.clamp(start, max_len);
                    FeatureStage {
                        title: stage.title.clone(),
                        summary: stage.summary.clone(),
                        functions: stage.functions.clone(),
                        stop_range: (start, end),
                    }
                })
                .collect();
        }
        synthesize_stages_from_way(&self.way)
    }
}

/// One feature as callers read it (`Store::features`). `name` and `about`
/// are the agent's words, or the user's where `edited` says so. `key`,
/// `files` and `stale_files` are und's own and exact.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Feature {
    /// Made by und from the name, stable across runs: "uploading-a-video".
    pub key: String,
    pub name: String,
    pub about: String,
    /// Its place in the recipe's order, from 0.
    pub place: usize,
    pub body: FeatureBody,
    /// The agent that wrote it, for the mark: "Claude Code".
    pub agent: String,
    /// When it was stored, in milliseconds since 1970.
    pub made_at: i64,
    /// The `explain_runs` row of the run that wrote it.
    pub run: i64,
    /// The files it points at, sorted.
    pub files: Vec<String>,
    /// The files that changed or are gone since the answer was checked.
    /// The feature is still shown, marked out of date.
    pub stale_files: Vec<String>,
    /// The fields the user changed (`name`, `about`, `hidden`); their
    /// values are the user's, not the agent's.
    pub edited: Vec<String>,
    /// The person hid it (`Store::hide_feature`). `Store::explained` keeps
    /// it out of the picture, in `Explained::hidden`.
    pub hidden: bool,
    /// None of its functions is in the map now (say, another branch is
    /// checked out). Worked out each time the features are read, never
    /// stored: the feature stays as it is and comes back by itself when
    /// its code is in the map again. `Store::explained` keeps it out of
    /// the picture, in `Explained::gone`, and no agent is asked about it.
    pub gone: bool,
}

impl Feature {
    /// True when a file it points at changed since the answer was checked.
    pub fn is_stale(&self) -> bool {
        !self.stale_files.is_empty()
    }

    /// Conceptual stages for this feature's layered walkthrough, falling back
    /// to auto-synthesized stages from `way` (or a single summary stage when
    /// no way is stored yet).
    pub fn effective_stages(&self) -> Vec<FeatureStage> {
        let stages = self.body.effective_stages();
        if !stages.is_empty() {
            return stages;
        }
        if self.body.functions.is_empty() {
            return Vec::new();
        }
        vec![FeatureStage {
            title: self.name.to_lowercase(),
            summary: self.about.clone(),
            functions: self.body.functions.clone(),
            stop_range: (0, 0),
        }]
    }
}

/// Everything an agent wrote about a project, kept apart from the exact
/// facts so the app can mark it. `agent`, `summary`, the features' words
/// and the recipe's choices are the agent's; every reference in them was
/// checked against the map.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Explained {
    /// The agent's name for the mark: "Claude Code".
    pub agent: String,
    /// One sentence about the whole project.
    pub summary: String,
    /// In the order of the picture. Hidden features are not here.
    pub features: Vec<Feature>,
    pub recipe: Recipe,
    /// The features the person hid, in their stored order. They are in
    /// neither `features` nor the recipe, and can be shown again.
    pub hidden: Vec<Feature>,
    /// The shown features whose code is gone from the map (`Feature::gone`),
    /// in their stored order. They are in neither `features` nor the
    /// recipe, and come back when their code does.
    pub gone: Vec<Feature>,
    /// The recipe fields that are the person's (`arrangement`, `order`,
    /// `lead`, `ways`), not the agent's.
    pub recipe_edited: Vec<String>,
}

impl Explained {
    /// Builds a cohesive `ProjectStory` from this `Explained` value when an
    /// older `.und` cache (or simpler agent answer) did not store an explicit
    /// `ProjectStory`.
    pub fn synthesize_story(&self) -> ProjectStory {
        let ordered: Vec<&Feature> = {
            let mut list: Vec<&Feature> = Vec::new();
            for key in &self.recipe.order {
                if let Some(f) = self.features.iter().find(|f| &f.key == key) {
                    list.push(f);
                }
            }
            for f in &self.features {
                if !list.iter().any(|existing| existing.key == f.key) {
                    list.push(f);
                }
            }
            list
        };

        let what_it_is = if !self.summary.trim().is_empty() {
            self.summary.trim().trim_end_matches('.').to_string()
        } else if let Some(first) = ordered.first() {
            first.about.trim().trim_end_matches('.').to_string()
        } else {
            String::new()
        };

        let chapters: Vec<StoryChapter> = ordered
            .iter()
            .take(CHAPTERS_KEPT)
            .map(|feature| StoryChapter {
                title: feature.name.to_lowercase(),
                summary: feature.about.trim().trim_end_matches('.').to_string(),
                features: vec![feature.key.clone()],
                files: feature.files.iter().take(4).cloned().collect(),
                visual_hint: None,
            })
            .collect();

        let mut pitch_30s: Vec<String> = Vec::new();
        if !what_it_is.is_empty() {
            pitch_30s.push(what_it_is.clone());
        }
        if !ordered.is_empty() {
            let names: Vec<String> = ordered
                .iter()
                .take(4)
                .map(|f| f.name.to_lowercase())
                .collect();
            let listed = match names.as_slice() {
                [one] => one.clone(),
                [first @ .., last] => format!("{} and {last}", first.join(", ")),
                [] => String::new(),
            };
            if !listed.is_empty() {
                pitch_30s.push(format!("its main parts focus on {listed}"));
            }
        }
        if let Some(lead) = ordered
            .iter()
            .find(|f| f.key == self.recipe.lead)
            .or_else(|| ordered.first())
        {
            let lead_about = lead.about.trim().trim_end_matches('.');
            if !lead_about.is_empty() && !pitch_30s.iter().any(|p| p == lead_about) {
                pitch_30s.push(lead_about.to_string());
            }
        }
        pitch_30s.truncate(3);

        ProjectStory {
            what_it_is,
            chapters,
            pitch_30s,
        }
    }
}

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

/// Reads the stored `ProjectStory` from `Store::meta`, returning `Ok(None)`
/// for unowned maps, missing keys, or unreadable JSON.
pub fn stored_project_story(store: &Store) -> Result<Option<ProjectStory>> {
    let Some(story) = read_meta_json::<ProjectStory>(store, STORY_META_KEY)? else {
        return Ok(None);
    };
    if story.what_it_is.trim().is_empty() && story.chapters.is_empty() {
        return Ok(None);
    }
    Ok(Some(story))
}

/// Returns the project's `ProjectStory`: the agent-written story stored in
/// `.und` when present, or a synthesized story derived from `Store::explained()`
/// for older `.und` caches. Returns `Ok(None)` when the project is unexplained.
pub fn project_story_of(store: &Store) -> Result<Option<ProjectStory>> {
    if let Some(story) = stored_project_story(store)? {
        return Ok(Some(story));
    }
    Ok(store
        .explained()?
        .map(|explained| explained.synthesize_story()))
}

/// Persists a `ProjectStory` in `Store::meta` (refuses on unowned maps).
pub fn save_project_story(store: &Store, story: &ProjectStory) -> Result<()> {
    write_meta_json(store, STORY_META_KEY, story)
}

/// Synthesizes 1 to 5 conceptual stages from a feature's line-level `way` stops
/// by grouping contiguous stops that share the same function (or merging into
/// balanced chunks when there are more than 5 distinct function runs).
pub(crate) fn synthesize_stages_from_way(way: &[Stop]) -> Vec<FeatureStage> {
    if way.is_empty() {
        return Vec::new();
    }

    // Group contiguous stops by function id first.
    let mut runs: Vec<(usize, usize)> = Vec::new();
    let mut start = 0usize;
    for idx in 1..way.len() {
        if way[idx].at != way[start].at {
            runs.push((start, idx));
            start = idx;
        }
    }
    runs.push((start, way.len()));

    // If there are more than STAGES_KEPT runs, merge adjacent runs into balanced
    // chunks targeting 4 stages (between 3 and 5).
    let ranges: Vec<(usize, usize)> = if runs.len() <= STAGES_KEPT {
        runs
    } else {
        let target = if way.len() >= 8 { 4 } else { 3 };
        let mut chunks = Vec::with_capacity(target);
        for chunk_idx in 0..target {
            let from = chunk_idx * runs.len() / target;
            let to = (chunk_idx + 1) * runs.len() / target;
            if from < to {
                chunks.push((runs[from].0, runs[to - 1].1));
            }
        }
        chunks
    };

    ranges
        .into_iter()
        .map(|(from, to)| {
            let slice = &way[from..to];
            let mut functions = Vec::new();
            for stop in slice {
                if !functions.contains(&stop.at) {
                    functions.push(stop.at.clone());
                }
            }
            let primary_name = slice[0]
                .at
                .rsplit_once('#')
                .map(|(_, sym)| sym)
                .unwrap_or(&slice[0].at);
            let title = {
                let plain = crate::plain::humanize_words(primary_name);
                if plain.is_empty() {
                    format!("step {}", from + 1)
                } else {
                    crate::plain::truncate_ellipsis(&plain, STAGE_TITLE_LIMIT)
                }
            };
            let summary = if slice.len() == 1 {
                slice[0].text.clone()
            } else {
                let first = slice[0].text.trim().trim_end_matches('.');
                let last = slice[slice.len() - 1].text.trim().trim_end_matches('.');
                let combined = if first.eq_ignore_ascii_case(last) {
                    first.to_string()
                } else {
                    format!("{first}, then {last}")
                };
                if combined.chars().count() <= STAGE_SUMMARY_LIMIT {
                    combined
                } else {
                    crate::plain::truncate_ellipsis(first, STAGE_SUMMARY_LIMIT)
                }
            };
            FeatureStage {
                title,
                summary,
                functions,
                stop_range: (from, to),
            }
        })
        .collect()
}

/// A part of an answer that was not stored, and why.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Dropped {
    /// What was dropped, as the agent wrote it (cut when long):
    /// `feature "uploading a video"`, `src/api.ts#nothing`.
    pub what: String,
    pub reason: String,
}

/// What `apply_features` did with an answer.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct ExplainReport {
    /// The `explain_runs` row of this answer.
    pub run: i64,
    /// Keys of the stored features, in the order of the picture.
    pub stored: Vec<String>,
    /// Everything left out, each with its reason.
    pub dropped: Vec<Dropped>,
    /// How many functions and requests the answer named, and how many of
    /// them point at nothing in the map.
    pub references: usize,
    pub unknown_references: usize,
    /// True when the answer had no usable recipe and und's default was
    /// stored instead.
    pub default_recipe: bool,
}

/// A checked feature, ready for `Store::save_features`.
pub(crate) struct NewFeature {
    pub key: String,
    pub name: String,
    pub about: String,
    pub place: usize,
    /// `FeatureBody` as JSON.
    pub body: String,
    /// (path, hash of the file now), sorted.
    pub files: Vec<(String, String)>,
}

// ---------------------------------------------------------------------------
// Applying an answer
// ---------------------------------------------------------------------------

/// Starts an `explain_runs` row, executes `body`, records the `RunOutcome`
/// (`Stored`, `Refused`, or `Failed`), and finishes the run.
pub(super) fn with_explain_run<F, U>(
    store: &mut Store,
    agent: &str,
    estimated_tokens: u64,
    used_tokens: U,
    body: F,
) -> Result<ExplainReport>
where
    F: FnOnce(&mut Store, i64) -> Result<ExplainReport>,
    U: FnOnce(&Result<ExplainReport>) -> Option<u64>,
{
    let run = store.start_explain_run(agent, None, estimated_tokens)?;
    let result = body(store, run);
    let outcome = match &result {
        Ok(_) => RunOutcome::Stored,
        Err(error) if error.is::<Refused>() => RunOutcome::Refused,
        Err(_) => RunOutcome::Failed,
    };
    store.finish_explain_run(run, outcome, used_tokens(&result), false)?;
    result
}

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

/// Who handed in an answer, for the words of the next step in
/// `hand_in_text`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Asker {
    /// An agent through `und mcp`: the next step names its tools.
    Mcp,
    /// A person at the command line: the next step names `und explain`.
    CommandLine,
}

/// The most dropped items `hand_in_text` lists one by one.
const DROPPED_LISTED: usize = 20;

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

/// The reason an answer was refused as a whole.
#[derive(Debug)]
pub struct Refused(pub String);

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "the answer was refused: {}", self.0)
    }
}

impl std::error::Error for Refused {}

/// The parts of the map an answer is checked against.
pub(super) struct Facts<'a> {
    pub(super) index: &'a GraphIndex,
    /// Function or class name -> its ids.
    by_name: HashMap<&'a str, Vec<&'a str>>,
    /// Every name in the map, to tell a code name from a word.
    pub(super) names: HashSet<&'a str>,
    /// `METHOD /path` (method `*` when the code does not say) -> the
    /// files that send or answer it.
    requests: HashMap<String, BTreeSet<String>>,
    hashes: Option<&'a HashMap<String, String>>,
}

impl<'a> Facts<'a> {
    /// Lightweight lookup tables over `index` alone (no requests or file hashes),
    /// used when validating code-grounded answers such as freeform Q&A.
    pub(super) fn for_index(index: &'a GraphIndex) -> Facts<'a> {
        let mut by_name: HashMap<&str, Vec<&str>> = HashMap::new();
        let mut names = HashSet::new();
        for node in index.nodes() {
            names.insert(node.name.as_str());
            if matches!(node.kind, NodeKind::Function | NodeKind::Class) {
                by_name
                    .entry(node.name.as_str())
                    .or_default()
                    .push(node.id.as_str());
                // `Class.method` names a method as well as its bare name.
                if let Some((_, local)) = node.id.split_once('#') {
                    if local != node.name {
                        by_name.entry(local).or_default().push(node.id.as_str());
                    }
                }
            }
        }
        Facts {
            index,
            by_name,
            names,
            requests: HashMap::new(),
            hashes: None,
        }
    }

    pub(super) fn new(
        index: &'a GraphIndex,
        requests: &Requests,
        hashes: &'a HashMap<String, String>,
    ) -> Facts<'a> {
        let mut facts = Self::for_index(index);
        let path_of = |node: usize| index.nodes()[node].id.clone();
        let mut found: HashMap<String, BTreeSet<String>> = HashMap::new();
        for request in &requests.requests {
            let mut files = BTreeSet::from([path_of(request.from.file)]);
            if let Some(route) = &request.route {
                files.insert(path_of(route.place.file));
            }
            let method = request.method.as_deref().unwrap_or("*").to_uppercase();
            let mut add = |method: &str, path: &str| {
                found
                    .entry(format!("{method} {}", normalize_path(path)))
                    .or_default()
                    .extend(files.iter().cloned());
            };
            add(&method, &request.path);
            if let Some(route) = &request.route {
                let method = route
                    .method
                    .as_deref()
                    .map(str::to_uppercase)
                    .unwrap_or(method.clone());
                add(&method, &route.path);
            }
        }
        facts.requests = found;
        facts.hashes = Some(hashes);
        facts
    }

    /// The id a function reference stands for, or why it stands for
    /// nothing. A reference is a function or class id, a bare name that
    /// exactly one function or class has, or the path of a source file.
    pub(super) fn function(&self, raw: &str) -> Result<String, String> {
        let text = raw.trim().trim_start_matches("./");
        if text.is_empty() {
            return Err("the id is empty".to_string());
        }
        if let Some(at) = self.index.node_index(text) {
            let node = &self.index.nodes()[at];
            return match node.kind {
                NodeKind::Function | NodeKind::Class => Ok(node.id.clone()),
                NodeKind::File if self.hashes.is_some_and(|h| h.contains_key(&node.id)) => {
                    Ok(node.id.clone())
                }
                _ => Err(format!(
                    "this is a {} of the project, not a function, class or source file",
                    node.kind.as_str()
                )),
            };
        }
        if !text.contains(['/', '#']) {
            match self.by_name.get(text).map(Vec::as_slice) {
                Some([id]) => return Ok(id.to_string()),
                Some(ids) if ids.len() > 1 => {
                    return Err(format!(
                        "{} functions have this name; write the id, like {}",
                        ids.len(),
                        ids[0]
                    ))
                }
                _ => {}
            }
        }
        Err("no function, class or source file of the project has this id".to_string())
    }

    /// Resolves any file, function, or class reference to its `GraphIndex`
    /// node index (by exact id, unique function/class name, or unique file name).
    pub(super) fn resolve_node(&self, raw: &str) -> Option<usize> {
        let trimmed = raw.trim().trim_start_matches("./");
        if trimmed.is_empty() {
            return None;
        }
        if let Some(at) = self.index.node_index(trimmed) {
            return Some(at);
        }
        if !trimmed.contains(['/', '#']) {
            if let Some([only]) = self.by_name.get(trimmed).map(Vec::as_slice) {
                return self.index.node_index(only);
            }
            let mut matched_file: Option<usize> = None;
            for (idx, node) in self.index.nodes().iter().enumerate() {
                if node.kind == NodeKind::File && node.name == trimmed {
                    if matched_file.is_some() {
                        return None;
                    }
                    matched_file = Some(idx);
                }
            }
            return matched_file;
        }
        None
    }

    /// Validates a 1-based line number against `node_idx`'s exact span or line
    /// count, rejecting 0, out-of-range lines, and `u64` values that overflow `u32`.
    pub(super) fn check_line(&self, node_idx: usize, line_no: u64) -> Option<u32> {
        let line = u32::try_from(line_no).ok()?;
        if line == 0 {
            return None;
        }
        let n = &self.index.nodes()[node_idx];
        match (n.start_line, n.end_line) {
            (Some(start), Some(end)) => (start..=end).contains(&line).then_some(line),
            _ => n.loc.and_then(|loc| (line <= loc).then_some(line)),
        }
    }

    /// The request a reference stands for, as `METHOD /path`, or why it
    /// stands for nothing.
    pub(super) fn request(&self, raw: &str) -> Result<(String, &BTreeSet<String>), String> {
        let mut words = raw.split_whitespace();
        let (Some(method), Some(path), None) = (words.next(), words.next(), words.next()) else {
            return Err("a request is written as a method and a path: POST /scans".to_string());
        };
        if !method.chars().all(|c| c.is_ascii_alphabetic()) {
            return Err("a request is written as a method and a path: POST /scans".to_string());
        }
        let method = method.to_uppercase();
        let path = normalize_path(path);
        for key in [format!("{method} {path}"), format!("* {path}")] {
            if let Some(files) = self.requests.get(&key) {
                return Ok((format!("{method} {path}"), files));
            }
        }
        Err("the scan found no request with this method and path".to_string())
    }

    /// The path of the file an id is in.
    pub(super) fn file_of(&self, id: &str) -> Option<String> {
        let at = self.index.node_index(id)?;
        let file = self.index.file_of(at)?;
        Some(self.index.nodes()[file].id.clone())
    }
}

/// Checks that an answer JSON object declares `"key": "<expected>"`.
pub(super) fn require_key(
    answer: &Map<String, Value>,
    key: &str,
) -> std::result::Result<(), Refused> {
    match answer.get("key").and_then(Value::as_str).map(str::trim) {
        Some(given) if given == key => Ok(()),
        Some(given) => Err(Refused(format!(
            "it is about the feature \"{}\", not \"{key}\"",
            cut(given, QUOTE_LIMIT)
        ))),
        None => Err(Refused(format!("it does not say \"key\": \"{key}\""))),
    }
}

fn format_drop_reason(prefix: Option<&str>, reason: String) -> String {
    match prefix {
        Some(label) => format!("in {label}: {reason}"),
        None => reason,
    }
}

/// Validates a list of function/class/file references against `facts`,
/// recording counts and drops into `report` and collecting backing files.
pub(super) fn check_functions<F>(
    facts: &Facts,
    list: &[Value],
    prefix: Option<&str>,
    allow: F,
    files: &mut BTreeSet<String>,
    report: &mut ExplainReport,
) -> Vec<String>
where
    F: Fn(&str) -> std::result::Result<(), &'static str>,
{
    let mut functions = Vec::new();
    for item in list {
        report.references += 1;
        let Some(raw) = item.as_str() else {
            report.unknown_references += 1;
            report.dropped.push(Dropped {
                what: cut(&item.to_string(), QUOTE_LIMIT),
                reason: format_drop_reason(prefix, "a function id is text".to_string()),
            });
            continue;
        };
        match facts.function(raw) {
            Ok(id) if functions.contains(&id) => {}
            Ok(id) => {
                if let Err(reason) = allow(&id) {
                    report.dropped.push(Dropped {
                        what: cut(raw, QUOTE_LIMIT),
                        reason: format_drop_reason(prefix, reason.to_string()),
                    });
                } else if functions.len() >= FUNCTIONS_KEPT {
                    report.dropped.push(Dropped {
                        what: cut(raw, QUOTE_LIMIT),
                        reason: format_drop_reason(
                            prefix,
                            format!("at most {FUNCTIONS_KEPT} functions are kept"),
                        ),
                    });
                } else {
                    files.extend(facts.file_of(&id));
                    functions.push(id);
                }
            }
            Err(reason) => {
                report.unknown_references += 1;
                report.dropped.push(Dropped {
                    what: cut(raw, QUOTE_LIMIT),
                    reason: format_drop_reason(prefix, reason),
                });
            }
        }
    }
    functions
}

/// Validates a list of HTTP request references against `facts`, recording
/// counts and drops into `report` and collecting backing files.
pub(super) fn check_requests(
    facts: &Facts,
    list: &[Value],
    prefix: Option<&str>,
    files: &mut BTreeSet<String>,
    report: &mut ExplainReport,
) -> Vec<String> {
    let mut kept_requests = Vec::new();
    for item in list {
        report.references += 1;
        let Some(raw) = item.as_str() else {
            report.unknown_references += 1;
            report.dropped.push(Dropped {
                what: cut(&item.to_string(), QUOTE_LIMIT),
                reason: format_drop_reason(prefix, "a request is text".to_string()),
            });
            continue;
        };
        match facts.request(raw) {
            Ok((request, _)) if kept_requests.contains(&request) => {}
            Ok(_) if kept_requests.len() >= REQUESTS_KEPT => report.dropped.push(Dropped {
                what: cut(raw, QUOTE_LIMIT),
                reason: format_drop_reason(
                    prefix,
                    format!("at most {REQUESTS_KEPT} requests are kept"),
                ),
            }),
            Ok((request, request_files)) => {
                files.extend(request_files.iter().cloned());
                kept_requests.push(request);
            }
            Err(reason) => {
                report.unknown_references += 1;
                report.dropped.push(Dropped {
                    what: cut(raw, QUOTE_LIMIT),
                    reason: format_drop_reason(prefix, reason),
                });
            }
        }
    }
    kept_requests
}

/// Validated fields of one conceptual stage parsed from a JSON entry.
pub(super) struct CheckedStageEntry {
    pub title: String,
    pub summary: String,
    pub functions: Vec<String>,
    /// True when the raw entry listed at least one function id.
    pub had_raw_functions: bool,
}

/// Shared validator for a conceptual stage JSON object used by both Task B
/// (`way::check_stages`) and freeform Q&A (`ask::parse_and_check_ask`).
pub(super) fn check_stage_entry(
    facts: &Facts,
    entry: &Value,
    allow_any_node: bool,
    label: &str,
    mut report: Option<&mut ExplainReport>,
) -> Option<CheckedStageEntry> {
    let Some(obj) = entry.as_object() else {
        if let Some(r) = report.as_deref_mut() {
            r.dropped.push(Dropped {
                what: label.to_string(),
                reason: "it is not an object".to_string(),
            });
        }
        return None;
    };
    let title = obj
        .get("title")
        .and_then(Value::as_str)
        .map(|raw| clean_text(raw, &facts.names))
        .unwrap_or_default();
    let summary = obj
        .get("summary")
        .and_then(Value::as_str)
        .map(|raw| clean_text(raw, &facts.names))
        .unwrap_or_default();
    if title.is_empty() || title.chars().count() > STAGE_TITLE_LIMIT {
        if let Some(r) = report.as_deref_mut() {
            r.dropped.push(Dropped {
                what: label.to_string(),
                reason: format!("its title must have 1 to {STAGE_TITLE_LIMIT} characters"),
            });
        }
        return None;
    }
    if summary.is_empty() || summary.chars().count() > STAGE_SUMMARY_LIMIT {
        if let Some(r) = report.as_deref_mut() {
            r.dropped.push(Dropped {
                what: label.to_string(),
                reason: format!("its summary must have 1 to {STAGE_SUMMARY_LIMIT} characters"),
            });
        }
        return None;
    }

    let mut functions = Vec::new();
    let mut had_raw_functions = false;
    if let Some(list) = obj.get("functions").and_then(Value::as_array) {
        for item in list {
            let Some(raw_fn) = item.as_str() else {
                continue;
            };
            had_raw_functions = true;
            if allow_any_node {
                if let Some(at) = facts.resolve_node(raw_fn) {
                    let id = facts.index.nodes()[at].id.clone();
                    if !functions.contains(&id) {
                        functions.push(id);
                    }
                }
            } else {
                match facts.function(raw_fn) {
                    Ok(id) => {
                        if !functions.contains(&id) {
                            functions.push(id);
                        }
                    }
                    Err(reason) => {
                        if let Some(r) = report.as_deref_mut() {
                            r.dropped.push(Dropped {
                                what: cut(raw_fn, QUOTE_LIMIT),
                                reason: format!("in {label}: {reason}"),
                            });
                        }
                    }
                }
            }
        }
    }

    Some(CheckedStageEntry {
        title,
        summary,
        functions,
        had_raw_functions,
    })
}

/// An address with each part that changes written `*`, without the
/// server's address in front and without the query: `/scans/{id}/video`,
/// `/scans/:id/video` and `http://host/scans/${id}/video?x=1` are all
/// `/scans/*/video`.
fn normalize_path(raw: &str) -> String {
    let mut path = raw.trim();
    for scheme in ["http://", "https://"] {
        if let Some(rest) = path.strip_prefix(scheme) {
            path = rest.find('/').map_or("", |at| &rest[at..]);
        }
    }
    let path = path.split(['?', '#']).next().unwrap_or("");
    let parts: Vec<&str> = path
        .split('/')
        .filter(|part| !part.is_empty())
        .map(|part| {
            let changes = part.contains('*')
                || part.starts_with(['{', ':', '<', '$', '['])
                || part.chars().all(|c| c.is_ascii_digit());
            if changes {
                "*"
            } else {
                part
            }
        })
        .collect();
    // A leading `*` is the server's address written as a variable
    // (`${BASE}/scans`), not a part of the path.
    let start = parts.iter().take_while(|part| **part == "*").count();
    let start = if start == parts.len() { 0 } else { start };
    format!("/{}", parts[start..].join("/"))
}

/// An answer that passed the checks.
struct Checked {
    summary: String,
    story: Option<ProjectStory>,
    features: Vec<NewFeature>,
    recipe: Recipe,
    report: ExplainReport,
}

/// A feature while it is checked.
struct Draft {
    key: String,
    name: String,
    about: String,
    functions: Vec<String>,
    requests: Vec<String>,
    files: BTreeSet<String>,
}

/// Check an answer against the map. `existing` holds the keys of the
/// features stored now. `Err` is the reason the whole answer is refused.
fn check_answer(text: &str, map: &Facts, existing: &BTreeSet<String>) -> Result<Checked, String> {
    let answer = find_answer(text, "features")?;
    let mut report = ExplainReport::default();
    let leave_out = |report: &mut ExplainReport, what: String, reason: String| {
        report.dropped.push(Dropped {
            what: cut(&what, QUOTE_LIMIT),
            reason,
        });
    };

    let summary = match answer.get("summary") {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(raw)) => {
            let summary = clean_text(raw, &map.names);
            let length = summary.chars().count();
            if length > SUMMARY_LIMIT {
                leave_out(
                    &mut report,
                    "summary".to_string(),
                    format!("it has {length} characters, the limit is {SUMMARY_LIMIT}"),
                );
                String::new()
            } else {
                summary
            }
        }
        Some(_) => {
            leave_out(
                &mut report,
                "summary".to_string(),
                "it is not text".to_string(),
            );
            String::new()
        }
    };

    let Some(Value::Array(entries)) = answer.get("features") else {
        return Err("`features` is not a list".to_string());
    };
    let mut drafts: Vec<Draft> = Vec::new();
    let mut names_used: HashSet<String> = HashSet::new();
    let mut keys_used: HashSet<String> = HashSet::new();
    for (number, entry) in entries.iter().enumerate() {
        let label = match entry.get("name").and_then(Value::as_str) {
            Some(name) => format!("feature \"{}\"", clean_text(name, &map.names)),
            None => format!("feature {}", number + 1),
        };
        let Value::Object(entry) = entry else {
            leave_out(&mut report, label, "it is not an object".to_string());
            continue;
        };

        // Count and check every reference first, so a feature dropped for
        // its words still counts towards "most references point at nothing".
        let mut functions: Vec<String> = Vec::new();
        let mut requests: Vec<String> = Vec::new();
        let mut files: BTreeSet<String> = BTreeSet::new();
        let mut broken: Option<String> = None;
        match entry.get("functions") {
            Some(Value::Array(list)) => {
                functions = check_functions(
                    map,
                    list,
                    Some(&label),
                    |_| Ok(()),
                    &mut files,
                    &mut report,
                );
            }
            None => broken = Some("it lists no functions".to_string()),
            Some(_) => broken = Some("`functions` is not a list".to_string()),
        }
        match entry.get("requests") {
            None | Some(Value::Null) => {}
            Some(Value::Array(list)) => {
                requests = check_requests(map, list, Some(&label), &mut files, &mut report);
            }
            Some(_) => broken = Some("`requests` is not a list".to_string()),
        }
        if let Some(reason) = broken {
            leave_out(&mut report, label, reason);
            continue;
        }

        let name = match entry.get("name") {
            Some(Value::String(raw)) => clean_text(raw, &map.names),
            _ => {
                leave_out(&mut report, label, "it has no name".to_string());
                continue;
            }
        };
        if let Err(reason) = check_name(&name) {
            leave_out(&mut report, label, reason);
            continue;
        }
        let about = match entry.get("about") {
            Some(Value::String(raw)) => clean_text(raw, &map.names),
            _ => String::new(),
        };
        let about_length = about.chars().count();
        if about_length == 0 || about_length > ABOUT_LIMIT {
            leave_out(
                &mut report,
                label,
                format!(
                    "its sentence must have 1 to {ABOUT_LIMIT} characters, it has {about_length}"
                ),
            );
            continue;
        }
        if functions.is_empty() {
            leave_out(
                &mut report,
                label,
                "none of its functions is in the project".to_string(),
            );
            continue;
        }
        if !names_used.insert(name.to_lowercase()) {
            leave_out(
                &mut report,
                label,
                "an earlier feature has the same name".to_string(),
            );
            continue;
        }
        // A key the agent gives back keeps a stored feature's row; any
        // other key is made by und from the name.
        let given = match entry.get("key") {
            Some(Value::String(key)) => Some(key.trim()),
            _ => None,
        };
        let key = match given {
            Some(key) if keys_used.contains(key) => {
                leave_out(
                    &mut report,
                    label,
                    "an earlier feature has the same key".to_string(),
                );
                continue;
            }
            Some(key) if existing.contains(key) => key.to_string(),
            _ => {
                let base = key_from_name(&name);
                let mut key = base.clone();
                let mut number = 2;
                while keys_used.contains(&key) {
                    key = format!("{base}-{number}");
                    number += 1;
                }
                key
            }
        };
        if drafts.len() >= FEATURES_KEPT {
            leave_out(
                &mut report,
                label,
                format!("at most {FEATURES_KEPT} features are kept"),
            );
            continue;
        }
        keys_used.insert(key.clone());
        drafts.push(Draft {
            key,
            name,
            about,
            functions,
            requests,
            files,
        });
    }

    if report.references > 0 && report.unknown_references * 2 > report.references {
        return Err(format!(
            "{} of its {} functions and requests are not in this project; \
             it may be about another project",
            report.unknown_references, report.references
        ));
    }
    if drafts.is_empty() {
        return Err(match report.dropped.last() {
            Some(last) => format!(
                "no feature is left after the checks; the last one dropped: {}: {}",
                last.what, last.reason
            ),
            None => "it lists no features".to_string(),
        });
    }

    let covers: Vec<(&str, &[String], usize)> = drafts
        .iter()
        .map(|d| (d.key.as_str(), d.functions.as_slice(), d.requests.len()))
        .collect();
    let resolve = |raw: &str| map.function(raw).ok();
    let (recipe, recipe_dropped, default_used) =
        check_recipe(answer.get("recipe"), &covers, &resolve);
    report.dropped.extend(recipe_dropped);
    report.default_recipe = default_used;

    let place: HashMap<&str, usize> = recipe
        .order
        .iter()
        .enumerate()
        .map(|(at, key)| (key.as_str(), at))
        .collect();
    let body_for = |draft: Draft| -> Result<NewFeature, String> {
        let body = FeatureBody {
            functions: draft.functions,
            requests: draft.requests,
            way: Vec::new(),
            notes: Vec::new(),
            stages: Vec::new(),
        };
        let files = draft
            .files
            .into_iter()
            .filter_map(|path| Some((path.clone(), map.hashes?.get(&path)?.clone())))
            .collect();
        Ok(NewFeature {
            place: place[draft.key.as_str()],
            key: draft.key,
            name: draft.name,
            about: draft.about,
            body: serde_json::to_string(&body).map_err(|error| error.to_string())?,
            files,
        })
    };
    let mut features: Vec<NewFeature> = Vec::new();
    for draft in drafts {
        features.push(body_for(draft)?);
    }
    features.sort_by_key(|feature| feature.place);
    report.stored = features.iter().map(|f| f.key.clone()).collect();
    let kept_keys: HashSet<&str> = features.iter().map(|f| f.key.as_str()).collect();
    let story = check_story(answer.get("story"), &summary, map, &kept_keys, &mut report);
    Ok(Checked {
        summary,
        story,
        features,
        recipe,
        report,
    })
}

/// Checks an optional `"story"` object returned in Task A. Every feature key
/// and file path is verified against the stored features and map; hallucinated
/// references are dropped with a reason into `report.dropped`.
fn check_story(
    raw: Option<&Value>,
    summary: &str,
    map: &Facts,
    kept_keys: &HashSet<&str>,
    report: &mut ExplainReport,
) -> Option<ProjectStory> {
    let raw = match raw {
        None | Some(Value::Null) => return None,
        Some(Value::Object(obj)) => obj,
        Some(_) => {
            report.dropped.push(Dropped {
                what: "story".to_string(),
                reason: "it is not an object".to_string(),
            });
            return None;
        }
    };

    let what_it_is = match raw.get("what_it_is") {
        Some(Value::String(text)) => {
            let cleaned = clean_text(text, &map.names);
            let len = cleaned.chars().count();
            if len > STORY_WHAT_LIMIT {
                report.dropped.push(Dropped {
                    what: "story.what_it_is".to_string(),
                    reason: format!("it has {len} characters, the limit is {STORY_WHAT_LIMIT}"),
                });
                crate::plain::truncate_ellipsis(&cleaned, STORY_WHAT_LIMIT)
            } else {
                cleaned
            }
        }
        None | Some(Value::Null) => summary.to_string(),
        Some(_) => {
            report.dropped.push(Dropped {
                what: "story.what_it_is".to_string(),
                reason: "it is not text".to_string(),
            });
            summary.to_string()
        }
    };

    let mut chapters = Vec::new();
    if let Some(entries) = raw.get("chapters").and_then(Value::as_array) {
        for (idx, entry) in entries.iter().enumerate() {
            let label = format!("story chapter {}", idx + 1);
            let Some(obj) = entry.as_object() else {
                report.dropped.push(Dropped {
                    what: label,
                    reason: "it is not an object".to_string(),
                });
                continue;
            };
            if chapters.len() >= CHAPTERS_KEPT {
                report.dropped.push(Dropped {
                    what: label,
                    reason: format!("at most {CHAPTERS_KEPT} chapters are kept"),
                });
                continue;
            }
            let title = obj
                .get("title")
                .and_then(Value::as_str)
                .map(|raw| clean_text(raw, &map.names))
                .unwrap_or_default();
            let ch_summary = obj
                .get("summary")
                .and_then(Value::as_str)
                .map(|raw| clean_text(raw, &map.names))
                .unwrap_or_default();
            if title.is_empty() || title.chars().count() > CHAPTER_TITLE_LIMIT {
                report.dropped.push(Dropped {
                    what: label,
                    reason: format!("its title must have 1 to {CHAPTER_TITLE_LIMIT} characters"),
                });
                continue;
            }
            if ch_summary.is_empty() || ch_summary.chars().count() > CHAPTER_SUMMARY_LIMIT {
                report.dropped.push(Dropped {
                    what: label,
                    reason: format!(
                        "its summary must have 1 to {CHAPTER_SUMMARY_LIMIT} characters"
                    ),
                });
                continue;
            }

            let mut features = Vec::new();
            if let Some(list) = obj.get("features").and_then(Value::as_array) {
                for item in list {
                    if let Some(key) = item.as_str().map(str::trim) {
                        if kept_keys.contains(key) {
                            if !features.iter().any(|k| k == key) {
                                features.push(key.to_string());
                            }
                        } else {
                            report.dropped.push(Dropped {
                                what: cut(key, QUOTE_LIMIT),
                                reason: format!("in {label}: no feature has this key"),
                            });
                        }
                    }
                }
            }

            let mut files = Vec::new();
            if let Some(list) = obj.get("files").and_then(Value::as_array) {
                for item in list {
                    if let Some(raw_file) = item.as_str().map(str::trim) {
                        let resolved = map
                            .index
                            .node_index(raw_file.trim_start_matches("./"))
                            .and_then(|at| map.index.file_of(at))
                            .map(|file| map.index.nodes()[file].id.clone())
                            .or_else(|| {
                                map.function(raw_file).ok().and_then(|id| map.file_of(&id))
                            });
                        match resolved {
                            Some(path) => {
                                if !files.contains(&path) {
                                    files.push(path);
                                }
                            }
                            None => {
                                report.dropped.push(Dropped {
                                    what: cut(raw_file, QUOTE_LIMIT),
                                    reason: format!(
                                        "in {label}: no file in the project matches this path"
                                    ),
                                });
                            }
                        }
                    }
                }
            }

            let visual_hint = obj
                .get("visual_hint")
                .and_then(Value::as_str)
                .map(|s| clean_text(s, &map.names))
                .filter(|s| !s.is_empty())
                .map(|s| crate::plain::truncate_ellipsis(&s, 160));

            chapters.push(StoryChapter {
                title,
                summary: ch_summary,
                features,
                files,
                visual_hint,
            });
        }
    }

    let mut pitch_30s = Vec::new();
    if let Some(entries) = raw.get("pitch_30s").and_then(Value::as_array) {
        for item in entries.iter().take(3) {
            if let Some(raw_line) = item.as_str() {
                let cleaned = clean_text(raw_line, &map.names);
                if !cleaned.is_empty() && cleaned.chars().count() <= PITCH_SENTENCE_LIMIT {
                    pitch_30s.push(cleaned);
                }
            }
        }
    }

    if what_it_is.is_empty() && chapters.is_empty() && pitch_30s.is_empty() {
        return None;
    }

    Some(ProjectStory {
        what_it_is,
        chapters,
        pitch_30s,
    })
}

/// Why a feature's name cannot be stored, if it cannot.
pub(crate) fn check_name(name: &str) -> Result<(), String> {
    if name.is_empty() {
        return Err("its name is empty".to_string());
    }
    if name.chars().count() > NAME_LIMIT || name.split(' ').count() > NAME_WORDS {
        return Err(format!(
            "its name is too long. a name has at most {NAME_WORDS} words and {NAME_LIMIT} characters"
        ));
    }
    if name.contains(['.', '/', '#']) {
        return Err(
            "its name looks like a file or function; a name says what a person does".to_string(),
        );
    }
    Ok(())
}

/// A feature's key, made from its name: small letters, spaces to `-`,
/// other signs left out. "Uploading a video!" is `uploading-a-video`.
pub fn key_from_name(name: &str) -> String {
    let mut key = String::new();
    for c in name.chars().flat_map(char::to_lowercase) {
        if c.is_alphanumeric() {
            key.push(c);
        } else if (c.is_whitespace() || c == '-' || c == '_')
            && !key.is_empty()
            && !key.ends_with('-')
        {
            key.push('-');
        }
    }
    let key = key.trim_end_matches('-').to_string();
    if key.is_empty() {
        "feature".to_string()
    } else {
        key
    }
}

// ---------------------------------------------------------------------------
// The recipe
// ---------------------------------------------------------------------------

/// The recipe used when an answer has none: features with more requests
/// first, then by name (here, by key); the first leads; a shared function
/// stands on the first feature that covers it. `features` are (key,
/// functions, number of requests).
fn default_order(features: &[(&str, &[String], usize)]) -> Vec<String> {
    let mut order: Vec<(&str, usize)> = features
        .iter()
        .map(|&(key, _, requests)| (key, requests))
        .collect();
    order.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(b.0)));
    order.into_iter().map(|(key, _)| key.to_string()).collect()
}

/// The default recipe for stored features (`Store::features`).
pub fn default_recipe(features: &[Feature]) -> Recipe {
    let covers: Vec<(&str, &[String], usize)> = features
        .iter()
        .map(|f| {
            (
                f.key.as_str(),
                f.body.functions.as_slice(),
                f.body.requests.len(),
            )
        })
        .collect();
    let order = default_order(&covers);
    finish_recipe(
        Arrangement::Strips,
        order,
        None,
        BTreeMap::new(),
        Vec::new(),
        &covers,
    )
}

/// The recipe of stored features: the stored one checked again, or the
/// default when it is missing or does not fit.
pub(crate) fn stored_recipe(stored: Option<&Value>, features: &[Feature]) -> Recipe {
    let covers: Vec<(&str, &[String], usize)> = features
        .iter()
        .map(|f| {
            (
                f.key.as_str(),
                f.body.functions.as_slice(),
                f.body.requests.len(),
            )
        })
        .collect();
    let resolve = |id: &str| Some(id.to_string());
    check_recipe(stored, &covers, &resolve).0
}

/// Fill in what a recipe misses: keys `order` lacks are added at the end
/// in und's order, `lead` falls back to the first, and every function two
/// features cover gets a `home`.
fn finish_recipe(
    arrangement: Arrangement,
    mut order: Vec<String>,
    lead: Option<String>,
    mut home: BTreeMap<String, String>,
    show: Vec<String>,
    features: &[(&str, &[String], usize)],
) -> Recipe {
    for key in default_order(features) {
        if !order.contains(&key) {
            order.push(key);
        }
    }
    let lead = lead.unwrap_or_else(|| order.first().cloned().unwrap_or_default());
    let mut covered_by: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for key in &order {
        if let Some((_, functions, _)) = features.iter().find(|(k, _, _)| k == key) {
            for function in functions.iter() {
                covered_by.entry(function).or_default().push(key);
            }
        }
    }
    for (function, keys) in covered_by {
        if keys.len() > 1 && !home.contains_key(function) {
            home.insert(function.to_string(), keys[0].to_string());
        }
    }
    Recipe {
        arrangement,
        order,
        lead,
        home,
        show,
        ways: Ways::Off,
    }
}

/// Check a recipe against the features (key, functions, number of
/// requests). Each unknown key or id is dropped by itself; a missing or
/// broken recipe gives the default. Returns the recipe, what was dropped,
/// and whether the default was used.
fn check_recipe(
    raw: Option<&Value>,
    features: &[(&str, &[String], usize)],
    resolve: &dyn Fn(&str) -> Option<String>,
) -> (Recipe, Vec<Dropped>, bool) {
    let mut dropped = Vec::new();
    let mut leave_out = |what: String, reason: &str| {
        dropped.push(Dropped {
            what: cut(&what, QUOTE_LIMIT),
            reason: reason.to_string(),
        })
    };
    let fallback = |dropped| {
        let order = default_order(features);
        let recipe = finish_recipe(
            Arrangement::Strips,
            order,
            None,
            BTreeMap::new(),
            Vec::new(),
            features,
        );
        (recipe, dropped, true)
    };
    let raw = match raw {
        None | Some(Value::Null) => return fallback(dropped),
        Some(Value::Object(raw)) => raw,
        Some(_) => {
            leave_out(
                "recipe".to_string(),
                "it is not an object; und's own is used",
            );
            return fallback(dropped);
        }
    };
    let is_feature = |key: &str| features.iter().any(|(k, _, _)| *k == key);
    let covers = |key: &str, id: &str| {
        features
            .iter()
            .any(|(k, functions, _)| *k == key && functions.iter().any(|f| f == id))
    };

    for field in crate::json_order::keys(raw) {
        if !matches!(
            field.as_str(),
            "arrangement" | "order" | "lead" | "home" | "show" | "ways"
        ) {
            leave_out(
                format!("recipe {field}"),
                "a recipe has only arrangement, order, lead, home, show and ways",
            );
        }
    }

    let arrangement = match raw.get("arrangement") {
        None | Some(Value::Null) => Arrangement::Strips,
        Some(value) => match value.as_str().and_then(Arrangement::from_str) {
            Some(arrangement) => arrangement,
            None => {
                leave_out(
                    format!("recipe arrangement {value}"),
                    "it is one of strips, islands or building; strips is used",
                );
                Arrangement::Strips
            }
        },
    };

    let mut order: Vec<String> = Vec::new();
    match raw.get("order") {
        None | Some(Value::Null) => {}
        Some(Value::Array(keys)) => {
            for key in keys {
                match key.as_str().map(str::trim) {
                    Some(key) if is_feature(key) && !order.iter().any(|k| k == key) => {
                        order.push(key.to_string())
                    }
                    Some(key) if is_feature(key) => {
                        leave_out(format!("recipe order {key}"), "it is in the order twice")
                    }
                    _ => leave_out(format!("recipe order {key}"), "no feature has this key"),
                }
            }
        }
        Some(_) => leave_out("recipe order".to_string(), "it is not a list of keys"),
    }

    let lead = match raw.get("lead") {
        None | Some(Value::Null) => None,
        Some(value) => match value.as_str().map(str::trim) {
            Some(key) if is_feature(key) => Some(key.to_string()),
            _ => {
                leave_out(format!("recipe lead {value}"), "no feature has this key");
                None
            }
        },
    };

    let mut home = BTreeMap::new();
    match raw.get("home") {
        None | Some(Value::Null) => {}
        Some(Value::Object(entries)) => {
            for (function, key) in crate::json_order::entries(entries) {
                let what = format!("recipe home {function}");
                let Some(id) = resolve(function) else {
                    leave_out(what, "no function of the project has this id");
                    continue;
                };
                match key.as_str().map(str::trim) {
                    Some(key) if covers(key, &id) => {
                        home.insert(id, key.to_string());
                    }
                    Some(key) if is_feature(key) => {
                        leave_out(what, "that feature does not cover this function")
                    }
                    _ => leave_out(what, "no feature has this key"),
                }
            }
        }
        Some(_) => leave_out(
            "recipe home".to_string(),
            "it is not a map of function ids to keys",
        ),
    }

    let mut show: Vec<String> = Vec::new();
    match raw.get("show") {
        None | Some(Value::Null) => {}
        Some(Value::Array(ids)) => {
            for raw_id in ids {
                let what = format!("recipe show {}", raw_id.as_str().unwrap_or("?"));
                let Some(id) = raw_id.as_str().and_then(resolve) else {
                    leave_out(what, "no function of the project has this id");
                    continue;
                };
                if !features.iter().any(|(key, _, _)| covers(key, &id)) {
                    leave_out(what, "no feature covers this function");
                } else if show.contains(&id) {
                    leave_out(what, "it is listed twice");
                } else if show.len() >= SHOW_LIMIT {
                    leave_out(what, "at most 6 functions are shown this way");
                } else {
                    show.push(id);
                }
            }
        }
        Some(_) => leave_out("recipe show".to_string(), "it is not a list of ids"),
    }

    let ways = match raw.get("ways") {
        None | Some(Value::Null) => Ways::Off,
        Some(value) => match value.as_str().and_then(Ways::from_name) {
            Some(ways) => ways,
            None => {
                leave_out(
                    format!("recipe ways {value}"),
                    "it is \"off\" or \"lines\"; off is used",
                );
                Ways::Off
            }
        },
    };

    let mut recipe = finish_recipe(arrangement, order, lead, home, show, features);
    recipe.ways = ways;
    (recipe, dropped, false)
}

// ---------------------------------------------------------------------------
// Finding the JSON in what an agent printed
// ---------------------------------------------------------------------------

/// The JSON object an agent answered with, the one that has `key`. Agents
/// print it in many ways: inside their own JSON (`result` for Claude Code,
/// `response` for Gemini CLI), as JSON lines (Amp, Codex), in a Markdown
/// code fence, or with sentences around it. `Err` says why none was found.
pub(crate) fn find_answer(text: &str, key: &str) -> Result<Map<String, Value>, String> {
    if text.len() > ANSWER_LIMIT {
        return Err(format!(
            "it has {} bytes; an answer has at most {ANSWER_LIMIT}",
            text.len()
        ));
    }
    let text = unwrap_agent_output(text, key);
    // Inside a code fence first, then the whole text.
    let fenced = fence_inside(&text);
    let mut first_error = None;
    for candidate in fenced.iter().map(String::as_str).chain([text.as_str()]) {
        match first_object_with(candidate, key) {
            Ok(object) => return Ok(object),
            Err(reason) => {
                first_error.get_or_insert(reason);
            }
        }
    }
    Err(first_error.unwrap_or_else(|| "it holds no JSON object".to_string()))
}

/// The text of the answer inside an agent's own JSON wrapper or its JSON
/// lines; the text itself when it has neither.
fn unwrap_agent_output(text: &str, key: &str) -> String {
    let trimmed = text.trim();
    if let Ok(Value::Object(object)) = serde_json::from_str::<Value>(trimmed) {
        if !object.contains_key(key) {
            for field in ["result", "response"] {
                if let Some(Value::String(inner)) = object.get(field) {
                    return inner.clone();
                }
            }
        }
        return trimmed.to_string();
    }
    let lines: Vec<&str> = trimmed
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect();
    let json_lines = lines.len() >= 2
        && lines[0].starts_with('{')
        && serde_json::from_str::<Value>(lines[0]).is_ok();
    if json_lines {
        for line in lines.iter().rev() {
            if let Ok(value) = serde_json::from_str::<Value>(line) {
                if let Some(message) = final_message(&value) {
                    return message.to_string();
                }
            }
        }
    }
    trimmed.to_string()
}

/// The text of a final message among JSON lines, if `value` is one.
fn final_message(value: &Value) -> Option<&str> {
    // Amp and Claude Code's stream: {"type":"result","result":"..."}.
    if value["type"] == "result" {
        if let Some(text) = value["result"].as_str() {
            return Some(text);
        }
    }
    // Codex: {"type":"item.completed","item":{"type":"agent_message","text":"..."}}.
    if value["item"]["type"] == "agent_message" {
        if let Some(text) = value["item"]["text"].as_str() {
            return Some(text);
        }
    }
    // Older Codex: {"msg":{"type":"agent_message","message":"..."}}.
    if value["msg"]["type"] == "agent_message" {
        return value["msg"]["message"].as_str();
    }
    None
}

/// The text inside the first Markdown code fence, if there is one.
fn fence_inside(text: &str) -> Option<String> {
    let start = text.find("```")?;
    let after = &text[start + 3..];
    // The rest of the fence's line is its language: ```json.
    let body = &after[after.find('\n').map_or(after.len(), |at| at + 1)..];
    let end = body.find("```").unwrap_or(body.len());
    Some(body[..end].to_string())
}

/// The first top-level JSON object in `text` that has `key`. Braces inside
/// strings do not count, so sentences with braces around the answer do
/// not break it.
fn first_object_with(text: &str, key: &str) -> Result<Map<String, Value>, String> {
    let quoted = format!("\"{key}\"");
    let mut broken: Option<String> = None;
    let mut at = 0;
    let mut tried = 0;
    while let Some(offset) = text[at..].find('{') {
        let start = at + offset;
        tried += 1;
        if tried > STARTS_TRIED {
            break;
        }
        let Some(end) = balanced_end(text.as_bytes(), start) else {
            if broken.is_none() && text[start..].contains(&quoted) {
                broken = Some(
                    "its JSON ends before its last closing brace; the answer may be cut off"
                        .to_string(),
                );
            }
            at = start + 1;
            continue;
        };
        let piece = &text[start..=end];
        match serde_json::from_str::<Value>(piece) {
            Ok(Value::Object(object)) if object.contains_key(key) => return Ok(object),
            // Another whole object: skip over it, so only top-level ones count.
            Ok(_) => at = end + 1,
            Err(error) => {
                if broken.is_none() && piece.contains(&quoted) {
                    broken = Some(format!("it is not valid JSON: {error}"));
                }
                at = start + 1;
            }
        }
    }
    Err(broken.unwrap_or_else(|| {
        if text.contains('{') {
            format!("it holds no JSON object with \"{key}\"")
        } else {
            "it holds no JSON object".to_string()
        }
    }))
}

/// Where the object that starts at `start` (a `{`) ends, counting braces
/// outside of strings. `None` when it never closes.
fn balanced_end(bytes: &[u8], start: usize) -> Option<usize> {
    let mut depth = 0usize;
    let mut in_string = false;
    let mut escaped = false;
    for (offset, &byte) in bytes[start..].iter().enumerate() {
        if in_string {
            if escaped {
                escaped = false;
            } else if byte == b'\\' {
                escaped = true;
            } else if byte == b'"' {
                in_string = false;
            }
            continue;
        }
        match byte {
            b'"' => in_string = true,
            b'{' => depth += 1,
            b'}' => {
                depth -= 1;
                if depth == 0 {
                    return Some(start + offset);
                }
            }
            _ => {}
        }
    }
    None
}

// ---------------------------------------------------------------------------
// Cleaning the agent's words
// ---------------------------------------------------------------------------

/// One plain line from an agent's text: terminal escape codes and other
/// control signs removed, Markdown marks removed, whitespace collapsed, a
/// period after a single sentence removed, and the first letter small
/// unless the first word is a code name (`code_names`, or a word that
/// looks like code).
pub(crate) fn clean_text(raw: &str, code_names: &HashSet<&str>) -> String {
    let text = strip_controls(raw);
    let text: Vec<String> = text.lines().map(strip_markdown_line).collect();
    let mut text = text
        .join(" ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let one_sentence = [". ", "! ", "? "].iter().all(|end| !text.contains(end));
    if one_sentence && text.ends_with('.') && !text.ends_with("..") {
        text.pop();
    }
    let first = text.split(' ').next().unwrap_or("");
    let bare = first.trim_end_matches([',', ';', ':']);
    let looks_like_code = code_names.contains(bare)
        || bare.contains([
            '_', '(', ')', '.', '#', '/', '<', '>', '[', ']', '{', '}', '=',
        ])
        || bare.chars().skip(1).any(char::is_uppercase)
        || bare.chars().any(|c| c.is_ascii_digit());
    if !looks_like_code {
        let mut chars = text.chars();
        if let Some(c) = chars.next() {
            text = c.to_lowercase().chain(chars).collect();
        }
    }
    text
}

/// `text` without terminal escape codes (`ESC [ ... m`, `ESC ] ... BEL`),
/// without signs that change the direction of text or are invisible, and
/// with every other control sign but the line break turned into a space.
pub fn strip_controls(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\u{1b}' => match chars.next() {
                // A control sequence ends with a sign from `@` to `~`.
                Some('[') => {
                    for c in chars.by_ref() {
                        if ('@'..='~').contains(&c) {
                            break;
                        }
                    }
                }
                // An operating system command ends with BEL or ESC \.
                Some(']') | Some('P') | Some('_') | Some('^') => {
                    while let Some(c) = chars.next() {
                        if c == '\u{7}' {
                            break;
                        }
                        if c == '\u{1b}' {
                            if chars.peek() == Some(&'\\') {
                                chars.next();
                            }
                            break;
                        }
                    }
                }
                _ => {}
            },
            '\u{9b}' => {
                for c in chars.by_ref() {
                    if ('@'..='~').contains(&c) {
                        break;
                    }
                }
            }
            '\n' => out.push('\n'),
            '\u{200b}'..='\u{200f}'
            | '\u{202a}'..='\u{202e}'
            | '\u{2060}'..='\u{2069}'
            | '\u{feff}' => {}
            c if c.is_control() => out.push(' '),
            c => out.push(c),
        }
    }
    out
}

/// One line without Markdown marks: headings, quotes, list marks, bold,
/// italics, code marks, strike-through, and links (their text is kept).
fn strip_markdown_line(line: &str) -> String {
    let mut line = line.trim_start();
    line = line.trim_start_matches('#');
    line = line.trim_start_matches('>');
    line = line.trim_start();
    for mark in ["- ", "* ", "+ "] {
        if let Some(rest) = line.strip_prefix(mark) {
            line = rest;
            break;
        }
    }
    // [text](address) -> text
    let mut out = String::with_capacity(line.len());
    let mut rest = line;
    while let Some(open) = rest.find('[') {
        let after = &rest[open + 1..];
        let link = after.find("](").and_then(|close| {
            let target = &after[close + 2..];
            target.find(')').map(|end| (close, close + 2 + end + 1))
        });
        match link {
            Some((close, end)) => {
                out.push_str(&rest[..open]);
                out.push_str(&after[..close]);
                rest = &after[end..];
            }
            None => {
                out.push_str(&rest[..=open]);
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out.replace("**", "")
        .replace("__", "")
        .replace("~~", "")
        .replace(['*', '`'], "")
}

/// `text` cut to `limit` characters.
fn cut(text: &str, limit: usize) -> String {
    match text.char_indices().nth(limit) {
        Some((end, _)) => format!("{}…", &text[..end]),
        None => text.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names() -> HashSet<&'static str> {
        HashSet::from(["Store", "createScan"])
    }

    #[test]
    fn the_answer_is_found_inside_chatter_with_braces() {
        let text = "Sure {here} it is: {\"note\": 1} and then\n\
                    {\"summary\": \"a } and { in a string\", \"features\": []}\n\
                    Hope that helps {:}";
        let object = find_answer(text, "features").unwrap();
        assert_eq!(object["summary"], "a } and { in a string");
        // An object nested inside another one is not the answer.
        let nested = "{\"data\": {\"features\": []}}";
        assert!(find_answer(nested, "features").is_err());
    }

    #[test]
    fn the_answer_is_found_in_a_fence_and_in_the_wrappers_of_agents() {
        let inner = "Here:\n```json\n{\"features\": [1]}\n```\nDone.";
        assert_eq!(find_answer(inner, "features").unwrap()["features"][0], 1);
        let claude =
            serde_json::json!({"type": "result", "result": inner, "usage": {}}).to_string();
        assert_eq!(find_answer(&claude, "features").unwrap()["features"][0], 1);
        let gemini = serde_json::json!({"response": inner, "stats": {}}).to_string();
        assert_eq!(find_answer(&gemini, "features").unwrap()["features"][0], 1);
        let amp = format!(
            "{}\n{}\n{}\n",
            serde_json::json!({"type": "system", "subtype": "init"}),
            serde_json::json!({"type": "assistant", "message": {"content": "{\"features\": [0]}"}}),
            serde_json::json!({"type": "result", "result": inner}),
        );
        assert_eq!(find_answer(&amp, "features").unwrap()["features"][0], 1);
        let codex = format!(
            "{}\n{}\n{}\n",
            serde_json::json!({"type": "thread.started"}),
            serde_json::json!({"type": "item.completed", "item": {"type": "agent_message", "text": inner}}),
            serde_json::json!({"type": "turn.completed", "usage": {"input_tokens": 10}}),
        );
        assert_eq!(find_answer(&codex, "features").unwrap()["features"][0], 1);
    }

    #[test]
    fn broken_and_missing_json_say_why() {
        let cut_off = "{\"summary\": \"x\", \"features\": [{\"name\": \"uploading";
        assert!(find_answer(cut_off, "features")
            .unwrap_err()
            .contains("cut off"));
        let invalid = "{\"features\": [1,, 2]}";
        assert!(find_answer(invalid, "features")
            .unwrap_err()
            .contains("not valid JSON"));
        assert_eq!(
            find_answer("I found no features.", "features").unwrap_err(),
            "it holds no JSON object"
        );
        let huge = "x".repeat(ANSWER_LIMIT + 1);
        assert!(find_answer(&huge, "features")
            .unwrap_err()
            .contains("bytes"));
        // Thousands of braces before the answer give up quickly.
        let braces = format!("{}{{\"features\": []}}", "{".repeat(100_000));
        assert!(find_answer(&braces, "features").is_err());
    }

    #[test]
    fn escape_codes_and_invisible_signs_are_removed() {
        let raw = "\u{1b}[31mUploading\u{1b}[0m a \u{1b}]0;title\u{7}video\u{7}\u{202e} now\u{200b}\t\u{0}ok";
        assert_eq!(clean_text(raw, &names()), "uploading a video now ok");
        assert_eq!(clean_text("\u{9b}2Jgone", &names()), "gone");
    }

    #[test]
    fn markdown_marks_and_the_last_period_go() {
        let names = names();
        assert_eq!(
            clean_text("**Uploads** a `video` to [the server](http://x).", &names),
            "uploads a video to the server"
        );
        assert_eq!(
            clean_text("# Looking at\n- past scans", &names),
            "looking at past scans"
        );
        // Two sentences keep their periods.
        assert_eq!(
            clean_text("It saves. It loads.", &names),
            "it saves. It loads."
        );
        assert_eq!(clean_text("It waits...", &names), "it waits...");
        // A code name keeps its capital letter; snake_case keeps its marks.
        assert_eq!(
            clean_text("Store keeps items.", &names),
            "Store keeps items"
        );
        assert_eq!(clean_text("FastAPI answers", &names), "FastAPI answers");
        assert_eq!(
            clean_text("create_scan makes one", &names),
            "create_scan makes one"
        );
        assert_eq!(clean_text("   ", &names), "");
    }

    #[test]
    fn keys_are_made_from_names() {
        assert_eq!(key_from_name("Uploading a video!"), "uploading-a-video");
        assert_eq!(
            key_from_name("  looking   at -- past_scans "),
            "looking-at-past-scans"
        );
        assert_eq!(key_from_name("!!!"), "feature");
        assert_eq!(key_from_name("ändern der Größe"), "ändern-der-größe");
    }

    #[test]
    fn names_are_short_and_not_code() {
        assert!(check_name("uploading a video").is_ok());
        assert!(check_name("").is_err());
        assert!(check_name("one two three four five six").is_err());
        assert!(check_name(&"x".repeat(NAME_LIMIT + 1)).is_err());
        for name in ["src/api.ts", "api.ts", "api#start"] {
            assert!(check_name(name).is_err(), "{name}");
        }
    }

    #[test]
    fn addresses_are_normalized() {
        for raw in [
            "/scans/{scan_id}/video",
            "/scans/:id/video/",
            "http://localhost:8000/scans/${id}/video?x=1",
            "/scans/12/video",
            "*/scans/*/video",
        ] {
            assert_eq!(normalize_path(raw), "/scans/*/video", "{raw}");
        }
        assert_eq!(normalize_path("/"), "/");
        assert_eq!(normalize_path("*"), "/*");
    }

    #[test]
    fn a_recipe_is_always_complete() {
        let a = vec!["f1".to_string(), "shared".to_string()];
        let b = vec!["f2".to_string(), "shared".to_string()];
        let features: Vec<(&str, &[String], usize)> = vec![("a", &a, 0), ("b", &b, 2)];
        let resolve = |id: &str| Some(id.to_string());

        // Missing: the default, with more requests first.
        let (recipe, dropped, default_used) = check_recipe(None, &features, &resolve);
        assert!(default_used && dropped.is_empty());
        assert_eq!(recipe.order, ["b", "a"]);
        assert_eq!(recipe.lead, "b");
        assert_eq!(recipe.home["shared"], "b");

        // Wrong values are dropped one by one; the rest is used.
        let raw = serde_json::json!({
            "arrangement": "spiral",
            "order": ["a", "nope", "a", 7],
            "lead": "nope",
            "home": {"shared": "a", "f1": "b", "ghost": "a"},
            "show": ["f1", "f1", "unknown"],
            "colors": {"a": "red"}
        });
        let (recipe, dropped, default_used) = check_recipe(Some(&raw), &features, &resolve);
        assert!(!default_used);
        assert_eq!(recipe.arrangement, Arrangement::Strips);
        assert_eq!(recipe.order, ["a", "b"]);
        assert_eq!(recipe.lead, "a");
        assert_eq!(recipe.home.len(), 1);
        assert_eq!(recipe.home["shared"], "a");
        assert_eq!(recipe.show, ["f1"]);
        assert_eq!(dropped.len(), 10, "{dropped:#?}");

        // Not an object at all: the default.
        let (recipe, dropped, default_used) =
            check_recipe(Some(&serde_json::json!("strips")), &features, &resolve);
        assert!(default_used);
        assert_eq!(dropped.len(), 1);
        assert_eq!(recipe.order, ["b", "a"]);
    }

    #[test]
    fn ways_are_off_or_lines() {
        let a = vec!["f1".to_string()];
        let features: Vec<(&str, &[String], usize)> = vec![("a", &a, 0)];
        let resolve = |id: &str| Some(id.to_string());
        let check = |ways: Value| {
            let raw = serde_json::json!({ "ways": ways });
            let (recipe, dropped, _) = check_recipe(Some(&raw), &features, &resolve);
            (recipe.ways, dropped.len())
        };
        assert_eq!(check(serde_json::json!("lines")), (Ways::Lines, 0));
        assert_eq!(check(serde_json::json!("off")), (Ways::Off, 0));
        assert_eq!(check(serde_json::json!("everywhere")), (Ways::Off, 1));
        assert_eq!(check(serde_json::json!(true)), (Ways::Off, 1));
        assert_eq!(check(Value::Null), (Ways::Off, 0));
    }
}
