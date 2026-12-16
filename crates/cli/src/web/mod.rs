//! Local web server (`und web` / `und serve`) serving the interactive browser
//! canvas backed by `und-core` and `und-scene`.

mod api_desktop;
mod assets;
mod events;
mod scene_bridge;

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::thread;
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result};
use serde_json::{json, Value};
use und_core::impact::{
    self, format_claude_note, recent_commits, suggested_test_command, GIT_DID_NOT_RUN,
    NOT_A_COMMIT_NAME, NOT_A_GIT_PROJECT, NO_COMMITS_YET, NO_COMMIT_CALLED,
};
use und_core::lang::{classify, FileClass};
use und_core::layout_stack::{build_stack, stress_scene, SLAB};
use und_core::model::{EdgeKind, Graph, NodeKind};
use und_core::parts::PartKind;
use und_core::path_text;
use und_core::plain::plain_role_for_file;
use und_core::project_file;
use und_core::requests::{requests_in_store, Requests};
use und_core::store::Store;
use und_core::view::GraphIndex;
use und_core::walk;
use und_core::{scan, ScanOptions};

const INDEX_HTML: &str = include_str!("../../web/index.html");
const MAX_FILE_BYTES: u64 = 512 * 1024;
const MAX_BODY_BYTES: usize = 256 * 1024;
const MAX_HEADERS: usize = 64;
const MAX_FS_ENTRIES: usize = 500;
const MAX_EDGES_PER_KIND: usize = 120;
const MAX_FILES_PER_MODULE: usize = 24;
const WELCOME_STACK_MAX_BLOCKS: usize = 400;
const WELCOME_SAMPLE_FACES: usize = 150;

const MODULE_PALETTE: &[(&str, &str)] = &[
    ("#beace9", "terminal"),
    ("#94b9ed", "load"),
    ("#a8d8a8", "calc"),
    ("#e0bb8e", "report"),
    ("#97c7dd", "component"),
    ("#9dd9ca", "folder"),
];

pub struct WebOptions {
    pub root: Option<PathBuf>,
    pub db_path: Option<PathBuf>,
    pub host: String,
    pub port: u16,
    pub open_browser: bool,
}

#[derive(Clone)]
struct ProjectMeta {
    name: String,
    path: String,
    languages: Vec<String>,
    file_count: usize,
    module_count: usize,
    edge_count: usize,
}

impl ProjectMeta {
    fn to_json(&self) -> Value {
        json!({
            "name": self.name,
            "path": self.path,
            "languages": self.languages,
            "fileCount": self.file_count,
            "moduleCount": self.module_count,
            "edgeCount": self.edge_count,
        })
    }
}

#[derive(Clone)]
struct FileSymbol {
    name: String,
    kind: String,
    start_line: u32,
    end_line: Option<u32>,
    exported: bool,
    signature: Option<String>,
}

impl FileSymbol {
    fn to_json(&self) -> Value {
        json!({
            "name": self.name,
            "kind": self.kind,
            "startLine": self.start_line,
            "endLine": self.end_line,
            "exported": self.exported,
            "signature": self.signature,
        })
    }
}

struct ActiveWorkspace {
    root: PathBuf,
    canonical_root: PathBuf,
    db_path: Option<PathBuf>,
    revision: u64,
    meta: ProjectMeta,
    index: Arc<GraphIndex>,
    requests: Requests,
    commands: Option<und_core::commands::Commands>,
    explained: Option<und_core::explain::Explained>,
    scene_bridge: Mutex<scene_bridge::SceneBridge>,
    file_symbols: HashMap<String, Vec<FileSymbol>>,
    payload: String,
    files_payload: String,
}

struct ServerState {
    active: RwLock<Option<ActiveWorkspace>>,
    bind_host: String,
    repos_path: Option<PathBuf>,
    revision_seq: Arc<AtomicU64>,
}

impl ServerState {
    fn new(bind_host: String) -> Self {
        Self {
            active: RwLock::new(None),
            bind_host,
            repos_path: default_repos_json_path(),
            revision_seq: Arc::new(AtomicU64::new(0)),
        }
    }

    #[cfg(test)]
    fn new_for_test(bind_host: String, repos_path: Option<PathBuf>) -> Self {
        Self {
            active: RwLock::new(None),
            bind_host,
            repos_path,
            revision_seq: Arc::new(AtomicU64::new(0)),
        }
    }

    fn next_revision(&self) -> u64 {
        self.revision_seq.fetch_add(1, Ordering::SeqCst) + 1
    }

    fn open_workspace(&self, root: PathBuf, db_path: Option<PathBuf>) -> Result<String> {
        let canonical_root = fs::canonicalize(&root)
            .with_context(|| format!("could not find project folder `{}`", root.display()))?;
        if !canonical_root.is_dir() {
            anyhow::bail!("`{}` is not a folder", root.display());
        }
        let revision = self.next_revision();
        let scanned = scan_and_build_json(&canonical_root, db_path.clone(), revision)?;
        let payload = scanned.payload.clone();
        let bridge = scene_bridge::SceneBridge::new(
            scanned.meta.name.clone(),
            &scanned.index,
            &scanned.requests,
            scanned.commands.as_ref(),
            scanned.explained.as_ref(),
        );
        let workspace = ActiveWorkspace {
            root,
            canonical_root: canonical_root.clone(),
            db_path,
            revision,
            meta: scanned.meta,
            index: scanned.index,
            requests: scanned.requests,
            commands: scanned.commands,
            explained: scanned.explained,
            scene_bridge: Mutex::new(bridge),
            file_symbols: scanned.file_symbols,
            payload: scanned.payload,
            files_payload: scanned.files_payload,
        };
        let mut guard = self
            .active
            .write()
            .map_err(|_| anyhow::anyhow!("workspace state lock poisoned"))?;
        *guard = Some(workspace);
        drop(guard);

        if let Some(repos_path) = self.repos_path.as_deref() {
            let _ = record_recent_project(repos_path, &canonical_root);
        }
        Ok(payload)
    }

    fn rescan_active(&self) -> Result<Option<String>> {
        let target = {
            let guard = self
                .active
                .read()
                .map_err(|_| anyhow::anyhow!("workspace state lock poisoned"))?;
            guard.as_ref().map(|ws| {
                (
                    ws.root.clone(),
                    ws.canonical_root.clone(),
                    ws.db_path.clone(),
                )
            })
        };
        let Some((root, canonical_root, db_path)) = target else {
            return Ok(None);
        };
        let revision = self.next_revision();
        let scanned = scan_and_build_json(&canonical_root, db_path, revision)?;
        let payload = scanned.payload.clone();
        let mut guard = self
            .active
            .write()
            .map_err(|_| anyhow::anyhow!("workspace state lock poisoned"))?;
        if let Some(current) = guard.as_mut() {
            if current.canonical_root == canonical_root {
                current.root = root;
                current.revision = revision;
                current.meta = scanned.meta;
                current.index = scanned.index;
                current.file_symbols = scanned.file_symbols;
                current.payload = scanned.payload;
                current.files_payload = scanned.files_payload;
            }
        }
        Ok(Some(payload))
    }

    fn active_file_context(&self) -> Option<(PathBuf, u64, HashMap<String, Vec<FileSymbol>>)> {
        self.active.read().ok().and_then(|guard| {
            guard.as_ref().map(|ws| {
                (
                    ws.canonical_root.clone(),
                    ws.revision,
                    ws.file_symbols.clone(),
                )
            })
        })
    }

    fn active_changes_context(&self) -> Option<(PathBuf, u64, Arc<GraphIndex>)> {
        self.active.read().ok().and_then(|guard| {
            guard.as_ref().map(|ws| {
                (
                    ws.canonical_root.clone(),
                    ws.revision,
                    Arc::clone(&ws.index),
                )
            })
        })
    }

    fn graph_payload(&self) -> String {
        self.active
            .read()
            .ok()
            .and_then(|guard| guard.as_ref().map(|ws| ws.payload.clone()))
            .unwrap_or_else(empty_graph_json)
    }

    fn files_payload(&self) -> String {
        self.active
            .read()
            .ok()
            .and_then(|guard| guard.as_ref().map(|ws| ws.files_payload.clone()))
            .unwrap_or_else(empty_files_json)
    }

    fn active_canonical_root(&self) -> Option<PathBuf> {
        self.active
            .read()
            .ok()
            .and_then(|guard| guard.as_ref().map(|ws| ws.canonical_root.clone()))
    }

    fn active_root_display(&self) -> Option<String> {
        self.active
            .read()
            .ok()
            .and_then(|guard| guard.as_ref().map(|ws| ws.root.display().to_string()))
    }

    fn active_meta(&self) -> Option<ProjectMeta> {
        self.active
            .read()
            .ok()
            .and_then(|guard| guard.as_ref().map(|ws| ws.meta.clone()))
    }

    fn restore_last_workspace(&self, db_path: Option<PathBuf>) -> Option<PathBuf> {
        let last = read_last_web_project(self.repos_path.as_deref())?;
        match self.open_workspace(last.clone(), db_path) {
            Ok(_) => Some(last),
            Err(_) => None,
        }
    }
}

fn empty_graph_json() -> String {
    json!({
        "live": true,
        "opened": false,
        "revision": 0,
        "workspace": Value::Null,
        "root": Value::Null,
        "languages": [],
        "files": [],
        "projectFiles": [],
        "modules": [],
        "calls": [],
        "imports": [],
        "frontend": {
            "hasFrontend": false,
            "emptyReason": "Open a project to inspect frontend components and API routes.",
            "nodes": [],
            "edges": [],
            "traces": [],
            "routes": [],
        },
        "build": {
            "hasTemplates": false,
            "emptyReason": "Open a project to populate the node library from its functions.",
            "templates": [],
            "nodes": [],
            "edges": [],
        },
    })
    .to_string()
}

fn empty_files_json() -> String {
    json!({
        "opened": false,
        "revision": 0,
        "workspace": Value::Null,
        "files": [],
    })
    .to_string()
}

pub fn run(opts: WebOptions) -> Result<()> {
    let state = Arc::new(ServerState::new(opts.host.clone()));
    if let Some(root) = opts.root {
        state.open_workspace(root, opts.db_path)?;
    } else {
        let _ = state.restore_last_workspace(opts.db_path);
    }

    let addr = format!("{}:{}", opts.host, opts.port);
    let listener = TcpListener::bind(&addr)
        .with_context(|| format!("could not listen on {addr} (try another --port)"))?;
    let local_addr = listener.local_addr()?;
    let url = format!("http://{}:{}", opts.host, local_addr.port());

    println!("und web running at {url}");
    if let Some(root) = state.active_canonical_root() {
        println!("Project: {}", root.display());
    } else {
        println!("Project: none (open one from the browser)");
    }
    println!("Press Ctrl-C to stop.");

    if opts.open_browser {
        let _ = open_in_browser(&url);
    }

    for stream in listener.incoming() {
        let Ok(stream) = stream else { continue };
        let state = Arc::clone(&state);
        thread::spawn(move || {
            let _ = handle_connection(stream, &state);
        });
    }

    Ok(())
}

struct ScannedWorkspace {
    payload: String,
    files_payload: String,
    meta: ProjectMeta,
    index: Arc<GraphIndex>,
    requests: Requests,
    commands: Option<und_core::commands::Commands>,
    explained: Option<und_core::explain::Explained>,
    file_symbols: HashMap<String, Vec<FileSymbol>>,
}

fn scan_and_build_json(
    root: &Path,
    db_path: Option<PathBuf>,
    revision: u64,
) -> Result<ScannedWorkspace> {
    let report = scan(&ScanOptions {
        root: root.to_path_buf(),
        db_path: db_path.clone(),
        force: false,
    })?;
    let store = match db_path {
        Some(path) => Store::open(&path)?,
        None => Store::open(&report.db_path)?,
    };
    let graph = store.load_graph()?;
    let file_symbols = extract_file_symbols(&graph);
    let index = GraphIndex::new(graph.clone());
    let requests = requests_in_store(&index, &store).unwrap_or_default();
    let commands = und_core::commands::find_commands(&index, &store).ok();
    let explained = store.explained().ok().flatten();
    let mut payload = build_web_graph_with_context(root, &graph, Some(&requests), Some(&index));
    payload["revision"] = json!(revision);
    let files_payload = json!({
        "opened": true,
        "revision": revision,
        "workspace": payload["workspace"],
        "files": payload["projectFiles"],
    });
    let meta = ProjectMeta {
        name: payload["workspace"]
            .as_str()
            .unwrap_or("workspace")
            .to_string(),
        path: root.display().to_string(),
        languages: payload["languages"]
            .as_array()
            .map(|arr| {
                arr.iter()
                    .filter_map(|v| v.as_str().map(String::from))
                    .collect()
            })
            .unwrap_or_default(),
        file_count: payload["projectFiles"]
            .as_array()
            .map(|a| a.len())
            .unwrap_or(0),
        module_count: payload["modules"].as_array().map(|a| a.len()).unwrap_or(0),
        edge_count: payload["calls"].as_array().map(|a| a.len()).unwrap_or(0)
            + payload["imports"].as_array().map(|a| a.len()).unwrap_or(0),
    };
    Ok(ScannedWorkspace {
        payload: serde_json::to_string(&payload)?,
        files_payload: serde_json::to_string(&files_payload)?,
        meta,
        index: Arc::new(index),
        requests,
        commands,
        explained,
        file_symbols,
    })
}

fn extract_file_symbols(graph: &Graph) -> HashMap<String, Vec<FileSymbol>> {
    let mut map: HashMap<String, Vec<FileSymbol>> = HashMap::new();
    for node in &graph.nodes {
        if node.kind == NodeKind::File {
            continue;
        }
        let Some(path) = node.path.as_deref() else {
            continue;
        };
        let Some(start_line) = node.start_line else {
            continue;
        };
        let norm = path.replace('\\', "/");
        let kind = match node.kind {
            NodeKind::Function => "function",
            NodeKind::Class => "class",
            NodeKind::Data => "data",
            NodeKind::Module | NodeKind::File | NodeKind::Document | NodeKind::Config => continue,
        }
        .to_string();
        map.entry(norm).or_default().push(FileSymbol {
            name: node.name.clone(),
            kind,
            start_line,
            end_line: node.end_line,
            exported: node.exported,
            signature: node.signature.clone(),
        });
    }
    for syms in map.values_mut() {
        syms.sort_by(|a, b| {
            a.start_line
                .cmp(&b.start_line)
                .then_with(|| a.name.cmp(&b.name))
        });
    }
    map
}

struct HttpRequest {
    method: String,
    path: String,
    query: Option<String>,
    headers: HashMap<String, String>,
    body: Vec<u8>,
}

impl HttpRequest {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .get(&name.to_ascii_lowercase())
            .map(String::as_str)
    }

    fn json_body(&self) -> Result<Value> {
        if self.body.is_empty() {
            return Ok(Value::Null);
        }
        serde_json::from_slice(&self.body).context("invalid JSON request body")
    }
}

struct HttpResponse {
    status: &'static str,
    content_type: &'static str,
    body: Vec<u8>,
}

impl HttpResponse {
    fn html(status: &'static str, body: &[u8]) -> Self {
        Self {
            status,
            content_type: "text/html; charset=utf-8",
            body: body.to_vec(),
        }
    }

    fn json_raw(status: &'static str, body: String) -> Self {
        Self {
            status,
            content_type: "application/json; charset=utf-8",
            body: body.into_bytes(),
        }
    }

    fn json(status: &'static str, value: &Value) -> Self {
        Self::json_raw(status, value.to_string())
    }
}

#[derive(Debug, PartialEq, Eq)]
enum ParseError {
    BadRequest(&'static str),
    PayloadTooLarge,
}

fn parse_http_request<R: BufRead>(reader: &mut R) -> Result<Option<HttpRequest>, ParseError> {
    let mut request_line = String::new();
    let n = reader
        .read_line(&mut request_line)
        .map_err(|_| ParseError::BadRequest("failed to read request line"))?;
    if n == 0 {
        return Ok(None);
    }

    let mut parts = request_line.split_whitespace();
    let Some(method) = parts.next() else {
        return Err(ParseError::BadRequest("missing HTTP method"));
    };
    let Some(target) = parts.next() else {
        return Err(ParseError::BadRequest("missing request target"));
    };
    let (path, query) = match target.split_once('?') {
        Some((p, q)) => (p.to_string(), Some(q.to_string())),
        None => (target.to_string(), None),
    };

    let mut headers = HashMap::new();
    let mut header_line = String::new();
    for _ in 0..MAX_HEADERS {
        header_line.clear();
        let read = reader
            .read_line(&mut header_line)
            .map_err(|_| ParseError::BadRequest("failed to read headers"))?;
        if read == 0 || header_line == "\r\n" || header_line == "\n" {
            break;
        }
        if let Some((name, value)) = header_line.split_once(':') {
            headers.insert(name.trim().to_ascii_lowercase(), value.trim().to_string());
        }
    }

    let content_length = match headers.get("content-length") {
        Some(raw) => raw
            .parse::<usize>()
            .map_err(|_| ParseError::BadRequest("invalid Content-Length header"))?,
        None => 0,
    };
    if content_length > MAX_BODY_BYTES {
        return Err(ParseError::PayloadTooLarge);
    }

    let mut body = vec![0u8; content_length];
    if content_length > 0 {
        reader
            .read_exact(&mut body)
            .map_err(|_| ParseError::BadRequest("incomplete request body"))?;
    }

    Ok(Some(HttpRequest {
        method: method.to_string(),
        path,
        query,
        headers,
        body,
    }))
}

fn is_allowed_local_host(host: &str, bind_host: &str) -> bool {
    let host = host.trim().to_ascii_lowercase();
    let bare = if let Some(bracketed) = host.strip_prefix('[') {
        bracketed
            .split_once(']')
            .map(|(ip, _)| ip)
            .unwrap_or(host.as_str())
    } else {
        host.split_once(':')
            .map(|(h, _)| h)
            .unwrap_or(host.as_str())
    };
    let bind_lower = bind_host.trim().to_ascii_lowercase();
    matches!(bare, "localhost" | "127.0.0.1" | "::1")
        || (!bind_lower.is_empty() && bare == bind_lower)
}

fn origin_host(origin: &str) -> Option<&str> {
    let rest = origin
        .strip_prefix("http://")
        .or_else(|| origin.strip_prefix("https://"))?;
    let authority = rest.split('/').next()?;
    if authority.is_empty() {
        None
    } else {
        Some(authority)
    }
}

fn is_mutating_or_sensitive(req: &HttpRequest) -> bool {
    matches!(req.method.as_str(), "POST" | "PUT" | "DELETE" | "PATCH")
        || req.path == "/api/projects"
        || req.path == "/api/changes"
        || req.path.starts_with("/api/changes/")
        || req.path.starts_with("/api/fs/")
        || req.path.starts_with("/api/project/")
        || req.path.starts_with("/api/welcome/")
}

fn check_local_request(req: &HttpRequest, bind_host: &str) -> Result<(), &'static str> {
    if let Some(host) = req.header("host") {
        if !is_allowed_local_host(host, bind_host) {
            return Err("forbidden host");
        }
    }
    if is_mutating_or_sensitive(req) {
        if let Some(site) = req.header("sec-fetch-site") {
            if site.eq_ignore_ascii_case("cross-site") {
                return Err("cross-site request blocked");
            }
        }
        if let Some(origin) = req.header("origin") {
            let Some(host) = origin_host(origin) else {
                return Err("invalid origin header");
            };
            if !is_allowed_local_host(host, bind_host) {
                return Err("cross-origin request blocked");
            }
        }
    }
    Ok(())
}

fn dispatch_request(req: &HttpRequest, state: &ServerState) -> HttpResponse {
    if let Err(reason) = check_local_request(req, &state.bind_host) {
        return HttpResponse::json("403 Forbidden", &json!({ "error": reason }));
    }

    match (req.method.as_str(), req.path.as_str()) {
        ("GET", "/") | ("GET", "/index.html") => {
            HttpResponse::html("200 OK", INDEX_HTML.as_bytes())
        }
        ("GET", "/api/graph") => HttpResponse::json_raw("200 OK", state.graph_payload()),
        ("GET", "/api/files") => HttpResponse::json_raw("200 OK", state.files_payload()),
        ("GET", "/api/projects") => handle_projects_list(state),
        ("GET", "/api/welcome/stack") => handle_welcome_stack(state),
        ("GET", "/api/changes") => handle_changes(req, state),
        ("GET", "/api/changes/commits") => handle_changes_commits(state),
        ("POST", "/api/project/open") => handle_project_open(req, state),
        ("POST", "/api/project/pick") => handle_project_pick(req, state, pick_folder_native),
        ("GET", "/api/fs/list") => handle_fs_list(req, state),
        ("POST", "/api/rescan") => match state.rescan_active() {
            Ok(Some(body)) => HttpResponse::json_raw("200 OK", body),
            Ok(None) => {
                HttpResponse::json("400 Bad Request", &json!({ "error": "no project open" }))
            }
            Err(err) => HttpResponse::json(
                "500 Internal Server Error",
                &json!({ "error": err.to_string() }),
            ),
        },
        ("GET", "/api/file") => {
            let Some((canonical_root, revision, file_symbols)) = state.active_file_context() else {
                return HttpResponse::json("404 Not Found", &json!({ "error": "no project open" }));
            };
            let rel = req
                .query
                .as_deref()
                .and_then(|q| query_param(q, "path"))
                .unwrap_or_default();
            let (status, mut body) = read_project_file_response(&canonical_root, &rel);
            let norm_path = body["path"].as_str().unwrap_or(&rel);
            let symbols: Vec<Value> = file_symbols
                .get(norm_path)
                .map(|list| list.iter().map(FileSymbol::to_json).collect())
                .unwrap_or_default();
            body["revision"] = json!(revision);
            body["symbols"] = json!(symbols);
            HttpResponse::json(status, &body)
        }
        // --- 1:1 Desktop Sync: 3D Scene Engine, Themes, Syntax, Story, Quiz, Lights, Catch-Up, Search ---
        ("GET", "/api/scene/frame") => handle_scene_frame(req, state),
        ("POST", "/api/scene/input") => handle_scene_input(req, state),
        ("GET", "/api/session") => handle_session_route(state),
        ("GET", "/api/welcome/stack/frame") => handle_welcome_stack_frame(req, state),
        ("GET", "/api/settings") => {
            let sys_mode = parse_system_mode(req.query.as_deref());
            HttpResponse::json("200 OK", &api_desktop::handle_get_settings(sys_mode))
        }
        ("POST", "/api/settings") => {
            let sys_mode = parse_system_mode(req.query.as_deref());
            let body: Value = serde_json::from_slice(&req.body).unwrap_or_else(|_| json!({}));
            match api_desktop::handle_update_settings(&body, sys_mode) {
                Ok(v) => HttpResponse::json("200 OK", &v),
                Err(e) => HttpResponse::json("400 Bad Request", &json!({ "error": e.to_string() })),
            }
        }
        ("POST", "/api/settings/theme/import") => {
            let sys_mode = parse_system_mode(req.query.as_deref());
            let body: Value = serde_json::from_slice(&req.body).unwrap_or_else(|_| json!({}));
            match api_desktop::handle_import_theme(&body, sys_mode) {
                Ok(v) => HttpResponse::json("200 OK", &v),
                Err(e) => HttpResponse::json("400 Bad Request", &json!({ "error": e.to_string() })),
            }
        }
        ("GET", "/api/file/highlighted") => handle_file_highlighted_route(req, state),
        ("GET", "/api/pins") => handle_pins_route(state, None),
        ("POST", "/api/pins") => {
            let body: Value = serde_json::from_slice(&req.body).unwrap_or_else(|_| json!({}));
            handle_pins_route(state, Some(&body))
        }
        ("GET", "/api/pack") => handle_pack_route(req, state),
        ("GET", "/api/story") => handle_story_route(state),
        ("GET", "/api/quiz") => handle_quiz_route(req, state),
        ("GET", "/api/explain/status") => handle_explain_status_route(state),
        ("GET", "/api/lights") => handle_lights_route(state),
        ("POST", "/api/lights/mark") => handle_lights_mark_route(req, state),
        ("GET", "/api/catchup") => handle_catchup_route(state),
        ("GET", "/api/screenshots") => handle_screenshots_route(state),
        ("GET", "/api/search") => handle_search_route(req, state),
        ("POST", "/api/editor/open") => handle_editor_open_route(req, state),
        ("GET", path) if path.starts_with("/web/") || path.starts_with("/assets/") => {
            if let Some((bytes, mime)) = assets::get_asset(path) {
                HttpResponse {
                    status: "200 OK",
                    content_type: mime,
                    body: bytes.to_vec(),
                }
            } else {
                HttpResponse::json("404 Not Found", &json!({ "error": "asset not found" }))
            }
        }
        _ => HttpResponse::json(
            "404 Not Found",
            &json!({
                "error": "not found",
                "root": state.active_root_display(),
            }),
        ),
    }
}

fn parse_system_mode(query: Option<&str>) -> und_scene::theme::ThemeMode {
    match query.and_then(|q| query_param(q, "system")).as_deref() {
        Some("light") => und_scene::theme::ThemeMode::Light,
        _ => und_scene::theme::ThemeMode::Dark,
    }
}

fn active_theme_for_req(req: &HttpRequest) -> und_scene::theme::ThemeTokens {
    let sys_mode = parse_system_mode(req.query.as_deref());
    let settings = und_scene::theme::AppSettings::load();
    settings.resolve_theme(sys_mode)
}

fn handle_scene_frame(req: &HttpRequest, state: &ServerState) -> HttpResponse {
    let guard = match state.active.read() {
        Ok(g) => g,
        Err(_) => {
            return HttpResponse::json(
                "500 Internal Server Error",
                &json!({ "error": "lock poisoned" }),
            )
        }
    };
    let Some(ws) = guard.as_ref() else {
        return HttpResponse::json("404 Not Found", &json!({ "error": "no project open" }));
    };
    let w = req
        .query
        .as_deref()
        .and_then(|q| query_param(q, "w"))
        .and_then(|s| s.parse::<f32>().ok())
        .unwrap_or(1200.0)
        .max(200.0);
    let h = req
        .query
        .as_deref()
        .and_then(|q| query_param(q, "h"))
        .and_then(|s| s.parse::<f32>().ok())
        .unwrap_or(800.0)
        .max(200.0);
    let t = req
        .query
        .as_deref()
        .and_then(|q| query_param(q, "t"))
        .and_then(|s| s.parse::<f32>().ok())
        .unwrap_or(0.0);
    let reduce_motion = req
        .query
        .as_deref()
        .and_then(|q| query_param(q, "reduce_motion"))
        .map(|v| v == "1" || v == "true")
        .unwrap_or(false)
        || und_scene::theme::AppSettings::load().less_motion;
    let theme = active_theme_for_req(req);
    let mut bridge = ws.scene_bridge.lock().unwrap_or_else(|e| e.into_inner());
    let frame = bridge.render_frame(w, h, t, reduce_motion, &theme);
    HttpResponse::json(
        "200 OK",
        &json!({
            "frame": frame,
            "camera": bridge.engine.camera,
            "layout": bridge.engine.layout,
            "wording": bridge.engine.wording,
        }),
    )
}

fn handle_session_route(state: &ServerState) -> HttpResponse {
    let guard = state.active.read().ok();
    let ws = guard.as_ref().and_then(|g| g.as_ref());
    let val = api_desktop::handle_session(
        ws.map(|w| w.canonical_root.as_path()),
        ws.map(|w| w.meta.name.as_str()),
        ws.and_then(|w| w.explained.as_ref()),
    );
    HttpResponse::json("200 OK", &val)
}

fn handle_scene_input(req: &HttpRequest, state: &ServerState) -> HttpResponse {
    let guard = match state.active.read() {
        Ok(g) => g,
        Err(_) => {
            return HttpResponse::json(
                "500 Internal Server Error",
                &json!({ "error": "lock poisoned" }),
            )
        }
    };
    let Some(ws) = guard.as_ref() else {
        return HttpResponse::json("404 Not Found", &json!({ "error": "no project open" }));
    };
    let input: scene_bridge::SceneInput = match serde_json::from_slice(&req.body) {
        Ok(v) => v,
        Err(e) => return HttpResponse::json("400 Bad Request", &json!({ "error": e.to_string() })),
    };
    let theme = active_theme_for_req(req);
    let mut bridge = ws.scene_bridge.lock().unwrap_or_else(|e| e.into_inner());
    let out = bridge.apply_input(
        input,
        &ws.index,
        &ws.requests,
        ws.commands.as_ref(),
        ws.explained.as_ref(),
        &theme,
    );
    HttpResponse::json("200 OK", &out)
}

fn handle_welcome_stack_frame(req: &HttpRequest, state: &ServerState) -> HttpResponse {
    let w = req
        .query
        .as_deref()
        .and_then(|q| query_param(q, "w"))
        .and_then(|s| s.parse::<f32>().ok())
        .unwrap_or(520.0)
        .max(160.0);
    let h = req
        .query
        .as_deref()
        .and_then(|q| query_param(q, "h"))
        .and_then(|s| s.parse::<f32>().ok())
        .unwrap_or(420.0)
        .max(160.0);
    let turn = req
        .query
        .as_deref()
        .and_then(|q| query_param(q, "turn"))
        .and_then(|s| s.parse::<f32>().ok())
        .unwrap_or(32.0);
    let tilt = req
        .query
        .as_deref()
        .and_then(|q| query_param(q, "tilt"))
        .and_then(|s| s.parse::<f32>().ok())
        .unwrap_or(27.0);
    let theme = active_theme_for_req(req);

    let scene = state
        .active
        .read()
        .ok()
        .and_then(|g| {
            g.as_ref()
                .map(|ws| build_stack(&ws.index, None, WELCOME_STACK_MAX_BLOCKS))
        })
        .unwrap_or_else(|| stress_scene(WELCOME_SAMPLE_FACES));

    let frame = scene_bridge::render_welcome_stack_frame(&scene, w, h, turn, tilt, &theme);
    HttpResponse::json("200 OK", &json!({ "frame": frame }))
}

fn handle_file_highlighted_route(req: &HttpRequest, state: &ServerState) -> HttpResponse {
    let guard = match state.active.read() {
        Ok(g) => g,
        Err(_) => {
            return HttpResponse::json(
                "500 Internal Server Error",
                &json!({ "error": "lock poisoned" }),
            )
        }
    };
    let Some(ws) = guard.as_ref() else {
        return HttpResponse::json("404 Not Found", &json!({ "error": "no project open" }));
    };
    let rel = req
        .query
        .as_deref()
        .and_then(|q| query_param(q, "path"))
        .unwrap_or_default();
    if rel.is_empty() || rel.contains("..") {
        return HttpResponse::json("400 Bad Request", &json!({ "error": "invalid file path" }));
    }
    match api_desktop::handle_file_highlighted(
        &ws.canonical_root,
        ws.db_path.as_deref(),
        &ws.index,
        &rel,
    ) {
        Ok(mut v) => {
            let symbols: Vec<Value> = ws
                .file_symbols
                .get(&rel)
                .map(|list| list.iter().map(FileSymbol::to_json).collect())
                .unwrap_or_default();
            v["symbols"] = json!(symbols);
            HttpResponse::json("200 OK", &v)
        }
        Err(e) => HttpResponse::json("404 Not Found", &json!({ "error": e.to_string() })),
    }
}

fn handle_pins_route(state: &ServerState, body: Option<&Value>) -> HttpResponse {
    let guard = match state.active.read() {
        Ok(g) => g,
        Err(_) => {
            return HttpResponse::json(
                "500 Internal Server Error",
                &json!({ "error": "lock poisoned" }),
            )
        }
    };
    let Some(ws) = guard.as_ref() else {
        return HttpResponse::json("404 Not Found", &json!({ "error": "no project open" }));
    };
    match api_desktop::handle_pins(&ws.canonical_root, ws.db_path.as_deref(), body) {
        Ok(v) => HttpResponse::json("200 OK", &v),
        Err(e) => HttpResponse::json("400 Bad Request", &json!({ "error": e.to_string() })),
    }
}

fn handle_pack_route(req: &HttpRequest, state: &ServerState) -> HttpResponse {
    let guard = match state.active.read() {
        Ok(g) => g,
        Err(_) => {
            return HttpResponse::json(
                "500 Internal Server Error",
                &json!({ "error": "lock poisoned" }),
            )
        }
    };
    let Some(ws) = guard.as_ref() else {
        return HttpResponse::json("404 Not Found", &json!({ "error": "no project open" }));
    };
    let q = req
        .query
        .as_deref()
        .and_then(|q| query_param(q, "q"))
        .unwrap_or_default();
    HttpResponse::json(
        "200 OK",
        &api_desktop::handle_pack(&ws.canonical_root, ws.db_path.as_deref(), &ws.index, &q),
    )
}

fn handle_story_route(state: &ServerState) -> HttpResponse {
    let guard = match state.active.read() {
        Ok(g) => g,
        Err(_) => {
            return HttpResponse::json(
                "500 Internal Server Error",
                &json!({ "error": "lock poisoned" }),
            )
        }
    };
    let Some(ws) = guard.as_ref() else {
        return HttpResponse::json("404 Not Found", &json!({ "error": "no project open" }));
    };
    HttpResponse::json("200 OK", &api_desktop::handle_story(&ws.index))
}

fn handle_quiz_route(req: &HttpRequest, state: &ServerState) -> HttpResponse {
    let guard = match state.active.read() {
        Ok(g) => g,
        Err(_) => {
            return HttpResponse::json(
                "500 Internal Server Error",
                &json!({ "error": "lock poisoned" }),
            )
        }
    };
    let Some(ws) = guard.as_ref() else {
        return HttpResponse::json("404 Not Found", &json!({ "error": "no project open" }));
    };
    let seed = req
        .query
        .as_deref()
        .and_then(|q| query_param(q, "seed"))
        .and_then(|s| s.parse::<u64>().ok())
        .unwrap_or(1);
    HttpResponse::json("200 OK", &api_desktop::handle_quiz(&ws.index, seed))
}

fn handle_explain_status_route(state: &ServerState) -> HttpResponse {
    let guard = match state.active.read() {
        Ok(g) => g,
        Err(_) => {
            return HttpResponse::json(
                "500 Internal Server Error",
                &json!({ "error": "lock poisoned" }),
            )
        }
    };
    let Some(ws) = guard.as_ref() else {
        return HttpResponse::json("404 Not Found", &json!({ "error": "no project open" }));
    };
    HttpResponse::json(
        "200 OK",
        &api_desktop::handle_explain_status(&ws.canonical_root, ws.db_path.as_deref(), &ws.index),
    )
}

fn handle_lights_route(state: &ServerState) -> HttpResponse {
    let guard = match state.active.read() {
        Ok(g) => g,
        Err(_) => {
            return HttpResponse::json(
                "500 Internal Server Error",
                &json!({ "error": "lock poisoned" }),
            )
        }
    };
    let Some(ws) = guard.as_ref() else {
        return HttpResponse::json("404 Not Found", &json!({ "error": "no project open" }));
    };
    HttpResponse::json(
        "200 OK",
        &api_desktop::handle_lights(&ws.canonical_root, ws.db_path.as_deref(), &ws.index),
    )
}

fn handle_lights_mark_route(req: &HttpRequest, state: &ServerState) -> HttpResponse {
    let guard = match state.active.read() {
        Ok(g) => g,
        Err(_) => {
            return HttpResponse::json(
                "500 Internal Server Error",
                &json!({ "error": "lock poisoned" }),
            )
        }
    };
    let Some(ws) = guard.as_ref() else {
        return HttpResponse::json("404 Not Found", &json!({ "error": "no project open" }));
    };
    let body: Value = serde_json::from_slice(&req.body).unwrap_or_else(|_| json!({}));
    match api_desktop::handle_lights_mark(
        &ws.canonical_root,
        ws.db_path.as_deref(),
        &ws.index,
        &body,
    ) {
        Ok(v) => HttpResponse::json("200 OK", &v),
        Err(e) => HttpResponse::json("400 Bad Request", &json!({ "error": e.to_string() })),
    }
}

fn handle_catchup_route(state: &ServerState) -> HttpResponse {
    let guard = match state.active.read() {
        Ok(g) => g,
        Err(_) => {
            return HttpResponse::json(
                "500 Internal Server Error",
                &json!({ "error": "lock poisoned" }),
            )
        }
    };
    let Some(ws) = guard.as_ref() else {
        return HttpResponse::json("404 Not Found", &json!({ "error": "no project open" }));
    };
    HttpResponse::json(
        "200 OK",
        &api_desktop::handle_catchup(&ws.canonical_root, &ws.index),
    )
}

fn handle_screenshots_route(state: &ServerState) -> HttpResponse {
    let guard = match state.active.read() {
        Ok(g) => g,
        Err(_) => {
            return HttpResponse::json(
                "500 Internal Server Error",
                &json!({ "error": "lock poisoned" }),
            )
        }
    };
    let Some(ws) = guard.as_ref() else {
        return HttpResponse::json("404 Not Found", &json!({ "error": "no project open" }));
    };
    HttpResponse::json(
        "200 OK",
        &api_desktop::handle_list_screenshots(&ws.canonical_root, ws.db_path.as_deref()),
    )
}

fn handle_search_route(req: &HttpRequest, state: &ServerState) -> HttpResponse {
    let guard = match state.active.read() {
        Ok(g) => g,
        Err(_) => {
            return HttpResponse::json(
                "500 Internal Server Error",
                &json!({ "error": "lock poisoned" }),
            )
        }
    };
    let Some(ws) = guard.as_ref() else {
        return HttpResponse::json("404 Not Found", &json!({ "error": "no project open" }));
    };
    let q = req
        .query
        .as_deref()
        .and_then(|q| query_param(q, "q"))
        .unwrap_or_default();
    HttpResponse::json("200 OK", &api_desktop::handle_search(&ws.index, &q))
}

fn handle_editor_open_route(req: &HttpRequest, state: &ServerState) -> HttpResponse {
    let guard = match state.active.read() {
        Ok(g) => g,
        Err(_) => {
            return HttpResponse::json(
                "500 Internal Server Error",
                &json!({ "error": "lock poisoned" }),
            )
        }
    };
    let Some(ws) = guard.as_ref() else {
        return HttpResponse::json("404 Not Found", &json!({ "error": "no project open" }));
    };
    let body: Value = serde_json::from_slice(&req.body).unwrap_or_else(|_| json!({}));
    match api_desktop::handle_open_in_editor(&ws.canonical_root, &body) {
        Ok(v) => HttpResponse::json("200 OK", &v),
        Err(e) => HttpResponse::json("400 Bad Request", &json!({ "error": e.to_string() })),
    }
}

fn classify_changes_error(message: &str) -> &'static str {
    let lower = message.to_ascii_lowercase();
    if lower.contains(NOT_A_GIT_PROJECT) || lower.contains("not a git repository") {
        "not_git_repo"
    } else if lower.contains(NO_COMMITS_YET) {
        "no_commits_yet"
    } else if lower.contains(GIT_DID_NOT_RUN) {
        "git_missing"
    } else if lower.contains(NOT_A_COMMIT_NAME) || lower.contains(NO_COMMIT_CALLED) {
        "invalid_commit"
    } else {
        "error"
    }
}

fn handle_changes_commits(state: &ServerState) -> HttpResponse {
    let Some(canonical_root) = state.active_canonical_root() else {
        return HttpResponse::json("404 Not Found", &json!({ "error": "no project open" }));
    };
    let commits = recent_commits(&canonical_root);
    HttpResponse::json("200 OK", &json!({ "commits": commits }))
}

fn handle_changes(req: &HttpRequest, state: &ServerState) -> HttpResponse {
    let Some((canonical_root, revision, index)) = state.active_changes_context() else {
        return HttpResponse::json("404 Not Found", &json!({ "error": "no project open" }));
    };
    let since = req
        .query
        .as_deref()
        .and_then(|q| query_param(q, "since"))
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "HEAD".to_string());

    let commits = recent_commits(&canonical_root);
    match impact::changes_since(&canonical_root, &since) {
        Ok(changes) => {
            let result = index.impact(&since, &changes);
            let mut test_commands: BTreeMap<String, String> = BTreeMap::new();
            for test_path in &result.tests {
                test_commands.insert(
                    test_path.clone(),
                    suggested_test_command(&canonical_root, test_path),
                );
            }
            let mut claude_notes: BTreeMap<String, String> = BTreeMap::new();
            let mut file_roles: BTreeMap<String, String> = BTreeMap::new();
            for changed in &result.changed {
                claude_notes.insert(
                    changed.path.clone(),
                    format_claude_note(&result, Some(&changed.path)),
                );
                if let Some(node) = index.node_index(&changed.path).map(|i| &index.nodes()[i]) {
                    file_roles.insert(changed.path.clone(), plain_role_for_file(node));
                }
            }
            for affected in &result.affected {
                if !file_roles.contains_key(&affected.path) {
                    if let Some(node) = index.node_index(&affected.path).map(|i| &index.nodes()[i])
                    {
                        file_roles.insert(affected.path.clone(), plain_role_for_file(node));
                    }
                }
            }
            let status = if result.changed.is_empty() {
                "clean"
            } else {
                "has_changes"
            };
            HttpResponse::json(
                "200 OK",
                &json!({
                    "status": status,
                    "revision": revision,
                    "since": result.since,
                    "commits": commits,
                    "impact": result,
                    "testCommands": test_commands,
                    "claudeNotes": claude_notes,
                    "fileRoles": file_roles,
                }),
            )
        }
        Err(err) => {
            let message = err.to_string();
            let kind = classify_changes_error(&message);
            let http_status = if kind == "invalid_commit" {
                "400 Bad Request"
            } else {
                "200 OK"
            };
            HttpResponse::json(
                http_status,
                &json!({
                    "status": kind,
                    "revision": revision,
                    "since": since,
                    "commits": commits,
                    "error": message,
                }),
            )
        }
    }
}

fn user_home_dir() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        std::env::var_os("USERPROFILE")
            .or_else(|| std::env::var_os("HOME"))
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
    }
    #[cfg(not(windows))]
    {
        std::env::var_os("HOME")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
    }
}

fn default_repos_json_path() -> Option<PathBuf> {
    #[cfg(target_os = "macos")]
    {
        user_home_dir().map(|h| {
            h.join("Library")
                .join("Application Support")
                .join("und")
                .join("repos.json")
        })
    }
    #[cfg(target_os = "windows")]
    {
        std::env::var_os("APPDATA")
            .filter(|v| !v.is_empty())
            .map(|d| PathBuf::from(d).join("und").join("repos.json"))
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        std::env::var_os("XDG_CONFIG_HOME")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .or_else(|| user_home_dir().map(|h| h.join(".config")))
            .map(|d| d.join("und").join("repos.json"))
    }
}

fn expand_user_path(raw: &str) -> PathBuf {
    let trimmed = raw.trim();
    if trimmed == "~" {
        if let Some(home) = user_home_dir() {
            return home;
        }
    } else if let Some(rest) = trimmed
        .strip_prefix("~/")
        .or_else(|| trimmed.strip_prefix("~\\"))
    {
        if let Some(home) = user_home_dir() {
            return home.join(rest);
        }
    }
    PathBuf::from(trimmed)
}

fn folder_shortcuts(state: &ServerState) -> Vec<Value> {
    let mut shortcuts = Vec::new();
    let mut seen: BTreeSet<String> = BTreeSet::new();

    let mut push = |name: &str, path: PathBuf| {
        let canonical = fs::canonicalize(&path).unwrap_or(path);
        if !canonical.is_dir() {
            return;
        }
        let text = canonical.display().to_string();
        if seen.insert(text.clone()) {
            shortcuts.push(json!({ "name": name, "path": text }));
        }
    };

    if let Some(active) = state.active_canonical_root() {
        push("Active project", active);
    }
    if let Some(home) = user_home_dir() {
        push("Home", home);
    }
    if let Ok(cwd) = std::env::current_dir() {
        push("Current folder", cwd);
    }
    shortcuts
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn abbreviate_path(path: &Path) -> String {
    if let Some(home) = user_home_dir() {
        if let Ok(rel) = path.strip_prefix(&home) {
            return format!("~/{}", rel.display());
        }
    }
    path.display().to_string()
}

fn read_last_web_project(repos_path: Option<&Path>) -> Option<PathBuf> {
    let path = repos_path?;
    let raw = fs::read_to_string(path).ok()?;
    let doc: Value = serde_json::from_str(&raw).ok()?;
    let saved = doc
        .get("lastWebProject")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())?;
    let candidate = PathBuf::from(saved);
    candidate.is_dir().then_some(candidate)
}

#[derive(Default)]
struct DesktopRecentMeta {
    summary: Option<String>,
    opened_at: Option<u64>,
    explain_progress: Option<String>,
}

fn read_desktop_recent_meta(repos_path: Option<&Path>) -> HashMap<String, DesktopRecentMeta> {
    let mut map = HashMap::new();
    let Some(settings_path) = repos_path
        .and_then(Path::parent)
        .map(|d| d.join("settings.json"))
    else {
        return map;
    };
    let Ok(raw) = fs::read_to_string(settings_path) else {
        return map;
    };
    let Ok(doc) = serde_json::from_str::<Value>(&raw) else {
        return map;
    };
    let Some(list) = doc.get("recent_projects").and_then(Value::as_array) else {
        return map;
    };
    for item in list {
        let Some(path) = item.get("path").and_then(Value::as_str) else {
            continue;
        };
        let summary = item
            .get("summary")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned);
        let opened_at = item.get("opened_at").and_then(Value::as_u64);
        let explain_progress = item
            .get("explain_progress")
            .and_then(Value::as_str)
            .map(ToOwned::to_owned);
        map.insert(
            path.to_string(),
            DesktopRecentMeta {
                summary,
                opened_at,
                explain_progress,
            },
        );
    }
    map
}

fn read_recent_projects(repos_path: Option<&Path>, active_root: Option<&Path>) -> Vec<Value> {
    let Some(path) = repos_path else {
        return Vec::new();
    };
    let Ok(raw) = fs::read_to_string(path) else {
        return Vec::new();
    };
    let Ok(doc) = serde_json::from_str::<Value>(&raw) else {
        return Vec::new();
    };
    let Some(repos) = doc.get("repos").and_then(Value::as_object) else {
        return Vec::new();
    };

    let desktop_meta = read_desktop_recent_meta(repos_path);
    let active_str = active_root.map(|p| p.display().to_string());
    let mut entries: Vec<(bool, bool, u64, String, Value)> = Vec::new();

    for (key, val) in repos {
        let dir = Path::new(key);
        let exists = dir.is_dir();
        let is_git = exists && dir.join(".git").exists();
        let is_active = active_str.as_deref() == Some(key.as_str());
        let name = dir
            .file_name()
            .and_then(|s| s.to_str())
            .filter(|s| !s.is_empty())
            .unwrap_or(key.as_str())
            .to_string();
        let sort_key = name.to_ascii_lowercase();
        let repo_opened_at = val.get("openedAt").and_then(Value::as_u64);
        let desk = desktop_meta.get(key);
        let opened_at = match (repo_opened_at, desk.and_then(|d| d.opened_at)) {
            (Some(a), Some(b)) => Some(a.max(b)),
            (a, b) => a.or(b),
        };
        let summary = desk.and_then(|d| d.summary.clone());
        let explain_progress = desk
            .and_then(|d| d.explain_progress.clone())
            .unwrap_or_else(|| "none".to_string());
        let abbreviated = abbreviate_path(dir);

        entries.push((
            is_active,
            exists,
            opened_at.unwrap_or(0),
            sort_key,
            json!({
                "name": name,
                "path": key,
                "abbreviatedPath": abbreviated,
                "exists": exists,
                "isGit": is_git,
                "active": is_active,
                "openedAt": opened_at,
                "summary": summary,
                "explainProgress": explain_progress,
            }),
        ));
    }

    entries.sort_by(|a, b| {
        b.0.cmp(&a.0)
            .then_with(|| b.1.cmp(&a.1))
            .then_with(|| b.2.cmp(&a.2))
            .then_with(|| a.3.cmp(&b.3))
    });
    entries.into_iter().map(|(_, _, _, _, v)| v).collect()
}

fn record_recent_project(repos_path: &Path, canonical_root: &Path) -> Result<()> {
    let mut doc = fs::read_to_string(repos_path)
        .ok()
        .and_then(|raw| serde_json::from_str::<Value>(&raw).ok())
        .filter(Value::is_object)
        .unwrap_or_else(|| json!({ "repos": {} }));

    if !doc.get("repos").is_some_and(Value::is_object) {
        doc["repos"] = json!({});
    }

    let key = canonical_root.display().to_string();
    let now = unix_now();
    doc["lastWebProject"] = json!(key);
    let repos = doc["repos"]
        .as_object_mut()
        .expect("repos ensured to be an object");
    match repos.get_mut(&key) {
        Some(existing) if existing.is_object() => {
            existing["visited"] = json!(true);
            existing["openedAt"] = json!(now);
        }
        _ => {
            repos.insert(key, json!({ "visited": true, "openedAt": now }));
        }
    }

    if let Some(parent) = repos_path.parent() {
        fs::create_dir_all(parent)?;
    }
    let body = serde_json::to_string_pretty(&doc)?;
    let tmp = repos_path.with_extension(format!("json.tmp.{}", std::process::id()));
    fs::write(&tmp, body)?;
    fs::rename(&tmp, repos_path)?;
    Ok(())
}

fn handle_welcome_stack(state: &ServerState) -> HttpResponse {
    let candidate_root = state.active_canonical_root().or_else(|| {
        let recent = read_recent_projects(state.repos_path.as_deref(), None);
        recent
            .into_iter()
            .find(|p| p.get("exists").and_then(Value::as_bool) == Some(true))
            .and_then(|p| p.get("path").and_then(Value::as_str).map(PathBuf::from))
    });

    let from_project = candidate_root.and_then(|root| {
        let store = Store::open_existing_for_project(&root).ok()??;
        let graph = store.load_graph().ok()?;
        let index = GraphIndex::new(graph);
        let scene = build_stack(&index, None, WELCOME_STACK_MAX_BLOCKS);
        (scene.block_count() >= 4).then_some(scene)
    });

    let is_from_project = from_project.is_some();
    let scene = from_project.unwrap_or_else(|| stress_scene(WELCOME_SAMPLE_FACES));
    let height = scene.height();
    HttpResponse::json(
        "200 OK",
        &json!({
            "scene": scene,
            "height": height,
            "slab": SLAB,
            "fromProject": is_from_project,
        }),
    )
}

fn handle_projects_list(state: &ServerState) -> HttpResponse {
    let active_root = state.active_canonical_root();
    let active = state.active_meta().map(|m| m.to_json());
    let recent = read_recent_projects(state.repos_path.as_deref(), active_root.as_deref());
    let shortcuts = folder_shortcuts(state);
    let last_project =
        read_last_web_project(state.repos_path.as_deref()).map(|p| p.display().to_string());
    HttpResponse::json(
        "200 OK",
        &json!({
            "active": active,
            "recent": recent,
            "shortcuts": shortcuts,
            "lastProject": last_project,
        }),
    )
}

fn handle_project_open(req: &HttpRequest, state: &ServerState) -> HttpResponse {
    let body = match req.json_body() {
        Ok(val) => val,
        Err(err) => {
            return HttpResponse::json("400 Bad Request", &json!({ "error": err.to_string() }));
        }
    };
    let Some(raw_path) = body
        .get("path")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    else {
        return HttpResponse::json(
            "400 Bad Request",
            &json!({ "error": "missing project `path`" }),
        );
    };
    let db_path = body
        .get("db")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(expand_user_path);

    let candidate = expand_user_path(raw_path);
    if !candidate.exists() {
        return HttpResponse::json(
            "404 Not Found",
            &json!({ "error": format!("folder not found: {}", candidate.display()) }),
        );
    }
    if !candidate.is_dir() {
        return HttpResponse::json(
            "400 Bad Request",
            &json!({ "error": format!("not a folder: {}", candidate.display()) }),
        );
    }

    match state.open_workspace(candidate, db_path) {
        Ok(payload) => HttpResponse::json_raw("200 OK", payload),
        Err(err) => HttpResponse::json(
            "500 Internal Server Error",
            &json!({ "error": err.to_string() }),
        ),
    }
}

fn handle_fs_list(req: &HttpRequest, state: &ServerState) -> HttpResponse {
    let raw_path = req
        .query
        .as_deref()
        .and_then(|q| query_param(q, "path"))
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let show_hidden = req
        .query
        .as_deref()
        .and_then(|q| query_param(q, "showHidden"))
        .is_some_and(|v| v == "1" || v.eq_ignore_ascii_case("true"));

    let target = match raw_path {
        Some(p) => expand_user_path(&p),
        None => state
            .active_canonical_root()
            .and_then(|p| p.parent().map(Path::to_path_buf))
            .or_else(|| state.active_canonical_root())
            .or_else(user_home_dir)
            .or_else(|| std::env::current_dir().ok())
            .unwrap_or_else(|| PathBuf::from(".")),
    };

    if !target.exists() {
        return HttpResponse::json(
            "404 Not Found",
            &json!({ "error": format!("folder not found: {}", target.display()) }),
        );
    }
    if !target.is_dir() {
        return HttpResponse::json(
            "400 Bad Request",
            &json!({ "error": format!("not a folder: {}", target.display()) }),
        );
    }
    let canonical = fs::canonicalize(&target).unwrap_or(target);
    let read_dir = match fs::read_dir(&canonical) {
        Ok(rd) => rd,
        Err(err) => {
            return HttpResponse::json(
                "403 Forbidden",
                &json!({ "error": format!("cannot read folder: {err}") }),
            );
        }
    };

    let mut dirs: Vec<(String, Value)> = Vec::new();
    for entry in read_dir.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if !show_hidden && name.starts_with('.') {
            continue;
        }
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let is_git = path.join(".git").exists();
        let has_und = path.join(".und").exists();
        dirs.push((
            name.to_ascii_lowercase(),
            json!({
                "name": name,
                "path": path.display().to_string(),
                "isGit": is_git,
                "hasUnd": has_und,
            }),
        ));
    }

    dirs.sort_by(|a, b| a.0.cmp(&b.0));
    let truncated = dirs.len() > MAX_FS_ENTRIES;
    let entries: Vec<Value> = dirs
        .into_iter()
        .take(MAX_FS_ENTRIES)
        .map(|(_, v)| v)
        .collect();
    let parent = canonical.parent().map(|p| p.display().to_string());

    HttpResponse::json(
        "200 OK",
        &json!({
            "path": canonical.display().to_string(),
            "parent": parent,
            "isGit": canonical.join(".git").exists(),
            "hasUnd": canonical.join(".und").exists(),
            "truncated": truncated,
            "entries": entries,
            "shortcuts": folder_shortcuts(state),
        }),
    )
}

#[derive(Debug, PartialEq, Eq)]
enum FolderPickOutcome {
    Selected(PathBuf),
    Cancelled,
    Unavailable(String),
}

fn pick_folder_native() -> FolderPickOutcome {
    #[cfg(target_os = "macos")]
    {
        let output = std::process::Command::new("osascript")
            .args([
                "-e",
                r#"POSIX path of (choose folder with prompt "Open project folder")"#,
            ])
            .output();
        match output {
            Ok(out) if out.status.success() => {
                let path = String::from_utf8_lossy(&out.stdout).trim().to_string();
                if path.is_empty() {
                    FolderPickOutcome::Cancelled
                } else {
                    FolderPickOutcome::Selected(PathBuf::from(path))
                }
            }
            Ok(out) => {
                let err = String::from_utf8_lossy(&out.stderr);
                if err.contains("-128") || err.to_ascii_lowercase().contains("cancel") {
                    FolderPickOutcome::Cancelled
                } else {
                    FolderPickOutcome::Unavailable(err.trim().to_string())
                }
            }
            Err(err) => FolderPickOutcome::Unavailable(err.to_string()),
        }
    }
    #[cfg(target_os = "linux")]
    {
        if let Ok(out) = std::process::Command::new("zenity")
            .args([
                "--file-selection",
                "--directory",
                "--title=Open project folder",
            ])
            .output()
        {
            if out.status.success() {
                let path = String::from_utf8_lossy(&out.stdout).trim().to_string();
                return if path.is_empty() {
                    FolderPickOutcome::Cancelled
                } else {
                    FolderPickOutcome::Selected(PathBuf::from(path))
                };
            }
            if out.status.code() == Some(1) {
                return FolderPickOutcome::Cancelled;
            }
        }
        if let Ok(out) = std::process::Command::new("kdialog")
            .args(["--getexistingdirectory", "."])
            .output()
        {
            if out.status.success() {
                let path = String::from_utf8_lossy(&out.stdout).trim().to_string();
                return if path.is_empty() {
                    FolderPickOutcome::Cancelled
                } else {
                    FolderPickOutcome::Selected(PathBuf::from(path))
                };
            }
            return FolderPickOutcome::Cancelled;
        }
        FolderPickOutcome::Unavailable("neither zenity nor kdialog is installed".into())
    }
    #[cfg(target_os = "windows")]
    {
        let script = "Add-Type -AssemblyName System.Windows.Forms; $d = New-Object System.Windows.Forms.FolderBrowserDialog; if ($d.ShowDialog() -eq 'OK') { Write-Output $d.SelectedPath }";
        match std::process::Command::new("powershell")
            .args(["-NoProfile", "-Command", script])
            .output()
        {
            Ok(out) if out.status.success() => {
                let path = String::from_utf8_lossy(&out.stdout).trim().to_string();
                if path.is_empty() {
                    FolderPickOutcome::Cancelled
                } else {
                    FolderPickOutcome::Selected(PathBuf::from(path))
                }
            }
            Ok(out) => {
                FolderPickOutcome::Unavailable(String::from_utf8_lossy(&out.stderr).trim().into())
            }
            Err(err) => FolderPickOutcome::Unavailable(err.to_string()),
        }
    }
}

fn handle_project_pick<F>(req: &HttpRequest, state: &ServerState, picker: F) -> HttpResponse
where
    F: FnOnce() -> FolderPickOutcome,
{
    let should_open = req
        .json_body()
        .ok()
        .and_then(|v| v.get("open").and_then(Value::as_bool))
        .unwrap_or(false);

    match picker() {
        FolderPickOutcome::Cancelled => {
            HttpResponse::json("200 OK", &json!({ "cancelled": true, "path": Value::Null }))
        }
        FolderPickOutcome::Unavailable(reason) => HttpResponse::json(
            "501 Not Implemented",
            &json!({
                "error": format!("native folder picker unavailable: {reason}"),
                "fallback": "browser",
            }),
        ),
        FolderPickOutcome::Selected(path) => {
            let display = path.display().to_string();
            if should_open {
                match state.open_workspace(path, None) {
                    Ok(payload) => HttpResponse::json_raw("200 OK", payload),
                    Err(err) => HttpResponse::json(
                        "500 Internal Server Error",
                        &json!({ "error": err.to_string(), "path": display }),
                    ),
                }
            } else {
                HttpResponse::json("200 OK", &json!({ "cancelled": false, "path": display }))
            }
        }
    }
}

fn handle_connection(mut stream: TcpStream, state: &ServerState) -> Result<()> {
    let mut reader = BufReader::new(stream.try_clone()?);
    let req = match parse_http_request(&mut reader) {
        Ok(Some(req)) => req,
        Ok(None) => return Ok(()),
        Err(ParseError::BadRequest(msg)) => {
            let resp = HttpResponse::json("400 Bad Request", &json!({ "error": msg }));
            return write_response(&mut stream, resp.status, resp.content_type, &resp.body);
        }
        Err(ParseError::PayloadTooLarge) => {
            let resp = HttpResponse::json(
                "413 Payload Too Large",
                &json!({ "error": "request body too large" }),
            );
            return write_response(&mut stream, resp.status, resp.content_type, &resp.body);
        }
    };
    if req.method == "GET" && req.path == "/api/events" {
        if let Err(reason) = check_local_request(&req, &state.bind_host) {
            let resp = HttpResponse::json("403 Forbidden", &json!({ "error": reason }));
            return write_response(&mut stream, resp.status, resp.content_type, &resp.body);
        }
        let rev = Arc::clone(&state.revision_seq);
        events::stream_events(stream, rev, || {
            state
                .active
                .read()
                .ok()
                .and_then(|g| g.as_ref().map(|ws| ws.canonical_root.clone()))
        });
        return Ok(());
    }
    let response = dispatch_request(&req, state);
    write_response(
        &mut stream,
        response.status,
        response.content_type,
        &response.body,
    )
}

// Used only by HTTP wire-flow unit tests; in production `handle_connection`
// intercepts SSE (`/api/events`) before dispatching standard requests.
#[cfg(test)]
fn handle_stream<R: BufRead, W: Write>(
    reader: &mut R,
    writer: &mut W,
    state: &ServerState,
) -> Result<()> {
    let response = match parse_http_request(reader) {
        Ok(Some(req)) => dispatch_request(&req, state),
        Ok(None) => return Ok(()),
        Err(ParseError::BadRequest(msg)) => {
            HttpResponse::json("400 Bad Request", &json!({ "error": msg }))
        }
        Err(ParseError::PayloadTooLarge) => HttpResponse::json(
            "413 Payload Too Large",
            &json!({ "error": "request body too large" }),
        ),
    };
    write_response(
        writer,
        response.status,
        response.content_type,
        &response.body,
    )
}

fn write_response<W: Write>(
    stream: &mut W,
    status: &str,
    content_type: &str,
    body: &[u8],
) -> Result<()> {
    let header = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n",
        body.len()
    );
    stream.write_all(header.as_bytes())?;
    stream.write_all(body)?;
    stream.flush()?;
    Ok(())
}

/// Normalize a project-relative path into POSIX `/` form and reject unsafe
/// cross-platform inputs (absolute paths, drive letters, UNC paths, Windows
/// device names, alternate data streams, null bytes, or `..` traversal).
fn normalize_rel_path(raw: &str) -> Result<String> {
    if raw.is_empty() || raw.contains('\0') {
        anyhow::bail!("invalid file path");
    }
    if !path_text::is_plain(raw) {
        anyhow::bail!("unsupported or unsafe file path");
    }
    let posix = raw.replace('\\', "/");
    if posix.starts_with('/') {
        anyhow::bail!("absolute paths are not allowed");
    }
    if matches!(
        posix.as_bytes(),
        [drive, b':', ..] if drive.is_ascii_alphabetic()
    ) {
        anyhow::bail!("drive-qualified paths are not allowed");
    }

    let mut clean_parts: Vec<&str> = Vec::new();
    for part in posix.split('/') {
        match part {
            "" | "." => continue,
            ".." => anyhow::bail!("path traversal is not allowed"),
            seg => clean_parts.push(seg),
        }
    }
    if clean_parts.is_empty() {
        anyhow::bail!("invalid file path");
    }
    Ok(clean_parts.join("/"))
}

/// Strip Windows verbatim prefix (`\\?\`) for consistent cross-platform
/// path comparisons when comparing canonicalized paths.
fn strip_verbatim_prefix(path: &Path) -> PathBuf {
    let text = path.to_string_lossy();
    if let Some(rest) = text.strip_prefix("\\\\?\\") {
        PathBuf::from(rest)
    } else {
        path.to_path_buf()
    }
}

/// True when `candidate` lies inside `canonical_root` (handles Windows `\\?\`
/// prefixes and case-insensitive drive letters).
fn is_within_root(canonical_root: &Path, candidate: &Path) -> bool {
    if candidate.starts_with(canonical_root) {
        return true;
    }
    let root_clean = strip_verbatim_prefix(canonical_root);
    let cand_clean = strip_verbatim_prefix(candidate);
    #[cfg(windows)]
    {
        if cand_clean.starts_with(&root_clean) {
            return true;
        }
        let root_lower = root_clean.to_string_lossy().to_ascii_lowercase();
        let cand_lower = cand_clean.to_string_lossy().to_ascii_lowercase();
        if cand_lower == root_lower {
            return true;
        }
        let prefix = if root_lower.ends_with('\\') {
            root_lower
        } else {
            format!("{root_lower}\\")
        };
        cand_lower.starts_with(&prefix)
    }
    #[cfg(not(windows))]
    {
        cand_clean.starts_with(&root_clean)
    }
}

/// Resolve a project-relative path inside `canonical_root`, verifying that no
/// parent directory escapes the root and that the leaf is a regular file (never
/// a symlink).
fn resolve_project_file(canonical_root: &Path, rel_path: &str) -> Result<(String, PathBuf)> {
    let norm = normalize_rel_path(rel_path)?;
    let mut candidate = canonical_root.to_path_buf();
    for part in norm.split('/') {
        candidate.push(part);
    }

    // Verify the parent directory exists and stays inside `canonical_root`
    // before touching the leaf.
    let parent = candidate
        .parent()
        .ok_or_else(|| anyhow::anyhow!("invalid file path"))?;
    let canonical_parent =
        fs::canonicalize(parent).with_context(|| format!("file not found: {norm}"))?;
    if !is_within_root(canonical_root, &canonical_parent) {
        anyhow::bail!("path escapes project root");
    }

    let file_name = candidate
        .file_name()
        .ok_or_else(|| anyhow::anyhow!("invalid file path"))?;
    let safe_path = canonical_parent.join(file_name);

    // Check leaf metadata without following symlinks so symlinks are refused
    // explicitly even if their target lies inside the workspace.
    let meta =
        fs::symlink_metadata(&safe_path).with_context(|| format!("file not found: {norm}"))?;
    if meta.file_type().is_symlink() || !meta.file_type().is_file() {
        anyhow::bail!(project_file::LinkedFile(norm.clone()));
    }

    Ok((norm, safe_path))
}

#[cfg(test)]
fn read_project_file(canonical_root: &Path, rel_path: &str) -> Result<String> {
    let (norm, safe_path) = resolve_project_file(canonical_root, rel_path)?;
    match project_file::read(&safe_path, MAX_FILE_BYTES)? {
        Some(source) => Ok(source),
        None => anyhow::bail!("file not found: {norm}"),
    }
}

/// Read a project file and return `(http_status, json_body)` with structured
/// metadata for text, binary, oversized, symlinked, or missing files.
fn read_project_file_response(canonical_root: &Path, rel_path: &str) -> (&'static str, Value) {
    let (norm, safe_path) = match resolve_project_file(canonical_root, rel_path) {
        Ok(resolved) => resolved,
        Err(err) => {
            if err.downcast_ref::<project_file::LinkedFile>().is_some() {
                return (
                    "403 Forbidden",
                    json!({
                        "path": rel_path,
                        "source": Value::Null,
                        "binary": false,
                        "truncated": false,
                        "error": "Symlinks and non-regular files are not served",
                    }),
                );
            }
            let msg = err.to_string();
            let status = if msg.contains("escapes")
                || msg.contains("traversal")
                || msg.contains("unsafe")
                || msg.contains("absolute")
                || msg.contains("drive-qualified")
            {
                "403 Forbidden"
            } else if msg.contains("invalid file path") {
                "400 Bad Request"
            } else {
                "404 Not Found"
            };
            return (
                status,
                json!({
                    "path": rel_path,
                    "source": Value::Null,
                    "binary": false,
                    "truncated": false,
                    "error": msg,
                }),
            );
        }
    };

    let size = fs::symlink_metadata(&safe_path)
        .map(|m| m.len())
        .unwrap_or(0);
    let language = language_for_path(&norm);

    match project_file::read(&safe_path, MAX_FILE_BYTES) {
        Ok(Some(source)) => {
            let loc = if source.is_empty() {
                0
            } else {
                source.lines().count()
            };
            (
                "200 OK",
                json!({
                    "path": norm,
                    "source": source,
                    "size": size,
                    "loc": loc,
                    "language": language,
                    "binary": false,
                    "truncated": false,
                }),
            )
        }
        Ok(None) => (
            "404 Not Found",
            json!({
                "path": norm,
                "source": Value::Null,
                "size": size,
                "language": language,
                "binary": false,
                "truncated": false,
                "error": format!("file not found: {norm}"),
            }),
        ),
        Err(err) => {
            if err.downcast_ref::<project_file::NotText>().is_some() {
                (
                    "200 OK",
                    json!({
                        "path": norm,
                        "source": Value::Null,
                        "size": size,
                        "language": Value::Null,
                        "binary": true,
                        "truncated": false,
                        "error": "Binary file cannot be displayed as text",
                    }),
                )
            } else if err.downcast_ref::<project_file::TooLarge>().is_some() {
                (
                    "200 OK",
                    json!({
                        "path": norm,
                        "source": Value::Null,
                        "size": size,
                        "language": language,
                        "binary": false,
                        "truncated": true,
                        "error": format!("File is larger than {} KB", MAX_FILE_BYTES / 1024),
                    }),
                )
            } else if err.downcast_ref::<project_file::LinkedFile>().is_some() {
                (
                    "403 Forbidden",
                    json!({
                        "path": norm,
                        "source": Value::Null,
                        "size": size,
                        "language": language,
                        "binary": false,
                        "truncated": false,
                        "error": "Symlinks and non-regular files are not served",
                    }),
                )
            } else {
                (
                    "500 Internal Server Error",
                    json!({
                        "path": norm,
                        "source": Value::Null,
                        "size": size,
                        "language": language,
                        "binary": false,
                        "truncated": false,
                        "error": err.to_string(),
                    }),
                )
            }
        }
    }
}

fn language_for_path(posix_path: &str) -> Option<String> {
    match classify(posix_path)? {
        FileClass::Code(lang, _) => pretty_language(lang.as_str()).map(str::to_string),
        FileClass::OtherCode(name) => Some(name.to_string()),
        FileClass::Document => Some("Document".to_string()),
        FileClass::Config => Some("Config".to_string()),
    }
}

/// Collect all walked project files (respecting `.gitignore` and `und-core`
/// skip rules), merged with any files already in the graph so every project
/// file is discoverable even when module cards are capped.
fn collect_project_files(
    root: &Path,
    graph_file_paths: &BTreeSet<String>,
    in_module_paths: &HashMap<String, String>,
    file_locs: &HashMap<String, u32>,
    file_modules: &HashMap<String, String>,
) -> Vec<Value> {
    let mut entries: BTreeMap<String, (u64, Option<String>)> = BTreeMap::new();

    if root.is_dir() {
        if let Ok(found) = walk::walk(root) {
            for f in found {
                let norm = f.path.replace('\\', "/");
                let lang = language_for_path(&norm);
                entries.insert(norm, (f.size, lang));
            }
        }
    }

    for path in graph_file_paths {
        entries
            .entry(path.clone())
            .or_insert_with(|| (0, language_for_path(path)));
    }

    entries
        .into_iter()
        .map(|(path, (size, language))| {
            let file_id = in_module_paths.get(&path).cloned();
            let loc = file_locs.get(&path).copied();
            let module = file_modules
                .get(&path)
                .cloned()
                .unwrap_or_else(|| module_group_for_path(&path));
            json!({
                "path": path,
                "size": size,
                "loc": loc,
                "language": language,
                "module": module,
                "inGraph": file_id.is_some(),
                "id": file_id,
            })
        })
        .collect()
}

#[cfg(test)]
fn build_web_graph(root: &Path, graph: &Graph) -> Value {
    build_web_graph_with_context(root, graph, None, None)
}

fn build_web_graph_with_context(
    root: &Path,
    graph: &Graph,
    requests: Option<&Requests>,
    index: Option<&GraphIndex>,
) -> Value {
    let workspace = root
        .file_name()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("workspace")
        .to_string();

    // Map node_id -> (owning_file_path, symbol_name).
    let mut node_file: HashMap<&str, String> = HashMap::new();
    let mut node_name: HashMap<&str, &str> = HashMap::new();
    let mut languages: BTreeSet<String> = BTreeSet::new();
    let mut grouped_files: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut all_graph_files: BTreeSet<String> = BTreeSet::new();
    let mut file_locs: HashMap<String, u32> = HashMap::new();
    let mut file_modules: HashMap<String, String> = HashMap::new();

    for node in &graph.nodes {
        node_name.insert(node.id.as_str(), node.name.as_str());
        if let Some(path) = node.path.as_deref() {
            let norm = path.replace('\\', "/");
            if node.kind == NodeKind::File {
                if let Some(sub) = node.subkind.as_deref() {
                    if let Some(pretty) = pretty_language(sub) {
                        languages.insert(pretty.to_string());
                    }
                }
                if let Some(loc) = node.loc {
                    file_locs.insert(norm.clone(), loc);
                }
                let group = module_group_for_path(&norm);
                file_modules.insert(norm.clone(), group.clone());
                grouped_files.entry(group).or_default().push(norm.clone());
                all_graph_files.insert(norm.clone());
            }
            node_file.insert(node.id.as_str(), norm);
        }
    }

    // Assign stable IDs to files and build module cards.
    let mut path_to_id: HashMap<String, String> = HashMap::new();
    let mut files_json: Vec<Value> = Vec::new();
    let mut modules_json: Vec<Value> = Vec::new();

    let mut group_entries: Vec<(String, Vec<String>)> = grouped_files
        .into_iter()
        .map(|(k, mut v)| {
            v.sort();
            (k, v)
        })
        .collect();
    group_entries.sort_by(|a, b| a.0.cmp(&b.0));

    let cols = if group_entries.len() <= 4 {
        2
    } else if group_entries.len() <= 9 {
        3
    } else {
        4
    };
    let mut col_heights = vec![40_i32; cols];

    for (idx, (group_name, paths)) in group_entries.into_iter().enumerate() {
        let mut member_ids = Vec::new();
        for p in paths.into_iter().take(MAX_FILES_PER_MODULE) {
            let file_id = format!("f{}", files_json.len());
            path_to_id.insert(p.clone(), file_id.clone());
            files_json.push(json!({
                "id": file_id,
                "path": p,
                "source": Value::Null,
            }));
            member_ids.push(file_id);
        }

        if member_ids.is_empty() {
            continue;
        }

        // Place each module card into the shortest column to avoid overlap.
        let col = col_heights
            .iter()
            .enumerate()
            .min_by_key(|(_, h)| **h)
            .map(|(i, _)| i)
            .unwrap_or(0);
        let x = 40 + (col as i32) * 340;
        let y = col_heights[col];
        let expanded = member_ids.len() <= 8;
        let approx_height = if expanded {
            76 + (member_ids.len() as i32) * 34
        } else {
            72
        };
        col_heights[col] += approx_height + 44;

        let (color, icon) = MODULE_PALETTE[idx % MODULE_PALETTE.len()];
        modules_json.push(json!({
            "id": format!("m{idx}"),
            "name": group_name,
            "icon": icon,
            "color": color,
            "files": member_ids,
            "x": x,
            "y": y,
            "expanded": expanded,
        }));
    }

    let mut calls_json: Vec<Value> = Vec::new();
    let mut imports_json: Vec<Value> = Vec::new();
    let mut seen_calls: BTreeSet<(String, String, String)> = BTreeSet::new();
    let mut seen_imports: BTreeSet<(String, String)> = BTreeSet::new();

    for edge in &graph.edges {
        let Some(src_path) = node_file.get(edge.src.as_str()) else {
            continue;
        };
        let Some(dst_path) = node_file.get(edge.dst.as_str()) else {
            continue;
        };
        if src_path == dst_path {
            continue;
        }
        let (Some(from_id), Some(to_id)) = (path_to_id.get(src_path), path_to_id.get(dst_path))
        else {
            continue;
        };

        match edge.kind {
            EdgeKind::Calls | EdgeKind::Renders | EdgeKind::Requests => {
                if calls_json.len() >= MAX_EDGES_PER_KIND {
                    continue;
                }
                let dst_sym = node_name
                    .get(edge.dst.as_str())
                    .copied()
                    .unwrap_or(dst_path.as_str());
                let label = match edge.kind {
                    EdgeKind::Renders => format!("<{dst_sym} />"),
                    EdgeKind::Requests => dst_sym.to_string(),
                    _ => format!("{dst_sym}()"),
                };
                if seen_calls.insert((from_id.clone(), to_id.clone(), label.clone())) {
                    calls_json.push(json!({
                        "fromFile": from_id,
                        "toFile": to_id,
                        "label": label,
                        "line": edge.line.unwrap_or(1),
                    }));
                }
            }
            EdgeKind::Imports => {
                if imports_json.len() >= MAX_EDGES_PER_KIND {
                    continue;
                }
                if seen_imports.insert((from_id.clone(), to_id.clone())) {
                    let target_name = dst_path.rsplit('/').next().unwrap_or(dst_path.as_str());
                    imports_json.push(json!({
                        "fromFile": from_id,
                        "toFile": to_id,
                        "label": format!("import {target_name}"),
                        "line": edge.line.unwrap_or(1),
                    }));
                }
            }
            _ => {}
        }
    }

    let explore_path_to_id = path_to_id.clone();

    let frontend_payload = build_frontend_payload(
        graph,
        &node_file,
        &node_name,
        &mut path_to_id,
        &mut files_json,
        requests,
        index,
    );
    let build_payload = build_build_payload(graph, &node_file, &mut path_to_id, &mut files_json);

    let project_files = collect_project_files(
        root,
        &all_graph_files,
        &explore_path_to_id,
        &file_locs,
        &file_modules,
    );

    json!({
        "live": true,
        "opened": true,
        "workspace": workspace,
        "root": root.display().to_string(),
        "languages": languages.into_iter().collect::<Vec<_>>(),
        "files": files_json,
        "projectFiles": project_files,
        "modules": modules_json,
        "calls": calls_json,
        "imports": imports_json,
        "frontend": frontend_payload,
        "build": build_payload,
    })
}

fn ensure_file_id(
    path: &str,
    path_to_id: &mut HashMap<String, String>,
    files_json: &mut Vec<Value>,
) -> String {
    if let Some(existing) = path_to_id.get(path) {
        return existing.clone();
    }
    let file_id = format!("f{}", files_json.len());
    path_to_id.insert(path.to_string(), file_id.clone());
    files_json.push(json!({
        "id": file_id,
        "path": path,
        "source": Value::Null,
    }));
    file_id
}

fn is_ui_file_path(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    lower.ends_with(".tsx")
        || lower.ends_with(".jsx")
        || lower.ends_with(".vue")
        || lower.ends_with(".svelte")
}

fn build_frontend_payload(
    graph: &Graph,
    node_file: &HashMap<&str, String>,
    node_name: &HashMap<&str, &str>,
    path_to_id: &mut HashMap<String, String>,
    files_json: &mut Vec<Value>,
    requests: Option<&Requests>,
    index: Option<&GraphIndex>,
) -> Value {
    let mut component_files: BTreeSet<String> = BTreeSet::new();
    let mut client_files: BTreeSet<String> = BTreeSet::new();
    let mut api_files: BTreeSet<String> = BTreeSet::new();
    let mut backend_files: BTreeSet<String> = BTreeSet::new();

    // Collect WebApp folder prefixes from und-core parts when available.
    let web_app_folders: Vec<&str> = index
        .map(|idx| {
            idx.parts()
                .iter()
                .filter(|p| p.kind == PartKind::WebApp && !p.folder.is_empty())
                .map(|p| p.folder.as_str())
                .collect()
        })
        .unwrap_or_default();

    // Include UI component files by extension or WebApp part folder.
    for node in &graph.nodes {
        if node.kind == NodeKind::File {
            if let Some(path) = node.path.as_deref() {
                let norm = path.replace('\\', "/");
                if is_ui_file_path(&norm) || web_app_folders.iter().any(|f| norm.starts_with(f)) {
                    component_files.insert(norm);
                }
            }
        }
    }

    let mut edges_json: Vec<Value> = Vec::new();
    let mut routes_json: Vec<Value> = Vec::new();
    let mut traces_json: Vec<Value> = Vec::new();
    let mut seen_edges: BTreeSet<(String, String, String)> = BTreeSet::new();

    // 1. Collect Renders edges (UI component tree).
    for edge in &graph.edges {
        if edge.kind != EdgeKind::Renders {
            continue;
        }
        let (Some(src), Some(dst)) = (
            node_file.get(edge.src.as_str()),
            node_file.get(edge.dst.as_str()),
        ) else {
            continue;
        };
        component_files.insert(src.clone());
        component_files.insert(dst.clone());
        if src == dst {
            continue;
        }
        let from_id = ensure_file_id(src, path_to_id, files_json);
        let to_id = ensure_file_id(dst, path_to_id, files_json);
        let sym = node_name
            .get(edge.dst.as_str())
            .copied()
            .unwrap_or(dst.as_str());
        let label = format!("<{sym} />");
        if seen_edges.insert((from_id.clone(), to_id.clone(), label.clone())) {
            edges_json.push(json!({
                "fromFile": from_id,
                "toFile": to_id,
                "label": label,
                "kind": "render",
                "line": edge.line.unwrap_or(1),
                "handler": Value::Null,
                "traces": [],
            }));
        }
    }

    // 2. Collect HTTP requests & routes from und-core Requests when available,
    //    or fall back to EdgeKind::Requests in graph.edges.
    if let (Some(reqs), Some(idx)) = (requests, index) {
        let nodes = idx.nodes();
        for (req_idx, req) in reqs.requests.iter().take(40).enumerate() {
            let Some(from_path) = nodes
                .get(req.from.file)
                .and_then(|n| n.path.as_deref())
                .map(|p| p.replace('\\', "/"))
            else {
                continue;
            };
            client_files.insert(from_path.clone());
            let from_id = ensure_file_id(&from_path, path_to_id, files_json);
            let method = req.method.as_deref().unwrap_or("REQUEST");
            let label = format!("{method} {}", req.path);
            let trace_id = format!("req-{req_idx}");

            if let Some(route) = &req.route {
                if let Some(to_path) = nodes
                    .get(route.place.file)
                    .and_then(|n| n.path.as_deref())
                    .map(|p| p.replace('\\', "/"))
                {
                    api_files.insert(to_path.clone());
                    let to_id = ensure_file_id(&to_path, path_to_id, files_json);
                    let handler = route
                        .place
                        .function
                        .and_then(|f| nodes.get(f))
                        .map(|n| format!("{}()", n.name));
                    let edge_index = edges_json.len();
                    if seen_edges.insert((from_id.clone(), to_id.clone(), label.clone())) {
                        edges_json.push(json!({
                            "fromFile": from_id,
                            "toFile": to_id,
                            "label": label,
                            "kind": "request",
                            "line": req.from.line,
                            "handler": handler,
                            "traces": [trace_id],
                        }));
                    }
                    routes_json.push(json!({
                        "method": method,
                        "path": route.path,
                        "file": to_id,
                        "filePath": to_path,
                        "line": route.place.line,
                        "handler": handler,
                        "linked": true,
                    }));
                    traces_json.push(json!({
                        "id": trace_id,
                        "label": label,
                        "kind": "route",
                        "file": from_id,
                        "line": req.from.line,
                        "edgeIndices": [edge_index],
                    }));
                }
            }
        }
        for route in reqs.unused_routes.iter().take(40) {
            if let Some(to_path) = nodes
                .get(route.place.file)
                .and_then(|n| n.path.as_deref())
                .map(|p| p.replace('\\', "/"))
            {
                api_files.insert(to_path.clone());
                let to_id = ensure_file_id(&to_path, path_to_id, files_json);
                let handler = route
                    .place
                    .function
                    .and_then(|f| nodes.get(f))
                    .map(|n| format!("{}()", n.name));
                routes_json.push(json!({
                    "method": route.method.as_deref().unwrap_or("ANY"),
                    "path": route.path,
                    "file": to_id,
                    "filePath": to_path,
                    "line": route.place.line,
                    "handler": handler,
                    "linked": false,
                }));
            }
        }
    } else {
        for (req_idx, edge) in graph
            .edges
            .iter()
            .filter(|e| e.kind == EdgeKind::Requests)
            .take(40)
            .enumerate()
        {
            let (Some(src), Some(dst)) = (
                node_file.get(edge.src.as_str()),
                node_file.get(edge.dst.as_str()),
            ) else {
                continue;
            };
            client_files.insert(src.clone());
            api_files.insert(dst.clone());
            let from_id = ensure_file_id(src, path_to_id, files_json);
            let to_id = ensure_file_id(dst, path_to_id, files_json);
            let sym = node_name
                .get(edge.dst.as_str())
                .copied()
                .unwrap_or(dst.as_str());
            let label = sym.to_string();
            let trace_id = format!("req-{req_idx}");
            let edge_index = edges_json.len();
            if seen_edges.insert((from_id.clone(), to_id.clone(), label.clone())) {
                edges_json.push(json!({
                    "fromFile": from_id,
                    "toFile": to_id,
                    "label": label,
                    "kind": "request",
                    "line": edge.line.unwrap_or(1),
                    "handler": format!("{sym}()"),
                    "traces": [trace_id],
                }));
            }
            traces_json.push(json!({
                "id": trace_id,
                "label": label,
                "kind": "route",
                "file": from_id,
                "line": edge.line.unwrap_or(1),
                "edgeIndices": [edge_index],
            }));
        }
    }

    // 3. Connect components -> client files and API files -> backend files via Calls.
    for edge in &graph.edges {
        if edge.kind != EdgeKind::Calls {
            continue;
        }
        let (Some(src), Some(dst)) = (
            node_file.get(edge.src.as_str()),
            node_file.get(edge.dst.as_str()),
        ) else {
            continue;
        };
        if src == dst {
            continue;
        }
        let is_ui_to_client = component_files.contains(src) && client_files.contains(dst);
        let is_api_to_backend = api_files.contains(src)
            && !component_files.contains(dst)
            && !client_files.contains(dst);
        if !is_ui_to_client && !is_api_to_backend {
            continue;
        }
        if is_api_to_backend {
            backend_files.insert(dst.clone());
        }
        let from_id = ensure_file_id(src, path_to_id, files_json);
        let to_id = ensure_file_id(dst, path_to_id, files_json);
        let sym = node_name
            .get(edge.dst.as_str())
            .copied()
            .unwrap_or(dst.as_str());
        let label = format!("{sym}()");
        if seen_edges.insert((from_id.clone(), to_id.clone(), label.clone())) {
            edges_json.push(json!({
                "fromFile": from_id,
                "toFile": to_id,
                "label": label,
                "kind": "call",
                "line": edge.line.unwrap_or(1),
                "handler": Value::Null,
                "traces": [],
            }));
        }
    }

    // Deduplicate role membership: prefer component > client > api > backend.
    for p in &component_files {
        client_files.remove(p);
        api_files.remove(p);
        backend_files.remove(p);
    }
    for p in &client_files {
        api_files.remove(p);
        backend_files.remove(p);
    }
    for p in &api_files {
        backend_files.remove(p);
    }

    struct FrontendRole<'a> {
        id: &'a str,
        title: &'a str,
        icon: &'a str,
        color: &'a str,
        x: i32,
        files: &'a BTreeSet<String>,
    }

    let mut nodes_json: Vec<Value> = Vec::new();
    let roles = [
        FrontendRole {
            id: "component",
            title: "UI Components",
            icon: "component",
            color: "#97c7dd",
            x: 40,
            files: &component_files,
        },
        FrontendRole {
            id: "client",
            title: "API Client",
            icon: "exchange",
            color: "#94b9ed",
            x: 380,
            files: &client_files,
        },
        FrontendRole {
            id: "api",
            title: "Server Routes",
            icon: "terminal",
            color: "#e0bb8e",
            x: 720,
            files: &api_files,
        },
        FrontendRole {
            id: "backend",
            title: "Backend Logic",
            icon: "calc",
            color: "#a8d8a8",
            x: 1060,
            files: &backend_files,
        },
    ];

    for role in roles {
        if role.files.is_empty() {
            continue;
        }
        let file_ids: Vec<String> = role
            .files
            .iter()
            .take(MAX_FILES_PER_MODULE)
            .map(|p| ensure_file_id(p, path_to_id, files_json))
            .collect();
        nodes_json.push(json!({
            "id": format!("fe-{}", role.id),
            "name": role.title,
            "role": role.id,
            "icon": role.icon,
            "color": role.color,
            "files": file_ids,
            "x": role.x,
            "y": 40,
            "expanded": true,
        }));
    }

    let has_frontend = !nodes_json.is_empty();
    let empty_reason = if has_frontend {
        Value::Null
    } else {
        json!("No UI components, render links, or HTTP routes were detected in this project.")
    };

    json!({
        "hasFrontend": has_frontend,
        "emptyReason": empty_reason,
        "nodes": nodes_json,
        "edges": edges_json,
        "traces": traces_json,
        "routes": routes_json,
    })
}

fn build_build_payload(
    graph: &Graph,
    node_file: &HashMap<&str, String>,
    path_to_id: &mut HashMap<String, String>,
    files_json: &mut Vec<Value>,
) -> Value {
    const MAX_BUILD_TEMPLATES: usize = 24;

    // Count incoming/outgoing call edges per function node so connected
    // functions are prioritized for the Build library and initial canvas.
    let mut degree: HashMap<&str, usize> = HashMap::new();
    let mut call_pairs: Vec<(&str, &str)> = Vec::new();
    for edge in &graph.edges {
        if edge.kind == EdgeKind::Calls && edge.src != edge.dst {
            *degree.entry(edge.src.as_str()).or_default() += 1;
            *degree.entry(edge.dst.as_str()).or_default() += 1;
            call_pairs.push((edge.src.as_str(), edge.dst.as_str()));
        }
    }

    let mut candidates: Vec<_> = graph
        .nodes
        .iter()
        .filter(|n| n.kind == NodeKind::Function && n.path.is_some())
        .collect();
    candidates.sort_by(|a, b| {
        b.exported
            .cmp(&a.exported)
            .then_with(|| {
                degree
                    .get(b.id.as_str())
                    .copied()
                    .unwrap_or(0)
                    .cmp(&degree.get(a.id.as_str()).copied().unwrap_or(0))
            })
            .then_with(|| a.name.cmp(&b.name))
    });

    let mut templates_json: Vec<Value> = Vec::new();
    let mut fn_id_to_template: HashMap<&str, String> = HashMap::new();

    for (idx, func) in candidates.into_iter().take(MAX_BUILD_TEMPLATES).enumerate() {
        let Some(raw_path) = func.path.as_deref() else {
            continue;
        };
        let norm_path = raw_path.replace('\\', "/");
        let file_id = ensure_file_id(&norm_path, path_to_id, files_json);
        let tpl_id = format!("tpl-{idx}");
        let (color, icon) = MODULE_PALETTE[idx % MODULE_PALETTE.len()];
        fn_id_to_template.insert(func.id.as_str(), tpl_id.clone());
        templates_json.push(json!({
            "id": tpl_id,
            "name": func.name,
            "symbol": format!("{}()", func.name),
            "fileId": file_id,
            "filePath": norm_path,
            "line": func.start_line.unwrap_or(1),
            "exported": func.exported,
            "signature": func.signature,
            "icon": icon,
            "color": color,
            "input": "data",
            "output": "data",
        }));
    }

    // Build initial canvas from up to 4 templates, preferring connected pairs.
    let mut initial_nodes: Vec<Value> = Vec::new();
    let mut initial_edges: Vec<Value> = Vec::new();
    let mut tpl_to_node: HashMap<String, String> = HashMap::new();

    for (idx, tpl) in templates_json.iter().take(4).enumerate() {
        let node_id = format!("b{}", idx + 1);
        let tpl_id = tpl["id"].as_str().unwrap_or("").to_string();
        tpl_to_node.insert(tpl_id.clone(), node_id.clone());
        initial_nodes.push(json!({
            "id": node_id,
            "templateId": tpl_id,
            "name": tpl["name"],
            "symbol": tpl["symbol"],
            "icon": tpl["icon"],
            "color": tpl["color"],
            "files": [tpl["fileId"]],
            "input": "data",
            "output": "data",
            "x": 40 + (idx as i32) * 300,
            "y": 100,
            "expanded": false,
        }));
    }

    let mut seen_build_edges: BTreeSet<(String, String)> = BTreeSet::new();
    for (src, dst) in call_pairs {
        let (Some(src_tpl), Some(dst_tpl)) =
            (fn_id_to_template.get(src), fn_id_to_template.get(dst))
        else {
            continue;
        };
        let (Some(from_node), Some(to_node)) = (tpl_to_node.get(src_tpl), tpl_to_node.get(dst_tpl))
        else {
            continue;
        };
        if from_node != to_node && seen_build_edges.insert((from_node.clone(), to_node.clone())) {
            initial_edges.push(json!({
                "from": from_node,
                "to": to_node,
                "label": node_file.get(dst).map(|_| "calls").unwrap_or("data"),
            }));
        }
    }

    let has_templates = !templates_json.is_empty();
    let empty_reason = if has_templates {
        Value::Null
    } else {
        json!("No functions were parsed in this project.")
    };

    json!({
        "hasTemplates": has_templates,
        "emptyReason": empty_reason,
        "templates": templates_json,
        "nodes": initial_nodes,
        "edges": initial_edges,
    })
}

fn module_group_for_path(path: &str) -> String {
    let parts: Vec<&str> = path.split('/').collect();
    match parts.len() {
        0 | 1 => "Root".to_string(),
        2 => parts[0].to_string(),
        3 => format!("{}/{}", parts[0], parts[1]),
        _ => format!("{}/{}/{}", parts[0], parts[1], parts[2]),
    }
}

fn pretty_language(subkind: &str) -> Option<&'static str> {
    match subkind.to_ascii_lowercase().as_str() {
        "rust" | "rs" => Some("Rust"),
        "typescript" | "ts" | "tsx" => Some("TypeScript"),
        "javascript" | "js" | "jsx" => Some("JavaScript"),
        "python" | "py" => Some("Python"),
        "go" => Some("Go"),
        _ => None,
    }
}

fn query_param(query: &str, key: &str) -> Option<String> {
    for pair in query.split('&') {
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        if k == key {
            return Some(percent_decode(v));
        }
    }
    None
}

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            b'%' if i + 2 < bytes.len() => {
                if let (Some(h), Some(l)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2])) {
                    out.push((h << 4) | l);
                    i += 3;
                } else {
                    out.push(b'%');
                    i += 1;
                }
            }
            b => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn open_in_browser(url: &str) -> Result<()> {
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open").arg(url).spawn()?;
    }
    #[cfg(target_os = "linux")]
    {
        std::process::Command::new("xdg-open").arg(url).spawn()?;
    }
    #[cfg(target_os = "windows")]
    {
        std::process::Command::new("cmd")
            .args(["/C", "start", "", url])
            .spawn()?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use und_core::model::{Confidence, Edge, Node};

    #[test]
    fn percent_decode_handles_paths_and_spaces() {
        assert_eq!(percent_decode("src%2Fmy+file.rs"), "src/my file.rs");
        assert_eq!(
            query_param("a=1&path=crates%2Fcore%2Fsrc%2Flib.rs", "path").as_deref(),
            Some("crates/core/src/lib.rs")
        );
    }

    #[test]
    fn read_project_file_blocks_traversal() {
        let dir = std::env::temp_dir().join(format!("und-web-test-{}", std::process::id()));
        let _ = fs::create_dir_all(&dir);
        let file = dir.join("hello.rs");
        fs::write(&file, "fn main() {}\n").unwrap();
        let canonical = fs::canonicalize(&dir).unwrap();

        assert_eq!(
            read_project_file(&canonical, "hello.rs").unwrap(),
            "fn main() {}\n"
        );
        assert!(read_project_file(&canonical, "../etc/passwd").is_err());
        assert!(read_project_file(&canonical, "/etc/passwd").is_err());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn build_web_graph_maps_modules_and_calls() {
        let graph = Graph {
            nodes: vec![
                Node {
                    id: "src/a.py".into(),
                    kind: NodeKind::File,
                    subkind: Some("python".into()),
                    name: "a.py".into(),
                    path: Some("src/a.py".into()),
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
                Node {
                    id: "src/b.py".into(),
                    kind: NodeKind::File,
                    subkind: Some("python".into()),
                    name: "b.py".into(),
                    path: Some("src/b.py".into()),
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
                Node {
                    id: "src/b.py#helper".into(),
                    kind: NodeKind::Function,
                    subkind: None,
                    name: "helper".into(),
                    path: Some("src/b.py".into()),
                    start_line: Some(1),
                    end_line: Some(3),
                    parent: Some("src/b.py".into()),
                    exported: true,
                    signature: None,
                    doc: None,
                    summary: None,
                    loc: Some(3),
                    body_hash: None,
                },
            ],
            edges: vec![Edge {
                src: "src/a.py".into(),
                dst: "src/b.py#helper".into(),
                kind: EdgeKind::Calls,
                confidence: Confidence::Exact,
                line: Some(2),
            }],
            ..Graph::default()
        };

        let val = build_web_graph(Path::new("/tmp/demo-proj"), &graph);
        assert_eq!(val["live"], true);
        assert_eq!(val["opened"], true);
        assert_eq!(val["workspace"], "demo-proj");
        assert_eq!(val["languages"], json!(["Python"]));
        assert_eq!(val["files"].as_array().unwrap().len(), 2);
        assert_eq!(val["modules"].as_array().unwrap().len(), 1);
        assert_eq!(val["calls"].as_array().unwrap().len(), 1);
        assert_eq!(val["calls"][0]["label"], "helper()");
    }

    fn make_req(raw: &str) -> HttpRequest {
        let mut cursor = std::io::Cursor::new(raw.as_bytes());
        parse_http_request(&mut cursor).unwrap().unwrap()
    }

    #[test]
    fn parse_http_request_reads_headers_query_and_json_body() {
        let body = r#"{"path":"/tmp/demo"}"#;
        let raw = format!(
            "POST /api/project/open?foo=bar HTTP/1.1\r\nHost: 127.0.0.1:3847\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}",
            body.len(),
            body
        );
        let req = make_req(&raw);
        assert_eq!(req.method, "POST");
        assert_eq!(req.path, "/api/project/open");
        assert_eq!(req.query.as_deref(), Some("foo=bar"));
        assert_eq!(req.header("host"), Some("127.0.0.1:3847"));
        assert_eq!(req.header("Content-Type"), Some("application/json"));
        assert_eq!(req.json_body().unwrap(), json!({ "path": "/tmp/demo" }));
    }

    #[test]
    fn parse_http_request_rejects_oversized_and_invalid_content_length() {
        let too_big = format!(
            "POST /api/rescan HTTP/1.1\r\nContent-Length: {}\r\n\r\n",
            MAX_BODY_BYTES + 1
        );
        let mut cursor = std::io::Cursor::new(too_big.as_bytes());
        assert_eq!(
            parse_http_request(&mut cursor).err(),
            Some(ParseError::PayloadTooLarge)
        );

        let bad_len = "POST /api/rescan HTTP/1.1\r\nContent-Length: nope\r\n\r\n";
        let mut cursor = std::io::Cursor::new(bad_len.as_bytes());
        assert!(matches!(
            parse_http_request(&mut cursor),
            Err(ParseError::BadRequest(_))
        ));
    }

    #[test]
    fn local_request_guard_allows_localhost_and_blocks_cross_origin() {
        let state = ServerState::new_for_test("127.0.0.1".into(), None);

        // Allowed localhost hosts and origins
        for host in ["127.0.0.1:3847", "localhost:3847", "[::1]:3847"] {
            let req = make_req(&format!("GET /api/graph HTTP/1.1\r\nHost: {host}\r\n\r\n"));
            assert_eq!(dispatch_request(&req, &state).status, "200 OK");
        }

        // Foreign Host header is blocked (DNS rebinding protection)
        let bad_host = make_req("GET /api/graph HTTP/1.1\r\nHost: evil.example:3847\r\n\r\n");
        assert_eq!(dispatch_request(&bad_host, &state).status, "403 Forbidden");

        // Cross-origin POST is blocked
        let bad_origin = make_req(
            "POST /api/rescan HTTP/1.1\r\nHost: 127.0.0.1:3847\r\nOrigin: https://evil.example\r\n\r\n",
        );
        assert_eq!(
            dispatch_request(&bad_origin, &state).status,
            "403 Forbidden"
        );

        // Cross-site Sec-Fetch-Site on POST is blocked
        let cross_site = make_req(
            "POST /api/rescan HTTP/1.1\r\nHost: 127.0.0.1:3847\r\nSec-Fetch-Site: cross-site\r\n\r\n",
        );
        assert_eq!(
            dispatch_request(&cross_site, &state).status,
            "403 Forbidden"
        );

        // Cross-origin GET on sensitive /api/fs/ path is blocked
        let bad_fs = make_req(
            "GET /api/fs/list HTTP/1.1\r\nHost: 127.0.0.1:3847\r\nOrigin: https://evil.example\r\n\r\n",
        );
        assert_eq!(dispatch_request(&bad_fs, &state).status, "403 Forbidden");

        // Same-origin POST and no-Origin CLI POST pass the guard (reach 400 "no project open")
        let same_origin = make_req(
            "POST /api/rescan HTTP/1.1\r\nHost: 127.0.0.1:3847\r\nOrigin: http://localhost:3847\r\n\r\n",
        );
        assert_eq!(
            dispatch_request(&same_origin, &state).status,
            "400 Bad Request"
        );

        let no_origin = make_req("POST /api/rescan HTTP/1.1\r\nHost: 127.0.0.1:3847\r\n\r\n");
        assert_eq!(
            dispatch_request(&no_origin, &state).status,
            "400 Bad Request"
        );
    }

    #[test]
    fn server_state_starts_empty_without_startup_project() {
        let state = ServerState::new_for_test("127.0.0.1".into(), None);

        let graph_resp = dispatch_request(
            &make_req("GET /api/graph HTTP/1.1\r\nHost: 127.0.0.1:3847\r\n\r\n"),
            &state,
        );
        assert_eq!(graph_resp.status, "200 OK");
        let graph_json: Value = serde_json::from_slice(&graph_resp.body).unwrap();
        assert_eq!(graph_json["live"], true);
        assert_eq!(graph_json["opened"], false);
        assert!(graph_json["workspace"].is_null());

        let files_resp = dispatch_request(
            &make_req("GET /api/files HTTP/1.1\r\nHost: 127.0.0.1:3847\r\n\r\n"),
            &state,
        );
        assert_eq!(files_resp.status, "200 OK");
        let files_json: Value = serde_json::from_slice(&files_resp.body).unwrap();
        assert_eq!(files_json["opened"], false);
        assert_eq!(files_json["files"].as_array().unwrap().len(), 0);

        let file_resp = dispatch_request(
            &make_req("GET /api/file?path=README.md HTTP/1.1\r\nHost: 127.0.0.1:3847\r\n\r\n"),
            &state,
        );
        assert_eq!(file_resp.status, "404 Not Found");

        let rescan_resp = dispatch_request(
            &make_req("POST /api/rescan HTTP/1.1\r\nHost: 127.0.0.1:3847\r\n\r\n"),
            &state,
        );
        assert_eq!(rescan_resp.status, "400 Bad Request");
    }

    #[test]
    fn server_state_switches_workspaces_atomically_and_rescans() {
        let base = std::env::temp_dir().join(format!("und-web-switch-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let proj_a = base.join("proj-a");
        let proj_b = base.join("proj-b");
        fs::create_dir_all(&proj_a).unwrap();
        fs::create_dir_all(&proj_b).unwrap();
        fs::write(proj_a.join("alpha.py"), "def alpha():\n    return 1\n").unwrap();
        fs::write(proj_b.join("beta.py"), "def beta():\n    return 2\n").unwrap();

        let state = ServerState::new_for_test("127.0.0.1".into(), None);

        // Open project A
        state.open_workspace(proj_a.clone(), None).unwrap();
        let g_a: Value = serde_json::from_slice(
            &dispatch_request(
                &make_req("GET /api/graph HTTP/1.1\r\nHost: 127.0.0.1:3847\r\n\r\n"),
                &state,
            )
            .body,
        )
        .unwrap();
        assert_eq!(g_a["opened"], true);
        assert_eq!(g_a["workspace"], "proj-a");

        let file_a = dispatch_request(
            &make_req("GET /api/file?path=alpha.py HTTP/1.1\r\nHost: 127.0.0.1:3847\r\n\r\n"),
            &state,
        );
        assert_eq!(file_a.status, "200 OK");

        // Switch atomically to project B
        state.open_workspace(proj_b.clone(), None).unwrap();
        let g_b: Value = serde_json::from_slice(
            &dispatch_request(
                &make_req("GET /api/graph HTTP/1.1\r\nHost: 127.0.0.1:3847\r\n\r\n"),
                &state,
            )
            .body,
        )
        .unwrap();
        assert_eq!(g_b["opened"], true);
        assert_eq!(g_b["workspace"], "proj-b");

        let file_b = dispatch_request(
            &make_req("GET /api/file?path=beta.py HTTP/1.1\r\nHost: 127.0.0.1:3847\r\n\r\n"),
            &state,
        );
        assert_eq!(file_b.status, "200 OK");

        // Old project A file is no longer accessible
        let old_a = dispatch_request(
            &make_req("GET /api/file?path=alpha.py HTTP/1.1\r\nHost: 127.0.0.1:3847\r\n\r\n"),
            &state,
        );
        assert_eq!(old_a.status, "404 Not Found");

        // Add a new file to project B and rescan via POST /api/rescan
        fs::write(proj_b.join("gamma.py"), "def gamma():\n    return 3\n").unwrap();
        let rescan = dispatch_request(
            &make_req("POST /api/rescan HTTP/1.1\r\nHost: 127.0.0.1:3847\r\nOrigin: http://127.0.0.1:3847\r\n\r\n"),
            &state,
        );
        assert_eq!(rescan.status, "200 OK");
        let files_after: Value = serde_json::from_slice(
            &dispatch_request(
                &make_req("GET /api/files HTTP/1.1\r\nHost: 127.0.0.1:3847\r\n\r\n"),
                &state,
            )
            .body,
        )
        .unwrap();
        let paths: Vec<&str> = files_after["files"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|f| f["path"].as_str())
            .collect();
        assert!(paths.contains(&"beta.py"));
        assert!(paths.contains(&"gamma.py"));

        let _ = fs::remove_dir_all(&base);
    }

    fn make_post_json(path: &str, body: &Value) -> HttpRequest {
        let text = body.to_string();
        let raw = format!(
            "POST {path} HTTP/1.1\r\nHost: 127.0.0.1:3847\r\nOrigin: http://127.0.0.1:3847\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}",
            text.len(),
            text
        );
        make_req(&raw)
    }

    #[test]
    fn projects_endpoint_lists_active_and_recent_and_preserves_desktop_prefs() {
        let base = std::env::temp_dir().join(format!("und-web-projects-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let proj_a = base.join("alpha-app");
        let proj_b = base.join("beta-app");
        fs::create_dir_all(proj_a.join(".git")).unwrap();
        fs::create_dir_all(&proj_b).unwrap();
        fs::write(proj_a.join("main.py"), "def main():\n    return 1\n").unwrap();
        fs::write(proj_b.join("lib.rs"), "pub fn hi() {}\n").unwrap();

        let canonical_a = fs::canonicalize(&proj_a).unwrap();
        let repos_file = base.join("config").join("repos.json");
        fs::create_dir_all(repos_file.parent().unwrap()).unwrap();
        fs::write(
            &repos_file,
            serde_json::to_string_pretty(&json!({
                "repos": {
                    canonical_a.display().to_string(): {
                        "visited": true,
                        "last_view_id": "overview",
                        "label_mode": "plain"
                    },
                    "/nonexistent/old-project": {
                        "visited": true
                    }
                }
            }))
            .unwrap(),
        )
        .unwrap();

        let state = ServerState::new_for_test("127.0.0.1".into(), Some(repos_file.clone()));

        // Open proj_b via POST /api/project/open
        let open_resp = dispatch_request(
            &make_post_json(
                "/api/project/open",
                &json!({ "path": proj_b.display().to_string() }),
            ),
            &state,
        );
        assert_eq!(open_resp.status, "200 OK");
        let opened: Value = serde_json::from_slice(&open_resp.body).unwrap();
        assert_eq!(opened["opened"], true);
        assert_eq!(opened["workspace"], "beta-app");

        // Verify repos.json preserved desktop fields on proj_a and added proj_b
        let saved: Value = serde_json::from_str(&fs::read_to_string(&repos_file).unwrap()).unwrap();
        assert_eq!(
            saved["repos"][canonical_a.display().to_string()]["last_view_id"],
            "overview"
        );
        let canonical_b = fs::canonicalize(&proj_b).unwrap();
        assert_eq!(
            saved["repos"][canonical_b.display().to_string()]["visited"],
            true
        );

        // GET /api/projects returns active metadata and sorted recent list
        let list_resp = dispatch_request(
            &make_req("GET /api/projects HTTP/1.1\r\nHost: 127.0.0.1:3847\r\n\r\n"),
            &state,
        );
        assert_eq!(list_resp.status, "200 OK");
        let list_json: Value = serde_json::from_slice(&list_resp.body).unwrap();
        assert_eq!(list_json["active"]["name"], "beta-app");
        assert_eq!(list_json["active"]["languages"], json!(["Rust"]));
        assert!(list_json["active"]["fileCount"].as_u64().unwrap() >= 1);

        let recent = list_json["recent"].as_array().unwrap();
        assert_eq!(recent.len(), 3);
        // Active project comes first
        assert_eq!(recent[0]["name"], "beta-app");
        assert_eq!(recent[0]["active"], true);
        // Existing project comes before missing project
        assert_eq!(recent[1]["name"], "alpha-app");
        assert_eq!(recent[1]["exists"], true);
        assert_eq!(recent[1]["isGit"], true);
        assert_eq!(recent[2]["name"], "old-project");
        assert_eq!(recent[2]["exists"], false);

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn project_open_validates_body_and_paths() {
        let base = std::env::temp_dir().join(format!("und-web-open-val-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(&base).unwrap();
        let plain_file = base.join("note.txt");
        fs::write(&plain_file, "hello").unwrap();

        let state = ServerState::new_for_test("127.0.0.1".into(), None);

        // Missing path
        let missing = dispatch_request(&make_post_json("/api/project/open", &json!({})), &state);
        assert_eq!(missing.status, "400 Bad Request");

        // Invalid JSON
        let bad_json_raw = "POST /api/project/open HTTP/1.1\r\nHost: 127.0.0.1:3847\r\nContent-Length: 3\r\n\r\n{{{";
        let bad_json = dispatch_request(&make_req(bad_json_raw), &state);
        assert_eq!(bad_json.status, "400 Bad Request");

        // Non-existent path
        let not_found = dispatch_request(
            &make_post_json(
                "/api/project/open",
                &json!({ "path": base.join("does-not-exist").display().to_string() }),
            ),
            &state,
        );
        assert_eq!(not_found.status, "404 Not Found");

        // File instead of directory
        let not_dir = dispatch_request(
            &make_post_json(
                "/api/project/open",
                &json!({ "path": plain_file.display().to_string() }),
            ),
            &state,
        );
        assert_eq!(not_dir.status, "400 Bad Request");

        // Cross-origin blocked
        let body = json!({ "path": base.display().to_string() }).to_string();
        let xorigin = make_req(&format!(
            "POST /api/project/open HTTP/1.1\r\nHost: 127.0.0.1:3847\r\nOrigin: https://evil.example\r\nContent-Length: {}\r\n\r\n{}",
            body.len(),
            body
        ));
        assert_eq!(dispatch_request(&xorigin, &state).status, "403 Forbidden");

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn fs_list_returns_subdirectories_parent_and_git_flags() {
        let base = std::env::temp_dir().join(format!("und-web-fslist-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(base.join("zeta-repo").join(".git")).unwrap();
        fs::create_dir_all(base.join("zeta-repo").join(".und")).unwrap();
        fs::create_dir_all(base.join("alpha-dir")).unwrap();
        fs::create_dir_all(base.join(".hidden-dir")).unwrap();
        let file_path = base.join("readme.txt");
        fs::write(&file_path, "hi").unwrap();

        let state = ServerState::new_for_test("127.0.0.1".into(), None);

        let resp = dispatch_request(
            &make_req(&format!(
                "GET /api/fs/list?path={} HTTP/1.1\r\nHost: 127.0.0.1:3847\r\n\r\n",
                base.display()
            )),
            &state,
        );
        assert_eq!(resp.status, "200 OK");
        let data: Value = serde_json::from_slice(&resp.body).unwrap();
        let entries = data["entries"].as_array().unwrap();
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0]["name"], "alpha-dir");
        assert_eq!(entries[0]["isGit"], false);
        assert_eq!(entries[0]["hasUnd"], false);
        assert_eq!(entries[1]["name"], "zeta-repo");
        assert_eq!(entries[1]["isGit"], true);
        assert_eq!(entries[1]["hasUnd"], true);
        assert!(data["parent"].is_string());

        // showHidden=1 reveals dot-folders
        let hidden_resp = dispatch_request(
            &make_req(&format!(
                "GET /api/fs/list?path={}&showHidden=1 HTTP/1.1\r\nHost: 127.0.0.1:3847\r\n\r\n",
                base.display()
            )),
            &state,
        );
        let hidden_data: Value = serde_json::from_slice(&hidden_resp.body).unwrap();
        let names: Vec<&str> = hidden_data["entries"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|e| e["name"].as_str())
            .collect();
        assert!(names.contains(&".hidden-dir"));

        // Non-directory path returns 400
        let file_resp = dispatch_request(
            &make_req(&format!(
                "GET /api/fs/list?path={} HTTP/1.1\r\nHost: 127.0.0.1:3847\r\n\r\n",
                file_path.display()
            )),
            &state,
        );
        assert_eq!(file_resp.status, "400 Bad Request");

        // Missing path returns 404
        let missing_resp = dispatch_request(
            &make_req(&format!(
                "GET /api/fs/list?path={} HTTP/1.1\r\nHost: 127.0.0.1:3847\r\n\r\n",
                base.join("missing").display()
            )),
            &state,
        );
        assert_eq!(missing_resp.status, "404 Not Found");

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn project_pick_handles_selected_cancelled_unavailable_and_auto_open() {
        let base = std::env::temp_dir().join(format!("und-web-pick-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(&base).unwrap();
        fs::write(base.join("app.py"), "def run():\n    pass\n").unwrap();

        let state = ServerState::new_for_test("127.0.0.1".into(), None);

        // Cancelled
        let cancelled = handle_project_pick(
            &make_post_json("/api/project/pick", &json!({})),
            &state,
            || FolderPickOutcome::Cancelled,
        );
        assert_eq!(cancelled.status, "200 OK");
        let c_json: Value = serde_json::from_slice(&cancelled.body).unwrap();
        assert_eq!(c_json["cancelled"], true);
        assert!(c_json["path"].is_null());

        // Unavailable
        let unavail = handle_project_pick(
            &make_post_json("/api/project/pick", &json!({})),
            &state,
            || FolderPickOutcome::Unavailable("no dialog".into()),
        );
        assert_eq!(unavail.status, "501 Not Implemented");
        let u_json: Value = serde_json::from_slice(&unavail.body).unwrap();
        assert_eq!(u_json["fallback"], "browser");

        // Selected without auto-open
        let selected = handle_project_pick(
            &make_post_json("/api/project/pick", &json!({ "open": false })),
            &state,
            || FolderPickOutcome::Selected(base.clone()),
        );
        assert_eq!(selected.status, "200 OK");
        let s_json: Value = serde_json::from_slice(&selected.body).unwrap();
        assert_eq!(s_json["cancelled"], false);
        assert_eq!(s_json["path"], base.display().to_string());
        assert!(state.active_canonical_root().is_none());

        // Selected with auto-open
        let auto_open = handle_project_pick(
            &make_post_json("/api/project/pick", &json!({ "open": true })),
            &state,
            || FolderPickOutcome::Selected(base.clone()),
        );
        assert_eq!(auto_open.status, "200 OK");
        let a_json: Value = serde_json::from_slice(&auto_open.body).unwrap();
        assert_eq!(a_json["opened"], true);
        assert!(state.active_canonical_root().is_some());

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn file_endpoint_returns_source_loc_language_symbols_and_revision() {
        let base = std::env::temp_dir().join(format!("und-web-file-meta-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(base.join("src")).unwrap();
        let math_path = base.join("src/math.py");
        fs::write(
            &math_path,
            "def add(a, b):\n    return a + b\n\ndef multiply(a, b):\n    return a * b\n",
        )
        .unwrap();

        let state = ServerState::new_for_test("127.0.0.1".into(), None);
        state.open_workspace(base.clone(), None).unwrap();

        let resp = dispatch_request(
            &make_req("GET /api/file?path=src/math.py HTTP/1.1\r\nHost: 127.0.0.1:3847\r\n\r\n"),
            &state,
        );
        assert_eq!(resp.status, "200 OK");
        let data: Value = serde_json::from_slice(&resp.body).unwrap();
        assert_eq!(data["path"], "src/math.py");
        assert_eq!(data["language"], "Python");
        assert_eq!(data["loc"], 5);
        assert_eq!(data["binary"], false);
        assert_eq!(data["truncated"], false);
        assert_eq!(data["revision"], 1);
        let sym_names: Vec<&str> = data["symbols"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|s| s["name"].as_str())
            .collect();
        assert!(sym_names.contains(&"add"));
        assert!(sym_names.contains(&"multiply"));
        assert_eq!(data["symbols"][0]["kind"], "function");
        assert_eq!(data["symbols"][0]["startLine"], 1);

        // Edit file on disk and rescan -> revision bumps and new symbol appears
        fs::write(
            &math_path,
            "def add(a, b):\n    return a + b\n\ndef multiply(a, b):\n    return a * b\n\ndef divide(a, b):\n    return a / b\n",
        )
        .unwrap();
        let rescan = dispatch_request(
            &make_req("POST /api/rescan HTTP/1.1\r\nHost: 127.0.0.1:3847\r\n\r\n"),
            &state,
        );
        assert_eq!(rescan.status, "200 OK");
        let rescan_json: Value = serde_json::from_slice(&rescan.body).unwrap();
        assert_eq!(rescan_json["revision"], 2);

        let resp2 = dispatch_request(
            &make_req("GET /api/file?path=src/math.py HTTP/1.1\r\nHost: 127.0.0.1:3847\r\n\r\n"),
            &state,
        );
        let data2: Value = serde_json::from_slice(&resp2.body).unwrap();
        assert_eq!(data2["revision"], 2);
        assert_eq!(data2["loc"], 8);
        let sym_names2: Vec<&str> = data2["symbols"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|s| s["name"].as_str())
            .collect();
        assert!(sym_names2.contains(&"divide"));

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn file_endpoint_handles_binary_oversized_and_symlinks() {
        let base = std::env::temp_dir().join(format!("und-web-file-safe-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(&base).unwrap();
        fs::write(base.join("ok.py"), "x = 1\n").unwrap();
        fs::write(base.join("bin.dat"), [0xff, 0xfe, 0x00, 0x80]).unwrap();
        fs::write(
            base.join("big.txt"),
            "a".repeat((MAX_FILE_BYTES as usize) + 64),
        )
        .unwrap();

        #[cfg(unix)]
        std::os::unix::fs::symlink(base.join("ok.py"), base.join("link.py")).unwrap();

        let state = ServerState::new_for_test("127.0.0.1".into(), None);
        state.open_workspace(base.clone(), None).unwrap();

        // Binary file
        let bin_resp = dispatch_request(
            &make_req("GET /api/file?path=bin.dat HTTP/1.1\r\nHost: 127.0.0.1:3847\r\n\r\n"),
            &state,
        );
        assert_eq!(bin_resp.status, "200 OK");
        let bin_json: Value = serde_json::from_slice(&bin_resp.body).unwrap();
        assert_eq!(bin_json["binary"], true);
        assert!(bin_json["source"].is_null());

        // Oversized file
        let big_resp = dispatch_request(
            &make_req("GET /api/file?path=big.txt HTTP/1.1\r\nHost: 127.0.0.1:3847\r\n\r\n"),
            &state,
        );
        assert_eq!(big_resp.status, "200 OK");
        let big_json: Value = serde_json::from_slice(&big_resp.body).unwrap();
        assert_eq!(big_json["truncated"], true);
        assert!(big_json["source"].is_null());

        // Symlink refused
        #[cfg(unix)]
        {
            let link_resp = dispatch_request(
                &make_req("GET /api/file?path=link.py HTTP/1.1\r\nHost: 127.0.0.1:3847\r\n\r\n"),
                &state,
            );
            assert_eq!(link_resp.status, "403 Forbidden");
        }

        // Traversal refused
        let trav_resp = dispatch_request(
            &make_req(
                "GET /api/file?path=..%2Fetc%2Fpasswd HTTP/1.1\r\nHost: 127.0.0.1:3847\r\n\r\n",
            ),
            &state,
        );
        assert_eq!(trav_resp.status, "403 Forbidden");

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn files_manifest_includes_all_files_beyond_module_cap_with_loc_and_module() {
        let base = std::env::temp_dir().join(format!("und-web-manifest-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(base.join("src")).unwrap();
        for i in 0..28 {
            fs::write(
                base.join(format!("src/f{i:02}.py")),
                format!("def fn_{i}():\n    return {i}\n"),
            )
            .unwrap();
        }
        fs::write(base.join("README.md"), "# Demo\n").unwrap();

        let state = ServerState::new_for_test("127.0.0.1".into(), None);
        state.open_workspace(base.clone(), None).unwrap();

        let files_resp = dispatch_request(
            &make_req("GET /api/files HTTP/1.1\r\nHost: 127.0.0.1:3847\r\n\r\n"),
            &state,
        );
        assert_eq!(files_resp.status, "200 OK");
        let files_json: Value = serde_json::from_slice(&files_resp.body).unwrap();
        assert_eq!(files_json["revision"], 1);
        let list = files_json["files"].as_array().unwrap();
        assert_eq!(list.len(), 29);

        let in_graph_count = list.iter().filter(|f| f["inGraph"] == true).count();
        assert_eq!(in_graph_count, MAX_FILES_PER_MODULE);

        // Overflow file beyond cap is still in manifest with module & loc and readable via /api/file
        let overflow = list.iter().find(|f| f["path"] == "src/f27.py").unwrap();
        assert_eq!(overflow["inGraph"], false);
        assert_eq!(overflow["module"], "src");
        assert_eq!(overflow["loc"], 2);

        let read_overflow = dispatch_request(
            &make_req("GET /api/file?path=src/f27.py HTTP/1.1\r\nHost: 127.0.0.1:3847\r\n\r\n"),
            &state,
        );
        assert_eq!(read_overflow.status, "200 OK");

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn frontend_payload_maps_fullstack_components_requests_and_backend_calls() {
        let base = std::env::temp_dir().join(format!("und-web-fullstack-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(base.join("web")).unwrap();
        fs::create_dir_all(base.join("server")).unwrap();

        fs::write(
            base.join("web/ReportCard.tsx"),
            "export function ReportCard() { return <div>Report</div>; }\n",
        )
        .unwrap();
        fs::write(
            base.join("web/api.ts"),
            "export async function fetchReport() { return fetch(\"/api/report\"); }\n",
        )
        .unwrap();
        fs::write(
            base.join("web/App.tsx"),
            "import { ReportCard } from \"./ReportCard\";\nimport { fetchReport } from \"./api\";\nexport function App() { fetchReport(); return <ReportCard />; }\n",
        )
        .unwrap();
        fs::write(
            base.join("server/pricing.py"),
            "def compute_total():\n    return 42\n",
        )
        .unwrap();
        fs::write(
            base.join("server/app.py"),
            "from pricing import compute_total\n@app.get(\"/api/report\")\ndef get_report():\n    return compute_total()\n",
        )
        .unwrap();

        let state = ServerState::new_for_test("127.0.0.1".into(), None);
        state.open_workspace(base.clone(), None).unwrap();

        let resp = dispatch_request(
            &make_req("GET /api/graph HTTP/1.1\r\nHost: 127.0.0.1:3847\r\n\r\n"),
            &state,
        );
        assert_eq!(resp.status, "200 OK");
        let data: Value = serde_json::from_slice(&resp.body).unwrap();
        let fe = &data["frontend"];
        assert_eq!(fe["hasFrontend"], true);
        assert!(fe["emptyReason"].is_null());

        let roles: Vec<&str> = fe["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|n| n["role"].as_str())
            .collect();
        assert!(
            roles.contains(&"component"),
            "expected component node, got {roles:?}"
        );
        assert!(
            roles.contains(&"client"),
            "expected client node, got {roles:?}"
        );
        assert!(roles.contains(&"api"), "expected api node, got {roles:?}");

        let route_paths: Vec<&str> = fe["routes"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|r| r["path"].as_str())
            .collect();
        assert!(
            route_paths.contains(&"/api/report"),
            "expected /api/report route, got {route_paths:?}"
        );

        let edge_kinds: Vec<&str> = fe["edges"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|e| e["kind"].as_str())
            .collect();
        assert!(
            edge_kinds.contains(&"request"),
            "expected request edge, got {edge_kinds:?}"
        );

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn frontend_payload_reports_graceful_empty_state_for_cli_only_project() {
        let base = std::env::temp_dir().join(format!("und-web-cli-only-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(base.join("src")).unwrap();
        fs::write(
            base.join("src/main.rs"),
            "pub fn run() { helper(); }\npub fn helper() {}\n",
        )
        .unwrap();

        let state = ServerState::new_for_test("127.0.0.1".into(), None);
        state.open_workspace(base.clone(), None).unwrap();

        let resp = dispatch_request(
            &make_req("GET /api/graph HTTP/1.1\r\nHost: 127.0.0.1:3847\r\n\r\n"),
            &state,
        );
        let data: Value = serde_json::from_slice(&resp.body).unwrap();
        let fe = &data["frontend"];
        assert_eq!(fe["hasFrontend"], false);
        assert_eq!(fe["nodes"].as_array().unwrap().len(), 0);
        assert!(fe["emptyReason"].as_str().is_some_and(|s| !s.is_empty()));

        // Build payload should still populate templates and connected call edges
        let build = &data["build"];
        assert_eq!(build["hasTemplates"], true);
        let tpl_names: Vec<&str> = build["templates"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|t| t["name"].as_str())
            .collect();
        assert!(tpl_names.contains(&"run"));
        assert!(tpl_names.contains(&"helper"));
        assert_eq!(build["nodes"].as_array().unwrap().len(), 2);
        assert_eq!(build["edges"].as_array().unwrap().len(), 1);

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn index_html_exposes_project_switcher_and_open_dialog_hooks() {
        let state = ServerState::new_for_test("127.0.0.1".into(), None);
        let resp = dispatch_request(
            &make_req("GET / HTTP/1.1\r\nHost: 127.0.0.1:3847\r\n\r\n"),
            &state,
        );
        assert_eq!(resp.status, "200 OK");
        let html = String::from_utf8(resp.body).unwrap();
        for needle in [
            "id=\"workspace-switcher\"",
            "id=\"open-project\"",
            "data-tab=\"map\"",
            "data-tab=\"story\"",
            "data-tab=\"quiz\"",
            "data-tab=\"changes\"",
            "src=\"/web/app.js\"",
        ] {
            assert!(html.contains(needle), "expected {needle} in index.html");
        }
        let app_resp = dispatch_request(
            &make_req("GET /web/app.js HTTP/1.1\r\nHost: 127.0.0.1:3847\r\n\r\n"),
            &state,
        );
        assert_eq!(app_resp.status, "200 OK");
        let app_js = String::from_utf8(app_resp.body).unwrap();
        for needle in [
            "/api/projects",
            "/api/project/open",
            "/api/project/pick",
            "/api/events",
            "resetWorkspaceState",
            "syncSessionState",
        ] {
            assert!(app_js.contains(needle), "expected {needle} in /web/app.js");
        }
    }

    #[test]
    fn end_to_end_http_wire_flow() {
        let base = std::env::temp_dir().join(format!("und-web-e2e-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let proj = base.join("sample-app");
        fs::create_dir_all(proj.join("src")).unwrap();
        fs::write(
            proj.join("src/app.py"),
            "def greet(name):\n    return f\"hi {name}\"\n",
        )
        .unwrap();

        let state = ServerState::new_for_test("127.0.0.1".into(), None);
        let addr = "127.0.0.1:3847";

        let send_http = |raw: &str| -> (String, String, String) {
            let mut reader = std::io::Cursor::new(raw.as_bytes());
            let mut out = Vec::new();
            handle_stream(&mut reader, &mut out, &state).unwrap();
            let resp = String::from_utf8(out).unwrap();
            let (head, body) = resp.split_once("\r\n\r\n").unwrap();
            let status_line = head.lines().next().unwrap().to_string();
            (status_line, head.to_string(), body.to_string())
        };

        // 1. GET / serves HTML with Cache-Control: no-store
        let (st, head, html) = send_http(&format!("GET / HTTP/1.1\r\nHost: {addr}\r\n\r\n"));
        assert!(st.contains("200 OK"), "got {st}");
        assert!(head.contains("Cache-Control: no-store"));
        assert!(html.contains("<!doctype html>") || html.contains("<!DOCTYPE html>"));

        // 2. GET /api/graph starts empty (opened: false)
        let (st, _, body) = send_http(&format!("GET /api/graph HTTP/1.1\r\nHost: {addr}\r\n\r\n"));
        assert!(st.contains("200 OK"));
        let g0: Value = serde_json::from_str(&body).unwrap();
        assert_eq!(g0["opened"], false);

        // 3. POST /api/project/open scans and activates project
        let payload = json!({ "path": proj.display().to_string() }).to_string();
        let (st, _, body) = send_http(&format!(
            "POST /api/project/open HTTP/1.1\r\nHost: {addr}\r\nOrigin: http://{addr}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}",
            payload.len(),
            payload
        ));
        assert!(st.contains("200 OK"), "got {st}: {body}");
        let g1: Value = serde_json::from_str(&body).unwrap();
        assert_eq!(g1["opened"], true);
        assert_eq!(g1["workspace"], "sample-app");
        assert_eq!(g1["revision"], 1);

        // 4. GET /api/file returns source, loc, symbols, revision
        let (st, _, body) = send_http(&format!(
            "GET /api/file?path=src/app.py HTTP/1.1\r\nHost: {addr}\r\n\r\n"
        ));
        assert!(st.contains("200 OK"));
        let f1: Value = serde_json::from_str(&body).unwrap();
        assert_eq!(f1["loc"], 2);
        assert_eq!(f1["revision"], 1);
        assert_eq!(f1["symbols"][0]["name"], "greet");

        // 5. Edit file on disk and POST /api/rescan -> revision bumps
        fs::write(
            proj.join("src/app.py"),
            "def greet(name):\n    return f\"hi {name}\"\n\ndef bye():\n    return \"bye\"\n",
        )
        .unwrap();
        let (st, _, body) = send_http(&format!(
            "POST /api/rescan HTTP/1.1\r\nHost: {addr}\r\nOrigin: http://{addr}\r\n\r\n"
        ));
        assert!(st.contains("200 OK"));
        let g2: Value = serde_json::from_str(&body).unwrap();
        assert_eq!(g2["revision"], 2);

        // 6. GET /api/file returns updated source and new symbol
        let (st, _, body) = send_http(&format!(
            "GET /api/file?path=src/app.py HTTP/1.1\r\nHost: {addr}\r\n\r\n"
        ));
        assert!(st.contains("200 OK"));
        let f2: Value = serde_json::from_str(&body).unwrap();
        assert_eq!(f2["revision"], 2);
        assert_eq!(f2["loc"], 5);
        assert_eq!(f2["symbols"].as_array().unwrap().len(), 2);

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn restore_last_workspace_opens_previously_selected_folder_and_skips_missing() {
        let base = std::env::temp_dir().join(format!("und-web-restore-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let proj = base.join("remembered-app");
        fs::create_dir_all(&proj).unwrap();
        fs::write(proj.join("main.rs"), "fn main() {}\n").unwrap();

        let repos_file = base.join("config").join("repos.json");

        // Fresh state with no saved folder stays unopened.
        let s0 = ServerState::new_for_test("127.0.0.1".into(), Some(repos_file.clone()));
        assert!(s0.restore_last_workspace(None).is_none());
        assert!(s0.active_canonical_root().is_none());

        // Opening a project persists lastWebProject + openedAt.
        let open_resp = dispatch_request(
            &make_post_json(
                "/api/project/open",
                &json!({ "path": proj.display().to_string() }),
            ),
            &s0,
        );
        assert_eq!(open_resp.status, "200 OK");
        let saved: Value = serde_json::from_str(&fs::read_to_string(&repos_file).unwrap()).unwrap();
        let canonical = fs::canonicalize(&proj).unwrap();
        assert_eq!(
            saved["lastWebProject"].as_str(),
            Some(canonical.display().to_string().as_str())
        );
        assert!(saved["repos"][canonical.display().to_string()]["openedAt"]
            .as_u64()
            .is_some());

        // Next launch without explicit path auto-restores the last selected folder.
        let s1 = ServerState::new_for_test("127.0.0.1".into(), Some(repos_file.clone()));
        let restored = s1.restore_last_workspace(None);
        assert_eq!(restored.as_deref(), Some(canonical.as_path()));
        let graph: Value = serde_json::from_str(&s1.graph_payload()).unwrap();
        assert_eq!(graph["opened"], true);
        assert_eq!(graph["workspace"], "remembered-app");

        // If the remembered folder is removed from disk, startup falls back cleanly.
        fs::remove_dir_all(&proj).unwrap();
        let s2 = ServerState::new_for_test("127.0.0.1".into(), Some(repos_file));
        assert!(s2.restore_last_workspace(None).is_none());
        let graph2: Value = serde_json::from_str(&s2.graph_payload()).unwrap();
        assert_eq!(graph2["opened"], false);

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn welcome_stack_endpoint_returns_sample_and_blocks_cross_origin() {
        let state = ServerState::new_for_test("127.0.0.1".into(), None);
        let resp = dispatch_request(
            &make_req("GET /api/welcome/stack HTTP/1.1\r\nHost: 127.0.0.1:3847\r\n\r\n"),
            &state,
        );
        assert_eq!(resp.status, "200 OK");
        let body: Value = serde_json::from_slice(&resp.body).unwrap();
        assert_eq!(body["fromProject"], false);
        assert!(body["height"].as_f64().unwrap() > 0.0);
        assert!(body["slab"].as_f64().unwrap() > 0.0);
        assert!(!body["scene"]["floors"].as_array().unwrap().is_empty());

        let cross = dispatch_request(
            &make_req(
                "GET /api/welcome/stack HTTP/1.1\r\nHost: 127.0.0.1:3847\r\nOrigin: https://evil.example\r\n\r\n",
            ),
            &state,
        );
        assert_eq!(cross.status, "403 Forbidden");
    }

    #[test]
    fn projects_endpoint_enriches_recent_with_desktop_settings_metadata() {
        let base = std::env::temp_dir().join(format!("und-web-enrich-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let proj = base.join("demo-repo");
        fs::create_dir_all(&proj).unwrap();
        let canonical = fs::canonicalize(&proj).unwrap();
        let config_dir = base.join("config");
        fs::create_dir_all(&config_dir).unwrap();
        let repos_file = config_dir.join("repos.json");
        let settings_file = config_dir.join("settings.json");

        fs::write(
            &repos_file,
            serde_json::to_string_pretty(&json!({
                "repos": {
                    canonical.display().to_string(): { "visited": true }
                }
            }))
            .unwrap(),
        )
        .unwrap();
        fs::write(
            &settings_file,
            serde_json::to_string_pretty(&json!({
                "recent_projects": [{
                    "path": canonical.display().to_string(),
                    "name": "demo-repo",
                    "summary": "A small CLI tool that maps modules.",
                    "file_count": 12,
                    "code_file_count": 8,
                    "opened_at": 1_700_000_000u64,
                    "explain_progress": "saved"
                }]
            }))
            .unwrap(),
        )
        .unwrap();

        let state = ServerState::new_for_test("127.0.0.1".into(), Some(repos_file));
        let resp = dispatch_request(
            &make_req("GET /api/projects HTTP/1.1\r\nHost: 127.0.0.1:3847\r\n\r\n"),
            &state,
        );
        assert_eq!(resp.status, "200 OK");
        let body: Value = serde_json::from_slice(&resp.body).unwrap();
        let item = &body["recent"][0];
        assert_eq!(item["name"], "demo-repo");
        assert_eq!(item["summary"], "A small CLI tool that maps modules.");
        assert_eq!(item["openedAt"], 1_700_000_000u64);
        assert_eq!(item["explainProgress"], "saved");
        assert!(item["abbreviatedPath"].as_str().is_some());

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn index_html_exposes_welcome_screen_and_brand_home_hooks() {
        let state = ServerState::new_for_test("127.0.0.1".into(), None);
        let resp = dispatch_request(
            &make_req("GET / HTTP/1.1\r\nHost: 127.0.0.1:3847\r\n\r\n"),
            &state,
        );
        assert_eq!(resp.status, "200 OK");
        let html = String::from_utf8(resp.body).unwrap();
        for needle in [
            "id=\"welcome-view\"",
            "id=\"welcome-open-folder\"",
            "id=\"welcome-stack-canvas\"",
            "id=\"brand-home\"",
            "id=\"loading-screen\"",
            "id=\"scene-canvas\"",
            "id=\"ways-in-overlay\"",
            "id=\"code-sheet\"",
            "an exact map of your codebase, read from the code itself",
        ] {
            assert!(html.contains(needle), "expected {needle} in index.html");
        }
        let welcome_js = dispatch_request(
            &make_req("GET /web/views/welcome.js HTTP/1.1\r\nHost: 127.0.0.1:3847\r\n\r\n"),
            &state,
        );
        assert_eq!(welcome_js.status, "200 OK");
        assert!(String::from_utf8(welcome_js.body)
            .unwrap()
            .contains("/api/welcome/stack/frame"));
    }

    #[test]
    fn desktop_parity_scene_settings_story_quiz_search_and_assets_work() {
        let base = std::env::temp_dir().join(format!("und-web-sync-parity-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(base.join("src")).unwrap();
        fs::write(
            base.join("src/app.ts"),
            "export function bootApp() {\n  return computeScore(42);\n}\nexport function computeScore(n: number) {\n  return n * 2;\n}\n",
        )
        .unwrap();

        let state = ServerState::new_for_test("127.0.0.1".into(), None);
        state.open_workspace(base.clone(), None).unwrap();

        // Embedded fonts & brand assets
        let font_resp = dispatch_request(
            &make_req(
                "GET /assets/fonts/B612-Regular.ttf HTTP/1.1\r\nHost: 127.0.0.1:3847\r\n\r\n",
            ),
            &state,
        );
        assert_eq!(font_resp.status, "200 OK");
        assert!(!font_resp.body.is_empty());

        // Settings & 6 built-in themes
        let set_resp = dispatch_request(
            &make_req("GET /api/settings?system=dark HTTP/1.1\r\nHost: 127.0.0.1:3847\r\n\r\n"),
            &state,
        );
        assert_eq!(set_resp.status, "200 OK");
        let set_json: Value = serde_json::from_slice(&set_resp.body).unwrap();
        assert!(set_json["themes"].as_array().unwrap().len() >= 6);

        // 3D Scene Frame (und-scene DrawOp stream)
        let frame_resp = dispatch_request(
            &make_req(
                "GET /api/scene/frame?w=1024&h=768&t=1.0 HTTP/1.1\r\nHost: 127.0.0.1:3847\r\n\r\n",
            ),
            &state,
        );
        assert_eq!(frame_resp.status, "200 OK");
        let frame_json: Value = serde_json::from_slice(&frame_resp.body).unwrap();
        assert!(!frame_json["frame"]["ops"].as_array().unwrap().is_empty());

        // Interactive camera input
        let input_resp = dispatch_request(
            &make_post_json(
                "/api/scene/input",
                &json!({ "kind": "orbit", "dx": 12.0, "dy": -4.0 }),
            ),
            &state,
        );
        assert_eq!(input_resp.status, "200 OK");

        // Highlighted file + plain glosses
        let file_resp = dispatch_request(
            &make_req("GET /api/file/highlighted?path=src/app.ts HTTP/1.1\r\nHost: 127.0.0.1:3847\r\n\r\n"),
            &state,
        );
        assert_eq!(file_resp.status, "200 OK");
        let file_json: Value = serde_json::from_slice(&file_resp.body).unwrap();
        assert!(!file_json["lines"].as_array().unwrap().is_empty());

        // Story, Quiz, Search
        let story_resp = dispatch_request(
            &make_req("GET /api/story HTTP/1.1\r\nHost: 127.0.0.1:3847\r\n\r\n"),
            &state,
        );
        assert_eq!(story_resp.status, "200 OK");
        let quiz_resp = dispatch_request(
            &make_req("GET /api/quiz?seed=1 HTTP/1.1\r\nHost: 127.0.0.1:3847\r\n\r\n"),
            &state,
        );
        assert_eq!(quiz_resp.status, "200 OK");
        let search_resp = dispatch_request(
            &make_req("GET /api/search?q=bootApp HTTP/1.1\r\nHost: 127.0.0.1:3847\r\n\r\n"),
            &state,
        );
        assert_eq!(search_resp.status, "200 OK");
        let search_json: Value = serde_json::from_slice(&search_resp.body).unwrap();
        assert!(search_json["results"]
            .as_array()
            .unwrap()
            .iter()
            .any(|r| r["name"] == "bootApp"));

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn api_changes_returns_diff_affected_tests_and_notes() {
        let base = std::env::temp_dir().join(format!("und-web-changes-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(base.join("src")).unwrap();

        let git = |args: &[&str]| {
            let out = std::process::Command::new("git")
                .args(["-c", "user.name=und", "-c", "user.email=und@example.com"])
                .args(args)
                .current_dir(&base)
                .output()
                .expect("git installed");
            assert!(out.status.success(), "git {args:?}");
        };

        git(&["init", "-q", "-b", "main"]);
        fs::write(
            base.join("src/math.ts"),
            "export function add(a: number, b: number) {\n  return a + b;\n}\n",
        )
        .unwrap();
        fs::write(
            base.join("src/app.ts"),
            "import { add } from './math';\nexport function run() {\n  return add(1, 2);\n}\n",
        )
        .unwrap();
        fs::write(
            base.join("src/math.test.ts"),
            "import { add } from './math';\nadd(2, 3);\n",
        )
        .unwrap();
        git(&["add", "-A"]);
        git(&["commit", "-q", "-m", "initial"]);

        // Modify math.ts and add a new file.
        fs::write(
            base.join("src/math.ts"),
            "export function add(a: number, b: number) {\n  return a + b + 1;\n}\n",
        )
        .unwrap();
        fs::write(base.join("src/extra.ts"), "export const flag = true;\n").unwrap();

        let state = ServerState::new_for_test("127.0.0.1".into(), None);
        state.open_workspace(base.clone(), None).unwrap();

        let resp = dispatch_request(
            &make_req("GET /api/changes?since=HEAD HTTP/1.1\r\nHost: 127.0.0.1:3847\r\n\r\n"),
            &state,
        );
        assert_eq!(resp.status, "200 OK");
        let body: Value = serde_json::from_slice(&resp.body).unwrap();
        assert_eq!(body["status"], "has_changes");
        assert_eq!(body["since"], "HEAD");
        let changed = body["impact"]["changed"].as_array().unwrap();
        assert!(changed.iter().any(|c| c["path"] == "src/math.ts"));
        assert!(changed.iter().any(|c| c["path"] == "src/extra.ts"));
        let affected = body["impact"]["affected"].as_array().unwrap();
        assert!(affected.iter().any(|a| a["path"] == "src/app.ts"));
        assert!(body["testCommands"]["src/math.test.ts"]
            .as_str()
            .is_some_and(|cmd| cmd.contains("vitest")));
        assert!(body["claudeNotes"]["src/math.ts"]
            .as_str()
            .is_some_and(|note| note.contains("src/math.ts")));

        // Flag injection must be rejected with 400 Bad Request.
        let bad = dispatch_request(
            &make_req("GET /api/changes?since=--exec=bad HTTP/1.1\r\nHost: 127.0.0.1:3847\r\n\r\n"),
            &state,
        );
        assert_eq!(bad.status, "400 Bad Request");
        let bad_body: Value = serde_json::from_slice(&bad.body).unwrap();
        assert_eq!(bad_body["status"], "invalid_commit");

        // Cross-origin request must be blocked with 403 Forbidden.
        let xorigin = dispatch_request(
            &make_req(
                "GET /api/changes HTTP/1.1\r\nHost: 127.0.0.1:3847\r\nOrigin: https://evil.example\r\n\r\n",
            ),
            &state,
        );
        assert_eq!(xorigin.status, "403 Forbidden");

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn api_changes_reports_not_git_repo_cleanly() {
        let base = std::env::temp_dir().join(format!("und-web-nogit-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(base.join("src")).unwrap();
        fs::write(base.join("src/index.ts"), "export const x = 1;\n").unwrap();

        let state = ServerState::new_for_test("127.0.0.1".into(), None);
        state.open_workspace(base.clone(), None).unwrap();

        let resp = dispatch_request(
            &make_req("GET /api/changes HTTP/1.1\r\nHost: 127.0.0.1:3847\r\n\r\n"),
            &state,
        );
        assert_eq!(resp.status, "200 OK");
        let body: Value = serde_json::from_slice(&resp.body).unwrap();
        assert_eq!(body["status"], "not_git_repo");

        let _ = fs::remove_dir_all(&base);
    }
}
