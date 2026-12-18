//! Deterministic plain-English file roles, summaries, and identifier humanization.

use super::GENERIC_FOLDERS;
use crate::manifest::{first_sentence, top_doc_comment};
use crate::model::{Node, NodeKind};
use crate::view::GraphIndex;

/// Acronyms kept uppercase when humanizing code identifiers and file names.
const ACRONYMS: &[&str] = &[
    "api", "ast", "cli", "cpu", "css", "csv", "db", "dom", "env", "gpu", "gpui", "html", "http",
    "https", "id", "ids", "io", "ipc", "js", "json", "jsx", "jwt", "ml", "os", "pdf", "png", "rpc",
    "sdk", "sql", "ssh", "ssl", "svg", "tcp", "tls", "ts", "tsx", "ui", "uri", "url", "utf", "ux",
    "wasm", "ws", "xml", "yaml",
];

/// Exact well-known filenames mapped to deterministic plain-English roles.
const WELL_KNOWN_ROLES: &[(&str, &str)] = &[
    ("index.html", "page shell"),
    ("app.html", "page shell"),
    ("styles.css", "visual theme"),
    ("style.css", "visual theme"),
    ("global.css", "visual theme"),
    ("globals.css", "visual theme"),
    ("app.css", "visual theme"),
    ("main.css", "visual theme"),
    ("index.css", "visual theme"),
    ("theme.css", "visual theme"),
    ("tokens.css", "visual theme"),
    ("theme.ts", "visual theme"),
    ("theme.tsx", "visual theme"),
    ("theme.rs", "visual theme"),
    ("tokens.ts", "visual theme"),
    ("readme.md", "project guide"),
    ("readme.txt", "project guide"),
    ("readme.rst", "project guide"),
    ("readme", "project guide"),
    ("package.json", "project manifest"),
    ("cargo.toml", "project manifest"),
    ("pyproject.toml", "project manifest"),
    ("go.mod", "project manifest"),
    ("tsconfig.json", "build setup"),
    ("vite.config.ts", "build setup"),
    ("vite.config.js", "build setup"),
    ("webpack.config.js", "build setup"),
    ("next.config.js", "build setup"),
    ("next.config.mjs", "build setup"),
    ("next.config.ts", "build setup"),
    ("dockerfile", "container setup"),
    ("docker-compose.yml", "container setup"),
    ("docker-compose.yaml", "container setup"),
    ("main.tsx", "app entry"),
    ("main.ts", "app entry"),
    ("main.jsx", "app entry"),
    ("main.js", "app entry"),
    ("main.rs", "app entry"),
    ("main.py", "app entry"),
    ("main.go", "app entry"),
    ("__main__.py", "app entry"),
    ("lib.rs", "library entry"),
    ("app.tsx", "app home"),
    ("app.jsx", "app home"),
    ("app.ts", "app home"),
    ("app.js", "app home"),
    ("app.py", "app home"),
    ("app.vue", "app home"),
    ("app.svelte", "app home"),
    ("api.ts", "data loader"),
    ("api.js", "data loader"),
    ("api.py", "data loader"),
    ("api.rs", "data loader"),
    ("api.go", "data loader"),
    ("client.ts", "data loader"),
    ("client.js", "data loader"),
    ("client.py", "data loader"),
    ("store.ts", "data store"),
    ("store.js", "data store"),
    ("store.rs", "data store"),
    ("store.go", "data store"),
    ("db.ts", "data store"),
    ("db.py", "data store"),
    ("db.rs", "data store"),
    ("database.py", "data store"),
    ("router.ts", "route map"),
    ("router.tsx", "route map"),
    ("routes.ts", "route map"),
    ("routes.py", "route map"),
    ("routes.rs", "route map"),
    ("routes.go", "route map"),
    ("config.ts", "app settings"),
    ("config.js", "app settings"),
    ("config.rs", "app settings"),
    ("config.py", "app settings"),
    ("settings.ts", "app settings"),
    ("settings.py", "app settings"),
    ("settings.rs", "app settings"),
];

/// Deterministic 0-token plain-English role for a file node.
///
/// Automatically yields to `node.summary` when AI enrichment is present.
pub fn plain_role_for_file(node: &Node) -> String {
    plain_role_for_file_with_override(node, None)
}

/// Like `plain_role_for_file`, yielding first to an explicit AI override name
/// (such as a group/part label) and then to `node.summary`.
pub fn plain_role_for_file_with_override(node: &Node, ai_override: Option<&str>) -> String {
    if let Some(custom) = ai_override.map(str::trim).filter(|s| !s.is_empty()) {
        return concise_role(custom);
    }
    if let Some(summary) = node
        .summary
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return concise_role(summary);
    }
    deterministic_role_for_path(
        node.path.as_deref().unwrap_or(&node.name),
        &node.name,
        node.kind,
    )
}

/// What a file is, in one line shown under its plain name
/// (`plain_role_for_file`). An AI summary comes first, then the comment at
/// the top of the file (`node.doc`), each as written. Without either, und
/// explains the file's role from its path, folder, and language in plain
/// lowercase English.
pub fn plain_summary_for_file(node: &Node) -> String {
    if let Some(summary) = node
        .summary
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return first_sentence(summary).to_string();
    }
    if let Some(doc) = node.doc.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        return first_sentence(doc).to_string();
    }
    match node.kind {
        NodeKind::Document => "a document about this project".to_string(),
        NodeKind::Config => "settings for this project".to_string(),
        NodeKind::Module => {
            let role = deterministic_role_for_path(
                node.path.as_deref().unwrap_or(&node.name),
                &node.name,
                node.kind,
            );
            format!("a folder of {role} files")
        }
        _ => match node.subkind.as_deref() {
            Some("css") => "styles for the app".to_string(),
            Some("html") => "the page the browser loads".to_string(),
            Some("shell") => "a script that runs project tasks".to_string(),
            Some("dataset") => "structured data read or written by the project".to_string(),
            Some("notebook") => "an interactive notebook that analyzes data".to_string(),
            lang => deterministic_file_summary(
                node.path.as_deref().unwrap_or(&node.name),
                &node.name,
                lang,
            ),
        },
    }
}

/// Richer zero-AI summary for a file when the full graph (and optionally the
/// file's source text on disk) is available: checks `node.summary`, `node.doc`,
/// top-of-file doc comments, exported symbols/usage counts, and path-based roles.
pub fn plain_summary_for_file_in_graph(
    index: &GraphIndex,
    file_idx: usize,
    source: Option<&str>,
) -> String {
    let node = &index.nodes()[file_idx];
    if let Some(summary) = node
        .summary
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return first_sentence(summary).to_string();
    }
    if let Some(doc) = node.doc.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        return first_sentence(doc).to_string();
    }
    if let Some(src) = source {
        if let Some(doc) = top_doc_comment(node.path.as_deref().unwrap_or(&node.id), src) {
            return first_sentence(&doc).to_string();
        }
    }
    let children = &index.children[file_idx];
    let mut key_symbols: Vec<&str> = children
        .iter()
        .filter(|&&c| {
            let child = &index.nodes()[c];
            matches!(child.kind, NodeKind::Function | NodeKind::Class) && child.exported
        })
        .map(|&c| index.nodes()[c].name.as_str())
        .collect();
    if key_symbols.is_empty() {
        key_symbols = children
            .iter()
            .filter(|&&c| matches!(index.nodes()[c].kind, NodeKind::Function | NodeKind::Class))
            .map(|&c| index.nodes()[c].name.as_str())
            .collect();
    }
    key_symbols.dedup();
    let users = index.users[file_idx];
    if !key_symbols.is_empty() {
        let shown: Vec<&str> = key_symbols.into_iter().take(3).collect();
        let sym_list = match shown.as_slice() {
            [a] => (*a).to_string(),
            [a, b] => format!("{a} and {b}"),
            [a, b, c] => format!("{a}, {b}, and {c}"),
            _ => String::new(),
        };
        if users >= 2 {
            return format!("defines {sym_list}, used by {users} other files");
        }
        return format!("defines {sym_list}");
    }
    plain_summary_for_file(node)
}

fn deterministic_file_summary(path: &str, file_name: &str, lang: Option<&str>) -> String {
    let lower_name = file_name.to_ascii_lowercase();
    let (stem, suffix_tag) = split_stem_and_tag(file_name);
    let lower_stem = stem.to_ascii_lowercase();
    let in_lang = lang
        .map(|l| format!(" in {}", plain_language_name(l)))
        .unwrap_or_default();

    if suffix_tag == Some("tests") {
        let target = humanize_words(stem);
        return if target.is_empty() {
            format!("checks that the project's code works{in_lang}")
        } else {
            format!("checks that the {target} code works{in_lang}")
        };
    }
    if suffix_tag == Some("types") {
        return format!("declares data shapes{in_lang}");
    }

    let parent_folder = path
        .rsplit_once('/')
        .map(|(dir, _)| dir.rsplit('/').next().unwrap_or(dir))
        .unwrap_or("");
    let parent_lower = parent_folder.to_ascii_lowercase();

    match lower_name.as_str() {
        "main.rs" | "main.ts" | "main.tsx" | "main.js" | "main.jsx" | "main.py" | "main.go"
        | "__main__.py" => return format!("starts the program{in_lang}"),
        "lib.rs" => return "exports the library's main pieces in Rust".to_string(),
        "app.tsx" | "app.jsx" | "app.ts" | "app.js" | "app.py" | "app.vue" | "app.svelte" => {
            return format!("sets up the main app{in_lang}");
        }
        "mod.rs" | "index.ts" | "index.tsx" | "index.js" | "index.jsx" | "index.mjs"
        | "__init__.py" => {
            if !GENERIC_FOLDERS.contains(&parent_lower.as_str()) {
                let folder_label = humanize_words(parent_folder);
                if !folder_label.is_empty() {
                    return format!("ties the {folder_label} folder together{in_lang}");
                }
            }
            return format!("exports the package's main pieces{in_lang}");
        }
        _ => {}
    }

    let role_line = match lower_stem.as_str() {
        "types" | "type" | "models" | "model" | "schema" | "schemas" | "entities" => {
            Some("defines the main data shapes")
        }
        "store" | "storage" | "db" | "database" | "cache" | "repo" | "repository" | "state" => {
            Some("saves and loads project data")
        }
        "api" | "client" | "http" | "fetch" | "requests" | "request" | "rpc" => {
            Some("talks to the server and loads data")
        }
        "router" | "routes" | "route" | "endpoints" | "handlers" | "handler" | "controller" => {
            Some("maps incoming requests to code")
        }
        "server" | "backend" => Some("runs the server and answers requests"),
        "cli" | "commands" | "command" | "args" | "flags" => Some("handles terminal commands"),
        "config" | "settings" | "options" | "env" | "constants" | "consts" => {
            Some("holds settings and options")
        }
        "search" | "query" | "queries" | "filter" => Some("searches and looks up data"),
        "parse" | "parser" | "lexer" | "extract" | "extractor" | "scan" | "scanner" => {
            Some("reads and breaks down input files")
        }
        "layout" | "canvas" | "render" | "renderer" | "paint" | "draw" | "scene" | "graph" => {
            Some("lays out and draws items on screen")
        }
        "auth" | "login" | "session" | "sessions" | "token" | "tokens" | "permissions" => {
            Some("checks who is signed in and what they can do")
        }
        "util" | "utils" | "helper" | "helpers" | "common" | "shared" => {
            Some("shared helper functions")
        }
        "format" | "fmt" | "pretty" | "display" | "serialize" => {
            Some("formats values into readable text")
        }
        "export" | "exporter" | "import" | "importer" => {
            Some("converts data to or from another format")
        }
        "theme" | "styles" | "style" | "colors" | "palette" => {
            Some("controls colors and visual styling")
        }
        "error" | "errors" => Some("defines error types and messages"),
        _ => None,
    };
    if let Some(line) = role_line {
        return format!("{line}{in_lang}");
    }

    let folder_line = match parent_lower.as_str() {
        "components" | "views" | "pages" | "screens" | "ui" | "widgets" => {
            Some("draws part of the user interface")
        }
        "hooks" => Some("reusable UI state logic"),
        "middleware" => Some("checks requests before handlers run"),
        "migrations" => Some("updates the database layout"),
        "plugins" | "plugin" => Some("extends the app with a plugin"),
        "api" | "routes" | "endpoints" | "controllers" => Some("handles server endpoints"),
        "models" | "schemas" | "types" => Some("defines data shapes"),
        "services" => Some("runs core business logic"),
        _ => None,
    };
    if let Some(line) = folder_line {
        return format!("{line}{in_lang}");
    }

    if !GENERIC_FOLDERS.contains(&parent_lower.as_str()) {
        let folder_label = humanize_words(parent_folder);
        if !folder_label.is_empty() {
            return format!("part of the {folder_label} code{in_lang}");
        }
    }
    match lang {
        Some(l) => format!("written in {}", plain_language_name(l)),
        None => "a file in this project".to_string(),
    }
}

fn concise_role(raw: &str) -> String {
    let cleaned = raw.trim().trim_end_matches('.');
    if cleaned.chars().count() <= 48 {
        return cleaned.to_string();
    }
    let first = first_sentence(cleaned).trim_end_matches('.');
    if first.chars().count() <= 48 {
        return first.to_string();
    }
    let words: Vec<&str> = first.split_whitespace().take(5).collect();
    words.join(" ")
}

fn deterministic_role_for_path(path: &str, file_name: &str, kind: NodeKind) -> String {
    let lower_name = file_name.to_ascii_lowercase();
    if let Some((_, role)) = WELL_KNOWN_ROLES
        .iter()
        .find(|(known, _)| *known == lower_name)
    {
        return (*role).to_string();
    }

    // Handle test/spec/type-definition compound suffixes cleanly.
    let (stem, suffix_tag) = split_stem_and_tag(file_name);
    let lower_stem = stem.to_ascii_lowercase();

    // For generic index/mod/__init__ files, borrow the immediate parent folder name.
    if matches!(lower_stem.as_str(), "mod" | "index" | "__init__") {
        let parent_folder = path
            .rsplit_once('/')
            .map(|(dir, _)| dir.rsplit('/').next().unwrap_or(dir))
            .unwrap_or("");
        if !GENERIC_FOLDERS.contains(&parent_folder.to_ascii_lowercase().as_str()) {
            let folder_label = humanize_words(parent_folder);
            if !folder_label.is_empty() {
                return format!("{folder_label} entry");
            }
        }
        return if kind == NodeKind::File {
            "package entry".to_string()
        } else {
            "folder index".to_string()
        };
    }

    let base = humanize_words(stem);
    if base.is_empty() {
        return file_name.to_string();
    }
    match suffix_tag {
        Some(tag)
            if !base
                .to_ascii_lowercase()
                .ends_with(&tag.to_ascii_lowercase()) =>
        {
            format!("{base} {tag}")
        }
        _ => base,
    }
}

fn split_stem_and_tag(file_name: &str) -> (&str, Option<&'static str>) {
    let lower = file_name.to_ascii_lowercase();
    for marker in [".test.", ".spec."] {
        if let Some(pos) = lower.find(marker) {
            return (&file_name[..pos], Some("tests"));
        }
    }
    if lower.ends_with(".d.ts") {
        return (&file_name[..file_name.len() - 5], Some("types"));
    }
    if let Some(pos) = file_name.rfind('.') {
        if pos > 0 {
            let stem = &file_name[..pos];
            if lower.starts_with("test_") && stem.len() > 5 {
                return (&stem[5..], Some("tests"));
            }
            if lower.ends_with("_test.go") || lower.ends_with("_test.rs") {
                if let Some(clean) = stem.strip_suffix("_test") {
                    return (clean, Some("tests"));
                }
            }
            return (stem, None);
        }
    }
    (file_name, None)
}

/// Split camelCase, PascalCase, snake_case, and kebab-case into lowercase
/// plain-English words. Acronyms keep their capitals: "API client".
pub fn humanize_words(raw: &str) -> String {
    let mut parts: Vec<String> = Vec::new();
    let mut current = String::new();
    let chars: Vec<char> = raw.chars().collect();
    for i in 0..chars.len() {
        let c = chars[i];
        if matches!(c, '_' | '-' | '.' | '/' | ' ') {
            if !current.is_empty() {
                parts.push(std::mem::take(&mut current));
            }
            continue;
        }
        let prev = i.checked_sub(1).map(|p| chars[p]);
        let next = chars.get(i + 1).copied();
        let boundary = if c.is_uppercase() && !current.is_empty() {
            // Split `fooBar` -> `foo`, `Bar` and `HTTPClient` -> `HTTP`, `Client`.
            prev.is_some_and(char::is_lowercase)
                || prev.is_some_and(char::is_numeric)
                || next.is_some_and(char::is_lowercase)
        } else {
            false
        };
        if boundary {
            parts.push(std::mem::take(&mut current));
        }
        current.push(c);
    }
    if !current.is_empty() {
        parts.push(current);
    }

    parts
        .into_iter()
        .map(|word| format_word(&word))
        .collect::<Vec<_>>()
        .join(" ")
}

fn format_word(word: &str) -> String {
    let lower = word.to_ascii_lowercase();
    match lower.as_str() {
        "util" | "utils" => return "helpers".to_string(),
        "cfg" | "conf" => return "settings".to_string(),
        "nav" => return "navigation".to_string(),
        "btn" => return "button".to_string(),
        "dlg" => return "dialog".to_string(),
        "err" | "errs" => return "errors".to_string(),
        "req" => return "request".to_string(),
        "res" | "resp" => return "response".to_string(),
        "pkg" => return "package".to_string(),
        "cmd" => return "command".to_string(),
        "srv" => return "server".to_string(),
        "ctx" => return "context".to_string(),
        _ => {}
    }
    if ACRONYMS.contains(&lower.as_str()) {
        return lower.to_ascii_uppercase();
    }
    lower
}

fn plain_language_name(lang: &str) -> &str {
    match lang {
        "typescript" => "TypeScript",
        "javascript" => "JavaScript",
        "python" => "Python",
        "rust" => "Rust",
        "go" => "Go",
        "html" => "HTML",
        "css" => "CSS",
        "shell" => "shell",
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dummy_file_node(path: &str, summary: Option<&str>) -> Node {
        let name = path.rsplit('/').next().unwrap_or(path).to_string();
        Node {
            id: path.to_string(),
            kind: NodeKind::File,
            subkind: Some("typescript".to_string()),
            name,
            path: Some(path.to_string()),
            start_line: None,
            end_line: None,
            parent: None,
            exported: false,
            signature: None,
            doc: None,
            summary: summary.map(str::to_string),
            loc: Some(40),
            body_hash: None,
        }
    }

    #[test]
    fn humanizes_common_and_custom_filenames() {
        assert_eq!(
            plain_role_for_file(&dummy_file_node("ui/src/RehearsePanel.tsx", None)),
            "rehearse panel"
        );
        assert_eq!(
            plain_role_for_file(&dummy_file_node("ui/src/TourPanel.tsx", None)),
            "tour panel"
        );
        assert_eq!(
            plain_role_for_file(&dummy_file_node("ui/index.html", None)),
            "page shell"
        );
        assert_eq!(
            plain_role_for_file(&dummy_file_node("ui/src/styles.css", None)),
            "visual theme"
        );
        assert_eq!(
            plain_role_for_file(&dummy_file_node("ui/src/main.tsx", None)),
            "app entry"
        );
        assert_eq!(
            plain_role_for_file(&dummy_file_node("ui/src/App.tsx", None)),
            "app home"
        );
        assert_eq!(
            plain_role_for_file(&dummy_file_node("ui/src/api.ts", None)),
            "data loader"
        );
        assert_eq!(
            plain_role_for_file(&dummy_file_node("crates/core/src/resolve/mod.rs", None)),
            "resolve entry"
        );
        assert_eq!(
            plain_role_for_file(&dummy_file_node("src/http_client.ts", None)),
            "HTTP client"
        );
        assert_eq!(
            plain_role_for_file(&dummy_file_node("src/format.test.ts", None)),
            "format tests"
        );
    }

    #[test]
    fn ai_enrichment_takes_precedence_over_deterministic_role() {
        let node = dummy_file_node("ui/src/RehearsePanel.tsx", Some("Interactive Quiz Trainer"));
        assert_eq!(plain_role_for_file(&node), "Interactive Quiz Trainer");
        assert_eq!(
            plain_role_for_file_with_override(&node, Some("Quiz Screen")),
            "Quiz Screen"
        );
    }

    #[test]
    fn deterministic_summaries_explain_common_files_without_ai() {
        assert_eq!(
            plain_summary_for_file(&dummy_file_node("packages/core/src/types.ts", None)),
            "defines the main data shapes in TypeScript"
        );
        assert_eq!(
            plain_summary_for_file(&dummy_file_node("packages/core/src/search.ts", None)),
            "searches and looks up data in TypeScript"
        );
        assert_eq!(
            plain_summary_for_file(&dummy_file_node("ui/src/components/Toolbar.tsx", None)),
            "draws part of the user interface in TypeScript"
        );
        let index = crate::plain::test_index(&[
            (
                "src/engine.ts",
                "/** Runs the graph indexer. */\nexport function runEngine() { return 1; }\n",
            ),
            (
                "src/worker.ts",
                "export function processBatch() { return 2; }\n",
            ),
        ]);
        let engine_idx = index.node_index("src/engine.ts").unwrap();
        let worker_idx = index.node_index("src/worker.ts").unwrap();
        assert_eq!(
            plain_summary_for_file_in_graph(
                &index,
                engine_idx,
                Some("/** Runs the graph indexer. */\nexport function runEngine() { return 1; }\n"),
            ),
            "Runs the graph indexer."
        );
        assert_eq!(
            plain_summary_for_file_in_graph(&index, worker_idx, None),
            "defines processBatch"
        );
    }
}
