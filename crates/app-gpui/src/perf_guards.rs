//! Gate 1 static source-scan performance regression guards (`<50ms` in CI).
//!
//! Modeled on `clock.rs::no_real_clock`, these tests scan production source
//! files in `crates/app-gpui/src/` (excluding `#[cfg(test)]` blocks and test
//! modules) to prevent reintroducing the four highest-impact UI-thread
//! performance regressions:
//!
//! 1. Direct `on_next_frame` / `request_animation_frame` calls bypassing
//!    `crate::anim::request_next_frame`.
//! 2. Infinite `.repeat()` animations (e.g. 60-120 Hz blinking carets).
//! 3. Synchronous disk I/O (`fs::read_to_string`, `fs::write`, `canonicalize`)
//!    or tree-sitter parsing (`highlight_source`, `Parser::new`) in render or
//!    paint paths.
//! 4. `cx.notify()` or `window.refresh()` called inside `paint` / `prepaint`.
//! 5. Unvirtualized `.overflow_y_scroll()` containers outside a small bounded
//!    allowlist.
//!
//! Narrow documented opt-outs can use `// perf-allow: <reason>` on the line.

use std::fs;
use std::path::{Path, PathBuf};

/// Test-only modules excluded from production source scans.
const TEST_ONLY_FILES: &[&str] = &[
    "perf_counters.rs",
    "perf_guards.rs",
    "qa/capture.rs",
    "qa/window_flows.rs",
    "canvas/parts_commands_follow.rs",
    "canvas/parts_svg.rs",
    "canvas/perf_budgets.rs",
    "canvas/qa_frames.rs",
    "updates/tests.rs",
    "views/welcome/perf_window_tests.rs",
    "views/welcome/window_tests.rs",
];

/// Files still allowlisted for direct `on_next_frame`.
const ALLOW_DIRECT_NEXT_FRAME: &[&str] = &[
    "views/welcome/agent_view.rs", // tracked separately while settings/sheets UX overhaul lands
];

/// Files allowlisted for `.repeat()` animations (empty: all infinite `.repeat()` loops removed).
const ALLOW_REPEAT_ANIMATION: &[&str] = &[];

/// Render/paint modules whose helper functions run directly on the UI frame
/// path, so sync disk I/O and tree-sitter parsing are forbidden anywhere in
/// their production code.
const RENDER_AND_PAINT_MODULES: &[&str] = &[
    "canvas/make_yours.rs",
    "canvas/parts_frame.rs",
    "canvas/parts_paint.rs",
    "canvas/parts_tray.rs",
    "canvas/stack.rs",
    "canvas/territory.rs",
    "canvas/ways_in.rs",
    "canvas/ways_lines.rs",
    "views/catchup_sheet.rs",
    "views/changes.rs",
    "views/diff_sheet.rs",
    "views/glass.rs",
    "views/glass_button.rs",
    "views/outline_sheet.rs",
    "views/quiz_sheet.rs",
    "views/search_modal.rs",
    "views/settings/agents.rs",
    "views/settings/general.rs",
    "views/settings/mod.rs",
    "views/settings/themes.rs",
    "views/story_sheet.rs",
    "views/themes_popover.rs",
    "views/toolbar.rs",
    "views/welcome/agent_view.rs",
    "views/welcome/explain_view.rs",
    "views/welcome/make_yours_view.rs",
    "views/welcome/parts_view.rs",
    "views/welcome/ways_view.rs",
];

/// Files still allowlisted for sync I/O / tree-sitter parsing in render or
/// paint paths.
const ALLOW_SYNC_IO_OR_PARSE: &[&str] = &[
    "views/quiz_sheet.rs", // tracked separately while settings/sheets UX overhaul lands
];

/// Files allowlisted for `.overflow_y_scroll()` because their content is
/// strictly small/capped or tracked separately during the UX overhaul.
/// Any new unbounded list must use GPUI `list()` or `uniform_list()`.
const ALLOW_OVERFLOW_Y_SCROLL: &[&str] = &[
    "canvas/territory.rs",     // responsive narrow-width stacked fallback
    "views/catchup_sheet.rs",  // single catch-up card
    "views/code_sheet.rs",     // bounded code preview sheet
    "views/diff_sheet.rs",     // hard-capped at MAX_VISIBLE_LINES (60)
    "views/quiz_sheet.rs",     // tracked separately while settings/sheets UX overhaul lands
    "views/search_modal.rs",   // hard-capped search result list
    "views/settings/mod.rs",   // bounded settings panel (<= 8 fixed rows)
    "views/story_sheet.rs",    // tracked separately while settings/sheets UX overhaul lands
    "views/themes_popover.rs", // tracked separately while settings/sheets UX overhaul lands
];

const SYNC_IO_AND_PARSE_PATTERNS: &[&str] = &[
    "fs::read_to_string",
    "fs::write",
    "canonicalize(",
    "highlight_source(",
    "Parser::new(",
];

fn src_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("src")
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
            if !TEST_ONLY_FILES.contains(&rel.as_str())
                && !rel.ends_with("_tests.rs")
                && !rel.ends_with("/tests.rs")
            {
                out.push((rel, path));
            }
        }
    }
}

/// Returns only production code before the trailing `#[cfg(test)]` section.
fn production_code(text: &str) -> &str {
    text.split("\n#[cfg(test)]").next().unwrap_or(text)
}

/// Strips `//` line comments and double-quoted string literal contents from a
/// single line so pattern and delimiter scans ignore comments and text.
fn sanitize_line(line: &str) -> String {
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
        out.push(b as char);
        i += 1;
    }
    out
}

fn has_perf_allow(line: &str) -> bool {
    line.contains("// perf-allow:")
}

fn brace_delta(sanitized: &str) -> i32 {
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

fn paren_delta(sanitized: &str) -> i32 {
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

fn starts_render_or_paint_item(trimmed: &str) -> bool {
    trimmed.contains("fn render_")
        || trimmed.contains("fn paint_")
        || trimmed.contains("fn paint(")
        || trimmed.contains("fn prepaint(")
        || trimmed.starts_with("impl Render for ")
        || trimmed.starts_with("impl gpui::Render for ")
}

fn starts_paint_or_prepaint_fn(trimmed: &str) -> bool {
    trimmed.contains("fn paint_")
        || trimmed.contains("fn paint(")
        || trimmed.contains("fn prepaint_")
        || trimmed.contains("fn prepaint(")
}

fn scan_direct_frame_ticks(file: &str, source: &str) -> Vec<String> {
    if file == "anim.rs" || ALLOW_DIRECT_NEXT_FRAME.contains(&file) {
        return Vec::new();
    }
    let mut violations = Vec::new();
    for (idx, line) in production_code(source).lines().enumerate() {
        if has_perf_allow(line) {
            continue;
        }
        let clean = sanitize_line(line);
        if clean.contains("on_next_frame(") || clean.contains("request_animation_frame(") {
            violations.push(format!(
                "{file}:{}: route frame ticks through crate::anim::request_next_frame(window, cx, reason)",
                idx + 1
            ));
        }
    }
    violations
}

fn scan_repeat_animations(file: &str, source: &str) -> Vec<String> {
    if ALLOW_REPEAT_ANIMATION.contains(&file) {
        return Vec::new();
    }
    let mut violations = Vec::new();
    for (idx, line) in production_code(source).lines().enumerate() {
        if has_perf_allow(line) {
            continue;
        }
        let clean = sanitize_line(line);
        if clean.contains(".repeat()") {
            violations.push(format!(
                "{file}:{}: infinite .repeat() animation is forbidden (use finite animations or a stepped timer)",
                idx + 1
            ));
        }
    }
    violations
}

fn scan_sync_io_or_parse(file: &str, source: &str) -> Vec<String> {
    if ALLOW_SYNC_IO_OR_PARSE.contains(&file) {
        return Vec::new();
    }
    let whole_file_forbidden = RENDER_AND_PAINT_MODULES.contains(&file);
    let mut violations = Vec::new();
    let mut pending_scope = false;
    let mut scope_depth: i32 = 0;

    for (idx, line) in production_code(source).lines().enumerate() {
        let clean = sanitize_line(line);
        let trimmed = clean.trim();

        if scope_depth == 0 && !pending_scope && starts_render_or_paint_item(trimmed) {
            pending_scope = true;
        }

        let in_scope = whole_file_forbidden || scope_depth > 0 || pending_scope;
        if in_scope && !has_perf_allow(line) {
            for pat in SYNC_IO_AND_PARSE_PATTERNS {
                if clean.contains(pat) {
                    violations.push(format!(
                        "{file}:{}: `{pat}` is forbidden in render/paint paths",
                        idx + 1
                    ));
                }
            }
        }

        if pending_scope {
            if clean.contains('{') {
                scope_depth = brace_delta(&clean).max(0);
                pending_scope = false;
            } else if trimmed.ends_with(';') {
                pending_scope = false;
            }
        } else if scope_depth > 0 {
            scope_depth = (scope_depth + brace_delta(&clean)).max(0);
        }
    }

    violations
}

fn scan_notify_or_refresh_in_paint(file: &str, source: &str) -> Vec<String> {
    let mut violations = Vec::new();
    let mut pending_fn = false;
    let mut fn_depth: i32 = 0;
    let mut canvas_paren_depth: i32 = 0;

    for (idx, line) in production_code(source).lines().enumerate() {
        let clean = sanitize_line(line);
        let trimmed = clean.trim();

        if fn_depth == 0 && !pending_fn && starts_paint_or_prepaint_fn(trimmed) {
            pending_fn = true;
        }

        let started_canvas = canvas_paren_depth == 0
            && (clean.contains("canvas(")
                && !clean.contains("_canvas(")
                && !clean.contains("fn canvas("));

        let in_paint = fn_depth > 0 || pending_fn || canvas_paren_depth > 0 || started_canvas;
        if in_paint
            && !has_perf_allow(line)
            && (clean.contains("cx.notify()") || clean.contains("window.refresh()"))
        {
            violations.push(format!(
                "{file}:{}: cx.notify()/window.refresh() is forbidden inside paint/prepaint",
                idx + 1
            ));
        }

        if pending_fn {
            if clean.contains('{') {
                fn_depth = brace_delta(&clean).max(0);
                pending_fn = false;
            } else if trimmed.ends_with(';') {
                pending_fn = false;
            }
        } else if fn_depth > 0 {
            fn_depth = (fn_depth + brace_delta(&clean)).max(0);
        }

        if started_canvas {
            if let Some(pos) = clean.find("canvas(") {
                canvas_paren_depth = paren_delta(&clean[pos..]).max(0);
            }
        } else if canvas_paren_depth > 0 {
            canvas_paren_depth = (canvas_paren_depth + paren_delta(&clean)).max(0);
        }
    }

    violations
}

fn scan_overflow_y_scroll(file: &str, source: &str) -> Vec<String> {
    if ALLOW_OVERFLOW_Y_SCROLL.contains(&file) {
        return Vec::new();
    }
    let mut violations = Vec::new();
    for (idx, line) in production_code(source).lines().enumerate() {
        if has_perf_allow(line) {
            continue;
        }
        let clean = sanitize_line(line);
        if clean.contains(".overflow_y_scroll(") {
            violations.push(format!(
                "{file}:{}: unbounded .overflow_y_scroll() is forbidden (use GPUI list()/uniform_list() or document a strict cap)",
                idx + 1
            ));
        }
    }
    violations
}

#[test]
fn single_frame_choke_point() {
    let root = src_root();
    let mut files = Vec::new();
    collect_rust_files(&root, &root, &mut files);
    let mut violations = Vec::new();
    for (rel, path) in files {
        let text = fs::read_to_string(&path).expect("read source file");
        violations.extend(scan_direct_frame_ticks(&rel, &text));
    }
    assert!(
        violations.is_empty(),
        "direct frame tick calls outside crate::anim::request_next_frame:\n{}",
        violations.join("\n")
    );
}

#[test]
fn no_infinite_repeat_animations() {
    let root = src_root();
    let mut files = Vec::new();
    collect_rust_files(&root, &root, &mut files);
    let mut violations = Vec::new();
    for (rel, path) in files {
        let text = fs::read_to_string(&path).expect("read source file");
        violations.extend(scan_repeat_animations(&rel, &text));
    }
    assert!(
        violations.is_empty(),
        "infinite .repeat() animations detected:\n{}",
        violations.join("\n")
    );
}

#[test]
fn no_sync_io_or_parsing_in_render_or_paint() {
    let root = src_root();
    let mut files = Vec::new();
    collect_rust_files(&root, &root, &mut files);
    let mut violations = Vec::new();
    for (rel, path) in files {
        let text = fs::read_to_string(&path).expect("read source file");
        violations.extend(scan_sync_io_or_parse(&rel, &text));
    }
    assert!(
        violations.is_empty(),
        "sync disk I/O or tree-sitter parsing in render/paint paths:\n{}",
        violations.join("\n")
    );
}

#[test]
fn no_notify_or_refresh_in_paint_or_prepaint() {
    let root = src_root();
    let mut files = Vec::new();
    collect_rust_files(&root, &root, &mut files);
    let mut violations = Vec::new();
    for (rel, path) in files {
        let text = fs::read_to_string(&path).expect("read source file");
        violations.extend(scan_notify_or_refresh_in_paint(&rel, &text));
    }
    assert!(
        violations.is_empty(),
        "cx.notify() or window.refresh() inside paint/prepaint:\n{}",
        violations.join("\n")
    );
}

#[test]
fn no_unvirtualized_scroll_lists() {
    let root = src_root();
    let mut files = Vec::new();
    collect_rust_files(&root, &root, &mut files);
    let mut violations = Vec::new();
    for (rel, path) in files {
        let text = fs::read_to_string(&path).expect("read source file");
        violations.extend(scan_overflow_y_scroll(&rel, &text));
    }
    assert!(
        violations.is_empty(),
        "unvirtualized .overflow_y_scroll() outside bounded allowlist:\n{}",
        violations.join("\n")
    );
}

#[test]
fn guards_catch_regressions_and_honor_opt_outs() {
    assert_eq!(
        scan_direct_frame_ticks("views/example.rs", "window.on_next_frame(|_, _| {});").len(),
        1
    );
    assert!(scan_direct_frame_ticks(
        "views/example.rs",
        "window.on_next_frame(|_, _| {}); // perf-allow: test"
    )
    .is_empty());

    assert_eq!(
        scan_repeat_animations("views/example.rs", "Animation::new(d).repeat()").len(),
        1
    );
    assert!(scan_repeat_animations("views/example.rs", "\"x\".repeat(4)").is_empty());

    assert_eq!(
        scan_sync_io_or_parse(
            "views/example.rs",
            "fn render_panel() {\n    let _ = fs::read_to_string(p);\n}\n"
        )
        .len(),
        1
    );
    assert!(scan_sync_io_or_parse(
        "views/example.rs",
        "fn load_background() {\n    let _ = fs::read_to_string(p);\n}\n"
    )
    .is_empty());

    assert_eq!(
        scan_notify_or_refresh_in_paint(
            "views/example.rs",
            "fn paint_widget() {\n    cx.notify();\n}\n"
        )
        .len(),
        1
    );
    assert_eq!(
        scan_notify_or_refresh_in_paint(
            "views/example.rs",
            "let el = canvas(\n    |_, _, _| (),\n    |_, _, window, _| { window.refresh(); },\n);\n"
        )
        .len(),
        1
    );
    assert!(scan_notify_or_refresh_in_paint(
        "views/example.rs",
        "fn on_click() {\n    cx.notify();\n}\n"
    )
    .is_empty());

    assert_eq!(
        scan_overflow_y_scroll("views/example.rs", "div().overflow_y_scroll()").len(),
        1
    );
    assert!(scan_overflow_y_scroll(
        "views/example.rs",
        "div().overflow_y_scroll() // perf-allow: max 5 items"
    )
    .is_empty());
}
