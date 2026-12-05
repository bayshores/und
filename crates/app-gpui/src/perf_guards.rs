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

/// Files still allowlisted for direct `on_next_frame` (empty: 100% routed through `crate::anim::request_next_frame`).
const ALLOW_DIRECT_NEXT_FRAME: &[&str] = &[];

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
    "canvas/screens.rs",
    "canvas/stack.rs",
    "canvas/territory.rs",
    "canvas/ways_in.rs",
    "canvas/ways_lines.rs",
    "views/ask_bar.rs",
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
    "views/visual_lightbox.rs",
    "views/welcome/agent_view.rs",
    "views/welcome/explain_view.rs",
    "views/welcome/make_yours_view.rs",
    "views/welcome/parts_view.rs",
    "views/welcome/ways_view.rs",
];

/// Pure render/paint modules that must never open SQLite, scan project visual
/// candidates, read files synchronously, or parse TableSnapshot JSON anywhere
/// in production code.
const PURE_RENDER_MODULES: &[&str] = &[
    "canvas/parts_frame.rs",
    "canvas/parts_paint.rs",
    "canvas/parts_tray.rs",
    "canvas/screens.rs",
    "views/ask_bar.rs",
    "views/glass.rs",
    "views/glass_button.rs",
    "views/quiz_sheet.rs",
    "views/story_sheet.rs",
    "views/toolbar.rs",
    "views/visual_lightbox.rs",
];

/// Files still allowlisted for sync I/O / tree-sitter parsing in render or
/// paint paths (empty: all render/paint paths cache disk I/O and syntax parsing).
const ALLOW_SYNC_IO_OR_PARSE: &[&str] = &[];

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
    "fs::read(",
    "fs::write",
    "canonicalize(",
    "highlight_source(",
    "Parser::new(",
];

/// Heavy SQLite / visual-discovery / JSON-parsing patterns forbidden inside
/// `render*` / `paint*` / `impl Render` functions across ALL files, and
/// anywhere in `PURE_RENDER_MODULES`.
const HEAVY_HOT_PATH_PATTERNS: &[&str] = &[
    "Store::open",
    "screens::candidates(",
    "TableSnapshot::from_json",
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
    let pure_render_file = PURE_RENDER_MODULES.contains(&file);
    let mut violations = Vec::new();
    let mut pending_scope = false;
    let mut scope_depth: i32 = 0;

    for (idx, line) in production_code(source).lines().enumerate() {
        let clean = sanitize_line(line);
        let trimmed = clean.trim();

        if scope_depth == 0 && !pending_scope && starts_render_or_paint_item(trimmed) {
            pending_scope = true;
        }

        let in_fn_scope = scope_depth > 0 || pending_scope;
        let in_scope = whole_file_forbidden || in_fn_scope;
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
        if (pure_render_file || in_fn_scope) && !has_perf_allow(line) {
            for pat in HEAVY_HOT_PATH_PATTERNS {
                if clean.contains(pat) {
                    violations.push(format!(
                        "{file}:{}: `{pat}` is forbidden in render/paint hot paths",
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
            "fn render_panel() {\n    let _ = fs::read_to_string(p);\n    let _ = Store::open(p);\n    let _ = screens::candidates(r, i);\n    let _ = TableSnapshot::from_json(s);\n    let _ = fs::read(p);\n}\n"
        )
        .len(),
        5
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

// ---------------------------------------------------------------------------
// Gate 3 & Gate 4 Static QA Guards:
// - No static segmented switches outside `animated_glass_switch`
// - American English copy & prompt enforcement across app-gpui & core/explain
// - Sleek non-bold display headlines across flagship views
// ---------------------------------------------------------------------------

/// Files allowed to paint `GlassSurfaceTone::SwitchTrack`:
/// - `views/glass.rs`: the single shared `animated_glass_switch` primitive.
/// - `views/toolbar.rs`: the gliding 4-tab top toolbar capsule.
const ALLOW_SWITCH_TRACK: &[&str] = &["views/glass.rs", "views/toolbar.rs"];

/// Scans production code for static segmented switches bypassing `animated_glass_switch`.
fn scan_static_segmented_switches(file: &str, source: &str) -> Vec<String> {
    if ALLOW_SWITCH_TRACK.contains(&file) {
        return Vec::new();
    }
    let mut violations = Vec::new();
    for (idx, line) in production_code(source).lines().enumerate() {
        if has_perf_allow(line) {
            continue;
        }
        let clean = sanitize_line(line);
        if clean.contains("GlassSurfaceTone::SwitchTrack") || clean.contains("glass_switch_track") {
            violations.push(format!(
                "{file}:{}: segmented switches must use views::glass::animated_glass_switch (no static switch tracks)",
                idx + 1
            ));
        }
    }
    violations
}

/// Extracts all double-quoted string literal contents (both regular `"..."` and
/// raw `r#"..."#`) from a Rust source string along with 1-based line numbers.
fn extract_string_literals(source: &str) -> Vec<(usize, String)> {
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
                            let lit = String::from_utf8_lossy(&bytes[content_start..j]).to_string();
                            out.push((start_line, lit));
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
        // Regular string literal `"..."`
        if b == b'"' {
            let start_line = line;
            i += 1;
            let mut lit = String::new();
            while i < bytes.len() {
                if bytes[i] == b'\n' {
                    line += 1;
                }
                if bytes[i] == b'\\' && i + 1 < bytes.len() {
                    let next = bytes[i + 1];
                    match next {
                        b'n' => lit.push('\n'),
                        b't' => lit.push('\t'),
                        b'"' => lit.push('"'),
                        b'\\' => lit.push('\\'),
                        _ => lit.push(next as char),
                    }
                    i += 2;
                    continue;
                }
                if bytes[i] == b'"' {
                    i += 1;
                    break;
                }
                lit.push(bytes[i] as char);
                i += 1;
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

/// British spellings forbidden in user-facing UI strings and AI explain prompts.
const BRITISH_WORD_BLOCKLIST: &[&str] = &[
    "colour",
    "colours",
    "coloured",
    "colouring",
    "colourful",
    "neighbour",
    "neighbours",
    "neighboured",
    "neighbouring",
    "neighbourhood",
    "flavour",
    "flavours",
    "flavoured",
    "flavouring",
    "behaviour",
    "behaviours",
    "behavioural",
    "organise",
    "organises",
    "organised",
    "organising",
    "organisation",
    "organisations",
    "centre",
    "centres",
    "centred",
    "grey",
    "greys",
    "greyish",
    "licence",
    "licences",
    "licenced",
    "minimise",
    "minimises",
    "minimised",
    "minimising",
    "maximise",
    "maximises",
    "maximised",
    "maximising",
    "customise",
    "customises",
    "customised",
    "customising",
    "optimise",
    "optimises",
    "optimised",
    "optimising",
    "visualise",
    "visualises",
    "visualised",
    "visualising",
    "normalise",
    "normalises",
    "normalised",
    "normalising",
    "recognise",
    "recognises",
    "recognised",
    "recognising",
    "categorise",
    "categorises",
    "categorised",
    "categorising",
];

const BRITISH_PHRASE_BLOCKLIST: &[&str] = &["tick off", "full stop"];

fn find_british_spelling(text: &str) -> Option<&'static str> {
    let lower = text.to_ascii_lowercase();
    for phrase in BRITISH_PHRASE_BLOCKLIST {
        if lower.contains(phrase) {
            return Some(phrase);
        }
    }
    for token in lower.split(|c: char| !c.is_ascii_alphabetic()) {
        if BRITISH_WORD_BLOCKLIST.contains(&token) {
            return Some(
                BRITISH_WORD_BLOCKLIST
                    .iter()
                    .copied()
                    .find(|w| *w == token)
                    .unwrap(),
            );
        }
    }
    None
}

fn scan_british_spellings(file: &str, source: &str) -> Vec<String> {
    let prod = production_code(source);
    let lines: Vec<&str> = prod.lines().collect();
    let mut violations = Vec::new();
    for (line_no, lit) in extract_string_literals(prod) {
        if lines
            .get(line_no.saturating_sub(1))
            .is_some_and(|l| l.contains("// american-english-allow:"))
        {
            continue;
        }
        if let Some(hit) = find_british_spelling(&lit) {
            violations.push(format!(
                "{file}:{line_no}: British spelling `{hit}` found in string literal (use American English)"
            ));
        }
    }
    violations
}

/// Scans flagship headline modules to ensure display headlines never regress to
/// chunky `FontWeight::BOLD`.
fn scan_display_headline_weights(file: &str, source: &str) -> Vec<String> {
    let prod = production_code(source);
    let mut violations = Vec::new();
    match file {
        "canvas/ways_in.rs" | "views/story_sheet.rs" | "views/visual_lightbox.rs" => {
            for (idx, line) in prod.lines().enumerate() {
                if has_perf_allow(line) {
                    continue;
                }
                let clean = sanitize_line(line);
                if clean.contains("FontWeight::BOLD") {
                    violations.push(format!(
                        "{file}:{}: display headline view must use FontWeight::NORMAL or MEDIUM, not chunky FontWeight::BOLD",
                        idx + 1
                    ));
                }
            }
        }
        "canvas/parts_frame.rs" => {
            let lines: Vec<&str> = prod.lines().collect();
            for (idx, line) in lines.iter().enumerate() {
                let clean = sanitize_line(line);
                if clean.contains("LINE_SIZE") || clean.contains("LONG_LINE_SIZE") {
                    let window_end = (idx + 6).min(lines.len());
                    for (offset, nearby) in lines[idx..window_end].iter().enumerate() {
                        if has_perf_allow(nearby) {
                            continue;
                        }
                        if sanitize_line(nearby).contains("FontWeight::BOLD") {
                            violations.push(format!(
                                "{file}:{}: display headline (LINE_SIZE/LONG_LINE_SIZE) must not use FontWeight::BOLD",
                                idx + offset + 1
                            ));
                        }
                    }
                }
            }
        }
        "views/welcome.rs" => {
            let lines: Vec<&str> = prod.lines().collect();
            for (idx, line) in lines.iter().enumerate() {
                if line.contains("story-canvas-headline") {
                    let window_end = (idx + 12).min(lines.len());
                    for (offset, nearby) in lines[idx..window_end].iter().enumerate() {
                        if sanitize_line(nearby).contains("FontWeight::BOLD") {
                            violations.push(format!(
                                "{file}:{}: story-canvas-headline must not use FontWeight::BOLD",
                                idx + offset + 1
                            ));
                        }
                    }
                }
            }
        }
        _ => {}
    }
    violations
}

#[test]
fn no_static_segmented_switches() {
    let root = src_root();
    let mut files = Vec::new();
    collect_rust_files(&root, &root, &mut files);
    let mut violations = Vec::new();
    for (rel, path) in files {
        let text = fs::read_to_string(&path).expect("read source file");
        violations.extend(scan_static_segmented_switches(&rel, &text));
    }
    assert!(
        violations.is_empty(),
        "static segmented switch tracks outside animated_glass_switch:\n{}",
        violations.join("\n")
    );
}

#[test]
fn american_english_copy_and_explain_prompts() {
    let app_root = src_root();
    let mut files = Vec::new();
    collect_rust_files(&app_root, &app_root, &mut files);
    let mut violations = Vec::new();
    for (rel, path) in files {
        let text = fs::read_to_string(&path).expect("read app-gpui source");
        violations.extend(scan_british_spellings(&format!("app-gpui/{rel}"), &text));
    }

    let explain_root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../core/src/explain");
    let mut explain_files = Vec::new();
    collect_rust_files(&explain_root, &explain_root, &mut explain_files);
    for (rel, path) in &explain_files {
        let text = fs::read_to_string(path).expect("read core explain source");
        violations.extend(scan_british_spellings(
            &format!("core/explain/{rel}"),
            &text,
        ));
    }

    assert!(
        violations.is_empty(),
        "British spellings detected in user-facing strings or explain prompts:\n{}",
        violations.join("\n")
    );

    // Every prose-generating explain prompt template must explicitly mandate American English.
    let prompt_files = [
        ("task.rs", 2usize),
        ("ask.rs", 1usize),
        ("lesson.rs", 1usize),
        ("update.rs", 1usize),
        ("change.rs", 1usize),
    ];
    for (name, min_count) in prompt_files {
        let text = fs::read_to_string(explain_root.join(name))
            .unwrap_or_else(|e| panic!("failed to read core/src/explain/{name}: {e}"));
        let prod = production_code(&text);
        let count = prod.matches("Use American English spelling").count();
        assert!(
            count >= min_count,
            "core/src/explain/{name} must mandate `Use American English spelling` at least {min_count} time(s), found {count}"
        );
    }
}

#[test]
fn no_chunky_bold_display_headlines() {
    let root = src_root();
    let targets = [
        "canvas/ways_in.rs",
        "views/story_sheet.rs",
        "views/visual_lightbox.rs",
        "canvas/parts_frame.rs",
        "views/welcome.rs",
    ];
    let mut violations = Vec::new();
    for rel in targets {
        let text = fs::read_to_string(root.join(rel))
            .unwrap_or_else(|e| panic!("failed to read {rel}: {e}"));
        violations.extend(scan_display_headline_weights(rel, &text));
    }
    assert!(
        violations.is_empty(),
        "chunky FontWeight::BOLD found on display headlines:\n{}",
        violations.join("\n")
    );
}

#[test]
fn gate3_and_gate4_guards_catch_regressions() {
    assert_eq!(
        scan_static_segmented_switches(
            "views/settings/example.rs",
            "div().child(glass_surface_layer(999.0, mode, GlassSurfaceTone::SwitchTrack))"
        )
        .len(),
        1
    );
    assert!(
        scan_static_segmented_switches("views/glass.rs", "GlassSurfaceTone::SwitchTrack")
            .is_empty()
    );

    assert_eq!(
        scan_british_spellings("views/x.rs", r#"let s = "pick a colour for the centre";"#).len(),
        1
    );
    assert_eq!(
        scan_british_spellings(
            "views/x.rs",
            r#"let s = "tick off your neighbour's behaviour";"#
        )
        .len(),
        1
    );
    assert_eq!(
        scan_british_spellings("views/x.rs", r##"let s = r#"organise in grey"#;"##).len(),
        1
    );
    assert!(scan_british_spellings(
        "views/x.rs",
        r#"let s = "pick a color for the center and organize behavior in gray";"#
    )
    .is_empty());

    assert_eq!(
        scan_display_headline_weights(
            "views/story_sheet.rs",
            "div().font_weight(FontWeight::BOLD)"
        )
        .len(),
        1
    );
    assert_eq!(
        scan_display_headline_weights(
            "canvas/parts_frame.rs",
            "DrawOp::Text {\n    size: LINE_SIZE,\n    weight: FontWeight::BOLD,\n}"
        )
        .len(),
        1
    );
}
