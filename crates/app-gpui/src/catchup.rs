//! "While you were away" as the window keeps it: what there is to catch
//! up with, the catch-up the person is in, and which blocks get a mark.
//! The facts and their wording come from `und_core::catchup`.

use std::collections::HashMap;
use std::path::Path;

use und_core::catchup::{CatchUp, CatchUpStop, Knows, Understood};
use und_core::impact::{changes_since, head_commit};
use und_core::layout_stack::StackScene;
use und_core::store::Store;
use und_core::trail::Trail;
use und_core::view::GraphIndex;

use crate::state::QuizSessionSlot;
use crate::views::quiz_sheet::QuizCodeProof;

/// What is read from the project's data folder for the catch-up.
#[derive(Default)]
pub struct CatchUpNews {
    /// The content hash of each file, as the last scan saw it.
    pub hashes: HashMap<String, String>,
    /// The catch-up to offer. `None`: no agent changed a file on the map
    /// since the person last caught up.
    pub offer: Option<CatchUp>,
    /// The commit the project is at.
    pub commit: Option<String>,
}

/// Reads the news. It opens two files and asks git twice, so it runs
/// off the main thread. A part that cannot be read is left empty.
pub fn read_news(root: &Path, index: &GraphIndex, understood: &Understood) -> CatchUpNews {
    let hashes = Store::open(&Store::default_path(root))
        .and_then(|store| store.file_hashes())
        .unwrap_or_default();
    let commit = head_commit(root);
    let events = if Trail::default_path(root).is_file() {
        match Trail::of_project(root) {
            Ok(Some(trail)) => trail
                .events_after(understood.seen_event)
                .unwrap_or_default(),
            _ => Vec::new(),
        }
    } else {
        Vec::new()
    };
    // Without an edit of the agent there is no catch-up: git is not asked.
    let offer = if events.iter().any(|event| event.path.is_some()) {
        let since = understood.seen_commit.as_deref().unwrap_or("HEAD");
        let changed = changes_since(root, since)
            .map(|changes| index.impact(since, &changes).changed)
            .unwrap_or_default();
        let read = |path: &str| std::fs::read_to_string(root.join(path)).ok();
        index.catch_up(&events, &changed, &read)
    } else {
        None
    };
    CatchUpNews {
        hashes,
        offer,
        commit,
    }
}

/// Where the person is in a catch-up.
#[derive(Debug, PartialEq, Eq)]
pub enum Page<'a> {
    /// A stop, with its number counted from 0.
    Stop(usize, &'a CatchUpStop),
    /// A question, with its number counted from 0.
    Question(usize),
    End,
}

/// A catch-up the person is in: first the stops, then the questions.
#[derive(Debug, Clone)]
pub struct CatchUpRun {
    pub tour: CatchUp,
    stop: usize,
    /// The questions. Its score is never shown.
    pub quiz: QuizSessionSlot,
    /// The files that got "You know this" in this catch-up.
    pub learned: Vec<String>,
    /// Cached code proof for the currently answered question, cleared on page change.
    pub cached_proof: Option<QuizCodeProof>,
}

impl CatchUpRun {
    pub fn start(tour: CatchUp, index: &GraphIndex) -> Self {
        let mut quiz = QuizSessionSlot::default();
        let questions = tour
            .questions
            .iter()
            .map(|asked| asked.question.clone())
            .collect();
        quiz.load_questions(index, 1, questions);
        Self {
            tour,
            stop: 0,
            quiz,
            learned: Vec::new(),
            cached_proof: None,
        }
    }

    pub fn page(&self) -> Page<'_> {
        if let Some(stop) = self.tour.stops.get(self.stop) {
            return Page::Stop(self.stop, stop);
        }
        if self.quiz.questions.is_empty() || self.quiz.finished {
            Page::End
        } else {
            Page::Question(self.quiz.question_index)
        }
    }

    /// The changed file the question asked now is about.
    pub fn asked_about(&self) -> Option<&str> {
        let Page::Question(number) = self.page() else {
            return None;
        };
        Some(self.tour.questions.get(number)?.about.as_str())
    }

    /// One page on. A question must be answered first. Returns `true`
    /// when the page changed.
    pub fn next(&mut self, index: &GraphIndex) -> bool {
        match self.page() {
            Page::Stop(..) => self.stop += 1,
            Page::Question(_) if self.quiz.is_current_answered() => self.quiz.next_question(index),
            Page::Question(_) | Page::End => return false,
        }
        self.cached_proof = None;
        true
    }

    /// One page back: to the stop before, also from the first question
    /// while it has no answer. An answer cannot be taken back.
    pub fn back(&mut self) -> bool {
        let at_first_question =
            self.page() == Page::Question(0) && !self.quiz.is_current_answered();
        let at_stop = self.stop < self.tour.stops.len();
        if self.stop > 0 && (at_stop || at_first_question) {
            self.stop -= 1;
            self.cached_proof = None;
            return true;
        }
        false
    }

    /// Leaves the question asked now without an answer.
    pub fn skip(&mut self, index: &GraphIndex) -> bool {
        if matches!(self.page(), Page::Question(_)) && !self.quiz.is_current_answered() {
            self.quiz.skip_question(index);
            self.cached_proof = None;
            return true;
        }
        false
    }

    /// Answers the question asked now. `None` when there was nothing to
    /// answer. `Some(file)` with the file the question is about when
    /// the answer is right, `Some(None)` when it is wrong.
    pub fn answer(&mut self, index: &GraphIndex, choice: usize) -> Option<Option<String>> {
        let about = self.asked_about()?.to_string();
        if !self.quiz.answer_choice(index, choice) {
            return None;
        }
        if self.quiz.is_current_correct() != Some(true) {
            return Some(None);
        }
        if !self.learned.contains(&about) {
            self.learned.push(about.clone());
        }
        Some(Some(about))
    }
}

/// The blocks that show a mark, each once. A block that is a folder
/// stands for several files: one changed file in it makes its mark
/// "Changed since you understood it".
pub fn known_blocks(
    understood: &Understood,
    hashes: &HashMap<String, String>,
    scene: &StackScene,
) -> Vec<(String, Knows)> {
    let mut blocks: Vec<(String, Knows)> = Vec::new();
    let mut positions: HashMap<String, usize> = HashMap::new();
    for (path, knows) in understood.marks(hashes) {
        let Some(block) = scene.block_id_of(&path) else {
            continue;
        };
        if let Some(&idx) = positions.get(&block) {
            if knows == Knows::Changed {
                blocks[idx].1 = Knows::Changed;
            }
        } else {
            let idx = blocks.len();
            positions.insert(block.clone(), idx);
            blocks.push((block, knows));
        }
    }
    blocks
}

#[cfg(test)]
mod tests {
    use super::*;
    use und_core::catchup::CatchUpQuestion;
    use und_core::model::Graph;
    use und_core::rehearse::{Choice, Question};

    fn question(right: usize) -> Question {
        let choice = |name: &str| Choice {
            label: name.to_string(),
            id: format!("src/{name}.ts"),
            file: Some(format!("src/{name}.ts")),
        };
        Question {
            kind: "uses",
            prompt: "Which file uses it?".to_string(),
            choices: vec![choice("a"), choice("b")],
            answer: right,
            explanation: "Because.".to_string(),
            node: "src/a.ts".to_string(),
            view: String::new(),
        }
    }

    fn tour(stops: usize, questions: usize) -> CatchUp {
        CatchUp {
            stops: (0..stops)
                .map(|n| CatchUpStop {
                    file: format!("src/{n}.ts"),
                    title: format!("{n}.ts"),
                    text: "The agent changed it.".to_string(),
                })
                .collect(),
            questions: (0..questions)
                .map(|n| CatchUpQuestion {
                    question: question(0),
                    about: format!("src/{n}.ts"),
                })
                .collect(),
            changed_files: stops,
            up_to_event: 9,
        }
    }

    fn index() -> GraphIndex {
        GraphIndex::new(Graph::default())
    }

    #[test]
    fn the_stops_come_first_then_the_questions_then_the_end() {
        let index = index();
        let mut run = CatchUpRun::start(tour(2, 2), &index);
        assert!(matches!(run.page(), Page::Stop(0, _)));
        assert!(!run.back());
        assert!(run.next(&index));
        assert!(matches!(run.page(), Page::Stop(1, _)));
        assert!(run.next(&index));
        assert_eq!(run.page(), Page::Question(0));
        assert_eq!(run.asked_about(), Some("src/0.ts"));

        // A question waits for its answer.
        assert!(!run.next(&index));
        // From the first question, still without an answer, back to the stops.
        assert!(run.back());
        assert!(matches!(run.page(), Page::Stop(1, _)));
        run.next(&index);

        // A right answer names the file that gets the mark.
        assert_eq!(run.answer(&index, 0), Some(Some("src/0.ts".to_string())));
        // It cannot be answered twice or taken back.
        assert_eq!(run.answer(&index, 1), None);
        assert!(!run.back());
        assert!(run.next(&index));

        // A wrong answer gives no mark.
        assert_eq!(run.page(), Page::Question(1));
        assert_eq!(run.answer(&index, 1), Some(None));
        assert!(run.next(&index));
        assert_eq!(run.page(), Page::End);
        assert_eq!(run.learned, ["src/0.ts"]);
        assert!(!run.next(&index));
    }

    #[test]
    fn a_question_can_be_left_out_and_a_catch_up_can_have_none() {
        let index = index();
        let mut run = CatchUpRun::start(tour(1, 1), &index);
        assert!(!run.skip(&index));
        run.next(&index);
        assert!(run.skip(&index));
        assert_eq!(run.page(), Page::End);
        assert!(run.learned.is_empty());

        let mut run = CatchUpRun::start(tour(1, 0), &index);
        run.next(&index);
        assert_eq!(run.page(), Page::End);
    }

    #[test]
    fn page_navigation_clears_cached_proof() {
        let index = index();
        let mut run = CatchUpRun::start(tour(1, 2), &index);
        run.next(&index);
        assert_eq!(run.page(), Page::Question(0));
        let dummy_proof = QuizCodeProof {
            file_path: "src/0.ts".to_string(),
            proof_line: 1,
            document: crate::syntax::HighlightedDocument { lines: Vec::new() },
            glosses_by_line: std::collections::BTreeMap::new(),
        };
        run.cached_proof = Some(dummy_proof.clone());
        assert!(run.back());
        assert!(run.cached_proof.is_none());

        run.next(&index);
        run.cached_proof = Some(dummy_proof.clone());
        assert!(run.skip(&index));
        assert!(run.cached_proof.is_none());

        assert_eq!(run.page(), Page::Question(1));
        run.answer(&index, 0);
        run.cached_proof = Some(dummy_proof);
        assert!(run.next(&index));
        assert!(run.cached_proof.is_none());
    }
}
