//! `und explain`: the project explained by the user's own coding agent,
//! from the terminal. Shows what is stored and what a run would cost,
//! runs the agent (`--run`), asks it again only about what is out of
//! date (`--update`), or hands out a task and takes its answer
//! back for any AI (`--task`, `--answer`).

use std::io::{BufRead, IsTerminal, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use anyhow::{anyhow, bail, Context, Result};
use serde_json::json;
use und_core::agents::{self, AgentCommand, Found, KNOWN};
use und_core::explain::{
    estimate, features_task, gone_features, hand_in, hand_in_text, map_looks_different,
    strip_controls, update_estimate, way_task, Asker, Estimate, Feature, Job, JobEvent, Refused,
    ANSWER_LIMIT, ESTIMATE_LEAVES_OUT, MAP_LOOKS_DIFFERENT,
};
use und_core::requests::requests_in_store;
use und_core::store::Store;
use und_core::view::GraphIndex;
use und_core::{scan, ScanOptions};

use crate::with_commas;

mod edits;
pub use edits::Edits;

/// What `und explain` was asked to do.
pub struct Options {
    pub path: PathBuf,
    pub db: Option<PathBuf>,
    pub run: bool,
    pub update: bool,
    pub agent: Option<String>,
    pub command: Option<String>,
    pub yes: bool,
    pub task: bool,
    pub feature: Option<String>,
    pub answer: bool,
    pub file: Option<PathBuf>,
    pub agents: bool,
    pub json: bool,
    pub edits: Box<Edits>,
}

/// The name stored with an answer that was pasted by hand.
const PASTED_BY: &str = "an AI you pasted in";

pub fn run(options: Options) -> Result<()> {
    if options.agents {
        return print_agents();
    }
    let root = crate::mcp::project_root(&options.path)?;
    let db_path = scan(&ScanOptions {
        root: root.clone(),
        db_path: options.db.clone(),
        force: false,
    })?
    .db_path;
    let store = Store::open(&db_path)?;
    crate::answers::note_cached_map(&store);
    if !store.is_mine() {
        return Err(store.refusal());
    }
    if store.take_dropped_words()? {
        eprintln!("{}", und_core::trust::DROPPED_WORDS);
    }
    drop(store);
    if options.edits.any() {
        return edits::apply(&db_path, &options.edits);
    }
    if options.task {
        return print_task(&root, &db_path, options.feature.as_deref());
    }
    if options.answer {
        return take_answer(&root, &db_path, &options);
    }
    let agent = choose_agent(options.agent.as_deref(), options.command.as_deref())?;
    if options.run {
        return run_job(&root, &db_path, &options, agent);
    }
    if options.update {
        return update_job(&root, &db_path, &options, agent);
    }
    show(&root, &db_path, agent.as_ref(), options.json)
}

/// The environment variable that replaces the folders where agents are
/// looked for, a list like `PATH`. Not documented for users: tests set it
/// empty, so no test can find and start a real agent. Read only in
/// `agent_dirs`.
const AGENT_DIRS_VARIABLE: &str = "UND_AGENT_DIRS";

/// The folders where agents are looked for.
fn agent_dirs() -> Vec<PathBuf> {
    dirs_from(std::env::var_os(AGENT_DIRS_VARIABLE))
}

/// The folders for a value of `AGENT_DIRS_VARIABLE`: unset means the
/// usual folders, an empty value means none at all, and a folder that is
/// not absolute is dropped, as the runner drops it.
fn dirs_from(value: Option<std::ffi::OsString>) -> Vec<PathBuf> {
    match value {
        Some(dirs) if dirs.is_empty() => Vec::new(),
        Some(dirs) => std::env::split_paths(&dirs)
            .filter(|dir| dir.is_absolute())
            .collect(),
        None => agents::search_dirs(),
    }
}

/// The agent a run would use: `--command`, the known agent `--agent`, or
/// the first known agent found on this computer. `None` when there is
/// none.
fn choose_agent(id: Option<&str>, command: Option<&str>) -> Result<Option<AgentCommand>> {
    if let Some(line) = command {
        // The same rule as the app's agent screen, in und_core.
        let words = match agents::split_command(line) {
            Ok(words) => words,
            Err(agents::SplitError::Empty) => {
                bail!("--command is empty. Name the program und should run, with its full path.")
            }
            Err(error) => bail!("und could not read --command: {error}"),
        };
        if !agents::other_program_found(&words[0]) {
            bail!(
                "und could not find the program {}. Give its full path, or a name that is on your PATH. A relative path is refused.",
                words[0]
            );
        }
        return Ok(Some(AgentCommand::Other(words)));
    }
    if let Some(id) = id {
        if agents::known(id).is_none() {
            bail!(
                "und does not know an agent called \"{id}\". It knows {}. To use any other agent, add --command.",
                known_list()
            );
        }
    }
    let found = agents::detect_in(&agent_dirs());
    let found = match id {
        Some(id) => {
            let Some(found) = found.into_iter().find(|f| f.agent.id == id) else {
                let name = agents::known(id).map_or(id, |agent| agent.name);
                bail!("{name} was not found on this computer. Install it, or run another agent with --command.");
            };
            Some(found)
        }
        None => found.into_iter().next(),
    };
    Ok(found.map(AgentCommand::from))
}

/// "Claude Code and Codex", from `KNOWN`.
fn known_list() -> String {
    let names: Vec<&str> = KNOWN.iter().map(|agent| agent.id).collect();
    match names.split_last() {
        Some((last, [])) => last.to_string(),
        Some((last, rest)) => format!("{} and {last}", rest.join(", ")),
        None => String::new(),
    }
}

/// `und explain --agents`.
fn print_agents() -> Result<()> {
    let found = agents::detect_in(&agent_dirs());
    for agent in KNOWN {
        match found.iter().find(|f| f.agent.id == agent.id) {
            Some(f) => println!(
                "{} is installed at {}.",
                described(f),
                shown(&f.path.display().to_string())
            ),
            None => println!("{} was not found on this computer.", agent.name),
        }
    }
    println!(
        "\nAny other agent runs with --command \"<program> <arguments>\", with the program's full path."
    );
    Ok(())
}

/// "Claude Code 2.1.3", or the name alone when it printed no version.
fn described(found: &Found) -> String {
    match &found.version {
        Some(version) => format!("{} ({})", found.agent.name, shown(version)),
        None => found.agent.name.to_string(),
    }
}

fn open(db_path: &Path) -> Result<(Store, GraphIndex)> {
    let store = Store::open(db_path)?;
    let index = GraphIndex::new(store.load_graph()?);
    Ok((store, index))
}

/// `und explain --task [--feature <key>]`.
fn print_task(root: &Path, db_path: &Path, feature: Option<&str>) -> Result<()> {
    let (store, index) = open(db_path)?;
    let task = match feature {
        Some(key) => way_task(&index, &store, root, key)?,
        None => features_task(&index, &requests_in_store(&index, &store)?, &store)?,
    };
    print!("{}", task.text);
    Ok(())
}

/// At most one byte more than an answer may have: enough for the check
/// to refuse a longer one, without reading a huge file into memory.
fn read_answer(from: impl Read) -> std::io::Result<String> {
    let mut bytes = Vec::new();
    from.take(ANSWER_LIMIT as u64 + 1).read_to_end(&mut bytes)?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

/// `und explain --answer [--file <path>] [--feature <key>]`.
fn take_answer(root: &Path, db_path: &Path, options: &Options) -> Result<()> {
    let answer = match &options.file {
        Some(file) => std::fs::File::open(file)
            .and_then(read_answer)
            .with_context(|| format!("could not read {}", file.display()))?,
        None => {
            if std::io::stdin().is_terminal() {
                bail!("there is no answer to read. Pipe the AI's answer in (`... | und explain --answer`) or name a file with --file.");
            }
            read_answer(std::io::stdin())?
        }
    };
    let agent = match options.agent.as_deref() {
        Some(id) => match agents::known(id) {
            Some(agent) => agent.name,
            None => bail!(
                "und does not know an agent called \"{id}\". It knows {}. To use any other agent, add --command.",
                known_list()
            ),
        },
        None => PASTED_BY,
    };
    let mut store = Store::open(db_path)?;
    let feature = options.feature.as_deref();
    match hand_in(&mut store, root, &answer, feature, agent) {
        Ok(report) => {
            let text = hand_in_text(&store, &report, feature, Asker::CommandLine)?;
            print!("{}", shown_lines(&text));
            Ok(())
        }
        Err(error) => match error.downcast::<Refused>() {
            Ok(refused) => bail!(
                "the answer was refused, and nothing was stored: {}",
                shown(&refused.0)
            ),
            Err(error) => Err(error),
        },
    }
}

/// The estimate for `agent`. Another command's own instructions are not
/// known, so they count as 0.
fn estimate_for(root: &Path, db_path: &Path, agent: Option<&AgentCommand>) -> Result<Estimate> {
    let (store, index) = open(db_path)?;
    let overhead = match agent {
        Some(AgentCommand::Known { agent, .. }) => agent.overhead_tokens,
        _ => 0,
    };
    estimate(&index, &store, root, overhead)
}

/// `und explain [path]`: what is stored, which agent would run, and what
/// a run would cost. Spends nothing.
fn show(root: &Path, db_path: &Path, agent: Option<&AgentCommand>, as_json: bool) -> Result<()> {
    let features = Store::open(db_path)?.features()?;
    let estimate = estimate_for(root, db_path, agent)?;
    if as_json {
        let value = json!({
            "features": features.iter().map(|f| json!({
                "key": f.key,
                "name": f.name,
                "about": f.about,
                "agent": f.agent,
                "stops": f.body.way.len(),
                "hidden": f.hidden,
                "gone": f.gone,
                "out_of_date": f.stale_files,
            })).collect::<Vec<_>>(),
            "edits": edits::facts(db_path)?,
            "agent": agent.map(|agent| json!({
                "name": agent.name(),
                "known": matches!(agent, AgentCommand::Known { .. }),
            })),
            "estimate": {
                "total": estimate.total,
                "calls": estimate.calls,
                "task_a": estimate.task_a,
                "tasks_b": estimate.tasks_b,
                "features": estimate.features,
                "features_assumed": estimate.assumed,
                "answers": estimate.answers,
                "agent": estimate.agent,
                "leaves_out": ESTIMATE_LEAVES_OUT,
            },
        });
        println!(
            "{}",
            crate::terminal::json_text(&serde_json::to_string_pretty(&value)?)
        );
        return Ok(());
    }
    print_features(&features);
    edits::print(db_path)?;
    println!();
    match agent {
        Some(agent) => println!("A run would use {}.", shown(&agent.name())),
        None => println!(
            "No agent that und knows ({}) was found on this computer. Name another one with --command, or copy and paste by hand: `und explain --task`.",
            KNOWN.iter().map(|agent| agent.name).collect::<Vec<_>>().join(", ")
        ),
    }
    print_estimate(&estimate, agent);
    println!("Nothing has been spent yet.");
    if agent.is_some() {
        println!("\nNext: run `und explain --run`. It shows the cost and asks before it spends anything.");
    }
    Ok(())
}

fn print_features(all: &[Feature]) {
    if all.is_empty() {
        println!("Nothing is explained yet.");
        return;
    }
    // A feature the person hid is not listed as shown; one sentence at
    // the end names it.
    let (hidden, features): (Vec<&Feature>, Vec<&Feature>) =
        all.iter().partition(|feature| feature.hidden);
    // So is one whose code is gone from the map; it comes back with it.
    let (gone, features): (Vec<&Feature>, Vec<&Feature>) =
        features.into_iter().partition(|feature| feature.gone);
    if !features.is_empty() {
        // Every name once, in the order of the features.
        let mut agents: Vec<String> = Vec::new();
        for feature in &features {
            let name = shown(&feature.agent);
            if !agents.contains(&name) {
                agents.push(name);
            }
        }
        println!(
            "{} {} shown, written by {}.",
            features.len(),
            if features.len() == 1 {
                "feature is"
            } else {
                "features are"
            },
            agents.join(" and ")
        );
    }
    for feature in &features {
        println!("\n  {}", shown(&feature.name));
        println!("    {}", shown(&feature.about));
        if feature.body.way.is_empty() {
            println!("    It has no walk-through of its code yet.");
        }
        if feature.is_stale() {
            println!(
                "    It is out of date, because {} changed since.",
                shown(&feature.stale_files.join(", "))
            );
        }
    }
    if features.iter().any(|feature| feature.is_stale()) {
        println!("\nRun `und explain --update` to ask again only about these.");
    }
    if !hidden.is_empty() {
        let names: Vec<String> = hidden.iter().map(|f| shown(&f.name)).collect();
        if !features.is_empty() {
            println!();
        }
        println!(
            "You hid {}, so und does not show {}.",
            names.join(", "),
            if hidden.len() == 1 { "it" } else { "them" }
        );
    }
    if !gone.is_empty() {
        let names: Vec<String> = gone.iter().map(|f| shown(&f.name)).collect();
        println!(
            "\nund does not show {}, because {} code is gone from the map.",
            names.join(", "),
            if gone.len() == 1 { "its" } else { "their" }
        );
    }
}

fn print_estimate(estimate: &Estimate, agent: Option<&AgentCommand>) {
    let call_word = if estimate.calls == 1 { "call" } else { "calls" };
    println!(
        "Explaining the project takes {} {call_word} of the agent, about {} tokens:",
        estimate.calls,
        with_commas(estimate.total)
    );
    println!(
        "  {:>7}  to read the list of functions, requests, and key files",
        with_commas(estimate.task_a)
    );
    let way_calls = estimate.calls.saturating_sub(1);
    let batch_note = if way_calls > 0 && way_calls < estimate.features {
        format!(
            " (batched into {} {})",
            way_calls,
            if way_calls == 1 { "call" } else { "calls" }
        )
    } else {
        String::new()
    };
    println!(
        "  {:>7}  to read the code of {} features{}{batch_note}",
        with_commas(estimate.tasks_b),
        estimate.features,
        if estimate.assumed {
            " (a guess, since none are stored yet)"
        } else {
            ""
        }
    );
    println!(
        "  {:>7}  for the agent's answers",
        with_commas(estimate.answers)
    );
    match agent {
        Some(AgentCommand::Known { .. }) => println!(
            "  {:>7}  for the agent's own instructions on each call",
            with_commas(estimate.agent)
        ),
        _ => println!(
            "           and the agent's own instructions, which und does not know for this agent"
        ),
    }
    println!("It does not count {}.", or_list(ESTIMATE_LEAVES_OUT));
}

/// `und explain --run`.
fn run_job(
    root: &Path,
    db_path: &Path,
    options: &Options,
    agent: Option<AgentCommand>,
) -> Result<()> {
    let Some(agent) = agent else {
        bail!("{NO_AGENT}");
    };
    let estimate = estimate_for(root, db_path, Some(&agent))?;
    let name = shown(&agent.name());
    if !options.yes {
        print_estimate(&estimate, Some(&agent));
        print!(
            "Spend about {} tokens with {name}? [y/N] ",
            with_commas(estimate.total)
        );
        std::io::stdout().flush()?;
        let mut line = String::new();
        std::io::stdin().lock().read_line(&mut line)?;
        if !matches!(line.trim(), "y" | "Y" | "yes") {
            println!("Stopped. Nothing was spent.");
            return Ok(());
        }
    }

    let cancel = stop_on_ctrl_c(&name);
    println!("Running {name}. Ctrl+C stops it.");
    let job = Job::new(root, options.db.as_deref(), agent, estimate.total);
    let report = job
        .run(&cancel, |event| match event {
            JobEvent::FeaturesStored(keys) => {
                println!("Found {} features: {}.", keys.len(), spoken_list(&keys));
            }
            JobEvent::Reading(key) => println!("Reading the code of \"{}\".", spoken(&key)),
            JobEvent::WayStored(key) => println!("Done: \"{}\".", spoken(&key)),
            JobEvent::WayFailed(key, reason) => {
                println!("Failed: \"{}\" ({})", spoken(&key), shown(&reason))
            }
            JobEvent::Gone(_)
            | JobEvent::Tokens { .. }
            | JobEvent::Done(_)
            | JobEvent::Failed(_) => {}
        })
        .map_err(|error| anyhow!("{}", shown(&format!("{error:#}"))))?;

    if let Some(error) = &report.error {
        bail!("{}. Nothing was stored", shown(error));
    }
    println!(
        "Stored {} features, {} with a walk-through. {} used about {} tokens{}.",
        report.features.len(),
        report.ways.len(),
        name,
        with_commas(report.used),
        if report.used_exact {
            ""
        } else {
            ", counted by und"
        }
    );
    if !report.failed.is_empty() {
        let keys: Vec<String> = report.failed.iter().map(|(key, _)| key.clone()).collect();
        println!(
            "No walk-through for {}. `und explain --run` again asks for all of them.",
            spoken_list(&keys)
        );
    }
    if report.files_changed {
        bail!("the agent changed files in your project, so und threw its answer away and stopped. What was stored before that stays.");
    }
    if report.stopped {
        bail!("you stopped the run. What was stored before that stays.");
    }
    Ok(())
}

/// The flag Ctrl-C sets to stop the agent named `name`; the job then ends
/// and keeps what it stored. A second Ctrl-C ends und at once, with the
/// code a shell gives a program stopped by Ctrl-C.
fn stop_on_ctrl_c(name: &str) -> Arc<AtomicBool> {
    let cancel = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&cancel);
    let stopping = name.to_string();
    let handler = ctrlc::set_handler(move || {
        if flag.swap(true, Ordering::Relaxed) {
            // The second press ends und at once; the agents and what they
            // started end first, and their task folders go.
            agents::stop_all();
            std::process::exit(130);
        }
        eprintln!("\nStopping {stopping}. What und stored so far stays.");
    });
    if handler.is_err() {
        eprintln!("und could not set up its own Ctrl+C handling, so pressing Ctrl+C ends und at once and the agent may keep running.");
    }
    cancel
}

/// No agent: the error of `--run` and `--update`.
const NO_AGENT: &str = "no agent that und knows was found on this computer. Name one with --command \"<program> <arguments>\", or copy and paste by hand: `und explain --task`.";

/// `und explain --update`: ask again only about the shown features whose
/// files changed. Nothing is deleted and nothing is written here: a
/// feature whose code is gone from the map is named and left out, and
/// only the job (which holds the project's lock) stores anything.
fn update_job(
    root: &Path,
    db_path: &Path,
    options: &Options,
    agent: Option<AgentCommand>,
) -> Result<()> {
    let (store, index) = open(db_path)?;
    let features = store.features()?;
    if features.is_empty() {
        println!("Nothing is explained yet, so nothing is out of date. `und explain --run` explains the project.");
        return Ok(());
    }
    if map_looks_different(&store)? {
        println!("{MAP_LOOKS_DIFFERENT}.");
        return Ok(());
    }
    // Known from the map alone, so said first: no agent, no tokens.
    let gone = gone_features(&store)?;
    for feature in features.iter().filter(|f| gone.contains(&f.key)) {
        println!(
            "und does not show {}, because its code is gone from the map.",
            shown(&feature.name)
        );
    }
    let stale: Vec<&Feature> = features
        .iter()
        .filter(|f| f.is_stale() && !f.hidden && !f.gone)
        .collect();
    if stale.is_empty() {
        if gone.is_empty() {
            println!("Nothing is out of date.");
        }
        return Ok(());
    }
    let Some(agent) = agent else {
        bail!("{NO_AGENT}");
    };
    let overhead = match &agent {
        AgentCommand::Known { agent, .. } => agent.overhead_tokens,
        _ => 0,
    };
    let keys: Vec<String> = stale.iter().map(|f| f.key.clone()).collect();
    let estimate = update_estimate(&index, &store, root, &keys, overhead)?;
    drop(store);
    let name = shown(&agent.name());
    for feature in &stale {
        println!(
            "{} is out of date, because {} changed.",
            shown(&feature.name),
            shown(&feature.stale_files.join(", "))
        );
    }
    if !options.yes {
        print_update_estimate(&estimate, &agent);
        print!(
            "Spend about {} tokens with {name}? [y/N] ",
            with_commas(estimate.total)
        );
        std::io::stdout().flush()?;
        let mut line = String::new();
        std::io::stdin().lock().read_line(&mut line)?;
        if !matches!(line.trim(), "y" | "Y" | "yes") {
            println!("Stopped. Nothing was spent.");
            return Ok(());
        }
    }

    let cancel = stop_on_ctrl_c(&name);
    println!("Running {name}. Ctrl+C stops it.");
    let job = Job::update(root, options.db.as_deref(), agent, keys, estimate.total);
    let report = job
        .run(&cancel, |event| match event {
            JobEvent::Reading(key) => println!("Reading the code of \"{}\".", spoken(&key)),
            JobEvent::WayStored(key) => println!("Updated \"{}\".", spoken(&key)),
            JobEvent::WayFailed(key, reason) => {
                println!("Failed: \"{}\" ({})", spoken(&key), shown(&reason))
            }
            // Already said above, before the question.
            JobEvent::Gone(_)
            | JobEvent::FeaturesStored(_)
            | JobEvent::Tokens { .. }
            | JobEvent::Done(_)
            | JobEvent::Failed(_) => {}
        })
        .map_err(|error| anyhow!("{}", shown(&format!("{error:#}"))))?;

    if let Some(error) = &report.error {
        bail!("{}. Nothing was stored", shown(error));
    }
    println!(
        "Updated {} of {} features. {} used about {} tokens{}.",
        report.ways.len(),
        report.features.len(),
        name,
        with_commas(report.used),
        if report.used_exact {
            ""
        } else {
            ", counted by und"
        }
    );
    if report.files_changed {
        bail!("the agent changed files in your project, so und threw its answer away and stopped. What was stored before that stays.");
    }
    if report.stopped {
        bail!("you stopped the run. What was stored before that stays.");
    }
    Ok(())
}

fn print_update_estimate(estimate: &Estimate, agent: &AgentCommand) {
    println!(
        "Updating them takes {} calls of the agent, about {} tokens:",
        estimate.calls,
        with_commas(estimate.total)
    );
    println!(
        "  {:>7}  to read the code of {} features",
        with_commas(estimate.tasks_b),
        estimate.features
    );
    println!(
        "  {:>7}  for the agent's answers",
        with_commas(estimate.answers)
    );
    match agent {
        AgentCommand::Known { .. } => println!(
            "  {:>7}  for the agent's own instructions on each call",
            with_commas(estimate.agent)
        ),
        _ => println!(
            "           and the agent's own instructions, which und does not know for this agent"
        ),
    }
    println!("It does not count {}.", or_list(ESTIMATE_LEAVES_OUT));
}

/// "a, b, or c".
fn or_list(items: &[&str]) -> String {
    match items.split_last() {
        Some((last, [])) => last.to_string(),
        Some((last, rest)) => format!("{}, or {last}", rest.join(", ")),
        None => String::new(),
    }
}

/// Text from the agent, the project or the map, made safe to print on
/// one line: no terminal escape codes or other control signs. A `.und`
/// folder can come with a cloned project, so stored text is not trusted
/// either. Every print of such text in this file goes through here.
pub(crate) fn shown(text: &str) -> String {
    strip_controls(text).replace('\n', " ")
}

/// The same for a text of several lines, which keeps its line breaks.
fn shown_lines(text: &str) -> String {
    strip_controls(text)
}

/// A feature's key as words: "uploading-a-video" to "uploading a video".
fn spoken(key: &str) -> String {
    shown(key).replace('-', " ")
}

fn spoken_list(keys: &[String]) -> String {
    keys.iter()
        .map(|key| spoken(key))
        .collect::<Vec<_>>()
        .join(", ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_command_is_split_into_words_without_a_shell() {
        use agents::{split_command, SplitError};
        assert_eq!(
            split_command("/usr/bin/my-agent --mode 'read only' -p \"a b\"").unwrap(),
            ["/usr/bin/my-agent", "--mode", "read only", "-p", "a b"]
        );
        assert_eq!(split_command("  a   b ").unwrap(), ["a", "b"]);
        assert_eq!(split_command("a '' b").unwrap(), ["a", "", "b"]);
        // Shell signs are only letters: nothing is piped or chained.
        assert_eq!(
            split_command("agent ; rm -rf x | y $(z)").unwrap(),
            ["agent", ";", "rm", "-rf", "x", "|", "y", "$(z)"]
        );
        assert_eq!(split_command("agent 'open"), Err(SplitError::OpenQuote));
        assert_eq!(split_command("   "), Err(SplitError::Empty));
    }

    /// The rules themselves are tested in und_core; here only that
    /// `--command` gets the rule of the system it runs on.
    #[test]
    fn the_command_line_splits_by_the_rule_of_this_system() {
        let words = agents::split_command(r"C:\Tools\agent.exe -p").unwrap();
        let expected = if cfg!(windows) {
            r"C:\Tools\agent.exe"
        } else {
            "C:Toolsagent.exe"
        };
        assert_eq!(words, [expected, "-p"]);
    }

    #[test]
    fn agent_dirs_keep_only_absolute_folders_and_empty_means_none() {
        assert!(dirs_from(Some("".into())).is_empty());
        let here = std::env::current_dir().unwrap();
        let joined = std::env::join_paths([
            here.clone(),
            PathBuf::from("relative/bin"),
            PathBuf::from("."),
        ])
        .unwrap();
        assert_eq!(dirs_from(Some(joined)), [here]);
        assert_eq!(dirs_from(None), agents::search_dirs());
    }

    #[test]
    fn the_agent_dirs_variable_is_read_in_one_place() {
        // Every source file of the command line and of und_core: the
        // variable's name appears once, in `AGENT_DIRS_VARIABLE`, and
        // that constant is read once, in `agent_dirs`.
        let name = concat!("\"UND_AGENT", "_DIRS\"");
        let constant = concat!("AGENT_DIRS", "_VARIABLE)");
        let mut names = 0;
        let mut reads = 0;
        let crates = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        for folder in ["cli/src", "core/src", "app-gpui/src"] {
            let mut stack = vec![crates.join(folder)];
            while let Some(dir) = stack.pop() {
                for entry in std::fs::read_dir(&dir).unwrap() {
                    let path = entry.unwrap().path();
                    if path.is_dir() {
                        stack.push(path);
                    } else if path.extension().is_some_and(|e| e == "rs") {
                        let text = std::fs::read_to_string(&path).unwrap();
                        names += text.matches(name).count();
                        reads += text.matches(constant).count();
                    }
                }
            }
        }
        assert_eq!((names, reads), (1, 1));
    }

    #[test]
    fn the_known_list_names_every_known_agent() {
        let list = known_list();
        for agent in KNOWN {
            assert!(list.contains(agent.id), "{list}");
        }
    }
}
