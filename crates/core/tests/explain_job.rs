//! The explain job (`explain::Job`) run by fake agents made from the
//! system's own tools, so these tests pass on Linux, macOS and Windows
//! with no agent installed. No test here starts a real agent. A fake
//! agent picks its canned answer by the feature key in the task.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

use und_core::agents::AgentCommand;
use und_core::explain::{Job, JobEvent, CHANGED_FILES};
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

/// What the fake agent does for task B of a feature.
#[derive(Clone, Copy, PartialEq)]
enum Way {
    Answers,
    Hangs,
}

/// Writes the fake agent's script into `folder` and returns its command.
/// Task A gets `good.json`; task B of each key gets `way-<key>.json`, or
/// hangs. With `change`, it first appends a line to that file.
fn fake_agent(folder: &Path, ways: &[(&str, Way)], change: Option<&Path>) -> AgentCommand {
    let answers = answers();
    let text = |p: &Path| p.to_str().unwrap().to_string();
    if cfg!(windows) {
        let mut script = String::from("@echo off\r\n");
        if let Some(file) = change {
            script.push_str(&format!("echo changed>>\"{}\"\r\n", text(file)));
        }
        for (key, way) in ways {
            let then = match way {
                Way::Answers => format!(
                    "type \"{}\"",
                    text(&answers.join(format!("way-{key}.json")))
                ),
                Way::Hangs => "ping -n 30 127.0.0.1 >nul".to_string(),
            };
            script.push_str(&format!(
                "findstr /C:\"key: {key}\" \"%~1\" >nul && ({then} & exit /b 0)\r\n"
            ));
        }
        script.push_str(&format!(
            "type \"{}\"\r\n",
            text(&answers.join("good.json"))
        ));
        let path = folder.join("fake.cmd");
        fs::write(&path, script).unwrap();
        AgentCommand::Other(vec![text(&path), "{task_file}".into()])
    } else {
        let mut script = String::from("task=$(cat)\n");
        if let Some(file) = change {
            script.push_str(&format!("echo changed >> '{}'\n", text(file)));
        }
        script.push_str("case \"$task\" in\n");
        for (key, way) in ways {
            let then = match way {
                Way::Answers => format!("cat '{}'", text(&answers.join(format!("way-{key}.json")))),
                Way::Hangs => "sleep 30".to_string(),
            };
            script.push_str(&format!("  *\"key: {key}\"*) {then} ;;\n"));
        }
        script.push_str(&format!(
            "  *) cat '{}' ;;\nesac\n",
            text(&answers.join("good.json"))
        ));
        let path = folder.join("fake.sh");
        fs::write(&path, script).unwrap();
        AgentCommand::Other(vec!["sh".into(), text(&path)])
    }
}

fn all_answer() -> Vec<(&'static str, Way)> {
    KEYS.iter().map(|key| (*key, Way::Answers)).collect()
}

fn stored(project: &Path) -> (usize, usize) {
    let store = Store::open(&Store::default_path(project)).unwrap();
    let features = store.features().unwrap();
    let ways = features.iter().filter(|f| !f.body.way.is_empty()).count();
    (features.len(), ways)
}

#[test]
fn a_job_stores_the_features_then_a_way_for_each() {
    let folder = work_folder("all");
    let project = folder.join("project");
    let job = Job::new(
        &project,
        None,
        fake_agent(&folder, &all_answer(), None),
        5000,
    );
    let mut events = Vec::new();
    let report = job
        .run(&AtomicBool::new(false), |e| events.push(e))
        .unwrap();

    assert_eq!(report.features, KEYS);
    let mut ways = report.ways.clone();
    ways.sort();
    let mut keys = KEYS.to_vec();
    keys.sort();
    assert_eq!(ways, keys);
    assert!(report.failed.is_empty(), "{:?}", report.failed);
    assert!(report.error.is_none() && !report.stopped);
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
            .position(|e| *e == JobEvent::Reading(key.into()))
            .unwrap();
        let done = events
            .iter()
            .position(|e| *e == JobEvent::WayStored(key.into()))
            .unwrap();
        assert!(read < done);
    }
    assert!(matches!(events.last(), Some(JobEvent::Done(r)) if *r == report));

    // The run row holds the outcome and und's own count.
    let store = Store::open(&Store::default_path(&project)).unwrap();
    assert_eq!(store.explain_tokens_used().unwrap(), report.used as u64);
    // The name stored for the mark: the program's file name.
    let program = if cfg!(windows) { "fake" } else { "sh" };
    assert_eq!(store.features().unwrap()[0].agent, program);
}

#[test]
fn one_task_b_that_times_out_does_not_stop_the_others() {
    let folder = work_folder("timeout");
    let project = folder.join("project");
    let ways = [
        (KEYS[0], Way::Answers),
        (KEYS[1], Way::Answers),
        (KEYS[2], Way::Hangs),
    ];
    let mut job = Job::new(&project, None, fake_agent(&folder, &ways, None), 0);
    job.way_timeout = Duration::from_secs(1);
    let report = job.run(&AtomicBool::new(false), |_| {}).unwrap();

    let mut got = report.ways.clone();
    got.sort();
    assert_eq!(got, [KEYS[1], KEYS[0]]);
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
fn an_agent_that_changes_a_file_gets_nothing_stored() {
    let folder = work_folder("changes");
    let project = folder.join("project");
    let file = project.join("src/api.ts");
    let job = Job::new(
        &project,
        None,
        fake_agent(&folder, &all_answer(), Some(&file)),
        0,
    );
    let mut events = Vec::new();
    let report = job
        .run(&AtomicBool::new(false), |e| events.push(e))
        .unwrap();

    let error = report.error.clone().unwrap();
    assert!(error.starts_with(CHANGED_FILES), "{error}");
    assert!(error.contains("src/api.ts"), "{error}");
    assert!(report.features.is_empty());
    assert_eq!(stored(&project), (0, 0));
    assert!(matches!(events.last(), Some(JobEvent::Failed(e)) if *e == error));
}

#[test]
fn stopping_the_job_kills_the_agent_and_keeps_the_features() {
    let folder = work_folder("stop");
    let project = folder.join("project");
    let ways: Vec<(&str, Way)> = KEYS.iter().map(|key| (*key, Way::Hangs)).collect();
    let job = Job::new(&project, None, fake_agent(&folder, &ways, None), 0);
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
}
