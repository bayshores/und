//! The TypeScript / JavaScript parts that the query file cannot express:
//! reading the names out of import and export statements, and deciding
//! whether a definition is exported.

use tree_sitter::Node;

use super::{line_of, string_value, text, Hooks, Role};
use crate::model::{ExportName, FileFacts, Import, ImportKind, ImportName};

pub(crate) static HOOKS: Hooks = Hooks {
    wrapper_kinds: &[
        "export_statement",
        "lexical_declaration",
        "variable_declaration",
    ],
    comment_kinds: &["comment"],
    export_state,
    on_import_or_export,
    receiver: super::receiver_text,
    doc: None,
    skip_kinds: &[],
    type_name: super::plain_type_name,
    receiver_type: super::nothing,
    returns: super::nothing,
};

/// Is this definition exported? Returns (exported, is the default export).
fn export_state(def_node: Node, _bytes: &[u8]) -> (bool, bool) {
    // `export const f = () => {}` nests the definition one level deeper
    // than `export function f() {}`:
    //   export_statement > lexical_declaration > variable_declarator
    let mut holder = def_node.parent();
    if def_node.kind() == "variable_declarator" {
        holder = holder.and_then(|declaration| declaration.parent());
    }
    match holder {
        Some(statement) if statement.kind() == "export_statement" => {
            (true, has_token(statement, "default"))
        }
        _ => (false, false),
    }
}

fn on_import_or_export(role: Role, node: Node, bytes: &[u8], facts: &mut FileFacts) {
    match role {
        Role::ImportStmt => import_statement(node, bytes, facts),
        Role::ImportRequire => require_call(node, bytes, facts),
        Role::ImportDynamic => dynamic_import(node, bytes, facts),
        Role::ExportStmt => export_statement(node, bytes, facts),
        _ => {}
    }
}

/// `import d, { a, b as c } from "./x"` and `import * as ns from "./x"`.
fn import_statement(node: Node, bytes: &[u8], facts: &mut FileFacts) {
    let Some(source) = node.child_by_field_name("source") else {
        return;
    };
    let mut names = Vec::new();

    let mut cursor = node.walk();
    for clause in node.named_children(&mut cursor) {
        if clause.kind() != "import_clause" {
            continue;
        }
        let mut clause_cursor = clause.walk();
        for part in clause.named_children(&mut clause_cursor) {
            match part.kind() {
                // import d from "./x"
                "identifier" => names.push(ImportName {
                    name: "default".to_string(),
                    local: text(part, bytes).to_string(),
                }),
                // import * as ns from "./x"
                "namespace_import" => {
                    if let Some(local) = first_child_of_kind(part, "identifier") {
                        names.push(ImportName {
                            name: "*".to_string(),
                            local: text(local, bytes).to_string(),
                        });
                    }
                }
                // import { a, b as c } from "./x"
                "named_imports" => {
                    let mut spec_cursor = part.walk();
                    for spec in part.named_children(&mut spec_cursor) {
                        if spec.kind() != "import_specifier" {
                            continue;
                        }
                        let Some(name) = spec.child_by_field_name("name") else {
                            continue;
                        };
                        let local = spec.child_by_field_name("alias").unwrap_or(name);
                        names.push(ImportName {
                            name: string_value(name, bytes),
                            local: text(local, bytes).to_string(),
                        });
                    }
                }
                _ => {}
            }
        }
    }

    facts.imports.push(Import {
        source: string_value(source, bytes),
        kind: ImportKind::Import,
        line: line_of(node.start_position().row),
        names,
    });
}

/// `const x = require("./y")` and `const { a, b: c } = require("./y")`.
fn require_call(call: Node, bytes: &[u8], facts: &mut FileFacts) {
    let Some(arguments) = call.child_by_field_name("arguments") else {
        return;
    };
    let Some(source) = first_child_of_kind(arguments, "string") else {
        return;
    };
    let mut names = Vec::new();

    // Look at what the result is assigned to.
    if let Some(declarator) = call.parent().filter(|p| p.kind() == "variable_declarator") {
        if let Some(target) = declarator.child_by_field_name("name") {
            match target.kind() {
                // `const x = require(...)`: x is the whole module.
                "identifier" => names.push(ImportName {
                    name: "*".to_string(),
                    local: text(target, bytes).to_string(),
                }),
                "object_pattern" => {
                    let mut cursor = target.walk();
                    for part in target.named_children(&mut cursor) {
                        match part.kind() {
                            // { a }
                            "shorthand_property_identifier_pattern" => {
                                let name = text(part, bytes).to_string();
                                names.push(ImportName {
                                    name: name.clone(),
                                    local: name,
                                });
                            }
                            // { b: c }
                            "pair_pattern" => {
                                let key = part.child_by_field_name("key");
                                let value = part.child_by_field_name("value");
                                if let (Some(key), Some(value)) = (key, value) {
                                    if value.kind() == "identifier" {
                                        names.push(ImportName {
                                            name: text(key, bytes).to_string(),
                                            local: text(value, bytes).to_string(),
                                        });
                                    }
                                }
                            }
                            _ => {}
                        }
                    }
                }
                _ => {}
            }
        }
    }

    facts.imports.push(Import {
        source: string_value(source, bytes),
        kind: ImportKind::Require,
        line: line_of(call.start_position().row),
        names,
    });
}

/// `await import("./y")`
fn dynamic_import(call: Node, bytes: &[u8], facts: &mut FileFacts) {
    let Some(arguments) = call.child_by_field_name("arguments") else {
        return;
    };
    let Some(source) = first_child_of_kind(arguments, "string") else {
        return;
    };
    facts.imports.push(Import {
        source: string_value(source, bytes),
        kind: ImportKind::Dynamic,
        line: line_of(call.start_position().row),
        names: Vec::new(),
    });
}

fn export_statement(node: Node, bytes: &[u8], facts: &mut FileFacts) {
    let source = node.child_by_field_name("source");
    let clause = first_child_of_kind(node, "export_clause");

    // The `{ a, b as c }` part, as (name inside this file, name seen outside).
    let mut clause_names: Vec<(String, String)> = Vec::new();
    if let Some(clause) = clause {
        let mut cursor = clause.walk();
        for spec in clause.named_children(&mut cursor) {
            if spec.kind() != "export_specifier" {
                continue;
            }
            let Some(name) = spec.child_by_field_name("name") else {
                continue;
            };
            let alias = spec.child_by_field_name("alias").unwrap_or(name);
            clause_names.push((string_value(name, bytes), string_value(alias, bytes)));
        }
    }

    if let Some(source) = source {
        // A re-export: `export ... from "./x"`.
        let mut names = Vec::new();
        if let Some(namespace) = first_child_of_kind(node, "namespace_export") {
            // export * as ns from "./x"
            if let Some(local) = first_child_of_kind(namespace, "identifier") {
                names.push(ImportName {
                    name: "*".to_string(),
                    local: text(local, bytes).to_string(),
                });
            }
        } else if clause.is_some() {
            // export { a, b as c } from "./x"
            for (name, exported) in clause_names {
                names.push(ImportName {
                    name,
                    local: exported,
                });
            }
        } else {
            // export * from "./x"
            names.push(ImportName {
                name: "*".to_string(),
                local: "*".to_string(),
            });
        }
        facts.imports.push(Import {
            source: string_value(source, bytes),
            kind: ImportKind::ReExport,
            line: line_of(node.start_position().row),
            names,
        });
        return;
    }

    // export { a, b as c }
    for (local, exported) in clause_names {
        facts.exports.push(ExportName { local, exported });
    }

    // export default someName;
    if has_token(node, "default") {
        if let Some(value) = node.child_by_field_name("value") {
            if value.kind() == "identifier" {
                facts.exports.push(ExportName {
                    local: text(value, bytes).to_string(),
                    exported: "default".to_string(),
                });
            } else if let Some(local) = wrapped_component(value, bytes) {
                facts.exports.push(ExportName {
                    local: local.to_string(),
                    exported: "default".to_string(),
                });
            }
        }
    }
}

/// The component that a default export hands on wrapped in a call:
/// `Name` in `connect(a, b)(Name)`, in `memo(Name)` and in
/// `withRouter(connect(a)(Name))`.
///
/// Only a call with one argument counts, and only a name that starts
/// with a capital letter: by the rules of JSX, that is a component.
/// `createStore(reducer)` and `debounce(save)` are left alone.
fn wrapped_component<'a>(mut value: Node, bytes: &'a [u8]) -> Option<&'a str> {
    for _ in 0..4 {
        if value.kind() != "call_expression" {
            return None;
        }
        let arguments = value.child_by_field_name("arguments")?;
        if arguments.named_child_count() != 1 {
            return None;
        }
        let argument = arguments.named_child(0)?;
        match argument.kind() {
            "identifier" => {
                let name = text(argument, bytes);
                return name
                    .chars()
                    .next()
                    .is_some_and(char::is_uppercase)
                    .then_some(name);
            }
            "call_expression" => value = argument,
            _ => return None,
        }
    }
    None
}

fn first_child_of_kind<'a>(node: Node<'a>, kind: &str) -> Option<Node<'a>> {
    let mut cursor = node.walk();
    let found = node
        .children(&mut cursor)
        .find(|child| child.kind() == kind);
    found
}

/// Does the node have a direct child that is exactly this keyword or symbol?
fn has_token(node: Node, token: &str) -> bool {
    first_child_of_kind(node, token).is_some()
}
