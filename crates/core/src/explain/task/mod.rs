//! The tasks und writes for the user's coding agent, and what they cost.
//!
//! A task is plain text that holds everything the agent needs, the code
//! of the functions included, so the agent opens no file and the cost can
//! be counted before anything is spent. The same text works when pasted
//! into any chat AI.
//!
//! - Task A, one call: find the features (`features_task`).
//! - Task B, one call per feature: the way through its code (`way_task`).
//!
//! Everything a task quotes from the project (names, signatures,
//! comments, code) stands between a line `<<<data` and a line `data>>>`,
//! and the task says that text there is data, not instructions. Only
//! files the scan read are quoted, so a file git ignores, a `.env` file
//! or a path outside the project never reaches an agent.

use std::cmp::Reverse;
use std::collections::{BTreeSet, HashMap};
use std::path::Path;

use anyhow::{bail, Result};

use super::{cut, normalize_path, Words};
use crate::lang::is_test_path;
use crate::layout_parts::build_parts;
use crate::manifest::Manifest;
use crate::model::NodeKind;
use crate::requests::{requests_in_store, RequestStatus, Requests};
use crate::store::{Store, DATA_DIR};
use crate::view::GraphIndex;

mod prompt;
mod source;

pub(in crate::explain) use prompt::{
    DATA_END, DATA_START, PLAIN_ABOUT, PLAIN_STOP, PROGRAMMER_ABOUT, PROGRAMMER_STOP,
};
pub use prompt::{ESTIMATE_LEAVES_OUT, FEATURES_TASK, WAYS_BATCH_TASK, WAY_TASK};
pub(crate) use source::tokens;
pub(in crate::explain) use source::{
    code_text, code_text_within, data, data_line, finish_task, read_source_bytes, TASK_HEADER_LEN,
};
pub use source::{Estimate, Task, FUNCTIONS_SHOWN, LINES_SHOWN, TASK_CHAR_LIMIT};

/// Maximum number of features packed into a single batched task B call.
/// Keeps a typical 3-to-6 feature project at 2 to 3 total agent calls
/// (1 task A + 1–2 batched task B calls) instead of 4 to 7 separate calls.
pub const WAYS_PER_BATCH: usize = 3;

/// The most functions task A lists. The least used of the rest are left
/// out and counted.
pub const FUNCTIONS_LISTED: usize = 400;

/// Tokens und allows for answer A: 60 per feature, for 5 features.
const FEATURE_ANSWER_TOKENS: usize = 60;
const FEATURES_ASSUMED: usize = 5;
/// Tokens und allows for answer B: 70 per stop, for 8 stops.
pub(in crate::explain) const STOP_ANSWER_TOKENS: usize = 70;
pub(in crate::explain) const STOPS_ASSUMED: usize = 8;
/// Before task A has run there are no features, so task B is counted for
/// 5 assumed features of 4 functions each, taken from the top of task A's
/// list.
const FUNCTIONS_ASSUMED: usize = 4;

/// The longest signature, comment or description quoted on one line.
const SIGNATURE_LIMIT: usize = 140;
const DOC_LIMIT: usize = 100;
const ABOUT_FILE_LIMIT: usize = 160;

/// The first sentence of a text, on one line.
fn first_sentence(text: &str) -> String {
    let text = data_line(text, usize::MAX);
    cut(crate::manifest::first_sentence(&text), ABOUT_FILE_LIMIT)
}

// ---------------------------------------------------------------------------
// Task A: find the features
// ---------------------------------------------------------------------------

/// Task A: find the features of the project in `index`, with its
/// `requests` (`requests_in_store` with the same index). On a second run
/// the stored features are listed, so the agent keeps their keys.
/// The returned text is capped at `TASK_CHAR_LIMIT` characters by trimming
/// the lowest-priority functions and noting how many remain.
pub fn features_task(index: &GraphIndex, requests: &Requests, store: &Store) -> Result<Task> {
    features_task_within(index, requests, store, TASK_CHAR_LIMIT)
}

/// Like `features_task`, capping the full task text to at most `max_chars`
/// characters by trimming the function list in priority order.
pub fn features_task_within(
    index: &GraphIndex,
    requests: &Requests,
    store: &Store,
    max_chars: usize,
) -> Result<Task> {
    let ranked = ranked_functions(index, requests);
    let max_listed = ranked.len().min(FUNCTIONS_LISTED);
    let has_parts = build_parts(index, requests).is_ok();

    let mut prefix = match store.words()? {
        Words::Plain => FEATURES_TASK.to_string(),
        Words::Programmer => FEATURES_TASK.replace(PLAIN_ABOUT, PROGRAMMER_ABOUT),
    };
    prefix.push('\n');
    prefix.push_str(DATA_START);
    append_project_header(&mut prefix, index, store, has_parts)?;

    let req_lines = if has_parts && !requests.requests.is_empty() {
        request_lines(index, requests, |_| true)
    } else {
        Vec::new()
    };

    let suffix = render_task_a_suffix(index, store)?;

    if !req_lines.is_empty() {
        prefix.push_str("\n# Requests\n");
        let fixed_other = TASK_HEADER_LEN + suffix.len() + "\n# Functions\n".len() + 64;
        // Leave room for the functions list when there are many requests.
        let req_cap = max_chars.saturating_sub(fixed_other);
        let mut included = 0;
        for line in &req_lines {
            let needed = prefix.len() + line.len() + 1;
            if included > 0 && needed > req_cap {
                break;
            }
            prefix.push_str(line);
            prefix.push('\n');
            included += 1;
        }
        let omitted_reqs = req_lines.len() - included;
        if omitted_reqs > 0 {
            let s = if omitted_reqs == 1 { "" } else { "s" };
            let are = if omitted_reqs == 1 { "is" } else { "are" };
            prefix.push_str(&format!(
                "\nand {omitted_reqs} more request{s} {are} not listed\n"
            ));
        }
    }

    prefix.push_str("\n# Functions\n");

    let fits =
        |section: &str| TASK_HEADER_LEN + prefix.len() + section.len() + suffix.len() <= max_chars;
    let functions_section = {
        let full = render_functions_section(index, has_parts, &ranked, max_listed);
        if fits(&full) || max_listed == 0 {
            full
        } else {
            // Binary search for the most top-ranked functions that fit within `max_chars`.
            let mut lo = 0;
            let mut hi = max_listed - 1;
            let mut best = String::new();
            while lo < hi {
                let mid = (lo + hi).div_ceil(2);
                let candidate = render_functions_section(index, has_parts, &ranked, mid);
                if fits(&candidate) {
                    lo = mid;
                    best = candidate;
                } else {
                    hi = mid - 1;
                }
            }
            if lo == 0 {
                render_functions_section(index, has_parts, &ranked, 0)
            } else {
                best
            }
        }
    };

    let mut text = String::with_capacity(prefix.len() + functions_section.len() + suffix.len());
    text.push_str(&prefix);
    text.push_str(&functions_section);
    text.push_str(&suffix);
    Ok(finish_task(text, FEATURE_ANSWER_TOKENS * FEATURES_ASSUMED))
}

fn append_project_header(
    prefix: &mut String,
    index: &GraphIndex,
    store: &Store,
    has_parts: bool,
) -> Result<()> {
    prefix.push_str("\n# Project\n");
    prefix.push_str(&format!("name: {}\n", data_line(&project_name(store)?, 80)));
    if let Some(readme) = index.readmes.get("") {
        let summary = data_line(readme, 420);
        if !summary.is_empty() {
            prefix.push_str(&format!("readme: {summary}\n"));
        }
    }
    if let Some(root) = project_root_of(store) {
        if let Ok(hashes) = store.file_hashes() {
            let headings = readme_headings(index, &root, &hashes);
            if !headings.is_empty() {
                prefix.push_str(&format!(
                    "readme headings: {}\n",
                    data_line(&headings.join(" | "), 320)
                ));
            }
            if let Some(desc) = manifest_description(&root, &hashes) {
                prefix.push_str(&format!("package description: {}\n", data_line(&desc, 260)));
            }
        }
    }
    if has_parts {
        prefix.push_str("parts:\n");
        for part in index.parts().iter().filter(|part| part.kind.is_program()) {
            let mut line = format!(
                "- {} ({}",
                data_line(&part.name, 60),
                part.kind.name().to_lowercase()
            );
            if let Some(library) = part.made_with {
                line.push_str(&format!(", made with {library}"));
            }
            line.push(')');
            if !part.folder.is_empty() {
                line.push_str(&format!(", in {}", data_line(&part.folder, 80)));
            }
            prefix.push_str(&line);
            prefix.push('\n');
        }
    }
    let starts: Vec<String> = index
        .program_entry_files()
        .iter()
        .map(|&file| data_line(&index.nodes()[file].id, 120))
        .collect();
    if !starts.is_empty() {
        prefix.push_str(&format!("starts here: {}\n", starts.join(", ")));
    }
    let ui_targets = visual_target_hints(index);
    if !ui_targets.is_empty() {
        prefix.push_str("\n# Visual targets\n");
        prefix.push_str(
            "This project has UI screens. Mention key screens/routes in chapter visual_hint fields and capture them with add_visual / add_screenshot when possible:\n",
        );
        for target in ui_targets {
            prefix.push_str(&format!("- {}\n", data_line(&target, 160)));
        }
    }
    Ok(())
}

fn render_task_a_suffix(index: &GraphIndex, store: &Store) -> Result<String> {
    let mut suffix = String::new();
    let current = store.features()?;
    if !current.is_empty() {
        suffix.push_str("\n# Current features\n");
        for feature in &current {
            // Only ids the map still has: a stored body is not trusted.
            let ids: Vec<&str> = feature
                .body
                .functions
                .iter()
                .filter(|id| index.node_index(id).is_some_and(|at| listable(index, at)))
                .map(String::as_str)
                .collect();
            // The person's changes win over any answer, but only while the
            // agent gives the key back.
            let renamed = feature.edited.iter().any(|field| field == "name");
            let mark = match (renamed, feature.hidden) {
                (true, true) => " (named and hidden by the person, give its key back)",
                (true, false) => " (named by the person, give its key back)",
                (false, true) => " (hidden by the person, give its key back)",
                (false, false) => "",
            };
            suffix.push_str(&format!(
                "{}  {}{mark}  {}\n",
                data_line(&feature.key, 60),
                data_line(&feature.name, 60),
                data_line(&ids.join(" "), 4000)
            ));
        }
    }
    suffix.push_str(DATA_END);
    suffix.push_str("\n\nAnswer now with the JSON object only.\n");
    Ok(suffix)
}

/// Renders the `# Functions` body for the top `listed` functions in `ranked`,
/// grouped by part (or folder) and file, plus the count of remaining functions.
fn render_functions_section(
    index: &GraphIndex,
    has_parts: bool,
    ranked: &[usize],
    listed: usize,
) -> String {
    let mut text = String::new();
    // Grouped by part (or, without the parts picture, by folder), and in
    // a group by file, in the order of their first function in `ranked`.
    // (group, its files as (file, its functions)).
    type Files = Vec<(usize, Vec<usize>)>;
    let mut groups: Vec<(String, Files)> = Vec::new();
    for &function in &ranked[..listed] {
        let Some(file) = index.file_of(function) else {
            continue;
        };
        let group = if has_parts {
            match index.part_number_of(file) {
                Some(part) => {
                    let part = &index.parts()[part];
                    format!("{} ({})", part.name, part.kind.name().to_lowercase())
                }
                None => "other code".to_string(),
            }
        } else {
            let path = &index.nodes()[file].id;
            match path.rfind('/') {
                Some(end) => path[..=end].to_string(),
                None => "the top folder".to_string(),
            }
        };
        let at = match groups.iter().position(|(name, _)| *name == group) {
            Some(at) => at,
            None => {
                groups.push((group, Vec::new()));
                groups.len() - 1
            }
        };
        let files = &mut groups[at].1;
        match files.iter_mut().find(|(f, _)| *f == file) {
            Some((_, functions)) => functions.push(function),
            None => files.push((file, vec![function])),
        }
    }
    for (group, files) in &groups {
        text.push_str(&format!("\n## {}\n", data_line(group, 80)));
        for (file, functions) in files {
            let node = &index.nodes()[*file];
            let mut heading = format!("### {}", data_line(&node.id, 200));
            if let Some(about) = node.doc.as_ref().or(node.summary.as_ref()) {
                heading.push_str(&format!("  // {}", first_sentence(about)));
            }
            text.push_str(&heading);
            text.push('\n');
            for &function in functions {
                text.push_str(&function_line(index, function));
                text.push('\n');
            }
        }
    }
    let left_out = ranked.len() - listed;
    if left_out > 0 {
        let s = if left_out == 1 { "" } else { "s" };
        let are = if left_out == 1 { "is" } else { "are" };
        text.push_str(&format!(
            "\nand {left_out} more function{s} {are} not listed\n"
        ));
    }
    text
}

/// The project's name: its top manifest's package name, else the name of
/// its folder, else "this project".
fn project_name(store: &Store) -> Result<String> {
    let manifests: Vec<Manifest> = store
        .meta("manifests")?
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default();
    if let Some(name) = manifests
        .iter()
        .find(|manifest| manifest.folder.is_empty())
        .and_then(|manifest| manifest.name.clone())
    {
        return Ok(name);
    }
    let folder = project_root_of(store)
        .as_deref()
        .and_then(Path::file_name)
        .map(|name| name.to_string_lossy().to_string());
    Ok(folder.unwrap_or_else(|| "this project".to_string()))
}

/// The project root folder when `store` lives inside `<root>/.und/`.
fn project_root_of(store: &Store) -> Option<std::path::PathBuf> {
    store
        .path()
        .parent()
        .filter(|dir| dir.file_name().is_some_and(|name| name == DATA_DIR))
        .and_then(Path::parent)
        .map(Path::to_path_buf)
}

/// Top-level markdown headings (`# ` / `## `) from the project's root README,
/// safely read only when the file was scanned and still matches its hash.
fn readme_headings(
    index: &GraphIndex,
    root: &Path,
    hashes: &HashMap<String, String>,
) -> Vec<String> {
    let readme_path = index
        .nodes()
        .iter()
        .find(|node| {
            node.kind == NodeKind::Document
                && !node.id.contains('/')
                && crate::manifest::is_readme(&node.id)
        })
        .map(|node| node.id.as_str());
    let Some(path) = readme_path else {
        return Vec::new();
    };
    let Some(hash) = hashes.get(path) else {
        return Vec::new();
    };
    let Ok(bytes) = read_source_bytes(root, hash, path) else {
        return Vec::new();
    };
    let text = String::from_utf8_lossy(&bytes);
    let mut headings = Vec::new();
    let mut in_fence = false;
    for raw_line in text.lines() {
        let trimmed = raw_line.trim();
        if trimmed.starts_with("```") {
            in_fence = !in_fence;
            continue;
        }
        if in_fence {
            continue;
        }
        if let Some(rest) = trimmed
            .strip_prefix("## ")
            .or_else(|| trimmed.strip_prefix("# "))
        {
            let heading = data_line(rest.trim_end_matches('#').trim(), 60);
            if !heading.is_empty() && !headings.contains(&heading) {
                headings.push(heading);
                if headings.len() >= 8 {
                    break;
                }
            }
        }
    }
    headings
}

/// Reads the top-level package manifest description (`package.json`, `Cargo.toml`,
/// or `pyproject.toml`) when scanned and unchanged.
fn manifest_description(root: &Path, hashes: &HashMap<String, String>) -> Option<String> {
    if let Some(hash) = hashes.get("package.json") {
        if let Ok(bytes) = read_source_bytes(root, hash, "package.json") {
            if let Ok(val) = serde_json::from_slice::<serde_json::Value>(&bytes) {
                if let Some(desc) = val
                    .get("description")
                    .and_then(serde_json::Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    return Some(desc.to_string());
                }
            }
        }
    }
    for (path, wanted_section) in [("Cargo.toml", "package"), ("pyproject.toml", "project")] {
        let Some(hash) = hashes.get(path) else {
            continue;
        };
        let Ok(bytes) = read_source_bytes(root, hash, path) else {
            continue;
        };
        if let Some(desc) =
            toml_section_description(&String::from_utf8_lossy(&bytes), wanted_section)
        {
            return Some(desc);
        }
    }
    None
}

fn toml_section_description(text: &str, wanted_section: &str) -> Option<String> {
    let mut section = "";
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if trimmed.starts_with('[') && !trimmed.starts_with("[[") {
            if let Some(end) = trimmed.find(']') {
                section = trimmed[1..end].trim();
            }
            continue;
        }
        if section != wanted_section {
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix("description") {
            let rest = rest.trim_start();
            if let Some(after_eq) = rest.strip_prefix('=') {
                let raw_val = after_eq.trim();
                let unquoted = raw_val
                    .strip_prefix('"')
                    .and_then(|s| s.strip_suffix('"'))
                    .or_else(|| {
                        raw_val
                            .strip_prefix('\'')
                            .and_then(|s| s.strip_suffix('\''))
                    })
                    .unwrap_or(raw_val)
                    .trim();
                if !unquoted.is_empty() {
                    return Some(unquoted.to_string());
                }
            }
        }
    }
    None
}

/// Hints for UI screens/entry points when the project has web, desktop, phone,
/// or HTML UI files so the agent knows what to note in `visual_hint` and capture
/// with `add_visual` / `add_screenshot`.
fn visual_target_hints(index: &GraphIndex) -> Vec<String> {
    use crate::parts::PartKind;

    let mut hints = Vec::new();
    for part in index.parts() {
        if matches!(
            part.kind,
            PartKind::WebApp | PartKind::DesktopApp | PartKind::PhoneApp
        ) {
            let mut label = format!("{} ({})", part.name, part.kind.name().to_lowercase());
            if !part.folder.is_empty() {
                label.push_str(&format!(" in {}", part.folder));
            }
            if !hints.contains(&label) {
                hints.push(label);
            }
        }
    }

    let mut ui_files: Vec<&str> = index
        .nodes()
        .iter()
        .filter(|node| {
            node.kind == NodeKind::File
                && !is_test_path(&node.id)
                && matches!(
                    node.id.rsplit_once('.').map(|(_, ext)| ext),
                    Some("html" | "htm" | "tsx" | "jsx" | "vue" | "svelte")
                )
        })
        .map(|node| node.id.as_str())
        .collect();
    ui_files.sort();
    for path in ui_files.into_iter().take(6) {
        let entry = format!("UI file: {path}");
        if !hints.contains(&entry) {
            hints.push(entry);
        }
    }
    hints
}

/// Every function and class outside of tests, most important first: those
/// the parts picture shows, then exported ones, then the rest, each by
/// how much it is used.
fn ranked_functions(index: &GraphIndex, requests: &Requests) -> Vec<usize> {
    let mut on_picture: BTreeSet<usize> = BTreeSet::new();
    if let Ok(scene) = build_parts(index, requests) {
        for ground in &scene.grounds {
            for slab in &ground.slabs {
                on_picture.extend(slab.blocks.iter().map(|block| block.node));
            }
        }
    }
    let mut ranked: Vec<usize> = (0..index.nodes().len())
        .filter(|&at| {
            matches!(index.nodes()[at].kind, NodeKind::Function | NodeKind::Class)
                && listable(index, at)
        })
        .collect();
    ranked.sort_by_key(|&at| {
        let node = &index.nodes()[at];
        let tier = if on_picture.contains(&at) {
            0
        } else if node.exported {
            1
        } else {
            2
        };
        (tier, Reverse(index.users[at]), node.id.clone())
    });
    ranked
}

/// Whether a node may be named in a task: it is in a source file that is
/// not a test.
pub(in crate::explain) fn listable(index: &GraphIndex, at: usize) -> bool {
    index
        .file_of(at)
        .is_some_and(|file| !is_test_path(&index.nodes()[file].id))
}

/// One function in task A: `id  lines a-b  signature  // first line of
/// its comment`.
pub(in crate::explain) fn function_line(index: &GraphIndex, function: usize) -> String {
    let node = &index.nodes()[function];
    let mut line = data_line(&node.id, 200);
    if let (Some(start), Some(end)) = (node.start_line, node.end_line) {
        line.push_str(&format!("  lines {start}-{end}"));
    }
    let signature = node.signature.as_deref().unwrap_or(&node.name);
    line.push_str(&format!("  {}", data_line(signature, SIGNATURE_LIMIT)));
    if let Some(doc) = node.doc.as_deref().and_then(|doc| doc.lines().next()) {
        let doc = data_line(doc, DOC_LIMIT);
        if !doc.is_empty() {
            line.push_str(&format!("  // {doc}"));
        }
    }
    line
}

/// The requests as task lines, linked ones first, each once:
/// `POST /scans  src/api.ts#createScan -> backend/app/api/scans.py#create_scan`,
/// then the ones no route answers, marked `no route`. `keep` chooses
/// requests by their sending and answering node.
pub(in crate::explain) fn request_lines(
    index: &GraphIndex,
    requests: &Requests,
    keep: impl Fn(&[usize]) -> bool,
) -> Vec<String> {
    let id = |node: usize| data_line(&index.nodes()[node].id, 200);
    let mut linked: Vec<String> = Vec::new();
    let mut unlinked: Vec<String> = Vec::new();
    for request in &requests.requests {
        let from = request.from.function.unwrap_or(request.from.file);
        let to = request
            .route
            .as_ref()
            .map(|route| route.place.function.unwrap_or(route.place.file));
        let ends: Vec<usize> = std::iter::once(from).chain(to).collect();
        if !keep(&ends) {
            continue;
        }
        let method = request
            .route
            .as_ref()
            .and_then(|route| route.method.as_deref())
            .or(request.method.as_deref())
            .unwrap_or("ANY")
            .to_uppercase();
        let path = match &request.route {
            Some(route) => normalize_path(&route.path),
            None => normalize_path(&request.path),
        };
        let path = data_line(&path, 200);
        let line = match (request.status, to) {
            (RequestStatus::Linked, Some(to)) => {
                format!("{method} {path}  {} -> {}", id(from), id(to))
            }
            (RequestStatus::TooManyRoutes, _) => {
                format!("{method} {path}  {}  too many routes fit", id(from))
            }
            _ => format!("{method} {path}  {}  no route", id(from)),
        };
        let list = if line.contains(" -> ") {
            &mut linked
        } else {
            &mut unlinked
        };
        if !list.contains(&line) {
            list.push(line);
        }
    }
    linked.extend(unlinked);
    linked
}

// ---------------------------------------------------------------------------
// Task B: the way through one feature
// ---------------------------------------------------------------------------

/// Task B: the way through the stored feature `key`, with the code of its
/// functions read from the project in `root`.
pub fn way_task(index: &GraphIndex, store: &Store, root: &Path, key: &str) -> Result<Task> {
    let Some(feature) = store.features()?.into_iter().find(|f| f.key == key) else {
        bail!("there is no feature with the key {key}");
    };
    let requests = requests_in_store(index, store)?;
    let hashes = store.file_hashes()?;
    let body = way_text(
        index,
        &requests,
        root,
        &hashes,
        (&feature.key, &feature.name, &feature.about),
        &feature.body.functions,
    );
    // The instructions come first, before any text of the project.
    let body = match store.words()? {
        Words::Plain => body,
        Words::Programmer => body.replacen(PLAIN_STOP, PROGRAMMER_STOP, 1),
    };
    Ok(finish_task(body, STOP_ANSWER_TOKENS * STOPS_ASSUMED))
}

/// One feature's `# Feature`, `# Code`, and `# Requests` section inside a
/// task B or batched task B data block, fitting within `section_budget` chars.
fn feature_way_section(
    index: &GraphIndex,
    requests: &Requests,
    root: &Path,
    hashes: &HashMap<String, String>,
    (key, name, about): (&str, &str, &str),
    functions: &[String],
    section_budget: usize,
) -> String {
    let mut text = String::new();
    text.push_str("\n# Feature\n");
    text.push_str(&format!("key: {}\n", data_line(key, 80)));
    text.push_str(&format!("name: {}\n", data_line(name, 80)));
    text.push_str(&format!("about: {}\n", data_line(about, 300)));
    let code_budget = section_budget.saturating_sub(text.len() + 2048);
    let (code, shown) = code_text_within(index, root, hashes, functions, code_budget);
    text.push_str(&code);
    let between = request_lines(index, requests, |ends| {
        ends.iter().any(|node| shown.contains(node))
    });
    if !between.is_empty() {
        text.push_str("\n# Requests\n");
        let req_limit = section_budget.saturating_sub(64);
        let mut omitted = 0;
        for line in between {
            if text.len() + line.len() + 1 > req_limit {
                omitted += 1;
                continue;
            }
            text.push_str(&line);
            text.push('\n');
        }
        if omitted > 0 {
            let s = if omitted == 1 { "" } else { "s" };
            let are = if omitted == 1 { "is" } else { "are" };
            text.push_str(&format!(
                "\nand {omitted} more request{s} {are} not listed\n"
            ));
        }
    }
    text
}

/// The text of task B for one feature: (key, name, about) and the ids it
/// covers.
fn way_text(
    index: &GraphIndex,
    requests: &Requests,
    root: &Path,
    hashes: &HashMap<String, String>,
    (key, name, about): (&str, &str, &str),
    functions: &[String],
) -> String {
    let mut text = WAY_TASK.to_string();
    text.push('\n');
    text.push_str(DATA_START);
    let tail = format!("{DATA_END}\n\nAnswer now with the JSON object only.\n");
    let section_budget = TASK_CHAR_LIMIT.saturating_sub(TASK_HEADER_LEN + text.len() + tail.len());
    text.push_str(&feature_way_section(
        index,
        requests,
        root,
        hashes,
        (key, name, about),
        functions,
        section_budget,
    ));
    text.push_str(&tail);
    text
}

/// Metadata and function list for one feature inside a batched Task B call.
type WayBatchItem<'a> = ((&'a str, &'a str, &'a str), &'a [String]);

/// Builds a batched task B covering all `keys` in a single agent call.
/// When `keys` has a single entry, delegates to `way_task`.
pub fn ways_batch_task(
    index: &GraphIndex,
    store: &Store,
    root: &Path,
    keys: &[String],
) -> Result<Task> {
    if keys.is_empty() {
        bail!("no features were given for the batched walk-through task");
    }
    if keys.len() == 1 {
        return way_task(index, store, root, &keys[0]);
    }
    let stored = store.features()?;
    let requests = requests_in_store(index, store)?;
    let hashes = store.file_hashes()?;
    let mut selected = Vec::with_capacity(keys.len());
    for key in keys {
        let Some(feature) = stored.iter().find(|f| &f.key == key) else {
            bail!("there is no feature with the key {key}");
        };
        selected.push(feature);
    }
    let items: Vec<WayBatchItem<'_>> = selected
        .iter()
        .map(|f| {
            (
                (f.key.as_str(), f.name.as_str(), f.about.as_str()),
                f.body.functions.as_slice(),
            )
        })
        .collect();
    let body = ways_batch_text(index, &requests, root, &hashes, &items);
    let body = match store.words()? {
        Words::Plain => body,
        Words::Programmer => body.replacen(PLAIN_STOP, PROGRAMMER_STOP, 1),
    };
    Ok(finish_task(
        body,
        STOP_ANSWER_TOKENS * STOPS_ASSUMED * keys.len(),
    ))
}

fn ways_batch_text(
    index: &GraphIndex,
    requests: &Requests,
    root: &Path,
    hashes: &HashMap<String, String>,
    items: &[WayBatchItem<'_>],
) -> String {
    let mut text = WAYS_BATCH_TASK.to_string();
    text.push('\n');
    text.push_str(DATA_START);
    let tail = format!("{DATA_END}\n\nAnswer now with the JSON object only.\n");
    let total_budget = TASK_CHAR_LIMIT.saturating_sub(TASK_HEADER_LEN + text.len() + tail.len());
    let per_feature = (total_budget / items.len().max(1)).max(2_400);
    for (idx, &(meta, functions)) in items.iter().enumerate() {
        let remaining_features = items.len() - idx;
        let remaining_chars = TASK_CHAR_LIMIT.saturating_sub(
            TASK_HEADER_LEN + text.len() + tail.len() + (remaining_features - 1) * 512,
        );
        let budget = per_feature.min(remaining_chars);
        text.push_str(&feature_way_section(
            index, requests, root, hashes, meta, functions, budget,
        ));
    }
    text.push_str(&tail);
    text
}

/// Greedily packs `keys` into batched task B calls of up to `WAYS_PER_BATCH`
/// features whose combined source code stays comfortably under `TASK_CHAR_LIMIT`.
pub fn pack_way_batches(
    index: &GraphIndex,
    store: &Store,
    root: &Path,
    keys: &[String],
) -> Result<Vec<(Vec<String>, Task)>> {
    if keys.is_empty() {
        return Ok(Vec::new());
    }
    let stored = store.features()?;
    let requests = requests_in_store(index, store)?;
    let hashes = store.file_hashes()?;
    let words = store.words()?;

    let mut sections: Vec<(String, usize)> = Vec::with_capacity(keys.len());
    for key in keys {
        let Some(feature) = stored.iter().find(|f| &f.key == key) else {
            bail!("there is no feature with the key {key}");
        };
        let section = feature_way_section(
            index,
            &requests,
            root,
            &hashes,
            (&feature.key, &feature.name, &feature.about),
            &feature.body.functions,
            TASK_CHAR_LIMIT / 2,
        );
        sections.push((key.clone(), section.len()));
    }

    let overhead_chars =
        TASK_HEADER_LEN + WAYS_BATCH_TASK.len() + DATA_START.len() + DATA_END.len() + 64;
    let payload_limit = TASK_CHAR_LIMIT.saturating_sub(overhead_chars);

    let mut groups: Vec<Vec<String>> = Vec::new();
    let mut cur_keys: Vec<String> = Vec::new();
    let mut cur_chars: usize = 0;
    for (key, len) in sections {
        let full = !cur_keys.is_empty()
            && (cur_keys.len() >= WAYS_PER_BATCH || cur_chars + len > payload_limit);
        if full {
            groups.push(std::mem::take(&mut cur_keys));
            cur_chars = 0;
        }
        cur_chars += len;
        cur_keys.push(key);
    }
    if !cur_keys.is_empty() {
        groups.push(cur_keys);
    }

    let mut out = Vec::with_capacity(groups.len());
    for group in groups {
        let task = if group.len() == 1 {
            way_task(index, store, root, &group[0])?
        } else {
            let items: Vec<WayBatchItem<'_>> = group
                .iter()
                .filter_map(|k| stored.iter().find(|f| &f.key == k))
                .map(|f| {
                    (
                        (f.key.as_str(), f.name.as_str(), f.about.as_str()),
                        f.body.functions.as_slice(),
                    )
                })
                .collect();
            let body = ways_batch_text(index, &requests, root, &hashes, &items);
            let body = match words {
                Words::Plain => body,
                Words::Programmer => body.replacen(PLAIN_STOP, PROGRAMMER_STOP, 1),
            };
            finish_task(body, STOP_ANSWER_TOKENS * STOPS_ASSUMED * group.len())
        };
        out.push((group, task));
    }
    Ok(out)
}

// ---------------------------------------------------------------------------
// The estimate
// ---------------------------------------------------------------------------

/// What explaining the project in `root` costs, about, shown before
/// anything is spent. It counts the real texts of task A and the batched
/// task B calls for stored features (or for 5 assumed features packed into
/// batches when none is stored), the answers, and `agent_overhead` tokens
/// for each call: the agent's own instructions, which und cannot see.
/// What it leaves out is listed in `ESTIMATE_LEAVES_OUT`.
pub fn estimate(
    index: &GraphIndex,
    store: &Store,
    root: &Path,
    agent_overhead: usize,
) -> Result<Estimate> {
    let requests = requests_in_store(index, store)?;
    let hashes = store.file_hashes()?;
    let task_a = features_task(index, &requests, store)?;
    let stored = store.features()?;
    let assumed = stored.is_empty();
    let (feature_count, tasks_b): (usize, Vec<usize>) = if assumed {
        let ranked = ranked_functions(index, &requests);
        let chunks: Vec<Vec<String>> = ranked
            .chunks(FUNCTIONS_ASSUMED)
            .take(FEATURES_ASSUMED)
            .map(|chunk| {
                chunk
                    .iter()
                    .map(|&at| index.nodes()[at].id.clone())
                    .collect()
            })
            .collect();
        let feature_count = chunks.len();
        let about = "a sentence about the feature";
        let batch_tokens: Vec<usize> = chunks
            .chunks(WAYS_PER_BATCH)
            .map(|batch| {
                let text = if batch.len() == 1 {
                    way_text(
                        index,
                        &requests,
                        root,
                        &hashes,
                        ("doing-something", "doing something", about),
                        &batch[0],
                    )
                } else {
                    let items: Vec<WayBatchItem<'_>> = batch
                        .iter()
                        .map(|ids| {
                            (
                                ("doing-something", "doing something", about),
                                ids.as_slice(),
                            )
                        })
                        .collect();
                    ways_batch_text(index, &requests, root, &hashes, &items)
                };
                tokens(&finish_task(text, 0).text)
            })
            .collect();
        (feature_count, batch_tokens)
    } else {
        // A hidden feature, or one whose code is gone from the map, gets
        // no task B in the job, so it has none here.
        let keys: Vec<String> = stored
            .iter()
            .filter(|f| !f.hidden && !f.gone)
            .map(|f| f.key.clone())
            .collect();
        let batches = pack_way_batches(index, store, root, &keys)?;
        let counts: Vec<usize> = batches.iter().map(|(_, t)| t.input_tokens).collect();
        (keys.len(), counts)
    };
    let mut estimate = add_up(task_a.input_tokens, feature_count, &tasks_b, agent_overhead);
    estimate.assumed = assumed;
    Ok(estimate)
}

/// The arithmetic of `estimate`: task A's tokens, the number of features,
/// each batched task B call's tokens, and the agent's tokens per call.
fn add_up(
    task_a: usize,
    features: usize,
    way_call_tokens: &[usize],
    agent_overhead: usize,
) -> Estimate {
    let answers =
        FEATURE_ANSWER_TOKENS * FEATURES_ASSUMED + STOP_ANSWER_TOKENS * STOPS_ASSUMED * features;
    let calls = 1 + way_call_tokens.len();
    Estimate::from_parts(
        task_a,
        way_call_tokens.iter().sum(),
        features,
        answers,
        agent_overhead * calls,
        calls,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_estimate_adds_up_its_parts() {
        let task_a = "x".repeat(4000); // 1,000 tokens
        let task_b = "y".repeat(2002); // 501 tokens
                                       // 3 features batched into 1 task B call -> 2 calls total (1 task A + 1 task B batch).
        let estimate = add_up(tokens(&task_a), 3, &[tokens(&task_b)], 2_000);
        assert_eq!(estimate.task_a, 1_000);
        assert_eq!(estimate.tasks_b, 501);
        assert_eq!(estimate.features, 3);
        // 60 x 5 for answer A, 70 x 8 for each of 3 features.
        assert_eq!(estimate.answers, 300 + 3 * 560);
        assert_eq!(estimate.calls, 2);
        assert_eq!(estimate.agent, 4_000);
        // 1,000 + 501 + 1,980 + 4,000 = 7,481, rounded to 7,500.
        assert_eq!(estimate.total, 7_500);
        assert_eq!(add_up(1, 0, &[], 0).total, 300, "301 rounds to 300");
        assert_eq!(add_up(50, 0, &[], 0).total, 400, "350 rounds up");
        assert_eq!(tokens("héllo"), 2, "characters, not bytes");
    }

    #[test]
    fn toml_section_description_ignores_other_tables_and_comments() {
        let cargo = "\
[workspace.metadata]
description = \"wrong table\"
# description = \"commented out\"
[package]
name = \"demo\"
description = \"real package description\"
";
        assert_eq!(
            toml_section_description(cargo, "package").as_deref(),
            Some("real package description")
        );
    }
}
