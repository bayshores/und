//! Swift extraction hooks: `import` declarations, access modifiers, and receivers.

use tree_sitter::Node;

use super::{line_of, text, Hooks, Role};
use crate::model::{FileFacts, Import, ImportKind, ImportName};

pub(crate) static HOOKS: Hooks = Hooks {
    wrapper_kinds: &[],
    comment_kinds: &["comment", "multiline_comment"],
    skip_kinds: &["attribute"],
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
            if mods
                .split_whitespace()
                .any(|m| matches!(m, "private" | "fileprivate"))
            {
                return (false, false);
            }
        }
    }
    (true, false)
}

fn receiver(node: Node, bytes: &[u8]) -> String {
    match node.kind() {
        "self_expression" => "this".to_string(),
        "super_expression" => "super".to_string(),
        "simple_identifier" => text(node, bytes).to_string(),
        _ => String::new(),
    }
}

fn on_import_or_export(role: Role, node: Node, bytes: &[u8], facts: &mut FileFacts) {
    if role != Role::ImportStmt || node.kind() != "import_declaration" {
        return;
    }
    let mut cursor = node.walk();
    for child in node.named_children(&mut cursor) {
        if child.kind() == "identifier" {
            let module = text(child, bytes).trim();
            if !module.is_empty() {
                facts.imports.push(Import {
                    source: module.to_string(),
                    kind: ImportKind::Import,
                    line: line_of(node.start_position().row),
                    names: vec![ImportName {
                        name: "*".to_string(),
                        local: "*".to_string(),
                    }],
                });
            }
            return;
        }
    }
}
