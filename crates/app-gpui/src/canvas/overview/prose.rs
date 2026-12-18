//! Plain-English text sanitization, sentence splitting, and Story prose cleanup.

use super::OverviewPartCard;

/// How two parts are linked, as the small line under "How Web app talks
/// to Server": the answer to that title. It holds no name of a part (the
/// title has both) and no timing.
pub(super) fn link_words(has_request: bool, code_links: usize) -> String {
    if has_request {
        "they talk with web requests".to_string()
    } else if code_links == 1 {
        "1 place in the code connects them".to_string()
    } else {
        format!("{code_links} places in the code connect them")
    }
}

/// `"the web app"`, but `"backend/"` for a part named after its folder.
pub(super) fn with_the(name: &str) -> String {
    if name.ends_with('/') {
        name.to_string()
    } else {
        format!("the {name}")
    }
}

pub(super) fn strip_trailing_parens(text: &str) -> String {
    let trimmed = text.trim();
    if let Some(open) = trimmed.rfind(" (") {
        if trimmed.ends_with(')') && open > 0 {
            return trimmed[..open].trim().to_string();
        }
    }
    trimmed.to_string()
}

/// Removes inline parenthetical path disambiguators like ` (crates/app-gpui)` from
/// generated tour sentences so copy stays free of parenthetical tags.
pub(super) fn strip_inline_path_parens(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(open) = rest.find(" (") {
        out.push_str(&rest[..open]);
        let after_open = &rest[open + 2..];
        if let Some(close) = after_open.find(')') {
            let inside = &after_open[..close];
            if inside.contains('/') || inside.contains('_') || inside.contains('-') {
                rest = &after_open[close + 1..];
                continue;
            }
            out.push_str(" (");
            out.push_str(inside);
            out.push(')');
            rest = &after_open[close + 1..];
        } else {
            out.push_str(&rest[open..]);
            rest = "";
            break;
        }
    }
    out.push_str(rest);
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub(super) fn split_clean_sentences(text: &str) -> Vec<String> {
    let chars: Vec<char> = text.chars().collect();
    let mut out = Vec::new();
    let mut current = String::new();
    for (idx, &ch) in chars.iter().enumerate() {
        current.push(ch);
        let next = chars.get(idx + 1).copied();
        let is_sentence_end =
            matches!(ch, '!' | '?') || (ch == '.' && next.is_none_or(char::is_whitespace));
        if is_sentence_end {
            let trimmed = current.trim();
            if trimmed.len() >= 12 {
                out.push(trimmed.to_string());
                current.clear();
            }
        }
    }
    let tail = current.trim();
    if !tail.is_empty() {
        out.push(tail.to_string());
    }
    out
}

pub(super) fn lowercase_sentence_start(text: &str) -> String {
    let trimmed = text.trim();
    let mut chars = trimmed.chars();
    let Some(first) = chars.next() else {
        return String::new();
    };
    if !first.is_uppercase() {
        return trimmed.to_string();
    }
    let first_word = trimmed.split_whitespace().next().unwrap_or("");
    // Preserve acronyms (API, HTTP, CLI) and code paths/identifiers (App.tsx, FastAPI).
    let rest_has_upper_or_code = first_word
        .chars()
        .skip(1)
        .any(|c| c.is_uppercase() || matches!(c, '.' | '/' | '_' | '-'));
    if rest_has_upper_or_code {
        return trimmed.to_string();
    }
    let mut out = String::with_capacity(trimmed.len());
    for ch in first.to_lowercase() {
        out.push(ch);
    }
    out.push_str(chars.as_str());
    out
}

pub(super) fn concise_two_sentences(text: &str) -> String {
    let sentences = split_clean_sentences(text);
    if sentences.is_empty() {
        return lowercase_sentence_start(text);
    }
    // The app's texts end without a period: the last sentence of the two
    // may still have the one that stood between it and the next.
    let joined = sentences
        .into_iter()
        .take(2)
        .map(|s| lowercase_sentence_start(&s))
        .collect::<Vec<_>>()
        .join(" ");
    let joined = joined.trim_end_matches('.');
    let clipped = if joined.chars().count() <= 240 {
        joined.to_string()
    } else {
        let mut clipped: String = joined.chars().take(236).collect();
        if let Some(space) = clipped.rfind(' ') {
            clipped.truncate(space);
        }
        clipped.trim_end_matches([',', '.']).to_string()
    };
    lowercase_sentence_start(&clipped)
}

/// Cleans a single Story 30-second summary bullet into plain lowercase prose,
/// stripping trailing periods, parenthetical paths, and robotic folder phrasing.
pub(super) fn clean_story_bullet(
    text: &str,
    project_name: &str,
    parts: &[OverviewPartCard],
) -> String {
    let sanitized = strip_inline_path_parens(&sanitize_plain_text(text));
    let trimmed = sanitized.trim().trim_end_matches('.');
    let natural = strip_robotic_folder_filler(trimmed, project_name, parts);
    lowercase_sentence_start(natural.trim().trim_end_matches('.'))
}

/// Replaces robotic `"code in X/"` and `"X/ starts in X/file"` boilerplate with
/// plain conversational English grounded in the project's real parts.
pub(super) fn strip_robotic_folder_filler(
    text: &str,
    project_name: &str,
    parts: &[OverviewPartCard],
) -> String {
    let mut result = text.trim().to_string();

    // 1. `"modules/ starts in modules/superstar_moves.py"` ->
    //    `"the modules code starts in superstar_moves.py"`.
    if let Some(starts_pos) = result.to_ascii_lowercase().find("/ starts in ") {
        let folder = result[..starts_pos]
            .trim()
            .trim_end_matches('/')
            .rsplit('/')
            .next()
            .unwrap_or("")
            .trim();
        let after = result[starts_pos + "/ starts in ".len()..].trim();
        let clean_path = after.trim_end_matches('.');
        if !folder.is_empty() && !clean_path.is_empty() {
            let file_name = clean_path.rsplit('/').next().unwrap_or(clean_path);
            let folder_prefix = format!("{folder}/");
            if clean_path.starts_with(&folder_prefix) || clean_path.contains('/') {
                return format!("the {folder} code starts in {file_name}");
            }
            return format!("the {folder} code starts in {clean_path}");
        }
    }

    // 2. Pure `"It has code in modules/"` manifest-less filler.
    let lower = result.to_ascii_lowercase();
    if lower.contains("has code in ") && lower.contains('/') {
        let names: Vec<String> = parts
            .iter()
            .map(|p| p.name.trim_end_matches('/').to_string())
            .filter(|n| !n.is_empty())
            .collect();
        if !names.is_empty() {
            return format!(
                "{project_name} brings together {} mapped straight from the code",
                names.join(", ")
            );
        }
        return format!("{project_name} is mapped straight from its source files and connections");
    }

    // 3. Inline `"and code in modules/"` / `"code in modules/"` inside mixed sentences
    //    like `"It has a notebook made with Jupyter and code in modules/"`.
    let mut search_from = 0usize;
    while search_from < result.len() {
        let Some(rel_pos) = result[search_from..].to_ascii_lowercase().find("code in ") else {
            break;
        };
        let pos = search_from + rel_pos;
        let after_start = pos + "code in ".len();
        let after = &result[after_start..];
        let token_len = after
            .find(|c: char| c.is_whitespace() || matches!(c, ',' | ';' | '.'))
            .unwrap_or(after.len());
        let token = &after[..token_len];
        let folder = token.trim_end_matches('/');
        if token.ends_with('/') && !folder.is_empty() {
            let replacement = format!("supporting code in {folder}");
            let next_pos = pos + replacement.len();
            result.replace_range(pos..after_start + token_len, &replacement);
            search_from = next_pos;
        } else {
            search_from = after_start + token_len;
        }
    }

    lowercase_sentence_start(&result)
}

/// Removes backticks and any banned UI glyphs (em-dash, middot, dots, squares, arrows).
pub fn sanitize_plain_text(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        match ch {
            '`' => {}
            '\u{2014}' | '\u{2013}' => out.push_str(", "),
            '\u{00B7}' | '\u{25CF}' | '\u{25A1}' | '\u{2190}' | '\u{2192}' | '\u{21B5}' => {
                out.push(' ');
            }
            _ => out.push(ch),
        }
    }
    let collapsed = out.split_whitespace().collect::<Vec<_>>().join(" ");
    collapsed
        .replace(" ,", ",")
        .replace("<-", " ")
        .replace("->", " ")
}
