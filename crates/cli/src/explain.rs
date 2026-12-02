//! `und explain`: the project explained by the user's own coding agent,
//! from the terminal. Shows what is stored and what a run would cost,
//! runs the agent (`--run`), or hands out a task and takes its answer
//! back for any AI (`--task`, `--answer`).

use std::io::{BufRead, IsTerminal, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use anyhow::{bail, Context, Result};
use serde_json::json;
use und_core::agents::{self, AgentCommand, Found, KNOWN};
use und_core::explain::{
    estimate, features_task, hand_in, hand_in_text, way_task, Asker, Estimate, Feature, Job,
    JobEvent, Refused, CHANGED_FILES, ESTIMATE_LEAVES_OUT,
};
use und_core::requests::requests_in_store;
use und_core::store::Store;
use und_core::view::GraphIndex;
use und_core::{scan, ScanOptions};

use crate::with_commas;

/// What `und explain` was asked to do.
pub struct Options {
    pub path: PathBuf,
    pub db: Option<PathBuf>,
    pub run: bool,
    pub agent: Option<String>,
    pub command: Option<String>,
    pub yes: bool,
    pub task: bool,
    pub feature: Option<String>,
    pub answer: bool,
    pub file: Option<PathBuf>,
    pub agents: bool,
    pub json: bool,
}

/// The name stored with an answer that was pasted by hand.
const PASTED_BY: &str = "your AI";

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
    show(&root, &db_path, agent.as_ref(), options.json)
}

/// The folders where agents are looked for. `UND_AGENT_DIRS` replaces
/// them, a list like `PATH`: for a person whose agent lives elsewhere,
/// and for tests, which must never find and start a real agent.
fn agent_dirs() -> Vec<PathBuf> {
    match std::env::var_os("UND_AGENT_DIRS") {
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
        let words = split_command(line)?;
        if words.is_empty() {
            bail!("--command is empty. Name the program und should run, with its full path");
        }
        return Ok(Some(AgentCommand::Other(words)));
    }
    if let Some(id) = id {
        if agents::known(id).is_none() {
            bail!(
                "und knows no agent called \"{id}\". It knows {}. Any other agent runs with --command",
                known_list()
            );
        }
    }
    let found = agents::detect_in(&agent_dirs());
    let found = match id {
        Some(id) => {
            let Some(found) = found.into_iter().find(|f| f.agent.id == id) else {
                let name = agents::known(id).map_or(id, |agent| agent.name);
                bail!("{name} was not found on this computer");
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

/// Splits `--command` into words, the way a shell would, but never runs a
/// shell: double or single quotes keep spaces inside a word. On Unix a
/// backslash keeps the next sign as it is; on Windows a backslash is part
/// of a path and stays.
pub fn split_command(line: &str) -> Result<Vec<String>> {
    let mut words = Vec::new();
    let mut word = String::new();
    let mut in_word = false;
    let mut quote: Option<char> = None;
    let mut signs = line.chars();
    while let Some(sign) = signs.next() {
        match (quote, sign) {
            (Some(open), _) if sign == open => quote = None,
            (Some('"'), '\\') if cfg!(unix) => match signs.next() {
                Some(next @ ('"' | '\\' | '$' | '`')) => word.push(next),
                Some(next) => {
                    word.push('\\');
                    word.push(next);
                }
                None => word.push('\\'),
            },
            (Some(_), _) => word.push(sign),
            (None, '"' | '\'') => {
                quote = Some(sign);
                in_word = true;
            }
            (None, '\\') if cfg!(unix) => {
                if let Some(next) = signs.next() {
                    word.push(next);
                }
                in_word = true;
            }
            (None, _) if sign.is_whitespace() => {
                if in_word {
                    words.push(std::mem::take(&mut word));
                    in_word = false;
                }
            }
            (None, _) => {
                word.push(sign);
                in_word = true;
            }
        }
    }
    if quote.is_some() {
        bail!("--command has a quote that is never closed");
    }
    if in_word {
        words.push(word);
    }
    Ok(words)
}

/// `und explain --agents`.
fn print_agents() -> Result<()> {
    let found = agents::detect_in(&agent_dirs());
    for agent in KNOWN {
        match found.iter().find(|f| f.agent.id == agent.id) {
            Some(f) => println!("{} is installed at {}.", described(f), f.path.display()),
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
        Some(version) => format!("{} ({version})", found.agent.name),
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

/// `und explain --answer [--file <path>] [--feature <key>]`.
fn take_answer(root: &Path, db_path: &Path, options: &Options) -> Result<()> {
    let answer = match &options.file {
        Some(file) => std::fs::read_to_string(file)
            .with_context(|| format!("could not read {}", file.display()))?,
        None => {
            if std::io::stdin().is_terminal() {
                bail!("nothing to read. Pipe the AI's answer in (`... | und explain --answer`) or name a file with --file");
            }
            let mut text = String::new();
            std::io::stdin().read_to_string(&mut text)?;
            text
        }
    };
    let agent = options
        .agent
        .as_deref()
        .and_then(agents::known)
        .map_or(PASTED_BY, |agent| agent.name);
    let mut store = Store::open(db_path)?;
    let feature = options.feature.as_deref();
    match hand_in(&mut store, root, &answer, feature, agent) {
        Ok(report) => {
            print!(
                "{}",
                hand_in_text(&store, &report, feature, Asker::CommandLine)?
            );
            Ok(())
        }
        Err(error) => match error.downcast::<Refused>() {
            Ok(refused) => bail!("the answer was refused, and nothing was stored: {refused}"),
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
                "out_of_date": f.stale_files,
            })).collect::<Vec<_>>(),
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
        println!("{}", serde_json::to_string_pretty(&value)?);
        return Ok(());
    }
    print_features(&features);
    println!();
    match agent {
        Some(agent) => println!("A run would use {}.", agent.name()),
        None => println!(
            "No agent that und knows ({}) was found on this computer. Name another one with --command, or use the copy-and-paste way: `und explain --task`.",
            KNOWN.iter().map(|agent| agent.name).collect::<Vec<_>>().join(", ")
        ),
    }
    print_estimate(&estimate, agent);
    println!("Nothing has been spent yet.");
    if agent.is_some() {
        println!("\nNext: `und explain --run` asks once more, then runs it.");
    }
    Ok(())
}

fn print_features(features: &[Feature]) {
    if features.is_empty() {
        println!("Nothing is explained yet.");
        return;
    }
    let agents: Vec<&str> = {
        let mut names: Vec<&str> = features.iter().map(|f| f.agent.as_str()).collect();
        names.dedup();
        names
    };
    println!(
        "{} {} stored, written by {}.",
        features.len(),
        if features.len() == 1 {
            "feature is"
        } else {
            "features are"
        },
        agents.join(" and ")
    );
    for feature in features {
        println!("\n  {}", feature.name);
        println!("    {}", feature.about);
        if feature.body.way.is_empty() {
            println!("    It has no way through its code yet.");
        }
        if feature.is_stale() {
            println!(
                "    It is out of date, because {} changed since.",
                feature.stale_files.join(", ")
            );
        }
    }
}

fn print_estimate(estimate: &Estimate, agent: Option<&AgentCommand>) {
    println!(
        "Explaining the project takes {} calls of the agent, about {} tokens:",
        estimate.calls,
        with_commas(estimate.total)
    );
    println!(
        "  {:>7}  to read the list of functions and requests",
        with_commas(estimate.task_a)
    );
    println!(
        "  {:>7}  to read the code of {} features{}",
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
        bail!(
            "no agent that und knows was found on this computer. Name one with --command \"<program> <arguments>\", or use the copy-and-paste way: `und explain --task`"
        );
    };
    let estimate = estimate_for(root, db_path, Some(&agent))?;
    let name = agent.name();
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

    let cancel = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&cancel);
    let stopping = name.clone();
    // Ctrl-C stops the agent; the job then ends and keeps what it stored.
    // A second Ctrl-C while the agent is stopping does nothing more.
    let _ = ctrlc::set_handler(move || {
        if !flag.swap(true, Ordering::Relaxed) {
            eprintln!("\nStopping {stopping}. What und stored so far stays.");
        }
    });

    println!("Running {name}. Ctrl-C stops it.");
    let job = Job::new(root, options.db.as_deref(), agent, estimate.total);
    let report = job.run(&cancel, |event| match event {
        JobEvent::FeaturesStored(keys) => {
            println!("found {} features: {}", keys.len(), spoken_list(&keys));
        }
        JobEvent::Reading(key) => println!("{}, reading its code", spoken(&key)),
        JobEvent::WayStored(key) => println!("{}, done", spoken(&key)),
        JobEvent::WayFailed(key, reason) => println!("{}, failed: {reason}", spoken(&key)),
        JobEvent::Tokens { .. } | JobEvent::Done(_) | JobEvent::Failed(_) => {}
    })?;

    if let Some(error) = &report.error {
        bail!("{error}. Nothing was stored");
    }
    println!(
        "Stored {} features, {} with their way. {} used about {} tokens{}.",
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
            "No way for {}. `und explain --run` again asks for all of them.",
            spoken_list(&keys)
        );
    }
    if report
        .failed
        .iter()
        .any(|(_, reason)| reason.starts_with(CHANGED_FILES))
    {
        bail!("{CHANGED_FILES}. The ways stored before that stay");
    }
    if report.stopped {
        bail!("you stopped the run. What was stored before that stays");
    }
    Ok(())
}

/// "a, b, or c".
fn or_list(items: &[&str]) -> String {
    match items.split_last() {
        Some((last, [])) => last.to_string(),
        Some((last, rest)) => format!("{}, or {last}", rest.join(", ")),
        None => String::new(),
    }
}

/// A feature's key as words: "uploading-a-video" to "uploading a video".
fn spoken(key: &str) -> String {
    key.replace('-', " ")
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
        assert!(split_command("agent 'open").is_err());
        assert!(split_command("").unwrap().is_empty());
    }

    #[test]
    fn backslashes_follow_the_system() {
        let words = split_command(r#"C:\Tools\agent.exe "C:\My Files\x""#).unwrap();
        if cfg!(windows) {
            assert_eq!(words, [r"C:\Tools\agent.exe", r"C:\My Files\x"]);
        } else {
            assert_eq!(words, [r"C:Toolsagent.exe", r"C:\My Files\x"]);
            assert_eq!(split_command(r"a\ b").unwrap(), ["a b"]);
        }
    }

    #[test]
    fn the_known_list_names_every_known_agent() {
        let list = known_list();
        for agent in KNOWN {
            assert!(list.contains(agent.id), "{list}");
        }
    }
}
