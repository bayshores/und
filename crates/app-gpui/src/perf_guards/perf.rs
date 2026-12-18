//! Gate 1 static UI-thread performance regression guards:
//!
//! 1. Direct `on_next_frame` / `request_animation_frame` calls bypassing
//!    `crate::anim::request_next_frame`.
//! 2. Infinite `.repeat()` animations (e.g. 60-120 Hz blinking carets).
//! 3. Synchronous disk I/O (`fs::read_to_string`, `fs::read`, `fs::write`,
//!    `canonicalize`), tree-sitter parsing (`highlight_source`, `Parser::new`),
//!    or heavy SQLite/visual/JSON work in render or paint paths.
//! 4. `cx.notify()` or `window.refresh()` called inside `paint` / `prepaint`.
//! 5. Unvirtualized `.overflow_y_scroll()` containers outside a small bounded
//!    allowlist.

use super::scan::{
    app_sources, brace_delta, has_perf_allow, matches_any, paren_delta, production_code,
    sanitize_line, scan_line_rule, LineRule,
};

const DIRECT_FRAME_TICK_RULE: LineRule = LineRule {
    allow_files: &["anim.rs"],
    allow_prefixes: &["anim/"],
    patterns: &["on_next_frame(", "request_animation_frame("],
    message: "route frame ticks through crate::anim::request_next_frame(window, cx, reason)",
};

const REPEAT_ANIMATION_RULE: LineRule = LineRule {
    allow_files: &[],
    allow_prefixes: &[],
    patterns: &[".repeat()"],
    message: "infinite .repeat() animation is forbidden (use finite animations or a stepped timer)",
};

/// Bounded `.overflow_y_scroll()` allowlist (any unbounded list must use GPUI
/// `list()` or `uniform_list()`).
const OVERFLOW_Y_SCROLL_RULE: LineRule = LineRule {
    allow_files: &[
        "canvas/territory.rs",     // responsive narrow-width stacked fallback
        "views/catchup_sheet.rs",  // single catch-up card
        "views/code_sheet.rs",     // bounded code preview sheet
        "views/diff_sheet.rs",     // hard-capped at MAX_VISIBLE_LINES (60)
        "views/quiz_sheet.rs",     // bounded quiz sheet
        "views/search_modal.rs",   // hard-capped search result list
        "views/themes_popover.rs", // bounded popover
    ],
    allow_prefixes: &["views/search_modal/", "views/settings/"],
    patterns: &[".overflow_y_scroll("],
    message: "unbounded .overflow_y_scroll() is forbidden (use GPUI list()/uniform_list() or document a strict cap)",
};

/// Directory prefixes whose production files run directly on the UI frame path.
const RENDER_AND_PAINT_PREFIXES: &[&str] = &[
    "canvas/screens/",
    "views/search_modal/",
    "views/settings/",
    "views/visual_lightbox/",
];

/// Render/paint modules whose helper functions run directly on the UI frame
/// path, so sync disk I/O and tree-sitter parsing are forbidden anywhere in
/// their production code.
const RENDER_AND_PAINT_MODULES: &[&str] = &[
    "canvas/make_yours.rs",
    "canvas/parts_frame.rs",
    "canvas/parts_labels.rs",
    "canvas/parts_notes.rs",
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
    "views/story_sheet.rs",
    "views/themes_popover.rs",
    "views/toolbar.rs",
    "views/visual_lightbox.rs",
    "views/welcome/agent_view.rs",
    "views/welcome/explain_view.rs",
    "views/welcome/make_yours_view.rs",
    "views/welcome/parts_view.rs",
    "views/welcome/walk_hud.rs",
    "views/welcome/ways_view.rs",
];

/// Directory prefixes for pure render/paint modules that must never open SQLite,
/// scan project visual candidates, read files synchronously, or parse TableSnapshot JSON.
const PURE_RENDER_PREFIXES: &[&str] = &["canvas/screens/", "views/visual_lightbox/"];

const PURE_RENDER_MODULES: &[&str] = &[
    "canvas/parts_frame.rs",
    "canvas/parts_labels.rs",
    "canvas/parts_notes.rs",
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

const ALLOW_SYNC_IO_OR_PARSE: &[&str] = &[];

const SYNC_IO_AND_PARSE_PATTERNS: &[&str] = &[
    "fs::read_to_string",
    "fs::read(",
    "fs::write",
    "canonicalize(",
    "highlight_source(",
    "Parser::new(",
];

const HEAVY_HOT_PATH_PATTERNS: &[&str] = &[
    "Store::open",
    "screens::candidates(",
    "TableSnapshot::from_json",
];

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

fn scan_sync_io_or_parse(file: &str, source: &str) -> Vec<String> {
    if ALLOW_SYNC_IO_OR_PARSE.contains(&file) {
        return Vec::new();
    }
    let whole_file_forbidden =
        matches_any(file, RENDER_AND_PAINT_MODULES, RENDER_AND_PAINT_PREFIXES);
    let pure_render_file = file != "views/visual_lightbox/snippet.rs"
        && matches_any(file, PURE_RENDER_MODULES, PURE_RENDER_PREFIXES);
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

#[test]
fn single_frame_choke_point() {
    let violations: Vec<String> = app_sources()
        .iter()
        .flat_map(|(rel, text)| scan_line_rule(&DIRECT_FRAME_TICK_RULE, rel, text))
        .collect();
    assert!(
        violations.is_empty(),
        "direct frame tick calls outside crate::anim::request_next_frame:\n{}",
        violations.join("\n")
    );
}

#[test]
fn no_infinite_repeat_animations() {
    let violations: Vec<String> = app_sources()
        .iter()
        .flat_map(|(rel, text)| scan_line_rule(&REPEAT_ANIMATION_RULE, rel, text))
        .collect();
    assert!(
        violations.is_empty(),
        "infinite .repeat() animations detected:\n{}",
        violations.join("\n")
    );
}

#[test]
fn no_sync_io_or_parsing_in_render_or_paint() {
    let violations: Vec<String> = app_sources()
        .iter()
        .flat_map(|(rel, text)| scan_sync_io_or_parse(rel, text))
        .collect();
    assert!(
        violations.is_empty(),
        "sync disk I/O or tree-sitter parsing in render/paint paths:\n{}",
        violations.join("\n")
    );
}

#[test]
fn no_notify_or_refresh_in_paint_or_prepaint() {
    let violations: Vec<String> = app_sources()
        .iter()
        .flat_map(|(rel, text)| scan_notify_or_refresh_in_paint(rel, text))
        .collect();
    assert!(
        violations.is_empty(),
        "cx.notify() or window.refresh() inside paint/prepaint:\n{}",
        violations.join("\n")
    );
}

#[test]
fn no_unvirtualized_scroll_lists() {
    let violations: Vec<String> = app_sources()
        .iter()
        .flat_map(|(rel, text)| scan_line_rule(&OVERFLOW_Y_SCROLL_RULE, rel, text))
        .collect();
    assert!(
        violations.is_empty(),
        "unvirtualized .overflow_y_scroll() outside bounded allowlist:\n{}",
        violations.join("\n")
    );
}

#[test]
fn guards_catch_regressions_and_honor_opt_outs() {
    assert_eq!(
        scan_line_rule(
            &DIRECT_FRAME_TICK_RULE,
            "views/example.rs",
            "window.on_next_frame(|_, _| {});"
        )
        .len(),
        1
    );
    assert!(scan_line_rule(
        &DIRECT_FRAME_TICK_RULE,
        "views/example.rs",
        "window.on_next_frame(|_, _| {}); // perf-allow: test"
    )
    .is_empty());
    assert!(scan_line_rule(
        &DIRECT_FRAME_TICK_RULE,
        "anim/wake.rs",
        "window.on_next_frame(|_, _| {});"
    )
    .is_empty());

    assert_eq!(
        scan_line_rule(
            &REPEAT_ANIMATION_RULE,
            "views/example.rs",
            "Animation::new(d).repeat()"
        )
        .len(),
        1
    );
    assert!(scan_line_rule(
        &REPEAT_ANIMATION_RULE,
        "views/example.rs",
        "\"x\".repeat(4)"
    )
    .is_empty());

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
        scan_line_rule(
            &OVERFLOW_Y_SCROLL_RULE,
            "views/example.rs",
            "div().overflow_y_scroll()"
        )
        .len(),
        1
    );
    assert!(scan_line_rule(
        &OVERFLOW_Y_SCROLL_RULE,
        "views/example.rs",
        "div().overflow_y_scroll() // perf-allow: max 5 items"
    )
    .is_empty());
}
