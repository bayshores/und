//! The Go parts that the query file cannot express: import lines, the
//! package name, and which type a method belongs to.

use tree_sitter::Node;

use super::{line_of, string_value, text, Hooks, Role};
use crate::model::{FileFacts, Import, ImportKind, ImportName};

pub(crate) static HOOKS: Hooks = Hooks {
    wrapper_kinds: &["type_declaration"],
    comment_kinds: &["comment"],
    skip_kinds: &[],
    export_state,
    on_import_or_export,
    receiver,
    doc: None,
    type_name,
    receiver_type,
    returns,
};

/// In Go a name is visible to other packages when it starts with a capital
/// letter.
fn export_state(def_node: Node, bytes: &[u8]) -> (bool, bool) {
    let name = def_node
        .child_by_field_name("name")
        .map(|n| text(n, bytes))
        .unwrap_or("");
    (name.starts_with(|c: char| c.is_uppercase()), false)
}

/// The name of a type, without the parts that do not matter for finding
/// its methods: `*Store` and `Store[T]` are both `Store`. A type from
/// another package, `shop.Store`, is written `shop::Store` for the linker.
///
/// The query also hands in values, because the type of `s := NewStore()`
/// is "whatever NewStore returns". That is written `call:NewStore`.
fn type_name(node: Node, bytes: &[u8]) -> Option<String> {
    match node.kind() {
        "type_identifier" => Some(text(node, bytes).to_string()),
        "pointer_type" | "parenthesized_type" | "parenthesized_expression" => {
            type_name(node.named_child(0)?, bytes)
        }
        "generic_type" => type_name(node.child_by_field_name("type")?, bytes),
        "qualified_type" => {
            let package = node.child_by_field_name("package")?;
            let name = node.child_by_field_name("name")?;
            Some(format!("{}::{}", text(package, bytes), text(name, bytes)))
        }
        // Store{...}
        "composite_literal" => type_name(node.child_by_field_name("type")?, bytes),
        // &Store{...}
        "unary_expression" => type_name(node.child_by_field_name("operand")?, bytes),
        // NewStore(), shop.NewStore() and s.Load()
        "call_expression" => {
            let called = node.child_by_field_name("function")?;
            match called.kind() {
                "identifier" => Some(format!("call:{}", text(called, bytes))),
                "selector_expression" => {
                    let operand = called.child_by_field_name("operand")?;
                    let field = called.child_by_field_name("field")?;
                    (operand.kind() == "identifier")
                        .then(|| format!("call:{}::{}", text(operand, bytes), text(field, bytes)))
                }
                _ => None,
            }
        }
        _ => None,
    }
}

/// `func (s *Store) Save()` belongs to `Store`.
fn receiver_type(def_node: Node, bytes: &[u8]) -> Option<String> {
    if def_node.kind() != "method_declaration" {
        return None;
    }
    let receiver = def_node.child_by_field_name("receiver")?;
    let parameter = receiver.named_child(0)?;
    type_name(parameter.child_by_field_name("type")?, bytes)
}

/// The first thing a function returns: `func NewStore() (*Store, error)`
/// returns a `Store`.
fn returns(def_node: Node, bytes: &[u8]) -> Option<String> {
    let result = def_node.child_by_field_name("result")?;
    if result.kind() == "parameter_list" {
        let first = result.named_child(0)?;
        type_name(first.child_by_field_name("type")?, bytes)
    } else {
        type_name(result, bytes)
    }
}

/// The name a method gives to its own object: `s` in `func (s *Store) Save()`.
fn own_object_name<'a>(inside: Node, bytes: &'a [u8]) -> Option<&'a str> {
    let mut current = inside.parent();
    while let Some(node) = current {
        if node.kind() == "method_declaration" {
            let parameter = node.child_by_field_name("receiver")?.named_child(0)?;
            return Some(text(parameter.child_by_field_name("name")?, bytes));
        }
        current = node.parent();
    }
    None
}

/// The object of a call like `thing.Method()`, in the short form the linker
/// understands. Go has no `this`: a method names its own object, so that
/// name is turned into `this` here.
fn receiver(node: Node, bytes: &[u8]) -> String {
    match node.kind() {
        "identifier" => {
            let name = text(node, bytes);
            if own_object_name(node, bytes) == Some(name) {
                "this".to_string()
            } else {
                name.to_string()
            }
        }
        // The package in `store.Store{...}`.
        "package_identifier" => text(node, bytes).to_string(),
        // s.store.Save()
        "selector_expression" => {
            let operand = node.child_by_field_name("operand");
            let field = node.child_by_field_name("field");
            match (operand, field) {
                (Some(operand), Some(field))
                    if operand.kind() == "identifier"
                        && own_object_name(node, bytes) == Some(text(operand, bytes)) =>
                {
                    format!("this.{}", text(field, bytes))
                }
                _ => String::new(),
            }
        }
        // NewStore().Save()
        "call_expression" => match node.child_by_field_name("function") {
            Some(called) if called.kind() == "identifier" => format!("new:{}", text(called, bytes)),
            _ => String::new(),
        },
        "parenthesized_expression" => match node.named_child(0) {
            Some(inner) => receiver(inner, bytes),
            None => String::new(),
        },
        _ => String::new(),
    }
}

fn on_import_or_export(role: Role, node: Node, bytes: &[u8], facts: &mut FileFacts) {
    if role != Role::ImportStmt {
        return;
    }
    match node.kind() {
        // package shop
        "package_clause" => {
            facts.package = node
                .named_child(0)
                .map(|name| text(name, bytes).to_string());
        }
        // import "example.com/shop/store" and import st "example.com/shop/store"
        "import_spec" => {
            let Some(path) = node.child_by_field_name("path") else {
                return;
            };
            let names = match node.child_by_field_name("name") {
                // No name given: the package's own name is used. The linker
                // fills it in, because only the package's files say what it is.
                None => vec![ImportName {
                    name: "*".to_string(),
                    local: String::new(),
                }],
                Some(alias) => match alias.kind() {
                    // import _ "x" loads the package without naming it.
                    "blank_identifier" => Vec::new(),
                    // import . "x" brings in every name of the package.
                    "dot" => vec![ImportName {
                        name: "*".to_string(),
                        local: "*".to_string(),
                    }],
                    _ => vec![ImportName {
                        name: "*".to_string(),
                        local: text(alias, bytes).to_string(),
                    }],
                },
            };
            facts.imports.push(Import {
                source: string_value(path, bytes),
                kind: ImportKind::Import,
                line: line_of(node.start_position().row),
                names,
            });
        }
        _ => {}
    }
}
