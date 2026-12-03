//! Runs fake coding agents, made from the system's own tools, so these
//! tests pass on Linux, macOS and Windows with no agent installed. No test
//! here starts a real agent.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use und_core::agents::{
    changed_files, detect_in, run, AgentCommand, KnownAgent, Limits, OutputKind, RunError,
    RunEvent, RunOutput,
};
use und_core::store::Store;
use und_core::{scan, ScanOptions};

/// `path` as a path relative to the current folder.
fn relative_to_current(path: &Path) -> PathBuf {
    let here = fs::canonicalize(std::env::current_dir().unwrap()).unwrap();
    let there = fs::canonicalize(path).unwrap();
    let here: Vec<_> = here.components().collect();
    let there: Vec<_> = there.components().collect();
    let common = here.iter().zip(&there).take_while(|(a, b)| a == b).count();
    let mut relative = PathBuf::new();
    for _ in common..here.len() {
        relative.push("..");
    }
    for part in &there[common..] {
        relative.push(part);
    }
    relative
}

/// A new empty folder for one test, next to the build, so a relative path
/// to it exists on every system.
fn work_folder(name: &str) -> PathBuf {
    static COUNT: AtomicU64 = AtomicU64::new(0);
    let folder = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!(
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
    /// Starts a program that sleeps 2 to 3 seconds and keeps standard
    /// output open, then prints `answer` and exits.
    LeavesChildBehind,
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
        Fake::LeavesChildBehind => words(&["sh", "-c", "(sleep 3 &); echo answer"]),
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
        Fake::LeavesChildBehind => words(&[
            "cmd",
            "/C",
            "start /B ping -n 3 127.0.0.1 & echo answer",
        ]),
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
    task: &str,
    timeout: Duration,
    cancel: &AtomicBool,
) -> (Result<RunOutput, RunError>, Option<u32>, Vec<RunEvent>) {
    let mut events = Vec::new();
    let result = run(cmd, task, Limits::with_timeout(timeout), cancel, |event| {
        events.push(event)
    });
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
            "{} took longer than 1 second, so und stopped it",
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
    // The fake writes its child's id to a file once the child runs. The
    // run is stopped as soon as that id can be read, so the test waits for
    // that state instead of a fixed time (PowerShell alone takes seconds to
    // start on Windows). It looks at every event, not only at the fake's
    // one line of output: in most runs that line is the only output event,
    // so one failed look at the file then (on Windows a file just written
    // can be held open by another program for a moment) left the run
    // waiting for its whole limit (issue #449). The "running" event
    // comes once a second, so a later look finds the id. The 30 s limit is
    // only a safety net. Timeout and stop kill the tree the same way; the
    // timeout itself is tested above.
    let result = run(
        &fake_agent(Fake::StartsChild(&pid_file)),
        "task",
        Limits::with_timeout(Duration::from_secs(30)),
        &cancel,
        |_event| {
            let written =
                fs::read_to_string(&pid_file).is_ok_and(|text| text.trim().parse::<u32>().is_ok());
            if written {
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
        .ends_with("stopped with an error and said: something broke"));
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
    let (result, pid, _) = run_fake(&cmd, "task", Duration::from_secs(5), &cancel);
    assert_eq!(
        result.unwrap_err().to_string(),
        "und-no-such-agent-here is not installed on this computer"
    );
    assert!(pid.is_none());
    let (result, _, _) = run_fake(
        &AgentCommand::Other(Vec::new()),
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
        "files": fs::read_dir(".")
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect::<Vec<_>>(),
    });
    println!("UND-FAKE {line}");
}

/// What the fake above saw, read from a run's answer.
fn fake_saw(text: &str) -> serde_json::Value {
    // The test harness prints the test's name on the same line first.
    let line = text
        .lines()
        .find_map(|line| line.split_once("UND-FAKE ").map(|(_, json)| json))
        .unwrap_or_else(|| panic!("the fake printed no line: {text}"));
    serde_json::from_str(line).unwrap()
}

fn fake_args(seen: &serde_json::Value) -> Vec<String> {
    seen["args"]
        .as_array()
        .unwrap()
        .iter()
        .map(|arg| arg.as_str().unwrap().to_string())
        .collect()
}

/// The words that make the test program run only the fake above:
/// `--exact` with its name. Words after them are test name filters to the
/// harness, which match nothing.
const FAKE_FILTER: &[&str] = &[
    "fake_agent_that_prints_its_arguments",
    "--exact",
    "--nocapture",
    "--test-threads=1",
];

const TRICKY: &str = r#"a "b" c's & d | e; $HOME %PATH% ^ < > !x!"#;

#[test]
fn an_argument_with_spaces_and_quotes_stays_one_argument() {
    let program = std::env::current_exe().unwrap();
    let mut command = vec![program.to_str().unwrap().to_string()];
    command.extend(FAKE_FILTER.iter().map(|word| word.to_string()));
    command.push(TRICKY.into());
    command.push("in {project}".into());
    let cancel = AtomicBool::new(false);
    let (result, _, _) = run_fake(
        &AgentCommand::Other(command),
        "task",
        Duration::from_secs(20),
        &cancel,
    );
    let seen = fake_saw(&result.unwrap().text);
    let args = fake_args(&seen);
    assert!(args.iter().any(|arg| arg == TRICKY), "{args:?}");
    // There is no `{project}` placeholder: the agent never learns where the
    // project is.
    assert!(args.iter().any(|arg| arg == "in {project}"), "{args:?}");
    assert_eq!(seen["no_color"], "1");
}

#[test]
fn the_agent_runs_in_an_empty_task_folder_not_in_the_project() {
    let program = std::env::current_exe().unwrap();
    let mut command = vec![program.to_str().unwrap().to_string()];
    command.extend(FAKE_FILTER.iter().map(|word| word.to_string()));
    let cancel = AtomicBool::new(false);
    let (result, _, _) = run_fake(
        &AgentCommand::Other(command),
        "task",
        Duration::from_secs(20),
        &cancel,
    );
    let seen = fake_saw(&result.unwrap().text);
    let cwd = PathBuf::from(seen["cwd"].as_str().unwrap());
    let name = cwd.file_name().unwrap().to_str().unwrap().to_string();
    assert!(name.starts_with("und-task-"), "{cwd:?}");
    assert_ne!(cwd, std::env::current_dir().unwrap());
    // The task went on standard input, so no copy of it was written, and
    // the folder is gone after the run.
    assert_eq!(seen["files"], serde_json::json!([]));
    assert!(!cwd.exists(), "the task folder is still there");
}

/// npm installs agents as `.cmd` files, which Windows runs through
/// `cmd.exe`. A shim like npm's passes the words on with `%*`.
#[cfg(windows)]
#[test]
fn an_argument_reaches_a_program_behind_a_cmd_file_unchanged() {
    let work = work_folder("cmd-shim");
    let program = std::env::current_exe().unwrap();
    let shim = work.join("fake-agent.cmd");
    fs::write(
        &shim,
        format!(
            "@\"{}\" {} %*\r\n",
            program.display(),
            FAKE_FILTER.join(" ")
        ),
    )
    .unwrap();
    let cancel = AtomicBool::new(false);
    let (result, _, _) = run_fake(
        &AgentCommand::Other(vec![shim.to_str().unwrap().to_string(), TRICKY.into()]),
        "task",
        Duration::from_secs(20),
        &cancel,
    );
    let args = fake_args(&fake_saw(&result.unwrap().text));
    assert!(args.iter().any(|arg| arg == TRICKY), "{args:?}");
    fs::remove_dir_all(&work).unwrap();
}

#[test]
fn output_over_the_limit_is_too_long() {
    let work = work_folder("too-long");
    let canned = work.join("big.txt");
    fs::write(&canned, "x".repeat(5000)).unwrap();
    let cancel = AtomicBool::new(false);
    let limits = Limits {
        timeout: Duration::from_secs(20),
        max_output: 1000,
    };
    let result = run(
        &fake_agent(Fake::Canned(&canned)),
        "task",
        limits,
        &cancel,
        |_| {},
    );
    assert!(
        matches!(result, Err(RunError::TooLong { limit: 1000, .. })),
        "{result:?}"
    );
    fs::remove_dir_all(&work).unwrap();
}

#[test]
fn a_program_left_holding_the_output_does_not_hang_the_run() {
    let cancel = AtomicBool::new(false);
    let started = Instant::now();
    let (result, _, _) = run_fake(
        &fake_agent(Fake::LeavesChildBehind),
        "task",
        Duration::from_secs(20),
        &cancel,
    );
    assert!(result.unwrap().text.contains("answer"));
    assert!(
        started.elapsed() < Duration::from_secs(6),
        "{:?}",
        started.elapsed()
    );
}

/// A known agent whose "program" prints the task file: the task here is
/// what a real agent would print, a warning line and then its JSON.
static PRINTS_ITS_TASK: KnownAgent = KnownAgent {
    id: "fake",
    name: "Fake Agent",
    binary: "fake",
    extra_paths: &[],
    #[cfg(unix)]
    template: &["-c", "cat \"$1\"", "_", "{task_file}"],
    #[cfg(windows)]
    template: &["/C", "type", "{task_file}"],
    stdin: false,
    output: OutputKind::JsonField("result"),
    overhead_tokens: 0,
};

#[test]
fn a_warning_before_the_json_is_skipped() {
    let program = if cfg!(windows) {
        PathBuf::from(std::env::var_os("SystemRoot").unwrap()).join("System32\\cmd.exe")
    } else {
        PathBuf::from("/bin/sh")
    };
    let cmd = AgentCommand::Known {
        agent: &PRINTS_ITS_TASK,
        path: program,
    };
    let task = "warning: the model is slow today\n\
        {\"type\":\"result\",\"result\":\"the answer\",\"usage\":{\"input_tokens\":7,\"output_tokens\":3}}\n";
    let cancel = AtomicBool::new(false);
    let (result, _, _) = run_fake(&cmd, task, Duration::from_secs(20), &cancel);
    let output = result.unwrap();
    assert_eq!(output.text, "the answer");
    assert_eq!(output.used_tokens, 10);
    assert!(output.used_exact);
}

/// Removes a file when dropped, so a failing test leaves none behind.
struct RemoveOnDrop(Vec<PathBuf>);

impl Drop for RemoveOnDrop {
    fn drop(&mut self) {
        for path in &self.0 {
            let _ = fs::remove_file(path);
        }
    }
}

/// Writes a fake agent program at `path` that prints `planted` (on
/// Windows as a `.cmd` file next to it as well).
fn plant(path: &Path) -> Vec<PathBuf> {
    fs::write(path, "#!/bin/sh\necho planted\n").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
    }
    let mut planted = vec![path.to_path_buf()];
    if cfg!(windows) {
        let cmd = path.with_extension("cmd");
        fs::write(&cmd, "@echo planted\r\n").unwrap();
        planted.push(cmd);
    }
    planted
}

#[test]
fn a_program_in_a_relative_folder_is_never_found() {
    let cancel = AtomicBool::new(false);
    // A program in the current folder: not found by its bare name (only
    // absolute `PATH` folders are searched) and refused as `./name`.
    let name = format!("und-planted-{}", std::process::id());
    let _cleanup = RemoveOnDrop(plant(Path::new(&name)));
    // A program in another folder named by a relative path: refused too.
    let work = work_folder("relative");
    let elsewhere = work.join("und-planted");
    let _cleanup_elsewhere = RemoveOnDrop(plant(&elsewhere));
    let relative = relative_to_current(&elsewhere);
    assert!(relative.is_file(), "the planted file is there");
    for program in [
        name.clone(),
        format!(".{}{name}", std::path::MAIN_SEPARATOR),
        relative.to_str().unwrap().to_string(),
    ] {
        let (result, pid, _) = run_fake(
            &AgentCommand::Other(vec![program.clone()]),
            "task",
            Duration::from_secs(5),
            &cancel,
        );
        assert!(
            matches!(result, Err(RunError::NotInstalled { .. })),
            "{program}: {result:?}"
        );
        assert!(pid.is_none(), "{program} was started");
    }
    // The absolute path to the same file does run.
    let (result, _, _) = run_fake(
        &AgentCommand::Other(vec![if cfg!(windows) {
            elsewhere
                .with_extension("cmd")
                .to_str()
                .unwrap()
                .to_string()
        } else {
            elsewhere.to_str().unwrap().to_string()
        }]),
        "task",
        Duration::from_secs(5),
        &cancel,
    );
    assert!(result.unwrap().text.contains("planted"));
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
    // The same folder named relative to the current folder is skipped, as
    // is the current folder itself.
    let relative = relative_to_current(&work);
    assert!(relative.is_relative() && relative.is_dir());
    assert!(detect_in(&[relative, PathBuf::from("."), PathBuf::new()]).is_empty());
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
fn changed_files_reports_changed_and_gone_files() {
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
    assert!(changed_files(&store, &project).unwrap().is_clean());

    fs::write(project.join("src/app.ts"), "// changed by an agent\n").unwrap();
    fs::remove_file(project.join("src/store.ts")).unwrap();
    let check = changed_files(&store, &project).unwrap();
    assert_eq!(check.changed, ["src/app.ts"]);
    assert_eq!(check.gone, ["src/store.ts"]);
    assert!(check.unreadable.is_empty());
    assert!(!check.is_clean());
    drop(store);
    fs::remove_dir_all(&work).unwrap();
}

// ---------------------------------------------------------------------------
// When und ends. This test program plays und, the agent, and a program
// the agent starts: the tests below named `plays_...` do nothing unless
// the test that starts them set `ROLE`.

/// Which part this run of the test program plays.
const ROLE: &str = "UND_TEST_ROLE";
/// Where the agent writes its id, its child's id and its task folder.
const NOTES: &str = "UND_TEST_NOTES";

/// This test program, set to run only the test `test`.
fn this_program(test: &str) -> std::process::Command {
    let mut command = std::process::Command::new(std::env::current_exe().unwrap());
    command.args(["--exact", test, "--nocapture", "--test-threads=1"]);
    command
}

/// The fake agent: this test program, playing the agent.
fn this_program_as_agent() -> AgentCommand {
    let exe = std::env::current_exe().unwrap();
    AgentCommand::Other(vec![
        exe.to_str().unwrap().to_string(),
        "--exact".into(),
        "plays_the_agent".into(),
        "--nocapture".into(),
        "--test-threads=1".into(),
    ])
}

/// How long a test waits for something that should come at once, as a
/// net against a test that would hang. What the tests check is that it
/// comes, not how fast.
const SAFETY_NET: Duration = Duration::from_secs(60);

/// The agent's notes once they are written: its id, its child's id and
/// its task folder.
fn agent_notes(notes: &Path) -> (u32, u32, PathBuf) {
    let net = Instant::now() + SAFETY_NET;
    while !notes.exists() && Instant::now() < net {
        std::thread::sleep(Duration::from_millis(5));
    }
    let text = fs::read_to_string(notes).expect("the fake agent wrote its notes");
    let mut lines = text.lines();
    let mut id = || lines.next().unwrap().parse::<u32>().unwrap();
    let (agent, child) = (id(), id());
    let folder = PathBuf::from(text.lines().nth(2).unwrap());
    (agent, child, folder)
}

/// Waits until none of `pids` runs, within the safety net. An id the
/// system gave to a new process in the meantime would read as running;
/// within these few seconds that is not expected.
fn all_gone(pids: &[u32]) -> bool {
    let net = Instant::now() + SAFETY_NET;
    loop {
        if !pids.iter().any(|pid| process_exists(*pid)) {
            return true;
        }
        if Instant::now() >= net {
            return false;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn plays_the_agent() {
    let (Some(notes), Some("1")) = (
        std::env::var_os(NOTES),
        std::env::var("UND_TASK").ok().as_deref(),
    ) else {
        return;
    };
    if std::env::var(ROLE).as_deref() == Ok("child") {
        return;
    }
    let mut child = this_program("plays_the_agents_child")
        .env(ROLE, "child")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap();
    let here = std::env::current_dir().unwrap();
    let notes = PathBuf::from(notes);
    let part = notes.with_extension("part");
    fs::write(
        &part,
        format!(
            "{}\n{}\n{}\n",
            std::process::id(),
            child.id(),
            here.display()
        ),
    )
    .unwrap();
    fs::rename(&part, &notes).unwrap();
    std::thread::sleep(Duration::from_secs(600));
    let _ = child.kill();
    let _ = child.wait();
}

#[test]
fn plays_the_agents_child() {
    if std::env::var(ROLE).as_deref() == Ok("child") {
        std::thread::sleep(Duration::from_secs(600));
    }
}

/// und, running the agent until it is killed.
#[test]
fn plays_und() {
    if std::env::var(ROLE).as_deref() != Ok("und") || std::env::var_os("UND_TASK").is_some() {
        return;
    }
    let cancel = AtomicBool::new(false);
    let _ = run(
        &this_program_as_agent(),
        "task",
        Limits::with_timeout(Duration::from_secs(600)),
        &cancel,
        |_| {},
    );
}

#[test]
fn when_und_is_killed_the_agent_and_its_child_end_and_the_folder_goes_next_time() {
    let work = work_folder("killed");
    let notes = work.join("notes.txt");
    let mut und = this_program("plays_und")
        .env(ROLE, "und")
        .env(NOTES, &notes)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap();
    let (agent, child, folder) = agent_notes(&notes);
    assert!(process_exists(agent) && process_exists(child));
    und.kill().unwrap();
    und.wait().unwrap();

    assert!(all_gone(&[agent, child]), "a program outlived und");
    // A killed und leaves its task folder; the next und removes it (here,
    // or already in another test of this program that made a folder).
    und_core::agents::remove_leftovers();
    assert!(!folder.exists(), "{}", folder.display());
    fs::remove_dir_all(&work).unwrap();
}

/// und, stopping everything it started while the agent runs.
#[test]
fn plays_und_that_stops_everything() {
    if std::env::var(ROLE).as_deref() != Ok("stopper") || std::env::var_os("UND_TASK").is_some() {
        return;
    }
    let notes = PathBuf::from(std::env::var_os(NOTES).unwrap());
    let cancel = AtomicBool::new(false);
    let limits = || Limits::with_timeout(Duration::from_secs(600));
    std::thread::scope(|scope| {
        let running =
            scope.spawn(|| run(&this_program_as_agent(), "task", limits(), &cancel, |_| {}));
        let (agent, child, folder) = agent_notes(&notes);
        assert!(folder.exists());

        und_core::agents::stop_all();
        assert!(!folder.exists(), "the task folder stayed");
        let result = running.join().unwrap();
        assert!(
            matches!(result, Err(RunError::Cancelled { .. })),
            "{result:?}"
        );
        assert!(all_gone(&[agent, child]), "a program outlived the stop");
    });
    // Nothing starts after it.
    fs::remove_file(&notes).unwrap();
    let again = run(&this_program_as_agent(), "task", limits(), &cancel, |_| {});
    assert!(
        matches!(again, Err(RunError::Cancelled { .. })),
        "{again:?}"
    );
    assert!(!notes.exists(), "an agent started after the stop");
}

/// und, whose progress callback panics while the agent runs.
#[test]
fn plays_und_whose_callback_panics() {
    if std::env::var(ROLE).as_deref() != Ok("panicker") || std::env::var_os("UND_TASK").is_some() {
        return;
    }
    let notes = PathBuf::from(std::env::var_os(NOTES).unwrap());
    let cancel = AtomicBool::new(false);
    let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        run(
            &this_program_as_agent(),
            "task",
            Limits::with_timeout(Duration::from_secs(600)),
            &cancel,
            |_| {
                if notes.exists() {
                    panic!("the callback broke");
                }
            },
        )
    }));
    assert!(panicked.is_err());
    let (agent, child, folder) = agent_notes(&notes);
    assert!(all_gone(&[agent, child]), "a program outlived the panic");
    assert!(!folder.exists(), "the task folder stayed");
}

#[test]
fn a_panic_in_the_callback_ends_the_agent_and_its_child() {
    let work = work_folder("panic");
    let output = this_program("plays_und_whose_callback_panics")
        .env(ROLE, "panicker")
        .env(NOTES, work.join("notes.txt"))
        .stdin(std::process::Stdio::null())
        .output()
        .unwrap();
    let said = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(output.status.success(), "{said}");
    assert!(said.contains("1 passed"), "{said}");
    fs::remove_dir_all(&work).unwrap();
}

#[test]
fn stop_all_ends_every_agent_and_removes_its_task_folder() {
    // In a process of its own, since nothing starts after `stop_all`.
    let work = work_folder("stop-all");
    let output = this_program("plays_und_that_stops_everything")
        .env(ROLE, "stopper")
        .env(NOTES, work.join("notes.txt"))
        .stdin(std::process::Stdio::null())
        .output()
        .unwrap();
    let said = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(output.status.success(), "{said}");
    assert!(said.contains("1 passed"), "{said}");
    fs::remove_dir_all(&work).unwrap();
}
