//! Finds where a file keeps data in memory, and which functions read or
//! change it.
//!
//! Data is a module-level variable or constant whose value the code writes
//! as a collection or an object (`SCANS = {}`, `const cache = new Map()`,
//! `var users = map[string]User{}`, `static NAMES: &[&str] = &[...]`), or a
//! class-level static of the same kind. A plain number or text is a
//! setting and is left out, and so is a value made by calling a function,
//! because the code does not show what that returns.
//!
//! A use is a place inside a function that names such data. Every use
//! here is one the language's scope rules allow us to be sure of: when a
//! function (or a function around it) declares a local with the same
//! name anywhere in its body, all its uses of that name are left out,
//! even the ones a block scope would still give to the data. A missing
//! link is better than a wrong one.

use std::collections::{HashMap, HashSet};

use tree_sitter::Node;

use super::{doc_comment, line_of, text, truncate, Hooks};
use crate::lang::Grammar;
use crate::model::{DataAccess, DataDef, DataShape, DataUse, Import, ImportKind};
use crate::resolve::go::default_package_name;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Lang {
    Python,
    /// TypeScript and JavaScript.
    Script,
    Go,
    Rust,
}

/// A piece of data before we know which class it sits in.
pub(super) struct RawData {
    pub data: DataDef,
    /// Where its name starts, to find the class around a static.
    pub byte: usize,
    /// A class-level static, not a module-level binding.
    pub in_class: bool,
}

/// A use before we know which definition it sits in.
pub(super) struct RawUse {
    pub found: DataUse,
    pub byte: usize,
}

/// Python calls that make an empty or filled collection.
const PYTHON_COLLECTION_CALLS: &[&str] = &[
    "dict",
    "list",
    "set",
    "defaultdict",
    "OrderedDict",
    "Counter",
    "deque",
    "ChainMap",
];

/// JavaScript classes whose `new` makes a collection.
const SCRIPT_COLLECTION_CLASSES: &[&str] = &["Map", "Set", "WeakMap", "WeakSet", "Array"];

/// Rust types that hold a collection, found as a word in a static's type.
const RUST_COLLECTION_TYPES: &[&str] = &[
    "Vec",
    "VecDeque",
    "HashMap",
    "HashSet",
    "BTreeMap",
    "BTreeSet",
    "BinaryHeap",
    "LinkedList",
    "IndexMap",
    "IndexSet",
    "DashMap",
    "DashSet",
];

/// Methods that change the built-in collection they are called on.
const PYTHON_CHANGES: &[&str] = &[
    "append",
    "extend",
    "insert",
    "pop",
    "remove",
    "clear",
    "update",
    "setdefault",
    "add",
    "discard",
    "popitem",
    "sort",
    "reverse",
    "appendleft",
    "popleft",
    "extendleft",
    "rotate",
    "difference_update",
    "intersection_update",
    "symmetric_difference_update",
    "__setitem__",
    "__delitem__",
];
const SCRIPT_CHANGES: &[&str] = &[
    "set",
    "delete",
    "clear",
    "add",
    "push",
    "pop",
    "shift",
    "unshift",
    "splice",
    "sort",
    "reverse",
    "fill",
    "copyWithin",
];
/// Go's built-in maps and slices have no methods; these are `sync.Map`'s.
const GO_CHANGES: &[&str] = &[
    "Store",
    "LoadOrStore",
    "LoadAndDelete",
    "Delete",
    "Swap",
    "CompareAndSwap",
    "CompareAndDelete",
    "Clear",
];
const RUST_CHANGES: &[&str] = &[
    "push",
    "push_str",
    "push_back",
    "push_front",
    "pop",
    "pop_back",
    "pop_front",
    "insert",
    "remove",
    "clear",
    "extend",
    "append",
    "truncate",
    "retain",
    "drain",
    "sort",
    "sort_by",
    "sort_by_key",
    "sort_unstable",
    "dedup",
    "entry",
    "get_mut",
    "swap_remove",
    "resize",
    "iter_mut",
    "values_mut",
];
/// Rust methods that hand on the value inside a lock or a cell, so that
/// `CACHE.lock().unwrap().insert(..)` changes `CACHE`.
const RUST_PASS_THROUGH: &[&str] = &["lock", "write", "borrow_mut", "unwrap", "expect"];

/// Reads the data and its uses out of one parsed file.
pub(super) fn find(
    grammar: Grammar,
    root: Node,
    bytes: &[u8],
    hooks: &Hooks,
    imports: &[Import],
) -> (Vec<RawData>, Vec<RawUse>) {
    let lang = match grammar {
        Grammar::TypeScript | Grammar::Tsx => Lang::Script,
        Grammar::Python => Lang::Python,
        Grammar::Go => Lang::Go,
        Grammar::Rust => Lang::Rust,
        _ => return (Vec::new(), Vec::new()),
    };

    let mut top = TopLevel {
        lang,
        bytes,
        hooks,
        data: Vec::new(),
        classes: HashSet::new(),
    };
    let mut cursor = root.walk();
    for child in root.named_children(&mut cursor) {
        top.statement(child);
    }
    let TopLevel { data, classes, .. } = top;

    // Names an import brings into this file.
    let mut imported: HashSet<&str> = HashSet::new();
    for import in imports {
        let binds = matches!(import.kind, ImportKind::Import | ImportKind::Require)
            || (lang == Lang::Rust && import.kind == ImportKind::ReExport);
        if !binds {
            continue;
        }
        for name in &import.names {
            // Rust's compiler asks for statics and constants in capitals,
            // so an imported name with a small letter is a function, a
            // type or a module. Looking for those would only cost time.
            if lang == Lang::Rust && name.local.contains(|c: char| c.is_ascii_lowercase()) {
                continue;
            }
            if !name.local.is_empty() && name.local != "*" && name.local != "_" {
                imported.insert(name.local.as_str());
            } else if lang == Lang::Go && name.local.is_empty() {
                imported.insert(default_package_name(&import.source));
            }
        }
    }
    let own: HashSet<&str> = data
        .iter()
        .filter(|found| !found.in_class)
        .map(|found| found.data.name.as_str())
        .collect();

    let mut finder = Uses {
        lang,
        bytes,
        own,
        imported,
        classes,
        scopes: HashMap::new(),
        found: Vec::new(),
    };
    if lang == Lang::Go {
        finder.walk(root);
    } else {
        finder.find_words(root);
    }
    let uses = finder.found;
    (data, uses)
}

/// Reads the top-level statements of a file.
struct TopLevel<'a> {
    lang: Lang,
    bytes: &'a [u8],
    hooks: &'a Hooks,
    data: Vec<RawData>,
    /// Names of the classes at the top level, for `Class.static_field`.
    classes: HashSet<&'a str>,
}

impl<'a> TopLevel<'a> {
    fn statement(&mut self, node: Node<'a>) {
        match self.lang {
            Lang::Python => self.python(node),
            Lang::Script => self.script(node, false),
            Lang::Go => self.go(node),
            Lang::Rust => self.rust(node),
        }
    }

    fn push(
        &mut self,
        name: Node,
        shape: DataShape,
        statement: Node,
        exported: bool,
        in_class: bool,
    ) {
        let name_text = text(name, self.bytes);
        // A name assigned twice at the top level is one piece of data: the
        // first assignment is where it starts. Statics of two classes may
        // share a name, so for them the class decides later.
        let duplicate = !in_class
            && self
                .data
                .iter()
                .any(|found| !found.in_class && found.data.name == name_text);
        if duplicate {
            return;
        }
        self.data.push(RawData {
            data: DataDef {
                name: name_text.to_string(),
                shape,
                parent: None,
                start_line: line_of(statement.start_position().row),
                end_line: line_of(statement.end_position().row),
                exported,
                signature: first_line(statement, self.bytes),
                doc: doc_comment(statement, self.bytes, self.hooks),
            },
            byte: name.start_byte(),
            in_class,
        });
    }

    // ---- Python ----

    fn python(&mut self, node: Node<'a>) {
        match node.kind() {
            "expression_statement" => {
                if let Some((name, value, _)) = python_assignment(node) {
                    if let Some(shape) = python_shape(value, self.bytes) {
                        self.push(name, shape, node, true, false);
                    }
                }
            }
            "decorated_definition" => {
                if let Some(class) = node.child_by_field_name("definition") {
                    self.python(class);
                }
            }
            "class_definition" => {
                if let Some(name) = node.child_by_field_name("name") {
                    self.classes.insert(text(name, self.bytes));
                }
                let Some(body) = node.child_by_field_name("body") else {
                    return;
                };
                let mut cursor = body.walk();
                for statement in body.named_children(&mut cursor) {
                    if statement.kind() != "expression_statement" {
                        continue;
                    }
                    // `items: list[str] = []` in a class body is how a
                    // dataclass or a model declares a field of each
                    // object, so only plain `items = []` is a static.
                    if let Some((name, value, false)) = python_assignment(statement) {
                        if let Some(shape) = python_shape(value, self.bytes) {
                            self.push(name, shape, statement, false, true);
                        }
                    }
                }
            }
            _ => {}
        }
    }

    // ---- TypeScript and JavaScript ----

    fn script(&mut self, node: Node<'a>, exported: bool) {
        match node.kind() {
            "export_statement" => {
                if let Some(declaration) = node.child_by_field_name("declaration") {
                    self.script(declaration, true);
                }
            }
            "lexical_declaration" | "variable_declaration" => {
                let statement = match node.parent() {
                    Some(parent) if parent.kind() == "export_statement" => parent,
                    _ => node,
                };
                let mut cursor = node.walk();
                for declarator in node.named_children(&mut cursor) {
                    if declarator.kind() != "variable_declarator" {
                        continue;
                    }
                    let (Some(name), Some(value)) = (
                        declarator.child_by_field_name("name"),
                        declarator.child_by_field_name("value"),
                    ) else {
                        continue;
                    };
                    if name.kind() != "identifier" {
                        continue;
                    }
                    if let Some(shape) = script_shape(value, self.bytes) {
                        self.push(name, shape, statement, exported, false);
                    }
                }
            }
            "class_declaration" | "abstract_class_declaration" => {
                if let Some(name) = node.child_by_field_name("name") {
                    self.classes.insert(text(name, self.bytes));
                }
                let Some(body) = node.child_by_field_name("body") else {
                    return;
                };
                let mut cursor = body.walk();
                for field in body.named_children(&mut cursor) {
                    if !matches!(field.kind(), "public_field_definition" | "field_definition") {
                        continue;
                    }
                    let mut tokens = field.walk();
                    let is_static = field.children(&mut tokens).any(|c| c.kind() == "static");
                    let name = field
                        .child_by_field_name("name")
                        .or_else(|| field.child_by_field_name("property"));
                    let (true, Some(name), Some(value)) =
                        (is_static, name, field.child_by_field_name("value"))
                    else {
                        continue;
                    };
                    if name.kind() != "property_identifier" {
                        continue;
                    }
                    if let Some(shape) = script_shape(value, self.bytes) {
                        self.push(name, shape, field, false, true);
                    }
                }
            }
            _ => {}
        }
    }

    // ---- Go ----

    fn go(&mut self, node: Node<'a>) {
        if node.kind() != "var_declaration" {
            return;
        }
        let mut cursor = node.walk();
        for child in node.named_children(&mut cursor) {
            match child.kind() {
                "var_spec" => self.go_spec(child, node),
                "var_spec_list" => {
                    let mut inner = child.walk();
                    for spec in child.named_children(&mut inner) {
                        if spec.kind() == "var_spec" {
                            self.go_spec(spec, spec);
                        }
                    }
                }
                _ => {}
            }
        }
    }

    fn go_spec(&mut self, spec: Node<'a>, statement: Node<'a>) {
        let mut cursor = spec.walk();
        let names: Vec<Node> = spec.children_by_field_name("name", &mut cursor).collect();
        let values: Vec<Node> = match spec.child_by_field_name("value") {
            Some(list) => {
                let mut inner = list.walk();
                list.named_children(&mut inner).collect()
            }
            None => Vec::new(),
        };
        let declared_type = spec.child_by_field_name("type");
        for (index, name) in names.into_iter().enumerate() {
            let shape = match values.get(index) {
                Some(&value) => go_shape(value, self.bytes),
                None if values.is_empty() => {
                    declared_type.and_then(|kind| go_type_shape(kind, self.bytes))
                }
                None => None,
            };
            if let Some(shape) = shape {
                let exported = text(name, self.bytes).starts_with(|c: char| c.is_uppercase());
                self.push(name, shape, statement, exported, false);
            }
        }
    }

    // ---- Rust ----

    fn rust(&mut self, node: Node<'a>) {
        if !matches!(node.kind(), "static_item" | "const_item") {
            return;
        }
        let (Some(name), Some(kind), Some(value)) = (
            node.child_by_field_name("name"),
            node.child_by_field_name("type"),
            node.child_by_field_name("value"),
        ) else {
            return;
        };
        let shape = if matches!(value.kind(), "string_literal" | "raw_string_literal") {
            None // `b"..."` is a text written as bytes
        } else if rust_type_is_collection(kind, self.bytes) {
            Some(DataShape::Collection)
        } else if value.kind() == "struct_expression" {
            Some(DataShape::Object)
        } else {
            None
        };
        if let Some(shape) = shape {
            let mut cursor = node.walk();
            let exported = node
                .children(&mut cursor)
                .any(|child| child.kind() == "visibility_modifier");
            self.push(name, shape, node, exported, false);
        }
    }
}

/// `name = value` or `name: type = value` as a statement: (name, value,
/// has a type).
fn python_assignment(statement: Node) -> Option<(Node, Node, bool)> {
    let assignment = statement.named_child(0)?;
    if assignment.kind() != "assignment" {
        return None;
    }
    let name = assignment.child_by_field_name("left")?;
    let value = assignment.child_by_field_name("right")?;
    if name.kind() != "identifier" {
        return None;
    }
    let typed = assignment.child_by_field_name("type").is_some();
    Some((name, value, typed))
}

fn python_shape(value: Node, bytes: &[u8]) -> Option<DataShape> {
    match value.kind() {
        "dictionary"
        | "list"
        | "set"
        | "dictionary_comprehension"
        | "list_comprehension"
        | "set_comprehension" => Some(DataShape::Collection),
        "call" => {
            let function = value.child_by_field_name("function")?;
            let called = match function.kind() {
                "identifier" => function,
                // `collections.defaultdict(list)`
                "attribute" => function.child_by_field_name("attribute")?,
                _ => return None,
            };
            PYTHON_COLLECTION_CALLS
                .contains(&text(called, bytes))
                .then_some(DataShape::Collection)
        }
        _ => None,
    }
}

fn script_shape(value: Node, bytes: &[u8]) -> Option<DataShape> {
    match value.kind() {
        // `{} as const`, `{} satisfies Config`, `({})`
        "as_expression" | "satisfies_expression" | "parenthesized_expression" => {
            script_shape(value.named_child(0)?, bytes)
        }
        "array" => Some(DataShape::Collection),
        "new_expression" => {
            let class = value.child_by_field_name("constructor")?;
            (class.kind() == "identifier"
                && SCRIPT_COLLECTION_CLASSES.contains(&text(class, bytes)))
            .then_some(DataShape::Collection)
        }
        "object" => {
            // An object of functions is code grouped under one name, not
            // data.
            let mut cursor = value.walk();
            let holds_code = value.named_children(&mut cursor).any(|member| {
                member.kind() == "method_definition"
                    || (member.kind() == "pair"
                        && member.child_by_field_name("value").is_some_and(|v| {
                            matches!(
                                v.kind(),
                                "arrow_function" | "function_expression" | "function"
                            )
                        }))
            });
            (!holds_code).then_some(DataShape::Object)
        }
        _ => None,
    }
}

fn go_shape(value: Node, bytes: &[u8]) -> Option<DataShape> {
    match value.kind() {
        "composite_literal" => {
            let kind = value.child_by_field_name("type")?;
            Some(match kind.kind() {
                "map_type" | "slice_type" | "array_type" | "implicit_length_array_type" => {
                    DataShape::Collection
                }
                _ => DataShape::Object,
            })
        }
        // `&Store{...}`
        "unary_expression" => {
            let operand = value.child_by_field_name("operand")?;
            (operand.kind() == "composite_literal").then_some(DataShape::Object)
        }
        // `make(map[string]int)`, `make([]Item, 0)`
        "call_expression" => {
            let function = value.child_by_field_name("function")?;
            if text(function, bytes) != "make" {
                return None;
            }
            let first = value.child_by_field_name("arguments")?.named_child(0)?;
            matches!(first.kind(), "map_type" | "slice_type").then_some(DataShape::Collection)
        }
        _ => None,
    }
}

/// `var users map[string]User` has no value, but its type says it is a
/// collection.
fn go_type_shape(kind: Node, bytes: &[u8]) -> Option<DataShape> {
    match kind.kind() {
        "map_type" | "slice_type" | "array_type" => Some(DataShape::Collection),
        "qualified_type" if text(kind, bytes) == "sync.Map" => Some(DataShape::Collection),
        _ => None,
    }
}

fn rust_type_is_collection(kind: Node, bytes: &[u8]) -> bool {
    match kind.kind() {
        "array_type" => true,
        "reference_type" => kind
            .child_by_field_name("type")
            .is_some_and(|inner| rust_type_is_collection(inner, bytes)),
        _ => text(kind, bytes)
            .split(|c: char| !(c.is_alphanumeric() || c == '_'))
            .any(|word| RUST_COLLECTION_TYPES.contains(&word)),
    }
}

/// The first line of a statement, with its spaces evened out.
fn first_line(node: Node, bytes: &[u8]) -> String {
    let line = text(node, bytes).lines().next().unwrap_or("");
    truncate(&line.split_whitespace().collect::<Vec<_>>().join(" "), 200)
}

// ---------------------------------------------------------------------------
// Uses
// ---------------------------------------------------------------------------

/// The names one function declares in its own body.
#[derive(Default)]
struct Scope<'a> {
    declared: HashSet<&'a str>,
    /// Python's `global name`: the name means the module's own.
    globals: HashSet<&'a str>,
}

struct Uses<'a> {
    lang: Lang,
    bytes: &'a [u8],
    /// Data defined at the top level of this file.
    own: HashSet<&'a str>,
    imported: HashSet<&'a str>,
    classes: HashSet<&'a str>,
    /// Function node id -> what it declares. Filled when first needed.
    scopes: HashMap<usize, Scope<'a>>,
    found: Vec<RawUse>,
}

impl<'a> Uses<'a> {
    /// Visits every node of the tree. Go needs this: any name may be data
    /// from another file of the same folder.
    fn walk(&mut self, root: Node<'a>) {
        let mut cursor = root.walk();
        // The nodes around `cursor.node()`, outermost first. Asking a node
        // for its parent searches from the root each time, so the walk
        // keeps them instead.
        let mut ancestors: Vec<Node<'a>> = Vec::new();
        'nodes: loop {
            let node = cursor.node();
            self.visit(node, &ancestors);
            if cursor.goto_first_child() {
                ancestors.push(node);
                continue;
            }
            loop {
                if cursor.goto_next_sibling() {
                    continue 'nodes;
                }
                if !cursor.goto_parent() {
                    break 'nodes;
                }
                ancestors.pop();
            }
        }
    }

    /// Visits only the places where a name we look for is written. Much
    /// faster than `walk` for the languages where we know these names
    /// before we start: the file's own data, its imports and its classes.
    fn find_words(&mut self, root: Node<'a>) {
        let bytes = self.bytes;
        let mut names: HashSet<&str> = HashSet::new();
        names.extend(self.own.iter().copied());
        names.extend(self.imported.iter().copied());
        names.extend(self.classes.iter().copied());
        if names.is_empty() {
            return;
        }
        // A quick test that turns most words down before a hash lookup.
        let mut first_bytes = [false; 256];
        let mut lengths: u128 = 0;
        for name in &names {
            first_bytes[name.as_bytes()[0] as usize] = true;
            if name.len() < 128 {
                lengths |= 1 << name.len();
            }
        }
        let in_word = |byte: u8| byte.is_ascii_alphanumeric() || byte == b'_' || byte >= 0x80;
        let mut ancestors: Vec<Node<'a>> = Vec::new();
        let mut at = 0;
        while at < bytes.len() {
            if !in_word(bytes[at]) {
                at += 1;
                continue;
            }
            let start = at;
            while at < bytes.len() && in_word(bytes[at]) {
                at += 1;
            }
            let length = at - start;
            if !first_bytes[bytes[start] as usize] || length >= 128 || lengths & (1 << length) == 0
            {
                continue;
            }
            let Ok(word) = std::str::from_utf8(&bytes[start..at]) else {
                continue;
            };
            if !names.contains(word) {
                continue;
            }
            // Step down from the root to the smallest node at the word.
            ancestors.clear();
            let mut cursor = root.walk();
            while cursor.goto_first_child_for_byte(start).is_some() {
                if cursor.node().start_byte() > start {
                    break;
                }
                ancestors.push(cursor.node());
            }
            // The word may sit in a comment or a text: only a name counts.
            let Some(node) = ancestors.pop() else {
                continue;
            };
            if node.start_byte() != start || node.end_byte() != at {
                continue;
            }
            ancestors.insert(0, root);
            self.visit(node, &ancestors);
            // `module.NAME`, `Class.NAME`
            if let Some((&parent, outer)) = ancestors.split_last() {
                self.visit(parent, outer);
            }
        }
    }

    /// `ancestors` are the nodes around `node`, outermost first.
    fn visit(&mut self, node: Node<'a>, ancestors: &[Node<'a>]) {
        let kind = node.kind();
        let (name, qualifier) = if self.is_name_kind(kind) {
            let name = text(node, self.bytes);
            if !self.may_be_bare_data(name) || !self.bare_position(node, ancestors) {
                return;
            }
            (name, None)
        } else if let Some((qualifier, name)) = self.qualified(node, ancestors) {
            (name, Some(qualifier))
        } else {
            return;
        };

        // The use must sit in a function, and nothing in that function or
        // the ones around it may declare the name.
        let looked_up = qualifier.unwrap_or(name);
        let mut in_function = false;
        for &ancestor in ancestors.iter().rev() {
            if !self.is_function(ancestor) {
                continue;
            }
            in_function = true;
            let python = self.lang == Lang::Python;
            let scope = self.scope_of(ancestor);
            if python && scope.globals.contains(looked_up) {
                break;
            }
            if scope.declared.contains(looked_up) {
                return;
            }
        }
        if !in_function {
            return;
        }

        let in_macro = ancestors
            .last()
            .is_some_and(|parent| parent.kind() == "token_tree");
        let access = if in_macro {
            // Inside a Rust macro we see words, not code.
            DataAccess::Read
        } else {
            self.access(node, ancestors)
        };
        self.found.push(RawUse {
            found: DataUse {
                name: name.to_string(),
                qualifier: qualifier.map(str::to_string),
                access,
                line: line_of(node.start_position().row),
                in_def: None,
            },
            byte: node.start_byte(),
        });
    }

    fn is_name_kind(&self, kind: &str) -> bool {
        match self.lang {
            Lang::Script => matches!(kind, "identifier" | "shorthand_property_identifier"),
            _ => kind == "identifier",
        }
    }

    fn may_be_bare_data(&self, name: &str) -> bool {
        match self.lang {
            // Go shares top-level names between the files of a folder, so
            // any name may be data from a file next to this one.
            Lang::Go => !self.imported.contains(name),
            _ => self.own.contains(name) || self.imported.contains(name),
        }
    }

    /// Is this name a value written by itself, not the name of a field, a
    /// keyword argument, a path or a function being called?
    fn bare_position(&self, node: Node, ancestors: &[Node]) -> bool {
        let Some((&parent, outer)) = ancestors.split_last() else {
            return false;
        };
        let is_field = |field: &str| parent.child_by_field_name(field) == Some(node);
        match self.lang {
            Lang::Python => match parent.kind() {
                "attribute" => !is_field("attribute"),
                "keyword_argument" => !is_field("name"),
                "call" => !is_field("function"),
                "function_definition" | "class_definition" => !is_field("name"),
                "global_statement" | "nonlocal_statement" | "dotted_name" | "aliased_import" => {
                    false
                }
                _ => true,
            },
            Lang::Script => match parent.kind() {
                "call_expression" => !is_field("function"),
                _ => true,
            },
            Lang::Go => match parent.kind() {
                "call_expression" => !is_field("function"),
                // `Store{Name: v}`: the key of a struct is a field's name.
                "literal_element" => !outer.last().is_some_and(|keyed| {
                    keyed.kind() == "keyed_element" && keyed.named_child(0) == Some(parent)
                }),
                _ => true,
            },
            Lang::Rust => match parent.kind() {
                "call_expression" => !is_field("function"),
                "macro_invocation" => !is_field("macro"),
                "scoped_identifier" | "scoped_type_identifier" | "use_declaration" => false,
                "token_tree" => {
                    let before = node.prev_sibling().map(|n| n.kind());
                    let after = node.next_sibling();
                    let after_kind = after.map(|n| n.kind());
                    !matches!(before, Some("." | "::"))
                        && !matches!(after_kind, Some("::" | "!"))
                        && !after.is_some_and(|tree| {
                            tree.kind() == "token_tree" && text(tree, self.bytes).starts_with('(')
                        })
                }
                _ => true,
            },
        }
    }

    /// `module.NAME` or `Class.NAME`, where `module` is imported or
    /// `Class` is a class of this file: (qualifier, name).
    fn qualified(&self, node: Node<'a>, ancestors: &[Node]) -> Option<(&'a str, &'a str)> {
        let (object, property) = match (self.lang, node.kind()) {
            (Lang::Python, "attribute") => (
                node.child_by_field_name("object")?,
                node.child_by_field_name("attribute")?,
            ),
            (Lang::Script, "member_expression") => (
                node.child_by_field_name("object")?,
                node.child_by_field_name("property")?,
            ),
            (Lang::Go, "selector_expression") => (
                node.child_by_field_name("operand")?,
                node.child_by_field_name("field")?,
            ),
            _ => return None,
        };
        if object.kind() != "identifier" {
            return None;
        }
        let qualifier = text(object, self.bytes);
        let name = text(property, self.bytes);
        let known = self.imported.contains(qualifier)
            || (self.lang != Lang::Go && self.classes.contains(qualifier));
        if !known || (self.lang == Lang::Go && !name.starts_with(|c: char| c.is_uppercase())) {
            return None;
        }
        // `module.function()` calls code, it does not use data.
        let called = ancestors.last().is_some_and(|parent| {
            call_kind(self.lang) == parent.kind()
                && parent.child_by_field_name("function") == Some(node)
        });
        (!called).then_some((qualifier, name))
    }

    fn is_function(&self, node: Node) -> bool {
        function_kinds(self.lang).contains(&node.kind())
    }

    fn scope_of(&mut self, function: Node<'a>) -> &Scope<'a> {
        let lang = self.lang;
        let bytes = self.bytes;
        self.scopes
            .entry(function.id())
            .or_insert_with(|| declared_in(lang, function, bytes))
    }

    /// How the code uses the data at `start`: does it change it?
    fn access(&self, start: Node, ancestors: &[Node]) -> DataAccess {
        let lang = self.lang;
        let mut current = start;
        // `ancestors[..level]` are the nodes around `current`.
        let mut level = ancestors.len();
        // Did we step from the data to a part of it (`data[key]`,
        // `data.field`)?
        let mut part = false;
        while level > 0 {
            let parent = ancestors[level - 1];
            if see_through(lang, parent, current) {
                current = parent;
                level -= 1;
                continue;
            }
            match step(lang, parent, current) {
                Some(Step::Index) => {
                    part = true;
                    current = parent;
                    level -= 1;
                }
                Some(Step::Field(field)) => {
                    let field = text(field, self.bytes);
                    let call = level
                        .checked_sub(2)
                        .map(|outer| ancestors[outer])
                        .filter(|call| {
                            call.kind() == call_kind(lang)
                                && call.child_by_field_name("function") == Some(parent)
                        });
                    match call {
                        Some(call) if lang == Lang::Rust && RUST_PASS_THROUGH.contains(&field) => {
                            current = call;
                            level -= 2;
                        }
                        Some(_) if !part && changes(lang).contains(&field) => {
                            return DataAccess::Change;
                        }
                        Some(_) => return DataAccess::Read,
                        None => {
                            part = true;
                            current = parent;
                            level -= 1;
                        }
                    }
                }
                None => break,
            }
        }
        if is_assigned(lang, current, &ancestors[..level], part, self.bytes) {
            DataAccess::Write
        } else {
            DataAccess::Read
        }
    }
}

enum Step<'a> {
    /// `data[key]`
    Index,
    /// `data.field`, with the field's name node.
    Field(Node<'a>),
}

/// Is `parent` an index or a field of `current`?
fn step<'a>(lang: Lang, parent: Node<'a>, current: Node<'a>) -> Option<Step<'a>> {
    let field = |name: &str| parent.child_by_field_name(name);
    match (lang, parent.kind()) {
        (Lang::Python, "subscript") if field("value") == Some(current) => Some(Step::Index),
        (Lang::Python, "attribute") if field("object") == Some(current) => {
            field("attribute").map(Step::Field)
        }
        (Lang::Script, "subscript_expression") if field("object") == Some(current) => {
            Some(Step::Index)
        }
        (Lang::Script, "member_expression") if field("object") == Some(current) => {
            field("property").map(Step::Field)
        }
        (Lang::Go, "index_expression" | "slice_expression")
            if field("operand") == Some(current) =>
        {
            Some(Step::Index)
        }
        (Lang::Go, "selector_expression") if field("operand") == Some(current) => {
            field("field").map(Step::Field)
        }
        (Lang::Rust, "index_expression") if parent.named_child(0) == Some(current) => {
            Some(Step::Index)
        }
        (Lang::Rust, "field_expression") if field("value") == Some(current) => {
            field("field").map(Step::Field)
        }
        _ => None,
    }
}

/// Wrappers that do not change what a value is: `(data)`, `data!`,
/// `*data`, `data?`.
fn see_through(lang: Lang, parent: Node, current: Node) -> bool {
    match (lang, parent.kind()) {
        (_, "parenthesized_expression") => true,
        (Lang::Script, "non_null_expression" | "as_expression" | "satisfies_expression") => {
            parent.named_child(0) == Some(current)
        }
        (Lang::Rust, "try_expression") => true,
        (Lang::Rust, "unary_expression") => parent.child(0).is_some_and(|op| op.kind() == "*"),
        _ => false,
    }
}

/// Is `node` (the data or a part of it) the target of an assignment, a
/// `del` or `delete`, or `++`? `ancestors` are the nodes around it.
fn is_assigned(lang: Lang, node: Node, ancestors: &[Node], part: bool, bytes: &[u8]) -> bool {
    // Step out of the lists that hold several targets: `a, b = ...`.
    let mut target = node;
    let mut level = ancestors.len();
    while level > 0 {
        let groups = match lang {
            Lang::Python => matches!(
                ancestors[level - 1].kind(),
                "pattern_list" | "tuple_pattern" | "list_pattern" | "expression_list"
            ),
            Lang::Go => ancestors[level - 1].kind() == "expression_list",
            _ => false,
        };
        if !groups {
            break;
        }
        target = ancestors[level - 1];
        level -= 1;
    }
    let Some(&parent) = level.checked_sub(1).map(|at| &ancestors[at]) else {
        return false;
    };
    let left = parent.child_by_field_name("left") == Some(target);
    match (lang, parent.kind()) {
        (Lang::Python, "assignment" | "augmented_assignment" | "for_statement") => left,
        (Lang::Python, "delete_statement") => true,
        (Lang::Script, "assignment_expression" | "augmented_assignment_expression") => left,
        (Lang::Script, "update_expression") => true,
        (Lang::Script, "unary_expression") => {
            part && parent
                .child_by_field_name("operator")
                .is_some_and(|op| text(op, bytes) == "delete")
        }
        (Lang::Go, "assignment_statement") => left,
        (Lang::Go, "inc_statement" | "dec_statement") => true,
        // `delete(data, key)`, `clear(data)`, `copy(data, other)`
        (Lang::Go, "argument_list") => {
            parent.named_child(0) == Some(target)
                && level >= 2
                && ancestors[level - 2]
                    .child_by_field_name("function")
                    .is_some_and(|function| {
                        function.kind() == "identifier"
                            && matches!(text(function, bytes), "delete" | "clear" | "copy")
                    })
        }
        (Lang::Rust, "assignment_expression" | "compound_assignment_expr") => left,
        _ => false,
    }
}

fn call_kind(lang: Lang) -> &'static str {
    match lang {
        Lang::Python => "call",
        _ => "call_expression",
    }
}

fn changes(lang: Lang) -> &'static [&'static str] {
    match lang {
        Lang::Python => PYTHON_CHANGES,
        Lang::Script => SCRIPT_CHANGES,
        Lang::Go => GO_CHANGES,
        Lang::Rust => RUST_CHANGES,
    }
}

fn function_kinds(lang: Lang) -> &'static [&'static str] {
    match lang {
        Lang::Python => &["function_definition", "lambda"],
        Lang::Script => &[
            "function_declaration",
            "generator_function_declaration",
            "function_expression",
            "function",
            "generator_function",
            "arrow_function",
            "method_definition",
        ],
        Lang::Go => &["function_declaration", "method_declaration", "func_literal"],
        Lang::Rust => &["function_item", "closure_expression"],
    }
}

/// Every name a function declares in its own body (not in the functions
/// inside it), its parameters included. Patterns give all the names in
/// them, a few too many at times: a name too many only drops a use.
fn declared_in<'a>(lang: Lang, function: Node<'a>, bytes: &'a [u8]) -> Scope<'a> {
    let mut scope = Scope::default();
    // An arrow function's single parameter, and the own name of a named
    // function expression.
    for field in ["parameter", "name"] {
        if let Some(name) = function.child_by_field_name(field) {
            if lang == Lang::Script && name.kind() == "identifier" {
                scope.declared.insert(text(name, bytes));
            }
        }
    }
    let mut stack: Vec<Node> = Vec::new();
    let mut cursor = function.walk();
    stack.extend(function.named_children(&mut cursor));
    while let Some(node) = stack.pop() {
        if function_kinds(lang).contains(&node.kind()) {
            // A function declared inside declares its own name here.
            if matches!(
                node.kind(),
                "function_definition"
                    | "function_declaration"
                    | "generator_function_declaration"
                    | "function_item"
            ) {
                if let Some(name) = node.child_by_field_name("name") {
                    scope.declared.insert(text(name, bytes));
                }
            }
            continue;
        }
        declaration(lang, node, bytes, &mut scope);
        let mut cursor = node.walk();
        stack.extend(node.named_children(&mut cursor));
    }
    scope
}

/// Adds the names that one syntax node declares, if it declares any.
fn declaration<'a>(lang: Lang, node: Node<'a>, bytes: &'a [u8], scope: &mut Scope<'a>) {
    let field = |name: &str| node.child_by_field_name(name);
    let names = &mut scope.declared;
    match (lang, node.kind()) {
        (Lang::Python, "parameters" | "lambda_parameters") => python_parameters(node, bytes, names),
        (
            Lang::Python,
            "assignment" | "augmented_assignment" | "for_statement" | "for_in_clause",
        ) => {
            if let Some(left) = field("left") {
                python_targets(left, bytes, names);
            }
        }
        (Lang::Python, "as_pattern") => {
            if let Some(alias) = field("alias") {
                python_targets(alias, bytes, names);
            }
        }
        (Lang::Python, "named_expression") => {
            if let Some(name) = field("name") {
                names.insert(text(name, bytes));
            }
        }
        (Lang::Python, "class_definition") => {
            if let Some(name) = field("name") {
                names.insert(text(name, bytes));
            }
        }
        (Lang::Python, "import_statement" | "import_from_statement") => {
            let module = field("module_name");
            all_names(node, bytes, names, |n| Some(n) != module);
        }
        (Lang::Python, "nonlocal_statement" | "case_pattern") => {
            all_names(node, bytes, names, |_| true);
        }
        (Lang::Python, "global_statement") => {
            all_names(node, bytes, &mut scope.globals, |_| true);
        }
        (Lang::Script, "formal_parameters") => all_names(node, bytes, names, |_| true),
        (Lang::Script, "variable_declarator") => {
            if let Some(name) = field("name") {
                all_names(name, bytes, names, |_| true);
            }
        }
        (Lang::Script, "catch_clause") => {
            if let Some(parameter) = field("parameter") {
                all_names(parameter, bytes, names, |_| true);
            }
        }
        (Lang::Script, "for_in_statement") => {
            if let Some(left) = field("left") {
                all_names(left, bytes, names, |_| true);
            }
        }
        (Lang::Script, "class_declaration" | "abstract_class_declaration") => {
            if let Some(name) = field("name") {
                names.insert(text(name, bytes));
            }
        }
        (
            Lang::Go,
            "parameter_declaration" | "variadic_parameter_declaration" | "var_spec" | "const_spec",
        ) => {
            let mut cursor = node.walk();
            for name in node.children_by_field_name("name", &mut cursor) {
                names.insert(text(name, bytes));
            }
        }
        (Lang::Go, "short_var_declaration" | "range_clause" | "receive_statement") => {
            if let Some(left) = field("left") {
                all_names(left, bytes, names, |_| true);
            }
        }
        (Lang::Go, "type_switch_statement") => {
            if let Some(alias) = field("alias") {
                all_names(alias, bytes, names, |_| true);
            }
        }
        (Lang::Rust, "parameter") => {
            if let Some(pattern) = field("pattern") {
                all_names(pattern, bytes, names, |_| true);
            }
        }
        (Lang::Rust, "closure_parameters") => all_names(node, bytes, names, |_| true),
        (Lang::Rust, "let_declaration" | "let_condition" | "for_expression" | "match_arm") => {
            if let Some(pattern) = field("pattern") {
                all_names(pattern, bytes, names, |_| true);
            }
        }
        (Lang::Rust, "static_item" | "const_item") => {
            if let Some(name) = field("name") {
                names.insert(text(name, bytes));
            }
        }
        _ => {}
    }
}

/// Every identifier inside `node` (itself included), skipping the parts
/// `keep` turns down.
fn all_names<'a>(
    node: Node<'a>,
    bytes: &'a [u8],
    names: &mut HashSet<&'a str>,
    keep: impl Fn(Node<'a>) -> bool,
) {
    let mut stack = vec![node];
    while let Some(node) = stack.pop() {
        if !keep(node) {
            continue;
        }
        if matches!(
            node.kind(),
            "identifier" | "shorthand_property_identifier_pattern"
        ) {
            names.insert(text(node, bytes));
        }
        let mut cursor = node.walk();
        stack.extend(node.named_children(&mut cursor));
    }
}

/// The names of Python parameters, without their types and defaults.
fn python_parameters<'a>(node: Node<'a>, bytes: &'a [u8], names: &mut HashSet<&'a str>) {
    let mut cursor = node.walk();
    for parameter in node.named_children(&mut cursor) {
        python_parameter(parameter, bytes, names);
    }
}

fn python_parameter<'a>(node: Node<'a>, bytes: &'a [u8], names: &mut HashSet<&'a str>) {
    match node.kind() {
        "identifier" => {
            names.insert(text(node, bytes));
        }
        "default_parameter" | "typed_default_parameter" => {
            if let Some(name) = node.child_by_field_name("name") {
                python_parameter(name, bytes, names);
            }
        }
        "typed_parameter" | "list_splat_pattern" | "dictionary_splat_pattern" | "tuple_pattern" => {
            let mut cursor = node.walk();
            for child in node.named_children(&mut cursor) {
                if child.kind() != "type" {
                    python_parameter(child, bytes, names);
                }
            }
        }
        _ => {}
    }
}

/// The names an assignment's left side binds: `a`, `a, (b, c)`, `*rest`.
/// `data[key] = v` and `obj.field = v` bind no name.
fn python_targets<'a>(node: Node<'a>, bytes: &'a [u8], names: &mut HashSet<&'a str>) {
    match node.kind() {
        "identifier" => {
            names.insert(text(node, bytes));
        }
        "pattern_list"
        | "tuple_pattern"
        | "list_pattern"
        | "tuple"
        | "list"
        | "expression_list"
        | "parenthesized_expression"
        | "list_splat_pattern"
        | "as_pattern_target" => {
            let mut cursor = node.walk();
            for child in node.named_children(&mut cursor) {
                python_targets(child, bytes, names);
            }
        }
        _ => {}
    }
}
