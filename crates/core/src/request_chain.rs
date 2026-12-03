//! The way of one request, function by function: from the function where
//! its part starts, through the calls that lead to the function that sends
//! it, to the function on the server that answers it.
//!
//! `route.rs` finds the way between files. Following one request needs
//! the functions on the way and the line in each where the next thing
//! happens, so that the app can show that line.

use std::collections::{BTreeMap, VecDeque};

use crate::model::{EdgeKind, NodeKind};
use crate::requests::Request;
use crate::view::GraphIndex;

/// How a stop leads on to the next one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Leads {
    /// It calls the next function on `line`.
    Calls,
    /// It writes the request and hands it to the next function on `line`,
    /// which sends it (`postJson('/scans')`).
    Hands,
    /// It sends the request on `line`.
    Sends,
    /// It answers the request: `line` is where it is defined. The last
    /// stop.
    Answers,
}

/// One function on the way.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChainStop {
    /// Its node index (`GraphIndex::nodes()`).
    pub node: usize,
    /// The node index of its file.
    pub file: usize,
    /// The line, counted from 1, where the next thing happens.
    pub line: u32,
    pub leads: Leads,
}

/// The way of one request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RequestChain {
    /// In order, the answering function last.
    pub stops: Vec<ChainStop>,
    /// `true` when the way begins at the start function asked for. `false`
    /// when no calls lead from there to the sender, and the way begins at
    /// the function that sends the request.
    pub from_start: bool,
}

/// What on a line sends a request when the address is not written there:
/// the body of a helper like `postJson(path)`.
const SENDS: &[&str] = &[
    "fetch(",
    "axios",
    "XMLHttpRequest",
    "$.ajax",
    "requests.",
    "httpx.",
    "urlopen(",
    "http.Get(",
    "http.Post(",
    "http.NewRequest",
    "reqwest::",
    ".send(",
];

/// The line in `text` from `first` to `last` (counted from 1) that sends a
/// request, if one does.
fn sending_line(text: &str, first: u32, last: u32) -> Option<u32> {
    text.lines()
        .enumerate()
        .map(|(number, line)| (number as u32 + 1, line))
        .filter(|&(number, _)| number >= first && number <= last)
        .find(|(_, line)| SENDS.iter().any(|mark| line.contains(mark)))
        .map(|(number, _)| number)
}

impl GraphIndex {
    fn is_function(&self, node: usize) -> bool {
        matches!(
            self.nodes().get(node).map(|node| node.kind),
            Some(NodeKind::Function | NodeKind::Class)
        )
    }

    /// The calls between functions, from each caller: (callee, line).
    fn calls_from(&self) -> BTreeMap<usize, Vec<(usize, u32)>> {
        let mut calls: BTreeMap<usize, Vec<(usize, u32)>> = BTreeMap::new();
        for (edge, &(from, to)) in self.edges().iter().zip(self.edge_ends()) {
            if edge.kind == EdgeKind::Calls && from != to {
                calls
                    .entry(from)
                    .or_default()
                    .push((to, edge.line.unwrap_or(0)));
            }
        }
        for list in calls.values_mut() {
            list.sort_unstable_by_key(|&(to, line)| (line, to));
        }
        calls
    }

    /// The fewest calls from `start` to `goal`: each function on the way
    /// with the line of its call to the next, `goal` not included. `None`
    /// when no calls lead there.
    fn call_path(
        calls: &BTreeMap<usize, Vec<(usize, u32)>>,
        start: usize,
        goal: usize,
    ) -> Option<Vec<(usize, u32)>> {
        let mut came_from: BTreeMap<usize, (usize, u32)> = BTreeMap::new();
        let mut queue = VecDeque::from([start]);
        let mut seen = std::collections::BTreeSet::from([start]);
        while let Some(at) = queue.pop_front() {
            if at == goal {
                let mut path = Vec::new();
                let mut node = goal;
                while let Some(&(before, line)) = came_from.get(&node) {
                    path.push((before, line));
                    node = before;
                }
                path.reverse();
                return Some(path);
            }
            for &(next, line) in calls.get(&at).map_or(&[][..], Vec::as_slice) {
                if seen.insert(next) {
                    came_from.insert(next, (at, line));
                    queue.push_back(next);
                }
            }
        }
        None
    }

    /// The way of `request`, from the function `start` (where its part
    /// starts) to the function or file that answers it. `source` reads a
    /// file's text by its path, to find the line that sends a request inside
    /// a helper. `None` when the request has no linked route.
    pub fn request_chain(
        &self,
        start: Option<usize>,
        request: &Request,
        source: &dyn Fn(&str) -> Option<String>,
    ) -> Option<RequestChain> {
        let sender = request.from.function.unwrap_or(request.from.file);
        let route = request.route.as_ref()?;
        let answer = route.place.function.unwrap_or(route.place.file);
        let file = |node: usize| self.file_of(node).unwrap_or(node);
        let calls = self.calls_from();

        let mut stops = Vec::new();
        let way = request.from.function.and_then(|sender_fn| {
            start
                .filter(|&start| self.is_function(start))
                .and_then(|start| Self::call_path(&calls, start, sender_fn))
        });
        let from_start = way.is_some();
        for (node, line) in way.unwrap_or_default() {
            stops.push(ChainStop {
                node,
                file: file(node),
                line,
                leads: Leads::Calls,
            });
        }

        // A request written in one function and sent by a helper it calls
        // on the same line: `postJson('/scans')`.
        let helper = request.from.function.and_then(|sender_fn| {
            calls
                .get(&sender_fn)
                .and_then(|list| {
                    list.iter()
                        .find(|&&(to, line)| line == request.from.line && self.is_function(to))
                })
                .map(|&(to, _)| to)
        });
        match helper {
            Some(helper) => {
                stops.push(ChainStop {
                    node: sender,
                    file: file(sender),
                    line: request.from.line,
                    leads: Leads::Hands,
                });
                let node = &self.nodes()[helper];
                let first = node.start_line.unwrap_or(1);
                let last = node.end_line.unwrap_or(first);
                let line = node
                    .path
                    .as_deref()
                    .and_then(source)
                    .and_then(|text| sending_line(&text, first, last))
                    .unwrap_or(first);
                stops.push(ChainStop {
                    node: helper,
                    file: file(helper),
                    line,
                    leads: Leads::Sends,
                });
            }
            None => stops.push(ChainStop {
                node: sender,
                file: file(sender),
                line: request.from.line,
                leads: Leads::Sends,
            }),
        }

        let line = route
            .place
            .function
            .and_then(|node| self.nodes()[node].start_line)
            .unwrap_or(route.place.line);
        stops.push(ChainStop {
            node: answer,
            file: file(answer),
            line,
            leads: Leads::Answers,
        });
        Some(RequestChain { stops, from_start })
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;
    use crate::extract::extract;
    use crate::lang::{classify, FileClass};
    use crate::requests::{find_requests, RequestStatus};
    use crate::resolve::{build_graph, ProjectFile};

    /// A web app that starts in `start`, writes its requests in `api.ts`
    /// and sends them with helpers in `client.ts`, and a FastAPI server.
    const SOURCES: &[(&str, &str)] = &[
        (
            "src/main.tsx",
            "import { createScan, listScans } from './api';\n\n\
             export async function start() {\n  const id = await createScan();\n  return id;\n}\n\n\
             start();\n",
        ),
        (
            "src/client.ts",
            "export async function getJson(path: string) {\n  const answer = await fetch(path);\n  return answer.json();\n}\n\n\
             export async function postJson(path: string) {\n  const base = 'x';\n  const answer = await fetch(path, { method: 'POST' });\n  return answer.json();\n}\n",
        ),
        (
            "src/api.ts",
            "import { getJson, postJson } from './client';\n\n\
             export function createScan() {\n  return postJson('/scans');\n}\n\n\
             export function listScans() {\n  return fetch('/scans');\n}\n",
        ),
        (
            "backend/app/scans.py",
            "from fastapi import APIRouter\n\nrouter = APIRouter(prefix=\"/scans\")\n\n\
             @router.post(\"\")\ndef create_scan():\n    return {}\n\n\
             @router.get(\"\")\ndef list_scans():\n    return []\n",
        ),
    ];

    fn index_and_requests() -> (GraphIndex, Vec<Request>) {
        let mut files: Vec<ProjectFile> = SOURCES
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
        let facts: Vec<_> = files
            .iter()
            .filter_map(|file| Some((file.path.clone(), file.facts.clone()?)))
            .collect();
        let index = GraphIndex::new(build_graph(Path::new("/none"), &files).graph);
        let requests = find_requests(&index, &facts)
            .requests
            .into_iter()
            .filter(|request| request.status == RequestStatus::Linked)
            .collect();
        (index, requests)
    }

    fn source(path: &str) -> Option<String> {
        SOURCES
            .iter()
            .find(|(name, _)| *name == path)
            .map(|(_, text)| text.to_string())
    }

    /// The stops as `name line leads`.
    fn said(index: &GraphIndex, chain: &RequestChain) -> Vec<String> {
        chain
            .stops
            .iter()
            .map(|stop| {
                format!(
                    "{} {}:{} {:?}",
                    index.nodes()[stop.node].name,
                    index.nodes()[stop.file].id,
                    stop.line,
                    stop.leads
                )
            })
            .collect()
    }

    fn request<'a>(requests: &'a [Request], index: &GraphIndex, sender: &str) -> &'a Request {
        requests
            .iter()
            .find(|request| {
                request
                    .from
                    .function
                    .is_some_and(|node| index.nodes()[node].name == sender)
            })
            .expect("the request is linked")
    }

    #[test]
    fn a_request_handed_to_a_helper_is_followed_from_the_start_to_the_server() {
        let (index, requests) = index_and_requests();
        let start = index.node_index("src/main.tsx#start");
        let chain = index
            .request_chain(start, request(&requests, &index, "createScan"), &source)
            .expect("a chain");
        assert!(chain.from_start);
        assert_eq!(
            said(&index, &chain),
            [
                "start src/main.tsx:4 Calls",
                "createScan src/api.ts:4 Hands",
                "postJson src/client.ts:8 Sends",
                "create_scan backend/app/scans.py:6 Answers",
            ]
        );
    }

    #[test]
    fn a_request_no_call_leads_to_begins_where_it_is_sent() {
        let (index, requests) = index_and_requests();
        let start = index.node_index("src/main.tsx#start");
        let chain = index
            .request_chain(start, request(&requests, &index, "listScans"), &source)
            .expect("a chain");
        assert!(!chain.from_start, "start never calls listScans");
        assert_eq!(
            said(&index, &chain),
            [
                "listScans src/api.ts:8 Sends",
                "list_scans backend/app/scans.py:10 Answers",
            ]
        );
    }

    #[test]
    fn without_the_helper_s_text_its_first_line_stands_for_the_send() {
        let (index, requests) = index_and_requests();
        let chain = index
            .request_chain(None, request(&requests, &index, "createScan"), &|_| None)
            .expect("a chain");
        assert!(!chain.from_start);
        assert_eq!(
            said(&index, &chain)[1],
            "postJson src/client.ts:6 Sends",
            "the line where postJson begins"
        );
    }

    #[test]
    fn top_level_route_without_named_function_can_be_followed() {
        let sources = [
            (
                "app/stores/docs.ts",
                "export async function listDocs() {\n  return await client.post('/documents.list');\n}\n",
            ),
            (
                "server/routes/documents.ts",
                "import Router from '@koa/router';\nconst router = new Router();\n\n\
                 router.post(\"documents.list\", async (ctx) => {\n  ctx.body = [];\n});\n",
            ),
        ];
        let mut files: Vec<ProjectFile> = sources
            .iter()
            .map(|(path, source)| {
                let class = classify(path).unwrap();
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
        let facts: Vec<_> = files
            .iter()
            .filter_map(|file| Some((file.path.clone(), file.facts.clone()?)))
            .collect();
        let index = GraphIndex::new(build_graph(Path::new("/none"), &files).graph);
        let reqs: Vec<Request> = find_requests(&index, &facts)
            .requests
            .into_iter()
            .filter(|request| request.status == RequestStatus::Linked)
            .collect();
        assert_eq!(reqs.len(), 1);
        let chain = index
            .request_chain(None, &reqs[0], &|_| None)
            .expect("top-level koa route can be followed");
        assert_eq!(
            said(&index, &chain),
            [
                "listDocs app/stores/docs.ts:2 Sends",
                "documents.ts server/routes/documents.ts:4 Answers",
            ]
        );
    }
}
