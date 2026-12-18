//! Zero-extra-dependency extractor for single-file web components:
//! Vue (`.vue`), Svelte (`.svelte`), and Astro (`.astro`).
//!
//! Extracts embedded `<script>` blocks (and Astro's `--- ... ---` frontmatter),
//! preserves exact 1-based line offsets, and feeds each block into the existing
//! TypeScript/JavaScript tree-sitter extractor. Also records PascalCase
//! component usages (`<Layout>`, `<MyButton />`) from the template/markup so
//! component render edges link end-to-end.

use anyhow::Result;

use super::{count_lines, extract, truncate};
use crate::lang::Grammar;
use crate::model::{CommandHandler, FileFacts, Ref, RefKind};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SfcKind {
    Vue,
    Svelte,
    Astro,
}

struct ScriptBlock<'a> {
    code: &'a str,
    /// Number of `\n` characters before `code` starts in the original file.
    line_offset: usize,
    grammar: Grammar,
}

pub(crate) fn extract_sfc(kind: SfcKind, source: &str) -> Result<FileFacts> {
    let mut blocks: Vec<ScriptBlock<'_>> = Vec::new();
    let mut markup_start = 0usize;

    if kind == SfcKind::Astro {
        if let Some((fm_code, fm_start, after_fm)) = extract_astro_frontmatter(source) {
            blocks.push(ScriptBlock {
                code: fm_code,
                line_offset: count_newlines(&source[..fm_start]),
                grammar: Grammar::TypeScript,
            });
            markup_start = after_fm;
        }
    }

    let script_spans = find_script_blocks(source, markup_start);
    for span in &script_spans {
        if let Some(grammar) = span.grammar {
            blocks.push(ScriptBlock {
                code: &source[span.body_start..span.body_end],
                line_offset: count_newlines(&source[..span.body_start]),
                grammar,
            });
        }
    }

    let mut merged = FileFacts {
        loc: Some(count_lines(source)),
        ..FileFacts::default()
    };

    for block in blocks {
        if block.code.trim().is_empty() {
            continue;
        }
        let mut padded = String::with_capacity(block.line_offset + block.code.len());
        for _ in 0..block.line_offset {
            padded.push('\n');
        }
        padded.push_str(block.code);
        let sub = extract(block.grammar, &padded)?;
        merge_facts(&mut merged, sub);
    }

    if merged.doc.is_none() {
        merged.doc = leading_html_comment(source);
    }

    // Collect PascalCase component usages from markup outside frontmatter,
    // <script>, <style>, and HTML comments.
    let style_spans = find_tag_blocks(source, markup_start, "style");
    let mut excluded: Vec<(usize, usize)> = Vec::new();
    if markup_start > 0 {
        excluded.push((0, markup_start));
    }
    for s in &script_spans {
        excluded.push((s.tag_start, s.tag_end));
    }
    for (s, e) in style_spans {
        excluded.push((s, e));
    }
    collect_template_components(source, &excluded, &mut merged.refs);

    merged.imports.sort_by_key(|i| i.line);
    Ok(merged)
}

fn count_newlines(s: &str) -> usize {
    count_newlines_bytes(s.as_bytes())
}

fn count_newlines_bytes(bytes: &[u8]) -> usize {
    bytes.iter().filter(|&&b| b == b'\n').count()
}

fn find_bytes(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || haystack.len() < needle.len() {
        return None;
    }
    haystack.windows(needle.len()).position(|w| w == needle)
}

/// Extracts Astro frontmatter delimited by `---` lines at the top of the file.
/// Returns `(frontmatter_code, code_start_byte, after_closing_fence_byte)`.
fn extract_astro_frontmatter(source: &str) -> Option<(&str, usize, usize)> {
    let bytes = source.as_bytes();
    let mut pos = 0usize;
    if source.starts_with('\u{feff}') {
        pos = 3;
    }
    // Skip leading blank lines / spaces before the opening `---`.
    while pos < bytes.len() && matches!(bytes[pos], b' ' | b'\t' | b'\r' | b'\n') {
        pos += 1;
    }
    let rest = &source[pos..];
    if !rest.starts_with("---") {
        return None;
    }
    let first_line_end = rest.find('\n').map(|i| pos + i + 1)?;
    let opening_line = source[pos..first_line_end].trim();
    if opening_line != "---" {
        return None;
    }
    let code_start = first_line_end;
    let mut cursor = code_start;
    while cursor < source.len() {
        let next_nl = source[cursor..]
            .find('\n')
            .map(|i| cursor + i)
            .unwrap_or(source.len());
        let line = source[cursor..next_nl].trim();
        if line == "---" {
            let after_fence = (next_nl + 1).min(source.len());
            return Some((&source[code_start..cursor], code_start, after_fence));
        }
        if next_nl == source.len() {
            break;
        }
        cursor = next_nl + 1;
    }
    None
}

struct ScriptSpan {
    tag_start: usize,
    body_start: usize,
    body_end: usize,
    tag_end: usize,
    grammar: Option<Grammar>,
}

fn find_script_blocks(source: &str, from: usize) -> Vec<ScriptSpan> {
    let mut out = Vec::new();
    let bytes = source.as_bytes();
    let mut i = from;
    while i < bytes.len() {
        // Skip HTML comments so commented-out <script> tags are ignored.
        if bytes[i..].starts_with(b"<!--") {
            if let Some(end) = find_bytes(&bytes[i + 4..], b"-->") {
                i += 4 + end + 3;
                continue;
            }
            break;
        }
        if bytes[i] == b'<' && matches_tag_name(bytes, i + 1, b"script") {
            let tag_start = i;
            let Some(open_end) = find_tag_close(bytes, i + 7) else {
                break;
            };
            let attrs = &source[i + 7..open_end];
            // Self-closing `<script src="..." />` has no body.
            if attrs.trim_end().ends_with('/') {
                i = open_end + 1;
                continue;
            }
            let body_start = open_end + 1;
            let Some((body_end, tag_end)) = find_closing_tag(bytes, body_start, b"script") else {
                break;
            };
            let grammar = script_grammar_for_attrs(attrs);
            out.push(ScriptSpan {
                tag_start,
                body_start,
                body_end,
                tag_end,
                grammar,
            });
            i = tag_end;
            continue;
        }
        i += 1;
    }
    out
}

fn find_tag_blocks(source: &str, from: usize, tag: &str) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let bytes = source.as_bytes();
    let tag_bytes = tag.as_bytes();
    let mut i = from;
    while i < bytes.len() {
        if bytes[i..].starts_with(b"<!--") {
            if let Some(end) = find_bytes(&bytes[i + 4..], b"-->") {
                i += 4 + end + 3;
                continue;
            }
            break;
        }
        if bytes[i] == b'<' && matches_tag_name(bytes, i + 1, tag_bytes) {
            let tag_start = i;
            let Some(open_end) = find_tag_close(bytes, i + 1 + tag_bytes.len()) else {
                break;
            };
            let attrs = &source[i + 1 + tag_bytes.len()..open_end];
            if attrs.trim_end().ends_with('/') {
                out.push((tag_start, open_end + 1));
                i = open_end + 1;
                continue;
            }
            let body_start = open_end + 1;
            let Some((_, tag_end)) = find_closing_tag(bytes, body_start, tag_bytes) else {
                break;
            };
            out.push((tag_start, tag_end));
            i = tag_end;
            continue;
        }
        i += 1;
    }
    out
}

fn matches_tag_name(bytes: &[u8], pos: usize, tag: &[u8]) -> bool {
    let Some(slice) = bytes.get(pos..pos + tag.len()) else {
        return false;
    };
    if !slice.eq_ignore_ascii_case(tag) {
        return false;
    }
    match bytes.get(pos + tag.len()) {
        None => true,
        Some(&b) => b.is_ascii_whitespace() || b == b'>' || b == b'/',
    }
}

fn find_tag_close(bytes: &[u8], mut i: usize) -> Option<usize> {
    let mut quote: Option<u8> = None;
    while i < bytes.len() {
        let b = bytes[i];
        if let Some(q) = quote {
            if b == q {
                quote = None;
            }
        } else if b == b'"' || b == b'\'' {
            quote = Some(b);
        } else if b == b'>' {
            return Some(i);
        }
        i += 1;
    }
    None
}

fn find_closing_tag(bytes: &[u8], from: usize, tag: &[u8]) -> Option<(usize, usize)> {
    let mut i = from;
    while i + 2 + tag.len() <= bytes.len() {
        if bytes[i] == b'<'
            && bytes[i + 1] == b'/'
            && matches_tag_name(bytes, i + 2, tag)
        {
            if let Some(close) = bytes[i + 2 + tag.len()..].iter().position(|&b| b == b'>') {
                return Some((i, i + 2 + tag.len() + close + 1));
            }
        }
        i += 1;
    }
    None
}

/// Decides which TS/JS grammar parses a `<script ...>` tag, or `None` for
/// non-code script blocks such as `type="application/ld+json"`.
fn script_grammar_for_attrs(attrs: &str) -> Option<Grammar> {
    let lower = attrs.to_ascii_lowercase();
    if let Some(ty) = extract_attr_value(&lower, "type") {
        let is_js = ty.contains("javascript")
            || ty.contains("typescript")
            || ty == "module"
            || ty == "text/babel";
        if !is_js {
            return None;
        }
    }
    if let Some(lang) = extract_attr_value(&lower, "lang") {
        return match lang {
            "ts" | "typescript" => Some(Grammar::TypeScript),
            "tsx" | "jsx" | "js" | "javascript" => Some(Grammar::Tsx),
            _ => None,
        };
    }
    Some(Grammar::Tsx)
}

fn extract_attr_value<'a>(lower_attrs: &'a str, name: &str) -> Option<&'a str> {
    let mut rest = lower_attrs;
    while let Some(idx) = rest.find(name) {
        let before_ok = idx == 0
            || rest.as_bytes()[idx - 1].is_ascii_whitespace()
            || rest.as_bytes()[idx - 1] == b'/';
        let after = &rest[idx + name.len()..];
        if before_ok {
            let trimmed = after.trim_start();
            if let Some(eq) = trimmed.strip_prefix('=') {
                let eq = eq.trim_start();
                if let Some(quoted) = eq.strip_prefix('"') {
                    return quoted.split('"').next();
                }
                if let Some(quoted) = eq.strip_prefix('\'') {
                    return quoted.split('\'').next();
                }
                return eq.split_whitespace().next();
            }
        }
        rest = after;
    }
    None
}

fn merge_facts(dst: &mut FileFacts, mut src: FileFacts) {
    let def_offset = dst.defs.len();
    if dst.doc.is_none() {
        dst.doc = src.doc.take();
    }
    for def in &mut src.defs {
        if let Some(p) = &mut def.parent {
            *p += def_offset;
        }
    }
    for r in &mut src.refs {
        if let Some(d) = &mut r.in_def {
            *d += def_offset;
        }
    }
    for v in &mut src.var_types {
        if let Some(d) = &mut v.in_def {
            *d += def_offset;
        }
    }
    for req in &mut src.requests {
        if let Some(d) = &mut req.in_def {
            *d += def_offset;
        }
    }
    for route in &mut src.routes {
        if let Some(d) = &mut route.in_def {
            *d += def_offset;
        }
    }
    for data in &mut src.data {
        if let Some(p) = &mut data.parent {
            *p += def_offset;
        }
    }
    for u in &mut src.data_uses {
        if let Some(d) = &mut u.in_def {
            *d += def_offset;
        }
    }
    for cmd in &mut src.commands {
        match &mut cmd.handler {
            CommandHandler::Def(d) => *d += def_offset,
            CommandHandler::Inline { def, .. } | CommandHandler::Named { in_def: def, .. } => {
                if let Some(d) = def {
                    *d += def_offset;
                }
            }
        }
    }
    dst.defs.extend(src.defs);
    dst.imports.extend(src.imports);
    dst.exports.extend(src.exports);
    dst.refs.extend(src.refs);
    dst.var_types.extend(src.var_types);
    dst.requests.extend(src.requests);
    dst.routes.extend(src.routes);
    dst.data.extend(src.data);
    dst.data_uses.extend(src.data_uses);
    dst.commands.extend(src.commands);
    dst.commands_left_out += src.commands_left_out;
}

/// Scans markup outside excluded ranges for PascalCase component tags
/// (`<HeroSection ...>` / `<Layout />`) so Astro, Vue, and Svelte templates
/// link to imported components.
fn collect_template_components(source: &str, excluded: &[(usize, usize)], refs: &mut Vec<Ref>) {
    let bytes = source.as_bytes();
    let mut i = 0usize;
    let mut line: u32 = 1;
    while i < bytes.len() {
        if let Some(&(_, end)) = excluded.iter().find(|&&(s, e)| i >= s && i < e) {
            line += count_newlines_bytes(&bytes[i..end]) as u32;
            i = end;
            continue;
        }
        if bytes[i..].starts_with(b"<!--") {
            if let Some(end) = find_bytes(&bytes[i + 4..], b"-->") {
                let stop = i + 4 + end + 3;
                line += count_newlines_bytes(&bytes[i..stop]) as u32;
                i = stop;
                continue;
            }
            break;
        }
        if bytes[i] == b'\n' {
            line += 1;
            i += 1;
            continue;
        }
        if bytes[i] == b'<' && i + 1 < bytes.len() && bytes[i + 1].is_ascii_uppercase() {
            let start = i + 1;
            let mut end = start + 1;
            while end < bytes.len()
                && (bytes[end].is_ascii_alphanumeric() || bytes[end] == b'_')
            {
                end += 1;
            }
            let boundary_ok = end == bytes.len()
                || matches!(bytes[end], b' ' | b'\t' | b'\r' | b'\n' | b'>' | b'/' | b'.');
            if boundary_ok {
                let name = &source[start..end];
                refs.push(Ref {
                    name: name.to_string(),
                    kind: RefKind::Jsx,
                    receiver: None,
                    line,
                    in_def: None,
                    owner: None,
                });
                i = end;
                continue;
            }
        }
        i += 1;
    }
}

fn leading_html_comment(source: &str) -> Option<String> {
    let trimmed = source.trim_start();
    let rest = trimmed.strip_prefix("<!--")?;
    let body = rest.split("-->").next()?;
    let cleaned = body.split_whitespace().collect::<Vec<_>>().join(" ");
    if cleaned.is_empty() {
        None
    } else {
        Some(truncate(&cleaned, 300))
    }
}
