//! The commands of a command-line tool, each with the code that runs it.
//!
//! The scan reads the commands out of each file (`extract/commands.rs`)
//! and the store keeps them in the facts of that file, like the requests
//! of a web app. A command's handler may be a function of another file:
//! `handler_id` finds it with the links the scan made, and only when
//! they show it exactly.

use crate::model::{CliCommand, CommandHandler, EdgeKind, FileFacts};
use crate::resolve::def_ids;
use crate::view::GraphIndex;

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
        CommandHandler::Def(def) => ids.get(*def).filter(|id| known(id)).cloned(),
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
