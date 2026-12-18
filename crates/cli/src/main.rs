//! The `und` command-line program.

use std::path::PathBuf;
use std::process::ExitCode;

use anyhow::{bail, Context, Result};
use clap::{CommandFactory, Parser, Subcommand, ValueEnum};
use und_core::enrich::{self, Plan};
use und_core::impact::head_commit;
use und_core::store::Store;
use und_core::view::GraphIndex;
use und_core::{scan, ScanOptions, ScanReport};

// Every print goes through `terminal::safe`, so escape codes in a
// project's file names never reach the person's terminal. Defined before
// the modules, so they use these too.
macro_rules! println {
    () => { std::println!() };
    ($($arg:tt)*) => { std::println!("{}", $crate::terminal::safe(&format!($($arg)*))) };
}
macro_rules! print {
    ($($arg:tt)*) => { std::print!("{}", $crate::terminal::safe(&format!($($arg)*))) };
}
macro_rules! eprintln {
    () => { std::eprintln!() };
    ($($arg:tt)*) => { std::eprintln!("{}", $crate::terminal::safe(&format!($($arg)*))) };
}
// Unused today; here so a later `eprint!` is safe too.
#[allow(unused_macros)]
macro_rules! eprint {
    ($($arg:tt)*) => { std::eprint!("{}", $crate::terminal::safe(&format!($($arg)*))) };
}

mod agents_note;
mod answers;
mod closed_pipe;
mod explain;
mod mcp;
mod pins;
mod prompt;
mod screens;
mod terminal;
#[cfg(test)]
mod testing;
mod trail;

use answers::{impact_of, impact_text, query_answer, QueryKind};

const START_HERE: &str =
    "Start here: `und scan` builds the map. To see it, open the project in the und desktop app.\n\
Ask a question from the terminal with `und ask \"<question>\"` (or `und pack`).";

#[derive(Parser)]
#[command(
    name = "und",
    version,
    about = "Scan a project into an exact map, read from the code. Then ask the map questions.",
    before_help = START_HERE
)]
struct Cli {
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand)]
enum Command {
    /// Read the project's code and build the map.
    Scan {
        /// The project folder. Defaults to the current folder.
        #[arg(default_value = ".")]
        path: PathBuf,
        /// Use this map file instead of <path>/.und/graph.db.
        #[arg(long)]
        db: Option<PathBuf>,
        /// Ignore the cache and read every file again.
        #[arg(long)]
        force: bool,
        /// Also print one line per source file.
        #[arg(long)]
        files: bool,
        /// Also list every name the code uses that und could not connect to
        /// its definition, although the project defines that name. Useful
        /// for finding gaps in the map.
        #[arg(long)]
        unlinked: bool,
        /// Move an existing foreign or corrupt map aside (to
        /// `.und/graph.db.from-someone-<time>` or `.und/graph.db.corrupt-<time>`)
        /// and make a new one. Use it when und says someone else made the map
        /// or the map is broken.
        #[arg(long)]
        fresh: bool,
    },
    /// Show what changed since a commit, and what else uses the changed code.
    #[command(alias = "diff")]
    Changes {
        /// The project folder. Defaults to the current folder.
        #[arg(default_value = ".")]
        path: PathBuf,
        /// The commit to compare with. `HEAD` is your last commit, so the
        /// default shows work you have not committed yet. `HEAD~1` is the
        /// commit before the last one.
        #[arg(long, default_value = "HEAD")]
        since: String,
        /// Use this map file instead of <path>/.und/graph.db.
        #[arg(long)]
        db: Option<PathBuf>,
        /// Print the result as JSON, for other programs to read.
        #[arg(long)]
        json: bool,
    },
    /// Show which files still have no description, and about how many
    /// tokens an AI would need to write them. This command spends nothing.
    EnrichPlan {
        /// The project folder. Defaults to the current folder.
        #[arg(default_value = ".")]
        path: PathBuf,
        /// Use this map file instead of <path>/.und/graph.db.
        #[arg(long)]
        db: Option<PathBuf>,
        /// Plan for at most this many tokens. Files that many other files
        /// use come first.
        #[arg(long)]
        budget: Option<usize>,
        /// Print work list number N: the text to give to an AI. Numbers
        /// start at 1.
        #[arg(long)]
        batch: Option<usize>,
        /// Print the work list for naming the groups of files on the map.
        /// Do this after the files have descriptions.
        #[arg(long, conflicts_with = "batch")]
        groups: bool,
        /// Print the whole plan as JSON, for other programs to read.
        #[arg(long, conflicts_with_all = ["batch", "groups"])]
        json: bool,
    },
    /// Store descriptions that an AI wrote. It reads the AI's JSON answer
    /// from standard input (a pipe), or from a file with --file.
    EnrichApply {
        /// The project folder. Defaults to the current folder.
        #[arg(default_value = ".")]
        path: PathBuf,
        /// Use this map file instead of <path>/.und/graph.db.
        #[arg(long)]
        db: Option<PathBuf>,
        /// Read the answer from this file.
        #[arg(long)]
        file: Option<PathBuf>,
    },
    /// Let your own coding agent explain the project: it finds the
    /// project's features and writes a short walk through the code of each
    /// one. Without a flag, this shows what is stored, which agent would
    /// run and what a run would cost. Nothing is spent unless you add --run.
    Explain {
        /// The project folder. Defaults to the current folder.
        #[arg(default_value = ".")]
        path: PathBuf,
        /// Use this map file instead of <path>/.und/graph.db.
        #[arg(long)]
        db: Option<PathBuf>,
        /// Run the agent. It shows the cost and asks first, unless you add
        /// --yes.
        #[arg(long, group = "spend", conflicts_with_all = ["task", "answer", "agents"])]
        run: bool,
        /// Ask the agent again only about the features that are out of
        /// date. It shows the cost and asks first, unless you add --yes.
        #[arg(long, group = "spend", conflicts_with_all = ["task", "answer", "agents", "json"])]
        update: bool,
        /// The agent to run: `claude` (Claude Code) or `codex` (Codex).
        /// Defaults to the first one found on this computer.
        #[arg(long, conflicts_with = "command")]
        agent: Option<String>,
        /// Run another program as the agent, like "/full/path/agent -p".
        /// The line is split into words as a shell would, but no shell
        /// runs it, so pipes and `;` do nothing. The program needs its
        /// full path, or a name found on PATH. It gets the task on
        /// standard input and prints its answer.
        #[arg(long)]
        command: Option<String>,
        /// With --run or --update: do not ask before spending tokens.
        #[arg(long, requires = "spend")]
        yes: bool,
        /// Print the task for any AI, so you can copy and paste it by hand:
        /// the list of functions, or with --feature the code of one feature.
        #[arg(long, group = "feature_mode", conflicts_with_all = ["answer", "agents"])]
        task: bool,
        /// The feature for --task and --answer, by its key, like
        /// `uploading-a-video`. Run `und explain --json` to list every
        /// feature's key.
        #[arg(long, requires = "feature_mode")]
        feature: Option<String>,
        /// Check and store an AI's answer. Read it from standard input (a
        /// pipe), or from a file with --file.
        #[arg(long, group = "feature_mode", conflicts_with = "agents")]
        answer: bool,
        /// With --answer: read the answer from this file.
        #[arg(long, requires = "answer")]
        file: Option<PathBuf>,
        #[command(flatten)]
        edits: Box<explain::Edits>,
        /// List the agents und knows, and which are on this computer.
        #[arg(long)]
        agents: bool,
        /// Print what is stored and the cost as JSON, for other programs.
        #[arg(long, conflicts_with_all = ["run", "task", "answer", "agents"])]
        json: bool,
    },
    /// Print a guided tour of the project: a short list of steps that shows
    /// the project in a sensible order. Read from the code.
    Tour {
        /// The project folder. Defaults to the current folder.
        #[arg(default_value = ".")]
        path: PathBuf,
        /// Use this map file instead of <path>/.und/graph.db.
        #[arg(long)]
        db: Option<PathBuf>,
        /// Print the tour as JSON, for other programs to read.
        #[arg(long)]
        json: bool,
    },
    /// Quiz yourself about your own project. Every answer is a fact read
    /// from the code.
    #[command(alias = "rehearse")]
    Quiz {
        /// The project folder. Defaults to the current folder.
        #[arg(default_value = ".")]
        path: PathBuf,
        /// Use this map file instead of <path>/.und/graph.db.
        #[arg(long)]
        db: Option<PathBuf>,
        /// How many questions to ask.
        #[arg(long, default_value_t = 5)]
        count: usize,
        /// The same number gives the same questions again.
        #[arg(long)]
        seed: Option<u64>,
        /// Print the questions with their answers as JSON.
        #[arg(long)]
        json: bool,
    },
    /// Save the map in a form you can share.
    Export {
        /// The project folder. Defaults to the current folder.
        #[arg(default_value = ".")]
        path: PathBuf,
        /// The kind of file to make.
        #[arg(long, value_enum, required_unless_present = "html")]
        format: Option<ExportFormat>,
        /// Shorthand for `--format html`: write a self-contained interactive
        /// HTML map (`und-map.html`).
        #[arg(long, conflicts_with = "format")]
        html: bool,
        /// The file to write. Without it, the file goes into the project
        /// folder and is named after the format, as listed under --format.
        #[arg(long)]
        out: Option<PathBuf>,
        /// Use this map file instead of <path>/.und/graph.db.
        #[arg(long)]
        db: Option<PathBuf>,
    },
    /// Let a coding agent ask the map questions. This runs und as an MCP
    /// server (MCP is the Model Context Protocol, a standard way for agents
    /// to use tools). The agent starts this command itself; you do not need
    /// to run it. See the README for how to set it up.
    Mcp {
        /// The project folder. If it is not given, und uses the folder in the
        /// environment variable CLAUDE_PROJECT_DIR (Claude Code sets it), or
        /// else the current folder.
        #[arg(long)]
        path: Option<PathBuf>,
        /// Use this map file instead of <path>/.und/graph.db.
        #[arg(long)]
        db: Option<PathBuf>,
    },
    /// Show a short note that tells coding agents about the map, for the
    /// project's AGENTS.md or CLAUDE.md. Writes it only with --write.
    AgentsNote {
        /// The project folder. Defaults to the current folder.
        #[arg(value_name = "PATH", conflicts_with = "path_flag")]
        path: Option<PathBuf>,
        /// The project folder (same as the positional path).
        #[arg(long = "path", value_name = "PATH")]
        path_flag: Option<PathBuf>,
        /// Add the note to the file. Without this, nothing is changed.
        #[arg(long)]
        write: bool,
    },
    /// Search the map for the files and functions that matter for a task, most
    /// relevant first, each with the reason it is listed. Made for a
    /// coding agent that starts a task and knows no names yet.
    #[command(visible_alias = "ask", alias = "find-relevant-files")]
    Pack {
        /// The task or question in plain words, for example "fix the login redirect".
        #[arg(required = true, num_args = 1..)]
        task: Vec<String>,
        /// The project folder. Defaults to the current folder.
        #[arg(long, default_value = ".")]
        path: PathBuf,
        /// Use this map file instead of <path>/.und/graph.db.
        #[arg(long)]
        db: Option<PathBuf>,
        /// About how long the answer may be, in tokens. A token is a piece
        /// of text that an AI model counts in, about 4 letters.
        #[arg(long, default_value_t = mcp::PACK_TOKENS)]
        tokens: usize,
        /// Print the result as JSON, for other programs to read.
        #[arg(long)]
        json: bool,
    },
    /// Used by a coding agent's hook, not by you. Prints the `und pack` list
    /// for the prompt a person just sent (as JSON on standard input). It
    /// prints nothing unless the plugin setting "Add und's file list to each
    /// prompt" is on, and it never fails, so it can never stop the agent.
    #[command(hide = true)]
    PromptPack {
        /// The project folder. If it is not given, und uses the folder in the
        /// environment variable CLAUDE_PROJECT_DIR, or else the folder the
        /// event names.
        #[arg(long)]
        path: Option<PathBuf>,
        /// Print the list also when the setting is off: for the hook of
        /// another agent, or to try it.
        #[arg(long)]
        always: bool,
    },
    /// Pin files and folders as starting points. `und pack` lists a
    /// pinned file first for your agent. A pin is only a hint.
    /// Pins are kept in <path>/.und/pins.json.
    #[command(args_conflicts_with_subcommands = true, subcommand_negates_reqs = true)]
    Pin {
        #[command(subcommand)]
        command: Option<PinCommand>,
        /// Files or folders of the project to pin (shorthand for `und pin add`).
        #[arg(required = true)]
        files: Vec<String>,
        /// The project folder. Defaults to the current folder.
        #[arg(long)]
        path: Option<PathBuf>,
        /// Use this map file instead of <path>/.und/graph.db.
        #[arg(long)]
        db: Option<PathBuf>,
    },
    /// Show or delete the record of what a coding agent read, searched and
    /// edited in the project. The record is kept in <path>/.und/trail.db
    /// and never leaves your computer.
    Trail {
        #[command(subcommand)]
        command: TrailCommand,
    },
    /// Add, list and remove screenshots of your app, each linked to one
    /// function. und never takes a screenshot itself. They are kept in your
    /// settings folder.
    Screenshot {
        #[command(subcommand)]
        command: ScreenshotCommand,
    },
    /// Ask the map a question, for example who calls a function or which
    /// files import a file.
    Query {
        /// The kind of question.
        what: QueryKind,
        /// A name (`add`), a file (`src/math.ts`) or a full id
        /// (`src/math.ts#add`). A full id is what `und query def` prints.
        name: String,
        /// The project folder. Defaults to the current folder.
        #[arg(long, default_value = ".")]
        path: PathBuf,
        /// Use this map file instead of <path>/.und/graph.db.
        #[arg(long)]
        db: Option<PathBuf>,
    },
}

#[derive(Subcommand)]
enum PinCommand {
    /// Pin one or more files or folders.
    Add {
        /// Files or folders of the project to pin, for example
        /// src/auth/login.ts.
        #[arg(required = true)]
        files: Vec<String>,
        /// The project folder. Defaults to the current folder.
        #[arg(long, default_value = ".")]
        path: PathBuf,
        /// Use this map file instead of <path>/.und/graph.db.
        #[arg(long)]
        db: Option<PathBuf>,
    },
    /// Remove the pin from one or more files or folders in <path>/.und/pins.json.
    Remove {
        /// Files or folders to unpin, for example src/auth/login.ts.
        #[arg(required = true)]
        files: Vec<String>,
        /// The project folder. Defaults to the current folder.
        #[arg(long, default_value = ".")]
        path: PathBuf,
        /// Use this map file instead of <path>/.und/graph.db.
        #[arg(long)]
        db: Option<PathBuf>,
    },
    /// Show what is pinned.
    List {
        /// The project folder. Defaults to the current folder.
        #[arg(long, default_value = ".")]
        path: PathBuf,
        /// Use this map file instead of <path>/.und/graph.db.
        #[arg(long)]
        db: Option<PathBuf>,
    },
}

#[derive(Subcommand)]
enum ScreenshotCommand {
    /// Add a PNG, JPEG or WebP image as a screenshot of one function. und
    /// keeps a re-encoded copy (with hidden metadata stripped) in your settings
    /// folder, never in the project.
    Add {
        /// The image file.
        image: PathBuf,
        /// The function or class it shows: a name (`createScan`) or a full
        /// id as `und query` prints it (`src/api.ts#createScan`).
        #[arg(long)]
        at: String,
        /// The project folder. Defaults to the current folder.
        #[arg(long, default_value = ".")]
        path: PathBuf,
    },
    /// Show the screenshots of this project, with their numbers.
    List {
        /// The project folder. Defaults to the current folder.
        #[arg(long, default_value = ".")]
        path: PathBuf,
    },
    /// Remove a screenshot, by the number `und screenshot list` shows.
    Remove {
        /// The number that `und screenshot list` shows.
        id: i64,
        /// The project folder. Defaults to the current folder.
        #[arg(long, default_value = ".")]
        path: PathBuf,
    },
}

#[derive(Subcommand)]
enum TrailCommand {
    /// List the recorded sessions, or show one session event by event.
    Show {
        /// The start of a session's name, or `last` for the newest one.
        /// Without it, the sessions are listed.
        session: Option<String>,
        /// The project folder. Defaults to the current folder.
        #[arg(long, default_value = ".")]
        path: PathBuf,
        /// Print the result as JSON, for other programs to read.
        #[arg(long)]
        json: bool,
    },
    /// Used by a coding agent's hook, not by you. Stores one event given as
    /// JSON on standard input. It never fails, so it can never stop the agent.
    #[command(hide = true)]
    Record {
        /// The project folder. If it is not given, und uses the folder in the
        /// environment variable CLAUDE_PROJECT_DIR, or else the folder the
        /// event names.
        #[arg(long)]
        path: Option<PathBuf>,
        /// The name of the agent that sends the event.
        #[arg(long, default_value = "agent")]
        agent: String,
    },
    /// Delete everything that was recorded for this project.
    Clear {
        /// The project folder. Defaults to the current folder.
        #[arg(long, default_value = ".")]
        path: PathBuf,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
enum ExportFormat {
    /// A picture of the map for a README. Written to und-map.svg.
    Svg,
    /// A self-contained, offline interactive map page. Written to und-map.html.
    Html,
    /// The same picture as a Mermaid diagram, which GitHub draws by
    /// itself in a README. Printed, ready to paste.
    Mermaid,
    /// The map as a knowledge graph for the Understand-Anything tool.
    /// Written to knowledge-graph.json.
    UaJson,
}

fn main() -> ExitCode {
    // Judge each project's map with the person's own key (`trust`).
    und_core::trust::use_person_settings();
    closed_pipe::end_quietly(command)
}

fn command() -> ExitCode {
    let cli = Cli::parse();
    let Some(cmd) = cli.command else {
        let _ = Cli::command().print_help();
        println!();
        return ExitCode::SUCCESS;
    };
    let result = match cmd {
        Command::Scan {
            path,
            db,
            force,
            files,
            unlinked,
            fresh,
        } => run_scan(path, db, force, files, unlinked, fresh),
        Command::Query {
            what,
            name,
            path,
            db,
        } => run_query(what, &name, path, db),
        Command::Pack {
            task,
            path,
            db,
            tokens,
            json,
        } => run_pack(&task.join(" "), &path, db, tokens, json),
        Command::Pin {
            command,
            files,
            path,
            db,
        } => run_pin(command, files, path, db),
        Command::Screenshot { command } => run_screenshot(command),
        Command::PromptPack { path, always } => {
            if always || prompt::is_on(std::env::var(prompt::SWITCH).ok().as_deref()) {
                // A hook must never stop the agent: say why on standard
                // error, and still end well.
                match prompt::from_stdin(path) {
                    Ok(Some(text)) => print!("{text}"),
                    Ok(None) => {}
                    Err(err) => eprintln!("und prompt-pack: {err:#}"),
                }
            }
            Ok(())
        }
        Command::Trail { command } => run_trail(command),
        Command::Mcp { path, db } => {
            let path = path
                .or_else(|| std::env::var_os("CLAUDE_PROJECT_DIR").map(PathBuf::from))
                .unwrap_or_else(|| PathBuf::from("."));
            mcp::project_root(&path).and_then(|root| mcp::Server::new(root, db).run())
        }
        Command::AgentsNote {
            path,
            path_flag,
            write,
        } => run_agents_note(path, path_flag, write),
        Command::Changes {
            path,
            since,
            db,
            json,
        } => run_diff(path, &since, db, json),
        Command::EnrichPlan {
            path,
            db,
            budget,
            batch,
            groups,
            json,
        } => run_enrich_plan(path, db, budget, batch, groups, json),
        Command::EnrichApply { path, db, file } => run_enrich_apply(path, db, file),
        Command::Explain {
            path,
            db,
            run,
            update,
            agent,
            command,
            yes,
            task,
            feature,
            answer,
            file,
            edits,
            agents,
            json,
        } => explain::run(explain::Options {
            path,
            db,
            run,
            update,
            agent,
            command,
            yes,
            task,
            feature,
            answer,
            file,
            agents,
            json,
            edits,
        }),
        Command::Tour { path, db, json } => run_tour(path, db, json),
        Command::Quiz {
            path,
            db,
            count,
            seed,
            json,
        } => run_rehearse(path, db, count, seed, json),
        Command::Export {
            path,
            format,
            html,
            out,
            db,
        } => run_export(path, format, html, out, db),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) if und_core::trust::is_broken_map(&error) => {
            eprintln!("error: {}", und_core::trust::BrokenMap);
            ExitCode::FAILURE
        }
        Err(error) => {
            eprintln!("error: {error:#}");
            ExitCode::FAILURE
        }
    }
}

fn run_scan(
    path: PathBuf,
    db: Option<PathBuf>,
    force: bool,
    list_files: bool,
    list_unlinked: bool,
    fresh: bool,
) -> Result<()> {
    if fresh {
        match &db {
            Some(explicit) => {
                Store::start_fresh(explicit)?;
            }
            None if und_core::und_folder::project_is_read_only(&path)? => {
                if let Some(cache_db) = und_core::und_folder::cache_map_path_for(&path)? {
                    if std::fs::symlink_metadata(&cache_db).is_ok() {
                        Store::start_fresh(&cache_db)?;
                    }
                }
            }
            None => {
                Store::start_fresh(&Store::default_path(&path))?;
            }
        }
    }
    let options = ScanOptions {
        root: path,
        db_path: db,
        force,
    };
    let report = if list_unlinked {
        und_core::scan_with_unlinked(&options)?
    } else {
        scan(&options)?
    };
    if list_files {
        for file in &report.files {
            println!(
                "{:<60} {:>4} named pieces of code {:>4} import lines{}",
                terminal::name(&file.path),
                file.symbols,
                file.imports,
                if file.reparsed { "" } else { "  (unchanged)" }
            );
        }
        println!();
    }
    if list_unlinked {
        for r in &report.unlinked {
            let why = if r.ambiguous {
                "several candidates"
            } else {
                "no proof"
            };
            println!(
                "{}:{}  {}  ({why})",
                terminal::name(&r.path),
                r.line,
                terminal::name(&r.text)
            );
        }
        println!();
    }
    print_report(&report);
    if report.db_path.exists() {
        let store = Store::open(&report.db_path)?;
        answers::note_cached_map(&store);
        if !store.is_mine() {
            println!("\n{}", store.refusal());
        }
        if store.take_dropped_words()? {
            println!("\n{}", und_core::trust::DROPPED_WORDS);
        }
    }
    screens::sweep_after_scan();
    Ok(())
}

fn print_report(report: &ScanReport) {
    print!("{}", format_report(report));
}

fn format_report(report: &ScanReport) -> String {
    use std::fmt::Write as _;

    let mut out = String::new();
    let other_files = report
        .files_total
        .saturating_sub(report.reparsed + report.unchanged + report.problems.len());
    if other_files > 0 {
        let _ = writeln!(
            out,
            "Read {} in {:.2} s: {} parsed, {} unchanged, {} non-code, {} removed",
            count_noun(report.files_total, "file", "files"),
            report.elapsed.as_secs_f64(),
            with_commas(report.reparsed),
            with_commas(report.unchanged),
            with_commas(other_files),
            with_commas(report.removed)
        );
    } else {
        let _ = writeln!(
            out,
            "Read {} in {:.2} s: {} parsed, {} unchanged, {} removed",
            count_noun(report.files_total, "file", "files"),
            report.elapsed.as_secs_f64(),
            with_commas(report.reparsed),
            with_commas(report.unchanged),
            with_commas(report.removed)
        );
    }

    for (language, stats) in &report.stats {
        let _ = writeln!(
            out,
            "\n{language}: {}, {}",
            count_noun(stats.files, "file", "files"),
            count_noun(stats.symbols, "named piece of code", "named pieces of code")
        );
        let _ = writeln!(
            out,
            "  import lines    {} lead to a file of the project, {} lead nowhere, {} lead to outside libraries",
            with_commas(stats.imports_resolved),
            with_commas(stats.imports_missing),
            with_commas(stats.imports_external)
        );
        let _ = writeln!(
            out,
            "  uses of a name  {} connected to their definition ({} exact, {} likely), {} not connected, {} are names the project does not define",
            with_commas(stats.refs_exact + stats.refs_inferred),
            with_commas(stats.refs_exact),
            with_commas(stats.refs_inferred),
            with_commas(stats.refs_unlinked),
            with_commas(stats.refs_outside)
        );
    }

    if !report.problems.is_empty() {
        let _ = writeln!(
            out,
            "\n{} could not be read:",
            count_noun(report.problems.len(), "file", "files")
        );
        for (path, reason) in &report.problems {
            let _ = writeln!(out, "  {}: {reason}", terminal::name(path));
        }
    }

    if let Some(line) = format_skipped_large(&report.skipped_large) {
        let _ = writeln!(out, "\n{line}");
    }

    if let Some(line) =
        format_skipped_binary(&report.skipped_binary, &report.skipped_binary_reasons)
    {
        let _ = writeln!(out, "\n{line}");
    }

    if report.files.is_empty()
        && report.problems.is_empty()
        && report.skipped_large.is_empty()
        && report.skipped_binary.is_empty()
    {
        let _ = writeln!(out, "\nund found no code it reads in this folder.");
        let _ = writeln!(
            out,
            "Supported languages: TypeScript, JavaScript, Python, Rust, and Go, plus Java, C, C++, C#, Ruby, PHP, Swift, Kotlin, Vue, Svelte, Astro, and SQL."
        );
    }

    if report.files_total > 0 || report.db_path.exists() {
        let _ = writeln!(
            out,
            "\n{}, saved to {}",
            map_line(report),
            report.db_path.display()
        );
    }
    out
}

fn format_skipped_large(paths: &[String]) -> Option<String> {
    if paths.is_empty() {
        return None;
    }
    let list = format_path_preview(paths);
    let noun = if paths.len() == 1 { "file" } else { "files" };
    Some(format!(
        "und left out {} {noun} over 1 MB: {list} (generated code and data dumps are usually this large)",
        with_commas(paths.len()),
    ))
}

fn format_skipped_binary(
    paths: &[String],
    reasons: &[(String, und_core::scan::BinarySkipReason)],
) -> Option<String> {
    if paths.is_empty() {
        return None;
    }
    let list = format_path_preview(paths);
    let noun = if paths.len() == 1 { "file" } else { "files" };
    let first_reason = reasons.first().map(|(_, r)| *r);
    let reason_text = match first_reason {
        Some(first) if reasons.iter().all(|(_, r)| *r == first) => first.as_str(),
        Some(_) => "contains NUL byte or invalid UTF-8",
        None => "not valid UTF-8 text",
    };
    Some(format!(
        "und skipped {} binary {noun}: {list} ({reason_text})",
        with_commas(paths.len()),
    ))
}

fn format_path_preview(paths: &[String]) -> String {
    let shown: Vec<String> = paths
        .iter()
        .take(3)
        .map(|path| terminal::name(path).into_owned())
        .collect();
    let mut list = shown.join(", ");
    if paths.len() > 3 {
        let rest = paths.len() - 3;
        list.push_str(&format!(", and {} more", with_commas(rest)));
    }
    list
}

fn count_noun(count: usize, singular: &str, plural: &str) -> String {
    let noun = if count == 1 { singular } else { plural };
    format!("{} {noun}", with_commas(count))
}

/// "Map: 144 files, 2,093 named pieces of code, 4,936 links".
fn map_line(report: &ScanReport) -> String {
    let pieces: usize = report.stats.values().map(|stats| stats.symbols).sum();
    format!(
        "Map: {}, {}, {}",
        count_noun(report.files_total, "file", "files"),
        count_noun(pieces, "named piece of code", "named pieces of code"),
        count_noun(report.edges, "link", "links")
    )
}

/// 1234567 as "1,234,567".
fn with_commas(number: usize) -> String {
    let digits = number.to_string();
    let mut text = String::new();
    for (place, digit) in digits.chars().enumerate() {
        if place > 0 && (digits.len() - place).is_multiple_of(3) {
            text.push(',');
        }
        text.push(digit);
    }
    text
}

fn run_query(what: QueryKind, name: &str, path: PathBuf, db: Option<PathBuf>) -> Result<()> {
    let store = match db {
        Some(db_path) => {
            if !db_path.exists() {
                bail!(
                    "no map found at {}. Run `und scan` first.",
                    db_path.display()
                );
            }
            Store::open(&db_path)?
        }
        None => match Store::open_existing_for_project(&path)? {
            Some(store) => store,
            None => bail!(
                "no map found at {}. Run `und scan` first.",
                Store::default_path(&path).display()
            ),
        },
    };
    answers::note_cached_map(&store);
    // Not scanned here: what a foreign map holds is not shown.
    if !store.is_mine() {
        return Err(store.refusal());
    }
    print!("{}", query_answer(what, &store, name)?);
    Ok(())
}

fn run_pack(
    task: &str,
    path: &std::path::Path,
    db: Option<PathBuf>,
    tokens: usize,
    as_json: bool,
) -> Result<()> {
    let root = mcp::project_root(path)?;
    let pack = answers::pack_of(&root, task, db.as_deref())?;
    if as_json {
        println!(
            "{}",
            terminal::json_text(&serde_json::to_string_pretty(&pack)?)
        );
    } else {
        print!("{}", answers::pack_text(&pack, tokens));
    }
    Ok(())
}

fn run_pin(
    command: Option<PinCommand>,
    files: Vec<String>,
    path: Option<PathBuf>,
    db: Option<PathBuf>,
) -> Result<()> {
    let command = command.unwrap_or_else(|| PinCommand::Add {
        files,
        path: path.unwrap_or_else(|| PathBuf::from(".")),
        db,
    });
    let said = match command {
        PinCommand::Add { files, path, db } => {
            pins::add(&mcp::project_root(&path)?, &files, db.as_deref())?
        }
        PinCommand::Remove { files, path, db } => {
            pins::remove(&mcp::project_root(&path)?, &files, db.as_deref())?
        }
        PinCommand::List { path, db } => pins::list(&mcp::project_root(&path)?, db.as_deref())?,
    };
    print!("{said}");
    Ok(())
}

fn run_screenshot(command: ScreenshotCommand) -> Result<()> {
    let said = match command {
        ScreenshotCommand::Add { image, at, path } => screens::add(&image, &at, &path)?,
        ScreenshotCommand::List { path } => screens::list(&path)?,
        ScreenshotCommand::Remove { id, path } => screens::remove(id, &path)?,
    };
    print!("{said}");
    Ok(())
}

fn run_trail(command: TrailCommand) -> Result<()> {
    match command {
        TrailCommand::Record { path, agent } => {
            // A hook must never stop the agent: say why on standard
            // error, and still end well.
            if let Err(err) = trail::record_from_stdin(path, &agent) {
                eprintln!("und trail record: {err:#}");
            }
            Ok(())
        }
        TrailCommand::Show {
            session,
            path,
            json,
        } => {
            let root = mcp::project_root(&path)?;
            if und_core::trail::Trail::is_turned_off(&root)? {
                if session.is_some() {
                    return Err(und_core::trust::TrailOffReadOnly.into());
                }
                if json {
                    eprintln!("{}", und_core::trust::TRAIL_OFF_READ_ONLY);
                    println!("[]");
                } else {
                    println!("{}", und_core::trust::TRAIL_OFF_READ_ONLY);
                }
                return Ok(());
            }
            let sessions = match trail::open(&root)? {
                Some(trail) => trail.sessions()?,
                None => Vec::new(),
            };
            let Some(wanted) = session else {
                if json {
                    println!(
                        "{}",
                        terminal::json_text(&serde_json::to_string_pretty(&sessions)?)
                    );
                } else {
                    print!("{}", trail::sessions_text(&sessions));
                }
                return Ok(());
            };
            let session = trail::find_session(&sessions, &wanted)?;
            let events = match trail::open(&root)? {
                Some(trail) => trail.events(&session.session)?,
                None => Vec::new(),
            };
            if json {
                println!(
                    "{}",
                    terminal::json_text(&serde_json::to_string_pretty(&events)?)
                );
            } else {
                print!("{}", trail::events_text(session, &events));
            }
            Ok(())
        }
        TrailCommand::Clear { path } => {
            let root = mcp::project_root(&path)?;
            if und_core::trail::Trail::is_turned_off(&root)? {
                return Err(und_core::trust::TrailOffReadOnly.into());
            }
            match und_core::trail::Trail::clear_project(&root)? {
                und_core::trail::ClearTrail::Events(deleted) => {
                    println!("Deleted {deleted} recorded events.");
                }
                und_core::trail::ClearTrail::RemovedBroken => {
                    println!("Deleted the broken agent trail.");
                }
            }
            Ok(())
        }
    }
}

fn run_agents_note(path: Option<PathBuf>, path_flag: Option<PathBuf>, write: bool) -> Result<()> {
    let path = path.or(path_flag).unwrap_or_else(|| PathBuf::from("."));
    let file = agents_note::target(&path);
    let shown = file.display();
    if agents_note::has_note(&file)? {
        println!("{shown} already has the note about und's map.");
        return Ok(());
    }
    if !write {
        println!("This note would be added to the end of {shown}:\n");
        print!("{}", agents_note::note());
        println!("\nTo add it, run the same command with --write.");
        return Ok(());
    }
    match agents_note::write(&file)? {
        agents_note::Outcome::Created => println!("Made {shown} with the note about und's map."),
        agents_note::Outcome::Added => println!("Added the note about und's map to {shown}."),
        agents_note::Outcome::AlreadyThere => {
            println!("{shown} already has the note about und's map.")
        }
    }
    Ok(())
}

fn looks_like_git_ref(arg: &str) -> bool {
    if arg.is_empty()
        || arg.starts_with('-')
        || arg.starts_with('.')
        || arg.starts_with('/')
        || arg.contains('\\')
    {
        return false;
    }
    if arg == "HEAD"
        || arg.starts_with("HEAD~")
        || arg.starts_with("HEAD^")
        || matches!(arg, "main" | "master" | "develop" | "dev")
        || arg.starts_with("origin/")
        || arg.starts_with("upstream/")
        || arg.contains("..")
        || arg.contains('~')
        || arg.contains('^')
    {
        return true;
    }
    // Version tags like `v0.2.1` or `v1.0`.
    if let Some(rest) = arg.strip_prefix('v') {
        if rest.chars().next().is_some_and(|c| c.is_ascii_digit()) && !rest.contains('/') {
            return true;
        }
    }
    // Commit hashes (7 to 40 hex digits).
    (7..=40).contains(&arg.len()) && arg.bytes().all(|b| b.is_ascii_hexdigit())
}

fn is_git_ref_in_cwd(arg: &str) -> bool {
    if arg.is_empty() || arg.starts_with('-') {
        return false;
    }
    std::process::Command::new("git")
        .args([
            "rev-parse",
            "--verify",
            "--quiet",
            &format!("{arg}^{{commit}}"),
        ])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}

fn missing_diff_dir_message(path: &std::path::Path, since: &str) -> String {
    let shown = path.display().to_string();
    if since == "HEAD" && (looks_like_git_ref(&shown) || is_git_ref_in_cwd(&shown)) {
        format!(
            "the folder {shown} does not exist. If `{shown}` is a commit or branch, run `und diff --since {shown}`"
        )
    } else {
        format!("the folder {shown} does not exist")
    }
}

fn run_diff(path: PathBuf, since: &str, db: Option<PathBuf>, as_json: bool) -> Result<()> {
    let root = path
        .canonicalize()
        .with_context(|| missing_diff_dir_message(&path, since))?;
    let impact = impact_of(&root, since, db.as_deref())?;
    if as_json {
        println!(
            "{}",
            terminal::json_text(&serde_json::to_string_pretty(&impact)?)
        );
    } else {
        print!("{}", impact_text(&impact));
    }
    Ok(())
}

/// Scan the project (cheap when little changed) and work out which
/// files still need a description.
fn make_plan(path: PathBuf, db: Option<PathBuf>, budget: Option<usize>) -> Result<(Plan, Store)> {
    let report = scan(&ScanOptions {
        root: path,
        db_path: db,
        force: false,
    })?;
    let store = Store::open(&report.db_path)?;
    answers::note_cached_map(&store);
    let index = GraphIndex::new(store.load_graph()?);
    let hashes = store.file_hashes()?;
    Ok((index.enrich_plan(hashes.keys(), budget), store))
}

fn run_enrich_plan(
    path: PathBuf,
    db: Option<PathBuf>,
    budget: Option<usize>,
    batch: Option<usize>,
    groups: bool,
    as_json: bool,
) -> Result<()> {
    let (plan, _) = make_plan(path, db, budget)?;
    if groups {
        match plan.group_prompt() {
            Some(prompt) => print!("{prompt}"),
            None => println!("Every group of files on the map has a name."),
        }
        return Ok(());
    }
    if let Some(number) = batch {
        let Some(found) = plan.batches.iter().find(|batch| batch.number == number) else {
            let lists = plan.batches.len();
            if lists == 0 {
                bail!("there is no work list {number}. This plan has no work lists.");
            }
            bail!("there is no work list {number}. This plan has {lists}, so use a number from 1 to {lists}.");
        };
        print!("{}", found.prompt());
        return Ok(());
    }
    if as_json {
        println!(
            "{}",
            terminal::json_text(&serde_json::to_string_pretty(&plan)?)
        );
        return Ok(());
    }
    print_plan(&plan);
    Ok(())
}

fn print_plan(plan: &Plan) {
    println!("{} source files:", plan.source_files);
    println!(
        "  {:>5}  described by the comment at the top of the file (free)",
        plan.from_comments
    );
    println!(
        "  {:>5}  described by an AI earlier, and unchanged since",
        plan.from_ai
    );
    println!(
        "  {:>5}  need no description (tests, empty files)",
        plan.skipped
    );
    println!("  {:>5}  still need a description", plan.pending);
    println!(
        "{} groups of files on the map: {} named by an AI, {} without a name",
        plan.groups,
        plan.groups_named,
        plan.group_list.len()
    );
    if plan.pending == 0 {
        println!("\nEvery source file that needs a description has one.");
        print_group_step(plan);
        return;
    }

    let described = plan.pending - plan.left_out;
    let total = plan.input_tokens + plan.output_tokens;
    println!(
        "\nDescribing {described} of the {} files without a description takes {} AI {}, about {total} tokens ({} to read, {} to write).",
        plan.pending,
        plan.batches.len(),
        if plan.batches.len() == 1 { "call" } else { "calls" },
        plan.input_tokens,
        plan.output_tokens
    );
    if plan.left_out > 0 {
        println!(
            "The budget leaves {} files for another time. The most used files come first.",
            plan.left_out
        );
    }
    println!("Nothing has been spent yet.");
    if !plan.batches.is_empty() {
        println!("\nNext: `und enrich-plan --batch 1` prints the first work list for an AI.");
        println!("Its answer goes to `und enrich-apply`.");
    }
    print_group_step(plan);
}

/// What naming the groups costs, and how to start.
fn print_group_step(plan: &Plan) {
    if plan.group_list.is_empty() {
        return;
    }
    println!(
        "\nNaming the {} groups without a name takes 1 AI call, about {} tokens. Nothing has been spent on it yet.",
        plan.group_list.len(),
        plan.group_tokens
    );
    println!(
        "`und enrich-plan --groups` prints its work list. Its answer goes to `und enrich-apply`."
    );
}

fn run_enrich_apply(path: PathBuf, db: Option<PathBuf>, file: Option<PathBuf>) -> Result<()> {
    let answer = match &file {
        Some(file) => std::fs::read_to_string(file)
            .with_context(|| format!("could not read {}", file.display()))?,
        None => {
            use std::io::{IsTerminal, Read};
            if std::io::stdin().is_terminal() {
                bail!("there is no answer to read. Pipe the AI's answer in (`... | und enrich-apply`) or name a file with --file.");
            }
            let mut text = String::new();
            std::io::stdin().read_to_string(&mut text)?;
            text
        }
    };

    let root = path
        .canonicalize()
        .with_context(|| format!("the folder {} does not exist", path.display()))?;
    let mut store = match &db {
        Some(db_path) => {
            if !db_path.exists() {
                bail!(
                    "no map found at {}. Run `und scan` first.",
                    db_path.display()
                );
            }
            Store::open(db_path)?
        }
        None => match Store::open_existing_for_project(&root)? {
            Some(store) => store,
            None => bail!(
                "no map found at {}. Run `und scan` first.",
                Store::default_path(&path).display()
            ),
        },
    };
    answers::note_cached_map(&store);
    let report = enrich::apply(&mut store, &root, &answer)?;
    if report.groups > 0 {
        println!(
            "Stored {} {}.",
            report.groups,
            if report.groups == 1 {
                "group name"
            } else {
                "group names"
            }
        );
    }
    if report.stored > 0
        || (report.tour_steps.is_none() && report.lessons == 0 && report.groups == 0)
    {
        println!(
            "Stored {} {}.",
            report.stored,
            if report.stored == 1 {
                "description"
            } else {
                "descriptions"
            }
        );
    }
    match report.tour_steps {
        Some(0) => {
            println!(
                "Removed the stored tour. und shows the tour it works out from the code again."
            )
        }
        Some(stops) => println!("Stored a tour with {stops} stops."),
        None => {}
    }
    if report.lessons > 0 {
        println!(
            "Stored {} {}.",
            report.lessons,
            if report.lessons == 1 {
                "lesson"
            } else {
                "lessons"
            }
        );
    }
    for (file, reason) in &report.rejected {
        println!("  Not stored: {file} ({reason})");
    }

    let (plan, _) = make_plan(path, db, None)?;
    println!("{} files still need a description.", plan.pending);
    Ok(())
}

fn run_tour(path: PathBuf, db: Option<PathBuf>, as_json: bool) -> Result<()> {
    let report = scan(&ScanOptions {
        root: path,
        db_path: db,
        force: false,
    })?;
    let store = Store::open(&report.db_path)?;
    answers::note_cached_map(&store);
    let index = GraphIndex::new(store.load_graph()?);
    let tour = index.tour(store.meta("tour")?.as_deref());
    if as_json {
        println!(
            "{}",
            terminal::json_text(&serde_json::to_string_pretty(&tour)?)
        );
        return Ok(());
    }
    for (number, step) in tour.steps.iter().enumerate() {
        println!("{}. {}", number + 1, step.title);
        if let Some(node) = &step.node {
            println!("   {node}");
        }
        println!("   {}\n", step.text);
    }
    if !tour.explain.is_empty() {
        println!("Explain it in 30 seconds\n   {}", tour.explain);
    }
    Ok(())
}

/// The project folder's own name, used as the project's name.
fn project_name(root: &std::path::Path) -> String {
    root.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "project".to_string())
}

fn run_rehearse(
    path: PathBuf,
    db: Option<PathBuf>,
    count: usize,
    seed: Option<u64>,
    as_json: bool,
) -> Result<()> {
    if count == 0 {
        bail!("ask for at least 1 question, like `und quiz --count 5`");
    }
    use std::io::{BufRead, IsTerminal, Write};

    let root = path
        .canonicalize()
        .with_context(|| format!("the folder {} does not exist", path.display()))?;
    let report = scan(&ScanOptions {
        root: root.clone(),
        db_path: db,
        force: false,
    })?;
    let store = Store::open(&report.db_path)?;
    answers::note_cached_map(&store);
    let index = GraphIndex::new(store.load_graph()?);
    let seed = seed.unwrap_or_else(|| {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(1)
    });
    let read = |file: &str| {
        if index.has_file(file) {
            std::fs::read_to_string(root.join(file)).ok()
        } else {
            None
        }
    };
    let questions = index.rehearse(count, seed, &read);

    if as_json {
        println!(
            "{}",
            terminal::json_text(&serde_json::to_string_pretty(&questions)?)
        );
        return Ok(());
    }
    if questions.is_empty() {
        bail!("this project has too few links between its functions and files to make questions from. Try a larger project.");
    }

    let letter = |number: usize| (b'a' + number as u8) as char;
    let interactive = std::io::stdin().is_terminal();
    let mut right = 0;
    for (number, question) in questions.iter().enumerate() {
        println!("Question {} of {}", number + 1, questions.len());
        println!("{}", question.prompt);
        for (at, choice) in question.choices.iter().enumerate() {
            println!("  {}) {}", letter(at), choice.label);
        }
        if !interactive {
            println!();
            continue;
        }
        // Ask until the answer is one of the letters on offer.
        let picked = loop {
            print!(
                "Your answer (a to {}): ",
                letter(question.choices.len() - 1)
            );
            std::io::stdout().flush()?;
            let mut line = String::new();
            if std::io::stdin().lock().read_line(&mut line)? == 0 {
                println!();
                return Ok(());
            }
            let typed = line.trim().to_ascii_lowercase();
            match (typed.len(), typed.bytes().next()) {
                (1, Some(byte)) if (byte.wrapping_sub(b'a') as usize) < question.choices.len() => {
                    break (byte - b'a') as usize
                }
                _ => println!(
                    "Type one letter from a to {}.",
                    letter(question.choices.len() - 1)
                ),
            }
        };
        if picked == question.answer {
            right += 1;
            println!("Right. {}\n", question.explanation);
        } else {
            println!(
                "Not quite: it is {}) {}. {}\n",
                letter(question.answer),
                question.choices[question.answer].label,
                question.explanation
            );
        }
    }
    if interactive {
        println!("You got {right} of {} right.", questions.len());
    } else {
        // Not at a keyboard (a pipe): print the answers after the questions.
        println!("Answers");
        for (number, question) in questions.iter().enumerate() {
            println!(
                "  {}. {}) {}",
                number + 1,
                letter(question.answer),
                question.explanation
            );
        }
    }
    Ok(())
}

fn run_export(
    path: PathBuf,
    format: Option<ExportFormat>,
    html: bool,
    out: Option<PathBuf>,
    db: Option<PathBuf>,
) -> Result<()> {
    let format = if html {
        ExportFormat::Html
    } else {
        format.expect("clap requires --format or --html")
    };
    let root = path
        .canonicalize()
        .with_context(|| format!("the folder {} does not exist", path.display()))?;
    let report = scan(&ScanOptions {
        root: root.clone(),
        db_path: db,
        force: false,
    })?;
    let store = Store::open(&report.db_path)?;
    answers::note_cached_map(&store);
    let index = GraphIndex::new(store.load_graph()?);
    let name = project_name(&root);
    // A file in the project folder under the format's own name may have
    // come with the project as a link: it is never written through. A
    // place the person named with --out is theirs, and written as given:
    // they typed the path, so a link there is followed.
    let default_place = out.is_none();
    let write = |file: &PathBuf, text: &str| {
        if default_place {
            und_core::project_file::write(file, text)
        } else {
            std::fs::write(file, text)
                .with_context(|| format!("could not write {}", file.display()))
        }
    };

    match format {
        ExportFormat::Svg => {
            let file = out.unwrap_or_else(|| root.join("und-map.svg"));
            write(&file, &index.svg(&name))?;
            println!("Wrote {}.", file.display());
            // A README can only show a picture that is inside the project,
            // and names it by its place there.
            let inside = file.canonicalize().ok().and_then(|full| {
                full.strip_prefix(&root).ok().map(|part| {
                    part.to_string_lossy()
                        .replace('\\', "/")
                        .replace(' ', "%20")
                })
            });
            match inside {
                Some(place) => {
                    println!("\nTo show it in your README, paste this line into the README.md in your project folder:\n");
                    println!("![Map of {name}]({place})");
                }
                None => {
                    println!("\nTo show it in your README, move it into your project folder first.")
                }
            }
        }
        ExportFormat::Html => {
            let tour = index.tour(store.meta("tour")?.as_deref());
            let story = und_core::explain::project_story_of(&store).ok().flatten();
            let file = out.unwrap_or_else(|| root.join("und-map.html"));
            write(&file, &index.html(&name, &tour, story.as_ref()))?;
            println!(
                "Wrote {} (self-contained interactive map, opens offline in any browser).",
                file.display()
            );
        }
        ExportFormat::Mermaid => {
            let block = format!("```mermaid\n{}```\n", index.mermaid());
            match out {
                Some(file) => {
                    write(&file, &block)?;
                    println!(
                        "Wrote {}. Paste its contents into your README.md and GitHub draws the diagram.",
                        file.display()
                    );
                }
                // Printed alone, so that `und export --format mermaid >> README.md` works.
                None => print!("{block}"),
            }
        }
        ExportFormat::UaJson => {
            let tour = index.tour(store.meta("tour")?.as_deref());
            let graph = index.ua_json(&name, head_commit(&root).as_deref(), &tour);
            let file = out.unwrap_or_else(|| root.join("knowledge-graph.json"));
            write(&file, &serde_json::to_string_pretty(&graph)?)?;
            println!(
                "Wrote {} ({} nodes, {} edges) in the format of Understand-Anything.",
                file.display(),
                graph["nodes"].as_array().map_or(0, Vec::len),
                graph["edges"].as_array().map_or(0, Vec::len)
            );
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn says_when_scan_finds_no_code() {
        let root = std::env::temp_dir().join(format!("und-no-code-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("photo.png"), [0_u8, 1, 2, 3]).unwrap();

        let report = scan(&ScanOptions {
            root: root.clone(),
            db_path: None,
            force: false,
        })
        .unwrap();
        let text = format_report(&report);
        assert!(
            text.contains("und found no code it reads in this folder."),
            "got:\n{text}"
        );
        assert!(
            text.contains("TypeScript, JavaScript, Python, Rust, and Go"),
            "got:\n{text}"
        );
        assert!(!root.join(".und").exists());

        // An empty folder gets the same message and leaves no `.und` folder behind.
        let empty = std::env::temp_dir().join(format!("und-empty-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&empty);
        std::fs::create_dir_all(&empty).unwrap();
        let empty_report = scan(&ScanOptions {
            root: empty.clone(),
            db_path: None,
            force: false,
        })
        .unwrap();
        let empty_text = format_report(&empty_report);
        assert!(empty_text.contains("und found no code it reads in this folder."));
        assert!(empty_text.contains("TypeScript, JavaScript, Python, Rust, and Go"));
        assert!(!empty_text.contains("saved to"));
        assert!(!empty.join(".und").exists());

        let _ = std::fs::remove_dir_all(&root);
        let _ = std::fs::remove_dir_all(&empty);
    }

    #[test]
    fn the_ask_alias_parses_cleanly() {
        let ask_quoted = Cli::try_parse_from(["und", "ask", "how does auth work"]).unwrap();
        match ask_quoted.command {
            Some(Command::Pack { task, .. }) => assert_eq!(task.join(" "), "how does auth work"),
            _ => panic!("expected Command::Pack"),
        }

        let ask_words = Cli::try_parse_from([
            "und", "ask", "how", "does", "auth", "work", "--path", "repo",
        ])
        .unwrap();
        match ask_words.command {
            Some(Command::Pack { task, path, .. }) => {
                assert_eq!(task.join(" "), "how does auth work");
                assert_eq!(path, PathBuf::from("repo"));
            }
            _ => panic!("expected Command::Pack"),
        }

        let bare = Cli::try_parse_from(["und"]).unwrap();
        assert!(bare.command.is_none());
        let help = Cli::command().render_help().to_string();
        assert!(
            help.contains("Start here: `und scan` builds the map."),
            "got:\n{help}"
        );
    }

    #[test]
    fn pin_shorthand_and_subcommands_parse_cleanly() {
        let direct = Cli::try_parse_from(["und", "pin", "src/api.ts"]).unwrap();
        match direct.command {
            Some(Command::Pin {
                command: None,
                files,
                ..
            }) => assert_eq!(files, vec!["src/api.ts"]),
            _ => panic!("expected direct pin shorthand"),
        }

        let direct_multi = Cli::try_parse_from([
            "und",
            "pin",
            "src/api.ts",
            "src/client.ts",
            "--path",
            "repo",
        ])
        .unwrap();
        match direct_multi.command {
            Some(Command::Pin {
                command: None,
                files,
                path,
                ..
            }) => {
                assert_eq!(files, vec!["src/api.ts", "src/client.ts"]);
                assert_eq!(path, Some(PathBuf::from("repo")));
            }
            _ => panic!("expected direct multi-file pin shorthand"),
        }

        let add = Cli::try_parse_from(["und", "pin", "add", "src/api.ts"]).unwrap();
        assert!(matches!(
            add.command,
            Some(Command::Pin {
                command: Some(PinCommand::Add { .. }),
                ..
            })
        ));

        let remove = Cli::try_parse_from(["und", "pin", "remove", "src/api.ts"]).unwrap();
        assert!(matches!(
            remove.command,
            Some(Command::Pin {
                command: Some(PinCommand::Remove { .. }),
                ..
            })
        ));

        let list = Cli::try_parse_from(["und", "pin", "list"]).unwrap();
        assert!(matches!(
            list.command,
            Some(Command::Pin {
                command: Some(PinCommand::List { .. }),
                ..
            })
        ));

        assert!(Cli::try_parse_from(["und", "pin"]).is_err());
    }

    #[test]
    fn diff_missing_dir_suggests_since_for_git_refs() {
        for git_ref in [
            "HEAD~1",
            "HEAD^",
            "main",
            "origin/main",
            "a1b2c3d",
            "v0.2.1",
        ] {
            let msg = missing_diff_dir_message(std::path::Path::new(git_ref), "HEAD");
            assert!(
                msg.contains(&format!("und diff --since {git_ref}")),
                "expected --since hint for {git_ref}, got: {msg}"
            );
        }
        let plain = missing_diff_dir_message(std::path::Path::new("no-such-folder-xyz"), "HEAD");
        assert_eq!(plain, "the folder no-such-folder-xyz does not exist");
    }

    #[test]
    fn scan_report_pluralizes_and_counts_non_code_and_binary_files() {
        let root = std::env::temp_dir().join(format!("und-plural-report-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(
            root.join("one.ts"),
            "export function alpha() { return 1; }\n",
        )
        .unwrap();

        let single = scan(&ScanOptions {
            root: root.clone(),
            db_path: None,
            force: false,
        })
        .unwrap();
        let single_text = format_report(&single);
        assert!(
            single_text.contains("Read 1 file in "),
            "got:\n{single_text}"
        );
        assert!(
            single_text.contains("typescript: 1 file, 1 named piece of code"),
            "got:\n{single_text}"
        );
        assert!(
            single_text.contains("Map: 1 file, 1 named piece of code, "),
            "got:\n{single_text}"
        );
        assert!(!single_text.contains("1 files"), "got:\n{single_text}");
        assert!(
            !single_text.contains("1 named pieces"),
            "got:\n{single_text}"
        );
        assert_eq!(count_noun(1, "link", "links"), "1 link");
        assert_eq!(count_noun(2, "link", "links"), "2 links");

        // Adding a README and a binary `.py` file accounts for non-code files and reports binary skip.
        std::fs::write(root.join("README.md"), "# Demo\n").unwrap();
        std::fs::write(root.join("blob.py"), [0_u8, 1, 2, 0xff]).unwrap();
        let mixed = scan(&ScanOptions {
            root: root.clone(),
            db_path: None,
            force: false,
        })
        .unwrap();
        let mixed_text = format_report(&mixed);
        assert!(
            mixed_text.contains("Read 2 files in ") && mixed_text.contains("1 non-code"),
            "got:\n{mixed_text}"
        );
        assert!(
            mixed_text.contains("und skipped 1 binary file: blob.py (contains NUL byte / binary)"),
            "got:\n{mixed_text}"
        );

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn reports_one_file_and_many_files_left_out_for_size() {
        let root = std::env::temp_dir().join(format!("und-large-report-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("src")).unwrap();
        std::fs::write(root.join("src/a.ts"), "export const a = 1;\n").unwrap();
        std::fs::write(root.join("huge.ts"), vec![b'a'; 1_050_000]).unwrap();

        let one = scan(&ScanOptions {
            root: root.clone(),
            db_path: None,
            force: false,
        })
        .unwrap();
        let one_text = format_report(&one);
        assert!(
            one_text.contains(
                "und left out 1 file over 1 MB: huge.ts (generated code and data dumps are usually this large)"
            ),
            "got:\n{one_text}"
        );
        assert!(!one_text.contains("und found no code it reads in this folder."));

        for extra in ["b.ts", "c.ts", "d.ts", "e.ts"] {
            std::fs::write(root.join(extra), vec![b'a'; 1_050_000]).unwrap();
        }
        let many = scan(&ScanOptions {
            root: root.clone(),
            db_path: None,
            force: false,
        })
        .unwrap();
        let many_text = format_report(&many);
        assert!(
            many_text.contains(
                "und left out 5 files over 1 MB: b.ts, c.ts, d.ts, and 2 more (generated code and data dumps are usually this large)"
            ),
            "got:\n{many_text}"
        );

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn only_large_files_does_not_also_say_no_code_was_found() {
        let root = std::env::temp_dir().join(format!("und-only-large-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("huge.ts"), vec![b'a'; 1_050_000]).unwrap();

        let report = scan(&ScanOptions {
            root: root.clone(),
            db_path: None,
            force: false,
        })
        .unwrap();
        let text = format_report(&report);
        assert!(
            text.contains("und left out 1 file over 1 MB: huge.ts"),
            "got:\n{text}"
        );
        assert!(
            !text.contains("und found no code it reads in this folder."),
            "got:\n{text}"
        );

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn invalid_flag_combinations_are_rejected() {
        for args in [
            vec!["und", "explain", "--feature", "uploading-a-video"],
            vec!["und", "enrich-plan", "--batch", "1", "--json"],
            vec!["und", "enrich-plan", "--groups", "--json"],
        ] {
            assert!(
                Cli::try_parse_from(&args).is_err(),
                "expected parse error for {args:?}"
            );
        }
        assert!(Cli::try_parse_from(["und", "explain", "--task", "--feature", "x"]).is_ok());
        assert!(Cli::try_parse_from(["und", "explain", "--answer", "--feature", "x"]).is_ok());
    }

    #[test]
    fn agents_note_accepts_positional_and_flag_path() {
        let default_cmd = Cli::try_parse_from(["und", "agents-note"]).unwrap();
        assert!(matches!(
            default_cmd.command,
            Some(Command::AgentsNote {
                path: None,
                path_flag: None,
                write: false,
            })
        ));

        let pos = Cli::try_parse_from(["und", "agents-note", "my-repo", "--write"]).unwrap();
        assert!(matches!(
            pos.command,
            Some(Command::AgentsNote {
                path: Some(p),
                path_flag: None,
                write: true,
            }) if p.as_os_str() == "my-repo"
        ));

        let flag = Cli::try_parse_from(["und", "agents-note", "--path", "my-repo"]).unwrap();
        assert!(matches!(
            flag.command,
            Some(Command::AgentsNote {
                path: None,
                path_flag: Some(p),
                write: false,
            }) if p.as_os_str() == "my-repo"
        ));

        assert!(Cli::try_parse_from(["und", "agents-note", "a", "--path", "b"]).is_err());
    }

    #[test]
    fn export_html_format_and_flag_parse_cleanly() {
        let by_format = Cli::try_parse_from(["und", "export", "--format", "html"]).unwrap();
        assert!(matches!(
            by_format.command,
            Some(Command::Export {
                format: Some(ExportFormat::Html),
                html: false,
                ..
            })
        ));

        let by_flag = Cli::try_parse_from(["und", "export", ".", "--html"]).unwrap();
        assert!(matches!(
            by_flag.command,
            Some(Command::Export {
                format: None,
                html: true,
                ..
            })
        ));

        assert!(Cli::try_parse_from(["und", "export"]).is_err());
        assert!(Cli::try_parse_from(["und", "export", "--format", "svg", "--html"]).is_err());
    }
}
