//! Finds the coding agents installed on this computer and runs one
//! without a person.
//!
//! The AI part of und is done by the user's own coding agent, with the
//! agent's own sign-in: und holds no API key and adds no secret. und hands
//! the agent a task as text, waits with a timeout, can stop it, and
//! returns its answer.
//!
//! Safety rules this module keeps:
//! - No shell. The program and its arguments are a list of words, filled
//!   in by und and started directly. Nothing from the project (file names,
//!   code) becomes an argument: the task goes in on standard input or in a
//!   file in a temporary folder.
//! - The agent runs in that temporary folder, never in the project. The
//!   project may be a stranger's repository, and agents load settings,
//!   hooks and tool servers from the folder they start in. The task holds
//!   all the code the agent needs.
//! - Programs are looked for only in absolute folders, never in the
//!   current folder, and on Windows a child does not look for programs in
//!   its own working folder either.
//! - Every known agent runs in its own read-only mode, as its documentation
//!   describes. The caller also checks afterwards that the files of the
//!   last scan are unchanged (`changed_files`), as a second line.
//! - Text from the agent that reaches a message has its control signs
//!   (terminal escape codes) taken out.
//! - On timeout or stop, the agent and every program it started are
//!   killed, not only the agent itself. When und itself ends first, the
//!   system ends them as far as it can (see `guard` for what holds on each
//!   system), and `stop_all` stops them on purpose.
//! - What is written to disk. und writes the task to `task.txt` only for
//!   an agent that reads it from a file (none of the known ones; "other
//!   command" only when it names `{task_file}`), and the agent may write
//!   its answer to `{answer_file}`. Both live in the task folder, which is
//!   under und's own cache folder for this user (made readable by this
//!   user only on Unix), and is removed after the run, by `stop_all`, or,
//!   when und ended during a run, by the next und that makes a task folder
//!   or looks for agents. The agent's output otherwise stays in
//!   memory. Claude Code runs with `--no-session-persistence` and Codex
//!   with `--ephemeral`, so they keep no session files with the task in
//!   them.

use std::collections::HashMap;
use std::ffi::{OsStr, OsString};
use std::fmt;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use anyhow::Result;
use rayon::prelude::*;

use crate::store::Store;

mod guard;

pub use guard::stop_all;

/// How to find the answer in what an agent prints.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OutputKind {
    /// The answer is the text itself (or the answer file).
    Plain,
    /// One JSON object (or an array of them) whose string field with this
    /// name is the answer.
    JsonField(&'static str),
}

/// A coding agent und knows how to run without a person, read only.
#[derive(Debug)]
pub struct KnownAgent {
    /// Short name for settings and the command line, like `claude`.
    pub id: &'static str,
    /// The name shown on screen, like `Claude Code`.
    pub name: &'static str,
    /// The program's file name, without `.exe` or `.cmd`.
    pub binary: &'static str,
    /// Install folders that are not always on `PATH` (an app started from
    /// the Finder sees a short `PATH`). `~` is the home folder.
    pub extra_paths: &'static [&'static str],
    /// The arguments after the program, with placeholders (see `run`).
    pub template: &'static [&'static str],
    /// The task goes on standard input. When false, standard input is
    /// empty and the agent reads the task from `task.txt` in its working
    /// folder (also named by `{task_file}`).
    pub stdin: bool,
    /// How to find the answer in the output.
    pub output: OutputKind,
    /// About how many tokens of the agent's own instructions each call
    /// costs, for the estimate shown before a run. A rough figure.
    pub overhead_tokens: usize,
}

/// Folders where npm, Homebrew and the usual installers put programs.
const COMMON_PATHS: &[&str] = &[
    "~/.local/bin",
    "~/.npm-global/bin",
    "~/.bun/bin",
    "/opt/homebrew/bin",
    "/usr/local/bin",
];

/// The agents und knows, in the order they are offered the first time.
///
/// Every template comes from the agent's own documentation (read on
/// 2026-12-02; flags change, so check them again before a release), and
/// uses no flag the documentation does not list for that command. Each
/// keeps the agent read only: no edit tool, no shell tool, nothing that
/// approves everything, and as few tools as the agent allows, since the
/// task holds all the code it needs. Every agent runs in und's empty task
/// folder, never in the project, so no settings, hooks or tool servers of
/// the project are loaded; where the agent documents a flag that also
/// skips the user's own hooks, tool servers or instructions, it is used.
///
/// Left out, and reachable as "other command" instead:
/// - Cursor's command-line agent: its documentation pages now redirect to
///   another product's documentation, so its flags could not be checked.
/// - Goose: its documentation shows no read-only mode for runs without a
///   person.
/// - Gemini CLI: plan mode is read only, but the model can leave it with
///   its `exit_plan_mode` tool, and a headless run that leaves plan mode
///   switches to YOLO mode, which approves everything. The task holds the
///   project's code, which could talk the model into that.
/// - opencode: in its plan agent "shell commands remain
///   permission-controlled", and nothing documented keeps them off in a
///   run without a person.
/// - Amp: it has no read-only mode. Switching its tools off takes a
///   settings file, and a project's own `.amp/settings.json` overrides the
///   settings file und would pass.
/// - Aider: its documentation does not say that no question waits for an
///   answer in a run without a person, and the only documented way around
///   its questions, `--yes-always`, says yes to every one of them.
/// - Qwen Code: its headless page writes the names for `--exclude-tools`
///   as `shell,write,edit`, its tools pages as `run_shell_command,
///   write_file`, and nothing says which spelling the flag matches or that
///   it works with plan mode in a `-p` run. If the names do not match, its
///   `exit_plan_mode` tool stays, the same risk as Gemini CLI.
/// - GitHub Copilot CLI: no documented flag turns every MCP server off
///   (`--disable-builtin-mcps` "does not disable every plugin-provided
///   server"), the documentation does not say that `--available-tools`
///   limits MCP tools, and plan mode is "not an absolute guarantee" for
///   them. A tool server the person installed could then be steered by
///   text in the project's code.
pub const KNOWN: &[KnownAgent] = &[
    // https://code.claude.com/docs/en/headless
    // https://code.claude.com/docs/en/cli-reference
    // `--tools`: "Use "" to disable all" built-in tools. `--permission-mode
    // dontAsk`: "Claude Code denies every call that would otherwise
    // prompt". `--strict-mcp-config`: "Skip the MCP servers configured in
    // places such as .mcp.json, ~/.claude.json, or a plugin" (none are
    // passed). `--disable-slash-commands`: "Disable all skills and
    // commands for this session". `--setting-sources user` loads only the
    // user's own settings ("Comma-separated list of setting sources to
    // load (user, project, local)"). `--no-session-persistence` keeps the
    // session, and so the task, out of the session files. "Non-interactive
    // mode reads stdin".
    KnownAgent {
        id: "claude",
        name: "Claude Code",
        binary: "claude",
        extra_paths: &["~/.claude/local"],
        template: &[
            "-p",
            "--output-format",
            "json",
            "--permission-mode",
            "dontAsk",
            "--tools",
            "",
            "--strict-mcp-config",
            "--disable-slash-commands",
            "--setting-sources",
            "user",
            "--no-session-persistence",
            "--max-turns",
            "4",
        ],
        stdin: true,
        output: OutputKind::JsonField("result"),
        overhead_tokens: 8_000,
    },
    // https://learn.chatgpt.com/docs/non-interactive-mode
    // https://learn.chatgpt.com/docs/developer-commands?surface=cli
    // "By default, codex exec runs in a read-only sandbox"; the flags of
    // `codex exec` include `--sandbox read-only`, `--ignore-user-config`
    // ("Do not load $CODEX_HOME/config.toml. Authentication still uses
    // CODEX_HOME"), `--skip-git-repo-check` ("Allow running outside a Git
    // repository", as the task folder is), and `--output-last-message`
    // ("Write the assistant's final message to a file"); `-` reads the
    // prompt from standard input. `--ephemeral`: "Run without persisting
    // session files to disk" (`codex exec --help`). The list has no
    // `--ask-for-approval`.
    // What is left: in the read-only sandbox the model can still run
    // commands that read any file the user can read (with no network), so
    // text from such a file could end up in the answer. und's answer check
    // drops what points at nothing in the project, and sentences are shown
    // as the agent's words.
    KnownAgent {
        id: "codex",
        name: "Codex",
        binary: "codex",
        extra_paths: &[],
        template: &[
            "exec",
            "--sandbox",
            "read-only",
            "--ignore-user-config",
            "--ephemeral",
            "--skip-git-repo-check",
            "--output-last-message",
            "{answer_file}",
            "-",
        ],
        stdin: true,
        output: OutputKind::Plain,
        overhead_tokens: 6_000,
    },
];

/// The known agent with this id.
pub fn known(id: &str) -> Option<&'static KnownAgent> {
    KNOWN.iter().find(|agent| agent.id == id)
}

/// A known agent found on this computer.
#[derive(Debug, Clone)]
pub struct Found {
    pub agent: &'static KnownAgent,
    /// The program's full path.
    pub path: PathBuf,
    /// The first line `--version` printed, if it printed one in time.
    pub version: Option<String>,
}

/// How long `--version` may take before und gives up on it.
const VERSION_TIMEOUT: Duration = Duration::from_secs(3);

/// The folders where agents are usually installed: the absolute folders
/// on `PATH`, then the install folders of `COMMON_PATHS` and each agent's
/// `extra_paths`. Only the und programs call this, with `detect_in`; tests
/// pass their own folders, so no test can find and start a real agent.
pub fn search_dirs() -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = path_dirs();
    let extra = COMMON_PATHS
        .iter()
        .chain(KNOWN.iter().flat_map(|agent| agent.extra_paths.iter()));
    for folder in extra {
        if let Some(dir) = expand_home(folder) {
            if dir.is_absolute() && !dirs.contains(&dir) {
                dirs.push(dir);
            }
        }
    }
    dirs
}

/// The folders on `PATH`. An empty or relative entry means the current
/// folder, which may be a stranger's project, so those are dropped.
fn path_dirs() -> Vec<PathBuf> {
    std::env::var_os("PATH")
        .map(|path| {
            std::env::split_paths(&path)
                .filter(|dir| dir.is_absolute())
                .collect()
        })
        .unwrap_or_default()
}

/// The known agents whose program is in one of `dirs`, in the order of
/// `KNOWN`, each with its `--version` line. Folders that are not absolute
/// are skipped. Starts each found program once with `--version` (side by
/// side, at most `VERSION_TIMEOUT`), so call it off the main thread.
pub fn detect_in(dirs: &[PathBuf]) -> Vec<Found> {
    let located: Vec<(&'static KnownAgent, PathBuf)> = KNOWN
        .iter()
        .filter_map(|agent| find_program(agent.binary, dirs).map(|path| (agent, path)))
        .collect();
    // The version checks run side by side, so a slow agent costs at most
    // `VERSION_TIMEOUT` in all, not once per agent.
    std::thread::scope(|scope| {
        let handles: Vec<_> = located
            .into_iter()
            .map(|(agent, path)| {
                scope.spawn(move || {
                    let version = read_version(&path);
                    Found {
                        agent,
                        path,
                        version,
                    }
                })
            })
            .collect();
        handles
            .into_iter()
            .filter_map(|handle| handle.join().ok())
            .collect()
    })
}

/// `~/x` to the home folder's `x`; other paths stay as they are.
fn expand_home(folder: &str) -> Option<PathBuf> {
    match folder.strip_prefix("~/") {
        Some(rest) => {
            let home = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE"))?;
            Some(PathBuf::from(home).join(rest))
        }
        None => Some(PathBuf::from(folder)),
    }
}

/// The first file named like the program in one of the absolute folders
/// of `dirs`. On Windows, npm installs `.cmd` files, so those and `.exe`
/// are looked for first.
fn find_program(name: &str, dirs: &[PathBuf]) -> Option<PathBuf> {
    dirs.iter().filter(|dir| dir.is_absolute()).find_map(|dir| {
        program_names(name)
            .into_iter()
            .map(|file| dir.join(file))
            .find(|candidate| candidate.is_file())
    })
}

fn program_names(name: &str) -> Vec<String> {
    if cfg!(windows) {
        vec![
            format!("{name}.cmd"),
            format!("{name}.exe"),
            name.to_string(),
        ]
    } else {
        vec![name.to_string()]
    }
}

/// The first line `<path> --version` prints within `VERSION_TIMEOUT`.
fn read_version(path: &Path) -> Option<String> {
    // An empty folder of its own as the working folder, so the program
    // loads nothing from wherever und was started.
    let folder = TaskFolder::new().ok()?;
    let mut command = Command::new(path);
    command
        .arg("--version")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    isolate(&mut command, &folder.path);
    let (mut child, guard) = guard::spawn(&mut command, &folder.path).ok()?;
    let mut stdout = child.stdout.take()?;
    let (sender, receiver) = mpsc::channel();
    std::thread::spawn(move || {
        let mut text = Vec::new();
        let _ = (&mut stdout).take(4096).read_to_end(&mut text);
        let _ = sender.send(text);
    });
    let deadline = Instant::now().checked_add(VERSION_TIMEOUT)?;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(50)),
            _ => {
                guard.kill(&mut child);
                let _ = child.wait();
                return None;
            }
        }
    };
    if !status.success() {
        return None;
    }
    let text = receiver.recv_timeout(Duration::from_secs(1)).ok()?;
    first_line(&String::from_utf8_lossy(&text))
}

/// What to run: a known agent at the path where it was found, or a
/// program the user named ("other command").
#[derive(Debug, Clone)]
pub enum AgentCommand {
    Known {
        agent: &'static KnownAgent,
        path: PathBuf,
    },
    /// The program and its arguments, one word each. Never a shell line.
    Other(Vec<String>),
}

impl AgentCommand {
    /// The name used in messages: the agent's name, or the program's file
    /// name for another command.
    pub fn name(&self) -> String {
        match self {
            AgentCommand::Known { agent, .. } => agent.name.to_string(),
            AgentCommand::Other(words) => words
                .first()
                .map(|program| {
                    Path::new(program)
                        .file_stem()
                        .map(|stem| stem.to_string_lossy().into_owned())
                        .unwrap_or_else(|| program.clone())
                })
                .unwrap_or_else(|| "the other command".to_string()),
        }
    }
}

impl From<Found> for AgentCommand {
    fn from(found: Found) -> Self {
        AgentCommand::Known {
            agent: found.agent,
            path: found.path,
        }
    }
}

/// How long a run may take and how much it may print.
#[derive(Debug, Clone, Copy)]
pub struct Limits {
    /// After this long und stops the agent. `run` uses at most
    /// `MAX_TIMEOUT`.
    pub timeout: Duration,
    /// The most bytes of output und reads as an answer.
    pub max_output: usize,
}

/// The most an answer may be: far more than any real answer to und's
/// tasks, small enough to keep in memory.
pub const MAX_OUTPUT: usize = 4 * 1024 * 1024;

/// The longest a run may take: 12 hours. A longer timeout is cut to this,
/// so a run always ends well before another und process would take its
/// task folder for a leftover (see `STALE_TASK_FOLDER`).
pub const MAX_TIMEOUT: Duration = Duration::from_secs(12 * 60 * 60);

impl Limits {
    /// These limits with `timeout`, cut to `MAX_TIMEOUT`.
    pub fn with_timeout(timeout: Duration) -> Self {
        Limits {
            timeout: timeout.min(MAX_TIMEOUT),
            max_output: MAX_OUTPUT,
        }
    }
}

/// What happens during a run, for a progress line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RunEvent {
    /// The agent started, with this process id.
    Started { pid: u32 },
    /// The agent is still working, this many whole seconds after it
    /// started. Sent once a second.
    Running { seconds: u64 },
    /// The agent has printed this many bytes so far.
    Output { bytes: usize },
    /// The agent's process has ended (by itself or stopped by und).
    Finished,
}

/// The agent's answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunOutput {
    /// The answer, with the agent's own wrapper taken off. Still may hold
    /// chatter or a code fence around the JSON.
    pub text: String,
    /// Tokens the run used: the agent's own count when it reports one,
    /// else characters sent and received divided by 4.
    pub used_tokens: usize,
    /// `used_tokens` is the agent's own count.
    pub used_exact: bool,
}

/// Why a run gave no answer. `Display` gives the sentence shown on screen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RunError {
    /// "Other command" with no words.
    NoCommand,
    NotInstalled {
        agent: String,
    },
    CouldNotStart {
        agent: String,
        reason: String,
    },
    TimedOut {
        agent: String,
        after: Duration,
    },
    Cancelled {
        agent: String,
    },
    /// The agent ended with an exit code other than 0, or reported an
    /// error in its own output. `said` is its first line of error text.
    Failed {
        agent: String,
        said: Option<String>,
    },
    /// The output held no answer.
    Unreadable {
        agent: String,
    },
    TooLong {
        agent: String,
        limit: usize,
    },
    /// The temporary folder for the task could not be made.
    TaskFolder {
        reason: String,
    },
}

impl fmt::Display for RunError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            RunError::NoCommand => {
                write!(
                    f,
                    "the other command is empty, type the program und should run"
                )
            }
            RunError::NotInstalled { agent } => {
                write!(f, "{agent} is not installed on this computer")
            }
            RunError::CouldNotStart { agent, reason } => {
                write!(f, "und could not start {agent}, the system said {reason}")
            }
            RunError::TimedOut { agent, after } => write!(
                f,
                "{agent} took longer than {}, und stopped it",
                plain_duration(*after)
            ),
            RunError::Cancelled { agent } => write!(f, "you stopped {agent}"),
            RunError::Failed {
                agent,
                said: Some(said),
            } => write!(f, "{agent} stopped with an error, it said {said}"),
            RunError::Failed { agent, said: None } => {
                write!(f, "{agent} stopped with an error and did not say why")
            }
            RunError::Unreadable { agent } => {
                write!(f, "{agent} answered with nothing und could read")
            }
            RunError::TooLong { agent, limit } => write!(
                f,
                "{agent} answered with more than {} MB, und did not read it",
                limit.div_ceil(1024 * 1024)
            ),
            RunError::TaskFolder { reason } => write!(
                f,
                "und could not write the task to a temporary folder, the system said {reason}"
            ),
        }
    }
}

impl std::error::Error for RunError {}

/// "5 minutes", "1 second", "300 milliseconds".
fn plain_duration(duration: Duration) -> String {
    let seconds = duration.as_secs();
    let (count, unit) = if seconds >= 60 && seconds.is_multiple_of(60) {
        (seconds / 60, "minute")
    } else if seconds >= 1 {
        (seconds, "second")
    } else {
        (duration.as_millis() as u64, "millisecond")
    };
    if count == 1 {
        format!("1 {unit}")
    } else {
        format!("{count} {unit}s")
    }
}

/// How much of standard error is kept for the error message.
const STDERR_KEPT: usize = 4096;
/// How often the run checks the clock, the stop flag and the process.
const TICK: Duration = Duration::from_millis(100);
/// After the agent exits, how long programs it left behind may keep its
/// output open before und stops waiting for them.
const LEFTOVER_GRACE: Duration = Duration::from_secs(1);

/// Runs `cmd` on `task` and returns its answer.
///
/// The program starts in a new temporary folder with a name no one can
/// guess, which is its working folder and is removed afterwards, never in
/// the project. It gets the user's own environment plus `NO_COLOR=1` and
/// `UND_TASK=1`. Two placeholders in its arguments are filled in:
/// `{task_file}` (`task.txt` in that folder, which holds the task) and
/// `{answer_file}` (a file there the program may write its answer to
/// instead of standard output). The task goes on standard input, which is
/// then closed, unless a known agent takes no standard input. `task.txt`
/// is written only when the task does not go on standard input or an
/// argument names `{task_file}`, so no extra copy of the code is on disk.
///
/// Every 100 ms the run checks `cancel` and `limits.timeout`; on either it
/// kills the program and everything it started. The answer is the answer
/// file when the program wrote one, else standard output, with the
/// agent's own wrapper taken off.
pub fn run(
    cmd: &AgentCommand,
    task: &str,
    limits: Limits,
    cancel: &AtomicBool,
    mut progress: impl FnMut(RunEvent),
) -> Result<RunOutput, RunError> {
    let agent = cmd.name();
    // The fields are public, so the cut of `with_timeout` is made here too.
    let limits = Limits {
        timeout: limits.timeout.min(MAX_TIMEOUT),
        ..limits
    };
    // The program, its arguments before filling in, whether the task goes
    // on standard input, and how to read the answer.
    let (program, words, use_stdin, kind) = match cmd {
        AgentCommand::Known { agent: known, path } => {
            if !path.is_file() {
                return Err(RunError::NotInstalled { agent });
            }
            (
                path.clone(),
                known.template.to_vec(),
                known.stdin,
                known.output,
            )
        }
        AgentCommand::Other(words) => {
            let Some((program, args)) = words.split_first() else {
                return Err(RunError::NoCommand);
            };
            let program = resolve_other(program).ok_or_else(|| RunError::NotInstalled {
                agent: agent.clone(),
            })?;
            let args: Vec<&str> = args.iter().map(String::as_str).collect();
            (program, args, true, OutputKind::Plain)
        }
    };

    let folder = TaskFolder::new().map_err(|e| RunError::TaskFolder {
        reason: lowercase_reason(&e),
    })?;
    let task_file = folder.path.join(TASK_FILE);
    let answer_file = folder.path.join("answer.txt");
    if !use_stdin || words.iter().any(|word| word.contains("{task_file}")) {
        std::fs::write(&task_file, task).map_err(|e| RunError::TaskFolder {
            reason: lowercase_reason(&e),
        })?;
    }

    let values: Vec<(&str, &OsStr)> = vec![
        ("{task_file}", task_file.as_os_str()),
        ("{answer_file}", answer_file.as_os_str()),
    ];
    let args: Vec<OsString> = words.iter().map(|word| fill(word, &values)).collect();

    let mut command = Command::new(&program);
    command
        .args(&args)
        .env("NO_COLOR", "1")
        .env("UND_TASK", "1")
        .stdin(if use_stdin {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    isolate(&mut command, &folder.path);
    let (mut child, guard) = guard::spawn(&mut command, &folder.path).map_err(|e| {
        if guard::stopped() {
            RunError::Cancelled {
                agent: agent.clone(),
            }
        } else if e.kind() == std::io::ErrorKind::NotFound {
            RunError::NotInstalled {
                agent: agent.clone(),
            }
        } else {
            RunError::CouldNotStart {
                agent: agent.clone(),
                reason: lowercase_reason(&e),
            }
        }
    })?;
    progress(RunEvent::Started { pid: child.id() });

    // The task is written from its own thread: a program that does not
    // read its input must not block the run. Dropping the pipe closes it.
    if let Some(mut stdin) = child.stdin.take() {
        let bytes = task.as_bytes().to_vec();
        std::thread::spawn(move || {
            let _ = stdin.write_all(&bytes);
        });
    }

    let (sender, receiver) = mpsc::channel();
    let stdout = Arc::new(Mutex::new(Capture::default()));
    let stderr = Arc::new(Mutex::new(Capture::default()));
    if let Some(pipe) = child.stdout.take() {
        capture(
            pipe,
            stdout.clone(),
            limits.max_output,
            true,
            sender.clone(),
        );
    }
    if let Some(pipe) = child.stderr.take() {
        capture(pipe, stderr.clone(), STDERR_KEPT, false, sender);
    }

    let outcome = supervise(
        &mut child,
        &guard,
        &receiver,
        limits.timeout,
        cancel,
        &mut progress,
    );
    progress(RunEvent::Finished);
    let status = match outcome {
        Supervised::Exited(status) => status,
        Supervised::TimedOut => {
            return Err(RunError::TimedOut {
                agent,
                after: limits.timeout,
            })
        }
        Supervised::Cancelled => return Err(RunError::Cancelled { agent }),
        Supervised::Lost(e) => {
            return Err(RunError::CouldNotStart {
                agent,
                reason: lowercase_reason(&e),
            })
        }
    };

    let stdout = std::mem::take(&mut *lock(&stdout));
    let stderr = std::mem::take(&mut *lock(&stderr));
    if !status.success() {
        return Err(RunError::Failed {
            agent,
            said: first_line(&String::from_utf8_lossy(&stderr.kept)),
        });
    }

    let raw = match read_answer_file(&answer_file, limits.max_output) {
        AnswerFile::Text(text) => text,
        AnswerFile::TooLong => {
            return Err(RunError::TooLong {
                agent,
                limit: limits.max_output,
            })
        }
        AnswerFile::Missing => {
            if stdout.total > limits.max_output {
                return Err(RunError::TooLong {
                    agent,
                    limit: limits.max_output,
                });
            }
            String::from_utf8_lossy(&stdout.kept).into_owned()
        }
    };
    drop(folder);

    let unwrapped = match unwrap_output(kind, &raw) {
        Unwrapped::Answer { text, used } => (text, used),
        Unwrapped::AgentError(said) => return Err(RunError::Failed { agent, said }),
        Unwrapped::Nothing => return Err(RunError::Unreadable { agent }),
    };
    let (text, used) = unwrapped;
    if text.trim().is_empty() {
        return Err(RunError::Unreadable { agent });
    }
    let (used_tokens, used_exact) = match used {
        Some(used) => (used, true),
        None => ((task.chars().count() + raw.chars().count()) / 4, false),
    };
    Ok(RunOutput {
        text,
        used_tokens,
        used_exact,
    })
}

/// A program named by "other command": an absolute path as it is, a bare
/// name looked up in the absolute folders on `PATH` (on Windows also as
/// `.cmd` and `.exe`). A relative path is refused: it would depend on the
/// folder und was started in.
fn resolve_other(program: &str) -> Option<PathBuf> {
    let path = Path::new(program);
    if path.is_absolute() {
        return path.is_file().then(|| path.to_path_buf());
    }
    if path.components().count() > 1 {
        return None;
    }
    find_program(program, &path_dirs())
}

/// Why a typed command line could not be split into words.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SplitError {
    /// Nothing but spaces.
    Empty,
    /// A quote that is opened and never closed.
    OpenQuote,
}

impl fmt::Display for SplitError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SplitError::Empty => write!(f, "type the program and its arguments"),
            SplitError::OpenQuote => write!(f, "a quote is not closed"),
        }
    }
}

impl std::error::Error for SplitError {}

/// What a backslash means in a typed command line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Backslash {
    /// macOS and Linux: outside quotes a backslash keeps the next sign as
    /// it is (`a\ b` is one word); in double quotes `\"` and `\\` are a
    /// quote and a backslash.
    Escapes,
    /// Windows: a backslash is a plain sign, as in `C:\Tools\agent.exe`,
    /// except `\"` in double quotes, which is a quote in the text.
    Plain,
}

/// Splits a typed command line ("other command") into the program and its
/// arguments, without a shell, with the backslash rule of this computer
/// (see [`split_command_with`]).
pub fn split_command(line: &str) -> std::result::Result<Vec<String>, SplitError> {
    let rule = if cfg!(windows) {
        Backslash::Plain
    } else {
        Backslash::Escapes
    };
    split_command_with(line, rule)
}

/// Splits a typed command line into words: words are parted by spaces, a
/// word in single quotes is kept as it is, a word in double quotes keeps
/// its spaces, and a backslash means what `rule` says. Nothing else is
/// special: no `$`, no `~`, no `*`, no `;`.
pub fn split_command_with(
    line: &str,
    rule: Backslash,
) -> std::result::Result<Vec<String>, SplitError> {
    let plain = rule == Backslash::Plain;
    let mut words: Vec<String> = Vec::new();
    let mut word = String::new();
    // A word has started, also an empty one written as `""`.
    let mut started = false;
    let mut chars = line.chars();
    while let Some(ch) = chars.next() {
        match ch {
            ' ' | '\t' | '\n' | '\r' => {
                if started {
                    words.push(std::mem::take(&mut word));
                    started = false;
                }
            }
            '\'' => {
                started = true;
                loop {
                    match chars.next() {
                        Some('\'') => break,
                        Some(inner) => word.push(inner),
                        None => return Err(SplitError::OpenQuote),
                    }
                }
            }
            '"' => {
                started = true;
                loop {
                    match chars.next() {
                        Some('"') => break,
                        Some('\\') if plain && chars.clone().next() != Some('"') => {
                            word.push('\\');
                        }
                        Some('\\') => match chars.next() {
                            Some(next @ ('"' | '\\')) => word.push(next),
                            Some(next) => {
                                word.push('\\');
                                word.push(next);
                            }
                            None => return Err(SplitError::OpenQuote),
                        },
                        Some(inner) => word.push(inner),
                        None => return Err(SplitError::OpenQuote),
                    }
                }
            }
            '\\' if plain => {
                started = true;
                word.push('\\');
            }
            '\\' => {
                started = true;
                match chars.next() {
                    Some(next) => word.push(next),
                    None => word.push('\\'),
                }
            }
            other => {
                started = true;
                word.push(other);
            }
        }
    }
    if started {
        words.push(word);
    }
    if words.is_empty() {
        return Err(SplitError::Empty);
    }
    Ok(words)
}

/// `true` when "other command" can start `program`: an absolute path to
/// a file, or a bare name found in the absolute folders on `PATH`. A
/// relative path is refused, as `run` refuses it.
pub fn other_program_found(program: &str) -> bool {
    resolve_other(program).is_some()
}

/// The name of the task file in the task folder.
const TASK_FILE: &str = "task.txt";

/// Replaces each placeholder in `word` by its value, in one pass, so a
/// value that holds a placeholder's name is never replaced again.
fn fill(word: &str, values: &[(&str, &OsStr)]) -> OsString {
    let mut out = OsString::new();
    let mut rest = word;
    while let Some(start) = rest.find('{') {
        out.push(&rest[..start]);
        let tail = &rest[start..];
        match values.iter().find(|(name, _)| tail.starts_with(name)) {
            Some((name, value)) => {
                out.push(value);
                rest = &tail[name.len()..];
            }
            None => {
                out.push("{");
                rest = &tail[1..];
            }
        }
    }
    out.push(rest);
    out
}

/// A new, empty folder only this user can read, removed when dropped.
struct TaskFolder {
    path: PathBuf,
}

impl TaskFolder {
    fn new() -> std::io::Result<TaskFolder> {
        let root = task_root()?;
        remove_stale_task_folders(&root);
        // The id of this process first, so a folder left by a und that
        // is gone can be told apart from one in use.
        let path = root.join(format!("und-task-{}-{}", std::process::id(), unguessable()));
        // `create` fails when the folder exists, so und never writes into
        // a folder someone else prepared.
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            std::fs::DirBuilder::new().mode(0o700).create(&path)?;
        }
        #[cfg(not(unix))]
        std::fs::DirBuilder::new().create(&path)?;
        Ok(TaskFolder { path })
    }
}

/// The folder that holds task folders: `und/tasks` in this user's own
/// cache folder (`%LOCALAPPDATA%` on Windows, `~/Library/Caches` on macOS,
/// `$XDG_CACHE_HOME` or `~/.cache` elsewhere), not the shared system
/// temporary folder, so no other user can place anything in a folder
/// above it. On Unix it is made readable by this user only.
fn task_root() -> std::io::Result<PathBuf> {
    private_cache_folder("tasks")
}

/// `und/<name>` in this user's own cache folder (see `task_root`), made
/// if it is not there; on Unix readable by this user only. The task
/// folders and the project locks (`explain::RunLock`) live there.
pub(crate) fn private_cache_folder(name: &str) -> std::io::Result<PathBuf> {
    let not_found = || std::io::Error::other("there is no cache folder for this user");
    let home = || std::env::var_os("HOME").map(PathBuf::from);
    let base = if cfg!(windows) {
        std::env::var_os("LOCALAPPDATA").map(PathBuf::from)
    } else if cfg!(target_os = "macos") {
        home().map(|home| home.join("Library").join("Caches"))
    } else {
        std::env::var_os("XDG_CACHE_HOME")
            .map(PathBuf::from)
            .filter(|dir| dir.is_absolute())
            .or_else(|| home().map(|home| home.join(".cache")))
    }
    .filter(|dir| dir.is_absolute())
    .ok_or_else(not_found)?;
    let root = base.join("und").join(name);
    std::fs::create_dir_all(&root)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o700))?;
    }
    Ok(root)
}

/// How old a task folder must be before a later run removes it even when
/// its process may still run (its id was taken by another program, or
/// the name has none). Twice `MAX_TIMEOUT`, so the folder of a run that is
/// still going is never taken.
const STALE_TASK_FOLDER: Duration = Duration::from_secs(24 * 60 * 60);

/// Removes the task folders left behind by a und that ended during a run
/// (it was killed, or it crashed): those whose process is gone, and any
/// older than a day. Runs each time a task folder is made, which is also
/// when agents are looked for; the app can call it at start too. Never
/// fails: a folder it cannot remove stays.
pub fn remove_leftovers() {
    if let Ok(root) = task_root() {
        remove_stale_task_folders(&root);
    }
}

/// Removes task folders whose process is gone or that are older than
/// `STALE_TASK_FOLDER`.
fn remove_stale_task_folders(root: &Path) {
    let Ok(entries) = std::fs::read_dir(root) else {
        return;
    };
    let me = std::process::id();
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let Some(rest) = name.strip_prefix("und-task-") else {
            continue;
        };
        // `und-task-<process id>-<32 hex digits>`; older names have no id.
        let owner = rest
            .split_once('-')
            .and_then(|(pid, _)| pid.parse::<u32>().ok());
        if owner.is_some_and(|pid| pid != me && !guard::alive(pid)) {
            let _ = std::fs::remove_dir_all(entry.path());
            continue;
        }
        let old = entry
            .metadata()
            .and_then(|meta| meta.modified())
            .ok()
            .and_then(|modified| modified.elapsed().ok())
            .is_some_and(|age| age > STALE_TASK_FOLDER);
        if old {
            let _ = std::fs::remove_dir_all(entry.path());
        }
    }
}

/// 32 hex digits no one can guess: two hashes keyed by the random keys the
/// standard library takes from the operating system for each `RandomState`.
fn unguessable() -> String {
    use std::hash::{BuildHasher, Hasher};
    static COUNT: AtomicU64 = AtomicU64::new(0);
    let count = COUNT.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let part = || {
        let mut hasher = std::collections::hash_map::RandomState::new().build_hasher();
        hasher.write_u64(count);
        hasher.write_u128(nanos);
        hasher.write_u32(std::process::id());
        hasher.finish()
    };
    format!("{:016x}{:016x}", part(), part())
}

impl Drop for TaskFolder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

enum AnswerFile {
    Text(String),
    TooLong,
    Missing,
}

/// The answer file, when the program wrote one with something in it.
fn read_answer_file(path: &Path, limit: usize) -> AnswerFile {
    let Ok(file) = std::fs::File::open(path) else {
        return AnswerFile::Missing;
    };
    let mut bytes = Vec::new();
    if file.take(limit as u64 + 1).read_to_end(&mut bytes).is_err() {
        return AnswerFile::Missing;
    }
    if bytes.len() > limit {
        return AnswerFile::TooLong;
    }
    let text = String::from_utf8_lossy(&bytes).into_owned();
    if text.trim().is_empty() {
        AnswerFile::Missing
    } else {
        AnswerFile::Text(text)
    }
}

/// What a pipe has delivered so far: the first bytes up to a limit, and
/// how many came in all.
#[derive(Default)]
struct Capture {
    kept: Vec<u8>,
    total: usize,
}

enum PipeNews {
    /// Standard output has this many bytes in all.
    Grew(usize),
    Closed,
}

/// Reads `pipe` on its own thread until it closes. Keeps up to `keep`
/// bytes and drains the rest, so the program never blocks on a full pipe.
fn capture(
    mut pipe: impl Read + Send + 'static,
    into: Arc<Mutex<Capture>>,
    keep: usize,
    tell_growth: bool,
    news: mpsc::Sender<PipeNews>,
) {
    std::thread::spawn(move || {
        let mut chunk = [0u8; 16 * 1024];
        loop {
            match pipe.read(&mut chunk) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    let total = {
                        let mut capture = lock(&into);
                        let room = (keep + 1).saturating_sub(capture.kept.len());
                        capture.kept.extend_from_slice(&chunk[..n.min(room)]);
                        capture.total += n;
                        capture.total
                    };
                    if tell_growth {
                        let _ = news.send(PipeNews::Grew(total));
                    }
                }
            }
        }
        let _ = news.send(PipeNews::Closed);
    });
}

fn lock(capture: &Mutex<Capture>) -> std::sync::MutexGuard<'_, Capture> {
    capture
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

enum Supervised {
    Exited(ExitStatus),
    TimedOut,
    Cancelled,
    Lost(std::io::Error),
}

/// Waits for the program and its output, checking the clock and the stop
/// flag every tick.
fn supervise(
    child: &mut Child,
    guard: &guard::Guard,
    news: &mpsc::Receiver<PipeNews>,
    timeout: Duration,
    cancel: &AtomicBool,
    progress: &mut impl FnMut(RunEvent),
) -> Supervised {
    let started = Instant::now();
    // A timeout too long for the clock means no deadline.
    let deadline = started.checked_add(timeout);
    let mut status: Option<(ExitStatus, Instant)> = None;
    let mut open_pipes = 2;
    let mut seconds_told = 0;
    let mut leftovers_killed = false;
    loop {
        // A stop of this run, or of everything und started.
        if cancel.load(Ordering::Relaxed) || guard::stopped() {
            stop(child, guard, status.is_none());
            return Supervised::Cancelled;
        }
        let now = Instant::now();
        if deadline.is_some_and(|deadline| now >= deadline) {
            stop(child, guard, status.is_none());
            return Supervised::TimedOut;
        }
        if status.is_none() {
            match child.try_wait() {
                Ok(Some(exit)) => status = Some((exit, now)),
                Ok(None) => {}
                Err(e) => {
                    stop(child, guard, true);
                    return Supervised::Lost(e);
                }
            }
        }
        if let Some((exit, exited_at)) = status {
            if open_pipes == 0 {
                return Supervised::Exited(exit);
            }
            // The program ended but something it started still holds its
            // output open. Those programs share its process group (Unix,
            // which still exists while they live) or its Job (Windows), so
            // stop them. Without a Job, stop waiting and keep what came so
            // far.
            if now - exited_at >= LEFTOVER_GRACE {
                if !leftovers_killed {
                    guard.kill_leftovers();
                    leftovers_killed = true;
                } else if now - exited_at >= LEFTOVER_GRACE * 2 {
                    return Supervised::Exited(exit);
                }
            }
        }
        let seconds = (now - started).as_secs();
        if seconds > seconds_told {
            seconds_told = seconds;
            progress(RunEvent::Running { seconds });
        }
        let wait = deadline.map_or(TICK, |deadline| {
            TICK.min(deadline.saturating_duration_since(now))
        });
        match news.recv_timeout(wait) {
            Ok(PipeNews::Grew(bytes)) => progress(RunEvent::Output { bytes }),
            Ok(PipeNews::Closed) => open_pipes -= 1,
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => open_pipes = 0,
        }
    }
}

/// Kills the program and everything it started, then reaps it.
fn stop(child: &mut Child, guard: &guard::Guard, running: bool) {
    if running {
        guard.kill(child);
    } else {
        guard.kill_leftovers();
    }
    let _ = child.wait();
}

/// Starts the program in `folder`, in a process group of its own (Unix),
/// so the whole group can be killed at once, and without a console window
/// (Windows). On Windows `NoDefaultCurrentDirectoryInExePath` stops
/// `cmd.exe` (which runs npm's `.cmd` files) from looking for programs
/// such as `node` in the working folder first.
fn isolate(command: &mut Command, folder: &Path) {
    command.current_dir(folder);
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
        command.env("NoDefaultCurrentDirectoryInExePath", "1");
    }
}

/// The first line with text in it, without terminal escape codes or other
/// control signs, trimmed and cut to 200 characters. It comes from the
/// agent and ends up in a message on a screen or in a terminal.
fn first_line(text: &str) -> Option<String> {
    let clean = crate::explain::strip_controls(text);
    let line = clean.lines().map(str::trim).find(|line| !line.is_empty())?;
    Some(line.chars().take(200).collect())
}

/// An error from the system as a lowercase phrase.
fn lowercase_reason(error: &std::io::Error) -> String {
    let text = error.to_string();
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => first.to_lowercase().chain(chars).collect(),
        None => text,
    }
}

enum Unwrapped {
    Answer { text: String, used: Option<usize> },
    AgentError(Option<String>),
    Nothing,
}

/// Takes the agent's own wrapper off its output. What is left goes to the
/// answer parser, which handles chatter and code fences.
fn unwrap_output(kind: OutputKind, raw: &str) -> Unwrapped {
    match kind {
        OutputKind::Plain => Unwrapped::Answer {
            text: raw.to_string(),
            used: None,
        },
        OutputKind::JsonField(field) => {
            let Some(value) = first_json_value(raw) else {
                return Unwrapped::Nothing;
            };
            let objects: Vec<&serde_json::Value> = match &value {
                serde_json::Value::Array(items) => items.iter().rev().collect(),
                other => vec![other],
            };
            for object in &objects {
                if is_error(object) {
                    return Unwrapped::AgentError(error_text(object, field));
                }
                if let Some(text) = object.get(field).and_then(|v| v.as_str()) {
                    return Unwrapped::Answer {
                        text: text.to_string(),
                        used: used_tokens(object),
                    };
                }
            }
            match objects.iter().find_map(|object| error_text(object, field)) {
                Some(said) => Unwrapped::AgentError(Some(said)),
                None => Unwrapped::Nothing,
            }
        }
    }
}

/// The first JSON object or array in `text`, skipping lines an agent
/// prints before it (warnings, notices).
fn first_json_value(text: &str) -> Option<serde_json::Value> {
    text.char_indices()
        .filter(|(_, c)| *c == '{' || *c == '[')
        .take(64)
        .find_map(|(start, _)| {
            serde_json::Deserializer::from_str(&text[start..])
                .into_iter::<serde_json::Value>()
                .next()
                .and_then(|value| value.ok())
        })
}

/// The agent says in its own output that the run failed.
fn is_error(object: &serde_json::Value) -> bool {
    object.get("is_error").and_then(|v| v.as_bool()) == Some(true)
}

/// The first line of the agent's own error text: the answer field of an
/// error result, or `error.message`, or `error` as text.
fn error_text(object: &serde_json::Value, field: &str) -> Option<String> {
    let error = object.get("error");
    let text = error
        .and_then(|e| e.get("message"))
        .and_then(|m| m.as_str())
        .or_else(|| error.and_then(|e| e.as_str()))
        .or_else(|| {
            is_error(object)
                .then(|| object.get(field).and_then(|v| v.as_str()))
                .flatten()
        })
        .or_else(|| {
            is_error(object)
                .then(|| object.get("subtype").and_then(|v| v.as_str()))
                .flatten()
        })?;
    first_line(text)
}

/// The tokens a run used, from a `usage` object like Claude Code's:
/// input, output and cache tokens added up.
fn used_tokens(object: &serde_json::Value) -> Option<usize> {
    let usage = object.get("usage")?;
    let parts = [
        "input_tokens",
        "output_tokens",
        "cache_creation_input_tokens",
        "cache_read_input_tokens",
    ];
    let counts: Vec<u64> = parts
        .iter()
        .filter_map(|part| usage.get(part).and_then(|v| v.as_u64()))
        .collect();
    if counts.is_empty() {
        return None;
    }
    let sum = counts
        .iter()
        .fold(0u64, |sum, count| sum.saturating_add(*count));
    Some(usize::try_from(sum).unwrap_or(usize::MAX))
}

/// What `changed_files` found. Paths as the scan stores them, sorted.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ScanCheck {
    /// Files whose content differs from what the last scan hashed.
    pub changed: Vec<String>,
    /// Files of the last scan that are no longer there.
    pub gone: Vec<String>,
    /// Files of the last scan that are there but could not be read, so
    /// whether they changed is unknown.
    pub unreadable: Vec<String>,
}

impl ScanCheck {
    /// No file of the last scan changed, went away or became unreadable.
    pub fn is_clean(&self) -> bool {
        self.changed.is_empty() && self.gone.is_empty() && self.unreadable.is_empty()
    }
}

/// Hashes again every file the last scan hashed (`Store::file_hashes`) and
/// says which changed, which are gone and which could not be read.
///
/// A second line of defense after an agent ran: agents run outside the
/// project and read only, so this should find nothing. It sees only the
/// files the scan knows. It does not see new files, hidden files, files
/// git ignores, or anything outside the project, so a clean result does
/// not prove the agent touched nothing.
pub fn changed_files(store: &Store, root: &Path) -> Result<ScanCheck> {
    enum Seen {
        Same,
        Changed,
        Gone,
        Unreadable,
    }
    let hashes: HashMap<String, String> = store.file_hashes()?;
    let seen: Vec<(String, Seen)> = hashes
        .par_iter()
        .map(|(path, hash)| {
            let seen = match std::fs::read(root.join(path)) {
                Ok(bytes) if blake3::hash(&bytes).to_hex().as_str() == hash.as_str() => Seen::Same,
                Ok(_) => Seen::Changed,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Seen::Gone,
                Err(_) => Seen::Unreadable,
            };
            (path.clone(), seen)
        })
        .collect();
    let mut check = ScanCheck::default();
    for (path, seen) in seen {
        match seen {
            Seen::Same => {}
            Seen::Changed => check.changed.push(path),
            Seen::Gone => check.gone.push(path),
            Seen::Unreadable => check.unreadable.push(path),
        }
    }
    check.changed.sort();
    check.gone.sort();
    check.unreadable.sort();
    Ok(check)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_typed_command_is_split_into_words_without_a_shell() {
        let split = |line: &str| split_command_with(line, Backslash::Escapes).unwrap();
        assert_eq!(split("my-agent --json"), ["my-agent", "--json"]);
        assert_eq!(split("  a   b\tc  "), ["a", "b", "c"]);
        assert_eq!(
            split("/opt/my agent/run --model 'big one' \"say \\\"hi\\\"\""),
            ["/opt/my", "agent/run", "--model", "big one", "say \"hi\""]
        );
        assert_eq!(split("a\\ b c"), ["a b", "c"]);
        assert_eq!(split("x '' y"), ["x", "", "y"]);
        // Shell signs are only letters here.
        assert_eq!(
            split("run $HOME ~ * ; | && x"),
            ["run", "$HOME", "~", "*", ";", "|", "&&", "x"]
        );
        assert_eq!(split_command("   "), Err(SplitError::Empty));
        assert_eq!(split_command("run 'open"), Err(SplitError::OpenQuote));
        assert_eq!(split_command("run \"open"), Err(SplitError::OpenQuote));
    }

    #[test]
    fn a_backslash_is_a_plain_sign_on_windows_and_escapes_elsewhere() {
        let plain = |line: &str| split_command_with(line, Backslash::Plain).unwrap();
        let unix = |line: &str| split_command_with(line, Backslash::Escapes).unwrap();
        // Windows paths keep their separators.
        assert_eq!(
            plain(r"C:\Tools\agent.exe --json"),
            [r"C:\Tools\agent.exe", "--json"]
        );
        assert_eq!(
            plain(r#""C:\Program Files\Agent\agent.exe" -p"#),
            [r"C:\Program Files\Agent\agent.exe", "-p"]
        );
        assert_eq!(plain(r"\\server\share\a.exe"), [r"\\server\share\a.exe"]);
        // In double quotes `\"` is still a quote in the text.
        assert_eq!(plain(r#"run "say \"hi\"""#), ["run", r#"say "hi""#]);
        // On macOS and Linux a space goes into a word with single quotes
        // or with a backslash before it.
        assert_eq!(
            unix("'/opt/my agent/run' --json"),
            ["/opt/my agent/run", "--json"]
        );
        assert_eq!(
            unix(r"/opt/my\ agent/run --json"),
            ["/opt/my agent/run", "--json"]
        );
        // The same Windows path loses its backslashes there, as in a shell.
        assert_eq!(unix(r"C:\Tools\agent.exe"), ["C:Toolsagent.exe"]);
        // `split_command` takes the rule of this computer.
        let here = if cfg!(windows) {
            Backslash::Plain
        } else {
            Backslash::Escapes
        };
        assert_eq!(split_command(r"a\b c"), split_command_with(r"a\b c", here));
    }

    #[test]
    fn other_command_wants_a_full_path_or_a_name_on_path() {
        let folder = std::env::temp_dir().join(format!("und-other-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let program = folder.join("agent");
        std::fs::write(&program, "").unwrap();
        assert!(other_program_found(program.to_str().unwrap()));
        assert!(!other_program_found(
            folder.join("missing").to_str().unwrap()
        ));
        assert!(!other_program_found("bin/agent"));
        assert!(!other_program_found("./agent"));
        assert!(!other_program_found("no-such-program-und-test"));
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[test]
    fn known_agents_come_in_the_order_they_are_offered() {
        let ids: Vec<&str> = KNOWN.iter().map(|agent| agent.id).collect();
        assert_eq!(ids, ["claude", "codex"]);
    }

    #[test]
    fn no_template_lets_an_agent_write_or_approve_everything() {
        let forbidden = [
            "--yolo",
            "--dangerously",
            "bypassPermissions",
            "danger-full-access",
            "--auto",
            "--allow-all",
            "acceptEdits",
            "workspace-write",
            "--yes",
        ];
        for agent in KNOWN {
            for word in agent.template {
                for bad in forbidden {
                    assert!(
                        !word.contains(bad),
                        "{} has the writing flag {word}",
                        agent.id
                    );
                }
            }
            assert!(
                agent.stdin
                    || agent
                        .template
                        .iter()
                        .any(|w| w.contains("{task_file}") || w.contains(TASK_FILE)),
                "{} gets the task neither on standard input nor in a file",
                agent.id
            );
            // The agent never learns where the project is.
            assert!(
                !agent.template.iter().any(|w| w.contains("{project}")),
                "{} names the project",
                agent.id
            );
        }
    }

    #[test]
    fn placeholders_are_filled_once() {
        let values: Vec<(&str, &OsStr)> = vec![
            ("{task_file}", OsStr::new("/tmp/t/{answer_file}")),
            ("{answer_file}", OsStr::new("/tmp/a b")),
        ];
        assert_eq!(
            fill("read {task_file} to {answer_file} in {project}", &values),
            OsString::from("read /tmp/t/{answer_file} to /tmp/a b in {project}")
        );
        assert_eq!(fill("{other} {", &values), OsString::from("{other} {"));
    }

    #[test]
    fn errors_are_plain_sentences() {
        let agent = "Claude Code".to_string();
        assert_eq!(
            RunError::NotInstalled {
                agent: agent.clone()
            }
            .to_string(),
            "Claude Code is not installed on this computer"
        );
        assert_eq!(
            RunError::TimedOut {
                agent: agent.clone(),
                after: Duration::from_secs(300)
            }
            .to_string(),
            "Claude Code took longer than 5 minutes, und stopped it"
        );
        assert_eq!(
            RunError::Cancelled {
                agent: agent.clone()
            }
            .to_string(),
            "you stopped Claude Code"
        );
        assert_eq!(
            RunError::Failed {
                agent: agent.clone(),
                said: Some("not signed in".into())
            }
            .to_string(),
            "Claude Code stopped with an error, it said not signed in"
        );
        assert_eq!(
            RunError::Unreadable { agent }.to_string(),
            "Claude Code answered with nothing und could read"
        );
        assert_eq!(plain_duration(Duration::from_secs(1)), "1 second");
        assert_eq!(plain_duration(Duration::from_secs(90)), "90 seconds");
        assert_eq!(plain_duration(Duration::from_secs(180)), "3 minutes");
    }

    #[test]
    fn a_json_wrapper_gives_the_answer_and_the_tokens() {
        let claude = "warning: something\n{\"type\":\"result\",\"is_error\":false,\
            \"result\":\"{\\\"features\\\":[]}\",\
            \"usage\":{\"input_tokens\":100,\"output_tokens\":20,\"cache_read_input_tokens\":5}}";
        match unwrap_output(OutputKind::JsonField("result"), claude) {
            Unwrapped::Answer { text, used } => {
                assert_eq!(text, "{\"features\":[]}");
                assert_eq!(used, Some(125));
            }
            _ => panic!("no answer"),
        }
        let failed = r#"{"type":"result","is_error":true,"subtype":"error_max_turns"}"#;
        assert!(matches!(
            unwrap_output(OutputKind::JsonField("result"), failed),
            Unwrapped::AgentError(Some(said)) if said == "error_max_turns"
        ));
        let error = r#"{"error":{"message":"quota exceeded\nmore"}}"#;
        assert!(matches!(
            unwrap_output(OutputKind::JsonField("response"), error),
            Unwrapped::AgentError(Some(said)) if said == "quota exceeded"
        ));
        let array = r#"[{"type":"system"},{"type":"result","result":"ok"}]"#;
        assert!(matches!(
            unwrap_output(OutputKind::JsonField("result"), array),
            Unwrapped::Answer { text, .. } if text == "ok"
        ));
        assert!(matches!(
            unwrap_output(OutputKind::JsonField("result"), "no json here"),
            Unwrapped::Nothing
        ));
    }

    #[test]
    fn agent_text_loses_its_escape_codes() {
        let said = "\u{1b}[31merror\u{1b}[0m: \u{1b}]0;new title\u{7}bad\u{8}key\nmore";
        assert_eq!(first_line(said).as_deref(), Some("error: bad key"));
        let error = r#"{"error":{"message":"\u001b[2Jquota\u0007 exceeded"}}"#;
        assert!(matches!(
            unwrap_output(OutputKind::JsonField("response"), error),
            Unwrapped::AgentError(Some(said)) if said == "quota  exceeded"
        ));
    }

    #[test]
    fn the_search_folders_are_all_absolute() {
        assert!(search_dirs().iter().all(|dir| dir.is_absolute()));
    }

    #[test]
    fn a_huge_usage_count_does_not_overflow() {
        let object = serde_json::json!({"usage": {"input_tokens": u64::MAX, "output_tokens": 5}});
        assert_eq!(
            used_tokens(&object),
            Some(usize::try_from(u64::MAX).unwrap_or(usize::MAX))
        );
    }

    #[test]
    fn a_timeout_over_twelve_hours_is_cut() {
        let long = Limits::with_timeout(Duration::from_secs(100 * 60 * 60));
        assert_eq!(long.timeout, MAX_TIMEOUT);
        let short = Limits::with_timeout(Duration::from_secs(60));
        assert_eq!(short.timeout, Duration::from_secs(60));
        assert!(STALE_TASK_FOLDER > MAX_TIMEOUT);
    }

    #[test]
    fn task_folders_live_in_the_users_own_cache_folder() {
        let folder = TaskFolder::new().unwrap();
        let root = folder.path.parent().unwrap();
        assert!(root.ends_with(Path::new("und").join("tasks")));
        assert!(!root.starts_with(std::env::temp_dir()));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(root).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o700);
        }
    }

    #[cfg(unix)]
    #[test]
    fn task_folders_left_from_a_crash_are_removed_later() {
        let root = std::env::temp_dir().join(format!("und-stale-test-{}", unguessable()));
        let old = root.join("und-task-old");
        let running = root.join("und-task-running");
        let new = root.join("und-task-new");
        let other = root.join("not-a-task");
        for dir in [&old, &running, &new, &other] {
            std::fs::create_dir_all(dir).unwrap();
        }
        let hours_ago = |hours: u64| SystemTime::now() - Duration::from_secs(hours * 60 * 60);
        for (dir, hours) in [(&old, 25), (&other, 25), (&running, 13)] {
            std::fs::File::open(dir)
                .unwrap()
                .set_modified(hours_ago(hours))
                .unwrap();
        }
        remove_stale_task_folders(&root);
        assert!(!old.exists());
        // Older than the longest run, but under a day: kept.
        assert!(running.exists());
        assert!(new.exists());
        assert!(other.exists());
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_task_folder_whose_process_is_gone_is_removed_at_once() {
        let root = std::env::temp_dir().join(format!("und-gone-test-{}", unguessable()));
        // A process that ran and ended: its id is free.
        let mut ended = if cfg!(windows) {
            Command::new("cmd").args(["/C", "exit"]).spawn().unwrap()
        } else {
            Command::new("true").spawn().unwrap()
        };
        let gone = ended.id();
        ended.wait().unwrap();
        let hex = "0".repeat(32);
        let left = root.join(format!("und-task-{gone}-{hex}"));
        let mine = root.join(format!("und-task-{}-{hex}", std::process::id()));
        for dir in [&left, &mine] {
            std::fs::create_dir_all(dir).unwrap();
        }
        remove_stale_task_folders(&root);
        assert!(!left.exists());
        assert!(mine.exists(), "a folder of a running und stays");
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn task_folders_have_names_no_one_can_guess() {
        let a = TaskFolder::new().unwrap();
        let b = TaskFolder::new().unwrap();
        assert_ne!(a.path, b.path);
        let name = a.path.file_name().unwrap().to_str().unwrap();
        let prefix = format!("und-task-{}-", std::process::id());
        assert!(name.starts_with(&prefix), "{name}");
        assert_eq!(name.len(), prefix.len() + 32);
    }
}
