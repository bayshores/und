//! Reads the facts out of ONE source file: its definitions, imports and
//! references. This step never looks at any other file.
//!
//! How it works: tree-sitter parses the file into a syntax tree, then a
//! query file (`queries/<language>.scm`) picks out the parts we care about.
//! The capture names in the query (`@def.function`, `@ref.call`, ...) tell
//! this code what each match means.

mod c_cpp;
mod commands;
mod csharp;
mod data;
mod go;
mod http;
mod java;
mod kotlin;
pub mod notebook;
mod php;
mod python;
mod ruby;
mod rust;
mod sfc;
mod sql;
mod swift;
mod typescript;

use std::sync::LazyLock;

use anyhow::{anyhow, Result};
use tree_sitter::{Language, Node, Parser, Query, QueryCursor, StreamingIterator};

use crate::lang::Grammar;
use crate::model::{
    CliCommand, CobraFacts, CobraLiteral, CommandHandler, DataFileRef, Def, DefKind, FileFacts,
    Ref, RefKind, VarType,
};

/// Raise this number whenever extraction changes what it produces. Cached
/// facts made by an older version are thrown away and rebuilt.
pub const EXTRACTOR_VERSION: u32 = 19;

/// Exact line count for a source file.
pub(crate) fn count_lines(source: &str) -> u32 {
    if source.is_empty() {
        0
    } else {
        source.lines().count() as u32
    }
}

/// What a capture in the query means.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Role {
    /// A definition. The bool is "keep only at the top level of the file".
    Def(DefKind, bool),
    Ref(RefKind),
    Name,
    Receiver,
    /// `@bind`: a variable with a known type. The bool is "is a class field".
    Bind(bool),
    /// `@type`: the type name inside a `@bind` match.
    TypeName,
    /// `@owner`: the type that a reference is about (Rust `impl` lines).
    Owner,
    ImportStmt,
    ImportRequire,
    ImportDynamic,
    ExportStmt,
    /// Helper captures such as `@_fn`, used only inside the query.
    Ignored,
}

fn role_for_capture(name: &str) -> Role {
    let (base, toplevel) = match name.strip_suffix(".toplevel") {
        Some(base) => (base, true),
        None => (name, false),
    };
    match base {
        "def.function" => Role::Def(DefKind::Function, toplevel),
        "def.method" => Role::Def(DefKind::Method, toplevel),
        "def.class" => Role::Def(DefKind::Class, toplevel),
        "def.interface" => Role::Def(DefKind::Interface, toplevel),
        "def.type" => Role::Def(DefKind::Type, toplevel),
        "def.enum" => Role::Def(DefKind::Enum, toplevel),
        "ref.call" => Role::Ref(RefKind::Call),
        "ref.new" => Role::Ref(RefKind::New),
        "ref.jsx" => Role::Ref(RefKind::Jsx),
        "ref.extends" => Role::Ref(RefKind::Extends),
        "ref.implements" => Role::Ref(RefKind::Implements),
        "name" => Role::Name,
        "receiver" => Role::Receiver,
        "bind" => Role::Bind(false),
        "bind.field" => Role::Bind(true),
        "type" => Role::TypeName,
        "owner" => Role::Owner,
        "import.stmt" => Role::ImportStmt,
        "import.require" => Role::ImportRequire,
        "import.dynamic" => Role::ImportDynamic,
        "export.stmt" => Role::ExportStmt,
        _ => Role::Ignored,
    }
}

/// A hook that reads a piece of text out of a syntax node, if it is there.
pub(crate) type TextHook = fn(Node, &[u8]) -> Option<String>;

/// The language-specific parts that a query alone cannot express.
pub(crate) struct Hooks {
    /// Node kinds that wrap a definition, e.g. `export_statement`. The doc
    /// comment sits above the outermost wrapper.
    pub wrapper_kinds: &'static [&'static str],
    pub comment_kinds: &'static [&'static str],
    /// Node kinds that may sit between a comment and its definition, such
    /// as Rust's `#[derive(...)]` lines.
    pub skip_kinds: &'static [&'static str],
    /// Returns (is exported, is the default export) for a definition node.
    pub export_state: fn(Node, &[u8]) -> (bool, bool),
    /// Called for `@import.*` and `@export.stmt` captures.
    pub on_import_or_export: fn(Role, Node, &[u8], &mut FileFacts),
    /// Turns the object of `object.method()` into the short text the linker
    /// understands: `this`, `super`, `this.field`, a plain name, or an
    /// empty string for "unknown".
    pub receiver: fn(Node, &[u8]) -> String,
    /// For languages that keep the description of a definition inside it
    /// (Python docstrings). The comment above is used when this finds none.
    pub doc: Option<TextHook>,
    /// Turns the `@type` node of a `@bind` match into the text stored in
    /// `VarType::type_name`. `None` means "no type we can use".
    pub type_name: TextHook,
    /// For a method written outside its type: the name of that type.
    pub receiver_type: TextHook,
    /// The type a function returns.
    pub returns: TextHook,
}

/// One grammar, compiled and ready to use. Built once, then shared.
struct Spec {
    language: Language,
    query: Query,
    /// `roles[i]` is the meaning of the query's capture number `i`.
    roles: Vec<Role>,
    hooks: &'static Hooks,
}

impl Spec {
    fn new(language: Language, query_source: &str, hooks: &'static Hooks) -> Spec {
        let query = Query::new(&language, query_source)
            .unwrap_or_else(|e| panic!("bug: a built-in query file does not compile: {e}"));
        let roles = query
            .capture_names()
            .iter()
            .map(|name| role_for_capture(name))
            .collect();
        Spec {
            language,
            query,
            roles,
            hooks,
        }
    }
}

static TYPESCRIPT: LazyLock<Spec> = LazyLock::new(|| {
    Spec::new(
        tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into(),
        include_str!("../../queries/typescript.scm"),
        &typescript::HOOKS,
    )
});

static TSX: LazyLock<Spec> = LazyLock::new(|| {
    let query = format!(
        "{}\n{}",
        include_str!("../../queries/typescript.scm"),
        include_str!("../../queries/jsx.scm")
    );
    Spec::new(
        tree_sitter_typescript::LANGUAGE_TSX.into(),
        &query,
        &typescript::HOOKS,
    )
});

static PYTHON: LazyLock<Spec> = LazyLock::new(|| {
    Spec::new(
        tree_sitter_python::LANGUAGE.into(),
        include_str!("../../queries/python.scm"),
        &python::HOOKS,
    )
});

static RUST: LazyLock<Spec> = LazyLock::new(|| {
    Spec::new(
        tree_sitter_rust::LANGUAGE.into(),
        include_str!("../../queries/rust.scm"),
        &rust::HOOKS,
    )
});

static GO: LazyLock<Spec> = LazyLock::new(|| {
    Spec::new(
        tree_sitter_go::LANGUAGE.into(),
        include_str!("../../queries/go.scm"),
        &go::HOOKS,
    )
});

static JAVA: LazyLock<Spec> = LazyLock::new(|| {
    Spec::new(
        tree_sitter_java::LANGUAGE.into(),
        include_str!("../../queries/java.scm"),
        &java::HOOKS,
    )
});

static C: LazyLock<Spec> = LazyLock::new(|| {
    Spec::new(
        tree_sitter_c::LANGUAGE.into(),
        include_str!("../../queries/c.scm"),
        &c_cpp::HOOKS,
    )
});

static CPP: LazyLock<Spec> = LazyLock::new(|| {
    Spec::new(
        tree_sitter_cpp::LANGUAGE.into(),
        include_str!("../../queries/cpp.scm"),
        &c_cpp::HOOKS,
    )
});

static CSHARP: LazyLock<Spec> = LazyLock::new(|| {
    Spec::new(
        tree_sitter_c_sharp::LANGUAGE.into(),
        include_str!("../../queries/csharp.scm"),
        &csharp::HOOKS,
    )
});

static RUBY: LazyLock<Spec> = LazyLock::new(|| {
    Spec::new(
        tree_sitter_ruby::LANGUAGE.into(),
        include_str!("../../queries/ruby.scm"),
        &ruby::HOOKS,
    )
});

static PHP: LazyLock<Spec> = LazyLock::new(|| {
    Spec::new(
        tree_sitter_php::LANGUAGE_PHP.into(),
        include_str!("../../queries/php.scm"),
        &php::HOOKS,
    )
});

static SWIFT: LazyLock<Spec> = LazyLock::new(|| {
    Spec::new(
        tree_sitter_swift::LANGUAGE.into(),
        include_str!("../../queries/swift.scm"),
        &swift::HOOKS,
    )
});

static KOTLIN: LazyLock<Spec> = LazyLock::new(|| {
    Spec::new(
        tree_sitter_kotlin_ng::LANGUAGE.into(),
        include_str!("../../queries/kotlin.scm"),
        &kotlin::HOOKS,
    )
});

fn spec_for(grammar: Grammar) -> &'static Spec {
    match grammar {
        Grammar::TypeScript => &TYPESCRIPT,
        Grammar::Tsx => &TSX,
        Grammar::Python => &PYTHON,
        Grammar::Rust => &RUST,
        Grammar::Go => &GO,
        Grammar::Java => &JAVA,
        Grammar::C => &C,
        Grammar::Cpp => &CPP,
        Grammar::CSharp => &CSHARP,
        Grammar::Ruby => &RUBY,
        Grammar::Php => &PHP,
        Grammar::Swift => &SWIFT,
        Grammar::Kotlin => &KOTLIN,
        Grammar::Vue | Grammar::Svelte | Grammar::Astro | Grammar::Sql => {
            unreachable!("handled before tree-sitter spec lookup")
        }
    }
}

/// A definition before we know which other definition it sits inside.
struct RawDef {
    def: Def,
    start_byte: usize,
    end_byte: usize,
    toplevel_only: bool,
}

struct RawRef {
    r: Ref,
    byte: usize,
}

struct RawBind {
    bind: VarType,
    byte: usize,
}

/// Parse `source` and return its facts.
pub fn extract(grammar: Grammar, source: &str) -> Result<FileFacts> {
    match grammar {
        Grammar::Vue => return sfc::extract_sfc(sfc::SfcKind::Vue, source),
        Grammar::Svelte => return sfc::extract_sfc(sfc::SfcKind::Svelte, source),
        Grammar::Astro => return sfc::extract_sfc(sfc::SfcKind::Astro, source),
        Grammar::Sql => return sql::extract_sql(source),
        _ => {}
    }

    let spec = spec_for(grammar);
    let bytes = source.as_bytes();

    let mut parser = Parser::new();
    parser.set_language(&spec.language)?;
    let tree = parser.parse(source, None).ok_or_else(|| {
        anyhow!("und could not read the structure of this file (the parser tree-sitter gave up)")
    })?;

    let mut facts = FileFacts {
        doc: file_doc(tree.root_node(), bytes, spec.hooks),
        loc: Some(count_lines(source)),
        ..FileFacts::default()
    };
    let mut raw_defs: Vec<RawDef> = Vec::new();
    let mut raw_refs: Vec<RawRef> = Vec::new();
    let mut raw_binds: Vec<RawBind> = Vec::new();

    let mut cursor = QueryCursor::new();
    let mut matches = cursor.matches(&spec.query, tree.root_node(), bytes);
    while let Some(m) = matches.next() {
        let mut outer: Option<(Role, Node)> = None;
        let mut name: Option<Node> = None;
        let mut receiver: Option<Node> = None;
        let mut type_name: Option<Node> = None;
        let mut owner: Option<Node> = None;
        for capture in m.captures() {
            match spec.roles[capture.index as usize] {
                Role::Name => name = Some(capture.node),
                Role::Receiver => receiver = Some(capture.node),
                Role::TypeName => type_name = Some(capture.node),
                Role::Owner => owner = Some(capture.node),
                Role::Ignored => {}
                role => outer = Some((role, capture.node)),
            }
        }
        let Some((role, node)) = outer else { continue };

        match role {
            Role::Def(kind, toplevel_only) => {
                let Some(name) = name else { continue };
                let (exported, default_export) = (spec.hooks.export_state)(node, bytes);
                raw_defs.push(RawDef {
                    def: Def {
                        name: text(name, bytes).to_string(),
                        kind,
                        parent: None,
                        start_line: line_of(node.start_position().row),
                        end_line: line_of(node.end_position().row),
                        exported,
                        default_export,
                        signature: signature_of(node, bytes),
                        doc: spec
                            .hooks
                            .doc
                            .and_then(|inside| inside(node, bytes))
                            .or_else(|| doc_comment(node, bytes, spec.hooks)),
                        owner: (spec.hooks.receiver_type)(node, bytes),
                        returns: (spec.hooks.returns)(node, bytes),
                        stage: None,
                    },
                    start_byte: node.start_byte(),
                    end_byte: node.end_byte(),
                    toplevel_only,
                });
            }
            Role::Ref(kind) => {
                let Some(name) = name else { continue };
                let name_text = text(name, bytes);
                // <div> is an HTML tag, <Button> is a component.
                if kind == RefKind::Jsx && !name_text.starts_with(|c: char| c.is_uppercase()) {
                    continue;
                }
                let receiver = receiver.map(|r| (spec.hooks.receiver)(r, bytes));
                raw_refs.push(RawRef {
                    r: Ref {
                        name: name_text.to_string(),
                        kind,
                        receiver,
                        line: line_of(node.start_position().row),
                        in_def: None,
                        owner: owner
                            .and_then(|o| (spec.hooks.type_name)(o, bytes))
                            .map(|path| path.rsplit("::").next().unwrap_or(&path).to_string()),
                    },
                    byte: node.start_byte(),
                });
            }
            Role::Bind(field) => {
                let (Some(name), Some(type_node)) = (name, type_name) else {
                    continue;
                };
                let Some(type_name) = (spec.hooks.type_name)(type_node, bytes) else {
                    continue;
                };
                raw_binds.push(RawBind {
                    bind: VarType {
                        name: text(name, bytes).to_string(),
                        type_name,
                        in_def: None,
                        field,
                    },
                    byte: name.start_byte(),
                });
            }
            Role::ImportStmt | Role::ImportRequire | Role::ImportDynamic | Role::ExportStmt => {
                (spec.hooks.on_import_or_export)(role, node, bytes, &mut facts);
            }
            Role::Name | Role::Receiver | Role::TypeName | Role::Owner | Role::Ignored => {}
        }
    }

    // Put definitions in file order, outer before inner. When two query
    // patterns matched the same piece of code (a Python function inside a
    // class matches both "function" and "method"), the more specific kind
    // comes first and is the one that is kept.
    let rank = |raw: &RawDef| match raw.def.kind {
        DefKind::Method => 0,
        DefKind::Class | DefKind::Interface | DefKind::Enum => 1,
        DefKind::Function => 2,
        DefKind::Type => 3,
        DefKind::NotebookSection => 4,
    };
    raw_defs.sort_by(|a, b| {
        a.start_byte
            .cmp(&b.start_byte)
            .then(b.end_byte.cmp(&a.end_byte))
            .then(rank(a).cmp(&rank(b)))
    });
    raw_defs.dedup_by(|b, a| a.start_byte == b.start_byte && a.end_byte == b.end_byte);

    // Drop "top level only" definitions that turned out to be nested.
    let parents = assign_parents(&raw_defs);
    let mut kept: Vec<RawDef> = Vec::with_capacity(raw_defs.len());
    for (raw, parent) in raw_defs.into_iter().zip(parents) {
        if raw.toplevel_only && parent.is_some() {
            continue;
        }
        kept.push(raw);
    }
    let parents = assign_parents(&kept);

    // For each reference and each typed variable, find the innermost
    // definition that contains it.
    let innermost_def = |byte: usize| {
        kept.iter()
            .enumerate()
            .filter(|(_, d)| d.start_byte <= byte && byte < d.end_byte)
            .min_by_key(|(_, d)| d.end_byte - d.start_byte)
            .map(|(i, _)| i)
    };
    for raw in &mut raw_refs {
        raw.r.in_def = innermost_def(raw.byte);
    }
    for raw in &mut raw_binds {
        raw.bind.in_def = innermost_def(raw.byte);
    }
    // Web addresses: the requests the code sends and the ones it answers.
    for raw in http::find(grammar, tree.root_node(), bytes) {
        let mut found = raw.found;
        found.in_def = innermost_def(raw.byte);
        if raw.answered {
            facts.routes.push(found);
        } else {
            facts.requests.push(found);
        }
    }
    // The commands of a command-line tool, and the code that runs each.
    let tie = |raw: commands::RawHandler| match raw {
        commands::RawHandler::At(byte) => innermost_def(byte).map(CommandHandler::Def),
        commands::RawHandler::Inline { byte, first, last } => Some(CommandHandler::Inline {
            def: innermost_def(byte),
            first_line: first,
            last_line: last,
        }),
        commands::RawHandler::Named {
            name,
            qualifier,
            line,
            byte,
        } => Some(CommandHandler::Named {
            name,
            qualifier,
            line,
            in_def: innermost_def(byte),
        }),
    };
    let found = commands::find(grammar, tree.root_node(), bytes);
    facts.commands_left_out = found.left_out;
    for raw in found.commands {
        let Some(handler) = tie(raw.handler) else {
            facts.commands_left_out += 1;
            continue;
        };
        facts.commands.push(CliCommand {
            name: raw.name,
            line: raw.line,
            handler,
        });
    }
    if grammar == Grammar::Go {
        facts.cobra = commands::cobra(tree.root_node(), bytes).map(|raw| CobraFacts {
            literals: raw
                .literals
                .into_iter()
                .map(|literal| CobraLiteral {
                    names: literal.names,
                    word: literal.word,
                    line: literal.line,
                    handler: literal.handler.and_then(&tie),
                })
                .collect(),
            adds: raw.adds,
            runs: raw.runs,
        });
    }
    // Data kept in memory, and the functions that read or change it.
    let (raw_data, raw_uses) =
        data::find(grammar, tree.root_node(), bytes, spec.hooks, &facts.imports);
    let defined = |parent: Option<usize>, name: &str| {
        kept.iter()
            .zip(&parents)
            .any(|(raw, &def_parent)| def_parent == parent && raw.def.name == name)
    };
    for raw in raw_data {
        let mut found = raw.data;
        if raw.in_class {
            // A static belongs to a class at the top level of the file.
            found.parent = innermost_def(raw.byte).filter(|&class| {
                parents[class].is_none() && kept[class].def.kind == DefKind::Class
            });
            if found.parent.is_none() {
                continue;
            }
        }
        // A function or class of the same name is what the name means.
        let taken = defined(found.parent, &found.name)
            || facts
                .data
                .iter()
                .any(|other| other.parent == found.parent && other.name == found.name);
        if !taken {
            facts.data.push(found);
        }
    }
    for raw in raw_uses {
        let mut found = raw.found;
        found.in_def = innermost_def(raw.byte);
        let in_function = found
            .in_def
            .is_some_and(|def| matches!(kept[def].def.kind, DefKind::Function | DefKind::Method));
        // One use of each kind per function is enough: the first.
        let seen = facts.data_uses.iter().any(|other| {
            other.in_def == found.in_def
                && other.name == found.name
                && other.qualifier == found.qualifier
                && other.access == found.access
        });
        if in_function && !seen {
            facts.data_uses.push(found);
        }
    }

    if grammar == Grammar::Python {
        let (raw_data_files, sys_paths) =
            python::extract_data_and_sys_paths(tree.root_node(), bytes);
        facts.data_files = raw_data_files
            .into_iter()
            .map(|raw| DataFileRef {
                path: raw.path,
                access: raw.access,
                line: raw.line,
                in_def: innermost_def(raw.byte),
            })
            .collect();
        facts.python_sys_paths = sys_paths;
    }

    raw_binds.sort_by_key(|raw| raw.byte);
    raw_binds.dedup_by(|b, a| a.byte == b.byte && a.bind.field == b.bind.field);
    facts.var_types = raw_binds.into_iter().map(|raw| raw.bind).collect();

    facts.defs = kept
        .into_iter()
        .zip(parents)
        .map(|(raw, parent)| Def { parent, ..raw.def })
        .collect();
    facts.refs = raw_refs.into_iter().map(|raw| raw.r).collect();
    facts.imports.sort_by_key(|i| i.line);
    Ok(facts)
}

/// `defs` must be sorted by start (outer before inner). Returns, for each
/// definition, the index of the definition directly around it.
fn assign_parents(defs: &[RawDef]) -> Vec<Option<usize>> {
    let mut parents = Vec::with_capacity(defs.len());
    let mut stack: Vec<usize> = Vec::new();
    for (i, def) in defs.iter().enumerate() {
        while let Some(&top) = stack.last() {
            if defs[top].end_byte <= def.start_byte {
                stack.pop();
            } else {
                break;
            }
        }
        parents.push(stack.last().copied());
        stack.push(i);
    }
    parents
}

// ---------------------------------------------------------------------------
// Small helpers shared by all languages
// ---------------------------------------------------------------------------

/// The object of a member call, in the short form the linker understands.
/// `this`, `super` and plain names are kept. `this.field` is kept.
/// `new Cart()` becomes `new:Cart`. Anything more complex becomes an empty
/// string, meaning "unknown object".
fn receiver_text(node: Node, bytes: &[u8]) -> String {
    match node.kind() {
        "this" | "super" | "identifier" | "self" => text(node, bytes).to_string(),
        "new_expression" => match node.child_by_field_name("constructor") {
            Some(class) if class.kind() == "identifier" => format!("new:{}", text(class, bytes)),
            _ => String::new(),
        },
        "parenthesized_expression" => match node.named_child(0) {
            Some(inner) => receiver_text(inner, bytes),
            None => String::new(),
        },
        "member_expression" => {
            let object = node.child_by_field_name("object");
            let property = node.child_by_field_name("property");
            match (object, property) {
                (Some(object), Some(property)) if object.kind() == "this" => {
                    format!("this.{}", text(property, bytes))
                }
                _ => String::new(),
            }
        }
        _ => String::new(),
    }
}

/// `Hooks::type_name` for languages whose query captures the type's name
/// itself.
pub(crate) fn plain_type_name(node: Node, bytes: &[u8]) -> Option<String> {
    Some(text(node, bytes).to_string())
}

/// `Hooks::receiver_type` and `Hooks::returns` for languages that write
/// methods inside their class and whose return types we do not read.
pub(crate) fn nothing(_node: Node, _bytes: &[u8]) -> Option<String> {
    None
}

pub(crate) fn text<'a>(node: Node, bytes: &'a [u8]) -> &'a str {
    node.utf8_text(bytes).unwrap_or("")
}

/// Tree-sitter rows start at 0. People count lines from 1.
pub(crate) fn line_of(row: usize) -> u32 {
    row as u32 + 1
}

/// The text of a string literal without its quotes.
pub(crate) fn string_value(node: Node, bytes: &[u8]) -> String {
    text(node, bytes)
        .trim_matches(|c| c == '"' || c == '\'' || c == '`')
        .to_string()
}

pub(crate) fn truncate(s: &str, max_chars: usize) -> String {
    match s.char_indices().nth(max_chars) {
        Some((index, _)) => format!("{}…", &s[..index]),
        None => s.to_string(),
    }
}

/// The header of a definition: everything before its body, on one line.
/// `function add(a: number, b: number) { ... }` gives
/// `function add(a: number, b: number)`.
fn signature_of(node: Node, bytes: &[u8]) -> String {
    // Most definitions have a `body` field. For `const f = () => { ... }`
    // the body belongs to the arrow function stored in the `value` field.
    let body = node.child_by_field_name("body").or_else(|| {
        node.child_by_field_name("value")
            .and_then(|value| value.child_by_field_name("body"))
    });
    let header = match body {
        Some(body) if body.start_byte() > node.start_byte() => {
            std::str::from_utf8(&bytes[node.start_byte()..body.start_byte()]).unwrap_or("")
        }
        // No body (for example a type alias): use the first line.
        _ => text(node, bytes).lines().next().unwrap_or(""),
    };
    let one_line = header.split_whitespace().collect::<Vec<_>>().join(" ");
    let trimmed = one_line
        .trim_end_matches('{')
        .trim_end()
        .trim_end_matches("=>")
        .trim_end()
        .trim_end_matches(':')
        .trim_end();
    truncate(trimmed, 200)
}

/// The comment written directly above a definition.
fn doc_comment(node: Node, bytes: &[u8], hooks: &Hooks) -> Option<String> {
    // Step out of wrappers so that the comment above `export function f`
    // is found even though the function node starts after `export`.
    let mut anchor = node;
    while let Some(parent) = anchor.parent() {
        if hooks.wrapper_kinds.contains(&parent.kind()) {
            anchor = parent;
        } else {
            break;
        }
    }

    let mut lines: Vec<String> = Vec::new();
    let mut next_start_row = anchor.start_position().row;
    let mut sibling = anchor.prev_sibling();
    while let Some(comment) = sibling {
        if hooks.skip_kinds.contains(&comment.kind()) {
            next_start_row = comment.start_position().row;
            sibling = comment.prev_sibling();
            continue;
        }
        if !hooks.comment_kinds.contains(&comment.kind()) {
            break;
        }
        // Stop at a blank line between the comment and the code.
        if comment.end_position().row + 1 < next_start_row {
            break;
        }
        lines.insert(0, clean_comment(text(comment, bytes)));
        next_start_row = comment.start_position().row;
        sibling = comment.prev_sibling();
    }

    let joined = lines.join(" ");
    let joined = joined.trim();
    if joined.is_empty() {
        None
    } else {
        Some(truncate(joined, 300))
    }
}

/// Strip comment markers: `//`, `/** */`, leading `*`, `#`.
/// Words that mark a comment as a license or a note for a tool, not a
/// description of the file.
const NOT_A_DESCRIPTION: &[&str] = &[
    "copyright",
    "license",
    "licence",
    "spdx",
    "all rights reserved",
    "eslint",
    "prettier",
    "@ts-",
    "tslint",
    "jshint",
    "biome-ignore",
    "istanbul",
    "@flow",
    "@jest-environment",
    "do not edit",
    "generated",
    "pylint",
    "mypy:",
    "noqa",
    "coding:",
    "type: ignore",
    "clippy",
    "rustfmt",
    "go:build",
    "+build",
    "nolint",
    "use strict",
    "use client",
    "use server",
];

/// Statements that open a file. A comment right above one of these
/// describes the file, not the statement.
const FILE_HEADER_KINDS: &[&str] = &[
    "package_clause",
    "package_declaration",
    "package_header",
    "import_statement",
    "import_from_statement",
    "future_import_statement",
    "import_declaration",
    "import",
    "use_declaration",
    "using_directive",
    "namespace_definition",
    "namespace_declaration",
    "file_scoped_namespace_declaration",
    "preproc_include",
    "extern_crate_declaration",
];

/// What a file says about itself: the comment at its very top (or, in
/// Python, the text literal there). `None` if the first comment belongs
/// to a function or class, or is a license or a note for a tool.
fn file_doc(root: Node, bytes: &[u8], hooks: &Hooks) -> Option<String> {
    let mut cursor = root.walk();
    let children: Vec<Node> = root.children(&mut cursor).collect();
    let is_comment = |node: &Node| hooks.comment_kinds.contains(&node.kind());

    let mut index = 0;
    // A license is often followed by the real description, so a few
    // comment blocks are tried.
    for _ in 0..3 {
        let first = children.get(index)?;
        if matches!(
            first.kind(),
            "hash_bang_line" | "shebang" | "inner_attribute_item"
        ) {
            index += 1;
            continue;
        }
        // Python: `"""What this module does."""` as the first statement.
        if first.kind() == "expression_statement" {
            let string = first
                .named_child(0)
                .filter(|node| node.kind() == "string")?;
            let mut inner = string.walk();
            let content: String = string
                .named_children(&mut inner)
                .filter(|part| part.kind() == "string_content")
                .map(|part| text(part, bytes))
                .collect();
            return description_from(content.lines());
        }
        if !is_comment(first) {
            return None;
        }

        // The comments on the lines that follow belong to the same block.
        let mut last = index;
        while let Some(next) = children.get(last + 1) {
            if is_comment(next)
                && next.start_position().row <= children[last].end_position().row + 1
            {
                last += 1;
            } else {
                break;
            }
        }
        let block = &children[index..=last];
        let first_text = text(*first, bytes);
        // `//!` and `/*!` are how Rust marks a comment about the file.
        let about_file = first_text.starts_with("//!") || first_text.starts_with("/*!");
        let stands_alone = children
            .get(last + 1)
            .is_none_or(|next| next.start_position().row > children[last].end_position().row + 1);
        let opens_file = children
            .get(last + 1)
            .is_some_and(|next| FILE_HEADER_KINDS.contains(&next.kind()));
        if about_file || stands_alone || opens_file {
            let found = description_from(block.iter().flat_map(|node| text(*node, bytes).lines()));
            if found.is_some() {
                return found;
            }
        } else {
            // The comment sits on a function or class: it is that one's.
            return None;
        }
        index = last + 1;
    }
    None
}

/// The first paragraph of a comment as one line, unless it is a license
/// or a note for a tool.
fn description_from<'a>(lines: impl Iterator<Item = &'a str>) -> Option<String> {
    let mut words: Vec<String> = Vec::new();
    for line in lines {
        let clean = clean_comment(line);
        if clean.is_empty() {
            if words.is_empty() {
                continue;
            }
            break;
        }
        words.push(clean);
    }
    let paragraph = words.join(" ");
    let lowered = paragraph.to_lowercase();
    // A description is a sentence. One word is a label or a marker.
    if !paragraph.contains(' ') || NOT_A_DESCRIPTION.iter().any(|word| lowered.contains(word)) {
        return None;
    }
    Some(truncate(&paragraph, 300))
}

fn clean_comment(raw: &str) -> String {
    raw.lines()
        .map(|line| {
            line.trim()
                .trim_start_matches("/**")
                .trim_start_matches("/*")
                .trim_start_matches("///")
                .trim_start_matches("//!")
                .trim_start_matches("//")
                .trim_start_matches('#')
                .trim_end_matches("*/")
                .trim()
                .trim_start_matches('*')
                .trim()
        })
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests;
