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
use crate::tour::ENTRY_NAMES;
use crate::view::GraphIndex;

/// At most this many files are called a start.
const MAX_ENTRIES: usize = 3;

/// The way from the start of the program to one node.
#[derive(Debug, Clone, Serialize)]
pub struct Route {
    /// `ok`: `steps` leads from a start to the node.
    /// `not_reached`: no start leads to it, so it may be unused.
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

impl GraphIndex {
    /// The files where the program starts, best guess first. Worked out
    /// once per graph.
    pub fn entry_files(&self) -> &[usize] {
        self.entries.get_or_init(|| self.find_entries())
    }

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
        let mut scored: Vec<(usize, usize)> = Vec::new();
        let mut libraries: Vec<(usize, usize)> = Vec::new();
        for file in 0..self.nodes.len() {
            let node = &self.nodes[file];
            // A Rust build script has `main`, but it runs while building,
            // not when the program does.
            if node.kind != NodeKind::File
                || self.file_of[file] != Some(file)
                || self.is_test(file)
                || node.name == "build.rs"
            {
                continue;
            }
            let name = node.name.to_lowercase();
            let stem = name.split('.').next().unwrap_or("");
            let is_bin = node.id.ends_with("src/main.rs") || node.id.contains("src/bin/");
            let main = has_main(file);
            let named = ENTRY_NAMES
                .iter()
                .position(|entry| *entry == stem)
                .map(|at| 100 - at);
            // A start is a binary, has `main`, or has a start's name and is
            // used by no other code.
            if !is_bin && !main && (named.is_none() || used_by_code(file)) {
                continue;
            }
            let score = if is_bin { 300 } else { 0 }
                + if main { 60 } else { 0 }
                + named.unwrap_or(0)
                + uses.get(&file).map_or(0, BTreeSet::len).min(40);
            if stem == "lib" {
                libraries.push((score, file));
            } else {
                scored.push((score, file));
            }
        }
        // A library is where a program starts only when there is no program.
        if scored.is_empty() {
            scored = libraries;
        }
        // Best first; among equals, the file nearest the top of the project.
        scored.sort_by_key(|&(score, file)| {
            (
                std::cmp::Reverse(score),
                self.nodes[file].id.matches('/').count(),
                file,
            )
        });
        scored
            .into_iter()
            .take(MAX_ENTRIES)
            .map(|(_, file)| file)
            .collect()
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
        let Some(mut chain) = self
            .shortest_way(entries, file, &self.call_links())
            .or_else(|| self.shortest_way(entries, file, &self.file_links().1))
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

    /// For every file: the files whose code it runs (calls, or builds on
    /// with `extends` or `implements`).
    fn call_links(&self) -> BTreeMap<usize, BTreeSet<usize>> {
        let mut runs: BTreeMap<usize, BTreeSet<usize>> = BTreeMap::new();
        for (edge, &(src, dst)) in self.edges.iter().zip(&self.edge_ends) {
            if !matches!(
                edge.kind,
                EdgeKind::Calls | EdgeKind::Inherits | EdgeKind::Implements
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
