//! Tree-sitter syntax highlighting for Rust, TypeScript, TSX, Python, and Go,
//! converting source lines into `gpui::StyledText` with `HighlightStyle` runs
//! mapped strictly to `ThemeTokens` colors (zero hardcoded hexes).

use std::cell::RefCell;
use std::ops::Range;
use std::sync::LazyLock;

use gpui::{rgb, HighlightStyle, StyledText};
use tree_sitter::{Language, Node, Parser};

use crate::theme::ThemeTokens;

/// Supported syntax highlighting grammars matching `und-core`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HighlightLang {
    Rust,
    TypeScript,
    Tsx,
    Python,
    Go,
    Plain,
}

impl HighlightLang {
    pub fn from_path(path: &str) -> Self {
        let lower = path.to_ascii_lowercase();
        let ext = lower.rsplit_once('.').map(|(_, ext)| ext).unwrap_or("");
        match ext {
            "rs" => Self::Rust,
            "tsx" | "jsx" => Self::Tsx,
            "ts" | "mts" | "cts" | "js" | "mjs" | "cjs" => Self::TypeScript,
            "py" | "pyi" => Self::Python,
            "go" => Self::Go,
            _ => Self::Plain,
        }
    }
}

/// Semantic syntax category mapped directly to `ThemeTokens`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SyntaxToken {
    Keyword,
    String,
    Function,
    Type,
    Comment,
    Plain,
}

impl SyntaxToken {
    pub fn color(self, theme: &ThemeTokens) -> u32 {
        match self {
            Self::Keyword => theme.syntax_keyword,
            Self::String => theme.syntax_string,
            Self::Function => theme.syntax_function,
            Self::Type => theme.syntax_type,
            Self::Comment => theme.syntax_comment,
            Self::Plain => theme.syntax_code,
        }
    }
}

/// Pre-parsed highlighted document holding per-line byte ranges and token kinds.
#[derive(Debug, Clone)]
pub struct HighlightedDocument {
    pub lines: Vec<HighlightedLine>,
}

/// One 1-based line of source code and its non-overlapping sorted token spans.
#[derive(Debug, Clone)]
pub struct HighlightedLine {
    pub line_number: u32,
    pub text: String,
    pub spans: Vec<(Range<usize>, SyntaxToken)>,
}

impl HighlightedLine {
    /// Builds a GPUI `StyledText` element colored strictly from `theme`.
    pub fn styled_text(&self, theme: &ThemeTokens) -> StyledText {
        self.styled_text_truncated(usize::MAX, theme)
    }

    /// Builds a GPUI `StyledText` element cleanly truncated at `max_chars` with
    /// an ASCII `...` ellipsis so monospaced lines never clip mid-glyph.
    pub fn styled_text_truncated(&self, max_chars: usize, theme: &ThemeTokens) -> StyledText {
        let (display_text, max_byte) = truncate_line_text(&self.text, max_chars);
        let highlights: Vec<(Range<usize>, HighlightStyle)> = self
            .spans
            .iter()
            .filter_map(|(range, token)| {
                if *token == SyntaxToken::Plain || range.start >= max_byte {
                    return None;
                }
                let end = range.end.min(max_byte);
                if range.start < end
                    && display_text.is_char_boundary(range.start)
                    && display_text.is_char_boundary(end)
                {
                    Some((
                        range.start..end,
                        HighlightStyle {
                            color: Some(rgb(token.color(theme)).into()),
                            ..HighlightStyle::default()
                        },
                    ))
                } else {
                    None
                }
            })
            .collect();
        StyledText::new(display_text).with_highlights(highlights)
    }
}

fn truncate_line_text(text: &str, max_chars: usize) -> (String, usize) {
    if max_chars == usize::MAX || text.chars().count() <= max_chars {
        return (text.to_string(), text.len());
    }
    let keep = max_chars.saturating_sub(3);
    let cut_byte = text
        .char_indices()
        .nth(keep)
        .map(|(idx, _)| idx)
        .unwrap_or(text.len());
    let mut out = String::with_capacity(cut_byte + 3);
    out.push_str(&text[..cut_byte]);
    out.push_str("...");
    (out, cut_byte)
}

static LANG_RUST: LazyLock<Language> = LazyLock::new(|| tree_sitter_rust::LANGUAGE.into());
static LANG_TS: LazyLock<Language> =
    LazyLock::new(|| tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into());
static LANG_TSX: LazyLock<Language> = LazyLock::new(|| tree_sitter_typescript::LANGUAGE_TSX.into());
static LANG_PYTHON: LazyLock<Language> = LazyLock::new(|| tree_sitter_python::LANGUAGE.into());
static LANG_GO: LazyLock<Language> = LazyLock::new(|| tree_sitter_go::LANGUAGE.into());

fn language_for(lang: HighlightLang) -> Option<&'static Language> {
    match lang {
        HighlightLang::Rust => Some(&LANG_RUST),
        HighlightLang::TypeScript => Some(&LANG_TS),
        HighlightLang::Tsx => Some(&LANG_TSX),
        HighlightLang::Python => Some(&LANG_PYTHON),
        HighlightLang::Go => Some(&LANG_GO),
        HighlightLang::Plain => None,
    }
}

/// Parses `source` once with tree-sitter and returns per-line syntax spans.
pub fn highlight_source(path: &str, source: &str) -> HighlightedDocument {
    let lang = HighlightLang::from_path(path);
    let raw_spans = parse_spans(lang, source);
    slice_spans_into_lines(source, &raw_spans)
}

/// Convenience helper for highlighting a single snippet into `StyledText`.
#[allow(dead_code)]
pub fn highlight_line_styled(path: &str, line: &str, theme: &ThemeTokens) -> StyledText {
    let doc = highlight_source(path, line);
    match doc.lines.first() {
        Some(first) => first.styled_text(theme),
        None => StyledText::new(line.to_string()),
    }
}

thread_local! {
    static PARSER_CACHE: RefCell<(Parser, Option<HighlightLang>)> =
        RefCell::new((Parser::new(), None));
}

fn parse_spans(lang: HighlightLang, source: &str) -> Vec<(Range<usize>, SyntaxToken)> {
    let Some(ts_lang) = language_for(lang) else {
        return Vec::new();
    };
    let tree = PARSER_CACHE.with(|cache| {
        let mut entry = cache.borrow_mut();
        if entry.1 != Some(lang) {
            if entry.0.set_language(ts_lang).is_err() {
                entry.1 = None;
                return None;
            }
            entry.1 = Some(lang);
        }
        entry.0.parse(source, None)
    });
    let Some(tree) = tree else {
        return Vec::new();
    };

    let bytes = source.as_bytes();
    let mut spans: Vec<(Range<usize>, SyntaxToken)> = Vec::new();
    collect_node_spans(tree.root_node(), bytes, lang, &mut spans);
    normalize_spans(spans, source)
}

fn collect_node_spans(
    node: Node,
    bytes: &[u8],
    lang: HighlightLang,
    out: &mut Vec<(Range<usize>, SyntaxToken)>,
) {
    let kind = node.kind();

    // Whole-subtree leaf categories: emit once and skip descending into children.
    if is_comment_kind(kind) {
        push_if_nonempty(out, node.byte_range(), SyntaxToken::Comment);
        return;
    }
    if is_string_kind(kind) {
        push_if_nonempty(out, node.byte_range(), SyntaxToken::String);
        return;
    }

    if node.child_count() == 0 {
        let token = classify_leaf(node, bytes, lang);
        if token != SyntaxToken::Plain {
            push_if_nonempty(out, node.byte_range(), token);
        }
        return;
    }

    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        collect_node_spans(child, bytes, lang, out);
    }
}

fn push_if_nonempty(
    out: &mut Vec<(Range<usize>, SyntaxToken)>,
    range: Range<usize>,
    token: SyntaxToken,
) {
    if range.start < range.end {
        out.push((range, token));
    }
}

fn is_comment_kind(kind: &str) -> bool {
    matches!(
        kind,
        "comment" | "line_comment" | "block_comment" | "doc_comment"
    )
}

fn is_string_kind(kind: &str) -> bool {
    matches!(
        kind,
        "string"
            | "string_literal"
            | "raw_string_literal"
            | "char_literal"
            | "template_string"
            | "interpreted_string_literal"
            | "rune_literal"
    )
}

fn classify_leaf(node: Node, bytes: &[u8], lang: HighlightLang) -> SyntaxToken {
    let kind = node.kind();
    let text = node.utf8_text(bytes).unwrap_or("");
    if text.is_empty() {
        return SyntaxToken::Plain;
    }

    if matches!(
        kind,
        "type_identifier"
            | "primitive_type"
            | "predefined_type"
            | "builtin_type"
            | "type_parameter"
    ) {
        return SyntaxToken::Type;
    }

    if matches!(
        kind,
        "true" | "false" | "null" | "undefined" | "none" | "this" | "super" | "self" | "crate"
    ) || matches!(
        kind,
        "mutable_specifier" | "visibility_modifier" | "boolean_literal"
    ) {
        return SyntaxToken::Keyword;
    }

    // Unnamed keyword tokens emitted directly by tree-sitter grammars.
    if !node.is_named() && is_keyword_word(text, lang) {
        return SyntaxToken::Keyword;
    }

    // Inspect parent context for function names, calls, JSX tags, and types.
    if let Some(parent) = node.parent() {
        let pkind = parent.kind();
        if is_function_name_position(node, parent, pkind) {
            return SyntaxToken::Function;
        }
        if is_jsx_component_tag(node, parent, pkind, text) {
            return SyntaxToken::Type;
        }
        if matches!(
            pkind,
            "type_annotation"
                | "generic_type"
                | "scoped_type_identifier"
                | "struct_item"
                | "enum_item"
                | "trait_item"
                | "class_declaration"
                | "interface_declaration"
                | "type_alias_declaration"
                | "class_definition"
                | "type_spec"
        ) && parent
            .child_by_field_name("name")
            .is_some_and(|n| n.id() == node.id())
        {
            return SyntaxToken::Type;
        }
    }

    // Well-known language keywords that some grammars parse as named identifiers.
    if is_keyword_word(text, lang) {
        return SyntaxToken::Keyword;
    }

    // PascalCase identifiers in Rust/TS/Go are overwhelmingly types or components.
    if matches!(
        kind,
        "identifier" | "property_identifier" | "field_identifier"
    ) && looks_like_type_name(text)
    {
        return SyntaxToken::Type;
    }

    SyntaxToken::Plain
}

fn is_function_name_position(node: Node, parent: Node, pkind: &str) -> bool {
    if matches!(
        pkind,
        "function_item"
            | "function_signature_item"
            | "function_declaration"
            | "method_definition"
            | "function_definition"
            | "method_declaration"
    ) && parent
        .child_by_field_name("name")
        .is_some_and(|n| n.id() == node.id())
    {
        return true;
    }

    if pkind == "macro_invocation"
        && parent
            .child_by_field_name("macro")
            .is_some_and(|n| n.id() == node.id())
    {
        return true;
    }

    if matches!(pkind, "call_expression" | "call")
        && parent
            .child_by_field_name("function")
            .is_some_and(|n| n.id() == node.id())
    {
        return true;
    }

    // Method calls like `api.rehearse()` or `self.render()`.
    if matches!(
        pkind,
        "member_expression" | "field_expression" | "attribute" | "selector_expression"
    ) {
        let is_rhs = parent
            .child_by_field_name("property")
            .or_else(|| parent.child_by_field_name("field"))
            .or_else(|| parent.child_by_field_name("attribute"))
            .is_some_and(|n| n.id() == node.id());
        if is_rhs
            && parent
                .parent()
                .is_some_and(|gp| matches!(gp.kind(), "call_expression" | "call"))
        {
            return true;
        }
    }

    false
}

fn is_jsx_component_tag(node: Node, parent: Node, pkind: &str, text: &str) -> bool {
    if !matches!(
        pkind,
        "jsx_opening_element" | "jsx_closing_element" | "jsx_self_closing_element"
    ) {
        return false;
    }
    parent
        .child_by_field_name("name")
        .is_some_and(|n| n.id() == node.id())
        && text.chars().next().is_some_and(char::is_alphabetic)
}

fn looks_like_type_name(text: &str) -> bool {
    let mut chars = text.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    first.is_ascii_uppercase() && chars.any(|c| c.is_ascii_lowercase())
}

fn is_keyword_word(word: &str, lang: HighlightLang) -> bool {
    match lang {
        HighlightLang::Rust => matches!(
            word,
            "as" | "async"
                | "await"
                | "break"
                | "const"
                | "continue"
                | "crate"
                | "dyn"
                | "else"
                | "enum"
                | "extern"
                | "false"
                | "fn"
                | "for"
                | "if"
                | "impl"
                | "in"
                | "let"
                | "loop"
                | "match"
                | "mod"
                | "move"
                | "mut"
                | "pub"
                | "ref"
                | "return"
                | "self"
                | "Self"
                | "static"
                | "struct"
                | "super"
                | "trait"
                | "true"
                | "type"
                | "unsafe"
                | "use"
                | "where"
                | "while"
        ),
        HighlightLang::TypeScript | HighlightLang::Tsx => matches!(
            word,
            "as" | "async"
                | "await"
                | "break"
                | "case"
                | "catch"
                | "class"
                | "const"
                | "continue"
                | "default"
                | "delete"
                | "do"
                | "else"
                | "enum"
                | "export"
                | "extends"
                | "false"
                | "finally"
                | "for"
                | "from"
                | "function"
                | "if"
                | "implements"
                | "import"
                | "in"
                | "instanceof"
                | "interface"
                | "let"
                | "new"
                | "null"
                | "of"
                | "private"
                | "protected"
                | "public"
                | "readonly"
                | "return"
                | "static"
                | "super"
                | "switch"
                | "this"
                | "throw"
                | "true"
                | "try"
                | "type"
                | "typeof"
                | "undefined"
                | "var"
                | "void"
                | "while"
                | "yield"
        ),
        HighlightLang::Python => matches!(
            word,
            "and"
                | "as"
                | "assert"
                | "async"
                | "await"
                | "break"
                | "class"
                | "continue"
                | "def"
                | "del"
                | "elif"
                | "else"
                | "except"
                | "False"
                | "finally"
                | "for"
                | "from"
                | "global"
                | "if"
                | "import"
                | "in"
                | "is"
                | "lambda"
                | "None"
                | "nonlocal"
                | "not"
                | "or"
                | "pass"
                | "raise"
                | "return"
                | "True"
                | "try"
                | "while"
                | "with"
                | "yield"
        ),
        HighlightLang::Go => matches!(
            word,
            "break"
                | "case"
                | "chan"
                | "const"
                | "continue"
                | "default"
                | "defer"
                | "else"
                | "fallthrough"
                | "false"
                | "for"
                | "func"
                | "go"
                | "goto"
                | "if"
                | "import"
                | "interface"
                | "map"
                | "nil"
                | "package"
                | "range"
                | "return"
                | "select"
                | "struct"
                | "switch"
                | "true"
                | "type"
                | "var"
        ),
        HighlightLang::Plain => false,
    }
}

/// Sorts spans by start offset and guarantees strictly non-overlapping valid
/// UTF-8 byte ranges inside `source`.
fn normalize_spans(
    mut spans: Vec<(Range<usize>, SyntaxToken)>,
    source: &str,
) -> Vec<(Range<usize>, SyntaxToken)> {
    spans.sort_by_key(|(r, _)| (r.start, r.end));
    let mut clean: Vec<(Range<usize>, SyntaxToken)> = Vec::with_capacity(spans.len());
    let mut cursor = 0usize;
    for (range, token) in spans {
        let start = range.start.max(cursor).min(source.len());
        let end = range.end.min(source.len());
        if start < end && source.is_char_boundary(start) && source.is_char_boundary(end) {
            clean.push((start..end, token));
            cursor = end;
        }
    }
    clean
}

/// Splits whole-file byte spans into per-line local spans (1-based line numbers).
fn slice_spans_into_lines(
    source: &str,
    spans: &[(Range<usize>, SyntaxToken)],
) -> HighlightedDocument {
    let mut lines = Vec::new();
    let mut span_idx = 0usize;
    let mut offset = 0usize;

    for (idx, raw_line) in source.split('\n').enumerate() {
        let line_len_with_cr = raw_line.len();
        let trimmed_line = raw_line.strip_suffix('\r').unwrap_or(raw_line);
        let line_start = offset;
        let line_end = offset + trimmed_line.len();

        while span_idx < spans.len() && spans[span_idx].0.end <= line_start {
            span_idx += 1;
        }

        let mut line_spans = Vec::new();
        let mut probe = span_idx;
        while probe < spans.len() && spans[probe].0.start < line_end {
            let (ref range, token) = spans[probe];
            let local_start = range.start.saturating_sub(line_start);
            let local_end = range.end.min(line_end).saturating_sub(line_start);
            if local_start < local_end
                && trimmed_line.is_char_boundary(local_start)
                && trimmed_line.is_char_boundary(local_end)
            {
                line_spans.push((local_start..local_end, token));
            }
            if range.end <= line_end {
                probe += 1;
            } else {
                break;
            }
        }

        lines.push(HighlightedLine {
            line_number: idx as u32 + 1,
            text: trimmed_line.to_string(),
            spans: line_spans,
        });

        offset += line_len_with_cr + 1;
    }

    // Avoid an artificial trailing blank line if the file ended with `\n`.
    if source.ends_with('\n') && lines.last().is_some_and(|l| l.text.is_empty()) {
        lines.pop();
    }

    HighlightedDocument { lines }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::ThemeTokens;

    fn tokens_on_line(doc: &HighlightedDocument, line_no: u32) -> Vec<(String, SyntaxToken)> {
        let line = doc
            .lines
            .iter()
            .find(|l| l.line_number == line_no)
            .expect("line exists");
        line.spans
            .iter()
            .map(|(r, t)| (line.text[r.clone()].to_string(), *t))
            .collect()
    }

    #[test]
    fn highlights_rust_keywords_types_functions_strings_and_comments() {
        let src = "// load config\npub fn load_user(id: String) -> User {\n    let msg = \"ok\";\n    fetch(id)\n}\n";
        let doc = highlight_source("crates/core/src/store.rs", src);
        assert_eq!(doc.lines.len(), 5);

        let l1 = tokens_on_line(&doc, 1);
        assert_eq!(
            l1,
            vec![("// load config".to_string(), SyntaxToken::Comment)]
        );

        let l2 = tokens_on_line(&doc, 2);
        assert!(l2.contains(&("pub".to_string(), SyntaxToken::Keyword)));
        assert!(l2.contains(&("fn".to_string(), SyntaxToken::Keyword)));
        assert!(l2.contains(&("load_user".to_string(), SyntaxToken::Function)));
        assert!(l2.contains(&("String".to_string(), SyntaxToken::Type)));
        assert!(l2.contains(&("User".to_string(), SyntaxToken::Type)));

        let l3 = tokens_on_line(&doc, 3);
        assert!(l3.contains(&("let".to_string(), SyntaxToken::Keyword)));
        assert!(l3.contains(&("\"ok\"".to_string(), SyntaxToken::String)));

        let l4 = tokens_on_line(&doc, 4);
        assert!(l4.contains(&("fetch".to_string(), SyntaxToken::Function)));
    }

    #[test]
    fn highlights_tsx_imports_components_and_calls() {
        let src = "import { api } from './api'\nexport function RehearsePanel() {\n  const deck = api.rehearse()\n  return <Dock title='Quiz' />\n}\n";
        let doc = highlight_source("ui/src/RehearsePanel.tsx", src);

        let l1 = tokens_on_line(&doc, 1);
        assert!(l1.contains(&("import".to_string(), SyntaxToken::Keyword)));
        assert!(l1.contains(&("from".to_string(), SyntaxToken::Keyword)));
        assert!(l1.contains(&("'./api'".to_string(), SyntaxToken::String)));

        let l2 = tokens_on_line(&doc, 2);
        assert!(l2.contains(&("export".to_string(), SyntaxToken::Keyword)));
        assert!(l2.contains(&("function".to_string(), SyntaxToken::Keyword)));
        assert!(l2.contains(&("RehearsePanel".to_string(), SyntaxToken::Function)));

        let l3 = tokens_on_line(&doc, 3);
        assert!(l3.contains(&("rehearse".to_string(), SyntaxToken::Function)));

        let l4 = tokens_on_line(&doc, 4);
        assert!(l4.contains(&("Dock".to_string(), SyntaxToken::Type)));
        assert!(l4.contains(&("'Quiz'".to_string(), SyntaxToken::String)));
    }

    #[test]
    fn highlights_python_and_go_cleanly() {
        let py = "# greet\ndef greet(name):\n    return \"hi\"\n";
        let py_doc = highlight_source("scripts/run.py", py);
        assert!(tokens_on_line(&py_doc, 1).contains(&("# greet".to_string(), SyntaxToken::Comment)));
        assert!(tokens_on_line(&py_doc, 2).contains(&("def".to_string(), SyntaxToken::Keyword)));
        assert!(tokens_on_line(&py_doc, 2).contains(&("greet".to_string(), SyntaxToken::Function)));
        assert!(tokens_on_line(&py_doc, 3).contains(&("\"hi\"".to_string(), SyntaxToken::String)));

        let go = "package main\nfunc main() {\n\tfmt.Println(\"ok\")\n}\n";
        let go_doc = highlight_source("cmd/main.go", go);
        assert!(tokens_on_line(&go_doc, 1).contains(&("package".to_string(), SyntaxToken::Keyword)));
        assert!(tokens_on_line(&go_doc, 2).contains(&("func".to_string(), SyntaxToken::Keyword)));
        assert!(tokens_on_line(&go_doc, 2).contains(&("main".to_string(), SyntaxToken::Function)));
        assert!(
            tokens_on_line(&go_doc, 3).contains(&("Println".to_string(), SyntaxToken::Function))
        );
    }

    #[test]
    fn uses_theme_tokens_and_preserves_utf8_boundaries() {
        let src = "// café ✓\nlet s = \"héllo\";\n";
        let doc = highlight_source("src/main.rs", src);
        let dark = ThemeTokens::static_noir();
        let light = ThemeTokens::coastal_linen();

        assert_eq!(SyntaxToken::Keyword.color(&dark), dark.syntax_keyword);
        assert_eq!(SyntaxToken::String.color(&light), light.syntax_string);
        assert_ne!(
            SyntaxToken::Keyword.color(&dark),
            SyntaxToken::Keyword.color(&light)
        );

        // Building StyledText on UTF-8 lines must never panic on char boundaries.
        for line in &doc.lines {
            let _ = line.styled_text(&dark);
            let _ = line.styled_text(&light);
            let _ = line.styled_text_truncated(10, &dark);
        }

        let (trunc, cut_byte) =
            truncate_line_text("import { useEffect, useRef } from 'react';", 20);
        assert_eq!(trunc.chars().count(), 20);
        assert!(trunc.ends_with("..."));
        assert_eq!(cut_byte, 17);
    }
}
