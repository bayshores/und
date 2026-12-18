//! Finds where to change something from a person's own words, on the
//! exact map: "make delete really delete" finds `deleteScan` and the
//! request `DELETE /scans/*`. No AI: the typed words are compared with
//! the project's own names.
//!
//! - A function's name is split into its words at capitals, underscores,
//!   digits and other signs (`deleteScan` is "delete" and "scan").
//! - A file is found by the words of its name without the extension.
//! - A request is found by its method and the words of its path, on the
//!   function that sends it and on the one that answers it.
//!
//! Common words ("make", "the", "really") are left out of what was
//! typed. A typed word matches a word of a name when they are the same,
//! also when one of them ends in a plural "s". Names that match more of
//! the typed words come first; the order is the same for the same input.

use std::collections::HashSet;

use crate::lang::is_test_path;
use crate::model::NodeKind;
use crate::requests::{CodePlace, Requests};
use crate::view::GraphIndex;

/// Words that say nothing about where in the code a change goes.
const FILLER: &[&str] = &[
    "a",
    "about",
    "add",
    "all",
    "an",
    "and",
    "any",
    "are",
    "as",
    "at",
    "be",
    "but",
    "by",
    "can",
    "change",
    "could",
    "do",
    "does",
    "dont",
    "for",
    "from",
    "get",
    "go",
    "have",
    "how",
    "i",
    "if",
    "in",
    "into",
    "is",
    "it",
    "its",
    "just",
    "let",
    "like",
    "make",
    "me",
    "more",
    "my",
    "need",
    "new",
    "no",
    "not",
    "of",
    "on",
    "one",
    "or",
    "out",
    "please",
    "really",
    "should",
    "so",
    "some",
    "something",
    "that",
    "the",
    "them",
    "then",
    "there",
    "thing",
    "things",
    "this",
    "to",
    "too",
    "up",
    "use",
    "very",
    "want",
    "we",
    "what",
    "when",
    "where",
    "which",
    "why",
    "will",
    "with",
    "work",
    "would",
    "you",
    "your",
];

/// What kind of name matched.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum FoundKind {
    /// A function, method or class by its own name.
    Function,
    /// A request by its method and path, on the function that sends it
    /// or the one that answers it.
    Request,
    /// A file by its name.
    File,
}

/// One place that matches.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    pub kind: FoundKind,
    /// The function or file (a node index of the `GraphIndex`). For a
    /// request, the function that sends or answers it, or its file when
    /// the line is outside every function.
    pub node: usize,
    /// The name that matched, as the code writes it: `deleteScan`,
    /// `api.ts`, `DELETE /scans/*`.
    pub name: String,
    /// The file's path in the project, and the line.
    pub path: String,
    pub line: u32,
    /// The typed words it matched, in the order they were typed.
    pub words: Vec<String>,
}

/// The words of a name, lowercase: split at capitals, underscores,
/// digits and every other sign. `HTTPServer2go` is "http", "server",
/// "2", "go".
pub fn name_words(name: &str) -> Vec<String> {
    let chars: Vec<char> = name.chars().collect();
    let mut words: Vec<String> = Vec::new();
    let mut word = String::new();
    for (k, &ch) in chars.iter().enumerate() {
        if !ch.is_alphanumeric() {
            if !word.is_empty() {
                words.push(std::mem::take(&mut word));
            }
            continue;
        }
        let before = k.checked_sub(1).map(|b| chars[b]);
        let after = chars.get(k + 1).copied();
        let is_dim_suffix = before.is_some_and(|b| {
            matches!(b, '2' | '3' | '4')
                && word.len() == 1
                && ch.eq_ignore_ascii_case(&'d')
                && after.is_none_or(|a| !a.is_lowercase())
        });
        let starts = !is_dim_suffix
            && match before {
                None => true,
                Some(b) if !b.is_alphanumeric() => true,
                // `deleteScan`: a capital after a small letter.
                Some(b) if ch.is_uppercase() && (b.is_lowercase() || b.is_ascii_digit()) => true,
                // `HTTPServer`: the last capital of a run before a small letter.
                Some(b) if ch.is_uppercase() && b.is_uppercase() => {
                    after.is_some_and(char::is_lowercase)
                }
                // `scan2`: digits are a word of their own.
                Some(b) => ch.is_ascii_digit() != b.is_ascii_digit(),
            };
        if starts && !word.is_empty() {
            words.push(std::mem::take(&mut word));
        }
        word.extend(ch.to_lowercase());
    }
    if !word.is_empty() {
        words.push(word);
    }
    words
}

/// The words that were typed, lowercase, without the common words and
/// without repeats, in the order they were typed.
pub fn typed_words(text: &str) -> Vec<String> {
    let mut seen = HashSet::new();
    text.split(|ch: char| !ch.is_alphanumeric())
        .map(str::to_lowercase)
        .filter(|word| !word.is_empty() && !FILLER.contains(&word.as_str()))
        .filter(|word| seen.insert(word.clone()))
        .collect()
}

/// The shortest word still being typed that is matched by its start.
const MIN_PREFIX: usize = 3;

/// The words to look for while `text` is typed: `typed_words`, where the
/// last word, while it is still being typed (nothing after it yet), is
/// matched by its start ("dele" finds `deleteScan`), or left out while it
/// is shorter than three letters. `true` marks that word.
pub fn words_to_match(text: &str) -> Vec<(String, bool)> {
    let mut words: Vec<(String, bool)> = typed_words(text)
        .into_iter()
        .map(|word| (word, false))
        .collect();
    let typing = text.chars().last().is_some_and(char::is_alphanumeric);
    let last = text
        .rsplit(|ch: char| !ch.is_alphanumeric())
        .next()
        .unwrap_or("")
        .to_lowercase();
    if typing {
        if let Some(at) = words.iter().rposition(|(word, _)| *word == last) {
            if last.chars().count() < MIN_PREFIX {
                words.remove(at);
            } else {
                words[at].1 = true;
            }
        } else if last.chars().count() >= MIN_PREFIX {
            // A common word still being typed ("rea" of "really") may be
            // the start of a name.
            words.push((last, true));
        }
    }
    words
}

/// A word without simple inflection endings: "scans" -> "scan",
/// "rendering" -> "render", "rendered" -> "render".
fn stem(word: &str) -> &str {
    for ending in ["ing", "ed"] {
        if let Some(short) = word.strip_suffix(ending) {
            if short.len() >= 3 {
                return short;
            }
        }
    }
    match word.strip_suffix('s') {
        Some(short) if short.len() >= 3 && !short.ends_with('s') => short,
        _ => word,
    }
}

/// The typed words that one of `words` matches.
fn matched(typed: &[(String, bool)], words: &[String]) -> Vec<String> {
    typed
        .iter()
        .filter(|(word, prefix)| {
            words.iter().any(|name| {
                stem(name) == stem(word) || (*prefix && name.starts_with(word.as_str()))
            })
        })
        .map(|(word, _)| word.clone())
        .collect()
}

/// A candidate: what it is and the words of its name.
struct Candidate {
    found: Found,
    words: Vec<String>,
}

/// "DELETE /scans/*", or the path alone when the method is not known.
fn request_name(method: Option<&str>, path: &str) -> String {
    match method {
        Some(method) => format!("{} {path}", method.to_uppercase()),
        None => path.to_string(),
    }
}

/// Every place of the project that matches the typed `text`, the best
/// first. Empty when nothing matches or nothing but common words was
/// typed.
pub fn find(index: &GraphIndex, requests: &Requests, text: &str) -> Vec<Found> {
    let typed = words_to_match(text);
    if typed.is_empty() {
        return Vec::new();
    }
    let nodes = index.nodes();
    let path_of = |node: usize| {
        let node = &nodes[node];
        node.path.clone().unwrap_or_else(|| node.id.clone())
    };
    let mut candidates: Vec<Candidate> = Vec::new();
    for (k, node) in nodes.iter().enumerate() {
        let path = path_of(k);
        if is_test_path(&path) {
            continue;
        }
        let (kind, words) = match node.kind {
            NodeKind::Function | NodeKind::Class => (FoundKind::Function, name_words(&node.name)),
            NodeKind::File => {
                let file = node.name.rsplit('/').next().unwrap_or(&node.name);
                let stem = file.split_once('.').map_or(file, |(stem, _)| stem);
                (FoundKind::File, name_words(stem))
            }
            _ => continue,
        };
        candidates.push(Candidate {
            found: Found {
                kind,
                node: k,
                name: node.name.clone(),
                path,
                line: node.start_line.unwrap_or(1),
                words: Vec::new(),
            },
            words,
        });
    }
    let mut request_at = |place: &CodePlace, name: &str, words: &[String]| {
        candidates.push(Candidate {
            found: Found {
                kind: FoundKind::Request,
                node: place.function.unwrap_or(place.file),
                name: name.to_string(),
                path: path_of(place.file),
                line: place.line,
                words: Vec::new(),
            },
            words: words.to_vec(),
        });
    };
    for request in &requests.requests {
        let name = request_name(request.method.as_deref(), &request.path);
        let words = name_words(&name);
        request_at(&request.from, &name, &words);
        if let Some(route) = &request.route {
            request_at(&route.place, &name, &words);
        }
    }

    let mut found: Vec<(usize, Found)> = candidates
        .into_iter()
        .filter_map(|mut candidate| {
            let words = matched(&typed, &candidate.words);
            if words.is_empty() {
                return None;
            }
            // Of two names that match as many typed words, the one with
            // fewer other words says more about them.
            let others = candidate.words.len() - words.len().min(candidate.words.len());
            candidate.found.words = words;
            Some((others, candidate.found))
        })
        .collect();
    found.sort_by(|(others_a, a), (others_b, b)| {
        b.words
            .len()
            .cmp(&a.words.len())
            .then(others_a.cmp(others_b))
            .then(a.kind.cmp(&b.kind))
            .then(a.path.cmp(&b.path))
            .then(a.line.cmp(&b.line))
            .then(a.name.cmp(&b.name))
    });
    // One place once: a request on a function that matched by its own
    // name already is that function.
    let mut places = HashSet::new();
    found
        .into_iter()
        .map(|(_, found)| found)
        .filter(|found| places.insert(found.node))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Graph, Node};
    use crate::requests::{Request, RequestStatus, Route};

    #[test]
    fn names_split_into_their_words() {
        assert_eq!(name_words("deleteScan"), ["delete", "scan"]);
        assert_eq!(name_words("delete_scan"), ["delete", "scan"]);
        assert_eq!(name_words("HTTPServer2go"), ["http", "server", "2", "go"]);
        assert_eq!(name_words("DELETE /scans/*"), ["delete", "scans"]);
        assert_eq!(name_words("upload-video.ts"), ["upload", "video", "ts"]);
        assert_eq!(name_words("UploadVideo"), ["upload", "video"]);
        assert_eq!(name_words("render3D"), ["render", "3d"]);
        assert_eq!(name_words("scene_3d"), ["scene", "3d"]);
    }

    #[test]
    fn common_words_and_repeats_are_left_out() {
        assert_eq!(typed_words("make delete really delete"), ["delete"]);
        assert_eq!(typed_words("The Upload, of a VIDEO!"), ["upload", "video"]);
        assert!(typed_words("make it really work").is_empty());
    }

    fn node(id: &str, kind: NodeKind, name: &str, line: u32) -> Node {
        let path = id.split('#').next().unwrap().to_string();
        Node {
            id: id.to_string(),
            kind,
            subkind: None,
            name: name.to_string(),
            path: Some(path),
            start_line: Some(line),
            end_line: None,
            parent: None,
            exported: true,
            signature: None,
            doc: None,
            summary: None,
            loc: None,
            body_hash: None,
        }
    }

    /// `src/api.ts` with `deleteScan` and `listScans`, `backend/scans.py`
    /// with `list_scans`, a test file, and two requests.
    fn sample() -> (GraphIndex, Requests) {
        let graph = Graph {
            nodes: vec![
                node("src/api.ts", NodeKind::File, "api.ts", 1),
                node(
                    "src/api.ts#deleteScan",
                    NodeKind::Function,
                    "deleteScan",
                    18,
                ),
                node("src/api.ts#listScans", NodeKind::Function, "listScans", 14),
                node("backend/scans.py", NodeKind::File, "scans.py", 1),
                node(
                    "backend/scans.py#list_scans",
                    NodeKind::Function,
                    "list_scans",
                    20,
                ),
                node(
                    "src/api.test.ts#deleteScanTest",
                    NodeKind::Function,
                    "deleteScanTest",
                    3,
                ),
            ],
            ..Graph::default()
        };
        let index = GraphIndex::new(graph);
        let place = |file: usize, function: usize, line: u32| CodePlace {
            part: 0,
            file,
            function: Some(function),
            line,
        };
        let requests = Requests {
            requests: vec![
                Request {
                    from: place(0, 1, 19),
                    method: Some("DELETE".to_string()),
                    path: "/scans/*".to_string(),
                    route: None,
                    status: RequestStatus::NoRoute,
                },
                Request {
                    from: place(0, 2, 15),
                    method: Some("GET".to_string()),
                    path: "/scans".to_string(),
                    route: Some(Route {
                        place: place(3, 4, 19),
                        method: Some("GET".to_string()),
                        path: "/scans".to_string(),
                    }),
                    status: RequestStatus::Linked,
                },
            ],
            unused_routes: Vec::new(),
        };
        (index, requests)
    }

    fn said(found: &[Found]) -> Vec<String> {
        found
            .iter()
            .map(|f| format!("{} {}:{} {:?}", f.name, f.path, f.line, f.kind))
            .collect()
    }

    #[test]
    fn delete_finds_the_function_and_its_request() {
        let (index, requests) = sample();
        let found = find(&index, &requests, "make delete really delete");
        assert_eq!(said(&found), ["deleteScan src/api.ts:18 Function"]);
        assert_eq!(found[0].words, ["delete"]);
        // The request is found by its method too, where the function is
        // not named for it.
        let found = find(&index, &requests, "get ");
        assert!(found.is_empty(), "get is a common word");
    }

    #[test]
    fn more_matched_words_come_first_and_the_order_is_stable() {
        let (index, requests) = sample();
        let found = find(&index, &requests, "list the scans");
        assert_eq!(
            said(&found),
            [
                "list_scans backend/scans.py:20 Function",
                "listScans src/api.ts:14 Function",
                "scans.py backend/scans.py:1 File",
                "deleteScan src/api.ts:18 Function",
            ]
        );
        assert_eq!(found[0].words, ["list", "scans"]);
        for _ in 0..5 {
            assert_eq!(find(&index, &requests, "list the scans"), found);
        }
    }

    #[test]
    fn a_request_is_found_by_its_method_and_path() {
        let (index, requests) = sample();
        // `deleteScan` sends `DELETE /scans/*`: both words match there.
        let found = find(&index, &requests, "delete scans");
        assert_eq!(found[0].node, 1);
        assert_eq!(found[0].words, ["delete", "scans"]);
        // The route that answers `GET /scans` is found by the request too.
        let (_, requests) = sample();
        let route = requests.requests[1].route.as_ref().unwrap();
        let found = find(&index, &requests, "scans");
        assert!(found
            .iter()
            .any(|f| f.node == route.place.function.unwrap()));
    }

    #[test]
    fn the_word_being_typed_matches_by_its_start() {
        let (index, requests) = sample();
        assert_eq!(words_to_match("make dele"), [("dele".to_string(), true)]);
        assert_eq!(words_to_match("make de"), []);
        assert_eq!(words_to_match("make dele "), [("dele".to_string(), false)]);
        let found = find(&index, &requests, "make dele");
        assert_eq!(found[0].name, "deleteScan");
        assert!(find(&index, &requests, "make dele ").is_empty());
        assert!(find(&index, &requests, "make de").is_empty());
        // A common word being typed is looked for by its start too.
        assert_eq!(words_to_match("lis"), [("lis".to_string(), true)]);
        assert_eq!(find(&index, &requests, "lis")[0].words, ["lis"]);
    }

    #[test]
    fn nothing_found_is_empty() {
        let (index, requests) = sample();
        assert!(find(&index, &requests, "make the colors brighter").is_empty());
        assert!(find(&index, &requests, "").is_empty());
        assert!(find(&index, &requests, "the").is_empty());
    }

    #[test]
    fn test_files_are_left_out() {
        let (index, requests) = sample();
        let found = find(&index, &requests, "delete scan test");
        assert!(found.iter().all(|f| !f.path.contains(".test.")));
    }
}
