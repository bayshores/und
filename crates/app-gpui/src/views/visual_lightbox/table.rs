//! Native scrollable DataFrame table pane for the Visual Inspector Lightbox.

use gpui::prelude::FluentBuilder;
use gpui::{
    div, hsla, px, rgb, rgba, AnyElement, FontWeight, InteractiveElement, IntoElement,
    ParentElement, StatefulInteractiveElement, Styled,
};
use und_core::screens::TableSnapshot;

use crate::assets::{FONT_MONO_FAMILY, FONT_UI_FAMILY};
use crate::canvas::screens::is_numeric_cell;
use crate::theme::{ThemeMode, ThemeTokens};
use crate::views::glass::glass_code_well;

pub(super) const TABLE_HEADER_H: f32 = 34.0;
const TABLE_ROW_H: f32 = 30.0;
const TABLE_CELL_PX: f32 = 12.0;

pub(super) fn render_table_pane(table: &TableSnapshot, theme: &ThemeTokens) -> AnyElement {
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

    let header_bg = rgba(theme.control_bg);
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

    glass_code_well(theme, None)
        .id("visual-lightbox-table")
        .debug_selector(|| "visual-lightbox-table".to_string())
        .flex_shrink_0()
        .w(px(pane_w))
        .flex()
        .flex_col()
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

pub(super) fn format_table_dimensions(
    shown_rows: usize,
    total_rows: usize,
    total_cols: usize,
) -> String {
    let row_word = if total_rows == 1 { "row" } else { "rows" };
    let col_word = if total_cols == 1 { "column" } else { "columns" };
    if shown_rows < total_rows {
        format!("showing {shown_rows} of {total_rows} {row_word}, {total_cols} {col_word}")
    } else {
        format!("{total_rows} {row_word} by {total_cols} {col_word}")
    }
}
