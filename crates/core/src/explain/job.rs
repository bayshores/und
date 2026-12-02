//! The whole explaining of a project by the user's coding agent, as one
//! job: task A (find the features), then task B for each feature (the way
//! through its code), each answer checked and stored as soon as it comes.
//! The command line runs it (`und explain --run`), and the app will.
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

use super::{apply_features_in_run, apply_way_in_run, features_task, way_task, Refused};
use crate::agents::{self, AgentCommand, Limits, RunError, RunOutput};
use crate::requests::requests_in_store;
use crate::store::{RunOutcome, Store};
use crate::view::GraphIndex;
use crate::{scan, ScanOptions};

/// How long task A may take, and each task B.
pub const FEATURES_TIMEOUT: Duration = Duration::from_secs(5 * 60);
pub const WAY_TIMEOUT: Duration = Duration::from_secs(3 * 60);
/// How many tasks B run at the same time.
pub const WAYS_AT_ONCE: usize = 2;

/// The sentence shown when the agent changed a file of the project.
pub const CHANGED_FILES: &str = "the agent changed files, und threw its answer away";
/// Why a task B that was running when the agent changed files has no way.
pub const STOPPED_FOR_CHANGED_FILES: &str = "und stopped it, because the agent changed files";
/// Why a task B that never started has no way.
const NOT_STARTED_FOR_CHANGED_FILES: &str = "und did not start it, because the agent changed files";
const NOT_STARTED_FOR_STOP: &str = "the run was stopped before it";

/// How often the stop flag is copied to the running agents.
const WATCH_TICK: Duration = Duration::from_millis(50);

/// What happens during a job, in order, for a progress line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JobEvent {
    /// Task A's answer was checked and stored: the features' keys, in the
    /// order of the picture.
    FeaturesStored(Vec<String>),
    /// The agent started task B for this feature.
    Reading(String),
    /// The way through this feature was stored.
    WayStored(String),
    /// Task B for this feature gave no way, and why, in a sentence.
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
    /// without the ones the person hid (they get no task B).
    pub features: Vec<String>,
    /// The features that got their way.
    pub ways: Vec<String>,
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
}

/// One run of the user's agent over a project.
pub struct Job {
    root: PathBuf,
    db: Option<PathBuf>,
    agent: AgentCommand,
    estimate: usize,
    /// How long task A may take.
    pub features_timeout: Duration,
    /// How long each task B may take.
    pub way_timeout: Duration,
    /// A timeout for one feature's task B instead of `way_timeout`, by
    /// key. For tests only, to let one task time out quickly while the
    /// others have plenty of time.
    #[doc(hidden)]
    pub way_timeouts: HashMap<String, Duration>,
}

/// A worker's message to the job.
enum Message {
    Started(String),
    Answered(String, Result<RunOutput, RunError>),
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
            features_timeout: FEATURES_TIMEOUT,
            way_timeout: WAY_TIMEOUT,
            way_timeouts: HashMap::new(),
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
        // The map as the files are now, so the tasks and the check after
        // each answer compare with the same hashes.
        let scanned = scan(&ScanOptions {
            root: self.root.clone(),
            db_path: self.db.clone(),
            force: false,
        })?;
        let mut store = Store::open(&scanned.db_path)?;
        let run = store.start_explain_run(&self.agent.name(), None, self.estimate as u64)?;
        let mut report = JobReport {
            run,
            ..JobReport::default()
        };
        let worked = catch_unwind(AssertUnwindSafe(|| {
            self.work(&mut store, cancel, &mut report, &mut on_event)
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

    /// Both phases; the outcome for the run row.
    fn work(
        &self,
        store: &mut Store,
        cancel: &AtomicBool,
        report: &mut JobReport,
        on_event: &mut impl FnMut(JobEvent),
    ) -> Result<RunOutcome> {
        if let Some(outcome) = self.find_features(store, cancel, report, on_event)? {
            return Ok(outcome);
        }
        self.find_ways(store, cancel, report, on_event)?;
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
        let answer = agents::run(
            &self.agent,
            &task.text,
            Limits::with_timeout(self.features_timeout),
            cancel,
            |_| {},
        );
        let output = match answer {
            Ok(output) => output,
            Err(error) => {
                report.stopped = matches!(error, RunError::Cancelled { .. });
                report.error = Some(error.to_string());
                return Ok(Some(if report.stopped {
                    RunOutcome::Stopped
                } else {
                    RunOutcome::Failed
                }));
            }
        };
        self.count(report, &output, on_event);
        if let Some(reason) = self.files_changed(store)? {
            report.files_changed = true;
            report.error = Some(reason);
            return Ok(Some(RunOutcome::Refused));
        }
        match apply_features_in_run(store, &output.text, &self.agent.name(), report.run) {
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

    /// Task B for every stored feature, in the order of the picture, at
    /// most `WAYS_AT_ONCE` at a time. Each way is checked and stored here,
    /// on this thread, as soon as it comes.
    fn find_ways(
        &self,
        store: &mut Store,
        cancel: &AtomicBool,
        report: &mut JobReport,
        on_event: &mut impl FnMut(JobEvent),
    ) -> Result<()> {
        // A stop that came while task A's answer was being stored: no
        // agent starts at all.
        if cancel.load(Ordering::Relaxed) {
            report.stopped = true;
            for key in report.features.clone() {
                Self::fail(report, on_event, key, NOT_STARTED_FOR_STOP.to_string());
            }
            return Ok(());
        }
        let index = GraphIndex::new(store.load_graph()?);
        let mut tasks = VecDeque::new();
        for key in &report.features {
            tasks.push_back((key.clone(), way_task(&index, store, &self.root, key)?));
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
                        match apply_way_in_run(store, &key, &output.text, report.run) {
                            Ok(_) => {
                                let has_way = store
                                    .features()?
                                    .iter()
                                    .any(|f| f.key == key && !f.body.way.is_empty());
                                if has_way {
                                    report.ways.push(key.clone());
                                    on_event(JobEvent::WayStored(key));
                                } else {
                                    let reason = "its way had fewer than 2 good stops".to_string();
                                    Self::fail(report, on_event, key, reason);
                                }
                            }
                            Err(error) => {
                                let reason = error.downcast::<Refused>()?.to_string();
                                Self::fail(report, on_event, key, reason);
                            }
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
