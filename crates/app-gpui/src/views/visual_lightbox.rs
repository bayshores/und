//! Liquid Glass Visual Inspector Lightbox for inspecting any 3D visual anchor
//! (website screenshots, notebook plots, native DataFrame tables, and diagrams).
//!
//! Opens when a person clicks a 3D visual card on Map, Story, Walkthroughs, or
//! Quiz. Left/main pane shows the full-resolution image or a scrollable native
//! DataFrame table with sticky column headers; right companion pane stays
//! compact and content-sized with plain lowercase caption, provenance,
//! syntax-highlighted generating code or notebook cell, and clickable Liquid
//! Glass actions (`Prev`, `Next`, `Jump to code`, `Remove`, `Close`).

use std::cell::RefCell;
use std::collections::HashMap;
use std::fs;
use std::ops::Range;
use std::path::Path;
use std::rc::Rc;

use gpui::prelude::FluentBuilder;
use gpui::{
    canvas, div, fill, hsla, point, px, rgb, rgba, size, AnimationExt, AnyElement, Bounds,
    ClickEvent, Corners, ElementId, FontWeight, HighlightStyle, InteractiveElement, IntoElement,
    MouseButton, ParentElement, SharedString, StatefulInteractiveElement, Styled, StyledText,
    Window,
};
use und_core::screens::{ArtifactKind, TableSnapshot};

use crate::anim::{ease_out_anim, POPOVER_TRANSITION_MS};
use crate::assets::{FONT_MONO_FAMILY, FONT_UI_FAMILY};
use crate::canvas::screens::{is_numeric_cell, LoadedScreen, ScreenImage};
use crate::syntax::{highlight_source, HighlightedDocument, HighlightedLine, SyntaxToken};
use crate::theme::{ThemeMode, ThemeTokens};
use crate::views::glass::{
    glass_code_well, glass_panel, glass_pill, glass_surface_layer, GlassPillStyle,
    GlassSurfaceTone, CODE_WELL_RADIUS, PILL_HEIGHT_ACTION, POPOVER_RADIUS,
};

const MAX_SNIPPET_LINES: usize = 18;
const SNIPPET_LINE_MAX_CHARS: usize = 120;
const TABLE_HEADER_H: f32 = 34.0;
const TABLE_ROW_H: f32 = 30.0;
const TABLE_CELL_PX: f32 = 12.0;

/// One syntax-highlighted code or notebook cell snippet shown beside a visual.
#[derive(Clone, Debug)]
pub struct CodeSnippet {
    /// 1-based starting line number (1 for notebook cells).
    pub first_line: u32,
    /// Highlighted lines ready to render with theme syntax tokens.
    pub document: Rc<HighlightedDocument>,
}

/// Complete immutable snapshot rendered by [`render_visual_lightbox`].
#[derive(Clone, Debug)]
pub struct VisualLightboxState {
    pub screen: LoadedScreen,
    /// 0-based index in the active navigation list (stack siblings first, then
    /// remaining active visuals in the scene).
    pub position: usize,
    /// Total navigable visuals in the current context.
    pub total_count: usize,
    /// True when the user can delete this visual (non-foreign map & user/agent/project source).
    pub can_remove: bool,
    /// Exact generating code or notebook cell snippet, if readable from disk.
    pub snippet: Option<CodeSnippet>,
}

impl VisualLightboxState {
    /// Builds a lightbox state for `screen`, reading and syntax-highlighting
    /// its generating code or notebook cell from `project_root`.
    pub fn build(
        project_root: &Path,
        screen: &LoadedScreen,
        position: usize,
        total_count: usize,
        foreign: bool,
    ) -> Self {
        let snippet = extract_code_snippet(project_root, screen);
        Self {
            screen: screen.clone(),
            position,
            total_count: total_count.max(1),
            can_remove: !foreign && screen.can_remove(),
            snippet,
        }
    }
}

/// Callback type for Lightbox button actions.
pub type LightboxAction = Rc<dyn Fn(&mut Window, &mut gpui::App)>;

/// Clickable actions wired by `ShellWindow::render_visual_lightbox`.
pub struct VisualLightboxActions {
    pub on_prev: LightboxAction,
    pub on_next: LightboxAction,
    pub on_jump_to_code: LightboxAction,
    pub on_remove: Option<LightboxAction>,
    pub on_close: LightboxAction,
}

#[derive(Clone, PartialEq, Eq, Hash)]
struct SnippetCacheKey {
    root: std::path::PathBuf,
    screen_id: i64,
    file: String,
    start_line: Option<u32>,
    end_line: Option<u32>,
    cell_ref: Option<String>,
}

const MAX_SNIPPET_CACHE: usize = 16;

thread_local! {
    static SNIPPET_CACHE: RefCell<HashMap<SnippetCacheKey, Option<CodeSnippet>>> =
        RefCell::new(HashMap::new());
}

/// Extracts the exact generating notebook cell (for `.ipynb` visuals with
/// `cell_ref`) or source function/file lines from disk and runs tree-sitter
/// syntax highlighting (memoized in a bounded per-thread cache so repaints and
/// Prev/Next lightbox navigation do zero I/O).
pub fn extract_code_snippet(project_root: &Path, screen: &LoadedScreen) -> Option<CodeSnippet> {
    let key = SnippetCacheKey {
        root: project_root.to_path_buf(),
        screen_id: screen.id,
        file: screen.file.clone(),
        start_line: screen.start_line,
        end_line: screen.end_line,
        cell_ref: screen.cell_ref.clone(),
    };
    if let Some(hit) = SNIPPET_CACHE.with(|cache| cache.borrow().get(&key).cloned()) {
        return hit;
    }
    let computed = extract_code_snippet_uncached(project_root, screen);
    SNIPPET_CACHE.with(|cache| {
        let mut c = cache.borrow_mut();
        if c.len() >= MAX_SNIPPET_CACHE {
            c.clear();
        }
        c.insert(key, computed.clone());
    });
    computed
}

fn extract_code_snippet_uncached(
    project_root: &Path,
    screen: &LoadedScreen,
) -> Option<CodeSnippet> {
    let full_path = project_root.join(&screen.file);
    let raw = fs::read_to_string(&full_path).ok()?; // perf-allow: runs only on bounded snippet cache miss

    if screen.file.ends_with(".ipynb") {
        if let Some(code) = extract_notebook_cell_source(&raw, screen.cell_index()) {
            let trimmed: String = code
                .lines()
                .take(MAX_SNIPPET_LINES)
                .collect::<Vec<_>>()
                .join("\n");
            if !trimmed.trim().is_empty() {
                return Some(CodeSnippet {
                    first_line: 1,
                    document: Rc::new(highlight_source("cell.py", &trimmed)), // perf-allow: runs only on bounded snippet cache miss
                });
            }
        }
        return None;
    }

    let all_lines: Vec<&str> = raw.lines().collect();
    if all_lines.is_empty() {
        return None;
    }
    let start_1 = screen.start_line.unwrap_or(1).max(1) as usize;
    let start_idx = start_1.saturating_sub(1).min(all_lines.len() - 1);
    let end_1 = screen
        .end_line
        .map(|e| (e as usize).max(start_1))
        .unwrap_or(start_1 + MAX_SNIPPET_LINES - 1);
    let count = (end_1 - start_1 + 1).clamp(1, MAX_SNIPPET_LINES);
    let end_idx = (start_idx + count).min(all_lines.len());
    let slice = all_lines[start_idx..end_idx].join("\n");
    if slice.trim().is_empty() {
        return None;
    }
    Some(CodeSnippet {
        first_line: (start_idx + 1) as u32,
        document: Rc::new(highlight_source(&screen.file, &slice)), // perf-allow: runs only on bounded snippet cache miss
    })
}

fn extract_notebook_cell_source(notebook_json: &str, cell_idx: Option<usize>) -> Option<String> {
    let root: serde_json::Value = serde_json::from_str(notebook_json).ok()?;
    let cells = root.get("cells")?.as_array()?;
    let cell = match cell_idx {
        Some(idx) => cells.get(idx)?,
        None => cells
            .iter()
            .find(|c| c.get("cell_type").and_then(|v| v.as_str()) == Some("code"))?,
    };
    let source = cell.get("source")?;
    if let Some(text) = source.as_str() {
        Some(text.to_string())
    } else if let Some(lines) = source.as_array() {
        let mut out = String::new();
        for item in lines {
            if let Some(s) = item.as_str() {
                out.push_str(s);
            }
        }
        Some(out)
    } else {
        None
    }
}

/// Renders the Liquid Glass Visual Inspector Lightbox overlay.
pub fn render_visual_lightbox(
    state: &VisualLightboxState,
    actions: VisualLightboxActions,
    theme: &ThemeTokens,
) -> AnyElement {
    let scrim = match theme.mode {
        ThemeMode::Dark => hsla(0.0, 0.0, 0.0, 0.62),
        ThemeMode::Light => hsla(0.6, 0.15, 0.08, 0.34),
    };

    let backdrop_close = Rc::clone(&actions.on_close);
    let screen_anim_key = state.screen.id as u64;
    let main_pane = if let Some(table) = state
        .screen
        .table
        .as_ref()
        .filter(|_| state.screen.is_table())
    {
        render_table_pane(table, theme)
    } else if let Some(image) = state.screen.image.as_ref() {
        render_image_pane(image, state.screen.kind, theme)
    } else {
        render_empty_visual_fallback(theme)
    };
    let animated_main_pane = div().flex_shrink_0().child(main_pane).with_animation(
        ElementId::NamedInteger("visual-lightbox-main-step".into(), screen_anim_key),
        ease_out_anim(140),
        |el, t| el.opacity(0.3 + 0.7 * t).mt(px((1.0 - t) * 5.0)),
    );

    let companion_pane = render_companion_pane(state, &actions, theme);

    div()
        .id("visual-lightbox-backdrop")
        .debug_selector(|| "visual-lightbox-backdrop".to_string())
        .absolute()
        .top(px(52.0))
        .left_0()
        .right_0()
        .bottom_0()
        .bg(scrim)
        .flex()
        .items_center()
        .justify_center()
        .p(px(28.0))
        .on_mouse_down(MouseButton::Left, move |_, window, cx| {
            backdrop_close(window, cx);
        })
        .on_scroll_wheel(|_, _, cx| cx.stop_propagation())
        .child(
            glass_panel(
                theme,
                theme.popover_bg,
                POPOVER_RADIUS,
                GlassSurfaceTone::Popover,
            )
            .id("visual-lightbox-panel")
            .debug_selector(|| "visual-lightbox-panel".to_string())
            .max_w(px(1040.0))
            .max_h(px(640.0))
            .p(px(20.0))
            .flex()
            .flex_row()
            .items_start()
            .gap(px(20.0))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_scroll_wheel(|_, _, cx| cx.stop_propagation())
            .child(animated_main_pane)
            .child(companion_pane)
            .with_animation(
                ElementId::Name("visual-lightbox-panel-in".into()),
                ease_out_anim(POPOVER_TRANSITION_MS),
                |el, t| el.opacity(t).mt(px((1.0 - t) * 8.0)),
            ),
        )
        .with_animation(
            ElementId::Name("visual-lightbox-backdrop-in".into()),
            ease_out_anim(POPOVER_TRANSITION_MS),
            |el, t| el.opacity(t),
        )
        .into_any_element()
}

fn render_image_pane(image: &ScreenImage, kind: ArtifactKind, theme: &ThemeTokens) -> AnyElement {
    let (iw, ih) = image.dimensions();
    let aspect = (iw.max(1) as f32) / (ih.max(1) as f32);
    // Size the viewport closely to the image's natural aspect ratio so there is
    // never a huge empty box around a wide or tall visual.
    let (box_w, box_h) = if aspect >= 1.0 {
        let w = (aspect * 380.0).clamp(420.0, 620.0);
        let h = (w / aspect).clamp(240.0, 460.0);
        (w, h)
    } else {
        let h = 460.0_f32;
        let w = (h * aspect).clamp(320.0, 560.0);
        (w, h)
    };
    let render_img = image.render_image();
    let needs_paper_matte =
        image.has_transparency() && matches!(kind, ArtifactKind::Plot | ArtifactKind::Diagram);

    div()
        .id("visual-lightbox-image")
        .debug_selector(|| "visual-lightbox-image".to_string())
        .relative()
        .flex_shrink_0()
        .w(px(box_w))
        .h(px(box_h))
        .overflow_hidden()
        .rounded(px(CODE_WELL_RADIUS))
        .bg(rgb(theme.surface_code))
        .child(glass_surface_layer(
            CODE_WELL_RADIUS,
            theme.mode,
            GlassSurfaceTone::CodeWell,
        ))
        .child(
            canvas(
                |_, _, _| (),
                move |bounds, _, window, _| {
                    let pad = 10.0_f32;
                    let avail_w = (f32::from(bounds.size.width) - 2.0 * pad).max(1.0);
                    let avail_h = (f32::from(bounds.size.height) - 2.0 * pad).max(1.0);
                    let scale = (avail_w / iw.max(1) as f32).min(avail_h / ih.max(1) as f32);
                    let draw_w = (iw as f32 * scale).max(1.0);
                    let draw_h = (ih as f32 * scale).max(1.0);
                    let ox = f32::from(bounds.origin.x) + pad + (avail_w - draw_w) * 0.5;
                    let oy = f32::from(bounds.origin.y) + pad + (avail_h - draw_h) * 0.5;
                    let target = Bounds {
                        origin: point(px(ox), px(oy)),
                        size: size(px(draw_w), px(draw_h)),
                    };
                    if needs_paper_matte {
                        window.paint_quad(
                            fill(target, hsla(0.6, 0.10, 0.96, 0.98)).corner_radii(px(6.0)),
                        );
                    }
                    let _ = window.paint_image(
                        target,
                        Corners::all(px(6.0)),
                        render_img.clone(),
                        0,
                        false,
                    );
                },
            )
            .size_full(),
        )
        .into_any_element()
}

fn render_table_pane(table: &TableSnapshot, theme: &ThemeTokens) -> AnyElement {
    let col_count = table
        .headers
        .len()
        .max(table.rows.first().map_or(0, Vec::len))
        .max(1);

    // Determine numeric alignment and crisp uniform column widths once so
    // sticky headers and every data row align to the exact pixel.
    let mut numeric_cols = vec![false; col_count];
    let mut col_widths = vec![84.0_f32; col_count];
    for col in 0..col_count {
        let hdr_chars = table.headers.get(col).map_or(0, |h| h.chars().count());
        let mut max_chars = hdr_chars;
        let mut num_hits = 0usize;
        let mut non_empty = 0usize;
        for row in &table.rows {
            if let Some(cell) = row.get(col) {
                let len = cell.chars().count();
                if len > max_chars {
                    max_chars = len;
                }
                if !cell.trim().is_empty() {
                    non_empty += 1;
                    if is_numeric_cell(cell) {
                        num_hits += 1;
                    }
                }
            }
        }
        numeric_cols[col] = non_empty > 0 && num_hits * 2 >= non_empty;
        col_widths[col] = (max_chars.min(24) as f32 * 7.6 + 2.0 * TABLE_CELL_PX).clamp(76.0, 196.0);
    }

    let total_table_w: f32 = col_widths.iter().sum();
    let pane_w = total_table_w.clamp(420.0, 620.0);
    let row_content_w = total_table_w.max(pane_w);
    let visible_rows_h = (table.rows.len().clamp(3, 12) as f32) * TABLE_ROW_H;
    let body_h = visible_rows_h.clamp(120.0, 380.0);

    // Sticky column header row.
    let header_bg = match theme.mode {
        ThemeMode::Dark => rgba(theme.control_bg),
        ThemeMode::Light => rgba(theme.control_bg),
    };
    let header_cells: Vec<AnyElement> = (0..col_count)
        .map(|col| {
            let label = table.headers.get(col).map(String::as_str).unwrap_or("");
            let is_num = numeric_cols[col];
            div()
                .flex_shrink_0()
                .w(px(col_widths[col]))
                .h(px(TABLE_HEADER_H))
                .px(px(TABLE_CELL_PX))
                .flex()
                .items_center()
                .when(is_num, |el| el.justify_end())
                .overflow_hidden()
                .font_family(FONT_UI_FAMILY)
                .text_size(px(12.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(theme.text_primary))
                .child(div().whitespace_nowrap().child(label.to_string()))
                .into_any_element()
        })
        .collect();

    // Scrollable body rows with alternating subtle glass tint and equal heights.
    let stripe_bg = match theme.mode {
        ThemeMode::Dark => hsla(0.0, 0.0, 1.0, 0.032),
        ThemeMode::Light => hsla(0.6, 0.15, 0.10, 0.035),
    };
    let body_rows: Vec<AnyElement> = table
        .rows
        .iter()
        .enumerate()
        .map(|(r_idx, row)| {
            let cells: Vec<AnyElement> = (0..col_count)
                .map(|col| {
                    let val = row.get(col).map(String::as_str).unwrap_or("");
                    let is_num = numeric_cols[col];
                    div()
                        .flex_shrink_0()
                        .w(px(col_widths[col]))
                        .h(px(TABLE_ROW_H))
                        .px(px(TABLE_CELL_PX))
                        .flex()
                        .items_center()
                        .when(is_num, |el| el.justify_end())
                        .overflow_hidden()
                        .font_family(FONT_MONO_FAMILY)
                        .text_size(px(12.0))
                        .text_color(rgb(theme.text_secondary))
                        .child(div().whitespace_nowrap().child(val.to_string()))
                        .into_any_element()
                })
                .collect();

            div()
                .flex_shrink_0()
                .w(px(row_content_w))
                .h(px(TABLE_ROW_H))
                .border_t_1()
                .border_color(rgba(theme.border_subtle))
                .when(r_idx % 2 == 1, |el| el.bg(stripe_bg))
                .flex()
                .flex_row()
                .items_center()
                .children(cells)
                .into_any_element()
        })
        .collect();

    let footer_note = format_table_dimensions(table.rows.len(), table.total_rows, table.total_cols);

    div()
        .id("visual-lightbox-table")
        .debug_selector(|| "visual-lightbox-table".to_string())
        .relative()
        .flex_shrink_0()
        .w(px(pane_w))
        .overflow_hidden()
        .rounded(px(CODE_WELL_RADIUS))
        .bg(rgb(theme.surface_code))
        .flex()
        .flex_col()
        .child(glass_surface_layer(
            CODE_WELL_RADIUS,
            theme.mode,
            GlassSurfaceTone::CodeWell,
        ))
        // Sticky header row pinned above the scrolling body.
        .child(
            div()
                .id("visual-lightbox-table-header")
                .debug_selector(|| "visual-lightbox-table-header".to_string())
                .relative()
                .flex_shrink_0()
                .w_full()
                .h(px(TABLE_HEADER_H))
                .overflow_hidden()
                .bg(header_bg)
                .border_b_1()
                .border_color(rgba(theme.border_subtle))
                .flex()
                .flex_row()
                .items_center()
                .children(header_cells),
        )
        // Scrollable rows container.
        .child(
            div()
                .id("visual-lightbox-table-body")
                .relative()
                .w_full()
                .h(px(body_h))
                .overflow_y_scroll() // perf-allow: strictly capped at MAX_TABLE_ROWS (40)
                .flex()
                .flex_col()
                .children(body_rows),
        )
        // Exact row x col footer strip.
        .child(
            div()
                .relative()
                .flex_shrink_0()
                .w_full()
                .px(px(TABLE_CELL_PX))
                .py(px(8.0))
                .border_t_1()
                .border_color(rgba(theme.border_subtle))
                .font_family(FONT_MONO_FAMILY)
                .text_size(px(11.5))
                .text_color(rgb(theme.text_muted))
                .child(footer_note),
        )
        .into_any_element()
}

fn format_table_dimensions(shown_rows: usize, total_rows: usize, total_cols: usize) -> String {
    let row_word = if total_rows == 1 { "row" } else { "rows" };
    let col_word = if total_cols == 1 { "column" } else { "columns" };
    if shown_rows < total_rows {
        format!("showing {shown_rows} of {total_rows} {row_word}, {total_cols} {col_word}")
    } else {
        format!("{total_rows} {row_word} by {total_cols} {col_word}")
    }
}

fn render_empty_visual_fallback(theme: &ThemeTokens) -> AnyElement {
    div()
        .w(px(420.0))
        .h(px(260.0))
        .rounded(px(CODE_WELL_RADIUS))
        .bg(rgb(theme.surface_code))
        .flex()
        .items_center()
        .justify_center()
        .font_family(FONT_UI_FAMILY)
        .text_size(px(13.0))
        .text_color(rgb(theme.text_muted))
        .child("this visual could not be loaded")
        .into_any_element()
}

fn render_companion_pane(
    state: &VisualLightboxState,
    actions: &VisualLightboxActions,
    theme: &ThemeTokens,
) -> AnyElement {
    let screen = &state.screen;
    let caption = screen.display_caption();
    let provenance = screen.source_phrase();

    let mut pane = div()
        .id("visual-lightbox-companion")
        .debug_selector(|| "visual-lightbox-companion".to_string())
        .relative()
        .w(px(336.0))
        .flex_shrink_0()
        .flex()
        .flex_col()
        .justify_between()
        .gap(px(14.0));

    // Top content block: plain lowercase caption, provenance, optional stale
    // warning, and syntax-highlighted generating code or notebook cell.
    let mut top = div().flex().flex_col().gap(px(10.0)).child(
        div()
            .flex()
            .flex_col()
            .gap(px(4.0))
            .child(
                div()
                    .font_family(FONT_UI_FAMILY)
                    .text_size(px(17.0))
                    .font_weight(FontWeight::NORMAL)
                    .line_height(px(23.0))
                    .text_color(rgb(theme.text_primary))
                    .child(caption),
            )
            .child(
                div()
                    .font_family(FONT_UI_FAMILY)
                    .text_size(px(13.0))
                    .text_color(rgb(theme.text_secondary))
                    .child(provenance),
            ),
    );

    if screen.out_of_date {
        top = top.child(
            div()
                .font_family(FONT_UI_FAMILY)
                .text_size(px(12.5))
                .text_color(rgb(theme.accent_warning))
                .child("this visual is older than the code, it may be out of date"),
        );
    }

    // Generating code / notebook cell well with syntax highlighting.
    let code_block = render_code_snippet_well(&screen.place, state.snippet.as_ref(), theme);
    top = top.child(code_block);

    // Bottom action controls: stacked nav row (if multiple visuals exist) +
    // primary action pills (`Jump to code`, optional `Remove`, `Close`).
    let mut footer = div().flex().flex_col().gap(px(10.0));

    if state.total_count > 1 {
        let on_prev = Rc::clone(&actions.on_prev);
        let on_next = Rc::clone(&actions.on_next);
        let counter = format!("{} of {}", state.position + 1, state.total_count);
        footer = footer.child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(px(8.0))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(8.0))
                        .child(
                            glass_pill(
                                "visual-lightbox-prev",
                                "Prev",
                                GlassPillStyle::Quiet,
                                PILL_HEIGHT_ACTION,
                                theme.popover_bg,
                                theme,
                            )
                            .debug_selector(|| "visual-lightbox-prev".to_string())
                            .on_click(move |_: &ClickEvent, window, cx| on_prev(window, cx)),
                        )
                        .child(
                            glass_pill(
                                "visual-lightbox-next",
                                "Next",
                                GlassPillStyle::Quiet,
                                PILL_HEIGHT_ACTION,
                                theme.popover_bg,
                                theme,
                            )
                            .debug_selector(|| "visual-lightbox-next".to_string())
                            .on_click(move |_: &ClickEvent, window, cx| on_next(window, cx)),
                        ),
                )
                .child(
                    div()
                        .font_family(FONT_MONO_FAMILY)
                        .text_size(px(12.0))
                        .text_color(rgb(theme.text_muted))
                        .child(counter),
                ),
        );
    }

    let on_jump = Rc::clone(&actions.on_jump_to_code);
    let on_close = Rc::clone(&actions.on_close);
    let mut action_row = div()
        .flex()
        .flex_row()
        .items_center()
        .flex_wrap()
        .gap(px(8.0))
        .child(
            glass_pill(
                "visual-lightbox-jump",
                "Jump to code",
                GlassPillStyle::Main,
                PILL_HEIGHT_ACTION,
                theme.popover_bg,
                theme,
            )
            .debug_selector(|| "visual-lightbox-jump".to_string())
            .on_click(move |_: &ClickEvent, window, cx| on_jump(window, cx)),
        );

    if state.can_remove {
        if let Some(on_remove) = actions.on_remove.as_ref().map(Rc::clone) {
            action_row = action_row.child(
                glass_pill(
                    "visual-lightbox-remove",
                    "Remove",
                    GlassPillStyle::Quiet,
                    PILL_HEIGHT_ACTION,
                    theme.popover_bg,
                    theme,
                )
                .debug_selector(|| "visual-lightbox-remove".to_string())
                .on_click(move |_: &ClickEvent, window, cx| on_remove(window, cx)),
            );
        }
    }

    action_row = action_row.child(
        glass_pill(
            "visual-lightbox-close",
            "Close",
            GlassPillStyle::Quiet,
            PILL_HEIGHT_ACTION,
            theme.popover_bg,
            theme,
        )
        .debug_selector(|| "visual-lightbox-close".to_string())
        .on_click(move |_: &ClickEvent, window, cx| on_close(window, cx)),
    );

    footer = footer.child(action_row);
    let animated_top = top.with_animation(
        ElementId::NamedInteger("visual-lightbox-meta-step".into(), screen.id as u64),
        ease_out_anim(140),
        |el, t| el.opacity(0.35 + 0.65 * t).mt(px((1.0 - t) * 4.0)),
    );
    pane = pane.child(animated_top).child(footer);
    pane.into_any_element()
}

fn render_code_snippet_well(
    place: &str,
    snippet: Option<&CodeSnippet>,
    theme: &ThemeTokens,
) -> AnyElement {
    let mut well = glass_code_well(theme, Some(theme.accent_primary))
        .id("visual-lightbox-code")
        .debug_selector(|| "visual-lightbox-code".to_string())
        .flex()
        .flex_col()
        .child(
            div()
                .relative()
                .px(px(14.0))
                .py(px(8.0))
                .border_b_1()
                .border_color(rgba(theme.border_subtle))
                .font_family(FONT_MONO_FAMILY)
                .text_size(px(11.5))
                .text_color(rgb(theme.text_muted))
                .child(place.to_string()),
        );

    if let Some(snippet) = snippet {
        let code_rows: Vec<AnyElement> = snippet
            .document
            .lines
            .iter()
            .enumerate()
            .map(|(i, line)| {
                let line_no = snippet.first_line + i as u32;
                let styled = build_styled_code_line(line, theme);
                div()
                    .flex()
                    .flex_row()
                    .items_start()
                    .gap(px(10.0))
                    .min_h(px(18.0))
                    .child(
                        div()
                            .flex_shrink_0()
                            .w(px(26.0))
                            .font_family(FONT_MONO_FAMILY)
                            .text_size(px(11.0))
                            .line_height(px(18.0))
                            .text_color(rgb(theme.text_muted))
                            .child(format!("{line_no:>3}")),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .font_family(FONT_MONO_FAMILY)
                            .text_size(px(11.5))
                            .line_height(px(18.0))
                            .text_color(rgb(theme.syntax_code))
                            .child(styled),
                    )
                    .into_any_element()
            })
            .collect();

        well = well.child(
            div()
                .id("visual-lightbox-code-scroll")
                .relative()
                .max_h(px(230.0))
                .overflow_y_scroll() // perf-allow: strictly capped at MAX_SNIPPET_LINES (18)
                .px(px(12.0))
                .py(px(8.0))
                .flex()
                .flex_col()
                .children(code_rows),
        );
    }

    well.into_any_element()
}

fn build_styled_code_line(line: &HighlightedLine, theme: &ThemeTokens) -> StyledText {
    let (display_text, max_byte) = truncate_line(&line.text, SNIPPET_LINE_MAX_CHARS);
    let highlights: Vec<(Range<usize>, HighlightStyle)> = line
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
    StyledText::new(SharedString::from(display_text)).with_highlights(highlights)
}

fn truncate_line(text: &str, max_chars: usize) -> (String, usize) {
    if text.chars().count() <= max_chars {
        return (text.to_string(), text.len());
    }
    let keep = max_chars.saturating_sub(1);
    let cut = text
        .char_indices()
        .nth(keep)
        .map(|(i, _)| i)
        .unwrap_or(text.len());
    let mut out = String::with_capacity(cut + 3);
    out.push_str(&text[..cut]);
    out.push('…');
    (out, cut)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    use std::path::PathBuf;
    use std::rc::Rc;

    use gpui::{Context, Render, TestAppContext};
    use und_core::screens::Source;

    struct LightboxHost {
        state: VisualLightboxState,
        theme: ThemeTokens,
        next_clicks: Rc<Cell<usize>>,
        jump_clicks: Rc<Cell<usize>>,
        close_clicks: Rc<Cell<usize>>,
    }

    impl Render for LightboxHost {
        fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
            let next = Rc::clone(&self.next_clicks);
            let jump = Rc::clone(&self.jump_clicks);
            let close = Rc::clone(&self.close_clicks);
            div().relative().size_full().child(render_visual_lightbox(
                &self.state,
                VisualLightboxActions {
                    on_prev: Rc::new(|_, _| {}),
                    on_next: Rc::new(move |_, _| next.set(next.get() + 1)),
                    on_jump_to_code: Rc::new(move |_, _| jump.set(jump.get() + 1)),
                    on_remove: Some(Rc::new(|_, _| {})),
                    on_close: Rc::new(move |_, _| close.set(close.get() + 1)),
                },
                &self.theme,
            ))
        }
    }

    fn fixture_notebook_root() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/notebook-ds")
    }

    fn sample_plot_screen() -> LoadedScreen {
        let mut rgba = vec![0u8; 200 * 120 * 4];
        for y in 0..120usize {
            for x in 0..200usize {
                let i = (y * 200 + x) * 4;
                let px_color = if y > 96 || x < 18 {
                    [30, 36, 48, 255]
                } else if (x / 20) % 2 == 0 && y > 40 {
                    [110, 178, 245, 255]
                } else {
                    [244, 246, 250, 255]
                };
                rgba[i..i + 4].copy_from_slice(&px_color);
            }
        }
        LoadedScreen {
            id: 101,
            node: 0,
            fallback_node: Some(0),
            target_id: "analysis.ipynb#explore".to_string(),
            file: "analysis.ipynb".to_string(),
            start_line: Some(1),
            end_line: Some(12),
            function_name: "explore".to_string(),
            place: "analysis.ipynb · cell 4".to_string(),
            kind: ArtifactKind::Plot,
            source: Source::NotebookOutput,
            caption: Some("daily sales by temperature".to_string()),
            cell_ref: Some("cell:3:0".to_string()),
            label: None,
            out_of_date: false,
            image: Some(ScreenImage::from_rgba(200, 120, rgba).expect("valid RGBA")),
            table: None,
        }
    }

    fn sample_table_screen() -> LoadedScreen {
        LoadedScreen {
            id: 102,
            node: 0,
            fallback_node: Some(0),
            target_id: "analysis.ipynb#clean".to_string(),
            file: "analysis.ipynb".to_string(),
            start_line: Some(1),
            end_line: Some(10),
            function_name: "clean".to_string(),
            place: "analysis.ipynb · cell 2".to_string(),
            kind: ArtifactKind::Table,
            source: Source::NotebookOutput,
            caption: Some("cleaned sales preview".to_string()),
            cell_ref: Some("cell:1:0".to_string()),
            label: None,
            out_of_date: false,
            image: None,
            table: Some(TableSnapshot {
                caption: Some("cleaned sales preview".to_string()),
                headers: vec![
                    "date".to_string(),
                    "temp_f".to_string(),
                    "revenue".to_string(),
                    "region".to_string(),
                ],
                rows: vec![
                    vec![
                        "2026-01-01".to_string(),
                        "68.4".to_string(),
                        "$1,420".to_string(),
                        "west".to_string(),
                    ],
                    vec![
                        "2026-01-02".to_string(),
                        "71.0".to_string(),
                        "$1,690".to_string(),
                        "west".to_string(),
                    ],
                    vec![
                        "2026-01-03".to_string(),
                        "64.2".to_string(),
                        "$1,180".to_string(),
                        "north".to_string(),
                    ],
                ],
                total_rows: 120,
                total_cols: 4,
            }),
        }
    }

    #[gpui::test]
    fn lightbox_renders_plot_and_native_dataframe_table_cleanly(cx: &mut TestAppContext) {
        let root = fixture_notebook_root();
        let plot_state = VisualLightboxState::build(&root, &sample_plot_screen(), 0, 2, false);
        assert!(
            plot_state.snippet.is_some(),
            "expected notebook cell snippet extracted from analysis.ipynb"
        );
        assert!(
            !plot_state.can_remove,
            "auto-extracted notebook output should not show Remove"
        );

        let next_clicks = Rc::new(Cell::new(0));
        let jump_clicks = Rc::new(Cell::new(0));
        let close_clicks = Rc::new(Cell::new(0));

        let (window, cx) = cx.add_window_view({
            let next_clicks = Rc::clone(&next_clicks);
            let jump_clicks = Rc::clone(&jump_clicks);
            let close_clicks = Rc::clone(&close_clicks);
            move |_, _| LightboxHost {
                state: plot_state.clone(),
                theme: ThemeTokens::static_noir(),
                next_clicks,
                jump_clicks,
                close_clicks,
            }
        });
        cx.run_until_parked();

        // Plot lightbox mounts image pane, code well, Prev/Next, Jump to code, Close.
        let img_bounds = cx
            .debug_bounds("visual-lightbox-image")
            .expect("image pane rendered");
        assert!(f32::from(img_bounds.size.width) >= 320.0);
        assert!(cx.debug_bounds("visual-lightbox-code").is_some());
        assert!(cx.debug_bounds("visual-lightbox-remove").is_none());

        let next_bounds = cx
            .debug_bounds("visual-lightbox-next")
            .expect("Next pill rendered");
        cx.simulate_click(next_bounds.center(), gpui::Modifiers::none());
        cx.run_until_parked();
        assert_eq!(next_clicks.get(), 1);

        let jump_bounds = cx
            .debug_bounds("visual-lightbox-jump")
            .expect("Jump to code pill rendered");
        cx.simulate_click(jump_bounds.center(), gpui::Modifiers::none());
        cx.run_until_parked();
        assert_eq!(jump_clicks.get(), 1);

        // Swap to native DataFrame TableSnapshot and verify sticky header + table body render cleanly.
        let mut table_screen = sample_table_screen();
        table_screen.source = Source::Person; // test Remove visibility for user visuals too
        let table_state = VisualLightboxState::build(&root, &table_screen, 1, 2, false);
        assert!(table_state.can_remove);
        window.update(cx, |host, cx| {
            host.state = table_state;
            cx.notify();
        });
        cx.run_until_parked();

        let table_bounds = cx
            .debug_bounds("visual-lightbox-table")
            .expect("native DataFrame table pane rendered");
        let hdr_bounds = cx
            .debug_bounds("visual-lightbox-table-header")
            .expect("sticky table header rendered");
        assert!(f32::from(table_bounds.size.width) >= 400.0);
        assert!((f32::from(hdr_bounds.size.height) - TABLE_HEADER_H).abs() < 1.0);
        assert!(cx.debug_bounds("visual-lightbox-remove").is_some());

        let close_bounds = cx
            .debug_bounds("visual-lightbox-close")
            .expect("Close pill rendered");
        cx.simulate_click(close_bounds.center(), gpui::Modifiers::none());
        cx.run_until_parked();
        assert_eq!(close_clicks.get(), 1);
    }

    #[test]
    fn format_table_dimensions_uses_plain_american_english() {
        assert_eq!(format_table_dimensions(1, 1, 1), "1 row by 1 column");
        assert_eq!(format_table_dimensions(10, 10, 4), "10 rows by 4 columns");
        assert_eq!(
            format_table_dimensions(40, 1200, 8),
            "showing 40 of 1200 rows, 8 columns"
        );
    }

    #[gpui::test]
    fn lightbox_entrance_and_step_animations_honor_motion_setting(cx: &mut TestAppContext) {
        let root = fixture_notebook_root();
        let plot_state = VisualLightboxState::build(&root, &sample_plot_screen(), 0, 2, false);
        let table_state = VisualLightboxState::build(&root, &sample_table_screen(), 1, 2, false);

        for less_motion in [false, true] {
            crate::platform::set_less_motion(less_motion);
            let (window, cx) = cx.add_window_view({
                let plot_state = plot_state.clone();
                move |_, _| LightboxHost {
                    state: plot_state,
                    theme: ThemeTokens::static_noir(),
                    next_clicks: Rc::new(Cell::new(0)),
                    jump_clicks: Rc::new(Cell::new(0)),
                    close_clicks: Rc::new(Cell::new(0)),
                }
            });
            cx.run_until_parked();
            assert!(
                cx.debug_bounds("visual-lightbox-backdrop").is_some(),
                "backdrop must mount (less_motion={less_motion})"
            );
            assert!(
                cx.debug_bounds("visual-lightbox-panel").is_some(),
                "panel must mount (less_motion={less_motion})"
            );
            assert!(
                cx.debug_bounds("visual-lightbox-image").is_some(),
                "image pane must mount (less_motion={less_motion})"
            );

            // Step to Next visual (table) and verify animated content swap mounts cleanly.
            window.update(cx, |host, cx| {
                host.state = table_state.clone();
                cx.notify();
            });
            cx.run_until_parked();
            assert!(
                cx.debug_bounds("visual-lightbox-table").is_some(),
                "table pane must mount after Prev/Next step (less_motion={less_motion})"
            );
        }
        crate::platform::set_less_motion(false);
    }
}
