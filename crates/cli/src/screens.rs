//! `und screenshot`: add a screenshot of your app to the map, list them
//! and take one away. The intake itself, with every check, is
//! `und_core::screens`. und never takes a screenshot: it is given one.

use std::fmt::Write as _;
use std::path::Path;

use anyhow::{bail, Result};
use und_core::model::NodeKind;
use und_core::screens::{self, Screen, Shelf, Source};
use und_core::store::Store;

use crate::answers::{note_cached_map, rescan};
use crate::explain::shown;
use crate::trail::{ago, now_ms};

/// `und screenshot add`.
pub fn add(image: &Path, at: &str, path: &Path) -> Result<String> {
    let shelf = Shelf::person()?;
    let store = map_of(path)?;
    let function = function_id(&store, at)?;
    let screen = screens::add(&store, &shelf, image, &function, Source::Person, None)?;
    Ok(format!(
        "Added the screenshot as number {} for {}. `und screenshot list` shows all of them.\n",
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
        Ok(format!("Removed screenshot {id}.\n"))
    } else {
        bail!("this map has no screenshot {id}. `und screenshot list` shows their numbers.")
    }
}

/// After `und scan`, at most once a day: deletes the stored screenshots
/// of maps und replaced (`und_core::screen_sweep`), and says so. A sweep
/// that fails says why and never fails the scan.
pub fn sweep_after_scan() {
    let Ok(shelf) = Shelf::person() else {
        return;
    };
    let now = now_ms();
    if let Some(swept) = und_core::screen_sweep::sweep_if_due(&shelf, now) {
        let text = swept.text(now);
        if !text.is_empty() {
            print!("\n{text}");
        }
    }
}

/// The person's own map of the project in `path`, scanned so that the
/// files' hashes are those of now.
pub fn map_of(path: &Path) -> Result<Store> {
    let root = crate::mcp::project_root(path)?;
    let report = rescan(&root, None)?;
    let store = Store::open(&report.db_path)?;
    note_cached_map(&store);
    if !store.is_mine() {
        return Err(store.refusal());
    }
    Ok(store)
}

/// Who added a screenshot, in words. An agent's label is its own name
/// for itself, so it is shown as a name of an agent and nothing more.
fn who(screen: &Screen) -> String {
    match (screen.source, &screen.label) {
        (Source::Person, _) => "you".to_string(),
        // Always "the agent ...": a label can never read as the person.
        (Source::Agent, Some(label)) => format!("the agent `{}`", shown(label)),
        (Source::Agent, None) => "an agent".to_string(),
        (Source::Project, _) => "a file of the project".to_string(),
        (Source::NotebookOutput, _) => "a notebook output".to_string(),
    }
}

fn list_text(listed: &[Screen], store: &Store, now: i64) -> Result<String> {
    let mut out = String::new();
    if listed.is_empty() {
        writeln!(
            out,
            "This project has no screenshots yet. Add one with `und screenshot add <image> --at <function>`."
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
        let kind_tag = if screen.kind == und_core::screens::ArtifactKind::UiScreen {
            String::new()
        } else {
            format!("[{}]  ", screen.kind.as_str())
        };
        let cap = screen
            .display_caption()
            .map(|c| format!("  \"{}\"", shown(c)))
            .unwrap_or_default();
        writeln!(
            out,
            "{}  {}{}{}  added by {} {}{changed}",
            screen.id,
            kind_tag,
            shown(&screen.function),
            cap,
            who(screen),
            ago(screen.added_at, now)
        )?;
    }
    if let Some(folder) = listed
        .iter()
        .find(|s| !s.image.as_os_str().is_empty())
        .and_then(|s| s.image.parent())
    {
        writeln!(
            out,
            "\nThe images are in {}. They never leave your computer.",
            shown(&folder.display().to_string())
        )?;
    }
    Ok(out)
}

/// Resolves any attachable node target (`Function`, `Class`, `NotebookSection`,
/// `File`, `Dataset`, `Document`, `Config`, `Data`) by full id, name, or
/// `path:start-end`.
pub fn target_id(store: &Store, given: &str) -> Result<String> {
    function_id(store, given)
}

/// The id of the node `given` names: a full id, a name, or the place
/// `und query def` prints (`src/api.ts:5-9`). Accepts functions, classes,
/// notebook sections, files, and datasets. A name that fits none, or more
/// than one, is refused with the nearest real names.
pub fn function_id(store: &Store, given: &str) -> Result<String> {
    let given = given.trim();
    if given.chars().count() > FUNCTION_LIMIT {
        bail!(
            "that name is longer than {FUNCTION_LIMIT} characters, so it cannot be a node on the map, and und did not add the visual. Give the name as `und query def` prints it."
        )
    }
    let normalized = given.strip_prefix("./").unwrap_or(given);
    let graph = store.load_graph()?;
    let targets: Vec<_> = graph
        .nodes
        .iter()
        .filter(|node| node.kind != NodeKind::Module)
        .collect();
    if let Some(node) = targets
        .iter()
        .find(|node| node.id == given || node.id == normalized)
    {
        return Ok(node.id.clone());
    }
    let place = given.rsplit_once(':').and_then(|(path, lines)| {
        let (start, end) = lines.split_once('-')?;
        Some((path, start.parse::<u32>().ok()?, end.parse::<u32>().ok()?))
    });
    let primary: Vec<_> = targets
        .iter()
        .copied()
        .filter(|node| matches!(node.kind, NodeKind::Function | NodeKind::Class))
        .collect();
    let matches_node = |node: &&und_core::model::Node| {
        node.name == given
            || node.id.ends_with(&format!("#{given}"))
            || node.id.ends_with(&format!(".{given}"))
            || place.is_some_and(|(path, start, end)| {
                node.path.as_deref() == Some(path)
                    && node.start_line == Some(start)
                    && node.end_line == Some(end)
            })
    };
    let fitting: Vec<_> = primary.iter().copied().filter(matches_node).collect();
    let fitting = if fitting.is_empty() {
        targets
            .iter()
            .copied()
            .filter(|node| {
                let is_file_like = matches!(
                    node.kind,
                    NodeKind::File | NodeKind::Document | NodeKind::Config
                );
                node.name == given
                    || (is_file_like
                        && (node.path.as_deref() == Some(normalized)
                            || node.id.ends_with(&format!("/{normalized}"))))
            })
            .collect()
    } else {
        fitting
    };
    match fitting.as_slice() {
        [one] => Ok(one.id.clone()),
        [] => {
            let near: Vec<String> = nearest(
                given,
                targets
                    .iter()
                    .map(|node| (node.name.as_str(), node.id.as_str())),
                3,
            )
            .iter()
            .map(|id| format!("`{}`", shown(id)))
            .collect();
            if near.is_empty() {
                bail!("the map of this project has no items yet, so und cannot add a visual. Run `und scan` first.")
            }
            bail!(
                "nothing on the map is called `{}`. The nearest names are {}. `und query def <name>` shows the full name of one.",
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
                "{} items on the map are called `{}`. Add the visual again with the full name of one: {}.",
                many.len(),
                shown(given),
                or_list(&ids)
            )
        }
    }
}

/// The longest function name or id `function_id` takes.
pub const FUNCTION_LIMIT: usize = 300;

/// The ids of the `count` candidates (name, id) nearest to `given`, by
/// the smaller distance of their name or id, nearest first. A candidate
/// whose length, or whose count of letters, differs from `given` by at
/// least the distance of the last one kept is skipped without measuring:
/// it cannot come nearer.
fn nearest<'a>(
    given: &str,
    candidates: impl Iterator<Item = (&'a str, &'a str)>,
    count: usize,
) -> Vec<&'a str> {
    let given: Vec<char> = given.to_lowercase().chars().collect();
    let given_letters = letters(&given);
    let mut kept: Vec<(usize, &str)> = Vec::new();
    for (name, id) in candidates {
        let mut best = usize::MAX;
        for text in [name, id] {
            let bound = if kept.len() == count {
                kept[count - 1].0.min(best)
            } else {
                best
            };
            let length = text.chars().count();
            if length.abs_diff(given.len()) >= bound {
                continue;
            }
            let text: Vec<char> = text.to_lowercase().chars().collect();
            if fewest_changes(&given_letters, &letters(&text)) >= bound {
                continue;
            }
            best = best.min(distance(&given, &text, bound));
        }
        if best == usize::MAX || kept.iter().any(|(_, kept_id)| *kept_id == id) {
            continue;
        }
        let at = kept.partition_point(|(distance, _)| *distance <= best);
        if at < count {
            kept.insert(at, (best, id));
            kept.truncate(count);
        }
    }
    kept.into_iter().map(|(_, id)| id).collect()
}

/// How often each character is in `text`: one count per ASCII sign, and
/// one for all others together.
fn letters(text: &[char]) -> [u32; 129] {
    let mut counts = [0; 129];
    for c in text {
        counts[(*c as usize).min(128)] += 1;
    }
    counts
}

/// The fewest changes that can turn a text with the letters `a` into one
/// with the letters `b`: each change takes away at most one letter that
/// `a` has too many, and adds at most one that it has too few.
fn fewest_changes(a: &[u32; 129], b: &[u32; 129]) -> usize {
    let (mut more, mut fewer) = (0, 0);
    for (x, y) in a.iter().zip(b) {
        more += x.saturating_sub(*y) as usize;
        fewer += y.saturating_sub(*x) as usize;
    }
    more.max(fewer)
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
/// (Levenshtein distance). Once every way is at least `bound` long, it
/// stops and gives `bound`.
fn distance(a: &[char], b: &[char], bound: usize) -> usize {
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.iter().enumerate() {
        let mut previous = row[0];
        row[0] = i + 1;
        let mut smallest = row[0];
        for (j, cb) in b.iter().enumerate() {
            let here = row[j + 1];
            row[j + 1] = if ca == cb {
                previous
            } else {
                1 + previous.min(row[j]).min(row[j + 1])
            };
            smallest = smallest.min(row[j + 1]);
            previous = here;
        }
        if smallest >= bound {
            return bound;
        }
    }
    row[b.len()]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn distance_counts_changes() {
        let chars = |text: &str| text.chars().collect::<Vec<_>>();
        let d = |a: &str, b: &str| distance(&chars(a), &chars(b), usize::MAX);
        assert_eq!(d("createscan", "createscan"), 0);
        assert_eq!(d("creatscan", "createscan"), 1);
        assert_eq!(d("", "abc"), 3);
        assert_eq!(d("kitten", "sitting"), 3);
        assert_eq!(distance(&chars("kitten"), &chars("sitting"), 2), 2);
    }

    #[test]
    fn an_agent_is_never_shown_as_you() {
        let screen = |source, label: Option<&str>| Screen {
            id: 1,
            image_hash: String::new(),
            function: String::new(),
            file: String::new(),
            file_hash: String::new(),
            source,
            label: label.map(str::to_string),
            added_at: 0,
            image: std::path::PathBuf::new(),
            kind: und_core::screens::ArtifactKind::UiScreen,
            caption: None,
            cell_ref: None,
            fallback_file: None,
            table_json: None,
        };
        assert_eq!(who(&screen(Source::Person, None)), "you");
        assert_eq!(who(&screen(Source::Agent, Some("you"))), "the agent `you`");
        assert_eq!(who(&screen(Source::Agent, None)), "an agent");
    }

    #[test]
    fn the_nearest_names_come_first() {
        let candidates = [
            ("createScan", "src/api.ts#createScan"),
            ("getScan", "src/api.ts#getScan"),
            ("uploadVideo", "src/api.ts#uploadVideo"),
            ("createScanner", "src/scan.ts#createScanner"),
        ];
        assert_eq!(
            nearest("createScna", candidates.into_iter(), 3),
            [
                "src/api.ts#createScan",
                "src/scan.ts#createScanner",
                "src/api.ts#getScan"
            ]
        );
    }

    /// A miss on a map of 100,000 functions, with a name of usual length
    /// and with the longest name taken.
    #[test]
    fn a_miss_on_a_large_map_is_quick() {
        let nodes: Vec<(String, String)> = (0..100_000)
            .map(|i| {
                let name = format!("handle_request_{i}");
                let id = format!("src/part_{}/file_{}.rs#{name}", i % 97, i / 50);
                (name, id)
            })
            .collect();
        for given in ["handle_reqest_zzz".to_string(), "q".repeat(FUNCTION_LIMIT)] {
            let started = std::time::Instant::now();
            let near = nearest(
                &given,
                nodes.iter().map(|(name, id)| (name.as_str(), id.as_str())),
                3,
            );
            let took = started.elapsed();
            eprintln!("a miss of {} characters took {took:?}", given.len());
            assert_eq!(near.len(), 3);
            assert!(took < std::time::Duration::from_secs(5), "{took:?}");
        }
    }

    #[test]
    fn or_list_reads_as_words() {
        let items = |list: &[&str]| list.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(or_list(&items(&["a"])), "a");
        assert_eq!(or_list(&items(&["a", "b"])), "a or b");
        assert_eq!(or_list(&items(&["a", "b", "c"])), "a, b or c");
    }

    #[test]
    fn target_id_resolves_file_without_colliding_with_child_functions_and_suggests_files() {
        use und_core::model::{Graph, Node};

        let db = std::env::temp_dir().join(format!("und-cli-target-{}.db", std::process::id()));
        let _ = std::fs::remove_file(&db);
        let mut store = Store::open(&db).unwrap();
        let graph = Graph {
            nodes: vec![
                Node {
                    id: "src/api.ts".to_string(),
                    kind: NodeKind::File,
                    subkind: Some("typescript".to_string()),
                    name: "api.ts".to_string(),
                    path: Some("src/api.ts".to_string()),
                    start_line: Some(1),
                    end_line: Some(20),
                    parent: None,
                    exported: false,
                    signature: None,
                    doc: None,
                    summary: None,
                    loc: Some(20),
                    body_hash: None,
                },
                Node {
                    id: "src/api.ts#createScan".to_string(),
                    kind: NodeKind::Function,
                    subkind: None,
                    name: "createScan".to_string(),
                    path: Some("src/api.ts".to_string()),
                    start_line: Some(1),
                    end_line: Some(10),
                    parent: Some("src/api.ts".to_string()),
                    exported: true,
                    signature: None,
                    doc: None,
                    summary: None,
                    loc: Some(10),
                    body_hash: None,
                },
                Node {
                    id: "data/sales.csv".to_string(),
                    kind: NodeKind::File,
                    subkind: Some("dataset".to_string()),
                    name: "sales.csv".to_string(),
                    path: Some("data/sales.csv".to_string()),
                    start_line: None,
                    end_line: None,
                    parent: None,
                    exported: false,
                    signature: None,
                    doc: None,
                    summary: None,
                    loc: Some(5),
                    body_hash: None,
                },
            ],
            ..Graph::default()
        };
        store.save_scan(&[], &[], &graph).unwrap();

        // `./src/api.ts` and `api.ts` must resolve to the File node without colliding with child functions.
        assert_eq!(target_id(&store, "./src/api.ts").unwrap(), "src/api.ts");
        assert_eq!(target_id(&store, "api.ts").unwrap(), "src/api.ts");
        assert_eq!(target_id(&store, "sales.csv").unwrap(), "data/sales.csv");

        // A typo of a dataset name suggests the dataset even when functions exist.
        let err = target_id(&store, "saless.csv").unwrap_err().to_string();
        assert!(err.contains("`data/sales.csv`"), "{err}");

        drop(store);
        for suffix in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(format!("{}{suffix}", db.display()));
        }
    }
}
