//! The whole explaining of a project by the user's coding agent, as one
//! job: task A (find the features), then task B for each feature (the way
//! through its code), each answer checked and stored as soon as it comes.
//! The command line runs it (`und explain --run`), and the app will.
//!
//! An update job (`Job::update`) asks again only about features whose
//! files changed, with the update task, one call per feature, through the
//! same workers. It first removes the features whose code is gone, with
//! no agent call. A continue job (`Job::continue_ways`) skips task A and
//! runs task B only for stored features that have no way yet, after a run
//! stopped early. A recipe job (`Job::recipe`) is one call: the person's
//! words turned into a recipe (`recipe_task`). A lesson job (`Job::lesson`) is
//! one call: a walk-through of one source file (`lesson_task`). Only one job
//! runs on a project at a time (`RunLock`), and none on a map someone else made.
//!
//! What a stop means: after it, no new agent starts and the running ones
//! are killed. An answer that was already received in full is still
//! checked and stored, because its tokens are spent. Whatever ends the
//! job (a stop, an agent that changed files, an error of und itself or a
//! panic), every agent is stopped and the run row is finished.

use std::collections::{HashMap, VecDeque};
use std::panic::{catch_unwind, resume_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Mutex};
use std::time::Duration;

use anyhow::Result;

use super::lock::RunLock;
use super::task::{Estimate, STOPS_ASSUMED, STOP_ANSWER_TOKENS};
use super::{
    apply_change, apply_features_in_run, apply_said_recipe_in_run, apply_update_in_run,
    apply_way_in_run, apply_ways_batch_in_run, change_task, features_task, gone_features,
    lesson_task, map_looks_different, pack_way_batches, recipe_task, update_task, way_task,
    ChangeExplanation, Refused, SaidRecipe, Task, MAP_LOOKS_DIFFERENT,
};
use crate::agents::{self, AgentCommand, Limits, RunError, RunOutput};
use crate::enrich::{apply_lesson, Lesson};
use crate::impact::{changed_parts, changes_since, ChangedPart};
use crate::requests::requests_in_store;
use crate::store::{RunOutcome, Store};
use crate::view::GraphIndex;
use crate::{scan, ScanOptions};

/// How long task A may take, and each task B.
pub const FEATURES_TIMEOUT: Duration = Duration::from_secs(5 * 60);
pub const WAY_TIMEOUT: Duration = Duration::from_secs(3 * 60);
/// How long the recipe task may take: it answers with a few words.
pub const RECIPE_TIMEOUT: Duration = Duration::from_secs(2 * 60);
/// How long the file lesson task may take.
pub const LESSON_TIMEOUT: Duration = Duration::from_secs(3 * 60);
/// How long the change explanation task may take.
pub const CHANGE_TIMEOUT: Duration = Duration::from_secs(3 * 60);
/// How many tasks B run at the same time.
pub const WAYS_AT_ONCE: usize = 2;

/// The sentence shown when the agent changed a file of the project.
pub const CHANGED_FILES: &str = "the agent changed files, und threw its answer away";
/// Why a task B that was running when the agent changed files has no way.
pub const STOPPED_FOR_CHANGED_FILES: &str = "und stopped it, because the agent changed files";
/// Why a task B that never started has no way.
const NOT_STARTED_FOR_CHANGED_FILES: &str = "und did not start it, because the agent changed files";
const NOT_STARTED_FOR_STOP: &str = "the run was stopped before it";
/// The sentence shown when another job is asking an agent about the same
/// project.
pub const ALREADY_RUNNING: &str = "und is already asking an agent about this project";

/// How often the stop flag is copied to the running agents.
const WATCH_TICK: Duration = Duration::from_millis(50);

/// What happens during a job, in order, for a progress line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JobEvent {
    /// Task A's answer was checked and stored: the features' keys, in the
    /// order of the picture.
    FeaturesStored(Vec<String>),
    /// An update does not show these features and asks nothing about
    /// them, because none of their functions is in the map now. They stay
    /// stored and come back when their code does. Sent before the first
    /// call, and only when there is one.
    Gone(Vec<String>),
    /// The agent started task B (or the update task) for this feature.
    Reading(String),
    /// The way through this feature was stored, or, in an update job, the
    /// update of this feature.
    WayStored(String),
    /// Task B (or the update task) for this feature stored nothing, and
    /// why, in a sentence.
    WayFailed(String, String),
    /// Tokens used so far, and und's estimate before the job.
    Tokens { used: usize, estimate: usize },
    /// The job ended; the report says how.
    Done(JobReport),
    /// The job ended without features, and why, in a sentence.
    Failed(String),
}

/// How a job ended.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct JobReport {
    /// The `explain_runs` row of the job.
    pub run: i64,
    /// The keys of the stored features, in the order of the picture,
    /// without the ones the person hid (they get no task B). In an update
    /// or continue job: the features asked about.
    pub features: Vec<String>,
    /// The features that got their way (in an update job: their update).
    pub ways: Vec<String>,
    /// The features an update job left out because their code is gone
    /// from the map. Nothing of them was deleted.
    pub gone: Vec<String>,
    /// The features whose task B failed, each with the reason.
    pub failed: Vec<(String, String)>,
    /// How many calls of the agent gave an answer.
    pub calls: usize,
    /// Tokens used, the agent's own count where it reported one.
    pub used: usize,
    /// At least one call answered, and every one reported its own count.
    pub used_exact: bool,
    /// The person stopped the job.
    pub stopped: bool,
    /// An answer showed that the agent changed a file of the project.
    /// The ways stored before that stay.
    pub files_changed: bool,
    /// Why the job ended without features, when it did.
    pub error: Option<String>,
    /// In a recipe job: what the person's words changed, and und's own
    /// sentence about it.
    pub said: Option<Box<SaidRecipe>>,
    /// In a lesson job: the stored lesson for the file, checked against disk.
    pub lesson: Option<Lesson>,
    /// In a change job: the stored summary and per-part sentences for the diff.
    pub change: Option<Box<ChangeExplanation>>,
}

/// What a job asks the agent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Kind {
    /// Task A, then task B for each feature.
    Explain,
    /// Task B only for stored shown features that have no way yet.
    ContinueWays,
    /// The update task for each of these features that is shown and out
    /// of date, or, with `all`, shown (after a change of words).
    Update { keys: Vec<String>, all: bool },
    /// The recipe task for the person's own words.
    Recipe { sentence: String },
    /// The lesson task for one source file.
    Lesson { path: String },
    /// The change explanation task for the current git diff since `since`
    /// (defaulting to `"HEAD"`).
    Change { since: Option<String> },
}

/// One run of the user's agent over a project.
pub struct Job {
    root: PathBuf,
    db: Option<PathBuf>,
    agent: AgentCommand,
    estimate: usize,
    kind: Kind,
    /// How long task A may take.
    pub features_timeout: Duration,
    /// How long each task B may take.
    pub way_timeout: Duration,
    /// How long the recipe task may take.
    pub recipe_timeout: Duration,
    /// How long the file lesson task may take.
    pub lesson_timeout: Duration,
    /// How long the change explanation task may take.
    pub change_timeout: Duration,
    /// A timeout for one feature's task B instead of `way_timeout`, by
    /// key. For tests only, to let one task time out quickly while the
    /// others have plenty of time.
    #[doc(hidden)]
    pub way_timeouts: HashMap<String, Duration>,
    /// Pack multiple features into batched task B calls (default `true`) to
    /// cut repeated agent system-prompt overhead. Setting `false` or setting
    /// per-feature `way_timeouts` runs one call per feature.
    #[doc(hidden)]
    pub batch_ways: bool,
}

/// Which answer the workers get, and so how it is checked and stored.
#[derive(Clone, Copy)]
enum Answer {
    Way,
    Update,
}

/// A worker's message to the job.
enum Message {
    Started(String),
    Answered(String, Result<RunOutput, RunError>),
}

/// A batched-way worker's message to the job.
enum BatchMessage {
    Started(Vec<String>),
    Answered(Vec<String>, Result<RunOutput, RunError>),
}

/// Sets its flags when dropped, so every way out of the receive loop (an
/// error, a panic, the end) stops the running agents and the watcher.
struct StopOnExit<'a>(&'a [&'a AtomicBool]);

impl Drop for StopOnExit<'_> {
    fn drop(&mut self) {
        for flag in self.0 {
            flag.store(true, Ordering::Relaxed);
        }
    }
}

/// Sets `halt` when a worker panics, so the other worker stops too.
struct HaltOnPanic<'a>(&'a AtomicBool);

impl Drop for HaltOnPanic<'_> {
    fn drop(&mut self) {
        if std::thread::panicking() {
            self.0.store(true, Ordering::Relaxed);
        }
    }
}

impl Job {
    /// A job for the project in `root` (its map in `db`, or the default
    /// place), run by `agent`. `estimate` is the token count shown to the
    /// person before (`explain::estimate`).
    pub fn new(root: &Path, db: Option<&Path>, agent: AgentCommand, estimate: usize) -> Job {
        Job {
            root: root.to_path_buf(),
            db: db.map(Path::to_path_buf),
            agent,
            estimate,
            kind: Kind::Explain,
            features_timeout: FEATURES_TIMEOUT,
            way_timeout: WAY_TIMEOUT,
            recipe_timeout: RECIPE_TIMEOUT,
            lesson_timeout: LESSON_TIMEOUT,
            change_timeout: CHANGE_TIMEOUT,
            way_timeouts: HashMap::new(),
            batch_ways: true,
        }
    }

    /// A job that runs task B only for the shown features that have no
    /// stored way yet, in the order of the picture, skipping task A and
    /// every feature that already has a way. `estimate` is
    /// `explain::continue_estimate` for them.
    pub fn continue_ways(
        root: &Path,
        db: Option<&Path>,
        agent: AgentCommand,
        estimate: usize,
    ) -> Job {
        Job {
            kind: Kind::ContinueWays,
            ..Job::new(root, db, agent, estimate)
        }
    }

    /// A job that asks again about the features `keys` that are shown and
    /// out of date, in the order of the picture; the others are skipped.
    /// `estimate` is `explain::update_estimate` for them.
    pub fn update(
        root: &Path,
        db: Option<&Path>,
        agent: AgentCommand,
        keys: Vec<String>,
        estimate: usize,
    ) -> Job {
        Job {
            kind: Kind::Update { keys, all: false },
            ..Job::new(root, db, agent, estimate)
        }
    }

    /// `update` for every one of `keys` that is shown, out of date or
    /// not: after a change of words, every shown feature is asked again.
    pub fn update_all(
        root: &Path,
        db: Option<&Path>,
        agent: AgentCommand,
        keys: Vec<String>,
        estimate: usize,
    ) -> Job {
        Job {
            kind: Kind::Update { keys, all: true },
            ..Job::new(root, db, agent, estimate)
        }
    }

    /// A job that asks the agent to turn the person's `sentence` into a
    /// recipe, in one call, and stores what it sets as the person's own
    /// recipe fields. `estimate` is the token count of `recipe_task`.
    pub fn recipe(
        root: &Path,
        db: Option<&Path>,
        agent: AgentCommand,
        sentence: &str,
        estimate: usize,
    ) -> Job {
        Job {
            kind: Kind::Recipe {
                sentence: sentence.to_string(),
            },
            ..Job::new(root, db, agent, estimate)
        }
    }

    /// A job that asks the agent to write a lesson for one source file
    /// `path`, in one call, and stores it. `estimate` is `lesson_estimate`
    /// for the file.
    pub fn lesson(
        root: &Path,
        db: Option<&Path>,
        agent: AgentCommand,
        path: &str,
        estimate: usize,
    ) -> Job {
        Job {
            kind: Kind::Lesson {
                path: path.to_string(),
            },
            ..Job::new(root, db, agent, estimate)
        }
    }

    /// A job that asks the agent to explain the git diff since `since`
    /// (defaulting to `"HEAD"`), in one call, and stores it under the diff's
    /// hash. `estimate` is `change_estimate` for the diff.
    pub fn change(
        root: &Path,
        db: Option<&Path>,
        agent: AgentCommand,
        since: Option<&str>,
        estimate: usize,
    ) -> Job {
        Job {
            kind: Kind::Change {
                since: since.map(str::to_string),
            },
            ..Job::new(root, db, agent, estimate)
        }
    }

    /// Runs the job. `cancel` stops it (see the module comment). Events
    /// go to `on_event` on this thread. An `Err` is a problem of und
    /// itself, like a map that cannot be written; the run row is then
    /// finished as failed, with the tokens used so far. Everything the
    /// agent does wrong ends in the report.
    pub fn run(
        &self,
        cancel: &AtomicBool,
        mut on_event: impl FnMut(JobEvent),
    ) -> Result<JobReport> {
        // Two jobs on one project would both write its features. Held
        // until this function returns, on every way out.
        let Some(_lock) = RunLock::take(&self.root)? else {
            on_event(JobEvent::Failed(ALREADY_RUNNING.to_string()));
            return Ok(JobReport {
                error: Some(ALREADY_RUNNING.to_string()),
                ..JobReport::default()
            });
        };
        // Tell the desktop app's updater that an agent job is working until
        // this function returns, on every way out. Shared lock so the scan
        // below can take one too without deadlocking.
        let _working = crate::work_lock::WorkingLock::take().ok();
        // The map as the files are now, so the tasks and the check after
        // each answer compare with the same hashes.
        let scanned = scan(&ScanOptions {
            root: self.root.clone(),
            db_path: self.db.clone(),
            force: false,
        })?;
        let mut store = Store::open(&scanned.db_path)?;
        let end_before = |why: String, on_event: &mut dyn FnMut(JobEvent)| {
            on_event(JobEvent::Failed(why.clone()));
            Ok(JobReport {
                error: Some(why),
                ..JobReport::default()
            })
        };
        // Nothing is written into a map someone else made, and no agent
        // is asked about it.
        if !store.is_mine() {
            return end_before(store.refusal().to_string(), &mut on_event);
        }
        // Answers about a map that is not the one the features were
        // written for would be about the wrong code: no run, no agent.
        if matches!(
            self.kind,
            Kind::ContinueWays | Kind::Update { .. } | Kind::Recipe { .. }
        ) && map_looks_different(&store)?
        {
            return end_before(MAP_LOOKS_DIFFERENT.to_string(), &mut on_event);
        }
        // Single-call tasks are built before the run: when there is nothing
        // valid to ask about, no run is recorded and no agent is started.
        let mut change_parts_buf: Option<Vec<ChangedPart>> = None;
        let once = match &self.kind {
            Kind::Recipe { sentence } => match recipe_task(&store, sentence) {
                Ok(task) => Some(task),
                Err(error) => return end_before(error.to_string(), &mut on_event),
            },
            Kind::Lesson { path } => match lesson_task(&store, &self.root, path) {
                Ok(task) => Some(task),
                Err(error) => return end_before(error.to_string(), &mut on_event),
            },
            Kind::Change { since } => match self.prepare_change(&store, since.as_deref()) {
                Ok((parts, task)) => {
                    change_parts_buf = Some(parts);
                    Some(task)
                }
                Err(error) => return end_before(error.to_string(), &mut on_event),
            },
            _ => None,
        };
        let run = store.start_explain_run(&self.agent.name(), None, self.estimate as u64)?;
        let mut report = JobReport {
            run,
            ..JobReport::default()
        };
        let worked = catch_unwind(AssertUnwindSafe(|| {
            self.work(
                &mut store,
                once.as_ref(),
                change_parts_buf.as_deref(),
                cancel,
                &mut report,
                &mut on_event,
            )
        }));
        let outcome = match &worked {
            Ok(Ok(outcome)) => *outcome,
            _ => RunOutcome::Failed,
        };
        let finished =
            store.finish_explain_run(run, outcome, Some(report.used as u64), report.used_exact);
        match worked {
            Err(panic) => resume_unwind(panic),
            Ok(Err(error)) => {
                on_event(JobEvent::Failed(error.to_string()));
                return Err(error);
            }
            Ok(Ok(_)) => finished?,
        }
        match &report.error {
            Some(error) => on_event(JobEvent::Failed(error.clone())),
            None => on_event(JobEvent::Done(report.clone())),
        }
        Ok(report)
    }

    /// Both phases, the update, the recipe, the lesson, or the change
    /// explanation (its task in `once`); the outcome for the run row.
    fn work(
        &self,
        store: &mut Store,
        once: Option<&Task>,
        change_parts: Option<&[ChangedPart]>,
        cancel: &AtomicBool,
        report: &mut JobReport,
        on_event: &mut impl FnMut(JobEvent),
    ) -> Result<RunOutcome> {
        match &self.kind {
            Kind::Explain => {
                if let Some(outcome) = self.find_features(store, cancel, report, on_event)? {
                    return Ok(outcome);
                }
                self.find_ways(store, cancel, report, on_event)?;
            }
            Kind::ContinueWays => {
                self.continue_missing_ways(store, cancel, report, on_event)?;
            }
            Kind::Update { keys, all } => {
                self.update_features(store, keys, *all, cancel, report, on_event)?;
            }
            Kind::Recipe { .. } => {
                let task = once.expect("a recipe job has its task");
                if let Some(outcome) = self.say_recipe(store, task, cancel, report, on_event)? {
                    return Ok(outcome);
                }
            }
            Kind::Lesson { path } => {
                let task = once.expect("a lesson job has its task");
                if let Some(outcome) =
                    self.say_lesson(store, path, task, cancel, report, on_event)?
                {
                    return Ok(outcome);
                }
            }
            Kind::Change { .. } => {
                let task = once.expect("a change job has its task");
                let parts = change_parts.expect("a change job has its changed parts");
                if let Some(outcome) =
                    self.say_change(store, parts, task, cancel, report, on_event)?
                {
                    return Ok(outcome);
                }
            }
        }
        Ok(if report.files_changed {
            RunOutcome::Refused
        } else if report.stopped {
            RunOutcome::Stopped
        } else {
            RunOutcome::Stored
        })
    }

    /// Task A. `Some(outcome)` when the job ends here.
    fn find_features(
        &self,
        store: &mut Store,
        cancel: &AtomicBool,
        report: &mut JobReport,
        on_event: &mut impl FnMut(JobEvent),
    ) -> Result<Option<RunOutcome>> {
        let index = GraphIndex::new(store.load_graph()?);
        let requests = requests_in_store(&index, store)?;
        let task = features_task(&index, &requests, store)?;
        let timeout = self.features_timeout;
        let Some(answer) = self.ask_once(store, &task, timeout, cancel, report, on_event)? else {
            return Ok(Some(Self::ended(report)));
        };
        match apply_features_in_run(store, &answer, &self.agent.name(), report.run) {
            Ok(_) => {
                // In the order of the picture, the order task B goes in. A
                // feature the person hid gets no task B, so no tokens.
                report.features = store
                    .features()?
                    .into_iter()
                    .filter(|f| !f.hidden)
                    .map(|f| f.key)
                    .collect();
                on_event(JobEvent::FeaturesStored(report.features.clone()));
                Ok(None)
            }
            Err(error) => {
                report.error = Some(error.downcast::<Refused>()?.to_string());
                Ok(Some(RunOutcome::Refused))
            }
        }
    }

    /// The recipe task. `Some(outcome)` when nothing was stored.
    fn say_recipe(
        &self,
        store: &mut Store,
        task: &Task,
        cancel: &AtomicBool,
        report: &mut JobReport,
        on_event: &mut impl FnMut(JobEvent),
    ) -> Result<Option<RunOutcome>> {
        let timeout = self.recipe_timeout;
        let Some(answer) = self.ask_once(store, task, timeout, cancel, report, on_event)? else {
            return Ok(Some(Self::ended(report)));
        };
        match apply_said_recipe_in_run(store, &answer, &self.agent.name(), report.run) {
            Ok(said) => {
                report.said = Some(Box::new(said));
                Ok(None)
            }
            Err(error) => {
                report.error = Some(error.downcast::<Refused>()?.to_string());
                Ok(Some(RunOutcome::Refused))
            }
        }
    }

    /// The lesson task for one file. `Some(outcome)` when nothing was stored.
    fn say_lesson(
        &self,
        store: &mut Store,
        path: &str,
        task: &Task,
        cancel: &AtomicBool,
        report: &mut JobReport,
        on_event: &mut impl FnMut(JobEvent),
    ) -> Result<Option<RunOutcome>> {
        let timeout = self.lesson_timeout;
        let Some(answer) = self.ask_once(store, task, timeout, cancel, report, on_event)? else {
            return Ok(Some(Self::ended(report)));
        };
        match apply_lesson(store, &self.root, path, &answer) {
            Ok(lesson) => {
                report.lesson = Some(lesson);
                Ok(None)
            }
            Err(error) => {
                report.error = Some(error.downcast::<Refused>()?.to_string());
                Ok(Some(RunOutcome::Refused))
            }
        }
    }

    /// Computes the current changed parts since `since` (default `"HEAD"`) and
    /// builds the change explanation task.
    fn prepare_change(
        &self,
        store: &Store,
        since: Option<&str>,
    ) -> Result<(Vec<ChangedPart>, Task)> {
        let since_rev = since.unwrap_or("HEAD");
        let changes = changes_since(&self.root, since_rev)?;
        let index = GraphIndex::new(store.load_graph()?);
        let impact = index.impact(since_rev, &changes);
        let parts = changed_parts(&impact, &index);
        let task = change_task(store, &parts)?;
        Ok((parts, task))
    }

    /// The change explanation task for the current diff. `Some(outcome)` when
    /// nothing was stored.
    fn say_change(
        &self,
        store: &mut Store,
        parts: &[ChangedPart],
        task: &Task,
        cancel: &AtomicBool,
        report: &mut JobReport,
        on_event: &mut impl FnMut(JobEvent),
    ) -> Result<Option<RunOutcome>> {
        let timeout = self.change_timeout;
        let Some(answer) = self.ask_once(store, task, timeout, cancel, report, on_event)? else {
            return Ok(Some(Self::ended(report)));
        };
        match apply_change(store, parts, &answer) {
            Ok(explanation) => {
                report.change = Some(Box::new(explanation));
                Ok(None)
            }
            Err(error) => {
                report.error = Some(error.downcast::<Refused>()?.to_string());
                Ok(Some(RunOutcome::Refused))
            }
        }
    }

    /// One call of the agent, for task A, the recipe task, a lesson task, or a
    /// change task: its answer, or `None` when the job ends here (the agent
    /// failed, the person stopped it, or the agent changed a file of the
    /// project), with the reason in `report.error`.
    fn ask_once(
        &self,
        store: &Store,
        task: &Task,
        timeout: Duration,
        cancel: &AtomicBool,
        report: &mut JobReport,
        on_event: &mut impl FnMut(JobEvent),
    ) -> Result<Option<String>> {
        let limits = Limits::with_timeout(timeout);
        let output = match agents::run(&self.agent, &task.text, limits, cancel, |_| {}) {
            Ok(output) => output,
            Err(error) => {
                report.stopped = matches!(error, RunError::Cancelled { .. });
                report.error = Some(error.to_string());
                return Ok(None);
            }
        };
        self.count(report, &output, on_event);
        if let Some(reason) = self.files_changed(store)? {
            report.files_changed = true;
            report.error = Some(reason);
            return Ok(None);
        }
        Ok(Some(output.text))
    }

    /// The outcome of a job that `ask_once` ended.
    fn ended(report: &JobReport) -> RunOutcome {
        if report.files_changed {
            RunOutcome::Refused
        } else if report.stopped {
            RunOutcome::Stopped
        } else {
            RunOutcome::Failed
        }
    }

    /// Task B for every stored feature, in the order of the picture.
    /// Packs features into combined batched calls by default to slash
    /// repeated agent system-prompt overhead while keeping exact code checks.
    fn find_ways(
        &self,
        store: &mut Store,
        cancel: &AtomicBool,
        report: &mut JobReport,
        on_event: &mut impl FnMut(JobEvent),
    ) -> Result<()> {
        let index = GraphIndex::new(store.load_graph()?);
        if self.batch_ways && self.way_timeouts.is_empty() && report.features.len() > 1 {
            let batches = pack_way_batches(&index, store, &self.root, &report.features)?;
            let retry_keys =
                self.ask_way_batches(store, cancel, report, on_event, batches.into())?;
            if !retry_keys.is_empty() && !report.stopped && !report.files_changed {
                let mut fallback_tasks = VecDeque::new();
                for key in retry_keys {
                    fallback_tasks
                        .push_back((key.clone(), way_task(&index, store, &self.root, &key)?));
                }
                self.ask_each(store, cancel, report, on_event, fallback_tasks, Answer::Way)?;
            }
            return Ok(());
        }
        let mut tasks = VecDeque::new();
        for key in &report.features {
            tasks.push_back((key.clone(), way_task(&index, store, &self.root, key)?));
        }
        self.ask_each(store, cancel, report, on_event, tasks, Answer::Way)
    }

    /// Runs batched Task B calls (up to `WAYS_AT_ONCE` concurrently), validating
    /// and storing every feature's way as each batch returns. Returns any feature
    /// keys omitted by a partial/single-feature batch answer so the caller can
    /// fall back to individual `way_task` calls cleanly.
    fn ask_way_batches(
        &self,
        store: &mut Store,
        cancel: &AtomicBool,
        report: &mut JobReport,
        on_event: &mut impl FnMut(JobEvent),
        batches: VecDeque<(Vec<String>, Task)>,
    ) -> Result<Vec<String>> {
        if cancel.load(Ordering::Relaxed) {
            report.stopped = true;
            for (keys, _) in batches {
                for key in keys {
                    Self::fail(report, on_event, key, NOT_STARTED_FOR_STOP.to_string());
                }
            }
            return Ok(Vec::new());
        }
        let mut retry_keys: Vec<String> = Vec::new();
        let queue = Mutex::new(batches);
        let halt = AtomicBool::new(false);
        let finished = AtomicBool::new(false);
        let (sender, receiver) = mpsc::channel::<BatchMessage>();
        std::thread::scope(|scope| -> Result<()> {
            let flags = [&halt, &finished];
            let _stop = StopOnExit(&flags);
            scope.spawn(|| {
                while !finished.load(Ordering::Relaxed) {
                    if cancel.load(Ordering::Relaxed) {
                        halt.store(true, Ordering::Relaxed);
                    }
                    std::thread::sleep(WATCH_TICK);
                }
            });
            for _ in 0..WAYS_AT_ONCE {
                let sender = sender.clone();
                let (queue, halt, agent) = (&queue, &halt, &self.agent);
                scope.spawn(move || {
                    let _guard = HaltOnPanic(halt);
                    loop {
                        if halt.load(Ordering::Relaxed) || cancel.load(Ordering::Relaxed) {
                            break;
                        }
                        let Some((keys, task)) =
                            queue.lock().ok().and_then(|mut queue| queue.pop_front())
                        else {
                            break;
                        };
                        let timeout = self
                            .way_timeout
                            .saturating_mul(u32::try_from(keys.len().max(1)).unwrap_or(1));
                        let limits = Limits::with_timeout(timeout);
                        let _ = sender.send(BatchMessage::Started(keys.clone()));
                        let answer = agents::run(agent, &task.text, limits, halt, |_| {});
                        if sender.send(BatchMessage::Answered(keys, answer)).is_err() {
                            break;
                        }
                    }
                });
            }
            drop(sender);
            loop {
                let message = match receiver.recv_timeout(Duration::from_millis(100)) {
                    Ok(message) => message,
                    Err(mpsc::RecvTimeoutError::Timeout) => continue,
                    Err(mpsc::RecvTimeoutError::Disconnected) => break,
                };
                match message {
                    BatchMessage::Started(keys) => {
                        for key in keys {
                            on_event(JobEvent::Reading(key));
                        }
                    }
                    BatchMessage::Answered(keys, Err(error)) => {
                        let reason = match error {
                            RunError::Cancelled { .. } if report.files_changed => {
                                STOPPED_FOR_CHANGED_FILES.to_string()
                            }
                            error => error.to_string(),
                        };
                        for key in keys {
                            Self::fail(report, on_event, key, reason.clone());
                        }
                    }
                    BatchMessage::Answered(keys, Ok(output)) => {
                        self.count(report, &output, on_event);
                        if report.files_changed {
                            for key in keys {
                                Self::fail(report, on_event, key, CHANGED_FILES.to_string());
                            }
                            continue;
                        }
                        if let Some(reason) = self.files_changed(store)? {
                            report.files_changed = true;
                            halt.store(true, Ordering::Relaxed);
                            for key in keys {
                                Self::fail(report, on_event, key, reason.clone());
                            }
                            continue;
                        }
                        if keys.len() == 1 {
                            let key = &keys[0];
                            match Self::store_answer(
                                store,
                                Answer::Way,
                                key,
                                &output.text,
                                report.run,
                            )? {
                                Ok(()) => {
                                    report.ways.push(key.clone());
                                    on_event(JobEvent::WayStored(key.clone()));
                                }
                                Err(reason) => Self::fail(report, on_event, key.clone(), reason),
                            }
                        } else {
                            let outcomes =
                                apply_ways_batch_in_run(store, &keys, &output.text, report.run)?;
                            let any_stored = outcomes.iter().any(|(_, r)| r.is_ok());
                            for (key, outcome) in outcomes {
                                match outcome {
                                    Ok(_) => {
                                        report.ways.push(key.clone());
                                        on_event(JobEvent::WayStored(key));
                                    }
                                    Err(reason)
                                        if any_stored
                                            && reason
                                                == "the batch answer left this feature out" =>
                                    {
                                        retry_keys.push(key);
                                    }
                                    Err(reason) => Self::fail(report, on_event, key, reason),
                                }
                            }
                        }
                    }
                }
            }
            Ok(())
        })?;
        report.stopped |= cancel.load(Ordering::Relaxed);
        let left = queue.into_inner().unwrap_or_default();
        for (keys, _) in left {
            let reason = if report.files_changed {
                NOT_STARTED_FOR_CHANGED_FILES
            } else {
                NOT_STARTED_FOR_STOP
            };
            for key in keys {
                Self::fail(report, on_event, key, reason.to_string());
            }
        }
        Ok(retry_keys)
    }

    /// Task B only for the shown features that have no stored way yet, in
    /// the order of the picture. Task A is skipped and features that already
    /// have a way are left untouched.
    fn continue_missing_ways(
        &self,
        store: &mut Store,
        cancel: &AtomicBool,
        report: &mut JobReport,
        on_event: &mut impl FnMut(JobEvent),
    ) -> Result<()> {
        report.features = missing_ways(store)?;
        if report.features.is_empty() {
            return Ok(());
        }
        self.find_ways(store, cancel, report, on_event)
    }

    /// The update: remove the features whose code is gone, then the
    /// update task for each of `keys` that is shown and out of date (or
    /// shown, with `all`), in the order of the picture.
    fn update_features(
        &self,
        store: &mut Store,
        keys: &[String],
        all: bool,
        cancel: &AtomicBool,
        report: &mut JobReport,
        on_event: &mut impl FnMut(JobEvent),
    ) -> Result<()> {
        let index = GraphIndex::new(store.load_graph()?);
        // Nothing is deleted: a feature whose code is gone is only left
        // out, and comes back when its code does.
        let gone = gone_features(store)?;
        if !gone.is_empty() {
            report.gone = gone.clone();
            on_event(JobEvent::Gone(gone));
        }
        // A hidden feature is never asked about: it would cost tokens for
        // something the person does not look at. Nor is a gone one.
        report.features = store
            .features()?
            .into_iter()
            .filter(|f| keys.contains(&f.key) && !f.hidden && !f.gone && (all || f.is_stale()))
            .map(|f| f.key)
            .collect();
        let mut tasks = VecDeque::new();
        for key in &report.features {
            tasks.push_back((key.clone(), update_task(&index, store, &self.root, key)?));
        }
        self.ask_each(store, cancel, report, on_event, tasks, Answer::Update)
    }

    /// One task per feature, at most `WAYS_AT_ONCE` at a time. Each answer
    /// is checked and stored here, on this thread, as soon as it comes.
    fn ask_each(
        &self,
        store: &mut Store,
        cancel: &AtomicBool,
        report: &mut JobReport,
        on_event: &mut impl FnMut(JobEvent),
        tasks: VecDeque<(String, Task)>,
        kind: Answer,
    ) -> Result<()> {
        // A stop that came before (while task A's answer was being
        // stored, say): no agent starts at all.
        if cancel.load(Ordering::Relaxed) {
            report.stopped = true;
            for (key, _) in tasks {
                Self::fail(report, on_event, key, NOT_STARTED_FOR_STOP.to_string());
            }
            return Ok(());
        }
        let queue = Mutex::new(tasks);
        // `halt` kills every running agent and keeps new ones from
        // starting: set on a stop, when an answer shows changed files, and
        // on every way out of the loop. `finished` ends the watcher.
        let halt = AtomicBool::new(false);
        let finished = AtomicBool::new(false);
        let (sender, receiver) = mpsc::channel::<Message>();
        std::thread::scope(|scope| -> Result<()> {
            // First, so that also a failed spawn below ends the watcher
            // and the worker already started.
            let flags = [&halt, &finished];
            let _stop = StopOnExit(&flags);
            // Copies a stop to the agents also while this thread is busy
            // storing an answer or waiting for the database.
            scope.spawn(|| {
                while !finished.load(Ordering::Relaxed) {
                    if cancel.load(Ordering::Relaxed) {
                        halt.store(true, Ordering::Relaxed);
                    }
                    std::thread::sleep(WATCH_TICK);
                }
            });
            for _ in 0..WAYS_AT_ONCE {
                let sender = sender.clone();
                let (queue, halt, agent) = (&queue, &halt, &self.agent);
                scope.spawn(move || {
                    let _guard = HaltOnPanic(halt);
                    loop {
                        if halt.load(Ordering::Relaxed) || cancel.load(Ordering::Relaxed) {
                            break;
                        }
                        let Some((key, task)) =
                            queue.lock().ok().and_then(|mut queue| queue.pop_front())
                        else {
                            break;
                        };
                        let timeout = self.way_timeouts.get(&key).copied();
                        let limits = Limits::with_timeout(timeout.unwrap_or(self.way_timeout));
                        let _ = sender.send(Message::Started(key.clone()));
                        let answer = agents::run(agent, &task.text, limits, halt, |_| {});
                        if sender.send(Message::Answered(key, answer)).is_err() {
                            break;
                        }
                    }
                });
            }
            drop(sender);
            loop {
                let message = match receiver.recv_timeout(Duration::from_millis(100)) {
                    Ok(message) => message,
                    Err(mpsc::RecvTimeoutError::Timeout) => continue,
                    Err(mpsc::RecvTimeoutError::Disconnected) => break,
                };
                match message {
                    Message::Started(key) => on_event(JobEvent::Reading(key)),
                    Message::Answered(key, Err(error)) => {
                        let reason = match error {
                            RunError::Cancelled { .. } if report.files_changed => {
                                STOPPED_FOR_CHANGED_FILES.to_string()
                            }
                            error => error.to_string(),
                        };
                        Self::fail(report, on_event, key, reason);
                    }
                    Message::Answered(key, Ok(output)) => {
                        self.count(report, &output, on_event);
                        if report.files_changed {
                            // Nothing more from this agent is trusted.
                            Self::fail(report, on_event, key, CHANGED_FILES.to_string());
                            continue;
                        }
                        if let Some(reason) = self.files_changed(store)? {
                            report.files_changed = true;
                            halt.store(true, Ordering::Relaxed);
                            Self::fail(report, on_event, key, reason);
                            continue;
                        }
                        match Self::store_answer(store, kind, &key, &output.text, report.run)? {
                            Ok(()) => {
                                report.ways.push(key.clone());
                                on_event(JobEvent::WayStored(key));
                            }
                            Err(reason) => Self::fail(report, on_event, key, reason),
                        }
                    }
                }
            }
            Ok(())
        })?;
        report.stopped |= cancel.load(Ordering::Relaxed);
        // Features never started because the job was halted.
        let left = queue.into_inner().unwrap_or_default();
        for (key, _) in left {
            let reason = if report.files_changed {
                NOT_STARTED_FOR_CHANGED_FILES
            } else {
                NOT_STARTED_FOR_STOP
            };
            Self::fail(report, on_event, key, reason.to_string());
        }
        Ok(())
    }

    /// Checks and stores one answer. The inner `Err` is why nothing was
    /// stored for the feature; the outer one a problem of und itself.
    fn store_answer(
        store: &mut Store,
        kind: Answer,
        key: &str,
        text: &str,
        run: i64,
    ) -> Result<Result<(), String>> {
        if let Answer::Update = kind {
            // The person may hide a feature while the agent reads it.
            let shown = store.features()?.iter().any(|f| f.key == key && !f.hidden);
            if !shown {
                return Ok(Err("you hid it while the agent was reading it".to_string()));
            }
        }
        let applied = match kind {
            Answer::Way => apply_way_in_run(store, key, text, run),
            Answer::Update => apply_update_in_run(store, key, text, run),
        };
        if let Err(error) = applied {
            return Ok(Err(error.downcast::<Refused>()?.to_string()));
        }
        if let Answer::Way = kind {
            let has_way = store
                .features()?
                .iter()
                .any(|f| f.key == key && !f.body.way.is_empty());
            if !has_way {
                return Ok(Err("its way had fewer than 2 good stops".to_string()));
            }
        }
        Ok(Ok(()))
    }

    fn fail(
        report: &mut JobReport,
        on_event: &mut impl FnMut(JobEvent),
        key: String,
        reason: String,
    ) {
        report.failed.push((key.clone(), reason.clone()));
        on_event(JobEvent::WayFailed(key, reason));
    }

    /// Adds an answer's tokens to the report.
    fn count(
        &self,
        report: &mut JobReport,
        output: &RunOutput,
        on_event: &mut impl FnMut(JobEvent),
    ) {
        report.used_exact = output.used_exact && (report.calls == 0 || report.used_exact);
        report.calls += 1;
        report.used += output.used_tokens;
        on_event(JobEvent::Tokens {
            used: report.used,
            estimate: self.estimate,
        });
    }

    /// The sentence to show when a file of the last scan changed, went
    /// away or could not be read since the job began. File names are the
    /// project's; the caller cleans them before it prints them.
    fn files_changed(&self, store: &Store) -> Result<Option<String>> {
        let check = agents::changed_files(store, &self.root)?;
        if check.is_clean() {
            return Ok(None);
        }
        let files: Vec<&str> = check
            .changed
            .iter()
            .chain(&check.gone)
            .chain(&check.unreadable)
            .map(String::as_str)
            .take(5)
            .collect();
        Ok(Some(format!("{CHANGED_FILES} ({})", files.join(", "))))
    }
}

/// The keys of the shown features that have no stored way yet, in the order
/// of the picture. Hidden features and features whose code is gone from the
/// map are left out.
pub fn missing_ways(store: &Store) -> Result<Vec<String>> {
    Ok(store
        .features()?
        .into_iter()
        .filter(|f| !f.hidden && !f.gone && f.body.way.is_empty())
        .map(|f| f.key)
        .collect())
}

/// The keys of the shown features that are still missing a way after the
/// last agent run stopped early (`RunOutcome::Stopped`), in the order of
/// the picture. Empty when the last run did not stop early, when no
/// features are stored, or when every shown feature already has a way.
pub fn stopped_missing_ways(store: &Store) -> Result<Vec<String>> {
    if store.last_explain_outcome()? != Some(RunOutcome::Stopped) {
        return Ok(Vec::new());
    }
    missing_ways(store)
}

/// What finishing the missing ways (`missing_ways`) costs, about: the
/// batched task B calls for the remaining features, 70 tokens per stop for
/// 8 stops per feature, and `agent_overhead` per batched call, rounded to
/// the nearest 100. Task A's parts are zero. Hidden features, features whose
/// code is gone, and features that already have a way are not counted.
pub fn continue_estimate(
    index: &GraphIndex,
    store: &Store,
    root: &Path,
    agent_overhead: usize,
) -> Result<Estimate> {
    let missing = missing_ways(store)?;
    let features = missing.len();
    let batches = pack_way_batches(index, store, root, &missing)?;
    let calls = batches.len();
    let tasks_b: usize = batches.iter().map(|(_, t)| t.input_tokens).sum();
    let answers = STOP_ANSWER_TOKENS * STOPS_ASSUMED * features;
    let agent = agent_overhead * calls;
    let sum = tasks_b + answers + agent;
    Ok(Estimate {
        task_a: 0,
        tasks_b,
        features,
        assumed: false,
        answers,
        agent,
        calls,
        total: (sum + 50) / 100 * 100,
    })
}
