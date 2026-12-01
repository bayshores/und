//! `und mcp`: a small MCP server (Model Context Protocol) for coding agents.
//!
//! An agent such as Claude Code starts `und mcp` and talks to it through
//! standard input and output: one JSON-RPC 2.0 message per line. The agent
//! lists the tools, then calls them, for example "what calls `add`?". Every
//! answer is read from the map of the project, the same text that `und
//! query` and `und diff` print, so nothing is guessed.
//!
//! Standard output carries only protocol messages. Anything else, such as
//! an error the agent cannot use, goes to standard error.

use std::cell::RefCell;
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};

use anyhow::Result;
use serde_json::{json, Value};
use und_core::store::Store;
use und_core::trail::{NewEvent, TrailKind};

use crate::answers::{impact_of, impact_text, pack_of, pack_text, query_text, rescan, QueryKind};

/// Protocol versions this server can speak, newest first.
const VERSIONS: &[&str] = &["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];

/// What the agent reads to learn when to use the tools.
const INSTRUCTIONS: &str = "und keeps an exact map of this project, read from its code: \
every file, function and class, and every link between them (calls and imports). \
Ask these tools before reading files to find where something is, what uses it, \
or what a change affects. At the start of a task, when you know no names yet, \
call `pack` with the task in plain words. Links marked `likely` were matched by name only.";

/// The size of a `pack` answer when the agent names none, in tokens.
pub const PACK_TOKENS: usize = 1500;

pub struct Server {
    root: PathBuf,
    db: Option<PathBuf>,
    /// The name the agent gave when it connected, for the trail.
    client: RefCell<String>,
    /// This run of the server, as a session of the trail.
    session: String,
}

impl Server {
    pub fn new(root: PathBuf, db: Option<PathBuf>) -> Server {
        let started = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |time| time.as_millis());
        Server {
            root,
            db,
            client: RefCell::new("agent".to_string()),
            session: format!("mcp-{started}-{}", std::process::id()),
        }
    }

    /// Reads messages until the agent closes standard input.
    pub fn run(&self) -> Result<()> {
        let stdin = std::io::stdin();
        let mut stdout = std::io::stdout().lock();
        for line in stdin.lock().lines() {
            let line = line?;
            if line.trim().is_empty() {
                continue;
            }
            let reply = match serde_json::from_str::<Value>(&line) {
                Ok(message) => self.handle(&message),
                Err(err) => Some(error(Value::Null, -32700, &format!("not JSON: {err}"))),
            };
            if let Some(reply) = reply {
                writeln!(stdout, "{reply}")?;
                stdout.flush()?;
            }
        }
        Ok(())
    }

    /// The reply to one message. A notification (a message without an
    /// `id`) gets no reply.
    pub fn handle(&self, message: &Value) -> Option<Value> {
        let id = message.get("id")?.clone();
        let params = message.get("params").cloned().unwrap_or(Value::Null);
        let reply = match message.get("method").and_then(Value::as_str) {
            Some("initialize") => {
                if let Some(name) = params.pointer("/clientInfo/name").and_then(Value::as_str) {
                    *self.client.borrow_mut() = name.to_string();
                }
                ok(id, initialize(&params))
            }
            Some("ping") => ok(id, json!({})),
            Some("tools/list") => ok(id, json!({ "tools": tools() })),
            Some("tools/call") => ok(id, self.call(&params)),
            Some(other) => error(id, -32601, &format!("unknown method `{other}`")),
            None => error(id, -32600, "the message has no method"),
        };
        Some(reply)
    }

    /// Runs one tool. A tool that fails still answers, with `isError`, so
    /// the agent can read why.
    fn call(&self, params: &Value) -> Value {
        let name = params.get("name").and_then(Value::as_str).unwrap_or("");
        let args = params.get("arguments").cloned().unwrap_or(Value::Null);
        self.remember(name, &args);
        match self.answer(name, &args) {
            Ok(text) => json!({ "content": [{ "type": "text", "text": text }] }),
            Err(err) => json!({
                "content": [{ "type": "text", "text": format!("{err:#}") }],
                "isError": true,
            }),
        }
    }

    /// Adds the question to the trail, so the person can see later what
    /// the agent asked the map. A trail that cannot be written is no
    /// reason to refuse the answer.
    fn remember(&self, tool: &str, args: &Value) {
        let about = ["name", "task", "since"]
            .iter()
            .find_map(|key| args.get(*key).and_then(Value::as_str))
            .unwrap_or("");
        let event = NewEvent {
            session: self.session.clone(),
            agent: self.client.borrow().clone(),
            kind: TrailKind::Ask,
            path: None,
            detail: Some(format!("{tool} {about}").trim().to_string()),
        };
        if let Ok(Some(trail)) = crate::trail::open(&self.root) {
            let _ = trail.record(&event);
        }
    }

    fn answer(&self, tool: &str, args: &Value) -> Result<String> {
        let arg = |key: &str| args.get(key).and_then(Value::as_str);
        if tool == "changes" {
            let since = arg("since").unwrap_or("HEAD");
            let impact = impact_of(&self.root, since, self.db.as_deref())?;
            return Ok(impact_text(&impact));
        }
        if tool == "pack" {
            let Some(task) = arg("task").filter(|t| !t.trim().is_empty()) else {
                anyhow::bail!("`pack` needs a `task`: what the work is about, in plain words");
            };
            let max_tokens = args
                .get("max_tokens")
                .and_then(Value::as_u64)
                .map_or(PACK_TOKENS, |n| n as usize);
            let pack = pack_of(&self.root, task, self.db.as_deref())?;
            return Ok(pack_text(&pack, max_tokens));
        }
        let Some(kind) = query_kind(tool) else {
            anyhow::bail!("there is no tool named `{tool}`");
        };
        let Some(name) = arg("name").filter(|n| !n.trim().is_empty()) else {
            anyhow::bail!("`{tool}` needs a `name`: a function, class or file");
        };
        let report = rescan(&self.root, self.db.as_deref())?;
        let store = Store::open(&report.db_path)?;
        query_text(kind, &store, name.trim())
    }
}

fn query_kind(tool: &str) -> Option<QueryKind> {
    Some(match tool {
        "about" => QueryKind::About,
        "find_definition" => QueryKind::Def,
        "callers" => QueryKind::Callers,
        "callees" => QueryKind::Callees,
        "imports" => QueryKind::Imports,
        "importers" => QueryKind::Importers,
        _ => return None,
    })
}

fn initialize(params: &Value) -> Value {
    let asked = params.get("protocolVersion").and_then(Value::as_str);
    let version = asked
        .filter(|v| VERSIONS.contains(v))
        .unwrap_or(VERSIONS[0]);
    json!({
        "protocolVersion": version,
        "capabilities": { "tools": {} },
        "serverInfo": { "name": "und", "version": env!("CARGO_PKG_VERSION") },
        "instructions": INSTRUCTIONS,
    })
}

fn tools() -> Value {
    let name_schema = json!({
        "type": "object",
        "properties": {
            "name": {
                "type": "string",
                "description": "A function or class name (`add`, `Cart`), a file (`src/math.ts`) or a full id (`src/math.ts#add`)."
            }
        },
        "required": ["name"]
    });
    let named = |name: &str, description: &str| {
        json!({
            "name": name,
            "description": description,
            "inputSchema": name_schema,
            "annotations": { "readOnlyHint": true, "openWorldHint": false },
        })
    };
    json!([
        {
            "name": "pack",
            "description": "For a task in plain words (\"fix the login redirect\"), the few files and functions that matter, most relevant first, each with the reason it is listed, its lines and its signature. Call this first when you start a task and know no names yet.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "task": {
                        "type": "string",
                        "description": "What the work is about, in plain words. Names of functions, classes or files help when you know them."
                    },
                    "max_tokens": {
                        "type": "integer",
                        "description": "About how long the answer may be, in tokens. The default is 1500."
                    }
                },
                "required": ["task"]
            },
            "annotations": { "readOnlyHint": true, "openWorldHint": false },
        },
        named("about", "Everything the map knows about a function, class or file: what it is, where it is (file and lines), its description, what it uses and what uses it. Start here."),
        named("find_definition", "Where a function, class or file is defined: its kind, file and line range."),
        named("callers", "Which functions call this function, with the line of each call."),
        named("callees", "Which functions this function calls, with the line of each call."),
        named("imports", "Which files this file imports."),
        named("importers", "Which files import this file."),
        {
            "name": "changes",
            "description": "What changed since a git commit, which other files use the changed code, and which tests to run. Use before or after editing.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "since": {
                        "type": "string",
                        "description": "The commit to compare with. `HEAD` (the default) shows work not committed yet; `HEAD~1` the commit before the last one."
                    }
                }
            },
            "annotations": { "readOnlyHint": true, "openWorldHint": false },
        }
    ])
}

fn ok(id: Value, result: Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "result": result })
}

fn error(id: Value, code: i64, message: &str) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
}

/// The project folder, as an absolute path.
pub fn project_root(path: &Path) -> Result<PathBuf> {
    use anyhow::Context;
    path.canonicalize()
        .with_context(|| format!("the folder {} does not exist", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn server() -> (Server, PathBuf) {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/typescript");
        let dir = std::env::temp_dir().join(format!(
            "und-mcp-test-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let db = dir.join("graph.db");
        (Server::new(project_root(&root).unwrap(), Some(db)), dir)
    }

    fn request(id: i64, method: &str, params: Value) -> Value {
        json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params })
    }

    #[test]
    fn handshake_answers_with_the_asked_version() {
        let (server, _) = server();
        let reply = server
            .handle(&request(
                1,
                "initialize",
                json!({ "protocolVersion": "2025-06-18" }),
            ))
            .unwrap();
        assert_eq!(reply["result"]["protocolVersion"], "2025-06-18");
        assert_eq!(reply["result"]["serverInfo"]["name"], "und");
        assert!(reply["result"]["capabilities"]["tools"].is_object());
        // An unknown version gets the newest one this server speaks.
        let reply = server
            .handle(&request(
                2,
                "initialize",
                json!({ "protocolVersion": "1999-01-01" }),
            ))
            .unwrap();
        assert_eq!(reply["result"]["protocolVersion"], VERSIONS[0]);
    }

    #[test]
    fn notifications_get_no_reply() {
        let (server, _) = server();
        let note = json!({ "jsonrpc": "2.0", "method": "notifications/initialized" });
        assert!(server.handle(&note).is_none());
    }

    #[test]
    fn lists_every_tool_with_a_schema() {
        let (server, _) = server();
        let reply = server.handle(&request(1, "tools/list", json!({}))).unwrap();
        let tools = reply["result"]["tools"].as_array().unwrap();
        let names: Vec<_> = tools.iter().map(|t| t["name"].as_str().unwrap()).collect();
        assert_eq!(
            names,
            [
                "pack",
                "about",
                "find_definition",
                "callers",
                "callees",
                "imports",
                "importers",
                "changes"
            ]
        );
        for tool in tools {
            assert_eq!(tool["inputSchema"]["type"], "object");
        }
    }

    #[test]
    fn answers_who_calls_a_function_from_the_map() {
        let (server, dir) = server();
        let reply = server
            .handle(&request(
                1,
                "tools/call",
                json!({ "name": "callers", "arguments": { "name": "add" } }),
            ))
            .unwrap();
        let result = &reply["result"];
        assert!(result.get("isError").is_none(), "{result}");
        let text = result["content"][0]["text"].as_str().unwrap();
        assert!(text.contains("src/lib/math.ts#add"), "{text}");
        assert!(text.contains("src/app.ts#main"), "{text}");
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn packs_the_files_for_a_task_in_plain_words() {
        let (server, dir) = server();
        let call = |arguments: Value| {
            let reply = server
                .handle(&request(
                    1,
                    "tools/call",
                    json!({ "name": "pack", "arguments": arguments }),
                ))
                .unwrap();
            reply["result"].clone()
        };
        let result = call(json!({ "task": "the store keeps a circle" }));
        assert!(result.get("isError").is_none(), "{result}");
        let text = result["content"][0]["text"].as_str().unwrap();
        // The file the task names comes first, with the reason and lines.
        assert!(text.contains("\n1. src/store.ts"), "{text}");
        assert!(text.contains("its path contains \"store\""), "{text}");
        assert!(text.contains("src/store.ts:7-10"), "{text}");
        // The same words as `und pack` prints.
        let pack = pack_of(
            &server.root,
            "the store keeps a circle",
            server.db.as_deref(),
        )
        .unwrap();
        assert_eq!(text, pack_text(&pack, PACK_TOKENS));
        // A small size limit still shows the first file, and says what is missing.
        let short = call(json!({ "task": "the store keeps a circle", "max_tokens": 1 }));
        let short = short["content"][0]["text"].as_str().unwrap();
        assert!(short.contains("\n1. src/store.ts"), "{short}");
        assert!(!short.contains("\n2. "), "{short}");
        assert!(short.contains("left out to keep this short"), "{short}");
        // No match is an answer in plain words, not an error.
        let none = call(json!({ "task": "payment webhook" }));
        assert!(none.get("isError").is_none(), "{none}");
        let none = none["content"][0]["text"].as_str().unwrap();
        assert!(none.contains("Nothing on the map matches"), "{none}");
        // No task is a tool error.
        assert_eq!(call(json!({}))["isError"], true);
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn a_question_is_added_to_the_trail_with_the_agents_name() {
        let root = std::env::temp_dir().join(format!("und-mcp-trail-{}", std::process::id()));
        std::fs::remove_dir_all(&root).ok();
        std::fs::create_dir_all(root.join(".und")).unwrap();
        std::fs::write(
            root.join("math.ts"),
            "export function add(a: number, b: number) {\n  return a + b;\n}\n",
        )
        .unwrap();
        let root = project_root(&root).unwrap();
        let server = Server::new(root.clone(), None);
        server.handle(&request(
            1,
            "initialize",
            json!({ "protocolVersion": "2025-06-18", "clientInfo": { "name": "claude-code" } }),
        ));
        server.handle(&request(
            2,
            "tools/call",
            json!({ "name": "find_definition", "arguments": { "name": "add" } }),
        ));
        let trail = crate::trail::open(&root).unwrap().unwrap();
        let sessions = trail.sessions().unwrap();
        assert_eq!(sessions.len(), 1);
        assert_eq!(sessions[0].agent, "claude-code");
        let events = trail.events(&sessions[0].session).unwrap();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].kind, TrailKind::Ask);
        assert_eq!(events[0].detail.as_deref(), Some("find_definition add"));
        std::fs::remove_dir_all(root).ok();
    }

    #[test]
    fn a_missing_name_is_a_tool_error_not_a_crash() {
        let (server, dir) = server();
        let reply = server
            .handle(&request(
                1,
                "tools/call",
                json!({ "name": "about", "arguments": { "name": "no_such_thing_here" } }),
            ))
            .unwrap();
        assert_eq!(reply["result"]["isError"], true);
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn an_unknown_method_is_a_protocol_error() {
        let (server, _) = server();
        let reply = server
            .handle(&request(9, "resources/list", json!({})))
            .unwrap();
        assert_eq!(reply["error"]["code"], -32601);
        assert_eq!(reply["id"], 9);
    }
}
