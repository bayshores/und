//! Shared source-loading, comment/string sanitization, and declarative line-rule
//! scanning primitives for `perf_guards`.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// Directory prefixes containing test/QA/guard modules excluded from production source scans.
const TEST_ONLY_PREFIXES: &[&str] = &[
    "qa/",
    "perf_guards/",
    "canvas/perf_budgets/",
    "views/welcome/perf_window_tests/",
];

/// Flat test/QA/guard modules excluded from production source scans.
const TEST_ONLY_FILES: &[&str] = &[
    "perf_counters.rs",
    "perf_guards.rs",
    "canvas/parts_commands_follow.rs",
    "canvas/parts_svg.rs",
    "canvas/perf_budgets.rs",
    "canvas/qa_frames.rs",
    "updates/tests.rs",
    "views/welcome/perf_window_tests.rs",
    "views/welcome/qa_hooks.rs",
    "views/welcome/window_tests.rs",
];

/// Declarative per-line static guard rule over sanitized production code.
pub(super) struct LineRule {
    pub(super) allow_files: &'static [&'static str],
    pub(super) allow_prefixes: &'static [&'static str],
    pub(super) patterns: &'static [&'static str],
    pub(super) message: &'static str,
}

fn src_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("src")
}

fn is_test_only_file(rel: &str) -> bool {
    TEST_ONLY_FILES.contains(&rel)
        || TEST_ONLY_PREFIXES.iter().any(|p| rel.starts_with(p))
        || rel.ends_with("_tests.rs")
        || rel.ends_with("/tests.rs")
}

pub(super) fn matches_any(rel: &str, files: &[&str], prefixes: &[&str]) -> bool {
    files.contains(&rel) || prefixes.iter().any(|p| rel.starts_with(p))
}

fn collect_rust_files(dir: &Path, root: &Path, out: &mut Vec<(String, PathBuf)>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut paths: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
    paths.sort();
    for path in paths {
        if path.is_dir() {
            collect_rust_files(&path, root, out);
        } else if path.extension().and_then(|e| e.to_str()) == Some("rs") {
            let rel = path
                .strip_prefix(root)
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/");
            if !is_test_only_file(&rel) {
                out.push((rel, path));
            }
        }
    }
}

/// Loads all non-test production `.rs` files in `crates/app-gpui/src/` once per
/// test binary run so every static guard test shares a single disk walk.
pub(super) fn app_sources() -> &'static [(String, String)] {
    static APP_SOURCES: OnceLock<Vec<(String, String)>> = OnceLock::new();
    APP_SOURCES.get_or_init(|| {
        let root = src_root();
        let mut files = Vec::new();
        collect_rust_files(&root, &root, &mut files);
        files
            .into_iter()
            .map(|(rel, path)| {
                let text = fs::read_to_string(&path).expect("read source file");
                (rel, text)
            })
            .collect()
    })
}

/// Returns only production code before the trailing `#[cfg(test)]` section.
pub(super) fn production_code(text: &str) -> &str {
    let mut offset = 0usize;
    for line in text.split_inclusive('\n') {
        if line.trim() == "#[cfg(test)]" {
            return &text[..offset];
        }
        offset += line.len();
    }
    text
}

pub(super) fn has_perf_allow(line: &str) -> bool {
    line.contains("// perf-allow:")
}

/// Strips `//` line comments and double-quoted string literal contents from a
/// single line so pattern and delimiter scans ignore comments and text.
pub(super) fn sanitize_line(line: &str) -> String {
    let bytes = line.as_bytes();
    let mut out = String::with_capacity(bytes.len());
    let mut i = 0;
    let mut in_string = false;
    while i < bytes.len() {
        let b = bytes[i];
        if in_string {
            if b == b'\\' && i + 1 < bytes.len() {
                i += 2;
                continue;
            }
            if b == b'"' {
                in_string = false;
                out.push('"');
            }
            i += 1;
            continue;
        }
        if b == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'/' {
            break;
        }
        if b == b'"' {
            in_string = true;
            out.push('"');
            i += 1;
            continue;
        }
        // Skip char literals like `'{'` or `'"'` so they cannot skew brace counts.
        if b == b'\'' {
            if i + 2 < bytes.len() && bytes[i + 1] != b'\\' && bytes[i + 2] == b'\'' {
                i += 3;
                continue;
            }
            if i + 3 < bytes.len() && bytes[i + 1] == b'\\' && bytes[i + 3] == b'\'' {
                i += 4;
                continue;
            }
        }
        if let Some(ch) = line[i..].chars().next() {
            out.push(ch);
            i += ch.len_utf8();
        } else {
            break;
        }
    }
    out
}

pub(super) fn brace_delta(sanitized: &str) -> i32 {
    let mut delta = 0i32;
    for ch in sanitized.chars() {
        match ch {
            '{' => delta += 1,
            '}' => delta -= 1,
            _ => {}
        }
    }
    delta
}

pub(super) fn paren_delta(sanitized: &str) -> i32 {
    let mut delta = 0i32;
    for ch in sanitized.chars() {
        match ch {
            '(' => delta += 1,
            ')' => delta -= 1,
            _ => {}
        }
    }
    delta
}

/// Scans production code in `file` against a declarative `LineRule`.
pub(super) fn scan_line_rule(rule: &LineRule, file: &str, source: &str) -> Vec<String> {
    if matches_any(file, rule.allow_files, rule.allow_prefixes) {
        return Vec::new();
    }
    let mut violations = Vec::new();
    for (idx, line) in production_code(source).lines().enumerate() {
        if has_perf_allow(line) {
            continue;
        }
        let clean = sanitize_line(line);
        if rule.patterns.iter().any(|pat| clean.contains(pat)) {
            violations.push(format!("{file}:{}: {}", idx + 1, rule.message));
        }
    }
    violations
}

/// Extracts all double-quoted string literal contents (regular `"..."` and
/// raw `r#"..."#`) from Rust source with 1-based line numbers, skipping `//`
/// line comments, nested `/* ... */` block comments, and char literals while
/// preserving multi-byte UTF-8 text intact.
pub(super) fn extract_string_literals(source: &str) -> Vec<(usize, String)> {
    let bytes = source.as_bytes();
    let mut out = Vec::new();
    let mut i = 0usize;
    let mut line = 1usize;

    while i < bytes.len() {
        let b = bytes[i];
        if b == b'\n' {
            line += 1;
            i += 1;
            continue;
        }
        // Skip line comments `// ...`
        if b == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'/' {
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        // Skip (possibly nested) block comments `/* ... */`
        if b == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'*' {
            let mut depth = 1usize;
            i += 2;
            while i < bytes.len() && depth > 0 {
                if bytes[i] == b'\n' {
                    line += 1;
                    i += 1;
                } else if bytes[i] == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'*' {
                    depth += 1;
                    i += 2;
                } else if bytes[i] == b'*' && i + 1 < bytes.len() && bytes[i + 1] == b'/' {
                    depth -= 1;
                    i += 2;
                } else {
                    i += 1;
                }
            }
            continue;
        }
        // Raw string literal: r"..." or r#"..."# (preceded by non-identifier char)
        if b == b'r'
            && (i == 0
                || !(bytes[i - 1].is_ascii_alphanumeric()
                    || bytes[i - 1] == b'_'
                    || bytes[i - 1] == b'\''))
        {
            let mut j = i + 1;
            let mut hashes = 0usize;
            while j < bytes.len() && bytes[j] == b'#' {
                hashes += 1;
                j += 1;
            }
            if j < bytes.len() && bytes[j] == b'"' {
                let start_line = line;
                j += 1;
                let content_start = j;
                while j < bytes.len() {
                    if bytes[j] == b'\n' {
                        line += 1;
                    }
                    if bytes[j] == b'"' {
                        let mut matched = 0usize;
                        while matched < hashes
                            && j + 1 + matched < bytes.len()
                            && bytes[j + 1 + matched] == b'#'
                        {
                            matched += 1;
                        }
                        if matched == hashes {
                            out.push((start_line, source[content_start..j].to_string()));
                            i = j + 1 + hashes;
                            break;
                        }
                    }
                    j += 1;
                }
                if j >= bytes.len() {
                    break;
                }
                continue;
            }
        }
        // Regular string literal `"..."` (UTF-8 preserving)
        if b == b'"' {
            let start_line = line;
            i += 1;
            let mut lit = String::new();
            while i < bytes.len() {
                if bytes[i] == b'\n' {
                    line += 1;
                    lit.push('\n');
                    i += 1;
                    continue;
                }
                if bytes[i] == b'\\' && i + 1 < bytes.len() {
                    let next = bytes[i + 1];
                    match next {
                        b'n' => lit.push('\n'),
                        b't' => lit.push('\t'),
                        b'"' => lit.push('"'),
                        b'\\' => lit.push('\\'),
                        _ => {
                            if let Some(ch) = source[i + 1..].chars().next() {
                                lit.push(ch);
                                i += 1 + ch.len_utf8();
                                continue;
                            }
                        }
                    }
                    i += 2;
                    continue;
                }
                if bytes[i] == b'"' {
                    i += 1;
                    break;
                }
                if let Some(ch) = source[i..].chars().next() {
                    lit.push(ch);
                    i += ch.len_utf8();
                } else {
                    break;
                }
            }
            out.push((start_line, lit));
            continue;
        }
        // Skip char literals like `'"'`
        if b == b'\'' {
            if i + 2 < bytes.len() && bytes[i + 1] != b'\\' && bytes[i + 2] == b'\'' {
                i += 3;
                continue;
            }
            if i + 3 < bytes.len() && bytes[i + 1] == b'\\' && bytes[i + 3] == b'\'' {
                i += 4;
                continue;
            }
        }
        i += 1;
    }
    out
}
