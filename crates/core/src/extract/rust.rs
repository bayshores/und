//! The Rust parts that the query file cannot express: `use` lines, which
//! type an `impl` block belongs to, and what `self` and `Self` mean.

use tree_sitter::Node;

use super::{line_of, text, Hooks, Role};
use crate::model::{FileFacts, Import, ImportKind, ImportName};

pub(crate) static HOOKS: Hooks = Hooks {
    wrapper_kinds: &[],
    comment_kinds: &["line_comment", "block_comment"],
    // #[derive(...)] lines sit between the comment and the definition.
    skip_kinds: &["attribute_item"],
    export_state,
    on_import_or_export,
    receiver,
    doc: None,
    type_name,
    receiver_type,
    returns,
};

/// Types that only wrap another type. `Arc<Store>` has the methods of
/// `Store` for our purposes, and `Result<Store>` becomes a `Store` after
/// a `?`.
const WRAPPERS: &[&str] = &[
    "Arc", "Box", "Cow", "Mutex", "Option", "Rc", "RefCell", "Result", "RwLock",
];

fn export_state(def_node: Node, _bytes: &[u8]) -> (bool, bool) {
    let mut cursor = def_node.walk();
    let is_pub = def_node
        .children(&mut cursor)
        .any(|child| child.kind() == "visibility_modifier");
    (is_pub, false)
}

/// Text of a path with the spaces taken out: `crate :: store` gives
/// `crate::store`. Paths with `<...>` in them are not handled.
fn path_text(node: Node, bytes: &[u8]) -> Option<String> {
    let path: String = text(node, bytes).split_whitespace().collect();
    if path.is_empty() || path.contains('<') {
        None
    } else {
        Some(path)
    }
}

/// The `impl` block a node sits in, if any.
fn enclosing_impl(inside: Node) -> Option<Node> {
    let mut current = inside.parent();
    while let Some(node) = current {
        if node.kind() == "impl_item" {
            return Some(node);
        }
        current = node.parent();
    }
    None
}

/// `Self` stands for the type of the `impl` block it is written in.
fn replace_self(path: String, at: Node, bytes: &[u8]) -> Option<String> {
    let rest = match path.strip_prefix("Self") {
        Some(rest) if rest.is_empty() || rest.starts_with("::") => rest,
        _ => return Some(path),
    };
    let owner = enclosing_impl(at)?.child_by_field_name("type")?;
    Some(format!("{}{rest}", type_name(owner, bytes)?))
}

/// The name of a type, without the parts that do not matter for finding
/// its methods: `&mut Store`, `Store<T>` and `Arc<Store>` are all `Store`.
///
/// The query also hands in values, because the type of
/// `let s = Store::open()` is "whatever open returns". That is written
/// `call:Store::open`.
fn type_name(node: Node, bytes: &[u8]) -> Option<String> {
    match node.kind() {
        "type_identifier" | "scoped_type_identifier" | "primitive_type" => {
            replace_self(path_text(node, bytes)?, node, bytes)
        }
        "reference_type" => type_name(node.child_by_field_name("type")?, bytes),
        "generic_type" => {
            let base = node.child_by_field_name("type")?;
            let base_name = text(base, bytes).rsplit("::").next().unwrap_or("").trim();
            if WRAPPERS.contains(&base_name) {
                let arguments = node.child_by_field_name("type_arguments")?;
                type_name(arguments.named_child(0)?, bytes)
            } else {
                type_name(base, bytes)
            }
        }
        // Store { path }
        "struct_expression" => type_name(node.child_by_field_name("name")?, bytes),
        "call_expression" => {
            let called = node.child_by_field_name("function")?;
            // Store::open().unwrap() is still what `open` returns.
            if called.kind() == "field_expression" {
                let field = called.child_by_field_name("field")?;
                if PASS_THROUGH.contains(&text(field, bytes)) {
                    return type_name(called.child_by_field_name("value")?, bytes);
                }
            }
            Some(format!("call:{}", callee(called, bytes)?))
        }
        // Store::open()?   Store::open().await   (Store::open())
        "try_expression" | "await_expression" | "parenthesized_expression" => {
            type_name(node.named_child(0)?, bytes)
        }
        // &Store::open()
        "reference_expression" => type_name(node.child_by_field_name("value")?, bytes),
        _ => None,
    }
}

/// Methods that hand back the object they are called on (or what is
/// inside it), so the type stays the same for our purposes.
const PASS_THROUGH: &[&str] = &["clone", "expect", "to_owned", "unwrap", "unwrap_or_default"];

/// The function a call names: `open`, `Store::open`, or `this::load` for
/// `self.load()`.
fn callee(node: Node, bytes: &[u8]) -> Option<String> {
    match node.kind() {
        "identifier" => Some(text(node, bytes).to_string()),
        "scoped_identifier" => replace_self(path_text(node, bytes)?, node, bytes),
        "generic_function" => callee(node.child_by_field_name("function")?, bytes),
        "field_expression" => {
            let value = node.child_by_field_name("value")?;
            let field = node.child_by_field_name("field")?;
            let object = match value.kind() {
                "self" => "this",
                "identifier" => text(value, bytes),
                _ => return None,
            };
            Some(format!("{object}::{}", text(field, bytes)))
        }
        _ => None,
    }
}

/// A function written inside `impl Store { ... }` belongs to `Store`.
fn receiver_type(def_node: Node, bytes: &[u8]) -> Option<String> {
    let list = def_node.parent()?;
    let holder = list.parent()?;
    if list.kind() != "declaration_list" || holder.kind() != "impl_item" {
        return None;
    }
    let name = type_name(holder.child_by_field_name("type")?, bytes)?;
    // `impl store::Store` is still about `Store`.
    Some(name.rsplit("::").next().unwrap_or(&name).to_string())
}

fn returns(def_node: Node, bytes: &[u8]) -> Option<String> {
    type_name(def_node.child_by_field_name("return_type")?, bytes)
}

/// The object of a call, in the short form the linker understands.
fn receiver(node: Node, bytes: &[u8]) -> String {
    match node.kind() {
        "self" => "this".to_string(),
        "identifier" | "type_identifier" | "crate" | "super" => match text(node, bytes) {
            "Self" => "this".to_string(),
            name => name.to_string(),
        },
        // self.store.save()
        "field_expression" => {
            let value = node.child_by_field_name("value");
            let field = node.child_by_field_name("field");
            match (value, field) {
                (Some(value), Some(field)) if value.kind() == "self" => {
                    format!("this.{}", text(field, bytes))
                }
                _ => String::new(),
            }
        }
        // crate::store::open()  and  store::Store::open()
        "scoped_identifier" | "scoped_type_identifier" => {
            path_text(node, bytes).unwrap_or_default()
        }
        // Vec::<u8>::new() and Store::<T>::open()
        "generic_type" | "generic_type_with_turbofish" => match node.child_by_field_name("type") {
            Some(base) => receiver(base, bytes),
            None => String::new(),
        },
        "parenthesized_expression" | "reference_expression" => match node.named_child(0) {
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
    let line = line_of(node.start_position().row);
    match node.kind() {
        // `mod store;` makes `store` usable here, like an import of the
        // whole file `store.rs`.
        "mod_item" => {
            let Some(name) = node.child_by_field_name("name") else {
                return;
            };
            let name = text(name, bytes);
            facts.imports.push(Import {
                source: format!("self::{name}"),
                kind: ImportKind::Import,
                line,
                names: vec![ImportName {
                    name: "*".to_string(),
                    local: name.to_string(),
                }],
            });
        }
        "use_declaration" => {
            let Some(argument) = node.child_by_field_name("argument") else {
                return;
            };
            let mut cursor = node.walk();
            let is_pub = node
                .children(&mut cursor)
                .any(|child| child.kind() == "visibility_modifier");
            // `pub use` passes the names on to whoever imports this file.
            let kind = if is_pub {
                ImportKind::ReExport
            } else {
                ImportKind::Import
            };
            let mut found = Vec::new();
            use_tree(argument, "", bytes, &mut found);
            let depth = inline_module_depth(node);
            for (source, name) in found {
                let source = leave_inline_modules(source, depth);
                facts.imports.push(Import {
                    source,
                    kind,
                    line,
                    names: vec![name],
                });
            }
        }
        _ => {}
    }
}

/// How many `mod name { ... }` blocks a node sits inside.
fn inline_module_depth(node: Node) -> usize {
    let mut depth = 0;
    let mut current = node.parent();
    while let Some(parent) = current {
        if parent.kind() == "mod_item" {
            depth += 1;
        }
        current = parent.parent();
    }
    depth
}

/// We treat a module written inside a file (`mod tests { ... }`) as part
/// of that file. So `super` written inside it means the file itself.
fn leave_inline_modules(source: String, depth: usize) -> String {
    let mut parts: Vec<&str> = source.split("::").collect();
    if depth == 0 || parts.first() != Some(&"super") {
        return source;
    }
    let mut left = depth;
    while left > 0 && parts.first() == Some(&"super") {
        parts.remove(0);
        left -= 1;
    }
    if parts.first() != Some(&"super") {
        parts.insert(0, "self");
    }
    parts.join("::")
}

fn join_path(prefix: &str, rest: &str) -> String {
    if prefix.is_empty() {
        rest.to_string()
    } else {
        format!("{prefix}::{rest}")
    }
}

/// Split `a::b::c` into the module `a::b` and the name `c`.
fn split_last(path: &str) -> (&str, &str) {
    path.rsplit_once("::").unwrap_or(("", path))
}

/// Walk one `use` line and list every (module, imported name) in it.
/// `use a::{b, c::d as e, f::*};` gives (a, b), (a::c, d as e), (a::f, *).
fn use_tree(node: Node, prefix: &str, bytes: &[u8], out: &mut Vec<(String, ImportName)>) {
    match node.kind() {
        "identifier" | "scoped_identifier" | "crate" | "super" | "self" => {
            let Some(path) = path_text(node, bytes) else {
                return;
            };
            push_use(&join_path(prefix, &path), None, out);
        }
        "use_as_clause" => {
            let path = node
                .child_by_field_name("path")
                .and_then(|n| path_text(n, bytes));
            let alias = node.child_by_field_name("alias").map(|n| text(n, bytes));
            if let (Some(path), Some(alias)) = (path, alias) {
                push_use(&join_path(prefix, &path), Some(alias), out);
            }
        }
        "use_wildcard" => {
            let Some(path) = node.named_child(0).and_then(|n| path_text(n, bytes)) else {
                return;
            };
            out.push((
                join_path(prefix, &path),
                ImportName {
                    name: "*".to_string(),
                    local: "*".to_string(),
                },
            ));
        }
        "scoped_use_list" => {
            let path = node
                .child_by_field_name("path")
                .and_then(|n| path_text(n, bytes));
            let inner = match path {
                Some(path) => join_path(prefix, &path),
                None => prefix.to_string(),
            };
            if let Some(list) = node.child_by_field_name("list") {
                use_tree(list, &inner, bytes, out);
            }
        }
        "use_list" => {
            let mut cursor = node.walk();
            for child in node.named_children(&mut cursor) {
                use_tree(child, prefix, bytes, out);
            }
        }
        _ => {}
    }
}

fn push_use(full: &str, alias: Option<&str>, out: &mut Vec<(String, ImportName)>) {
    // `use a::b::{self}` means the module `a::b` itself.
    let full = full.strip_suffix("::self").unwrap_or(full);
    let (module, name) = split_last(full);
    let local = alias.unwrap_or(name).to_string();
    if module.is_empty() {
        // `use serde;` names a whole crate or module.
        out.push((
            name.to_string(),
            ImportName {
                name: "*".to_string(),
                local,
            },
        ));
    } else {
        out.push((
            module.to_string(),
            ImportName {
                name: name.to_string(),
                local,
            },
        ));
    }
}
