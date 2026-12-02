//! `und screenshot`: add a screenshot of your app to the map, list them
//! and take one away. The intake itself, with every check, is
//! `und_core::screens`. und never takes a screenshot: it is given one.

use std::fmt::Write as _;
use std::path::Path;

use anyhow::{bail, Result};
use und_core::model::NodeKind;
use und_core::screens::{self, Screen, Shelf, Source};
use und_core::store::Store;

use crate::answers::rescan;
use crate::explain::shown;
use crate::trail::{ago, now_ms};

/// `und screenshot add`.
pub fn add(image: &Path, at: &str, path: &Path) -> Result<String> {
    let shelf = Shelf::person()?;
    let store = map_of(path)?;
    let function = function_id(&store, at)?;
    let screen = screens::add(&store, &shelf, image, &function, Source::Person, None)?;
    Ok(format!(
        "und added the screenshot as number {} for {}. `und screenshot list` shows all of them\n",
        screen.id,
        shown(&screen.function)
    ))
}

/// `und screenshot list`.
pub fn list(path: &Path) -> Result<String> {
    let shelf = Shelf::person()?;
    let store = map_of(path)?;
    let listed = screens::list(&store, &shelf)?;
    list_text(&listed, &store, now_ms())
}

/// `und screenshot remove`.
pub fn remove(id: i64, path: &Path) -> Result<String> {
    let shelf = Shelf::person()?;
    let store = map_of(path)?;
    if screens::remove(&store, &shelf, id)? {
        Ok(format!("und took screenshot {id} away\n"))
    } else {
        bail!("this map has no screenshot {id}. `und screenshot list` shows their numbers")
    }
}

/// The person's own map of the project in `path`, scanned so that the
/// files' hashes are those of now.
pub fn map_of(path: &Path) -> Result<Store> {
    let root = crate::mcp::project_root(path)?;
    let report = rescan(&root, None)?;
    let store = Store::open(&report.db_path)?;
    if !store.is_mine() {
        return Err(und_core::trust::NotYours.into());
    }
    Ok(store)
}

/// Who added a screenshot, in words.
fn who(screen: &Screen) -> String {
    match (screen.source, &screen.label) {
        (Source::Person, _) => "you".to_string(),
        (Source::Agent, Some(label)) => shown(label),
        (Source::Agent, None) => "an agent".to_string(),
        (Source::Project, _) => "a file of the project".to_string(),
    }
}

fn list_text(listed: &[Screen], store: &Store, now: i64) -> Result<String> {
    let mut out = String::new();
    if listed.is_empty() {
        writeln!(
            out,
            "this project has no screenshots yet. add one with `und screenshot add <image> --at <function>`"
        )?;
        return Ok(out);
    }
    let hashes = store.file_hashes()?;
    for screen in listed {
        let changed = if screen.is_out_of_date(&hashes) {
            ", and its code changed since"
        } else {
            ""
        };
        writeln!(
            out,
            "{}  {}  added by {} {}{changed}",
            screen.id,
            shown(&screen.function),
            who(screen),
            ago(screen.added_at, now)
        )?;
    }
    if let Some(folder) = listed[0].image.parent() {
        writeln!(
            out,
            "\nthe images are in {}. they never leave your computer",
            shown(&folder.display().to_string())
        )?;
    }
    Ok(out)
}

/// The id of the function or class `given` names: a full id, a name,
/// or the place `und query def` prints (`src/api.ts:5-9`). A name that
/// fits none, or more than one, is refused with the nearest real names.
pub fn function_id(store: &Store, given: &str) -> Result<String> {
    let given = given.trim();
    let graph = store.load_graph()?;
    let functions: Vec<_> = graph
        .nodes
        .iter()
        .filter(|node| matches!(node.kind, NodeKind::Function | NodeKind::Class))
        .collect();
    if let Some(node) = functions.iter().find(|node| node.id == given) {
        return Ok(node.id.clone());
    }
    let place = given.rsplit_once(':').and_then(|(path, lines)| {
        let (start, end) = lines.split_once('-')?;
        Some((path, start.parse::<u32>().ok()?, end.parse::<u32>().ok()?))
    });
    let fitting: Vec<_> = functions
        .iter()
        .filter(|node| {
            node.name == given
                || node.id.ends_with(&format!("#{given}"))
                || node.id.ends_with(&format!(".{given}"))
                || place.is_some_and(|(path, start, end)| {
                    node.path.as_deref() == Some(path)
                        && node.start_line == Some(start)
                        && node.end_line == Some(end)
                })
        })
        .collect();
    match fitting.as_slice() {
        [one] => Ok(one.id.clone()),
        [] => {
            let mut near: Vec<_> = functions
                .iter()
                .map(|node| {
                    let name = distance(&given.to_lowercase(), &node.name.to_lowercase());
                    let id = distance(&given.to_lowercase(), &node.id.to_lowercase());
                    (name.min(id), &node.id)
                })
                .collect();
            near.sort();
            near.dedup_by(|a, b| a.1 == b.1);
            let near: Vec<String> = near
                .iter()
                .take(3)
                .map(|(_, id)| format!("`{}`", shown(id)))
                .collect();
            if near.is_empty() {
                bail!("the map of this project has no functions yet, so und cannot add a screenshot. run `und scan` first")
            }
            bail!(
                "nothing on the map is called `{}`. the nearest names are {}. `und query def <name>` shows the full name of one",
                shown(given),
                or_list(&near)
            )
        }
        many => {
            let ids: Vec<String> = many
                .iter()
                .take(5)
                .map(|node| format!("`{}`", shown(&node.id)))
                .collect();
            bail!(
                "{} functions on the map are called `{}`. add the screenshot again with the full name of one, {}",
                many.len(),
                shown(given),
                or_list(&ids)
            )
        }
    }
}

/// "a", "a or b", "a, b or c".
fn or_list(items: &[String]) -> String {
    match items {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} or {last}", rest.join(", ")),
    }
}

/// The number of single-character changes that turn `a` into `b`
/// (Levenshtein distance).
fn distance(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.chars().enumerate() {
        let mut previous = row[0];
        row[0] = i + 1;
        for (j, cb) in b.iter().enumerate() {
            let here = row[j + 1];
            row[j + 1] = if ca == *cb {
                previous
            } else {
                1 + previous.min(row[j]).min(row[j + 1])
            };
            previous = here;
        }
    }
    row[b.len()]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn distance_counts_changes() {
        assert_eq!(distance("createscan", "createscan"), 0);
        assert_eq!(distance("creatscan", "createscan"), 1);
        assert_eq!(distance("", "abc"), 3);
        assert_eq!(distance("kitten", "sitting"), 3);
    }

    #[test]
    fn or_list_reads_as_words() {
        let items = |list: &[&str]| list.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(or_list(&items(&["a"])), "a");
        assert_eq!(or_list(&items(&["a", "b"])), "a or b");
        assert_eq!(or_list(&items(&["a", "b", "c"])), "a, b or c");
    }
}
