//! C and C++ extraction hooks: `#include` directives, static visibility,
//! out-of-line C++ method owners (`Foo::bar`), and member call receivers.

use tree_sitter::Node;

use super::{line_of, text, Hooks, Role};
use crate::model::{FileFacts, Import, ImportKind, ImportName};

pub(crate) static HOOKS: Hooks = Hooks {
    wrapper_kinds: &["template_declaration", "linkage_specification"],
    comment_kinds: &["comment"],
    skip_kinds: &["attribute_declaration", "attribute_specifier"],
    export_state,
    on_import_or_export,
    receiver,
    doc: None,
    type_name: super::plain_type_name,
    receiver_type,
    returns: super::nothing,
};

fn export_state(def_node: Node, bytes: &[u8]) -> (bool, bool) {
    let mut cursor = def_node.walk();
    for child in def_node.children(&mut cursor) {
        if child.kind() == "storage_class_specifier" && text(child, bytes).trim() == "static" {
            return (false, false);
        }
    }
    (true, false)
}

/// For out-of-line C++ methods `void Cart::add()`, returns `Some("Cart")`.
fn receiver_type(def_node: Node, bytes: &[u8]) -> Option<String> {
    if def_node.kind() != "function_definition" {
        return None;
    }
    let mut decl = def_node.child_by_field_name("declarator")?;
    for _ in 0..4 {
        match decl.kind() {
            "pointer_declarator" | "reference_declarator" => {
                decl = decl
                    .child_by_field_name("declarator")
                    .or_else(|| decl.named_child(0))?;
            }
            "function_declarator" => {
                let inner = decl.child_by_field_name("declarator")?;
                if inner.kind() == "qualified_identifier" {
                    let scope = inner.child_by_field_name("scope")?;
                    let scope_text = text(scope, bytes)
                        .split('<')
                        .next()
                        .unwrap_or("")
                        .trim();
                    if !scope_text.is_empty() {
                        return Some(scope_text.to_string());
                    }
                }
                return None;
            }
            _ => return None,
        }
    }
    None
}

fn receiver(node: Node, bytes: &[u8]) -> String {
    match node.kind() {
        "this" => "this".to_string(),
        "identifier" | "namespace_identifier" | "type_identifier" => {
            text(node, bytes).to_string()
        }
        "pointer_expression" | "parenthesized_expression" => node
            .named_child(0)
            .map(|inner| receiver(inner, bytes))
            .unwrap_or_default(),
        "field_expression" => {
            let arg = node.child_by_field_name("argument");
            let field = node.child_by_field_name("field");
            match (arg, field) {
                (Some(a), Some(f)) if a.kind() == "this" => {
                    format!("this.{}", text(f, bytes))
                }
                _ => String::new(),
            }
        }
        _ => String::new(),
    }
}

fn on_import_or_export(role: Role, node: Node, bytes: &[u8], facts: &mut FileFacts) {
    if role != Role::ImportStmt || node.kind() != "preproc_include" {
        return;
    }
    let Some(path_node) = node.child_by_field_name("path") else {
        return;
    };
    let raw = text(path_node, bytes).trim();
    if raw.is_empty() {
        return;
    }
    // Keep `<...>` angle brackets so the C/C++ resolver knows system headers
    // that don't match a project file are External rather than Missing.
    let source = if let Some(inner) = raw.strip_prefix('"').and_then(|s| s.strip_suffix('"')) {
        inner.to_string()
    } else {
        raw.to_string()
    };
    facts.imports.push(Import {
        source,
        kind: ImportKind::Import,
        line: line_of(node.start_position().row),
        names: vec![ImportName {
            name: "*".to_string(),
            local: "*".to_string(),
        }],
    });
}
