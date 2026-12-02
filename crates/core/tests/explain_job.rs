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
use und_core::explain::{Job, JobEvent, CHANGED_FILES, STOPPED_FOR_CHANGED_FILES};
use und_core::store::Store;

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

/// One thing a fake agent does.
#[derive(Clone)]
enum Step {
    /// Prints the canned answer `good.json` (task A) or `way-<key>.json`.
    Answer,
    /// Waits 30 seconds.
    Hang,
    /// Waits until this file exists.
    WaitFor(PathBuf),
    /// Appends a line with this word to the file.
    Append(PathBuf, &'static str),
    /// Appends its own process id to the file (Unix only).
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
    if cfg!(windows) {
        let mut label = 0;
        let mut render = |steps: &[Step], key: Option<&str>| {
            let mut lines = Vec::new();
            for step in steps {
                match step {
                    Step::Answer => lines.push(format!("type \"{}\"", text(&answer(key)))),
                    Step::Hang => lines.push("ping -n 30 127.0.0.1 >nul".to_string()),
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
                        lines.push(format!("echo {word}>>\"{}\"", text(file)))
                    }
                    #[cfg(unix)]
                    Step::RecordPid(_) => unreachable!(),
                }
            }
            lines.push("exit /b 0".to_string());
            lines.join("\r\n")
        };
        let mut script = String::from("@echo off\r\n");
        for (at, (key, _)) in ways.iter().enumerate() {
            script.push_str(&format!(
                "findstr /C:\"key: {key}\" \"%~1\" >nul && goto key{at}\r\n"
            ));
        }
        script.push_str(&render(task_a, None));
        script.push_str("\r\n");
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
                    Step::Hang => "sleep 30".to_string(),
                    Step::WaitFor(file) => {
                        format!("while [ ! -e '{}' ]; do sleep 0.02; done", text(file))
                    }
                    Step::Append(file, word) => format!("echo {word} >> '{}'", text(file)),
                    #[cfg(unix)]
                    Step::RecordPid(file) => format!("echo $$ >> '{}'", text(file)),
                });
            }
            lines.push(":".to_string());
            lines.join("\n")
        };
        let mut script = String::from("task=$(cat)\ncase \"$task\" in\n");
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
    assert_eq!(report.calls, 4);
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
    let job = Job::new(&project, None, agent, 0);
    let started = Instant::now();
    let report = job
        .run(&AtomicBool::new(false), |event| {
            if event == JobEvent::WayStored(KEYS[0].into()) {
                fs::write(&go, "").unwrap();
            }
        })
        .unwrap();

    assert!(started.elapsed() < Duration::from_secs(20));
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
    let job = Job::new(&project, None, agent, 0);
    let mut readings = 0;
    let report = job
        .run(&AtomicBool::new(false), |event| {
            if matches!(event, JobEvent::Reading(_)) {
                readings += 1;
                if readings == WAYS {
                    // Both are running: wait until both said so, then let
                    // them finish. A third agent would have started by now.
                    let deadline = Instant::now() + Duration::from_secs(20);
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
    job.way_timeout = Duration::from_secs(60);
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
    assert!(started.elapsed() < Duration::from_secs(20));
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
    let job = Job::new(&project, None, agent, 0);
    let cancel = AtomicBool::new(false);
    let alive = |pid: &str| {
        std::process::Command::new("kill")
            .args(["-0", pid])
            .stderr(std::process::Stdio::null())
            .status()
            .unwrap()
            .success()
    };
    let mut readings = 0;
    let mut both_gone = false;
    job.run(&cancel, |event| {
        if !matches!(event, JobEvent::Reading(_)) {
            return;
        }
        readings += 1;
        if readings < 2 {
            return;
        }
        let deadline = Instant::now() + Duration::from_secs(10);
        let read = || fs::read_to_string(&pids).unwrap_or_default();
        while read().lines().count() < 2 && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        cancel.store(true, Ordering::Relaxed);
        // This thread does not return until both are gone.
        let text = read();
        let ids: Vec<&str> = text.lines().collect();
        while ids.iter().any(|pid| alive(pid)) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        both_gone = ids.len() == 2 && !ids.iter().any(|pid| alive(pid));
    })
    .unwrap();
    assert!(both_gone);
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
