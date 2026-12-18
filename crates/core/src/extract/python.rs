//! The Python parts that the query file cannot express: reading the names
//! out of import statements, docstrings, and what `self` means.

use std::collections::HashSet;

use tree_sitter::Node;

use super::{line_of, text, truncate, Hooks, Role};
use crate::model::{DataAccess, FileFacts, Import, ImportKind, ImportName};

pub(crate) static HOOKS: Hooks = Hooks {
    wrapper_kinds: &["decorated_definition"],
    comment_kinds: &["comment"],
    export_state,
    on_import_or_export,
    receiver,
    doc: Some(docstring),
    skip_kinds: &[],
    type_name: super::plain_type_name,
    receiver_type: super::nothing,
    returns: super::nothing,
};

/// Python has no `export` word: everything at the top level of a file can
/// be imported by other files.
fn export_state(def_node: Node, _bytes: &[u8]) -> (bool, bool) {
    let mut holder = def_node.parent();
    if holder.is_some_and(|node| node.kind() == "decorated_definition") {
        holder = holder.and_then(|node| node.parent());
    }
    (holder.is_some_and(|node| node.kind() == "module"), false)
}

/// The object of a call like `thing.method()`, in the short form the linker
/// understands. `self` and `cls` become `this`, so the linker can treat
/// Python classes like classes of every other language.
fn receiver(node: Node, bytes: &[u8]) -> String {
    match node.kind() {
        "identifier" => match text(node, bytes) {
            "self" | "cls" => "this".to_string(),
            name => name.to_string(),
        },
        // `super().method()`, and `Cart().method()` where the object is made
        // on the spot (written `new:Cart` for the linker).
        "call" => match node.child_by_field_name("function") {
            Some(called) if called.kind() == "identifier" => match text(called, bytes) {
                "super" => "super".to_string(),
                name => format!("new:{name}"),
            },
            _ => String::new(),
        },
        // `self.field.method()` or `package.module.function()`
        "attribute" => match dotted_path(node, bytes) {
            Some(path) => match path.strip_prefix("self.") {
                Some(field) if !field.contains('.') => format!("this.{field}"),
                Some(_) => String::new(),
                None => path,
            },
            None => String::new(),
        },
        _ => String::new(),
    }
}

/// `a.b.c` as text, if the expression is made of plain names only.
fn dotted_path(node: Node, bytes: &[u8]) -> Option<String> {
    match node.kind() {
        "identifier" => Some(text(node, bytes).to_string()),
        "attribute" => {
            let object = dotted_path(node.child_by_field_name("object")?, bytes)?;
            let attribute = node.child_by_field_name("attribute")?;
            Some(format!("{object}.{}", text(attribute, bytes)))
        }
        _ => None,
    }
}

/// The docstring: a text literal as the first statement of a function or
/// class. Only its first paragraph is kept.
fn docstring(def_node: Node, bytes: &[u8]) -> Option<String> {
    let body = def_node.child_by_field_name("body")?;
    let first = body.named_child(0)?;
    if first.kind() != "expression_statement" {
        return None;
    }
    let string = first.named_child(0)?;
    if string.kind() != "string" {
        return None;
    }
    let mut cursor = string.walk();
    let content: String = string
        .named_children(&mut cursor)
        .filter(|part| part.kind() == "string_content")
        .map(|part| text(part, bytes))
        .collect();
    let content = content.replace("\r\n", "\n");
    let paragraph = content.trim().split("\n\n").next().unwrap_or("");
    let one_line = paragraph.split_whitespace().collect::<Vec<_>>().join(" ");
    if one_line.is_empty() {
        None
    } else {
        Some(truncate(&one_line, 300))
    }
}

fn on_import_or_export(role: Role, node: Node, bytes: &[u8], facts: &mut FileFacts) {
    if role != Role::ImportStmt {
        return;
    }
    let line = line_of(node.start_position().row);
    match node.kind() {
        // `import a.b` and `import a.b as c`. Each module is its own import.
        "import_statement" => {
            let mut cursor = node.walk();
            for item in node.children_by_field_name("name", &mut cursor) {
                let (module, local) = name_and_alias(item, bytes);
                facts.imports.push(Import {
                    source: module,
                    kind: ImportKind::Import,
                    line,
                    // `*` means "the module as a whole", as in
                    // `import * as c from "a/b"` in JavaScript.
                    names: vec![ImportName {
                        name: "*".to_string(),
                        local,
                    }],
                });
            }
        }
        // `from a.b import c, d as e`, `from . import c`, `from a import *`
        "import_from_statement" => {
            let Some(module) = node.child_by_field_name("module_name") else {
                return;
            };
            let source: String = text(module, bytes).split_whitespace().collect();
            let mut names = Vec::new();
            let mut cursor = node.walk();
            for item in node.children_by_field_name("name", &mut cursor) {
                let (name, local) = name_and_alias(item, bytes);
                names.push(ImportName { name, local });
            }
            let mut cursor = node.walk();
            if node
                .named_children(&mut cursor)
                .any(|child| child.kind() == "wildcard_import")
            {
                names.push(ImportName {
                    name: "*".to_string(),
                    local: "*".to_string(),
                });
            }
            facts.imports.push(Import {
                source,
                kind: ImportKind::Import,
                line,
                names,
            });
        }
        _ => {}
    }
}

/// `a.b` gives ("a.b", "a.b"). `a.b as c` gives ("a.b", "c").
fn name_and_alias(node: Node, bytes: &[u8]) -> (String, String) {
    if node.kind() == "aliased_import" {
        let name = node
            .child_by_field_name("name")
            .map(|n| text(n, bytes))
            .unwrap_or("");
        let alias = node
            .child_by_field_name("alias")
            .map(|n| text(n, bytes))
            .unwrap_or(name);
        (name.to_string(), alias.to_string())
    } else {
        let name = text(node, bytes).to_string();
        (name.clone(), name)
    }
}

/// One dataset file reference found in Python code before `in_def` is assigned.
pub(super) struct RawDataFile {
    pub path: String,
    pub access: DataAccess,
    pub line: u32,
    pub byte: usize,
}

const DATA_WRITE_CALLS: &[&str] = &[
    "to_csv",
    "to_parquet",
    "to_feather",
    "to_excel",
    "to_json",
    "write_csv",
    "write_parquet",
];

const DATA_READ_CALLS: &[&str] = &[
    "read_csv",
    "read_parquet",
    "read_feather",
    "read_table",
    "read_excel",
    "scan_csv",
    "scan_parquet",
];

/// Walks a parsed Python syntax tree to find dataset file reads/writes (including
/// multi-line calls) and local module search directories added dynamically via
/// `sys.path.insert(...)` / `sys.path.append(...)`.
pub(super) fn extract_data_and_sys_paths(
    root: Node,
    bytes: &[u8],
) -> (Vec<RawDataFile>, Vec<String>) {
    let mut data_files = Vec::new();
    let mut seen_data: HashSet<(String, DataAccess, u32)> = HashSet::new();
    let mut sys_paths = Vec::new();
    visit_python_refs(
        root,
        bytes,
        None,
        &mut data_files,
        &mut seen_data,
        &mut sys_paths,
    );
    (data_files, sys_paths)
}

fn visit_python_refs(
    node: Node,
    bytes: &[u8],
    call_access: Option<DataAccess>,
    data_files: &mut Vec<RawDataFile>,
    seen_data: &mut HashSet<(String, DataAccess, u32)>,
    sys_paths: &mut Vec<String>,
) {
    match node.kind() {
        // Bare string expression statements are docstrings, not dataset reads.
        "expression_statement"
            if node.named_child_count() == 1
                && node.named_child(0).is_some_and(|c| c.kind() == "string") =>
        {
            return;
        }
        "call" => {
            if let Some(func_node) = node.child_by_field_name("function") {
                // Visit the callee without inheriting this call's access mode
                // so `pd.read_csv("a.csv").to_csv("b.csv")` tags each accurately.
                visit_python_refs(func_node, bytes, None, data_files, seen_data, sys_paths);
                if let Some(args_node) = node.child_by_field_name("arguments") {
                    if dotted_path(func_node, bytes)
                        .is_some_and(|p| p == "sys.path.insert" || p == "sys.path.append")
                    {
                        collect_sys_path_args(args_node, bytes, sys_paths);
                        return;
                    }
                    let arg_access = call_data_access(func_node, bytes).or(call_access);
                    visit_python_refs(
                        args_node,
                        bytes,
                        arg_access,
                        data_files,
                        seen_data,
                        sys_paths,
                    );
                }
            }
            return;
        }
        "string" => {
            if let Some(raw) = plain_string_literal(node, bytes) {
                let norm = normalize_data_path(&raw);
                if let Some((_, ext)) = norm.rsplit_once('.') {
                    let is_dataset = crate::lang::is_dataset_ext(ext);
                    let is_raw_data_txt = ext.eq_ignore_ascii_case("txt")
                        && (call_access == Some(DataAccess::Read) || norm.contains("data/"));
                    if is_dataset || is_raw_data_txt {
                        let access = call_access.unwrap_or(DataAccess::Read);
                        let line = line_of(node.start_position().row);
                        if seen_data.insert((norm.clone(), access, line)) {
                            data_files.push(RawDataFile {
                                path: norm,
                                access,
                                line,
                                byte: node.start_byte(),
                            });
                        }
                    }
                }
            }
            return;
        }
        _ => {}
    }

    let mut cursor = node.walk();
    for child in node.named_children(&mut cursor) {
        visit_python_refs(child, bytes, call_access, data_files, seen_data, sys_paths);
    }
}

fn call_data_access(func_node: Node, bytes: &[u8]) -> Option<DataAccess> {
    let name = match func_node.kind() {
        "identifier" => text(func_node, bytes),
        "attribute" => func_node
            .child_by_field_name("attribute")
            .map(|a| text(a, bytes))
            .unwrap_or(""),
        _ => return None,
    };
    let lower = name.to_ascii_lowercase();
    if DATA_WRITE_CALLS.contains(&lower.as_str()) {
        Some(DataAccess::Write)
    } else if DATA_READ_CALLS.contains(&lower.as_str()) {
        Some(DataAccess::Read)
    } else {
        None
    }
}

fn collect_sys_path_args(node: Node, bytes: &[u8], out: &mut Vec<String>) {
    if node.kind() == "string" {
        if let Some(raw) = plain_string_literal(node, bytes) {
            let norm = normalize_data_path(&raw).trim_end_matches('/').to_string();
            let is_windows_drive = norm.as_bytes().get(1) == Some(&b':');
            if !norm.is_empty()
                && norm != "."
                && !norm.starts_with('/')
                && !is_windows_drive
                && !out.contains(&norm)
            {
                out.push(norm);
            }
        }
        return;
    }
    let mut cursor = node.walk();
    for child in node.named_children(&mut cursor) {
        collect_sys_path_args(child, bytes, out);
    }
}

fn plain_string_literal(node: Node, bytes: &[u8]) -> Option<String> {
    if node.kind() != "string" {
        return None;
    }
    let mut cursor = node.walk();
    let mut out = String::new();
    for child in node.named_children(&mut cursor) {
        match child.kind() {
            "string_start" => {
                let start = text(child, bytes);
                if start.contains('b') || start.contains('B') {
                    return None;
                }
            }
            "string_content" => out.push_str(text(child, bytes)),
            "interpolation" => return None,
            _ => {}
        }
    }
    if out.is_empty() || out.contains('\n') || out.contains('{') {
        return None;
    }
    Some(out)
}

fn normalize_data_path(raw: &str) -> String {
    let replaced = raw.trim().replace('\\', "/");
    replaced.strip_prefix("./").unwrap_or(&replaced).to_string()
}
