//! The explain job (`explain::Job`) run by fake agents made from the
//! system's own tools, so these tests pass on Linux, macOS and Windows
//! with no agent installed. No test here starts a real agent. A fake
//! agent picks what it does by the feature key in the task. The tests
//! wait for events and files, not for fixed times.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use und_core::agents::AgentCommand;
use und_core::enrich::lesson_of;
use und_core::explain::{
    apply_features, apply_way, change_explanation_of, continue_estimate, estimate, missing_ways,
    stopped_missing_ways, Job, JobEvent, RunLock, Ways, ALREADY_RUNNING, CHANGED_FILES,
    MAP_LOOKS_DIFFERENT, STOPPED_FOR_CHANGED_FILES,
};
use und_core::impact::{changed_parts, changes_since};
use und_core::store::{RunOutcome, Store};
use und_core::trust::NOT_YOURS;
use und_core::view::GraphIndex;
use und_core::{scan, ScanOptions};

const KEYS: [&str; 3] = [
    "uploading-a-video",
    "looking-at-past-scans",
    "keeping-scans-on-the-server",
];

fn copy_folder(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_folder(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), target).unwrap();
        }
    }
}

/// A new folder for one test with a copy of `fixtures/webapp` in
/// `project`.
fn work_folder(name: &str) -> PathBuf {
    static COUNT: AtomicU64 = AtomicU64::new(0);
    let folder = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!(
        "und-job-{name}-{}-{}",
        std::process::id(),
        COUNT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = fs::remove_dir_all(&folder);
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    copy_folder(
        &manifest.join("../../fixtures/webapp"),
        &folder.join("project"),
    );
    folder
}

fn answers() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/explain")
}

/// The most a test waits for something that should come at once, as a
/// net against a test that would hang. Generous, so a slow runner never
/// trips it; what a test checks is the order of events and files.
const SAFETY_NET: Duration = Duration::from_secs(120);

/// One thing a fake agent does.
#[derive(Clone)]
enum Step {
    /// Prints the canned answer `good.json` (task A) or `way-<key>.json`.
    Answer,
    /// Prints the canned answer to the update task, `update-<key>.json`.
    Update,
    /// Waits 10 minutes: far longer than `SAFETY_NET`, so a job that
    /// waited for it instead of ending it fails the test.
    Hang,
    /// Waits until this file exists.
    WaitFor(PathBuf),
    /// Appends a line with this word to the file.
    Append(PathBuf, &'static str),
    /// Prints this file.
    Print(PathBuf),
    /// Appends a line with its key and its own process id to the file
    /// (Unix only).
    #[cfg(unix)]
    RecordPid(PathBuf),
}

fn text(path: &Path) -> String {
    path.to_str().unwrap().to_string()
}

/// Writes the fake agent's script into `folder` and returns its command.
/// It runs `task_a` for task A and the steps of a key for that key's
/// task B.
fn fake_agent(folder: &Path, task_a: &[Step], ways: &[(&str, Vec<Step>)]) -> AgentCommand {
    let answer = |key: Option<&str>| {
        answers().join(match key {
            Some(key) => format!("way-{key}.json"),
            None => "good.json".to_string(),
        })
    };
    let update = |key: Option<&str>| answers().join(format!("update-{}.json", key.unwrap_or("")));
    if cfg!(windows) {
        let mut label = 0;
        let mut render = |steps: &[Step], key: Option<&str>| {
            let mut lines = Vec::new();
            for step in steps {
                match step {
                    Step::Answer => lines.push(format!("type \"{}\"", text(&answer(key)))),
                    Step::Update => lines.push(format!("type \"{}\"", text(&update(key)))),
                    Step::Print(file) => lines.push(format!("type \"{}\"", text(file))),
                    Step::Hang => lines.push("ping -n 600 127.0.0.1 >nul".to_string()),
                    Step::WaitFor(file) => {
                        label += 1;
                        lines.push(format!(":wait{label}"));
                        lines.push(format!("if exist \"{}\" goto done{label}", text(file)));
                        // About a second per look, so the wait does not spin.
                        lines.push("ping -n 2 127.0.0.1 >nul".to_string());
                        lines.push(format!("goto wait{label}"));
                        lines.push(format!(":done{label}"));
                    }
                    Step::Append(file, word) => {
                        // Two agents appending at the same moment: on
                        // Windows the second cannot open the file and
                        // its line is lost, so it tries again.
                        label += 1;
                        lines.push(format!(":append{label}"));
                        lines.push(format!(
                            "(echo {word}>>\"{}\") 2>nul || (ping -n 1 127.0.0.1 >nul & goto append{label})",
                            text(file)
                        ));
                    }
                    #[cfg(unix)]
                    Step::RecordPid(_) => unreachable!(),
                }
            }
            lines.push("exit /b 0".to_string());
            lines.join("\r\n")
        };
        let mut script = String::from("@echo off\r\n");
        script.push_str("findstr /C:\"\\\"ways\\\": [\" \"%~1\" >nul && goto batch_ways\r\n");
        for (at, (key, _)) in ways.iter().enumerate() {
            script.push_str(&format!(
                "findstr /C:\"key: {key}\" \"%~1\" >nul && goto key{at}\r\n"
            ));
        }
        script.push_str(&render(task_a, None));
        script.push_str("\r\n:batch_ways\r\n");
        script.push_str("setlocal enabledelayedexpansion\r\n");
        script.push_str("set \"sep=\"\r\n");
        script.push_str("<nul set /p ={\"ways\":[\r\n");
        let mut batch_label = 0usize;
        for (at, (key, steps)) in ways.iter().enumerate() {
            script.push_str(&format!(
                "findstr /C:\"key: {key}\" \"%~1\" >nul || goto bskip{at}\r\n"
            ));
            for step in steps {
                match step {
                    Step::Answer => {
                        script.push_str(&format!(
                            "if defined sep (<nul set /p =,)\r\ntype \"{}\"\r\nset \"sep=1\"\r\n",
                            text(&answer(Some(key)))
                        ));
                    }
                    Step::Update => {
                        script.push_str(&format!(
                            "if defined sep (<nul set /p =,)\r\ntype \"{}\"\r\nset \"sep=1\"\r\n",
                            text(&update(Some(key)))
                        ));
                    }
                    Step::Print(file) => {
                        script.push_str(&format!(
                            "if defined sep (<nul set /p =,)\r\ntype \"{}\"\r\nset \"sep=1\"\r\n",
                            text(file)
                        ));
                    }
                    Step::Hang => script.push_str("ping -n 600 127.0.0.1 >nul\r\n"),
                    Step::WaitFor(file) => {
                        batch_label += 1;
                        script.push_str(&format!(":bwait{batch_label}\r\nif exist \"{}\" goto bdone{batch_label}\r\nping -n 2 127.0.0.1 >nul\r\ngoto bwait{batch_label}\r\n:bdone{batch_label}\r\n", text(file)));
                    }
                    Step::Append(file, word) => {
                        batch_label += 1;
                        script.push_str(&format!(":bappend{batch_label}\r\n(echo {word}>>\"{}\") 2>nul || (ping -n 1 127.0.0.1 >nul & goto bappend{batch_label})\r\n", text(file)));
                    }
                    #[cfg(unix)]
                    Step::RecordPid(_) => unreachable!(),
                }
            }
            script.push_str(&format!(":bskip{at}\r\n"));
        }
        script.push_str("echo ]}\r\nexit /b 0\r\n");
        for (at, (key, steps)) in ways.iter().enumerate() {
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
                    Step::Update => format!("cat '{}'", text(&update(key))),
                    Step::Print(file) => format!("cat '{}'", text(file)),
                    Step::Hang => "sleep 600".to_string(),
                    Step::WaitFor(file) => {
                        format!("while [ ! -e '{}' ]; do sleep 0.02; done", text(file))
                    }
                    Step::Append(file, word) => format!("echo {word} >> '{}'", text(file)),
                    #[cfg(unix)]
                    Step::RecordPid(file) => format!(
                        "echo \"{} $$\" >> '{}'",
                        key.unwrap_or("task-a"),
                        text(file)
                    ),
                });
            }
            lines.push(":".to_string());
            lines.join("\n")
        };
        let mut script = String::from("task=$(cat)\n");
        // Batched task B prompt asks for `{"ways": [...]}` with multiple `key:` lines.
        script.push_str("case \"$task\" in\n  *'\"ways\": ['*)\n");
        script.push_str("    printf '{\"ways\":['\n    sep=''\n");
        for (key, steps) in ways {
            script.push_str(&format!("    case \"$task\" in *\"key: {key}\"*) \n"));
            for step in steps {
                match step {
                    Step::Answer => {
                        script.push_str(&format!(
                            "      printf '%s' \"$sep\"\n      cat '{}'\n      sep=','\n",
                            text(&answer(Some(key)))
                        ));
                    }
                    Step::Append(file, word) => {
                        script.push_str(&format!("      echo {word} >> '{}'\n", text(file)));
                    }
                    Step::Hang => script.push_str("      sleep 600\n"),
                    Step::WaitFor(file) => {
                        script.push_str(&format!(
                            "      while [ ! -e '{}' ]; do sleep 0.02; done\n",
                            text(file)
                        ));
                    }
                    Step::Print(file) => {
                        script.push_str(&format!(
                            "      printf '%s' \"$sep\"\n      cat '{}'\n      sep=','\n",
                            text(file)
                        ));
                    }
                    Step::Update => {
                        script.push_str(&format!(
                            "      printf '%s' \"$sep\"\n      cat '{}'\n      sep=','\n",
                            text(&update(Some(key)))
                        ));
                    }
                    #[cfg(unix)]
                    Step::RecordPid(file) => {
                        script.push_str(&format!("      echo \"{key} $$\" >> '{}'\n", text(file)));
                    }
                }
            }
            script.push_str("    ;; esac\n");
        }
        script.push_str("    printf ']}'\n    exit 0\n  ;;\nesac\n");
        script.push_str("case \"$task\" in\n");
        for (key, steps) in ways {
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

fn each_key(steps: Vec<Step>) -> Vec<(&'static str, Vec<Step>)> {
    KEYS.iter().map(|key| (*key, steps.clone())).collect()
}

fn stored(project: &Path) -> (usize, usize) {
    let store = Store::open(&Store::default_path(project)).unwrap();
    let features = store.features().unwrap();
    let ways = features.iter().filter(|f| !f.body.way.is_empty()).count();
    (features.len(), ways)
}

/// The run row: whether it is finished, its outcome, used, used_exact.
fn run_row(project: &Path, run: i64) -> (bool, String, Option<i64>, bool) {
    let db = rusqlite::Connection::open(Store::default_path(project)).unwrap();
    db.query_row(
        "SELECT finished_at IS NOT NULL, outcome, used, used_exact FROM explain_runs WHERE run = ?1",
        [run],
        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
    )
    .unwrap()
}

fn sorted(keys: &[String]) -> Vec<String> {
    let mut keys = keys.to_vec();
    keys.sort();
    keys
}

#[test]
fn a_job_stores_the_features_then_a_way_for_each() {
    let folder = work_folder("all");
    let project = folder.join("project");
    let agent = fake_agent(&folder, &[Step::Answer], &each_key(vec![Step::Answer]));
    let job = Job::new(&project, None, agent, 5000);
    let mut events = Vec::new();
    let report = job
        .run(&AtomicBool::new(false), |e| events.push(e))
        .unwrap();

    assert_eq!(report.features, KEYS);
    assert_eq!(sorted(&report.ways), sorted(&KEYS.map(String::from)));
    assert!(report.failed.is_empty(), "{:?}", report.failed);
    assert!(report.error.is_none() && !report.stopped && !report.files_changed);
    // Batched default: 1 Task A + 1 batched Task B covering all 3 features = 2 calls!
    assert_eq!(report.calls, 2);
    assert!(report.used > 0 && !report.used_exact);
    assert_eq!(stored(&project), (3, 3));

    // The features come first, then each feature is read before its way
    // is stored, and the job ends with Done.
    assert!(matches!(events[0], JobEvent::Tokens { estimate: 5000, .. }));
    assert_eq!(
        events[1],
        JobEvent::FeaturesStored(KEYS.iter().map(|k| k.to_string()).collect())
    );
    for key in KEYS {
        let read = events
            .iter()
            .position(|e| *e == JobEvent::Reading(key.into()));
        let done = events
            .iter()
            .position(|e| *e == JobEvent::WayStored(key.into()));
        assert!(read.unwrap() < done.unwrap());
    }
    assert!(matches!(events.last(), Some(JobEvent::Done(r)) if *r == report));

    let (finished, outcome, used, exact) = run_row(&project, report.run);
    assert!(finished);
    assert_eq!(outcome, "stored");
    assert_eq!(used, Some(report.used as i64));
    assert!(!exact);
    // The name stored for the mark: the program's file name.
    let program = if cfg!(windows) { "fake" } else { "sh" };
    let store = Store::open(&Store::default_path(&project)).unwrap();
    assert_eq!(store.features().unwrap()[0].agent, program);
}

#[test]
fn one_task_b_that_times_out_does_not_stop_the_others() {
    let folder = work_folder("timeout");
    let project = folder.join("project");
    let ways = vec![
        (KEYS[0], vec![Step::Answer]),
        (KEYS[1], vec![Step::Answer]),
        (KEYS[2], vec![Step::Hang]),
    ];
    let agent = fake_agent(&folder, &[Step::Answer], &ways);
    let mut job = Job::new(&project, None, agent, 0);
    // Room for a slow start of `cmd` on a cold machine; only the hanging
    // one is short.
    job.way_timeout = Duration::from_secs(10);
    job.way_timeouts
        .insert(KEYS[2].to_string(), Duration::from_secs(1));
    let report = job.run(&AtomicBool::new(false), |_| {}).unwrap();

    assert_eq!(sorted(&report.ways), [KEYS[1], KEYS[0]]);
    assert_eq!(report.failed.len(), 1);
    assert_eq!(report.failed[0].0, KEYS[2]);
    assert!(
        report.failed[0].1.contains("took longer than 1 second"),
        "{}",
        report.failed[0].1
    );
    assert!(report.error.is_none() && !report.stopped);
    assert_eq!(stored(&project), (3, 2));
}

#[test]
fn an_agent_that_changes_a_file_in_task_a_gets_nothing_stored() {
    let folder = work_folder("changes");
    let project = folder.join("project");
    let file = project.join("src/api.ts");
    let task_a = [Step::Append(file, "changed"), Step::Answer];
    let agent = fake_agent(&folder, &task_a, &each_key(vec![Step::Answer]));
    let job = Job::new(&project, None, agent, 0);
    let mut events = Vec::new();
    let report = job
        .run(&AtomicBool::new(false), |e| events.push(e))
        .unwrap();

    let error = report.error.clone().unwrap();
    assert!(error.starts_with(CHANGED_FILES), "{error}");
    assert!(error.contains("src/api.ts"), "{error}");
    assert!(report.features.is_empty() && report.files_changed);
    assert_eq!(stored(&project), (0, 0));
    assert!(matches!(events.last(), Some(JobEvent::Failed(e)) if *e == error));
    assert_eq!(run_row(&project, report.run).1, "refused");
}

#[test]
fn an_agent_that_changes_a_file_in_task_b_stops_the_job() {
    let folder = work_folder("changes-b");
    let project = folder.join("project");
    let go = folder.join("go");
    // The first feature answers. The second hangs, so it is still running
    // when the third, started after the first way is stored, changes a
    // file.
    let ways = vec![
        (KEYS[0], vec![Step::Answer]),
        (KEYS[1], vec![Step::Hang]),
        (
            KEYS[2],
            vec![
                Step::WaitFor(go.clone()),
                Step::Append(project.join("src/api.ts"), "changed"),
                Step::Answer,
            ],
        ),
    ];
    let agent = fake_agent(&folder, &[Step::Answer], &ways);
    let mut job = Job::new(&project, None, agent, 0);
    job.batch_ways = false;
    let started = Instant::now();
    let report = job
        .run(&AtomicBool::new(false), |event| {
            if event == JobEvent::WayStored(KEYS[0].into()) {
                fs::write(&go, "").unwrap();
            }
        })
        .unwrap();

    assert!(started.elapsed() < SAFETY_NET);
    assert!(report.files_changed && !report.stopped);
    assert_eq!(report.ways, [KEYS[0]]);
    let reason = |key: &str| {
        report
            .failed
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, r)| r.clone())
            .unwrap()
    };
    assert!(reason(KEYS[2]).starts_with(CHANGED_FILES), "{report:?}");
    assert_eq!(reason(KEYS[1]), STOPPED_FOR_CHANGED_FILES);
    // The way stored before stays; the run row says the answer was refused.
    assert_eq!(stored(&project), (3, 1));
    assert_eq!(run_row(&project, report.run).1, "refused");
}

#[test]
fn stopping_the_job_kills_the_agent_and_keeps_the_features() {
    let folder = work_folder("stop");
    let project = folder.join("project");
    let agent = fake_agent(&folder, &[Step::Answer], &each_key(vec![Step::Hang]));
    let job = Job::new(&project, None, agent, 0);
    let cancel = AtomicBool::new(false);
    // Stop as soon as the first task B starts: no sleep, no race.
    let report = job
        .run(&cancel, |event| {
            if matches!(event, JobEvent::Reading(_)) {
                cancel.store(true, Ordering::Relaxed);
            }
        })
        .unwrap();

    assert!(report.stopped);
    assert!(report.ways.is_empty());
    assert_eq!(report.failed.len(), 3, "{:?}", report.failed);
    assert_eq!(stored(&project), (3, 0));
    assert_eq!(run_row(&project, report.run).1, "stopped");
}

#[test]
fn a_stop_before_task_b_starts_no_agent() {
    let folder = work_folder("stop-early");
    let project = folder.join("project");
    let log = folder.join("log.txt");
    let agent = fake_agent(
        &folder,
        &[Step::Answer],
        &each_key(vec![Step::Append(log.clone(), "started"), Step::Answer]),
    );
    let job = Job::new(&project, None, agent, 0);
    let cancel = AtomicBool::new(false);
    let report = job
        .run(&cancel, |event| {
            if matches!(event, JobEvent::FeaturesStored(_)) {
                cancel.store(true, Ordering::Relaxed);
            }
        })
        .unwrap();

    assert!(report.stopped);
    assert!(!log.exists(), "an agent started after the stop");
    assert_eq!(report.failed.len(), 3);
    assert_eq!(stored(&project), (3, 0));
}

#[test]
fn at_most_two_agents_run_at_the_same_time() {
    let folder = work_folder("two");
    let project = folder.join("project");
    let log = folder.join("log.txt");
    let go = folder.join("go");
    // Every task B writes "start", waits for `go`, writes "end".
    let steps = vec![
        Step::Append(log.clone(), "start"),
        Step::WaitFor(go.clone()),
        Step::Append(log.clone(), "end"),
        Step::Answer,
    ];
    let agent = fake_agent(&folder, &[Step::Answer], &each_key(steps));
    let mut job = Job::new(&project, None, agent, 0);
    job.batch_ways = false;
    let mut readings = 0;
    let report = job
        .run(&AtomicBool::new(false), |event| {
            if matches!(event, JobEvent::Reading(_)) {
                readings += 1;
                if readings == WAYS {
                    // Both are running: wait until both said so, then let
                    // them finish. A third agent would have started by now.
                    let deadline = Instant::now() + SAFETY_NET;
                    while starts(&log) < WAYS && Instant::now() < deadline {
                        std::thread::sleep(Duration::from_millis(5));
                    }
                    fs::write(&go, "").unwrap();
                }
            }
        })
        .unwrap();
    const WAYS: usize = 2;
    fn starts(log: &Path) -> usize {
        fs::read_to_string(log)
            .map(|text| text.lines().filter(|l| l.trim() == "start").count())
            .unwrap_or(0)
    }

    assert_eq!(report.ways.len(), 3, "{:?}", report.failed);
    let mut running = 0;
    let mut most = 0;
    for line in fs::read_to_string(&log).unwrap().lines() {
        match line.trim() {
            "start" => running += 1,
            "end" => running -= 1,
            other => panic!("{other}"),
        }
        most = most.max(running);
    }
    assert_eq!(most, 2);
}

#[test]
fn an_error_of_und_in_task_b_stops_the_agents_and_finishes_the_row() {
    let folder = work_folder("und-error");
    let project = folder.join("project");
    let ways = vec![
        (KEYS[0], vec![Step::Answer]),
        (KEYS[1], vec![Step::Hang]),
        (KEYS[2], vec![Step::Hang]),
    ];
    let agent = fake_agent(&folder, &[Step::Answer], &ways);
    let mut job = Job::new(&project, None, agent, 0);
    job.batch_ways = false;
    job.way_timeout = Duration::from_secs(600);
    let db = Store::default_path(&project);
    let mut broken = false;
    let started = Instant::now();
    let result = job.run(&AtomicBool::new(false), |event| {
        // Storing the first way then fails with a plain error, as when
        // the map cannot be written.
        if matches!(event, JobEvent::Reading(_)) && !broken {
            broken = true;
            let conn = rusqlite::Connection::open(&db).unwrap();
            conn.execute_batch("DROP TABLE features").unwrap();
        }
    });

    assert!(result.is_err());
    // The hanging agent was killed, not waited for.
    assert!(started.elapsed() < SAFETY_NET);
    let conn = rusqlite::Connection::open(&db).unwrap();
    let (finished, outcome): (bool, String) = conn
        .query_row(
            "SELECT finished_at IS NOT NULL, outcome FROM explain_runs ORDER BY run DESC LIMIT 1",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    assert!(finished);
    assert_eq!(outcome, "failed");
}

#[test]
fn a_job_that_fails_before_any_answer_stores_no_exact_count() {
    let folder = work_folder("no-call");
    let project = folder.join("project");
    let missing = folder.join("no-such-agent");
    let agent = AgentCommand::Other(vec![text(&missing)]);
    let report = Job::new(&project, None, agent, 0)
        .run(&AtomicBool::new(false), |_| {})
        .unwrap();

    assert!(report.error.is_some());
    assert_eq!(report.calls, 0);
    let (finished, outcome, used, exact) = run_row(&project, report.run);
    assert!(finished);
    assert_eq!(outcome, "failed");
    assert_eq!(used, Some(0));
    assert!(!exact);
}

/// A stop while the job's own thread is busy (here inside `on_event`)
/// still kills both running agents. Unix only: it checks the agents'
/// processes, and the killing itself is tested on every system in
/// `agents.rs`.
#[cfg(unix)]
#[test]
fn a_stop_while_the_job_is_busy_still_kills_both_agents() {
    let folder = work_folder("busy");
    let project = folder.join("project");
    let pids = folder.join("pids.txt");
    let agent = fake_agent(
        &folder,
        &[Step::Answer],
        &each_key(vec![Step::RecordPid(pids.clone()), Step::Hang]),
    );
    let mut job = Job::new(&project, None, agent, 0);
    job.batch_ways = false;
    let cancel = AtomicBool::new(false);
    let mut readings = 0;
    let mut left = Vec::new();
    job.run(&cancel, |event| {
        if !matches!(event, JobEvent::Reading(_)) {
            return;
        }
        readings += 1;
        if readings < 2 {
            return;
        }
        let deadline = Instant::now() + SAFETY_NET;
        while recorded(&pids).len() < 2 && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        cancel.store(true, Ordering::Relaxed);
        // This thread does not return until both are gone.
        left = agents_left(&pids, 2, deadline);
    })
    .unwrap();
    assert!(left.is_empty(), "{}", left.join("; "));
}

/// The agents that wrote their key and process id to `pids`.
#[cfg(unix)]
fn recorded(pids: &Path) -> Vec<(String, String)> {
    fs::read_to_string(pids)
        .unwrap_or_default()
        .lines()
        .filter_map(|line| line.split_once(' '))
        .map(|(key, pid)| (key.to_string(), pid.to_string()))
        .collect()
}

/// Whether a process runs. A process that was killed but not yet
/// collected by its parent (a zombie) does not: it will never run again.
#[cfg(unix)]
fn still_runs(pid: &str) -> bool {
    let output = std::process::Command::new("ps")
        .args(["-o", "stat=", "-p", pid])
        .output()
        .unwrap();
    let state = String::from_utf8_lossy(&output.stdout);
    let state = state.trim();
    !state.is_empty() && !state.starts_with('Z')
}

/// Waits until `expected` agents wrote their ids and none of them runs,
/// up to `deadline`. Returns what is wrong, naming the agents.
#[cfg(unix)]
fn agents_left(pids: &Path, expected: usize, deadline: Instant) -> Vec<String> {
    loop {
        let agents = recorded(pids);
        let mut left: Vec<String> = agents
            .iter()
            .filter(|(_, pid)| still_runs(pid))
            .map(|(key, pid)| format!("the agent for {key} (process {pid}) still runs"))
            .collect();
        if agents.len() < expected {
            left.push(format!(
                "only {} of {expected} agents started: {agents:?}",
                agents.len()
            ));
        }
        if left.is_empty() || Instant::now() >= deadline {
            return left;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn a_feature_the_person_hid_gets_no_task_b() {
    let folder = work_folder("hidden");
    let project = folder.join("project");
    let log = folder.join("log.txt");
    let steps = vec![Step::Append(log.clone(), "started"), Step::Answer];
    let agent = fake_agent(&folder, &[Step::Answer], &each_key(steps.clone()));
    // A first run stores the features; the person hides one.
    Job::new(&project, None, agent, 0)
        .run(&AtomicBool::new(false), |_| {})
        .unwrap();
    let store = Store::open(&Store::default_path(&project)).unwrap();
    store.hide_feature(KEYS[1], true).unwrap();
    drop(store);
    fs::remove_file(&log).unwrap();

    let agent = fake_agent(&folder, &[Step::Answer], &each_key(steps));
    let report = Job::new(&project, None, agent, 0)
        .run(&AtomicBool::new(false), |_| {})
        .unwrap();
    assert_eq!(report.features, [KEYS[0], KEYS[2]]);
    assert_eq!(sorted(&report.ways), [KEYS[2], KEYS[0]]);
    let started = fs::read_to_string(&log).unwrap();
    assert_eq!(started.lines().count(), 2, "{started}");
}

// ---------------------------------------------------------------------------
// The update job
// ---------------------------------------------------------------------------

/// A copy of the sample, scanned, with the features of `good.json` and a
/// way for each stored without any agent.
fn explained(name: &str) -> (PathBuf, PathBuf) {
    let folder = work_folder(name);
    let project = folder.join("project");
    rescan(&project);
    let mut store = Store::open(&Store::default_path(&project)).unwrap();
    let read = |name: String| fs::read_to_string(answers().join(name)).unwrap();
    apply_features(&mut store, &read("good.json".into()), "Claude Code").unwrap();
    for key in KEYS {
        apply_way(&mut store, key, &read(format!("way-{key}.json"))).unwrap();
    }
    (folder, project)
}

fn rescan(project: &Path) {
    scan(&ScanOptions {
        root: project.to_path_buf(),
        db_path: None,
        force: false,
    })
    .unwrap();
}

/// Adds a function to the end of `src/api.ts`, which every feature of
/// the sample points at. Line numbers above it stay.
fn add_search(project: &Path) {
    let api = project.join("src/api.ts");
    let text = fs::read_to_string(&api).unwrap();
    fs::write(
        &api,
        format!("{text}\nexport function searchScans(text: string) {{\n  return getJson(`/scans?q=${{text}}`);\n}}\n"),
    )
    .unwrap();
}

fn stale(project: &Path) -> Vec<String> {
    rescan(project);
    let store = Store::open(&Store::default_path(project)).unwrap();
    let features = store.features().unwrap();
    features
        .into_iter()
        .filter(|f| f.is_stale())
        .map(|f| f.key)
        .collect()
}

fn all_keys() -> Vec<String> {
    KEYS.iter().map(|key| key.to_string()).collect()
}

/// The words the fake agents wrote into `log`, one per line.
fn logged(log: &Path) -> Vec<String> {
    fs::read_to_string(log)
        .unwrap_or_default()
        .lines()
        .map(|line| line.trim().to_string())
        .collect()
}

#[test]
fn an_update_asks_only_the_features_that_are_out_of_date() {
    let (folder, project) = explained("update");
    // Only "uploading a video" points at `src/main.tsx`.
    let main = project.join("src/main.tsx");
    let text = fs::read_to_string(&main).unwrap();
    fs::write(&main, format!("{text}\n// changed\n")).unwrap();
    assert_eq!(stale(&project), [KEYS[0]]);

    let log = folder.join("log.txt");
    let ways: Vec<(&str, Vec<Step>)> = KEYS
        .iter()
        .map(|key| (*key, vec![Step::Append(log.clone(), key), Step::Update]))
        .collect();
    let agent = fake_agent(&folder, &[], &ways);
    let mut events = Vec::new();
    let report = Job::update(&project, None, agent, all_keys(), 900)
        .run(&AtomicBool::new(false), |e| events.push(e))
        .unwrap();

    assert_eq!(logged(&log), [KEYS[0]], "the agent got only the stale one");
    assert_eq!(report.features, [KEYS[0]]);
    assert_eq!(report.ways, [KEYS[0]]);
    assert!(report.failed.is_empty() && report.gone.is_empty());
    assert!(stale(&project).is_empty());
    assert!(!events.iter().any(|e| matches!(e, JobEvent::Gone(_))));
    assert!(events.contains(&JobEvent::WayStored(KEYS[0].into())));
    assert!(matches!(events.last(), Some(JobEvent::Done(r)) if *r == report));
    let (finished, outcome, _, _) = run_row(&project, report.run);
    assert!(finished);
    assert_eq!(outcome, "stored");
}

#[test]
fn an_update_never_asks_about_a_hidden_feature() {
    let (folder, project) = explained("update-hidden");
    add_search(&project);
    Store::open(&Store::default_path(&project))
        .unwrap()
        .hide_feature(KEYS[2], true)
        .unwrap();
    let log = folder.join("log.txt");
    let ways: Vec<(&str, Vec<Step>)> = KEYS
        .iter()
        .map(|key| (*key, vec![Step::Append(log.clone(), key), Step::Update]))
        .collect();
    let agent = fake_agent(&folder, &[], &ways);
    let report = Job::update(&project, None, agent, all_keys(), 0)
        .run(&AtomicBool::new(false), |_| {})
        .unwrap();
    assert_eq!(report.features, [KEYS[0], KEYS[1]]);
    let mut asked = logged(&log);
    asked.sort();
    assert_eq!(asked, [KEYS[1], KEYS[0]]);
    assert_eq!(stale(&project), [KEYS[2]], "the hidden one stays as it was");
}

#[test]
fn an_agent_that_changes_a_file_in_an_update_gets_nothing_stored() {
    let (folder, project) = explained("update-changes");
    add_search(&project);
    let ways = vec![
        (
            KEYS[0],
            vec![
                Step::Append(project.join("src/api.ts"), "changed"),
                Step::Update,
            ],
        ),
        (KEYS[1], vec![Step::Hang]),
        (KEYS[2], vec![Step::Hang]),
    ];
    let agent = fake_agent(&folder, &[], &ways);
    let mut job = Job::update(&project, None, agent, all_keys(), 0);
    job.way_timeout = Duration::from_secs(600);
    let mut events = Vec::new();
    let started = Instant::now();
    let report = job
        .run(&AtomicBool::new(false), |e| events.push(e))
        .unwrap();

    assert!(started.elapsed() < SAFETY_NET);
    assert!(report.files_changed && report.ways.is_empty());
    let changed = events.iter().any(|e| {
        matches!(e, JobEvent::WayFailed(key, reason) if key == KEYS[0] && reason.starts_with(CHANGED_FILES))
    });
    assert!(changed, "{events:?}");
    assert_eq!(run_row(&project, report.run).1, "refused");
    // Nothing was stored: each feature is still out of date. (The scan in
    // `stale` sees the agent's change too, which marks them all anyway, so
    // the stored bodies are compared instead.)
    let store = Store::open(&Store::default_path(&project)).unwrap();
    let uploading = store.features().unwrap().remove(0);
    assert_eq!(uploading.body.way.len(), 3, "the old way of task B stays");
    assert_eq!(uploading.body.way[0].text, "the app starts");
}

#[test]
fn one_update_that_times_out_does_not_stop_the_others() {
    let (folder, project) = explained("update-timeout");
    add_search(&project);
    let ways = vec![
        (KEYS[0], vec![Step::Update]),
        (KEYS[1], vec![Step::Update]),
        (KEYS[2], vec![Step::Hang]),
    ];
    let agent = fake_agent(&folder, &[], &ways);
    let mut job = Job::update(&project, None, agent, all_keys(), 0);
    job.way_timeout = Duration::from_secs(10);
    job.way_timeouts
        .insert(KEYS[2].to_string(), Duration::from_secs(1));
    let mut events = Vec::new();
    let report = job
        .run(&AtomicBool::new(false), |e| events.push(e))
        .unwrap();

    assert_eq!(sorted(&report.ways), [KEYS[1], KEYS[0]]);
    assert_eq!(report.failed.len(), 1);
    assert_eq!(report.failed[0].0, KEYS[2]);
    assert!(report.failed[0].1.contains("took longer than 1 second"));
    assert!(events
        .iter()
        .any(|e| matches!(e, JobEvent::WayFailed(key, _) if key == KEYS[2])));
    assert_eq!(stale(&project), [KEYS[2]]);
}

#[test]
fn a_stop_after_the_first_update_keeps_it_and_ends_the_agents() {
    let (folder, project) = explained("update-stop");
    add_search(&project);
    #[cfg(unix)]
    let pids = folder.join("pids.txt");
    let hang = || {
        #[allow(unused_mut)]
        let mut steps = vec![Step::Hang];
        #[cfg(unix)]
        steps.insert(0, Step::RecordPid(pids.clone()));
        steps
    };
    let ways = vec![
        (KEYS[0], vec![Step::Update]),
        (KEYS[1], hang()),
        (KEYS[2], hang()),
    ];
    let agent = fake_agent(&folder, &[], &ways);
    let mut job = Job::update(&project, None, agent, all_keys(), 0);
    job.way_timeout = Duration::from_secs(600);
    let cancel = AtomicBool::new(false);
    let started = Instant::now();
    let report = job
        .run(&cancel, |event| {
            if event == JobEvent::WayStored(KEYS[0].into()) {
                cancel.store(true, Ordering::Relaxed);
            }
        })
        .unwrap();

    assert!(started.elapsed() < SAFETY_NET);
    assert!(report.stopped);
    assert_eq!(report.ways, [KEYS[0]]);
    assert_eq!(run_row(&project, report.run).1, "stopped");
    let mut left = stale(&project);
    left.sort();
    assert_eq!(left, [KEYS[2], KEYS[1]], "the first update stays stored");
    #[cfg(unix)]
    {
        let started = recorded(&pids).len();
        let left = agents_left(&pids, started, Instant::now() + SAFETY_NET);
        assert!(left.is_empty(), "{}", left.join("; "));
    }
}

#[test]
fn a_second_job_on_the_same_project_ends_at_once() {
    let (folder, project) = explained("update-lock");
    add_search(&project);
    let log = folder.join("log.txt");
    let ways: Vec<(&str, Vec<Step>)> = KEYS
        .iter()
        .map(|key| (*key, vec![Step::Append(log.clone(), key), Step::Update]))
        .collect();
    let agent = fake_agent(&folder, &[], &ways);
    let held = RunLock::take(&project).unwrap().unwrap();
    let mut events = Vec::new();
    let report = Job::update(&project, None, agent.clone(), all_keys(), 0)
        .run(&AtomicBool::new(false), |e| events.push(e))
        .unwrap();
    assert_eq!(report.error.as_deref(), Some(ALREADY_RUNNING));
    assert_eq!(events, [JobEvent::Failed(ALREADY_RUNNING.to_string())]);
    assert!(!log.exists(), "no agent started");
    // The same for a job that explains the whole project.
    let report = Job::new(&project, None, agent.clone(), 0)
        .run(&AtomicBool::new(false), |_| {})
        .unwrap();
    assert_eq!(report.error.as_deref(), Some(ALREADY_RUNNING));

    // Once the lock is free, the job runs.
    drop(held);
    let report = Job::update(&project, None, agent, all_keys(), 0)
        .run(&AtomicBool::new(false), |_| {})
        .unwrap();
    assert_eq!(report.ways.len(), 3, "{:?}", report.failed);
}

#[test]
fn a_gone_feature_is_left_out_without_an_agent_and_kept() {
    let (folder, project) = explained("update-gone");
    // Every function of "keeping scans on the server" goes away.
    let edit = |path: &str, from: &[(&str, &str)]| {
        let file = project.join(path);
        let mut text = fs::read_to_string(&file).unwrap();
        for (old, new) in from {
            text = text.replace(old, new);
        }
        fs::write(&file, text).unwrap();
    };
    edit("src/api.ts", &[("createScan", "makeScan")]);
    edit("src/main.tsx", &[("createScan", "makeScan")]);
    edit(
        "backend/app/api/scans.py",
        &[
            ("def create_scan", "def new_scan"),
            ("def upload_video", "def put_video"),
        ],
    );
    let log = folder.join("log.txt");
    let ways: Vec<(&str, Vec<Step>)> = KEYS
        .iter()
        .map(|key| (*key, vec![Step::Append(log.clone(), key), Step::Update]))
        .collect();
    let agent = fake_agent(&folder, &[], &ways);
    let mut events = Vec::new();
    let report = Job::update(&project, None, agent, vec![KEYS[2].to_string()], 0)
        .run(&AtomicBool::new(false), |e| events.push(e))
        .unwrap();

    assert_eq!(events[0], JobEvent::Gone(vec![KEYS[2].to_string()]));
    assert_eq!(report.gone, [KEYS[2]]);
    assert!(report.features.is_empty() && report.calls == 0);
    assert!(!log.exists(), "no agent was asked");
    assert_eq!(stored(&project).0, 3, "nothing was deleted");
}

#[test]
fn an_update_on_a_map_without_functions_asks_nothing_and_deletes_nothing() {
    let (folder, project) = explained("update-empty-map");
    add_search(&project);
    // As if another branch with none of this code were checked out.
    fs::remove_dir_all(project.join("src")).unwrap();
    fs::remove_dir_all(project.join("backend")).unwrap();
    let log = folder.join("log.txt");
    let ways: Vec<(&str, Vec<Step>)> = KEYS
        .iter()
        .map(|key| (*key, vec![Step::Append(log.clone(), key), Step::Update]))
        .collect();
    let agent = fake_agent(&folder, &[], &ways);
    let runs = |project: &Path| -> i64 {
        rusqlite::Connection::open(Store::default_path(project))
            .unwrap()
            .query_row("SELECT COUNT(*) FROM explain_runs", [], |row| row.get(0))
            .unwrap()
    };
    let runs_before = runs(&project);
    let mut events = Vec::new();
    let report = Job::update(&project, None, agent, all_keys(), 0)
        .run(&AtomicBool::new(false), |e| events.push(e))
        .unwrap();

    assert_eq!(report.error.as_deref(), Some(MAP_LOOKS_DIFFERENT));
    assert_eq!(events, [JobEvent::Failed(MAP_LOOKS_DIFFERENT.to_string())]);
    assert!(report.calls == 0 && report.used == 0);
    assert!(!log.exists(), "no agent was asked");
    assert_eq!(runs(&project), runs_before, "no run was started");
    assert_eq!(stored(&project).0, 3, "nothing was deleted");
}

/// The same project through a linked parent folder is the same project.
#[cfg(unix)]
#[test]
fn a_job_through_another_spelling_of_the_path_still_waits_its_turn() {
    let (folder, project) = explained("update-spelling");
    let other = folder.join("other");
    std::os::unix::fs::symlink(&folder, &other).unwrap();
    let held = RunLock::take(&other.join("project")).unwrap().unwrap();
    let agent = fake_agent(&folder, &[], &[]);
    let report = Job::update(&project, None, agent, all_keys(), 0)
        .run(&AtomicBool::new(false), |_| {})
        .unwrap();
    assert_eq!(report.error.as_deref(), Some(ALREADY_RUNNING));
    // Nothing was put in the project for the lock.
    assert!(!project.join(".und").join("explain.lock").exists());
    drop(held);
}

// ---------------------------------------------------------------------------
// The recipe job
// ---------------------------------------------------------------------------

/// A fake agent that runs `before`, writes "asked" into `log` and prints
/// the canned answer `name`, for every task.
fn recipe_agent(folder: &Path, log: &Path, name: &str, before: Vec<Step>) -> AgentCommand {
    let mut steps = before;
    steps.push(Step::Append(log.to_path_buf(), "asked"));
    steps.push(Step::Print(answers().join(name)));
    fake_agent(folder, &steps, &[])
}

fn runs(project: &Path) -> i64 {
    rusqlite::Connection::open(Store::default_path(project))
        .unwrap()
        .query_row("SELECT COUNT(*) FROM explain_runs", [], |row| row.get(0))
        .unwrap()
}

#[test]
fn a_recipe_job_stores_the_recipe() {
    let (folder, project) = explained("recipe");
    let log = folder.join("log.txt");
    let agent = recipe_agent(&folder, &log, "recipe-subway.json", vec![]);
    let mut events = Vec::new();
    let report = Job::recipe(&project, None, agent, "draw it like a subway map", 700)
        .run(&AtomicBool::new(false), |e| events.push(e))
        .unwrap();

    assert_eq!(logged(&log), ["asked"], "one call");
    assert_eq!(report.calls, 1);
    assert_eq!(report.error, None);
    let said = report.said.as_ref().unwrap();
    assert_eq!(said.changed, ["arrangement", "ways"]);
    assert_eq!(
        said.sentence,
        "strips, with each feature's way drawn as a line"
    );
    assert!(matches!(
        events[0],
        JobEvent::Tokens {
            used: _,
            estimate: 700
        }
    ));
    assert!(matches!(events.last(), Some(JobEvent::Done(r)) if *r == report));
    assert_eq!(events.len(), 2, "{events:?}");
    let store = Store::open(&Store::default_path(&project)).unwrap();
    assert_eq!(store.recipe_edits().unwrap().ways, Some(Ways::Lines));
    let (finished, outcome, _, _) = run_row(&project, report.run);
    assert!(finished);
    assert_eq!(outcome, "stored");
}

#[test]
fn a_recipe_job_whose_agent_changes_a_file_stores_nothing() {
    let (folder, project) = explained("recipe-changes");
    let log = folder.join("log.txt");
    let change = Step::Append(project.join("src/api.ts"), "changed");
    let agent = recipe_agent(&folder, &log, "recipe-subway.json", vec![change]);
    let mut events = Vec::new();
    let report = Job::recipe(&project, None, agent, "draw it like a subway map", 0)
        .run(&AtomicBool::new(false), |e| events.push(e))
        .unwrap();

    assert!(report.files_changed && report.said.is_none());
    assert!(report.error.as_deref().unwrap().starts_with(CHANGED_FILES));
    assert!(
        matches!(events.last(), Some(JobEvent::Failed(why)) if why.starts_with(CHANGED_FILES)),
        "{events:?}"
    );
    let store = Store::open(&Store::default_path(&project)).unwrap();
    assert_eq!(store.recipe_edits().unwrap().ways, None);
    assert_eq!(run_row(&project, report.run).1, "refused");
}

#[test]
fn a_recipe_job_asks_nothing_when_it_cannot_ask() {
    // A map someone else made.
    let (folder, project) = explained("recipe-foreign");
    let log = folder.join("log.txt");
    let agent = recipe_agent(&folder, &log, "recipe-subway.json", vec![]);
    rusqlite::Connection::open(Store::default_path(&project))
        .unwrap()
        .execute(
            "UPDATE meta SET value = ?1 WHERE key = 'map_seal'",
            [&"ab".repeat(32)],
        )
        .unwrap();
    let runs_before = runs(&project);
    let mut events = Vec::new();
    let report = Job::recipe(&project, None, agent.clone(), "subway", 0)
        .run(&AtomicBool::new(false), |e| events.push(e))
        .unwrap();
    let error = report.error.unwrap();
    assert!(error.starts_with(NOT_YOURS), "{error}");
    assert_eq!(events, [JobEvent::Failed(error)]);
    assert!(!log.exists(), "no agent was asked");
    assert_eq!(runs(&project), runs_before, "no run was started");

    // A map that looks different from the one the features were written
    // for.
    let (folder, project) = explained("recipe-different");
    fs::remove_dir_all(project.join("src")).unwrap();
    fs::remove_dir_all(project.join("backend")).unwrap();
    let log = folder.join("log.txt");
    let agent = recipe_agent(&folder, &log, "recipe-subway.json", vec![]);
    let mut events = Vec::new();
    let report = Job::recipe(&project, None, agent, "subway", 0)
        .run(&AtomicBool::new(false), |e| events.push(e))
        .unwrap();
    assert_eq!(report.error.as_deref(), Some(MAP_LOOKS_DIFFERENT));
    assert_eq!(events, [JobEvent::Failed(MAP_LOOKS_DIFFERENT.to_string())]);
    assert!(!log.exists(), "no agent was asked");

    // No words.
    let (folder, project) = explained("recipe-no-words");
    let log = folder.join("log.txt");
    let agent = recipe_agent(&folder, &log, "recipe-subway.json", vec![]);
    let report = Job::recipe(&project, None, agent, "  ", 0)
        .run(&AtomicBool::new(false), |_| {})
        .unwrap();
    assert!(report.error.is_some() && report.run == 0);
    assert!(!log.exists(), "no agent was asked");
}

// ---------------------------------------------------------------------------
// Continuing a stopped explain job
// ---------------------------------------------------------------------------

/// Runs `Job::new` and stops it right after task A and `KEYS[0]` store
/// their answers, leaving `KEYS[1]` and `KEYS[2]` without ways.
fn stop_after_first_way(name: &str) -> (PathBuf, PathBuf) {
    let folder = work_folder(name);
    let project = folder.join("project");
    let ways = vec![
        (KEYS[0], vec![Step::Answer]),
        (KEYS[1], vec![Step::Hang]),
        (KEYS[2], vec![Step::Hang]),
    ];
    let agent = fake_agent(&folder, &[Step::Answer], &ways);
    let mut job = Job::new(&project, None, agent, 0);
    job.batch_ways = false;
    let cancel = AtomicBool::new(false);
    let report = job
        .run(&cancel, |event| {
            if event == JobEvent::WayStored(KEYS[0].into()) {
                cancel.store(true, Ordering::Relaxed);
            }
        })
        .unwrap();
    assert!(report.stopped);
    assert_eq!(report.ways, [KEYS[0]]);
    assert_eq!(stored(&project), (3, 1));
    assert_eq!(run_row(&project, report.run).1, "stopped");
    (folder, project)
}

#[test]
fn stopping_after_one_way_records_missing_ways_and_continue_ways_finishes_only_the_rest() {
    let (folder, project) = stop_after_first_way("continue-all");

    // Reopening the store sees the stopped-early state and only the two
    // features whose ways are still missing, in picture order.
    let store = Store::open(&Store::default_path(&project)).unwrap();
    let index = GraphIndex::new(store.load_graph().unwrap());
    assert_eq!(
        store.last_explain_outcome().unwrap(),
        Some(RunOutcome::Stopped)
    );
    assert_eq!(missing_ways(&store).unwrap(), [KEYS[1], KEYS[2]]);
    assert_eq!(stopped_missing_ways(&store).unwrap(), [KEYS[1], KEYS[2]]);
    let full_est = estimate(&index, &store, &project, 1_000).unwrap();
    let cont_est = continue_estimate(&index, &store, &project, 1_000).unwrap();
    assert_eq!(cont_est.task_a, 0);
    assert_eq!(cont_est.features, 2);
    assert_eq!(cont_est.calls, 1);
    assert!(!cont_est.assumed);
    assert!(cont_est.total > 0 && cont_est.total < full_est.total);
    drop(store);

    // Continue runs task B only for the two missing features; task A and
    // the already-explained feature are never asked.
    let log = folder.join("continue-log.txt");
    let ways: Vec<(&str, Vec<Step>)> = KEYS
        .iter()
        .map(|key| (*key, vec![Step::Append(log.clone(), key), Step::Answer]))
        .collect();
    let agent = fake_agent(
        &folder,
        &[Step::Append(log.clone(), "task-a"), Step::Answer],
        &ways,
    );
    let mut events = Vec::new();
    let report = Job::continue_ways(&project, None, agent, cont_est.total)
        .run(&AtomicBool::new(false), |e| events.push(e))
        .unwrap();

    assert_eq!(
        sorted(&logged(&log)),
        sorted(&[KEYS[1].to_string(), KEYS[2].to_string()]),
        "only the missing features were asked"
    );
    assert_eq!(report.features, [KEYS[1], KEYS[2]]);
    assert_eq!(
        sorted(&report.ways),
        sorted(&[KEYS[1].to_string(), KEYS[2].to_string()])
    );
    assert_eq!(report.calls, 1);
    assert!(report.used > 0 && !report.used_exact);
    assert!(report.failed.is_empty() && report.error.is_none() && !report.stopped);
    assert!(!events
        .iter()
        .any(|e| matches!(e, JobEvent::FeaturesStored(_))));
    assert!(events.iter().any(|e| matches!(
        e,
        JobEvent::Tokens {
            estimate,
            ..
        } if *estimate == cont_est.total
    )));
    for key in [KEYS[1], KEYS[2]] {
        let read = events
            .iter()
            .position(|e| *e == JobEvent::Reading(key.into()));
        let done = events
            .iter()
            .position(|e| *e == JobEvent::WayStored(key.into()));
        assert!(read.unwrap() < done.unwrap());
    }
    assert!(matches!(events.last(), Some(JobEvent::Done(r)) if *r == report));
    assert_eq!(stored(&project), (3, 3));

    let (finished, outcome, used, exact) = run_row(&project, report.run);
    assert!(finished);
    assert_eq!(outcome, "stored");
    assert_eq!(used, Some(report.used as i64));
    assert!(!exact);

    // The partial-stopped state is cleared once all missing ways are stored.
    let store = Store::open(&Store::default_path(&project)).unwrap();
    let index = GraphIndex::new(store.load_graph().unwrap());
    assert_eq!(
        store.last_explain_outcome().unwrap(),
        Some(RunOutcome::Stored)
    );
    assert!(missing_ways(&store).unwrap().is_empty());
    assert!(stopped_missing_ways(&store).unwrap().is_empty());
    let after_est = continue_estimate(&index, &store, &project, 1_000).unwrap();
    assert_eq!(after_est.calls, 0);
    assert_eq!(after_est.total, 0);
}

#[test]
fn stopping_again_mid_resume_preserves_newly_completed_ways() {
    let (folder, project) = stop_after_first_way("continue-stop-again");

    // Resume, let KEYS[1] finish, and stop again while KEYS[2] is hanging.
    let log = folder.join("resume-1.txt");
    let ways = vec![
        (
            KEYS[0],
            vec![Step::Append(log.clone(), KEYS[0]), Step::Answer],
        ),
        (
            KEYS[1],
            vec![Step::Append(log.clone(), KEYS[1]), Step::Answer],
        ),
        (KEYS[2], vec![Step::Hang]),
    ];
    let agent = fake_agent(
        &folder,
        &[Step::Append(log.clone(), "task-a"), Step::Answer],
        &ways,
    );
    let cancel = AtomicBool::new(false);
    let mut job = Job::continue_ways(&project, None, agent, 0);
    job.batch_ways = false;
    let report = job
        .run(&cancel, |event| {
            if event == JobEvent::WayStored(KEYS[1].into()) {
                cancel.store(true, Ordering::Relaxed);
            }
        })
        .unwrap();

    assert!(report.stopped);
    assert_eq!(report.features, [KEYS[1], KEYS[2]]);
    assert_eq!(report.ways, [KEYS[1]]);
    assert_eq!(report.failed.len(), 1);
    assert_eq!(report.failed[0].0, KEYS[2]);
    assert_eq!(logged(&log), [KEYS[1]], "neither task A nor KEYS[0] ran");
    assert_eq!(stored(&project), (3, 2));
    assert_eq!(run_row(&project, report.run).1, "stopped");

    let store = Store::open(&Store::default_path(&project)).unwrap();
    assert_eq!(
        store.last_explain_outcome().unwrap(),
        Some(RunOutcome::Stopped)
    );
    assert_eq!(missing_ways(&store).unwrap(), [KEYS[2]]);
    assert_eq!(stopped_missing_ways(&store).unwrap(), [KEYS[2]]);
    drop(store);

    // A second resume asks only for KEYS[2] and clears the stopped state.
    let log2 = folder.join("resume-2.txt");
    let ways: Vec<(&str, Vec<Step>)> = KEYS
        .iter()
        .map(|key| (*key, vec![Step::Append(log2.clone(), key), Step::Answer]))
        .collect();
    let agent = fake_agent(
        &folder,
        &[Step::Append(log2.clone(), "task-a"), Step::Answer],
        &ways,
    );
    let report = Job::continue_ways(&project, None, agent, 0)
        .run(&AtomicBool::new(false), |_| {})
        .unwrap();

    assert!(!report.stopped && report.failed.is_empty());
    assert_eq!(report.features, [KEYS[2]]);
    assert_eq!(report.ways, [KEYS[2]]);
    assert_eq!(report.calls, 1);
    assert_eq!(logged(&log2), [KEYS[2]]);
    assert_eq!(stored(&project), (3, 3));

    let store = Store::open(&Store::default_path(&project)).unwrap();
    assert_eq!(
        store.last_explain_outcome().unwrap(),
        Some(RunOutcome::Stored)
    );
    assert!(missing_ways(&store).unwrap().is_empty());
    assert!(stopped_missing_ways(&store).unwrap().is_empty());
}

#[test]
fn continue_ways_respects_locks_hidden_features_and_completed_runs() {
    // 1. A completed run where one task B timed out is NOT a stopped run:
    //    `missing_ways` lists it, while `stopped_missing_ways` is empty.
    let folder = work_folder("continue-timeout");
    let project = folder.join("project");
    let ways = vec![
        (KEYS[0], vec![Step::Answer]),
        (KEYS[1], vec![Step::Answer]),
        (KEYS[2], vec![Step::Hang]),
    ];
    let agent = fake_agent(&folder, &[Step::Answer], &ways);
    let mut job = Job::new(&project, None, agent, 0);
    job.way_timeout = Duration::from_secs(10);
    job.way_timeouts
        .insert(KEYS[2].to_string(), Duration::from_secs(1));
    let report = job.run(&AtomicBool::new(false), |_| {}).unwrap();
    assert!(!report.stopped);
    let store = Store::open(&Store::default_path(&project)).unwrap();
    assert_eq!(
        store.last_explain_outcome().unwrap(),
        Some(RunOutcome::Stored)
    );
    assert_eq!(missing_ways(&store).unwrap(), [KEYS[2]]);
    assert!(stopped_missing_ways(&store).unwrap().is_empty());

    // 2. Hidden missing features are excluded from detection, estimate and
    //    continue_ways, and a held RunLock refuses without clearing state.
    let (folder, project) = stop_after_first_way("continue-hidden-lock");
    Store::open(&Store::default_path(&project))
        .unwrap()
        .hide_feature(KEYS[1], true)
        .unwrap();
    let store = Store::open(&Store::default_path(&project)).unwrap();
    assert_eq!(missing_ways(&store).unwrap(), [KEYS[2]]);
    assert_eq!(stopped_missing_ways(&store).unwrap(), [KEYS[2]]);
    drop(store);

    let log = folder.join("log.txt");
    let ways: Vec<(&str, Vec<Step>)> = KEYS
        .iter()
        .map(|key| (*key, vec![Step::Append(log.clone(), key), Step::Answer]))
        .collect();
    let agent = fake_agent(
        &folder,
        &[Step::Append(log.clone(), "task-a"), Step::Answer],
        &ways,
    );
    let _lock = RunLock::take(&project).unwrap().unwrap();
    let locked = Job::continue_ways(&project, None, agent.clone(), 0)
        .run(&AtomicBool::new(false), |_| {})
        .unwrap();
    assert_eq!(locked.error.as_deref(), Some(ALREADY_RUNNING));
    assert!(!log.exists(), "no agent ran while locked");
    let store = Store::open(&Store::default_path(&project)).unwrap();
    assert_eq!(stopped_missing_ways(&store).unwrap(), [KEYS[2]]);
    drop(store);
    drop(_lock);

    let report = Job::continue_ways(&project, None, agent, 0)
        .run(&AtomicBool::new(false), |_| {})
        .unwrap();
    assert_eq!(report.features, [KEYS[2]]);
    assert_eq!(report.ways, [KEYS[2]]);
    assert_eq!(logged(&log), [KEYS[2]], "hidden KEYS[1] was skipped");
    let store = Store::open(&Store::default_path(&project)).unwrap();
    assert!(stopped_missing_ways(&store).unwrap().is_empty());

    // 3. A map that looks different refuses without calling the agent.
    let (folder, project) = stop_after_first_way("continue-different");
    fs::remove_dir_all(project.join("src")).unwrap();
    fs::remove_dir_all(project.join("backend")).unwrap();
    let log = folder.join("different-log.txt");
    let agent = fake_agent(
        &folder,
        &[Step::Append(log.clone(), "task-a"), Step::Answer],
        &each_key(vec![Step::Append(log.clone(), "way"), Step::Answer]),
    );
    let report = Job::continue_ways(&project, None, agent, 0)
        .run(&AtomicBool::new(false), |_| {})
        .unwrap();
    assert_eq!(report.error.as_deref(), Some(MAP_LOOKS_DIFFERENT));
    assert!(!log.exists(), "no agent ran on a different map");

    // 4. A foreign map hides run history and missing ways and refuses to run.
    let (folder, project) = stop_after_first_way("continue-foreign");
    rusqlite::Connection::open(Store::default_path(&project))
        .unwrap()
        .execute(
            "UPDATE meta SET value = ?1 WHERE key = 'map_seal'",
            [&"ab".repeat(32)],
        )
        .unwrap();
    let store = Store::open(&Store::default_path(&project)).unwrap();
    assert_eq!(store.last_explain_outcome().unwrap(), None);
    assert!(missing_ways(&store).unwrap().is_empty());
    assert!(stopped_missing_ways(&store).unwrap().is_empty());
    drop(store);
    let log = folder.join("foreign-log.txt");
    let agent = fake_agent(
        &folder,
        &[Step::Append(log.clone(), "task-a"), Step::Answer],
        &each_key(vec![Step::Append(log.clone(), "way"), Step::Answer]),
    );
    let report = Job::continue_ways(&project, None, agent, 0)
        .run(&AtomicBool::new(false), |_| {})
        .unwrap();
    assert!(report.error.as_deref().unwrap().starts_with(NOT_YOURS));
    assert!(!log.exists(), "no agent ran on a foreign map");

    // 5. Stopping before task A stores any features leaves no missing ways.
    let folder = work_folder("continue-stopped-before-a");
    let project = folder.join("project");
    rescan(&project);
    let store = Store::open(&Store::default_path(&project)).unwrap();
    let run = store.start_explain_run("Claude Code", None, 0).unwrap();
    store
        .finish_explain_run(run, RunOutcome::Stopped, Some(0), false)
        .unwrap();
    assert_eq!(
        store.last_explain_outcome().unwrap(),
        Some(RunOutcome::Stopped)
    );
    assert!(missing_ways(&store).unwrap().is_empty());
    assert!(stopped_missing_ways(&store).unwrap().is_empty());
    assert_eq!(RunOutcome::from_name("unknown"), None);
    for outcome in [
        RunOutcome::Stored,
        RunOutcome::Refused,
        RunOutcome::Stopped,
        RunOutcome::Failed,
    ] {
        assert_eq!(RunOutcome::from_name(outcome.as_str()), Some(outcome));
    }
}

// ---------------------------------------------------------------------------
// The file lesson job
// ---------------------------------------------------------------------------

/// A fake agent that runs `before`, writes "asked" into `log` and prints
/// `body` written to a temp file inside `folder`.
fn lesson_agent(folder: &Path, log: &Path, body: &str, before: Vec<Step>) -> AgentCommand {
    let answer_file = folder.join("lesson-answer.json");
    fs::write(&answer_file, body).unwrap();
    let mut steps = before;
    steps.push(Step::Append(log.to_path_buf(), "asked"));
    steps.push(Step::Print(answer_file));
    fake_agent(folder, &steps, &[])
}

#[test]
fn a_lesson_job_stores_the_lesson_and_returns_it_in_report() {
    let folder = work_folder("lesson-good");
    let project = folder.join("project");
    let log = folder.join("log.txt");
    let path = "src/api.ts";
    let answer = serde_json::json!({
        "lessons": [{
            "path": path,
            "segments": [
                {"from": 1, "to": 3, "text": "Brings in the request helper and the scan type."},
                {"from": 5, "to": 8, "text": "Asks the server to create a new scan and returns its id."}
            ]
        }]
    })
    .to_string();
    let agent = lesson_agent(&folder, &log, &answer, vec![]);
    let mut events = Vec::new();
    let report = Job::lesson(&project, None, agent, path, 900)
        .run(&AtomicBool::new(false), |e| events.push(e))
        .unwrap();

    assert_eq!(logged(&log), ["asked"], "one call");
    assert_eq!(report.calls, 1);
    assert_eq!(report.error, None);
    let lesson = report.lesson.as_ref().unwrap();
    assert_eq!(lesson.path, path);
    assert_eq!(lesson.parts.len(), 2);
    assert_eq!(lesson.parts[0].from, 1);
    assert_eq!(lesson.parts[0].to, 3);
    assert_eq!(lesson.text, fs::read_to_string(project.join(path)).unwrap());

    assert!(matches!(
        events[0],
        JobEvent::Tokens {
            used: _,
            estimate: 900
        }
    ));
    assert!(matches!(events.last(), Some(JobEvent::Done(r)) if *r == report));
    assert_eq!(events.len(), 2, "{events:?}");

    let store = Store::open(&Store::default_path(&project)).unwrap();
    assert_eq!(
        lesson_of(&store, &project, path).unwrap().as_ref(),
        Some(lesson)
    );
    let (finished, outcome, _, _) = run_row(&project, report.run);
    assert!(finished);
    assert_eq!(outcome, "stored");
}

#[test]
fn a_lesson_job_handles_refused_answers_and_changed_files() {
    // Refused answer (overlapping lines): nothing stored, run marked refused.
    let folder = work_folder("lesson-refused");
    let project = folder.join("project");
    let log = folder.join("log.txt");
    let path = "src/api.ts";
    let bad = serde_json::json!({
        "lessons": [{
            "path": path,
            "segments": [
                {"from": 1, "to": 5, "text": "First."},
                {"from": 5, "to": 8, "text": "Overlaps line 5."}
            ]
        }]
    })
    .to_string();
    let agent = lesson_agent(&folder, &log, &bad, vec![]);
    let mut events = Vec::new();
    let report = Job::lesson(&project, None, agent, path, 0)
        .run(&AtomicBool::new(false), |e| events.push(e))
        .unwrap();

    assert!(report.lesson.is_none());
    let error = report.error.as_deref().unwrap();
    assert!(error.contains("refused"), "{error}");
    assert!(matches!(events.last(), Some(JobEvent::Failed(e)) if e == error));
    let store = Store::open(&Store::default_path(&project)).unwrap();
    assert_eq!(lesson_of(&store, &project, path).unwrap(), None);
    assert_eq!(run_row(&project, report.run).1, "refused");

    // Agent edits a file during the lesson call: nothing stored, run marked refused.
    let folder = work_folder("lesson-changes");
    let project = folder.join("project");
    let log = folder.join("log.txt");
    let good = serde_json::json!({
        "lessons": [{
            "path": path,
            "segments": [{"from": 1, "to": 3, "text": "Imports."}]
        }]
    })
    .to_string();
    let change = Step::Append(project.join(path), "changed");
    let agent = lesson_agent(&folder, &log, &good, vec![change]);
    let mut events = Vec::new();
    let report = Job::lesson(&project, None, agent, path, 0)
        .run(&AtomicBool::new(false), |e| events.push(e))
        .unwrap();

    assert!(report.files_changed && report.lesson.is_none());
    assert!(report.error.as_deref().unwrap().starts_with(CHANGED_FILES));
    assert!(
        matches!(events.last(), Some(JobEvent::Failed(why)) if why.starts_with(CHANGED_FILES)),
        "{events:?}"
    );
    let store = Store::open(&Store::default_path(&project)).unwrap();
    assert_eq!(lesson_of(&store, &project, path).unwrap(), None);
    assert_eq!(run_row(&project, report.run).1, "refused");
}

#[test]
fn a_lesson_job_skips_agent_when_invalid_and_is_not_blocked_by_map_looks_different() {
    // Unknown file: no run, no agent.
    let folder = work_folder("lesson-missing");
    let project = folder.join("project");
    let log = folder.join("log.txt");
    let agent = lesson_agent(&folder, &log, "{}", vec![]);
    let report = Job::lesson(&project, None, agent, "src/nope.ts", 0)
        .run(&AtomicBool::new(false), |_| {})
        .unwrap();
    assert!(report.error.is_some() && report.run == 0 && report.lesson.is_none());
    assert!(!log.exists(), "no agent was asked");

    // Foreign map: no run, no agent.
    let (folder, project) = explained("lesson-foreign");
    let log = folder.join("log.txt");
    let agent = lesson_agent(&folder, &log, "{}", vec![]);
    rusqlite::Connection::open(Store::default_path(&project))
        .unwrap()
        .execute(
            "UPDATE meta SET value = ?1 WHERE key = 'map_seal'",
            [&"ab".repeat(32)],
        )
        .unwrap();
    let runs_before = runs(&project);
    let report = Job::lesson(&project, None, agent, "src/api.ts", 0)
        .run(&AtomicBool::new(false), |_| {})
        .unwrap();
    assert!(report.error.as_deref().unwrap().starts_with(NOT_YOURS));
    assert!(!log.exists(), "no agent was asked");
    assert_eq!(runs(&project), runs_before, "no run was started");

    // `map_looks_different` is true (all stored features' files are gone), yet a
    // remaining source file can still get a lesson.
    let (folder, project) = explained("lesson-different-map");
    fs::remove_dir_all(project.join("src")).unwrap();
    fs::remove_dir_all(project.join("backend")).unwrap();
    fs::create_dir_all(project.join("other")).unwrap();
    let fresh = "other/solo.ts";
    fs::write(
        project.join(fresh),
        "export function alone(): number {\n  return 42;\n}\n",
    )
    .unwrap();
    let log = folder.join("log.txt");
    let answer = serde_json::json!({
        "lessons": [{
            "path": fresh,
            "segments": [{"from": 1, "to": 3, "text": "Returns the answer 42."}]
        }]
    })
    .to_string();
    let agent = lesson_agent(&folder, &log, &answer, vec![]);
    let report = Job::lesson(&project, None, agent, fresh, 400)
        .run(&AtomicBool::new(false), |_| {})
        .unwrap();
    assert_eq!(report.error, None);
    let lesson = report.lesson.unwrap();
    assert_eq!(lesson.path, fresh);
    assert_eq!(lesson.parts[0].text, "Returns the answer 42.");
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
fn a_change_job_explains_diff_stores_by_hash_and_invalidates_on_edit() {
    let folder = work_folder("change-good");
    let project = folder.join("project");
    git_in(&project, &["init", "-q"]);
    git_in(&project, &["add", "-A"]);
    git_in(&project, &["commit", "-q", "-m", "initial"]);

    let api_path = project.join("src/api.ts");
    let before = fs::read_to_string(&api_path).unwrap();
    fs::write(&api_path, format!("{before}\nexport const rev = 2;\n")).unwrap();

    let log = folder.join("log.txt");
    let answer = serde_json::json!({
        "summary": "Adds a revision constant at the bottom of the API client.",
        "parts": [
            {"part": 1, "text": "Exports rev = 2 at the end of src/api.ts."}
        ]
    })
    .to_string();
    let agent = lesson_agent(&folder, &log, &answer, vec![]);
    let mut events = Vec::new();
    let report = Job::change(&project, None, agent, None, 600)
        .run(&AtomicBool::new(false), |e| events.push(e))
        .unwrap();

    assert_eq!(report.error, None);
    assert_eq!(report.calls, 1);
    assert!(matches!(events.last(), Some(JobEvent::Done(_))));
    let explained = report.change.expect("change explanation returned");
    assert_eq!(
        explained.summary,
        "Adds a revision constant at the bottom of the API client."
    );
    assert_eq!(
        explained.parts,
        vec![Some(
            "Exports rev = 2 at the end of src/api.ts.".to_string()
        )]
    );

    let store = Store::open(&Store::default_path(&project)).unwrap();
    let index = GraphIndex::new(store.load_graph().unwrap());
    let changes = changes_since(&project, "HEAD").unwrap();
    let parts = changed_parts(&index.impact("HEAD", &changes), &index);
    assert_eq!(
        change_explanation_of(&store, &parts).unwrap(),
        Some(*explained)
    );
    assert_eq!(run_row(&project, report.run).1, "stored");

    // Further edits change the diff hash so the cached explanation drops.
    fs::write(&api_path, format!("{before}\nexport const rev = 3;\n")).unwrap();
    let changes2 = changes_since(&project, "HEAD").unwrap();
    let parts2 = changed_parts(&index.impact("HEAD", &changes2), &index);
    assert_eq!(change_explanation_of(&store, &parts2).unwrap(), None);
}

#[test]
fn a_change_job_refuses_bad_answer_and_rejects_agent_file_edits() {
    // Bad answer: refused, nothing stored.
    let folder = work_folder("change-refused");
    let project = folder.join("project");
    git_in(&project, &["init", "-q"]);
    git_in(&project, &["add", "-A"]);
    git_in(&project, &["commit", "-q", "-m", "initial"]);
    let api_path = project.join("src/api.ts");
    let before = fs::read_to_string(&api_path).unwrap();
    fs::write(&api_path, format!("{before}\nexport const rev = 2;\n")).unwrap();

    let log = folder.join("log.txt");
    let bad = serde_json::json!({
        "summary": "Bad part index.",
        "parts": [{"part": 99, "text": "Does not exist."}]
    })
    .to_string();
    let agent = lesson_agent(&folder, &log, &bad, vec![]);
    let mut events = Vec::new();
    let report = Job::change(&project, None, agent, Some("HEAD"), 0)
        .run(&AtomicBool::new(false), |e| events.push(e))
        .unwrap();
    assert!(report.change.is_none());
    let error = report.error.as_deref().unwrap();
    assert!(error.contains("refused"), "{error}");
    assert!(matches!(events.last(), Some(JobEvent::Failed(e)) if e == error));
    assert_eq!(run_row(&project, report.run).1, "refused");

    // Agent modifies a file during the call: answer thrown away, run marked refused.
    let folder = work_folder("change-edits");
    let project = folder.join("project");
    git_in(&project, &["init", "-q"]);
    git_in(&project, &["add", "-A"]);
    git_in(&project, &["commit", "-q", "-m", "initial"]);
    let api_path = project.join("src/api.ts");
    let before = fs::read_to_string(&api_path).unwrap();
    fs::write(&api_path, format!("{before}\nexport const rev = 2;\n")).unwrap();

    let log = folder.join("log.txt");
    let good = serde_json::json!({
        "summary": "Adds a revision constant.",
        "parts": [{"part": 1, "text": "Exports rev = 2."}]
    })
    .to_string();
    let agent = lesson_agent(
        &folder,
        &log,
        &good,
        vec![Step::Append(project.join("src/client.ts"), "tampered")],
    );
    let report = Job::change(&project, None, agent, None, 0)
        .run(&AtomicBool::new(false), |_| {})
        .unwrap();
    assert!(report.files_changed && report.change.is_none());
    assert!(report.error.as_deref().unwrap().starts_with(CHANGED_FILES));
    assert_eq!(run_row(&project, report.run).1, "refused");
}

#[test]
fn a_change_job_skips_agent_when_clean_or_foreign_and_is_not_blocked_by_map_looks_different() {
    // Clean tree (no changed parts): no run, no agent.
    let folder = work_folder("change-clean");
    let project = folder.join("project");
    git_in(&project, &["init", "-q"]);
    git_in(&project, &["add", "-A"]);
    git_in(&project, &["commit", "-q", "-m", "initial"]);
    let log = folder.join("log.txt");
    let agent = lesson_agent(&folder, &log, "{}", vec![]);
    let report = Job::change(&project, None, agent, None, 0)
        .run(&AtomicBool::new(false), |_| {})
        .unwrap();
    assert!(report.error.is_some() && report.run == 0 && report.change.is_none());
    assert!(!log.exists(), "no agent was asked");

    // Foreign map: no run, no agent.
    let (folder, project) = explained("change-foreign");
    git_in(&project, &["init", "-q"]);
    git_in(&project, &["add", "-A"]);
    git_in(&project, &["commit", "-q", "-m", "initial"]);
    let api_path = project.join("src/api.ts");
    let before = fs::read_to_string(&api_path).unwrap();
    fs::write(&api_path, format!("{before}\nexport const rev = 2;\n")).unwrap();
    rusqlite::Connection::open(Store::default_path(&project))
        .unwrap()
        .execute(
            "UPDATE meta SET value = ?1 WHERE key = 'map_seal'",
            [&"ab".repeat(32)],
        )
        .unwrap();
    let log = folder.join("log.txt");
    let agent = lesson_agent(&folder, &log, "{}", vec![]);
    let runs_before = runs(&project);
    let report = Job::change(&project, None, agent, None, 0)
        .run(&AtomicBool::new(false), |_| {})
        .unwrap();
    assert!(report.error.as_deref().unwrap().starts_with(NOT_YOURS));
    assert!(!log.exists(), "no agent was asked");
    assert_eq!(runs(&project), runs_before);

    // `map_looks_different` is true (all stored features' files are gone), yet a
    // diff on a remaining file can still be explained.
    let (folder, project) = explained("change-different-map");
    fs::remove_dir_all(project.join("src")).unwrap();
    fs::remove_dir_all(project.join("backend")).unwrap();
    fs::create_dir_all(project.join("other")).unwrap();
    let solo = project.join("other/solo.ts");
    fs::write(&solo, "export function alone(): number {\n  return 1;\n}\n").unwrap();
    git_in(&project, &["init", "-q"]);
    git_in(&project, &["add", "-A"]);
    git_in(&project, &["commit", "-q", "-m", "initial"]);
    fs::write(
        &solo,
        "export function alone(): number {\n  return 42;\n}\n",
    )
    .unwrap();
    let log = folder.join("log.txt");
    let answer = serde_json::json!({
        "summary": "Changes the returned constant from 1 to 42.",
        "parts": [{"part": 1, "text": "Returns 42 instead of 1 in alone."}]
    })
    .to_string();
    let agent = lesson_agent(&folder, &log, &answer, vec![]);
    let report = Job::change(&project, None, agent, None, 400)
        .run(&AtomicBool::new(false), |_| {})
        .unwrap();
    assert_eq!(report.error, None);
    let explained = report.change.unwrap();
    assert_eq!(
        explained.summary,
        "Changes the returned constant from 1 to 42."
    );
    assert_eq!(
        explained.parts,
        vec![Some("Returns 42 instead of 1 in alone.".to_string())]
    );
}
