//! The commands of a Go tool made with cobra, put together across the
//! files and packages of the tool. Each file records its own command
//! literals and its `AddCommand` / `AddGroup` calls (`FileFacts::cobra`);
//! here a name that one file uses and another file defines (`rootCmd` of
//! `root.go`, or `repoCmd.NewCmdRepo()` from another package) is looked up
//! in that package.
//!
//! Exact only: a name that two files define (one for Linux, one for
//! Windows) is not followed, and the commands it would name are left out
//! and counted.

use std::collections::{BTreeSet, HashMap, HashSet, VecDeque};

use crate::model::{CliCommand, CobraFacts, CobraRef, Import};

/// A literal: (file, its index in that file's `CobraFacts::literals`).
type Id = (usize, usize);
type Pkg<'a> = (&'a str, Option<&'a str>);
type PkgNameMap<'a> = HashMap<(Pkg<'a>, &'a str), BTreeSet<Id>>;

/// One non-test Go file with cobra facts.
pub(super) struct CobraFile<'a> {
    pub path: &'a str,
    pub package: Option<&'a str>,
    pub imports: &'a [Import],
    pub cobra: &'a CobraFacts,
}

fn folder_of(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(folder, _)| folder)
}

/// The commands of each file, in the order of `files`, how many commands
/// each file leaves out, and the root command's `Use` word when one root
/// owns the tree.
pub(super) fn join(files: &[CobraFile<'_>]) -> (Vec<(Vec<CliCommand>, u32)>, Option<String>) {
    let pkg_of = |file: usize| (folder_of(files[file].path), files[file].package);
    let mut by_pkg_name: PkgNameMap<'_> = HashMap::new();
    let mut by_folder_name: HashMap<(&str, &str), BTreeSet<Id>> = HashMap::new();
    let mut known_folders: BTreeSet<&str> = BTreeSet::new();
    let mut folder_packages: HashMap<&str, BTreeSet<&str>> = HashMap::new();
    let mut runs_by_pkg: HashSet<(&str, Option<&str>)> = HashSet::new();

    for (file, info) in files.iter().enumerate() {
        let folder = folder_of(info.path);
        known_folders.insert(folder);
        if let Some(pkg) = info.package {
            folder_packages.entry(folder).or_default().insert(pkg);
        }
        if info.cobra.runs {
            runs_by_pkg.insert((folder, info.package));
        }
        for (number, literal) in info.cobra.literals.iter().enumerate() {
            for name in &literal.names {
                by_pkg_name
                    .entry(((folder, info.package), name.as_str()))
                    .or_default()
                    .insert((file, number));
                by_folder_name
                    .entry((folder, name.as_str()))
                    .or_default()
                    .insert((file, number));
            }
        }
    }

    let import_folder = |source: &str| -> Option<&str> {
        known_folders
            .iter()
            .copied()
            .filter(|folder| {
                !folder.is_empty() && (source == *folder || source.ends_with(&format!("/{folder}")))
            })
            .max_by_key(|folder| folder.len())
    };

    let literal = |(file, number): Id| files.get(file)?.cobra.literals.get(number);
    let resolve = |file: usize, reference: &CobraRef| -> Vec<Id> {
        match reference {
            CobraRef::Here(number) => vec![(file, *number)],
            CobraRef::Name(name) => by_pkg_name
                .get(&(pkg_of(file), name.as_str()))
                .map(|ids| ids.iter().copied().collect())
                .unwrap_or_default(),
            CobraRef::Qualified { qualifier, name } => {
                let mut ids = BTreeSet::new();
                for import in files[file].imports {
                    let Some(target_folder) = import_folder(&import.source) else {
                        continue;
                    };
                    let aliased = import
                        .names
                        .iter()
                        .any(|n| !n.local.is_empty() && n.local == *qualifier);
                    let unaliased = import.names.iter().any(|n| n.local.is_empty())
                        && (import.source.rsplit('/').next() == Some(qualifier.as_str())
                            || folder_packages
                                .get(target_folder)
                                .is_some_and(|pkgs| pkgs.contains(qualifier.as_str())));
                    if aliased || unaliased {
                        if let Some(found) = by_folder_name.get(&(target_folder, name.as_str())) {
                            ids.extend(found.iter().copied());
                        }
                    }
                }
                ids.into_iter().collect()
            }
            CobraRef::Unknown => Vec::new(),
        }
        .into_iter()
        .filter(|&id| literal(id).is_some())
        .collect()
    };

    // Who is added to whom. `None`: the parent is not known exactly.
    let mut parent: HashMap<Id, Option<Id>> = HashMap::new();
    for (file, info) in files.iter().enumerate() {
        for add in &info.cobra.adds {
            let owner = match add.parent.as_ref().map(|p| resolve(file, p)).as_deref() {
                Some([only]) => Some(*only),
                _ => None,
            };
            let children = resolve(file, &add.child);
            // A name of two commands: neither is known to be added here.
            let owner = if children.len() == 1 { owner } else { None };
            for child in children {
                // A second parent for the same command: unknown.
                let entry = parent.entry(child).or_insert(owner);
                if *entry != owner {
                    *entry = None;
                }
            }
        }
    }

    // The program: the one command that is added to no other one and has
    // commands. When several packages each have an unattached root (for
    // example a helper tool beside the main CLI), pick the one whose tree
    // reaches strictly more commands than any other.
    let has_children: BTreeSet<Id> = parent.values().flatten().copied().collect();
    let all: Vec<Id> = files
        .iter()
        .enumerate()
        .flat_map(|(file, info)| (0..info.cobra.literals.len()).map(move |number| (file, number)))
        .collect();
    let roots: Vec<Id> = all
        .iter()
        .copied()
        .filter(|id| !parent.contains_key(id) && has_children.contains(id))
        .collect();
    let pkgs_with_root: HashSet<Pkg<'_>> = roots.iter().map(|&id| pkg_of(id.0)).collect();
    let program_root = match roots.as_slice() {
        [only] => Some(*only),
        many if many.len() > 1 => {
            let distinct_packages = many
                .iter()
                .map(|&(file, _)| pkg_of(file))
                .collect::<BTreeSet<_>>()
                .len()
                == many.len();
            if distinct_packages {
                let mut children_of: HashMap<Id, Vec<Id>> = HashMap::new();
                for (&child, maybe_parent) in &parent {
                    if let Some(p) = maybe_parent {
                        children_of.entry(*p).or_default().push(child);
                    }
                }
                let subtree_size = |start: Id| -> usize {
                    let mut seen = BTreeSet::from([start]);
                    let mut queue = VecDeque::from([start]);
                    while let Some(at) = queue.pop_front() {
                        if let Some(kids) = children_of.get(&at) {
                            for &kid in kids {
                                if seen.insert(kid) {
                                    queue.push_back(kid);
                                }
                            }
                        }
                    }
                    seen.len()
                };
                let mut ranked: Vec<(usize, Id)> =
                    many.iter().map(|&id| (subtree_size(id), id)).collect();
                ranked.sort_by_key(|&(size, id)| (std::cmp::Reverse(size), id));
                (ranked[0].0 > ranked[1].0).then_some(ranked[0].1)
            } else {
                None
            }
        }
        _ => None,
    };
    let typed = |id: Id| -> Option<String> {
        let mut words = Vec::new();
        let mut current = id;
        for _ in 0..8 {
            match parent.get(&current) {
                None => {
                    if words.is_empty() {
                        return None;
                    }
                    words.reverse();
                    return Some(words.join(" "));
                }
                Some(Some(next)) => {
                    words.push(literal(current)?.word.clone()?);
                    current = *next;
                }
                Some(None) => return None,
            }
        }
        None
    };

    let mut found: Vec<(Vec<CliCommand>, u32)> = vec![(Vec::new(), 0); files.len()];
    for id in all {
        if has_children.contains(&id) {
            continue;
        }
        // A command that nothing adds, in a package that runs one
        // (`rootCmd.Execute()`) and has no other program command, is the
        // program itself, with no commands.
        if !parent.contains_key(&id)
            && runs_by_pkg.contains(&pkg_of(id.0))
            && !pkgs_with_root.contains(&pkg_of(id.0))
        {
            continue;
        }
        let Some(this) = literal(id) else {
            continue;
        };
        let (commands, left_out) = &mut found[id.0];
        match (typed(id), &this.handler) {
            (Some(name), Some(handler)) => commands.push(CliCommand {
                name,
                line: this.line,
                handler: handler.clone(),
            }),
            _ => *left_out += 1,
        }
    }
    for (commands, _) in &mut found {
        commands.sort_by(|a, b| a.line.cmp(&b.line).then(a.name.cmp(&b.name)));
    }
    let program = program_root.and_then(|id| literal(id)?.word.clone());
    (found, program)
}
