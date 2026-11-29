//! A guided tour: a short list of stops that shows a newcomer the project
//! in a sensible order.
//!
//! The tour is worked out from the graph alone, so it costs nothing and
//! is the same after every scan. An AI may replace its wording
//! (`und enrich-apply`), but every stop must still name something that
//! exists in the graph.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use serde::{Deserialize, Serialize};

use crate::lang::is_test_path;
use crate::manifest::{first_sentence, shorten};
use crate::model::{EdgeKind, NodeKind};
use crate::parts::Part;
use crate::route::{Route, RouteStep};
use crate::view::{GraphIndex, ROOT_VIEW};

/// The most stops a tour has. More than this is a manual, not a tour.
pub const MAX_STEPS: usize = 12;
pub const TITLE_LIMIT: usize = 80;
pub const TEXT_LIMIT: usize = 600;

/// File names that usually hold the start of a program.
pub(crate) const ENTRY_NAMES: &[&str] = &[
    "main", "index", "app", "cli", "server", "__main__", "manage", "lib",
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
fn plain_name(part: &Part) -> String {
    if part.named_by_ai {
        part.name.clone()
    } else {
        lower_first(&part.name)
    }
}

impl GraphIndex {
    /// For every source file: the files that use it and the files it uses.
    pub(crate) fn file_links(
        &self,
    ) -> (
        BTreeMap<usize, BTreeSet<usize>>,
        BTreeMap<usize, BTreeSet<usize>>,
    ) {
        let mut used_by: BTreeMap<usize, BTreeSet<usize>> = BTreeMap::new();
        let mut uses: BTreeMap<usize, BTreeSet<usize>> = BTreeMap::new();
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

    /// What a file is, in one or two sentences, from the graph alone.
    fn describe_file(&self, file: usize, used_by: usize, uses: usize) -> String {
        let node = &self.nodes[file];
        let mut text = match node.doc.as_ref().or(node.summary.as_ref()) {
            Some(known) => known.trim_end_matches('.').to_string() + ".",
            None => {
                let names: Vec<&str> = self.children[file]
                    .iter()
                    .take(4)
                    .map(|&child| self.nodes[child].name.as_str())
                    .collect();
                if names.is_empty() {
                    format!("`{}` has no functions or classes of its own.", node.name)
                } else {
                    let more = self.children[file].len() - names.len();
                    let rest = if more > 0 {
                        format!(" and {more} more")
                    } else {
                        String::new()
                    };
                    format!("`{}` holds {}{rest}.", node.name, names.join(", "))
                }
            }
        };
        let users = if used_by == 1 {
            "1 file uses".to_string()
        } else {
            format!("{used_by} files use")
        };
        text.push_str(&match (used_by, uses) {
            (0, 0) => {
                " It stands alone: it uses no other file and no other file uses it.".to_string()
            }
            (0, uses) => format!(
                " It uses {} and no file uses it.",
                count(uses, "other file")
            ),
            (_, 0) => format!(" {users} it, and it uses no other file."),
            (_, uses) => format!(" {users} it, and it uses {}.", count(uses, "other file")),
        });
        text
    }

    /// How many other things use a file and how many it uses, counted
    /// the way the panel of the map lists them: links of the file itself,
    /// each neighbor once, tests left out.
    fn listed_links(&self, file: usize) -> (usize, usize) {
        let mut used_by = BTreeSet::new();
        let mut uses = BTreeSet::new();
        for (edge, &(src, dst)) in self.edges.iter().zip(&self.edge_ends) {
            if edge.kind == EdgeKind::TestedBy {
                continue;
            }
            if src == file {
                uses.insert(dst);
            } else if dst == file {
                used_by.insert(src);
            }
        }
        (used_by.len(), uses.len())
    }

    /// For every node: how many others use it, counted like `listed_links`
    /// (and like "used by" on the map's boxes), for all nodes at once.
    fn used_by_counts(&self) -> Vec<usize> {
        let mut pairs: BTreeSet<(usize, usize)> = BTreeSet::new();
        for (edge, &(src, dst)) in self.edges.iter().zip(&self.edge_ends) {
            if edge.kind != EdgeKind::TestedBy && src != dst {
                pairs.insert((dst, src));
            }
        }
        let mut counts = vec![0; self.nodes.len()];
        for (dst, _) in pairs {
            counts[dst] += 1;
        }
        counts
    }

    /// A stop about one file: what the file is, then why the tour stops there.
    fn file_step(&self, title: String, file: usize, why: String) -> TourStep {
        let (used_by, uses) = self.listed_links(file);
        let mut step = self.step_for(
            title,
            format!("{} {why}", self.describe_file(file, used_by, uses)),
            Some(file),
        );
        step.why = why;
        step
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
        let (_, uses) = self.file_links();
        let degree = |links: &BTreeMap<usize, BTreeSet<usize>>, file: usize| {
            links.get(&file).map_or(0, BTreeSet::len)
        };
        let code_files: Vec<usize> = (0..self.nodes.len())
            .filter(|&index| {
                self.nodes[index].kind == NodeKind::File && self.file_of[index] == Some(index)
            })
            .collect();
        let (tests, sources): (Vec<usize>, Vec<usize>) = code_files
            .iter()
            .partition(|&&file| is_test_path(&self.nodes[file].id));
        let programs = self.program_parts();
        let about = self.readmes.get("");
        let summary = self.summary();
        // The paragraph at the end of the tour, built along the way.
        let mut explain: Vec<String> = Vec::new();
        if let Some(about) = about {
            explain.push(first_sentence(about).to_string());
        }
        explain.push(summary.clone());

        let mut steps: Vec<TourStep> = Vec::new();
        let mut visited: HashSet<usize> = HashSet::new();

        // 1. What the project is, in its own words when it has a README.
        steps.push(self.step_for(
            "What this project is".to_string(),
            match about {
                Some(about) => format!("{} {summary}", shorten(about, 420)),
                None => summary.clone(),
            },
            None,
        ));

        // 2. Its parts.
        if !self.parts.is_empty() {
            steps.push(self.step_for("Its parts".to_string(), self.parts_text(&programs), None));
        }

        // 3. Where each program starts: the first two programs that have
        //    a start.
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
        for &(file, part) in &starts {
            visited.insert(file);
            let (title, why) = if starts.len() == 1 {
                (
                    format!("Where it starts: {}", self.nodes[file].name),
                    "A good first file to read, because the rest is reached from here.".to_string(),
                )
            } else {
                (
                    format!(
                        "Where the {} starts: {}",
                        plain_name(part),
                        self.nodes[file].name
                    ),
                    format!(
                        "The {} starts here: the rest of its code is reached from this file.",
                        plain_name(part)
                    ),
                )
            };
            steps.push(self.file_step(title, file, why));
        }
        if !starts.is_empty() {
            let said: Vec<String> = starts
                .iter()
                .enumerate()
                .map(|(at, (file, part))| {
                    let path = &self.nodes[*file].id;
                    if at == 0 {
                        format!("The {} starts in {path}", plain_name(part))
                    } else {
                        format!("the {} in {path}", plain_name(part))
                    }
                })
                .collect();
            explain.push(format!("{}.", said.join(" and ")));
        }

        // 4. What happens when someone uses it.
        if let Some((step, sentence)) = self.story() {
            if let Some(id) = &step.node {
                visited.extend(self.by_id.get(id).copied());
            }
            steps.push(step);
            explain.push(sentence);
        }

        // 5. What most of the code relies on: the three files the most
        //    code uses. A file with nothing in it is left out.
        let listed = self.used_by_counts();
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
                .map(|&file| format!("`{}` (used by {})", self.nodes[file].name, listed[file]))
                .collect();
            let names: Vec<&str> = relied
                .iter()
                .map(|&file| self.nodes[file].name.as_str())
                .collect();
            let why = format!(
                "The files the most code uses: {}. A change in one of them reaches every file that uses it.",
                join_words(&listed)
            );
            let mut step = self.step_for(
                format!(
                    "What most of the code relies on: {}",
                    self.nodes[first].name
                ),
                why.clone(),
                Some(first),
            );
            step.why = why;
            steps.push(step);
            explain.push(format!(
                "Much of the code relies on {}.",
                join_words(&names)
            ));
            visited.extend(relied.iter().copied());
        }

        // 6. How it is checked.
        let biggest_test = tests
            .iter()
            .copied()
            .max_by_key(|&file| (degree(&uses, file), std::cmp::Reverse(file)));
        if let Some(file) = biggest_test {
            let checks = if tests.len() == 1 {
                "1 test file checks".to_string()
            } else {
                format!("{} test files check", tests.len())
            };
            steps.push(self.step_for(
                "How it is checked".to_string(),
                format!(
                    "{checks} the code. A test is code that runs other code and checks the result. `{}` is the one that reaches the most files.",
                    self.nodes[file].name
                ),
                Some(file),
            ));
            explain.push(format!("{checks} it."));
        }

        steps.truncate(MAX_STEPS);
        Tour {
            source: "generated",
            steps,
            explain: explain.join(" ").replace('`', ""),
        }
    }

    /// "Web app, in `src/`: the screens people use in a web browser, made
    /// with React. ... Beside them: Tests (28 files) and Docs (12 files)."
    fn parts_text(&self, programs: &[&Part]) -> String {
        let mut text: Vec<String> = programs
            .iter()
            .map(|part| {
                let line = lower_first(first_sentence(&part.description));
                if part.folder.is_empty() {
                    format!("{}: {line}", part.name)
                } else {
                    format!("{}, in `{}`: {line}", part.name, part.folder)
                }
            })
            .collect();
        let others: Vec<String> = self
            .parts
            .iter()
            .filter(|part| !part.kind.is_program())
            .filter_map(|part| {
                let files = self.files_in_layer(part).len();
                (files > 0).then(|| format!("{} ({})", part.name, count(files, "file")))
            })
            .collect();
        if !others.is_empty() {
            let beside = if programs.len() == 1 { "it" } else { "them" };
            text.push(format!("Beside {beside}: {}.", join_words(&others)));
        }
        text.push("An arrow from one box to another means the first uses the second.".to_string());
        text.join(" ")
    }

    /// The stop that follows what happens when someone uses the project:
    /// from an app's start, through a request, to the server code that
    /// answers it. Without a server: from the start to the file most of
    /// the code uses. Also gives the sentence about it for the end.
    fn story(&self) -> Option<(TourStep, String)> {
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
            return Some(self.request_story(request, answer, &route));
        }
        self.run_story()
    }

    /// "Follow the numbered boxes. `main.tsx` starts the web app and leads
    /// through ... to `scans.ts`. There `createScan` sends a request to the
    /// server, and `create_scan` in `scans.py` answers it."
    fn request_story(&self, request: usize, answer: usize, route: &Route) -> (TourStep, String) {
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
        let way = if start == request_file_name {
            format!("In `{start}`, which starts the {app},")
        } else if between.is_empty() {
            format!("`{start}` starts the {app} and leads to `{request_file_name}`. There")
        } else {
            format!(
                "`{start}` starts the {app} and leads through {} to `{request_file_name}`. There",
                join_words(&shortened(between, 3))
            )
        };
        let text = format!(
            "{way} `{request_name}` sends a request to the {server}, and `{answer_name}` in `{answer_file_name}` answers it. The highlighted dashed line on the map is that request: the two are linked by the web address they share. \"From the start\" below lists every file on the way."
        );
        let mut step = self.step_for(
            format!("From the {app} to the {server}"),
            text,
            Some(answer),
        );
        // The top view shows both programs and the way between them.
        step.view = ROOT_VIEW.to_string();
        let sentence = format!(
            "When someone uses the {app}, {request_name} in {request_file_name} sends a request to the {server}, and {answer_name} in {answer_file_name} answers it."
        );
        (step, sentence)
    }

    /// Without a server: the way from the start to the file most of the
    /// code uses.
    fn run_story(&self) -> Option<(TourStep, String)> {
        let start = *self.entry_files().first()?;
        let listed = self.used_by_counts();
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
            let text = format!(
                "When {program} runs, {first} leads through {} to {last} (used by {}). This is the way most of the work goes. The numbered boxes on the map show it in order.",
                join_words(&between),
                listed[target]
            );
            let step = self.step_for("What happens when it runs".to_string(), text, Some(target));
            let sentence = format!(
                "When {program} runs, {first} leads through {} to {last}.",
                join_words(&between)
            )
            .replace('`', "");
            return Some((step, sentence));
        }
        None
    }

    /// The tour to show: the one an AI worded (`stored`, as JSON) if it
    /// still fits the graph, else the generated one.
    pub fn tour(&self, stored: Option<&str>) -> Tour {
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
        let generated = self.generated_tour();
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
            });
        }
        Ok(checked)
    }
}
