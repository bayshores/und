//! The requests a web app sends to its server, one by one, with the
//! method and address each is sent with and the server code that answers
//! it. The desktop app draws one bridge for each.
//!
//! The graph keeps only that a function requests another
//! (`EdgeKind::Requests`) and on which line. The method and the address
//! are in the facts the scan read from each file, and the store keeps
//! those facts. So this module reads the facts back and fits requests to
//! routes with the same code the scan links them with
//! (`resolve/http.rs`). That needs no change to what the store keeps, and
//! a project scanned before this module existed works without a new scan.

use anyhow::Result;

use crate::model::{FileFacts, HttpUse};
use crate::resolve::def_ids;
use crate::resolve::http::{fit_requests, MOST_ROUTES};
use crate::store::Store;
use crate::view::GraphIndex;

/// A place in the code: the file, its part and the function around it.
/// The numbers point into the `GraphIndex` the requests were read with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CodePlace {
    /// The part of the file: its place in `GraphIndex::parts()`.
    pub part: usize,
    /// The file: its node index (`GraphIndex::nodes()`).
    pub file: usize,
    /// The function, method or class the line is in: its node index.
    /// `None` for a line outside of all of them.
    pub function: Option<usize>,
    /// The line, counted from 1.
    pub line: u32,
}

/// A web address the server answers, and the code that answers it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Route {
    pub place: CodePlace,
    /// `GET`, `POST`... `None` when the code does not say.
    pub method: Option<String>,
    /// The address as the server writes it, with each part that changes
    /// written `*`: `/scans/*/video`.
    pub path: String,
}

/// Whether the scan found the code that answers a request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RequestStatus {
    /// One route, or two in two servers, fit the request. Each is a link.
    Linked,
    /// No route in the project fits the request: it may go to another
    /// company's server, or to one this project does not hold.
    NoRoute,
    /// More routes fit the request than can be told apart, so none is
    /// linked. The graph has no edge for it either.
    TooManyRoutes,
}

/// One request a web app sends.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Request {
    /// Where the request is sent from.
    pub from: CodePlace,
    /// `GET`, `POST`... `None` when the code does not say.
    pub method: Option<String>,
    /// The address as the sender writes it, with each part that changes
    /// written `*`: `/api/scans/*`.
    pub path: String,
    /// The route that answers it when `status` is `Linked`, else `None`.
    pub route: Option<Route>,
    pub status: RequestStatus,
}

/// Every request of a project, and the routes nobody sends a request to.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Requests {
    /// Sorted by the sending file's path, then by line. A request that two
    /// routes fit is in the list twice, once with each route; it is a
    /// link of the graph each time. Two requests to the same route are two
    /// entries.
    pub requests: Vec<Request>,
    /// Routes that no request is linked to, sorted by path, then by line.
    pub unused_routes: Vec<Route>,
}

/// The requests of the project in `index`, read from `facts`: the facts of
/// each source file as the scan read them, as (path, facts). Files that are
/// not in `index` are left out.
pub fn find_requests(index: &GraphIndex, facts: &[(String, FileFacts)]) -> Requests {
    let mut facts: Vec<&(String, FileFacts)> = facts
        .iter()
        .filter(|(path, _)| index.has_file(path))
        .collect();
    facts.sort_by(|a, b| a.0.cmp(&b.0));
    let only_facts: Vec<(&str, Option<&FileFacts>)> = facts
        .iter()
        .map(|(path, facts)| (path.as_str(), Some(facts)))
        .collect();
    let ids: Vec<Vec<String>> = facts
        .iter()
        .map(|(path, facts)| def_ids(path, facts))
        .collect();

    // A place from one file's request or route.
    let place = |file: usize, found: &HttpUse| -> Option<CodePlace> {
        let path = &facts[file].0;
        let file_node = index.node_index(path)?;
        let function = found
            .in_def
            .and_then(|def| ids[file].get(def))
            .and_then(|id| index.node_index(id));
        Some(CodePlace {
            part: index.part_number_of(file_node)?,
            file: file_node,
            function,
            line: found.line,
        })
    };
    let route = |file: usize, number: usize| -> Option<Route> {
        let found = &facts[file].1.routes[number];
        Some(Route {
            place: place(file, found)?,
            method: found.method.clone(),
            path: found.path.clone(),
        })
    };

    let mut used = vec![Vec::new(); facts.len()];
    for (file, (_, facts)) in facts.iter().enumerate() {
        used[file] = vec![false; facts.routes.len()];
    }
    let mut requests = Vec::new();
    for fit in fit_requests(&only_facts) {
        let found = &facts[fit.file].1.requests[fit.request];
        let Some(from) = place(fit.file, found) else {
            continue;
        };
        let request = |route: Option<Route>, status| Request {
            from: from.clone(),
            method: found.method.clone(),
            path: found.path.clone(),
            route,
            status,
        };
        if fit.routes.len() > MOST_ROUTES {
            requests.push(request(None, RequestStatus::TooManyRoutes));
            continue;
        }
        let mut linked = false;
        for (file, number) in fit.routes {
            let Some(answer) = route(file, number) else {
                continue;
            };
            // Code that answers its own request is not a link, as in the
            // graph.
            if answer.place.file == from.file && answer.place.function == from.function {
                continue;
            }
            used[file][number] = true;
            linked = true;
            requests.push(request(Some(answer), RequestStatus::Linked));
        }
        if !linked {
            requests.push(request(None, RequestStatus::NoRoute));
        }
    }

    let mut unused_routes = Vec::new();
    for (file, routes) in used.iter().enumerate() {
        for (number, &used) in routes.iter().enumerate() {
            if !used {
                unused_routes.extend(route(file, number));
            }
        }
    }
    Requests {
        requests,
        unused_routes,
    }
}

/// `find_requests` for a project loaded from its store (`.und/graph.db`),
/// with `index` built from `store.load_graph()`. A file whose facts the
/// store keeps in a form this version cannot read is left out, so an old
/// store gives fewer requests, never an error.
pub fn requests_in_store(index: &GraphIndex, store: &Store) -> Result<Requests> {
    let facts: Vec<(String, FileFacts)> = store
        .cached_files()?
        .into_iter()
        .filter_map(|(path, file)| Some((path, serde_json::from_str(&file.facts_json).ok()?)))
        .collect();
    Ok(find_requests(index, &facts))
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;
    use crate::extract::extract;
    use crate::lang::{classify, FileClass};
    use crate::model::EdgeKind;
    use crate::resolve::{build_graph, ProjectFile};

    /// A web app in `web/` and a FastAPI server in `api/`.
    const SOURCES: &[(&str, &str)] = &[
        (
            "web/api.ts",
            "export async function listScans() {\n  return await fetch('/scans');\n}\n\
             export async function createScan() {\n  return await postJson('/api/scans', {});\n}\n\
             export async function openScan(id: string) {\n  return await fetch(`/scans/${id}`);\n}\n\
             export async function refreshScans() {\n  return await fetch('/scans');\n}\n\
             export async function readWeather() {\n  return await fetch('/weather/today');\n}\n",
        ),
        (
            "api/routes.py",
            "from fastapi import APIRouter\n\
             router = APIRouter(prefix=\"/scans\")\n\
             \n\
             @router.get(\"\")\n\
             def list_scans():\n    pass\n\
             \n\
             @router.post(\"\")\n\
             def create_scan():\n    pass\n\
             \n\
             @router.get(\"/{scan_id}\")\n\
             def get_scan(scan_id: str):\n    pass\n\
             \n\
             @router.delete(\"/{scan_id}\")\n\
             def delete_scan(scan_id: str):\n    pass\n",
        ),
    ];

    fn project_files(sources: &[(&str, &str)]) -> Vec<ProjectFile> {
        let mut files: Vec<ProjectFile> = sources
            .iter()
            .map(|(path, source)| {
                let class = classify(path).expect("test file has a known extension");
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
        files
    }

    fn facts_of(files: &[ProjectFile]) -> Vec<(String, FileFacts)> {
        files
            .iter()
            .filter_map(|file| Some((file.path.clone(), file.facts.clone()?)))
            .collect()
    }

    /// A request as text: `web/api.ts#listScans GET /scans -> api/routes.py#list_scans`.
    fn line_of(index: &GraphIndex, request: &Request) -> String {
        let name = |place: &CodePlace| {
            let node = place.function.unwrap_or(place.file);
            index.nodes()[node].id.clone()
        };
        let to = match (&request.route, request.status) {
            (Some(route), _) => format!("{} {}", route.path, name(&route.place)),
            (None, status) => format!("{status:?}"),
        };
        format!(
            "{} {} {} -> {to}",
            name(&request.from),
            request.method.as_deref().unwrap_or("?"),
            request.path,
        )
    }

    #[test]
    fn each_request_gets_its_method_path_and_the_code_that_answers_it() {
        let files = project_files(SOURCES);
        let index = GraphIndex::new(build_graph(Path::new("/none"), &files).graph);
        let found = find_requests(&index, &facts_of(&files));
        let lines: Vec<String> = found
            .requests
            .iter()
            .map(|request| line_of(&index, request))
            .collect();
        assert_eq!(
            lines,
            [
                // A matched request.
                "web/api.ts#listScans GET /scans -> /scans api/routes.py#list_scans",
                // The server puts its addresses under `/api`: still a fit.
                "web/api.ts#createScan POST /api/scans -> /scans api/routes.py#create_scan",
                // A path parameter on both sides.
                "web/api.ts#openScan GET /scans/* -> /scans/* api/routes.py#get_scan",
                // Two requests to the same route.
                "web/api.ts#refreshScans GET /scans -> /scans api/routes.py#list_scans",
                // A request no route answers.
                "web/api.ts#readWeather GET /weather/today -> NoRoute",
            ]
        );

        let first = &found.requests[0];
        assert_eq!(first.from.line, 2);
        let route = first.route.as_ref().unwrap();
        assert_eq!(route.method.as_deref(), Some("GET"));
        assert_eq!(route.place.line, 4);
        // The sender and the server are two parts.
        assert_ne!(first.from.part, route.place.part);
        assert_eq!(index.part_number_of(first.from.file), Some(first.from.part));

        // A route nobody calls.
        let unused: Vec<String> = found
            .unused_routes
            .iter()
            .map(|route| {
                let node = route.place.function.unwrap();
                format!(
                    "{} {} {}",
                    route.method.as_deref().unwrap_or("?"),
                    route.path,
                    index.nodes()[node].id
                )
            })
            .collect();
        assert_eq!(unused, ["DELETE /scans/* api/routes.py#delete_scan"]);

        // Every linked request is an edge of the graph, and every edge is
        // a linked request.
        let mut from_requests: Vec<(usize, usize)> = found
            .requests
            .iter()
            .filter_map(|request| {
                let route = request.route.as_ref()?;
                Some((request.from.function?, route.place.function?))
            })
            .collect();
        from_requests.sort();
        from_requests.dedup();
        let mut from_edges: Vec<(usize, usize)> = index
            .edges()
            .iter()
            .zip(index.edge_ends())
            .filter(|(edge, _)| edge.kind == EdgeKind::Requests)
            .map(|(_, &ends)| ends)
            .collect();
        from_edges.sort();
        assert_eq!(from_requests, from_edges);
    }

    #[test]
    fn a_request_that_too_many_routes_fit_is_marked_and_not_linked() {
        let files = project_files(&[
            (
                "web/api.ts",
                "export async function load() {\n  return await fetch('/items');\n}\n",
            ),
            ("a/server.py", "@app.get(\"/items\")\ndef a():\n    pass\n"),
            ("b/server.py", "@app.get(\"/items\")\ndef b():\n    pass\n"),
            ("c/server.py", "@app.get(\"/items\")\ndef c():\n    pass\n"),
        ]);
        let index = GraphIndex::new(build_graph(Path::new("/none"), &files).graph);
        let found = find_requests(&index, &facts_of(&files));
        assert_eq!(found.requests.len(), 1);
        assert_eq!(found.requests[0].status, RequestStatus::TooManyRoutes);
        assert_eq!(found.requests[0].route, None);
        assert_eq!(found.unused_routes.len(), 3);
    }

    #[test]
    fn a_file_gives_its_part_and_symbols_and_a_part_its_files() {
        let files = project_files(SOURCES);
        let index = GraphIndex::new(build_graph(Path::new("/none"), &files).graph);
        let file = index.node_index("api/routes.py").unwrap();
        let symbols: Vec<&str> = index
            .symbols_of_file(file)
            .into_iter()
            .map(|node| index.nodes()[node].name.as_str())
            .collect();
        assert_eq!(
            symbols,
            ["list_scans", "create_scan", "get_scan", "delete_scan"]
        );
        let part = index.part_number_of(file).unwrap();
        assert!(index.files_of_part(part).contains(&file));
        let web = index.node_index("web/api.ts").unwrap();
        assert_ne!(index.part_number_of(web), Some(part));
        // Not a file: nothing.
        let function = index.node_index("api/routes.py#get_scan").unwrap();
        assert!(index.symbols_of_file(function).is_empty());
        assert_eq!(index.part_number_of(function), None);
        assert!(index.files_of_part(index.parts().len()).is_empty());
    }

    #[test]
    fn a_project_loaded_from_its_store_gives_the_same_requests() {
        let root = std::env::temp_dir().join(format!("und-requests-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        for (path, source) in SOURCES {
            let file = root.join(path);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, source).unwrap();
        }
        let report = crate::scan(&crate::ScanOptions {
            root: root.clone(),
            db_path: None,
            force: false,
        })
        .unwrap();
        let store = Store::open(&report.db_path).unwrap();
        let index = GraphIndex::new(store.load_graph().unwrap());
        let loaded = requests_in_store(&index, &store).unwrap();

        let files = project_files(SOURCES);
        let fresh_index = GraphIndex::new(build_graph(Path::new("/none"), &files).graph);
        let fresh = find_requests(&fresh_index, &facts_of(&files));
        let lines = |index: &GraphIndex, found: &Requests| -> Vec<String> {
            found
                .requests
                .iter()
                .map(|request| line_of(index, request))
                .collect()
        };
        assert_eq!(lines(&index, &loaded), lines(&fresh_index, &fresh));
        assert_eq!(loaded.requests.len(), 5);
        assert_eq!(loaded.unused_routes.len(), 1);

        drop(store);
        let _ = std::fs::remove_dir_all(&root);
    }
}
