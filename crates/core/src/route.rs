//! Where the program starts, and the way from there to any file.
//!
//! People who did not write their code ask "what happens, from the start,
//! to get here?" more than anything else. The start is guessed from the
//! graph alone: a file that nothing else uses, with a `main` function or
//! a name like `main` or `index`. The way is the shortest chain of files
//! that use each other, from a start to the file asked about.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use serde::Serialize;

use crate::model::{EdgeKind, NodeKind};
use crate::parts::PartKind;
use crate::tour::ENTRY_NAMES;
use crate::view::GraphIndex;

/// The way from the start of the program to one node.
#[derive(Debug, Clone, Serialize)]
pub struct Route {
    /// `ok`: `steps` leads from a start to the node.
    /// `not_reached`: no start leads to it along links that can be read
    /// from the code. It may be run by hand, used from outside the
    /// project or loaded by name; see `Reach`.
    /// `no_entry`: no start was found in the project.
    /// `test`: the node is a test, which the program itself never runs.
    /// `not_code`: the node is not code, like a document.
    pub reason: &'static str,
    /// From the start to the node, both included. Empty unless `ok`.
    pub steps: Vec<RouteStep>,
}

#[derive(Debug, Clone, Serialize)]
pub struct RouteStep {
    pub id: String,
    pub name: String,
    pub kind: &'static str,
    /// The box of the view asked about that holds this step, if the view
    /// shows it. Several steps can share one box.
    pub box_id: Option<String>,
}

/// How a file is reached, as far as it can be read from the code.
///
/// A project can hold many files that no start leads to: a library has
/// no single start, an example or a script is run by hand, and a
/// framework loads much of its code by name while it runs, which leaves
/// no link in the code. That says nothing about whether a file is used.
/// So such a file is not called "not reached"; it is sorted by what the
/// code does say about it. The order here is the order of the bands on
/// the Stack.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Reach {
    /// A start of the program leads to the file in this many steps. A
    /// start itself is 0 steps.
    Steps(usize),
    /// No start leads to it, and no code of the project uses it, but it
    /// uses other files or a test uses it. It is a way into the code of
    /// its own: an example, a script, a module that code outside the
    /// project uses, or a file that is loaded by name.
    OtherWayIn,
    /// Code of the project uses it, but no start leads to that code: it
    /// lies behind another way in.
    FurtherIn,
    /// No link to the file and none from it was read.
    NoLinks,
}

impl Reach {
    /// `true` when a start of the program leads to the file.
    pub fn from_start(self) -> bool {
        matches!(self, Reach::Steps(_))
    }

    /// The name of its band on the Stack.
    pub fn label(self) -> String {
        match self {
            Reach::Steps(0) => "Start".to_string(),
            Reach::Steps(1) => "1 step".to_string(),
            Reach::Steps(count) => format!("{count} steps"),
            Reach::OtherWayIn => "Other way in".to_string(),
            Reach::FurtherIn => "Further in".to_string(),
            Reach::NoLinks => "No links found".to_string(),
        }
    }
}

impl GraphIndex {
    /// How each file of the project is reached. Tests are left out.
    pub fn reach(&self) -> BTreeMap<usize, Reach> {
        let steps = self.steps_from_start();
        let (used_by, uses) = self.file_links();
        let mut reach = BTreeMap::new();
        for file in 0..self.nodes.len() {
            if self.nodes[file].kind != NodeKind::File
                || self.file_of[file] != Some(file)
                || self.is_test(file)
            {
                continue;
            }
            let how = match steps.get(&file) {
                Some(&count) => Reach::Steps(count),
                None => {
                    let users = used_by.get(&file);
                    let by_code =
                        users.is_some_and(|all| all.iter().any(|&user| !self.is_test(user)));
                    let by_a_test = users.is_some_and(|all| !all.is_empty());
                    let uses_some = uses.get(&file).is_some_and(|all| !all.is_empty());
                    if by_code {
                        Reach::FurtherIn
                    } else if uses_some || by_a_test {
                        Reach::OtherWayIn
                    } else {
                        Reach::NoLinks
                    }
                }
            };
            reach.insert(file, how);
        }
        reach
    }

    /// The files where the program starts, best guess first. Worked out
    /// once per graph.
    pub fn entry_files(&self) -> &[usize] {
        self.entries.get_or_init(|| self.find_entries())
    }

    /// The starts of each program of the project (see `parts.rs`), the
    /// programs first, then the examples, developer tools and scripts.
    ///
    /// A start is a Rust binary, has a `main` function, says it is an
    /// entry point in its top comment, or has a start's name (`main`,
    /// `index`, `app`...) and is used by no other code. A program with no
    /// such file starts in the file with a start's name nearest its top,
    /// even when other code uses it, like a server's `main.py` that its
    /// deployment script imports.
    fn find_entries(&self) -> Vec<usize> {
        let (used_by, uses) = self.file_links();
        let used_by_code = |file: usize| {
            used_by
                .get(&file)
                .is_some_and(|users| users.iter().any(|&user| !self.is_test(user)))
        };
        let has_main = |file: usize| {
            self.children[file].iter().any(|&child| {
                self.nodes[child].name == "main" && self.nodes[child].kind == NodeKind::Function
            })
        };
        // A start by the rules of the language, not by a guess from a
        // name: Cargo builds a program from `src/main.rs` and from each
        // file in `src/bin/`, and `python -m package` runs the package's
        // `__main__.py`.
        let by_rule = |file: usize| {
            let node = &self.nodes[file];
            node.id.ends_with("src/main.rs")
                || node.id.contains("src/bin/")
                || node.name.eq_ignore_ascii_case("__main__.py")
        };
        // Part number -> (strong, score, file) of its candidates.
        let mut candidates: BTreeMap<usize, Vec<(bool, usize, usize)>> = BTreeMap::new();
        for file in 0..self.nodes.len() {
            let node = &self.nodes[file];
            // A Rust build script has `main`, but it runs while building,
            // not when the program does. A web page, a style sheet or a
            // shell script is not where the program's code starts.
            let read = matches!(
                node.subkind.as_deref(),
                Some("typescript" | "javascript" | "python" | "rust" | "go")
            );
            if node.kind != NodeKind::File
                || !read
                || self.file_of[file] != Some(file)
                || self.is_test(file)
                || node.name == "build.rs"
            {
                continue;
            }
            let Some(part) = self.part_number_of(file) else {
                continue;
            };
            let name = node.name.to_lowercase();
            let stem = name.split('.').next().unwrap_or("");
            let is_bin = by_rule(file);
            let main = has_main(file);
            let says_so = node.doc.as_deref().is_some_and(|doc| {
                let doc = doc.to_lowercase();
                doc.contains("entrypoint") || doc.contains("entry point")
            });
            let named = ENTRY_NAMES
                .iter()
                .position(|entry| *entry == stem)
                .map(|at| 100 - at);
            // `lib.rs` is where a library starts, never a program: it
            // counts only in a part that is a library.
            let library_root = stem == "lib" && !is_bin && !main && !says_so;
            if library_root && self.parts[part].kind != PartKind::Library {
                continue;
            }
            let strong = is_bin || main || says_so || (named.is_some() && !used_by_code(file));
            // A library's `lib.rs` is used by the programs, so it is not
            // where any of them starts.
            if !strong && (named.is_none() || stem == "lib") {
                continue;
            }
            let depth = node.id.matches('/').count();
            let score = if is_bin { 300 } else { 0 }
                + if main { 60 } else { 0 }
                + if says_so { 40 } else { 0 }
                + named.unwrap_or(0)
                + uses.get(&file).map_or(0, BTreeSet::len).min(40)
                + 20usize.saturating_sub(depth * 4);
            candidates
                .entry(part)
                .or_default()
                .push((strong, score, file));
        }

        let mut programs = Vec::new();
        let mut extras = Vec::new();
        let mut libraries = Vec::new();
        for (part, mut found) in candidates {
            let kind = self.parts[part].kind;
            // Strong ones first, then the best score; among equals, the
            // file nearest the top of the project.
            found.sort_by_key(|&(strong, score, file)| {
                (
                    std::cmp::Reverse(strong),
                    std::cmp::Reverse(score),
                    self.nodes[file].id.matches('/').count(),
                    file,
                )
            });
            // A program can start in two ways, like a server's web
            // address (`main.py`) and its background worker. The file with
            // a start's name comes first.
            let named = |file: usize| {
                let name = self.nodes[file].name.to_lowercase();
                let stem = name.split('.').next().unwrap_or("").to_string();
                ENTRY_NAMES.contains(&stem.as_str())
            };
            let mut picked: Vec<usize> = found.iter().take(1).map(|&(_, _, file)| file).collect();
            if let (Some(&first), Some(&(strong, _, second))) = (picked.first(), found.get(1)) {
                // `App.tsx` used by `main.tsx` is not a second start.
                let reached = uses.get(&first).is_some_and(|used| used.contains(&second));
                if !reached && (strong || (!named(first) && named(second))) {
                    picked.push(second);
                }
            }
            // A start by the rules of the language comes before one that
            // only has a start's name.
            picked.sort_by_key(|&file| {
                let name = self.nodes[file].name.to_lowercase();
                let stem = name.split('.').next().unwrap_or("").to_string();
                (
                    !by_rule(file),
                    ENTRY_NAMES
                        .iter()
                        .position(|entry| *entry == stem)
                        .unwrap_or(ENTRY_NAMES.len()),
                )
            });
            match kind {
                PartKind::Library => libraries.extend(picked),
                // A script is run by hand, so it is a start of its own.
                PartKind::Extras | PartKind::Scripts => extras.extend(picked),
                PartKind::Tests | PartKind::Settings | PartKind::Docs => {}
                _ => programs.extend(picked),
            }
        }
        // A library is where the code starts only when there is no program.
        if programs.is_empty() {
            programs = libraries;
        }
        programs.extend(extras);
        programs
    }

    /// The way from the start of the program to the node `to`, with the
    /// boxes of view `view_id` it passes. `None` when no node has that id.
    pub fn route(&self, to: &str, view_id: &str) -> Option<Route> {
        let &target = self.by_id.get(to)?;
        let none = |reason| {
            Some(Route {
                reason,
                steps: Vec::new(),
            })
        };
        if self.is_test(target) {
            return none("test");
        }
        let Some(file) = self.file_of[target] else {
            return none("not_code");
        };
        if self.nodes[file].kind != NodeKind::File {
            return none("not_code");
        }
        let entries = self.entry_files();
        if entries.is_empty() {
            return none("no_entry");
        }

        // First along calls, which say what runs. A Rust `main.rs` declares
        // every module with `mod`, which reads as an import of each, so a
        // way along imports alone would always be one step long. Imports
        // are used only when calls do not lead there.
        //
        // The way from a program's start comes first: from the web app,
        // not from a developer's test page that reaches the same file.
        let programs: Vec<usize> = entries
            .iter()
            .copied()
            .filter(|&entry| {
                self.layer_of(entry)
                    .is_some_and(|part| part.kind.is_program())
            })
            .collect();
        let (calls, imports) = (self.call_links(), self.file_links().1);
        let Some(mut chain) = [programs.as_slice(), entries]
            .into_iter()
            .filter(|starts| !starts.is_empty())
            .find_map(|starts| {
                self.shortest_way(starts, file, &calls)
                    .or_else(|| self.shortest_way(starts, file, &imports))
            })
        else {
            return none("not_reached");
        };
        // Inside the file, down to the function or class asked about.
        let mut inside = Vec::new();
        let mut current = target;
        while current != file {
            inside.push(current);
            current = *self.by_id.get(self.nodes[current].parent.as_ref()?)?;
        }
        chain.extend(inside.into_iter().rev());

        let boxes = self.boxes_of(view_id, &chain);
        let steps = chain
            .iter()
            .zip(boxes)
            .map(|(&node, box_id)| RouteStep {
                id: self.nodes[node].id.clone(),
                name: self.nodes[node].name.clone(),
                kind: self.nodes[node].kind.as_str(),
                box_id,
            })
            .collect();
        Some(Route {
            reason: "ok",
            steps,
        })
    }

    /// For every file the program reaches: how many steps it is from the
    /// start. A start file is 0 steps.
    ///
    /// The number is the length of the way `route` shows for the file, so
    /// the two never disagree: along calls where calls lead there, along
    /// imports where they do not, from a program's start before any other
    /// start. Tests, and files that no start leads to, are left out.
    pub fn steps_from_start(&self) -> BTreeMap<usize, usize> {
        let entries = self.entry_files();
        let programs: Vec<usize> = entries
            .iter()
            .copied()
            .filter(|&entry| {
                self.layer_of(entry)
                    .is_some_and(|part| part.kind.is_program())
            })
            .collect();
        let (calls, imports) = (self.call_links(), self.file_links().1);
        let mut steps = BTreeMap::new();
        for starts in [programs.as_slice(), entries] {
            for links in [&calls, &imports] {
                for (file, distance) in self.distances(starts, links) {
                    steps.entry(file).or_insert(distance);
                }
            }
        }
        steps
    }

    /// The fewest links from any of `starts` to every file they lead to,
    /// without passing tests. Breadth first from every start at once.
    fn distances(
        &self,
        starts: &[usize],
        links: &BTreeMap<usize, BTreeSet<usize>>,
    ) -> BTreeMap<usize, usize> {
        let mut distance: BTreeMap<usize, usize> = BTreeMap::new();
        let mut queue: VecDeque<usize> = VecDeque::new();
        for &start in starts {
            if distance.insert(start, 0).is_none() {
                queue.push_back(start);
            }
        }
        while let Some(current) = queue.pop_front() {
            let further = distance[&current] + 1;
            for &next in links.get(&current).into_iter().flatten() {
                if !self.is_test(next) && !distance.contains_key(&next) {
                    distance.insert(next, further);
                    queue.push_back(next);
                }
            }
        }
        distance
    }

    /// For every file: the files whose code it runs (calls, or builds on
    /// with `extends` or `implements`).
    fn call_links(&self) -> BTreeMap<usize, BTreeSet<usize>> {
        let mut runs: BTreeMap<usize, BTreeSet<usize>> = BTreeMap::new();
        for (edge, &(src, dst)) in self.edges.iter().zip(&self.edge_ends) {
            if !matches!(
                edge.kind,
                EdgeKind::Calls
                    | EdgeKind::Renders
                    | EdgeKind::Inherits
                    | EdgeKind::Implements
                    | EdgeKind::Requests
            ) {
                continue;
            }
            if let (Some(from), Some(to)) = (self.file_of[src], self.file_of[dst]) {
                if from != to {
                    runs.entry(from).or_default().insert(to);
                }
            }
        }
        runs
    }

    /// One of the shortest chains of files from any of `starts` to `goal`
    /// along `links`, without passing tests. Breadth first from every
    /// start at once, neighbors in a fixed order.
    fn shortest_way(
        &self,
        starts: &[usize],
        goal: usize,
        links: &BTreeMap<usize, BTreeSet<usize>>,
    ) -> Option<Vec<usize>> {
        let mut came_from: BTreeMap<usize, Option<usize>> = BTreeMap::new();
        let mut queue: VecDeque<usize> = VecDeque::new();
        for &start in starts {
            came_from.insert(start, None);
            queue.push_back(start);
        }
        while let Some(current) = queue.pop_front() {
            if current == goal {
                break;
            }
            for &next in links.get(&current).into_iter().flatten() {
                if !self.is_test(next) && !came_from.contains_key(&next) {
                    came_from.insert(next, Some(current));
                    queue.push_back(next);
                }
            }
        }
        came_from.get(&goal)?;
        let mut chain = vec![goal];
        while let Some(&Some(before)) = came_from.get(chain.last()?) {
            chain.push(before);
        }
        chain.reverse();
        Some(chain)
    }
}
