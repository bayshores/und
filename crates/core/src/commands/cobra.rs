//! The commands of a Go tool made with cobra, put together for one
//! package. Each file records its own command literals and its
//! `AddCommand` calls (`FileFacts::cobra`); here a name that one file
//! uses and another file defines (`rootCmd` of `root.go`) is looked up in
//! the files of the package.
//!
//! Exact only: a name that two files define (one for Linux, one for
//! Windows) is not followed, and the commands it would name are left out
//! and counted.

use std::collections::{BTreeSet, HashMap};

use crate::model::{CliCommand, CobraFacts, CobraRef};

/// A literal: (file, its index in that file's `CobraFacts::literals`).
type Id = (usize, usize);

/// The commands of each file of one package, in the order of `files`,
/// and how many commands each file leaves out.
pub(super) fn join(files: &[&CobraFacts]) -> Vec<(Vec<CliCommand>, u32)> {
    let mut by_name: HashMap<&str, BTreeSet<Id>> = HashMap::new();
    for (file, facts) in files.iter().enumerate() {
        for (number, literal) in facts.literals.iter().enumerate() {
            for name in &literal.names {
                by_name.entry(name).or_default().insert((file, number));
            }
        }
    }
    let literal = |(file, number): Id| files.get(file)?.literals.get(number);
    let resolve = |file: usize, reference: &CobraRef| -> Vec<Id> {
        match reference {
            CobraRef::Here(number) => vec![(file, *number)],
            CobraRef::Name(name) => by_name
                .get(name.as_str())
                .map(|ids| ids.iter().copied().collect())
                .unwrap_or_default(),
            CobraRef::Unknown => Vec::new(),
        }
        .into_iter()
        .filter(|&id| literal(id).is_some())
        .collect()
    };

    // Who is added to whom. `None`: the parent is not known exactly.
    let mut parent: HashMap<Id, Option<Id>> = HashMap::new();
    for (file, facts) in files.iter().enumerate() {
        for add in &facts.adds {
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
    // commands. With none or several, no name can be read.
    let has_children: BTreeSet<Id> = parent.values().flatten().copied().collect();
    let all: Vec<Id> = files
        .iter()
        .enumerate()
        .flat_map(|(file, facts)| (0..facts.literals.len()).map(move |number| (file, number)))
        .collect();
    let roots: Vec<Id> = all
        .iter()
        .copied()
        .filter(|id| !parent.contains_key(id) && has_children.contains(id))
        .collect();
    let root = match roots.as_slice() {
        [only] => Some(*only),
        _ => None,
    };
    let typed = |id: Id| -> Option<String> {
        let mut words = Vec::new();
        let mut current = id;
        for _ in 0..8 {
            if Some(current) == root {
                words.reverse();
                return Some(words.join(" "));
            }
            words.push(literal(current)?.word.clone()?);
            current = (*parent.get(&current)?)?;
        }
        None
    };
    let runs = files.iter().any(|facts| facts.runs);

    let mut found: Vec<(Vec<CliCommand>, u32)> = vec![(Vec::new(), 0); files.len()];
    for id in all {
        if Some(id) == root || has_children.contains(&id) {
            continue;
        }
        // A command that nothing adds, in a package that runs one
        // (`rootCmd.Execute()`) and has no other program command, is the
        // program itself, with no commands.
        if !parent.contains_key(&id) && runs && root.is_none() {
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
    found
}
