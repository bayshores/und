//! Runs fake coding agents, made from the system's own tools, so these
//! tests pass on Linux, macOS and Windows with no agent installed. No test
//! here starts a real agent.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use und_core::agents::{
    detect_in, files_unchanged, run, AgentCommand, Limits, RunError, RunEvent, RunOutput,
};
use und_core::store::Store;
use und_core::{scan, ScanOptions};

/// A new empty folder for one test.
fn work_folder(name: &str) -> PathBuf {
    static COUNT: AtomicU64 = AtomicU64::new(0);
    let folder = std::env::temp_dir().join(format!(
        "und-agents-{name}-{}-{}",
        std::process::id(),
        COUNT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = fs::remove_dir_all(&folder);
    fs::create_dir_all(&folder).unwrap();
    folder
}

/// What a fake agent does.
enum Fake<'a> {
    /// Prints this file.
    Canned(&'a Path),
    /// Sleeps for 30 seconds.
    Sleeps,
    /// Starts a program that sleeps, writes that program's id to this
    /// file, prints `started`, and waits for it.
    StartsChild(&'a Path),
    /// Writes two lines to standard error and exits with 3.
    Fails,
    /// Prints what arrives on standard input, once it is closed.
    EchoesStdin,
    /// Copies this file to `{answer_file}` and prints something else.
    WritesAnswerFile(&'a Path),
}

fn words(list: &[&str]) -> Vec<String> {
    list.iter().map(|word| word.to_string()).collect()
}

/// The "other command" for a fake agent: `sh -c` on Unix, `cmd /C` or
/// `powershell` on Windows.
#[cfg(unix)]
fn fake_agent(fake: Fake) -> AgentCommand {
    let path = |p: &Path| p.to_str().unwrap().to_string();
    let command = match fake {
        Fake::Canned(file) => vec![
            "sh".into(),
            "-c".into(),
            "cat \"$1\"".into(),
            "_".into(),
            path(file),
        ],
        Fake::Sleeps => words(&["sh", "-c", "sleep 30"]),
        Fake::StartsChild(pid_file) => vec![
            "sh".into(),
            "-c".into(),
            "sleep 30 & echo $! > \"$1\"; echo started; wait".into(),
            "_".into(),
            path(pid_file),
        ],
        Fake::Fails => words(&[
            "sh",
            "-c",
            "echo 'something broke' >&2; echo 'more detail' >&2; exit 3",
        ]),
        Fake::EchoesStdin => words(&["sh", "-c", "cat"]),
        Fake::WritesAnswerFile(file) => vec![
            "sh".into(),
            "-c".into(),
            "cp \"$1\" \"$2\"; echo chatter".into(),
            "_".into(),
            path(file),
            "{answer_file}".into(),
        ],
    };
    AgentCommand::Other(command)
}

#[cfg(windows)]
fn fake_agent(fake: Fake) -> AgentCommand {
    let path = |p: &Path| p.to_str().unwrap().to_string();
    let command = match fake {
        Fake::Canned(file) => vec!["cmd".into(), "/C".into(), "type".into(), path(file)],
        Fake::Sleeps => words(&["cmd", "/C", "ping", "-n", "30", "127.0.0.1"]),
        Fake::StartsChild(pid_file) => vec![
            "powershell".into(),
            "-NoProfile".into(),
            "-Command".into(),
            format!(
                "$p = Start-Process -FilePath ping -ArgumentList '-n','30','127.0.0.1' \
                 -PassThru -NoNewWindow; Set-Content -Path '{}' -Value $p.Id; Write-Output started; Start-Sleep 30",
                path(pid_file)
            ),
        ],
        Fake::Fails => words(&[
            "cmd",
            "/C",
            "echo something broke 1>&2& echo more detail 1>&2& exit 3",
        ]),
        Fake::EchoesStdin => words(&["cmd", "/C", "sort"]),
        Fake::WritesAnswerFile(file) => vec![
            "cmd".into(),
            "/C".into(),
            "copy".into(),
            "/Y".into(),
            path(file),
            "{answer_file}".into(),
        ],
    };
    AgentCommand::Other(command)
}

/// Whether a process with this id still runs. A killed process may stay
/// a zombie for a moment until its new parent reaps it, so this waits up
/// to two seconds for it to go.
fn still_running(pid: u32) -> bool {
    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        if !process_exists(pid) {
            return false;
        }
        if Instant::now() >= deadline {
            return true;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[cfg(unix)]
fn process_exists(pid: u32) -> bool {
    std::process::Command::new("kill")
        .args(["-0", &pid.to_string()])
        .stderr(std::process::Stdio::null())
        .status()
        .map(|status| status.success())
        .unwrap_or(false)
}

#[cfg(windows)]
fn process_exists(pid: u32) -> bool {
    let output = std::process::Command::new("tasklist")
        .args(["/FI", &format!("PID eq {pid}"), "/NH"])
        .output()
        .unwrap();
    String::from_utf8_lossy(&output.stdout)
        .split_whitespace()
        .any(|word| word == pid.to_string())
}

/// Runs `cmd` with no stop flag and returns its result with the process id
/// it reported.
fn run_fake(
    cmd: &AgentCommand,
    project: &Path,
    task: &str,
    timeout: Duration,
    cancel: &AtomicBool,
) -> (Result<RunOutput, RunError>, Option<u32>, Vec<RunEvent>) {
    let mut events = Vec::new();
    let result = run(
        cmd,
        project,
        task,
        Limits::with_timeout(timeout),
        cancel,
        |event| events.push(event),
    );
    let pid = events.iter().find_map(|event| match event {
        RunEvent::Started { pid } => Some(*pid),
        _ => None,
    });
    (result, pid, events)
}

const ANSWER: &str = r#"{"features":[{"key":"upload","name":"uploading a video"}]}"#;

#[test]
fn a_canned_answer_comes_back() {
    let work = work_folder("canned");
    let canned = work.join("answer.json");
    fs::write(&canned, ANSWER).unwrap();
    let cancel = AtomicBool::new(false);
    let (result, pid, events) = run_fake(
        &fake_agent(Fake::Canned(&canned)),
        &work,
        "task",
        Duration::from_secs(20),
        &cancel,
    );
    let output = result.unwrap();
    assert_eq!(output.text.trim(), ANSWER);
    assert!(!output.used_exact);
    assert_eq!(output.used_tokens, ("task".len() + output.text.len()) / 4);
    assert!(pid.is_some());
    assert_eq!(events.last(), Some(&RunEvent::Finished));
    assert!(events.contains(&RunEvent::Output {
        bytes: output.text.len()
    }));
    fs::remove_dir_all(&work).unwrap();
}

#[test]
fn a_slow_agent_is_stopped_at_the_timeout() {
    let work = work_folder("slow");
    let cancel = AtomicBool::new(false);
    let started = Instant::now();
    let (result, pid, _) = run_fake(
        &fake_agent(Fake::Sleeps),
        &work,
        "task",
        Duration::from_secs(1),
        &cancel,
    );
    assert!(started.elapsed() < Duration::from_secs(3));
    let error = result.unwrap_err();
    assert!(matches!(error, RunError::TimedOut { .. }));
    assert_eq!(
        error.to_string(),
        format!(
            "{} took longer than 1 second, und stopped it",
            if cfg!(windows) { "cmd" } else { "sh" }
        )
    );
    assert!(!still_running(pid.unwrap()));
    fs::remove_dir_all(&work).unwrap();
}

#[test]
fn a_stopped_agent_is_gone() {
    let work = work_folder("cancel");
    let cancel = Arc::new(AtomicBool::new(false));
    let flag = cancel.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(200));
        flag.store(true, Ordering::Relaxed);
    });
    let started = Instant::now();
    let (result, pid, _) = run_fake(
        &fake_agent(Fake::Sleeps),
        &work,
        "task",
        Duration::from_secs(20),
        &cancel,
    );
    assert!(started.elapsed() < Duration::from_secs(3));
    assert!(matches!(result, Err(RunError::Cancelled { .. })));
    assert!(!still_running(pid.unwrap()));
    fs::remove_dir_all(&work).unwrap();
}

#[test]
fn what_the_agent_started_is_stopped_too() {
    let work = work_folder("child");
    let pid_file = work.join("child.pid");
    let cancel = AtomicBool::new(false);
    // The fake prints a line once its child runs and the id is written.
    // That output, with the id in place, stops the run, so the test waits for an event instead of
    // a fixed time (PowerShell alone takes seconds to start on Windows).
    // Timeout and stop kill the tree the same way; the timeout itself is
    // tested above.
    let result = run(
        &fake_agent(Fake::StartsChild(&pid_file)),
        &work,
        "task",
        Limits::with_timeout(Duration::from_secs(30)),
        &cancel,
        |event| {
            // The child's own output may come first; stop once the id is
            // there.
            let written =
                fs::read_to_string(&pid_file).is_ok_and(|text| text.trim().parse::<u32>().is_ok());
            if matches!(event, RunEvent::Output { .. }) && written {
                cancel.store(true, Ordering::Relaxed);
            }
        },
    );
    assert!(
        matches!(result, Err(RunError::Cancelled { .. })),
        "{result:?}"
    );
    let child: u32 = fs::read_to_string(&pid_file)
        .expect("the fake agent wrote its child's id")
        .trim()
        .parse()
        .unwrap();
    assert!(!still_running(child), "the agent's child still runs");
    fs::remove_dir_all(&work).unwrap();
}

#[test]
fn an_error_says_the_first_line_of_standard_error() {
    let work = work_folder("fails");
    let cancel = AtomicBool::new(false);
    let (result, _, _) = run_fake(
        &fake_agent(Fake::Fails),
        &work,
        "task",
        Duration::from_secs(20),
        &cancel,
    );
    let error = result.unwrap_err();
    assert!(
        matches!(&error, RunError::Failed { said: Some(said), .. } if said == "something broke"),
        "{error:?}"
    );
    assert!(error
        .to_string()
        .ends_with("stopped with an error, it said something broke"));
    fs::remove_dir_all(&work).unwrap();
}

#[test]
fn the_task_arrives_on_standard_input_and_it_is_closed() {
    let work = work_folder("stdin");
    let cancel = AtomicBool::new(false);
    // Already in sorted order, as the Windows fake sorts the lines.
    let task = "a first line\nb second line\n";
    let (result, _, _) = run_fake(
        &fake_agent(Fake::EchoesStdin),
        &work,
        task,
        Duration::from_secs(20),
        &cancel,
    );
    // The fake only ends once standard input is closed.
    let text = result.unwrap().text;
    let lines: Vec<&str> = text.lines().map(str::trim).collect();
    assert_eq!(lines, ["a first line", "b second line"]);
    fs::remove_dir_all(&work).unwrap();
}

#[test]
fn an_answer_file_wins_over_standard_output() {
    let work = work_folder("answer-file");
    let canned = work.join("canned.json");
    fs::write(&canned, ANSWER).unwrap();
    let cancel = AtomicBool::new(false);
    let (result, _, _) = run_fake(
        &fake_agent(Fake::WritesAnswerFile(&canned)),
        &work,
        "task",
        Duration::from_secs(20),
        &cancel,
    );
    assert_eq!(result.unwrap().text, ANSWER);
    fs::remove_dir_all(&work).unwrap();
}

#[test]
fn a_missing_program_is_not_installed() {
    let work = work_folder("missing");
    let cancel = AtomicBool::new(false);
    let cmd = AgentCommand::Other(words(&["und-no-such-agent-here", "--flag"]));
    let (result, pid, _) = run_fake(&cmd, &work, "task", Duration::from_secs(5), &cancel);
    assert_eq!(
        result.unwrap_err().to_string(),
        "und-no-such-agent-here is not installed on this computer"
    );
    assert!(pid.is_none());
    let (result, _, _) = run_fake(
        &AgentCommand::Other(Vec::new()),
        &work,
        "task",
        Duration::from_secs(5),
        &cancel,
    );
    assert_eq!(result.unwrap_err(), RunError::NoCommand);
    fs::remove_dir_all(&work).unwrap();
}

/// Not a real test: when an agent run starts this test program with
/// `UND_TASK=1`, this prints the arguments, the working folder and
/// `NO_COLOR` as one JSON line, so a test sees exactly what arrived.
#[test]
fn fake_agent_that_prints_its_arguments() {
    if std::env::var_os("UND_TASK").is_none() {
        return;
    }
    let args: Vec<String> = std::env::args().skip(1).collect();
    let line = serde_json::json!({
        "args": args,
        "cwd": std::env::current_dir().unwrap(),
        "no_color": std::env::var("NO_COLOR").ok(),
    });
    println!("UND-FAKE {line}");
}

#[test]
fn an_argument_with_spaces_and_quotes_stays_one_argument() {
    let work = work_folder("args");
    let tricky = r#"a "b" c's & d | e; $HOME %PATH%"#;
    let program = std::env::current_exe().unwrap();
    // The test program runs only the fake above: `--exact` with its name.
    // The other words are test name filters to it, which match nothing.
    let cmd = AgentCommand::Other(vec![
        program.to_str().unwrap().to_string(),
        "fake_agent_that_prints_its_arguments".into(),
        "--exact".into(),
        "--nocapture".into(),
        "--test-threads=1".into(),
        tricky.into(),
        "in {project}".into(),
    ]);
    let cancel = AtomicBool::new(false);
    let (result, _, _) = run_fake(&cmd, &work, "task", Duration::from_secs(20), &cancel);
    let text = result.unwrap().text;
    // The test harness prints the test's name on the same line first.
    let line = text
        .lines()
        .find_map(|line| line.split_once("UND-FAKE ").map(|(_, json)| json))
        .unwrap_or_else(|| panic!("the fake printed no line: {text}"));
    let seen: serde_json::Value = serde_json::from_str(line).unwrap();
    let args: Vec<&str> = seen["args"]
        .as_array()
        .unwrap()
        .iter()
        .map(|arg| arg.as_str().unwrap())
        .collect();
    assert!(args.contains(&tricky), "{args:?}");
    let project = format!("in {}", work.display());
    assert!(args.contains(&project.as_str()), "{args:?}");
    assert_eq!(
        fs::canonicalize(seen["cwd"].as_str().unwrap()).unwrap(),
        fs::canonicalize(&work).unwrap()
    );
    assert_eq!(seen["no_color"], "1");
    fs::remove_dir_all(&work).unwrap();
}

#[test]
fn detect_in_finds_a_fake_agent_and_reads_its_version() {
    let work = work_folder("detect");
    if cfg!(windows) {
        fs::write(
            work.join("claude.cmd"),
            "@echo 9.9.9 (fake Claude Code)\r\n",
        )
        .unwrap();
    } else {
        let program = work.join("claude");
        fs::write(
            &program,
            "#!/bin/sh\necho '9.9.9 (fake Claude Code)'\necho second\n",
        )
        .unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).unwrap();
        }
    }
    let found = detect_in(std::slice::from_ref(&work));
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].agent.id, "claude");
    assert!(found[0].path.starts_with(&work));
    assert_eq!(
        found[0].version.as_deref(),
        Some("9.9.9 (fake Claude Code)")
    );
    assert!(detect_in(&[work.join("empty")]).is_empty());
    fs::remove_dir_all(&work).unwrap();
}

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

#[test]
fn files_unchanged_reports_a_changed_file() {
    let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/typescript");
    let work = work_folder("unchanged");
    let project = work.join("shop");
    copy_folder(&fixture, &project);
    let db_path = work.join("graph.db");
    scan(&ScanOptions {
        root: project.clone(),
        db_path: Some(db_path.clone()),
        force: false,
    })
    .unwrap();
    let store = Store::open(&db_path).unwrap();
    assert!(files_unchanged(&store, &project).unwrap().is_empty());

    fs::write(project.join("src/app.ts"), "// changed by an agent\n").unwrap();
    fs::remove_file(project.join("src/store.ts")).unwrap();
    assert_eq!(
        files_unchanged(&store, &project).unwrap(),
        ["src/app.ts", "src/store.ts"]
    );
    drop(store);
    fs::remove_dir_all(&work).unwrap();
}
