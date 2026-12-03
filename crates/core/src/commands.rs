//! The commands of a command-line tool, each with the code that runs it.
//!
//! The scan reads the commands out of each file (`extract/commands.rs`)
//! and the store keeps them in the facts of that file, like the requests
//! of a web app. A command's handler may be a function of another file:
//! `handler_id` finds it with the links the scan made, and only when
//! they show it exactly.
//!
//! `find_commands` then follows each handler along exact call links to
//! the library code it uses, and finds two facts about all the commands
//! together: the library function most of them reach, and the one command
//! whose code is in a file not named like it.

mod cobra;

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use anyhow::Result;

use crate::model::{CliCommand, CommandHandler, Confidence, EdgeKind, FileFacts, NodeKind};
use crate::requests::CodePlace;
use crate::resolve::def_ids;
use crate::store::Store;
use crate::view::GraphIndex;

/// The fewest commands that must reach one library function before
/// `Commands::shared` names it.
pub const SHARED_AT_LEAST: usize = 3;

/// One command of a command-line tool and where it leads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Command {
    /// The words typed after the program's name: `scan`, `pin add`.
    pub name: String,
    /// What a person types before this command when its own command tree
    /// states it (`server`, `worker`), `None` otherwise.
    pub program: Option<String>,
    /// The code that runs it. When the scan could not tell which function
    /// that is (a function of a library outside the project), the place
    /// in the tool that names it.
    pub handler: CodePlace,
    /// The first library file the handler's calls lead to: its node
    /// index. `None` when no exact call leads out of the tool.
    pub first_library_file: Option<usize>,
    /// The calls from the handler to the first library function: each
    /// stop with the line of its call to the next, the library function
    /// last with the line it starts on. Empty when
    /// `first_library_file` is `None`.
    pub chain: Vec<CodePlace>,
}

/// A library function that many commands reach.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SharedUse {
    /// Its node index.
    pub function: usize,
    /// The line it starts on.
    pub line: u32,
    /// How many commands reach it.
    pub count: usize,
}

/// The commands of a project and the two facts about them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Commands {
    /// What a person types to run the tool (`gh`), when the code states it.
    pub program: Option<String>,
    /// Sorted by name, then by file and line.
    pub commands: Vec<Command>,
    /// The library function the most commands reach, when at least
    /// `SHARED_AT_LEAST` do. Of several reached by as many, the one
    /// fewest calls away from the handlers.
    pub shared: Option<SharedUse>,
    /// The index (in `commands`) of the one command that leads first to a
    /// library file not named like it, when every other command leads to
    /// one named like it. Needs at least three commands.
    pub odd_one: Option<usize>,
}

/// The commands one source file defines.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FileCommands {
    pub commands: Vec<CliCommand>,
    /// Commands of the file whose name or handler the code does not show
    /// exactly.
    pub left_out: u32,
}

/// The commands each file defines, by path, for the files (path, facts)
/// of a project. Most come straight from the facts of their file. Those
/// of a Go tool made with cobra are put together across its packages
/// first, because a command of one file or package is often added to a
/// command of another.
type FileCommandsWithProgram = (Vec<(CliCommand, Option<String>)>, u32);

pub fn by_file(facts: &[(String, FileFacts)]) -> BTreeMap<String, FileCommands> {
    by_file_with_program(facts)
        .0
        .into_iter()
        .map(|(path, (commands, left_out))| {
            (
                path,
                FileCommands {
                    commands: commands.into_iter().map(|(command, _)| command).collect(),
                    left_out,
                },
            )
        })
        .collect()
}

fn by_file_with_program(
    facts: &[(String, FileFacts)],
) -> (BTreeMap<String, FileCommandsWithProgram>, Option<String>) {
    let mut found: BTreeMap<String, FileCommandsWithProgram> = BTreeMap::new();
    let mut cobra_files: Vec<cobra::CobraFile<'_>> = Vec::new();
    for (path, file_facts) in facts {
        if !file_facts.commands.is_empty() || file_facts.commands_left_out > 0 {
            let entry = found.entry(path.clone()).or_default();
            entry
                .0
                .extend(file_facts.commands.iter().cloned().map(|c| (c, None)));
            entry.1 += file_facts.commands_left_out;
        }
        // Go builds `_test.go` files only into its tests, never into the
        // tool, and their commands are made up for one test.
        if let Some(cobra) = file_facts
            .cobra
            .as_ref()
            .filter(|_| !path.ends_with("_test.go"))
        {
            cobra_files.push(cobra::CobraFile {
                path: path.as_str(),
                package: file_facts.package.as_deref(),
                imports: &file_facts.imports,
                cobra,
            });
        }
    }
    cobra_files.sort_by(|a, b| a.path.cmp(b.path));
    let (joined, program) = cobra::join(&cobra_files);
    for (file, (commands, left_out)) in cobra_files.iter().zip(joined) {
        if commands.is_empty() && left_out == 0 {
            continue;
        }
        let entry = found.entry(file.path.to_string()).or_default();
        entry.0.extend(commands);
        entry.1 += left_out;
    }
    (found, program)
}

/// The commands of the project in `index`, as the scan kept them in
/// `store`. A file whose facts this version cannot read is left out.
pub fn find_commands(index: &GraphIndex, store: &Store) -> Result<Commands> {
    let facts: Vec<(String, FileFacts)> = store
        .cached_files()?
        .into_iter()
        .filter_map(|(path, file)| Some((path, serde_json::from_str(&file.facts_json).ok()?)))
        .collect();
    Ok(commands_from_facts(index, &facts))
}

/// `find_commands` with the facts of each source file as (path, facts).
/// Files that are not in `index` are left out.
pub fn commands_from_facts(index: &GraphIndex, facts: &[(String, FileFacts)]) -> Commands {
    let calls = exact_calls(index);
    let mut commands = Vec::new();
    let mut reached: Vec<BTreeMap<usize, usize>> = Vec::new();
    let (defined, program) = by_file_with_program(facts);
    let mut files: Vec<&(String, FileFacts)> = facts.iter().collect();
    files.sort_by(|a, b| a.0.cmp(&b.0));
    for (path, file_facts) in files {
        let Some(defined) = defined.get(path) else {
            continue;
        };
        let Some(file) = index.node_index(path) else {
            continue;
        };
        let Some(part) = index.part_number_of(file) else {
            continue;
        };
        if !index.parts()[part].kind.is_program() {
            continue;
        }
        let library = library_side(index, part, file);
        for (command, cmd_program) in &defined.0 {
            let Some(handler) = handler_place(index, path, file_facts, command, part) else {
                continue;
            };
            // Code at the top of the file starts from the file.
            let start = match command.handler {
                CommandHandler::Inline { def: None, .. } => Some(handler.file),
                _ => handler.function,
            };
            let walk = start.map(|start| Walk {
                index,
                calls: &calls,
                start,
                first_calls: inline_calls(index, &calls, file_facts, command, start),
                library: &library,
            });
            let (first_library_file, chain) = match walk.as_ref().and_then(Walk::way_out) {
                Some(chain) => (chain.last().map(|stop| stop.file), chain),
                None => (None, Vec::new()),
            };
            reached.push(walk.as_ref().map(Walk::reach).unwrap_or_default());
            commands.push(Command {
                name: command.name.clone(),
                program: cmd_program.clone(),
                handler,
                first_library_file,
                chain,
            });
        }
    }
    // Sort the commands and what each reaches together.
    let mut order: Vec<usize> = (0..commands.len()).collect();
    order.sort_by(|&a, &b| {
        let (a, b) = (&commands[a], &commands[b]);
        a.name
            .cmp(&b.name)
            .then(a.handler.file.cmp(&b.handler.file))
            .then(a.handler.line.cmp(&b.handler.line))
            .then(a.program.cmp(&b.program))
    });
    let commands: Vec<Command> = order.iter().map(|&i| commands[i].clone()).collect();
    let reached: Vec<BTreeMap<usize, usize>> = order.iter().map(|&i| reached[i].clone()).collect();

    let shared = shared_use(index, &reached);
    let odd_one = odd_one(index, &commands);
    Commands {
        program,
        commands,
        shared,
        odd_one,
    }
}

/// The exact calls between functions, from each caller: (callee, line),
/// sorted by line.
fn exact_calls(index: &GraphIndex) -> BTreeMap<usize, Vec<(usize, u32)>> {
    let mut calls: BTreeMap<usize, Vec<(usize, u32)>> = BTreeMap::new();
    for (edge, &(from, to)) in index.edges().iter().zip(index.edge_ends()) {
        if edge.kind == EdgeKind::Calls && edge.confidence == Confidence::Exact && from != to {
            calls
                .entry(from)
                .or_default()
                .push((to, edge.line.unwrap_or(0)));
        }
    }
    for list in calls.values_mut() {
        list.sort_unstable_by_key(|&(to, line)| (line, to));
        list.dedup();
    }
    calls
}

/// The files that count as the library for the commands of `file`, a file
/// of part `part`: the files of the project's other programs and
/// libraries. A project with none uses the tool's own other files.
fn library_side(index: &GraphIndex, part: usize, file: usize) -> BTreeSet<usize> {
    let others: BTreeSet<usize> = index
        .parts()
        .iter()
        .enumerate()
        .filter(|&(number, other)| number != part && other.kind.is_program())
        .flat_map(|(number, _)| index.files_of_part(number).iter().copied())
        .collect();
    if !others.is_empty() {
        return others;
    }
    fn path_of(index: &GraphIndex, node: usize) -> &str {
        index.nodes()[node].path.as_deref().unwrap_or("")
    }
    fn folder_of(path: &str) -> &str {
        path.rsplit_once('/').map_or("", |(folder, _)| folder)
    }
    let file_path = path_of(index, file);
    let go_folder = file_path.ends_with(".go").then(|| folder_of(file_path));
    index
        .files_of_part(part)
        .iter()
        .copied()
        .filter(|&other| {
            if other == file {
                return false;
            }
            if let Some(folder) = go_folder {
                let other_path = path_of(index, other);
                if other_path.ends_with(".go") && folder_of(other_path) == folder {
                    return false;
                }
            }
            true
        })
        .collect()
}

fn start_line(index: &GraphIndex, node: usize) -> u32 {
    index.nodes()[node].start_line.unwrap_or(1)
}

/// Where the code that runs `command` is.
fn handler_place(
    index: &GraphIndex,
    path: &str,
    facts: &FileFacts,
    command: &CliCommand,
    part: usize,
) -> Option<CodePlace> {
    if let Some(node) = handler_id(index, path, facts, command).and_then(|id| index.node_index(&id))
    {
        let is_file = index.nodes()[node].kind == NodeKind::File;
        let file = if is_file { node } else { index.file_of(node)? };
        let line = match command.handler {
            CommandHandler::Inline { first_line, .. } => first_line,
            _ => start_line(index, node),
        };
        return Some(CodePlace {
            part: index.part_number_of(file)?,
            file,
            function: (!is_file).then_some(node),
            line,
        });
    }
    // Not code of this project: the place in the tool that names it.
    let file = index.node_index(path)?;
    let ids = def_ids(path, facts);
    let (function, line) = match &command.handler {
        CommandHandler::Named { in_def, line, .. } => (
            in_def
                .and_then(|def| ids.get(def))
                .and_then(|id| index.node_index(id)),
            *line,
        ),
        CommandHandler::Def(_) | CommandHandler::Inline { .. } => (None, command.line),
    };
    Some(CodePlace {
        part,
        file,
        function,
        line,
    })
}

fn place(index: &GraphIndex, node: usize, line: u32) -> Option<CodePlace> {
    let file = index.file_of(node)?;
    Some(CodePlace {
        part: index.part_number_of(file)?,
        file,
        function: Some(node),
        line,
    })
}

/// For a command run by code written in place (a `match` arm, or a
/// function written right in `.action(..)` or `RunE:`): the calls made on
/// its lines. The graph keeps one call link per pair of functions,
/// with the line of the first call, so the file's own list of calls says
/// which names are called on the arm's lines, and the links say what each
/// name is. `None` for any other handler.
fn inline_calls(
    index: &GraphIndex,
    calls: &BTreeMap<usize, Vec<(usize, u32)>>,
    facts: &FileFacts,
    command: &CliCommand,
    start: usize,
) -> Option<Vec<(usize, u32)>> {
    let CommandHandler::Inline {
        def,
        first_line,
        last_line,
    } = command.handler
    else {
        return None;
    };
    let in_arm = |line: u32| (first_line..=last_line).contains(&line);
    let refs: Vec<&crate::model::Ref> = facts.refs.iter().filter(|r| r.in_def == def).collect();
    let called = calls.get(&start).map_or(&[][..], Vec::as_slice);
    let mut found: Vec<(usize, u32)> = Vec::new();
    for call in refs.iter().filter(|r| in_arm(r.line)) {
        // The same name called outside the arm in another way (`run()` and
        // `explain::run()`) may be another function: left out.
        if refs
            .iter()
            .any(|r| r.name == call.name && !in_arm(r.line) && r.receiver != call.receiver)
        {
            continue;
        }
        let fits: Vec<usize> = called
            .iter()
            .map(|&(to, _)| to)
            .filter(|&to| last_name(&index.nodes()[to].id) == call.name)
            .collect();
        if let [to] = fits.as_slice() {
            if !found.iter().any(|&(other, _)| other == *to) {
                found.push((*to, call.line));
            }
        }
    }
    found.sort_unstable_by_key(|&(to, line)| (line, to));
    Some(found)
}

/// A walk along exact calls from a command's handler.
struct Walk<'a> {
    index: &'a GraphIndex,
    calls: &'a BTreeMap<usize, Vec<(usize, u32)>>,
    start: usize,
    /// For code written in a `match` arm: the calls made on the arm's
    /// lines, in place of all the calls of the function around it.
    first_calls: Option<Vec<(usize, u32)>>,
    library: &'a BTreeSet<usize>,
}

impl Walk<'_> {
    fn in_library(&self, node: usize) -> bool {
        self.index
            .file_of(node)
            .is_some_and(|file| self.library.contains(&file))
    }

    /// A library function: a function or method of a library file. A
    /// struct being built is not where the work happens.
    fn is_library_function(&self, node: usize) -> bool {
        self.in_library(node) && self.index.nodes()[node].kind == NodeKind::Function
    }

    /// The calls `at` makes, as (callee, line), sorted by line.
    fn calls_of(&self, at: usize) -> &[(usize, u32)] {
        match &self.first_calls {
            Some(first) if at == self.start => first,
            _ => self.calls.get(&at).map_or(&[][..], Vec::as_slice),
        }
    }

    /// The fewest exact calls from the handler to a library function,
    /// walking only through code outside the library. Of several as
    /// close, the one whose calls come first by line. `None` when no call
    /// leads there.
    fn way_out(&self) -> Option<Vec<CodePlace>> {
        let index = self.index;
        let mut came_from: BTreeMap<usize, (usize, u32)> = BTreeMap::new();
        let mut seen = BTreeSet::from([self.start]);
        let mut queue = VecDeque::from([self.start]);
        while let Some(at) = queue.pop_front() {
            if self.is_library_function(at) {
                let mut stops = vec![place(index, at, start_line(index, at))?];
                let mut node = at;
                while let Some(&(before, line)) = came_from.get(&node) {
                    stops.push(place(index, before, line)?);
                    node = before;
                }
                stops.reverse();
                return Some(stops);
            }
            if self.in_library(at) {
                continue;
            }
            for &(next, line) in self.calls_of(at) {
                if seen.insert(next) {
                    came_from.insert(next, (at, line));
                    queue.push_back(next);
                }
            }
        }
        None
    }

    /// The library functions the command uses: the ones that code of the
    /// tool, reached from the handler, calls. Each with the fewest calls
    /// it takes from the handler.
    fn reach(&self) -> BTreeMap<usize, usize> {
        let mut distance = BTreeMap::from([(self.start, 0usize)]);
        let mut queue = VecDeque::from([self.start]);
        let mut used = BTreeMap::new();
        while let Some(at) = queue.pop_front() {
            if self.in_library(at) {
                if self.is_library_function(at) {
                    used.insert(at, distance[&at]);
                }
                continue;
            }
            let next_distance = distance[&at] + 1;
            for &(next, _) in self.calls_of(at) {
                if let std::collections::btree_map::Entry::Vacant(entry) = distance.entry(next) {
                    entry.insert(next_distance);
                    queue.push_back(next);
                }
            }
        }
        used
    }
}

/// The library function the most commands reach, when at least
/// `SHARED_AT_LEAST` do.
fn shared_use(index: &GraphIndex, reached: &[BTreeMap<usize, usize>]) -> Option<SharedUse> {
    // function -> (commands that reach it, calls it takes in all).
    let mut tally: BTreeMap<usize, (usize, usize)> = BTreeMap::new();
    for one in reached {
        for (&function, &distance) in one {
            let entry = tally.entry(function).or_default();
            entry.0 += 1;
            entry.1 += distance;
        }
    }
    let (&function, &(count, _)) = tally.iter().min_by(|a, b| {
        let ((&node_a, &(count_a, far_a)), (&node_b, &(count_b, far_b))) = (a, b);
        count_b
            .cmp(&count_a)
            .then(far_a.cmp(&far_b))
            .then(index.nodes()[node_a].id.cmp(&index.nodes()[node_b].id))
    })?;
    (count >= SHARED_AT_LEAST).then(|| SharedUse {
        function,
        line: start_line(index, function),
        count,
    })
}

/// Is the file at `path` named like the command `name`? Its name without
/// the extension (or its folder's, for `mod.rs` and `__init__.py`) is the
/// whole command, its first word or its last word, ignoring case, `-`,
/// `_` and a plural `s`: `scan.rs` for `scan`, `pins.rs` for `pin add`,
/// `enrich.rs` for `enrich-plan`.
pub fn named_like(path: &str, name: &str) -> bool {
    let plain = |text: &str| -> String {
        let flat: String = text
            .chars()
            .filter(|c| c.is_alphanumeric())
            .flat_map(char::to_lowercase)
            .collect();
        match flat.strip_suffix('s') {
            Some(single) if !single.is_empty() => single.to_string(),
            _ => flat,
        }
    };
    let file = plain(module_name(path));
    let words: Vec<&str> = name
        .split([' ', '-', '_'])
        .filter(|w| !w.is_empty())
        .collect();
    let mut choices = vec![plain(name)];
    choices.extend(words.first().map(|w| plain(w)));
    choices.extend(words.last().map(|w| plain(w)));
    !file.is_empty() && choices.contains(&file)
}

/// The one command whose first library file is not named like it, when
/// every other command leads to one that is.
fn odd_one(index: &GraphIndex, commands: &[Command]) -> Option<usize> {
    if commands.len() < 3 {
        return None;
    }
    let mut odd = Vec::new();
    for (number, command) in commands.iter().enumerate() {
        let file = command.first_library_file?;
        let path = index.nodes()[file].path.as_deref()?;
        if !named_like(path, &command.name) {
            odd.push(number);
        }
    }
    match odd.as_slice() {
        [only] => Some(*only),
        _ => None,
    }
}

/// The node id of the code that runs `command`, a command of the file
/// `path` with facts `facts`: `src/indexer.rs#build_index`. `None` when
/// the handler is not code of this project (a library's function), or
/// when the links do not show which function it is.
pub fn handler_id(
    index: &GraphIndex,
    path: &str,
    facts: &FileFacts,
    command: &CliCommand,
) -> Option<String> {
    let ids = def_ids(path, facts);
    let known = |id: &String| index.node_index(id).is_some();
    match &command.handler {
        CommandHandler::Def(def) | CommandHandler::Inline { def: Some(def), .. } => {
            ids.get(*def).filter(|id| known(id)).cloned()
        }
        // Code at the top of the file: the file.
        CommandHandler::Inline { def: None, .. } => Some(path.to_string()).filter(|id| known(id)),
        CommandHandler::Named {
            name,
            qualifier,
            line,
            in_def,
        } => {
            let from = match in_def {
                Some(def) => ids.get(*def)?.clone(),
                None => path.to_string(),
            };
            // A call the scan linked: `run_scan(path)`, `explain::run(..)`.
            let called = one(index
                .edges()
                .iter()
                .filter(|edge| {
                    edge.kind == EdgeKind::Calls
                        && edge.src == from
                        && edge.line == Some(*line)
                        && last_name(&edge.dst) == name
                })
                .map(|edge| edge.dst.clone()));
            if called.is_some() {
                return called;
            }
            // A function handed over by name: `set_defaults(func=scan)`,
            // with `scan` brought in by an import, or `func=handlers.scan`.
            let imported: Vec<&str> = index
                .edges()
                .iter()
                .filter(|edge| edge.kind == EdgeKind::Imports && edge.src == path)
                .map(|edge| edge.dst.as_str())
                .collect();
            let local_name = |local: &str| -> Option<String> {
                facts
                    .imports
                    .iter()
                    .flat_map(|import| &import.names)
                    .find(|n| n.local == local && n.name != "*")
                    .map(|n| n.name.clone())
            };
            match qualifier {
                // Go: a function of the same package, in another file of
                // the same folder.
                None if path.ends_with(".go") && local_name(name).is_none() => {
                    let folder = path.rsplit_once('/').map_or("", |(folder, _)| folder);
                    one(index
                        .nodes()
                        .iter()
                        .filter(|node| {
                            node.kind == NodeKind::Function
                                && node.parent.as_deref().is_some_and(|file| {
                                    file.ends_with(".go")
                                        && file.rsplit_once('/').map_or("", |(f, _)| f) == folder
                                })
                                && node.name == *name
                        })
                        .map(|node| node.id.clone()))
                }
                None => {
                    let real = local_name(name)?;
                    one(imported
                        .iter()
                        .map(|file| format!("{file}#{real}"))
                        .filter(known))
                }
                Some(qualifier) => {
                    let module = local_name(qualifier).unwrap_or_else(|| qualifier.clone());
                    let module = module
                        .rsplit(['.', ':'])
                        .next()
                        .unwrap_or(&module)
                        .to_string();
                    one(imported
                        .iter()
                        .filter(|file| module_name(file) == module)
                        .map(|file| format!("{file}#{name}"))
                        .filter(known))
                }
            }
        }
    }
}

/// The only item, or `None` for none or more than one.
fn one(items: impl Iterator<Item = String>) -> Option<String> {
    let mut items: Vec<String> = items.collect();
    items.sort();
    items.dedup();
    match items.as_slice() {
        [only] => Some(only.clone()),
        _ => None,
    }
}

/// `run` for `src/explain.rs#run` and for `src/cli.py#Cli.run`.
fn last_name(id: &str) -> &str {
    let symbol = id.rsplit_once('#').map_or(id, |(_, symbol)| symbol);
    symbol.rsplit('.').next().unwrap_or(symbol)
}

/// The module a file is: `handlers` for `cli/handlers.py` and for
/// `cli/handlers/__init__.py` or `src/handlers/mod.rs`.
fn module_name(path: &str) -> &str {
    let mut parts = path.rsplit('/');
    let file = parts.next().unwrap_or(path);
    let stem = file.split('.').next().unwrap_or(file);
    if matches!(stem, "__init__" | "mod") {
        parts.next().unwrap_or(stem)
    } else {
        stem
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use std::path::Path;

    use super::*;
    use crate::extract::extract;
    use crate::lang::{classify, FileClass};
    use crate::resolve::{build_graph, ProjectFile};

    pub(crate) fn commands_of(sources: &[(&str, String)]) -> (GraphIndex, Commands) {
        let mut files: Vec<ProjectFile> = sources
            .iter()
            .map(|(path, source)| {
                let class = classify(path).expect("a known extension");
                let facts = match class {
                    FileClass::Code(_, grammar) => Some(extract(grammar, source).unwrap()),
                    _ => None,
                };
                ProjectFile {
                    path: path.to_string(),
                    class,
                    facts,
                    loc: Some(crate::extract::count_lines(source)),
                }
            })
            .collect();
        files.sort_by(|a, b| a.path.cmp(&b.path));
        let facts: Vec<(String, FileFacts)> = files
            .iter()
            .filter_map(|file| Some((file.path.clone(), file.facts.clone()?)))
            .collect();
        let index = GraphIndex::new(build_graph(Path::new("/none"), &files).graph);
        let found = commands_from_facts(&index, &facts);
        assert_eq!(found, commands_from_facts(&index, &facts), "the same twice");
        (index, found)
    }

    /// A click tool in `tool/` and its library in `lib/`. Each command is
    /// (name, library module it calls first, whether it then opens the
    /// map).
    pub(crate) fn tool(commands: &[(&str, &str, bool)]) -> Vec<(&'static str, String)> {
        let mut modules: Vec<&str> = commands.iter().map(|(_, module, _)| *module).collect();
        modules.push("store");
        modules.sort_unstable();
        modules.dedup();
        let mut main = format!("import click\nfrom lib import {}\n\n", modules.join(", "));
        main.push_str("@click.group()\ndef cli():\n    pass\n");
        for (name, module, opens) in commands {
            main.push_str(&format!(
                "\n@cli.command(\"{name}\")\ndef run_{}():\n    {module}.work()\n",
                name.replace('-', "_")
            ));
            if *opens {
                main.push_str("    store.open_map()\n");
            }
        }
        let mut sources = vec![("tool/main.py", main), ("lib/__init__.py", String::new())];
        for module in modules {
            let path: &'static str = Box::leak(format!("lib/{module}.py").into_boxed_str());
            let body = if module == "store" {
                "def open_map():\n    return {}\n".to_string()
            } else {
                "def work():\n    return 1\n".to_string()
            };
            sources.push((path, body));
        }
        sources
    }

    fn first_files(index: &GraphIndex, found: &Commands) -> Vec<String> {
        found
            .commands
            .iter()
            .map(|command| {
                let file = command
                    .first_library_file
                    .map(|file| index.nodes()[file].id.clone())
                    .unwrap_or_default();
                format!("{} {file}", command.name)
            })
            .collect()
    }

    #[test]
    fn both_facts_hold() {
        let (index, found) = commands_of(&tool(&[
            ("scan", "scan", true),
            ("pack", "pack", true),
            ("tour", "tour", true),
            ("diff", "impact", true),
        ]));
        assert_eq!(
            first_files(&index, &found),
            [
                "diff lib/impact.py",
                "pack lib/pack.py",
                "scan lib/scan.py",
                "tour lib/tour.py",
            ]
        );
        let shared = found.shared.expect("all four open the map");
        assert_eq!(index.nodes()[shared.function].id, "lib/store.py#open_map");
        assert_eq!((shared.line, shared.count), (1, 4));
        assert_eq!(
            found.odd_one.map(|n| found.commands[n].name.as_str()),
            Some("diff")
        );
        // The chain: the handler's call on its line, then the library.
        let chain: Vec<String> = found.commands[0]
            .chain
            .iter()
            .map(|stop| format!("{}:{}", index.nodes()[stop.function.unwrap()].id, stop.line))
            .collect();
        assert_eq!(chain, ["tool/main.py#run_diff:25", "lib/impact.py#work:1"]);
    }

    #[test]
    fn a_function_two_commands_reach_is_not_shared() {
        let (_, found) = commands_of(&tool(&[
            ("scan", "scan", true),
            ("pack", "pack", true),
            ("tour", "tour", false),
            ("diff", "impact", false),
        ]));
        assert_eq!(found.shared, None);
        assert!(found.odd_one.is_some());
    }

    #[test]
    fn two_odd_commands_make_no_odd_one() {
        let (_, found) = commands_of(&tool(&[
            ("scan", "scan", true),
            ("pack", "pack", true),
            ("tour", "walk", true),
            ("diff", "impact", true),
        ]));
        assert_eq!(found.odd_one, None);
        assert!(found.shared.is_some());
    }

    #[test]
    fn two_commands_make_no_odd_one() {
        let (_, found) = commands_of(&tool(&[("scan", "scan", false), ("diff", "impact", false)]));
        assert_eq!(found.commands.len(), 2);
        assert_eq!(found.odd_one, None);
    }

    #[test]
    fn a_tool_with_no_library_part_leads_to_its_own_other_files() {
        let main =
            "import click\nfrom tool import helpers\n\n@click.group()\ndef cli():\n    pass\n\n\
                    @cli.command()\ndef clean():\n    helpers.tidy()\n"
                .to_string();
        let (index, found) = commands_of(&[
            ("tool/main.py", main),
            ("tool/__init__.py", String::new()),
            ("tool/helpers.py", "def tidy():\n    return 1\n".to_string()),
        ]);
        assert_eq!(first_files(&index, &found), ["clean tool/helpers.py"]);
    }

    #[test]
    fn files_named_like_a_command() {
        assert!(named_like("lib/scan.py", "scan"));
        assert!(named_like("src/pins.rs", "pin add"));
        assert!(named_like("src/enrich.rs", "enrich-plan"));
        assert!(named_like("src/enrich_plan/mod.rs", "enrich-plan"));
        assert!(!named_like("src/impact.rs", "diff"));
        assert!(!named_like("src/store.rs", "pin add"));
    }

    #[test]
    fn commands_in_scripts_and_tests_are_ignored() {
        let script = "import typer\napp = typer.Typer()\n\n\
                      @app.command()\ndef prepare():\n    pass\n\n\
                      @app.command()\ndef current_version():\n    pass\n\n\
                      @app.command()\ndef release_notes():\n    pass\n"
            .to_string();
        let test_cli = "import click\n\n@click.group()\ndef cli():\n    pass\n\n\
                        @cli.command()\ndef check():\n    pass\n"
            .to_string();
        let (_, found) = commands_of(&[
            ("scripts/prepare_release.py", script),
            ("tests/test_cli.py", test_cli),
            ("backend/app.py", "def run():\n    return 1\n".to_string()),
        ]);
        assert!(found.commands.is_empty());
    }

    #[test]
    fn multi_package_cobra_joins_full_command_paths_and_program_name() {
        let root_go = r#"
package root

import (
	"github.com/spf13/cobra"
	codespaceCmd "example.com/gh/pkg/cmd/codespace"
	repoCmd "example.com/gh/pkg/cmd/repo"
)

func NewCmdRoot() *cobra.Command {
	cmd := &cobra.Command{Use: "gh <command>"}
	cmd.AddCommand(codespaceCmd.NewCmdCodespace())
	cmd.AddCommand(repoCmd.NewCmdRepo())
	return cmd
}
"#;
        let repo_go = r#"
package repo

import (
	"github.com/spf13/cobra"
	"example.com/gh/pkg/cmdutil"
	repoListCmd "example.com/gh/pkg/cmd/repo/list"
)

func NewCmdRepo() *cobra.Command {
	cmd := &cobra.Command{Use: "repo <command>"}
	cmdutil.AddGroup(cmd, "General commands", repoListCmd.NewCmdList())
	return cmd
}
"#;
        let repo_list_go = r#"
package list

import "github.com/spf13/cobra"

func NewCmdList() *cobra.Command {
	return &cobra.Command{
		Use: "list",
		RunE: func(cmd *cobra.Command, args []string) error { return nil },
	}
}
"#;
        let codespace_root_go = r#"
package codespace

import "github.com/spf13/cobra"

func NewCmdCodespace() *cobra.Command {
	root := &cobra.Command{Use: "codespace"}
	root.AddCommand(newListCmd())
	return root
}
"#;
        let codespace_list_go = r#"
package codespace

import "github.com/spf13/cobra"

func newListCmd() *cobra.Command {
	return &cobra.Command{
		Use: "list",
		RunE: func(cmd *cobra.Command, args []string) error { return nil },
	}
}
"#;
        let (_, found) = commands_of(&[
            ("pkg/cmd/root/root.go", root_go.to_string()),
            ("pkg/cmd/repo/repo.go", repo_go.to_string()),
            ("pkg/cmd/repo/list/list.go", repo_list_go.to_string()),
            ("pkg/cmd/codespace/root.go", codespace_root_go.to_string()),
            ("pkg/cmd/codespace/list.go", codespace_list_go.to_string()),
        ]);
        assert_eq!(found.program.as_deref(), Some("gh"));
        let names: Vec<&str> = found.commands.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names, ["codespace list", "repo list"]);
    }

    #[test]
    fn two_cobra_tools_in_one_repo_keep_both_sets_of_commands() {
        let server_equal = r#"
package main

import "github.com/spf13/cobra"

func main() {
	root := &cobra.Command{Use: "server"}
	root.AddCommand(
		&cobra.Command{Use: "serve", Run: func(cmd *cobra.Command, args []string) {}},
		&cobra.Command{Use: "migrate", Run: func(cmd *cobra.Command, args []string) {}},
	)
	_ = root.Execute()
}
"#;
        let worker = r#"
package main

import "github.com/spf13/cobra"

func main() {
	root := &cobra.Command{Use: "worker"}
	root.AddCommand(
		&cobra.Command{Use: "run", Run: func(cmd *cobra.Command, args []string) {}},
		&cobra.Command{Use: "status", Run: func(cmd *cobra.Command, args []string) {}},
	)
	_ = root.Execute()
}
"#;
        let (_, equal) = commands_of(&[
            ("cmd/server/main.go", server_equal.to_string()),
            ("cmd/worker/main.go", worker.to_string()),
        ]);
        assert_eq!(equal.program, None);
        let pairs: Vec<(&str, Option<&str>)> = equal
            .commands
            .iter()
            .map(|c| (c.name.as_str(), c.program.as_deref()))
            .collect();
        assert_eq!(
            pairs,
            [
                ("migrate", Some("server")),
                ("run", Some("worker")),
                ("serve", Some("server")),
                ("status", Some("worker")),
            ]
        );

        let server_larger = r#"
package main

import "github.com/spf13/cobra"

func main() {
	root := &cobra.Command{Use: "server"}
	root.AddCommand(
		&cobra.Command{Use: "serve", Run: func(cmd *cobra.Command, args []string) {}},
		&cobra.Command{Use: "migrate", Run: func(cmd *cobra.Command, args []string) {}},
		&cobra.Command{Use: "seed", Run: func(cmd *cobra.Command, args []string) {}},
	)
	_ = root.Execute()
}
"#;
        let (_, unequal) = commands_of(&[
            ("cmd/server/main.go", server_larger.to_string()),
            ("cmd/worker/main.go", worker.to_string()),
        ]);
        assert_eq!(unequal.program, None);
        let pairs: Vec<(&str, Option<&str>)> = unequal
            .commands
            .iter()
            .map(|c| (c.name.as_str(), c.program.as_deref()))
            .collect();
        assert_eq!(
            pairs,
            [
                ("migrate", Some("server")),
                ("run", Some("worker")),
                ("seed", Some("server")),
                ("serve", Some("server")),
                ("status", Some("worker")),
            ]
        );
    }
}
