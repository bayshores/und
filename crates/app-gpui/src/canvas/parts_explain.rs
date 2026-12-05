//! The person's agent explains the open project (boards B1 and B2 of
//! `docs/und-guide.pen`): whether way 1 offers it or runs it at once, the
//! run on a thread of its own, and how far it has come as the job tells.
//! No GPUI here, so the tests drive all of it with no window.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

use und_core::agents::{AgentCommand, Found};
use und_core::enrich::Lesson;
use und_core::explain::{
    change_estimate, continue_estimate, estimate, lesson_estimate, recipe_task, strip_controls,
    update_estimate, ChangeExplanation, Explained, Job, JobEvent, SaidRecipe,
};
use und_core::impact::{changed_parts, changes_since};
use und_core::store::Store;
use und_core::view::GraphIndex;

use crate::canvas::parts_features::{OutOfDate, Progress};
use crate::canvas::parts_frame::{RunRow, RunTarget};
use crate::theme::{chosen_agent, AppSettings, SpendRule};

/// How long the project must be quiet after a file save before
/// `SpendRule::GoAhead` starts an update on its own (60 seconds).
pub const AUTO_UPDATE_QUIET_MS: i64 = 60_000;

/// Under `SpendRule::GoAhead`, an out-of-date picture updates by itself
/// when opened if no file was saved in the last 60 seconds (or no save
/// was heard yet in this session). Never under the "ask" rules, and
/// never while files keep changing.
pub fn should_auto_update(spend: SpendRule, now_ms: i64, last_save_ms: Option<i64>) -> bool {
    if spend != SpendRule::GoAhead {
        return false;
    }
    match last_save_ms {
        None => true,
        Some(saved) => now_ms.saturating_sub(saved) >= AUTO_UPDATE_QUIET_MS,
    }
}

/// The agent's per-call instruction overhead in tokens (0 for custom
/// commands or when no agent is chosen).
pub fn agent_overhead(agent: Option<&AgentCommand>) -> usize {
    match agent {
        Some(AgentCommand::Known { agent, .. }) => agent.overhead_tokens,
        Some(AgentCommand::Other(_)) | None => 0,
    }
}

/// und's estimate of the tokens `agent` spends finishing the missing ways
/// of a stopped run (`explain::continue_estimate`). 0 when nothing is
/// missing or the map cannot be read.
pub fn continue_estimate_for(
    root: &Path,
    db: Option<&Path>,
    agent: Option<&AgentCommand>,
) -> usize {
    let overhead = agent_overhead(agent);
    let db = db.map_or_else(|| Store::default_path(root), Path::to_path_buf);
    let counted = (|| {
        let store = Store::open(&db).ok()?;
        let index = GraphIndex::new(store.load_graph().ok()?);
        continue_estimate(&index, &store, root, overhead).ok()
    })();
    counted.map_or(0, |estimate| estimate.total)
}

/// und's estimate of the tokens `agent` spends updating `keys`. 0 when
/// nothing needs asking or the map cannot be read.
pub fn update_estimate_for(
    root: &Path,
    db: Option<&Path>,
    agent: Option<&AgentCommand>,
    keys: &[String],
) -> u64 {
    if keys.is_empty() {
        return 0;
    }
    let overhead = agent_overhead(agent);
    let db = db.map_or_else(|| Store::default_path(root), Path::to_path_buf);
    let counted = (|| {
        let store = Store::open(&db).ok()?;
        let index = GraphIndex::new(store.load_graph().ok()?);
        update_estimate(&index, &store, root, keys, overhead).ok()
    })();
    counted.map_or(0, |estimate| estimate.total as u64)
}

/// und's estimate of the tokens `agent` spends turning `sentence` into a
/// recipe. 0 when the sentence is empty or the map cannot be read.
pub fn recipe_estimate_for(
    root: &Path,
    db: Option<&Path>,
    agent: Option<&AgentCommand>,
    sentence: &str,
) -> u64 {
    if sentence.trim().is_empty() {
        return 0;
    }
    let overhead = agent_overhead(agent);
    let db = db.map_or_else(|| Store::default_path(root), Path::to_path_buf);
    let counted = (|| {
        let store = Store::open(&db).ok()?;
        let task = recipe_task(&store, sentence).ok()?;
        Some((task.input_tokens + task.answer_tokens + overhead) as u64)
    })();
    counted.unwrap_or(0)
}

/// Board B6's out-of-date summary from `explained`, with its token
/// estimate worked out from `store`. `None` when nothing shown changed.
pub fn out_of_date_from_store(
    index: &GraphIndex,
    store: &Store,
    root: &Path,
    explained: &Explained,
    overhead: usize,
) -> Option<OutOfDate> {
    let mut out = OutOfDate::of(explained, 0)?;
    if !out.features.is_empty() {
        let keys: Vec<String> = out.features.iter().map(|(key, _)| key.clone()).collect();
        if let Ok(estimate) = update_estimate(index, store, root, &keys, overhead) {
            out.estimate = estimate.total as u64;
        }
    }
    Some(out)
}

/// What way 1 does for a project with no stored features.
#[derive(Debug, Clone)]
pub enum Start {
    /// No agent to run: nothing is spent, way 1 does what it did before.
    Nothing,
    /// Board B1: asks first.
    Offer(AgentCommand),
    /// Runs at once: the person said so in the settings, or said yes to
    /// this agent on this project before.
    Run(AgentCommand),
}

/// What way 1 does for the project in `root`, by the person's settings
/// and the agents found on this computer.
pub fn start_for(settings: &AppSettings, found: &[Found], root: &Path) -> Start {
    let Some(agent) = chosen_agent(settings, found) else {
        return Start::Nothing;
    };
    match settings.spend {
        SpendRule::GoAhead => Start::Run(agent),
        SpendRule::AskOncePerProject if settings.explain_allowed(root, &agent) => Start::Run(agent),
        SpendRule::AskOncePerProject | SpendRule::AskEveryTime => Start::Offer(agent),
    }
}

/// The id the settings keep for `agent` as the one used last.
pub fn agent_id(agent: &AgentCommand) -> String {
    match agent {
        AgentCommand::Known { agent, .. } => agent.id.to_string(),
        AgentCommand::Other(_) => "command".to_string(),
    }
}

/// `true` when `a` and `b` start the same program with the same words.
/// Two other commands can share a program's name and still differ.
fn same_command(a: &AgentCommand, b: &AgentCommand) -> bool {
    match (a, b) {
        (
            AgentCommand::Known { agent: a, path: at },
            AgentCommand::Known { agent: b, path: bt },
        ) => a.id == b.id && at == bt,
        (AgentCommand::Other(a), AgentCommand::Other(b)) => a == b,
        _ => false,
    }
}

/// und's estimate of the tokens `agent` spends on the project, the
/// agent's own instructions included. 0 when the map cannot be read.
pub fn estimate_for(root: &Path, db: Option<&Path>, agent: &AgentCommand) -> usize {
    let overhead = agent_overhead(Some(agent));
    let db = db.map_or_else(|| Store::default_path(root), Path::to_path_buf);
    let counted = (|| {
        let store = Store::open(&db).ok()?;
        let index = GraphIndex::new(store.load_graph().ok()?);
        estimate(&index, &store, root, overhead).ok()
    })();
    counted.map_or(0, |estimate| estimate.total)
}

/// und's estimate of the tokens `agent` spends explaining one source file,
/// the agent's own instructions included. 0 when the map or file cannot be
/// read.
pub fn lesson_estimate_for(
    root: &Path,
    db: Option<&Path>,
    path: &str,
    agent: &AgentCommand,
) -> usize {
    let overhead = agent_overhead(Some(agent));
    let db = db.map_or_else(|| Store::default_path(root), Path::to_path_buf);
    let counted = (|| {
        let store = Store::open(&db).ok()?;
        lesson_estimate(&store, root, path, overhead).ok()
    })();
    counted.map_or(0, |estimate| estimate.total)
}

/// und's estimate of the tokens `agent` spends explaining the git change since
/// `since` (defaulting to `"HEAD"`), the agent's own instructions included. 0
/// when the map or diff cannot be read.
pub fn change_estimate_for(
    root: &Path,
    db: Option<&Path>,
    since: Option<&str>,
    agent: &AgentCommand,
) -> usize {
    let overhead = agent_overhead(Some(agent));
    let db = db.map_or_else(|| Store::default_path(root), Path::to_path_buf);
    let counted = (|| {
        let store = Store::open(&db).ok()?;
        let since_rev = since.unwrap_or("HEAD");
        let changes = changes_since(root, since_rev).ok()?;
        let index = GraphIndex::new(store.load_graph().ok()?);
        let impact = index.impact(since_rev, &changes);
        let parts = changed_parts(&impact, &index);
        change_estimate(&store, &parts, overhead).ok()
    })();
    counted.map_or(0, |estimate| estimate.total)
}

/// Where a run is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    /// Board B1: the offer shows.
    Offer,
    /// Board B2: the agent works.
    Running,
    /// The run ended without features; why, in one plain sentence.
    Failed(String),
}

/// What changed when the job's events were read.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Polled {
    /// Features, a way, or a lesson were stored.
    pub stored: bool,
    /// Features whose code is gone, reported by `JobEvent::Gone`.
    pub gone: Vec<String>,
    /// In a recipe run, what the person's words changed and und's own
    /// sentence about it.
    pub said: Option<SaidRecipe>,
    /// The run ended.
    pub ended: Option<Ended>,
}

/// What the agent is asked to do in this run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RunKind {
    /// Explain the whole project (`Job::new`).
    Explain,
    /// Finish task B only for stored features still missing a way after an
    /// earlier run stopped early (`Job::continue_ways`).
    ContinueWays { keys: Vec<String> },
    /// Update only these out-of-date features (`Job::update`).
    Update { keys: Vec<String> },
    /// Update every shown feature after a words change (`Job::update_all`).
    UpdateAll { keys: Vec<String> },
    /// Turn the person's own words into a recipe (`Job::recipe`).
    Recipe { sentence: String },
    /// One source file's step-by-step lesson (`Job::lesson`).
    Lesson { path: String },
    /// The current git diff's summary and per-hunk sentences (`Job::change`).
    Change { since: Option<String> },
}

/// How a run ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ended {
    /// Features are stored: board B3 shows them.
    Features,
    /// One file's lesson is stored and ready to walk.
    Lesson(Lesson),
    /// The current change's summary and per-hunk sentences are stored.
    Change(ChangeExplanation),
    /// The person stopped it before any feature, lesson, or change explanation
    /// was stored.
    Stopped,
    /// It failed: the top line says why (`Step::Failed`).
    Failed,
}

/// The job on its thread. Dropping it stops the job, and the job stops
/// its agents: leaving the project or closing the window stops the run.
struct RunThread {
    cancel: Arc<AtomicBool>,
    events: Arc<Mutex<Vec<JobEvent>>>,
    thread: Option<JoinHandle<()>>,
}

impl Drop for RunThread {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::SeqCst);
    }
}

/// The agent's name as the picture says it: a known agent's own name,
/// and "your command" for another command, whose program (often `sh` or
/// `python`) would say nothing to the person.
pub(crate) fn shown_name(agent: &AgentCommand) -> String {
    match agent {
        AgentCommand::Other(_) => "your command".to_string(),
        AgentCommand::Known { .. } => strip_controls(&agent.name()),
    }
}

/// An agent's run over one project or one file, from the offer to its end.
pub struct ExplainRun {
    pub kind: RunKind,
    pub root: PathBuf,
    /// The project's map, when it is not in the default place.
    pub db: Option<PathBuf>,
    pub agent: AgentCommand,
    /// The agent's name, safe to show.
    pub agent_name: String,
    /// und's estimate before the run.
    pub estimate: usize,
    pub step: Step,
    /// The features' keys, once task A's answer is stored (or for an
    /// update, the targeted stale keys).
    pub features: Option<Vec<String>>,
    /// The features whose way is being read, in the order they started.
    pub reading: Vec<String>,
    /// The features whose way is stored, in the order they were.
    pub done: Vec<String>,
    /// Tokens used so far.
    pub used: usize,
    thread: Option<RunThread>,
}

impl ExplainRun {
    /// The offer of `agent` for the project in `root`.
    pub fn offer(root: &Path, db: Option<&Path>, agent: AgentCommand) -> Self {
        let estimate = estimate_for(root, db, &agent);
        Self {
            kind: RunKind::Explain,
            root: root.to_path_buf(),
            db: db.map(Path::to_path_buf),
            agent_name: shown_name(&agent),
            agent,
            estimate,
            step: Step::Offer,
            features: None,
            reading: Vec::new(),
            done: Vec::new(),
            used: 0,
            thread: None,
        }
    }

    /// The offer of `agent` for one source file's lesson in `root`.
    pub fn offer_lesson(
        root: &Path,
        db: Option<&Path>,
        path: impl Into<String>,
        agent: AgentCommand,
    ) -> Self {
        let path = path.into();
        let estimate = lesson_estimate_for(root, db, &path, &agent);
        Self {
            kind: RunKind::Lesson { path },
            root: root.to_path_buf(),
            db: db.map(Path::to_path_buf),
            agent_name: shown_name(&agent),
            agent,
            estimate,
            step: Step::Offer,
            features: None,
            reading: Vec::new(),
            done: Vec::new(),
            used: 0,
            thread: None,
        }
    }

    /// The offer of `agent` for explaining the current git change in `root`
    /// since `since` (defaulting to `"HEAD"`).
    pub fn offer_change(
        root: &Path,
        db: Option<&Path>,
        since: Option<String>,
        agent: AgentCommand,
    ) -> Self {
        let estimate = change_estimate_for(root, db, since.as_deref(), &agent);
        Self {
            kind: RunKind::Change { since },
            root: root.to_path_buf(),
            db: db.map(Path::to_path_buf),
            agent_name: shown_name(&agent),
            agent,
            estimate,
            step: Step::Offer,
            features: None,
            reading: Vec::new(),
            done: Vec::new(),
            used: 0,
            thread: None,
        }
    }

    /// Finish task B only for the stored features `keys` still missing a way
    /// after an earlier run stopped early (`Job::continue_ways`).
    pub fn continue_ways(
        root: &Path,
        db: Option<&Path>,
        agent: AgentCommand,
        keys: Vec<String>,
        estimate: usize,
    ) -> Self {
        Self {
            kind: RunKind::ContinueWays { keys },
            root: root.to_path_buf(),
            db: db.map(Path::to_path_buf),
            agent_name: shown_name(&agent),
            agent,
            estimate,
            step: Step::Offer,
            features: None,
            reading: Vec::new(),
            done: Vec::new(),
            used: 0,
            thread: None,
        }
    }

    /// An update of the out-of-date features `keys` with `agent`.
    pub fn update(
        root: &Path,
        db: Option<&Path>,
        agent: AgentCommand,
        keys: Vec<String>,
        estimate: usize,
    ) -> Self {
        Self {
            kind: RunKind::Update { keys },
            root: root.to_path_buf(),
            db: db.map(Path::to_path_buf),
            agent_name: shown_name(&agent),
            agent,
            estimate,
            step: Step::Offer,
            features: None,
            reading: Vec::new(),
            done: Vec::new(),
            used: 0,
            thread: None,
        }
    }

    /// An update of every shown feature `keys` with `agent` (after a words change).
    pub fn update_all(
        root: &Path,
        db: Option<&Path>,
        agent: AgentCommand,
        keys: Vec<String>,
        estimate: usize,
    ) -> Self {
        Self {
            kind: RunKind::UpdateAll { keys },
            root: root.to_path_buf(),
            db: db.map(Path::to_path_buf),
            agent_name: shown_name(&agent),
            agent,
            estimate,
            step: Step::Offer,
            features: None,
            reading: Vec::new(),
            done: Vec::new(),
            used: 0,
            thread: None,
        }
    }

    /// A recipe run for the person's `sentence` with `agent`.
    pub fn recipe(
        root: &Path,
        db: Option<&Path>,
        agent: AgentCommand,
        sentence: String,
        estimate: usize,
    ) -> Self {
        Self {
            kind: RunKind::Recipe { sentence },
            root: root.to_path_buf(),
            db: db.map(Path::to_path_buf),
            agent_name: shown_name(&agent),
            agent,
            estimate,
            step: Step::Offer,
            features: None,
            reading: Vec::new(),
            done: Vec::new(),
            used: 0,
            thread: None,
        }
    }

    /// `true` when this run is finishing missing ways after a stopped run
    /// (`RunKind::ContinueWays`).
    pub fn is_continue(&self) -> bool {
        matches!(self.kind, RunKind::ContinueWays { .. })
    }

    /// `true` when this run is updating features (`RunKind::Update` or `RunKind::UpdateAll`).
    pub fn is_update(&self) -> bool {
        matches!(
            self.kind,
            RunKind::Update { .. } | RunKind::UpdateAll { .. }
        )
    }

    /// `true` when this run is turning the person's words into a recipe (`RunKind::Recipe`).
    pub fn is_recipe(&self) -> bool {
        matches!(self.kind, RunKind::Recipe { .. })
    }

    /// `true` when this run saves feature progress incrementally to the
    /// project store (`Explain`, `ContinueWays`, `Update`, `UpdateAll`).
    pub fn saves_progress(&self) -> bool {
        matches!(
            self.kind,
            RunKind::Explain
                | RunKind::ContinueWays { .. }
                | RunKind::Update { .. }
                | RunKind::UpdateAll { .. }
        )
    }

    /// `true` when `agent` is the same command as this run's agent.
    pub fn same_agent(&self, agent: &AgentCommand) -> bool {
        same_command(agent, &self.agent)
    }

    /// Another agent was chosen while the offer or a failed run shows: the
    /// offer names it, so "try again" never runs the agent that failed
    /// when the person chose another one since. A run that works keeps
    /// its agent.
    pub fn change_agent(&mut self, agent: AgentCommand) {
        if self.step != Step::Running && !same_command(&agent, &self.agent) {
            match &self.kind {
                RunKind::Explain => *self = Self::offer(&self.root, self.db.as_deref(), agent),
                RunKind::Lesson { path } => {
                    *self = Self::offer_lesson(&self.root, self.db.as_deref(), path.clone(), agent);
                }
                RunKind::Change { since } => {
                    *self =
                        Self::offer_change(&self.root, self.db.as_deref(), since.clone(), agent);
                }
                RunKind::ContinueWays { keys } => {
                    let keys = keys.clone();
                    let estimate =
                        continue_estimate_for(&self.root, self.db.as_deref(), Some(&agent));
                    *self =
                        Self::continue_ways(&self.root, self.db.as_deref(), agent, keys, estimate);
                }
                RunKind::Update { keys } => {
                    let keys = keys.clone();
                    let estimate =
                        update_estimate_for(&self.root, self.db.as_deref(), Some(&agent), &keys)
                            as usize;
                    *self = Self::update(&self.root, self.db.as_deref(), agent, keys, estimate);
                }
                RunKind::UpdateAll { keys } => {
                    let keys = keys.clone();
                    let estimate =
                        update_estimate_for(&self.root, self.db.as_deref(), Some(&agent), &keys)
                            as usize;
                    *self = Self::update_all(&self.root, self.db.as_deref(), agent, keys, estimate);
                }
                RunKind::Recipe { sentence } => {
                    let sentence = sentence.clone();
                    let estimate = recipe_estimate_for(
                        &self.root,
                        self.db.as_deref(),
                        Some(&agent),
                        &sentence,
                    ) as usize;
                    *self = Self::recipe(&self.root, self.db.as_deref(), agent, sentence, estimate);
                }
            }
        }
    }

    /// Starts the job on a thread of its own. `false` when it runs
    /// already: one run per project at a time.
    pub fn start(&mut self) -> bool {
        if self.step == Step::Running {
            return false;
        }
        self.step = Step::Running;
        self.features = match &self.kind {
            RunKind::Explain
            | RunKind::Recipe { .. }
            | RunKind::Lesson { .. }
            | RunKind::Change { .. } => None,
            RunKind::ContinueWays { keys }
            | RunKind::Update { keys }
            | RunKind::UpdateAll { keys } => Some(keys.clone()),
        };
        self.reading.clear();
        self.done.clear();
        self.used = 0;
        let cancel = Arc::new(AtomicBool::new(false));
        let events = Arc::new(Mutex::new(Vec::new()));
        let job = match &self.kind {
            RunKind::Explain => Job::new(
                &self.root,
                self.db.as_deref(),
                self.agent.clone(),
                self.estimate,
            ),
            RunKind::Lesson { path } => Job::lesson(
                &self.root,
                self.db.as_deref(),
                self.agent.clone(),
                path,
                self.estimate,
            ),
            RunKind::Change { since } => Job::change(
                &self.root,
                self.db.as_deref(),
                self.agent.clone(),
                since.as_deref(),
                self.estimate,
            ),
            RunKind::ContinueWays { .. } => Job::continue_ways(
                &self.root,
                self.db.as_deref(),
                self.agent.clone(),
                self.estimate,
            ),
            RunKind::Update { keys } => Job::update(
                &self.root,
                self.db.as_deref(),
                self.agent.clone(),
                keys.clone(),
                self.estimate,
            ),
            RunKind::UpdateAll { keys } => Job::update_all(
                &self.root,
                self.db.as_deref(),
                self.agent.clone(),
                keys.clone(),
                self.estimate,
            ),
            RunKind::Recipe { sentence } => Job::recipe(
                &self.root,
                self.db.as_deref(),
                self.agent.clone(),
                sentence,
                self.estimate,
            ),
        };
        let (stop, heard) = (cancel.clone(), events.clone());
        let working = crate::updates::busy();
        let thread = std::thread::Builder::new()
            .name("und explain".into())
            .spawn(move || {
                // No update starts while an agent works.
                let _working = working;
                // An `Err` was told as `JobEvent::Failed` already.
                let _ = job.run(&stop, |event| {
                    if let Ok(mut events) = heard.lock() {
                        events.push(event);
                    }
                });
            })
            .ok();
        if thread.is_none() {
            self.step = Step::Failed("und couldn't start the agent".to_string());
            return false;
        }
        self.thread = Some(RunThread {
            cancel,
            events,
            thread,
        });
        true
    }

    /// Esc while the agent works: no new task starts, and the agents that
    /// run are stopped. What was stored stays.
    pub fn stop(&mut self) {
        if let Some(thread) = &self.thread {
            thread.cancel.store(true, Ordering::SeqCst);
        }
    }

    /// Reads the job's new events into the run.
    pub fn poll(&mut self) -> Polled {
        let Some(thread) = &self.thread else {
            return Polled::default();
        };
        let events: Vec<JobEvent> = thread
            .events
            .lock()
            .map(|mut events| std::mem::take(&mut *events))
            .unwrap_or_default();
        let finished = thread
            .thread
            .as_ref()
            .is_none_or(|thread| thread.is_finished());
        let stopped = thread.cancel.load(Ordering::SeqCst);
        let mut polled = Polled::default();
        for event in events {
            match event {
                JobEvent::FeaturesStored(keys) => {
                    self.features = Some(keys);
                    polled.stored = true;
                }
                JobEvent::Gone(keys) => {
                    polled.gone.extend(keys);
                    polled.stored = true;
                }
                JobEvent::Reading(key) => self.reading.push(key),
                JobEvent::WayStored(key) => {
                    self.reading.retain(|k| *k != key);
                    self.done.push(key);
                    polled.stored = true;
                }
                JobEvent::WayFailed(key, _) => self.reading.retain(|k| *k != key),
                JobEvent::Tokens { used, .. } => self.used = used,
                JobEvent::Done(report) => {
                    self.used = report.used;
                    polled.ended = Some(match &self.kind {
                        RunKind::Lesson { .. } => match report.lesson {
                            Some(lesson) => {
                                polled.stored = true;
                                Ended::Lesson(lesson)
                            }
                            None => {
                                self.step = Step::Failed(
                                    "something went wrong, so und stopped the agent".to_string(),
                                );
                                Ended::Failed
                            }
                        },
                        RunKind::Change { .. } => match report.change {
                            Some(explanation) => {
                                polled.stored = true;
                                Ended::Change(*explanation)
                            }
                            None => {
                                self.step = Step::Failed(
                                    "something went wrong, so und stopped the agent".to_string(),
                                );
                                Ended::Failed
                            }
                        },
                        RunKind::Explain
                        | RunKind::ContinueWays { .. }
                        | RunKind::Update { .. }
                        | RunKind::UpdateAll { .. }
                        | RunKind::Recipe { .. } => {
                            if let Some(said) = report.said {
                                polled.said = Some(*said);
                                polled.stored = true;
                            }
                            if (self.is_update() || self.is_continue())
                                && !report.stopped
                                && report.ways.is_empty()
                                && !report.failed.is_empty()
                            {
                                self.step = Step::Failed(strip_controls(&report.failed[0].1));
                                Ended::Failed
                            } else {
                                Ended::Features
                            }
                        }
                    });
                }
                JobEvent::Failed(why) => {
                    polled.ended = Some(
                        if stopped
                            && (self.features.is_none()
                                || self.is_update()
                                || self.is_continue()
                                || self.is_recipe())
                        {
                            Ended::Stopped
                        } else {
                            self.step = Step::Failed(strip_controls(&why));
                            Ended::Failed
                        },
                    );
                }
            }
        }
        // A thread that ended without a word: und itself failed.
        if finished && polled.ended.is_none() {
            polled.ended = Some(if stopped && self.features.is_none() {
                Ended::Stopped
            } else if self.features.is_some() {
                Ended::Features
            } else {
                self.step =
                    Step::Failed("something went wrong, so und stopped the agent".to_string());
                Ended::Failed
            });
        }
        if polled.ended.is_some() {
            self.reading.clear();
            if let Some(mut thread) = self.thread.take() {
                if let Some(handle) = thread.thread.take() {
                    let _ = handle.join();
                }
            }
        }
        polled
    }

    /// The run as it is now, for the painter: it holds no borrow.
    pub fn now(&self) -> RunNow {
        let updating = match &self.kind {
            RunKind::Explain
            | RunKind::Recipe { .. }
            | RunKind::Lesson { .. }
            | RunKind::Change { .. } => Vec::new(),
            RunKind::ContinueWays { keys }
            | RunKind::Update { keys }
            | RunKind::UpdateAll { keys } => keys.clone(),
        };
        RunNow {
            kind: self.kind.clone(),
            agent_name: self.agent_name.clone(),
            estimate: self.estimate,
            used: self.used,
            step: self.step.clone(),
            features_known: self.features.is_some() || self.is_update() || self.is_continue(),
            reading: self.reading.last().cloned(),
            done: self.done.clone(),
            is_update: self.is_update(),
            is_continue: self.is_continue(),
            updating,
            out_of_date: None,
        }
    }
}

/// A run at one moment (`ExplainRun::now`), or board B6's out-of-date
/// prompt (`RunNow::out_of_date`) when no run is active.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunNow {
    pub kind: RunKind,
    pub agent_name: String,
    pub estimate: usize,
    pub used: usize,
    pub step: Step,
    /// Task A's answer is stored (or this is an update of stored features):
    /// the picture by feature shows.
    pub features_known: bool,
    /// The feature whose way is being read, the latest one started.
    pub reading: Option<String>,
    pub done: Vec<String>,
    /// `true` while updating out-of-date features (`RunKind::Update`).
    pub is_update: bool,
    /// `true` while finishing missing ways after a stopped run (`RunKind::ContinueWays`).
    pub is_continue: bool,
    /// The stale or missing features being read, so only these dim or mark
    /// while unchanged or already-explained features keep their own look.
    pub updating: Vec<String>,
    /// Board B6's out-of-date state when no agent run is active.
    pub out_of_date: Option<OutOfDate>,
}

impl RunNow {
    /// Board B6's out-of-date state carried into the frame without an
    /// active run.
    pub fn out_of_date(out: OutOfDate) -> Self {
        Self {
            kind: RunKind::Explain,
            agent_name: String::new(),
            estimate: out.estimate as usize,
            used: 0,
            step: Step::Offer,
            features_known: true,
            reading: None,
            done: Vec::new(),
            is_update: false,
            is_continue: false,
            updating: Vec::new(),
            out_of_date: Some(out),
        }
    }

    /// The picture's progress, while a project-explain agent works.
    /// File-lesson and change runs return `None` so the picture is never dimmed.
    pub fn progress(&self) -> Option<Progress<'_>> {
        if let Some(out) = &self.out_of_date {
            return Some(Progress::OutOfDate(out));
        }
        if self.step != Step::Running
            || matches!(self.kind, RunKind::Lesson { .. } | RunKind::Change { .. })
        {
            return None;
        }
        if self.is_update {
            return Some(Progress::Updating {
                updating: &self.updating,
                reading: self.reading.as_deref(),
                done: &self.done,
            });
        }
        if self.is_continue {
            return Some(Progress::Continuing {
                missing: &self.updating,
                reading: self.reading.as_deref(),
                done: &self.done,
            });
        }
        Some(match (self.features_known, &self.reading) {
            (false, _) => Progress::Waiting,
            (true, Some(key)) => Progress::Reading {
                key,
                done: &self.done,
            },
            (true, None) => Progress::Done(&self.done),
        })
    }

    /// The key row of the run (`None` for board B6, which draws its own
    /// Update / Later row from `Progress::OutOfDate`).
    pub fn row(&self) -> Option<RunRow<'_>> {
        if self.out_of_date.is_some() {
            return None;
        }
        let target = match &self.kind {
            RunKind::Lesson { path } => RunTarget::Lesson(path),
            RunKind::Change { .. } => RunTarget::Change,
            RunKind::Recipe { .. } => RunTarget::Recipe,
            RunKind::Explain
            | RunKind::ContinueWays { .. }
            | RunKind::Update { .. }
            | RunKind::UpdateAll { .. } => RunTarget::Project,
        };
        Some(match &self.step {
            Step::Offer => RunRow::Offer {
                agent: &self.agent_name,
                estimate: self.estimate,
                target,
            },
            Step::Running => RunRow::Working {
                agent: &self.agent_name,
                used: self.used,
                estimate: self.estimate,
                target,
            },
            Step::Failed(error) => RunRow::Failed { error },
        })
    }
}

/// A fake agent made from the system's own tools, for the tests here and
/// the clip: no test starts a real agent. It picks what to do by the
/// feature key in the task, as the fake agents of the job's own tests.
#[cfg(test)]
pub(crate) mod fake {
    use std::fs;
    use std::path::{Path, PathBuf};

    use und_core::agents::AgentCommand;

    /// The keys of the canned answer `good.json`, in its order.
    pub const KEYS: [&str; 3] = [
        "uploading-a-video",
        "looking-at-past-scans",
        "keeping-scans-on-the-server",
    ];

    /// One thing a fake agent does.
    #[derive(Clone)]
    pub enum Step {
        /// Prints the canned answer `good.json` (task A) or
        /// `way-<key>.json`.
        Answer,
        /// Prints the contents of an arbitrary file (such as a canned lesson
        /// JSON answer).
        Print(PathBuf),
        /// Prints the canned update answer `update-<key>.json`.
        Update,
        /// Prints the canned recipe fixture file (e.g. `recipe-subway.json`).
        Recipe(&'static str),
        /// Appends the matched feature key (or "task-a") to this file.
        Log(PathBuf),
        /// Waits 30 seconds.
        Hang,
        /// Waits until this file exists.
        WaitFor(PathBuf),
        /// Says why on its error output and ends with a failure.
        Fail,
        /// Appends its own process id to the file (Unix only).
        #[cfg(unix)]
        RecordPid(PathBuf),
    }

    fn text(path: &Path) -> String {
        path.to_str().unwrap().to_string()
    }

    fn answers() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../core/tests/explain")
    }

    /// Writes the fake agent into `folder`: `task_a` for task A, and
    /// `ways` for each key's task B (a key not named answers).
    pub fn agent(folder: &Path, task_a: &[Step], ways: &[(&str, Vec<Step>)]) -> AgentCommand {
        fs::create_dir_all(folder).unwrap();
        let answer = |key: Option<&str>| {
            answers().join(match key {
                Some(key) => format!("way-{key}.json"),
                None => "good.json".to_string(),
            })
        };
        let update_answer = |key: Option<&str>| {
            answers().join(match key {
                Some(key) => format!("update-{key}.json"),
                None => "good.json".to_string(),
            })
        };
        let all: Vec<(&str, Vec<Step>)> = KEYS
            .iter()
            .map(|key| {
                let steps = ways
                    .iter()
                    .find(|(k, _)| k == key)
                    .map_or(vec![Step::Answer], |(_, steps)| steps.clone());
                (*key, steps)
            })
            .collect();
        if cfg!(windows) {
            let mut label = 0;
            let mut render = |steps: &[Step], key: Option<&str>| {
                let mut lines = Vec::new();
                for step in steps {
                    match step {
                        Step::Answer => lines.push(format!("type \"{}\"", text(&answer(key)))),
                        Step::Print(file) => lines.push(format!("type \"{}\"", text(file))),
                        Step::Update => {
                            lines.push(format!("type \"{}\"", text(&update_answer(key))))
                        }
                        Step::Recipe(file) => {
                            lines.push(format!("type \"{}\"", text(&answers().join(file))))
                        }
                        Step::Log(file) => lines.push(format!(
                            "echo {}>> \"{}\"",
                            key.unwrap_or("task-a"),
                            text(file)
                        )),
                        Step::Hang => lines.push("ping -n 30 127.0.0.1 >nul".to_string()),
                        Step::WaitFor(file) => {
                            label += 1;
                            lines.push(format!(":wait{label}"));
                            lines.push(format!("if exist \"{}\" goto done{label}", text(file)));
                            lines.push("ping -n 2 127.0.0.1 >nul".to_string());
                            lines.push(format!("goto wait{label}"));
                            lines.push(format!(":done{label}"));
                        }
                        Step::Fail => {
                            lines.push("echo the model is not available 1>&2".to_string());
                            lines.push("exit /b 3".to_string());
                        }
                        #[cfg(unix)]
                        Step::RecordPid(_) => unreachable!(),
                    }
                }
                lines.push("exit /b 0".to_string());
                lines.join("\r\n")
            };
            let mut script = String::from("@echo off\r\n");
            for (at, (key, _)) in all.iter().enumerate() {
                script.push_str(&format!(
                    "findstr /C:\"key: {key}\" \"%~1\" >nul && goto key{at}\r\n"
                ));
            }
            script.push_str(&render(task_a, None));
            script.push_str("\r\n");
            for (at, (key, steps)) in all.iter().enumerate() {
                script.push_str(&format!(":key{at}\r\n{}\r\n", render(steps, Some(key))));
            }
            let path = folder.join("fake.cmd");
            fs::write(&path, script).unwrap();
            AgentCommand::Other(vec![text(&path), "{task_file}".into()])
        } else {
            let render = |steps: &[Step], key: Option<&str>| {
                let mut lines = Vec::new();
                for step in steps {
                    lines.push(match step {
                        Step::Answer => format!("cat '{}'", text(&answer(key))),
                        Step::Print(file) => format!("cat '{}'", text(file)),
                        Step::Update => format!("cat '{}'", text(&update_answer(key))),
                        Step::Recipe(file) => format!("cat '{}'", text(&answers().join(file))),
                        Step::Log(file) => {
                            format!("echo '{}' >> '{}'", key.unwrap_or("task-a"), text(file))
                        }
                        Step::Hang => "sleep 30".to_string(),
                        Step::WaitFor(file) => {
                            format!("while [ ! -e '{}' ]; do sleep 0.02; done", text(file))
                        }
                        Step::Fail => "echo 'the model is not available' >&2; exit 3".to_string(),
                        #[cfg(unix)]
                        Step::RecordPid(file) => format!("echo $$ >> '{}'", text(file)),
                    });
                }
                lines.push(":".to_string());
                lines.join("\n")
            };
            let mut script = String::from("task=$(cat)\ncase \"$task\" in\n");
            for (key, steps) in &all {
                script.push_str(&format!(
                    "  *\"key: {key}\"*)\n{}\n  ;;\n",
                    render(steps, Some(key))
                ));
            }
            script.push_str(&format!("  *)\n{}\n  ;;\nesac\n", render(task_a, None)));
            let path = folder.join("fake.sh");
            fs::write(&path, script).unwrap();
            AgentCommand::Other(vec!["sh".into(), text(&path)])
        }
    }
}

/// A frame of `state`'s open picture for `root`, for window tests.
#[cfg(test)]
pub(crate) fn tests_frame_for_window(
    state: &crate::canvas::parts::PartsState,
    root: &Path,
) -> crate::canvas::parts_frame::Frame {
    let picture = state.picture(root).expect("picture loaded");
    tests::frame_of(state, &picture)
}

#[cfg(test)]
mod tests {
    use super::fake::{self, Step as Does, KEYS};
    use super::*;
    use crate::canvas::parts::{sample, FeatureKey, PartsPicture, PartsState};
    use crate::canvas::parts_frame::with_commas;
    use crate::canvas::parts_frame::{
        build_frame, ActionKey, DrawOp, Frame, FrameInput, PartsColors, Thing, FIRST_CAMERA,
    };
    use crate::canvas::parts_svg::{fonts_folder, FontMeasure};
    use crate::theme::{AgentChoice, ThemeTokens};
    use std::rc::Rc;
    use std::time::{Duration, Instant};

    fn command(words: &[&str]) -> AgentCommand {
        AgentCommand::Other(words.iter().map(|w| w.to_string()).collect())
    }

    fn settings(spend: SpendRule, agent: AgentChoice) -> AppSettings {
        AppSettings {
            spend,
            agent,
            ..AppSettings::default()
        }
    }

    #[test]
    fn with_no_agent_nothing_is_offered_and_nothing_spent() {
        let root = std::env::temp_dir();
        // "no agent" in the settings, and no agent found on this computer.
        for agent in [
            AgentChoice::Off,
            AgentChoice::Auto,
            AgentChoice::Command(vec![]),
        ] {
            for spend in [
                SpendRule::AskOncePerProject,
                SpendRule::AskEveryTime,
                SpendRule::GoAhead,
            ] {
                let start = start_for(&settings(spend, agent.clone()), &[], &root);
                assert!(matches!(start, Start::Nothing), "{agent:?} {spend:?}");
            }
        }
    }

    #[test]
    fn each_spend_rule_offers_or_runs_as_it_says() {
        let root = std::env::temp_dir();
        let mine = AgentChoice::Command(vec!["my-agent".into()]);
        let every = settings(SpendRule::AskEveryTime, mine.clone());
        assert!(matches!(start_for(&every, &[], &root), Start::Offer(_)));
        let go = settings(SpendRule::GoAhead, mine.clone());
        assert!(matches!(start_for(&go, &[], &root), Start::Run(_)));

        // Ask once for each project: after one yes, a second visit starts
        // at once; another agent, or another project, asks again.
        let mut once = settings(SpendRule::AskOncePerProject, mine.clone());
        assert!(matches!(start_for(&once, &[], &root), Start::Offer(_)));
        once.allow_explain(&root, &command(&["my-agent"]));
        assert!(matches!(start_for(&once, &[], &root), Start::Run(_)));
        let other = root.join("und-another-project");
        assert!(matches!(start_for(&once, &[], &other), Start::Offer(_)));
        once.agent = AgentChoice::Command(vec!["their-agent".into()]);
        assert!(matches!(start_for(&once, &[], &root), Start::Offer(_)));
        // A yes does not carry over to "ask me every time".
        let mut every = every;
        every.allow_explain(&root, &command(&["my-agent"]));
        assert!(matches!(start_for(&every, &[], &root), Start::Offer(_)));
    }

    #[test]
    fn numbers_get_commas() {
        assert_eq!(with_commas(0), "0");
        assert_eq!(with_commas(950), "950");
        assert_eq!(with_commas(3000), "3,000");
        assert_eq!(with_commas(1234567), "1,234,567");
    }

    /// A frame of the picture as the app draws it, 1424 by 838.
    pub(crate) fn frame_of(state: &PartsState, picture: &PartsPicture) -> Frame {
        let colors = PartsColors::of(&ThemeTokens::static_noir());
        let mode = state.mode_now();
        let (scene, words) = mode.scene(picture);
        let room = (1424.0, 838.0);
        build_frame(
            &FrameInput {
                scene,
                words,
                camera: FIRST_CAMERA,
                colors: &colors,
                size: room,
                t: 30.0,
                reduce_motion: true,
                pointer: None,
                press: None,
                follow: [None; 3],
                mode: mode.with(picture, room.0, true),
            },
            &FontMeasure::new(&fonts_folder()),
        )
    }

    fn texts(frame: &Frame, what: impl Fn(Thing) -> bool) -> String {
        frame
            .ops
            .iter()
            .filter(|op| what(op.what()))
            .filter_map(|op| match op {
                DrawOp::Text { text, .. } => Some(text.as_str()),
                _ => None,
            })
            .collect::<Vec<_>>()
            .join(" ")
    }

    fn keys(frame: &Frame) -> Vec<ActionKey> {
        frame
            .ops
            .iter()
            .filter_map(|op| match op.what() {
                Thing::Key(key) => Some(key),
                _ => None,
            })
            .collect()
    }

    /// The scanned webapp in its own folder, open on the exact picture, and
    /// a folder for the fake agent.
    fn opened(name: &str) -> (PathBuf, Arc<GraphIndex>, PartsState, PathBuf) {
        let (root, index, picture) = sample::webapp_copy(name);
        let mut state = PartsState::new();
        state.open(&root, Some(picture));
        let folder = root.with_extension("agent");
        let _ = std::fs::remove_dir_all(&folder);
        (root, index, state, folder)
    }

    fn picture(state: &PartsState, root: &Path) -> Rc<PartsPicture> {
        state.picture(root).unwrap()
    }

    /// Reads the run's news until `until` holds, for at most a minute.
    fn poll_until(
        state: &mut PartsState,
        index: &GraphIndex,
        mut until: impl FnMut(&PartsState, Polled) -> bool,
    ) {
        let began = Instant::now();
        loop {
            let polled = state.poll_explain(index, "scan-videos");
            if until(state, polled) {
                return;
            }
            assert!(began.elapsed() < Duration::from_secs(60), "waited a minute");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn the_offer_names_the_agent_and_the_estimate() {
        let (root, _, mut state, folder) = opened("offer");
        let agent = fake::agent(&folder, &[Does::Answer], &[]);
        state.begin_explain(ExplainRun::offer(&root, None, agent));
        let run = state.explain.as_ref().unwrap();
        assert!(run.estimate > 1000, "{}", run.estimate);
        let frame = frame_of(&state, &picture(&state, &root));
        // Board B1: the exact picture with its own headline, and the row.
        assert_eq!(
            keys(&frame),
            [ActionKey::Explain, ActionKey::NotNow, ActionKey::OtherAgent]
        );
        assert_eq!(
            texts(&frame, |what| matches!(what, Thing::KeyWords(_))),
            "Explain it Not now Other agent"
        );
        let tail = texts(&frame, |what| what == Thing::KeyTail(ActionKey::Explain));
        // Another command is named as the person's command, not by its
        // program (here `sh`).
        assert_eq!(run.agent_name, "your command");
        assert_eq!(
            tail,
            format!(
                "your command reads it, about {} tokens",
                with_commas(run.estimate)
            )
        );
        let line = texts(&frame, |what| what == Thing::TopLine);
        assert!(line.contains("scan-videos"), "{line}");
        // Esc: the exact picture with its usual keys; A: the agent screen.
        assert_eq!(
            state.explain_key("a"),
            Some(FeatureKey::Press(ActionKey::OtherAgent))
        );
        assert_eq!(
            state.explain_key("escape"),
            Some(FeatureKey::Press(ActionKey::NotNow))
        );
        assert!(state.end_explain());
        let frame = frame_of(&state, &picture(&state, &root));
        assert_eq!(
            keys(&frame),
            [ActionKey::Main, ActionKey::Quiz, ActionKey::AddScreen]
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// The whole run with the fake agent, step by step: each task waits
    /// for a file the test writes, so every state can be looked at.
    #[test]
    fn the_picture_fills_in_feature_by_feature_and_ends_on_board_b3() {
        let (root, index, mut state, folder) = opened("flow");
        let gate = |name: &str| folder.join(format!("go-{name}"));
        let ways: Vec<(&str, Vec<Does>)> = KEYS
            .iter()
            .map(|key| (*key, vec![Does::WaitFor(gate(key)), Does::Answer]))
            .collect();
        let agent = fake::agent(&folder, &[Does::WaitFor(gate("a")), Does::Answer], &ways);
        state.begin_explain(ExplainRun::offer(&root, None, agent));
        assert_eq!(
            state.explain_key("enter"),
            Some(FeatureKey::Press(ActionKey::Explain))
        );
        assert!(state.explain.as_mut().unwrap().start());
        // One run per project at a time.
        assert!(!state.explain.as_mut().unwrap().start());

        // Task A: the exact picture, dim, the headline says who reads.
        let now = state.mode_now().run.unwrap();
        assert_eq!(now.progress(), Some(Progress::Waiting));
        let frame = frame_of(&state, &picture(&state, &root));
        assert_eq!(
            texts(&frame, |what| what == Thing::TopLine),
            format!(
                "{} is reading your code to see what this project does",
                now.agent_name
            )
        );
        assert_eq!(keys(&frame), [ActionKey::Stop]);
        assert_eq!(
            texts(&frame, |what| what == Thing::Mark),
            crate::canvas::parts_features::RUNNING_SAVED_NOTE
        );
        assert!(
            texts(&frame, |what| what == Thing::KeyTail(ActionKey::Stop)).ends_with("tokens used")
        );
        assert_eq!(
            state.explain_key("escape"),
            Some(FeatureKey::Press(ActionKey::Stop))
        );

        // The features are stored: the picture by feature, the first two
        // being read (two at a time).
        std::fs::write(gate("a"), "").unwrap();
        poll_until(&mut state, &index, |state, _| {
            state
                .mode_now()
                .run
                .is_some_and(|run| run.reading.is_some())
        });
        assert!(state.shows_by_feature());
        let mut seen = vec!["waiting".to_string()];
        let mut used = 0;
        for key in KEYS {
            let now = state.mode_now().run.unwrap();
            assert!(now.features_known);
            seen.push(format!("reading, {} done", now.done.len()));
            let frame = frame_of(&state, &picture(&state, &root));
            assert_eq!(
                texts(&frame, |what| what == Thing::Mark),
                crate::canvas::parts_features::RUNNING_SAVED_NOTE
            );
            let tail = texts(&frame, |what| what == Thing::KeyTail(ActionKey::Stop));
            assert!(tail.ends_with("tokens used"), "{tail}");
            let feature_names = texts(&frame, |what| matches!(what, Thing::FeatureName(_)));
            assert!(!feature_names.is_empty());
            // Its way comes in: one more feature is done.
            std::fs::write(gate(key), "").unwrap();
            let before = now.done.len();
            poll_until(&mut state, &index, |state, polled| {
                polled.ended.is_some()
                    || state
                        .mode_now()
                        .run
                        .is_some_and(|run| run.done.len() > before)
            });
            if let Some(run) = state.mode_now().run {
                assert!(run.done.contains(&key.to_string()), "{key}");
                assert!(run.used >= used);
                used = run.used;
            }
        }
        poll_until(&mut state, &index, |state, _| state.explain.is_none());
        // Board B3 with the lead feature: the agent's own words.
        assert!(state.shows_by_feature());
        let frame = frame_of(&state, &picture(&state, &root));
        // Right after explain finishes cleanly, the quiet mark confirms it is saved.
        assert_eq!(
            texts(&frame, |what| what == Thing::Mark),
            crate::canvas::parts_features::JUST_SAVED_NOTE
        );
        assert!(keys(&frame).contains(&ActionKey::Walk));
        assert_eq!(
            seen,
            [
                "waiting",
                "reading, 0 done",
                "reading, 1 done",
                "reading, 2 done"
            ]
        );
        let _ = std::fs::remove_dir_all(&root);
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[test]
    fn esc_stops_the_agent_and_keeps_what_was_stored() {
        let (root, index, mut state, folder) = opened("stop");
        #[cfg(unix)]
        let pids = folder.join("pids");
        let hang = vec![
            #[cfg(unix)]
            Does::RecordPid(pids.clone()),
            Does::Hang,
        ];
        let ways: Vec<(&str, Vec<Does>)> = KEYS.iter().map(|key| (*key, hang.clone())).collect();
        let agent = fake::agent(&folder, &[Does::Answer], &ways);
        state.begin_explain(ExplainRun::offer(&root, None, agent));
        assert!(state.explain.as_mut().unwrap().start());
        poll_until(&mut state, &index, |state, _| {
            state
                .mode_now()
                .run
                .is_some_and(|run| run.reading.is_some())
        });
        #[cfg(unix)]
        let started: Vec<u32> = {
            let began = Instant::now();
            loop {
                let text = std::fs::read_to_string(&pids).unwrap_or_default();
                if !text.trim().is_empty() {
                    break text.lines().filter_map(|l| l.trim().parse().ok()).collect();
                }
                assert!(began.elapsed() < Duration::from_secs(30));
                std::thread::sleep(Duration::from_millis(10));
            }
        };
        state.explain.as_mut().unwrap().stop();
        poll_until(&mut state, &index, |state, _| state.explain.is_none());
        // The features stay: board B3 shows them, with no way read.
        assert!(state.shows_by_feature());
        let features = state.features().expect("the features stay");
        assert_eq!(features.said.explained.features.len(), 3);
        #[cfg(unix)]
        for pid in started {
            let alive = std::process::Command::new("kill")
                .args(["-0", &pid.to_string()])
                .stderr(std::process::Stdio::null())
                .status()
                .unwrap()
                .success();
            assert!(!alive, "the agent {pid} still runs");
        }
        let _ = std::fs::remove_dir_all(&root);
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[test]
    fn a_failing_agent_says_why_and_offers_to_try_again() {
        let (root, index, mut state, folder) = opened("fails");
        let agent = fake::agent(&folder, &[Does::Fail], &[]);
        state.begin_explain(ExplainRun::offer(&root, None, agent));
        assert!(state.explain.as_mut().unwrap().start());
        poll_until(&mut state, &index, |_, polled| polled.ended.is_some());
        let run = state.explain.as_ref().expect("the failed run stays");
        let Step::Failed(why) = &run.step else {
            panic!("{:?}", run.step);
        };
        assert!(!why.is_empty());
        let frame = frame_of(&state, &picture(&state, &root));
        let colors = PartsColors::of(&ThemeTokens::static_noir());
        let line: Vec<_> = frame
            .ops
            .iter()
            .filter(|op| op.what() == Thing::TopLine)
            .collect();
        assert!(!line.is_empty());
        for op in line {
            if let DrawOp::Text { color, .. } = op {
                assert_eq!(*color, colors.claim, "the error is in the agent's red");
            }
        }
        assert_eq!(texts(&frame, |what| what == Thing::TopLine), why.as_str());
        assert_eq!(keys(&frame), [ActionKey::TryAgain, ActionKey::ShowExact]);
        assert_eq!(
            texts(&frame, |what| matches!(what, Thing::KeyWords(_))),
            "Try again Not now"
        );
        assert_eq!(
            state.explain_key("enter"),
            Some(FeatureKey::Press(ActionKey::TryAgain))
        );
        // The second button says what it does: the exact picture is
        // already on screen. Try again runs it again; Esc closes it.
        assert!(state.explain.as_mut().unwrap().start());
        poll_until(&mut state, &index, |_, polled| polled.ended.is_some());
        assert!(state.end_explain());
        assert!(state.explain.is_none() && !state.shows_by_feature());
        let _ = std::fs::remove_dir_all(&root);
        let _ = std::fs::remove_dir_all(&folder);
    }

    fn poll_lesson_until(
        state: &mut PartsState,
        index: &GraphIndex,
        mut until: impl FnMut(&PartsState, &Polled) -> bool,
    ) {
        let began = Instant::now();
        loop {
            let polled = state.poll_lesson(index);
            if until(state, &polled) {
                return;
            }
            assert!(began.elapsed() < Duration::from_secs(60), "waited a minute");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    fn lesson_answer_file(folder: &Path) -> PathBuf {
        std::fs::create_dir_all(folder).unwrap();
        let path = folder.join("lesson-api.json");
        let answer = r#"{"lessons":[{"path":"src/api.ts","segments":[
            {"from":1,"to":1,"text":"Imports getJson and postJson from the shared client."},
            {"from":3,"to":8,"text":"createScan and uploadVideo post new scans and video files."},
            {"from":10,"to":17,"text":"getScan, listScans, and deleteScan read or remove scans."}
        ]}]}"#;
        std::fs::write(&path, answer).unwrap();
        path
    }

    #[test]
    fn lesson_run_offers_runs_without_dimming_and_auto_starts_walk() {
        use crate::canvas::parts::WayAt;
        use crate::canvas::parts_tray::BlockCode;
        use und_core::layout_parts::BlockRef;

        let (root, index, mut state, folder) = opened("lesson-flow");
        let pic = picture(&state, &root);
        let api_path = "src/api.ts";
        let api_block =
            pic.words
                .file_ids
                .iter()
                .enumerate()
                .find_map(|(g, slabs)| {
                    slabs.iter().enumerate().find_map(|(s, id)| {
                        (id == api_path && !pic.scene.grounds[g].slabs[s].blocks.is_empty())
                            .then_some(BlockRef {
                                ground: g,
                                slab: s,
                                block: 0,
                            })
                    })
                })
                .expect("api block");
        let api_text = std::fs::read_to_string(root.join(api_path)).unwrap();
        state.can_offer = true;
        state.open_block_code(BlockCode::of(api_block, api_path, &api_text, None, None));
        state.set_file_lesson(api_path, None);
        assert_eq!(state.file_key(), Some(ActionKey::ExplainFile));

        let answer = lesson_answer_file(&folder);
        let gate = folder.join("go-lesson");
        let agent = fake::agent(
            &folder,
            &[Does::WaitFor(gate.clone()), Does::Print(answer)],
            &[],
        );
        let run = ExplainRun::offer_lesson(&root, None, api_path, agent);
        assert_eq!(
            run.kind,
            RunKind::Lesson {
                path: api_path.to_string()
            }
        );
        assert!(run.estimate > 0, "estimate should be positive");
        assert!(state.begin_lesson_explain(run));

        // Offer frame: mono path in TopLine, RunRow keys, not dimmed.
        let offer_frame = frame_of(&state, &pic);
        assert_eq!(
            keys(&offer_frame),
            [ActionKey::Explain, ActionKey::NotNow, ActionKey::OtherAgent]
        );
        assert!(offer_frame.ops.iter().any(|op| matches!(
            op,
            DrawOp::Text {
                text,
                mono: true,
                what: Thing::TopLine,
                ..
            } if text == api_path
        )));
        assert_eq!(state.mode_now().run.unwrap().progress(), None);

        // Start running: TopLine updates, Stop button shown, progress is still None (no dimming).
        assert!(state.lesson_run.as_mut().unwrap().start());
        let running_now = state.mode_now().run.unwrap();
        assert_eq!(running_now.step, Step::Running);
        assert_eq!(running_now.progress(), None);
        let working_frame = frame_of(&state, &pic);
        assert_eq!(keys(&working_frame), [ActionKey::Stop]);
        assert!(working_frame.ops.iter().any(|op| matches!(
            op,
            DrawOp::Text {
                text,
                mono: true,
                what: Thing::TopLine,
                ..
            } if text == api_path
        )));

        // Release the gate and wait for completion: walk starts automatically.
        std::fs::write(&gate, "").unwrap();
        poll_lesson_until(&mut state, &index, |state, polled| {
            polled.ended.is_some() && state.lesson_run.is_none()
        });
        assert_eq!(
            state.follow.map(|f| (f.way, f.stop)),
            Some((WayAt::Lesson, 0))
        );
        // Lesson is stored in SQLite.
        let store = Store::open(&Store::default_path(&root)).unwrap();
        let stored = und_core::enrich::lesson_of(&store, &root, api_path)
            .unwrap()
            .expect("lesson persisted in SQLite");
        assert_eq!(stored.parts.len(), 3);

        // Ending the walk returns to the code tray with WalkFile now offered.
        assert!(state.end_lesson_walk(false));
        assert_eq!(state.block_code_at(), Some(api_block));
        assert_eq!(state.file_key(), Some(ActionKey::WalkFile));

        let _ = std::fs::remove_dir_all(&root);
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[test]
    fn lesson_run_stop_and_failure_preserve_code_tray_and_allow_retry() {
        use crate::canvas::parts_tray::BlockCode;
        use und_core::layout_parts::BlockRef;

        let (root, index, mut state, folder) = opened("lesson-stop-fail");
        let pic = picture(&state, &root);
        let api_path = "src/api.ts";
        let api_block =
            pic.words
                .file_ids
                .iter()
                .enumerate()
                .find_map(|(g, slabs)| {
                    slabs.iter().enumerate().find_map(|(s, id)| {
                        (id == api_path && !pic.scene.grounds[g].slabs[s].blocks.is_empty())
                            .then_some(BlockRef {
                                ground: g,
                                slab: s,
                                block: 0,
                            })
                    })
                })
                .expect("api block");
        let api_text = std::fs::read_to_string(root.join(api_path)).unwrap();
        state.can_offer = true;
        state.open_block_code(BlockCode::of(api_block, api_path, &api_text, None, None));
        state.set_file_lesson(api_path, None);

        // 1. Stop a hanging lesson run: clears lesson_run, keeps code tray, stores nothing.
        let hanging = fake::agent(&folder, &[Does::Hang], &[]);
        assert!(
            state.begin_lesson_explain(ExplainRun::offer_lesson(&root, None, api_path, hanging))
        );
        assert!(state.lesson_run.as_mut().unwrap().start());
        state.lesson_run.as_mut().unwrap().stop();
        poll_lesson_until(&mut state, &index, |state, polled| {
            matches!(polled.ended, Some(Ended::Stopped)) && state.lesson_run.is_none()
        });
        assert!(state.follow.is_none());
        assert_eq!(state.block_code_at(), Some(api_block));
        assert_eq!(state.file_key(), Some(ActionKey::ExplainFile));

        // 2. Failing lesson run: shows red error, offers TryAgain & ShowExact,
        //    and changing agent preserves RunKind::Lesson.
        let failing = fake::agent(&folder, &[Does::Fail], &[]);
        assert!(
            state.begin_lesson_explain(ExplainRun::offer_lesson(&root, None, api_path, failing))
        );
        assert!(state.lesson_run.as_mut().unwrap().start());
        poll_lesson_until(&mut state, &index, |_, polled| {
            matches!(polled.ended, Some(Ended::Failed))
        });
        let failed = state.lesson_run.as_ref().expect("failed run stays");
        assert!(matches!(failed.step, Step::Failed(_)));
        let frame = frame_of(&state, &pic);
        assert_eq!(keys(&frame), [ActionKey::TryAgain, ActionKey::ShowExact]);
        assert_eq!(
            state.explain_key("enter"),
            Some(FeatureKey::Press(ActionKey::TryAgain))
        );

        let other = AgentCommand::Other(vec!["other-agent".into()]);
        state.lesson_run.as_mut().unwrap().change_agent(other);
        assert_eq!(
            state.lesson_run.as_ref().unwrap().kind,
            RunKind::Lesson {
                path: api_path.to_string()
            }
        );
        assert_eq!(state.lesson_run.as_ref().unwrap().step, Step::Offer);
        assert!(state.end_lesson_explain());
        assert_eq!(state.block_code_at(), Some(api_block));

        let _ = std::fs::remove_dir_all(&root);
        let _ = std::fs::remove_dir_all(&folder);
    }

    fn git_in(root: &Path, args: &[&str]) {
        let done = std::process::Command::new("git")
            .args([
                "-c",
                "user.name=Test",
                "-c",
                "user.email=test@example.com",
                "-c",
                "commit.gpgsign=false",
            ])
            .args(args)
            .current_dir(root)
            .output()
            .expect("git is installed");
        assert!(
            done.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&done.stderr)
        );
    }

    #[test]
    fn change_run_offers_runs_fake_agent_returns_explanation_and_populates_change_way() {
        use crate::canvas::parts_follow::change_way;
        use und_core::explain::change_explanation_of;

        let (root, index, state, folder) = opened("change-run");
        let pic = picture(&state, &root);
        git_in(&root, &["init", "-q"]);
        git_in(&root, &["add", "-A"]);
        git_in(&root, &["commit", "-q", "-m", "Initial commit"]);

        let api_file = root.join("src/api.ts");
        let api_before = std::fs::read_to_string(&api_file).unwrap();
        std::fs::write(
            &api_file,
            format!("{api_before}\nexport const apiRev = 2;\n"),
        )
        .unwrap();
        let client_file = root.join("src/client.ts");
        let client_before = std::fs::read_to_string(&client_file).unwrap();
        std::fs::write(
            &client_file,
            format!("{client_before}\nexport const clientRev = 2;\n"),
        )
        .unwrap();

        std::fs::create_dir_all(&folder).unwrap();
        let answer_file = folder.join("change-answer.json");
        std::fs::write(
            &answer_file,
            r#"{"summary":"Adds revision constants to the API and client modules.","parts":[{"part":1,"text":"Adds apiRev to mark the API revision."}]}"#,
        )
        .unwrap();

        let agent = fake::agent(&folder, &[Does::Print(answer_file)], &[]);
        let mut run =
            ExplainRun::offer_change(&root, None, Some("HEAD".to_string()), agent.clone());
        assert_eq!(
            run.kind,
            RunKind::Change {
                since: Some("HEAD".to_string())
            }
        );
        assert!(run.estimate > 0, "estimate should be positive");
        let offer_now = run.now();
        assert_eq!(offer_now.progress(), None);
        assert!(matches!(
            offer_now.row(),
            Some(RunRow::Offer {
                target: RunTarget::Change,
                ..
            })
        ));

        // Changing agent preserves RunKind::Change.
        run.change_agent(command(&["other-agent"]));
        assert_eq!(
            run.kind,
            RunKind::Change {
                since: Some("HEAD".to_string())
            }
        );
        assert_eq!(run.step, Step::Offer);
        run.change_agent(agent);

        assert!(run.start());
        let running_now = run.now();
        assert_eq!(running_now.step, Step::Running);
        assert_eq!(running_now.progress(), None);
        assert!(matches!(
            running_now.row(),
            Some(RunRow::Working {
                target: RunTarget::Change,
                ..
            })
        ));

        let began = Instant::now();
        let explanation = loop {
            let polled = run.poll();
            if let Some(ended) = polled.ended {
                match ended {
                    Ended::Change(explained) => break explained,
                    other => panic!("expected Ended::Change, got {other:?}"),
                }
            }
            assert!(began.elapsed() < Duration::from_secs(60), "waited a minute");
            std::thread::sleep(Duration::from_millis(10));
        };
        assert_eq!(
            explanation.summary,
            "Adds revision constants to the API and client modules."
        );
        assert_eq!(
            explanation.parts,
            vec![
                Some("Adds apiRev to mark the API revision.".to_string()),
                None,
            ]
        );

        let store = Store::open(&Store::default_path(&root)).unwrap();
        let changes = changes_since(&root, "HEAD").unwrap();
        let parts = changed_parts(&index.impact("HEAD", &changes), &index);
        assert_eq!(
            change_explanation_of(&store, &parts).unwrap(),
            Some(explanation.clone())
        );

        // `change_way` uses the agent's sentence for stop 0 and falls back for stop 1.
        let way = change_way(&index, &pic.scene, &parts, &explanation.parts);
        assert_eq!(way.stops.len(), 2);
        assert_eq!(
            way.stops[0].said.as_deref(),
            Some("Adds apiRev to mark the API revision.")
        );
        assert_eq!(way.stops[1].said, None);

        // Failing run yields Ended::Failed and RunRow::Failed.
        let failing = fake::agent(&folder, &[Does::Fail], &[]);
        let mut fail_run = ExplainRun::offer_change(&root, None, None, failing);
        assert!(fail_run.start());
        let began = Instant::now();
        loop {
            if let Some(ended) = fail_run.poll().ended {
                assert_eq!(ended, Ended::Failed);
                break;
            }
            assert!(began.elapsed() < Duration::from_secs(60));
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(matches!(fail_run.now().row(), Some(RunRow::Failed { .. })));

        let _ = std::fs::remove_dir_all(&root);
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[test]
    fn should_auto_update_respects_spend_rule_and_60s_quiet_threshold() {
        let now = 1_000_000_i64;
        // Ask rules never auto-update, no matter how old the last save is.
        for spend in [SpendRule::AskOncePerProject, SpendRule::AskEveryTime] {
            assert!(!should_auto_update(spend, now, None));
            assert!(!should_auto_update(spend, now, Some(now - 120_000)));
            assert!(!should_auto_update(spend, now, Some(now - 10_000)));
        }
        // GoAhead auto-updates when no save was heard or the last save is >= 60s ago.
        assert!(should_auto_update(SpendRule::GoAhead, now, None));
        assert!(should_auto_update(
            SpendRule::GoAhead,
            now,
            Some(now - AUTO_UPDATE_QUIET_MS)
        ));
        assert!(should_auto_update(
            SpendRule::GoAhead,
            now,
            Some(now - AUTO_UPDATE_QUIET_MS - 1)
        ));
        // Not while files were saved less than 60s ago (or in the future).
        assert!(!should_auto_update(
            SpendRule::GoAhead,
            now,
            Some(now - AUTO_UPDATE_QUIET_MS + 1)
        ));
        assert!(!should_auto_update(SpendRule::GoAhead, now, Some(now)));
        assert!(!should_auto_update(
            SpendRule::GoAhead,
            now,
            Some(now + 5_000)
        ));
    }
}
