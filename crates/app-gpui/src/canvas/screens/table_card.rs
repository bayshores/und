//! Native vector/text DataFrame mini-table card emitted directly on the 3D canvas.

use gpui::{point, size, Bounds, FontWeight};
use und_core::screens::TableSnapshot;

use crate::canvas::parts_frame::{mix, DrawOp, Measure, PartsColors, Thing};

use super::model::is_numeric_cell;
use super::IMAGE_RADIUS;

const TABLE_MIN_W: f32 = 30.0;
const TABLE_MIN_H: f32 = 24.0;
const TABLE_HEADER_H: f32 = 18.0;
const TABLE_FOOTER_H: f32 = 15.0;
const TABLE_ROW_H: f32 = 15.0;
const TABLE_PAD_X: f32 = 4.0;
const TABLE_MIN_COL_W: f32 = 36.0;
const TABLE_MAX_COLS: usize = 4;
const TABLE_MAX_ROWS: usize = 4;
const TABLE_HEADER_SIZE: f32 = 8.5;
const TABLE_HEADER_LH: f32 = 12.0;
const TABLE_CELL_SIZE: f32 = 8.0;
const TABLE_CELL_LH: f32 = 11.5;
const TABLE_FOOTER_SIZE: f32 = 8.0;
const TABLE_FOOTER_LH: f32 = 11.0;
const TABLE_BG_MIX: f32 = 0.45;
const TABLE_BG_ALPHA: f32 = 0.96;
const TABLE_HEADER_TINT: f32 = 0.14;
const TABLE_STRIPE_ALPHA: f32 = 0.04;

pub(super) fn fit_mono_text(
    text: &str,
    font_size: f32,
    weight: FontWeight,
    max_w: f32,
    measure: &dyn Measure,
) -> String {
    if max_w <= 4.0 || text.is_empty() {
        return String::new();
    }
    if measure.width(text, font_size, weight, true) <= max_w {
        return text.to_string();
    }
    // Binary search over character length (O(log N) width queries instead of linear).
    let chars: Vec<char> = text.chars().collect();
    let mut lo = 0usize;
    let mut hi = chars.len().saturating_sub(1);
    let mut best = String::new();
    while lo < hi {
        let mid = lo + (hi - lo).div_ceil(2);
        let mut cand: String = chars[..mid].iter().collect();
        cand.push('…');
        if measure.width(&cand, font_size, weight, true) <= max_w {
            best = cand;
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    best
}

/// Emits a crisp native vector/text DataFrame mini-table directly inside
/// `inner` on the 3D canvas — zero rasterized blur.
pub(super) fn emit_table_card(
    ops: &mut Vec<DrawOp>,
    inner: Bounds<f32>,
    table: &TableSnapshot,
    colors: &PartsColors,
    alpha: f32,
    what: Thing,
    measure: &dyn Measure,
) {
    let w = inner.size.width;
    let h = inner.size.height;
    if w < TABLE_MIN_W || h < TABLE_MIN_H {
        return;
    }

    // Crisp recessed table surface.
    let bg = mix(colors.canvas, colors.slab.top, TABLE_BG_MIX).opacity(TABLE_BG_ALPHA * alpha);
    ops.push(DrawOp::Rect {
        bounds: inner,
        radius: IMAGE_RADIUS,
        fill: bg,
        border: None,
        what,
    });

    let body_top = inner.origin.y + TABLE_HEADER_H;
    let body_h = (h - TABLE_HEADER_H - TABLE_FOOTER_H).max(0.0);

    // Header tint strip.
    ops.push(DrawOp::Rect {
        bounds: Bounds {
            origin: inner.origin,
            size: size(w, TABLE_HEADER_H.min(h)),
        },
        radius: IMAGE_RADIUS,
        fill: colors.accent.opacity(TABLE_HEADER_TINT * alpha),
        border: None,
        what,
    });
    ops.push(DrawOp::Line {
        from: point(inner.origin.x, body_top),
        to: point(inner.origin.x + w, body_top),
        width: 1.0,
        color: colors.tag_edge.opacity(0.75 * alpha),
        what,
    });

    // Determine how many columns fit comfortably (up to 4).
    let total_cols = table
        .headers
        .len()
        .max(table.rows.first().map_or(0, Vec::len));
    let max_fit = ((w - 2.0 * TABLE_PAD_X) / TABLE_MIN_COL_W).floor().max(1.0) as usize;
    let visible_cols = total_cols.clamp(1, max_fit.min(TABLE_MAX_COLS));
    let col_w = (w - 2.0 * TABLE_PAD_X) / visible_cols as f32;

    // Header labels.
    let hdr_y = inner.origin.y + (TABLE_HEADER_H - TABLE_HEADER_LH) * 0.5;
    for col in 0..visible_cols {
        let raw = table.headers.get(col).map(String::as_str).unwrap_or("");
        let fitted = fit_mono_text(
            raw,
            TABLE_HEADER_SIZE,
            FontWeight::MEDIUM,
            col_w - TABLE_PAD_X,
            measure,
        );
        if !fitted.is_empty() {
            let x = inner.origin.x + TABLE_PAD_X + col as f32 * col_w + 2.0;
            ops.push(DrawOp::Text {
                text: fitted,
                at: point(x, hdr_y),
                size: TABLE_HEADER_SIZE,
                line_height: TABLE_HEADER_LH,
                color: colors.text.opacity(0.95 * alpha),
                weight: FontWeight::MEDIUM,
                mono: true,
                halo: None,
                what,
            });
        }
    }

    // Data rows (up to 4 compact rows).
    let max_rows = ((body_h / TABLE_ROW_H).floor() as usize).min(TABLE_MAX_ROWS);
    for (r_idx, row) in table.rows.iter().take(max_rows).enumerate() {
        let ry = body_top + r_idx as f32 * TABLE_ROW_H;
        if r_idx % 2 == 1 {
            ops.push(DrawOp::Rect {
                bounds: Bounds {
                    origin: point(inner.origin.x + 1.0, ry),
                    size: size((w - 2.0).max(1.0), TABLE_ROW_H),
                },
                radius: 0.0,
                fill: colors.text.opacity(TABLE_STRIPE_ALPHA * alpha),
                border: None,
                what,
            });
        }
        for col in 0..visible_cols {
            let raw = row.get(col).map(String::as_str).unwrap_or("");
            let fitted = fit_mono_text(
                raw,
                TABLE_CELL_SIZE,
                FontWeight::NORMAL,
                col_w - TABLE_PAD_X,
                measure,
            );
            if fitted.is_empty() {
                continue;
            }
            let text_w = measure.width(&fitted, TABLE_CELL_SIZE, FontWeight::NORMAL, true);
            let cell_left = inner.origin.x + TABLE_PAD_X + col as f32 * col_w + 2.0;
            let x = if is_numeric_cell(raw) {
                (cell_left + (col_w - TABLE_PAD_X) - text_w).max(cell_left)
            } else {
                cell_left
            };
            let ty = ry + (TABLE_ROW_H - TABLE_CELL_LH) * 0.5;
            ops.push(DrawOp::Text {
                text: fitted,
                at: point(x, ty),
                size: TABLE_CELL_SIZE,
                line_height: TABLE_CELL_LH,
                color: colors.text.opacity(0.86 * alpha),
                weight: FontWeight::NORMAL,
                mono: true,
                halo: None,
                what,
            });
        }
        if r_idx + 1 < max_rows {
            ops.push(DrawOp::Line {
                from: point(inner.origin.x + 2.0, ry + TABLE_ROW_H),
                to: point(inner.origin.x + w - 2.0, ry + TABLE_ROW_H),
                width: 0.5,
                color: colors.tag_edge.opacity(0.35 * alpha),
                what,
            });
        }
    }

    // Footer strip with exact row x col dimensions.
    let footer_y = inner.origin.y + h - TABLE_FOOTER_H;
    ops.push(DrawOp::Line {
        from: point(inner.origin.x, footer_y),
        to: point(inner.origin.x + w, footer_y),
        width: 0.75,
        color: colors.tag_edge.opacity(0.55 * alpha),
        what,
    });
    let dims = format!("{} rows x {} cols", table.total_rows, table.total_cols);
    let fitted_dims = fit_mono_text(
        &dims,
        TABLE_FOOTER_SIZE,
        FontWeight::NORMAL,
        w - 10.0,
        measure,
    );
    if !fitted_dims.is_empty() {
        ops.push(DrawOp::Text {
            text: fitted_dims,
            at: point(
                inner.origin.x + 5.0,
                footer_y + (TABLE_FOOTER_H - TABLE_FOOTER_LH) * 0.5,
            ),
            size: TABLE_FOOTER_SIZE,
            line_height: TABLE_FOOTER_LH,
            color: colors.text_quiet.opacity(0.92 * alpha),
            weight: FontWeight::NORMAL,
            mono: true,
            halo: None,
            what,
        });
    }
}
