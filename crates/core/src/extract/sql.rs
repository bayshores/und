//! Zero-extra-dependency structured extractor for SQL (`.sql`) files.
//!
//! Recognizes tables, views, materialized views, indexes, functions,
//! procedures, triggers, and types as definitions, and captures table
//! references (`REFERENCES`, `FROM`, `JOIN`, `INTO`, `UPDATE`, `ALTER TABLE`,
//! `ON`) so database schemas show up as real linked symbols in the graph.

use anyhow::Result;

use super::{count_lines, truncate};
use crate::model::{Def, DefKind, FileFacts, Ref, RefKind};

#[derive(Debug, Clone)]
struct Token {
    text: String,
    upper: String,
    line: u32,
    is_ident: bool,
}

pub(crate) fn extract_sql(source: &str) -> Result<FileFacts> {
    let mut facts = FileFacts {
        doc: leading_sql_comment(source),
        loc: Some(count_lines(source)),
        ..FileFacts::default()
    };

    let tokens = tokenize(source);
    let lines: Vec<&str> = source.lines().collect();

    // Split token stream into `;`-delimited statements.
    let mut start = 0usize;
    while start < tokens.len() {
        let mut end = start;
        while end < tokens.len() && tokens[end].text != ";" {
            end += 1;
        }
        let stmt = &tokens[start..end];
        if !stmt.is_empty() {
            let start_line = stmt[0].line;
            let end_line = stmt[stmt.len() - 1].line;
            extract_statement(stmt, start_line, end_line, &lines, &mut facts);
        }
        start = end + 1;
    }

    Ok(facts)
}

fn extract_statement(
    stmt: &[Token],
    start_line: u32,
    end_line: u32,
    lines: &[&str],
    facts: &mut FileFacts,
) {
    let first = stmt[0].upper.as_str();
    let mut current_def: Option<usize> = None;
    let mut own_table: Option<String> = None;

    if first == "CREATE" {
        if let Some((kind, name, sig_end_idx)) = parse_create_header(stmt) {
            let doc = comment_above(lines, start_line);
            let signature = build_signature(stmt, sig_end_idx);
            let def_idx = facts.defs.len();
            facts.defs.push(Def {
                name: name.clone(),
                kind,
                parent: None,
                start_line,
                end_line,
                exported: true,
                default_export: false,
                signature,
                doc,
                owner: None,
                returns: None,
                stage: None,
            });
            current_def = Some(def_idx);
            own_table = Some(name);
        }
    } else if first == "ALTER" {
        if let Some((target, line)) = parse_alter_table_target(stmt) {
            facts.refs.push(Ref {
                name: target,
                kind: RefKind::Call,
                receiver: None,
                line,
                in_def: None,
                owner: None,
            });
        }
    }

    // Scan the statement for table references:
    // REFERENCES t, FROM t, JOIN t, INTO t, UPDATE t, and ON t (for INDEX/TRIGGER).
    let is_index_or_trigger = first == "CREATE"
        && stmt
            .iter()
            .take(6)
            .any(|t| matches!(t.upper.as_str(), "INDEX" | "TRIGGER"));

    let mut i = 0usize;
    while i < stmt.len() {
        let word = stmt[i].upper.as_str();
        let ref_kind = match word {
            "REFERENCES" => Some(RefKind::Extends),
            "FROM" | "JOIN" | "INTO" | "UPDATE" => Some(RefKind::Call),
            "ON" if is_index_or_trigger => Some(RefKind::Call),
            _ => None,
        };
        if let Some(kind) = ref_kind {
            if let Some((table, next_i)) = read_table_name(stmt, i + 1) {
                let is_self = own_table
                    .as_deref()
                    .is_some_and(|own| own.eq_ignore_ascii_case(&table));
                if !is_self {
                    facts.refs.push(Ref {
                        name: table,
                        kind,
                        receiver: None,
                        line: stmt[i].line,
                        in_def: current_def,
                        owner: None,
                    });
                }
                i = next_i;
                continue;
            }
        }
        i += 1;
    }
}

fn parse_create_header(stmt: &[Token]) -> Option<(DefKind, String, usize)> {
    let mut i = 1usize;
    // Skip `OR REPLACE`
    if stmt.get(i).is_some_and(|t| t.upper == "OR")
        && stmt.get(i + 1).is_some_and(|t| t.upper == "REPLACE")
    {
        i += 2;
    }
    // Skip optional modifiers
    while let Some(tok) = stmt.get(i) {
        if matches!(
            tok.upper.as_str(),
            "TEMP"
                | "TEMPORARY"
                | "UNLOGGED"
                | "EXTERNAL"
                | "GLOBAL"
                | "LOCAL"
                | "MATERIALIZED"
                | "UNIQUE"
                | "RECURSIVE"
                | "CONSTRAINT"
        ) {
            i += 1;
        } else {
            break;
        }
    }
    let obj_kind = stmt.get(i)?.upper.as_str();
    let def_kind = match obj_kind {
        "TABLE" => DefKind::Class,
        "VIEW" => DefKind::Interface,
        "FUNCTION" | "PROCEDURE" | "TRIGGER" => DefKind::Function,
        "INDEX" | "TYPE" | "DOMAIN" => DefKind::Type,
        _ => return None,
    };
    i += 1;
    if stmt.get(i).is_some_and(|t| t.upper == "CONCURRENTLY") {
        i += 1;
    }
    if stmt.get(i).is_some_and(|t| t.upper == "IF")
        && stmt.get(i + 1).is_some_and(|t| t.upper == "NOT")
        && stmt.get(i + 2).is_some_and(|t| t.upper == "EXISTS")
    {
        i += 3;
    }
    let (name, next_i) = read_qualified_name(stmt, i)?;
    Some((def_kind, name, next_i))
}

fn parse_alter_table_target(stmt: &[Token]) -> Option<(String, u32)> {
    let mut i = 1usize;
    if !stmt.get(i).is_some_and(|t| t.upper == "TABLE") {
        return None;
    }
    i += 1;
    if stmt.get(i).is_some_and(|t| t.upper == "IF")
        && stmt.get(i + 1).is_some_and(|t| t.upper == "EXISTS")
    {
        i += 2;
    }
    if stmt.get(i).is_some_and(|t| t.upper == "ONLY") {
        i += 1;
    }
    let line = stmt.get(i)?.line;
    let (name, _) = read_qualified_name(stmt, i)?;
    Some((name, line))
}

fn read_table_name(stmt: &[Token], mut i: usize) -> Option<(String, usize)> {
    if stmt.get(i).is_some_and(|t| t.upper == "ONLY") {
        i += 1;
    }
    let (name, next_i) = read_qualified_name(stmt, i)?;
    if is_sql_non_table_keyword(&name) {
        return None;
    }
    Some((name, next_i))
}

/// Reads `name` or `schema.name` (stripping the schema prefix and identifier quotes).
fn read_qualified_name(stmt: &[Token], mut i: usize) -> Option<(String, usize)> {
    let tok = stmt.get(i)?;
    if !tok.is_ident {
        return None;
    }
    let mut name = strip_ident_quotes(&tok.text);
    i += 1;
    while stmt.get(i).is_some_and(|t| t.text == ".") {
        if let Some(next) = stmt.get(i + 1).filter(|t| t.is_ident) {
            name = strip_ident_quotes(&next.text);
            i += 2;
        } else {
            break;
        }
    }
    if name.is_empty() {
        None
    } else {
        Some((name, i))
    }
}

fn strip_ident_quotes(s: &str) -> String {
    s.trim_matches(|c| matches!(c, '"' | '`' | '[' | ']'))
        .to_string()
}

fn is_sql_non_table_keyword(name: &str) -> bool {
    matches!(
        name.to_ascii_uppercase().as_str(),
        "SELECT"
            | "VALUES"
            | "LATERAL"
            | "UNNEST"
            | "GENERATE_SERIES"
            | "JSON_TABLE"
            | "DUAL"
            | "DEFAULT"
            | "NULL"
            | "TRUE"
            | "FALSE"
            | "CASE"
            | "WHEN"
            | "THEN"
            | "ELSE"
            | "END"
            | "WHERE"
            | "SET"
            | "AS"
            | "ON"
            | "USING"
            | "NEW"
            | "OLD"
            | "CURRENT_TIMESTAMP"
            | "CURRENT_DATE"
    )
}

fn build_signature(stmt: &[Token], sig_end_idx: usize) -> String {
    let take = sig_end_idx.min(stmt.len());
    let joined = stmt[..take]
        .iter()
        .map(|t| t.text.as_str())
        .collect::<Vec<_>>()
        .join(" ")
        .replace(" . ", ".");
    truncate(&joined, 200)
}

fn tokenize(source: &str) -> Vec<Token> {
    let bytes = source.as_bytes();
    let mut tokens = Vec::new();
    let mut i = 0usize;
    let mut line: u32 = 1;

    while i < bytes.len() {
        let b = bytes[i];
        if b == b'\n' {
            line += 1;
            i += 1;
            continue;
        }
        if b.is_ascii_whitespace() {
            i += 1;
            continue;
        }
        // Line comment: `-- ...`
        if b == b'-' && bytes.get(i + 1) == Some(&b'-') {
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        // Block comment: `/* ... */`
        if b == b'/' && bytes.get(i + 1) == Some(&b'*') {
            i += 2;
            while i + 1 < bytes.len() && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                if bytes[i] == b'\n' {
                    line += 1;
                }
                i += 1;
            }
            i = (i + 2).min(bytes.len());
            continue;
        }
        // Single-quoted string literal
        if b == b'\'' {
            i += 1;
            while i < bytes.len() {
                if bytes[i] == b'\n' {
                    line += 1;
                }
                if bytes[i] == b'\'' {
                    if bytes.get(i + 1) == Some(&b'\'') {
                        i += 2;
                        continue;
                    }
                    i += 1;
                    break;
                }
                i += 1;
            }
            continue;
        }
        // Quoted identifier: `"foo"`, `` `foo` ``, `[foo]`
        if matches!(b, b'"' | b'`' | b'[') {
            let close = if b == b'[' { b']' } else { b };
            let start = i;
            let tok_line = line;
            i += 1;
            while i < bytes.len() && bytes[i] != close {
                if bytes[i] == b'\n' {
                    line += 1;
                }
                i += 1;
            }
            if i < bytes.len() {
                i += 1;
            }
            let text = source[start..i].to_string();
            let upper = text.to_ascii_uppercase();
            tokens.push(Token {
                text,
                upper,
                line: tok_line,
                is_ident: true,
            });
            continue;
        }
        // Punctuation tokens we care about
        if matches!(b, b';' | b'.' | b'(' | b')' | b',') {
            let s = (b as char).to_string();
            tokens.push(Token {
                upper: s.clone(),
                text: s,
                line,
                is_ident: false,
            });
            i += 1;
            continue;
        }
        // Unquoted identifier or keyword
        if b.is_ascii_alphabetic() || b == b'_' {
            let start = i;
            while i < bytes.len()
                && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_' || bytes[i] == b'$')
            {
                i += 1;
            }
            let text = source[start..i].to_string();
            let upper = text.to_ascii_uppercase();
            tokens.push(Token {
                text,
                upper,
                line,
                is_ident: true,
            });
            continue;
        }
        i += 1;
    }

    tokens
}

fn comment_above(lines: &[&str], start_line: u32) -> Option<String> {
    if start_line <= 1 {
        return None;
    }
    let mut collected = Vec::new();
    let mut idx = (start_line - 2) as isize;
    while idx >= 0 {
        let trimmed = lines.get(idx as usize)?.trim();
        if let Some(body) = trimmed.strip_prefix("--") {
            let text = body.trim();
            if !text.is_empty() {
                collected.push(text.to_string());
            }
            idx -= 1;
        } else {
            break;
        }
    }
    if collected.is_empty() {
        return None;
    }
    collected.reverse();
    Some(truncate(&collected.join(" "), 300))
}

fn leading_sql_comment(source: &str) -> Option<String> {
    let mut collected = Vec::new();
    let mut saw_blank_after = false;
    for line in source.lines() {
        let trimmed = line.trim();
        if let Some(body) = trimmed.strip_prefix("--") {
            let text = body.trim();
            if !text.is_empty() {
                collected.push(text.to_string());
            }
        } else if trimmed.is_empty() {
            if !collected.is_empty() {
                saw_blank_after = true;
                break;
            }
        } else {
            break;
        }
    }
    if saw_blank_after && !collected.is_empty() {
        Some(truncate(&collected.join(" "), 300))
    } else {
        None
    }
}
