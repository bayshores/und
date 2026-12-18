//! Data types stored in `.und/graph.db` and returned by the explain engine.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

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

    pub(super) fn from_str(text: &str) -> Option<Arrangement> {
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

/// Who handed in an answer, for the words of the next step in
/// `hand_in_text`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Asker {
    /// An agent through `und mcp`: the next step names its tools.
    Mcp,
    /// A person at the command line: the next step names `und explain`.
    CommandLine,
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
