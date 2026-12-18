//! C# extraction hooks: `using` directives, namespaces, access modifiers,
//! and call receivers.

use tree_sitter::Node;

use super::{line_of, text, Hooks, Role};
use crate::model::{FileFacts, Import, ImportKind, ImportName};

pub(crate) static HOOKS: Hooks = Hooks {
    wrapper_kinds: &[],
    comment_kinds: &["comment", "documentation_comment"],
    skip_kinds: &["attribute_list"],
    export_state,
    on_import_or_export,
    receiver,
    doc: None,
    type_name: super::plain_type_name,
    receiver_type: super::nothing,
    returns: super::nothing,
};

fn export_state(def_node: Node, bytes: &[u8]) -> (bool, bool) {
    let mut cursor = def_node.walk();
    for child in def_node.children(&mut cursor) {
        if child.kind() == "modifier" && text(child, bytes).trim() == "private" {
            return (false, false);
        }
    }
    (true, false)
}

fn receiver(node: Node, bytes: &[u8]) -> String {
    match node.kind() {
        "this_expression" | "this" => "this".to_string(),
        "base_expression" | "base" => "super".to_string(),
        "identifier" => text(node, bytes).to_string(),
        "member_access_expression" => {
            let expr = node.child_by_field_name("expression");
            let name = node.child_by_field_name("name");
            match (expr, name) {
                (Some(e), Some(n)) if matches!(e.kind(), "this_expression" | "this") => {
                    format!("this.{}", text(n, bytes))
                }
                _ => String::new(),
            }
        }
        _ => String::new(),
    }
}

fn on_import_or_export(role: Role, node: Node, bytes: &[u8], facts: &mut FileFacts) {
    if role != Role::ImportStmt {
        return;
    }
    match node.kind() {
        "namespace_declaration" | "file_scoped_namespace_declaration" => {
            if let Some(name) = node.child_by_field_name("name") {
                let ns = text(name, bytes).trim();
                if !ns.is_empty() {
                    facts.package = Some(ns.to_string());
                }
            }
        }
        "using_directive" => {
            let raw = text(node, bytes).trim().trim_end_matches(';').trim();
            let raw = raw
                .strip_prefix("global")
                .map(str::trim)
                .unwrap_or(raw);
            let raw = raw
                .strip_prefix("using")
                .map(str::trim)
                .unwrap_or(raw);
            let raw = raw
                .strip_prefix("static")
                .map(str::trim)
                .unwrap_or(raw);
            if raw.is_empty() {
                return;
            }
            let (source, names) = if let Some((alias, target)) = raw.split_once('=') {
                let alias = alias.trim();
                let target = target.trim();
                let short = target.rsplit('.').next().unwrap_or(target);
                (
                    target.to_string(),
                    vec![ImportName {
                        name: short.to_string(),
                        local: alias.to_string(),
                    }],
                )
            } else {
                (
                    raw.to_string(),
                    vec![ImportName {
                        name: "*".to_string(),
                        local: "*".to_string(),
                    }],
                )
            };
            facts.imports.push(Import {
                source,
                kind: ImportKind::Import,
                line: line_of(node.start_position().row),
                names,
            });
        }
        _ => {}
    }
}
