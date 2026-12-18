//! `pack`: for a task in plain words ("fix the login redirect"), the few
//! files and functions that matter, best first, each with the reason it
//! is listed. A coding agent asks this before it starts, when it does
//! not know any names yet.
//!
//! Nothing here is guessed by an AI. The steps, in order:
//! 1. Split the task into words. Code names are split the same way, so
//!    `loginRedirect` and `login_redirect` both give `login`, `redirect`.
//! 2. Score every file, function and class by how well the words match
//!    its name, its path and its comment (BM25, a standard word score:
//!    a rare word counts more than a common one).
//! 3. Spread the scores along the links of the map (personalized
//!    PageRank): a file that uses a matching file, or is used by one,
//!    gets a share. A matching file that changed since the last commit
//!    counts more.
//! 4. Keep the best files, and say for each why it is there.
//!
//! A person can pin files ("Start here", see `pins.rs`). A pinned file
//! starts with the score of the best match, whatever the words of the
//! task are, so it is listed first and what it links to moves up.
//!
//! The same task on the same files always gives the same answer.

use std::collections::{BTreeMap, BTreeSet};

use serde::Serialize;

use crate::model::{Confidence, EdgeKind, NodeKind};
use crate::pins::in_pinned_folder;
use crate::view::GraphIndex;

/// How much a word in a name counts, compared with a word in a comment.
const NAME_WEIGHT: f64 = 3.0;

/// How much a word in a file's folder/module path counts, compared with a
/// word in a comment.
const PATH_WEIGHT: f64 = 2.2;

/// Architectural symbol boosts: types (classes, structs, traits) and exported
/// symbols are stronger anchors than private helper methods.
const CLASS_KIND_WEIGHT: f64 = 1.25;
const EXPORTED_WEIGHT: f64 = 1.15;
const PRIVATE_METHOD_WEIGHT: f64 = 0.85;

/// A QA harness or fixture file counts this much, unless the task asks about
/// QA, fixtures, or tests.
const QA_FIXTURE_WEIGHT: f64 = 0.45;

/// Floor for a file that only matches a low-rarity subset of the task's words.
const FILE_ONE_TERM_FLOOR: f64 = 0.25;

/// Multiplier added per extra distinct query term matched within one file.
const FILE_CO_OCCURRENCE_BONUS: f64 = 0.45;

/// The two numbers of BM25, at their usual values. `K1` is how fast a
/// repeated word stops adding score, `B` how much a long text is
/// counted down.
const K1: f64 = 1.2;
const B: f64 = 0.75;

/// Of the score a file holds, the share that moves along its links in
/// one step. The rest goes back to the files that match the task, so
/// the scores stay near them.
const FOLLOW: f64 = 0.6;

/// How often the scores are moved along the links. They settle long
/// before this.
const ROUNDS: usize = 25;

/// A link back to a file that uses this one counts this much of a link
/// forward to a file this one uses.
const BACK_WEIGHT: f64 = 0.5;

/// A link matched by name only counts this much of an exact one.
const LIKELY_WEIGHT: f64 = 0.5;

/// A test file counts this much, unless the task is about tests.
const TEST_WEIGHT: f64 = 0.5;

/// A matching file that changed since the last commit counts this much
/// more: the work is likely going on there.
const CHANGED_WEIGHT: f64 = 1.5;

/// A file the person pinned starts with this many times the score of
/// the best match, so it comes first whatever the words of the task are.
const PIN_WEIGHT: f64 = 2.0;

/// A file below this share of the best file's score is left out.
const CUTOFF: f64 = 0.1;

/// The same for a file that matches no word itself and is only linked
/// to one that does.
const LINKED_CUTOFF: f64 = 0.25;

/// A text that holds one of the task's words counts this much of a
/// text that holds all of them; in between it grows with each word.
const ONE_WORD_WEIGHT: f64 = 0.3;

/// Functions and classes shown per file, and file names per reason.
const SYMBOLS_SHOWN: usize = 4;
const NAMES_SHOWN: usize = 2;

/// Words that say nothing about where to look.
const STOP_WORDS: &[&str] = &[
    "a",
    "about",
    "all",
    "also",
    "an",
    "and",
    "any",
    "are",
    "as",
    "at",
    "be",
    "been",
    "but",
    "by",
    "can",
    "could",
    "do",
    "does",
    "for",
    "from",
    "happen",
    "happening",
    "happens",
    "has",
    "have",
    "how",
    "i",
    "if",
    "in",
    "into",
    "is",
    "it",
    "its",
    "just",
    "me",
    "my",
    "need",
    "not",
    "of",
    "on",
    "or",
    "our",
    "please",
    "really",
    "should",
    "so",
    "some",
    "tell",
    "that",
    "the",
    "their",
    "them",
    "then",
    "there",
    "these",
    "they",
    "thing",
    "things",
    "this",
    "those",
    "to",
    "very",
    "want",
    "was",
    "we",
    "were",
    "what",
    "when",
    "where",
    "which",
    "who",
    "why",
    "will",
    "with",
    "work",
    "worked",
    "working",
    "works",
    "would",
    "you",
    "your",
];

#[derive(Debug, Clone)]
pub struct PackOptions {
    /// The most files an answer lists.
    pub max_files: usize,
    /// The files and folders the person pinned as starting points, as
    /// the map writes them. A folder ends with `/`.
    pub pinned: Vec<String>,
}

impl Default for PackOptions {
    fn default() -> PackOptions {
        PackOptions {
            max_files: 12,
            pinned: Vec::new(),
        }
    }
}

/// A function or class inside a listed file whose name or comment
/// matches the task.
#[derive(Debug, Clone, Serialize)]
pub struct PackSymbol {
    pub id: String,
    /// `function`, `class`, `method`, ...
    pub kind: String,
    pub name: String,
    pub start_line: Option<u32>,
    pub end_line: Option<u32>,
    pub signature: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct PackFile {
    pub path: String,
    pub lines: Option<u32>,
    /// What the file says about itself, if it does.
    pub description: Option<String>,
    /// Why the file is listed, in plain words. Never empty.
    pub reasons: Vec<String>,
    pub symbols: Vec<PackSymbol>,
    /// For ordering only. It has no meaning outside one answer.
    pub score: f64,
}

#[derive(Debug, Clone, Serialize)]
pub struct Pack {
    pub task: String,
    /// The words of the task that were looked for.
    pub words: Vec<String>,
    /// Those of them that no name, path or comment contains.
    pub unmatched: Vec<String>,
    /// Best first.
    pub files: Vec<PackFile>,
    /// Files that would be listed too, if `max_files` were larger.
    pub left_out: usize,
    /// Whether the map holds at least one indexed source-code file (`NodeKind::File`).
    #[serde(skip)]
    pub has_code_files: bool,
}

/// The words of a text, in lower case. A code name is split where a
/// person would split it: `loginRedirect`, `login_redirect` and
/// `HTTPServer2` give `login redirect`, `login redirect`, `http server 2`.
pub fn words(text: &str) -> Vec<String> {
    let chars: Vec<char> = text.chars().collect();
    let mut out = Vec::new();
    let mut word = String::new();
    let mut prev: Option<char> = None;
    for (i, &c) in chars.iter().enumerate() {
        if !c.is_alphanumeric() {
            if !word.is_empty() {
                out.push(std::mem::take(&mut word));
            }
            prev = None;
            continue;
        }
        let is_dim_suffix = prev.is_some_and(|p| {
            matches!(p, '2' | '3' | '4')
                && word.len() == 1
                && c.eq_ignore_ascii_case(&'d')
                && chars.get(i + 1).is_none_or(|next| !next.is_lowercase())
        });
        let starts_word = !is_dim_suffix
            && prev.is_some_and(|p| {
                (p.is_lowercase() && c.is_uppercase())
                    || (p.is_uppercase()
                        && c.is_uppercase()
                        && chars.get(i + 1).is_some_and(|next| next.is_lowercase()))
                    || (p.is_alphabetic() != c.is_alphabetic())
            });
        if starts_word && !word.is_empty() {
            out.push(std::mem::take(&mut word));
        }
        word.extend(c.to_lowercase());
        prev = Some(c);
    }
    if !word.is_empty() {
        out.push(word);
    }
    out
}

/// The word without its ending, so `redirects`, `redirected` and
/// `redirecting` all count as `redirect`. It only has to give the same
/// result for the task and for the code; it need not be a real word.
fn stem(word: &str) -> String {
    let mut word = word.to_string();
    if !word.is_ascii() {
        return word;
    }
    if word.len() >= 5 && (word.ends_with("ies") || word.ends_with("ied")) {
        let keep = word.len() - 3;
        word.truncate(keep);
        word.push('y');
        return word;
    }
    loop {
        let cut = ["ing", "ed", "es", "s", "e"]
            .iter()
            .find(|ending| word.ends_with(**ending) && word.len() - ending.len() >= 3)
            .map(|ending| (*ending, word.len() - ending.len()));
        match cut {
            Some((ending, len)) => {
                word.truncate(len);
                if matches!(ending, "ing" | "ed") && word.len() >= 4 {
                    let bytes = word.as_bytes();
                    let last = bytes[bytes.len() - 1];
                    if bytes[bytes.len() - 2] == last
                        && matches!(last, b'b' | b'd' | b'g' | b'm' | b'n' | b'p' | b'r' | b't')
                    {
                        word.pop();
                    }
                }
            }
            None => return word,
        }
    }
}

/// One text that can match the task: a file, a function or a class.
struct Entry {
    node: usize,
    /// Word -> how often it is there, a word in the name counted more.
    counts: BTreeMap<String, f64>,
    /// The words of its name and path, and the words of its comment.
    in_name: BTreeSet<String>,
    in_comment: BTreeSet<String>,
    length: f64,
}

/// The files `a` and `b` are linked: how often, and how often exactly.
#[derive(Default, Clone, Copy)]
struct Link {
    count: usize,
    exact: usize,
}

impl GraphIndex {
    /// The files and functions that matter for `task`, best first.
    /// `changed` holds the paths of the files that differ from the last
    /// commit; pass an empty list when that is not known.
    pub fn pack(&self, task: &str, changed: &[String], options: &PackOptions) -> Pack {
        // The words of the task, each once: (as written, without ending).
        let mut asked: Vec<(String, String)> = Vec::new();
        for word in words(task) {
            if word.chars().count() < 2 || STOP_WORDS.contains(&word.as_str()) {
                continue;
            }
            let short = stem(&word);
            if !asked.iter().any(|(_, known)| *known == short) {
                asked.push((word, short));
            }
        }
        let has_code_files = self.nodes.iter().any(|node| node.kind == NodeKind::File);
        let mut pack = Pack {
            task: task.trim().to_string(),
            words: asked.iter().map(|(word, _)| word.clone()).collect(),
            unmatched: Vec::new(),
            files: Vec::new(),
            left_out: 0,
            has_code_files,
        };
        if asked.is_empty() && options.pinned.is_empty() {
            return pack;
        }

        // Step 2: score every file, function and class by its words.
        let entries = self.entries();
        let total = entries.len().max(1) as f64;
        let mean_length = (entries.iter().map(|e| e.length).sum::<f64>() / total).max(1.0);
        let mut text_score = vec![0.0f64; self.nodes.len()];
        let mut term_rarity = vec![0.0f64; asked.len()];
        for (term_idx, (word, short)) in asked.iter().enumerate() {
            let with_word = entries
                .iter()
                .filter(|e| e.counts.contains_key(short))
                .count() as f64;
            if with_word == 0.0 {
                pack.unmatched.push(word.clone());
                continue;
            }
            // Squaring IDF sharpens term rarity so specific concepts ("3d",
            // "projection") are not drowned out by common verbs ("render").
            let idf = (1.0 + (total - with_word + 0.5) / (with_word + 0.5)).ln();
            let rarity = idf * idf;
            term_rarity[term_idx] = rarity;
            for entry in &entries {
                let Some(&count) = entry.counts.get(short) else {
                    continue;
                };
                let long = 1.0 - B + B * entry.length / mean_length;
                text_score[entry.node] += rarity * count * (K1 + 1.0) / (count + K1 * long);
            }
        }
        // Symbol-kind weighting: types and exported items are stronger anchors
        // than private UI helper methods.
        for entry in &entries {
            if text_score[entry.node] <= 0.0 {
                continue;
            }
            let node = &self.nodes[entry.node];
            if !is_file(node.kind) {
                if node.kind == NodeKind::Class {
                    text_score[entry.node] *= CLASS_KIND_WEIGHT;
                }
                if node.exported {
                    text_score[entry.node] *= EXPORTED_WEIGHT;
                } else if node.subkind.as_deref() == Some("method") {
                    text_score[entry.node] *= PRIVATE_METHOD_WEIGHT;
                }
            }
        }
        // A text with several of the words (especially the rare ones) is a
        // better match than one that repeats a single common word.
        let found = asked.len() - pack.unmatched.len();
        let total_rarity: f64 = term_rarity.iter().sum();
        if found > 1 && total_rarity > 0.0 {
            for entry in &entries {
                if text_score[entry.node] <= 0.0 {
                    continue;
                }
                let held_rarity: f64 = asked
                    .iter()
                    .enumerate()
                    .filter(|(_, (_, short))| entry.counts.contains_key(short))
                    .map(|(i, _)| term_rarity[i])
                    .sum();
                if held_rarity > 0.0 {
                    let share = held_rarity / total_rarity;
                    text_score[entry.node] *= ONE_WORD_WEIGHT + (1.0 - ONE_WORD_WEIGHT) * share;
                }
            }
        }

        // A file starts with its own score and that of the functions and
        // classes inside it: the best one in full, each next one half of
        // the one before, so a long file does not win by its length.
        let about_tests = asked
            .iter()
            .any(|(_, short)| matches!(short.as_str(), "test" | "spec"));
        let about_qa = about_tests
            || asked
                .iter()
                .any(|(_, short)| matches!(short.as_str(), "qa" | "fixtur" | "benchmark"));
        let files: Vec<usize> = (0..self.nodes.len())
            .filter(|&i| is_file(self.nodes[i].kind))
            .collect();
        let mut number = vec![usize::MAX; self.nodes.len()];
        for (n, &file) in files.iter().enumerate() {
            number[file] = n;
        }
        let mut inside: Vec<Vec<usize>> = vec![Vec::new(); files.len()];
        for entry in &entries {
            let symbol = entry.node;
            if is_file(self.nodes[symbol].kind) || text_score[symbol] <= 0.0 {
                continue;
            }
            if let Some(file) = self.file_of[symbol].filter(|&f| number[f] != usize::MAX) {
                inside[number[file]].push(symbol);
            }
        }
        let entry_of: BTreeMap<usize, &Entry> = entries.iter().map(|e| (e.node, e)).collect();
        let mut start = vec![0.0f64; files.len()];
        for (n, &file) in files.iter().enumerate() {
            inside[n].sort_by(|&a, &b| {
                text_score[b]
                    .total_cmp(&text_score[a])
                    .then_with(|| self.nodes[a].start_line.cmp(&self.nodes[b].start_line))
                    .then_with(|| self.nodes[a].id.cmp(&self.nodes[b].id))
            });
            let mut share = 1.0;
            let mut score = text_score[file];
            for &symbol in &inside[n] {
                score += share * text_score[symbol];
                share *= 0.5;
            }
            // File-level multi-term co-occurrence and rarity coverage: a file
            // whose path, comment, and symbols together cover rare and
            // multiple query terms outranks a file repeating one common word.
            if found > 1 && total_rarity > 0.0 && score > 0.0 {
                let mut matched_terms = 0usize;
                let mut matched_rarity = 0.0f64;
                for (i, (_, short)) in asked.iter().enumerate() {
                    if term_rarity[i] <= 0.0 {
                        continue;
                    }
                    let in_file = entry_of
                        .get(&file)
                        .is_some_and(|e| e.counts.contains_key(short));
                    let in_symbol = !in_file
                        && inside[n].iter().any(|&sym| {
                            entry_of
                                .get(&sym)
                                .is_some_and(|e| e.counts.contains_key(short))
                        });
                    if in_file || in_symbol {
                        matched_terms += 1;
                        matched_rarity += term_rarity[i];
                    }
                }
                if matched_terms > 0 {
                    let coverage = matched_rarity / total_rarity;
                    let co_bonus = 1.0 + FILE_CO_OCCURRENCE_BONUS * (matched_terms - 1) as f64;
                    score *=
                        (FILE_ONE_TERM_FLOOR + (1.0 - FILE_ONE_TERM_FLOOR) * coverage) * co_bonus;
                }
            }
            if self.is_test_like(file) && !about_tests {
                score *= TEST_WEIGHT;
            } else if !about_qa && is_qa_or_fixture(&self.nodes[file].id) {
                score *= QA_FIXTURE_WEIGHT;
            }
            start[n] = score;
        }
        // A pinned file starts with the score of the best match on top
        // of its own. The files of a pinned folder share one such score.
        let mut pin_share = vec![0.0f64; files.len()];
        let mut pin_reason: Vec<Option<String>> = vec![None; files.len()];
        let pins: BTreeSet<&str> = options.pinned.iter().map(String::as_str).collect();
        for pin in pins {
            if pin.ends_with('/') {
                let members: Vec<usize> = (0..files.len())
                    .filter(|&n| in_pinned_folder(&self.nodes[files[n]].id, pin))
                    .collect();
                for &n in &members {
                    pin_share[n] += 1.0 / members.len() as f64;
                    pin_reason[n].get_or_insert(format!("you pinned its folder {pin}"));
                }
            } else if let Some(n) = files.iter().position(|&file| self.nodes[file].id == pin) {
                pin_share[n] += 1.0;
                pin_reason[n] = Some("you pinned it".to_string());
            }
        }
        let pinned_file = |n: usize| pin_share[n] >= 1.0;
        let best = start.iter().copied().fold(0.0f64, f64::max);
        if best <= 0.0 && pin_share.iter().all(|&share| share <= 0.0) {
            return pack;
        }
        let one_pin = if best > 0.0 { best } else { 1.0 };
        for n in 0..files.len() {
            start[n] += PIN_WEIGHT * one_pin * pin_share[n];
        }
        let matching: Vec<bool> = start.iter().map(|&score| score > 0.0).collect();
        let changed: BTreeSet<&str> = changed.iter().map(String::as_str).collect();
        let is_changed: Vec<bool> = files
            .iter()
            .map(|&file| changed.contains(self.nodes[file].id.as_str()))
            .collect();
        for n in 0..files.len() {
            if is_changed[n] {
                start[n] *= CHANGED_WEIGHT;
            }
        }
        let sum: f64 = start.iter().sum();
        for score in &mut start {
            *score /= sum;
        }

        // Step 3: move the scores along the links between files.
        let links = self.pack_links(&number);
        let mut out_degree = vec![0usize; files.len()];
        for &(from, _) in links.keys() {
            out_degree[from] += 1;
        }
        let mut roads: Vec<Vec<(usize, f64)>> = vec![Vec::new(); files.len()];
        for (&(from, to), link) in &links {
            let mut weight = (link.count as f64).sqrt();
            if link.exact == 0 {
                weight *= LIKELY_WEIGHT;
            }
            // A file that everything uses, or a top-level hub that imports
            // dozens of files, says little about one specific subsystem.
            let common_to = 1.0 + (1.0 + self.users[files[to]] as f64).ln();
            let common_from = if out_degree[from] > 4 {
                1.0 + ((out_degree[from] - 3) as f64).ln()
            } else {
                1.0
            };
            roads[from].push((to, weight / common_to));
            roads[to].push((from, weight * BACK_WEIGHT / common_from));
        }
        let leaving: Vec<f64> = roads
            .iter()
            .map(|road| road.iter().map(|(_, weight)| weight).sum())
            .collect();
        let mut score = start.clone();
        for _ in 0..ROUNDS {
            let mut next = vec![0.0f64; files.len()];
            let mut stuck = 0.0;
            for from in 0..files.len() {
                if leaving[from] <= 0.0 {
                    stuck += score[from];
                    continue;
                }
                for &(to, weight) in &roads[from] {
                    next[to] += FOLLOW * score[from] * weight / leaving[from];
                }
            }
            // What does not move along a link goes back to the start.
            for n in 0..files.len() {
                next[n] += (1.0 - FOLLOW + FOLLOW * stuck) * start[n];
            }
            score = next;
        }
        for (n, &file) in files.iter().enumerate() {
            // A test the person pinned is wanted as much as any file.
            if self.is_test_like(file) && !about_tests && !pinned_file(n) {
                score[n] *= TEST_WEIGHT;
            } else if !about_qa && !pinned_file(n) && is_qa_or_fixture(&self.nodes[file].id) {
                score[n] *= QA_FIXTURE_WEIGHT;
            }
        }

        // Step 4: the best files, each with its reasons. A file without
        // a reason that can be said in one line is left out.
        let mut order: Vec<usize> = (0..files.len()).filter(|&n| score[n] > 0.0).collect();
        order.sort_by(|&a, &b| {
            score[b]
                .total_cmp(&score[a])
                .then_with(|| self.nodes[files[a]].id.cmp(&self.nodes[files[b]].id))
        });
        let top = order.first().map_or(0.0, |&n| score[n]);
        for n in order {
            // A file the person pinned is always listed.
            if !pinned_file(n) {
                if score[n] < CUTOFF * top {
                    continue;
                }
                if !matching[n] && score[n] < LINKED_CUTOFF * top {
                    continue;
                }
            }
            let file = files[n];
            let mut reasons = Vec::new();
            reasons.extend(pin_reason[n].clone());
            if let Some(entry) = entry_of.get(&file) {
                let named = written(&asked, &entry.in_name);
                if !named.is_empty() {
                    reasons.push(format!("its path contains {}", quoted(&named)));
                }
                let told: Vec<&str> = written(&asked, &entry.in_comment)
                    .into_iter()
                    .filter(|word| !named.contains(word))
                    .collect();
                if !told.is_empty() {
                    reasons.push(format!("its description mentions {}", quoted(&told)));
                }
            }
            match inside[n].len() {
                0 => {}
                1 => reasons.push("1 thing inside matches".to_string()),
                many => reasons.push(format!("{many} things inside match")),
            }
            if is_changed[n] {
                reasons.push("changed since the last commit".to_string());
            }
            for (verb, forward) in [("uses", true), ("used by", false)] {
                let mut others: Vec<(usize, bool)> = links
                    .iter()
                    .filter_map(|(&(from, to), link)| {
                        let (me, other) = if forward { (from, to) } else { (to, from) };
                        (me == n && matching[other]).then_some((other, link.exact == 0))
                    })
                    .collect();
                others.sort_by(|a, b| {
                    start[b.0]
                        .total_cmp(&start[a.0])
                        .then_with(|| self.nodes[files[a.0]].id.cmp(&self.nodes[files[b.0]].id))
                });
                if others.is_empty() {
                    continue;
                }
                let mut names: Vec<String> = others
                    .iter()
                    .take(NAMES_SHOWN)
                    .map(|&(other, likely)| {
                        let path = &self.nodes[files[other]].id;
                        match (likely, pinned_file(other)) {
                            (true, _) => format!("{path} (likely)"),
                            (false, true) => format!("{path} (pinned)"),
                            (false, false) => path.clone(),
                        }
                    })
                    .collect();
                if others.len() > NAMES_SHOWN {
                    names.push(format!("{} more", others.len() - NAMES_SHOWN));
                }
                reasons.push(format!("{verb} {}", names.join(", ")));
            }
            if reasons.is_empty() {
                continue;
            }
            if pack.files.len() == options.max_files {
                pack.left_out += 1;
                continue;
            }
            let node = &self.nodes[file];
            pack.files.push(PackFile {
                path: node.id.clone(),
                lines: node.loc,
                description: node.doc.clone().or_else(|| node.summary.clone()),
                reasons,
                symbols: inside[n]
                    .iter()
                    .take(SYMBOLS_SHOWN)
                    .map(|&symbol| {
                        let node = &self.nodes[symbol];
                        PackSymbol {
                            id: node.id.clone(),
                            kind: node
                                .subkind
                                .clone()
                                .unwrap_or_else(|| node.kind.as_str().to_string()),
                            name: node.name.clone(),
                            start_line: node.start_line,
                            end_line: node.end_line,
                            signature: node.signature.clone(),
                        }
                    })
                    .collect(),
                score: score[n],
            });
        }
        pack
    }

    /// Every file, function and class as a bag of words.
    fn entries(&self) -> Vec<Entry> {
        let mut entries = Vec::new();
        for (index, node) in self.nodes.iter().enumerate() {
            if node.kind == NodeKind::Module {
                continue;
            }
            let mut entry = Entry {
                node: index,
                counts: BTreeMap::new(),
                in_name: BTreeSet::new(),
                in_comment: BTreeSet::new(),
                length: 0.0,
            };
            let mut add = |text: &str, weight: f64, comment: bool| {
                for word in words(text) {
                    if word.chars().count() < 2 {
                        continue;
                    }
                    let short = stem(&word);
                    *entry.counts.entry(short.clone()).or_insert(0.0) += weight;
                    entry.length += weight;
                    if comment {
                        entry.in_comment.insert(short);
                    } else {
                        entry.in_name.insert(short);
                    }
                }
            };
            add(&node.name, NAME_WEIGHT, false);
            if is_file(node.kind) {
                // The folders of the path. The file name was counted above.
                let folders = node.id.rsplit_once('/').map_or("", |(folders, _)| folders);
                add(folders, PATH_WEIGHT, false);
            }
            if let Some(text) = node.doc.as_ref().or(node.summary.as_ref()) {
                add(text, 1.0, true);
            }
            entries.push(entry);
        }
        entries
    }

    fn is_test_like(&self, file: usize) -> bool {
        if self.is_test(file) {
            return true;
        }
        let lower = self.nodes[file].id.to_ascii_lowercase();
        let name = lower.rsplit('/').next().unwrap_or(&lower);
        name == "tests.rs"
            || name.ends_with("_tests.rs")
            || name.ends_with("_test.rs")
            || name.ends_with(".test.ts")
            || name.ends_with(".spec.ts")
            || name.ends_with("_test.py")
            || name.ends_with("_test.go")
            || lower
                .split('/')
                .any(|seg| seg == "tests" || seg == "__tests__")
    }

    /// The links between files, by (number of the file that uses,
    /// number of the file that is used). A call from a function in one
    /// file to a function in another is a link between the two files.
    fn pack_links(&self, number: &[usize]) -> BTreeMap<(usize, usize), Link> {
        let mut links: BTreeMap<(usize, usize), Link> = BTreeMap::new();
        for (edge, &(src, dst)) in self.edges.iter().zip(&self.edge_ends) {
            // A test is linked to its code by its own imports and calls.
            if edge.kind == EdgeKind::TestedBy {
                continue;
            }
            let (Some(from), Some(to)) = (self.file_of[src], self.file_of[dst]) else {
                continue;
            };
            let (from, to) = (number[from], number[to]);
            if from == to || from == usize::MAX || to == usize::MAX {
                continue;
            }
            let link = links.entry((from, to)).or_default();
            link.count += 1;
            if edge.confidence == Confidence::Exact {
                link.exact += 1;
            }
        }
        links
    }
}

fn is_file(kind: NodeKind) -> bool {
    matches!(kind, NodeKind::File | NodeKind::Document | NodeKind::Config)
}

fn is_qa_or_fixture(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    lower
        .split('/')
        .any(|seg| matches!(seg, "qa" | "fixtures" | "__fixtures__"))
        || lower.contains("_fixtures.")
}

/// The words of the task, as written, that are in `found`.
fn written<'a>(asked: &'a [(String, String)], found: &BTreeSet<String>) -> Vec<&'a str> {
    asked
        .iter()
        .filter(|(_, short)| found.contains(short))
        .map(|(word, _)| word.as_str())
        .collect()
}

/// `"login", "redirect"`
fn quoted(words: &[&str]) -> String {
    words
        .iter()
        .map(|word| format!("\"{word}\""))
        .collect::<Vec<_>>()
        .join(", ")
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;
    use crate::extract::{count_lines, extract};
    use crate::lang::{classify, FileClass};
    use crate::resolve::{build_graph, ProjectFile};

    fn index_of(sources: &[(&str, &str)]) -> GraphIndex {
        let mut files: Vec<ProjectFile> = sources
            .iter()
            .map(|(path, source)| {
                let class = classify(path).expect("test file has a known extension");
                let facts = match class {
                    FileClass::Code(_, grammar) => Some(extract(grammar, source).unwrap()),
                    _ => None,
                };
                ProjectFile {
                    path: path.to_string(),
                    class,
                    facts,
                    loc: Some(count_lines(source)),
                }
            })
            .collect();
        files.sort_by(|a, b| a.path.cmp(&b.path));
        GraphIndex::new(build_graph(Path::new("/does/not/exist"), &files).graph)
    }

    /// A small shop: a page that calls the login code, which calls a
    /// helper that everything uses.
    fn shop() -> GraphIndex {
        index_of(&[
            (
                "src/auth/login.ts",
                "import { log } from \"../util/log\";\n\n/** Sends the user to the page they came from. */\nexport function loginRedirect(next: string): string {\n  log(next);\n  return next;\n}\n",
            ),
            (
                "src/pages/account.ts",
                "import { loginRedirect } from \"../auth/login\";\n\nexport function openAccount(): string {\n  return loginRedirect(\"/account\");\n}\n",
            ),
            (
                "src/util/log.ts",
                "export function log(text: string): void {\n  console.log(text);\n}\n",
            ),
            (
                "src/cart/total.ts",
                "export function cartTotal(prices: number[]): number {\n  return prices.reduce((a, b) => a + b, 0);\n}\n",
            ),
        ])
    }

    fn paths(pack: &Pack) -> Vec<&str> {
        pack.files.iter().map(|file| file.path.as_str()).collect()
    }

    #[test]
    fn splits_code_names_into_words() {
        assert_eq!(words("loginRedirect"), ["login", "redirect"]);
        assert_eq!(words("login_redirect-url"), ["login", "redirect", "url"]);
        assert_eq!(words("HTTPServer2"), ["http", "server", "2"]);
        assert_eq!(words("src/auth/Login.tsx"), ["src", "auth", "login", "tsx"]);
        assert_eq!(words("3d"), ["3d"]);
        assert_eq!(words("3DCanvas"), ["3d", "canvas"]);
        assert_eq!(words("render3D"), ["render", "3d"]);
        assert_eq!(words("scene_2d"), ["scene", "2d"]);
        assert_eq!(words("  "), Vec::<String>::new());
    }

    #[test]
    fn word_endings_do_not_matter() {
        for word in ["redirects", "redirected", "redirecting"] {
            assert_eq!(stem(word), "redirect", "{word}");
        }
        assert_eq!(stem("rendering"), stem("render"));
        assert_eq!(stem("rendered"), stem("render"));
        assert_eq!(stem("scanning"), stem("scan"));
        assert_eq!(stem("queries"), stem("query"));
        assert_eq!(stem("caches"), stem("cache"));
        assert_eq!(stem("addresses"), stem("address"));
        // Too short to cut.
        assert_eq!(stem("is"), "is");
    }

    #[test]
    fn conceptual_3d_rendering_ranks_canvas_above_generic_ui_render_methods() {
        let index = index_of(&[
            (
                "crates/app/src/views/welcome.rs",
                "//! Welcome screen layout.\n\
                 pub struct WelcomeView;\n\
                 impl WelcomeView {\n\
                   fn render_header(&self) {}\n\
                   fn render_body(&self) {}\n\
                   fn render_footer(&self) {}\n\
                   fn render_pill(&self) {}\n\
                   fn render_tabs(&self) {}\n\
                   fn render_badge(&self) {}\n\
                   fn render_panel(&self) {}\n\
                 }\n",
            ),
            (
                "crates/app/src/views/settings.rs",
                "//! Settings screen.\n\
                 pub struct SettingsView;\n\
                 impl SettingsView {\n\
                   fn render_row(&self) {}\n\
                   fn render_toggle(&self) {}\n\
                   fn render_group(&self) {}\n\
                 }\n",
            ),
            (
                "crates/app/src/views/sidebar.rs",
                "//! Sidebar view.\n\
                 pub struct SidebarView;\n\
                 impl SidebarView {\n\
                   fn render_list(&self) {}\n\
                   fn render_item(&self) {}\n\
                 }\n",
            ),
            (
                "crates/app/src/canvas/parts_geom.rs",
                "//! 3D camera projection and box geometry helpers.\n\
                 pub struct Camera3D;\n\
                 pub fn project_3d_box() {}\n",
            ),
            (
                "crates/app/src/canvas/parts_paint.rs",
                "//! Renders the 3D scene frame onto the canvas.\n\
                 use crate::canvas::parts_geom::project_3d_box;\n\
                 pub fn render_3d_scene() { project_3d_box(); }\n",
            ),
            (
                "crates/app/src/qa/perf_fixtures.rs",
                "//! Synthetic 3D scene benchmark fixture.\n\
                 pub fn render_3d_fixture() {}\n",
            ),
        ]);
        let pack = index.pack("how does 3d rendering work", &[], &PackOptions::default());
        let ranked = paths(&pack);
        assert!(
            ranked.len() >= 2,
            "expected at least 2 ranked files, got {pack:#?}"
        );
        assert!(
            ranked[0].starts_with("crates/app/src/canvas/"),
            "expected a canvas/3D file first, got {ranked:?}"
        );
        let paint_pos = ranked
            .iter()
            .position(|p| *p == "crates/app/src/canvas/parts_paint.rs")
            .expect("canvas/parts_paint.rs must be ranked");
        let geom_pos = ranked
            .iter()
            .position(|p| *p == "crates/app/src/canvas/parts_geom.rs")
            .expect("canvas/parts_geom.rs must be ranked");
        if let Some(welcome_pos) = ranked
            .iter()
            .position(|p| *p == "crates/app/src/views/welcome.rs")
        {
            assert!(
                paint_pos < welcome_pos && geom_pos < welcome_pos,
                "canvas 3D files must rank above generic UI welcome.rs: {ranked:?}"
            );
        }
    }

    #[test]
    fn the_file_a_task_names_comes_first() {
        let pack = shop().pack("fix the login redirect", &[], &PackOptions::default());
        assert_eq!(paths(&pack)[0], "src/auth/login.ts", "{pack:#?}");
        let first = &pack.files[0];
        assert!(first.reasons[0].contains("\"login\""), "{first:#?}");
        assert_eq!(first.symbols[0].name, "loginRedirect");
        assert_eq!(first.symbols[0].start_line, Some(4));
        assert_eq!(pack.unmatched, ["fix"]);
        assert_eq!(pack.words, ["fix", "login", "redirect"]);
    }

    #[test]
    fn a_file_that_uses_a_match_is_listed_with_that_reason() {
        let pack = shop().pack("login redirect", &[], &PackOptions::default());
        let page = pack
            .files
            .iter()
            .find(|file| file.path == "src/pages/account.ts")
            .expect("the page that calls the login code is listed");
        assert!(
            page.reasons.iter().any(|r| r == "uses src/auth/login.ts"),
            "{page:#?}"
        );
        let helper = pack
            .files
            .iter()
            .find(|file| file.path == "src/util/log.ts")
            .expect("the helper the login code calls is listed");
        assert!(
            helper
                .reasons
                .iter()
                .any(|r| r == "used by src/auth/login.ts"),
            "{helper:#?}"
        );
        // Nothing links the cart to the login code.
        assert!(!paths(&pack).contains(&"src/cart/total.ts"), "{pack:#?}");
    }

    #[test]
    fn a_changed_file_says_so_and_a_change_alone_is_no_reason() {
        let index = shop();
        let changed = [
            "src/pages/account.ts".to_string(),
            "src/cart/total.ts".to_string(),
        ];
        let pack = index.pack("login redirect", &changed, &PackOptions::default());
        let page = pack
            .files
            .iter()
            .find(|file| file.path == "src/pages/account.ts")
            .expect("the page that calls the login code is listed");
        assert!(
            page.reasons
                .iter()
                .any(|r| r == "changed since the last commit"),
            "{page:#?}"
        );
        // The cart changed too, but nothing links it to the task.
        assert!(!paths(&pack).contains(&"src/cart/total.ts"), "{pack:#?}");
    }

    #[test]
    fn no_match_gives_an_empty_answer_that_names_the_words() {
        let pack = shop().pack("payment webhook", &[], &PackOptions::default());
        assert!(pack.files.is_empty());
        assert_eq!(pack.unmatched, ["payment", "webhook"]);
        // Only words that say nothing: there is nothing to look for.
        let pack = shop().pack("the of a", &[], &PackOptions::default());
        assert!(pack.files.is_empty() && pack.words.is_empty());
    }

    #[test]
    fn the_answer_is_cut_at_max_files_and_counts_the_rest() {
        let options = PackOptions {
            max_files: 1,
            ..PackOptions::default()
        };
        let pack = shop().pack("login redirect", &[], &options);
        assert_eq!(paths(&pack), ["src/auth/login.ts"]);
        assert_eq!(pack.left_out, 2);
    }

    #[test]
    fn the_same_task_gives_the_same_answer() {
        let first = shop().pack("login redirect account", &[], &PackOptions::default());
        let second = shop().pack("login redirect account", &[], &PackOptions::default());
        assert_eq!(
            serde_json::to_string(&first).unwrap(),
            serde_json::to_string(&second).unwrap()
        );
    }

    #[test]
    fn a_test_file_comes_after_the_code_unless_the_task_is_about_tests() {
        let index = index_of(&[
            (
                "src/cart.ts",
                "export function cartTotal(prices: number[]): number {\n  return prices.length;\n}\n",
            ),
            (
                "src/cart.test.ts",
                "import { cartTotal } from \"./cart\";\n\nexport function testCartTotal(): number {\n  return cartTotal([1]);\n}\n",
            ),
        ]);
        let pack = index.pack("cart total", &[], &PackOptions::default());
        assert_eq!(paths(&pack), ["src/cart.ts", "src/cart.test.ts"]);
    }

    fn pinned(paths: &[&str]) -> PackOptions {
        PackOptions {
            pinned: paths.iter().map(|path| path.to_string()).collect(),
            ..PackOptions::default()
        }
    }

    #[test]
    fn a_pinned_file_comes_first_whatever_the_task_says() {
        let pack = shop().pack("login redirect", &[], &pinned(&["src/cart/total.ts"]));
        assert_eq!(paths(&pack)[0], "src/cart/total.ts", "{pack:#?}");
        assert_eq!(pack.files[0].reasons, ["you pinned it"]);
        // The file the task names is still there, right after.
        assert_eq!(paths(&pack)[1], "src/auth/login.ts", "{pack:#?}");
        // A pin of a file that is not on the map changes nothing.
        let plain = shop().pack("login redirect", &[], &PackOptions::default());
        let lost = shop().pack("login redirect", &[], &pinned(&["src/gone.ts"]));
        assert_eq!(paths(&lost), paths(&plain));
    }

    #[test]
    fn what_a_pinned_file_links_to_moves_up() {
        let plain = shop().pack("cart total", &[], &PackOptions::default());
        assert!(!paths(&plain).contains(&"src/auth/login.ts"), "{plain:#?}");
        let pack = shop().pack("cart total", &[], &pinned(&["src/pages/account.ts"]));
        let login = pack
            .files
            .iter()
            .find(|file| file.path == "src/auth/login.ts")
            .expect("the file the pinned page uses is listed");
        assert!(
            login
                .reasons
                .iter()
                .any(|reason| reason == "used by src/pages/account.ts (pinned)"),
            "{login:#?}"
        );
    }

    #[test]
    fn pins_alone_give_a_list_and_a_pinned_folder_names_itself() {
        let pack = shop().pack("", &[], &pinned(&["src/auth/"]));
        assert_eq!(paths(&pack)[0], "src/auth/login.ts", "{pack:#?}");
        assert_eq!(pack.files[0].reasons[0], "you pinned its folder src/auth/");
        // No pins and no words: nothing.
        assert!(shop()
            .pack("", &[], &PackOptions::default())
            .files
            .is_empty());
    }
}
