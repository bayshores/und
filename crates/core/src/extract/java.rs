//! Java extraction hooks: package declaration, import statements, visibility,
//! and call receivers.

use tree_sitter::Node;

use super::{line_of, text, Hooks, Role};
use crate::model::{FileFacts, Import, ImportKind, ImportName};

pub(crate) static HOOKS: Hooks = Hooks {
    wrapper_kinds: &[],
    comment_kinds: &["line_comment", "block_comment"],
    skip_kinds: &["annotation", "marker_annotation"],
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
        if child.kind() == "modifiers" {
            let mods = text(child, bytes);
            if mods.split_whitespace().any(|tok| tok == "private") {
                return (false, false);
            }
        }
    }
    (true, false)
}

fn receiver(node: Node, bytes: &[u8]) -> String {
    match node.kind() {
        "this" | "super" | "identifier" => text(node, bytes).to_string(),
        "field_access" => {
            let object = node.child_by_field_name("object");
            let field = node.child_by_field_name("field");
            match (object, field) {
                (Some(o), Some(f)) if o.kind() == "this" => {
                    format!("this.{}", text(f, bytes))
                }
                _ => String::new(),
            }
        }
        "object_creation_expression" => node
            .child_by_field_name("type")
            .map(|t| format!("new:{}", text(t, bytes).split('<').next().unwrap_or("")))
            .unwrap_or_default(),
        _ => String::new(),
    }
}

fn on_import_or_export(role: Role, node: Node, bytes: &[u8], facts: &mut FileFacts) {
    if role != Role::ImportStmt {
        return;
    }
    match node.kind() {
        "package_declaration" => {
            let raw = text(node, bytes)
                .trim()
                .strip_prefix("package")
                .unwrap_or("")
                .trim()
                .trim_end_matches(';')
                .trim();
            if !raw.is_empty() {
                facts.package = Some(raw.to_string());
            }
        }
        "import_declaration" => {
            let raw = text(node, bytes)
                .trim()
                .strip_prefix("import")
                .unwrap_or("")
                .trim();
            let raw = raw
                .strip_prefix("static")
                .map(str::trim)
                .unwrap_or(raw)
                .trim_end_matches(';')
                .trim();
            if raw.is_empty() {
                return;
            }
            let (source, names) = if let Some(pkg) = raw.strip_suffix(".*") {
                (
                    pkg.to_string(),
                    vec![ImportName {
                        name: "*".to_string(),
                        local: "*".to_string(),
                    }],
                )
            } else {
                let short = raw.rsplit('.').next().unwrap_or(raw);
                (
                    raw.to_string(),
                    vec![ImportName {
                        name: short.to_string(),
                        local: short.to_string(),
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
