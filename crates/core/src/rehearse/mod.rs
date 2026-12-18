//! Rehearse: questions about your own project, with answers that are
//! checked facts.
//!
//! The right answer of every question is a proven (`exact`) link of the
//! graph: a call or import the scan found written in the code. A wrong
//! choice is only offered when the code in question never even mentions
//! its name, so no answer key rests on a guess.

use std::collections::HashSet;

use serde::Serialize;

use crate::model::NodeKind;
use crate::view::GraphIndex;
use crate::voice::Voice;

mod conceptual;
mod exact;
#[cfg(test)]
mod tests;

/// Choices per question: the right one and up to three wrong ones.
pub(super) const CHOICES: usize = 4;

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
    /// `calls`, `called_by`, `defined_in`, `imports`, `affected`,
    /// `feature_part`, `next_stage`, or `hub_impact`.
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

/// A small random number generator, so that a seed always gives the same
/// questions (and no extra library is needed).
pub(super) struct Rng(u64);

impl Rng {
    pub(super) fn new(seed: u64) -> Rng {
        // The generator must not start at 0.
        Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
    }

    pub(super) fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    pub(super) fn shuffle<T>(&mut self, items: &mut [T]) {
        for index in (1..items.len()).rev() {
            let other = (self.next() % (index as u64 + 1)) as usize;
            items.swap(index, other);
        }
    }
}

/// True when a file is a boilerplate marker, empty file, static asset, or
/// logic-free re-export barrel (`__init__.py`, empty `mod.rs`, barrel
/// `index.ts`, `*.d.ts`, `index.html`, etc.) that should not appear as a Quiz
/// target or distractor choice.
pub(super) fn is_boilerplate_file(index: &GraphIndex, file_idx: usize) -> bool {
    let node = &index.nodes[file_idx];
    let name = node.name.to_ascii_lowercase();
    let has_logic = index.children[file_idx].iter().any(|&child| {
        matches!(
            index.nodes[child].kind,
            NodeKind::Function | NodeKind::Class
        )
    });

    if name == "__init__.py" && !has_logic {
        return true;
    }
    if matches!(
        name.as_str(),
        "mod.rs"
            | "index.ts"
            | "index.tsx"
            | "index.js"
            | "index.jsx"
            | "index.mjs"
            | "index.cjs"
            | "lib.rs"
    ) && !has_logic
    {
        return true;
    }
    if !has_logic
        && (node.loc.unwrap_or(0) == 0 || matches!(node.subkind.as_deref(), Some("html" | "css")))
    {
        return true;
    }
    if name.ends_with(".d.ts") && !has_logic {
        return true;
    }
    false
}

/// Combines wrong choices and the right choice, shuffles them, and returns
/// `(choices, answer_index)`.
pub(super) fn shuffle_choices_with_answer(
    rng: &mut Rng,
    mut wrong: Vec<Choice>,
    right: Choice,
) -> Option<(Vec<Choice>, usize)> {
    let right_id = right.id.clone();
    wrong.push(right);
    rng.shuffle(&mut wrong);
    let answer = wrong.iter().position(|c| c.id == right_id)?;
    Some((wrong, answer))
}

impl GraphIndex {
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

        let try_push =
            |out: &mut Vec<Question>, seen: &mut HashSet<(String, String)>, q: Question| {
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
}
