//! AI descriptions, kept cheap.
//!
//! The scan itself uses no AI. This module finds the source files that
//! still have no description, and packs what an AI needs to write one
//! (names and headers of functions, not the code) into a few work lists.
//! The answers come back through `apply`, which checks and stores them.
//!
//! A description is tied to the content of its file. It is asked for
//! again only when the file changes.
//!
//! Groups of files on the map can get a name the same way. A name is tied
//! to the files of its group, and asked for again when one joins or
//! leaves.

use std::collections::{BTreeSet, HashMap};
use std::path::{Component, Path, PathBuf};

use anyhow::{bail, Result};
use serde::{Deserialize, Serialize};

use crate::explain::{find_answer, strip_controls, Refused};

use crate::lang::is_test_path;
use crate::model::{EdgeKind, GroupName, NodeKind};
use crate::store::Store;
use crate::tour::TourStep;
use crate::view::{GraphIndex, GroupInfo};

/// One work list holds at most this many files and tokens. 500 files of
/// ordinary size fit in about 7 lists.
const BATCH_FILES: usize = 80;
const BATCH_TOKENS: usize = 12_000;
/// Tokens an AI writes for one description.
const ANSWER_TOKENS: usize = 50;
/// The longest description that is accepted, in characters.
pub const SUMMARY_LIMIT: usize = 300;
const SYMBOLS_SHOWN: usize = 20;
const METHODS_SHOWN: usize = 8;
const USES_SHOWN: usize = 8;

/// The instructions at the top of every work list.
const TASK: &str = "Write one description for each file listed below.\n\
A description is 1 or 2 plain sentences (at most 200 characters) that say what the file is for. \
Write for someone who is new to programming: no jargon, no file names, do not start with \"This file\".\n\
Do not open the files. Everything you need is listed.\n\
Answer with JSON only, in this shape:\n\
{\"summaries\":[{\"path\":\"the path as written below\",\"summary\":\"...\"}]}\n";

/// The instructions at the top of the list of groups to name.
const TASK_GROUPS: &str = "Name each group of files listed below. The files of a group use each other a lot, so the map shows them as one box.\n\
A name is 1 to 4 plain words that say what the files do together, like a chapter title (\"Conversation display\", \"Settings\"). \
Write for someone who is new to programming: no jargon, no file names. Groups listed under the same place need different names.\n\
A group whose key starts with `part:` is a whole part of the project: say what that program is for, and keep its kind in the name (\"Scan server\", \"Scan app for the web\").\n\
Also write `about`: one plain sentence (at most 160 characters) about what the files do together.\n\
Do not open the files. Everything you need is listed.\n\
Answer with JSON only, in this shape:\n\
{\"groups\":[{\"key\":\"the key as written below\",\"name\":\"...\",\"about\":\"...\"}]}\n";

/// The longest name of a group, in characters and in words.
const GROUP_NAME_LIMIT: usize = 40;
const GROUP_NAME_WORDS: usize = 5;
/// The longest sentence about a group, in characters.
const GROUP_ABOUT_LIMIT: usize = 200;
/// Tokens an AI writes for one group.
const GROUP_ANSWER_TOKENS: usize = 50;
/// How many functions are named for a file that has no description.
const NAMES_SHOWN: usize = 6;

/// A rough count of tokens: about 4 characters each.
fn tokens(text: &str) -> usize {
    text.len().div_ceil(4)
}

/// A file that needs a description, with the facts to write one from.
#[derive(Debug, Clone, Serialize)]
pub struct PlanFile {
    pub path: String,
    pub language: String,
    pub layer: Option<String>,
    /// How many other files use this one.
    pub used_by: usize,
    /// The files this one imports.
    pub uses: Vec<String>,
    /// Its functions and classes, as their first lines.
    pub symbols: Vec<String>,
}

impl PlanFile {
    /// The file as it is written in a work list.
    fn block(&self) -> String {
        let mut text = format!("\n## {}\n{}", self.path, self.language);
        if let Some(layer) = &self.layer {
            text.push_str(&format!(", in {layer}"));
        }
        let files = if self.used_by == 1 { "file" } else { "files" };
        text.push_str(&format!(", used by {} other {files}\n", self.used_by));
        if !self.uses.is_empty() {
            text.push_str(&format!("imports: {}\n", self.uses.join(", ")));
        }
        for symbol in &self.symbols {
            text.push_str(symbol);
            text.push('\n');
        }
        text
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct Batch {
    /// Counted from 1.
    pub number: usize,
    pub files: Vec<PlanFile>,
    pub input_tokens: usize,
    pub output_tokens: usize,
}

impl Batch {
    /// The text to hand to an AI.
    pub fn prompt(&self) -> String {
        let mut text = TASK.to_string();
        for file in &self.files {
            text.push_str(&file.block());
        }
        text
    }
}

/// A group of files that has no name yet, with the facts to name it from.
#[derive(Debug, Clone, Serialize)]
pub struct PlanGroup {
    pub key: String,
    /// The view that shows it, in words: "Core / src".
    pub place: String,
    /// What its box says now: "transcript.rs + 8".
    pub label: String,
    /// Its files, the most linked first: (path, what it is).
    pub files: Vec<(String, String)>,
}

impl PlanGroup {
    /// The group as it is written in the work list.
    fn block(&self) -> String {
        let mut text = format!("\n## {}\nnow called \"{}\"\n", self.key, self.label);
        for (path, what) in &self.files {
            if what.is_empty() {
                text.push_str(&format!("- {path}\n"));
            } else {
                text.push_str(&format!("- {path}: {what}\n"));
            }
        }
        text
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct Plan {
    /// Source files in a language the scan understands.
    pub source_files: usize,
    /// Described by the comment at their own top. Free.
    pub from_comments: usize,
    /// Described by an AI earlier, and unchanged since.
    pub from_ai: usize,
    /// Test files and files with nothing in them: they need no description.
    pub skipped: usize,
    /// Files that still need a description.
    pub pending: usize,
    /// Pending files that the token budget leaves for another time.
    pub left_out: usize,
    pub batches: Vec<Batch>,
    pub input_tokens: usize,
    pub output_tokens: usize,
    /// Groups of files on the map that can have a name, and how many have one.
    pub groups: usize,
    pub groups_named: usize,
    /// The groups that still need a name. They go in one work list.
    pub group_list: Vec<PlanGroup>,
    /// What naming them costs, reading and writing.
    pub group_tokens: usize,
}

impl Plan {
    /// The work list for naming the groups, or `None` when every group
    /// has a name.
    pub fn group_prompt(&self) -> Option<String> {
        if self.group_list.is_empty() {
            return None;
        }
        let mut text = TASK_GROUPS.to_string();
        let mut place = "";
        for group in &self.group_list {
            if group.place != place {
                place = &group.place;
                text.push_str(&format!("\n# Groups in {place}\n"));
            }
            text.push_str(&group.block());
        }
        Some(text)
    }
}

impl GraphIndex {
    /// The facts for one group's entry in the work list.
    fn plan_group(&self, group: &GroupInfo) -> PlanGroup {
        let first_sentence = |text: &str| -> String {
            let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
            let end = text
                .char_indices()
                .find(|&(at, c)| matches!(c, '.' | '!' | '?') && text[at + 1..].starts_with(' '))
                .map_or(text.len(), |(at, _)| at + 1);
            text[..end].chars().take(160).collect()
        };
        let files = group
            .files
            .iter()
            .map(|&file| {
                let node = &self.nodes[file];
                let what = match node.doc.as_ref().or(node.summary.as_ref()) {
                    Some(text) => first_sentence(text),
                    None => {
                        let names: Vec<&str> = self.children[file]
                            .iter()
                            .take(NAMES_SHOWN)
                            .map(|&child| self.nodes[child].name.as_str())
                            .collect();
                        if names.is_empty() {
                            String::new()
                        } else {
                            format!("has {}", names.join(", "))
                        }
                    }
                };
                (node.id.clone(), what)
            })
            .collect();
        PlanGroup {
            key: group.key.clone(),
            place: group.place.clone(),
            label: group.label.clone(),
            files,
        }
    }

    /// The facts for one file's entry in a work list.
    fn plan_file(&self, file: usize) -> PlanFile {
        let node = &self.nodes[file];
        let mut uses: BTreeSet<&str> = BTreeSet::new();
        let mut used_by: BTreeSet<usize> = BTreeSet::new();
        for (edge, &(src, dst)) in self.edges.iter().zip(&self.edge_ends) {
            let (src_file, dst_file) = (self.file_of[src], self.file_of[dst]);
            if src_file == Some(file) && edge.kind == EdgeKind::Imports {
                uses.insert(&self.nodes[dst].id);
            }
            if dst_file == Some(file) && src_file != Some(file) && edge.kind != EdgeKind::TestedBy {
                used_by.extend(src_file);
            }
        }

        let shorten = |text: &str, limit: usize| match text.char_indices().nth(limit) {
            Some((end, _)) => format!("{}…", &text[..end]),
            None => text.to_string(),
        };
        let top = &self.children[file];
        let mut symbols: Vec<String> = Vec::new();
        for &symbol in top.iter().take(SYMBOLS_SHOWN) {
            let symbol_node = &self.nodes[symbol];
            let mut line = shorten(
                symbol_node
                    .signature
                    .as_deref()
                    .unwrap_or(&symbol_node.name),
                110,
            );
            let inside: Vec<&str> = self.children[symbol]
                .iter()
                .map(|&child| self.nodes[child].name.as_str())
                .collect();
            if !inside.is_empty() {
                let more = if inside.len() > METHODS_SHOWN {
                    ", …"
                } else {
                    ""
                };
                let shown = &inside[..inside.len().min(METHODS_SHOWN)];
                line.push_str(&format!(" {{ {}{more} }}", shown.join(", ")));
            }
            if let Some(doc) = &symbol_node.doc {
                line.push_str(&format!("  // {}", shorten(doc, 90)));
            }
            symbols.push(line);
        }
        if top.len() > SYMBOLS_SHOWN {
            symbols.push(format!("and {} more", top.len() - SYMBOLS_SHOWN));
        }

        PlanFile {
            path: node.id.clone(),
            language: node.subkind.clone().unwrap_or_default(),
            layer: self.layer_of(file).map(|layer| layer.name.clone()),
            used_by: used_by.len(),
            uses: uses
                .into_iter()
                .take(USES_SHOWN)
                .map(str::to_string)
                .collect(),
            symbols,
        }
    }

    /// Which source files have a description, which need one, and the
    /// work lists for those. `source_files` are the paths the scan read
    /// (`Store::file_hashes`). With a `budget` (in tokens), the most used
    /// files come first and the rest is left out.
    pub fn enrich_plan<'a>(
        &self,
        source_files: impl Iterator<Item = &'a String>,
        budget: Option<usize>,
    ) -> Plan {
        let mut plan = Plan {
            source_files: 0,
            from_comments: 0,
            from_ai: 0,
            skipped: 0,
            pending: 0,
            left_out: 0,
            batches: Vec::new(),
            input_tokens: 0,
            output_tokens: 0,
            groups: 0,
            groups_named: 0,
            group_list: Vec::new(),
            group_tokens: 0,
        };
        let groups = self.all_groups();
        plan.groups = groups.len();
        plan.groups_named = groups.iter().filter(|group| group.named).count();
        plan.group_list = groups
            .iter()
            .filter(|group| !group.named)
            .map(|group| self.plan_group(group))
            .collect();
        if let Some(prompt) = plan.group_prompt() {
            plan.group_tokens = tokens(&prompt) + plan.group_list.len() * GROUP_ANSWER_TOKENS;
        }
        let mut pending: Vec<PlanFile> = Vec::new();
        for path in source_files {
            let Some(&file) = self.by_id.get(path) else {
                continue;
            };
            if self.nodes[file].kind != NodeKind::File {
                continue;
            }
            plan.source_files += 1;
            let node = &self.nodes[file];
            let has_imports = self
                .edges
                .iter()
                .zip(&self.edge_ends)
                .any(|(edge, &(src, _))| src == file && edge.kind == EdgeKind::Imports);
            if node.doc.is_some() {
                plan.from_comments += 1;
            } else if node.summary.is_some() {
                plan.from_ai += 1;
            } else if is_test_path(path) || (self.children[file].is_empty() && !has_imports) {
                plan.skipped += 1;
            } else {
                pending.push(self.plan_file(file));
            }
        }
        plan.pending = pending.len();

        // With a budget, the files most others depend on are described first.
        pending.sort_by(|a, b| b.used_by.cmp(&a.used_by).then_with(|| a.path.cmp(&b.path)));
        let task_tokens = tokens(TASK);
        if let Some(budget) = budget {
            let mut spent = task_tokens;
            let mut kept = 0;
            for file in &pending {
                let cost = tokens(&file.block()) + ANSWER_TOKENS;
                if spent + cost > budget {
                    break;
                }
                spent += cost;
                kept += 1;
            }
            plan.left_out = pending.len() - kept;
            pending.truncate(kept);
        }

        // Files of one folder go into the same list where possible.
        pending.sort_by(|a, b| a.path.cmp(&b.path));
        let mut batch = Batch {
            number: 1,
            files: Vec::new(),
            input_tokens: task_tokens,
            output_tokens: 0,
        };
        for file in pending {
            let cost = tokens(&file.block());
            let full = batch.files.len() >= BATCH_FILES || batch.input_tokens + cost > BATCH_TOKENS;
            if full && !batch.files.is_empty() {
                let number = batch.number + 1;
                plan.batches.push(std::mem::replace(
                    &mut batch,
                    Batch {
                        number,
                        files: Vec::new(),
                        input_tokens: task_tokens,
                        output_tokens: 0,
                    },
                ));
            }
            batch.input_tokens += cost;
            batch.output_tokens += ANSWER_TOKENS;
            batch.files.push(file);
        }
        if !batch.files.is_empty() {
            plan.batches.push(batch);
        }
        plan.input_tokens = plan.batches.iter().map(|batch| batch.input_tokens).sum();
        plan.output_tokens = plan.batches.iter().map(|batch| batch.output_tokens).sum();
        plan
    }
}

/// What an AI sends back. Every part is optional.
#[derive(Debug, Default, Deserialize)]
struct Answer {
    #[serde(default)]
    summaries: Vec<SummaryAnswer>,
    /// A reworded tour. Replaces the stored one. An empty list removes
    /// it, so the tour worked out from the code is shown again.
    #[serde(default)]
    tour: Option<Vec<TourStep>>,
    #[serde(default)]
    lessons: Vec<LessonAnswer>,
    #[serde(default)]
    groups: Vec<GroupAnswer>,
}

#[derive(Debug, Deserialize)]
struct GroupAnswer {
    key: String,
    name: String,
    #[serde(default)]
    about: Option<String>,
}

#[derive(Debug, Deserialize)]
struct LessonAnswer {
    path: String,
    segments: Vec<Segment>,
}

/// One part of a lesson: some lines of a file, and what they do.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Segment {
    /// First and last line, counted from 1.
    pub from: u32,
    pub to: u32,
    pub text: String,
}

/// One stored file lesson, checked against the file as it is on disk now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Lesson {
    pub path: String,
    pub parts: Vec<Segment>,
    /// The file's UTF-8 text on disk when the lesson was checked.
    pub text: String,
}

/// The most parts a lesson has, and the longest text of one part.
const SEGMENT_LIMIT: usize = 30;
const SEGMENT_TEXT_LIMIT: usize = 500;

/// Check a lesson: its parts must be in order, not overlap, and lie
/// inside the file (`line_count`, when the file could be read).
fn check_lesson(segments: Vec<Segment>, line_count: Option<u32>) -> Result<Vec<Segment>, String> {
    if segments.is_empty() || segments.len() > SEGMENT_LIMIT {
        return Err(format!(
            "a lesson has 1 to {SEGMENT_LIMIT} parts, this one has {}",
            segments.len()
        ));
    }
    let mut checked = Vec::new();
    let mut previous_end = 0;
    for segment in segments {
        let text = strip_controls(&segment.text)
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        if text.is_empty() || text.chars().count() > SEGMENT_TEXT_LIMIT {
            return Err(format!(
                "lines {}-{}: the text must have 1 to {SEGMENT_TEXT_LIMIT} characters",
                segment.from, segment.to
            ));
        }
        if segment.from <= previous_end || segment.to < segment.from {
            return Err(format!(
                "lines {}-{}: the parts must be in order and must not overlap",
                segment.from, segment.to
            ));
        }
        if line_count.is_some_and(|count| segment.to > count) {
            return Err(format!(
                "lines {}-{}: the file has only {} lines",
                segment.from,
                segment.to,
                line_count.unwrap_or(0)
            ));
        }
        previous_end = segment.to;
        checked.push(Segment {
            from: segment.from,
            to: segment.to,
            text,
        });
    }
    Ok(checked)
}

/// Normalizes a relative path returned by an AI (`./src/a.ts` -> `src/a.ts`).
fn normalize_rel_path(path: &str) -> String {
    path.trim().trim_start_matches("./").to_string()
}

/// Resolves `path` inside `root` only when it is relative, has no `..`
/// components, and its canonical target stays inside `root`.
fn safe_file_path(root: &Path, path: &str) -> Option<PathBuf> {
    let relative = Path::new(path);
    if relative.as_os_str().is_empty()
        || !relative
            .components()
            .all(|part| matches!(part, Component::Normal(_)))
    {
        return None;
    }
    let full = root.join(relative);
    let (Ok(canonical_full), Ok(canonical_root)) = (full.canonicalize(), root.canonicalize())
    else {
        return None;
    };
    canonical_full.starts_with(canonical_root).then_some(full)
}

/// Reads a UTF-8 file inside `root` whose bytes match `expected_hash`.
fn read_checked_file(root: &Path, path: &str, expected_hash: &str) -> Option<String> {
    let full = safe_file_path(root, path)?;
    let bytes = std::fs::read(&full).ok()?;
    if blake3::hash(&bytes).to_hex().as_str() != expected_hash {
        return None;
    }
    String::from_utf8(bytes).ok()
}

/// Validates `segments` against `line_count` and saves the lesson for `path`
/// tied to `hash`. Outer `Err` is a storage error; inner `Err` is why the
/// lesson was refused.
fn save_checked_lesson(
    store: &Store,
    path: &str,
    hash: &str,
    segments: Vec<Segment>,
    line_count: Option<u32>,
) -> Result<std::result::Result<Vec<Segment>, String>> {
    let parts = match check_lesson(segments, line_count) {
        Ok(parts) => parts,
        Err(reason) => return Ok(Err(reason)),
    };
    store.save_lesson(path, hash, &serde_json::to_string(&parts)?)?;
    Ok(Ok(parts))
}

/// Reads the stored lesson for `path`, checking that the map is owned, the
/// file on disk stays inside `root`, is valid UTF-8, still matches its
/// scanned hash, and the stored lesson is valid JSON whose segments pass
/// `check_lesson`. Any mismatch or bad data returns `Ok(None)`.
pub fn lesson_of(store: &Store, root: &Path, path: &str) -> Result<Option<Lesson>> {
    let Some(raw) = store.lesson(path)? else {
        return Ok(None);
    };
    let Some(expected_hash) = store.file_hash(path)? else {
        return Ok(None);
    };
    let Some(text) = read_checked_file(root, path, &expected_hash) else {
        return Ok(None);
    };
    let Ok(segments) = serde_json::from_str::<Vec<Segment>>(&raw) else {
        return Ok(None);
    };
    let line_count = u32::try_from(text.lines().count()).unwrap_or(u32::MAX);
    let Ok(parts) = check_lesson(segments, Some(line_count)) else {
        return Ok(None);
    };
    Ok(Some(Lesson {
        path: path.to_string(),
        parts,
        text,
    }))
}

/// Extracts the segments for `target` from an agent's JSON answer.
/// Accepts `{"lessons":[{"path":"...","segments":[...]}]}` (ignoring entries
/// for other paths) or a single-file object `{"path":"...","segments":[...]}` /
/// `{"segments":[...]}`.
fn parse_lesson_segments(answer: &str, target: &str) -> std::result::Result<Vec<Segment>, String> {
    if let Ok(object) = find_answer(answer, "lessons") {
        let Some(entries) = object.get("lessons").and_then(serde_json::Value::as_array) else {
            return Err("`lessons` is not a list".to_string());
        };
        let found = entries.iter().find(|entry| {
            entry
                .get("path")
                .and_then(serde_json::Value::as_str)
                .map(normalize_rel_path)
                .is_some_and(|p| p == target)
        });
        let Some(entry) = found else {
            return Err(format!("the answer has no lesson for {target}"));
        };
        let Some(segments) = entry.get("segments") else {
            return Err("the lesson has no `segments` list".to_string());
        };
        return serde_json::from_value::<Vec<Segment>>(segments.clone())
            .map_err(|error| format!("invalid `segments` list: {error}"));
    }
    match find_answer(answer, "segments") {
        Ok(object) => {
            if let Some(raw_path) = object.get("path") {
                let Some(given) = raw_path.as_str().map(normalize_rel_path) else {
                    return Err("`path` must be text".to_string());
                };
                if given != target {
                    return Err(format!("the answer is about {given}, not {target}"));
                }
            }
            let Some(segments) = object.get("segments") else {
                return Err("the answer has no `segments` list".to_string());
            };
            serde_json::from_value::<Vec<Segment>>(segments.clone())
                .map_err(|error| format!("invalid `segments` list: {error}"))
        }
        Err(reason) => Err(reason),
    }
}

/// Checks an agent's answer and stores only the lesson for `path`.
/// Refused answers return an error holding `explain::Refused`.
pub fn apply_lesson(store: &mut Store, root: &Path, path: &str, answer: &str) -> Result<Lesson> {
    let Some(hash) = store.file_hash(path)? else {
        bail!("no source file of the project has this path: {path}");
    };
    let Some(text) = read_checked_file(root, path, &hash) else {
        bail!("the file could not be read or changed since the scan: {path}");
    };
    let segments = parse_lesson_segments(answer, path).map_err(Refused)?;
    let line_count = u32::try_from(text.lines().count()).unwrap_or(u32::MAX);
    let parts = match save_checked_lesson(store, path, &hash, segments, Some(line_count))? {
        Ok(parts) => parts,
        Err(reason) => return Err(Refused(reason).into()),
    };
    Ok(Lesson {
        path: path.to_string(),
        parts,
        text,
    })
}

#[derive(Debug, Deserialize)]
struct SummaryAnswer {
    path: String,
    summary: String,
}

#[derive(Debug, Default, Serialize)]
pub struct ApplyReport {
    /// Descriptions that were stored.
    pub stored: usize,
    /// Entries that were refused, as (path, reason).
    pub rejected: Vec<(String, String)>,
    /// The number of stops of the tour that was stored, if one was sent.
    pub tour_steps: Option<usize>,
    /// Lessons that were stored.
    pub lessons: usize,
    /// Names of groups of files that were stored.
    pub groups: usize,
}

/// The JSON inside an answer. An AI often wraps it in a code fence or
/// adds a sentence before it, so everything outside the outermost braces
/// is dropped.
fn json_part(text: &str) -> Option<&str> {
    let start = text.find('{')?;
    let end = text.rfind('}')?;
    (start < end).then(|| &text[start..=end])
}

/// The name of a group as one short line, or the reason it cannot be
/// stored.
fn clean_group_name(raw: &str) -> Result<String, String> {
    let name = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    let words = name.split(' ').count();
    if name.is_empty() {
        return Err("the name is empty".to_string());
    }
    if name.chars().count() > GROUP_NAME_LIMIT || words > GROUP_NAME_WORDS {
        return Err(format!(
            "\"{name}\" is too long. a name has at most {GROUP_NAME_WORDS} words and {GROUP_NAME_LIMIT} characters"
        ));
    }
    if name.contains(['.', '/', '\\']) {
        return Err(format!(
            "\"{name}\" looks like a file name; a name says what the files do"
        ));
    }
    Ok(name)
}

/// The sentence about a group, if one was sent.
fn clean_group_about(raw: Option<&str>) -> Result<Option<String>, String> {
    let Some(raw) = raw else { return Ok(None) };
    let text = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    if text.is_empty() {
        return Ok(None);
    }
    let length = text.chars().count();
    if length > GROUP_ABOUT_LIMIT {
        return Err(format!(
            "the sentence about it has {length} characters, the limit is {GROUP_ABOUT_LIMIT}"
        ));
    }
    Ok(Some(text))
}

/// One line of plain text, or the reason it cannot be stored.
fn clean_summary(raw: &str) -> Result<String, String> {
    let text = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    let length = text.chars().count();
    if length == 0 {
        return Err("the description is empty".to_string());
    }
    if length > SUMMARY_LIMIT {
        return Err(format!(
            "the description has {length} characters, the limit is {SUMMARY_LIMIT}"
        ));
    }
    Ok(text)
}

/// Check what an AI wrote (descriptions, a tour, lessons) and store the
/// good parts. Anything about a file or id the project does not have is
/// refused, so an answer cannot write about things that do not exist.
/// `root` is the project folder, used to count the lines of a file.
pub fn apply(store: &mut Store, root: &Path, answer: &str) -> Result<ApplyReport> {
    let Some(json) = json_part(answer) else {
        bail!("the answer has no JSON in it. It should look like {{\"summaries\":[{{\"path\":\"...\",\"summary\":\"...\"}}]}}");
    };
    // An answer that holds none of the lists would store nothing and
    // still look fine.
    let known = ["summaries", "tour", "lessons", "groups"];
    if let Ok(serde_json::Value::Object(fields)) = serde_json::from_str(json) {
        if !known.iter().any(|key| fields.contains_key(*key)) {
            bail!(
                "the answer holds none of the lists und reads ({}), so nothing was stored. Expected {{\"summaries\":[{{\"path\":\"...\",\"summary\":\"...\"}}]}}",
                known.join(", ")
            );
        }
    }
    let answer: Answer = match serde_json::from_str(json) {
        Ok(answer) => answer,
        Err(error) => bail!("the answer is not valid JSON: {error}"),
    };

    let hashes: HashMap<String, String> = store.file_hashes()?;
    let mut report = ApplyReport::default();
    let mut to_store: Vec<(String, String, String)> = Vec::new();
    for entry in answer.summaries {
        // `./src/a.ts` is the file `src/a.ts`.
        let path = entry.path.trim().trim_start_matches("./").to_string();
        let Some(hash) = hashes.get(&path) else {
            report.rejected.push((
                path,
                "no source file of the project has this path".to_string(),
            ));
            continue;
        };
        match clean_summary(&entry.summary) {
            Ok(summary) => to_store.push((path, hash.clone(), summary)),
            Err(reason) => report.rejected.push((path, reason)),
        }
    }
    report.stored = to_store.len();
    if !to_store.is_empty() {
        store.save_summaries(&to_store)?;
    }

    for lesson in answer.lessons {
        let path = normalize_rel_path(&lesson.path);
        let Some(hash) = hashes.get(&path) else {
            report.rejected.push((
                path,
                "no source file of the project has this path".to_string(),
            ));
            continue;
        };
        let line_count = safe_file_path(root, &path)
            .and_then(|full| std::fs::read_to_string(full).ok())
            .map(|text| u32::try_from(text.lines().count()).unwrap_or(u32::MAX));
        match save_checked_lesson(store, &path, hash, lesson.segments, line_count)? {
            Ok(_) => report.lessons += 1,
            Err(reason) => report.rejected.push((path, reason)),
        }
    }

    if !answer.groups.is_empty() {
        store_group_names(store, answer.groups, &mut report)?;
    }

    if answer.tour.as_ref().is_some_and(Vec::is_empty) {
        store.remove_meta("tour")?;
        store.mark_changed()?;
        report.tour_steps = Some(0);
    } else if let Some(steps) = answer.tour {
        let index = GraphIndex::new(store.load_graph()?);
        match index.check_tour(steps) {
            Ok(steps) => {
                store.set_meta("tour", &serde_json::to_string(&steps)?)?;
                store.mark_changed()?;
                report.tour_steps = Some(steps.len());
            }
            Err(reason) => report.rejected.push(("tour".to_string(), reason)),
        }
    }
    Ok(report)
}

/// Check names an AI gave to groups of files, and store the good ones.
fn store_group_names(
    store: &mut Store,
    answers: Vec<GroupAnswer>,
    report: &mut ApplyReport,
) -> Result<()> {
    let index = GraphIndex::new(store.load_graph()?);
    let groups = index.all_groups();
    let by_key: HashMap<&str, &GroupInfo> = groups
        .iter()
        .map(|group| (group.key.as_str(), group))
        .collect();
    // View -> names in use there (in lower case) -> the group that has it.
    let mut used: HashMap<&str, HashMap<String, &str>> = HashMap::new();
    for group in groups.iter().filter(|group| group.named) {
        used.entry(group.view.as_str())
            .or_default()
            .insert(group.label.to_lowercase(), group.key.as_str());
    }
    let mut accepted: Vec<(String, GroupName)> = Vec::new();
    for entry in &answers {
        let key = entry.key.trim();
        let Some(group) = by_key.get(key) else {
            report.rejected.push((
                key.to_string(),
                "no group of files on the map has this key".to_string(),
            ));
            continue;
        };
        let checked = clean_group_name(&entry.name)
            .and_then(|name| Ok((name, clean_group_about(entry.about.as_deref())?)));
        let (name, about) = match checked {
            Ok(checked) => checked,
            Err(reason) => {
                report.rejected.push((key.to_string(), reason));
                continue;
            }
        };
        let names = used.entry(group.view.as_str()).or_default();
        if let Some(&other) = names.get(&name.to_lowercase()) {
            if other != group.key {
                report.rejected.push((
                    key.to_string(),
                    format!(
                        "another group in {} is already called \"{name}\"",
                        group.place
                    ),
                ));
                continue;
            }
        }
        names.retain(|_, holder| *holder != group.key.as_str());
        names.insert(name.to_lowercase(), group.key.as_str());
        accepted.push((group.key.clone(), GroupName { name, about }));
    }
    let current: BTreeSet<String> = groups.iter().map(|group| group.key.clone()).collect();
    store.save_group_names(&accepted, &current)?;
    report.groups = accepted.len();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_json_inside_a_wrapped_answer() {
        let wrapped = "Here you go:\n```json\n{\"summaries\":[]}\n```\nDone.";
        assert_eq!(json_part(wrapped), Some("{\"summaries\":[]}"));
        assert_eq!(json_part("no json here"), None);
    }

    #[test]
    fn descriptions_are_one_line_and_not_too_long() {
        assert_eq!(
            clean_summary("  Adds\n  numbers.  ").unwrap(),
            "Adds numbers."
        );
        assert!(clean_summary("   ").is_err());
        assert!(clean_summary(&"x".repeat(SUMMARY_LIMIT + 1)).is_err());
    }

    #[test]
    fn lesson_parts_are_in_order_and_inside_the_file() {
        let part = |from, to| Segment {
            from,
            to,
            text: "Does  a thing.".to_string(),
        };
        let good = check_lesson(vec![part(1, 3), part(4, 9)], Some(9)).unwrap();
        assert_eq!(good[0].text, "Does a thing.");
        assert!(
            check_lesson(vec![part(1, 5), part(5, 9)], Some(9)).is_err(),
            "overlap"
        );
        assert!(
            check_lesson(vec![part(4, 9), part(1, 3)], Some(9)).is_err(),
            "out of order"
        );
        assert!(
            check_lesson(vec![part(1, 12)], Some(9)).is_err(),
            "past the end"
        );
        assert!(check_lesson(vec![], Some(9)).is_err(), "empty");
    }
}
