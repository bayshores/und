//! Exact graph/request lookup tables (`Facts`) used to code-verify agent answers.

use std::collections::{BTreeSet, HashMap, HashSet};

use crate::model::NodeKind;
use crate::requests::Requests;
use crate::view::GraphIndex;

/// The parts of the map an answer is checked against.
pub(super) struct Facts<'a> {
    pub(super) index: &'a GraphIndex,
    /// Function or class name -> its ids.
    by_name: HashMap<&'a str, Vec<&'a str>>,
    /// Every name in the map, to tell a code name from a word.
    pub(super) names: HashSet<&'a str>,
    /// `METHOD /path` (method `*` when the code does not say) -> the
    /// files that send or answer it.
    requests: HashMap<String, BTreeSet<String>>,
    pub(super) hashes: Option<&'a HashMap<String, String>>,
}

impl<'a> Facts<'a> {
    /// Lightweight lookup tables over `index` alone (no requests or file hashes),
    /// used when validating code-grounded answers such as freeform Q&A.
    pub(super) fn for_index(index: &'a GraphIndex) -> Facts<'a> {
        let mut by_name: HashMap<&str, Vec<&str>> = HashMap::new();
        let mut names = HashSet::new();
        for node in index.nodes() {
            names.insert(node.name.as_str());
            if matches!(node.kind, NodeKind::Function | NodeKind::Class) {
                by_name
                    .entry(node.name.as_str())
                    .or_default()
                    .push(node.id.as_str());
                // `Class.method` names a method as well as its bare name.
                if let Some((_, local)) = node.id.split_once('#') {
                    if local != node.name {
                        by_name.entry(local).or_default().push(node.id.as_str());
                    }
                }
            }
        }
        Facts {
            index,
            by_name,
            names,
            requests: HashMap::new(),
            hashes: None,
        }
    }

    pub(super) fn new(
        index: &'a GraphIndex,
        requests: &Requests,
        hashes: &'a HashMap<String, String>,
    ) -> Facts<'a> {
        let mut facts = Self::for_index(index);
        let path_of = |node: usize| index.nodes()[node].id.clone();
        let mut found: HashMap<String, BTreeSet<String>> = HashMap::new();
        for request in &requests.requests {
            let mut files = BTreeSet::from([path_of(request.from.file)]);
            if let Some(route) = &request.route {
                files.insert(path_of(route.place.file));
            }
            let method = request.method.as_deref().unwrap_or("*").to_uppercase();
            let mut add = |method: &str, path: &str| {
                found
                    .entry(format!("{method} {}", normalize_path(path)))
                    .or_default()
                    .extend(files.iter().cloned());
            };
            add(&method, &request.path);
            if let Some(route) = &request.route {
                let method = route
                    .method
                    .as_deref()
                    .map(str::to_uppercase)
                    .unwrap_or(method.clone());
                add(&method, &route.path);
            }
        }
        facts.requests = found;
        facts.hashes = Some(hashes);
        facts
    }

    /// The id a function reference stands for, or why it stands for
    /// nothing. A reference is a function or class id, a bare name that
    /// exactly one function or class has, or the path of a source file.
    pub(super) fn function(&self, raw: &str) -> Result<String, String> {
        let text = raw.trim().trim_start_matches("./");
        if text.is_empty() {
            return Err("the id is empty".to_string());
        }
        if let Some(at) = self.index.node_index(text) {
            let node = &self.index.nodes()[at];
            return match node.kind {
                NodeKind::Function | NodeKind::Class => Ok(node.id.clone()),
                NodeKind::File if self.hashes.is_some_and(|h| h.contains_key(&node.id)) => {
                    Ok(node.id.clone())
                }
                _ => Err(format!(
                    "this is a {} of the project, not a function, class or source file",
                    node.kind.as_str()
                )),
            };
        }
        if !text.contains(['/', '#']) {
            match self.by_name.get(text).map(Vec::as_slice) {
                Some([id]) => return Ok(id.to_string()),
                Some(ids) if ids.len() > 1 => {
                    return Err(format!(
                        "{} functions have this name; write the id, like {}",
                        ids.len(),
                        ids[0]
                    ))
                }
                _ => {}
            }
        }
        Err("no function, class or source file of the project has this id".to_string())
    }

    /// Resolves any file, function, or class reference to its `GraphIndex`
    /// node index (by exact id, unique function/class name, or unique file name).
    pub(super) fn resolve_node(&self, raw: &str) -> Option<usize> {
        let trimmed = raw.trim().trim_start_matches("./");
        if trimmed.is_empty() {
            return None;
        }
        if let Some(at) = self.index.node_index(trimmed) {
            return Some(at);
        }
        if !trimmed.contains(['/', '#']) {
            if let Some([only]) = self.by_name.get(trimmed).map(Vec::as_slice) {
                return self.index.node_index(only);
            }
            let mut matched_file: Option<usize> = None;
            for (idx, node) in self.index.nodes().iter().enumerate() {
                if node.kind == NodeKind::File && node.name == trimmed {
                    if matched_file.is_some() {
                        return None;
                    }
                    matched_file = Some(idx);
                }
            }
            return matched_file;
        }
        None
    }

    /// Validates a 1-based line number against `node_idx`'s exact span or line
    /// count, rejecting 0, out-of-range lines, and `u64` values that overflow `u32`.
    pub(super) fn check_line(&self, node_idx: usize, line_no: u64) -> Option<u32> {
        let line = u32::try_from(line_no).ok()?;
        if line == 0 {
            return None;
        }
        let n = &self.index.nodes()[node_idx];
        match (n.start_line, n.end_line) {
            (Some(start), Some(end)) => (start..=end).contains(&line).then_some(line),
            _ => n.loc.and_then(|loc| (line <= loc).then_some(line)),
        }
    }

    /// The request a reference stands for, as `METHOD /path`, or why it
    /// stands for nothing.
    pub(super) fn request(&self, raw: &str) -> Result<(String, &BTreeSet<String>), String> {
        let mut words = raw.split_whitespace();
        let (Some(method), Some(path), None) = (words.next(), words.next(), words.next()) else {
            return Err("a request is written as a method and a path: POST /scans".to_string());
        };
        if !method.chars().all(|c| c.is_ascii_alphabetic()) {
            return Err("a request is written as a method and a path: POST /scans".to_string());
        }
        let method = method.to_uppercase();
        let path = normalize_path(path);
        for key in [format!("{method} {path}"), format!("* {path}")] {
            if let Some(files) = self.requests.get(&key) {
                return Ok((format!("{method} {path}"), files));
            }
        }
        Err("the scan found no request with this method and path".to_string())
    }

    /// The path of the file an id is in.
    pub(super) fn file_of(&self, id: &str) -> Option<String> {
        let at = self.index.node_index(id)?;
        let file = self.index.file_of(at)?;
        Some(self.index.nodes()[file].id.clone())
    }
}

/// An address with each part that changes written `*`, without the
/// server's address in front and without the query: `/scans/{id}/video`,
/// `/scans/:id/video` and `http://host/scans/${id}/video?x=1` are all
/// `/scans/*/video`.
pub(super) fn normalize_path(raw: &str) -> String {
    let mut path = raw.trim();
    for scheme in ["http://", "https://"] {
        if let Some(rest) = path.strip_prefix(scheme) {
            path = rest.find('/').map_or("", |at| &rest[at..]);
        }
    }
    let path = path.split(['?', '#']).next().unwrap_or("");
    let parts: Vec<&str> = path
        .split('/')
        .filter(|part| !part.is_empty())
        .map(|part| {
            let changes = part.contains('*')
                || part.starts_with(['{', ':', '<', '$', '['])
                || part.chars().all(|c| c.is_ascii_digit());
            if changes {
                "*"
            } else {
                part
            }
        })
        .collect();
    // A leading `*` is the server's address written as a variable
    // (`${BASE}/scans`), not a part of the path.
    let start = parts.iter().take_while(|part| **part == "*").count();
    let start = if start == parts.len() { 0 } else { start };
    format!("/{}", parts[start..].join("/"))
}
