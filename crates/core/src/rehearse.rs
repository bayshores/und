//! Rehearse: questions about your own project, with answers that are
//! checked facts.
//!
//! The right answer of every question is a proven (`exact`) link of the
//! graph: a call or import the scan found written in the code. A wrong
//! choice is only offered when the code in question never even mentions
//! its name, so no answer key rests on a guess.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet, VecDeque};

use serde::Serialize;

use crate::lang::is_test_path;
use crate::model::{Confidence, EdgeKind, NodeKind};
use crate::view::GraphIndex;
use crate::voice::Voice;

/// Choices per question: the right one and up to three wrong ones.
const CHOICES: usize = 4;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Choice {
    pub label: String,
    /// The graph id of the function or file this choice names.
    pub id: String,
    /// The file path this choice maps to on the Territory Map.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
}

/// Options controlling how Rehearse questions are generated.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RehearseOptions {
    /// When true, all choices map to distinct files on the Territory Map and
    /// none collides with the subject's own file.
    pub distinct_files: bool,
    /// How the questions are worded. The map-click questions are the
    /// desktop app's, so `rehearse_distinct_files` and `rehearse_about`
    /// word them as it speaks.
    pub voice: Voice,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Question {
    /// `calls`, `called_by`, `defined_in`, `imports` or `affected`.
    pub kind: &'static str,
    pub prompt: String,
    pub choices: Vec<Choice>,
    /// Which of `choices` is right, counted from 0.
    pub answer: usize,
    /// The fact behind the answer, with where to see it in the code.
    pub explanation: String,
    /// The thing the question is about, and the view of the map showing it.
    pub node: String,
    pub view: String,
}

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

/// A small random number generator, so that a seed always gives the same
/// questions (and no extra library is needed).
struct Rng(u64);

impl Rng {
    fn new(seed: u64) -> Rng {
        // The generator must not start at 0.
        Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
    }

    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn shuffle<T>(&mut self, items: &mut [T]) {
        for index in (1..items.len()).rev() {
            let other = (self.next() % (index as u64 + 1)) as usize;
            items.swap(index, other);
        }
    }
}

/// Does `text` contain `name` as a whole word?
fn mentions(text: &str, name: &str) -> bool {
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
fn filename_gives_away(symbol_label: &str, file_path: &str) -> bool {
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

/// The graph plus the project's source text, while questions are made.
struct Maker<'a> {
    index: &'a GraphIndex,
    read: &'a dyn Fn(&str) -> Option<String>,
    texts: RefCell<HashMap<usize, Option<String>>>,
    /// (from, to) for every link of the graph, proven or guessed.
    linked: HashSet<(usize, usize)>,
    /// (file, file) for every link between two files.
    file_linked: HashSet<(usize, usize)>,
    /// Functions and files outside tests: what questions are about.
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
        let as_file = matches!(kind, "defined_in" | "imports" | "affected");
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
        let src_file = self.index.file_of[src];
        if self.distinct_files && src_file == self.index.file_of[dst] {
            return None;
        }
        let body = self.body(src)?;
        let wrong = self.pick_wrong(rng, &self.functions, dst, src_file, false, |d| {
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
        let dst_file = self.index.file_of[dst];
        if self.distinct_files && self.index.file_of[src] == dst_file {
            return None;
        }
        let name = &self.index.nodes[dst].name;
        let wrong = self.pick_wrong(rng, &self.functions, src, dst_file, false, |d| {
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
        if user == home {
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

    /// Make up to `count` questions. The same `seed` gives the same
    /// questions. `read` gives the text of a file of the project.
    pub fn rehearse(
        &self,
        count: usize,
        seed: u64,
        read: &dyn Fn(&str) -> Option<String>,
    ) -> Vec<Question> {
        self.rehearse_with_options(count, seed, RehearseOptions::default(), read)
    }

    /// Make up to `count` map-click questions where every choice maps to a
    /// distinct file on the Territory Map.
    pub fn rehearse_distinct_files(
        &self,
        count: usize,
        seed: u64,
        read: &dyn Fn(&str) -> Option<String>,
    ) -> Vec<Question> {
        self.rehearse_with_options(
            count,
            seed,
            RehearseOptions {
                distinct_files: true,
                voice: Voice::Spoken,
            },
            read,
        )
    }

    /// Make up to `count` questions, blending concept-aware questions grounded
    /// in `explained` (feature responsibility, stage flow, and hub impact) with
    /// exact graph questions. When `explained` is `None` or has no features,
    /// falls back cleanly to `rehearse_with_options`.
    pub fn rehearse_with_explained(
        &self,
        explained: Option<&crate::explain::Explained>,
        count: usize,
        seed: u64,
        options: RehearseOptions,
        read: &dyn Fn(&str) -> Option<String>,
    ) -> Vec<Question> {
        let Some(exp) = explained.filter(|exp| !exp.features.is_empty()) else {
            return self.rehearse_with_options(count, seed, options, read);
        };
        if count == 0 {
            return Vec::new();
        }

        let mut conceptual = self.explained_questions(exp, count, seed, options);
        // Aim to blend ~2/3 conceptual questions and ~1/3 exact code-link questions
        // when both are available, backfilling from whichever pool still has items
        // so rounds are never cut short unnecessarily.
        let ast_pool = self.rehearse_with_options(count, seed, options, read);
        if ast_pool.is_empty() {
            conceptual.truncate(count);
            return conceptual;
        }
        let ast_target = ast_pool.len().min(count / 3);
        let conceptual_target = count.saturating_sub(ast_target).min(conceptual.len());
        let overflow_conceptual = conceptual.split_off(conceptual_target);

        let mut out: Vec<Question> = Vec::with_capacity(count);
        let mut concept_iter = conceptual.into_iter();
        let overflow_iter = overflow_conceptual.into_iter();
        let mut ast_iter = ast_pool.into_iter();
        let mut seen: HashSet<(String, String)> = HashSet::new();

        let try_push = |out: &mut Vec<Question>,
                        seen: &mut HashSet<(String, String)>,
                        q: Question| {
            let right = q.choices[q.answer].id.clone();
            if seen.insert((q.node.clone(), right)) {
                out.push(q);
            }
        };

        // Interleave 2 conceptual + 1 AST so rounds feel varied and engaging.
        while out.len() < count {
            let before = out.len();
            for _ in 0..2 {
                if out.len() >= count {
                    break;
                }
                if let Some(q) = concept_iter.next() {
                    try_push(&mut out, &mut seen, q);
                }
            }
            if out.len() < count {
                if let Some(q) = ast_iter.next() {
                    try_push(&mut out, &mut seen, q);
                }
            }
            if out.len() == before {
                break;
            }
        }
        // Backfill any remaining slots from unused conceptual overflow or AST questions.
        for q in overflow_iter.chain(ast_iter) {
            if out.len() >= count {
                break;
            }
            try_push(&mut out, &mut seen, q);
        }
        out
    }

    /// Convenience wrapper for the desktop Quiz tab: map-click distinct-file
    /// questions in spoken voice, blending `explained` conceptual questions.
    pub fn rehearse_distinct_files_with_explained(
        &self,
        explained: Option<&crate::explain::Explained>,
        count: usize,
        seed: u64,
        read: &dyn Fn(&str) -> Option<String>,
    ) -> Vec<Question> {
        self.rehearse_with_explained(
            explained,
            count,
            seed,
            RehearseOptions {
                distinct_files: true,
                voice: Voice::Spoken,
            },
            read,
        )
    }

    /// Builds concept-aware questions grounded 100% in verified `GraphIndex`
    /// nodes/edges and `Explained` features/stages. Every question strictly has
    /// `CHOICES` (4) unique choices.
    fn explained_questions(
        &self,
        explained: &crate::explain::Explained,
        count: usize,
        seed: u64,
        options: RehearseOptions,
    ) -> Vec<Question> {
        let mut rng = Rng::new(seed ^ 0x51A7_E501);
        let non_test_files: Vec<usize> = (0..self.nodes.len())
            .filter(|&node| {
                self.nodes[node].kind == NodeKind::File
                    && self.file_of[node] == Some(node)
                    && !is_test_path(&self.nodes[node].id)
            })
            .collect();

        let lead_file_of = |feature: &crate::explain::Feature| -> Option<usize> {
            feature
                .body
                .functions
                .iter()
                .filter_map(|id| self.by_id.get(id).copied())
                .filter_map(|at| self.file_of[at])
                .find(|&f| !is_test_path(&self.nodes[f].id))
                .or_else(|| {
                    feature
                        .files
                        .iter()
                        .filter_map(|path| self.by_id.get(path).copied())
                        .find(|&f| !is_test_path(&self.nodes[f].id))
                })
        };

        let shuffle_with_answer =
            |rng: &mut Rng, mut wrong: Vec<Choice>, right: Choice| -> Option<(Vec<Choice>, usize)> {
                let right_id = right.id.clone();
                wrong.push(right);
                rng.shuffle(&mut wrong);
                let answer = wrong.iter().position(|c| c.id == right_id)?;
                Some((wrong, answer))
            };

        // 1. "which part handles <feature.about>?"
        let mut feature_part_qs: Vec<Question> = Vec::new();
        let mut features_order: Vec<usize> = (0..explained.features.len()).collect();
        rng.shuffle(&mut features_order);
        for &f_idx in &features_order {
            let feature = &explained.features[f_idx];
            let about = feature.about.trim().trim_end_matches('.');
            if about.is_empty() {
                continue;
            }
            let Some(right_file) = lead_file_of(feature) else {
                continue;
            };
            let owned_files: HashSet<&str> = feature.files.iter().map(String::as_str).collect();
            let right_id = self.nodes[right_file].id.clone();
            let right_role =
                crate::plain::plain_role_for_file(&self.nodes[right_file]).to_ascii_lowercase();

            // Prefer distractors that are lead files of OTHER features, then other non-test files,
            // preferring distinct plain display roles before falling back to colliding roles.
            let mut candidates: Vec<usize> = explained
                .features
                .iter()
                .filter(|other| other.key != feature.key)
                .filter_map(lead_file_of)
                .filter(|&f| f != right_file && !owned_files.contains(self.nodes[f].id.as_str()))
                .collect();
            let mut extra: Vec<usize> = non_test_files
                .iter()
                .copied()
                .filter(|&f| {
                    f != right_file
                        && !owned_files.contains(self.nodes[f].id.as_str())
                        && !candidates.contains(&f)
                })
                .collect();
            rng.shuffle(&mut candidates);
            rng.shuffle(&mut extra);
            candidates.extend(extra);

            let mut wrong_files: Vec<usize> = Vec::new();
            let mut fallback_files: Vec<usize> = Vec::new();
            let mut seen_ids: HashSet<String> = HashSet::from([right_id.clone()]);
            let mut seen_roles: HashSet<String> = HashSet::from([right_role]);
            for cand in candidates {
                if wrong_files.len() == CHOICES - 1 {
                    break;
                }
                let id = self.nodes[cand].id.clone();
                if !seen_ids.insert(id) {
                    continue;
                }
                let cand_role =
                    crate::plain::plain_role_for_file(&self.nodes[cand]).to_ascii_lowercase();
                if seen_roles.insert(cand_role) {
                    wrong_files.push(cand);
                } else {
                    fallback_files.push(cand);
                }
            }
            for cand in fallback_files {
                if wrong_files.len() == CHOICES - 1 {
                    break;
                }
                wrong_files.push(cand);
            }
            if wrong_files.len() < CHOICES - 1 {
                continue;
            }

            let wrong_choices: Vec<Choice> = wrong_files
                .into_iter()
                .map(|f| {
                    let path = self.nodes[f].id.clone();
                    Choice {
                        label: path.clone(),
                        id: path.clone(),
                        file: Some(path),
                    }
                })
                .collect();
            let Some((choices, answer)) = shuffle_with_answer(
                &mut rng,
                wrong_choices,
                Choice {
                    label: right_id.clone(),
                    id: right_id.clone(),
                    file: Some(right_id.clone()),
                },
            ) else {
                continue;
            };

            let prompt = match options.voice {
                Voice::Spoken => format!("which part handles this: {about}?"),
                Voice::Written => format!("Which part handles this: {about}?"),
            };
            let explanation = match options.voice {
                Voice::Spoken => format!(
                    "{right_id} handles {about} as part of {}",
                    feature.name.to_lowercase()
                ),
                Voice::Written => format!(
                    "{right_id} handles {about} as part of {}.",
                    feature.name.to_lowercase()
                ),
            };
            feature_part_qs.push(Question {
                kind: "feature_part",
                prompt,
                choices,
                answer,
                explanation,
                node: right_id,
                view: self.home_view_of(right_file),
            });
        }

        // 2. "in <feature>, what happens right after <stage>?"
        // Precompute `effective_stages()` once per feature instead of per inner iteration.
        let stages_by_feature: Vec<Vec<crate::explain::FeatureStage>> = explained
            .features
            .iter()
            .map(crate::explain::Feature::effective_stages)
            .collect();
        let all_stage_candidates: Vec<(String, usize, usize)> = stages_by_feature
            .iter()
            .flat_map(|stages| stages.iter())
            .filter_map(|st| {
                let lbl = st.title.trim().to_lowercase();
                if lbl.is_empty() {
                    return None;
                }
                let at = st
                    .functions
                    .first()
                    .and_then(|id| self.by_id.get(id).copied())?;
                let file = self.file_of[at]?;
                Some((lbl, at, file))
            })
            .collect();

        let mut next_stage_qs: Vec<Question> = Vec::new();
        for &f_idx in &features_order {
            let feature = &explained.features[f_idx];
            let stages = &stages_by_feature[f_idx];
            if stages.len() < 2 {
                continue;
            }
            for pair in stages.windows(2) {
                let (prev_stage, next_stage) = (&pair[0], &pair[1]);
                let prev_node = prev_stage
                    .functions
                    .first()
                    .and_then(|id| self.by_id.get(id).copied());
                let next_node = next_stage
                    .functions
                    .first()
                    .and_then(|id| self.by_id.get(id).copied());
                let (Some(prev_at), Some(next_at)) = (prev_node, next_node) else {
                    continue;
                };
                let (Some(prev_file), Some(next_file)) =
                    (self.file_of[prev_at], self.file_of[next_at])
                else {
                    continue;
                };
                if options.distinct_files && prev_file == next_file {
                    continue;
                }
                let prev_title = prev_stage.title.trim().to_lowercase();
                let next_label = next_stage.title.trim().to_lowercase();
                if next_label.is_empty() {
                    continue;
                }

                // Collect distractors from shuffled stages across features, excluding both
                // `next_label` and `prev_title` so the prompt's stage is never offered.
                let mut distractors: Vec<Choice> = Vec::new();
                let mut used_files: HashSet<usize> = HashSet::from([prev_file, next_file]);
                let mut used_labels: HashSet<String> =
                    HashSet::from([next_label.clone(), prev_title.clone()]);

                let mut stage_pool = all_stage_candidates.clone();
                rng.shuffle(&mut stage_pool);
                for (lbl, at, file) in stage_pool {
                    if distractors.len() == CHOICES - 1 {
                        break;
                    }
                    if used_labels.contains(&lbl) {
                        continue;
                    }
                    if options.distinct_files && used_files.contains(&file) {
                        continue;
                    }
                    used_files.insert(file);
                    used_labels.insert(lbl.clone());
                    distractors.push(Choice {
                        label: lbl,
                        id: self.nodes[at].id.clone(),
                        file: Some(self.nodes[file].id.clone()),
                    });
                }
                // Fill remaining distractors from non-test files with distinct plain roles.
                let mut extra_files = non_test_files.clone();
                rng.shuffle(&mut extra_files);
                for f in extra_files {
                    if distractors.len() == CHOICES - 1 {
                        break;
                    }
                    if options.distinct_files && used_files.contains(&f) {
                        continue;
                    }
                    let lbl = crate::plain::plain_role_for_file(&self.nodes[f]).to_lowercase();
                    if lbl.is_empty() || used_labels.contains(&lbl) {
                        continue;
                    }
                    used_files.insert(f);
                    used_labels.insert(lbl.clone());
                    let path = self.nodes[f].id.clone();
                    distractors.push(Choice {
                        label: lbl,
                        id: path.clone(),
                        file: Some(path),
                    });
                }
                if distractors.len() < CHOICES - 1 {
                    continue;
                }

                let right_id = self.nodes[next_at].id.clone();
                let Some((choices, answer)) = shuffle_with_answer(
                    &mut rng,
                    distractors,
                    Choice {
                        label: next_label.clone(),
                        id: right_id,
                        file: Some(self.nodes[next_file].id.clone()),
                    },
                ) else {
                    continue;
                };

                let feat_name = feature.name.to_lowercase();
                let prompt = match options.voice {
                    Voice::Spoken => {
                        format!("in {feat_name}, what happens right after {prev_title}?")
                    }
                    Voice::Written => {
                        format!("In {feat_name}, what happens right after {prev_title}?")
                    }
                };
                let next_summary = next_stage.summary.trim().trim_end_matches('.');
                let explanation = match options.voice {
                    Voice::Spoken => format!(
                        "next comes {next_label} in {} — {next_summary}",
                        self.nodes[next_file].id
                    ),
                    Voice::Written => format!(
                        "Next comes {next_label} in {}: {next_summary}.",
                        self.nodes[next_file].id
                    ),
                };
                next_stage_qs.push(Question {
                    kind: "next_stage",
                    prompt,
                    choices,
                    answer,
                    explanation,
                    node: self.nodes[prev_at].id.clone(),
                    view: self.home_view_of(prev_file),
                });
                break; // at most 1 stage question per feature so rounds stay diverse
            }
        }

        // 3. "if you change <hub>, which feature is affected?"
        let mut hub_impact_qs: Vec<Question> = Vec::new();
        if explained.features.len() >= CHOICES {
            // Reuse `GraphIndex::file_links()` and compute transitive reverse
            // reachability from each hub so transitively dependent features are
            // never offered as "unaffected" wrong choices.
            let (file_used_by, _) = self.file_links();

            let mut candidate_hubs: Vec<usize> = non_test_files.clone();
            candidate_hubs.sort_by_key(|&f| (std::cmp::Reverse(self.users[f]), f));
            for hub_file in candidate_hubs.into_iter().take(12) {
                let mut dependents: HashSet<usize> = HashSet::from([hub_file]);
                let mut queue: VecDeque<usize> = VecDeque::from([hub_file]);
                while let Some(cur) = queue.pop_front() {
                    if let Some(callers) = file_used_by.get(&cur) {
                        for &caller in callers {
                            if dependents.insert(caller) {
                                queue.push_back(caller);
                            }
                        }
                    }
                }
                let feature_affected = |feature: &crate::explain::Feature| -> bool {
                    feature
                        .files
                        .iter()
                        .any(|p| self.by_id.get(p).is_some_and(|f| dependents.contains(f)))
                };

                let mut affected: Vec<&crate::explain::Feature> = explained
                    .features
                    .iter()
                    .filter(|f| feature_affected(f))
                    .collect();
                let unaffected: Vec<&crate::explain::Feature> = explained
                    .features
                    .iter()
                    .filter(|f| !feature_affected(f))
                    .collect();
                if affected.is_empty() || unaffected.len() < CHOICES - 1 {
                    continue;
                }
                rng.shuffle(&mut affected);
                let Some(right_feature) = affected.first().copied() else {
                    continue;
                };
                // Pick a lead file for the right feature that differs from `hub_file` when distinct_files is on.
                let right_lead = right_feature
                    .files
                    .iter()
                    .filter_map(|p| self.by_id.get(p).copied())
                    .find(|&f| !options.distinct_files || f != hub_file)
                    .or_else(|| lead_file_of(right_feature));
                let Some(right_file) = right_lead else {
                    continue;
                };
                if options.distinct_files && right_file == hub_file {
                    continue;
                }

                let mut wrong_choices: Vec<Choice> = Vec::new();
                let mut used_files: HashSet<usize> = HashSet::from([hub_file, right_file]);
                let mut used_labels: HashSet<String> =
                    HashSet::from([right_feature.name.to_lowercase()]);
                let mut pool = unaffected;
                rng.shuffle(&mut pool);
                for other in pool {
                    if wrong_choices.len() == CHOICES - 1 {
                        break;
                    }
                    let lbl = other.name.to_lowercase();
                    if used_labels.contains(&lbl) {
                        continue;
                    }
                    let other_file = other
                        .files
                        .iter()
                        .filter_map(|p| self.by_id.get(p).copied())
                        .find(|&f| !options.distinct_files || !used_files.contains(&f));
                    let Some(of) = other_file else {
                        continue;
                    };
                    used_files.insert(of);
                    used_labels.insert(lbl.clone());
                    let path = self.nodes[of].id.clone();
                    wrong_choices.push(Choice {
                        label: lbl,
                        id: path.clone(),
                        file: Some(path),
                    });
                }
                if wrong_choices.len() < CHOICES - 1 {
                    continue;
                }

                let right_path = self.nodes[right_file].id.clone();
                let right_label = right_feature.name.to_lowercase();
                let Some((choices, answer)) = shuffle_with_answer(
                    &mut rng,
                    wrong_choices,
                    Choice {
                        label: right_label.clone(),
                        id: right_path.clone(),
                        file: Some(right_path.clone()),
                    },
                ) else {
                    continue;
                };

                let hub_id = self.nodes[hub_file].id.clone();
                let hub_plain = crate::plain::plain_role_for_file(&self.nodes[hub_file]);
                let prompt = match options.voice {
                    Voice::Spoken => {
                        format!(
                            "if you change `{hub_id}` ({hub_plain}), which feature is affected?"
                        )
                    }
                    Voice::Written => {
                        format!(
                            "If you change `{hub_id}` ({hub_plain}), which feature is affected?"
                        )
                    }
                };
                let explanation = match options.voice {
                    Voice::Spoken => {
                        format!("{right_label} relies on `{hub_id}` through `{right_path}`")
                    }
                    Voice::Written => {
                        format!("{right_label} relies on `{hub_id}` through `{right_path}`.")
                    }
                };
                hub_impact_qs.push(Question {
                    kind: "hub_impact",
                    prompt,
                    choices,
                    answer,
                    explanation,
                    node: hub_id,
                    view: self.home_view_of(hub_file),
                });
            }
        }

        // Round-robin across the 3 conceptual pools up to `count`.
        let mut out = Vec::with_capacity(count);
        let mut pools = [
            feature_part_qs.into_iter(),
            next_stage_qs.into_iter(),
            hub_impact_qs.into_iter(),
        ];
        while out.len() < count {
            let mut progressed = false;
            for pool in &mut pools {
                if out.len() >= count {
                    break;
                }
                if let Some(q) = pool.next() {
                    out.push(q);
                    progressed = true;
                }
            }
            if !progressed {
                break;
            }
        }
        out
    }

    /// Make up to `count` questions with explicit generation options.
    pub fn rehearse_with_options(
        &self,
        count: usize,
        seed: u64,
        options: RehearseOptions,
        read: &dyn Fn(&str) -> Option<String>,
    ) -> Vec<Question> {
        self.rehearse_inner(count, seed, options, None, read)
    }

    /// Make up to `count` map-click questions about the files in `files`
    /// (paths as the map writes them): each asks about something in one
    /// of them, or has one of them as its right answer. With every
    /// question comes the file it is about.
    pub fn rehearse_about(
        &self,
        files: &[String],
        count: usize,
        seed: u64,
        read: &dyn Fn(&str) -> Option<String>,
    ) -> Vec<(Question, String)> {
        let about: HashSet<usize> = files
            .iter()
            .filter_map(|path| self.by_id.get(path).copied())
            .collect();
        let options = RehearseOptions {
            distinct_files: true,
            voice: Voice::Spoken,
        };
        let file_in = |id: &str| {
            let file = self.file_of[*self.by_id.get(id)?]?;
            about.contains(&file).then(|| self.nodes[file].id.clone())
        };
        self.rehearse_inner(count, seed, options, Some(&about), read)
            .into_iter()
            .filter_map(|question| {
                let right = &question.choices[question.answer];
                let file = file_in(&question.node)
                    .or_else(|| right.file.as_deref().and_then(file_in))
                    .or_else(|| file_in(&right.id))?;
                Some((question, file))
            })
            .collect()
    }

    /// `about`: only facts that touch one of these files are asked about.
    fn rehearse_inner(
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
        let mut call_facts: Vec<(usize, usize, Option<u32>)> = Vec::new();
        let mut import_facts: Vec<(usize, usize, Option<u32>)> = Vec::new();
        for (edge, &(src, dst)) in self.edges.iter().zip(&self.edge_ends) {
            linked.insert((src, dst));
            if let (Some(from), Some(to)) = (self.file_of[src], self.file_of[dst]) {
                file_linked.insert((from, to));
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
            match edge.kind {
                EdgeKind::Calls
                    if self.nodes[src].kind == NodeKind::Function
                        && is_code(dst)
                        && self.nodes[src].name != self.nodes[dst].name =>
                {
                    call_facts.push((src, dst, edge.line));
                }
                EdgeKind::Imports if is_file(src) && is_file(dst) => {
                    import_facts.push((src, dst, edge.line))
                }
                _ => {}
            }
        }

        let maker = Maker {
            index: self,
            read,
            texts: RefCell::new(HashMap::new()),
            linked,
            file_linked,
            functions: (0..self.nodes.len())
                .filter(|&node| self.nodes[node].kind == NodeKind::Function && outside_tests(node))
                .collect(),
            files: (0..self.nodes.len())
                .filter(|&node| is_file(node) && outside_tests(node))
                .collect(),
            distinct_files: options.distinct_files,
            voice: options.voice,
        };

        let mut rng = Rng::new(seed);
        rng.shuffle(&mut call_facts);
        rng.shuffle(&mut import_facts);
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
        // Questions about what the tour showed come first: someone who just
        // took it can answer them.
        let toured = self.toured_files();
        let seen = |node: usize| self.file_of[node].is_some_and(|file| toured.contains(&file));
        for facts in [
            &mut call_facts,
            &mut callers,
            &mut affected,
            &mut import_facts,
        ] {
            facts.sort_by_key(|&(src, dst, _)| !(seen(src) || seen(dst)));
        }
        defined.sort_by_key(|&node| !seen(node));
        let mut for_calls = call_facts.into_iter();
        let mut for_callers = callers.into_iter();
        let mut for_affected = affected.into_iter();
        let mut for_imports = import_facts.into_iter();
        let mut for_defined = defined.into_iter();

        let mut questions: Vec<Question> = Vec::new();
        let mut asked: HashSet<(String, String)> = HashSet::new();
        let mut live = [true; 5];
        // Take one question of each kind in turn until there are enough.
        // A kind that has run out of facts is skipped from then on.
        while questions.len() < count && live.contains(&true) {
            for (kind, has_facts) in live.iter_mut().enumerate() {
                if questions.len() >= count || !*has_facts {
                    continue;
                }
                // A few tries: a fact may have too few wrong choices.
                let mut made = None;
                for _ in 0..40 {
                    let try_one = match kind {
                        0 => for_calls.next().map(|fact| maker.calls(&mut rng, fact)),
                        1 => for_defined
                            .next()
                            .map(|node| maker.defined_in(&mut rng, node)),
                        2 => for_callers
                            .next()
                            .map(|fact| maker.called_by(&mut rng, fact)),
                        3 => for_imports.next().map(|fact| maker.imports(&mut rng, fact)),
                        _ => for_affected
                            .next()
                            .map(|fact| maker.affected(&mut rng, fact)),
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_matched_as_whole_words() {
        assert!(mentions("let x = save(1);", "save"));
        assert!(mentions("self.save()", "save"));
        assert!(!mentions("let x = save_all(1);", "save"));
        assert!(!mentions("autosave()", "save"));
    }

    #[test]
    fn the_same_seed_shuffles_the_same_way() {
        let mut a: Vec<u32> = (0..20).collect();
        let mut b = a.clone();
        Rng::new(7).shuffle(&mut a);
        Rng::new(7).shuffle(&mut b);
        assert_eq!(a, b);
        assert_ne!(a, (0..20).collect::<Vec<u32>>());
    }

    #[test]
    fn detects_tautological_filename_giveaways() {
        assert!(filename_gives_away(
            "RehearsePanel",
            "ui/src/RehearsePanel.tsx"
        ));
        assert!(filename_gives_away("Store.save", "src/store.rs"));
        assert!(filename_gives_away(
            "layout_territory",
            "src/layout_territory.rs"
        ));
        assert!(!filename_gives_away("add", "src/math.ts"));
        assert!(!filename_gives_away("Circle.area", "src/shapes.ts"));
    }

    #[test]
    fn distinct_files_mode_maps_every_choice_to_a_unique_file_and_skips_tautologies() {
        use crate::extract::extract;
        use crate::lang::{classify, FileClass};
        use crate::resolve::{build_graph, ProjectFile};
        use std::collections::BTreeSet;
        use std::path::Path;

        let sources = [
            (
                "src/RehearsePanel.tsx",
                "import { fetchQuiz } from './api';\nexport function RehearsePanel() { return fetchQuiz(); }\n",
            ),
            (
                "src/api.ts",
                "import { cleanText } from './format';\nexport function fetchQuiz() { return cleanText('ok'); }\nexport function fetchSummary() { return 's'; }\n",
            ),
            (
                "src/format.ts",
                "export function cleanText(x: string) { return x; }\nexport function padText(x: string) { return x; }\n",
            ),
            (
                "src/theme.ts",
                "export function palette() { return '#fff'; }\n",
            ),
            (
                "src/router.ts",
                "export function navigate() { return '/'; }\n",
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
        let graph = build_graph(Path::new("/none"), &files).graph;
        let index = GraphIndex::new(graph);
        let read = |path: &str| {
            sources
                .iter()
                .find(|(p, _)| *p == path)
                .map(|(_, s)| (*s).to_string())
        };

        let mut total = 0;
        for seed in 1..=10 {
            let qs = index.rehearse_distinct_files(5, seed, &read);
            total += qs.len();
            for q in &qs {
                // Never ask "Which file holds `RehearsePanel`?" when the file is `RehearsePanel.tsx`.
                if q.kind == "defined_in" {
                    assert!(
                        !q.prompt.contains("RehearsePanel"),
                        "tautological prompt leaked: {}",
                        q.prompt
                    );
                }
                let files_seen: BTreeSet<&str> = q
                    .choices
                    .iter()
                    .map(|c| c.file.as_deref().expect("choice maps to a file"))
                    .collect();
                assert_eq!(
                    files_seen.len(),
                    q.choices.len(),
                    "duplicate file choices in {:?}",
                    q.choices
                );
            }
        }
        assert!(total > 0);
    }

    #[test]
    fn distractors_prefer_distinct_plain_roles_and_fall_back_when_scarce() {
        use crate::extract::extract;
        use crate::lang::{classify, FileClass};
        use crate::resolve::{build_graph, ProjectFile};
        use std::collections::BTreeSet;
        use std::path::Path;

        let build_index = |sources: &[(&str, &str)]| {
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
            GraphIndex::new(build_graph(Path::new("/none"), &files).graph)
        };

        // Many colliding `scans.ts` files (all plain role "scans"), plus 3
        // distinct roles (`visual theme`, `route map`, `data store`).
        let rich_sources = [
            (
                "web/scans.ts",
                "import { saveScan } from '../db/store';\nexport function startScan() { return saveScan(); }\n",
            ),
            ("db/store.ts", "export function saveScan() { return 1; }\n"),
            ("api/scans.ts", "export function listScans() { return []; }\n"),
            (
                "worker/scans.ts",
                "export function queueScan() { return 0; }\n",
            ),
            (
                "mobile/scans.ts",
                "export function captureScan() { return 2; }\n",
            ),
            ("cli/scans.ts", "export function printScan() { return 3; }\n"),
            (
                "src/theme.ts",
                "export function palette() { return '#fff'; }\n",
            ),
            (
                "src/router.ts",
                "export function navigate() { return '/'; }\n",
            ),
            (
                "src/config.ts",
                "export function loadSettings() { return {}; }\n",
            ),
        ];
        let index = build_index(&rich_sources);
        let read = |path: &str| {
            rich_sources
                .iter()
                .find(|(p, _)| *p == path)
                .map(|(_, s)| (*s).to_string())
        };

        let mut checked = 0;
        for seed in 1..=20 {
            for q in index.rehearse_distinct_files(5, seed, &read) {
                let roles: BTreeSet<String> = q
                    .choices
                    .iter()
                    .map(|c| {
                        let file = c.file.as_deref().unwrap();
                        let idx = index.node_index(file).unwrap();
                        crate::plain::plain_role_for_file(&index.nodes()[idx]).to_ascii_lowercase()
                    })
                    .collect();
                assert_eq!(
                    roles.len(),
                    q.choices.len(),
                    "expected distinct plain roles across choices (seed {seed}): {:?} -> {:?}",
                    q.choices,
                    roles
                );
                checked += 1;
            }
        }
        assert!(checked > 0);

        // Fallback case: fewer than 3 distinct distractor roles exist, so
        // colliding roles are still used rather than dropping the question.
        let scarce_sources = [
            (
                "a/scans.ts",
                "import { runBeta } from '../b/scans';\nexport function runAlpha() { return runBeta(); }\n",
            ),
            ("b/scans.ts", "export function runBeta() { return 1; }\n"),
            ("c/scans.ts", "export function runGamma() { return 2; }\n"),
            ("d/scans.ts", "export function runDelta() { return 3; }\n"),
            (
                "src/router.ts",
                "export function navigate() { return '/'; }\n",
            ),
        ];
        let scarce_index = build_index(&scarce_sources);
        let scarce_read = |path: &str| {
            scarce_sources
                .iter()
                .find(|(p, _)| *p == path)
                .map(|(_, s)| (*s).to_string())
        };
        let qs = scarce_index.rehearse_distinct_files(5, 1, &scarce_read);
        assert!(
            !qs.is_empty(),
            "should fall back to colliding roles when fewer than 3 distinct roles exist"
        );
        assert!(qs.iter().all(|q| q.choices.len() == 4));
    }

    #[test]
    fn rehearse_with_explained_blends_concept_questions_with_four_unique_choices() {
        use crate::explain::{Arrangement, Explained, Feature, FeatureBody, FeatureStage, Recipe};
        use crate::extract::extract;
        use crate::lang::{classify, FileClass};
        use crate::resolve::{build_graph, ProjectFile};
        use std::collections::BTreeSet;
        use std::path::Path;

        let sources = [
            (
                "src/upload.ts",
                "import { saveFile } from './storage';\nexport function uploadVideo() { return saveFile('v'); }\n",
            ),
            (
                "src/storage.ts",
                "export function saveFile(name: string) { return name; }\n",
            ),
            (
                "src/history.ts",
                "export function listScans() { return []; }\n",
            ),
            (
                "src/auth.ts",
                "export function checkLogin() { return true; }\n",
            ),
            (
                "src/settings.ts",
                "export function loadTheme() { return 'dark'; }\n",
            ),
            (
                "src/share.ts",
                "export function shareLink() { return 'https://example.com'; }\n",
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
        let graph = build_graph(Path::new("/none"), &files).graph;
        let index = GraphIndex::new(graph);
        let read = |path: &str| {
            sources
                .iter()
                .find(|(p, _)| *p == path)
                .map(|(_, s)| (*s).to_string())
        };

        let make_feature = |key: &str,
                            name: &str,
                            about: &str,
                            fns: &[&str],
                            file_list: &[&str],
                            stages: Vec<FeatureStage>| Feature {
            key: key.to_string(),
            name: name.to_string(),
            about: about.to_string(),
            place: 0,
            body: FeatureBody {
                functions: fns.iter().map(|s| (*s).to_string()).collect(),
                requests: Vec::new(),
                way: Vec::new(),
                notes: Vec::new(),
                stages,
            },
            agent: "Claude Code".to_string(),
            made_at: 0,
            run: 1,
            files: file_list.iter().map(|s| (*s).to_string()).collect(),
            stale_files: Vec::new(),
            edited: Vec::new(),
            hidden: false,
            gone: false,
        };

        let explained = Explained {
            agent: "Claude Code".to_string(),
            summary: "a video scanning app".to_string(),
            features: vec![
                make_feature(
                    "uploading-a-video",
                    "uploading a video",
                    "sends your recorded video to storage",
                    &["src/upload.ts#uploadVideo", "src/storage.ts#saveFile"],
                    &["src/upload.ts", "src/storage.ts"],
                    vec![
                        FeatureStage {
                            title: "picking the video".to_string(),
                            summary: "reads the video you chose".to_string(),
                            functions: vec!["src/upload.ts#uploadVideo".to_string()],
                            stop_range: (0, 0),
                        },
                        FeatureStage {
                            title: "saving the file".to_string(),
                            summary: "writes the video into storage".to_string(),
                            functions: vec!["src/storage.ts#saveFile".to_string()],
                            stop_range: (0, 0),
                        },
                    ],
                ),
                make_feature(
                    "viewing-past-scans",
                    "viewing past scans",
                    "lists every scan you saved before",
                    &["src/history.ts#listScans"],
                    &["src/history.ts"],
                    vec![],
                ),
                make_feature(
                    "signing-in",
                    "signing in",
                    "checks whether you are allowed in",
                    &["src/auth.ts#checkLogin"],
                    &["src/auth.ts"],
                    vec![],
                ),
                make_feature(
                    "picking-a-theme",
                    "picking a theme",
                    "loads your chosen color theme",
                    &["src/settings.ts#loadTheme"],
                    &["src/settings.ts"],
                    vec![],
                ),
                make_feature(
                    "sharing-a-link",
                    "sharing a link",
                    "creates a public share link",
                    &["src/share.ts#shareLink"],
                    &["src/share.ts"],
                    vec![],
                ),
            ],
            recipe: Recipe {
                arrangement: Arrangement::Strips,
                order: vec![
                    "uploading-a-video".to_string(),
                    "viewing-past-scans".to_string(),
                    "signing-in".to_string(),
                    "picking-a-theme".to_string(),
                    "sharing-a-link".to_string(),
                ],
                lead: "uploading-a-video".to_string(),
                home: Default::default(),
                show: Vec::new(),
                ways: Default::default(),
            },
            hidden: Vec::new(),
            gone: Vec::new(),
            recipe_edited: Vec::new(),
        };

        let qs = index.rehearse_distinct_files_with_explained(Some(&explained), 6, 42, &read);
        assert!(!qs.is_empty(), "should produce concept-aware questions");
        let kinds: BTreeSet<&str> = qs.iter().map(|q| q.kind).collect();
        assert!(
            kinds.contains("feature_part"),
            "expected feature_part in {kinds:?}"
        );
        assert!(
            kinds.contains("next_stage"),
            "expected next_stage in {kinds:?}"
        );
        assert!(
            kinds.contains("hub_impact"),
            "expected hub_impact in {kinds:?}"
        );

        for q in &qs {
            assert_eq!(
                q.choices.len(),
                4,
                "every question must have 4 choices: {q:?}"
            );
            let unique_ids: BTreeSet<&str> = q.choices.iter().map(|c| c.id.as_str()).collect();
            let unique_labels: BTreeSet<String> =
                q.choices.iter().map(|c| c.label.to_lowercase()).collect();
            let unique_files: BTreeSet<&str> =
                q.choices.iter().filter_map(|c| c.file.as_deref()).collect();
            assert_eq!(unique_ids.len(), 4, "duplicate choice ids in {q:?}");
            assert_eq!(unique_labels.len(), 4, "duplicate choice labels in {q:?}");
            assert_eq!(unique_files.len(), 4, "duplicate choice files in {q:?}");
            assert!(
                index.node_index(&q.node).is_some(),
                "Question::node must be a real GraphIndex node id: {q:?}"
            );
            if q.kind == "feature_part" {
                let right_id = &q.choices[q.answer].id;
                assert_eq!(
                    q.explanation.matches(right_id.as_str()).count(),
                    1,
                    "feature_part explanation must not repeat {right_id}: {}",
                    q.explanation
                );
            }
        }

        // None explained falls back cleanly to standard rehearse_distinct_files.
        let fallback = index.rehearse_distinct_files_with_explained(None, 5, 42, &read);
        let plain = index.rehearse_distinct_files(5, 42, &read);
        assert_eq!(fallback, plain);
    }
}
