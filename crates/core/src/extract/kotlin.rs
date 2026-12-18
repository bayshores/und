//! Kotlin extraction hooks: `package` header, `import` lines, visibility,
//! and call receivers.

use tree_sitter::Node;

use super::{line_of, text, Hooks, Role};
use crate::model::{FileFacts, Import, ImportKind, ImportName};

pub(crate) static HOOKS: Hooks = Hooks {
    wrapper_kinds: &[],
    comment_kinds: &["line_comment", "block_comment"],
    skip_kinds: &[],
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
        "this_expression" => "this".to_string(),
        "super_expression" => "super".to_string(),
        "identifier" => text(node, bytes).to_string(),
        _ => String::new(),
    }
}

fn on_import_or_export(role: Role, node: Node, bytes: &[u8], facts: &mut FileFacts) {
    if role != Role::ImportStmt {
        return;
    }
    match node.kind() {
        "package_header" => {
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
        "import" => {
            let raw = text(node, bytes)
                .trim()
                .strip_prefix("import")
                .unwrap_or("")
                .trim()
                .trim_end_matches(';')
                .trim();
            if raw.is_empty() {
                return;
            }
            let (target, alias) = if let Some((left, right)) = raw.split_once(" as ") {
                (left.trim(), Some(right.trim()))
            } else {
                (raw, None)
            };
            let (source, names) = if let Some(pkg) = target.strip_suffix(".*") {
                (
                    pkg.to_string(),
                    vec![ImportName {
                        name: "*".to_string(),
                        local: "*".to_string(),
                    }],
                )
            } else {
                let short = target.rsplit('.').next().unwrap_or(target);
                let local = alias.unwrap_or(short);
                (
                    target.to_string(),
                    vec![ImportName {
                        name: short.to_string(),
                        local: local.to_string(),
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
