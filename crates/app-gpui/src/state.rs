//! Unified per-window project state, camera controls, navigation history, and
//! persisted per-repo preferences (first-visit Story vs repeat-visit Map, last
//! viewed district, and last selected file).

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
#[cfg(not(test))]
use std::sync::OnceLock;
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use und_core::explain::ChangeExplanation;
use und_core::impact::Impact;
use und_core::layout_territory::TerritoryCard;
use und_core::overview::Overview;
use und_core::rehearse::Question;
use und_core::view::{GraphIndex, ROOT_VIEW};

use crate::views::search_modal::FindResults;

/// The four core navigation pillars of the desktop application.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ActiveTab {
    Map,
    Story,
    Quiz,
    Changes,
}

impl ActiveTab {
    pub const ALL: [Self; 4] = [Self::Map, Self::Story, Self::Quiz, Self::Changes];

    pub fn label(self) -> &'static str {
        match self {
            Self::Map => "map",
            Self::Story => "story",
            Self::Quiz => "quiz",
            Self::Changes => "changes",
        }
    }

    /// Its words on its tab: a button, so sentence case.
    pub fn title(self) -> &'static str {
        match self {
            Self::Map => "Map",
            Self::Story => "Story",
            Self::Quiz => "Quiz",
            Self::Changes => "Changes",
        }
    }

    pub fn from_cli_arg(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "map" => Some(Self::Map),
            "story" => Some(Self::Story),
            "quiz" => Some(Self::Quiz),
            "changes" => Some(Self::Changes),
            _ => None,
        }
    }
}

/// Whether the Territory Map shows plain-English roles or raw file names first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LabelMode {
    #[default]
    PlainEnglish,
    FileNames,
}

/// Pan and zoom camera transform for the Territory Map canvas.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CameraState {
    pub zoom: f32,
    pub pan_x: f32,
    pub pan_y: f32,
}

impl Default for CameraState {
    fn default() -> Self {
        Self {
            zoom: 1.0,
            pan_x: 0.0,
            pan_y: 0.0,
        }
    }
}

impl CameraState {
    pub const MIN_ZOOM: f32 = 0.55;
    pub const MAX_ZOOM: f32 = 2.0;

    pub fn zoom_in(&mut self) {
        self.set_zoom(self.zoom + 0.15);
    }

    pub fn zoom_out(&mut self) {
        self.set_zoom(self.zoom - 0.15);
    }

    pub fn set_zoom(&mut self, zoom: f32) {
        self.zoom = zoom.clamp(Self::MIN_ZOOM, Self::MAX_ZOOM);
    }

    /// Zooms by a share, as a pinch asks: 0.1 is 10% nearer.
    pub fn zoom_by(&mut self, step: f32) {
        self.set_zoom(self.zoom * (1.0 + step));
    }

    pub fn pan_by(&mut self, dx: f32, dy: f32) {
        self.pan_x = (self.pan_x + dx).clamp(-1600.0, 1600.0);
        self.pan_y = (self.pan_y + dy).clamp(-1600.0, 1600.0);
    }

    pub fn reset_fit(&mut self) {
        self.zoom = 1.0;
        self.pan_x = 0.0;
        self.pan_y = 0.0;
    }

    pub fn zoom_percent(self) -> u32 {
        (self.zoom * 100.0).round() as u32
    }
}

/// Number of questions requested per active-recall Quiz round.
pub const QUIZ_ROUND_SIZE: usize = 5;

/// Outcome recorded for one question slot in a Quiz round. The number is
/// the choice that was picked last.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QuizQuestionOutcome {
    /// Right at the first try. Only this one counts in the score.
    Correct(usize),
    /// Right at the second try, after one wrong pick: answered with help.
    SecondTry(usize),
    Wrong(usize),
    Skipped,
}

/// Where a question is after a wrong first pick, until it has an outcome.
/// The number is the choice that was wrong.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QuizSecondTry {
    /// The person is asked: "Try again" or "Show the answer".
    Offered(usize),
    /// The person chose "Try again": the wrong choice is left out.
    Trying(usize),
}

impl QuizSecondTry {
    /// The choice that was wrong at the first try.
    pub fn wrong_choice(self) -> usize {
        match self {
            Self::Offered(choice) | Self::Trying(choice) => choice,
        }
    }
}

/// Persisted active-recall Quiz session stored inside `ProjectState` so
/// switching tabs (`Quiz -> Map -> Quiz` or `Quiz -> Changes -> Quiz`)
/// never resets current question, score, or answered state.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct QuizSessionSlot {
    pub initialized: bool,
    pub active: bool,
    pub finished: bool,
    pub seed: u64,
    pub questions: Vec<Question>,
    pub question_index: usize,
    pub total_questions: usize,
    pub outcomes: Vec<Option<QuizQuestionOutcome>>,
    pub subject_id: Option<String>,
    pub choice_ids: Vec<String>,
    pub answered_id: Option<String>,
    pub correct_id: Option<String>,
    pub wrong_id: Option<String>,
    /// The questions that were right at the first try.
    pub score: usize,
    /// Set after a wrong first pick in the Quiz tab, while the question
    /// asked now has no outcome yet.
    pub second_try: Option<QuizSecondTry>,
}

impl QuizSessionSlot {
    /// Ensures a Quiz round has been generated for this project without
    /// discarding progress if a session already exists.
    #[allow(dead_code)]
    pub fn ensure_started(&mut self, index: &GraphIndex, root: &Path) {
        self.ensure_started_with_explained(index, root, None);
    }

    /// Ensures a Quiz round has been generated, blending concept/flow/impact
    /// questions from `explained` when available.
    pub fn ensure_started_with_explained(
        &mut self,
        index: &GraphIndex,
        root: &Path,
        explained: Option<&und_core::explain::Explained>,
    ) {
        if self.initialized {
            return;
        }
        let seed = if self.seed == 0 { 1 } else { self.seed };
        self.start_with_seed_and_explained(index, root, seed, explained);
    }

    /// Starts a fresh round with the next deterministic seed.
    #[allow(dead_code)]
    pub fn restart_fresh(&mut self, index: &GraphIndex, root: &Path) {
        self.restart_fresh_with_explained(index, root, None);
    }

    /// Starts a fresh concept-aware round with the next deterministic seed.
    pub fn restart_fresh_with_explained(
        &mut self,
        index: &GraphIndex,
        root: &Path,
        explained: Option<&und_core::explain::Explained>,
    ) {
        let next_seed = self.seed.wrapping_add(1).max(1);
        self.start_with_seed_and_explained(index, root, next_seed, explained);
    }

    /// Generates a new Quiz round using `rehearse_distinct_files` (4 distinct
    /// file choices per question, tautology-filtered), prioritizing questions
    /// whose subject and choices are directly clickable on the same Territory Map.
    #[allow(dead_code)]
    pub fn start_with_seed(&mut self, index: &GraphIndex, root: &Path, seed: u64) {
        self.start_with_seed_and_explained(index, root, seed, None);
    }

    /// Generates a new concept-aware Quiz round using
    /// `rehearse_distinct_files_with_explained`, blending explained feature/stage/impact
    /// questions with exact code-map questions while preserving 4 distinct file choices.
    pub fn start_with_seed_and_explained(
        &mut self,
        index: &GraphIndex,
        root: &Path,
        seed: u64,
        explained: Option<&und_core::explain::Explained>,
    ) {
        let read = |rel: &str| fs::read_to_string(root.join(rel)).ok();
        let pool = index.rehearse_distinct_files_with_explained(
            explained,
            QUIZ_ROUND_SIZE * 8,
            seed,
            &read,
        );
        let selected = prioritize_on_map_questions(index, pool, QUIZ_ROUND_SIZE);
        self.load_questions(index, seed, selected);
    }

    /// Loads pre-generated questions into the session (also used by unit tests).
    pub fn load_questions(&mut self, index: &GraphIndex, seed: u64, questions: Vec<Question>) {
        self.initialized = true;
        self.seed = seed;
        self.total_questions = questions.len();
        self.outcomes = vec![None; questions.len()];
        self.questions = questions;
        self.question_index = 0;
        self.score = 0;
        self.second_try = None;
        self.finished = false;
        self.active = !self.questions.is_empty();
        self.sync_overlay_fields(index);
    }

    pub fn current_question(&self) -> Option<&Question> {
        if self.finished {
            return None;
        }
        self.questions.get(self.question_index)
    }

    pub fn current_outcome(&self) -> Option<QuizQuestionOutcome> {
        self.outcomes.get(self.question_index).copied().flatten()
    }

    pub fn is_current_answered(&self) -> bool {
        matches!(
            self.current_outcome(),
            Some(
                QuizQuestionOutcome::Correct(_)
                    | QuizQuestionOutcome::SecondTry(_)
                    | QuizQuestionOutcome::Wrong(_)
            )
        )
    }

    /// Whether the answer given last to the current question is the right
    /// one, at the first or at the second try.
    pub fn is_current_correct(&self) -> Option<bool> {
        match self.current_outcome() {
            Some(QuizQuestionOutcome::Correct(_) | QuizQuestionOutcome::SecondTry(_)) => Some(true),
            Some(QuizQuestionOutcome::Wrong(_)) => Some(false),
            _ => None,
        }
    }

    /// How many questions of this round were right only at the second try.
    pub fn second_try_count(&self) -> usize {
        self.outcomes
            .iter()
            .filter(|outcome| matches!(outcome, Some(QuizQuestionOutcome::SecondTry(_))))
            .count()
    }

    /// Picks `choice_idx` for the current question, with a second try: the
    /// way the Quiz tab answers.
    ///
    /// A wrong first pick does not end the question. It offers the choice
    /// between "Try again" (`try_again`) and "Show the answer"
    /// (`show_answer`). A pick of another choice then is the second try, and
    /// it ends the question: right gives `SecondTry`, wrong gives `Wrong`.
    /// Returns `true` if the pick changed something.
    pub fn pick_choice(&mut self, index: &GraphIndex, choice_idx: usize) -> bool {
        let picked = self.pick_choice_quietly(index, choice_idx);
        crate::sound::play(if picked {
            crate::sound::Moment::Press
        } else {
            crate::sound::Moment::Cannot
        });
        picked
    }

    fn pick_choice_quietly(&mut self, index: &GraphIndex, choice_idx: usize) -> bool {
        let Some(second_try) = self.second_try else {
            let Some(question) = self.current_question() else {
                return false;
            };
            let first_is_wrong = choice_idx < question.choices.len()
                && choice_idx != question.answer
                // With two choices, leaving out the wrong one would give
                // the answer away.
                && question.choices.len() > 2;
            if self.is_current_answered() || !first_is_wrong {
                return self.answer_choice(index, choice_idx);
            }
            self.second_try = Some(QuizSecondTry::Offered(choice_idx));
            self.sync_overlay_fields(index);
            return true;
        };
        let Some(question) = self.current_question() else {
            return false;
        };
        if choice_idx >= question.choices.len() || choice_idx == second_try.wrong_choice() {
            return false;
        }
        let outcome = if choice_idx == question.answer {
            QuizQuestionOutcome::SecondTry(choice_idx)
        } else {
            QuizQuestionOutcome::Wrong(choice_idx)
        };
        self.outcomes[self.question_index] = Some(outcome);
        self.second_try = None;
        self.sync_overlay_fields(index);
        true
    }

    /// "Try again" after a wrong first pick: the choices are shown again
    /// without the wrong one. Returns `true` if that changed something.
    pub fn try_again(&mut self) -> bool {
        match self.second_try {
            Some(QuizSecondTry::Offered(wrong)) => {
                self.second_try = Some(QuizSecondTry::Trying(wrong));
                crate::sound::play(crate::sound::Moment::Press);
                true
            }
            _ => false,
        }
    }

    /// "Show the answer" after a wrong first pick: the question is counted
    /// as wrong. Returns `true` if that changed something.
    pub fn show_answer(&mut self, index: &GraphIndex) -> bool {
        let Some(second_try) = self.second_try.take() else {
            return false;
        };
        self.outcomes[self.question_index] =
            Some(QuizQuestionOutcome::Wrong(second_try.wrong_choice()));
        self.sync_overlay_fields(index);
        true
    }

    /// Submits `choice_idx` (`0..choices.len()`) for the current question,
    /// with one try only: the way a catch-up answers. The Quiz tab uses
    /// `pick_choice`.
    /// Returns `true` if a new answer was recorded.
    pub fn answer_choice(&mut self, index: &GraphIndex, choice_idx: usize) -> bool {
        if self.finished || self.is_current_answered() || self.second_try.is_some() {
            return false;
        }
        let Some(question) = self.questions.get(self.question_index) else {
            return false;
        };
        if choice_idx >= question.choices.len() {
            return false;
        }
        let is_right = choice_idx == question.answer;
        if is_right {
            self.score += 1;
            self.outcomes[self.question_index] = Some(QuizQuestionOutcome::Correct(choice_idx));
        } else {
            self.outcomes[self.question_index] = Some(QuizQuestionOutcome::Wrong(choice_idx));
        }
        self.sync_overlay_fields(index);
        true
    }

    /// Advances to the next question or finishes the round after the final question.
    pub fn next_question(&mut self, index: &GraphIndex) {
        if self.questions.is_empty() || self.finished {
            return;
        }
        self.second_try = None;
        if self.question_index + 1 >= self.questions.len() {
            self.finished = true;
            crate::sound::play(crate::sound::Moment::WalkDone);
        } else {
            self.question_index += 1;
            crate::sound::play(crate::sound::Moment::WalkStep);
        }
        self.sync_overlay_fields(index);
    }

    /// Skips the current unanswered question and moves forward.
    pub fn skip_question(&mut self, index: &GraphIndex) {
        if self.questions.is_empty() || self.finished {
            return;
        }
        if self.outcomes[self.question_index].is_none() {
            // Skipped after a wrong first pick: that pick stays the answer.
            self.outcomes[self.question_index] = Some(match self.second_try {
                Some(second_try) => QuizQuestionOutcome::Wrong(second_try.wrong_choice()),
                None => QuizQuestionOutcome::Skipped,
            });
        }
        self.next_question(index);
    }

    /// Recomputes `subject_id`, `choice_ids`, `answered_id`, `correct_id`, and `wrong_id`
    /// from the current question.
    pub fn sync_overlay_fields(&mut self, index: &GraphIndex) {
        let Some(question) = self.current_question().cloned() else {
            self.subject_id = None;
            self.choice_ids.clear();
            self.answered_id = None;
            self.correct_id = None;
            self.wrong_id = None;
            return;
        };

        // `defined_in` asks which file holds a symbol, so highlighting the
        // symbol's file as a focus card would give away the answer.
        self.subject_id = if question.kind == "defined_in" {
            None
        } else {
            resolve_node_file_id(index, &question.node)
        };
        self.choice_ids = question
            .choices
            .iter()
            .filter_map(|c| {
                c.file
                    .clone()
                    .or_else(|| resolve_node_file_id(index, &c.id))
            })
            .collect();

        match self.current_outcome() {
            Some(QuizQuestionOutcome::Correct(picked) | QuizQuestionOutcome::SecondTry(picked)) => {
                let picked_file = question.choices.get(picked).and_then(|c| {
                    c.file
                        .clone()
                        .or_else(|| resolve_node_file_id(index, &c.id))
                });
                self.answered_id = picked_file.clone();
                self.correct_id = picked_file;
                self.wrong_id = None;
            }
            Some(QuizQuestionOutcome::Wrong(picked)) => {
                let picked_file = question.choices.get(picked).and_then(|c| {
                    c.file
                        .clone()
                        .or_else(|| resolve_node_file_id(index, &c.id))
                });
                let right_file = question.choices.get(question.answer).and_then(|c| {
                    c.file
                        .clone()
                        .or_else(|| resolve_node_file_id(index, &c.id))
                });
                self.answered_id = picked_file.clone();
                self.correct_id = right_file;
                self.wrong_id = picked_file;
            }
            _ => {
                // Not answered yet. After a wrong first pick, that pick is
                // marked as wrong and the right choice is not given away.
                self.answered_id = None;
                self.correct_id = None;
                self.wrong_id = self.second_try.and_then(|second_try| {
                    let choice = question.choices.get(second_try.wrong_choice())?;
                    choice
                        .file
                        .clone()
                        .or_else(|| resolve_node_file_id(index, &choice.id))
                });
            }
        }
    }
}

/// Resolves a graph node ID (file or symbol) to its containing file node ID.
pub fn resolve_node_file_id(index: &GraphIndex, node_id: &str) -> Option<String> {
    if let Some(idx) = index.node_index(node_id) {
        if let Some(file_idx) = index.file_of(idx) {
            return Some(index.nodes()[file_idx].id.clone());
        }
        return Some(index.nodes()[idx].id.clone());
    }
    node_id.split_once('#').map(|(file, _)| file.to_string())
}

/// Scores candidate Quiz questions so questions whose subject, right answer, and
/// clickable choices appear together on a rich 4-shelf Territory Map come first.
fn prioritize_on_map_questions(
    index: &GraphIndex,
    pool: Vec<Question>,
    limit: usize,
) -> Vec<Question> {
    use std::collections::{HashMap, HashSet};
    use und_core::layout_territory::build_territory;

    #[derive(PartialEq, Eq, PartialOrd, Ord)]
    struct QuestionRank {
        both_on_map: bool,
        rich_district: bool,
        visible_choices: usize,
        compact_district: bool,
    }

    let mut view_cards_cache: HashMap<String, HashSet<String>> = HashMap::new();
    let mut scored: Vec<(QuestionRank, usize, Question)> = pool
        .into_iter()
        .enumerate()
        .map(|(orig_idx, q)| {
            let cards = view_cards_cache.entry(q.view.clone()).or_insert_with(|| {
                build_territory(index, &q.view, None)
                    .map(|scene| {
                        scene
                            .shelves
                            .into_iter()
                            .flat_map(|s| s.cards.into_iter().map(|c| c.id))
                            .collect()
                    })
                    .unwrap_or_default()
            });
            let subject_file = (q.kind != "defined_in")
                .then(|| resolve_node_file_id(index, &q.node))
                .flatten();
            let right_file = q.choices.get(q.answer).and_then(|c| {
                c.file
                    .clone()
                    .or_else(|| resolve_node_file_id(index, &c.id))
            });
            let subject_on_map = subject_file
                .as_deref()
                .is_some_and(|id| cards.contains(id) && right_file.as_deref() != Some(id));
            let right_on_map = right_file.as_deref().is_some_and(|id| cards.contains(id));
            let visible_choices = q
                .choices
                .iter()
                .filter(|c| {
                    c.file
                        .as_deref()
                        .or_else(|| index.node_index(&c.id).map(|_| c.id.as_str()))
                        .is_some_and(|id| cards.contains(id))
                })
                .count();
            let rank = QuestionRank {
                both_on_map: subject_on_map && right_on_map,
                rich_district: cards.len() >= 5,
                visible_choices,
                compact_district: cards.len() >= 5 && cards.len() <= 14,
            };
            (rank, orig_idx, q)
        })
        .collect();

    scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    scored.into_iter().take(limit).map(|(_, _, q)| q).collect()
}

/// One selectable Git comparison point shown in the `Change commit` picker.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitCommitOption {
    pub rev: String,
    pub label: String,
    pub subject: String,
}

/// Persisted Changes tab state inside `ProjectState` so switching tabs never
/// discards the active Git diff comparison or selected changed file.
#[derive(Debug, Clone)]
pub struct ChangesStateSlot {
    pub since: String,
    pub loading: bool,
    pub loaded: bool,
    pub impact: Option<Impact>,
    pub diff_hash: Option<String>,
    pub explanation: Option<ChangeExplanation>,
    pub error: Option<String>,
    pub selected_file: Option<String>,
    pub commit_picker_open: bool,
    pub recent_commits: Vec<GitCommitOption>,
    pub copied_notice: Option<String>,
}

impl Default for ChangesStateSlot {
    fn default() -> Self {
        Self {
            since: "HEAD".to_string(),
            loading: false,
            loaded: false,
            impact: None,
            diff_hash: None,
            explanation: None,
            error: None,
            selected_file: None,
            commit_picker_open: false,
            recent_commits: Vec::new(),
            copied_notice: None,
        }
    }
}

impl ChangesStateSlot {
    /// Takes new facts about the changes. The file that was opened stays
    /// opened if it is still changed.
    pub fn apply_impact(&mut self, impact: Impact, recent_commits: Vec<GitCommitOption>) {
        let keep_existing = self
            .selected_file
            .as_ref()
            .is_some_and(|sel| impact.changed.iter().any(|file| &file.path == sel));
        if !keep_existing {
            // The panel shows the list of all changes until one is picked.
            self.selected_file = None;
        }
        self.since = impact.since.clone();
        self.impact = Some(impact);
        self.recent_commits = recent_commits;
        self.error = None;
        self.loading = false;
        self.loaded = true;
    }

    pub fn apply_error(&mut self, message: String) {
        self.impact = None;
        self.diff_hash = None;
        self.explanation = None;
        self.selected_file = None;
        self.error = Some(message);
        self.loading = false;
        self.loaded = true;
    }
}

/// Saved per-repository state remembered between app launches.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RepoPreference {
    pub visited: bool,
    #[serde(default)]
    pub last_view_id: Option<String>,
    #[serde(default)]
    pub last_selected_file_id: Option<String>,
    #[serde(default)]
    pub label_mode: LabelMode,
    /// The folder blocks that were open on the Stack, the outer one
    /// first. Empty at the top of the project.
    #[serde(default)]
    pub last_stack_folders: Vec<String>,
}

impl Default for RepoPreference {
    fn default() -> Self {
        Self {
            visited: true,
            last_view_id: None,
            last_selected_file_id: None,
            label_mode: LabelMode::PlainEnglish,
            last_stack_folders: Vec::new(),
        }
    }
}

type SerializeFn = Box<dyn FnOnce() -> Option<String> + Send>;

struct PendingWrites {
    pending: BTreeMap<PathBuf, SerializeFn>,
    enqueued_gen: u64,
    flushed_gen: u64,
    dirty_since: Option<Instant>,
    force_flush: bool,
}

/// Latest-wins debounced background file writer for small JSON preference
/// files (`repos.json`, `settings.json`). Keeps UI-thread updates completely
/// non-blocking while coalescing rapid bursts into a single atomic disk write.
pub(crate) struct DebouncedWriter {
    state: Arc<(Mutex<PendingWrites>, Condvar)>,
}

impl DebouncedWriter {
    pub(crate) fn new(name: &'static str, debounce: Duration) -> Self {
        let state = Arc::new((
            Mutex::new(PendingWrites {
                pending: BTreeMap::new(),
                enqueued_gen: 0,
                flushed_gen: 0,
                dirty_since: None,
                force_flush: false,
            }),
            Condvar::new(),
        ));
        let worker_state = Arc::clone(&state);
        let _ = std::thread::Builder::new()
            .name(name.into())
            .spawn(move || Self::worker_loop(worker_state, debounce));
        Self { state }
    }

    /// Enqueues a latest-wins write for `path`. Serialization runs off the UI
    /// thread on the background writer thread.
    pub(crate) fn enqueue(
        &self,
        path: PathBuf,
        serialize: impl FnOnce() -> Option<String> + Send + 'static,
    ) {
        let (lock, cvar) = &*self.state;
        let mut guard = lock.lock().unwrap_or_else(|e| e.into_inner());
        guard.pending.insert(path, Box::new(serialize));
        guard.enqueued_gen = guard.enqueued_gen.wrapping_add(1);
        guard.dirty_since = Some(Instant::now());
        cvar.notify_all();
    }

    /// Blocks until every currently queued write has been flushed to disk.
    #[cfg(test)]
    pub(crate) fn flush(&self) {
        let (lock, cvar) = &*self.state;
        let mut guard = lock.lock().unwrap_or_else(|e| e.into_inner());
        let target = guard.enqueued_gen;
        if guard.flushed_gen >= target && guard.pending.is_empty() {
            return;
        }
        guard.force_flush = true;
        cvar.notify_all();
        while guard.flushed_gen < target || !guard.pending.is_empty() {
            guard = cvar.wait(guard).unwrap_or_else(|e| e.into_inner());
        }
    }

    fn worker_loop(state: Arc<(Mutex<PendingWrites>, Condvar)>, debounce: Duration) {
        let (lock, cvar) = &*state;
        loop {
            let (batch, target_gen) = {
                let mut guard = lock.lock().unwrap_or_else(|e| e.into_inner());
                while guard.pending.is_empty() {
                    guard.force_flush = false;
                    guard = cvar.wait(guard).unwrap_or_else(|e| e.into_inner());
                }
                while !guard.force_flush && debounce > Duration::ZERO {
                    let Some(since) = guard.dirty_since else {
                        break;
                    };
                    let elapsed = since.elapsed();
                    if elapsed >= debounce {
                        break;
                    }
                    let wait = debounce - elapsed;
                    let (next, _) = cvar
                        .wait_timeout(guard, wait)
                        .unwrap_or_else(|e| e.into_inner());
                    guard = next;
                }
                let batch = std::mem::take(&mut guard.pending);
                let target_gen = guard.enqueued_gen;
                guard.dirty_since = None;
                guard.force_flush = false;
                (batch, target_gen)
            };

            for (path, serialize) in batch {
                if let Some(body) = serialize() {
                    let _ = write_file_atomic(&path, &body);
                }
            }

            let mut guard = lock.lock().unwrap_or_else(|e| e.into_inner());
            if target_gen > guard.flushed_gen {
                guard.flushed_gen = target_gen;
            }
            cvar.notify_all();
        }
    }
}

static ATOMIC_TMP_SEQ: AtomicUsize = AtomicUsize::new(0);

/// Writes `body` to `path` via a sibling temporary file + rename so readers
/// never observe a half-written JSON file.
pub(crate) fn write_file_atomic(path: &Path, body: &str) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .with_context(|| format!("couldn't create {}", parent.display()))?;
    }
    let seq = ATOMIC_TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp = path.with_extension(format!("json.tmp.{}.{seq}", std::process::id()));
    if fs::write(&tmp, body).is_ok() {
        if fs::rename(&tmp, path).is_ok() {
            return Ok(());
        }
        let _ = fs::remove_file(&tmp);
    }
    fs::write(path, body).with_context(|| format!("couldn't write {}", path.display()))?;
    Ok(())
}

/// In-memory copy of `repos.json` keyed by its resolved config path so UI
/// interactions never re-read `repos.json` from disk.
static REPO_PREFS_CACHE: Mutex<Option<(PathBuf, RepoPreferencesStore)>> = Mutex::new(None);

#[cfg(not(test))]
fn repo_prefs_writer() -> &'static DebouncedWriter {
    static WRITER: OnceLock<DebouncedWriter> = OnceLock::new();
    WRITER.get_or_init(|| DebouncedWriter::new("und-repos-writer", Duration::from_millis(40)))
}

/// Collection of per-repo visit preferences stored in `repos.json` in the
/// app's config folder (see [`crate::config::folder`]).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RepoPreferencesStore {
    #[serde(default)]
    pub repos: BTreeMap<String, RepoPreference>,
}

impl RepoPreferencesStore {
    pub fn default_path() -> Option<PathBuf> {
        crate::config::folder().map(|dir| dir.join("repos.json"))
    }

    pub fn load() -> Self {
        let Some(path) = Self::default_path() else {
            return Self::default();
        };
        if let Ok(guard) = REPO_PREFS_CACHE.lock() {
            if let Some((cached_path, store)) = guard.as_ref() {
                if *cached_path == path {
                    return store.clone();
                }
            }
        }
        let loaded = Self::load_from(&path).unwrap_or_default();
        if let Ok(mut guard) = REPO_PREFS_CACHE.lock() {
            *guard = Some((path, loaded.clone()));
        }
        loaded
    }

    pub fn load_from(path: &Path) -> Result<Self> {
        let raw = fs::read_to_string(path)
            .with_context(|| format!("couldn't read {}", path.display()))?;
        let parsed = serde_json::from_str(&raw)
            .with_context(|| format!("{} isn't valid JSON", path.display()))?;
        Ok(parsed)
    }

    #[allow(dead_code)]
    pub fn save(&self) -> Result<()> {
        let Some(path) = Self::default_path() else {
            return Ok(());
        };
        if let Ok(mut guard) = REPO_PREFS_CACHE.lock() {
            *guard = Some((path.clone(), self.clone()));
        }
        self.save_to(&path)
    }

    /// Updates the in-memory cache immediately and schedules a debounced
    /// off-UI-thread write to `repos.json` (synchronous in `#[cfg(test)]` so
    /// tests observing `TestConfigFolder` stay deterministic).
    pub fn save_background(&self) {
        let Some(path) = Self::default_path() else {
            return;
        };
        if let Ok(mut guard) = REPO_PREFS_CACHE.lock() {
            *guard = Some((path.clone(), self.clone()));
        }
        self.save_to_background(path);
    }

    fn save_to_background(&self, path: PathBuf) {
        #[cfg(test)]
        {
            let _ = self.save_to(&path);
        }
        #[cfg(not(test))]
        {
            let snapshot = self.clone();
            repo_prefs_writer().enqueue(path, move || serde_json::to_string_pretty(&snapshot).ok());
        }
    }

    pub fn save_to(&self, path: &Path) -> Result<()> {
        let body = serde_json::to_string_pretty(self)?;
        write_file_atomic(path, &body)
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub fn get(&self, root: &Path) -> Option<&RepoPreference> {
        self.repos.get(&repo_key(root))
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub fn upsert(&mut self, root: &Path, pref: RepoPreference) {
        self.upsert_key(repo_key(root), pref);
    }

    fn upsert_key(&mut self, key: String, pref: RepoPreference) {
        self.repos.insert(key, pref);
    }
}

fn repo_key(root: &Path) -> String {
    root.canonicalize()
        .unwrap_or_else(|_| root.to_path_buf())
        .to_string_lossy()
        .into_owned()
}

/// Optional launch overrides applied when opening a project from CLI arguments.
#[derive(Debug, Clone, Default)]
pub struct LaunchOverrides {
    pub initial_tab: Option<ActiveTab>,
    pub initial_view: Option<String>,
    pub initial_select: Option<String>,
}

/// Complete live state for an open project inside one GPUI window.
pub struct ProjectState {
    pub root: PathBuf,
    /// Cached canonicalized key for `repos.json`, computed once on open so
    /// `persist_preference` never calls `fs::canonicalize` on the UI thread.
    repo_key: String,
    pub name: String,
    pub index: Arc<GraphIndex>,
    pub overview: Overview,
    #[allow(dead_code)]
    pub node_count: usize,
    #[allow(dead_code)]
    pub edge_count: usize,
    pub elapsed_ms: u128,
    pub active_tab: ActiveTab,
    pub active_view_id: String,
    pub history: Vec<String>,
    pub history_index: usize,
    pub selected_file_id: Option<String>,
    /// The folder blocks that are open on the Stack, the outer one first.
    /// The Stack owns the open folders; this copy is what gets saved.
    pub stack_folders: Vec<String>,
    pub hovered_proof_target_id: Option<String>,
    pub label_mode: LabelMode,
    pub camera: CameraState,
    pub search_open: bool,
    pub search_query: String,
    pub search_selected_idx: usize,
    /// The files found for `search_query`, kept until it changes.
    pub search_results: FindResults,
    pub quiz: QuizSessionSlot,
    pub changes: ChangesStateSlot,
    pub notice_message: Option<String>,
    /// Someone else (or another folder) made the project's `.und/graph.db`
    /// (`Store::is_mine` is false).
    pub foreign: bool,
    /// The person's own map copied from another folder (`Store::made_for_folder`);
    /// `foreign` is set too.
    pub from_folder: Option<String>,
    /// This project's map lives in und's private cache folder because `.und`
    /// (or the project folder) cannot be written (`Store::is_in_cache`).
    pub cached_map: bool,
    /// One-time plain-English notice shown once per read-only cached map
    /// (`und_core::trust::CACHED_MAP_NOTICE`), cleared when dismissed.
    pub cache_notice: Option<String>,
    #[allow(dead_code)]
    pub is_first_visit: bool,
}

impl ProjectState {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        root: PathBuf,
        name: String,
        index: Arc<GraphIndex>,
        overview: Overview,
        node_count: usize,
        edge_count: usize,
        elapsed_ms: u128,
        prefs_store: &mut RepoPreferencesStore,
        overrides: &LaunchOverrides,
    ) -> Self {
        let key = repo_key(&root);
        let saved = prefs_store.repos.get(&key).cloned();
        let is_first_visit = saved.as_ref().is_none_or(|p| !p.visited);

        let default_view = default_territory_view(&index, &overview);
        let mut active_view_id = saved
            .as_ref()
            .and_then(|p| p.last_view_id.clone())
            .filter(|id| index.view(id).is_some())
            .unwrap_or(default_view);
        let mut selected_file_id = saved
            .as_ref()
            .and_then(|p| p.last_selected_file_id.clone())
            .filter(|id| index.node_index(id).is_some());
        let label_mode = saved
            .as_ref()
            .map(|p| p.label_mode)
            .unwrap_or(LabelMode::PlainEnglish);
        // Whether these folders still exist is checked by the Stack
        // (`StackState::reopen`), which knows how the building is cut.
        let stack_folders = saved
            .as_ref()
            .map(|p| p.last_stack_folders.clone())
            .unwrap_or_default();

        let mut active_tab = if is_first_visit {
            ActiveTab::Story
        } else {
            ActiveTab::Map
        };

        if let Some(view) = overrides.initial_view.as_deref() {
            if index.view(view).is_some() {
                active_view_id = view.to_string();
            }
        }
        if let Some(select) = overrides.initial_select.as_deref() {
            if let Some(resolved) = resolve_file_query(&index, select) {
                if let Some(home) = index.home_view(&resolved) {
                    active_view_id = home;
                }
                selected_file_id = Some(resolved);
                active_tab = ActiveTab::Map;
            }
        }
        if let Some(tab) = overrides.initial_tab {
            active_tab = tab;
        }

        // Persist visit record off the UI thread so subsequent launches open straight on Map.
        prefs_store.upsert_key(
            key.clone(),
            RepoPreference {
                visited: true,
                last_view_id: Some(active_view_id.clone()),
                last_selected_file_id: selected_file_id.clone(),
                label_mode,
                last_stack_folders: stack_folders.clone(),
            },
        );
        prefs_store.save_background();

        Self {
            root,
            repo_key: key,
            name,
            index,
            overview,
            node_count,
            edge_count,
            elapsed_ms,
            active_tab,
            active_view_id: active_view_id.clone(),
            history: vec![active_view_id],
            history_index: 0,
            selected_file_id,
            stack_folders,
            hovered_proof_target_id: None,
            label_mode,
            camera: CameraState::default(),
            search_open: false,
            search_query: String::new(),
            search_selected_idx: 0,
            search_results: FindResults::default(),
            quiz: QuizSessionSlot::default(),
            changes: ChangesStateSlot::default(),
            notice_message: None,
            foreign: false,
            from_folder: None,
            cached_map: false,
            cache_notice: None,
            is_first_visit,
        }
    }

    /// What is saved about this project for the next time it is opened.
    fn preference(&self) -> RepoPreference {
        RepoPreference {
            visited: true,
            last_view_id: Some(self.active_view_id.clone()),
            last_selected_file_id: self.selected_file_id.clone(),
            label_mode: self.label_mode,
            last_stack_folders: self.stack_folders.clone(),
        }
    }

    /// Saves the current view, selection, label mode and the open Stack
    /// folders in memory and schedules an off-UI-thread write to `repos.json`.
    pub fn persist_preference(&self) {
        let Some(path) = RepoPreferencesStore::default_path() else {
            return;
        };
        let pref = self.preference();
        let key = self.repo_key.clone();
        let snapshot = {
            let mut guard = REPO_PREFS_CACHE
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let store = match guard.as_mut() {
                Some((cached_path, store)) if *cached_path == path => store,
                _ => {
                    let loaded = RepoPreferencesStore::load_from(&path).unwrap_or_default();
                    *guard = Some((path.clone(), loaded));
                    &mut guard.as_mut().expect("just inserted").1
                }
            };
            store.upsert_key(key, pref);
            store.clone()
        };
        snapshot.save_to_background(path);
    }

    /// Remembers which folders are open on the Stack, the outer one
    /// first. Saved only when they changed.
    pub fn set_stack_folders(&mut self, folders: Vec<String>) {
        if self.stack_folders != folders {
            self.stack_folders = folders;
            self.persist_preference();
        }
    }

    pub fn set_tab(&mut self, tab: ActiveTab) {
        self.active_tab = tab;
        self.hovered_proof_target_id = None;
    }

    pub fn set_label_mode(&mut self, mode: LabelMode) {
        self.label_mode = mode;
        self.persist_preference();
    }

    pub fn can_go_back(&self) -> bool {
        self.history_index > 0
    }

    pub fn can_go_forward(&self) -> bool {
        self.history_index + 1 < self.history.len()
    }

    pub fn go_back(&mut self) -> bool {
        if !self.can_go_back() {
            return false;
        }
        self.history_index -= 1;
        self.active_view_id = self.history[self.history_index].clone();
        self.hovered_proof_target_id = None;
        self.camera.reset_fit();
        self.persist_preference();
        true
    }

    pub fn go_forward(&mut self) -> bool {
        if !self.can_go_forward() {
            return false;
        }
        self.history_index += 1;
        self.active_view_id = self.history[self.history_index].clone();
        self.hovered_proof_target_id = None;
        self.camera.reset_fit();
        self.persist_preference();
        true
    }

    /// Switches to `view_id`, pushing onto browser-style history when changed.
    pub fn navigate_to_view(&mut self, view_id: String, select_file: Option<String>) {
        if self.index.view(&view_id).is_none() {
            return;
        }
        if self.active_view_id != view_id {
            self.history.truncate(self.history_index + 1);
            self.history.push(view_id.clone());
            self.history_index = self.history.len() - 1;
            self.active_view_id = view_id;
            self.camera.reset_fit();
        }
        self.selected_file_id = select_file;
        self.hovered_proof_target_id = None;
        self.active_tab = ActiveTab::Map;
        self.persist_preference();
    }

    /// Jumps directly to `target_id` inside its exact home view, even when
    /// crossing into another part of the project (never falling back to root).
    pub fn jump_to_file(&mut self, target_id: &str) {
        let resolved_id = if let Some(idx) = self.index.node_index(target_id) {
            if let Some(file_idx) = self.index.file_of(idx) {
                self.index.nodes()[file_idx].id.clone()
            } else {
                target_id.to_string()
            }
        } else {
            return;
        };

        let target_view = self
            .index
            .home_view(&resolved_id)
            .filter(|v| v != ROOT_VIEW || self.index.parts().is_empty())
            .unwrap_or_else(|| self.active_view_id.clone());

        self.navigate_to_view(target_view, Some(resolved_id));
    }

    /// Handles clicking a card on the Territory Map: folder/group cards drill
    /// down into their sub-view, while file cards open inline Code Proof.
    pub fn activate_card(&mut self, card: &TerritoryCard) {
        if let Some(next_view) = &card.opens {
            if next_view != &self.active_view_id && self.index.view(next_view).is_some() {
                self.navigate_to_view(next_view.clone(), None);
                return;
            }
        }
        if self.index.node_index(&card.id).is_some() {
            self.selected_file_id = Some(card.id.clone());
            self.hovered_proof_target_id = None;
            self.persist_preference();
        }
    }

    /// Selects the file with this graph id, wherever it was clicked.
    pub fn select_file(&mut self, file_id: &str) {
        if self.index.node_index(file_id).is_some() {
            self.selected_file_id = Some(file_id.to_string());
            self.hovered_proof_target_id = None;
            self.persist_preference();
        }
    }

    pub fn clear_selection(&mut self) {
        if self.selected_file_id.is_some() || self.hovered_proof_target_id.is_some() {
            self.selected_file_id = None;
            self.hovered_proof_target_id = None;
            self.persist_preference();
        }
    }

    /// Returns the active folder path shown beneath the repo name in the titlebar.
    pub fn active_folder_display(&self) -> String {
        self.folder_display_for_view(&self.active_view_id)
    }

    /// Returns the folder path corresponding to a specific Territory `view_id`.
    pub fn folder_display_for_view(&self, view_id: &str) -> String {
        if let Some(part) = self.part_for_view(view_id) {
            let folder = part.folder.trim_end_matches('/');
            if !folder.is_empty() {
                return folder.to_string();
            }
        }
        if let Some(file_id) = self
            .quiz
            .subject_id
            .as_deref()
            .or(self.quiz.correct_id.as_deref())
            .or(self.selected_file_id.as_deref())
        {
            if let Some((dir, _)) = file_id.rsplit_once('/') {
                return dir.to_string();
            }
        }
        self.root
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("project")
            .to_string()
    }

    /// Returns the `OverviewPart` represented by `view_id`, if any.
    pub fn part_for_view(&self, view_id: &str) -> Option<&und_core::overview::OverviewPart> {
        let base_layer = view_id
            .split_once('|')
            .map(|(head, _)| head)
            .unwrap_or(view_id);
        self.overview.parts.iter().find(|p| p.id == base_layer)
    }
}

/// Picks the best initial Territory district view for a scanned repository.
///
/// Prefers the first program part with at least 2 files so beginners land
/// immediately inside a rich 4-shelf Territory view with peeking neighbors.
fn default_territory_view(index: &GraphIndex, overview: &Overview) -> String {
    if let Some(part) = overview
        .parts
        .iter()
        .find(|p| p.program && p.code_files >= 2 && index.view(&p.id).is_some())
    {
        return part.id.clone();
    }
    if let Some(part) = overview
        .parts
        .iter()
        .find(|p| p.files > 0 && index.view(&p.id).is_some())
    {
        return part.id.clone();
    }
    ROOT_VIEW.to_string()
}

/// Resolves an exact node ID or suffix match (such as `RehearsePanel.tsx`) for CLI `--select`.
fn resolve_file_query(index: &GraphIndex, query: &str) -> Option<String> {
    if index.node_index(query).is_some() {
        return Some(query.to_string());
    }
    let lower = query.to_ascii_lowercase();
    index
        .nodes()
        .iter()
        .find(|n| {
            n.id.to_ascii_lowercase().ends_with(&lower) || n.name.to_ascii_lowercase() == lower
        })
        .map(|n| n.id.clone())
}

/// A saved summary of a recent project, in the app's words. Lists saved
/// before the app got its own words hold the command line's sentence
/// ("It holds a web app made with React."). Making that text again would
/// mean loading each project, so the old sentence is turned into the new
/// one here. Any other text is returned as it is.
pub fn summary_in_the_apps_voice(saved: &str) -> String {
    // The sentence for a project with no code, as `Overview::summary_in`
    // writes it in `Voice::Written`.
    const NO_CODE: &str = "It holds no code that und reads, only documents and settings.";
    if saved == NO_CODE {
        return "there's no code here that und can read, only documents and settings".to_string();
    }
    match saved
        .strip_prefix("It holds ")
        .and_then(|rest| rest.strip_suffix('.'))
    {
        Some(parts) if !parts.is_empty() => format!("it has {parts}"),
        _ => saved.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::TestConfigFolder;
    use und_core::extract::extract;
    use und_core::lang::{classify, FileClass};
    use und_core::resolve::{build_graph, ProjectFile};

    fn sample_index() -> Arc<GraphIndex> {
        let sources = [
            ("ui/src/main.tsx", "import { App } from './App';\nApp();\n"),
            (
                "ui/src/App.tsx",
                "import { Quiz } from './Quiz';\nexport function App() { return <Quiz />; }\n",
            ),
            (
                "ui/src/Quiz.tsx",
                "import { load } from './api';\nexport function Quiz() { load(); return null; }\n",
            ),
            ("ui/src/api.ts", "export function load() { return 1; }\n"),
        ];
        let files: Vec<ProjectFile> = sources
            .iter()
            .map(|(path, src)| {
                let class = classify(path).unwrap();
                let facts = match class {
                    FileClass::Code(_, g) => Some(extract(g, src).unwrap()),
                    _ => None,
                };
                ProjectFile {
                    path: path.to_string(),
                    class,
                    facts,
                    loc: Some(src.lines().count() as u32),
                }
            })
            .collect();
        let graph = build_graph(Path::new("/tmp/sample-und-state"), &files).graph;
        Arc::new(GraphIndex::new(graph))
    }

    #[test]
    fn an_old_saved_summary_is_shown_in_the_apps_voice() {
        assert_eq!(
            summary_in_the_apps_voice("It holds a web app made with React."),
            "it has a web app made with React"
        );
        assert_eq!(
            summary_in_the_apps_voice(
                "It holds a web app made with React, a server made with FastAPI and a library."
            ),
            "it has a web app made with React, a server made with FastAPI and a library"
        );
        assert_eq!(
            summary_in_the_apps_voice(
                "It holds no code that und reads, only documents and settings."
            ),
            "there's no code here that und can read, only documents and settings"
        );
        // A summary that is in the app's words already, or is some other
        // text, stays as it is.
        for text in ["it has a library", "A shop for books.", ""] {
            assert_eq!(summary_in_the_apps_voice(text), text);
        }
    }

    #[test]
    fn the_old_summary_becomes_the_text_the_app_makes_now() {
        // The conversion must give what `summary_in(Voice::Spoken)` writes.
        let index = sample_index();
        assert_eq!(
            summary_in_the_apps_voice(&index.overview().summary),
            index.summary_in(und_core::voice::Voice::Spoken)
        );
    }

    #[test]
    fn first_visit_opens_story_and_repeat_visit_opens_map() {
        let _config = TestConfigFolder::new();
        let index = sample_index();
        let overview = index.overview();
        let root = PathBuf::from("/tmp/sample-und-state");
        let mut store = RepoPreferencesStore::default();

        let first = ProjectState::new(
            root.clone(),
            "sample".to_string(),
            Arc::clone(&index),
            overview.clone(),
            index.node_count(),
            index.edge_count(),
            12,
            &mut store,
            &LaunchOverrides::default(),
        );
        assert!(first.is_first_visit);
        assert_eq!(first.active_tab, ActiveTab::Story);

        let second = ProjectState::new(
            root,
            "sample".to_string(),
            index,
            overview,
            4,
            3,
            10,
            &mut store,
            &LaunchOverrides::default(),
        );
        assert!(!second.is_first_visit);
        assert_eq!(second.active_tab, ActiveTab::Map);
    }

    #[test]
    fn camera_clamps_zoom_and_resets_cleanly() {
        let mut cam = CameraState::default();
        assert_eq!(cam.zoom_percent(), 100);
        for _ in 0..20 {
            cam.zoom_in();
        }
        assert!((cam.zoom - CameraState::MAX_ZOOM).abs() < 1e-4);
        for _ in 0..20 {
            cam.zoom_out();
        }
        assert!((cam.zoom - CameraState::MIN_ZOOM).abs() < 1e-4);
        cam.pan_by(120.0, -80.0);
        cam.reset_fit();
        assert_eq!(cam, CameraState::default());
    }

    #[test]
    fn jump_to_file_navigates_to_exact_home_view_and_tracks_history() {
        let config = TestConfigFolder::new();
        let index = sample_index();
        let overview = index.overview();
        let mut store = RepoPreferencesStore::default();
        let mut state = ProjectState::new(
            PathBuf::from("/tmp/sample-und-nav"),
            "sample".to_string(),
            index,
            overview,
            4,
            3,
            10,
            &mut store,
            &LaunchOverrides {
                initial_tab: Some(ActiveTab::Map),
                ..LaunchOverrides::default()
            },
        );
        state.jump_to_file("ui/src/Quiz.tsx");
        assert_eq!(state.selected_file_id.as_deref(), Some("ui/src/Quiz.tsx"));
        assert_eq!(state.active_tab, ActiveTab::Map);
        assert_ne!(state.active_view_id, ROOT_VIEW);
        // The visit was saved in the test's own folder, not the real one.
        let saved = RepoPreferencesStore::load_from(&config.path().join("repos.json"))
            .expect("repos.json in the test folder");
        assert_eq!(
            saved
                .get(Path::new("/tmp/sample-und-nav"))
                .and_then(|pref| pref.last_selected_file_id.as_deref()),
            Some("ui/src/Quiz.tsx")
        );
    }

    #[test]
    fn repo_preferences_round_trip_on_disk() {
        let dir = std::env::temp_dir().join(format!("und-repo-prefs-{}", std::process::id()));
        let file = dir.join("repos.json");
        let mut store = RepoPreferencesStore::default();
        store.upsert(
            Path::new("/tmp/my-app"),
            RepoPreference {
                visited: true,
                last_view_id: Some("layer:web".to_string()),
                last_selected_file_id: Some("ui/src/App.tsx".to_string()),
                label_mode: LabelMode::FileNames,
                last_stack_folders: vec!["ui/".to_string(), "ui/src/".to_string()],
            },
        );
        store.save_to(&file).expect("save repo preferences");
        let loaded = RepoPreferencesStore::load_from(&file).expect("load repo preferences");
        assert_eq!(loaded, store);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn debounced_writer_coalesces_and_flushes_off_ui_thread() {
        let dir = std::env::temp_dir().join(format!("und-debounced-{}", std::process::id()));
        let file = dir.join("repos.json");
        let writer = DebouncedWriter::new("test-repos-writer", Duration::from_millis(20));
        for i in 0..8 {
            writer.enqueue(file.clone(), move || Some(format!(r#"{{"v":{i}}}"#)));
        }
        writer.flush();
        let written = fs::read_to_string(&file).expect("flushed file");
        assert_eq!(written, r#"{"v":7}"#);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_open_stack_folders_are_saved_and_read_with_the_project() {
        let _config = TestConfigFolder::new();
        let index = sample_index();
        let root = PathBuf::from("/tmp/sample-und-stack-folders");
        let folders = vec!["ui/".to_string(), "ui/src/".to_string()];
        let mut store = RepoPreferencesStore::default();
        store.upsert(
            &root,
            RepoPreference {
                last_stack_folders: folders.clone(),
                ..RepoPreference::default()
            },
        );
        let state = ProjectState::new(
            root.clone(),
            "sample".to_string(),
            Arc::clone(&index),
            index.overview(),
            4,
            3,
            10,
            &mut store,
            &LaunchOverrides::default(),
        );
        assert_eq!(state.stack_folders, folders);
        assert_eq!(state.preference().last_stack_folders, folders);
        // Opening the project wrote its record again: the folders are kept.
        assert_eq!(store.get(&root).unwrap().last_stack_folders, folders);
    }

    #[test]
    fn a_record_saved_before_the_stack_folders_existed_still_loads() {
        let dir = std::env::temp_dir().join(format!("und-old-prefs-{}", std::process::id()));
        let file = dir.join("repos.json");
        fs::create_dir_all(&dir).expect("temp folder");
        fs::write(
            &file,
            r#"{"repos":{"/tmp/old-app":{"visited":true,"last_view_id":null}}}"#,
        )
        .expect("write old record");
        let loaded = RepoPreferencesStore::load_from(&file).expect("load old record");
        let record = loaded.get(Path::new("/tmp/old-app")).expect("the record");
        assert!(record.last_stack_folders.is_empty());
        let _ = fs::remove_dir_all(&dir);
    }

    fn rich_quiz_index() -> (Arc<GraphIndex>, Vec<(&'static str, &'static str)>) {
        let sources = vec![
            (
                "ui/src/TourPanel.tsx",
                "import { fetchTour } from './api';\nexport function TourPanel() { return fetchTour(); }\n",
            ),
            (
                "ui/src/RehearsePanel.tsx",
                "import { fetchQuiz } from './api';\nexport function RehearsePanel() { return fetchQuiz(); }\n",
            ),
            (
                "ui/src/api.ts",
                "import { cleanText } from './format';\nexport function fetchTour() { return cleanText('t'); }\nexport function fetchQuiz() { return cleanText('q'); }\n",
            ),
            (
                "ui/src/format.ts",
                "export function cleanText(x: string) { return x; }\nexport function trimLabel(x: string) { return x; }\n",
            ),
            (
                "ui/src/theme.ts",
                "export function palette() { return '#fff'; }\n",
            ),
            (
                "ui/src/router.ts",
                "export function navigate() { return '/'; }\n",
            ),
        ];
        let files: Vec<ProjectFile> = sources
            .iter()
            .map(|(path, src)| {
                let class = classify(path).unwrap();
                let facts = match class {
                    FileClass::Code(_, g) => Some(extract(g, src).unwrap()),
                    _ => None,
                };
                ProjectFile {
                    path: path.to_string(),
                    class,
                    facts,
                    loc: Some(src.lines().count() as u32),
                }
            })
            .collect();
        let graph = build_graph(Path::new("/tmp/sample-und-quiz"), &files).graph;
        (Arc::new(GraphIndex::new(graph)), sources)
    }

    #[test]
    fn quiz_session_transitions_scoring_and_distinct_files() {
        use std::collections::BTreeSet;

        let (index, sources) = rich_quiz_index();
        let read = |path: &str| {
            sources
                .iter()
                .find(|(p, _)| *p == path)
                .map(|(_, s)| (*s).to_string())
        };
        let questions = index.rehearse_distinct_files(5, 1, &read);
        assert!(questions.len() >= 2, "expected multiple quiz questions");

        let mut quiz = QuizSessionSlot::default();
        quiz.load_questions(&index, 1, questions);
        assert!(quiz.active);
        assert!(!quiz.finished);
        assert_eq!(quiz.question_index, 0);
        assert_eq!(quiz.score, 0);

        // Verify all choices map to distinct files on the Territory Map.
        let unique_choices: BTreeSet<&str> = quiz.choice_ids.iter().map(String::as_str).collect();
        assert_eq!(unique_choices.len(), quiz.choice_ids.len());

        // Answer question 0 correctly.
        let right_idx = quiz.current_question().unwrap().answer;
        let right_file = quiz.current_question().unwrap().choices[right_idx]
            .file
            .clone()
            .unwrap();
        assert!(quiz.answer_choice(&index, right_idx));
        assert_eq!(quiz.score, 1);
        assert_eq!(quiz.is_current_correct(), Some(true));
        assert_eq!(quiz.correct_id.as_deref(), Some(right_file.as_str()));
        assert_eq!(quiz.wrong_id, None);
        // Answering a second time on the same question is ignored.
        assert!(!quiz.answer_choice(&index, 0));

        // Advance to question 1 and answer incorrectly.
        quiz.next_question(&index);
        assert_eq!(quiz.question_index, 1);
        assert!(!quiz.is_current_answered());
        let q1 = quiz.current_question().unwrap();
        let wrong_idx = (q1.answer + 1) % q1.choices.len();
        assert!(quiz.answer_choice(&index, wrong_idx));
        assert_eq!(quiz.score, 1);
        assert_eq!(quiz.is_current_correct(), Some(false));
        assert!(quiz.correct_id.is_some());
        assert!(quiz.wrong_id.is_some());
        assert_ne!(quiz.correct_id, quiz.wrong_id);

        // Skip remaining questions to reach finished summary state.
        while !quiz.finished {
            quiz.skip_question(&index);
        }
        assert!(quiz.finished);
        assert_eq!(quiz.score, 1);
        assert!(quiz.current_question().is_none());
    }

    /// Three questions about the files of `rich_quiz_index`, each with four
    /// choices. The right answers are B, A and D.
    fn second_try_quiz(index: &GraphIndex) -> QuizSessionSlot {
        use und_core::rehearse::Choice;

        let choice = |path: &str| Choice {
            label: path.to_string(),
            id: path.to_string(),
            file: Some(path.to_string()),
        };
        let question = |answer: usize| Question {
            kind: "imports",
            prompt: "Which file does TourPanel use?".to_string(),
            choices: vec![
                choice("ui/src/api.ts"),
                choice("ui/src/format.ts"),
                choice("ui/src/theme.ts"),
                choice("ui/src/router.ts"),
            ],
            answer,
            explanation: String::new(),
            node: "ui/src/TourPanel.tsx".to_string(),
            view: String::new(),
        };
        let mut quiz = QuizSessionSlot::default();
        quiz.load_questions(index, 1, vec![question(1), question(0), question(3)]);
        quiz
    }

    #[test]
    fn a_wrong_quiz_pick_can_be_tried_again() {
        let (index, _) = rich_quiz_index();
        let mut quiz = second_try_quiz(&index);

        // A wrong first pick does not end the question and does not give
        // the right choice away. The wrong pick is marked on the map.
        assert!(quiz.pick_choice(&index, 2));
        assert_eq!(quiz.second_try, Some(QuizSecondTry::Offered(2)));
        assert!(!quiz.is_current_answered());
        assert_eq!(quiz.is_current_correct(), None);
        assert_eq!(quiz.wrong_id.as_deref(), Some("ui/src/theme.ts"));
        assert_eq!(quiz.correct_id, None);
        assert_eq!(quiz.answered_id, None);

        // "Try again" leaves the wrong choice out: it cannot be picked again.
        assert!(quiz.try_again());
        assert_eq!(quiz.second_try, Some(QuizSecondTry::Trying(2)));
        assert!(!quiz.try_again());
        assert!(!quiz.pick_choice(&index, 2));
        assert!(!quiz.pick_choice(&index, 9));
        // The way a catch-up answers (one try) does not get in between.
        assert!(!quiz.answer_choice(&index, 1));
        assert!(!quiz.is_current_answered());

        // Right at the second try: answered with help, not in the score.
        assert!(quiz.pick_choice(&index, 1));
        assert_eq!(
            quiz.current_outcome(),
            Some(QuizQuestionOutcome::SecondTry(1))
        );
        assert_eq!(quiz.second_try, None);
        assert!(quiz.is_current_answered());
        assert_eq!(quiz.is_current_correct(), Some(true));
        assert_eq!(quiz.score, 0);
        assert_eq!(quiz.second_try_count(), 1);
        assert_eq!(quiz.correct_id.as_deref(), Some("ui/src/format.ts"));
        assert_eq!(quiz.wrong_id, None);
        // The question is over: nothing more can be picked.
        assert!(!quiz.pick_choice(&index, 0));
        assert!(!quiz.try_again());
        assert!(!quiz.show_answer(&index));
    }

    #[test]
    fn show_the_answer_counts_the_question_as_wrong() {
        let (index, _) = rich_quiz_index();
        let mut quiz = second_try_quiz(&index);
        quiz.skip_question(&index);
        assert_eq!(quiz.question_index, 1);

        assert!(quiz.pick_choice(&index, 3));
        assert!(quiz.show_answer(&index));
        assert_eq!(quiz.current_outcome(), Some(QuizQuestionOutcome::Wrong(3)));
        assert_eq!(quiz.second_try, None);
        assert_eq!(quiz.is_current_correct(), Some(false));
        assert_eq!(quiz.correct_id.as_deref(), Some("ui/src/api.ts"));
        assert_eq!(quiz.wrong_id.as_deref(), Some("ui/src/router.ts"));
        assert_eq!(quiz.score, 0);
        assert_eq!(quiz.second_try_count(), 0);
    }

    #[test]
    fn a_second_wrong_pick_ends_the_question_as_wrong() {
        let (index, _) = rich_quiz_index();
        let mut quiz = second_try_quiz(&index);

        // Wrong, then wrong again without pressing "Try again" first: a
        // pick of another choice is the second try.
        assert!(quiz.pick_choice(&index, 0));
        assert!(quiz.pick_choice(&index, 2));
        assert_eq!(quiz.current_outcome(), Some(QuizQuestionOutcome::Wrong(2)));
        assert_eq!(quiz.is_current_correct(), Some(false));
        assert_eq!(quiz.correct_id.as_deref(), Some("ui/src/format.ts"));
        assert_eq!(quiz.wrong_id.as_deref(), Some("ui/src/theme.ts"));

        // The next question starts without a second try in progress.
        quiz.next_question(&index);
        assert_eq!(quiz.second_try, None);
        assert_eq!(quiz.wrong_id, None);

        // Right at the first try: this one counts in the score.
        assert!(quiz.pick_choice(&index, 0));
        assert_eq!(
            quiz.current_outcome(),
            Some(QuizQuestionOutcome::Correct(0))
        );
        assert_eq!(quiz.score, 1);
        assert_eq!(quiz.second_try_count(), 0);

        // Leaving a question after a wrong first pick keeps it as wrong.
        quiz.next_question(&index);
        assert!(quiz.pick_choice(&index, 1));
        quiz.skip_question(&index);
        assert!(quiz.finished);
        assert_eq!(quiz.outcomes[2], Some(QuizQuestionOutcome::Wrong(1)));
        assert_eq!(quiz.second_try, None);
        assert_eq!(quiz.score, 1);
    }

    #[test]
    fn a_question_with_two_choices_has_no_second_try() {
        let (index, _) = rich_quiz_index();
        let mut quiz = second_try_quiz(&index);
        quiz.questions[0].choices.truncate(2);
        // Leaving out the wrong one of two would give the answer away.
        assert!(quiz.pick_choice(&index, 0));
        assert_eq!(quiz.second_try, None);
        assert_eq!(quiz.current_outcome(), Some(QuizQuestionOutcome::Wrong(0)));
    }

    #[test]
    fn quiz_session_persists_across_tab_switches_without_resetting() {
        let _config = TestConfigFolder::new();
        let (index, sources) = rich_quiz_index();
        let overview = index.overview();
        let mut store = RepoPreferencesStore::default();
        let mut state = ProjectState::new(
            PathBuf::from("/tmp/sample-und-quiz-persist"),
            "sample".to_string(),
            Arc::clone(&index),
            overview,
            index.node_count(),
            index.edge_count(),
            8,
            &mut store,
            &LaunchOverrides {
                initial_tab: Some(ActiveTab::Quiz),
                ..LaunchOverrides::default()
            },
        );
        let read = |path: &str| {
            sources
                .iter()
                .find(|(p, _)| *p == path)
                .map(|(_, s)| (*s).to_string())
        };
        let questions = index.rehearse_distinct_files(5, 3, &read);
        state.quiz.load_questions(&index, 3, questions);

        let right_idx = state.quiz.current_question().unwrap().answer;
        assert!(state.quiz.answer_choice(&index, right_idx));
        let expected_correct = state.quiz.correct_id.clone();

        // Switch Quiz -> Changes -> Map -> Quiz and confirm state is untouched.
        state.set_tab(ActiveTab::Changes);
        assert_eq!(state.active_tab, ActiveTab::Changes);
        state.set_tab(ActiveTab::Map);
        assert_eq!(state.active_tab, ActiveTab::Map);
        state.set_tab(ActiveTab::Quiz);
        // ensure_started must NOT reset an already-initialized session.
        state.quiz.ensure_started(&state.index, &state.root);

        assert_eq!(state.quiz.question_index, 0);
        assert_eq!(state.quiz.score, 1);
        assert!(state.quiz.is_current_answered());
        assert_eq!(state.quiz.correct_id, expected_correct);
    }

    #[test]
    fn a_changed_file_is_opened_only_by_the_user_and_stays_open_while_changed() {
        use und_core::impact::{AffectedFile, ChangeStatus, ChangedFile, Symbol};

        let impact = Impact {
            since: "HEAD".to_string(),
            changed: vec![
                ChangedFile {
                    path: "ui/src/cache.ts".to_string(),
                    status: ChangeStatus::Added,
                    layer: None,
                    in_map: true,
                    symbols: Vec::new(),
                    whole_file: true,
                    added_lines: 48,
                    deleted_lines: 0,
                    diff_hunks: Vec::new(),
                },
                ChangedFile {
                    path: "ui/src/api.ts".to_string(),
                    status: ChangeStatus::Modified,
                    layer: None,
                    in_map: true,
                    symbols: vec![Symbol {
                        id: "ui/src/api.ts#fetchDeck".to_string(),
                        name: "fetchDeck".to_string(),
                    }],
                    whole_file: false,
                    added_lines: 24,
                    deleted_lines: 11,
                    diff_hunks: Vec::new(),
                },
            ],
            affected: vec![AffectedFile {
                path: "ui/src/TourPanel.tsx".to_string(),
                layer: None,
                symbols: Vec::new(),
                uses: vec![Symbol {
                    id: "ui/src/api.ts#fetchDeck".to_string(),
                    name: "fetchDeck".to_string(),
                }],
                imports: Vec::new(),
            }],
            tests: vec!["ui/src/api.test.ts".to_string()],
        };

        // New facts open no file: the panel shows the list of all changes.
        let mut changes = ChangesStateSlot::default();
        changes.apply_impact(impact.clone(), Vec::new());
        assert_eq!(changes.selected_file, None);
        assert!(changes.loaded);
        assert!(!changes.loading);

        // A file the user opened stays open after a refresh.
        changes.selected_file = Some("ui/src/api.ts".to_string());
        changes.apply_impact(impact.clone(), Vec::new());
        assert_eq!(changes.selected_file.as_deref(), Some("ui/src/api.ts"));

        // It closes when it is no longer among the changes.
        let mut without = impact;
        without.changed.retain(|file| file.path != "ui/src/api.ts");
        changes.apply_impact(without, Vec::new());
        assert_eq!(changes.selected_file, None);
    }
}
