//! The commands of a Go tool made with cobra:
//! `var scanCmd = &cobra.Command{Use: "scan [path]", RunE: runScan}` and
//! `rootCmd.AddCommand(scanCmd)`.
//!
//! Only what one file shows is read. A command added to a command of
//! another file (`rootCmd` in `root.go`) cannot be named from here, so it
//! is left out and counted.

use std::collections::{BTreeMap, HashMap, HashSet};

use tree_sitter::Node;

use super::super::{line_of, text};
use super::{contains, descendants, Found, RawCommand, RawHandler};

/// One `cobra.Command{..}` of the file.
struct Literal<'a> {
    node: Node<'a>,
    /// The name from `Use`, or `None` when it is not plain text.
    word: Option<String>,
    run: Option<Node<'a>>,
}

pub(super) fn find(root: Node, bytes: &[u8]) -> Found {
    if !contains(bytes, "cobra") {
        return Found::default();
    }
    let all = descendants(root);
    let mut literals: BTreeMap<usize, Literal> = BTreeMap::new();
    for node in &all {
        if node.kind() != "composite_literal" {
            continue;
        }
        let Some(kind) = node.child_by_field_name("type") else {
            continue;
        };
        let kind: String = text(kind, bytes).split_whitespace().collect();
        if kind != "cobra.Command" {
            continue;
        }
        let Some(body) = node.child_by_field_name("body") else {
            continue;
        };
        let fields = fields(body, bytes);
        literals.insert(
            node.start_byte(),
            Literal {
                node: *node,
                word: fields
                    .get("Use")
                    .and_then(|value| go_literal(*value, bytes))
                    .and_then(|spec| spec.split_whitespace().next().map(str::to_string)),
                run: fields.get("RunE").or(fields.get("Run")).copied(),
            },
        );
    }
    if literals.is_empty() {
        return Found::default();
    }

    // Names and functions that stand for a literal: `scanCmd` for
    // `scanCmd := &cobra.Command{..}`, `newScanCmd` for a function that
    // gives back one.
    let mut names: HashMap<&str, usize> = HashMap::new();
    let mut ambiguous: HashSet<&str> = HashSet::new();
    let mut functions: HashMap<&str, usize> = HashMap::new();
    let mut top_functions: HashMap<&str, usize> = HashMap::new();
    for node in &all {
        match node.kind() {
            "var_spec" | "short_var_declaration" | "assignment_statement" => {
                let (left, right) = match node.kind() {
                    "var_spec" => (
                        node.child_by_field_name("name"),
                        node.child_by_field_name("value"),
                    ),
                    _ => (
                        node.child_by_field_name("left"),
                        node.child_by_field_name("right"),
                    ),
                };
                let (Some(left), Some(right)) = (left, right) else {
                    continue;
                };
                let left = if left.kind() == "expression_list" {
                    match left.named_child(0) {
                        Some(first) if left.named_child_count() == 1 => first,
                        _ => continue,
                    }
                } else {
                    left
                };
                if let Some(at) = literal_of(right, &literals) {
                    let name = text(left, bytes);
                    if names.insert(name, at).is_some_and(|before| before != at) {
                        ambiguous.insert(name);
                    }
                }
            }
            "function_declaration" => {
                let Some(name) = node.child_by_field_name("name") else {
                    continue;
                };
                top_functions.insert(text(name, bytes), name.start_byte());
                let inside: Vec<usize> = literals
                    .keys()
                    .copied()
                    .filter(|&at| node.start_byte() <= at && at < node.end_byte())
                    .collect();
                if let [only] = inside.as_slice() {
                    functions.insert(text(name, bytes), *only);
                }
            }
            _ => {}
        }
    }
    for name in &ambiguous {
        names.remove(name);
    }
    // What an argument of `AddCommand` is.
    let literal_for = |node: Node| -> Option<usize> {
        match node.kind() {
            "identifier" => names.get(text(node, bytes)).copied(),
            "call_expression" => {
                let function = node.child_by_field_name("function")?;
                (function.kind() == "identifier")
                    .then(|| functions.get(text(function, bytes)).copied())
                    .flatten()
            }
            _ => literal_of(node, &literals),
        }
    };

    // Who is added to whom: `parent.AddCommand(child, ..)`.
    let mut parent: HashMap<usize, Option<usize>> = HashMap::new();
    let mut added_somewhere = HashSet::new();
    for call in all.iter().filter(|node| node.kind() == "call_expression") {
        let Some(function) = call
            .child_by_field_name("function")
            .filter(|f| f.kind() == "selector_expression")
        else {
            continue;
        };
        let Some(field) = function.child_by_field_name("field") else {
            continue;
        };
        if text(field, bytes) != "AddCommand" {
            continue;
        }
        let owner = function
            .child_by_field_name("operand")
            .and_then(&literal_for);
        let Some(arguments) = call.child_by_field_name("arguments") else {
            continue;
        };
        let mut cursor = arguments.walk();
        for argument in arguments.named_children(&mut cursor) {
            if let Some(child) = literal_for(argument) {
                added_somewhere.insert(child);
                // A second parent for the same command: unknown.
                let entry = parent.entry(child).or_insert(owner);
                if *entry != owner {
                    *entry = None;
                }
            }
        }
    }

    // The program: the one command that is added to no other one and has
    // commands. With none or several, no name can be read.
    let has_children: HashSet<usize> = parent.values().flatten().copied().collect();
    let roots: Vec<usize> = literals
        .keys()
        .copied()
        .filter(|at| !added_somewhere.contains(at) && has_children.contains(at))
        .collect();
    let root = match roots.as_slice() {
        [only] => Some(*only),
        _ => None,
    };

    let typed = |at: usize| -> Option<String> {
        let mut words = Vec::new();
        let mut current = at;
        for _ in 0..8 {
            if Some(current) == root {
                words.reverse();
                return Some(words.join(" "));
            }
            words.push(literals.get(&current)?.word.clone()?);
            current = (*parent.get(&current)?)?;
        }
        None
    };
    let runs = contains(bytes, "Execute(");
    let mut found = Found::default();
    for (&at, literal) in &literals {
        if Some(at) == root || has_children.contains(&at) {
            continue;
        }
        // A command that nothing in this file adds and that this file runs
        // (`rootCmd.Execute()`) is the program itself, with no commands.
        if !added_somewhere.contains(&at) && runs {
            continue;
        }
        let handler = literal
            .run
            .and_then(|run| handler(run, bytes, &top_functions));
        match (typed(at), handler) {
            (Some(name), Some(handler)) => found.commands.push(RawCommand {
                name,
                line: line_of(literal.node.start_position().row),
                handler,
            }),
            _ => found.left_out += 1,
        }
    }
    found
}

/// The `Key: value` fields of a literal's body.
fn fields<'a>(body: Node<'a>, bytes: &[u8]) -> HashMap<String, Node<'a>> {
    let mut found = HashMap::new();
    let mut cursor = body.walk();
    for element in body.named_children(&mut cursor) {
        if element.kind() != "keyed_element" {
            continue;
        }
        let mut inner = element.walk();
        let parts: Vec<Node> = element.named_children(&mut inner).collect();
        let [key, value] = parts.as_slice() else {
            continue;
        };
        let unwrap = |node: Node<'a>| {
            if node.kind() == "literal_element" {
                node.named_child(0).unwrap_or(node)
            } else {
                node
            }
        };
        found.insert(text(unwrap(*key), bytes).to_string(), unwrap(*value));
    }
    found
}

/// The text of a plain Go string: `"scan [path]"` or a raw string.
fn go_literal(node: Node, bytes: &[u8]) -> Option<String> {
    let all = text(node, bytes);
    match node.kind() {
        "interpreted_string_literal" => {
            let inner = all.get(1..all.len().checked_sub(1)?)?;
            (!inner.contains('\\')).then(|| inner.to_string())
        }
        "raw_string_literal" => Some(all.get(1..all.len().checked_sub(1)?)?.to_string()),
        _ => None,
    }
}

/// The literal an expression is: `&cobra.Command{..}` or
/// `cobra.Command{..}`.
fn literal_of(node: Node, literals: &BTreeMap<usize, Literal>) -> Option<usize> {
    let node = match node.kind() {
        "expression_list" if node.named_child_count() == 1 => node.named_child(0)?,
        _ => node,
    };
    let node = match node.kind() {
        "unary_expression" => node.child_by_field_name("operand")?,
        _ => node,
    };
    literals
        .contains_key(&node.start_byte())
        .then_some(node.start_byte())
}

/// The code `Run` or `RunE` names.
fn handler(value: Node, bytes: &[u8], functions: &HashMap<&str, usize>) -> Option<RawHandler> {
    match value.kind() {
        "func_literal" => {
            let body = value.child_by_field_name("body").unwrap_or(value);
            Some(RawHandler::Inline {
                byte: value.start_byte(),
                first: line_of(body.start_position().row),
                last: line_of(body.end_position().row),
            })
        }
        "identifier" => {
            let name = text(value, bytes);
            Some(match functions.get(name) {
                Some(&byte) => RawHandler::At(byte),
                None => RawHandler::Named {
                    name: name.to_string(),
                    qualifier: None,
                    line: line_of(value.start_position().row),
                    byte: value.start_byte(),
                },
            })
        }
        "selector_expression" => {
            let operand = value.child_by_field_name("operand")?;
            let field = value.child_by_field_name("field")?;
            Some(RawHandler::Named {
                name: text(field, bytes).to_string(),
                qualifier: Some(text(operand, bytes).to_string()),
                line: line_of(value.start_position().row),
                byte: value.start_byte(),
            })
        }
        _ => None,
    }
}
