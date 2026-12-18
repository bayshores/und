//! Finds web addresses in the code: the requests a web app sends to a
//! server (`fetch("/scans")`, `postJson("/scans")`), and the addresses a
//! server answers (`@router.post("/scans")`, `app.get("/scans", ...)`).
//! The linker joins the two (`resolve/http.rs`), so the map can follow a
//! click in the app to the server code that answers it.

use std::collections::HashMap;

use tree_sitter::Node;

use crate::lang::Grammar;
use crate::model::HttpUse;

/// A web address found in the code, before we know which definition it
/// belongs to.
pub(crate) struct RawHttp {
    pub found: HttpUse,
    /// Where it is: the call for a request, the answering function's name
    /// for an address.
    pub byte: usize,
    /// `true` for an address the code answers, `false` for a request.
    pub answered: bool,
}

/// The ways of asking a server for something.
const METHODS: &[&str] = &["get", "post", "put", "patch", "delete", "head", "options"];

/// Names a server is usually kept under in JavaScript: `app.get("/x", ...)`.
const SERVER_NAMES: &[&str] = &["app", "router", "server", "fastify", "routes", "route"];

/// Words in a function's name that say it sends a request: `fetch`,
/// `postJson`, `uploadVideo`, `api.get`.
const REQUEST_WORDS: &[&str] = &[
    "fetch", "request", "get", "post", "put", "patch", "delete", "upload", "send", "axios",
];

pub(crate) fn find(grammar: Grammar, root: Node, bytes: &[u8]) -> Vec<RawHttp> {
    match grammar {
        Grammar::TypeScript | Grammar::Tsx => javascript(root, bytes),
        Grammar::Python => python(root, bytes),
        Grammar::Rust => rust(root, bytes),
        Grammar::Go => go(root, bytes),
        _ => Vec::new(),
    }
}

/// Every node below `root`, in order.
fn descendants(root: Node) -> Vec<Node> {
    let mut all = Vec::new();
    let mut stack = vec![root];
    while let Some(node) = stack.pop() {
        all.push(node);
        let mut cursor = node.walk();
        let children: Vec<Node> = node.children(&mut cursor).collect();
        stack.extend(children.into_iter().rev());
    }
    all
}

fn text<'a>(node: Node, bytes: &'a [u8]) -> &'a str {
    node.utf8_text(bytes).unwrap_or("")
}

fn line(node: Node) -> u32 {
    node.start_position().row as u32 + 1
}

/// The words of a name: `postJson` -> `post`, `json`; `upload_video` ->
/// `upload`, `video`.
fn words(name: &str) -> Vec<String> {
    let mut found = Vec::new();
    let mut word = String::new();
    for c in name.chars() {
        if c == '_' || c == '-' || c == '$' {
            if !word.is_empty() {
                found.push(std::mem::take(&mut word));
            }
            continue;
        }
        if c.is_uppercase() && !word.is_empty() {
            found.push(std::mem::take(&mut word));
        }
        word.push(c.to_ascii_lowercase());
    }
    if !word.is_empty() {
        found.push(word);
    }
    found
}

/// `GET`, `POST`... when a word of the name says which.
fn method_in(words: &[String]) -> Option<String> {
    words.iter().find_map(|word| match word.as_str() {
        "del" => Some("DELETE".to_string()),
        _ if METHODS.contains(&word.as_str()) => Some(word.to_uppercase()),
        _ => None,
    })
}

/// The address in a normal form: the part before `?`, each part that
/// changes written `*` (`{id}`, `<int:id>`, `:id`, `${id}`). `None` when
/// nothing of it is fixed text, or it does not start with `/`.
///
/// `\u{0}` marks a value put into the text, like `${scanId}`.
pub(crate) fn normal_path(raw: &str) -> Option<String> {
    let raw = raw.split(['?', '#']).next().unwrap_or("");
    if !raw.starts_with('/') {
        return None;
    }
    let parts: Vec<&str> = raw
        .split('/')
        .filter(|part| !part.is_empty())
        .map(|part| {
            let changes = part.contains('\u{0}')
                || (part.starts_with('{') && part.ends_with('}'))
                || (part.starts_with('<') && part.ends_with('>'))
                || part.starts_with(':')
                || part.starts_with('*');
            if changes {
                "*"
            } else {
                part
            }
        })
        .collect();
    if parts.iter().all(|part| *part == "*") {
        return None;
    }
    Some(format!("/{}", parts.join("/")))
}

// ---------------------------------------------------------------------------
// JavaScript and TypeScript
// ---------------------------------------------------------------------------

/// The text of a string or template argument, with `\u{0}` for each
/// value put into it. Values before the first `/` are a base address,
/// like `${API_BASE_URL}/scans`, and are left out.
fn javascript_text(node: Node, bytes: &[u8]) -> Option<String> {
    match node.kind() {
        "string" => {
            let all = text(node, bytes);
            Some(all.get(1..all.len().saturating_sub(1))?.to_string())
        }
        "template_string" => {
            let mut out = String::new();
            let mut cursor = node.walk();
            for child in node.children(&mut cursor) {
                match child.kind() {
                    "string_fragment" => out.push_str(text(child, bytes)),
                    "template_substitution" => out.push('\u{0}'),
                    _ => {}
                }
            }
            let start = out.find('/')?;
            if out[..start].chars().any(|c| c != '\u{0}') {
                return None;
            }
            Some(out[start..].to_string())
        }
        _ => None,
    }
}

/// A string or template property of an options object: `{ method: "POST" }`,
/// `{ url: "/api/v1/items/" }`.
fn string_option(node: Node, name: &str, bytes: &[u8]) -> Option<String> {
    if node.kind() != "object" {
        return None;
    }
    let mut cursor = node.walk();
    let pairs: Vec<Node> = node.named_children(&mut cursor).collect();
    pairs.into_iter().find_map(|pair| {
        let key = pair.child_by_field_name("key")?;
        if text(key, bytes).trim_matches(['"', '\'']) != name {
            return None;
        }
        javascript_text(pair.child_by_field_name("value")?, bytes)
    })
}

/// The `method` of an options object: `{ method: "POST" }`.
fn method_option(node: Node, bytes: &[u8]) -> Option<String> {
    Some(string_option(node, "method", bytes)?.to_uppercase())
}

/// The `url` of an options object: `{ url: "/api/v1/items/" }`.
fn url_option(node: Node, bytes: &[u8]) -> Option<String> {
    string_option(node, "url", bytes)
}

fn javascript(root: Node, bytes: &[u8]) -> Vec<RawHttp> {
    let mut found = Vec::new();
    for call in descendants(root) {
        if call.kind() != "call_expression" {
            continue;
        }
        let Some(mut function) = call.child_by_field_name("function") else {
            continue;
        };
        // tree-sitter reads `await post<T>(...)` as a call of `await post`.
        if function.kind() == "await_expression" {
            match function.named_child(0) {
                Some(inner) => function = inner,
                None => continue,
            }
        }
        let (receiver, name) = match function.kind() {
            "identifier" => (None, text(function, bytes)),
            "member_expression" => {
                let receiver = function
                    .child_by_field_name("object")
                    .filter(|object| object.kind() == "identifier")
                    .map(|object| text(object, bytes));
                let Some(property) = function.child_by_field_name("property") else {
                    continue;
                };
                (receiver, text(property, bytes))
            }
            _ => continue,
        };
        let Some(arguments) = call.child_by_field_name("arguments") else {
            continue;
        };
        let mut cursor = arguments.walk();
        let args: Vec<Node> = arguments.named_children(&mut cursor).collect();
        let name_words = words(name);
        let lower = name.to_lowercase();
        let handler = args.get(1..).unwrap_or(&[]).iter().any(|arg| {
            matches!(
                arg.kind(),
                "arrow_function" | "function_expression" | "function"
            )
        });
        let server = receiver.is_some_and(|receiver| SERVER_NAMES.contains(&receiver));
        let route_method = METHODS.contains(&lower.as_str()) || lower == "all";
        let is_route = route_method && (handler || (server && args.len() >= 2));
        let positional_path = args
            .first()
            .and_then(|first| javascript_text(*first, bytes))
            .and_then(|raw| {
                if let Some(path) = normal_path(&raw) {
                    Some(path)
                } else if is_route
                    && server
                    && !raw.is_empty()
                    && !raw.starts_with('/')
                    && !raw.contains("://")
                    && !raw.chars().any(char::is_whitespace)
                {
                    normal_path(&format!("/{raw}"))
                } else {
                    None
                }
            });
        let (path, from_object, options_arg) = if let Some(path) = positional_path {
            (path, false, args.get(1).copied())
        } else if let Some(path) = args
            .first()
            .and_then(|first| url_option(*first, bytes))
            .and_then(|raw| normal_path(&raw))
        {
            (path, true, args.first().copied())
        } else if let Some(path) = args
            .get(1)
            .and_then(|second| url_option(*second, bytes))
            .and_then(|raw| normal_path(&raw))
        {
            (path, true, args.get(1).copied())
        } else {
            continue;
        };
        if !from_object && is_route {
            found.push(RawHttp {
                found: HttpUse {
                    method: (lower != "all").then(|| lower.to_uppercase()),
                    path,
                    line: line(call),
                    in_def: None,
                },
                byte: call.start_byte(),
                answered: true,
            });
            continue;
        }
        if !name_words
            .iter()
            .any(|word| REQUEST_WORDS.contains(&word.as_str()))
        {
            continue;
        }
        let method = method_in(&name_words).or_else(|| {
            let options = options_arg.and_then(|options| method_option(options, bytes));
            match (lower.as_str(), options) {
                (_, Some(method)) => Some(method),
                // `fetch` asks with GET unless it says otherwise.
                ("fetch", None) => Some("GET".to_string()),
                _ => None,
            }
        });
        found.push(RawHttp {
            found: HttpUse {
                method,
                path,
                line: line(call),
                in_def: None,
            },
            byte: call.start_byte(),
            answered: false,
        });
    }
    found
}

// ---------------------------------------------------------------------------
// Python
// ---------------------------------------------------------------------------

/// The text of a Python string, with `\u{0}` for each `{value}` of an
/// f-string.
fn python_text(node: Node, bytes: &[u8]) -> Option<String> {
    if node.kind() != "string" {
        return None;
    }
    let mut out = String::new();
    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        match child.kind() {
            "string_content" => out.push_str(text(child, bytes)),
            "interpolation" => out.push('\u{0}'),
            _ => {}
        }
    }
    Some(out)
}

/// A keyword argument's value: `prefix="/scans"` in `APIRouter(...)`.
fn keyword<'a>(arguments: Node<'a>, name: &str, bytes: &[u8]) -> Option<Node<'a>> {
    let mut cursor = arguments.walk();
    let found = arguments
        .named_children(&mut cursor)
        .filter(|arg| arg.kind() == "keyword_argument")
        .find(|arg| {
            arg.child_by_field_name("name")
                .is_some_and(|key| text(key, bytes) == name)
        })
        .and_then(|arg| arg.child_by_field_name("value"));
    found
}

fn first_positional(arguments: Node) -> Option<Node> {
    let mut cursor = arguments.walk();
    let found = arguments
        .named_children(&mut cursor)
        .find(|arg| arg.kind() != "keyword_argument" && arg.kind() != "comment");
    found
}

fn python(root: Node, bytes: &[u8]) -> Vec<RawHttp> {
    let all = descendants(root);

    // `router = APIRouter(prefix="/scans")`, `bp = Blueprint(..., url_prefix="/x")`.
    let mut prefixes: Vec<(String, String)> = Vec::new();
    for node in &all {
        if node.kind() != "assignment" {
            continue;
        }
        let (Some(left), Some(right)) = (
            node.child_by_field_name("left"),
            node.child_by_field_name("right"),
        ) else {
            continue;
        };
        if left.kind() != "identifier" || right.kind() != "call" {
            continue;
        }
        let Some(arguments) = right.child_by_field_name("arguments") else {
            continue;
        };
        let prefix = keyword(arguments, "prefix", bytes)
            .or_else(|| keyword(arguments, "url_prefix", bytes))
            .and_then(|value| python_text(value, bytes));
        if let Some(prefix) = prefix {
            prefixes.push((text(left, bytes).to_string(), prefix));
        }
    }

    let mut found = Vec::new();
    for node in &all {
        let (call, answered) = match node.kind() {
            // `@router.post("/scans")` above a function.
            "decorator" => {
                let Some(call) = node.named_child(0).filter(|child| child.kind() == "call") else {
                    continue;
                };
                (call, true)
            }
            // `client.post("/scans")` in a test, `requests.get(...)`.
            "call"
                if node
                    .parent()
                    .is_none_or(|parent| parent.kind() != "decorator") =>
            {
                (*node, false)
            }
            _ => continue,
        };
        let Some(function) = call.child_by_field_name("function") else {
            continue;
        };
        if function.kind() != "attribute" {
            continue;
        }
        let (Some(object), Some(attribute)) = (
            function.child_by_field_name("object"),
            function.child_by_field_name("attribute"),
        ) else {
            continue;
        };
        let name = text(attribute, bytes);
        let Some(arguments) = call.child_by_field_name("arguments") else {
            continue;
        };
        let method = if METHODS.contains(&name) {
            Some(name.to_uppercase())
        } else if answered && matches!(name, "route" | "api_route" | "websocket") {
            // `methods=["POST"]`; without it, any.
            keyword(arguments, "methods", bytes)
                .and_then(|list| list.named_child(0))
                .and_then(|first| python_text(first, bytes))
                .map(|method| method.to_uppercase())
        } else {
            continue;
        };
        let Some(raw) = first_positional(arguments).and_then(|arg| python_text(arg, bytes)) else {
            continue;
        };
        let prefix = prefixes
            .iter()
            .find(|(owner, _)| *owner == text(object, bytes))
            .map(|(_, prefix)| prefix.as_str());
        let raw = match prefix {
            Some(prefix) if answered => format!("{prefix}{raw}"),
            _ => raw,
        };
        let Some(path) = normal_path(&raw) else {
            continue;
        };
        // An address belongs to the function below its decorator.
        let byte = if answered {
            let Some(function) = node
                .parent()
                .and_then(|decorated| decorated.child_by_field_name("definition"))
                .and_then(|definition| definition.child_by_field_name("name"))
            else {
                continue;
            };
            function.start_byte()
        } else {
            call.start_byte()
        };
        found.push(RawHttp {
            found: HttpUse {
                method,
                path,
                line: line(call),
                in_def: None,
            },
            byte,
            answered,
        });
    }
    found
}

// ---------------------------------------------------------------------------
// Rust (axum, actix-web, rocket)
// ---------------------------------------------------------------------------

fn rust_string(node: Node, bytes: &[u8]) -> Option<String> {
    match node.kind() {
        "string_literal" => {
            let raw = text(node, bytes);
            Some(raw.strip_prefix('"')?.strip_suffix('"')?.to_string())
        }
        "raw_string_literal" => {
            let raw = text(node, bytes);
            let start = raw.find('"')?;
            let end = raw.rfind('"')?;
            (end > start).then(|| raw[start + 1..end].to_string())
        }
        _ => None,
    }
}

/// Last segment of an identifier, scoped identifier, or field expression.
fn rust_call_name<'a>(function: Node<'a>, bytes: &'a [u8]) -> Option<&'a str> {
    match function.kind() {
        "identifier" => Some(text(function, bytes)),
        "scoped_identifier" => function.child_by_field_name("name").map(|n| text(n, bytes)),
        "field_expression" => function
            .child_by_field_name("field")
            .map(|n| text(n, bytes)),
        _ => None,
    }
}

/// If `arg` names a local function (either `handler` or `mod::handler`),
/// return that function's `start_byte` so the route attaches to it.
fn rust_handler_byte(arg: Node, bytes: &[u8], fn_bytes: &HashMap<&str, usize>) -> Option<usize> {
    let name = match arg.kind() {
        "identifier" => text(arg, bytes),
        "scoped_identifier" => text(arg.child_by_field_name("name")?, bytes),
        _ => return None,
    };
    fn_bytes.get(name).copied()
}

/// Prefix from enclosing `.nest("/api", ...)` or `scope("/api")` calls.
fn rust_enclosing_prefix(node: Node, bytes: &[u8]) -> String {
    let mut prefixes = Vec::new();
    let mut cur = node.parent();
    while let Some(parent) = cur {
        if parent.kind() == "call_expression" {
            if let Some(func) = parent.child_by_field_name("function") {
                if matches!(rust_call_name(func, bytes), Some("nest" | "scope")) {
                    if let Some(args) = parent.child_by_field_name("arguments") {
                        if let Some(first) = args.named_child(0) {
                            if let Some(p) = rust_string(first, bytes) {
                                if p.starts_with('/') {
                                    prefixes.push(p);
                                }
                            }
                        }
                    }
                }
            }
        }
        cur = parent.parent();
    }
    prefixes.reverse();
    prefixes.concat()
}

fn rust(root: Node, bytes: &[u8]) -> Vec<RawHttp> {
    let all = descendants(root);

    // Map local function names to their start_byte so route registrations
    // attach directly to the handler function when defined in the same file.
    let mut fn_bytes: HashMap<&str, usize> = HashMap::new();
    for node in &all {
        if node.kind() == "function_item" {
            if let Some(name) = node.child_by_field_name("name") {
                fn_bytes
                    .entry(text(name, bytes))
                    .or_insert(node.start_byte());
            }
        }
    }

    let mut found = Vec::new();

    for node in &all {
        // 1. Actix-web / Rocket attribute macros: `#[get("/scans")]`,
        //    `#[actix_web::post("/scans")]`, `#[route("/scans", method = "GET")]`.
        if node.kind() == "attribute_item" {
            let Some(attr) = node.named_child(0).filter(|n| n.kind() == "attribute") else {
                continue;
            };
            let mut cursor = attr.walk();
            let children: Vec<Node> = attr.named_children(&mut cursor).collect();
            let Some(head) = children.first() else {
                continue;
            };
            let attr_name = match head.kind() {
                "identifier" => text(*head, bytes),
                "scoped_identifier" => head
                    .child_by_field_name("name")
                    .map(|n| text(n, bytes))
                    .unwrap_or(""),
                _ => continue,
            };
            let lower = attr_name.to_ascii_lowercase();
            let is_method = METHODS.contains(&lower.as_str());
            if !is_method && lower != "route" {
                continue;
            }
            let Some(tree) = children.iter().find(|n| n.kind() == "token_tree") else {
                continue;
            };
            let tree_nodes = descendants(*tree);
            let strings: Vec<String> = tree_nodes
                .iter()
                .filter_map(|n| rust_string(*n, bytes))
                .collect();
            let Some(raw_path) = strings.first() else {
                continue;
            };
            let Some(path) = normal_path(raw_path) else {
                continue;
            };
            let method = if is_method {
                Some(lower.to_uppercase())
            } else {
                // `#[route("/scans", method = "POST")]`
                strings
                    .iter()
                    .skip(1)
                    .find(|s| METHODS.contains(&s.to_ascii_lowercase().as_str()))
                    .map(|s| s.to_uppercase())
            };
            // Attach to the following `function_item` (skipping sibling attributes/comments).
            let mut sib = node.next_named_sibling();
            let mut fn_byte = None;
            while let Some(s) = sib {
                match s.kind() {
                    "attribute_item" | "line_comment" | "block_comment" => {
                        sib = s.next_named_sibling();
                    }
                    "function_item" => {
                        fn_byte = Some(s.start_byte());
                        break;
                    }
                    _ => break,
                }
            }
            let Some(byte) = fn_byte else {
                continue;
            };
            found.push(RawHttp {
                found: HttpUse {
                    method,
                    path,
                    line: line(*node),
                    in_def: None,
                },
                byte,
                answered: true,
            });
            continue;
        }

        // 2. Axum `.route("/path", get(handler).post(handler2))` and
        //    Actix `.route("/path", web::get().to(handler))` / `web::resource("/path").route(...)`.
        if node.kind() != "call_expression" {
            continue;
        }
        let Some(function) = node.child_by_field_name("function") else {
            continue;
        };
        if rust_call_name(function, bytes) != Some("route") {
            continue;
        }
        let Some(arguments) = node.child_by_field_name("arguments") else {
            continue;
        };
        let mut arg_cursor = arguments.walk();
        let args: Vec<Node> = arguments.named_children(&mut arg_cursor).collect();

        // Determine `(raw_path, handler_expr)` from either `.route("/p", expr)`
        // or `web::resource("/p").route(expr)`.
        let (raw_path, handler_expr) = if args.len() >= 2 {
            let Some(p) = rust_string(args[0], bytes) else {
                continue;
            };
            (p, args[1])
        } else if args.len() == 1 && function.kind() == "field_expression" {
            let Some(recv) = function.child_by_field_name("value") else {
                continue;
            };
            if recv.kind() != "call_expression" {
                continue;
            }
            let Some(recv_fn) = recv.child_by_field_name("function") else {
                continue;
            };
            if rust_call_name(recv_fn, bytes) != Some("resource") {
                continue;
            }
            let Some(recv_args) = recv.child_by_field_name("arguments") else {
                continue;
            };
            let mut rc = recv_args.walk();
            let Some(first) = recv_args.named_children(&mut rc).next() else {
                continue;
            };
            let Some(p) = rust_string(first, bytes) else {
                continue;
            };
            (p, args[0])
        } else {
            continue;
        };

        let prefix = rust_enclosing_prefix(*node, bytes);
        let full = if prefix.is_empty() {
            raw_path
        } else {
            format!("{prefix}{raw_path}")
        };
        let Some(path) = normal_path(&full) else {
            continue;
        };

        // Walk method calls inside `handler_expr` in source order:
        // `get(h)`, `routing::post(h)`, `get(h1).post(h2)`, `web::get().to(h)`.
        let mut method_calls: Vec<Node> = descendants(handler_expr)
            .into_iter()
            .filter(|sub| sub.kind() == "call_expression")
            .collect();
        method_calls.sort_by_key(|sub| {
            sub.child_by_field_name("function")
                .map(|f| match f.kind() {
                    "field_expression" => f
                        .child_by_field_name("field")
                        .map_or(f.start_byte(), |field| field.start_byte()),
                    _ => f.start_byte(),
                })
                .unwrap_or_else(|| sub.start_byte())
        });
        let mut added = false;
        for sub in method_calls {
            let Some(sub_fn) = sub.child_by_field_name("function") else {
                continue;
            };
            let Some(sub_name) = rust_call_name(sub_fn, bytes) else {
                continue;
            };
            let lower = sub_name.to_ascii_lowercase();
            let method = if METHODS.contains(&lower.as_str()) {
                Some(lower.to_uppercase())
            } else if lower == "any" {
                None
            } else {
                continue;
            };

            // Try to find the local handler function from `get(handler)` or `web::get().to(handler)`.
            let mut byte = node.start_byte();
            if let Some(sub_args) = sub.child_by_field_name("arguments") {
                if let Some(first_arg) = sub_args.named_child(0) {
                    if let Some(hb) = rust_handler_byte(first_arg, bytes, &fn_bytes) {
                        byte = hb;
                    }
                }
            }
            if byte == node.start_byte() {
                // Check Actix `web::get().to(handler)` where `sub` is the receiver of `.to(handler)`.
                if let Some(field_parent) = sub.parent().filter(|p| p.kind() == "field_expression")
                {
                    if let Some(to_call) = field_parent
                        .parent()
                        .filter(|p| p.kind() == "call_expression")
                    {
                        if to_call
                            .child_by_field_name("function")
                            .and_then(|f| rust_call_name(f, bytes))
                            == Some("to")
                        {
                            if let Some(to_args) = to_call.child_by_field_name("arguments") {
                                if let Some(first_arg) = to_args.named_child(0) {
                                    if let Some(hb) = rust_handler_byte(first_arg, bytes, &fn_bytes)
                                    {
                                        byte = hb;
                                    }
                                }
                            }
                        }
                    }
                }
            }

            found.push(RawHttp {
                found: HttpUse {
                    method,
                    path: path.clone(),
                    line: line(*node),
                    in_def: None,
                },
                byte,
                answered: true,
            });
            added = true;
        }
        if !added {
            found.push(RawHttp {
                found: HttpUse {
                    method: None,
                    path,
                    line: line(*node),
                    in_def: None,
                },
                byte: node.start_byte(),
                answered: true,
            });
        }
    }

    found
}

// ---------------------------------------------------------------------------
// Go (net/http, chi, gin, echo, fiber)
// ---------------------------------------------------------------------------

const GO_NON_ROUTERS: &[&str] = &[
    "headers", "header", "values", "query", "params", "env", "config", "cache", "store", "map",
    "dict", "ctx", "context", "flags", "viper",
];

fn go_string(node: Node, bytes: &[u8]) -> Option<String> {
    match node.kind() {
        "interpreted_string_literal" => {
            let raw = text(node, bytes);
            Some(raw.strip_prefix('"')?.strip_suffix('"')?.to_string())
        }
        "raw_string_literal" => {
            let raw = text(node, bytes);
            Some(raw.strip_prefix('`')?.strip_suffix('`')?.to_string())
        }
        _ => None,
    }
}

/// Go 1.22 net/http pattern: `"GET /scans/{id}"` -> `(Some("GET"), "/scans/{id}")`.
fn split_go_pattern(raw: &str) -> (Option<String>, &str) {
    if let Some((first, rest)) = raw.split_once(' ') {
        let lower = first.to_ascii_lowercase();
        let trimmed = rest.trim_start();
        if METHODS.contains(&lower.as_str()) && trimmed.starts_with('/') {
            return (Some(lower.to_uppercase()), trimmed);
        }
    }
    (None, raw)
}

fn go_handler_byte(arg: Node, bytes: &[u8], fn_bytes: &HashMap<&str, usize>) -> Option<usize> {
    let name = match arg.kind() {
        "identifier" => text(arg, bytes),
        "selector_expression" => text(arg.child_by_field_name("field")?, bytes),
        _ => return None,
    };
    fn_bytes.get(name).copied()
}

fn go_walk(
    node: Node,
    bytes: &[u8],
    enclosing_prefix: &str,
    group_prefixes: &HashMap<String, String>,
    fn_bytes: &HashMap<&str, usize>,
    found: &mut Vec<RawHttp>,
) {
    if node.kind() == "call_expression" {
        if let (Some(function), Some(arguments)) = (
            node.child_by_field_name("function"),
            node.child_by_field_name("arguments"),
        ) {
            if function.kind() == "selector_expression" {
                let operand = function.child_by_field_name("operand");
                let field = function.child_by_field_name("field");
                if let (Some(operand), Some(field)) = (operand, field) {
                    let recv = text(operand, bytes);
                    let method_name = text(field, bytes);
                    let lower = method_name.to_ascii_lowercase();
                    let mut ac = arguments.walk();
                    let args: Vec<Node> = arguments.named_children(&mut ac).collect();

                    // Chi `r.Route("/scans", func(r chi.Router) { ... })`
                    if lower == "route" && args.len() >= 2 {
                        if let Some(seg) = go_string(args[0], bytes) {
                            let next_prefix = format!("{enclosing_prefix}{seg}");
                            let mut c = node.walk();
                            for child in node.children(&mut c) {
                                go_walk(
                                    child,
                                    bytes,
                                    &next_prefix,
                                    group_prefixes,
                                    fn_bytes,
                                    found,
                                );
                            }
                            return;
                        }
                    }

                    let recv_lower = recv.to_ascii_lowercase();
                    if !GO_NON_ROUTERS.contains(&recv_lower.as_str()) && args.len() >= 2 {
                        let is_handle = matches!(lower.as_str(), "handlefunc" | "handle");
                        let is_http_method = METHODS.contains(&lower.as_str()) || lower == "any";
                        if is_handle || is_http_method {
                            if let Some(raw_str) = go_string(args[0], bytes) {
                                let (pattern_method, raw_path) = if is_handle {
                                    split_go_pattern(&raw_str)
                                } else {
                                    (None, raw_str.as_str())
                                };
                                let method = if is_handle {
                                    pattern_method
                                } else if lower == "any" {
                                    None
                                } else {
                                    Some(lower.to_uppercase())
                                };
                                let group_prefix =
                                    group_prefixes.get(recv).map(String::as_str).unwrap_or("");
                                let combined =
                                    format!("{enclosing_prefix}{group_prefix}{raw_path}");
                                if let Some(path) = normal_path(&combined) {
                                    // Gin/Chi allow middleware args before the final handler.
                                    let byte = args[1..]
                                        .iter()
                                        .rev()
                                        .find_map(|arg| go_handler_byte(*arg, bytes, fn_bytes))
                                        .unwrap_or_else(|| node.start_byte());
                                    found.push(RawHttp {
                                        found: HttpUse {
                                            method,
                                            path,
                                            line: line(node),
                                            in_def: None,
                                        },
                                        byte,
                                        answered: true,
                                    });
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        go_walk(
            child,
            bytes,
            enclosing_prefix,
            group_prefixes,
            fn_bytes,
            found,
        );
    }
}

fn go(root: Node, bytes: &[u8]) -> Vec<RawHttp> {
    let all = descendants(root);

    let mut fn_bytes: HashMap<&str, usize> = HashMap::new();
    let mut group_prefixes: HashMap<String, String> = HashMap::new();
    for node in &all {
        match node.kind() {
            "function_declaration" | "method_declaration" => {
                if let Some(name) = node.child_by_field_name("name") {
                    fn_bytes
                        .entry(text(name, bytes))
                        .or_insert(node.start_byte());
                }
            }
            // `v1 := r.Group("/api/v1")` (Gin / Echo / Fiber)
            "short_var_declaration" | "assignment_statement" => {
                let (Some(left), Some(right)) = (
                    node.child_by_field_name("left"),
                    node.child_by_field_name("right"),
                ) else {
                    continue;
                };
                let mut lc = left.walk();
                let mut rc = right.walk();
                let (Some(lhs), Some(rhs)) = (
                    left.named_children(&mut lc).next(),
                    right.named_children(&mut rc).next(),
                ) else {
                    continue;
                };
                if lhs.kind() != "identifier" || rhs.kind() != "call_expression" {
                    continue;
                }
                let Some(func) = rhs.child_by_field_name("function") else {
                    continue;
                };
                if func.kind() != "selector_expression" {
                    continue;
                }
                let field_name = func
                    .child_by_field_name("field")
                    .map(|f| text(f, bytes))
                    .unwrap_or("");
                if !matches!(field_name, "Group" | "PathPrefix") {
                    continue;
                }
                let Some(args) = rhs.child_by_field_name("arguments") else {
                    continue;
                };
                if let Some(first) = args.named_child(0) {
                    if let Some(prefix) = go_string(first, bytes) {
                        if prefix.starts_with('/') {
                            let parent_prefix = func
                                .child_by_field_name("operand")
                                .and_then(|op| group_prefixes.get(text(op, bytes)))
                                .cloned()
                                .unwrap_or_default();
                            group_prefixes.insert(
                                text(lhs, bytes).to_string(),
                                format!("{parent_prefix}{prefix}"),
                            );
                        }
                    }
                }
            }
            _ => {}
        }
    }

    let mut found = Vec::new();
    go_walk(root, bytes, "", &group_prefixes, &fn_bytes, &mut found);
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_get_one_form() {
        assert_eq!(normal_path("/scans?limit=\u{0}").as_deref(), Some("/scans"));
        assert_eq!(
            normal_path("/scans/\u{0}/video").as_deref(),
            Some("/scans/*/video")
        );
        assert_eq!(
            normal_path("/scans/{scan_id}/video/").as_deref(),
            Some("/scans/*/video")
        );
        assert_eq!(normal_path("/users/:id").as_deref(), Some("/users/*"));
        assert_eq!(normal_path("/\u{0}"), None);
        assert_eq!(normal_path("scans"), None);
        assert_eq!(normal_path("https://example.com/scans"), None);
    }

    #[test]
    fn names_are_split_into_words() {
        assert_eq!(words("postJson"), ["post", "json"]);
        assert_eq!(words("upload_video"), ["upload", "video"]);
        assert_eq!(method_in(&words("postForm")).as_deref(), Some("POST"));
        assert_eq!(method_in(&words("computeInput")), None);
    }
}

#[cfg(test)]
mod found_in_code {
    use crate::extract::extract;
    use crate::lang::Grammar;

    fn requests(source: &str) -> Vec<(Option<String>, String)> {
        let facts = extract(Grammar::TypeScript, source).unwrap();
        facts
            .requests
            .into_iter()
            .map(|found| (found.method, found.path))
            .collect()
    }

    fn routes(grammar: Grammar, source: &str) -> Vec<(Option<String>, String)> {
        extract(grammar, source)
            .unwrap()
            .routes
            .into_iter()
            .map(|found| (found.method, found.path))
            .collect()
    }

    #[test]
    fn a_javascript_server_s_addresses_are_not_requests() {
        let source = "app.get('/health', (req, res) => res.send('ok'));
router.post('/scans/:id', save);
export function list() { return api.get('/scans'); }
";
        assert_eq!(
            routes(Grammar::TypeScript, source),
            [
                (Some("GET".to_string()), "/health".to_string()),
                (Some("POST".to_string()), "/scans/*".to_string()),
            ]
        );
        assert_eq!(
            requests(source),
            [(Some("GET".to_string()), "/scans".to_string())]
        );
    }

    #[test]
    fn python_addresses_take_their_router_s_prefix() {
        let source = "router = APIRouter(prefix=\"/scans\")\n\n@router.post(\"/{scan_id}/video\")\ndef upload(scan_id):\n    pass\n\n@app.route(\"/health\", methods=[\"GET\"])\ndef health():\n    pass\n";
        assert_eq!(
            routes(Grammar::Python, source),
            [
                (Some("POST".to_string()), "/scans/*/video".to_string()),
                (Some("GET".to_string()), "/health".to_string()),
            ]
        );
        let facts = extract(
            Grammar::Python,
            "def test_it(client):\n    client.post(f\"/scans/{scan_id}/video\")\n",
        )
        .unwrap();
        assert_eq!(facts.requests[0].path, "/scans/*/video");
        assert_eq!(facts.requests[0].in_def, Some(0));
    }

    #[test]
    fn requests_after_await_are_found() {
        let found = requests(
            "export async function createScan(): Promise<string> {\n  const data = await postJson<{ id: string }>('/scans', 'create scan failed')\n  return data.id\n}\n",
        );
        assert_eq!(found, [(Some("POST".to_string()), "/scans".to_string())]);
    }

    #[test]
    fn rust_axum_and_actix_routes_are_found_and_attached_to_handlers() {
        let axum_src = r#"
async fn list_scans() {}
async fn create_scan() {}

fn app() {
    let api = Router::new()
        .route("/scans", get(list_scans).post(create_scan));
    Router::new().nest("/api", api);
}
"#;
        let facts = extract(Grammar::Rust, axum_src).unwrap();
        let found: Vec<(Option<&str>, &str, Option<&str>)> = facts
            .routes
            .iter()
            .map(|r| {
                (
                    r.method.as_deref(),
                    r.path.as_str(),
                    r.in_def.map(|i| facts.defs[i].name.as_str()),
                )
            })
            .collect();
        assert_eq!(
            found,
            vec![
                (Some("GET"), "/scans", Some("list_scans")),
                (Some("POST"), "/scans", Some("create_scan")),
            ]
        );

        let actix_src = r#"
#[get("/health")]
async fn health() {}

#[actix_web::post("/scans/{id}")]
async fn update_scan() {}

fn configure(cfg: &mut ServiceConfig) {
    cfg.service(web::resource("/items/{id}").route(web::delete().to(delete_item)));
}

async fn delete_item() {}
"#;
        let actix_facts = extract(Grammar::Rust, actix_src).unwrap();
        let actix_found: Vec<(Option<&str>, &str, Option<&str>)> = actix_facts
            .routes
            .iter()
            .map(|r| {
                (
                    r.method.as_deref(),
                    r.path.as_str(),
                    r.in_def.map(|i| actix_facts.defs[i].name.as_str()),
                )
            })
            .collect();
        assert_eq!(
            actix_found,
            vec![
                (Some("GET"), "/health", Some("health")),
                (Some("POST"), "/scans/*", Some("update_scan")),
                (Some("DELETE"), "/items/*", Some("delete_item")),
            ]
        );
    }

    #[test]
    fn go_net_http_chi_and_gin_routes_are_found() {
        let go_src = r#"package server

func listScans(w http.ResponseWriter, r *http.Request) {}
func updateScan(w http.ResponseWriter, r *http.Request) {}
func getItem(w http.ResponseWriter, r *http.Request) {}
func createItem(c *gin.Context) {}

func register(mux *http.ServeMux, r chi.Router, g *gin.Engine) {
    http.HandleFunc("/scans", listScans)
    mux.HandleFunc("POST /scans/{id}", updateScan)
    r.Route("/api", func(r chi.Router) {
        r.Get("/items/{id}", getItem)
    })
    v1 := g.Group("/v1")
    v1.POST("/items/:id", authMiddleware, createItem)
}
"#;
        let facts = extract(Grammar::Go, go_src).unwrap();
        let found: Vec<(Option<&str>, &str, Option<&str>)> = facts
            .routes
            .iter()
            .map(|r| {
                (
                    r.method.as_deref(),
                    r.path.as_str(),
                    r.in_def.map(|i| facts.defs[i].name.as_str()),
                )
            })
            .collect();
        assert_eq!(
            found,
            vec![
                (None, "/scans", Some("listScans")),
                (Some("POST"), "/scans/*", Some("updateScan")),
                (Some("GET"), "/api/items/*", Some("getItem")),
                (Some("POST"), "/v1/items/*", Some("createItem")),
            ]
        );
    }

    #[test]
    fn javascript_koa_routes_without_leading_slash_are_found() {
        let source = r#"
router.post("documents.list", auth(), async (ctx) => {
    ctx.body = [];
});
$.get("data/items.json", function(d){});
cache.get("session", (e,v)=>{});
chrome.storage.local.get("settings", cb);
export function helper() {
    return api.get("not-a-path");
}
"#;
        assert_eq!(
            routes(Grammar::TypeScript, source),
            [(Some("POST".to_string()), "/documents.list".to_string())]
        );
        assert!(requests(source).is_empty());
    }

    #[test]
    fn javascript_object_options_requests_are_found() {
        let source = r#"
export function loginAccessToken(options) {
    return (options.client ?? client).post<Res, Err>({
        ...urlSearchParamsBodySerializer,
        responseType: 'json',
        url: '/api/v1/login/access-token',
        ...options,
    });
}
export function readItems(options) {
    return (options?.client ?? client).get<Res>({
        url: '/api/v1/items/',
    });
}
export function deleteItem(options) {
    return (options.client ?? client).delete({
        url: '/api/v1/items/{id}',
    });
}
export function customPut() {
    return request({ method: 'put', url: '/api/v1/items/{id}' });
}
export function openApiPost() {
    return request(OpenAPI, { method: 'POST', url: '/api/v1/users/' });
}
export function notARoute() {
    return server.post({ url: '/api/v1/items/' }, handler);
}
"#;
        let facts = extract(Grammar::TypeScript, source).unwrap();
        assert!(facts.routes.is_empty(), "routes: {:?}", facts.routes);
        let found: Vec<(Option<String>, String)> = facts
            .requests
            .into_iter()
            .map(|r| (r.method, r.path))
            .collect();
        assert_eq!(
            found,
            [
                (
                    Some("POST".to_string()),
                    "/api/v1/login/access-token".to_string()
                ),
                (Some("GET".to_string()), "/api/v1/items".to_string()),
                (Some("DELETE".to_string()), "/api/v1/items/*".to_string()),
                (Some("PUT".to_string()), "/api/v1/items/*".to_string()),
                (Some("POST".to_string()), "/api/v1/users".to_string()),
                (Some("POST".to_string()), "/api/v1/items".to_string()),
            ]
        );
    }
}
