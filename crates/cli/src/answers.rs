//! The answers to questions about a project's map, as text. The `und`
//! commands print them, and `und mcp` sends them to a coding agent, so
//! both always say the same thing.

use std::path::Path;

use anyhow::{bail, Result};
use clap::ValueEnum;
use und_core::impact::{changes_since, ChangeStatus, Impact, Symbol};
use und_core::model::Node;
use und_core::store::{EdgeRow, Store};
use und_core::view::GraphIndex;
use und_core::{scan, ScanOptions, ScanReport};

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
    /// Everything known about it in one answer: what it is, its
    /// description, what it uses and what uses it.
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

/// Answers one question about `name` from the map in `store`.
pub fn query_text(what: QueryKind, store: &Store, name: &str) -> Result<String> {
    let nodes = store.find_nodes(name)?;
    if nodes.is_empty() {
        bail!("nothing in the graph is called `{name}`");
    }
    if matches!(what, QueryKind::About) {
        return about_text(store, &nodes);
    }
    let mut out = String::new();
    for node in &nodes {
        let text = match what {
            QueryKind::Def => format!("{}\n", describe(node)),
            QueryKind::Callers => edges_text(&store.edges_into(&node.id, "calls")?, node, true),
            QueryKind::Callees => edges_text(&store.edges_out_of(&node.id, "calls")?, node, false),
            QueryKind::Imports => {
                edges_text(&store.edges_out_of(&node.id, "imports")?, node, false)
            }
            QueryKind::Importers => edges_text(&store.edges_into(&node.id, "imports")?, node, true),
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
            say!(out, "  description: {text}");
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
                say!(out, "  its file: {text}");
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
                say!(out, "    {}  [{}{guess}]", link.id, link.edge_kind);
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
        .map(|s| s.name.as_str())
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
            file.path,
            if off_map { "  (not on the map)" } else { "" }
        );
        if file.status != ChangeStatus::Added && !file.symbols.is_empty() {
            say!(out, "             changed: {}", names(&file.symbols));
        }
    }

    if !impact.affected.is_empty() {
        say!(out, "\nFiles that use what changed");
        for file in &impact.affected {
            say!(out, "  {}", file.path);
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
                say!(out, "      imports {}", file.imports.join(", "));
            }
        }
    }

    if !impact.tests.is_empty() {
        say!(out, "\nTests to run");
        for test in &impact.tests {
            say!(out, "  {test}");
        }
    }
    out
}

/// `function  src/math.ts:1-3  src/math.ts#add  function add(a, b)`
pub fn describe(node: &Node) -> String {
    let kind = node.subkind.as_deref().unwrap_or(node.kind.as_str());
    let location = match (&node.path, node.start_line, node.end_line) {
        (Some(path), Some(start), Some(end)) => format!("{path}:{start}-{end}"),
        (Some(path), _, _) => path.clone(),
        _ => node.id.clone(),
    };
    let signature = node.signature.as_deref().unwrap_or("");
    format!("{kind:<10} {location:<40} {}  {signature}", node.id)
}

pub fn edges_text(edges: &[EdgeRow], node: &Node, incoming: bool) -> String {
    let mut out = String::new();
    say!(
        out,
        "{} ({} {}):",
        node.id,
        edges.len(),
        if incoming { "incoming" } else { "outgoing" }
    );
    for edge in edges {
        let other = if incoming { &edge.src } else { &edge.dst };
        let line = edge.line.map(|l| format!(" line {l}")).unwrap_or_default();
        say!(out, "  {other}  [{}{line}]", edge.confidence);
    }
    out
}
