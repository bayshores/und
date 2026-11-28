//! The Python parts that the query file cannot express: reading the names
//! out of import statements, docstrings, and what `self` means.

use tree_sitter::Node;

use super::{line_of, text, truncate, Hooks, Role};
use crate::model::{FileFacts, Import, ImportKind, ImportName};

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
