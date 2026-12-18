//! Finds the commands of a command-line tool, each with the code that
//! runs it: `und scan` runs `run_scan`.
//!
//! - Rust, clap with derive: the variants of a `#[derive(Subcommand)]`
//!   enum, and the `match` arm that runs each one.
//! - Rust, clap as a builder: `Command::new("scan")` given to
//!   `.subcommand(...)`, and the arm of `match m.subcommand()` that picks
//!   `"scan"`.
//! - Python: argparse (`add_parser("scan")` with
//!   `set_defaults(func=...)`), click (`@cli.command()`) and typer
//!   (`@app.command()`).
//! - TypeScript and JavaScript: commander (`program.command("scan")` with
//!   `.action(..)`) and yargs (`.command("scan", "..", builder, handler)`),
//!   in `commands/script.rs`.
//! - Go: cobra (`&cobra.Command{Use: "scan", RunE: ..}` given to
//!   `AddCommand`), in `commands/go.rs`. A file only records its part;
//!   the commands are put together for each package, because they are
//!   often spread over its files (`FileFacts::cobra`).
//!
//! Only the commands that the code shows exactly are kept. A command whose
//! name is made at run time, or whose handler is not named anywhere in the
//! file, is left out and counted (`FileFacts::commands_left_out`).
//!
//! Only commands that run something are listed: for `und pin add` that is
//! `pin add`, not `pin`, which only picks one of its own commands.

mod go;
mod script;

pub(crate) use go::find as cobra;

use std::collections::{BTreeMap, HashMap, HashSet};

use tree_sitter::Node;

use super::{line_of, text};
use crate::lang::Grammar;

/// A command before we know which definition its handler is.
pub(crate) struct RawCommand {
    pub name: String,
    pub line: u32,
    pub handler: RawHandler,
}

pub(crate) enum RawHandler {
    /// The definition around this byte runs the command.
    At(usize),
    /// Code at these lines, inside the definition around `byte`, runs it.
    Inline { byte: usize, first: u32, last: u32 },
    /// A function named in the code runs the command.
    Named {
        name: String,
        qualifier: Option<String>,
        line: u32,
        /// Where the name is, to find the definition it sits in.
        byte: usize,
    },
}

#[derive(Default)]
pub(crate) struct Found {
    pub commands: Vec<RawCommand>,
    pub left_out: u32,
}

pub(crate) fn find(grammar: Grammar, root: Node, bytes: &[u8]) -> Found {
    let mut found = match grammar {
        Grammar::Rust => rust(root, bytes),
        Grammar::Python => python(root, bytes),
        Grammar::TypeScript | Grammar::Tsx => script::find(root, bytes),
        // Put together for the whole package (Go: see `cobra`), or not yet extracted.
        _ => Found::default(),
    };
    found
        .commands
        .sort_by(|a, b| a.line.cmp(&b.line).then(a.name.cmp(&b.name)));
    found
}

/// Every node below `root`, in order.
fn descendants(root: Node) -> Vec<Node> {
    let mut all = Vec::new();
    let mut stack = vec![root];
    while let Some(node) = stack.pop() {
        all.push(node);
        let mut cursor = node.walk();
        let children: Vec<Node> = node.children(&mut cursor).collect();
        stack.extend(children.into_iter().rev());
    }
    all
}

fn contains(bytes: &[u8], word: &str) -> bool {
    bytes
        .windows(word.len())
        .any(|window| window == word.as_bytes())
}

/// The words of a Rust or Python name: `PromptPack` gives `Prompt`,
/// `Pack`; `HTTPServer` gives `HTTP`, `Server`; `enrich_plan` gives
/// `enrich`, `plan`. The same split as `heck`, which clap uses.
fn name_words(name: &str) -> Vec<String> {
    let chars: Vec<char> = name.chars().collect();
    let mut words = Vec::new();
    let mut word = String::new();
    for (i, &c) in chars.iter().enumerate() {
        if !c.is_alphanumeric() {
            if !word.is_empty() {
                words.push(std::mem::take(&mut word));
            }
            continue;
        }
        let previous = i.checked_sub(1).map(|p| chars[p]);
        let next = chars.get(i + 1).copied();
        let starts_word = c.is_uppercase()
            && previous.is_some_and(|p| {
                p.is_lowercase()
                    || p.is_ascii_digit()
                    || (p.is_uppercase() && next.is_some_and(|n| n.is_lowercase()))
            });
        if starts_word && !word.is_empty() {
            words.push(std::mem::take(&mut word));
        }
        word.push(c);
    }
    if !word.is_empty() {
        words.push(word);
    }
    words
}

fn join_words(prefix: &str, name: &str) -> String {
    if prefix.is_empty() {
        name.to_string()
    } else {
        format!("{prefix} {name}")
    }
}

// ---------------------------------------------------------------------------
// Rust
// ---------------------------------------------------------------------------

/// What a `#[command(...)]` line says, as far as we read it.
#[derive(Default)]
struct ClapAttrs {
    /// `name = "x"`: `Some(Some("x"))`. A name that is not plain text:
    /// `Some(None)`.
    name: Option<Option<String>>,
    rename_all: Option<Option<String>>,
    subcommand: bool,
    flatten: bool,
    external: bool,
    skip: bool,
}

/// The `#[...]` lines written right above `node`.
fn attributes_above(node: Node) -> Vec<Node> {
    let mut found = Vec::new();
    let mut sibling = node.prev_sibling();
    while let Some(above) = sibling {
        match above.kind() {
            "attribute_item" => found.push(above),
            "line_comment" | "block_comment" => {}
            _ => break,
        }
        sibling = above.prev_sibling();
    }
    found
}

/// Does a `#[derive(...)]` above `node` name `what`?
fn derives(node: Node, bytes: &[u8], what: &str) -> bool {
    attributes_above(node).iter().any(|attr| {
        let all = text(*attr, bytes);
        all.contains("derive")
            && all
                .split(|c: char| !c.is_alphanumeric() && c != '_')
                .any(|word| word == what)
    })
}

/// Splits `a = "x", b, c(d, e)` at the commas that are not inside
/// brackets or quotes.
fn split_arguments(inner: &str) -> Vec<String> {
    let mut parts = Vec::new();
    let mut depth = 0i32;
    let mut quoted = false;
    let mut escaped = false;
    let mut part = String::new();
    for c in inner.chars() {
        if quoted {
            part.push(c);
            if escaped {
                escaped = false;
            } else if c == '\\' {
                escaped = true;
            } else if c == '"' {
                quoted = false;
            }
            continue;
        }
        match c {
            '"' => quoted = true,
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth -= 1,
            ',' if depth == 0 => {
                parts.push(std::mem::take(&mut part).trim().to_string());
                continue;
            }
            _ => {}
        }
        part.push(c);
    }
    if !part.trim().is_empty() {
        parts.push(part.trim().to_string());
    }
    parts
}

/// A plain text literal: `"scan"` gives `scan`. Anything else (a
/// constant, a `concat!`, text with escapes) gives `None`.
fn plain_literal(value: &str) -> Option<String> {
    let inner = value.strip_prefix('"')?.strip_suffix('"')?;
    if inner.contains(['"', '\\']) {
        None
    } else {
        Some(inner.to_string())
    }
}

fn clap_attrs(node: Node, bytes: &[u8]) -> ClapAttrs {
    let mut found = ClapAttrs::default();
    for attr in attributes_above(node) {
        let all: String = text(attr, bytes).to_string();
        let Some(body) = all
            .strip_prefix("#[")
            .and_then(|rest| rest.strip_suffix(']'))
        else {
            continue;
        };
        let body = body.trim();
        let Some(inner) = ["command", "clap", "structopt"].iter().find_map(|head| {
            body.strip_prefix(head)
                .map(str::trim_start)
                .and_then(|rest| rest.strip_prefix('('))
                .and_then(|rest| rest.strip_suffix(')'))
        }) else {
            continue;
        };
        for part in split_arguments(inner) {
            let (key, value) = match part.split_once('=') {
                Some((key, value)) => (key.trim(), Some(value.trim())),
                None => (part.trim(), None),
            };
            match (key, value) {
                ("name", Some(value)) => found.name = Some(plain_literal(value)),
                ("rename_all", Some(value)) => found.rename_all = Some(plain_literal(value)),
                ("subcommand", None) => found.subcommand = true,
                ("flatten", None) => found.flatten = true,
                ("external_subcommand", None) => found.external = true,
                ("skip", _) => found.skip = true,
                _ => {}
            }
        }
    }
    found
}

/// The name clap gives a variant under `rename_all` (kebab-case when the
/// code does not say). `None` for a rule we do not know.
fn clap_case(ident: &str, rule: Option<&str>) -> Option<String> {
    let words = name_words(ident);
    let lower: Vec<String> = words.iter().map(|w| w.to_lowercase()).collect();
    let upper: Vec<String> = words.iter().map(|w| w.to_uppercase()).collect();
    let title = |w: &String| {
        let mut chars = w.chars();
        match chars.next() {
            Some(first) => {
                first.to_uppercase().collect::<String>() + &chars.as_str().to_lowercase()
            }
            None => String::new(),
        }
    };
    Some(match rule.unwrap_or("kebab-case") {
        "kebab-case" => lower.join("-"),
        "snake_case" => lower.join("_"),
        "SCREAMING_SNAKE_CASE" => upper.join("_"),
        "SCREAMING-KEBAB-CASE" => upper.join("-"),
        "lower" | "lowercase" => lower.join(""),
        "UPPER" | "UPPERCASE" => upper.join(""),
        "PascalCase" => words.iter().map(title).collect(),
        "camelCase" => {
            let mut out = lower.first()?.clone();
            out.extend(words.iter().skip(1).map(title));
            out
        }
        "verbatim" => ident.to_string(),
        _ => return None,
    })
}

/// The last name of a type: `Option<cli::Command>` gives `Command`.
fn type_name(node: Node, bytes: &[u8]) -> String {
    let all: String = text(node, bytes).split_whitespace().collect();
    let inner = all
        .strip_prefix("Option<")
        .and_then(|rest| rest.strip_suffix('>'))
        .unwrap_or(&all);
    inner.rsplit("::").next().unwrap_or(inner).to_string()
}

#[derive(Clone)]
enum VariantKind {
    Leaf,
    /// Has commands of its own, from this enum.
    Nested(String),
    /// Its enum's commands sit at this level.
    Flatten(String),
    /// `external_subcommand`: any name at run time.
    External,
    Skip,
}

struct Variant {
    ident: String,
    line: u32,
    attrs: ClapAttrs,
    kind: VariantKind,
}

struct SubcommandEnum {
    rename_all: Option<Option<String>>,
    variants: Vec<Variant>,
}

/// The type of the `#[command(subcommand)]` field of a struct body.
fn subcommand_field(body: Node, bytes: &[u8]) -> Option<String> {
    let mut cursor = body.walk();
    let fields: Vec<Node> = body.named_children(&mut cursor).collect();
    fields
        .into_iter()
        .filter(|field| field.kind() == "field_declaration")
        .find(|field| clap_attrs(*field, bytes).subcommand)
        .and_then(|field| field.child_by_field_name("type"))
        .map(|kind| type_name(kind, bytes))
}

fn rust(root: Node, bytes: &[u8]) -> Found {
    // Both ways need the word: `#[derive(Subcommand)]`, `.subcommand(..)`.
    if !contains(bytes, "Subcommand") && !contains(bytes, "subcommand") {
        return Found::default();
    }
    let all = descendants(root);
    let mut found = Found::default();
    derive(&all, bytes, &mut found);
    builder(&all, bytes, &mut found);
    found
}

fn derive(all: &[Node], bytes: &[u8], found: &mut Found) {
    // Structs with a `#[command(subcommand)]` field: `Cli` (the program)
    // and argument structs that have commands of their own.
    let mut parsers: Vec<String> = Vec::new();
    let mut args_structs: HashMap<String, String> = HashMap::new();
    let mut enums: BTreeMap<String, SubcommandEnum> = BTreeMap::new();
    for node in all {
        match node.kind() {
            "struct_item" => {
                let (Some(name), Some(body)) = (
                    node.child_by_field_name("name"),
                    node.child_by_field_name("body"),
                ) else {
                    continue;
                };
                let Some(field) = subcommand_field(body, bytes) else {
                    continue;
                };
                if derives(*node, bytes, "Parser") {
                    parsers.push(field);
                } else {
                    args_structs.insert(text(name, bytes).to_string(), field);
                }
            }
            "enum_item" if derives(*node, bytes, "Subcommand") => {
                let (Some(name), Some(body)) = (
                    node.child_by_field_name("name"),
                    node.child_by_field_name("body"),
                ) else {
                    continue;
                };
                let mut cursor = body.walk();
                let mut variants = Vec::new();
                for variant in body.named_children(&mut cursor) {
                    if variant.kind() != "enum_variant" {
                        continue;
                    }
                    let Some(ident) = variant.child_by_field_name("name") else {
                        continue;
                    };
                    let attrs = clap_attrs(variant, bytes);
                    let kind = if attrs.skip {
                        VariantKind::Skip
                    } else if attrs.external {
                        VariantKind::External
                    } else {
                        variant_kind(variant, &attrs, bytes)
                    };
                    variants.push(Variant {
                        ident: text(ident, bytes).to_string(),
                        line: line_of(ident.start_position().row),
                        attrs,
                        kind,
                    });
                }
                enums.insert(
                    text(name, bytes).to_string(),
                    SubcommandEnum {
                        rename_all: clap_attrs(*node, bytes).rename_all,
                        variants,
                    },
                );
            }
            _ => {}
        }
    }
    if enums.is_empty() {
        return;
    }
    // A variant that holds an argument struct with commands of its own
    // has those commands.
    for subcommands in enums.values_mut() {
        for variant in &mut subcommands.variants {
            if let VariantKind::Nested(inner) = &variant.kind {
                if let Some(field) = args_structs.get(inner) {
                    variant.kind = VariantKind::Nested(field.clone());
                }
            }
        }
    }

    // The enums that sit below another one are not the program's own.
    let below: HashSet<String> = enums
        .values()
        .flat_map(|e| &e.variants)
        .filter_map(|variant| match &variant.kind {
            VariantKind::Nested(inner) | VariantKind::Flatten(inner) => Some(inner.clone()),
            _ => None,
        })
        .collect();
    let mut roots: Vec<String> = parsers
        .iter()
        .filter(|name| enums.contains_key(*name))
        .cloned()
        .collect();
    for name in enums.keys() {
        if !below.contains(name) && !roots.contains(name) {
            roots.push(name.clone());
        }
    }

    let arms = derive_arms(all, bytes);
    let mut leaves: Vec<(String, String, u32, String)> = Vec::new();
    for root in roots {
        walk_enum(&enums, &root, "", 0, &mut leaves, &mut found.left_out);
    }
    for (name, enum_name, line, ident) in leaves {
        let key = (enum_name, ident);
        match arms.get(&key).map(Vec::as_slice) {
            Some([arm]) => found.commands.push(RawCommand {
                name,
                line,
                handler: arm_handler(*arm, bytes),
            }),
            _ => found.left_out += 1,
        }
    }
}

fn variant_kind(variant: Node, attrs: &ClapAttrs, bytes: &[u8]) -> VariantKind {
    let Some(body) = variant.child_by_field_name("body") else {
        return VariantKind::Leaf;
    };
    match body.kind() {
        "field_declaration_list" => match subcommand_field(body, bytes) {
            Some(inner) => VariantKind::Nested(inner),
            None => VariantKind::Leaf,
        },
        "ordered_field_declaration_list" => {
            let mut cursor = body.walk();
            let types: Vec<Node> = body
                .named_children(&mut cursor)
                .filter(|child| child.kind() != "attribute_item")
                .collect();
            let [only] = types.as_slice() else {
                return VariantKind::Leaf;
            };
            let inner = type_name(*only, bytes);
            if attrs.subcommand {
                VariantKind::Nested(inner)
            } else if attrs.flatten {
                VariantKind::Flatten(inner)
            } else {
                // `Remote(RemoteArgs)`: an argument struct, which may hold
                // commands of its own (filled in once all are read).
                VariantKind::Nested(inner)
            }
        }
        _ => VariantKind::Leaf,
    }
}

/// Lists the commands that run something below enum `name`, as (typed
/// name, enum, line, variant).
fn walk_enum(
    enums: &BTreeMap<String, SubcommandEnum>,
    name: &str,
    prefix: &str,
    depth: usize,
    leaves: &mut Vec<(String, String, u32, String)>,
    left_out: &mut u32,
) {
    let Some(subcommands) = enums.get(name) else {
        return;
    };
    if depth > 8 {
        return;
    }
    let rule = match &subcommands.rename_all {
        Some(Some(rule)) => Some(rule.as_str()),
        Some(None) => {
            *left_out += subcommands.variants.len() as u32;
            return;
        }
        None => None,
    };
    for variant in &subcommands.variants {
        let typed = match &variant.attrs.name {
            Some(Some(name)) => Some(name.clone()),
            Some(None) => None,
            None => clap_case(&variant.ident, rule),
        };
        match (&variant.kind, typed) {
            (VariantKind::Skip, _) => {}
            (VariantKind::Flatten(inner), _) if enums.contains_key(inner) => {
                walk_enum(enums, inner, prefix, depth + 1, leaves, left_out);
            }
            (VariantKind::Nested(inner), Some(typed)) if enums.contains_key(inner) => {
                let prefix = join_words(prefix, &typed);
                walk_enum(enums, inner, &prefix, depth + 1, leaves, left_out);
            }
            (VariantKind::Leaf | VariantKind::Nested(_), Some(typed)) => leaves.push((
                join_words(prefix, &typed),
                name.to_string(),
                variant.line,
                variant.ident.clone(),
            )),
            _ => *left_out += 1,
        }
    }
}

/// The type an `impl` block around `node` is for: what `Self` means.
fn self_type(node: Node, bytes: &[u8]) -> Option<String> {
    let mut current = node.parent();
    while let Some(parent) = current {
        if parent.kind() == "impl_item" {
            let kind = parent.child_by_field_name("type")?;
            let all = text(kind, bytes);
            return Some(all.split('<').next().unwrap_or(all).trim().to_string());
        }
        current = parent.parent();
    }
    None
}

/// Does an arm only give back a value (`Self::Scan => "scan"`), so it
/// does not run the command?
fn gives_a_value(value: Node) -> bool {
    matches!(
        value.kind(),
        "string_literal"
            | "raw_string_literal"
            | "boolean_literal"
            | "integer_literal"
            | "float_literal"
            | "char_literal"
            | "unit_expression"
    )
}

/// `match` arms by (enum, variant): `Command::Scan { .. } => run_scan()`.
fn derive_arms<'a>(all: &[Node<'a>], bytes: &[u8]) -> HashMap<(String, String), Vec<Node<'a>>> {
    let mut arms: HashMap<(String, String), Vec<Node>> = HashMap::new();
    for arm in all.iter().filter(|node| node.kind() == "match_arm") {
        let (Some(pattern), Some(value)) = (
            arm.child_by_field_name("pattern"),
            arm.child_by_field_name("value"),
        ) else {
            continue;
        };
        if gives_a_value(value) {
            continue;
        }
        let Some(first) = pattern.named_child(0) else {
            continue;
        };
        let path = match first.kind() {
            "scoped_identifier" => first,
            "struct_pattern" | "tuple_struct_pattern" => match first.child_by_field_name("type") {
                Some(path) => path,
                None => continue,
            },
            _ => continue,
        };
        let full: String = text(path, bytes).split_whitespace().collect();
        let mut parts = full.rsplit("::");
        let (Some(variant), Some(owner)) = (parts.next(), parts.next()) else {
            continue;
        };
        let owner = if owner == "Self" {
            match self_type(*arm, bytes) {
                Some(owner) => owner,
                None => continue,
            }
        } else {
            owner.to_string()
        };
        arms.entry((owner, variant.to_string()))
            .or_default()
            .push(*arm);
    }
    arms
}

/// The code that runs a command, from the arm (or `if` block) that picks
/// it: the function it calls when it calls one, or else the arm's own
/// lines.
fn arm_handler(arm: Node, bytes: &[u8]) -> RawHandler {
    let value = arm
        .child_by_field_name("value")
        .or_else(|| arm.child_by_field_name("consequence"))
        .unwrap_or(arm);
    rust_call(value, bytes).unwrap_or(RawHandler::Inline {
        byte: arm.start_byte(),
        first: line_of(arm.start_position().row),
        last: line_of(arm.end_position().row),
    })
}

/// The one function an expression runs: `run_scan(path)`,
/// `explain::run(opts)?`, `{ run(x)?; Ok(()) }`.
fn rust_call(node: Node, bytes: &[u8]) -> Option<RawHandler> {
    match node.kind() {
        "try_expression" | "await_expression" | "parenthesized_expression" => {
            rust_call(node.named_child(0)?, bytes)
        }
        "block" => {
            let mut cursor = node.walk();
            let parts: Vec<Node> = node
                .named_children(&mut cursor)
                .filter(|part| !matches!(part.kind(), "line_comment" | "block_comment"))
                .filter(|part| !is_ok_unit(*part, bytes))
                .collect();
            let [only] = parts.as_slice() else {
                return None;
            };
            let inner = if only.kind() == "expression_statement" {
                only.named_child(0)?
            } else {
                *only
            };
            rust_call(inner, bytes)
        }
        "call_expression" => {
            let function = node.child_by_field_name("function")?;
            let function = if function.kind() == "generic_function" {
                function.child_by_field_name("function")?
            } else {
                function
            };
            match function.kind() {
                "identifier" => {
                    let name = text(function, bytes);
                    if matches!(name, "Ok" | "Some" | "Err") {
                        let arguments = node.child_by_field_name("arguments")?;
                        if arguments.named_child_count() == 1 {
                            return rust_call(arguments.named_child(0)?, bytes);
                        }
                        return None;
                    }
                    Some(RawHandler::Named {
                        name: name.to_string(),
                        qualifier: None,
                        line: line_of(function.start_position().row),
                        byte: node.start_byte(),
                    })
                }
                "scoped_identifier" => {
                    let full: String = text(function, bytes).split_whitespace().collect();
                    let (qualifier, name) = full.rsplit_once("::")?;
                    Some(RawHandler::Named {
                        name: name.to_string(),
                        qualifier: Some(qualifier.to_string()),
                        line: line_of(function.start_position().row),
                        byte: node.start_byte(),
                    })
                }
                _ => None,
            }
        }
        _ => None,
    }
}

/// `Ok(())` or `()` at the end of a block.
fn is_ok_unit(node: Node, bytes: &[u8]) -> bool {
    let all: String = text(node, bytes).split_whitespace().collect();
    matches!(all.trim_end_matches(';'), "Ok(())" | "()")
}

/// clap as a builder: `Command::new("und").subcommand(Command::new("scan"))`.
fn builder(all: &[Node], bytes: &[u8], found: &mut Found) {
    let is_new = |node: &Node| -> bool {
        if node.kind() != "call_expression" {
            return false;
        }
        let Some(function) = node.child_by_field_name("function") else {
            return false;
        };
        let full: String = text(function, bytes).split_whitespace().collect();
        let short = full.rsplit("::").take(2).collect::<Vec<_>>();
        matches!(
            short.as_slice(),
            ["new", "Command" | "App"] | ["with_name", "SubCommand"]
        )
    };
    let made: Vec<Node> = all.iter().filter(|node| is_new(node)).copied().collect();
    if made.is_empty() {
        return;
    }
    let position = |node: Node| made.iter().position(|m| m.id() == node.id());

    // The `Command::new` at the start of a chain like
    // `Command::new("x").about("..").subcommand(..)`.
    let chain_start = |mut node: Node| -> Option<usize> {
        loop {
            if let Some(found) = position(node) {
                return Some(found);
            }
            let function = node.child_by_field_name("function")?;
            node = function.child_by_field_name("value")?;
        }
    };
    // For each `Command::new`: the command it is given to, if any.
    let mut parent: Vec<Option<usize>> = vec![None; made.len()];
    let mut under_subcommand = vec![false; made.len()];
    for (index, new) in made.iter().enumerate() {
        // Climb the chain of calls made on this command.
        let mut top = *new;
        while let Some(field) = top.parent().filter(|p| p.kind() == "field_expression") {
            match field
                .parent()
                .filter(|call| call.kind() == "call_expression")
            {
                Some(call) => top = call,
                None => break,
            }
        }
        let mut holder = top.parent();
        if holder.is_some_and(|h| h.kind() == "array_expression") {
            holder = holder.and_then(|h| h.parent());
        }
        let Some(call) = holder
            .filter(|h| h.kind() == "arguments")
            .and_then(|arguments| arguments.parent())
        else {
            continue;
        };
        let Some(field) = call
            .child_by_field_name("function")
            .filter(|f| f.kind() == "field_expression")
        else {
            continue;
        };
        let method = field
            .child_by_field_name("field")
            .map(|f| text(f, bytes))
            .unwrap_or("");
        if !matches!(method, "subcommand" | "subcommands") {
            continue;
        }
        under_subcommand[index] = true;
        parent[index] = field
            .child_by_field_name("value")
            .and_then(&chain_start)
            .filter(|&p| p != index);
    }
    if !under_subcommand.iter().any(|&under| under) {
        return;
    }
    let has_children = |index: usize| parent.contains(&Some(index));
    // The program's own command: the one that is given to no other and
    // has commands, in a file that reads what was typed.
    let tops: Vec<usize> = (0..made.len())
        .filter(|&i| !under_subcommand[i] && has_children(i))
        .collect();
    let runs = contains(bytes, "get_matches");
    let root = match tops.as_slice() {
        [only] if runs => Some(*only),
        _ => None,
    };

    let literal_name = |node: Node| -> Option<String> {
        let arguments = node.child_by_field_name("arguments")?;
        let first = arguments.named_child(0)?;
        if first.kind() != "string_literal" {
            return None;
        }
        plain_literal(text(first, bytes))
    };
    // The typed name of each command, or `None` when a part of it cannot
    // be read.
    let typed = |index: usize| -> Option<String> {
        let mut words = Vec::new();
        let mut current = index;
        for _ in 0..8 {
            if Some(current) == root {
                words.reverse();
                return Some(words.join(" "));
            }
            words.push(literal_name(made[current])?);
            current = parent[current]?;
        }
        None
    };

    let arms = builder_arms(all, bytes);
    let mut leaves: Vec<(usize, Option<String>)> = Vec::new();
    for index in 0..made.len() {
        if Some(index) == root || has_children(index) {
            continue;
        }
        leaves.push((index, typed(index)));
    }
    let mut last_words: HashMap<String, usize> = HashMap::new();
    for (_, name) in &leaves {
        if let Some(last) = name.as_ref().and_then(|n| n.rsplit(' ').next()) {
            *last_words.entry(last.to_string()).or_default() += 1;
        }
    }
    for (index, name) in leaves {
        let Some(name) = name else {
            found.left_out += 1;
            continue;
        };
        let last = name.rsplit(' ').next().unwrap_or(&name).to_string();
        let picked = arms.get(&last).map(Vec::as_slice);
        match picked {
            Some([arm]) if last_words.get(&last) == Some(&1) => found.commands.push(RawCommand {
                name,
                line: line_of(made[index].start_position().row),
                handler: arm_handler(*arm, bytes),
            }),
            _ => found.left_out += 1,
        }
    }
}

/// The arms that pick a command by its name: `Some(("scan", m)) => ..`,
/// and `if let Some(m) = matches.subcommand_matches("scan") { .. }`.
fn builder_arms<'a>(all: &[Node<'a>], bytes: &[u8]) -> HashMap<String, Vec<Node<'a>>> {
    let mut arms: HashMap<String, Vec<Node>> = HashMap::new();
    for node in all {
        match node.kind() {
            "match_arm" => {
                let (Some(pattern), Some(value)) = (
                    node.child_by_field_name("pattern"),
                    node.child_by_field_name("value"),
                ) else {
                    continue;
                };
                if gives_a_value(value) {
                    continue;
                }
                let name = descendants(pattern).into_iter().find_map(|part| {
                    let tuple = part.parent()?;
                    let first = tuple.named_child(0)?;
                    (part.kind() == "string_literal"
                        && tuple.kind() == "tuple_pattern"
                        && first.id() == part.id())
                    .then(|| plain_literal(text(part, bytes)))
                    .flatten()
                });
                if let Some(name) = name {
                    arms.entry(name).or_default().push(*node);
                }
            }
            "if_expression" => {
                let Some(condition) = node.child_by_field_name("condition") else {
                    continue;
                };
                let name = descendants(condition).into_iter().find_map(|part| {
                    if part.kind() != "call_expression" {
                        return None;
                    }
                    let field = part.child_by_field_name("function")?;
                    let method = field.child_by_field_name("field")?;
                    if text(method, bytes) != "subcommand_matches" {
                        return None;
                    }
                    let first = part.child_by_field_name("arguments")?.named_child(0)?;
                    plain_literal(text(first, bytes))
                });
                if let Some(name) = name {
                    arms.entry(name).or_default().push(*node);
                }
            }
            _ => {}
        }
    }
    arms
}

// ---------------------------------------------------------------------------
// Python
// ---------------------------------------------------------------------------

/// The text of a plain Python string: `"scan"` gives `scan`. An f-string,
/// or a string joined from parts, gives `None`.
fn python_literal(node: Node, bytes: &[u8]) -> Option<String> {
    if node.kind() != "string" {
        return None;
    }
    let mut cursor = node.walk();
    let mut content = String::new();
    for part in node.named_children(&mut cursor) {
        match part.kind() {
            "string_start" => {
                let start = text(part, bytes).to_ascii_lowercase();
                if start.contains('f') || start.contains('b') {
                    return None;
                }
            }
            "string_content" => content.push_str(text(part, bytes)),
            "string_end" => {}
            _ => return None,
        }
    }
    if content.contains('\\') {
        return None;
    }
    Some(content)
}

/// The positional and keyword arguments of a call.
fn python_arguments<'a>(
    call: Node<'a>,
    bytes: &[u8],
) -> (Vec<Node<'a>>, HashMap<String, Node<'a>>) {
    let mut positional = Vec::new();
    let mut keywords = HashMap::new();
    if let Some(arguments) = call.child_by_field_name("arguments") {
        let mut cursor = arguments.walk();
        for argument in arguments.named_children(&mut cursor) {
            match argument.kind() {
                "keyword_argument" => {
                    if let (Some(name), Some(value)) = (
                        argument.child_by_field_name("name"),
                        argument.child_by_field_name("value"),
                    ) {
                        keywords.insert(text(name, bytes).to_string(), value);
                    }
                }
                "comment" => {}
                _ => positional.push(argument),
            }
        }
    }
    (positional, keywords)
}

/// The name of a command given as the first argument or as `name=`:
/// `Some(Some("scan"))`, `Some(None)` when it is not plain text, `None`
/// when the call does not give one.
fn given_name(call: Node, bytes: &[u8]) -> Option<Option<String>> {
    let (positional, keywords) = python_arguments(call, bytes);
    let node = keywords
        .get("name")
        .copied()
        .or(positional.first().copied())?;
    Some(python_literal(node, bytes))
}

/// `obj.method` of a call: (`obj` node, `method`).
fn python_method<'a>(call: Node<'a>, bytes: &'a [u8]) -> Option<(Node<'a>, &'a str)> {
    let function = call.child_by_field_name("function")?;
    if function.kind() != "attribute" {
        return None;
    }
    let object = function.child_by_field_name("object")?;
    let method = function.child_by_field_name("attribute")?;
    Some((object, text(method, bytes)))
}

/// The text a call starts with: `click.group` for `@click.group()`.
fn python_callee(node: Node, bytes: &[u8]) -> String {
    let function = if node.kind() == "call" {
        node.child_by_field_name("function").unwrap_or(node)
    } else {
        node
    };
    text(function, bytes).split_whitespace().collect()
}

/// What a name in a Python file stands for, as far as commands go.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum PyObject {
    /// `argparse.ArgumentParser()`: the program.
    Program,
    /// `p.add_subparsers()`: where the commands of parser `p` go. `None`
    /// is the program.
    Subparsers(Option<usize>),
    /// `subparsers.add_parser("scan")`: the call that made it, by byte.
    Parser(usize),
    Unknown,
}

struct Python<'a> {
    bytes: &'a [u8],
    /// `name = value` statements, in file order: (name, value, byte).
    assignments: Vec<(&'a str, Node<'a>, usize)>,
    /// Functions at the top of the file, by name: the byte of the name.
    functions: HashMap<&'a str, usize>,
}

impl<'a> Python<'a> {
    fn value_of(&self, name: &str, before: usize) -> Option<Node<'a>> {
        self.assignments
            .iter()
            .rev()
            .find(|(assigned, _, byte)| *assigned == name && *byte < before)
            .map(|(_, value, _)| *value)
    }

    fn object(&self, node: Node<'a>, depth: usize) -> PyObject {
        if depth > 16 {
            return PyObject::Unknown;
        }
        match node.kind() {
            "identifier" => match self.value_of(text(node, self.bytes), node.start_byte()) {
                Some(value) => self.object(value, depth + 1),
                None => PyObject::Unknown,
            },
            "call" => {
                let callee = python_callee(node, self.bytes);
                if callee == "ArgumentParser" || callee.ends_with(".ArgumentParser") {
                    return PyObject::Program;
                }
                let Some((object, method)) = python_method(node, self.bytes) else {
                    return PyObject::Unknown;
                };
                match (method, self.object(object, depth + 1)) {
                    ("add_subparsers", PyObject::Program) => PyObject::Subparsers(None),
                    ("add_subparsers", PyObject::Parser(at)) => PyObject::Subparsers(Some(at)),
                    ("add_parser", PyObject::Subparsers(_)) => PyObject::Parser(node.start_byte()),
                    _ => PyObject::Unknown,
                }
            }
            _ => PyObject::Unknown,
        }
    }

    /// The handler named by `func=...`.
    fn handler(&self, value: Node) -> Option<RawHandler> {
        match value.kind() {
            "identifier" => {
                let name = text(value, self.bytes);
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
            "attribute" => {
                let object = value.child_by_field_name("object")?;
                let name = value.child_by_field_name("attribute")?;
                Some(RawHandler::Named {
                    name: text(name, self.bytes).to_string(),
                    qualifier: Some(text(object, self.bytes).split_whitespace().collect()),
                    line: line_of(value.start_position().row),
                    byte: value.start_byte(),
                })
            }
            _ => None,
        }
    }
}

fn python(root: Node, bytes: &[u8]) -> Found {
    let argparse = contains(bytes, "add_parser");
    let decorated = contains(bytes, "click") || contains(bytes, "typer");
    if !argparse && !decorated {
        return Found::default();
    }
    let all = descendants(root);
    let mut file = Python {
        bytes,
        assignments: Vec::new(),
        functions: HashMap::new(),
    };
    for node in &all {
        match node.kind() {
            "assignment" => {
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
            "function_definition" => {
                let at_top = node.parent().is_some_and(|parent| {
                    parent.kind() == "module"
                        || (parent.kind() == "decorated_definition"
                            && parent.parent().is_some_and(|p| p.kind() == "module"))
                });
                if let (true, Some(name)) = (at_top, node.child_by_field_name("name")) {
                    file.functions
                        .entry(text(name, bytes))
                        .or_insert(name.start_byte());
                }
            }
            _ => {}
        }
    }
    let mut found = Found::default();
    if argparse {
        python_argparse(&file, &all, &mut found);
    }
    if decorated {
        python_decorated(&file, &all, &mut found);
    }
    found
}

fn python_argparse(file: &Python, all: &[Node], found: &mut Found) {
    let bytes = file.bytes;
    // Each `add_parser(...)` call, by byte: (call, the parser it sits under).
    let mut parsers: BTreeMap<usize, (Node, Option<Option<usize>>)> = BTreeMap::new();
    let mut has_commands: HashSet<usize> = HashSet::new();
    let mut handlers: HashMap<usize, Vec<Node>> = HashMap::new();
    for call in all.iter().filter(|node| node.kind() == "call") {
        let Some((object, method)) = python_method(*call, bytes) else {
            continue;
        };
        match method {
            "add_parser" => {
                let under = match file.object(object, 0) {
                    PyObject::Subparsers(parent) => Some(parent),
                    _ => None,
                };
                parsers.insert(call.start_byte(), (*call, under));
            }
            "add_subparsers" => {
                if let PyObject::Parser(at) = file.object(object, 0) {
                    has_commands.insert(at);
                }
            }
            "set_defaults" => {
                let (_, keywords) = python_arguments(*call, bytes);
                if let (Some(func), PyObject::Parser(at)) =
                    (keywords.get("func"), file.object(object, 0))
                {
                    handlers.entry(at).or_default().push(*func);
                }
            }
            _ => {}
        }
    }
    // The typed name of a parser, `None` when a part cannot be read.
    let typed = |at: usize| -> Option<String> {
        let mut words = Vec::new();
        let mut current = Some(at);
        for _ in 0..8 {
            let Some(at) = current else {
                words.reverse();
                return Some(words.join(" "));
            };
            let (call, under) = parsers.get(&at)?;
            words.push(given_name(*call, bytes)??);
            current = (*under)?;
        }
        None
    };
    for (&at, (call, _)) in &parsers {
        if has_commands.contains(&at) {
            continue;
        }
        let name = typed(at);
        let handler = match handlers.get(&at).map(Vec::as_slice) {
            Some([func]) => file.handler(*func),
            _ => None,
        };
        match (name, handler) {
            (Some(name), Some(handler)) => found.commands.push(RawCommand {
                name,
                line: line_of(call.start_position().row),
                handler,
            }),
            _ => found.left_out += 1,
        }
    }
}

/// How a decorated command or group got its name.
enum PyKind {
    Click,
    Typer,
}

fn python_decorated(file: &Python, all: &[Node], found: &mut Found) {
    let bytes = file.bytes;
    // Typer apps: `app = typer.Typer()`, by name, and the name each is
    // added under: `app.add_typer(pins, name="pin")`.
    let mut apps: HashSet<&str> = HashSet::new();
    for (name, value, _) in &file.assignments {
        if value.kind() == "call" {
            let callee = python_callee(*value, bytes);
            if callee == "Typer" || callee.ends_with(".Typer") {
                apps.insert(name);
            }
        }
    }
    // (parent, typed name or `None`), for a group or app added to another.
    let mut added: HashMap<String, Vec<(String, Option<String>)>> = HashMap::new();
    let mut has_callback: HashSet<String> = HashSet::new();
    for call in all.iter().filter(|node| node.kind() == "call") {
        let Some((object, method)) = python_method(*call, bytes) else {
            continue;
        };
        if !matches!(method, "add_typer" | "add_command") {
            continue;
        }
        let (positional, keywords) = python_arguments(*call, bytes);
        let Some(child) = positional.first().filter(|c| c.kind() == "identifier") else {
            continue;
        };
        let name = match keywords.get("name").or(positional.get(1)) {
            Some(node) => python_literal(*node, bytes),
            None if method == "add_command" => Some(String::new()),
            None => None,
        };
        added
            .entry(text(*child, bytes).to_string())
            .or_default()
            .push((text(object, bytes).to_string(), name));
    }

    // Each decorated function: its decorator call and function.
    struct Decorated<'a> {
        function: Node<'a>,
        name: &'a str,
        callee: String,
        call: Option<Node<'a>>,
    }
    let mut decorated: Vec<Decorated> = Vec::new();
    for node in all.iter().filter(|n| n.kind() == "decorated_definition") {
        let Some(function) = node
            .child_by_field_name("definition")
            .filter(|d| d.kind() == "function_definition")
        else {
            continue;
        };
        let Some(name) = function.child_by_field_name("name") else {
            continue;
        };
        let mut cursor = node.walk();
        for decorator in node.named_children(&mut cursor) {
            if decorator.kind() != "decorator" {
                continue;
            }
            let Some(expression) = decorator.named_child(0) else {
                continue;
            };
            let callee = python_callee(expression, bytes);
            if callee.ends_with(".callback") {
                has_callback.insert(callee.trim_end_matches(".callback").to_string());
            }
            decorated.push(Decorated {
                function,
                name: text(name, bytes),
                callee,
                call: (expression.kind() == "call").then_some(expression),
            });
        }
    }

    // The name a command or group gets when the code gives none.
    let default_name = |function: &str, kind: &PyKind| -> Option<String> {
        let name = function.to_lowercase().replace('_', "-");
        match kind {
            // click 8.2 also cuts `-command`, `-cmd`, `-group` and `-grp`
            // off the end, older versions do not: either could be meant.
            PyKind::Click
                if ["-command", "-cmd", "-group", "-grp"]
                    .iter()
                    .any(|end| name.ends_with(end)) =>
            {
                None
            }
            _ => Some(name),
        }
    };
    let named = |d: &Decorated, kind: &PyKind| -> Option<String> {
        match d.call.and_then(|call| given_name(call, bytes)) {
            Some(given) => given,
            None => default_name(d.name, kind),
        }
    };

    // Groups (click) by function name, and the parent each sits under:
    // `Some(None)` for the program itself.
    let mut groups: HashMap<&str, (Option<String>, Option<String>)> = HashMap::new();
    for d in &decorated {
        if d.callee == "click.group" || d.callee == "group" {
            groups.insert(d.name, (None, Some(String::new())));
        } else if let Some(parent) = d.callee.strip_suffix(".group") {
            groups.insert(d.name, (Some(parent.to_string()), named(d, &PyKind::Click)));
        }
    }
    // The words in front of the commands of a group or app: `Some("")`
    // for the program, `None` when they cannot be read.
    fn prefix(
        name: &str,
        groups: &HashMap<&str, (Option<String>, Option<String>)>,
        apps: &HashSet<&str>,
        added: &HashMap<String, Vec<(String, Option<String>)>>,
        depth: usize,
    ) -> Option<String> {
        if depth > 8 {
            return None;
        }
        if let Some((parent, own)) = groups.get(name) {
            let own = own.clone()?;
            return match parent {
                None => Some(own),
                Some(parent) => {
                    let above = prefix(parent, groups, apps, added, depth + 1)?;
                    Some(join_words(&above, &own))
                }
            };
        }
        if apps.contains(name) {
            return match added.get(name).map(Vec::as_slice) {
                None => Some(String::new()),
                Some([(parent, Some(own))]) => {
                    let above = prefix(parent, groups, apps, added, depth + 1)?;
                    Some(join_words(&above, own))
                }
                _ => None,
            };
        }
        None
    }

    // Commands of each typer app, to find an app with only one command
    // and nothing else: typer runs that one without a name.
    let mut per_app: HashMap<&str, usize> = HashMap::new();
    for d in &decorated {
        if let Some(owner) = d.callee.strip_suffix(".command") {
            *per_app.entry(owner).or_default() += 1;
        }
    }
    for d in &decorated {
        let (owner, attached) = if d.callee == "click.command" || d.callee == "command" {
            // Joined to a group elsewhere in the file: `cli.add_command(f)`.
            match added.get(d.name).map(Vec::as_slice) {
                Some([(parent, given)]) => (parent.clone(), given.clone()),
                _ => {
                    found.left_out += 1;
                    continue;
                }
            }
        } else if let Some(owner) = d.callee.strip_suffix(".command") {
            (owner.to_string(), Some(String::new()))
        } else {
            continue;
        };
        let kind = if apps.contains(owner.as_str()) {
            PyKind::Typer
        } else {
            PyKind::Click
        };
        let alone = matches!(kind, PyKind::Typer)
            && per_app.get(owner.as_str()) == Some(&1)
            && !has_callback.contains(&owner)
            && !added.contains_key(&owner)
            && !added.values().flatten().any(|(parent, _)| *parent == owner);
        let own = match attached {
            Some(given) if !given.is_empty() => Some(given),
            Some(_) => named(d, &kind),
            None => None,
        };
        let above = prefix(&owner, &groups, &apps, &added, 0);
        match (above, own, alone) {
            (Some(above), Some(own), false) => found.commands.push(RawCommand {
                name: join_words(&above, &own),
                line: line_of(d.function.start_position().row),
                handler: RawHandler::At(
                    d.function
                        .child_by_field_name("name")
                        .map_or(d.function.start_byte(), |n| n.start_byte()),
                ),
            }),
            _ => found.left_out += 1,
        }
    }
}
