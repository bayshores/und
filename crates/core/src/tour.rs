//! A guided tour: a short list of stops that shows a newcomer the project
//! in a sensible order.
//!
//! The tour is worked out from the graph alone, so it costs nothing and
//! is the same after every scan. An AI may replace its wording
//! (`und enrich-apply`), but every stop must still name something that
//! exists in the graph.

use std::collections::{BTreeMap, BTreeSet, HashSet};

use serde::{Deserialize, Serialize};

use crate::lang::is_test_path;
use crate::model::{EdgeKind, NodeKind};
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
}

/// "1 file", "3 files"
fn count(n: usize, one: &str) -> String {
    format!("{n} {one}{}", if n == 1 { "" } else { "s" })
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

    /// The tour worked out from the graph: the whole project, where it
    /// starts, the busiest file of each layer, the most used file, the tests.
    pub fn generated_tour(&self) -> Tour {
        let (used_by, uses) = self.file_links();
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

        let mut steps: Vec<TourStep> = Vec::new();
        let mut visited: HashSet<usize> = HashSet::new();
        // Stop 1: the whole project.
        let mut layer_counts: Vec<(&str, usize)> = self
            .parts
            .iter()
            .map(|layer| {
                let files = (0..self.nodes.len())
                    .filter(|&index| {
                        self.layer_of(index)
                            .is_some_and(|found| found.id == layer.id)
                    })
                    .count();
                (layer.name.as_str(), files)
            })
            .filter(|(_, files)| *files > 0)
            .collect();
        layer_counts.sort_by_key(|a| std::cmp::Reverse(a.1));
        let parts: Vec<String> = layer_counts
            .iter()
            .map(|(name, files)| format!("{name} ({})", count(*files, "file")))
            .collect();
        steps.push(self.step_for(
            "The whole project".to_string(),
            format!(
                "This map shows {} sorted into {}: {}. A part is one program of the project, or the tests, settings or documents beside them. An arrow from one box to another means the first uses the second.",
                count(layer_counts.iter().map(|(_, files)| files).sum(), "file"),
                count(parts.len(), "part"),
                parts.join(", ")
            ),
            None,
        ));

        // Stop 2: where the program starts. The same file the map marks,
        // else the most likely one.
        let marked = self.entry_files().first().copied();
        let entry = marked.or_else(|| {
            sources.iter().copied().max_by_key(|&file| {
                let name = self.nodes[file].name.to_lowercase();
                let stem = name.split('.').next().unwrap_or("");
                let named = ENTRY_NAMES
                    .iter()
                    .position(|entry| *entry == stem)
                    .map_or(0, |at| 100 - at);
                let unused = if degree(&used_by, file) == 0 { 50 } else { 0 };
                // Among equals, the file nearest the top of the project.
                let depth = self.nodes[file].id.matches('/').count();
                (
                    named + unused + degree(&uses, file).min(40),
                    std::cmp::Reverse(depth),
                    std::cmp::Reverse(file),
                )
            })
        });
        if let Some(file) = entry {
            visited.insert(file);
            steps.push(self.file_step(
                format!("Where it starts: {}", self.nodes[file].name),
                file,
                "A good first file to read, because the rest is reached from here.".to_string(),
            ));
        }

        // One stop per layer, top to bottom: its most connected file.
        for layer in &self.parts {
            if layer.id == "test" {
                continue;
            }
            let busiest = sources
                .iter()
                .copied()
                .filter(|&file| {
                    self.layer_of(file)
                        .is_some_and(|found| found.id == layer.id)
                        && !visited.contains(&file)
                })
                .max_by_key(|&file| {
                    (
                        degree(&used_by, file) + degree(&uses, file),
                        std::cmp::Reverse(file),
                    )
                });
            let Some(file) = busiest else { continue };
            if degree(&used_by, file) + degree(&uses, file) == 0 {
                continue;
            }
            visited.insert(file);
            steps.push(self.file_step(
                format!("{}: {}", layer.name, self.nodes[file].name),
                file,
                format!(
                    "It is the most connected file of this layer ({}).",
                    layer.description.to_lowercase()
                ),
            ));
        }

        // The file most others depend on, if it has not come up yet.
        let hub = sources
            .iter()
            .copied()
            .filter(|file| !visited.contains(file))
            .max_by_key(|&file| (degree(&used_by, file), std::cmp::Reverse(file)));
        if let Some(file) = hub.filter(|&file| degree(&used_by, file) >= 2) {
            visited.insert(file);
            steps.push(self.file_step(
                format!("Much used: {}", self.nodes[file].name),
                file,
                "A change here can affect every file that uses it.".to_string(),
            ));
        }

        // Last stop: the tests.
        let biggest_test = tests
            .iter()
            .copied()
            .max_by_key(|&file| (degree(&uses, file), std::cmp::Reverse(file)));
        if let Some(file) = biggest_test {
            steps.push(self.step_for(
                "How it is checked".to_string(),
                format!(
                    "{} the code. A test is code that runs other code and checks the result. `{}` is the one that reaches the most files.",
                    if tests.len() == 1 { "1 test file checks".to_string() } else { format!("{} test files check", tests.len()) },
                    self.nodes[file].name
                ),
                Some(file),
            ));
        }

        steps.truncate(MAX_STEPS);
        Tour {
            source: "generated",
            steps,
        }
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
        if steps.len() >= 2 {
            Tour {
                source: "ai",
                steps,
            }
        } else {
            self.generated_tour()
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
