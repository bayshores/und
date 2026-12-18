//! Candidate visual artifact discovery in a project tree (README links and
//! visual folders), without opening or decoding image files.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use crate::manifest::is_readme;
use crate::path_text;
use crate::und_folder::read_plain;
use crate::view::GraphIndex;
use crate::walk::{project_walker, to_posix};

use super::{CANDIDATE_LIMIT, FILE_LIMIT};

/// The largest README file `candidates` reads when looking for image links, in bytes.
const README_LIMIT: u64 = 1 << 20;
/// Maximum number of README files scanned per project (shallowest first).
const MAX_README_FILES: usize = 64;
/// Upper bound on bytes scanned inside a single Markdown link or HTML tag.
const MAX_LINK_SCAN: usize = 4096;

/// PNG, JPEG and WebP files already in the project at `root` that look
/// like visual artifacts (screenshots, plots, figures, diagrams): at most
/// `CANDIDATE_LIMIT`, allowed by the scan's ignore rules, ordinary files
/// (never links) of at most `FILE_LIMIT` bytes, either referenced in any
/// non-symlink README (top-level or nested, capped at `MAX_README_FILES`),
/// named with `"screen"`, or stored under `plots/`, `figures/`, `screenshots/`,
/// `docs/`, or `assets/` (skipping tiny icon/logo/favicon noise in `assets/`).
///
/// Candidate image files are never opened or decoded here — only their
/// paths and file metadata are checked. Validation and decoding happen
/// only later if the person confirms a candidate and passes it to `add`.
///
/// Results are deduplicated and ordered deterministically: README-linked
/// images first, then explicitly named screen/plot/figure images, then
/// `docs/`/`assets/` visuals, sorted by relative path within each tier.
pub fn candidates(root: &Path, _index: &GraphIndex) -> Vec<PathBuf> {
    let mut readme_files: Vec<(String, PathBuf)> = Vec::new();
    let mut images: Vec<(String, PathBuf)> = Vec::new();

    for entry in project_walker(root) {
        let Ok(entry) = entry else { continue };
        if entry.depth() == 0 {
            continue;
        }
        let Some(file_type) = entry.file_type() else {
            continue;
        };
        if file_type.is_symlink() || !file_type.is_file() {
            continue;
        }
        let path = entry.path();
        let Ok(relative) = path.strip_prefix(root) else {
            continue;
        };
        let rel_posix = to_posix(relative);
        if rel_posix.is_empty() {
            continue;
        }

        let file_name = rel_posix.rsplit('/').next().unwrap_or(&rel_posix);
        if is_readme(file_name) {
            readme_files.push((rel_posix, path.to_path_buf()));
            continue;
        }

        if !is_candidate_image_ext(path) {
            continue;
        }
        // Check metadata without following links and without opening the image file.
        let Ok(meta) = std::fs::symlink_metadata(path) else {
            continue;
        };
        if meta.file_type().is_symlink() || !meta.is_file() || meta.len() > FILE_LIMIT {
            continue;
        }
        images.push((rel_posix, path.to_path_buf()));
    }

    let mut readme_targets: HashSet<String> = HashSet::new();
    readme_files.sort_by(|a, b| {
        a.0.matches('/')
            .count()
            .cmp(&b.0.matches('/').count())
            .then_with(|| a.0.cmp(&b.0))
    });
    readme_files.truncate(MAX_README_FILES);
    for (rel_readme, readme) in readme_files {
        let readme_dir = rel_readme.rsplit_once('/').map_or("", |(dir, _)| dir);
        if let Ok(Some(bytes)) = read_plain(&readme, README_LIMIT) {
            if let Ok(text) = String::from_utf8(bytes) {
                for target in extract_readme_image_targets(&text) {
                    if let Some(normalized) = normalize_readme_target(readme_dir, &target) {
                        readme_targets.insert(normalized);
                    }
                }
            }
        }
    }

    let mut matched: Vec<(u8, String, PathBuf)> = images
        .into_iter()
        .filter_map(|(rel_posix, path)| {
            let tier = if readme_targets.contains(&rel_posix) {
                Some(0)
            } else if is_direct_visual_path(&rel_posix) {
                Some(1)
            } else if is_visual_folder_path(&rel_posix) {
                Some(2)
            } else {
                None
            };
            tier.map(|rank| (rank, rel_posix, path))
        })
        .collect();

    matched.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    matched.dedup_by(|a, b| a.1 == b.1);
    matched.truncate(CANDIDATE_LIMIT);
    matched.into_iter().map(|(_, _, path)| path).collect()
}

fn is_direct_visual_path(rel_posix: &str) -> bool {
    let lower = rel_posix.to_ascii_lowercase();
    if lower.contains("screen") {
        return true;
    }
    lower
        .split('/')
        .rev()
        .skip(1)
        .any(|seg| matches!(seg, "plots" | "figures" | "screenshots" | "charts"))
}

fn is_visual_folder_path(rel_posix: &str) -> bool {
    let lower = rel_posix.to_ascii_lowercase();
    let file_name = lower.rsplit('/').next().unwrap_or(&lower);
    if ["icon", "favicon", "logo", "sprite", "badge", "emoji"]
        .iter()
        .any(|noise| file_name.contains(noise))
    {
        return false;
    }
    lower
        .split('/')
        .rev()
        .skip(1)
        .any(|seg| matches!(seg, "docs" | "assets"))
}

fn is_candidate_image_ext(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| {
            ext.eq_ignore_ascii_case("png")
                || ext.eq_ignore_ascii_case("jpg")
                || ext.eq_ignore_ascii_case("jpeg")
                || ext.eq_ignore_ascii_case("webp")
        })
}

fn extract_readme_image_targets(text: &str) -> Vec<String> {
    let cleaned = strip_html_comments(&strip_fenced_code(text));
    let mut targets = Vec::new();
    extract_markdown_image_targets(&cleaned, &mut targets);
    extract_html_image_targets(&cleaned, &mut targets);
    extract_rst_image_targets(&cleaned, &mut targets);
    targets
}

fn strip_fenced_code(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut fence: Option<(u8, usize)> = None;
    for line in text.lines() {
        let trimmed = line.trim_start_matches(' ');
        if let Some((ch, len)) = fence {
            let count = trimmed.bytes().take_while(|&b| b == ch).count();
            if count >= len && trimmed[count..].trim().is_empty() {
                fence = None;
            }
            continue;
        }
        let first = trimmed.as_bytes().first().copied();
        if matches!(first, Some(b'`' | b'~')) {
            let ch = first.unwrap();
            let count = trimmed.bytes().take_while(|&b| b == ch).count();
            if count >= 3 && (ch == b'~' || !trimmed[count..].contains('`')) {
                fence = Some((ch, count));
                continue;
            }
        }
        out.push_str(line);
        out.push('\n');
    }
    out
}

fn strip_html_comments(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find("<!--") {
        out.push_str(&rest[..start]);
        match rest[start + 4..].find("-->") {
            Some(end) => rest = &rest[start + 4 + end + 3..],
            None => return out,
        }
    }
    out.push_str(rest);
    out
}

fn scan_limit(text: &str, start: usize) -> usize {
    let mut limit = text.len().min(start.saturating_add(MAX_LINK_SCAN));
    while limit > start && !text.is_char_boundary(limit) {
        limit -= 1;
    }
    limit
}

fn collect_markdown_refs(text: &str) -> HashMap<String, String> {
    let mut refs = HashMap::new();
    for line in text.lines() {
        let trimmed = line.trim_start();
        let Some(rest) = trimmed.strip_prefix('[') else {
            continue;
        };
        let Some(close) = rest.find("]:") else {
            continue;
        };
        let label = rest[..close].trim().to_ascii_lowercase();
        if label.is_empty() {
            continue;
        }
        let target_part = rest[close + 2..].trim_start();
        if let Some(target) = parse_ref_destination(target_part) {
            refs.entry(label).or_insert(target);
        }
    }
    refs
}

fn parse_ref_destination(rest: &str) -> Option<String> {
    if let Some(inside) = rest.strip_prefix('<') {
        let close = inside.find('>')?;
        let dest = inside[..close].trim();
        return (!dest.is_empty()).then(|| dest.to_string());
    }
    let dest = rest.split_whitespace().next()?;
    (!dest.is_empty()).then(|| dest.to_string())
}

fn find_closing_bracket(text: &str, start: usize) -> Option<usize> {
    let bytes = text.as_bytes();
    let limit = scan_limit(text, start);
    let mut i = start;
    let mut depth = 1usize;
    while i < limit {
        match bytes[i] {
            b'\\' if bytes.get(i + 1).is_some_and(u8::is_ascii_punctuation) => {
                i += 2;
                continue;
            }
            b'[' => depth += 1,
            b']' => {
                depth -= 1;
                if depth == 0 {
                    return Some(i);
                }
            }
            b'\n'
                if bytes.get(i + 1) == Some(&b'\n')
                    || (bytes.get(i + 1) == Some(&b'\r') && bytes.get(i + 2) == Some(&b'\n')) =>
            {
                return None;
            }
            _ => {}
        }
        i += 1;
    }
    None
}

fn parse_inline_destination(text: &str, start: usize) -> Option<String> {
    let bytes = text.as_bytes();
    let limit = scan_limit(text, start);
    let mut i = start;
    while i < limit && matches!(bytes[i], b' ' | b'\t' | b'\r' | b'\n') {
        i += 1;
    }
    if i >= limit {
        return None;
    }
    if bytes[i] == b'<' {
        let dest_start = i + 1;
        i = dest_start;
        while i < limit && !matches!(bytes[i], b'>' | b'\n' | b'\r') {
            i += 1;
        }
        if i < limit && bytes[i] == b'>' {
            let dest = text[dest_start..i].trim();
            return (!dest.is_empty()).then(|| dest.to_string());
        }
        return None;
    }
    let dest_start = i;
    let mut parens = 0usize;
    while i < limit {
        match bytes[i] {
            b'\\' if i + 1 < limit && bytes[i + 1].is_ascii_punctuation() => {
                i += 2;
                continue;
            }
            b'(' => parens += 1,
            b')' => {
                if parens == 0 {
                    break;
                }
                parens -= 1;
            }
            b' ' | b'\t' | b'\r' | b'\n' => break,
            _ => {}
        }
        i += 1;
    }
    let dest = &text[dest_start..i];
    (!dest.is_empty()).then(|| dest.to_string())
}

fn extract_markdown_image_targets(text: &str, targets: &mut Vec<String>) {
    let refs = collect_markdown_refs(text);
    let bytes = text.as_bytes();
    let mut i = 0;
    while i + 1 < bytes.len() {
        if bytes[i] != b'!' || bytes[i + 1] != b'[' {
            i += 1;
            continue;
        }
        let alt_start = i + 2;
        let Some(alt_end) = find_closing_bracket(text, alt_start) else {
            i += 2;
            continue;
        };
        let after = alt_end + 1;
        match bytes.get(after) {
            Some(b'(') => {
                if let Some(dest) = parse_inline_destination(text, after + 1) {
                    targets.push(dest);
                }
            }
            Some(b'[') => {
                if let Some(label_end) = find_closing_bracket(text, after + 1) {
                    let raw_label = text[after + 1..label_end].trim();
                    let key = if raw_label.is_empty() {
                        text[alt_start..alt_end].trim().to_ascii_lowercase()
                    } else {
                        raw_label.to_ascii_lowercase()
                    };
                    if let Some(dest) = refs.get(&key) {
                        targets.push(dest.clone());
                    }
                }
            }
            _ => {
                let key = text[alt_start..alt_end].trim().to_ascii_lowercase();
                if let Some(dest) = refs.get(&key) {
                    targets.push(dest.clone());
                }
            }
        }
        i += 2;
    }
}

fn extract_html_image_targets(text: &str, targets: &mut Vec<String>) {
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] != b'<' {
            i += 1;
            continue;
        }
        let tag_start = i + 1;
        let is_img = bytes.get(tag_start..tag_start + 3).is_some_and(|s| {
            s.eq_ignore_ascii_case(b"img")
                && bytes
                    .get(tag_start + 3)
                    .is_some_and(u8::is_ascii_whitespace)
        });
        let is_source = !is_img
            && bytes.get(tag_start..tag_start + 6).is_some_and(|s| {
                s.eq_ignore_ascii_case(b"source")
                    && bytes
                        .get(tag_start + 6)
                        .is_some_and(u8::is_ascii_whitespace)
            });
        if !is_img && !is_source {
            i += 1;
            continue;
        }
        let attr_start = tag_start + if is_img { 3 } else { 6 };
        let limit = scan_limit(text, attr_start);
        let mut end = attr_start;
        let mut quote: Option<u8> = None;
        while end < limit {
            let b = bytes[end];
            if let Some(q) = quote {
                if b == q {
                    quote = None;
                }
            } else if b == b'"' || b == b'\'' {
                quote = Some(b);
            } else if b == b'>' {
                break;
            }
            end += 1;
        }
        if end < limit && bytes[end] == b'>' {
            let attrs = &text[attr_start..end];
            if is_img {
                if let Some(src) = html_attr_value(attrs, "src") {
                    targets.push(src);
                }
            } else if let Some(srcset) = html_attr_value(attrs, "srcset") {
                for candidate in srcset.split(',') {
                    if let Some(url) = candidate.split_whitespace().next() {
                        if !url.is_empty() {
                            targets.push(url.to_string());
                        }
                    }
                }
            }
            i = end + 1;
        } else {
            i = attr_start;
        }
    }
}

fn html_attr_value(attrs: &str, wanted: &str) -> Option<String> {
    let bytes = attrs.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        while i < bytes.len() && (bytes[i].is_ascii_whitespace() || bytes[i] == b'/') {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        let name_start = i;
        while i < bytes.len()
            && (bytes[i].is_ascii_alphanumeric() || matches!(bytes[i], b'-' | b'_' | b':'))
        {
            i += 1;
        }
        if i == name_start {
            i += 1;
            continue;
        }
        let name = &attrs[name_start..i];
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() || bytes[i] != b'=' {
            continue;
        }
        i += 1;
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        let value = if bytes[i] == b'"' || bytes[i] == b'\'' {
            let q = bytes[i];
            let val_start = i + 1;
            i = val_start;
            while i < bytes.len() && bytes[i] != q {
                i += 1;
            }
            let val = &attrs[val_start..i];
            if i < bytes.len() {
                i += 1;
            }
            val
        } else {
            let val_start = i;
            while i < bytes.len()
                && !bytes[i].is_ascii_whitespace()
                && bytes[i] != b'>'
                && !(bytes[i] == b'/' && i + 1 == bytes.len())
            {
                i += 1;
            }
            &attrs[val_start..i]
        };
        if name.eq_ignore_ascii_case(wanted) {
            let trimmed = value.trim();
            if !trimmed.is_empty() {
                return Some(trimmed.to_string());
            }
        }
    }
    None
}

fn extract_rst_image_targets(text: &str, targets: &mut Vec<String>) {
    for line in text.lines() {
        let trimmed = line.trim_start();
        if let Some(rest) = trimmed
            .strip_prefix(".. image::")
            .or_else(|| trimmed.strip_prefix(".. figure::"))
        {
            let target = rest.trim();
            if !target.is_empty() {
                targets.push(target.to_string());
            }
        }
    }
}

/// Resolves a README image target relative to `base_dir` (empty for root README),
/// rejecting absolute paths, leading backslashes, URL schemes, and `..` escapes.
fn normalize_readme_target(base_dir: &str, raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let without_fragment = trimmed.split('#').next().unwrap_or("");
    let without_query = without_fragment.split('?').next().unwrap_or("");
    if without_query.is_empty() {
        return None;
    }
    if without_query.starts_with('/')
        || without_query.starts_with('\\')
        || without_query.contains(':')
    {
        return None;
    }
    let decoded = percent_decode(without_query)?;
    if decoded.starts_with('/')
        || decoded.starts_with('\\')
        || decoded.contains(':')
        || !path_text::is_plain(&decoded)
    {
        return None;
    }
    let mut parts: Vec<&str> = if base_dir.is_empty() {
        Vec::new()
    } else {
        base_dir.split('/').filter(|s| !s.is_empty()).collect()
    };
    for segment in decoded.split(['/', '\\']) {
        match segment {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            part => parts.push(part),
        }
    }
    if parts.is_empty() {
        return None;
    }
    Some(parts.join("/"))
}

fn percent_decode(input: &str) -> Option<String> {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            if let (Some(hi), Some(lo)) = (
                bytes.get(i + 1).copied().and_then(hex_val),
                bytes.get(i + 2).copied().and_then(hex_val),
            ) {
                let byte = (hi << 4) | lo;
                if byte == 0 {
                    return None;
                }
                out.push(byte);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8(out).ok()
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}
