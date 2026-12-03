//! The commands of a Go tool made with cobra:
//! `var scanCmd = &cobra.Command{Use: "scan [path]", RunE: runScan}` and
//! `rootCmd.AddCommand(scanCmd)`.
//!
//! A file only records its own part: each command literal, the names
//! other files can use for it, and who is added to whom. A command of
//! `add.go` is often added to `rootCmd` of `root.go`, so the commands are
//! put together for the whole package later, in `commands/cobra.rs`.

use std::collections::{BTreeMap, HashMap, HashSet};

use tree_sitter::Node;

use super::super::{line_of, text};
use super::{contains, descendants, RawHandler};
use crate::model::{CobraAdd, CobraRef};

/// One `cobra.Command{..}` of the file.
struct Literal<'a> {
    node: Node<'a>,
    /// The name from `Use`, or `None` when it is not plain text.
    word: Option<String>,
    run: Option<Node<'a>>,
}

/// A literal as the file records it, before its handler is tied to a
/// definition.
pub(crate) struct RawLiteral {
    pub names: Vec<String>,
    pub word: Option<String>,
    pub line: u32,
    pub handler: Option<RawHandler>,
}

pub(crate) struct RawCobra {
    pub literals: Vec<RawLiteral>,
    pub adds: Vec<CobraAdd>,
    pub runs: bool,
}

pub(crate) fn find(root: Node, bytes: &[u8]) -> Option<RawCobra> {
    if !contains(bytes, "cobra") {
        return None;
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
    let runs = contains(bytes, "Execute(");
    if literals.is_empty() && !contains(bytes, "AddCommand") && !runs {
        return None;
    }
    let number: HashMap<usize, usize> = literals
        .keys()
        .enumerate()
        .map(|(number, &at)| (at, number))
        .collect();

    // Names and functions that stand for a literal: `scanCmd` for
    // `scanCmd := &cobra.Command{..}`, `newScanCmd` for a function that
    // gives back one. A name belongs to the function it is declared in
    // (`cmd` is often used in each of several functions); those at the
    // top of the file can be used by the other files of the package too.
    let mut names: HashMap<(Option<usize>, &str), usize> = HashMap::new();
    let mut ambiguous: HashSet<(Option<usize>, &str)> = HashSet::new();
    let mut top_functions: HashMap<&str, usize> = HashMap::new();
    let mut package_names: BTreeMap<usize, Vec<String>> = BTreeMap::new();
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
                    let scope = scope_of(*node);
                    if names
                        .insert((scope, name), at)
                        .is_some_and(|before| before != at)
                    {
                        ambiguous.insert((scope, name));
                    }
                    if node.kind() == "var_spec" && scope.is_none() {
                        package_names.entry(at).or_default().push(name.to_string());
                    }
                }
            }
            "function_declaration" => {
                if let Some(name) = node.child_by_field_name("name") {
                    top_functions.insert(text(name, bytes), name.start_byte());
                }
            }
            _ => {}
        }
    }
    for key in &ambiguous {
        names.remove(key);
    }
    // The literal a name stands for where `node` uses it: the name of the
    // innermost function around it first, then of the file.
    let named = |node: Node| -> Option<Result<usize, ()>> {
        let name = text(node, bytes);
        let mut scope = enclosing_scope(node);
        loop {
            let key = (scope.map(|s| s.start_byte()), name);
            if let Some(&at) = names.get(&key) {
                return Some(Ok(at));
            }
            if ambiguous.contains(&key) {
                return Some(Err(()));
            }
            scope = enclosing_scope(scope?);
        }
    };
    // Functions that give back one literal: the only one written in them,
    // or the one every `return` names.
    let mut functions: HashMap<&str, usize> = HashMap::new();
    for node in all.iter().filter(|n| n.kind() == "function_declaration") {
        let Some(name) = node.child_by_field_name("name") else {
            continue;
        };
        let inside: Vec<usize> = literals
            .keys()
            .copied()
            .filter(|&at| node.start_byte() <= at && at < node.end_byte())
            .collect();
        let given = match inside.as_slice() {
            [] => None,
            [only] => Some(*only),
            _ => {
                let returned: HashSet<Option<usize>> = all
                    .iter()
                    .filter(|r| {
                        r.kind() == "return_statement"
                            && enclosing_scope(**r).map(|s| s.start_byte())
                                == Some(node.start_byte())
                    })
                    .map(|r| {
                        let value = r.named_child(0)?;
                        let value = match value.kind() {
                            "expression_list" => value.named_child(0)?,
                            _ => value,
                        };
                        match value.kind() {
                            "identifier" => named(value)?.ok(),
                            _ => literal_of(value, &literals),
                        }
                    })
                    .collect();
                match returned.into_iter().collect::<Vec<_>>().as_slice() {
                    [Some(only)] => Some(*only),
                    _ => None,
                }
            }
        };
        if let Some(at) = given {
            functions.insert(text(name, bytes), at);
            package_names
                .entry(at)
                .or_default()
                .push(text(name, bytes).to_string());
        }
    }
    // What an argument of `AddCommand`, or the command in front of it, is.
    let reference = |node: Node| -> Option<CobraRef> {
        let here = |at: usize| CobraRef::Here(number[&at]);
        match node.kind() {
            "identifier" => Some(match named(node) {
                Some(Ok(at)) => here(at),
                Some(Err(())) => CobraRef::Unknown,
                None => CobraRef::Name(text(node, bytes).to_string()),
            }),
            "call_expression" => {
                let function = node.child_by_field_name("function")?;
                match function.kind() {
                    "identifier" => {
                        let name = text(function, bytes);
                        Some(match functions.get(name) {
                            Some(&at) => here(at),
                            None => CobraRef::Name(name.to_string()),
                        })
                    }
                    "selector_expression" => {
                        let operand = function.child_by_field_name("operand")?;
                        let field = function.child_by_field_name("field")?;
                        (operand.kind() == "identifier").then(|| CobraRef::Qualified {
                            qualifier: text(operand, bytes).to_string(),
                            name: text(field, bytes).to_string(),
                        })
                    }
                    _ => None,
                }
            }
            _ => literal_of(node, &literals).map(here),
        }
    };

    // Who is added to whom: `parent.AddCommand(child, ..)` or
    // `cmdutil.AddGroup(parent, title, child, ..)`.
    let mut adds = Vec::new();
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
        let Some(arguments) = call.child_by_field_name("arguments") else {
            continue;
        };
        let mut cursor = arguments.walk();
        let args: Vec<Node> = arguments.named_children(&mut cursor).collect();
        let (parent, children) = match text(field, bytes) {
            "AddCommand" => (
                function
                    .child_by_field_name("operand")
                    .and_then(&reference)
                    .filter(|parent| *parent != CobraRef::Unknown),
                args.as_slice(),
            ),
            "AddGroup" if args.len() >= 3 => {
                let Some(parent) = reference(args[0]).filter(|parent| *parent != CobraRef::Unknown)
                else {
                    continue;
                };
                (Some(parent), &args[2..])
            }
            _ => continue,
        };
        for &argument in children {
            if let Some(child) = reference(argument) {
                adds.push(CobraAdd {
                    parent: parent.clone(),
                    child,
                });
            }
        }
    }

    let literals = literals
        .into_iter()
        .map(|(at, literal)| RawLiteral {
            names: package_names.remove(&at).unwrap_or_default(),
            word: literal.word,
            line: line_of(literal.node.start_position().row),
            handler: literal
                .run
                .and_then(|run| handler(run, bytes, &top_functions)),
        })
        .collect();
    Some(RawCobra {
        literals,
        adds,
        runs,
    })
}

/// The innermost function around `node`, if any.
fn enclosing_scope(node: Node) -> Option<Node> {
    let mut current = node.parent();
    while let Some(parent) = current {
        if matches!(
            parent.kind(),
            "function_declaration" | "method_declaration" | "func_literal"
        ) {
            return Some(parent);
        }
        current = parent.parent();
    }
    None
}

/// Where a name declared at `node` belongs: the start of the innermost
/// function around it, or `None` for the top of the file.
fn scope_of(node: Node) -> Option<usize> {
    enclosing_scope(node).map(|scope| scope.start_byte())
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
