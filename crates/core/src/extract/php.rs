//! PHP extraction hooks: `namespace`, `use`, `require`/`include`, visibility,
//! and call receivers.

use tree_sitter::Node;

use super::{line_of, string_value, text, Hooks, Role};
use crate::model::{FileFacts, Import, ImportKind, ImportName};

pub(crate) static HOOKS: Hooks = Hooks {
    wrapper_kinds: &[],
    comment_kinds: &["comment"],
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
        if child.kind() == "visibility_modifier" && text(child, bytes).trim() == "private" {
            return (false, false);
        }
    }
    (true, false)
}

fn receiver(node: Node, bytes: &[u8]) -> String {
    match node.kind() {
        "variable_name" => {
            let name = text(node, bytes);
            if name == "$this" {
                "this".to_string()
            } else {
                name.trim_start_matches('$').to_string()
            }
        }
        "relative_scope" => match text(node, bytes) {
            "self" | "static" => "this".to_string(),
            "parent" => "super".to_string(),
            other => other.to_string(),
        },
        "name" => text(node, bytes).to_string(),
        "qualified_name" => text(node, bytes)
            .rsplit('\\')
            .next()
            .unwrap_or("")
            .to_string(),
        "member_access_expression" => {
            let object = node.child_by_field_name("object");
            let name = node.child_by_field_name("name");
            match (object, name) {
                (Some(o), Some(n)) if text(o, bytes) == "$this" => {
                    format!("this.{}", text(n, bytes))
                }
                _ => String::new(),
            }
        }
        _ => String::new(),
    }
}

fn on_import_or_export(role: Role, node: Node, bytes: &[u8], facts: &mut FileFacts) {
    match role {
        Role::ImportStmt => match node.kind() {
            "namespace_definition" => {
                if let Some(name) = node.child_by_field_name("name") {
                    let ns = text(name, bytes).trim().trim_start_matches('\\');
                    if !ns.is_empty() {
                        facts.package = Some(ns.to_string());
                    }
                }
            }
            "namespace_use_declaration" => parse_use_declaration(node, bytes, facts),
            _ => {}
        },
        Role::ImportRequire => parse_require_or_include(node, bytes, facts),
        _ => {}
    }
}

fn parse_use_declaration(node: Node, bytes: &[u8], facts: &mut FileFacts) {
    let line = line_of(node.start_position().row);
    let mut prefix = String::new();
    let mut cursor = node.walk();
    for child in node.named_children(&mut cursor) {
        match child.kind() {
            "namespace_name" => {
                prefix = text(child, bytes).trim().trim_matches('\\').to_string();
            }
            "namespace_use_clause" => {
                push_use_clause(&prefix, child, bytes, line, facts);
            }
            "namespace_use_group" => {
                let mut gcur = child.walk();
                for sub in child.named_children(&mut gcur) {
                    if sub.kind() == "namespace_use_clause" {
                        push_use_clause(&prefix, sub, bytes, line, facts);
                    }
                }
            }
            _ => {}
        }
    }
}

fn push_use_clause(prefix: &str, clause: Node, bytes: &[u8], line: u32, facts: &mut FileFacts) {
    let raw = text(clause, bytes).trim();
    if raw.is_empty() {
        return;
    }
    let (target, alias) = if let Some((left, right)) = split_as_keyword(raw) {
        (left.trim().trim_start_matches('\\'), Some(right.trim()))
    } else {
        (raw.trim_start_matches('\\'), None)
    };
    let full = if prefix.is_empty() {
        target.to_string()
    } else {
        format!("{prefix}\\{target}")
    };
    let short = full.rsplit('\\').next().unwrap_or(&full).to_string();
    let local = alias.map(str::to_string).unwrap_or_else(|| short.clone());
    facts.imports.push(Import {
        source: full,
        kind: ImportKind::Import,
        line,
        names: vec![ImportName { name: short, local }],
    });
}

fn split_as_keyword(s: &str) -> Option<(&str, &str)> {
    let lower = s.to_ascii_lowercase();
    let idx = lower.find(" as ")?;
    Some((&s[..idx], &s[idx + 4..]))
}

fn parse_require_or_include(node: Node, bytes: &[u8], facts: &mut FileFacts) {
    let Some(path) = find_string_literal(node, bytes) else {
        return;
    };
    if path.is_empty() {
        return;
    }
    facts.imports.push(Import {
        source: path,
        kind: ImportKind::Require,
        line: line_of(node.start_position().row),
        names: vec![ImportName {
            name: "*".to_string(),
            local: "*".to_string(),
        }],
    });
}

fn find_string_literal(node: Node, bytes: &[u8]) -> Option<String> {
    if matches!(node.kind(), "string" | "encapsed_string") {
        let s = string_value(node, bytes);
        if !s.is_empty() {
            return Some(s);
        }
    }
    let mut cursor = node.walk();
    for child in node.named_children(&mut cursor) {
        if let Some(found) = find_string_literal(child, bytes) {
            return Some(found);
        }
    }
    None
}
