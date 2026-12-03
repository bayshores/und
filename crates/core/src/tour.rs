//! A guided tour: a short list of stops that shows a newcomer the project
//! in a sensible order.
//!
//! The tour is worked out from the graph alone, so it costs nothing and
//! is the same after every scan. An AI may replace its wording
//! (`und enrich-apply`), but every stop must still name something that
//! exists in the graph.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use serde::{Deserialize, Serialize};

use crate::manifest::{first_sentence, shorten};
use crate::model::{EdgeKind, NodeKind};
use crate::parts::{spoken_description, Part, PartKind, TEST_PART};
use crate::route::{Route, RouteStep};
use crate::view::{GraphIndex, ROOT_VIEW};
use crate::voice::Voice;

/// The most stops a tour has. More than this is a manual, not a tour.
pub const MAX_STEPS: usize = 12;
pub const TITLE_LIMIT: usize = 80;
pub const TEXT_LIMIT: usize = 600;

/// How the title of the stop about the way from an app to its server
/// starts: "From the web app to the server". The desktop app finds that
/// stop by it.
pub const REQUEST_STOP_TITLE: &str = "From the ";

/// How the title of the stop about the files most of the code uses
/// starts. The desktop app finds that stop by it.
pub const RELIED_STOP_TITLE: &str = "What most of the code relies on";

/// File names that usually hold the start of a program.
pub(crate) const ENTRY_NAMES: &[&str] = &[
    "main", "index", "app", "cli", "server", "__main__", "manage", "entry", "root", "lib",
];

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TourStep {
    pub title: String,
    /// Everything the stop says. For a stop about a file: what the file
    /// is, then `why`.
    pub text: String,
    /// Only the reason the tour stops here, without the description of
    /// the file. The map shows this while the panel beside it describes
    /// the file, so nothing is said twice. Empty when the stop has no
    /// such part (the first stop, and a tour an AI worded).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub why: String,
    /// The file, function or class this stop is about. `None` for a stop
    /// about the project as a whole.
    #[serde(default)]
    pub node: Option<String>,
    /// The view of the map that shows it. Worked out when the tour is
    /// read, never stored.
    #[serde(default)]
    pub view: String,
    /// For the first stops, which are shown as whole pages before the map:
    /// `about` (what the project is), `parts` (its parts) or `starts`
    /// (where each program starts). `None` for a stop on the map.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Tour {
    /// `generated` (worked out from the graph) or `ai` (worded by an AI).
    pub source: &'static str,
    pub steps: Vec<TourStep>,
    /// The project in one short paragraph, to say out loud or paste: what
    /// it is, its programs, where they start, what happens when someone
    /// uses it, what the code relies on, how it is checked. Shown at the
    /// end of the tour.
    pub explain: String,
}

/// "1 file", "3 files"
fn count(n: usize, one: &str) -> String {
    format!("{n} {one}{}", if n == 1 { "" } else { "s" })
}

/// "a", "a and b", "a, b and c"
fn join_words(items: &[impl AsRef<str>]) -> String {
    let items: Vec<&str> = items.iter().map(AsRef::as_ref).collect();
    match items.as_slice() {
        [] => String::new(),
        [one] => one.to_string(),
        [first @ .., last] => format!("{} and {last}", first.join(", ")),
    }
}

/// At most `keep` items, then "3 more files".
fn shortened(mut items: Vec<String>, keep: usize) -> Vec<String> {
    if items.len() > keep + 1 {
        let more = items.len() - keep;
        items.truncate(keep);
        items.push(count(more, "more file"));
    }
    items
}

/// "The screens ..." -> "the screens ...".
fn lower_first(text: &str) -> String {
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => first.to_lowercase().chain(chars).collect(),
        None => String::new(),
    }
}

/// A part's name inside a sentence: "the web app", "the server". A name
/// an AI gave, like "Scan server", keeps its capitals.
pub(crate) fn plain_name(part: &Part) -> String {
    if part.named_by_ai {
        part.name.clone()
    } else {
        lower_first(&part.name)
    }
}

/// A part's name as the desktop app says it in a sentence: "the web
/// app", but "backend/" for a part named after its folder, where "the"
/// would read oddly.
fn spoken_the(part: &Part) -> String {
    let name = plain_name(part);
    if name.ends_with('/') {
        name
    } else {
        format!("the {name}")
    }
}

/// A part's name in a written sentence: "The web app", or "Code in
/// cmd/" when a part is named after a folder so we do not write "The
/// cmd/".
fn written_the(part: &Part, capitalize: bool) -> String {
    let name = plain_name(part);
    if name.ends_with('/') {
        if capitalize {
            format!("Code in {name}")
        } else {
            format!("code in {name}")
        }
    } else if capitalize {
        format!("The {name}")
    } else {
        format!("the {name}")
    }
}

pub(crate) type FileLinks = BTreeMap<usize, BTreeSet<usize>>;

impl GraphIndex {
    /// For every source file: the files that use it and the files it uses.
    pub(crate) fn file_links(&self) -> (FileLinks, FileLinks) {
        let mut used_by = FileLinks::new();
        let mut uses = FileLinks::new();
        for (edge, &(src, dst)) in self.edges.iter().zip(&self.edge_ends) {
            if edge.kind == EdgeKind::TestedBy {
                continue;
            }
            let (Some(from), Some(to)) = (self.file_of[src], self.file_of[dst]) else {
                continue;
            };
            if from != to {
                uses.entry(from).or_default().insert(to);
                used_by.entry(to).or_default().insert(from);
            }
        }
        (used_by, uses)
    }

    /// Which program the tests use the most files from. Count each file once.
    pub(crate) fn program_checked(&self, tests: &[usize], uses: &FileLinks) -> Option<&Part> {
        let used: HashSet<usize> = tests
            .iter()
            .filter_map(|file| uses.get(file))
            .flatten()
            .copied()
            .collect();
        let mut counts = HashMap::new();
        for part in used.into_iter().filter_map(|file| self.layer_of(file)) {
            if part.kind.is_program() {
                *counts.entry(part.id.as_str()).or_insert(0) += 1;
            }
        }
        self.parts
            .iter()
            .enumerate()
            .filter_map(|(i, part)| {
                Some((counts.get(part.id.as_str())?, std::cmp::Reverse(i), part))
            })
            .max_by_key(|&(count, order, _)| (count, order))
            .map(|(_, _, part)| part)
    }

    fn step_for(&self, title: String, text: String, node: Option<usize>) -> TourStep {
        TourStep {
            title,
            text,
            why: String::new(),
            node: node.map(|index| self.nodes[index].id.clone()),
            view: node
                .map(|index| self.home_view_of(index))
                .unwrap_or_else(|| ROOT_VIEW.to_string()),
            page: None,
        }
    }

    /// The parts that are programs or libraries and hold files, in the
    /// order of the top view.
    fn program_parts(&self) -> Vec<&Part> {
        self.parts
            .iter()
            .filter(|part| part.kind.is_program() && !self.files_in_layer(part).is_empty())
            .collect()
    }

    /// The tour worked out from the graph, as a story: what the project
    /// is, its parts, where each program starts, what happens when someone
    /// uses it, what most of the code relies on, and how it is checked.
    pub fn generated_tour(&self) -> Tour {
        self.generated_tour_in(Voice::Written)
    }

    /// `generated_tour` in the given voice. The titles are the same in
    /// both voices; the texts differ.
    pub fn generated_tour_in(&self, voice: Voice) -> Tour {
        let (_, uses) = self.file_links();
        let sources: Vec<usize> = (0..self.nodes.len())
            .filter(|&index| {
                self.nodes[index].kind == NodeKind::File
                    && self.file_of[index] == Some(index)
                    && !self.is_test(index)
            })
            .collect();
        let programs = self.program_parts();
        let about = self.readmes.get("");
        let summary = self.summary_in(voice);
        // The paragraph at the end of the tour, built along the way.
        let mut explain: Vec<String> = Vec::new();
        if let Some(about) = about {
            explain.push(first_sentence(about).to_string());
        }
        explain.push(summary.clone());

        let mut steps: Vec<TourStep> = Vec::new();
        let mut visited: HashSet<usize> = HashSet::new();

        // The first three stops are whole pages before the map.
        let page = |mut step: TourStep, name: &str| {
            step.page = Some(name.to_string());
            step
        };
        // 1. What the project is, in its own words when it has a README.
        steps.push(page(
            self.step_for(
                "What this project is".to_string(),
                match about {
                    Some(about) => format!("{} {summary}", shorten(about, 420)),
                    None => summary.clone(),
                },
                None,
            ),
            "about",
        ));

        // 2. Its parts.
        if !self.parts.is_empty() {
            steps.push(page(
                self.step_for(
                    "Its parts".to_string(),
                    self.parts_text(&programs, voice),
                    None,
                ),
                "parts",
            ));
        }

        // 3. Where each program starts, on one page.
        let mut where_text: Vec<String> = Vec::new();
        for part in &programs {
            let files: Vec<String> = self
                .entry_files()
                .iter()
                .copied()
                .filter(|&file| self.layer_of(file).is_some_and(|found| found.id == part.id))
                .map(|file| {
                    visited.insert(file);
                    format!("`{}`", self.nodes[file].id)
                })
                .collect();
            if !files.is_empty() {
                where_text.push(match voice {
                    Voice::Written => {
                        format!(
                            "{} starts in {}.",
                            written_the(part, true),
                            join_words(&files)
                        )
                    }
                    Voice::Spoken => {
                        format!("{} starts in {}", spoken_the(part), join_words(&files))
                    }
                });
            }
        }
        if !where_text.is_empty() {
            let text = match voice {
                Voice::Written => {
                    where_text.push("A start is a good first file to read: the rest of the program is reached from there.".to_string());
                    where_text.join(" ")
                }
                Voice::Spoken => {
                    where_text.push(
                        "a start is the best first file to read, everything else runs from there"
                            .to_string(),
                    );
                    where_text.join(". ")
                }
            };
            steps.push(page(
                self.step_for("Where it starts".to_string(), text, None),
                "starts",
            ));
        }

        // For the paragraph at the end: the first two programs that have a
        // start.
        let starts: Vec<(usize, &Part)> = programs
            .iter()
            .filter_map(|part| {
                self.entry_files()
                    .iter()
                    .copied()
                    .find(|&file| self.layer_of(file).is_some_and(|found| found.id == part.id))
                    .map(|file| (file, *part))
            })
            .take(2)
            .collect();
        if !starts.is_empty() {
            let said: Vec<String> = starts
                .iter()
                .enumerate()
                .map(|(at, (file, part))| {
                    let path = &self.nodes[*file].id;
                    match (at, voice) {
                        (0, Voice::Written) => {
                            format!("{} starts in {path}", written_the(part, true))
                        }
                        (0, Voice::Spoken) => format!("{} starts in {path}", spoken_the(part)),
                        (_, Voice::Written) => format!("{} in {path}", written_the(part, false)),
                        (_, Voice::Spoken) => format!("{} in {path}", spoken_the(part)),
                    }
                })
                .collect();
            explain.push(match voice {
                Voice::Written => format!("{}.", said.join(" and ")),
                Voice::Spoken => said.join(" and "),
            });
        }

        // 4. What happens when someone uses it.
        if let Some((step, sentence)) = self.story(voice) {
            if let Some(id) = &step.node {
                if let Some(&node) = self.by_id.get(id) {
                    visited.insert(node);
                    visited.extend(self.file_of[node]);
                }
            }
            steps.push(step);
            explain.push(sentence);
        }

        // 5. What most of the code relies on: the three files the most
        //    code uses. A file with nothing in it is left out.
        // The same "used by" number the map's boxes and panel show.
        let listed = &self.users;
        let mut relied: Vec<usize> = sources
            .iter()
            .copied()
            .filter(|&file| {
                !visited.contains(&file)
                    && listed[file] >= 2
                    && (!self.children[file].is_empty() || self.nodes[file].doc.is_some())
                    && self
                        .layer_of(file)
                        .is_some_and(|part| part.kind.is_program())
            })
            .collect();
        relied.sort_by_key(|&file| (std::cmp::Reverse(listed[file]), file));
        relied.truncate(3);
        if let Some(&first) = relied.first() {
            let listed: Vec<String> = relied
                .iter()
                .map(|&file| match voice {
                    Voice::Written => {
                        format!("`{}` (used by {})", self.nodes[file].name, listed[file])
                    }
                    Voice::Spoken => {
                        format!(
                            "`{}` ({})",
                            self.nodes[file].name,
                            count(listed[file], "file")
                        )
                    }
                })
                .collect();
            let names: Vec<&str> = relied
                .iter()
                .map(|&file| self.nodes[file].name.as_str())
                .collect();
            let why = match voice {
                Voice::Written => format!(
                    "The files the most code uses: {}. A change in one of them reaches every file that uses it.",
                    join_words(&listed)
                ),
                Voice::Spoken => format!(
                    "most of the code uses {}. a change to one of them reaches every file that uses it",
                    join_words(&listed)
                ),
            };
            let mut step = self.step_for(
                format!("{RELIED_STOP_TITLE}: {}", self.nodes[first].name),
                why.clone(),
                Some(first),
            );
            step.why = why;
            steps.push(step);
            explain.push(match voice {
                Voice::Written => format!("Much of the code relies on {}.", join_words(&names)),
                Voice::Spoken => format!("much of the code uses {}", join_words(&names)),
            });
            visited.extend(relied.iter().copied());
        }

        // 6. How it is checked.
        if let Some((step, checks)) = self.tests_stop(&uses, voice) {
            steps.push(step);
            explain.push(match voice {
                Voice::Written => format!("{checks} it."),
                Voice::Spoken => format!("{checks} it"),
            });
        }

        steps.truncate(MAX_STEPS);
        Tour {
            source: "generated",
            steps,
            explain: match voice {
                Voice::Written => explain.join(" "),
                Voice::Spoken => explain
                    .iter()
                    .map(|sentence| sentence.trim_end_matches('.'))
                    .collect::<Vec<_>>()
                    .join(". "),
            }
            .replace('`', ""),
        }
    }

    fn tests_stop(&self, uses: &FileLinks, voice: Voice) -> Option<(TourStep, String)> {
        let layer = self.part_by_id(TEST_PART)?;
        let tests = self.files_in_layer(layer);
        let checks = if tests.len() == 1 {
            "1 test file checks".to_string()
        } else {
            format!("{} check", count(tests.len(), "test file"))
        };
        let intro = match voice {
            Voice::Written => format!(
                "{checks} the code. A test is code that runs other code and checks the result."
            ),
            Voice::Spoken => format!(
                "{checks} the code. a test is code that runs other code and checks the result"
            ),
        };
        let title = "How it is checked".to_string();
        let view_id = format!("layer:{TEST_PART}");
        let mut files_by_box: HashMap<String, Vec<usize>> = HashMap::new();
        for (file, box_id) in tests.iter().zip(self.boxes_of(&view_id, tests)) {
            if let Some(box_id) = box_id {
                files_by_box.entry(box_id).or_default().push(*file);
            }
        }
        if (2..=5).contains(&files_by_box.len()) {
            let view = self.view(&view_id)?;
            let mut boxes: Vec<_> = view
                .nodes
                .iter()
                .filter_map(|node| files_by_box.get(&node.id).map(|files| (node, files)))
                .collect();
            boxes.sort_by(|(a, a_files), (b, b_files)| {
                b_files
                    .len()
                    .cmp(&a_files.len())
                    .then(a.label.cmp(&b.label))
            });
            let folders = boxes.iter().all(|(node, _)| node.kind == "folder");
            let place = if folders { "folder" } else { "place" };
            let zoom = if folders && voice == Voice::Written {
                " Zoom into a folder to see its tests."
            } else {
                ""
            };
            let places = count(boxes.len(), place);
            let mut listed: Vec<String> = boxes
                .iter()
                .map(|(node, files)| {
                    let mut name = format!("`{}`", node.label);
                    if let Some(part) = self.program_checked(files, uses) {
                        name.push_str(&format!(" checks the {}", plain_name(part)));
                    }
                    format!("{name} ({})", count(files.len(), "file"))
                })
                .collect();
            let in_places = |listed: &[String], more: Option<String>| match (voice, more) {
                (Voice::Written, None) if listed.is_empty() => {
                    format!("{intro} They are in {places}.")
                }
                (Voice::Written, None) => format!(
                    "{intro} They are in {places}: {}.{zoom}",
                    join_words(listed)
                ),
                (Voice::Written, Some(more)) => format!(
                    "{intro} They are in {places}: {} and {more}.",
                    listed.join(", ")
                ),
                (Voice::Spoken, None) if listed.is_empty() => {
                    format!("{intro}. they're in {places}")
                }
                (Voice::Spoken, None) => {
                    format!("{intro}. they're in {places}. {}", join_words(listed))
                }
                (Voice::Spoken, Some(more)) => format!(
                    "{intro}. they're in {places}. {} and {more}",
                    listed.join(", ")
                ),
            };
            let mut text = in_places(&listed, None);
            while text.chars().count() >= TEXT_LIMIT && listed.pop().is_some() {
                let more = count(boxes.len() - listed.len(), &format!("more {place}"));
                text = if listed.is_empty() {
                    in_places(&listed, None)
                } else {
                    in_places(&listed, Some(more))
                };
            }
            let mut step = self.step_for(title, text, None);
            step.view = view_id;
            return Some((step, checks));
        }

        let biggest_test = tests.iter().copied().max_by_key(|&file| {
            (
                uses.get(&file).map_or(0, BTreeSet::len),
                std::cmp::Reverse(file),
            )
        })?;
        let test = &self.nodes[biggest_test];
        let location = match (voice, layer.folder.is_empty(), test.id.rfind('/')) {
            (Voice::Written, true, Some(end)) => format!("This test is in `{}`.", &test.id[..=end]),
            (Voice::Written, true, None) => "This test is in the project's top folder.".to_string(),
            (Voice::Written, false, _) => {
                let subject = if tests.len() == 1 {
                    "It is"
                } else {
                    "They are all"
                };
                format!("{subject} in `{}`.", layer.folder)
            }
            (Voice::Spoken, true, Some(end)) => format!("this test is in `{}`", &test.id[..=end]),
            (Voice::Spoken, true, None) => "this test is in the project's top folder".to_string(),
            (Voice::Spoken, false, _) => {
                let subject = if tests.len() == 1 {
                    "it's"
                } else {
                    "they're all"
                };
                format!("{subject} in `{}`", layer.folder)
            }
        };
        let mut text = match voice {
            Voice::Written => format!(
                "{intro} `{}` is the one that reaches the most files. {location}",
                test.name
            ),
            Voice::Spoken => format!(
                "{intro}. `{}` is the one that reaches the most files. {location}",
                test.name
            ),
        };
        if text.chars().count() >= TEXT_LIMIT {
            text = match voice {
                Voice::Written => {
                    format!("{intro} The map shows the test that reaches the most files.")
                }
                Voice::Spoken => {
                    format!("{intro}. the map shows the test that reaches the most files")
                }
            };
            let between = match voice {
                Voice::Written => " ",
                Voice::Spoken => ". ",
            };
            if text.chars().count() + between.len() + location.chars().count() < TEXT_LIMIT {
                text.push_str(between);
                text.push_str(&location);
            }
        }
        Some((self.step_for(title, text, Some(biggest_test)), checks))
    }

    /// "Web app, in `src/`: the screens people use in a web browser, made
    /// with React. ... Beside them: Tests (28 files) and Docs (12 files)."
    /// The desktop app says: "in `src/` there's the web app, the screens
    /// people use in a web browser, made with React. ... next to them are
    /// tests (28 files) and docs (12 files)".
    fn parts_text(&self, programs: &[&Part], voice: Voice) -> String {
        let mut text: Vec<String> = programs
            .iter()
            .map(|part| match voice {
                Voice::Written => {
                    let line = lower_first(first_sentence(&part.description));
                    if part.folder.is_empty() {
                        format!("{}: {line}", part.name)
                    } else {
                        format!("{}, in `{}`: {line}", part.name, part.folder)
                    }
                }
                Voice::Spoken if part.kind == PartKind::Code && !part.folder.is_empty() => {
                    format!("there's code in `{}`", part.folder)
                }
                Voice::Spoken => {
                    let line = spoken_description(part);
                    if part.folder.is_empty() {
                        format!("there's the {}, {line}", plain_name(part))
                    } else {
                        format!(
                            "in `{}` there's the {}, {line}",
                            part.folder,
                            plain_name(part)
                        )
                    }
                }
            })
            .collect();
        let others: Vec<String> = self
            .parts
            .iter()
            .filter(|part| !part.kind.is_program())
            .filter_map(|part| {
                let files = self.files_in_layer(part).len();
                let name = match voice {
                    Voice::Written => part.name.clone(),
                    Voice::Spoken => plain_name(part),
                };
                (files > 0).then(|| format!("{name} ({})", count(files, "file")))
            })
            .collect();
        match voice {
            Voice::Written => {
                if !others.is_empty() {
                    let beside = if programs.len() == 1 { "it" } else { "them" };
                    text.push(format!("Beside {beside}: {}.", join_words(&others)));
                }
                text.push(
                    "An arrow from one box to another means the first uses the second.".to_string(),
                );
                text.join(" ")
            }
            Voice::Spoken => {
                if !others.is_empty() {
                    let beside = if programs.len() == 1 { "it" } else { "them" };
                    text.push(format!("next to {beside} are {}", join_words(&others)));
                }
                text.push(
                    "a line from one block to another means the first uses the second".to_string(),
                );
                text.join(". ")
            }
        }
    }

    /// The stop that follows what happens when someone uses the project:
    /// from an app's start, through a request, to the server code that
    /// answers it. Without a server: from the start to the file most of
    /// the code uses. Also gives the sentence about it for the end.
    fn story(&self, voice: Voice) -> Option<(TourStep, String)> {
        // Requests from one program to another, by the code that answers.
        let mut answers: Vec<(usize, usize)> = Vec::new();
        for (edge, &(src, dst)) in self.edges.iter().zip(&self.edge_ends) {
            if edge.kind != EdgeKind::Requests || self.is_test(src) {
                continue;
            }
            let part = |node: usize| self.file_of[node].and_then(|file| self.layer_of(file));
            let (Some(from), Some(to)) = (part(src), part(dst)) else {
                continue;
            };
            if from.kind.is_program() && to.kind.is_program() && from.id != to.id {
                answers.push((src, dst));
            }
        }
        // The way that ends in code that makes something ("create",
        // "upload") is the best story; among those, the shortest way.
        let acts = |name: &str| {
            let lower = name.to_lowercase();
            [
                "create", "upload", "add", "save", "submit", "send", "start", "new", "post", "make",
            ]
            .iter()
            .any(|word| lower.contains(word))
        };
        type Score = (bool, std::cmp::Reverse<usize>, std::cmp::Reverse<usize>);
        let mut best: Option<(Score, usize, usize, Route)> = None;
        let mut routes: HashMap<usize, Option<Route>> = HashMap::new();
        for &(request, answer) in &answers {
            let Some(route) = routes
                .entry(answer)
                .or_insert_with(|| self.route(&self.nodes[answer].id, ROOT_VIEW))
                .clone()
            else {
                continue;
            };
            if route.reason != "ok" || route.steps.len() < 2 {
                continue;
            }
            // The way must cross from the app to the server through this
            // request: its file comes right before the answering file.
            let request_file = &self.nodes[self.file_of[request].unwrap_or(request)].id;
            let answer_file = &self.nodes[self.file_of[answer].unwrap_or(answer)].id;
            let files: Vec<&str> = route
                .steps
                .iter()
                .filter(|step| step.kind == "file")
                .map(|step| step.id.as_str())
                .collect();
            let crosses = files
                .windows(2)
                .any(|pair| pair[0] == request_file && pair[1] == answer_file);
            if !crosses {
                continue;
            }
            let from_program = self
                .by_id
                .get(&route.steps[0].id)
                .and_then(|&start| self.layer_of(start))
                .is_some_and(|part| part.kind.is_program());
            if !from_program {
                continue;
            }
            // Among equals, the plainest name: `create_scan` before
            // `create_slot_scan`.
            let name = &self.nodes[answer].name;
            let score = (
                acts(name),
                std::cmp::Reverse(route.steps.len()),
                std::cmp::Reverse(name.len()),
            );
            if best.as_ref().is_none_or(|(old, ..)| score > *old) {
                best = Some((score, request, answer, route));
            }
        }
        if let Some((_, request, answer, route)) = best {
            return Some(self.request_story(request, answer, &route, voice));
        }
        self.run_story(voice)
    }

    /// "Follow the numbered boxes. `main.tsx` starts the web app and leads
    /// through ... to `scans.ts`. There `createScan` sends a request to the
    /// server, and `create_scan` in `scans.py` answers it."
    fn request_story(
        &self,
        request: usize,
        answer: usize,
        route: &Route,
        voice: Voice,
    ) -> (TourStep, String) {
        let file_steps: Vec<&RouteStep> = route
            .steps
            .iter()
            .filter(|step| step.kind == "file")
            .collect();
        let part_of = |id: &str| self.by_id.get(id).and_then(|&node| self.layer_of(node));
        let answer_file = self.file_of[answer].unwrap_or(answer);
        let request_file = self.file_of[request].unwrap_or(request);
        let app = self
            .layer_of(request_file)
            .map(plain_name)
            .unwrap_or_default();
        let server = self
            .layer_of(answer_file)
            .map(plain_name)
            .unwrap_or_default();
        let start = file_steps.first().map_or("", |step| step.name.as_str());
        // The files of the app between its start and the request.
        let between: Vec<String> = file_steps
            .iter()
            .skip(1)
            .take_while(|step| {
                step.id != self.nodes[request_file].id
                    && part_of(&step.id).map(|part| &part.id)
                        == self.layer_of(request_file).map(|part| &part.id)
            })
            .map(|step| format!("`{}`", step.name))
            .collect();
        let request_name = &self.nodes[request].name;
        let request_file_name = &self.nodes[request_file].name;
        let answer_name = &self.nodes[answer].name;
        let answer_file_name = &self.nodes[answer_file].name;
        let (in_start, there) = match voice {
            Voice::Written => ("In", "There"),
            Voice::Spoken => ("in", "there"),
        };
        let way = if start == request_file_name {
            format!("{in_start} `{start}`, which starts the {app},")
        } else if between.is_empty() {
            format!("`{start}` starts the {app} and leads to `{request_file_name}`. {there}")
        } else {
            format!(
                "`{start}` starts the {app} and leads through {} to `{request_file_name}`. {there}",
                join_words(&shortened(between, 3))
            )
        };
        // The desktop app's map shows no dashed line and has no list
        // called "From the start" beside this text: its words stop at the
        // answer.
        let text = match voice {
            Voice::Written => format!(
                "{way} `{request_name}` sends a request to the {server}, and `{answer_name}` in `{answer_file_name}` answers it. The highlighted dashed line on the map is that request: the two are linked by the web address they share. \"From the start\" below lists every file on the way."
            ),
            Voice::Spoken => format!(
                "{way} `{request_name}` sends a request to the {server}, and `{answer_name}` in `{answer_file_name}` answers it"
            ),
        };
        let mut step = self.step_for(
            format!("{REQUEST_STOP_TITLE}{app} to the {server}"),
            text,
            Some(answer),
        );
        // The top view shows both programs and the way between them.
        step.view = ROOT_VIEW.to_string();
        let sentence = match voice {
            Voice::Written => format!(
                "When someone uses the {app}, {request_name} in {request_file_name} sends a request to the {server}, and {answer_name} in {answer_file_name} answers it."
            ),
            Voice::Spoken => format!(
                "when someone uses the {app}, {request_name} in {request_file_name} sends a request to the {server}, and {answer_name} in {answer_file_name} answers it"
            ),
        };
        (step, sentence)
    }

    /// Without a server: the way from the start to the file most of the
    /// code uses.
    fn run_story(&self, voice: Voice) -> Option<(TourStep, String)> {
        let start = *self.entry_files().first()?;
        let listed = &self.users;
        let mut targets: Vec<usize> = (0..self.nodes.len())
            .filter(|&file| {
                file != start
                    && listed[file] >= 2
                    && self.nodes[file].kind == NodeKind::File
                    && self.file_of[file] == Some(file)
                    && !self.is_test(file)
            })
            .collect();
        targets.sort_by_key(|&file| (std::cmp::Reverse(listed[file]), file));
        for target in targets.into_iter().take(5) {
            let Some(route) = self.route(&self.nodes[target].id, ROOT_VIEW) else {
                continue;
            };
            if route.reason != "ok" || route.steps.len() < 3 {
                continue;
            }
            let names: Vec<String> = route
                .steps
                .iter()
                .map(|step| format!("`{}`", step.name))
                .collect();
            let first = &names[0];
            let last = &names[names.len() - 1];
            let between = shortened(names[1..names.len() - 1].to_vec(), 3);
            // "When the command-line tool runs": which program, when there
            // are several.
            let program = self
                .by_id
                .get(&route.steps[0].id)
                .and_then(|&node| self.layer_of(node))
                .filter(|_| self.program_parts().len() > 1)
                .map_or("it".to_string(), |part| format!("the {}", plain_name(part)));
            // The desktop app's map numbers no blocks, so its words leave
            // the numbered boxes out.
            let text = match voice {
                Voice::Written => format!(
                    "When {program} runs, {first} leads through {} to {last} (used by {}). This is the way most of the work goes. The numbered boxes on the map show it in order.",
                    join_words(&between),
                    listed[target]
                ),
                Voice::Spoken => format!(
                    "when {program} runs, {first} leads through {} to {last}. most of the work goes this way",
                    join_words(&between)
                ),
            };
            let step = self.step_for("What happens when it runs".to_string(), text, Some(target));
            let sentence = match voice {
                Voice::Written => format!(
                    "When {program} runs, {first} leads through {} to {last}.",
                    join_words(&between)
                ),
                Voice::Spoken => format!(
                    "when {program} runs, {first} leads through {} to {last}",
                    join_words(&between)
                ),
            }
            .replace('`', "");
            return Some((step, sentence));
        }
        None
    }

    /// The tour to show: the one an AI worded (`stored`, as JSON) if it
    /// still fits the graph, else the generated one.
    pub fn tour(&self, stored: Option<&str>) -> Tour {
        self.tour_in(stored, Voice::Written)
    }

    /// `tour` in the given voice. A tour an AI worded stays as it wrote
    /// it; only the generated one has a voice.
    pub fn tour_in(&self, stored: Option<&str>, voice: Voice) -> Tour {
        let stored: Vec<TourStep> = stored
            .and_then(|json| serde_json::from_str(json).ok())
            .unwrap_or_default();
        // A stop about something that no longer exists is left out.
        let steps: Vec<TourStep> = stored
            .into_iter()
            .filter_map(|mut step| {
                step.view = match &step.node {
                    Some(id) => self.home_view_of(*self.by_id.get(id)?),
                    None => ROOT_VIEW.to_string(),
                };
                Some(step)
            })
            .collect();
        let generated = self.generated_tour_in(voice);
        if steps.len() >= 2 {
            Tour {
                source: "ai",
                steps,
                explain: generated.explain,
            }
        } else {
            generated
        }
    }

    /// Check a tour an AI wrote. Gives the steps to store, or the reason
    /// the tour is refused.
    pub fn check_tour(&self, steps: Vec<TourStep>) -> Result<Vec<TourStep>, String> {
        if steps.len() < 2 || steps.len() > MAX_STEPS {
            return Err(format!(
                "a tour has 2 to {MAX_STEPS} stops, this one has {}",
                steps.len()
            ));
        }
        let mut checked = Vec::new();
        for (number, step) in steps.into_iter().enumerate() {
            let stop = number + 1;
            let title = step.title.split_whitespace().collect::<Vec<_>>().join(" ");
            let text = step.text.split_whitespace().collect::<Vec<_>>().join(" ");
            if title.is_empty() || title.chars().count() > TITLE_LIMIT {
                return Err(format!(
                    "stop {stop}: the title must have 1 to {TITLE_LIMIT} characters"
                ));
            }
            if text.is_empty() || text.chars().count() > TEXT_LIMIT {
                return Err(format!(
                    "stop {stop}: the text must have 1 to {TEXT_LIMIT} characters"
                ));
            }
            if let Some(id) = &step.node {
                if !self.by_id.contains_key(id) {
                    return Err(format!(
                        "stop {stop}: nothing in the project has the id `{id}`"
                    ));
                }
            }
            checked.push(TourStep {
                title,
                text,
                why: String::new(),
                node: step.node,
                view: String::new(),
                page: None,
            });
        }
        Ok(checked)
    }
}
