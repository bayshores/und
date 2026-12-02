//! The whole explaining of a project by the user's coding agent, as one
//! job: task A (find the features), then task B for each feature (the way
//! through its code), each answer checked and stored as soon as it comes.
//! The command line runs it (`und explain --run`), and the app will.

use std::collections::VecDeque;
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
    /// The keys of the stored features, in the order of the picture.
    pub features: Vec<String>,
    /// The features that got their way.
    pub ways: Vec<String>,
    /// The features whose task B failed, each with the reason.
    pub failed: Vec<(String, String)>,
    /// Tokens used, the agent's own count where it reported one.
    pub used: usize,
    /// Every call reported its own count.
    pub used_exact: bool,
    /// The person stopped the job.
    pub stopped: bool,
    /// Why the job ended without features, when it did.
    pub error: Option<String>,
}

/// One run of the user's agent over a project.
pub struct Job {
    root: PathBuf,
    db: Option<PathBuf>,
    agent: AgentCommand,
    estimate: usize,
    /// How long task A and each task B may take. Tests make them short.
    pub features_timeout: Duration,
    pub way_timeout: Duration,
}

/// A worker's message to the job.
enum Message {
    Started(String),
    Answered(String, Result<RunOutput, RunError>),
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
        }
    }

    /// Runs the job. `cancel` stops it: the agent is killed and what was
    /// stored so far stays. `on_event` is called on this thread. An `Err`
    /// is a problem of und itself (its map could not be read or written);
    /// everything the agent does wrong ends in the report.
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
        let name = self.agent.name();
        let run = store.start_explain_run(&name, None, self.estimate as u64)?;
        let mut report = JobReport {
            run,
            used_exact: true,
            ..JobReport::default()
        };
        let outcome = self.find_features(&mut store, cancel, &mut report, &mut on_event)?;
        let outcome = match outcome {
            Some(outcome) => outcome,
            None => {
                self.find_ways(&mut store, cancel, &mut report, &mut on_event)?;
                if report.stopped {
                    RunOutcome::Stopped
                } else {
                    RunOutcome::Stored
                }
            }
        };
        store.finish_explain_run(run, outcome, Some(report.used as u64), report.used_exact)?;
        match &report.error {
            Some(error) => on_event(JobEvent::Failed(error.clone())),
            None => on_event(JobEvent::Done(report.clone())),
        }
        Ok(report)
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
            report.error = Some(reason);
            return Ok(Some(RunOutcome::Refused));
        }
        match apply_features_in_run(store, &output.text, &self.agent.name(), report.run) {
            Ok(_) => {
                // In the order of the picture, the order task B goes in.
                report.features = store.features()?.into_iter().map(|f| f.key).collect();
                on_event(JobEvent::FeaturesStored(report.features.clone()));
                Ok(None)
            }
            Err(error) => match error.downcast::<Refused>() {
                Ok(refused) => {
                    report.error = Some(refused.to_string());
                    Ok(Some(RunOutcome::Refused))
                }
                Err(error) => Err(error),
            },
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
        let index = GraphIndex::new(store.load_graph()?);
        let mut tasks = VecDeque::new();
        for key in &report.features {
            tasks.push_back((key.clone(), way_task(&index, store, &self.root, key)?));
        }
        let queue = Mutex::new(tasks);
        // Set when the person stops the job, or when an answer shows the
        // agent changed files: every running agent is then killed.
        let halt = AtomicBool::new(false);
        let (sender, receiver) = mpsc::channel::<Message>();
        let limits = Limits::with_timeout(self.way_timeout);
        std::thread::scope(|scope| -> Result<()> {
            for _ in 0..WAYS_AT_ONCE {
                let sender = sender.clone();
                let (queue, halt, agent) = (&queue, &halt, &self.agent);
                scope.spawn(move || loop {
                    if halt.load(Ordering::Relaxed) {
                        break;
                    }
                    let Some((key, task)) = queue.lock().ok().and_then(|mut q| q.pop_front())
                    else {
                        break;
                    };
                    let _ = sender.send(Message::Started(key.clone()));
                    let answer = agents::run(agent, &task.text, limits, halt, |_| {});
                    if sender.send(Message::Answered(key, answer)).is_err() {
                        break;
                    }
                });
            }
            drop(sender);
            loop {
                if cancel.load(Ordering::Relaxed) && !halt.load(Ordering::Relaxed) {
                    halt.store(true, Ordering::Relaxed);
                    report.stopped = true;
                }
                let message = match receiver.recv_timeout(Duration::from_millis(100)) {
                    Ok(message) => message,
                    Err(mpsc::RecvTimeoutError::Timeout) => continue,
                    Err(mpsc::RecvTimeoutError::Disconnected) => break,
                };
                match message {
                    Message::Started(key) => on_event(JobEvent::Reading(key)),
                    Message::Answered(key, Err(error)) => {
                        if matches!(error, RunError::Cancelled { .. }) {
                            report.stopped |= cancel.load(Ordering::Relaxed);
                        }
                        let reason = error.to_string();
                        report.failed.push((key.clone(), reason.clone()));
                        on_event(JobEvent::WayFailed(key, reason));
                    }
                    Message::Answered(key, Ok(output)) => {
                        self.count(report, &output, on_event);
                        if let Some(reason) = self.files_changed(store)? {
                            // Nothing more from this agent is trusted.
                            halt.store(true, Ordering::Relaxed);
                            report.failed.push((key.clone(), reason.clone()));
                            on_event(JobEvent::WayFailed(key, reason));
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
                                    report.failed.push((key.clone(), reason.clone()));
                                    on_event(JobEvent::WayFailed(key, reason));
                                }
                            }
                            Err(error) => {
                                let reason = error.downcast::<Refused>()?.to_string();
                                report.failed.push((key.clone(), reason.clone()));
                                on_event(JobEvent::WayFailed(key, reason));
                            }
                        }
                    }
                }
            }
            Ok(())
        })?;
        // Features never started because the job was halted.
        let left: Vec<String> = queue
            .into_inner()
            .unwrap_or_default()
            .into_iter()
            .map(|(key, _)| key)
            .collect();
        for key in left {
            let reason = "the run was stopped before it".to_string();
            report.failed.push((key.clone(), reason.clone()));
            on_event(JobEvent::WayFailed(key, reason));
        }
        Ok(())
    }

    /// Adds an answer's tokens to the report.
    fn count(
        &self,
        report: &mut JobReport,
        output: &RunOutput,
        on_event: &mut impl FnMut(JobEvent),
    ) {
        report.used += output.used_tokens;
        report.used_exact &= output.used_exact;
        on_event(JobEvent::Tokens {
            used: report.used,
            estimate: self.estimate,
        });
    }

    /// The sentence to show when a file of the last scan changed, went
    /// away or could not be read since the job began.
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
