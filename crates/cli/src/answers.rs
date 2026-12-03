//! The answers to questions about a project's map, as text. The `und`
//! commands print them, and `und mcp` sends them to a coding agent, so
//! both always say the same thing.

use std::path::Path;

use anyhow::{bail, Result};
use clap::ValueEnum;
use und_core::impact::{changed_paths, changes_since, ChangeStatus, Impact, Symbol};
use und_core::model::Node;
use und_core::pack::{Pack, PackOptions};
use und_core::pins::Pins;
use und_core::store::{EdgeRow, Store};
use und_core::view::GraphIndex;
use und_core::{scan, ScanOptions, ScanReport};

use crate::terminal::name as shown_name;

/// Adds one line of text to `out`, like `println!` does on the screen.
macro_rules! say {
    ($out:expr) => {
        $out.push('\n')
    };
    ($out:expr, $($arg:tt)*) => {{
        $out.push_str(&format!($($arg)*));
        $out.push('\n');
    }};
}

#[derive(Clone, Copy, ValueEnum)]
pub enum QueryKind {
    /// Where is this defined?
    Def,
    /// Who calls this?
    Callers,
    /// What does this call?
    Callees,
    /// Which files does this file import?
    Imports,
    /// Which files import this file?
    Importers,
    /// Everything the map knows about it, in one answer.
    About,
}

/// Scans the project, so the map matches its files as they are now.
/// The scan only reads files again that changed since the last one.
pub fn rescan(root: &Path, db: Option<&Path>) -> Result<ScanReport> {
    scan(&ScanOptions {
        root: root.to_path_buf(),
        db_path: db.map(Path::to_path_buf),
        force: false,
    })
}

/// `query_text`, and when nothing is called `name`, up to three names
/// on the map that hold it, so `create` leads to `createScan`.
pub fn query_answer(what: QueryKind, store: &Store, name: &str) -> Result<String> {
    query_text(what, store, name).map_err(|error| {
        let holding = store.names_holding(name, 3).unwrap_or_default();
        if holding.is_empty() || store.find_nodes(name).is_ok_and(|nodes| !nodes.is_empty()) {
            return error;
        }
        let names: Vec<String> = holding
            .iter()
            .map(|id| format!("`{}`", id.replace(['\n', '\r', '\t'], " ")))
            .collect();
        let names = match names.split_last() {
            Some((last, [])) => last.clone(),
            Some((last, rest)) => format!("{} or {last}", rest.join(", ")),
            None => String::new(),
        };
        anyhow::anyhow!("{error}. Did you mean {names}?")
    })
}

/// Answers one question about `name` from the map in `store`.
pub fn query_text(what: QueryKind, store: &Store, name: &str) -> Result<String> {
    let nodes = store.find_nodes(name)?;
    if nodes.is_empty() {
        bail!(
            "nothing on the map is called `{}`",
            shown_name(&und_core::manifest::shorten(name, 120))
        );
    }
    if matches!(what, QueryKind::About) {
        return about_text(store, &nodes);
    }
    let mut out = String::new();
    for node in &nodes {
        let text = match what {
            QueryKind::Def => format!("{}\n", describe(node)),
            QueryKind::Callers => {
                edges_text(&store.edges_into(&node.id, "calls")?, node, true, "callers")
            }
            QueryKind::Callees => edges_text(
                &store.edges_out_of(&node.id, "calls")?,
                node,
                false,
                "calls",
            ),
            QueryKind::Imports => edges_text(
                &store.edges_out_of(&node.id, "imports")?,
                node,
                false,
                "imports",
            ),
            QueryKind::Importers => edges_text(
                &store.edges_into(&node.id, "imports")?,
                node,
                true,
                "importers",
            ),
            QueryKind::About => String::new(),
        };
        out.push_str(&text);
    }
    Ok(out)
}

/// What changed since the commit `since`, and what else uses it.
/// Asks git first: without a commit to compare with there is nothing to do.
/// Then scans, so the map matches the files as they are right now.
pub fn impact_of(root: &Path, since: &str, db: Option<&Path>) -> Result<Impact> {
    let changes = changes_since(root, since)?;
    let report = rescan(root, db)?;
    let index = GraphIndex::new(Store::open(&report.db_path)?.load_graph()?);
    Ok(index.impact(since, &changes))
}

/// The files and functions that matter for a task given in plain words,
/// best first. Scans first, so the map matches the files as they are.
pub fn pack_of(root: &Path, task: &str, db: Option<&Path>) -> Result<Pack> {
    let report = rescan(root, db)?;
    let index = GraphIndex::new(Store::open(&report.db_path)?.load_graph()?);
    // Without git, or before the first commit, no file counts as changed.
    let changed = changed_paths(root);
    // A pins file that cannot be read must not stop the answer.
    let options = PackOptions {
        pinned: Pins::load(root).map(|pins| pins.list()).unwrap_or_default(),
        ..PackOptions::default()
    };
    Ok(index.pack(task, &changed, &options))
}

/// About how many characters one token of an AI model holds. A size
/// limit in tokens is turned into characters with it.
const CHARS_PER_TOKEN: usize = 4;

/// The most characters of the person's or agent's own words that an
/// answer quotes back. An agent can send a task of megabytes; its answer
/// must not repeat them.
const ECHO_LIMIT: usize = 120;

/// The words of the task that nothing matched, quoted: each cut short,
/// and at most eight of them.
fn missing_words(unmatched: &[String]) -> String {
    const SHOWN: usize = 8;
    let mut quoted: Vec<String> = unmatched
        .iter()
        .take(SHOWN)
        .map(|word| format!("\"{}\"", und_core::manifest::shorten(word, 40)))
        .collect();
    if unmatched.len() > SHOWN {
        quoted.push(format!("{} more words", unmatched.len() - SHOWN));
    }
    quoted.join(", ")
}

/// The answer of `pack` as text, cut so it stays near `max_tokens`.
/// The first file is always shown.
pub fn pack_text(pack: &Pack, max_tokens: usize) -> String {
    let mut out = String::new();
    if pack.words.is_empty() && pack.files.is_empty() {
        say!(
            out,
            "This task has no words to search for. Name what the work is about, for example \"fix the login redirect\"."
        );
        return out;
    }
    let missing = missing_words(&pack.unmatched);
    if pack.files.is_empty() {
        say!(
            out,
            "Nothing on the map matches this task. No name, path or comment contains {missing}."
        );
        say!(
            out,
            "Try the name of a function, class or file, or other words for the same thing."
        );
        return out;
    }
    let heading = if pack.words.is_empty() {
        "This task has no words to search for. The files pinned as starting points, and what they link to:"
            .to_string()
    } else {
        format!(
            "For \"{}\", most relevant first:",
            und_core::manifest::shorten(&pack.task, ECHO_LIMIT)
        )
    };
    pack_list_text(pack, &heading, max_tokens)
}

/// The files of `pack` under the line `heading`, as many as fit into
/// `max_tokens`, and the closing lines.
pub fn pack_list_text(pack: &Pack, heading: &str, max_tokens: usize) -> String {
    let mut out = String::new();
    say!(out, "{heading}");
    let missing = missing_words(&pack.unmatched);
    // Room for the closing lines.
    let limit = max_tokens
        .saturating_mul(CHARS_PER_TOKEN)
        .saturating_sub(300);
    let mut shown = 0;
    for (number, file) in pack.files.iter().enumerate() {
        let mut entry = String::new();
        let lines = file
            .lines
            .map(|n| format!("  ({n} lines)"))
            .unwrap_or_default();
        say!(entry, "\n{}. {}{lines}", number + 1, shown_name(&file.path));
        if let Some(text) = &file.description {
            say!(entry, "   what it is: {}", one_line(text));
        }
        say!(entry, "   why: {}", file.reasons.join("; "));
        for symbol in &file.symbols {
            let location = match (symbol.start_line, symbol.end_line) {
                (Some(start), Some(end)) => format!("{}:{start}-{end}", shown_name(&file.path)),
                _ => shown_name(&file.path).into_owned(),
            };
            let what = symbol
                .signature
                .clone()
                .map(|signature| shown_name(&signature).into_owned())
                .unwrap_or_else(|| format!("{} {}", symbol.kind, shown_name(&symbol.name)));
            say!(entry, "   {location}  {what}");
        }
        if shown > 0 && out.len() + entry.len() > limit {
            break;
        }
        out.push_str(&entry);
        shown += 1;
    }
    say!(out);
    let hidden = pack.files.len() - shown + pack.left_out;
    if hidden > 0 {
        say!(
            out,
            "{} more match less well and were left out to keep this short.",
            files(hidden)
        );
    }
    if !pack.unmatched.is_empty() {
        say!(out, "No name, path or comment contains {missing}.");
    }
    say!(
        out,
        "A link marked `likely` was matched by name only. Ask `about` a name for everything the map knows about it."
    );
    out
}

/// One answer with everything the graph knows about `name`. Made for an
/// AI that answers questions: it reads this instead of the code.
pub fn about_text(store: &Store, nodes: &[Node]) -> Result<String> {
    let mut out = String::new();
    const SHOWN: usize = 5;
    const LINKS: usize = 15;
    let index = GraphIndex::new(store.load_graph()?);
    for node in nodes.iter().take(SHOWN) {
        let Some(detail) = index.node_detail(&node.id) else {
            continue;
        };
        say!(out, "{}", describe(&detail.node));
        if let Some(layer) = detail.layer {
            say!(out, "  part: {layer}");
        }
        if let Some(text) = detail.node.doc.as_ref().or(detail.node.summary.as_ref()) {
            say!(out, "  description: {}", one_line(text));
        }
        // A function or class: say what its file is for, too.
        if let Some(file) = detail
            .node
            .path
            .as_ref()
            .filter(|path| **path != detail.node.id)
        {
            let about_file = index
                .node_detail(file)
                .and_then(|d| d.node.doc.or(d.node.summary));
            if let Some(text) = about_file {
                say!(out, "  its file: {}", one_line(&text));
            }
        }
        for (title, links) in [("uses", &detail.uses), ("used by", &detail.used_by)] {
            say!(out, "  {title} ({}):", links.len());
            for link in links.iter().take(LINKS) {
                let guess = if link.confidence == "inferred" {
                    ", likely"
                } else {
                    ""
                };
                say!(
                    out,
                    "    {}  [{}{guess}]",
                    shown_name(&link.id),
                    link.edge_kind
                );
            }
            if links.len() > LINKS {
                say!(out, "    and {} more", links.len() - LINKS);
            }
        }
        say!(out);
    }
    if nodes.len() > SHOWN {
        say!(
            out,
            "{} more things have this name. Use a full id to pick one.",
            nodes.len() - SHOWN
        );
    }
    Ok(out)
}

/// `a, b, c and 4 more`
fn names(symbols: &[Symbol]) -> String {
    const SHOWN: usize = 6;
    let mut text = symbols
        .iter()
        .take(SHOWN)
        .map(|s| shown_name(&s.name))
        .collect::<Vec<_>>()
        .join(", ");
    if symbols.len() > SHOWN {
        text.push_str(&format!(" and {} more", symbols.len() - SHOWN));
    }
    text
}

fn files(n: usize) -> String {
    format!("{n} {}", if n == 1 { "file" } else { "files" })
}

pub fn impact_text(impact: &Impact) -> String {
    let mut out = String::new();
    if impact.changed.is_empty() {
        say!(out, "Nothing differs from {}.", impact.since);
        return out;
    }
    say!(
        out,
        "Compared with {}: {} changed, {} other {} what changed.",
        impact.since,
        files(impact.changed.len()),
        impact.affected.len(),
        if impact.affected.len() == 1 {
            "file uses"
        } else {
            "files use"
        }
    );

    say!(out, "\nChanged files");
    for file in &impact.changed {
        let status = match file.status {
            ChangeStatus::Added => "new",
            ChangeStatus::Modified => "edited",
            ChangeStatus::Deleted => "deleted",
            ChangeStatus::Renamed => "renamed",
        };
        let off_map = !file.in_map && file.status != ChangeStatus::Deleted;
        say!(
            out,
            "  {status:<8} {}{}",
            shown_name(&file.path),
            if off_map { "  (not on the map)" } else { "" }
        );
        if file.status != ChangeStatus::Added && !file.symbols.is_empty() {
            say!(out, "             changed: {}", names(&file.symbols));
        }
    }

    if !impact.affected.is_empty() {
        say!(out, "\nFiles that use what changed");
        for file in &impact.affected {
            say!(out, "  {}", shown_name(&file.path));
            if !file.uses.is_empty() {
                let who = if file.symbols.is_empty() {
                    "it".to_string()
                } else {
                    names(&file.symbols)
                };
                let verb = if file.symbols.len() > 1 {
                    "use"
                } else {
                    "uses"
                };
                say!(out, "      {who} {verb} {}", names(&file.uses));
            } else if !file.imports.is_empty() {
                say!(
                    out,
                    "      imports {}",
                    file.imports
                        .iter()
                        .map(|path| shown_name(path))
                        .collect::<Vec<_>>()
                        .join(", ")
                );
            }
        }
    }

    if !impact.tests.is_empty() {
        say!(out, "\nTests to run");
        for test in &impact.tests {
            say!(out, "  {}", shown_name(test));
        }
    }
    out
}

/// Text from the project's own doc comments, on one line: its line
/// breaks become spaces, and other hidden signs are shown.
fn one_line(text: &str) -> String {
    shown_name(&text.split_whitespace().collect::<Vec<_>>().join(" ")).into_owned()
}

/// `function  src/math.ts:1-3  src/math.ts#add  function add(a, b)`
pub fn describe(node: &Node) -> String {
    let kind = node.subkind.as_deref().unwrap_or(node.kind.as_str());
    let location = match (&node.path, node.start_line, node.end_line) {
        (Some(path), Some(start), Some(end)) => format!("{}:{start}-{end}", shown_name(path)),
        (Some(path), _, _) => shown_name(path).into_owned(),
        _ => shown_name(&node.id).into_owned(),
    };
    let signature = shown_name(node.signature.as_deref().unwrap_or(""));
    format!(
        "{kind:<10} {location:<40} {}  {signature}",
        shown_name(&node.id)
    )
}

/// The links of `node`, one per line. `what` names them in the first
/// line: "callers", "calls", "imports" or "importers".
pub fn edges_text(edges: &[EdgeRow], node: &Node, incoming: bool, what: &str) -> String {
    let mut out = String::new();
    say!(out, "{} ({} {what}):", shown_name(&node.id), edges.len());
    for edge in edges {
        let other = if incoming { &edge.src } else { &edge.dst };
        let line = edge.line.map(|l| format!(", line {l}")).unwrap_or_default();
        // The map stores `inferred`; people read the word `likely`.
        let confidence = match edge.confidence.as_str() {
            "inferred" => "likely",
            word => word,
        };
        say!(out, "  {}  [{confidence}{line}]", shown_name(other));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn about_a_piece_of_data_says_who_reads_and_writes_it() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/webapp");
        let db = std::env::temp_dir().join(format!("und-answers-data-{}.db", std::process::id()));
        let report = scan(&ScanOptions {
            root,
            db_path: Some(db.clone()),
            force: true,
        })
        .unwrap();
        let text = query_text(
            QueryKind::About,
            &Store::open(&report.db_path).unwrap(),
            "SCANS",
        )
        .unwrap();
        let _ = std::fs::remove_file(&db);
        let file = "backend/app/api/scans.py";
        assert!(
            text.starts_with(&format!("data       {file}:6-6")),
            "{text}"
        );
        assert!(text.contains("SCANS: dict[str, bytes] = {}"), "{text}");
        for line in [
            "used by (5):",
            "create_scan  [reads]",
            "create_scan  [writes]",
            "get_scan  [reads]",
            "list_scans  [reads]",
            "upload_video  [writes]",
        ] {
            assert!(text.contains(line), "{line} is missing from:\n{text}");
        }
    }

    #[test]
    fn pack_text_handles_a_huge_token_limit_without_overflow() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/typescript");
        let db = std::env::temp_dir().join(format!(
            "und-answers-pack-overflow-{}.db",
            std::process::id()
        ));
        let pack = pack_of(&root, "the store keeps a circle", Some(&db)).unwrap();
        let _ = std::fs::remove_file(&db);
        assert!(pack.files.len() >= 2);
        for limit in [usize::MAX, 5_000_000_000_000_000_000_u64 as usize] {
            let text = pack_text(&pack, limit);
            assert!(text.contains("\n1. src/store.ts"), "{text}");
            assert!(text.contains("\n2. "), "{text}");
            assert!(!text.contains("left out to keep this short"), "{text}");
        }
    }
}
