//! Finds web addresses in the code: the requests a web app sends to a
//! server (`fetch("/scans")`, `postJson("/scans")`), and the addresses a
//! server answers (`@router.post("/scans")`, `app.get("/scans", ...)`).
//! The linker joins the two (`resolve/http.rs`), so the map can follow a
//! click in the app to the server code that answers it.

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
        Grammar::Rust | Grammar::Go => Vec::new(),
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
                || part.starts_with(':');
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

/// The `method` of an options object: `{ method: "POST" }`.
fn method_option(node: Node, bytes: &[u8]) -> Option<String> {
    if node.kind() != "object" {
        return None;
    }
    let mut cursor = node.walk();
    let pairs: Vec<Node> = node.named_children(&mut cursor).collect();
    pairs.into_iter().find_map(|pair| {
        let key = pair.child_by_field_name("key")?;
        if text(key, bytes).trim_matches(['"', '\'']) != "method" {
            return None;
        }
        let value = javascript_text(pair.child_by_field_name("value")?, bytes)?;
        Some(value.to_uppercase())
    })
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
        let Some(path) = args
            .first()
            .and_then(|first| javascript_text(*first, bytes))
            .and_then(|raw| normal_path(&raw))
        else {
            continue;
        };
        let name_words = words(name);
        let lower = name.to_lowercase();
        let handler = args[1..].iter().any(|arg| {
            matches!(
                arg.kind(),
                "arrow_function" | "function_expression" | "function"
            )
        });
        let server = receiver.is_some_and(|receiver| SERVER_NAMES.contains(&receiver));
        let route_method = METHODS.contains(&lower.as_str()) || lower == "all";
        if route_method && (handler || (server && args.len() >= 2)) {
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
            let options = args
                .get(1)
                .and_then(|options| method_option(*options, bytes));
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
}
