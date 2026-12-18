//! Extracting JSON objects from agent stdout wrappers/fences and cleaning
//! agent-written prose (stripping terminal escapes, invisible chars, and Markdown).

use std::collections::HashSet;

use serde_json::{Map, Value};

/// The longest answer that is read, in bytes. A real answer is a few
/// thousand; anything far past that is not an answer.
pub const ANSWER_LIMIT: usize = 1 << 20;
/// How many `{` are tried as the start of the answer before giving up, so
/// chatter full of braces cannot make the search slow.
const STARTS_TRIED: usize = 64;

// ---------------------------------------------------------------------------
// Finding the JSON in what an agent printed
// ---------------------------------------------------------------------------

/// The JSON object an agent answered with, the one that has `key`. Agents
/// print it in many ways: inside their own JSON (`result` for Claude Code,
/// `response` for Gemini CLI), as JSON lines (Amp, Codex), in a Markdown
/// code fence, or with sentences around it. `Err` says why none was found.
pub(crate) fn find_answer(text: &str, key: &str) -> Result<Map<String, Value>, String> {
    if text.len() > ANSWER_LIMIT {
        return Err(format!(
            "it has {} bytes; an answer has at most {ANSWER_LIMIT}",
            text.len()
        ));
    }
    let text = unwrap_agent_output(text, key);
    // Inside a code fence first, then the whole text.
    let fenced = fence_inside(&text);
    let mut first_error = None;
    for candidate in fenced.iter().map(String::as_str).chain([text.as_str()]) {
        match first_object_with(candidate, key) {
            Ok(object) => return Ok(object),
            Err(reason) => {
                first_error.get_or_insert(reason);
            }
        }
    }
    Err(first_error.unwrap_or_else(|| "it holds no JSON object".to_string()))
}

/// The text of the answer inside an agent's own JSON wrapper or its JSON
/// lines; the text itself when it has neither.
fn unwrap_agent_output(text: &str, key: &str) -> String {
    let trimmed = text.trim();
    if let Ok(Value::Object(object)) = serde_json::from_str::<Value>(trimmed) {
        if !object.contains_key(key) {
            for field in ["result", "response"] {
                if let Some(Value::String(inner)) = object.get(field) {
                    return inner.clone();
                }
            }
        }
        return trimmed.to_string();
    }
    let lines: Vec<&str> = trimmed
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect();
    let json_lines = lines.len() >= 2
        && lines[0].starts_with('{')
        && serde_json::from_str::<Value>(lines[0]).is_ok();
    if json_lines {
        for line in lines.iter().rev() {
            if let Ok(value) = serde_json::from_str::<Value>(line) {
                if let Some(message) = final_message(&value) {
                    return message.to_string();
                }
            }
        }
    }
    trimmed.to_string()
}

/// The text of a final message among JSON lines, if `value` is one.
fn final_message(value: &Value) -> Option<&str> {
    // Amp and Claude Code's stream: {"type":"result","result":"..."}.
    if value["type"] == "result" {
        if let Some(text) = value["result"].as_str() {
            return Some(text);
        }
    }
    // Codex: {"type":"item.completed","item":{"type":"agent_message","text":"..."}}.
    if value["item"]["type"] == "agent_message" {
        if let Some(text) = value["item"]["text"].as_str() {
            return Some(text);
        }
    }
    // Older Codex: {"msg":{"type":"agent_message","message":"..."}}.
    if value["msg"]["type"] == "agent_message" {
        return value["msg"]["message"].as_str();
    }
    None
}

/// The text inside the first Markdown code fence, if there is one.
fn fence_inside(text: &str) -> Option<String> {
    let start = text.find("```")?;
    let after = &text[start + 3..];
    // The rest of the fence's line is its language: ```json.
    let body = &after[after.find('\n').map_or(after.len(), |at| at + 1)..];
    let end = body.find("```").unwrap_or(body.len());
    Some(body[..end].to_string())
}

/// The first top-level JSON object in `text` that has `key`. Braces inside
/// strings do not count, so sentences with braces around the answer do
/// not break it.
fn first_object_with(text: &str, key: &str) -> Result<Map<String, Value>, String> {
    let quoted = format!("\"{key}\"");
    let mut broken: Option<String> = None;
    let mut at = 0;
    let mut tried = 0;
    while let Some(offset) = text[at..].find('{') {
        let start = at + offset;
        tried += 1;
        if tried > STARTS_TRIED {
            break;
        }
        let Some(end) = balanced_end(text.as_bytes(), start) else {
            if broken.is_none() && text[start..].contains(&quoted) {
                broken = Some(
                    "its JSON ends before its last closing brace; the answer may be cut off"
                        .to_string(),
                );
            }
            at = start + 1;
            continue;
        };
        let piece = &text[start..=end];
        match serde_json::from_str::<Value>(piece) {
            Ok(Value::Object(object)) if object.contains_key(key) => return Ok(object),
            // Another whole object: skip over it, so only top-level ones count.
            Ok(_) => at = end + 1,
            Err(error) => {
                if broken.is_none() && piece.contains(&quoted) {
                    broken = Some(format!("it is not valid JSON: {error}"));
                }
                at = start + 1;
            }
        }
    }
    Err(broken.unwrap_or_else(|| {
        if text.contains('{') {
            format!("it holds no JSON object with \"{key}\"")
        } else {
            "it holds no JSON object".to_string()
        }
    }))
}

/// Where the object that starts at `start` (a `{`) ends, counting braces
/// outside of strings. `None` when it never closes.
fn balanced_end(bytes: &[u8], start: usize) -> Option<usize> {
    let mut depth = 0usize;
    let mut in_string = false;
    let mut escaped = false;
    for (offset, &byte) in bytes[start..].iter().enumerate() {
        if in_string {
            if escaped {
                escaped = false;
            } else if byte == b'\\' {
                escaped = true;
            } else if byte == b'"' {
                in_string = false;
            }
            continue;
        }
        match byte {
            b'"' => in_string = true,
            b'{' => depth += 1,
            b'}' => {
                depth -= 1;
                if depth == 0 {
                    return Some(start + offset);
                }
            }
            _ => {}
        }
    }
    None
}

// ---------------------------------------------------------------------------
// Cleaning the agent's words
// ---------------------------------------------------------------------------

/// One plain line from an agent's text: terminal escape codes and other
/// control signs removed, Markdown marks removed, whitespace collapsed, a
/// period after a single sentence removed, and the first letter small
/// unless the first word is a code name (`code_names`, or a word that
/// looks like code).
pub(crate) fn clean_text(raw: &str, code_names: &HashSet<&str>) -> String {
    let text = strip_controls(raw);
    let text: Vec<String> = text.lines().map(strip_markdown_line).collect();
    let mut text = text
        .join(" ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let one_sentence = [". ", "! ", "? "].iter().all(|end| !text.contains(end));
    if one_sentence && text.ends_with('.') && !text.ends_with("..") {
        text.pop();
    }
    let first = text.split(' ').next().unwrap_or("");
    let bare = first.trim_end_matches([',', ';', ':']);
    let looks_like_code = code_names.contains(bare)
        || bare.contains([
            '_', '(', ')', '.', '#', '/', '<', '>', '[', ']', '{', '}', '=',
        ])
        || bare.chars().skip(1).any(char::is_uppercase)
        || bare.chars().any(|c| c.is_ascii_digit());
    if !looks_like_code {
        let mut chars = text.chars();
        if let Some(c) = chars.next() {
            text = c.to_lowercase().chain(chars).collect();
        }
    }
    text
}

/// `text` without terminal escape codes (`ESC [ ... m`, `ESC ] ... BEL`),
/// without signs that change the direction of text or are invisible, and
/// with every other control sign but the line break turned into a space.
pub fn strip_controls(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\u{1b}' => match chars.next() {
                // A control sequence ends with a sign from `@` to `~`.
                Some('[') => {
                    for c in chars.by_ref() {
                        if ('@'..='~').contains(&c) {
                            break;
                        }
                    }
                }
                // An operating system command ends with BEL or ESC \.
                Some(']') | Some('P') | Some('_') | Some('^') => {
                    while let Some(c) = chars.next() {
                        if c == '\u{7}' {
                            break;
                        }
                        if c == '\u{1b}' {
                            if chars.peek() == Some(&'\\') {
                                chars.next();
                            }
                            break;
                        }
                    }
                }
                _ => {}
            },
            '\u{9b}' => {
                for c in chars.by_ref() {
                    if ('@'..='~').contains(&c) {
                        break;
                    }
                }
            }
            '\n' => out.push('\n'),
            '\u{200b}'..='\u{200f}'
            | '\u{202a}'..='\u{202e}'
            | '\u{2060}'..='\u{2069}'
            | '\u{feff}' => {}
            c if c.is_control() => out.push(' '),
            c => out.push(c),
        }
    }
    out
}

/// One line without Markdown marks: headings, quotes, list marks, bold,
/// italics, code marks, strike-through, and links (their text is kept).
fn strip_markdown_line(line: &str) -> String {
    let mut line = line.trim_start();
    line = line.trim_start_matches('#');
    line = line.trim_start_matches('>');
    line = line.trim_start();
    for mark in ["- ", "* ", "+ "] {
        if let Some(rest) = line.strip_prefix(mark) {
            line = rest;
            break;
        }
    }
    // [text](address) -> text
    let mut out = String::with_capacity(line.len());
    let mut rest = line;
    while let Some(open) = rest.find('[') {
        let after = &rest[open + 1..];
        let link = after.find("](").and_then(|close| {
            let target = &after[close + 2..];
            target.find(')').map(|end| (close, close + 2 + end + 1))
        });
        match link {
            Some((close, end)) => {
                out.push_str(&rest[..open]);
                out.push_str(&after[..close]);
                rest = &after[end..];
            }
            None => {
                out.push_str(&rest[..=open]);
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out.replace("**", "")
        .replace("__", "")
        .replace("~~", "")
        .replace(['*', '`'], "")
}

/// `text` cut to `limit` characters, appending `…` when longer.
pub(super) fn cut(text: &str, limit: usize) -> String {
    match text.char_indices().nth(limit) {
        Some((end, _)) => format!("{}…", &text[..end]),
        None => text.to_string(),
    }
}
