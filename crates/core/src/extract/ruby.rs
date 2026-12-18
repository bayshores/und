//! Ruby extraction hooks: `require`, `require_relative`, `load`, and receivers.

use tree_sitter::Node;

use super::{line_of, string_value, text, Hooks, Role};
use crate::model::{FileFacts, Import, ImportKind, ImportName};

pub(crate) static HOOKS: Hooks = Hooks {
    wrapper_kinds: &[],
    comment_kinds: &["comment"],
    skip_kinds: &[],
    export_state,
    on_import_or_export,
    receiver,
    doc: None,
    type_name: super::plain_type_name,
    receiver_type: super::nothing,
    returns: super::nothing,
};

fn export_state(_def_node: Node, _bytes: &[u8]) -> (bool, bool) {
    (true, false)
}

fn receiver(node: Node, bytes: &[u8]) -> String {
    match node.kind() {
        "self" => "this".to_string(),
        "super" => "super".to_string(),
        "identifier" | "constant" => text(node, bytes).to_string(),
        "instance_variable" => {
            let name = text(node, bytes).trim_start_matches('@');
            format!("this.{name}")
        }
        "scope_resolution" => node
            .child_by_field_name("name")
            .map(|n| text(n, bytes).to_string())
            .unwrap_or_default(),
        _ => String::new(),
    }
}

fn on_import_or_export(role: Role, node: Node, bytes: &[u8], facts: &mut FileFacts) {
    if role != Role::ImportRequire || node.kind() != "call" {
        return;
    }
    let Some(method) = node.child_by_field_name("method") else {
        return;
    };
    let fn_name = text(method, bytes);
    let Some(args) = node.child_by_field_name("arguments") else {
        return;
    };
    let Some(arg) = args.named_child(0) else {
        return;
    };
    if arg.kind() != "string" {
        return;
    }
    let raw = string_value(arg, bytes);
    if raw.is_empty() {
        return;
    }
    let (source, kind) = if fn_name == "require_relative" {
        let rel = if raw.starts_with("./") || raw.starts_with("../") {
            raw
        } else {
            format!("./{raw}")
        };
        (rel, ImportKind::Require)
    } else {
        (raw, ImportKind::Import)
    };
    facts.imports.push(Import {
        source,
        kind,
        line: line_of(node.start_position().row),
        names: vec![ImportName {
            name: "*".to_string(),
            local: "*".to_string(),
        }],
    });
}
