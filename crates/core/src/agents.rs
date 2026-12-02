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
//! - Every known agent runs in its own read-only mode, as its documentation
//!   describes. The caller also checks afterwards that no file of the
//!   project changed (`files_unchanged`) and throws the answer away if one
//!   did.
//! - On timeout or stop, the agent and every program it started are
//!   killed, not only the agent itself.
//! - The agent's output stays in memory and is never written to disk.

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

/// How to find the answer in what an agent prints.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OutputKind {
    /// The answer is the text itself (or the answer file).
    Plain,
    /// One JSON object (or an array of them) whose string field with this
    /// name is the answer.
    JsonField(&'static str),
    /// One JSON object per line; the last one with `"type":"result"` holds
    /// the answer in its `result` field.
    JsonLinesResult,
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
    /// empty and the template names `{task_file}`.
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
/// uses no flag the documentation does not list. Each keeps the agent read
/// only: no edit tool, no shell tool, nothing that approves everything.
/// Claude Code and Gemini CLI have no flag for the working folder; und
/// starts every agent with the project as its working folder instead.
///
/// Left out, and reachable as "other command" instead:
/// - Cursor's command-line agent: its documentation pages now redirect to
///   another product's documentation, so its flags could not be checked.
/// - Goose: its documentation shows no read-only mode for runs without a
///   person.
pub const KNOWN: &[KnownAgent] = &[
    // https://code.claude.com/docs/en/headless
    // https://code.claude.com/docs/en/cli-reference
    // `--permission-mode dontAsk` "denies every call that would otherwise
    // prompt"; `--tools` "Restrict which built-in tools Claude can use".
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
            "Read,Grep,Glob",
            "--max-turns",
            "4",
        ],
        stdin: true,
        output: OutputKind::JsonField("result"),
        overhead_tokens: 8_000,
    },
    // https://learn.chatgpt.com/docs/non-interactive-mode
    // https://learn.chatgpt.com/docs/developer-commands?surface=cli
    // "By default, codex exec runs in a read-only sandbox", and
    // `--sandbox read-only` says so even when the user's configuration
    // says otherwise; `-` reads the prompt from standard input. `codex exec`
    // asks no questions, and its flag table lists no `--ask-for-approval`.
    // `--skip-git-repo-check` lets it run in a project that is not a Git
    // repository; the sandbox stays read-only.
    KnownAgent {
        id: "codex",
        name: "Codex",
        binary: "codex",
        extra_paths: &[],
        template: &[
            "exec",
            "--sandbox",
            "read-only",
            "--skip-git-repo-check",
            "-C",
            "{project}",
            "--output-last-message",
            "{answer_file}",
            "-",
        ],
        stdin: true,
        output: OutputKind::Plain,
        overhead_tokens: 6_000,
    },
    // https://github.com/google-gemini/gemini-cli/blob/main/docs/cli/headless.md
    // https://github.com/google-gemini/gemini-cli/blob/main/docs/cli/cli-reference.md
    // https://github.com/google-gemini/gemini-cli/blob/main/docs/cli/plan-mode.md
    // "Plan Mode is a read-only environment" (it may still write `.md`
    // plan files); `-p` is appended to standard input.
    KnownAgent {
        id: "gemini",
        name: "Gemini CLI",
        binary: "gemini",
        extra_paths: &[],
        template: &[
            "--approval-mode",
            "plan",
            "--output-format",
            "json",
            "-p",
            "answer the task on standard input",
        ],
        stdin: true,
        output: OutputKind::JsonField("response"),
        overhead_tokens: 8_000,
    },
    // https://aider.chat/docs/config/options.html
    // https://aider.chat/docs/usage/modes.html
    // `--chat-mode ask`: aider "will discuss your code and answer questions
    // about it, but never make changes"; `--dry-run` "without modifying
    // files"; no shell commands suggested, no Git. No `--yes-always`, which
    // would say yes to every question.
    KnownAgent {
        id: "aider",
        name: "Aider",
        binary: "aider",
        extra_paths: &[],
        template: &[
            "--chat-mode",
            "ask",
            "--dry-run",
            "--no-git",
            "--no-suggest-shell-commands",
            "--no-pretty",
            "--no-stream",
            "--message-file",
            "{task_file}",
        ],
        stdin: false,
        output: OutputKind::Plain,
        overhead_tokens: 2_000,
    },
    // https://ampcode.com/docs/cli/execute-mode
    // https://ampcode.com/docs/cli/streaming-json
    // https://ampcode.com/docs/cli/settings
    // `-x` reads piped input along with the prompt. Amp has no read-only
    // flag; und writes `{und_settings}` (`--settings-file`) with
    // `amp.tools.disable` set to every tool (see `AMP_SETTINGS`).
    KnownAgent {
        id: "amp",
        name: "Amp",
        binary: "amp",
        extra_paths: &["~/.amp/bin"],
        template: &[
            "-x",
            "answer the task on standard input",
            "--stream-json",
            "--settings-file",
            "{und_settings}",
        ],
        stdin: true,
        output: OutputKind::JsonLinesResult,
        overhead_tokens: 8_000,
    },
    // https://docs.github.com/en/copilot/reference/copilot-cli-reference/cli-command-reference
    // `-s` "Output only the agent response"; in plan mode "any attempt to
    // edit, patch, or run a shell command that would change a file in your
    // workspace is blocked"; `--no-ask-user` asks no questions. `@` before
    // a path "include[s] it as context", so the agent needs no tool to read
    // the task.
    KnownAgent {
        id: "copilot",
        name: "GitHub Copilot CLI",
        binary: "copilot",
        extra_paths: &[],
        template: &[
            "-p",
            "answer the task in the file @{task_file}",
            "-s",
            "--mode",
            "plan",
            "--no-ask-user",
            "-C",
            "{project}",
        ],
        stdin: false,
        output: OutputKind::Plain,
        overhead_tokens: 6_000,
    },
    // https://opencode.ai/docs/cli/commands/
    // https://opencode.ai/docs/agents/
    // `--agent plan` "Explores and plans without editing normal project
    // files". `run` documents no standard input, so the task file goes in
    // with `--file` ("Attach files to the message"); the task itself never
    // becomes an argument.
    KnownAgent {
        id: "opencode",
        name: "opencode",
        binary: "opencode",
        extra_paths: &["~/.opencode/bin"],
        template: &[
            "run",
            "--agent",
            "plan",
            "--file",
            "{task_file}",
            "answer the task in the attached file",
        ],
        stdin: false,
        output: OutputKind::Plain,
        overhead_tokens: 6_000,
    },
    // https://qwenlm.github.io/qwen-code-docs/en/users/features/headless/
    // `--approval-mode plan`: "Analyze only, do not modify files or
    // execute commands". The JSON output "is an array of message objects";
    // the last, `"type":"result"`, holds `result` and `usage`.
    KnownAgent {
        id: "qwen",
        name: "Qwen Code",
        binary: "qwen",
        extra_paths: &[],
        template: &[
            "--approval-mode",
            "plan",
            "--output-format",
            "json",
            "-p",
            "answer the task on standard input",
        ],
        stdin: true,
        output: OutputKind::JsonField("result"),
        overhead_tokens: 8_000,
    },
];

/// The settings file und gives Amp. The task holds everything the agent
/// needs, so every tool is switched off ("Glob patterns using * are
/// supported", https://ampcode.com/docs/cli/settings).
const AMP_SETTINGS: &str = r#"{"amp.tools.disable":["*"]}"#;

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

/// The known agents installed on this computer, in the order of `KNOWN`.
/// Looks on `PATH` and in each agent's install folders. Starts each found
/// program once with `--version`, so call it off the main thread. Tests
/// get an empty list, so no test ever starts a real agent.
pub fn detect() -> Vec<Found> {
    if cfg!(test) {
        return Vec::new();
    }
    let mut dirs: Vec<PathBuf> = std::env::var_os("PATH")
        .map(|path| std::env::split_paths(&path).collect())
        .unwrap_or_default();
    let extra = COMMON_PATHS
        .iter()
        .chain(KNOWN.iter().flat_map(|agent| agent.extra_paths.iter()));
    for folder in extra {
        if let Some(dir) = expand_home(folder) {
            if !dirs.contains(&dir) {
                dirs.push(dir);
            }
        }
    }
    detect_in(&dirs)
}

/// The known agents whose program is in one of `dirs`, in the order of
/// `KNOWN`, each with its `--version` line.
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

/// The first file named like the program in one of `dirs`. On Windows,
/// npm installs `.cmd` files, so those and `.exe` are looked for first.
fn find_program(name: &str, dirs: &[PathBuf]) -> Option<PathBuf> {
    dirs.iter().find_map(|dir| {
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
    let mut command = Command::new(path);
    command
        .arg("--version")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    own_process_group(&mut command);
    let mut child = command.spawn().ok()?;
    let mut stdout = child.stdout.take()?;
    let (sender, receiver) = mpsc::channel();
    std::thread::spawn(move || {
        let mut text = Vec::new();
        let _ = (&mut stdout).take(4096).read_to_end(&mut text);
        let _ = sender.send(text);
    });
    let deadline = Instant::now() + VERSION_TIMEOUT;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(50)),
            _ => {
                kill_tree(&mut child);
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
    /// After this long und stops the agent.
    pub timeout: Duration,
    /// The most bytes of output und reads as an answer.
    pub max_output: usize,
}

/// The most an answer may be: far more than any real answer to und's
/// tasks, small enough to keep in memory.
pub const MAX_OUTPUT: usize = 4 * 1024 * 1024;

impl Limits {
    pub fn with_timeout(timeout: Duration) -> Self {
        Limits {
            timeout,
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

/// Runs `cmd` on `task` in the `project` folder and returns its answer.
///
/// The program starts with `project` as its working folder and the user's
/// own environment plus `NO_COLOR=1` and `UND_TASK=1`. These placeholders
/// in its arguments are filled in: `{task_file}` (a file that holds the
/// task), `{project}`, `{answer_file}` (a file the program may write its
/// answer to instead of standard output) and, for known agents only,
/// `{und_settings}`. The two files live in a new temporary folder that is
/// removed afterwards. The task also goes on standard input, which is then
/// closed (for a known agent only when its `stdin` is true).
///
/// Every 100 ms the run checks `cancel` and `limits.timeout`; on either it
/// kills the program and everything it started. The answer is the answer
/// file when the program wrote one, else standard output, with the
/// agent's own wrapper taken off.
pub fn run(
    cmd: &AgentCommand,
    project: &Path,
    task: &str,
    limits: Limits,
    cancel: &AtomicBool,
    mut progress: impl FnMut(RunEvent),
) -> Result<RunOutput, RunError> {
    let agent = cmd.name();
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
    let task_file = folder.path.join("task.txt");
    let answer_file = folder.path.join("answer.txt");
    let settings_file = folder.path.join("settings.json");
    std::fs::write(&task_file, task).map_err(|e| RunError::TaskFolder {
        reason: lowercase_reason(&e),
    })?;

    let mut values: Vec<(&str, &OsStr)> = vec![
        ("{task_file}", task_file.as_os_str()),
        ("{project}", project.as_os_str()),
        ("{answer_file}", answer_file.as_os_str()),
    ];
    // Only a known agent gets und's settings file; for another command
    // `{und_settings}` stays as it is.
    if matches!(cmd, AgentCommand::Known { .. }) && words.contains(&"{und_settings}") {
        std::fs::write(&settings_file, AMP_SETTINGS).map_err(|e| RunError::TaskFolder {
            reason: lowercase_reason(&e),
        })?;
        values.push(("{und_settings}", settings_file.as_os_str()));
    }
    let args: Vec<OsString> = words.iter().map(|word| fill(word, &values)).collect();

    let mut command = Command::new(&program);
    command
        .args(&args)
        .current_dir(project)
        .env("NO_COLOR", "1")
        .env("UND_TASK", "1")
        .stdin(if use_stdin {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    own_process_group(&mut command);
    let mut child = command.spawn().map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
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

    let outcome = supervise(&mut child, &receiver, limits.timeout, cancel, &mut progress);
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

/// A program named by "other command": a path as it is, a bare name
/// looked up on `PATH` (on Windows also as `.cmd` and `.exe`).
fn resolve_other(program: &str) -> Option<PathBuf> {
    let path = Path::new(program);
    if path.components().count() > 1 || path.is_absolute() {
        return path.is_file().then(|| path.to_path_buf());
    }
    let dirs: Vec<PathBuf> = std::env::var_os("PATH")
        .map(|path| std::env::split_paths(&path).collect())
        .unwrap_or_default();
    find_program(program, &dirs)
}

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
        static COUNT: AtomicU64 = AtomicU64::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.subsec_nanos())
            .unwrap_or(0);
        let path = std::env::temp_dir().join(format!(
            "und-task-{}-{}-{nanos}",
            std::process::id(),
            COUNT.fetch_add(1, Ordering::Relaxed)
        ));
        // `create` fails when the folder exists, so und never writes into
        // a folder someone else prepared.
        let mut builder = std::fs::DirBuilder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        builder.create(&path)?;
        Ok(TaskFolder { path })
    }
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
    news: &mpsc::Receiver<PipeNews>,
    timeout: Duration,
    cancel: &AtomicBool,
    progress: &mut impl FnMut(RunEvent),
) -> Supervised {
    let started = Instant::now();
    let deadline = started + timeout;
    let mut status: Option<(ExitStatus, Instant)> = None;
    let mut open_pipes = 2;
    let mut seconds_told = 0;
    let mut leftovers_killed = false;
    loop {
        if cancel.load(Ordering::Relaxed) {
            stop(child, status.is_none());
            return Supervised::Cancelled;
        }
        let now = Instant::now();
        if now >= deadline {
            stop(child, status.is_none());
            return Supervised::TimedOut;
        }
        if status.is_none() {
            match child.try_wait() {
                Ok(Some(exit)) => status = Some((exit, now)),
                Ok(None) => {}
                Err(e) => {
                    stop(child, true);
                    return Supervised::Lost(e);
                }
            }
        }
        if let Some((exit, exited_at)) = status {
            if open_pipes == 0 {
                return Supervised::Exited(exit);
            }
            // The program ended but something it started still holds its
            // output open. On Unix those programs share its process group
            // (which still exists while they live), so stop them. On
            // Windows, stop waiting and keep what came so far.
            if now - exited_at >= LEFTOVER_GRACE {
                if cfg!(unix) && !leftovers_killed {
                    kill_group(child.id());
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
        let wait = TICK.min(deadline.saturating_duration_since(now));
        match news.recv_timeout(wait) {
            Ok(PipeNews::Grew(bytes)) => progress(RunEvent::Output { bytes }),
            Ok(PipeNews::Closed) => open_pipes -= 1,
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => open_pipes = 0,
        }
    }
}

/// Kills the program and everything it started, then reaps it.
fn stop(child: &mut Child, running: bool) {
    if running {
        kill_tree(child);
    } else {
        kill_group(child.id());
    }
    let _ = child.wait();
}

/// Starts the program in a process group of its own (Unix), so the whole
/// group can be killed at once, and without a console window (Windows).
fn own_process_group(command: &mut Command) {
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
    }
}

/// Kills a running program and every program it started.
fn kill_tree(child: &mut Child) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        // `taskkill /T` follows the parent links down from the program.
        // Its full path, so a `taskkill` in the project cannot stand in.
        let taskkill = std::env::var_os("SystemRoot")
            .map(|root| PathBuf::from(root).join("System32").join("taskkill.exe"))
            .unwrap_or_else(|| PathBuf::from("taskkill.exe"));
        let _ = Command::new(taskkill)
            .args(["/T", "/F", "/PID", &child.id().to_string()])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW)
            .status();
    }
    kill_group(child.id());
    let _ = child.kill();
}

/// Kills the process group the program leads (Unix). The group was made
/// at start (`own_process_group`), so this reaches the programs it started
/// too. Nothing on Windows, where `kill_tree` uses `taskkill`.
fn kill_group(pid: u32) {
    #[cfg(unix)]
    {
        if let Ok(pid) = i32::try_from(pid) {
            // SAFETY: `kill` only sends a signal; a negative id names the
            // process group, which is the one und made for this program.
            unsafe {
                libc::kill(-pid, libc::SIGKILL);
            }
        }
    }
    #[cfg(not(unix))]
    let _ = pid;
}

/// The first line with text in it, trimmed and cut to 200 characters.
fn first_line(text: &str) -> Option<String> {
    let line = text.lines().map(str::trim).find(|line| !line.is_empty())?;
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
        OutputKind::JsonLinesResult => {
            for line in raw.lines().rev() {
                let Ok(object) = serde_json::from_str::<serde_json::Value>(line.trim()) else {
                    continue;
                };
                if object.get("type").and_then(|v| v.as_str()) != Some("result") {
                    continue;
                }
                if is_error(&object) {
                    return Unwrapped::AgentError(error_text(&object, "result"));
                }
                return match object.get("result").and_then(|v| v.as_str()) {
                    Some(text) => Unwrapped::Answer {
                        text: text.to_string(),
                        used: used_tokens(&object),
                    },
                    None => Unwrapped::Nothing,
                };
            }
            Unwrapped::Nothing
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
/// error result, or `error.message` (Gemini CLI), or `error` as text.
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
        None
    } else {
        Some(counts.iter().sum::<u64>() as usize)
    }
}

/// The files of the last scan whose content is not what the scan saw:
/// changed, or gone. Run after an agent, to refuse its answer when it
/// changed the project. Paths as the scan stores them, sorted.
pub fn files_unchanged(store: &Store, root: &Path) -> Result<Vec<String>> {
    let hashes: HashMap<String, String> = store.file_hashes()?;
    let mut changed: Vec<String> = hashes
        .par_iter()
        .filter(|(path, hash)| match std::fs::read(root.join(path)) {
            Ok(bytes) => blake3::hash(&bytes).to_hex().as_str() != hash.as_str(),
            Err(_) => true,
        })
        .map(|(path, _)| path.clone())
        .collect();
    changed.sort();
    Ok(changed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_agents_come_in_the_order_they_are_offered() {
        let ids: Vec<&str> = KNOWN.iter().map(|agent| agent.id).collect();
        assert_eq!(
            ids,
            ["claude", "codex", "gemini", "aider", "amp", "copilot", "opencode", "qwen"]
        );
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
                agent.stdin || agent.template.iter().any(|w| w.contains("{task_file}")),
                "{} gets the task neither on standard input nor in a file",
                agent.id
            );
        }
    }

    #[test]
    fn placeholders_are_filled_once() {
        let values: Vec<(&str, &OsStr)> = vec![
            ("{task_file}", OsStr::new("/tmp/t/{project}")),
            ("{project}", OsStr::new("/home/a b")),
        ];
        assert_eq!(
            fill("read {task_file} in {project}", &values),
            OsString::from("read /tmp/t/{project} in /home/a b")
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
        let gemini = r#"{"error":{"message":"quota exceeded\nmore"}}"#;
        assert!(matches!(
            unwrap_output(OutputKind::JsonField("response"), gemini),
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
    fn json_lines_give_the_last_result() {
        let amp = "{\"type\":\"system\"}\n{\"type\":\"assistant\",\"message\":{}}\n\
            {\"type\":\"result\",\"is_error\":false,\"result\":\"done\"}\n";
        assert!(matches!(
            unwrap_output(OutputKind::JsonLinesResult, amp),
            Unwrapped::Answer { text, .. } if text == "done"
        ));
        assert!(matches!(
            unwrap_output(OutputKind::JsonLinesResult, "{\"type\":\"system\"}"),
            Unwrapped::Nothing
        ));
    }

    #[test]
    fn detect_finds_nothing_in_tests() {
        assert!(detect().is_empty());
    }
}
