//! The answers to questions about a project's map, as text. The `und`
//! commands print them, and `und mcp` sends them to a coding agent, so
//! both always say the same thing.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use anyhow::{bail, Result};
use clap::ValueEnum;
use und_core::impact::{changed_paths, changes_since, ChangeStatus, Impact, Symbol};
use und_core::model::{Confidence, Node, NodeKind};
use und_core::pack::{Pack, PackOptions};
use und_core::pins::Pins;
use und_core::store::{EdgeRow, Store};
use und_core::view::{GraphIndex, Neighbor};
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
    #[value(alias = "find-definition", alias = "find_definition")]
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

/// Prints the one-time notice to standard error when `store` lives in und's
/// private cache folder because the project's `.und` folder is read-only.
pub fn note_cached_map(store: &Store) {
    if store.take_cache_notice().unwrap_or(false) {
        eprintln!("{}", und_core::trust::CACHED_MAP_NOTICE);
    }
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
/// on the map that hold it (or closely match it on a typo), so `create`
/// leads to `createScan` and `steady_sze` leads to `steady_size`.
pub fn query_answer(what: QueryKind, store: &Store, name: &str) -> Result<String> {
    query_text(what, store, name).map_err(|error| {
        if store.find_nodes(name).is_ok_and(|nodes| !nodes.is_empty()) {
            return error;
        }
        let mut suggestions = store.names_holding(name, 3).unwrap_or_default();
        if suggestions.is_empty() {
            suggestions = fuzzy_suggestions(store, name, 3);
        }
        if suggestions.is_empty() {
            return error;
        }
        let names: Vec<String> = suggestions
            .iter()
            .map(|id| format!("`{}`", shown_name(id)))
            .collect();
        let names = match names.split_last() {
            Some((last, [])) => last.clone(),
            Some((last, rest)) => format!("{} or {last}", rest.join(", ")),
            None => String::new(),
        };
        anyhow::anyhow!("{error}. Did you mean {names}?")
    })
}

/// Up to `limit` node ids on the map whose name or id is within a small
/// typo distance of `name` (Damerau-Levenshtein, case-insensitive).
fn fuzzy_suggestions(store: &Store, name: &str, limit: usize) -> Vec<String> {
    let trimmed = name.trim();
    let query: Vec<char> = trimmed.to_lowercase().chars().collect();
    let qlen = query.len();
    if !(3..=200).contains(&qlen) {
        return Vec::new();
    }
    let Ok(graph) = store.load_graph() else {
        return Vec::new();
    };
    let max_dist = match qlen {
        0..=4 => 1,
        5..=7 => 2,
        _ => (qlen / 3).min(4),
    };
    let query_letters = ascii_letters(&query);
    let mut best_overall = max_dist + 1;
    let mut matches: Vec<(usize, usize, usize, String)> = Vec::new();

    for node in &graph.nodes {
        if !matches!(
            node.kind,
            NodeKind::Function | NodeKind::Class | NodeKind::File | NodeKind::Data
        ) {
            continue;
        }
        let local = node
            .id
            .split_once('#')
            .map(|(_, rest)| rest)
            .filter(|rest| *rest != node.name);
        let mut best_for_node: Option<(usize, usize)> = None;
        for text in [Some(node.name.as_str()), local, Some(node.id.as_str())]
            .into_iter()
            .flatten()
        {
            let cand_len = text.chars().count();
            let min_len = qlen.min(cand_len);
            let allowed = max_dist
                .min(if min_len <= 3 { 1 } else { min_len / 2 })
                .min(best_overall.saturating_add(1));
            if allowed == 0 || cand_len.abs_diff(qlen) > allowed {
                continue;
            }
            let cand: Vec<char> = text.to_lowercase().chars().collect();
            if fewest_letter_changes(&query_letters, &ascii_letters(&cand)) > allowed {
                continue;
            }
            let dist = damerau_levenshtein(&query, &cand, allowed + 1);
            if dist <= allowed {
                let candidate = (dist, cand_len.abs_diff(qlen));
                if best_for_node.is_none_or(|prev| candidate < prev) {
                    best_for_node = Some(candidate);
                }
            }
        }
        if let Some((dist, len_diff)) = best_for_node {
            if dist < best_overall {
                best_overall = dist;
            }
            matches.push((dist, len_diff, node.id.len(), node.id.clone()));
        }
    }

    // Keep only matches near the best distance found so a 1-edit typo does not
    // get diluted with much farther names.
    let cutoff = best_overall.saturating_add(1).min(max_dist);
    matches.retain(|(dist, _, _, _)| *dist <= cutoff);
    matches.sort();
    let mut out = Vec::with_capacity(limit);
    for (_, _, _, id) in matches {
        if !out.contains(&id) {
            out.push(id);
            if out.len() == limit {
                break;
            }
        }
    }
    out
}

fn ascii_letters(text: &[char]) -> [u32; 129] {
    let mut counts = [0u32; 129];
    for &c in text {
        counts[(c as usize).min(128)] += 1;
    }
    counts
}

fn fewest_letter_changes(a: &[u32; 129], b: &[u32; 129]) -> usize {
    let (mut more, mut fewer) = (0usize, 0usize);
    for (x, y) in a.iter().zip(b) {
        more += x.saturating_sub(*y) as usize;
        fewer += y.saturating_sub(*x) as usize;
    }
    more.max(fewer)
}

/// Optimal string alignment (Damerau-Levenshtein) distance with an upper
/// `bound`: returns `bound` as soon as every alignment costs at least `bound`.
fn damerau_levenshtein(a: &[char], b: &[char], bound: usize) -> usize {
    let n = a.len();
    let m = b.len();
    if n.abs_diff(m) >= bound {
        return bound;
    }
    let mut prev_prev = vec![0usize; m + 1];
    let mut prev: Vec<usize> = (0..=m).collect();
    let mut curr = vec![0usize; m + 1];
    for i in 1..=n {
        curr[0] = i;
        let mut row_min = curr[0];
        for j in 1..=m {
            let cost = usize::from(a[i - 1] != b[j - 1]);
            let mut val = (prev[j] + 1).min(curr[j - 1] + 1).min(prev[j - 1] + cost);
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                val = val.min(prev_prev[j - 2] + 1);
            }
            curr[j] = val;
            row_min = row_min.min(val);
        }
        if row_min >= bound {
            return bound;
        }
        std::mem::swap(&mut prev_prev, &mut prev);
        std::mem::swap(&mut prev, &mut curr);
    }
    prev[m].min(bound)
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
    if matches!(what, QueryKind::Imports | QueryKind::Importers) {
        let file_nodes: Vec<&Node> = nodes
            .iter()
            .filter(|node| node.kind == NodeKind::File)
            .collect();
        if file_nodes.is_empty() {
            return Ok(wrong_kind_for_imports(what, name, &nodes));
        }
        let mut out = String::new();
        for node in file_nodes {
            let text = match what {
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
                _ => unreachable!(),
            };
            out.push_str(&text);
        }
        return Ok(out);
    }
    if matches!(what, QueryKind::Callers | QueryKind::Callees) {
        let callable_nodes: Vec<&Node> = nodes
            .iter()
            .filter(|node| matches!(node.kind, NodeKind::Function | NodeKind::Class))
            .collect();
        if callable_nodes.is_empty() {
            return Ok(wrong_kind_for_calls(what, name, &nodes));
        }
        let mut out = String::new();
        for node in callable_nodes {
            let text = match what {
                QueryKind::Callers => {
                    edges_text(&store.edges_into(&node.id, "calls")?, node, true, "callers")
                }
                QueryKind::Callees => edges_text(
                    &store.edges_out_of(&node.id, "calls")?,
                    node,
                    false,
                    "calls",
                ),
                _ => unreachable!(),
            };
            out.push_str(&text);
        }
        return Ok(out);
    }
    let mut out = String::new();
    for node in &nodes {
        if matches!(what, QueryKind::Def) {
            out.push_str(&format!("{}\n", describe(node)));
        }
    }
    Ok(out)
}

fn wrong_kind_for_imports(what: QueryKind, name: &str, nodes: &[Node]) -> String {
    let tool = if matches!(what, QueryKind::Imports) {
        "imports"
    } else {
        "importers"
    };
    if let [node] = nodes {
        let kind = node.subkind.as_deref().unwrap_or(node.kind.as_str());
        if matches!(
            node.kind,
            NodeKind::Function | NodeKind::Class | NodeKind::Data
        ) {
            if let Some(path) = &node.path {
                return format!(
                    "`{tool}` works on files; `{}` is a {kind} in `{}`. Try `{tool}` on `{}`.\n",
                    shown_name(&node.name),
                    shown_name(path),
                    shown_name(path)
                );
            }
            return format!(
                "`{tool}` works on files; `{}` is a {kind}.\n",
                shown_name(&node.name)
            );
        }
        return format!(
            "`{tool}` works on code files; `{}` is a {kind}.\n",
            shown_name(&node.id)
        );
    }
    const LISTED: usize = 10;
    let mut out = String::new();
    say!(
        out,
        "`{tool}` works on files; `{}` matches {} non-file items:",
        shown_name(name),
        nodes.len()
    );
    for node in nodes.iter().take(LISTED) {
        let kind = node.subkind.as_deref().unwrap_or(node.kind.as_str());
        match &node.path {
            Some(path) if path != &node.id => {
                say!(
                    out,
                    "  {}  ({kind} in {})",
                    shown_name(&node.id),
                    shown_name(path)
                );
            }
            _ => say!(out, "  {}  ({kind})", shown_name(&node.id)),
        }
    }
    if nodes.len() > LISTED {
        say!(out, "  and {} more", nodes.len() - LISTED);
    }
    if let Some(path) = nodes.iter().find_map(|n| n.path.as_deref()) {
        say!(
            out,
            "Try `{tool}` on a file path such as `{}`.",
            shown_name(path)
        );
    }
    out
}

fn wrong_kind_for_calls(what: QueryKind, name: &str, nodes: &[Node]) -> String {
    let (tool, file_tool) = if matches!(what, QueryKind::Callers) {
        ("callers", "importers")
    } else {
        ("callees", "imports")
    };
    if let [node] = nodes {
        if node.kind == NodeKind::File {
            let id = shown_name(&node.id);
            return format!(
                "`{tool}` works on functions; `{id}` is a file. Try `{file_tool}` or `about` on `{id}`, or pass a function id inside it.\n"
            );
        }
        if node.kind == NodeKind::Data {
            if let Some(path) = &node.path {
                return format!(
                    "`{tool}` works on functions; `{}` is data in `{}`. Try `about` on `{}` to see what reads or writes it.\n",
                    shown_name(&node.name),
                    shown_name(path),
                    shown_name(&node.id)
                );
            }
            return format!(
                "`{tool}` works on functions; `{}` is data. Try `about` on `{}`.\n",
                shown_name(&node.name),
                shown_name(&node.id)
            );
        }
        return format!(
            "`{tool}` works on functions; `{}` is a {}.\n",
            shown_name(&node.id),
            node.kind.as_str()
        );
    }
    const LISTED: usize = 10;
    let mut out = String::new();
    say!(
        out,
        "`{tool}` works on functions; `{}` matches {} non-function items:",
        shown_name(name),
        nodes.len()
    );
    for node in nodes.iter().take(LISTED) {
        say!(out, "  {}  ({})", shown_name(&node.id), node.kind.as_str());
    }
    if nodes.len() > LISTED {
        say!(out, "  and {} more", nodes.len() - LISTED);
    }
    say!(
        out,
        "Try `{file_tool}` or `about` on a file, or pass a function id inside it."
    );
    out
}

/// What changed since the commit `since`, and what else uses it.
/// Asks git first: without a commit to compare with there is nothing to do.
/// Then scans, so the map matches the files as they are right now.
pub fn impact_of(root: &Path, since: &str, db: Option<&Path>) -> Result<Impact> {
    let changes = changes_since(root, since)?;
    let report = rescan(root, db)?;
    let store = Store::open(&report.db_path)?;
    note_cached_map(&store);
    let index = GraphIndex::new(store.load_graph()?);
    Ok(index.impact(since, &changes))
}

/// The files and functions that matter for a task given in plain words,
/// best first. Scans first, so the map matches the files as they are.
pub fn pack_of(root: &Path, task: &str, db: Option<&Path>) -> Result<Pack> {
    let report = rescan(root, db)?;
    let store = Store::open(&report.db_path)?;
    note_cached_map(&store);
    let index = GraphIndex::new(store.load_graph()?);
    // Without git, or before the first commit, no file counts as changed.
    let changed = changed_paths(root);
    // A pins file that cannot be read must not stop the answer.
    let options = PackOptions {
        pinned: Pins::load_for(root, db)
            .map(|pins| pins.list())
            .unwrap_or_default(),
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
    if !pack.has_code_files {
        say!(
            out,
            "This project has no code that und reads (und reads TypeScript, JavaScript, Python, Rust, and Go)."
        );
        return out;
    }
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
        "A link marked `likely` was matched by name only. Ask `about` (or `und query about <name>`) for everything the map knows about a name."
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
            say!(out, "  area: {layer}");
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
        let (uses, used_by) = if detail.node.kind == NodeKind::Class {
            aggregated_class_links(&index, &detail.node.id, &detail.uses, &detail.used_by)
        } else {
            (detail.uses, detail.used_by)
        };
        for (title, links) in [("uses", &uses), ("used by", &used_by)] {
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
        const MORE_IDS: usize = 15;
        let rest = &nodes[SHOWN..];
        let noun = if rest.len() == 1 {
            "thing has"
        } else {
            "things have"
        };
        say!(
            out,
            "{} more {noun} this name. Use a full id to pick one:",
            rest.len()
        );
        for node in rest.iter().take(MORE_IDS) {
            say!(out, "  {}", shown_name(&node.id));
        }
        if rest.len() > MORE_IDS {
            say!(out, "  and {} more", rest.len() - MORE_IDS);
        }
    }
    Ok(out)
}

/// For a container symbol (class, struct, trait, interface, enum), edges often
/// attach to child methods (`GraphIndex.search`) rather than the type symbol
/// itself. Aggregate outgoing `uses` and incoming `used by` across the type
/// and its methods, dropping internal method-to-method self-edges.
fn aggregated_class_links(
    index: &GraphIndex,
    class_id: &str,
    direct_uses: &[Neighbor],
    direct_used_by: &[Neighbor],
) -> (Vec<Neighbor>, Vec<Neighbor>) {
    let Some(class_idx) = index.node_index(class_id) else {
        return (direct_uses.to_vec(), direct_used_by.to_vec());
    };
    let nodes = index.nodes();
    let class_node = &nodes[class_idx];

    let mut member_indices: BTreeSet<usize> = BTreeSet::from([class_idx]);
    let mut member_ids: BTreeSet<&str> = BTreeSet::from([class_node.id.as_str()]);
    loop {
        let before = member_indices.len();
        for (idx, node) in nodes.iter().enumerate() {
            if !member_indices.contains(&idx)
                && node
                    .parent
                    .as_deref()
                    .is_some_and(|parent| member_ids.contains(parent))
            {
                member_indices.insert(idx);
                member_ids.insert(node.id.as_str());
            }
        }
        if member_indices.len() == before {
            break;
        }
    }

    // Also include cross-file methods owned by this type (for example Rust
    // `impl GraphIndex` blocks in sibling files, where `parent` is the file
    // and the qualified id starts with `<Type>.`).
    let same_name_classes = nodes
        .iter()
        .filter(|n| n.kind == NodeKind::Class && n.name == class_node.name)
        .count();
    let method_prefix = format!("{}.", class_node.name);
    for (idx, node) in nodes.iter().enumerate() {
        if member_indices.contains(&idx)
            || node.kind != NodeKind::Function
            || node.subkind.as_deref() != Some("method")
        {
            continue;
        }
        let parent_is_file = node
            .parent
            .as_deref()
            .is_some_and(|parent| !parent.contains('#'));
        if !parent_is_file {
            continue;
        }
        let matches_owner = node
            .id
            .split_once('#')
            .is_some_and(|(_, local)| local.starts_with(&method_prefix));
        if !matches_owner {
            continue;
        }
        let same_file = node.path == class_node.path;
        if same_file || same_name_classes == 1 {
            member_indices.insert(idx);
            member_ids.insert(node.id.as_str());
        }
    }

    if member_indices.len() == 1 {
        return (direct_uses.to_vec(), direct_used_by.to_vec());
    }

    let rank = |confidence: &str, line: Option<u32>| {
        let conf_rank = if confidence == Confidence::Exact.as_str() {
            0u8
        } else {
            1u8
        };
        (conf_rank, line.unwrap_or(u32::MAX))
    };

    let make_neighbor = |other: usize, edge: &und_core::model::Edge| Neighbor {
        id: nodes[other].id.clone(),
        name: nodes[other].name.clone(),
        kind: nodes[other].kind.as_str(),
        path: nodes[other].path.clone(),
        edge_kind: edge.kind.as_str(),
        confidence: edge.confidence.as_str(),
        line: edge.line,
        home_view: index.home_view(&nodes[other].id).unwrap_or_default(),
        test: false,
    };

    let mut out_map: BTreeMap<(String, &'static str), Neighbor> = BTreeMap::new();
    let mut in_map: BTreeMap<(String, &'static str), Neighbor> = BTreeMap::new();

    let record = |map: &mut BTreeMap<(String, &'static str), Neighbor>, cand: Neighbor| {
        if member_ids.contains(cand.id.as_str()) {
            return;
        }
        let key = (cand.id.clone(), cand.edge_kind);
        match map.get(&key) {
            Some(prev) if rank(prev.confidence, prev.line) <= rank(cand.confidence, cand.line) => {
            }
            _ => {
                map.insert(key, cand);
            }
        }
    };

    for item in direct_uses {
        record(&mut out_map, item.clone());
    }
    for item in direct_used_by {
        record(&mut in_map, item.clone());
    }

    let edges = index.edges();
    let edge_ends = index.edge_ends();
    for &member in &member_indices {
        for &edge_idx in &index.out_edges[member] {
            let dst = edge_ends[edge_idx].1;
            if member_indices.contains(&dst) {
                continue;
            }
            record(&mut out_map, make_neighbor(dst, &edges[edge_idx]));
        }
        for &edge_idx in &index.in_edges[member] {
            let src = edge_ends[edge_idx].0;
            if member_indices.contains(&src) {
                continue;
            }
            record(&mut in_map, make_neighbor(src, &edges[edge_idx]));
        }
    }

    (out_map.into_values().collect(), in_map.into_values().collect())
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
    let label = if edges.len() == 1 {
        what.strip_suffix('s').unwrap_or(what)
    } else {
        what
    };
    say!(out, "{} ({} {label}):", shown_name(&node.id), edges.len());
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
    fn edges_text_uses_singular_noun_for_one_edge() {
        let node = Node {
            id: "src/math.ts#add".to_string(),
            kind: NodeKind::Function,
            subkind: None,
            name: "add".to_string(),
            path: Some("src/math.ts".to_string()),
            start_line: Some(1),
            end_line: Some(3),
            parent: Some("src/math.ts".to_string()),
            exported: true,
            signature: None,
            doc: None,
            summary: None,
            loc: None,
            body_hash: None,
        };
        let one = [EdgeRow {
            src: "src/app.ts#main".to_string(),
            dst: "src/math.ts#add".to_string(),
            kind: "calls".to_string(),
            confidence: "exact".to_string(),
            line: Some(5),
        }];
        assert!(
            edges_text(&one, &node, true, "callers").starts_with("src/math.ts#add (1 caller):\n")
        );
        assert!(edges_text(&one, &node, false, "calls").starts_with("src/math.ts#add (1 call):\n"));
        assert!(
            edges_text(&one, &node, false, "imports").starts_with("src/math.ts#add (1 import):\n")
        );
        assert!(edges_text(&one, &node, true, "importers")
            .starts_with("src/math.ts#add (1 importer):\n"));
        assert!(
            edges_text(&[], &node, true, "callers").starts_with("src/math.ts#add (0 callers):\n")
        );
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

    #[test]
    fn about_a_class_aggregates_child_method_uses_and_used_by() {
        let root = std::env::temp_dir().join(format!(
            "und-answers-class-agg-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("src")).unwrap();
        std::fs::write(
            root.join("src/helper.ts"),
            "export function computeScore(n: number): number { return n * 2; }\n",
        )
        .unwrap();
        std::fs::write(
            root.join("src/index.ts"),
            "import { computeScore } from \"./helper\";\n\
             export class GraphIndex {\n\
               private internalStep(n: number): number { return n + 1; }\n\
               public searchEngine(n: number): number {\n\
                 return computeScore(this.internalStep(n));\n\
               }\n\
             }\n",
        )
        .unwrap();
        std::fs::write(
            root.join("src/app.ts"),
            "import { GraphIndex } from \"./index\";\n\
             export function runApp(): number {\n\
               const idx = new GraphIndex();\n\
               return idx.searchEngine(3);\n\
             }\n",
        )
        .unwrap();

        let report = scan(&ScanOptions {
            root: root.clone(),
            db_path: None,
            force: true,
        })
        .unwrap();
        let store = Store::open(&report.db_path).unwrap();
        let text = query_text(QueryKind::About, &store, "GraphIndex").unwrap();
        let _ = std::fs::remove_dir_all(&root);

        assert!(
            !text.contains("uses (0):"),
            "expected class `about` to aggregate child-method uses, got:\n{text}"
        );
        assert!(
            text.contains("src/helper.ts#computeScore"),
            "expected outgoing call from GraphIndex.searchEngine -> computeScore, got:\n{text}"
        );
        assert!(
            text.contains("src/app.ts#runApp"),
            "expected incoming call from runApp -> GraphIndex / searchEngine, got:\n{text}"
        );
        assert!(
            !text.contains("internalStep"),
            "internal method-to-method self-calls should not appear as external uses/used_by:\n{text}"
        );
    }
}
