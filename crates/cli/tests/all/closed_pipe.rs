//! A und command whose reader closes the pipe ends quietly: no panic
//! message on standard error, and exit code 0. The reader is closed
//! before und can print, so the first print already fails, whatever the
//! size of the pipe's buffer. No test here starts or even finds a real
//! agent: `UND_AGENT_DIRS` is empty for every run.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};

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

/// A new folder for one test, with a copy of `fixtures/webapp` in
/// `project`.
fn work_folder(name: &str) -> PathBuf {
    static COUNT: AtomicU64 = AtomicU64::new(0);
    let folder = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!(
        "und-pipe-{name}-{}-{}",
        std::process::id(),
        COUNT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = fs::remove_dir_all(&folder);
    copy_folder(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/webapp"),
        &folder.join("project"),
    );
    folder
}

fn und(args: &[&str]) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_und"));
    command
        .args(args)
        .env("UND_AGENT_DIRS", "")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    command
}

/// Runs `und <args>` and closes the read end of its standard output
/// right away.
fn with_a_reader_that_closes(args: &[&str]) -> Output {
    let mut child = und(args).spawn().unwrap();
    drop(child.stdout.take());
    child.wait_with_output().unwrap()
}

fn assert_ended_quietly(output: &Output, what: &str) {
    let error = String::from_utf8_lossy(&output.stderr);
    assert_eq!(error, "", "{what} wrote to standard error");
    assert_eq!(output.status.code(), Some(0), "{what}");
}

#[test]
fn commands_with_a_long_output_end_quietly_when_the_reader_closes() {
    let folder = work_folder("long");
    let project = folder.join("project");
    let path = project.to_str().unwrap();
    for args in [
        vec!["explain", path, "--task"],
        vec!["explain", path],
        vec!["tour", path],
    ] {
        let output = with_a_reader_that_closes(&args);
        assert_ended_quietly(&output, &format!("und {}", args[0]));
    }
}

/// Another failure to print is still a failure. Output sent to
/// `/dev/full` fails with "No space left on device", which is not a
/// closed pipe, so it must still show its message and end with an error.
#[cfg(target_os = "linux")]
#[test]
fn a_full_disk_is_still_an_error() {
    let Ok(full) = fs::OpenOptions::new().write(true).open("/dev/full") else {
        return;
    };
    let folder = work_folder("full");
    let project = folder.join("project");
    let output = und(&["explain", project.to_str().unwrap(), "--task"])
        .stdout(full)
        .output()
        .unwrap();
    let error = String::from_utf8_lossy(&output.stderr);
    assert!(error.contains("failed printing to stdout"), "{error}");
    assert_ne!(output.status.code(), Some(0));
}

/// The explain job must stop its agents when the pipe closes in the
/// middle of a run, and the run must end quietly. The reader reads the
/// first line, which und prints before the agent starts, and closes the
/// pipe. The next line, after the agent's answer to task A, then fails
/// to print. No agent for a feature may start after that.
#[cfg(unix)]
#[test]
fn a_run_stops_without_starting_more_agents_when_the_reader_closes() {
    use std::io::{BufRead, BufReader};

    let folder = work_folder("run");
    let project = folder.join("project");
    let log = folder.join("log.txt");
    let answer = Path::new(env!("CARGO_MANIFEST_DIR")).join("../core/tests/explain/good.json");
    let script = folder.join("agent.sh");
    fs::write(
        &script,
        format!(
            "#!/bin/sh\ncat > /dev/null\necho started >> '{}'\ncat '{}'\n",
            log.display(),
            answer.display()
        ),
    )
    .unwrap();
    let command = format!("sh '{}'", script.display());

    let mut child = und(&[
        "explain",
        project.to_str().unwrap(),
        "--run",
        "--yes",
        "--command",
        &command,
    ])
    .spawn()
    .unwrap();
    let mut first = String::new();
    BufReader::new(child.stdout.take().unwrap())
        .read_line(&mut first)
        .unwrap();
    assert!(first.starts_with("Running "), "{first}");
    // The reader is dropped here, with the line it read.
    let output = child.wait_with_output().unwrap();

    assert_ended_quietly(&output, "und explain --run");
    let started = fs::read_to_string(&log).unwrap_or_default();
    assert_eq!(started.lines().count(), 1, "only task A ran: {started:?}");
}
