//! The commands of a TypeScript or JavaScript tool.
//!
//! - commander: `program.command("scan <path>").action(scan)`, and
//!   `const remote = program.command("remote")` with
//!   `remote.command("add").action(..)` for `remote add`.
//! - yargs: `.command("scan <path>", "..", builder, handler)` and
//!   `.command({ command: "scan", handler })`. Commands given in a
//!   builder are commands of that command.

use std::collections::{BTreeMap, HashMap, HashSet};

use tree_sitter::Node;

use super::super::{line_of, text};
use super::{contains, descendants, join_words, Found, RawCommand, RawHandler};

pub(super) fn find(root: Node, bytes: &[u8]) -> Found {
    let commander = contains(bytes, "commander");
    let yargs = contains(bytes, "yargs");
    if !commander && !yargs {
        return Found::default();
    }
    let all = descendants(root);
    let file = Script::read(&all, bytes);
    let mut found = Found::default();
    if commander {
        file.commander(&all, &mut found);
    }
    if yargs {
        file.yargs(&all, &mut found);
    }
    found
}

/// A commander `.command(..)` call, the command it sits under (`None` for
/// the program, `Some(None)` when unknown) and its name.
type Made<'a> = (Node<'a>, Option<Option<usize>>, Option<String>);

/// What a name in the file stands for, as far as commander goes.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Object {
    /// The program: `new Command()`, or `program` from commander.
    Program,
    /// A command, by the byte of its `.command(..)` call.
    Command(usize),
    Unknown,
}

struct Script<'a> {
    bytes: &'a [u8],
    /// `const name = value` and `name = value`, in file order: (name,
    /// value, byte).
    assignments: Vec<(&'a str, Node<'a>, usize)>,
    /// Functions at the top of the file, by name: the byte of the name.
    functions: HashMap<&'a str, usize>,
    /// Names brought in from commander: `program`, `Command`.
    from_commander: HashSet<&'a str>,
}

/// The text of a plain string: `"scan"` gives `scan`. A template with a
/// value in it, or anything else, gives `None`.
fn literal(node: Node, bytes: &[u8]) -> Option<String> {
    match node.kind() {
        "string" => {
            let all = text(node, bytes);
            let inner = all.get(1..all.len().checked_sub(1)?)?;
            (!inner.contains('\\')).then(|| inner.to_string())
        }
        "template_string" => {
            let mut cursor = node.walk();
            if node
                .named_children(&mut cursor)
                .any(|part| part.kind() == "template_substitution")
            {
                return None;
            }
            let all = text(node, bytes);
            Some(all.get(1..all.len().checked_sub(1)?)?.to_string())
        }
        _ => None,
    }
}

/// The name a command string gives: `scan <path> [more]` gives `scan`.
/// `None` for the default command (`$0`, `*`) and for an empty one.
fn command_word(spec: &str) -> Option<String> {
    let word = spec.split_whitespace().next()?;
    if word == "$0" || word == "*" || word.starts_with(['<', '[']) {
        return None;
    }
    Some(word.to_string())
}

fn arguments<'a>(call: Node<'a>) -> Vec<Node<'a>> {
    let Some(arguments) = call.child_by_field_name("arguments") else {
        return Vec::new();
    };
    let mut cursor = arguments.walk();
    arguments
        .named_children(&mut cursor)
        .filter(|argument| argument.kind() != "comment")
        .collect()
}

/// `object.method(..)`: (object, method).
fn method<'a>(call: Node<'a>, bytes: &'a [u8]) -> Option<(Node<'a>, &'a str)> {
    let function = call.child_by_field_name("function")?;
    if function.kind() != "member_expression" {
        return None;
    }
    let object = function.child_by_field_name("object")?;
    let property = function.child_by_field_name("property")?;
    Some((object, text(property, bytes)))
}

/// The value of `key: value` in an object literal.
fn property<'a>(object: Node<'a>, key: &str, bytes: &[u8]) -> Option<Node<'a>> {
    let mut cursor = object.walk();
    let pairs: Vec<Node> = object.named_children(&mut cursor).collect();
    for pair in pairs {
        match pair.kind() {
            "pair" => {
                let name = pair.child_by_field_name("key")?;
                let name_text = text(name, bytes).trim_matches(['"', '\'']);
                if name_text == key {
                    return pair.child_by_field_name("value");
                }
            }
            // `{ handler }`
            "shorthand_property_identifier" if text(pair, bytes) == key => return Some(pair),
            _ => {}
        }
    }
    None
}

impl<'a> Script<'a> {
    fn read(all: &[Node<'a>], bytes: &'a [u8]) -> Script<'a> {
        let mut file = Script {
            bytes,
            assignments: Vec::new(),
            functions: HashMap::new(),
            from_commander: HashSet::new(),
        };
        for node in all {
            match node.kind() {
                "variable_declarator" => {
                    let (Some(name), Some(value)) = (
                        node.child_by_field_name("name"),
                        node.child_by_field_name("value"),
                    ) else {
                        continue;
                    };
                    if name.kind() != "identifier" {
                        continue;
                    }
                    file.assignments
                        .push((text(name, bytes), value, node.start_byte()));
                    if at_top(*node)
                        && matches!(value.kind(), "arrow_function" | "function_expression")
                    {
                        file.functions
                            .entry(text(name, bytes))
                            .or_insert(name.start_byte());
                    }
                }
                "assignment_expression" => {
                    if let (Some(left), Some(right)) = (
                        node.child_by_field_name("left"),
                        node.child_by_field_name("right"),
                    ) {
                        if left.kind() == "identifier" {
                            file.assignments
                                .push((text(left, bytes), right, node.start_byte()));
                        }
                    }
                }
                "function_declaration" if at_top(*node) => {
                    if let Some(name) = node.child_by_field_name("name") {
                        file.functions
                            .entry(text(name, bytes))
                            .or_insert(name.start_byte());
                    }
                }
                "import_statement" => {
                    let from_commander = node.child_by_field_name("source").is_some_and(|source| {
                        literal(source, bytes).as_deref() == Some("commander")
                    });
                    if from_commander {
                        for part in descendants(*node) {
                            if part.kind() == "import_specifier" {
                                let local = part
                                    .child_by_field_name("alias")
                                    .or_else(|| part.child_by_field_name("name"));
                                if let Some(local) = local {
                                    file.from_commander.insert(text(local, bytes));
                                }
                            }
                        }
                    }
                }
                _ => {}
            }
        }
        file
    }

    fn value_of(&self, name: &str, before: usize) -> Option<Node<'a>> {
        self.assignments
            .iter()
            .rev()
            .find(|(assigned, _, byte)| *assigned == name && *byte < before)
            .map(|(_, value, _)| *value)
    }

    /// What `node` is, following names and chains of calls.
    fn object(&self, node: Node<'a>, depth: usize) -> Object {
        if depth > 32 {
            return Object::Unknown;
        }
        match node.kind() {
            "identifier" => {
                let name = text(node, self.bytes);
                match self.value_of(name, node.start_byte()) {
                    Some(value) => self.object(value, depth + 1),
                    None if name == "program" && self.from_commander.contains(name) => {
                        Object::Program
                    }
                    None => Object::Unknown,
                }
            }
            "new_expression" => {
                let constructor = node
                    .child_by_field_name("constructor")
                    .map(|c| text(c, self.bytes))
                    .unwrap_or("");
                if (constructor == "Command" && self.from_commander.contains("Command"))
                    || constructor == "commander.Command"
                {
                    Object::Program
                } else {
                    Object::Unknown
                }
            }
            "parenthesized_expression" | "await_expression" | "non_null_expression" => {
                match node.named_child(0) {
                    Some(inner) => self.object(inner, depth + 1),
                    None => Object::Unknown,
                }
            }
            "call_expression" => match method(node, self.bytes) {
                Some((_, "command")) => Object::Command(node.start_byte()),
                // commander's other methods give back the same command.
                Some((object, _)) => self.object(object, depth + 1),
                None => Object::Unknown,
            },
            _ => Object::Unknown,
        }
    }

    /// The code a handler expression names.
    fn handler(&self, value: Node) -> Option<RawHandler> {
        let bytes = self.bytes;
        match value.kind() {
            "arrow_function" | "function_expression" | "function" => {
                let body = value.child_by_field_name("body").unwrap_or(value);
                Some(RawHandler::Inline {
                    byte: value.start_byte(),
                    first: line_of(body.start_position().row),
                    last: line_of(body.end_position().row),
                })
            }
            "identifier" | "shorthand_property_identifier" => {
                let name = text(value, bytes);
                Some(match self.functions.get(name) {
                    Some(&byte) => RawHandler::At(byte),
                    None => RawHandler::Named {
                        name: name.to_string(),
                        qualifier: None,
                        line: line_of(value.start_position().row),
                        byte: value.start_byte(),
                    },
                })
            }
            "member_expression" => {
                let object = value.child_by_field_name("object")?;
                let name = value.child_by_field_name("property")?;
                Some(RawHandler::Named {
                    name: text(name, bytes).to_string(),
                    qualifier: Some(text(object, bytes).split_whitespace().collect()),
                    line: line_of(value.start_position().row),
                    byte: value.start_byte(),
                })
            }
            _ => None,
        }
    }

    fn commander(&self, all: &[Node<'a>], found: &mut Found) {
        let bytes = self.bytes;
        // Each `.command(..)` of commander, by byte: (call, the command it
        // sits under: `None` for the program, `Some(None)` unknown).
        let mut made: BTreeMap<usize, Made> = BTreeMap::new();
        let mut actions: HashMap<usize, Vec<Node>> = HashMap::new();
        let mut left_out = 0;
        for call in all.iter().filter(|node| node.kind() == "call_expression") {
            let Some((object, name)) = method(*call, bytes) else {
                continue;
            };
            match name {
                "command" => {
                    let args = arguments(*call);
                    // yargs' form, or commander's command run from its own
                    // file (`.command("x", "about")`): not this one.
                    let commander_form = match args.as_slice() {
                        [_] => true,
                        [_, options] => options.kind() == "object",
                        _ => false,
                    };
                    if !commander_form {
                        continue;
                    }
                    let parent = match self.object(object, 0) {
                        Object::Program => Some(None),
                        Object::Command(at) => Some(Some(at)),
                        Object::Unknown => None,
                    };
                    let word = args
                        .first()
                        .and_then(|spec| literal(*spec, bytes))
                        .and_then(|spec| command_word(&spec));
                    if parent.is_none() {
                        // Not a commander program we can see.
                        if word.is_some() && args.len() == 1 {
                            left_out += 1;
                        }
                        continue;
                    }
                    made.insert(call.start_byte(), (*call, parent, word));
                }
                "action" => {
                    if let (Object::Command(at), Some(handler)) =
                        (self.object(object, 0), arguments(*call).first())
                    {
                        actions.entry(at).or_default().push(*handler);
                    }
                }
                _ => {}
            }
        }
        let parents: HashSet<usize> = made
            .values()
            .filter_map(|(_, parent, _)| parent.flatten())
            .collect();
        let typed = |at: usize| -> Option<String> {
            let mut words = Vec::new();
            let mut current = Some(at);
            for _ in 0..8 {
                let Some(at) = current else {
                    words.reverse();
                    return Some(words.join(" "));
                };
                let (_, parent, word) = made.get(&at)?;
                words.push(word.clone()?);
                current = (*parent)?;
            }
            None
        };
        found.left_out += left_out;
        let name_line = |call: Node| {
            let at = arguments(call).first().copied().unwrap_or(call);
            line_of(at.start_position().row)
        };
        for (&at, (call, _, _)) in &made {
            if parents.contains(&at) {
                continue;
            }
            let handler = match actions.get(&at).map(Vec::as_slice) {
                Some([one]) => self.handler(*one),
                _ => None,
            };
            match (typed(at), handler) {
                (Some(name), Some(handler)) => found.commands.push(RawCommand {
                    name,
                    line: name_line(*call),
                    handler,
                }),
                _ => found.left_out += 1,
            }
        }
    }

    fn yargs(&self, all: &[Node<'a>], found: &mut Found) {
        let bytes = self.bytes;
        // Each yargs `.command(..)`: (call, name or `None`, builder, handler).
        struct Made<'n> {
            call: Node<'n>,
            /// Where the name is written.
            line: u32,
            word: Option<String>,
            builder: Option<Node<'n>>,
            handler: Option<Node<'n>>,
        }
        let mut made: Vec<Made> = Vec::new();
        for call in all.iter().filter(|node| node.kind() == "call_expression") {
            let Some((_, "command")) = method(*call, bytes) else {
                continue;
            };
            let args = arguments(*call);
            let spec_word = |spec: Node| -> Option<String> {
                let spec = if spec.kind() == "array" {
                    spec.named_child(0)?
                } else {
                    spec
                };
                command_word(&literal(spec, bytes)?)
            };
            match args.as_slice() {
                [module] if module.kind() == "object" => made.push(Made {
                    call: *call,
                    line: line_of(
                        property(*module, "command", bytes)
                            .unwrap_or(*module)
                            .start_position()
                            .row,
                    ),
                    word: property(*module, "command", bytes).and_then(spec_word),
                    builder: property(*module, "builder", bytes),
                    handler: property(*module, "handler", bytes),
                }),
                [spec, about, rest @ ..]
                    if matches!(about.kind(), "string" | "template_string" | "false") =>
                {
                    made.push(Made {
                        call: *call,
                        line: line_of(spec.start_position().row),
                        word: spec_word(*spec),
                        builder: rest.first().copied(),
                        handler: rest.get(1).copied(),
                    })
                }
                _ => {}
            }
        }
        // A command whose call sits inside another one's builder is a
        // command of that one.
        let parent_of = |index: usize| -> Option<usize> {
            let call = made[index].call;
            made.iter()
                .enumerate()
                .filter(|(other, _)| *other != index)
                .filter(|(_, other)| {
                    other.builder.is_some_and(|builder| {
                        matches!(builder.kind(), "arrow_function" | "function_expression")
                            && builder.start_byte() <= call.start_byte()
                            && call.end_byte() <= builder.end_byte()
                    })
                })
                // The closest builder around it.
                .min_by_key(|(_, other)| {
                    let builder = other.builder.expect("filtered");
                    builder.end_byte() - builder.start_byte()
                })
                .map(|(other, _)| other)
        };
        let parents: Vec<Option<usize>> = (0..made.len()).map(parent_of).collect();
        let has_children: HashSet<usize> = parents.iter().flatten().copied().collect();
        for (index, one) in made.iter().enumerate() {
            if has_children.contains(&index) {
                continue;
            }
            let mut words = Vec::new();
            let mut current = Some(index);
            let mut readable = true;
            for _ in 0..8 {
                let Some(at) = current else { break };
                match &made[at].word {
                    Some(word) => words.push(word.clone()),
                    None => readable = false,
                }
                current = parents[at];
            }
            words.reverse();
            let name = words
                .iter()
                .fold(String::new(), |name, word| join_words(&name, word));
            let handler = one.handler.and_then(|handler| self.handler(handler));
            match (readable && current.is_none(), handler) {
                (true, Some(handler)) => found.commands.push(RawCommand {
                    name,
                    line: one.line,
                    handler,
                }),
                _ => found.left_out += 1,
            }
        }
    }
}

/// Is a declaration at the top of the file (maybe exported)?
fn at_top(node: Node) -> bool {
    let mut current = node.parent();
    while let Some(parent) = current {
        match parent.kind() {
            "program" => return true,
            "export_statement" | "lexical_declaration" | "variable_declaration" => {
                current = parent.parent();
            }
            _ => return false,
        }
    }
    false
}
