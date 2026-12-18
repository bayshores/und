//! Exact AST/graph-fact Rehearse questions (`calls`, `called_by`, `defined_in`,
//! `imports`, and `affected`).

use std::cell::RefCell;
use std::collections::{HashMap, HashSet, VecDeque};

use super::{is_boilerplate_file, Choice, Question, RehearseOptions, Rng, CHOICES};
use crate::lang::is_test_path;
use crate::model::{Confidence, EdgeKind, NodeKind};
use crate::tour::plain_name;
use crate::view::GraphIndex;
use crate::voice::Voice;

/// A question before its choices are put in a random order. `right`,
/// `wrong` and `subject` are positions in the graph's list of nodes.
struct Draft {
    kind: &'static str,
    prompt: String,
    right: usize,
    wrong: Vec<usize>,
    explanation: String,
    /// The thing the question is about.
    subject: usize,
}

/// Does `text` contain `name` as a whole word?
pub(super) fn mentions(text: &str, name: &str) -> bool {
    if name.is_empty() {
        return true;
    }
    let is_word = |c: char| c.is_alphanumeric() || c == '_';
    text.match_indices(name).any(|(start, found)| {
        let before = text[..start].chars().next_back();
        let after = text[start + found.len()..].chars().next();
        !before.is_some_and(is_word) && !after.is_some_and(is_word)
    })
}

/// `Store.save` for the id `src/store.rs#Store.save`.
fn label_of(id: &str) -> &str {
    id.rsplit_once('#').map(|(_, name)| name).unwrap_or(id)
}

/// The line that loads another file, in the words of the file's own
/// language: Rust writes `use` or `mod`, the other languages `import`.
fn import_line_of(path: &str) -> &'static str {
    if path.ends_with(".rs") {
        "a `use` or `mod` line"
    } else {
        "an `import` line"
    }
}

/// `store` for `src/store.rs`: the name other files use for a file.
fn stem_of(path: &str) -> &str {
    let file_name = path.rsplit('/').next().unwrap_or(path);
    file_name.split('.').next().unwrap_or(file_name)
}

/// True when the file's stem obviously gives away the answer to
/// "Which file holds `<symbol>`?" (for example `RehearsePanel` in
/// `RehearsePanel.tsx` or `Store.save` in `src/store.rs`).
pub(super) fn filename_gives_away(symbol_label: &str, file_path: &str) -> bool {
    let normalize = |s: &str| -> String {
        s.chars()
            .filter(|c| c.is_ascii_alphanumeric())
            .map(|c| c.to_ascii_lowercase())
            .collect()
    };
    let stem = normalize(stem_of(file_path));
    if stem.is_empty() {
        return false;
    }
    let full = normalize(symbol_label);
    if stem == full {
        return true;
    }
    if stem.len() >= 3 && (full.contains(&stem) || stem.contains(&full)) {
        return true;
    }
    // Check owner/method segments separately (e.g. `Store.save` -> `store`, `save`).
    for segment in symbol_label.split(['.', ':', '#']) {
        let seg = normalize(segment);
        if seg.len() >= 3
            && (seg == stem || (stem.len() >= 3 && (seg.contains(&stem) || stem.contains(&seg))))
        {
            return true;
        }
    }
    false
}

/// True when the answer symbol's name is trivially guessable from the question
/// symbol's name by substring/stem matching (e.g. `GraphIndex.searchEngine` ->
/// `SearchEngine`, `createParser` -> `Parser`, `Store.save` -> `save_all`).
pub(super) fn symbol_gives_away(question_label: &str, answer_label: &str) -> bool {
    let normalize = |s: &str| -> String {
        s.chars()
            .filter(|c| c.is_ascii_alphanumeric())
            .map(|c| c.to_ascii_lowercase())
            .collect()
    };
    let q_full = normalize(question_label);
    let a_full = normalize(answer_label);
    if q_full.is_empty() || a_full.is_empty() {
        return false;
    }
    if q_full == a_full {
        return true;
    }
    if q_full.len() >= 4
        && a_full.len() >= 4
        && (q_full.contains(&a_full) || a_full.contains(&q_full))
    {
        return true;
    }
    let q_segs: Vec<String> = question_label
        .split(['.', ':', '#'])
        .map(normalize)
        .filter(|s| s.len() >= 4)
        .collect();
    let a_segs: Vec<String> = answer_label
        .split(['.', ':', '#'])
        .map(normalize)
        .filter(|s| s.len() >= 4)
        .collect();
    for qs in &q_segs {
        for as_ in &a_segs {
            if qs == as_ || qs.contains(as_.as_str()) || as_.contains(qs.as_str()) {
                return true;
            }
        }
    }
    false
}

/// True when two file stems share a trivial substring giveaway (`search.ts` ->
/// `search_types.ts`).
fn file_stem_gives_away(a_path: &str, b_path: &str) -> bool {
    let normalize = |s: &str| -> String {
        s.chars()
            .filter(|c| c.is_ascii_alphanumeric())
            .map(|c| c.to_ascii_lowercase())
            .collect()
    };
    let a = normalize(stem_of(a_path));
    let b = normalize(stem_of(b_path));
    a.len() >= 4 && b.len() >= 4 && (a == b || a.contains(&b) || b.contains(&a))
}

/// The graph plus the project's source text, while questions are made.
struct Maker<'a> {
    index: &'a GraphIndex,
    read: &'a dyn Fn(&str) -> Option<String>,
    texts: RefCell<HashMap<usize, Option<String>>>,
    /// (from, to) for every link of the graph, proven or guessed.
    linked: HashSet<(usize, usize)>,
    /// (file, file) for every link between two files.
    file_linked: HashSet<(usize, usize)>,
    /// (file, file) for every HTTP request link between two files.
    request_linked: HashSet<(usize, usize)>,
    /// Entry files of the project (proven starting files).
    entry_files: HashSet<usize>,
    /// Reverse file dependency map (`file -> direct dependents`).
    file_used_by: HashMap<usize, Vec<usize>>,
    /// Functions and substantive files outside tests: what questions are about.
    functions: Vec<usize>,
    files: Vec<usize>,
    /// When true, all choices map to distinct files on the Territory Map.
    distinct_files: bool,
    voice: Voice,
}

impl Maker<'_> {
    fn id(&self, node: usize) -> &str {
        &self.index.nodes[node].id
    }

    /// The text of a file. `None` if it cannot be read.
    fn file_text(&self, file: usize) -> Option<String> {
        self.texts
            .borrow_mut()
            .entry(file)
            .or_insert_with(|| (self.read)(self.id(file)))
            .clone()
    }

    /// The lines of one function or class.
    fn body(&self, node: usize) -> Option<String> {
        let found = &self.index.nodes[node];
        let (start, end) = (found.start_line? as usize, found.end_line? as usize);
        let text = self.file_text(self.index.file_of[node]?)?;
        Some(
            text.lines()
                .skip(start.saturating_sub(1))
                .take(end + 1 - start)
                .collect::<Vec<_>>()
                .join("\n"),
        )
    }

    fn where_is(&self, node: usize) -> String {
        self.index.nodes[node].path.clone().unwrap_or_default()
    }

    /// "`run` calls `load` on line 9 of src/app.ts": the fact behind a
    /// question about a call.
    fn call_fact(&self, src: usize, dst: usize, on_line: &str) -> String {
        let (caller, called, place) = (
            label_of(self.id(src)),
            label_of(self.id(dst)),
            self.where_is(src),
        );
        match self.voice {
            Voice::Written => format!("`{caller}` calls `{called}`{on_line} of {place}."),
            Voice::Spoken => format!("`{caller}` calls `{called}`{on_line} of {place}"),
        }
    }

    /// Put the right choice among the wrong ones, in a random order.
    fn finish(&self, rng: &mut Rng, draft: Draft) -> Option<Question> {
        let Draft {
            kind,
            prompt,
            right,
            wrong,
            explanation,
            subject,
        } = draft;
        // A question with one wrong choice is a coin flip: not worth asking.
        if wrong.len() < 2 {
            return None;
        }
        let as_file = matches!(
            kind,
            "defined_in"
                | "imports"
                | "affected"
                | "entry_point"
                | "part_bridge"
                | "hub_dependents"
        );
        let choice = |node: usize| Choice {
            label: if as_file {
                self.id(node).to_string()
            } else {
                label_of(self.id(node)).to_string()
            },
            id: self.id(node).to_string(),
            file: self.index.file_of[node].map(|f| self.id(f).to_string()),
        };
        let mut choices: Vec<Choice> = wrong.into_iter().map(choice).collect();
        choices.push(choice(right));
        rng.shuffle(&mut choices);
        let answer = choices
            .iter()
            .position(|found| found.id == self.id(right))?;
        let view = if self.distinct_files {
            self.index.file_of[subject]
                .map(|file| self.index.home_view_of(file))
                .unwrap_or_else(|| self.index.home_view_of(subject))
        } else {
            self.index.home_view_of(subject)
        };
        Some(Question {
            kind,
            prompt,
            choices,
            answer,
            explanation,
            node: self.id(subject).to_string(),
            view,
        })
    }

    /// Up to three wrong choices out of `pool`, with labels that differ
    /// from each other and from the right answer. Strongly prefers choices
    /// whose plain display role (`plain::plain_role_for_file`) differs from
    /// the right answer and from already-picked distractors, falling back to
    /// colliding roles only when fewer than three distinct roles are
    /// available. When `distinct_files` is enabled, every choice also maps to
    /// a distinct file different from `subject_file`.
    fn pick_wrong(
        &self,
        rng: &mut Rng,
        pool: &[usize],
        right: usize,
        subject_file: Option<usize>,
        by_file: bool,
        is_wrong: impl Fn(usize) -> bool,
    ) -> Vec<usize> {
        let label = |node: usize| {
            if by_file {
                self.id(node)
            } else {
                label_of(self.id(node))
            }
        };
        let role_of = |node: usize| -> Option<String> {
            self.index.file_of[node].map(|file| {
                crate::plain::plain_role_for_file(&self.index.nodes[file]).to_ascii_lowercase()
            })
        };
        let right_file = self.index.file_of[right];
        let right_role = role_of(right);
        let mut pool = pool.to_vec();
        rng.shuffle(&mut pool);
        let file_ok = |candidate: usize, taken: &[usize]| -> bool {
            if !self.distinct_files {
                return true;
            }
            let cand_file = self.index.file_of[candidate];
            cand_file.is_some()
                && cand_file != right_file
                && cand_file != subject_file
                && taken
                    .iter()
                    .all(|&other| self.index.file_of[other] != cand_file)
        };
        let mut taken: Vec<usize> = Vec::new();
        let mut taken_roles: Vec<Option<String>> = vec![right_role];
        let mut fallback: Vec<usize> = Vec::new();
        for candidate in pool {
            if taken.len() == CHOICES - 1 {
                break;
            }
            let fresh = candidate != right
                && self.index.nodes[candidate].name != self.index.nodes[right].name
                && taken.iter().all(|&other| label(other) != label(candidate));
            if !fresh || !file_ok(candidate, &taken) || !is_wrong(candidate) {
                continue;
            }
            let cand_role = role_of(candidate);
            let role_distinct = cand_role
                .as_ref()
                .is_none_or(|role| !taken_roles.iter().any(|seen| seen.as_ref() == Some(role)));
            if role_distinct {
                taken.push(candidate);
                taken_roles.push(cand_role);
            } else {
                fallback.push(candidate);
            }
        }
        // Only fall back to colliding plain roles when fewer than CHOICES - 1
        // distinct roles existed among valid distractors.
        for candidate in fallback {
            if taken.len() == CHOICES - 1 {
                break;
            }
            let fresh = taken.iter().all(|&other| label(other) != label(candidate));
            if fresh && file_ok(candidate, &taken) {
                taken.push(candidate);
            }
        }
        taken
    }

    /// "Which of these does `run` call?"
    fn calls(
        &self,
        rng: &mut Rng,
        (src, dst, line): (usize, usize, Option<u32>),
    ) -> Option<Question> {
        let src_file = self.index.file_of[src]?;
        let dst_file = self.index.file_of[dst]?;
        if is_boilerplate_file(self.index, src_file) || is_boilerplate_file(self.index, dst_file) {
            return None;
        }
        if self.distinct_files && src_file == dst_file {
            return None;
        }
        if symbol_gives_away(label_of(self.id(src)), label_of(self.id(dst))) {
            return None;
        }
        let body = self.body(src)?;
        let wrong = self.pick_wrong(rng, &self.functions, dst, Some(src_file), false, |d| {
            d != src
                && !self.linked.contains(&(src, d))
                && !mentions(&body, &self.index.nodes[d].name)
        });
        let on_line = line
            .map(|line| format!(" on line {line}"))
            .unwrap_or_default();
        self.finish(
            rng,
            Draft {
                kind: "calls",
                prompt: match self.voice {
                    Voice::Written => format!(
                        "Which of these does `{}` (in {}) call?",
                        label_of(self.id(src)),
                        self.where_is(src)
                    ),
                    Voice::Spoken => format!(
                        "which of these does `{}` in {} call?",
                        label_of(self.id(src)),
                        self.where_is(src)
                    ),
                },
                right: dst,
                wrong,
                explanation: self.call_fact(src, dst, &on_line),
                subject: src,
            },
        )
    }

    /// "Which of these calls `helper`?"
    fn called_by(
        &self,
        rng: &mut Rng,
        (src, dst, line): (usize, usize, Option<u32>),
    ) -> Option<Question> {
        let src_file = self.index.file_of[src]?;
        let dst_file = self.index.file_of[dst]?;
        if is_boilerplate_file(self.index, src_file) || is_boilerplate_file(self.index, dst_file) {
            return None;
        }
        if self.distinct_files && src_file == dst_file {
            return None;
        }
        if symbol_gives_away(label_of(self.id(dst)), label_of(self.id(src))) {
            return None;
        }
        let name = &self.index.nodes[dst].name;
        let wrong = self.pick_wrong(rng, &self.functions, src, Some(dst_file), false, |d| {
            d != dst
                && !self.linked.contains(&(d, dst))
                && self.body(d).is_some_and(|body| !mentions(&body, name))
        });
        let on_line = line
            .map(|line| format!(" on line {line}"))
            .unwrap_or_default();
        self.finish(
            rng,
            Draft {
                kind: "called_by",
                prompt: match self.voice {
                    Voice::Written => format!(
                        "Which of these calls `{}` (from {})?",
                        label_of(self.id(dst)),
                        self.where_is(dst)
                    ),
                    Voice::Spoken => format!(
                        "which of these calls `{}` from {}?",
                        label_of(self.id(dst)),
                        self.where_is(dst)
                    ),
                },
                right: src,
                wrong,
                explanation: self.call_fact(src, dst, &on_line),
                subject: dst,
            },
        )
    }

    /// "Which file holds `Store.save`?"
    fn defined_in(&self, rng: &mut Rng, node: usize) -> Option<Question> {
        let file = self.index.file_of[node]?;
        if is_boilerplate_file(self.index, file) {
            return None;
        }
        let name = &self.index.nodes[node].name;
        let label = label_of(self.id(node));
        // Skip tautological prompts where the filename gives away the answer.
        if filename_gives_away(label, self.id(file)) {
            return None;
        }
        // Skip names that several files define: the question would be unfair.
        let same_name = self
            .index
            .nodes
            .iter()
            .filter(|other| other.name == *name && other.path.is_some())
            .count();
        if same_name != 1 {
            return None;
        }
        let wrong = self.pick_wrong(rng, &self.files, file, None, true, |_| true);
        let found = &self.index.nodes[node];
        let lines = match (found.start_line, found.end_line) {
            (Some(start), Some(end)) => format!(", lines {start} to {end}"),
            _ => String::new(),
        };
        self.finish(
            rng,
            Draft {
                kind: "defined_in",
                prompt: match self.voice {
                    Voice::Written => format!("Which file holds `{label}`?"),
                    Voice::Spoken => format!("which file is `{label}` in?"),
                },
                right: file,
                wrong,
                explanation: match self.voice {
                    Voice::Written => format!("`{label}` is written in {}{lines}.", self.id(file)),
                    Voice::Spoken => format!("`{label}` is in {}{lines}", self.id(file)),
                },
                subject: node,
            },
        )
    }

    /// "Which of these files does `src/app.ts` load with an `import` line?"
    fn imports(
        &self,
        rng: &mut Rng,
        (src, dst, line): (usize, usize, Option<u32>),
    ) -> Option<Question> {
        if is_boilerplate_file(self.index, src)
            || is_boilerplate_file(self.index, dst)
            || file_stem_gives_away(self.id(src), self.id(dst))
        {
            return None;
        }
        let text = self.file_text(src)?;
        let wrong = self.pick_wrong(rng, &self.files, dst, Some(src), true, |d| {
            d != src
                && !self.file_linked.contains(&(src, d))
                && !mentions(&text, stem_of(self.id(d)))
        });
        let on_line = line
            .map(|line| format!(" on line {line}"))
            .unwrap_or_default();
        self.finish(
            rng,
            Draft {
                kind: "imports",
                prompt: match self.voice {
                    Voice::Written => format!(
                        "Which of these files does `{}` load with {}?",
                        self.id(src),
                        import_line_of(self.id(src))
                    ),
                    Voice::Spoken => {
                        format!("which of these files does `{}` load?", self.id(src))
                    }
                },
                right: dst,
                wrong,
                explanation: match self.voice {
                    Voice::Written => format!("{} loads {}{on_line}.", self.id(src), self.id(dst)),
                    Voice::Spoken => format!("{} loads {}{on_line}", self.id(src), self.id(dst)),
                },
                subject: src,
            },
        )
    }

    /// "You change `Store.keep`. Which of these files could break?"
    fn affected(
        &self,
        rng: &mut Rng,
        (src, dst, line): (usize, usize, Option<u32>),
    ) -> Option<Question> {
        let (user, home) = (self.index.file_of[src]?, self.index.file_of[dst]?);
        if user == home
            || is_boilerplate_file(self.index, user)
            || is_boilerplate_file(self.index, home)
        {
            return None;
        }
        let name = &self.index.nodes[dst].name;
        let wrong = self.pick_wrong(rng, &self.files, user, Some(home), true, |d| {
            d != home
                && !self.file_linked.contains(&(d, home))
                && self.file_text(d).is_some_and(|text| !mentions(&text, name))
        });
        let on_line = line
            .map(|line| match self.voice {
                Voice::Written => format!(" (line {line})"),
                Voice::Spoken => format!(" on line {line}"),
            })
            .unwrap_or_default();
        self.finish(
            rng,
            Draft {
                kind: "affected",
                prompt: match self.voice {
                    Voice::Written => format!(
                        "You change `{}` in {}. Which of these files uses it, so it could break?",
                        label_of(self.id(dst)),
                        self.id(home)
                    ),
                    Voice::Spoken => format!(
                        "you change `{}` in {}. which of these files could break?",
                        label_of(self.id(dst)),
                        self.id(home)
                    ),
                },
                right: user,
                wrong,
                explanation: match self.voice {
                    Voice::Written => format!(
                        "`{}` in {} calls `{}`{on_line}, so a change to it can break that file.",
                        label_of(self.id(src)),
                        self.id(user),
                        label_of(self.id(dst))
                    ),
                    Voice::Spoken => format!(
                        "`{}` in {} calls `{}`{on_line}, so changing `{}` can break it",
                        label_of(self.id(src)),
                        self.id(user),
                        label_of(self.id(dst)),
                        label_of(self.id(dst))
                    ),
                },
                subject: dst,
            },
        )
    }

    /// Architectural question: "Where does the web app start when you run it?"
    fn entry_point(&self, rng: &mut Rng, entry_file: usize) -> Option<Question> {
        if is_boilerplate_file(self.index, entry_file) {
            return None;
        }
        let part = self.index.layer_of(entry_file)?;
        if !part.kind.is_program() {
            return None;
        }
        // Only ask when this part has a single unambiguous starting file.
        let part_entries = self
            .entry_files
            .iter()
            .filter(|&&f| self.index.layer_of(f).is_some_and(|p| p.id == part.id))
            .count();
        if part_entries != 1 {
            return None;
        }
        let part_phrase = {
            let name = plain_name(part);
            if name.ends_with('/') {
                format!("code in {name}")
            } else {
                format!("the {name}")
            }
        };
        let wrong = self.pick_wrong(rng, &self.files, entry_file, None, true, |d| {
            !self.entry_files.contains(&d)
        });
        let entry_id = self.id(entry_file);
        self.finish(
            rng,
            Draft {
                kind: "entry_point",
                prompt: match self.voice {
                    Voice::Written => format!("Where does {part_phrase} start when it runs?"),
                    Voice::Spoken => format!("where does {part_phrase} start when you run it?"),
                },
                right: entry_file,
                wrong,
                explanation: match self.voice {
                    Voice::Written => format!(
                        "`{entry_id}` is the starting file of {part_phrase}, and the rest of the code is reached from there."
                    ),
                    Voice::Spoken => format!(
                        "`{entry_id}` starts {part_phrase}, and the rest runs from there"
                    ),
                },
                subject: entry_file,
            },
        )
    }

    /// Architectural question about a cross-part bridge (an HTTP request or
    /// direct cross-part call/import connecting two program parts).
    fn part_bridge(
        &self,
        rng: &mut Rng,
        (src, dst, is_request, line): (usize, usize, bool, Option<u32>),
    ) -> Option<Question> {
        let (src_file, dst_file) = (self.index.file_of[src]?, self.index.file_of[dst]?);
        if src_file == dst_file
            || is_boilerplate_file(self.index, src_file)
            || is_boilerplate_file(self.index, dst_file)
        {
            return None;
        }
        let (from_part, to_part) = (
            self.index.layer_of(src_file)?,
            self.index.layer_of(dst_file)?,
        );
        if !from_part.kind.is_program() || !to_part.kind.is_program() || from_part.id == to_part.id
        {
            return None;
        }
        let part_label = |part: &crate::parts::Part| -> String {
            let name = plain_name(part);
            if name.ends_with('/') {
                format!("code in {name}")
            } else {
                format!("the {name}")
            }
        };
        let from_label = part_label(from_part);
        let to_label = part_label(to_part);
        let on_line = line.map(|l| format!(" on line {l}")).unwrap_or_default();

        if is_request {
            let wrong = self.pick_wrong(rng, &self.files, dst_file, Some(src_file), true, |d| {
                d != src_file
                    && !self.request_linked.contains(&(src_file, d))
                    && !self.file_linked.contains(&(src_file, d))
            });
            let src_fn = label_of(self.id(src));
            let dst_fn = label_of(self.id(dst));
            let src_file_id = self.id(src_file);
            let dst_file_id = self.id(dst_file);
            self.finish(
                rng,
                Draft {
                    kind: "part_bridge",
                    prompt: match self.voice {
                        Voice::Written => format!(
                            "When `{src_fn}` in `{src_file_id}` sends a request to {to_label}, which file answers it?"
                        ),
                        Voice::Spoken => format!(
                            "when `{src_fn}` in `{src_file_id}` sends a request to {to_label}, which file answers it?"
                        ),
                    },
                    right: dst_file,
                    wrong,
                    explanation: match self.voice {
                        Voice::Written => format!(
                            "`{src_fn}` in `{src_file_id}` sends a request answered by `{dst_fn}` in `{dst_file_id}`{on_line}."
                        ),
                        Voice::Spoken => format!(
                            "`{src_fn}` in `{src_file_id}` sends a request answered by `{dst_fn}` in `{dst_file_id}`{on_line}"
                        ),
                    },
                    subject: src_file,
                },
            )
        } else {
            let text = self.file_text(src_file)?;
            let wrong = self.pick_wrong(rng, &self.files, dst_file, Some(src_file), true, |d| {
                d != src_file
                    && !self.file_linked.contains(&(src_file, d))
                    && !mentions(&text, stem_of(self.id(d)))
            });
            let src_file_id = self.id(src_file);
            let dst_file_id = self.id(dst_file);
            self.finish(
                rng,
                Draft {
                    kind: "part_bridge",
                    prompt: match self.voice {
                        Voice::Written => format!(
                            "Which file in {to_label} does `{src_file_id}` in {from_label} reach into?"
                        ),
                        Voice::Spoken => format!(
                            "which file in {to_label} does `{src_file_id}` in {from_label} reach into?"
                        ),
                    },
                    right: dst_file,
                    wrong,
                    explanation: match self.voice {
                        Voice::Written => format!(
                            "`{src_file_id}` in {from_label} reaches into `{dst_file_id}` in {to_label}{on_line}."
                        ),
                        Voice::Spoken => format!(
                            "`{src_file_id}` in {from_label} reaches into `{dst_file_id}` in {to_label}{on_line}"
                        ),
                    },
                    subject: src_file,
                },
            )
        }
    }

    /// Architectural hub-impact question: "If you change `<hub_file>` (used by
    /// N files), which of these files relies on it?"
    /// Wrong choices are guaranteed outside the transitive reverse-dependency
    /// closure of `hub_file`.
    fn hub_dependents(&self, rng: &mut Rng, hub_file: usize) -> Option<Question> {
        let users_count = self.index.users[hub_file];
        if users_count < 2 || is_boilerplate_file(self.index, hub_file) {
            return None;
        }
        let direct = self.file_used_by.get(&hub_file)?;
        let hub_part = self.index.layer_of(hub_file).map(|p| p.id.as_str());
        // Prefer a substantive direct dependent (cross-part first, avoiding stem giveaways).
        let mut direct_candidates: Vec<usize> = direct
            .iter()
            .copied()
            .filter(|&f| {
                f != hub_file
                    && !is_test_path(self.id(f))
                    && !is_boilerplate_file(self.index, f)
                    && !file_stem_gives_away(self.id(hub_file), self.id(f))
            })
            .collect();
        if direct_candidates.is_empty() {
            return None;
        }
        direct_candidates.sort_by_key(|&f| {
            let cross_part = self.index.layer_of(f).map(|p| p.id.as_str()) != hub_part;
            (!cross_part, std::cmp::Reverse(self.index.users[f]), f)
        });
        let right_dep = direct_candidates[0];

        // Compute transitive reverse dependencies so no indirectly dependent file
        // is ever offered as an "unaffected" wrong choice.
        let mut dependents: HashSet<usize> = HashSet::from([hub_file]);
        let mut queue: VecDeque<usize> = VecDeque::from([hub_file]);
        while let Some(cur) = queue.pop_front() {
            if let Some(callers) = self.file_used_by.get(&cur) {
                for &caller in callers {
                    if dependents.insert(caller) {
                        queue.push_back(caller);
                    }
                }
            }
        }
        let hub_stem = stem_of(self.id(hub_file));
        let wrong = self.pick_wrong(rng, &self.files, right_dep, Some(hub_file), true, |d| {
            d != hub_file
                && !dependents.contains(&d)
                && self
                    .file_text(d)
                    .is_some_and(|text| !mentions(&text, hub_stem))
        });
        let hub_id = self.id(hub_file);
        let right_id = self.id(right_dep);
        let files_word = if users_count == 1 { "file" } else { "files" };
        self.finish(
            rng,
            Draft {
                kind: "hub_dependents",
                prompt: match self.voice {
                    Voice::Written => format!(
                        "If you change `{hub_id}` (used by {users_count} {files_word}), which of these files relies on it?"
                    ),
                    Voice::Spoken => format!(
                        "you change `{hub_id}` (used by {users_count} {files_word}). which of these files relies on it?"
                    ),
                },
                right: right_dep,
                wrong,
                explanation: match self.voice {
                    Voice::Written => format!(
                        "`{right_id}` depends on `{hub_id}`, so a change to `{hub_id}` reaches it."
                    ),
                    Voice::Spoken => format!(
                        "`{right_id}` depends on `{hub_id}`, so changing `{hub_id}` reaches it"
                    ),
                },
                subject: hub_file,
            },
        )
    }
}

impl GraphIndex {
    /// The files the generated tour stops at or passes on its way.
    fn toured_files(&self) -> HashSet<usize> {
        // The tour's page about where each program starts names these.
        let mut files: HashSet<usize> = self.entry_files().iter().copied().collect();
        for step in self.generated_tour().steps {
            let Some(&node) = step.node.as_ref().and_then(|id| self.by_id.get(id)) else {
                continue;
            };
            files.extend(self.file_of[node]);
            if let Some(route) = self.route(&self.nodes[node].id, &step.view) {
                for passed in route.steps {
                    files.extend(self.by_id.get(&passed.id).and_then(|&at| self.file_of[at]));
                }
            }
        }
        files
    }

    /// `about`: only facts that touch one of these files are asked about.
    pub(super) fn rehearse_inner(
        &self,
        count: usize,
        seed: u64,
        options: RehearseOptions,
        about: Option<&HashSet<usize>>,
        read: &dyn Fn(&str) -> Option<String>,
    ) -> Vec<Question> {
        let wanted = |node: usize| {
            about.is_none_or(|files| self.file_of[node].is_some_and(|file| files.contains(&file)))
        };
        let outside_tests = |node: usize| {
            self.file_of[node].is_some_and(|file| !is_test_path(&self.nodes[file].id))
        };
        let is_code =
            |node: usize| matches!(self.nodes[node].kind, NodeKind::Function | NodeKind::Class);
        let is_file = |node: usize| {
            self.nodes[node].kind == NodeKind::File && self.file_of[node] == Some(node)
        };

        let mut linked = HashSet::new();
        let mut file_linked = HashSet::new();
        let mut request_linked = HashSet::new();
        let mut file_used_by: HashMap<usize, Vec<usize>> = HashMap::new();
        let mut call_facts: Vec<(usize, usize, Option<u32>)> = Vec::new();
        let mut import_facts: Vec<(usize, usize, Option<u32>)> = Vec::new();
        let mut bridge_facts: Vec<(usize, usize, bool, Option<u32>)> = Vec::new();
        let mut seen_bridges: HashSet<(usize, usize, bool)> = HashSet::new();
        for (edge, &(src, dst)) in self.edges.iter().zip(&self.edge_ends) {
            linked.insert((src, dst));
            if let (Some(from), Some(to)) = (self.file_of[src], self.file_of[dst]) {
                file_linked.insert((from, to));
                if edge.kind == EdgeKind::Requests {
                    request_linked.insert((from, to));
                }
                if from != to && edge.kind != EdgeKind::TestedBy {
                    let list = file_used_by.entry(to).or_default();
                    if !list.contains(&from) {
                        list.push(from);
                    }
                }
            }
            // Only proven links can be the right answer.
            if edge.confidence != Confidence::Exact
                || !outside_tests(src)
                || !outside_tests(dst)
                || src == dst
            {
                continue;
            }
            if !wanted(src) && !wanted(dst) {
                continue;
            }
            if let (Some(src_f), Some(dst_f)) = (self.file_of[src], self.file_of[dst]) {
                let cross_part = match (self.layer_of(src_f), self.layer_of(dst_f)) {
                    (Some(a), Some(b)) => {
                        a.kind.is_program() && b.kind.is_program() && a.id != b.id
                    }
                    _ => false,
                };
                if cross_part
                    && !is_boilerplate_file(self, src_f)
                    && !is_boilerplate_file(self, dst_f)
                {
                    match edge.kind {
                        EdgeKind::Requests if seen_bridges.insert((src_f, dst_f, true)) => {
                            bridge_facts.push((src, dst, true, edge.line));
                        }
                        EdgeKind::Calls | EdgeKind::Imports
                            if seen_bridges.insert((src_f, dst_f, false)) =>
                        {
                            bridge_facts.push((src, dst, false, edge.line));
                        }
                        _ => {}
                    }
                }
            }
            match edge.kind {
                EdgeKind::Calls
                    if self.nodes[src].kind == NodeKind::Function
                        && is_code(dst)
                        && self.nodes[src].name != self.nodes[dst].name =>
                {
                    call_facts.push((src, dst, edge.line));
                }
                EdgeKind::Imports
                    if is_file(src)
                        && is_file(dst)
                        && !is_boilerplate_file(self, src)
                        && !is_boilerplate_file(self, dst) =>
                {
                    import_facts.push((src, dst, edge.line))
                }
                _ => {}
            }
        }

        let entry_files_vec: Vec<usize> = self
            .entry_files()
            .iter()
            .copied()
            .filter(|&f| !is_test_path(&self.nodes[f].id) && !is_boilerplate_file(self, f))
            .collect();
        let entry_files_set: HashSet<usize> = entry_files_vec.iter().copied().collect();

        let substantive_files: Vec<usize> = (0..self.nodes.len())
            .filter(|&node| {
                is_file(node) && outside_tests(node) && !is_boilerplate_file(self, node)
            })
            .collect();

        let maker = Maker {
            index: self,
            read,
            texts: RefCell::new(HashMap::new()),
            linked,
            file_linked,
            request_linked,
            entry_files: entry_files_set,
            file_used_by,
            functions: (0..self.nodes.len())
                .filter(|&node| {
                    self.nodes[node].kind == NodeKind::Function
                        && outside_tests(node)
                        && self.file_of[node].is_some_and(|f| !is_boilerplate_file(self, f))
                })
                .collect(),
            files: substantive_files.clone(),
            distinct_files: options.distinct_files,
            voice: options.voice,
        };

        let mut rng = Rng::new(seed);
        rng.shuffle(&mut call_facts);
        rng.shuffle(&mut import_facts);
        rng.shuffle(&mut bridge_facts);
        let mut defined: Vec<usize> = maker.functions.clone();
        defined.retain(|&node| wanted(node));
        rng.shuffle(&mut defined);
        // Each kind of question draws from its own end of the facts, so
        // two kinds rarely ask about the same call.
        let mut callers: Vec<_> = call_facts.iter().rev().copied().collect();
        let half = call_facts.len() / 2;
        let mut affected: Vec<_> = call_facts[half..]
            .iter()
            .chain(&call_facts[..half])
            .copied()
            .collect();
        // Prioritize architectural facts first: cross-part bridges, entry points,
        // toured multi-step flows, hub fan-in, and cross-file calls.
        let toured = self.toured_files();
        let seen = |node: usize| self.file_of[node].is_some_and(|file| toured.contains(&file));
        let is_cross_part = |a: usize, b: usize| -> bool {
            let (Some(fa), Some(fb)) = (self.file_of[a], self.file_of[b]) else {
                return false;
            };
            match (self.layer_of(fa), self.layer_of(fb)) {
                (Some(pa), Some(pb)) => pa.id != pb.id,
                _ => false,
            }
        };
        let arch_rank = |src: usize, dst: usize| {
            let cross_part = is_cross_part(src, dst);
            let cross_file = self.file_of[src] != self.file_of[dst];
            let on_tour = seen(src) || seen(dst);
            let hub_score = self.file_of[dst].map_or(0, |f| self.users[f])
                + self.file_of[src].map_or(0, |f| self.users[f]);
            (
                !cross_part,
                !on_tour,
                !cross_file,
                std::cmp::Reverse(hub_score),
            )
        };
        bridge_facts.sort_by_key(|&(src, dst, is_req, _)| (!is_req, arch_rank(src, dst)));
        for facts in [
            &mut call_facts,
            &mut callers,
            &mut affected,
            &mut import_facts,
        ] {
            facts.sort_by_key(|&(src, dst, _)| arch_rank(src, dst));
        }
        defined.sort_by_key(|&node| !seen(node));

        let mut entry_pool: Vec<usize> =
            entry_files_vec.into_iter().filter(|&f| wanted(f)).collect();
        rng.shuffle(&mut entry_pool);

        let mut hub_pool: Vec<usize> = substantive_files
            .into_iter()
            .filter(|&f| self.users[f] >= 2 && wanted(f))
            .collect();
        hub_pool.sort_by_key(|&f| (std::cmp::Reverse(self.users[f]), f));

        let mut for_bridges = bridge_facts.into_iter();
        let mut for_hubs = hub_pool.into_iter();
        let mut for_entries = entry_pool.into_iter();
        let mut for_calls = call_facts.into_iter();
        let mut for_callers = callers.into_iter();
        let mut for_affected = affected.into_iter();
        let mut for_imports = import_facts.into_iter();
        let mut for_defined = defined.into_iter();

        let mut questions: Vec<Question> = Vec::new();
        let mut asked: HashSet<(String, String)> = HashSet::new();
        // Order puts architectural questions first and demotes symbol-location
        // trivia (`defined_in`) to last.
        let mut live = [true; 8];
        while questions.len() < count && live.contains(&true) {
            for (kind, has_facts) in live.iter_mut().enumerate() {
                if questions.len() >= count || !*has_facts {
                    continue;
                }
                // A few tries: a fact may have too few wrong choices.
                let mut made = None;
                for _ in 0..40 {
                    let try_one = match kind {
                        0 => for_bridges
                            .next()
                            .map(|fact| maker.part_bridge(&mut rng, fact)),
                        1 => for_hubs
                            .next()
                            .map(|file| maker.hub_dependents(&mut rng, file)),
                        2 => for_entries
                            .next()
                            .map(|file| maker.entry_point(&mut rng, file)),
                        3 => for_affected
                            .next()
                            .map(|fact| maker.affected(&mut rng, fact)),
                        4 => for_calls.next().map(|fact| maker.calls(&mut rng, fact)),
                        5 => for_callers
                            .next()
                            .map(|fact| maker.called_by(&mut rng, fact)),
                        6 => for_imports.next().map(|fact| maker.imports(&mut rng, fact)),
                        _ => for_defined
                            .next()
                            .map(|node| maker.defined_in(&mut rng, node)),
                    };
                    match try_one {
                        None => {
                            *has_facts = false;
                            break;
                        }
                        Some(Some(question)) => {
                            let right = question.choices[question.answer].id.clone();
                            if asked.insert((question.node.clone(), right)) {
                                made = Some(question);
                                break;
                            }
                        }
                        Some(None) => {}
                    }
                }
                questions.extend(made);
            }
        }
        questions
    }
}
