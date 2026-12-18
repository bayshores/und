//! Deterministic zero-token plain-English roles, inline code glosses, and
//! shared beginner vocabulary.
//!
//! Works instantaneously on every scanned project without calling an AI model.
//! Whenever optional AI enrichment (`Node::summary`, `GroupName`) is present,
//! the richer AI text automatically takes precedence.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use serde::Serialize;

use crate::manifest::first_sentence;
use crate::model::{EdgeKind, Node, NodeKind};
use crate::view::GraphIndex;

/// Acronyms kept uppercase when humanizing code identifiers and file names.
const ACRONYMS: &[&str] = &[
    "api", "ast", "cli", "cpu", "css", "csv", "db", "dom", "env", "gpu", "gpui", "html", "http",
    "https", "id", "ids", "io", "ipc", "js", "json", "jsx", "jwt", "ml", "os", "pdf", "png", "rpc",
    "sdk", "sql", "ssh", "ssl", "svg", "tcp", "tls", "ts", "tsx", "ui", "uri", "url", "utf", "ux",
    "wasm", "ws", "xml", "yaml",
];

/// Generic folder names that do not add useful context to an `index` or `mod` file.
const GENERIC_FOLDERS: &[&str] = &["", ".", "src", "lib", "app", "pkg", "crates", "packages"];

/// Shared beginner vocabulary mapping technical jargon to plain English.
const GLOSSARY: &[(&str, &str)] = &[
    ("ast", "code structure"),
    ("blast radius", "what else uses this"),
    ("caller", "file that uses this"),
    ("callee", "file this uses"),
    ("class", "blueprint"),
    ("component", "screen piece"),
    ("config", "settings"),
    ("dependency", "used file"),
    ("dependent", "file that uses this"),
    ("diff", "changes"),
    ("endpoint", "server address"),
    ("entrypoint", "starting file"),
    ("entry point", "starting file"),
    ("enum", "choice list"),
    ("exact", "proven"),
    ("handler", "answer function"),
    ("hunk", "changed section"),
    ("inferred", "likely"),
    ("interface", "contract"),
    ("method", "action"),
    ("module", "folder"),
    ("route", "server address"),
    ("struct", "data shape"),
    ("symbol", "code piece"),
    ("trait", "contract"),
    ("type", "data shape"),
    ("unlinked", "not connected"),
];

/// Category of an inline code gloss shown beside a highlighted source line.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum GlossKind {
    Request,
    Render,
    Call,
    Inherit,
    Import,
    Define,
}

/// A concise 2-to-4-word plain-English gloss attached to one source line.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LineGloss {
    /// 1-based line number in the file.
    pub line: u32,
    /// Concise plain-English phrase, e.g. `loads from api.ts` or `uses Dock`.
    pub text: String,
    /// Optional graph node id this line links to.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target_id: Option<String>,
    pub kind: GlossKind,
}

/// Deterministic 0-token plain-English role for a file node.
///
/// Automatically yields to `node.summary` when AI enrichment is present.
pub fn plain_role_for_file(node: &Node) -> String {
    plain_role_for_file_with_override(node, None)
}

/// Like `plain_role_for_file`, yielding first to an explicit AI override name
/// (such as a group/part label) and then to `node.summary`.
pub fn plain_role_for_file_with_override(node: &Node, ai_override: Option<&str>) -> String {
    if let Some(custom) = ai_override.map(str::trim).filter(|s| !s.is_empty()) {
        return concise_role(custom);
    }
    if let Some(summary) = node
        .summary
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return concise_role(summary);
    }
    deterministic_role_for_path(
        node.path.as_deref().unwrap_or(&node.name),
        &node.name,
        node.kind,
    )
}

/// What a file is, in one line shown under its plain name
/// (`plain_role_for_file`). An AI summary comes first, then the comment at
/// the top of the file (`node.doc`), each as written. Without either, und
/// says what kind of file it is, without the name again: "written in
/// Rust", "settings for this project".
pub fn plain_summary_for_file(node: &Node) -> String {
    if let Some(summary) = node
        .summary
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return first_sentence(summary).to_string();
    }
    if let Some(doc) = node.doc.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        return first_sentence(doc).to_string();
    }
    match node.kind {
        NodeKind::Document => "a document about this project".to_string(),
        NodeKind::Config => "settings for this project".to_string(),
        NodeKind::Module => {
            let role = deterministic_role_for_path(
                node.path.as_deref().unwrap_or(&node.name),
                &node.name,
                node.kind,
            );
            format!("a folder of {role} files")
        }
        _ => match node.subkind.as_deref() {
            Some("css") => "styles for the app".to_string(),
            Some("html") => "the page the browser loads".to_string(),
            Some("shell") => "a script that runs project tasks".to_string(),
            Some(lang) => format!("written in {}", plain_language_name(lang)),
            None => "a file in this project".to_string(),
        },
    }
}

/// Shared beginner-friendly verb for a graph edge kind.
pub fn plain_edge_label(kind: EdgeKind) -> &'static str {
    match kind {
        EdgeKind::Contains => "holds",
        EdgeKind::Imports => "loads",
        EdgeKind::Calls => "uses",
        EdgeKind::Renders => "shows",
        EdgeKind::Inherits => "builds on",
        EdgeKind::Implements => "follows",
        EdgeKind::TestedBy => "checked by",
        EdgeKind::Requests => "asks server",
        EdgeKind::Reads => "reads",
        EdgeKind::Writes => "changes",
    }
}

/// Shared beginner-friendly label for a node kind and optional subkind.
pub fn plain_node_kind(kind: NodeKind, subkind: Option<&str>) -> &'static str {
    match (kind, subkind) {
        (NodeKind::Module, _) => "Folder",
        (NodeKind::File, _) => "Code file",
        (NodeKind::Document, _) => "Guide",
        (NodeKind::Config, _) => "Settings",
        (NodeKind::Function, Some("method")) => "Action",
        (NodeKind::Function, _) => "Function",
        (NodeKind::Class, Some("interface")) => "Contract",
        (NodeKind::Class, Some("type")) => "Data shape",
        (NodeKind::Class, Some("enum")) => "Choice list",
        (NodeKind::Class, _) => "Blueprint",
        (NodeKind::Data, _) => "Stored data",
    }
}

/// Look up a plain-English beginner replacement for a technical term.
pub fn plain_term(jargon: &str) -> Option<&'static str> {
    let lower = jargon.trim().to_ascii_lowercase();
    GLOSSARY
        .iter()
        .find(|(key, _)| *key == lower)
        .map(|(_, plain)| *plain)
}

/// Return the beginner-friendly replacement for `jargon`, or `jargon` unchanged.
pub fn plain_term_or(jargon: &str) -> &str {
    plain_term(jargon).unwrap_or(jargon)
}

/// Complete shared glossary table of `(jargon, plain_english)` pairs.
pub fn glossary() -> &'static [(&'static str, &'static str)] {
    GLOSSARY
}

/// Derive concise 2-to-4-word inline plain-English glosses for lines of `file_idx`.
pub fn line_glosses(index: &GraphIndex, file_idx: usize, source: &str) -> Vec<LineGloss> {
    if file_idx >= index.nodes().len() {
        return Vec::new();
    }
    let max_line = if source.is_empty() {
        u32::MAX
    } else {
        source.lines().count() as u32
    };

    // line -> (priority, LineGloss). Lower priority number wins.
    let mut by_line: BTreeMap<u32, (u8, LineGloss)> = BTreeMap::new();
    let mut offer = |line: u32, priority: u8, gloss: LineGloss| {
        if line == 0 || line > max_line {
            return;
        }
        match by_line.get(&line) {
            Some((prev, _)) if *prev <= priority => {}
            _ => {
                by_line.insert(line, (priority, gloss));
            }
        }
    };

    let nodes = index.nodes();
    let edges = index.edges();
    let edge_ends = index.edge_ends();

    // 1. Outgoing proven/inferred graph edges from this file and its symbols.
    for node_idx in index.subtree_nodes(file_idx) {
        for &edge_idx in &index.out_edges[node_idx] {
            let edge = &edges[edge_idx];
            if edge.kind == EdgeKind::TestedBy {
                continue;
            }
            let Some(line) = edge.line else {
                continue;
            };
            let dst = edge_ends[edge_idx].1;
            let dst_node = &nodes[dst];
            let (priority, kind, text) = match edge.kind {
                EdgeKind::Requests => (0, GlossKind::Request, format!("asks {}", dst_node.name)),
                EdgeKind::Renders => (1, GlossKind::Render, format!("shows {}", dst_node.name)),
                EdgeKind::Calls => (2, GlossKind::Call, format!("uses {}", dst_node.name)),
                EdgeKind::Inherits => (
                    3,
                    GlossKind::Inherit,
                    format!("builds on {}", dst_node.name),
                ),
                EdgeKind::Implements => {
                    (3, GlossKind::Inherit, format!("follows {}", dst_node.name))
                }
                EdgeKind::Imports => (
                    4,
                    GlossKind::Import,
                    format!("loads from {}", dst_node.name),
                ),
                // Data is not shown yet; `GraphIndex` holds it apart.
                EdgeKind::Contains | EdgeKind::TestedBy | EdgeKind::Reads | EdgeKind::Writes => {
                    continue
                }
            };
            offer(
                line,
                priority,
                LineGloss {
                    line,
                    text,
                    target_id: Some(dst_node.id.clone()),
                    kind,
                },
            );
        }
    }

    // 2. Top-level definitions inside this file.
    for &child_idx in &index.children[file_idx] {
        let child = &nodes[child_idx];
        let Some(line) = child.start_line else {
            continue;
        };
        let text = if child.name == "main" {
            "the program starts here".to_string()
        } else if child.exported
            && child.kind == NodeKind::Function
            && child.name.starts_with(|c: char| c.is_uppercase())
        {
            format!("makes {}", child.name)
        } else {
            format!("here's {}", child.name)
        };
        offer(
            line,
            5,
            LineGloss {
                line,
                text,
                target_id: Some(child.id.clone()),
                kind: GlossKind::Define,
            },
        );
    }

    // 3. Fallback for external library imports visible in `source` with no graph edge.
    if !source.is_empty() {
        for (idx, raw_line) in source.lines().enumerate() {
            let line = idx as u32 + 1;
            if let Some(pkg) = external_import_name(raw_line) {
                offer(
                    line,
                    6,
                    LineGloss {
                        line,
                        text: format!("loads {pkg}"),
                        target_id: None,
                        kind: GlossKind::Import,
                    },
                );
            }
        }
    }

    by_line.into_values().map(|(_, gloss)| gloss).collect()
}

fn concise_role(raw: &str) -> String {
    let cleaned = raw.trim().trim_end_matches('.');
    if cleaned.chars().count() <= 48 {
        return cleaned.to_string();
    }
    let first = first_sentence(cleaned).trim_end_matches('.');
    if first.chars().count() <= 48 {
        return first.to_string();
    }
    let words: Vec<&str> = first.split_whitespace().take(5).collect();
    words.join(" ")
}

fn deterministic_role_for_path(path: &str, file_name: &str, kind: NodeKind) -> String {
    let lower_name = file_name.to_ascii_lowercase();

    // Exact well-known files.
    match lower_name.as_str() {
        "index.html" | "app.html" => return "page shell".to_string(),
        "styles.css" | "style.css" | "global.css" | "globals.css" | "app.css" | "main.css"
        | "index.css" | "theme.css" | "tokens.css" => return "visual theme".to_string(),
        "readme.md" | "readme.txt" | "readme.rst" | "readme" => return "project guide".to_string(),
        "package.json" | "cargo.toml" | "pyproject.toml" | "go.mod" => {
            return "project manifest".to_string();
        }
        "tsconfig.json" | "vite.config.ts" | "vite.config.js" | "webpack.config.js"
        | "next.config.js" | "next.config.mjs" | "next.config.ts" => {
            return "build setup".to_string();
        }
        "dockerfile" | "docker-compose.yml" | "docker-compose.yaml" => {
            return "container setup".to_string();
        }
        "main.tsx" | "main.ts" | "main.jsx" | "main.js" | "main.rs" | "main.py" | "main.go"
        | "__main__.py" => return "app entry".to_string(),
        "lib.rs" => return "library entry".to_string(),
        "app.tsx" | "app.jsx" | "app.ts" | "app.js" | "app.py" | "app.vue" | "app.svelte" => {
            return "app home".to_string();
        }
        "api.ts" | "api.js" | "api.py" | "api.rs" | "api.go" | "client.ts" | "client.js"
        | "client.py" => return "data loader".to_string(),
        "store.ts" | "store.js" | "store.rs" | "store.go" | "db.ts" | "db.py" | "db.rs"
        | "database.py" => return "data store".to_string(),
        "router.ts" | "router.tsx" | "routes.ts" | "routes.py" | "routes.rs" | "routes.go" => {
            return "route map".to_string();
        }
        "config.ts" | "config.js" | "config.rs" | "config.py" | "settings.ts" | "settings.py"
        | "settings.rs" => return "app settings".to_string(),
        "theme.ts" | "theme.tsx" | "theme.rs" | "tokens.ts" => {
            return "visual theme".to_string();
        }
        _ => {}
    }

    // Handle test/spec/type-definition compound suffixes cleanly.
    let (stem, suffix_tag) = split_stem_and_tag(file_name);
    let lower_stem = stem.to_ascii_lowercase();

    // For generic index/mod/__init__ files, borrow the immediate parent folder name.
    if matches!(lower_stem.as_str(), "mod" | "index" | "__init__") {
        let parent_folder = path
            .rsplit_once('/')
            .map(|(dir, _)| dir.rsplit('/').next().unwrap_or(dir))
            .unwrap_or("");
        if !GENERIC_FOLDERS.contains(&parent_folder.to_ascii_lowercase().as_str()) {
            let folder_label = humanize_words(parent_folder);
            if !folder_label.is_empty() {
                return format!("{folder_label} entry");
            }
        }
        return if kind == NodeKind::File {
            "package entry".to_string()
        } else {
            "folder index".to_string()
        };
    }

    let base = humanize_words(stem);
    if base.is_empty() {
        return file_name.to_string();
    }
    match suffix_tag {
        Some(tag)
            if !base
                .to_ascii_lowercase()
                .ends_with(&tag.to_ascii_lowercase()) =>
        {
            format!("{base} {tag}")
        }
        _ => base,
    }
}

fn split_stem_and_tag(file_name: &str) -> (&str, Option<&'static str>) {
    let lower = file_name.to_ascii_lowercase();
    for marker in [".test.", ".spec."] {
        if let Some(pos) = lower.find(marker) {
            return (&file_name[..pos], Some("tests"));
        }
    }
    if lower.ends_with(".d.ts") {
        return (&file_name[..file_name.len() - 5], Some("types"));
    }
    if let Some(pos) = file_name.rfind('.') {
        if pos > 0 {
            let stem = &file_name[..pos];
            if lower.starts_with("test_") && stem.len() > 5 {
                return (&stem[5..], Some("tests"));
            }
            if lower.ends_with("_test.go") || lower.ends_with("_test.rs") {
                if let Some(clean) = stem.strip_suffix("_test") {
                    return (clean, Some("tests"));
                }
            }
            return (stem, None);
        }
    }
    (file_name, None)
}

/// Split camelCase, PascalCase, snake_case, and kebab-case into lowercase
/// plain-English words. Acronyms keep their capitals: "API client".
pub fn humanize_words(raw: &str) -> String {
    let mut parts: Vec<String> = Vec::new();
    let mut current = String::new();
    let chars: Vec<char> = raw.chars().collect();
    for i in 0..chars.len() {
        let c = chars[i];
        if matches!(c, '_' | '-' | '.' | '/' | ' ') {
            if !current.is_empty() {
                parts.push(std::mem::take(&mut current));
            }
            continue;
        }
        let prev = i.checked_sub(1).map(|p| chars[p]);
        let next = chars.get(i + 1).copied();
        let boundary = if c.is_uppercase() && !current.is_empty() {
            // Split `fooBar` -> `foo`, `Bar` and `HTTPClient` -> `HTTP`, `Client`.
            prev.is_some_and(char::is_lowercase)
                || prev.is_some_and(char::is_numeric)
                || next.is_some_and(char::is_lowercase)
        } else {
            false
        };
        if boundary {
            parts.push(std::mem::take(&mut current));
        }
        current.push(c);
    }
    if !current.is_empty() {
        parts.push(current);
    }

    parts
        .into_iter()
        .map(|word| format_word(&word))
        .collect::<Vec<_>>()
        .join(" ")
}

fn format_word(word: &str) -> String {
    let lower = word.to_ascii_lowercase();
    match lower.as_str() {
        "util" | "utils" => return "helpers".to_string(),
        "cfg" | "conf" => return "settings".to_string(),
        "nav" => return "navigation".to_string(),
        "btn" => return "button".to_string(),
        "dlg" => return "dialog".to_string(),
        "err" | "errs" => return "errors".to_string(),
        "req" => return "request".to_string(),
        "res" | "resp" => return "response".to_string(),
        "pkg" => return "package".to_string(),
        "cmd" => return "command".to_string(),
        "srv" => return "server".to_string(),
        "ctx" => return "context".to_string(),
        _ => {}
    }
    if ACRONYMS.contains(&lower.as_str()) {
        return lower.to_ascii_uppercase();
    }
    lower
}

fn plain_language_name(lang: &str) -> &str {
    match lang {
        "typescript" => "TypeScript",
        "javascript" => "JavaScript",
        "python" => "Python",
        "rust" => "Rust",
        "go" => "Go",
        "html" => "HTML",
        "css" => "CSS",
        "shell" => "shell",
        other => other,
    }
}

/// Extract a short package name from a plain import line when no internal
/// project edge matched that line.
fn external_import_name(raw_line: &str) -> Option<String> {
    let line = raw_line.trim();
    // JS/TS: `import ... from "react"` or Python: `import os` / `import pandas as pd`
    if let Some(rest) = line.strip_prefix("import ") {
        if let Some((_, after_from)) = rest.split_once(" from ") {
            let quoted = after_from.trim().trim_end_matches(';').trim();
            let pkg = quoted.trim_matches(|c| c == '"' || c == '\'');
            if !pkg.is_empty() && !pkg.starts_with('.') {
                return Some(pkg.to_string());
            }
            return None;
        }
        // Python bare import: `import os`, `import pandas as pd`, `import urllib.request`
        let token = rest
            .split(|c: char| c.is_whitespace() || c == ',' || c == ';')
            .next()
            .unwrap_or("")
            .trim();
        let pkg = token.split('.').next().unwrap_or("");
        if !pkg.is_empty()
            && !matches!(pkg, "type")
            && pkg.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
        {
            return Some(pkg.to_string());
        }
    }
    // Rust: `use serde::Serialize;`
    if let Some(rest) = line.strip_prefix("use ") {
        let head = rest.split("::").next()?.trim().trim_end_matches(';');
        if !head.is_empty() && !matches!(head, "crate" | "self" | "super") {
            return Some(head.to_string());
        }
    }
    // Python: `from fastapi import FastAPI`
    if let Some(rest) = line.strip_prefix("from ") {
        let pkg = rest.split_whitespace().next()?;
        if !pkg.is_empty() && !pkg.starts_with('.') {
            return Some(pkg.to_string());
        }
    }
    None
}

/// Disambiguate colliding display labels across `(base_label, relative_path, optional_hint)`
/// triples.
///
/// Unique labels (compared case-insensitively) are returned unchanged. When two or more items
/// share the same base label, each colliding item receives the shortest unique qualifier
/// (`"<label> · <qualifier>"`), preferring:
/// 1. distinct non-path hints (such as symbol or part names) when every colliding item has one,
/// 2. innermost non-generic folder name (e.g. `app-gpui` vs `core`),
/// 3. progressively deeper trailing folder suffixes (`made/week1` vs `practice/week1`),
/// 4. file names when colliding items share the same folder (`utils.ts` vs `helpers.ts`),
/// 5. per-item best-effort fallback.
pub fn disambiguate_labels_with_hints(items: &[(&str, &str, Option<&str>)]) -> Vec<String> {
    if items.is_empty() {
        return Vec::new();
    }

    let mut groups: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    for (idx, (label, _, _)) in items.iter().enumerate() {
        groups
            .entry(label.trim().to_ascii_lowercase())
            .or_default()
            .push(idx);
    }

    let mut out: Vec<String> = items.iter().map(|(label, _, _)| (*label).to_string()).collect();
    for indices in groups.values() {
        if indices.len() < 2 {
            continue;
        }

        // Pass 0: distinct non-path hints (e.g. symbol or part names).
        let hints: Vec<&str> = indices
            .iter()
            .map(|&idx| {
                let (label, path, hint) = items[idx];
                match hint.map(str::trim) {
                    Some(h)
                        if !h.is_empty()
                            && h != path
                            && !h.eq_ignore_ascii_case(label.trim())
                            && !h.contains('/') =>
                    {
                        h
                    }
                    _ => "",
                }
            })
            .collect();
        if all_unique_and_nonempty_str(&hints) {
            for (&idx, hint) in indices.iter().zip(hints) {
                out[idx] = format!("{} · {}", items[idx].0, hint);
            }
            continue;
        }

        let paths: Vec<&str> = indices.iter().map(|&idx| items[idx].1).collect();
        let qualifiers = shortest_unique_qualifiers(&paths);
        for (&idx, qualifier) in indices.iter().zip(qualifiers) {
            if !qualifier.is_empty() {
                out[idx] = format!("{} · {}", items[idx].0, qualifier);
            }
        }
    }
    out
}

/// Disambiguate colliding display labels across a list of `(base_label, relative_path)` pairs.
///
/// Unique labels (compared case-insensitively) are returned unchanged. When two or more items
/// share the same base label, each colliding item receives the shortest unique folder suffix
/// (`"<label> · <folder>"`), preferring a meaningful non-generic folder name, then expanding
/// trailing folder segments, and falling back to the file name when two colliding items share
/// the exact same folder.
pub fn disambiguate_labels(items: &[(String, String)]) -> Vec<String> {
    let borrowed: Vec<(&str, &str, Option<&str>)> = items
        .iter()
        .map(|(label, path)| (label.as_str(), path.as_str(), None))
        .collect();
    disambiguate_labels_with_hints(&borrowed)
}

fn all_unique_and_nonempty_str(candidates: &[&str]) -> bool {
    if candidates.iter().any(|c| c.is_empty()) {
        return false;
    }
    let unique: BTreeSet<String> = candidates.iter().map(|c| c.to_ascii_lowercase()).collect();
    unique.len() == candidates.len()
}

fn all_unique_and_nonempty(candidates: &[String]) -> bool {
    if candidates.iter().any(String::is_empty) {
        return false;
    }
    let unique: BTreeSet<String> = candidates.iter().map(|c| c.to_ascii_lowercase()).collect();
    unique.len() == candidates.len()
}

/// Computes the shortest unique folder (or file-name) qualifier for each path in a colliding group.
fn shortest_unique_qualifiers(paths: &[&str]) -> Vec<String> {
    let normalized_paths: Vec<String> = paths.iter().map(|p| p.replace('\\', "/")).collect();

    let dir_segments: Vec<Vec<&str>> = normalized_paths
        .iter()
        .map(|normalized| {
            let trimmed = normalized.trim_matches('/');
            let mut parts: Vec<&str> = trimmed.split('/').filter(|seg| !seg.is_empty()).collect();
            if !parts.is_empty() {
                parts.pop(); // drop file name, keep parent folders
            }
            parts
        })
        .collect();

    let file_names: Vec<&str> = normalized_paths
        .iter()
        .map(|normalized| normalized.rsplit('/').next().unwrap_or(normalized.as_str()))
        .collect();

    // Pass 1: innermost non-generic folder name (e.g. `app-gpui` vs `core`).
    let meaningful: Vec<String> = dir_segments
        .iter()
        .map(|segs| {
            segs.iter()
                .rev()
                .find(|seg| !GENERIC_FOLDERS.contains(&seg.to_ascii_lowercase().as_str()))
                .map(|seg| (*seg).to_string())
                .unwrap_or_default()
        })
        .collect();
    if all_unique_and_nonempty(&meaningful) {
        return meaningful;
    }

    // Pass 2: progressively deeper trailing folder suffixes (`a`, `b/a`, ...).
    let max_depth = dir_segments.iter().map(Vec::len).max().unwrap_or(0);
    for depth in 1..=max_depth {
        let suffixes: Vec<String> = dir_segments
            .iter()
            .map(|segs| {
                if segs.is_empty() {
                    String::new()
                } else {
                    let start = segs.len().saturating_sub(depth);
                    segs[start..].join("/")
                }
            })
            .collect();
        if all_unique_and_nonempty(&suffixes) {
            return suffixes;
        }
    }

    // Pass 3: file names when colliding labels live in the same folder (e.g. `utils.ts` vs `helpers.ts`).
    if all_unique_and_nonempty_str(&file_names) {
        return file_names.into_iter().map(ToOwned::to_owned).collect();
    }

    // Pass 4: O(K) per-item best-effort fallback (preferring unique meaningful folder,
    // else unique directory path, else normalized relative path).
    let mut meaningful_counts: HashMap<String, usize> = HashMap::new();
    for m in &meaningful {
        if !m.is_empty() {
            *meaningful_counts.entry(m.to_ascii_lowercase()).or_insert(0) += 1;
        }
    }
    let dir_joined: Vec<String> = dir_segments.iter().map(|segs| segs.join("/")).collect();
    let mut dir_counts: HashMap<String, usize> = HashMap::new();
    for dir in &dir_joined {
        if !dir.is_empty() {
            *dir_counts.entry(dir.to_ascii_lowercase()).or_insert(0) += 1;
        }
    }

    normalized_paths
        .into_iter()
        .enumerate()
        .map(|(i, normalized)| {
            if !meaningful[i].is_empty()
                && meaningful_counts
                    .get(&meaningful[i].to_ascii_lowercase())
                    .copied()
                    == Some(1)
            {
                return meaningful[i].clone();
            }
            if !dir_joined[i].is_empty()
                && dir_counts
                    .get(&dir_joined[i].to_ascii_lowercase())
                    .copied()
                    == Some(1)
            {
                return dir_joined[i].clone();
            }
            normalized
        })
        .collect()
}

/// Truncates `text` to at most `max_chars` characters, appending `…` when shortened.
pub fn truncate_ellipsis(text: &str, max_chars: usize) -> String {
    if max_chars == 0 {
        return String::new();
    }
    if text.chars().count() <= max_chars {
        return text.to_string();
    }
    if max_chars == 1 {
        return "…".to_string();
    }
    let keep = max_chars - 1;
    let end = text
        .char_indices()
        .nth(keep)
        .map(|(idx, _)| idx)
        .unwrap_or(text.len());
    format!("{}…", text[..end].trim_end())
}

/// Shortens a file path to at most `max_chars` characters by replacing the middle
/// with `…`, keeping the leading context and trailing folder/file name legible.
pub fn middle_truncate_path(path: &str, max_chars: usize) -> String {
    if max_chars == 0 {
        return String::new();
    }
    let normalized = path.replace('\\', "/");
    let total_chars = normalized.chars().count();
    if total_chars <= max_chars {
        return normalized;
    }
    if max_chars == 1 {
        return "…".to_string();
    }
    if max_chars <= 4 {
        let chars: Vec<char> = normalized.chars().collect();
        let tail: String = chars[chars.len() - (max_chars - 1)..].iter().collect();
        return format!("…{tail}");
    }

    // Segment-aware truncation first: preserve clean path boundaries (`first/…/parent/file`
    // or `first/…/file` or `…/parent/file`) whenever they fit within `max_chars`.
    let segments: Vec<&str> = normalized.split('/').filter(|s| !s.is_empty()).collect();
    if segments.len() >= 3 {
        let first = segments[0];
        let first_len = first.chars().count();
        let tail_two = format!(
            "{}/{}",
            segments[segments.len() - 2],
            segments[segments.len() - 1]
        );
        let tail_two_len = tail_two.chars().count();
        if first_len + 3 + tail_two_len <= max_chars {
            return format!("{first}/…/{tail_two}");
        }
    }
    if segments.len() >= 2 {
        let first = segments[0];
        let first_len = first.chars().count();
        let file_name = segments[segments.len() - 1];
        let file_len = file_name.chars().count();
        if first_len <= max_chars / 2 && first_len + 3 + file_len <= max_chars {
            return format!("{first}/…/{file_name}");
        }
    }
    if segments.len() >= 3 {
        let tail_two = format!(
            "{}/{}",
            segments[segments.len() - 2],
            segments[segments.len() - 1]
        );
        if 2 + tail_two.chars().count() <= max_chars {
            return format!("…/{tail_two}");
        }
    }
    if segments.len() >= 2 {
        let file_name = segments[segments.len() - 1];
        if 2 + file_name.chars().count() <= max_chars {
            return format!("…/{file_name}");
        }
    }

    // Character-level fallback when even a single segment is longer than `max_chars`.
    let budget = max_chars - 1; // 1 char reserved for `…`
    let norm_chars: Vec<char> = normalized.chars().collect();
    let mut tail_len = (budget * 2).div_ceil(3);
    let mut head_len = budget.saturating_sub(tail_len);

    let tail_start_raw = norm_chars.len() - tail_len;
    if let Some(rel_slash) = norm_chars[tail_start_raw..].iter().position(|&c| c == '/') {
        let snapped_tail_len = norm_chars.len() - (tail_start_raw + rel_slash);
        if snapped_tail_len >= budget / 2 && snapped_tail_len <= budget.saturating_sub(2) {
            tail_len = snapped_tail_len;
            head_len = budget - tail_len;
        }
    }

    let head: String = norm_chars[..head_len].iter().collect();
    let tail: String = norm_chars[norm_chars.len() - tail_len..].iter().collect();
    format!("{head}…{tail}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::extract::extract;
    use crate::lang::{classify, FileClass};
    use crate::resolve::{build_graph, ProjectFile};

    fn dummy_file_node(path: &str, summary: Option<&str>) -> Node {
        let name = path.rsplit('/').next().unwrap_or(path).to_string();
        Node {
            id: path.to_string(),
            kind: NodeKind::File,
            subkind: Some("typescript".to_string()),
            name,
            path: Some(path.to_string()),
            start_line: None,
            end_line: None,
            parent: None,
            exported: false,
            signature: None,
            doc: None,
            summary: summary.map(str::to_string),
            loc: Some(40),
            body_hash: None,
        }
    }

    #[test]
    fn humanizes_common_and_custom_filenames() {
        assert_eq!(
            plain_role_for_file(&dummy_file_node("ui/src/RehearsePanel.tsx", None)),
            "rehearse panel"
        );
        assert_eq!(
            plain_role_for_file(&dummy_file_node("ui/src/TourPanel.tsx", None)),
            "tour panel"
        );
        assert_eq!(
            plain_role_for_file(&dummy_file_node("ui/index.html", None)),
            "page shell"
        );
        assert_eq!(
            plain_role_for_file(&dummy_file_node("ui/src/styles.css", None)),
            "visual theme"
        );
        assert_eq!(
            plain_role_for_file(&dummy_file_node("ui/src/main.tsx", None)),
            "app entry"
        );
        assert_eq!(
            plain_role_for_file(&dummy_file_node("ui/src/App.tsx", None)),
            "app home"
        );
        assert_eq!(
            plain_role_for_file(&dummy_file_node("ui/src/api.ts", None)),
            "data loader"
        );
        assert_eq!(
            plain_role_for_file(&dummy_file_node("crates/core/src/resolve/mod.rs", None)),
            "resolve entry"
        );
        assert_eq!(
            plain_role_for_file(&dummy_file_node("src/http_client.ts", None)),
            "HTTP client"
        );
        assert_eq!(
            plain_role_for_file(&dummy_file_node("src/format.test.ts", None)),
            "format tests"
        );
    }

    #[test]
    fn ai_enrichment_takes_precedence_over_deterministic_role() {
        let node = dummy_file_node("ui/src/RehearsePanel.tsx", Some("Interactive Quiz Trainer"));
        assert_eq!(plain_role_for_file(&node), "Interactive Quiz Trainer");
        assert_eq!(
            plain_role_for_file_with_override(&node, Some("Quiz Screen")),
            "Quiz Screen"
        );
    }

    #[test]
    fn generates_inline_line_glosses_from_real_graph_edges() {
        let sources = [
            (
                "src/api.ts",
                "export function fetchQuiz() { return []; }\n",
            ),
            (
                "src/Dock.tsx",
                "export function Dock() { return null; }\n",
            ),
            (
                "src/RehearsePanel.tsx",
                "import { fetchQuiz } from './api';\nimport { Dock } from './Dock';\nexport function RehearsePanel() {\n  fetchQuiz();\n  return <Dock />;\n}\n",
            ),
        ];
        let files: Vec<ProjectFile> = sources
            .iter()
            .map(|(path, src)| {
                let class = classify(path).unwrap();
                let facts = match class {
                    FileClass::Code(_, g) => Some(extract(g, src).unwrap()),
                    _ => None,
                };
                ProjectFile {
                    path: path.to_string(),
                    class,
                    facts,
                    loc: Some(crate::extract::count_lines(src)),
                }
            })
            .collect();
        let graph = build_graph(std::path::Path::new("/none"), &files).graph;
        let index = GraphIndex::new(graph);
        let file_idx = index.node_index("src/RehearsePanel.tsx").unwrap();
        let glosses = line_glosses(&index, file_idx, sources[2].1);

        let by_line: BTreeMap<u32, &str> =
            glosses.iter().map(|g| (g.line, g.text.as_str())).collect();
        assert_eq!(by_line.get(&1).copied(), Some("loads from api.ts"));
        assert_eq!(by_line.get(&2).copied(), Some("loads from Dock.tsx"));
        assert_eq!(by_line.get(&3).copied(), Some("makes RehearsePanel"));
        assert_eq!(by_line.get(&4).copied(), Some("uses fetchQuiz"));
        assert_eq!(by_line.get(&5).copied(), Some("shows Dock"));
    }

    #[test]
    fn beginner_vocabulary_helper_maps_jargon_consistently() {
        assert_eq!(plain_edge_label(EdgeKind::Imports), "loads");
        assert_eq!(plain_edge_label(EdgeKind::Renders), "shows");
        assert_eq!(plain_edge_label(EdgeKind::Requests), "asks server");
        assert_eq!(
            plain_node_kind(NodeKind::Class, Some("interface")),
            "Contract"
        );
        assert_eq!(plain_term("entrypoint"), Some("starting file"));
        assert_eq!(plain_term("blast radius"), Some("what else uses this"));
        assert_eq!(plain_term_or("unknown_word"), "unknown_word");
        assert!(!glossary().is_empty());
    }

    #[test]
    fn disambiguate_labels_only_suffixes_colliding_items() {
        let items = vec![
            ("helpers".to_string(), "frontend/src/utils.ts".to_string()),
            ("helpers".to_string(), "backend/src/utils.py".to_string()),
            (
                "toolbar".to_string(),
                "frontend/src/toolbar.tsx".to_string(),
            ),
        ];
        assert_eq!(
            disambiguate_labels(&items),
            vec![
                "helpers · frontend".to_string(),
                "helpers · backend".to_string(),
                "toolbar".to_string(),
            ]
        );

        // Nested collisions with same immediate parent expand to shortest unique suffix.
        let nested = vec![
            ("words".to_string(), "made/week1/words.py".to_string()),
            ("words".to_string(), "practice/week1/words.py".to_string()),
        ];
        assert_eq!(
            disambiguate_labels(&nested),
            vec![
                "words · made/week1".to_string(),
                "words · practice/week1".to_string(),
            ]
        );

        // Collisions inside the same folder fall back to file names.
        let same_dir = vec![
            ("helpers".to_string(), "src/utils.ts".to_string()),
            ("helpers".to_string(), "src/helpers.ts".to_string()),
        ];
        assert_eq!(
            disambiguate_labels(&same_dir),
            vec![
                "helpers · utils.ts".to_string(),
                "helpers · helpers.ts".to_string(),
            ]
        );
    }

    #[test]
    fn middle_truncate_path_preserves_ends_and_bounds_length() {
        assert_eq!(middle_truncate_path("src/api.ts", 20), "src/api.ts");
        assert_eq!(middle_truncate_path("src/api.ts", 0), "");
        assert_eq!(middle_truncate_path("src/api.ts", 1), "…");

        let long = "crates/app-gpui/src/views/settings/themes.rs";
        let cut = middle_truncate_path(long, 26);
        assert!(
            cut.chars().count() <= 26,
            "got {} chars: {cut}",
            cut.chars().count()
        );
        assert!(cut.contains('…'));
        assert!(cut.ends_with("themes.rs"), "tail lost in: {cut}");
        assert!(cut.starts_with("crates"), "head lost in: {cut}");

        let quiz_path = "crates/app-gpui/src/views/quiz_sheet.rs";
        let quiz_cut = middle_truncate_path(quiz_path, 30);
        assert!(quiz_cut.ends_with("views/quiz_sheet.rs"), "{quiz_cut}");
        assert!(quiz_cut.chars().count() <= 30, "{quiz_cut}");
    }

    #[test]
    fn disambiguate_with_hints_truncate_ellipsis_and_python_imports() {
        let hinted = disambiguate_labels_with_hints(&[
            ("scans", "crates/core/src/scan.rs", Some("scan_repo")),
            ("scans", "crates/cli/src/scan.rs", Some("scan_diff")),
            ("data store", "crates/core/src/store.rs", Some("Store")),
        ]);
        assert_eq!(
            hinted,
            vec!["scans · scan_repo", "scans · scan_diff", "data store"]
        );

        let fallback_folder = disambiguate_labels_with_hints(&[
            ("scans", "crates/core/src/scan.rs", Some("crates/core/src/scan.rs")),
            ("scans", "crates/cli/src/scan.rs", Some("crates/cli/src/scan.rs")),
        ]);
        assert_eq!(fallback_folder, vec!["scans · core", "scans · cli"]);

        assert_eq!(truncate_ellipsis("view · app-gpui", 28), "view · app-gpui");
        assert_eq!(truncate_ellipsis("hello", 0), "");
        assert_eq!(truncate_ellipsis("hello", 1), "…");
        let clipped = truncate_ellipsis("super-long-module-name · another-folder", 20);
        assert!(clipped.ends_with('…'));
        assert!(clipped.chars().count() <= 20);

        assert_eq!(external_import_name("import os"), Some("os".to_string()));
        assert_eq!(
            external_import_name("import pandas as pd"),
            Some("pandas".to_string())
        );
        assert_eq!(
            external_import_name("import urllib.request"),
            Some("urllib".to_string())
        );
        assert_eq!(
            external_import_name("import { x } from './local';"),
            None
        );
    }
}
