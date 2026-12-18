//! Fast ranked file & symbol search engine and per-`GraphIndex` cache for the
//! `Find a file` modal.

use std::collections::{BTreeSet, HashSet};
use std::sync::{Arc, Weak};

use und_core::model::NodeKind;
use und_core::name_match::{NameMatch, TypedWord};
use und_core::overview::Overview;
use und_core::plain::plain_role_for_file;
use und_core::view::GraphIndex;

/// How many files the Find list shows.
pub const FIND_LIMIT: usize = 12;

/// One ranked search match returned by `search_project_files`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FindMatch {
    pub file_id: String,
    pub plain_role: String,
    pub relative_path: String,
    pub part_name: String,
    pub subtitle: Option<String>,
}

/// Sort keys of a match. A smaller one is listed first. The keys for a full
/// match in a file's name, role or path are 0 to 3.
const SCORE_SYMBOL: u8 = 4;
/// A file whose name is only close to the typed word (a typing mistake).
/// How far away it is, is added to this, so it must stay below the next one.
const SCORE_CLOSE_FILE: u8 = 10;
/// A file with a function or class whose name is only close to the typed word.
const SCORE_CLOSE_SYMBOL: u8 = 100;

fn part_for_path(overview: &Overview, path: &str) -> String {
    overview
        .parts
        .iter()
        .find(|p| !p.folder.is_empty() && path.starts_with(&p.folder))
        .map(|p| p.name.clone())
        .unwrap_or_else(|| "top folder".to_string())
}

fn score_file_fields(
    plain_lower: &str,
    name_lower: &str,
    rel_lower: &str,
    trimmed: &str,
) -> Option<u8> {
    if plain_lower == trimmed || name_lower == trimmed {
        Some(0)
    } else if plain_lower.starts_with(trimmed) || name_lower.starts_with(trimmed) {
        Some(1)
    } else if plain_lower.contains(trimmed) || name_lower.contains(trimmed) {
        Some(2)
    } else if rel_lower.contains(trimmed) {
        Some(3)
    } else {
        None
    }
}

fn close_file_score(far: u8) -> u8 {
    SCORE_CLOSE_FILE + far.min(SCORE_CLOSE_SYMBOL - SCORE_CLOSE_FILE - 1)
}

fn empty_query_matches(index: &GraphIndex, limit: usize) -> Vec<FindMatch> {
    let overview = index.overview();
    let mut results: Vec<FindMatch> = Vec::new();
    let mut seen = BTreeSet::new();
    for start in &overview.starts {
        if let Some(idx) = index.node_index(&start.id) {
            let node = &index.nodes()[idx];
            if seen.insert(node.id.clone()) {
                results.push(FindMatch {
                    file_id: node.id.clone(),
                    plain_role: plain_role_for_file(node),
                    relative_path: node.path.clone().unwrap_or_else(|| node.id.clone()),
                    part_name: start.part.clone(),
                    subtitle: Some("the program starts here".to_string()),
                });
            }
        }
    }
    for node in index.nodes() {
        if results.len() >= limit {
            break;
        }
        if node.kind != NodeKind::File || !seen.insert(node.id.clone()) {
            continue;
        }
        let rel = node.path.clone().unwrap_or_else(|| node.id.clone());
        results.push(FindMatch {
            file_id: node.id.clone(),
            plain_role: plain_role_for_file(node),
            part_name: part_for_path(&overview, &rel),
            relative_path: rel,
            subtitle: None,
        });
    }
    results.truncate(limit);
    results
}

fn append_symbol_matches<'a>(
    index: &'a GraphIndex,
    typed: &mut TypedWord,
    trimmed: &str,
    limit: usize,
    seen_files: &mut HashSet<&'a str>,
    scored: &mut Vec<(u8, usize, FindMatch)>,
) {
    let overview = index.overview();
    for hit in index.search(trimmed, limit) {
        let Some(idx) = index.node_index(&hit.id) else {
            continue;
        };
        let Some(file_idx) = index.file_of(idx) else {
            continue;
        };
        let file_node = &index.nodes()[file_idx];
        if !seen_files.insert(file_node.id.as_str()) {
            continue;
        }
        let rel = file_node
            .path
            .clone()
            .unwrap_or_else(|| file_node.id.clone());
        // `GraphIndex::search` also returns names that are only close to the
        // typed word. They go after everything that matched in full.
        let score = match typed.rank(&hit.name.to_lowercase()) {
            Some(NameMatch::Close(far)) => SCORE_CLOSE_SYMBOL.saturating_add(far),
            _ => SCORE_SYMBOL,
        };
        scored.push((
            score,
            hit.name.len(),
            FindMatch {
                file_id: file_node.id.clone(),
                plain_role: plain_role_for_file(file_node),
                part_name: part_for_path(&overview, &rel),
                relative_path: rel,
                subtitle: Some(format!("{} is in this file", hit.name)),
            },
        ));
    }
}

fn sort_and_take(mut scored: Vec<(u8, usize, FindMatch)>, limit: usize) -> Vec<FindMatch> {
    scored.sort_by(|a, b| {
        a.0.cmp(&b.0)
            .then_with(|| a.1.cmp(&b.1))
            .then_with(|| a.2.relative_path.cmp(&b.2.relative_path))
    });
    scored
        .into_iter()
        .take(limit)
        .map(|(_, _, item)| item)
        .collect()
}

/// Live-filters project files by filename, path, plain-English role, and symbol names.
///
/// A typing mistake in a name is forgiven (see `und_core::name_match`). Full
/// matches are listed first, the forgiven ones after them.
#[cfg(test)]
pub fn search_project_files(index: &GraphIndex, query: &str, limit: usize) -> Vec<FindMatch> {
    let mut typed = TypedWord::new(query);
    let trimmed = typed.as_str().to_string();
    if trimmed.is_empty() {
        return empty_query_matches(index, limit);
    }

    let overview = index.overview();
    let mut scored: Vec<(u8, usize, FindMatch)> = Vec::new();
    let mut seen_files: HashSet<&str> = HashSet::new();
    let mut exact_hits = 0usize;
    let mut fuzzy_candidates: Vec<(usize, String, String, String)> = Vec::new();

    for (node_idx, node) in index.nodes().iter().enumerate() {
        if !matches!(
            node.kind,
            NodeKind::File | NodeKind::Document | NodeKind::Config
        ) {
            continue;
        }
        let plain = plain_role_for_file(node);
        let plain_lower = plain.to_ascii_lowercase();
        let name_lower = node.name.to_ascii_lowercase();
        let rel = node.path.as_deref().unwrap_or(node.id.as_str());
        let rel_lower = rel.to_ascii_lowercase();

        if let Some(score) = score_file_fields(&plain_lower, &name_lower, &rel_lower, &trimmed) {
            exact_hits += 1;
            seen_files.insert(node.id.as_str());
            scored.push((
                score,
                plain.len(),
                FindMatch {
                    file_id: node.id.clone(),
                    plain_role: plain,
                    part_name: part_for_path(&overview, rel),
                    relative_path: rel.to_string(),
                    subtitle: None,
                },
            ));
        } else if exact_hits < limit {
            fuzzy_candidates.push((node_idx, plain, name_lower, rel.to_string()));
        }
    }

    if exact_hits < limit {
        for (node_idx, plain, name_lower, rel) in fuzzy_candidates {
            if let Some(far) = typed.close(&name_lower) {
                let node = &index.nodes()[node_idx];
                seen_files.insert(node.id.as_str());
                scored.push((
                    close_file_score(far),
                    plain.len(),
                    FindMatch {
                        file_id: node.id.clone(),
                        plain_role: plain,
                        part_name: part_for_path(&overview, &rel),
                        relative_path: rel,
                        subtitle: None,
                    },
                ));
            }
        }
        append_symbol_matches(
            index,
            &mut typed,
            &trimmed,
            limit,
            &mut seen_files,
            &mut scored,
        );
    }

    sort_and_take(scored, limit)
}

/// Precomputed lowercased metadata for one searchable file, cached per `GraphIndex`.
#[derive(Debug, Clone)]
struct SearchFileEntry {
    file_id: String,
    plain_role: String,
    plain_lower: String,
    name_lower: String,
    relative_path: String,
    rel_lower: String,
    part_name: String,
}

impl SearchFileEntry {
    fn to_match(&self) -> FindMatch {
        FindMatch {
            file_id: self.file_id.clone(),
            plain_role: self.plain_role.clone(),
            part_name: self.part_name.clone(),
            relative_path: self.relative_path.clone(),
            subtitle: None,
        }
    }
}

#[derive(Debug, Default)]
struct CachedSearchIndex {
    graph: Weak<GraphIndex>,
    entries: Vec<SearchFileEntry>,
    empty_matches: Vec<FindMatch>,
}

impl CachedSearchIndex {
    fn ensure(&mut self, index: &Arc<GraphIndex>) {
        let same =
            self.graph.strong_count() > 0 && std::ptr::eq(self.graph.as_ptr(), Arc::as_ptr(index));
        if same {
            return;
        }
        let overview = index.overview();
        let mut entries = Vec::new();
        for node in index.nodes() {
            if !matches!(
                node.kind,
                NodeKind::File | NodeKind::Document | NodeKind::Config
            ) {
                continue;
            }
            let plain_role = plain_role_for_file(node);
            let plain_lower = plain_role.to_ascii_lowercase();
            let name_lower = node.name.to_ascii_lowercase();
            let relative_path = node.path.clone().unwrap_or_else(|| node.id.clone());
            let rel_lower = relative_path.to_ascii_lowercase();
            let part_name = part_for_path(&overview, &relative_path);
            entries.push(SearchFileEntry {
                file_id: node.id.clone(),
                plain_role,
                plain_lower,
                name_lower,
                relative_path,
                rel_lower,
                part_name,
            });
        }

        let empty_matches = empty_query_matches(index, FIND_LIMIT);
        self.graph = Arc::downgrade(index);
        self.entries = entries;
        self.empty_matches = empty_matches;
    }

    fn search(&self, index: &GraphIndex, query: &str, limit: usize) -> Vec<FindMatch> {
        let mut typed = TypedWord::new(query);
        let trimmed = typed.as_str().to_string();
        if trimmed.is_empty() {
            return self.empty_matches.iter().take(limit).cloned().collect();
        }

        let mut scored: Vec<(u8, usize, FindMatch)> = Vec::new();
        let mut seen_files: HashSet<&str> = HashSet::new();
        let mut exact_hits = 0usize;

        for entry in &self.entries {
            if let Some(score) = score_file_fields(
                &entry.plain_lower,
                &entry.name_lower,
                &entry.rel_lower,
                &trimmed,
            ) {
                exact_hits += 1;
                seen_files.insert(entry.file_id.as_str());
                scored.push((score, entry.plain_role.len(), entry.to_match()));
            }
        }

        if exact_hits < limit {
            for entry in &self.entries {
                if seen_files.contains(entry.file_id.as_str()) {
                    continue;
                }
                if let Some(far) = typed.close(&entry.name_lower) {
                    seen_files.insert(entry.file_id.as_str());
                    scored.push((
                        close_file_score(far),
                        entry.plain_role.len(),
                        entry.to_match(),
                    ));
                }
            }
            append_symbol_matches(
                index,
                &mut typed,
                &trimmed,
                limit,
                &mut seen_files,
                &mut scored,
            );
        }

        sort_and_take(scored, limit)
    }
}

/// The files found for the typed word, kept until the word changes.
///
/// The window is drawn many times while "Find a file" is open, and the
/// arrow keys and Enter need the list too. One search of a big project
/// takes several milliseconds, so it runs once per typed word (and again
/// when the map is read again), not at each of these.
#[derive(Debug, Default)]
pub struct FindResults {
    /// The typed word and the map the kept list was found for. The map is
    /// held weakly: it is told apart by where it is, and a weak hold
    /// keeps that place from being given to a new map.
    found_for: Option<(String, Weak<GraphIndex>)>,
    cached_index: CachedSearchIndex,
    matches: Vec<FindMatch>,
    /// How many times a search ran. Read by the tests.
    #[cfg(test)]
    searches: u64,
}

impl FindResults {
    /// The files found for `query` in `index`. Searches only when the word
    /// or the map differs from the last call.
    pub fn get(&mut self, index: &Arc<GraphIndex>, query: &str) -> &[FindMatch] {
        let same = self.found_for.as_ref().is_some_and(|(word, map)| {
            word == query
                && map.strong_count() > 0
                && std::ptr::eq(map.as_ptr(), Arc::as_ptr(index))
        });
        if !same {
            self.cached_index.ensure(index);
            self.matches = self.cached_index.search(index, query, FIND_LIMIT);
            self.found_for = Some((query.to_string(), Arc::downgrade(index)));
            #[cfg(test)]
            {
                self.searches += 1;
            }
        }
        &self.matches
    }

    /// How many times a search ran since this list was made.
    #[cfg(test)]
    pub fn searches(&self) -> u64 {
        self.searches
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;
    use und_core::extract::extract;
    use und_core::lang::{classify, FileClass};
    use und_core::resolve::{build_graph, ProjectFile};

    /// Builds the index of a project from pairs of (path, text of the file).
    fn index_of(sources: &[(&str, &str)]) -> GraphIndex {
        let files: Vec<ProjectFile> = sources
            .iter()
            .map(|(path, src)| {
                let class = classify(path).unwrap();
                let facts = match class {
                    FileClass::Code(_, g) => Some(extract(g, src).unwrap()),
                    _ => None,
                };
                ProjectFile {
                    path: path.to_string(),
                    class,
                    facts,
                    loc: Some(src.lines().count() as u32),
                }
            })
            .collect();
        let graph = build_graph(Path::new("/tmp/find-test"), &files).graph;
        GraphIndex::new(graph)
    }

    /// The paths of the files found for `query`, best match first.
    fn found(index: &GraphIndex, query: &str) -> Vec<String> {
        search_project_files(index, query, 12)
            .into_iter()
            .map(|m| m.file_id)
            .collect()
    }

    #[test]
    fn filters_by_plain_english_role_and_filename() {
        let index = index_of(&[
            ("ui/src/main.tsx", "import { App } from './App';\nApp();\n"),
            ("ui/src/App.tsx", "export function App() { return null; }\n"),
            (
                "ui/src/RehearsePanel.tsx",
                "export function RehearsePanel() { return null; }\n",
            ),
            (
                "ui/src/api.ts",
                "export function fetchQuiz() { return []; }\n",
            ),
        ]);

        // Search by plain-English role ("Data Loader" matches ui/src/api.ts).
        let by_role = search_project_files(&index, "data loader", 8);
        assert_eq!(
            by_role.first().map(|m| m.file_id.as_str()),
            Some("ui/src/api.ts")
        );

        // Search by filename ("RehearsePanel").
        let by_name = search_project_files(&index, "rehearse", 8);
        assert_eq!(
            by_name.first().map(|m| m.file_id.as_str()),
            Some("ui/src/RehearsePanel.tsx")
        );

        // Empty query returns starting files first.
        let empty = search_project_files(&index, "", 8);
        assert!(!empty.is_empty());
    }

    const SHOP: &[(&str, &str)] = &[
        ("shop/src/cart.ts", "export const total = 1;\n"),
        ("shop/src/carts.ts", "export const all = 1;\n"),
        ("shop/src/smart_cart.ts", "export const smart = 1;\n"),
        ("shop/src/chart.ts", "export const bars = 1;\n"),
        ("shop/src/router.ts", "export const routes = 1;\n"),
        ("shop/src/footer.ts", "export const links = 1;\n"),
    ];

    #[test]
    fn letters_in_order_find_a_file() {
        let index = index_of(SHOP);
        // "crt" is in no name, but c, r, t are in "cart.ts" in this order.
        assert_eq!(
            found(&index, "crt").first().map(String::as_str),
            Some("shop/src/cart.ts")
        );
    }

    #[test]
    fn one_wrong_missing_or_swapped_letter_still_finds_a_file() {
        let index = index_of(SHOP);
        for typed in ["ruter", "roiter", "rotuer"] {
            assert_eq!(
                found(&index, typed),
                vec!["shop/src/router.ts".to_string()],
                "typed: {typed}"
            );
        }
        // Too far from every name: nothing is found.
        assert!(found(&index, "zzzzz").is_empty());
    }

    #[test]
    fn exact_and_start_matches_stay_before_forgiven_ones() {
        let index = index_of(SHOP);
        assert_eq!(
            found(&index, "cart"),
            vec![
                // Starts with "cart", shortest name first.
                "shop/src/cart.ts".to_string(),
                "shop/src/carts.ts".to_string(),
                // Contains "cart".
                "shop/src/smart_cart.ts".to_string(),
                // Only close to "cart": c, a, r, t in order with an "h" between.
                "shop/src/chart.ts".to_string(),
            ]
        );
        assert_eq!(
            found(&index, "cart.ts").first().map(String::as_str),
            Some("shop/src/cart.ts")
        );
    }

    #[test]
    fn a_forgiven_name_of_a_function_comes_after_a_forgiven_file_name() {
        let index = index_of(&[
            ("app/src/router.ts", "export const routes = 1;\n"),
            (
                "app/src/links.ts",
                "export function rooter() { return 1; }\n",
            ),
        ]);
        let hits = search_project_files(&index, "roiter", 12);
        let listed: Vec<(&str, Option<&str>)> = hits
            .iter()
            .map(|m| (m.file_id.as_str(), m.subtitle.as_deref()))
            .collect();
        assert_eq!(
            listed,
            vec![
                ("app/src/router.ts", None),
                ("app/src/links.ts", Some("rooter is in this file")),
            ]
        );
    }

    #[test]
    fn the_search_runs_once_per_typed_word() {
        let index = Arc::new(index_of(SHOP));
        let mut results = FindResults::default();

        // Many drawings of the window, arrow keys and Enter: one search.
        let first = results.get(&index, "cart").to_vec();
        for _ in 0..20 {
            assert_eq!(results.get(&index, "cart"), first.as_slice());
        }
        assert_eq!(results.searches(), 1);
        assert_eq!(first, search_project_files(&index, "cart", FIND_LIMIT));

        // A new letter is a new word: one more search, then kept again.
        results.get(&index, "carts");
        results.get(&index, "carts");
        assert_eq!(results.searches(), 2);

        // Back to an earlier word: it is searched again, it is not stale.
        assert_eq!(results.get(&index, "cart"), first.as_slice());
        assert_eq!(results.searches(), 3);

        // The map was read again: the same word is searched in the new map.
        let read_again = Arc::new(index_of(&SHOP[..2]));
        let in_new_map = results.get(&read_again, "cart").to_vec();
        assert_eq!(results.searches(), 4);
        assert!(in_new_map
            .iter()
            .all(|m| m.file_id != "shop/src/smart_cart.ts"));
    }

    /// The Find list is filled again on every key press, so one search of a
    /// big project has to stay well below the time of one drawn frame or two.
    #[test]
    fn searching_10_000_files_is_fast() {
        const WORDS: [&str; 20] = [
            "cart", "router", "user", "profile", "order", "invoice", "button", "panel", "store",
            "index", "login", "session", "report", "chart", "table", "form", "search", "theme",
            "config", "helper",
        ];
        let paths: Vec<String> = (0..10_000)
            .map(|n| {
                format!(
                    "app/src/area{}/{}_{}_{}.ts",
                    n % 50,
                    WORDS[n % 20],
                    WORDS[(n / 20) % 20],
                    n
                )
            })
            .collect();
        let sources: Vec<(&str, &str)> = paths
            .iter()
            .map(|path| (path.as_str(), "export const value = 1;\n"))
            .collect();
        let index = index_of(&sources);

        // Words with a mistake are the slowest: no name matches in full, so
        // every name is compared letter by letter.
        let queries = ["crt", "roiter", "invoise_buton", "profile"];
        let mut slowest = std::time::Duration::ZERO;
        for query in queries {
            // The best of three runs, so that one pause of the computer
            // does not fail the test.
            let best = (0..3)
                .map(|_| {
                    let start = std::time::Instant::now();
                    let hits = search_project_files(&index, query, 12);
                    std::hint::black_box(hits);
                    start.elapsed()
                })
                .min()
                .unwrap();
            println!("find {query:?} in 10,000 files: {best:?}");
            slowest = slowest.max(best);
        }
        assert!(!search_project_files(&index, "ruter", 12).is_empty());
        // The limit is for the app as people get it (a release build):
        // `cargo test --release -p und-app-gpui searching_10_000 -- --nocapture`
        // prints the times. A test build is not optimized and runs about
        // ten times slower, so it gets a wide limit that only catches a
        // search that became much slower.
        let limit_ms = if cfg!(debug_assertions) { 1000 } else { 50 };
        assert!(
            slowest.as_millis() < limit_ms,
            "the slowest search took {slowest:?}, the limit is {limit_ms} ms"
        );
    }
}
