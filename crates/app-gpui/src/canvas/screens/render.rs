//! Pure `DrawOp` and `Hit` emission for 3D visual cards, compact Liquid Glass
//! pins, callouts, stands, and local-only privacy notes.

use gpui::{hsla, point, size, Bounds, FontWeight, Hsla};
use und_core::layout_parts::{BlockRef, PartsScene};
use und_core::screens::ArtifactKind;

use crate::anim::motion::span;
use crate::canvas::draw::note::{DOT_RADIUS, TEXT_GAP};
use crate::canvas::draw::shape::Pt;
use crate::canvas::parts_frame::{
    mix, text_ops, BoundedHull, DrawOp, FrameView, Hit, Measure, PartsColors, Target, Thing,
};
use crate::canvas::parts_looks as looks;

use super::layout::{
    compute_visual_layout, PlacedCallout, PlacedPin, PlacedScreen, StackMetrics, STACK_LAYER_OFFSET,
};
use super::model::LoadedScreen;
use super::obstacles::{frame_edge_toward, inflated, point_in_bounds};
use super::table_card::{emit_table_card, fit_mono_text};
use super::{
    FOOT_H, FOOT_RX, FOOT_RY, FRAME_BEZEL, FRAME_RADIUS, IMAGE_RADIUS, NOTE_HEIGHT, NOTE_SIZE,
    PIN_FONT_SIZE, PIN_LINE_HEIGHT, PIN_RADIUS, POST_HEIGHT, POST_WIDTH, SCREEN_RISE_LEN,
    SCREEN_RISE_PX, SCREEN_RISE_START, SCREEN_RISE_STEP,
};

const DIM_PIN_ALPHA: f32 = 0.58;
const DIM_CARD_ALPHA: f32 = 0.52;
const PIN_RISE_PX: f32 = 10.0;
const MAX_PIN_STEM_DIST: f32 = 160.0;
const REVEAL_MIN_SCALE: f32 = 0.78;
const REVEAL_SCALE_SPAN: f32 = 0.22;
const REVEAL_MIN_ALPHA: f32 = 0.25;
const REVEAL_ALPHA_SPAN: f32 = 0.75;
const REVEAL_RISE_PX: f32 = 10.0;
const BADGE_FONT_SIZE: f32 = 9.5;
const BADGE_LINE_HEIGHT: f32 = 13.0;
const BADGE_HEIGHT: f32 = 16.0;
const BADGE_RADIUS: f32 = 5.0;
/// Warm paper matte placed behind transparent plots/diagrams so dark axis labels
/// remain legible on dark themes.
const PLOT_MATTE_H: f32 = 0.6;
const PLOT_MATTE_S: f32 = 0.10;
const PLOT_MATTE_L: f32 = 0.96;
const PLOT_MATTE_A: f32 = 0.96;

/// Inputs for placing and emitting visual artifacts into a frame.
pub(crate) struct ScreenEmit<'a> {
    pub scene: &'a PartsScene,
    pub view: &'a FrameView,
    pub colors: &'a PartsColors,
    pub room: (f32, f32),
    pub line_bounds: Bounds<f32>,
    pub row_bounds: Bounds<f32>,
    pub t: f32,
    pub reduce_motion: bool,
    pub pointer: Option<Pt>,
    pub pointed: Option<Target>,
    pub selected: Option<i64>,
    pub hovered_block: Option<BlockRef>,
    /// Shared per-item hover/press beats (`ItemTracker`) driving smooth
    /// pin-to-card reveal transitions.
    pub items: &'a [(Target, crate::anim::button::ItemBeat)],
    /// True while the user is actively orbiting/dragging the 3D scene.
    pub orbiting: bool,
    /// Optional hard exclusion rectangle (e.g. centered Story floating bar)
    /// that NO visual card or compact pin may ever overlap.
    pub story_exclusion: Option<Bounds<f32>>,
    /// Optional top-left overlay headline exclusion (Story/Quiz/Changes) that
    /// keeps visual cards and pins off the beat title without shrinking the
    /// center/right sky ceiling.
    pub headline_exclusion: Option<Bounds<f32>>,
    /// Spring-damped previous origins for expanded visual cards (`PartsMemo`),
    /// preventing abrupt jumps across frames.
    pub screen_anchors: &'a [(i64, Pt)],
    /// When `Some` and non-empty (e.g. focused Story chapter or Walkthrough stop),
    /// matching visuals stay full-strength while other scene visuals gently dim.
    pub emphasized_ids: Option<&'a [i64]>,
    /// Suppress side callouts during Story/Quiz/Walkthrough so 3D visual cards
    /// never crowd mode overlays.
    pub suppress_callouts: bool,
    /// Suppress bottom-right local privacy note when bottom chrome occupies that edge.
    pub suppress_local_note: bool,
    pub active: &'a [(&'a LoadedScreen, BlockRef)],
    /// Precomputed bounded convex hulls for all scene blocks (optional; built once if `None`).
    pub block_hulls: Option<&'a [BoundedHull]>,
    /// Precomputed bounded convex hulls for all scene bridges (optional; built once if `None`).
    pub bridge_hulls: Option<&'a [BoundedHull]>,
}

/// Output of `emit_screens`: hovered visual target (if any) and resting origins
/// of expanded visual cards for smooth spring damping in `PartsMemo`.
pub(crate) struct ScreenEmitOut {
    pub hovered: Option<Target>,
    pub goals: Vec<(i64, Pt)>,
}

/// Parameters for the shared Liquid Glass chrome (rounded surface + 1px top
/// specular glint + 2px hard bottom edge, zero blurred CSS halos).
struct GlassBezelSpec {
    radius: f32,
    fill: Hsla,
    idle_border_alpha: f32,
    rim_inset_ratio: f32,
    lit_glint_alpha: f32,
    bottom_edge_alpha: f32,
    alpha: f32,
    highlighted: bool,
    out_of_date: bool,
}

fn emit_glass_bezel(
    ops: &mut Vec<DrawOp>,
    bounds: Bounds<f32>,
    spec: GlassBezelSpec,
    colors: &PartsColors,
    what: Thing,
) {
    let border = if spec.highlighted {
        colors.accent.opacity(spec.alpha)
    } else if spec.out_of_date {
        colors.warning.opacity(0.85 * spec.alpha)
    } else {
        colors.text.opacity(spec.idle_border_alpha * spec.alpha)
    };
    ops.push(DrawOp::Rect {
        bounds,
        radius: spec.radius,
        fill: spec.fill,
        border: Some(border),
        what,
    });
    let rim_inset = spec.radius * spec.rim_inset_ratio;
    let bottom = bounds.origin.y + bounds.size.height;
    ops.push(DrawOp::Line {
        from: point(bounds.origin.x + rim_inset, bounds.origin.y + 0.75),
        to: point(
            bounds.origin.x + bounds.size.width - rim_inset,
            bounds.origin.y + 0.75,
        ),
        width: 1.0,
        color: colors.white.opacity(
            (if spec.highlighted {
                spec.lit_glint_alpha
            } else {
                0.24
            }) * spec.alpha,
        ),
        what,
    });
    ops.push(DrawOp::Line {
        from: point(bounds.origin.x + rim_inset, bottom + 1.0),
        to: point(
            bounds.origin.x + bounds.size.width - rim_inset,
            bottom + 1.0,
        ),
        width: 2.0,
        color: colors.canvas.opacity(spec.bottom_edge_alpha * spec.alpha),
        what,
    });
}

/// Emits a small 3-face isometric plinth at the base of the screenshot post,
/// matching the ground/slab material of the picture.
fn emit_foot(ops: &mut Vec<DrawOp>, center: Pt, colors: &PartsColors, alpha: f32, what: Thing) {
    if alpha <= 0.0 {
        return;
    }
    let top = [
        point(center.x, center.y - FOOT_RY),
        point(center.x + FOOT_RX, center.y),
        point(center.x, center.y + FOOT_RY),
        point(center.x - FOOT_RX, center.y),
    ];
    let left_side = vec![
        top[3],
        top[2],
        point(top[2].x, top[2].y + FOOT_H),
        point(top[3].x, top[3].y + FOOT_H),
    ];
    let right_side = vec![
        top[2],
        top[1],
        point(top[1].x, top[1].y + FOOT_H),
        point(top[2].x, top[2].y + FOOT_H),
    ];
    let edge = Some(colors.tag_edge.opacity(alpha));
    ops.push(DrawOp::Polygon {
        points: left_side,
        fill: colors.slab.left.opacity(alpha),
        edge,
        what,
    });
    ops.push(DrawOp::Polygon {
        points: right_side,
        fill: colors.slab.right.opacity(alpha),
        edge,
        what,
    });
    ops.push(DrawOp::Polygon {
        points: top.to_vec(),
        fill: colors.slab.top.opacity(alpha),
        edge,
        what,
    });
}

#[allow(clippy::too_many_arguments)]
fn emit_compact_pin(
    ops: &mut Vec<DrawOp>,
    pin_hits: &mut Vec<Hit>,
    hovered_screen: &mut Option<Target>,
    pin: &PlacedPin<'_>,
    bottom_limit: f32,
    input: &ScreenEmit<'_>,
    measure: &dyn Measure,
) {
    let rm = input.reduce_motion;
    let start = SCREEN_RISE_START + SCREEN_RISE_STEP * (pin.rank.min(4) as f32) * 0.5;
    let raw = if rm {
        1.0
    } else {
        span(input.t, start, SCREEN_RISE_LEN * 0.75)
    };
    if raw <= 0.0 {
        return;
    }
    let rise = if rm {
        1.0
    } else {
        crate::anim::ease_out_cubic(raw)
    };
    let rise_offset = (1.0 - rise) * PIN_RISE_PX;
    let drawn = Bounds {
        origin: point(pin.rect.origin.x, pin.rect.origin.y + rise_offset),
        size: pin.rect.size,
    };
    let what = Thing::Screen(pin.screen.id);
    let pointer_inside = input.pointer.is_some_and(|p| point_in_bounds(p, drawn));
    if input.pointed.is_none() && hovered_screen.is_none() && pointer_inside {
        *hovered_screen = Some(Target::Screen(pin.screen.id));
    }
    let is_highlighted = input.selected == Some(pin.screen.id)
        || input.pointed == Some(Target::Screen(pin.screen.id))
        || *hovered_screen == Some(Target::Screen(pin.screen.id))
        || input.hovered_block == Some(pin.at);
    let base_alpha = if rm { 1.0 } else { (raw * 2.5).min(1.0) };
    let emphasis = if is_highlighted || pin.emphasized {
        1.0
    } else {
        DIM_PIN_ALPHA
    };
    let pin_alpha = base_alpha * emphasis;

    // Crisp leader stem connecting the pin's nearest edge directly to its 3D
    // block's roof anchor (never drawing a fake detached stub into empty air).
    let stem_top = frame_edge_toward(drawn, pin.anchor);
    let anchor_in_story = input
        .story_exclusion
        .is_some_and(|sr| point_in_bounds(pin.anchor, sr));
    let anchor_dist = (pin.anchor.x - stem_top.x).hypot(pin.anchor.y - stem_top.y);
    if !anchor_in_story && anchor_dist <= MAX_PIN_STEM_DIST {
        let stem_bottom = point(pin.anchor.x, pin.anchor.y.min(bottom_limit + 36.0));
        ops.push(DrawOp::Line {
            from: stem_top,
            to: stem_bottom,
            width: if is_highlighted { 1.8 } else { 1.3 },
            color: if is_highlighted {
                input.colors.accent.opacity(0.9 * pin_alpha)
            } else {
                input.colors.text_quiet.opacity(0.62 * pin_alpha)
            },
            what,
        });
        ops.push(DrawOp::Ellipse {
            center: stem_bottom,
            rx: 2.2 * pin_alpha,
            ry: 2.2 * pin_alpha,
            color: if is_highlighted {
                input.colors.accent.opacity(pin_alpha)
            } else {
                input.colors.accent.opacity(0.72 * pin_alpha)
            },
            what,
        });
    }

    let chip_fill = mix(input.colors.canvas, input.colors.slab.top, 0.42).opacity(0.92 * pin_alpha);
    emit_glass_bezel(
        ops,
        drawn,
        GlassBezelSpec {
            radius: PIN_RADIUS,
            fill: chip_fill,
            idle_border_alpha: 0.36,
            rim_inset_ratio: 0.65,
            lit_glint_alpha: 0.42,
            bottom_edge_alpha: 0.72,
            alpha: pin_alpha,
            highlighted: is_highlighted,
            out_of_date: pin.screen.out_of_date,
        },
        input.colors,
        what,
    );

    // Small crisp square kind indicator (matching und's cursor block mark).
    let mark_color = match pin.screen.kind {
        ArtifactKind::Table => input
            .colors
            .part_color(looks::block_side(input.scene, pin.at)),
        ArtifactKind::Plot | ArtifactKind::Diagram | ArtifactKind::UiScreen => input.colors.accent,
    };
    ops.push(DrawOp::Rect {
        bounds: Bounds {
            origin: point(
                drawn.origin.x + 7.0,
                drawn.origin.y + (drawn.size.height - 5.0) * 0.5,
            ),
            size: size(5.0, 5.0),
        },
        radius: 1.2,
        fill: mark_color.opacity(0.95 * pin_alpha),
        border: None,
        what,
    });

    let fitted_pin = fit_mono_text(
        &pin.label,
        PIN_FONT_SIZE,
        FontWeight::MEDIUM,
        (drawn.size.width - 20.0).max(16.0),
        measure,
    );
    if !fitted_pin.is_empty() {
        ops.push(DrawOp::Text {
            text: fitted_pin,
            at: point(
                drawn.origin.x + 16.0,
                drawn.origin.y + (drawn.size.height - PIN_LINE_HEIGHT) * 0.5,
            ),
            size: PIN_FONT_SIZE,
            line_height: PIN_LINE_HEIGHT,
            color: input.colors.text.opacity(0.94 * pin_alpha),
            weight: FontWeight::MEDIUM,
            mono: true,
            halo: None,
            what,
        });
    }

    pin_hits.push(Hit {
        target: Target::Screen(pin.screen.id),
        area: drawn,
        group: 0,
    });
}

fn emit_callout(
    ops: &mut Vec<DrawOp>,
    callout: PlacedCallout,
    drawn_frame: Bounds<f32>,
    out_of_date: bool,
    colors: &PartsColors,
    note_alpha: f32,
    what: Thing,
) {
    if note_alpha <= 0.0 {
        return;
    }
    let PlacedCallout {
        pieces,
        laid,
        bounds,
        on_left,
    } = callout;
    let drawn_bottom = drawn_frame.origin.y + drawn_frame.size.height;
    let text_mid_y = bounds.origin.y + NOTE_HEIGHT / 2.0;
    let frame_dot_y = (drawn_frame.origin.y + drawn_frame.size.height * 0.5)
        .clamp(drawn_frame.origin.y + 8.0, drawn_bottom - 8.0);
    let frame_dot = if on_left {
        point(drawn_frame.origin.x, frame_dot_y)
    } else {
        point(drawn_frame.origin.x + drawn_frame.size.width, frame_dot_y)
    };
    let text_end = if on_left {
        point(bounds.origin.x + bounds.size.width + TEXT_GAP, text_mid_y)
    } else {
        point(bounds.origin.x - TEXT_GAP, text_mid_y)
    };
    let conn_color = if out_of_date {
        colors.warning.opacity(0.8 * note_alpha)
    } else {
        colors.note_line.opacity(note_alpha)
    };
    let dot_color = if out_of_date {
        colors.warning.opacity(note_alpha)
    } else {
        colors.text.opacity(note_alpha)
    };
    ops.push(DrawOp::Line {
        from: frame_dot,
        to: point(
            frame_dot.x + (text_end.x - frame_dot.x) * note_alpha,
            frame_dot.y + (text_end.y - frame_dot.y) * note_alpha,
        ),
        width: 1.0,
        color: conn_color,
        what,
    });
    ops.push(DrawOp::Ellipse {
        center: frame_dot,
        rx: (DOT_RADIUS * 0.85) * note_alpha,
        ry: (DOT_RADIUS * 0.85) * note_alpha,
        color: dot_color,
        what,
    });
    text_ops(
        ops,
        &laid,
        &pieces,
        bounds.origin,
        |_| (note_alpha, (1.0 - note_alpha) * 4.0),
        what,
    );
}

#[allow(clippy::too_many_arguments)]
fn emit_expanded_card(
    ops: &mut Vec<DrawOp>,
    hits: &mut Vec<Hit>,
    goals: &mut Vec<(i64, Pt)>,
    hovered_screen: &mut Option<Target>,
    item: &PlacedScreen<'_>,
    callout: Option<PlacedCallout>,
    input: &ScreenEmit<'_>,
    measure: &dyn Measure,
) {
    let rm = input.reduce_motion;
    let start = SCREEN_RISE_START + SCREEN_RISE_STEP * item.rank as f32;
    let raw = if rm {
        1.0
    } else {
        span(input.t, start, SCREEN_RISE_LEN)
    };
    if raw <= 0.0 {
        return;
    }
    let rise = if rm {
        1.0
    } else {
        crate::anim::ease_out_cubic(raw)
    };
    let reveal_eased = if rm {
        1.0
    } else {
        crate::anim::ease_out_cubic(item.reveal.clamp(0.0, 1.0))
    };
    let reveal_scale = REVEAL_MIN_SCALE + REVEAL_SCALE_SPAN * reveal_eased;
    let reveal_alpha = REVEAL_MIN_ALPHA + REVEAL_ALPHA_SPAN * reveal_eased;
    let reveal_rise_px = (1.0 - reveal_eased) * REVEAL_RISE_PX;

    let rise_offset = (1.0 - rise) * SCREEN_RISE_PX + reveal_rise_px;
    let scaled_w = item.frame.size.width * reveal_scale;
    let scaled_h = item.frame.size.height * reveal_scale;
    let frame_cx = item.frame.origin.x + item.frame.size.width * 0.5;
    let frame_bottom = item.frame.origin.y + item.frame.size.height;
    let drawn_frame = Bounds {
        origin: point(
            frame_cx - scaled_w * 0.5,
            frame_bottom - scaled_h + rise_offset,
        ),
        size: size(scaled_w, scaled_h),
    };
    goals.push((item.screen.id, item.goal_origin));
    let what = Thing::Screen(item.screen.id);
    let pointer_inside = input
        .pointer
        .is_some_and(|p| point_in_bounds(p, drawn_frame));
    if input.pointed.is_none() && hovered_screen.is_none() && pointer_inside {
        *hovered_screen = Some(Target::Screen(item.screen.id));
    }
    let is_selected = input.selected == Some(item.screen.id);
    let is_pointed = is_selected
        || input.pointed == Some(Target::Screen(item.screen.id))
        || *hovered_screen == Some(Target::Screen(item.screen.id));
    let block_hovered = input.hovered_block == Some(item.at);
    let highlighted = is_pointed || block_hovered;

    let base_frame_alpha = (if rm { 1.0 } else { (raw * 2.5).min(1.0) }) * reveal_alpha;
    let base_foot_alpha = (if rm { 1.0 } else { (raw * 3.0).min(1.0) }) * reveal_alpha;
    let post_share = if rm { 1.0 } else { (raw * 2.0).min(1.0) };
    let base_note_alpha = (if rm {
        1.0
    } else {
        crate::anim::ease_out_cubic(span(input.t, start + SCREEN_RISE_LEN * 0.55, 0.3))
    }) * reveal_alpha;
    let emphasis_scale = if item.emphasized { 1.0 } else { DIM_CARD_ALPHA };
    // Hovering a dimmed visual restores full clarity (while preserving smooth reveal opacity).
    let active_emphasis = if highlighted { 1.0 } else { emphasis_scale };
    let frame_alpha = base_frame_alpha * active_emphasis;
    let foot_alpha = base_foot_alpha * emphasis_scale;
    let note_alpha = base_note_alpha * active_emphasis;

    // Foot at resting base (frame_cx, frame_bottom + POST_HEIGHT).
    let cx = item.frame.origin.x + item.frame.size.width / 2.0;
    let rest_bottom = item.frame.origin.y + item.frame.size.height;
    let foot_center = point(cx, rest_bottom + POST_HEIGHT);
    emit_foot(ops, foot_center, input.colors, foot_alpha, what);

    // Thin vertical post rising from foot up to the frame's bottom edge.
    let drawn_bottom = drawn_frame.origin.y + drawn_frame.size.height;
    let post_top_y = foot_center.y + (drawn_bottom - foot_center.y) * post_share;
    ops.push(DrawOp::Line {
        from: point(cx, foot_center.y),
        to: point(cx, post_top_y),
        width: POST_WIDTH,
        color: if highlighted {
            input.colors.accent.opacity(0.85 * frame_alpha)
        } else {
            input.colors.text_quiet.opacity(frame_alpha)
        },
        what,
    });

    // Leader line connecting the visual card to its source 3D block
    // (never penetrating the bottom Story exclusion zone).
    let anchor_in_story = input
        .story_exclusion
        .is_some_and(|sr| point_in_bounds(item.anchor, sr));
    if note_alpha > 0.0 && !anchor_in_story {
        let from = frame_edge_toward(drawn_frame, item.anchor);
        let to = point(
            from.x + (item.anchor.x - from.x) * note_alpha,
            from.y + (item.anchor.y - from.y) * note_alpha,
        );
        let line_color = if highlighted {
            input.colors.accent
        } else {
            input.colors.accent.opacity(0.78)
        };
        let line_width = if is_selected {
            2.2
        } else if highlighted {
            2.0
        } else {
            1.5
        };
        ops.push(DrawOp::Line {
            from,
            to,
            width: line_width,
            color: line_color.opacity(note_alpha),
            what,
        });
        let dot_r = (if highlighted {
            DOT_RADIUS * 1.25
        } else {
            DOT_RADIUS
        }) * note_alpha;
        ops.push(DrawOp::Ellipse {
            center: item.anchor,
            rx: dot_r,
            ry: dot_r,
            color: input.colors.accent.opacity(note_alpha),
            what,
        });
    }

    // Stacked back-cards when multiple outputs share this block.
    let stack = StackMetrics::for_len(item.stack_len);
    for layer in (1..=stack.back_layers).rev() {
        let off = layer as f32 * STACK_LAYER_OFFSET;
        let back_rect = Bounds {
            origin: point(drawn_frame.origin.x + off, drawn_frame.origin.y - off),
            size: drawn_frame.size,
        };
        let layer_opacity = (0.76 - 0.16 * (layer - 1) as f32) * frame_alpha;
        ops.push(DrawOp::Rect {
            bounds: back_rect,
            radius: FRAME_RADIUS,
            fill: mix(input.colors.canvas, input.colors.slab.top, 0.5).opacity(layer_opacity),
            border: Some(input.colors.text.opacity(0.32 * layer_opacity)),
            what,
        });
    }

    let frame_fill = mix(input.colors.canvas, input.colors.text, 0.18).opacity(frame_alpha);
    emit_glass_bezel(
        ops,
        drawn_frame,
        GlassBezelSpec {
            radius: FRAME_RADIUS,
            fill: frame_fill,
            idle_border_alpha: 0.55,
            rim_inset_ratio: 0.7,
            lit_glint_alpha: 0.45,
            bottom_edge_alpha: 0.75,
            alpha: frame_alpha,
            highlighted,
            out_of_date: item.screen.out_of_date,
        },
        input.colors,
        what,
    );

    if is_selected {
        let outer = inflated(&drawn_frame, 2.5);
        ops.push(DrawOp::Ring {
            points: vec![
                outer.origin,
                point(outer.origin.x + outer.size.width, outer.origin.y),
                point(
                    outer.origin.x + outer.size.width,
                    outer.origin.y + outer.size.height,
                ),
                point(outer.origin.x, outer.origin.y + outer.size.height),
            ],
            width: 2.0,
            color: input.colors.accent.opacity(frame_alpha),
            what,
        });
    }

    let img_bounds = Bounds {
        origin: point(
            drawn_frame.origin.x + FRAME_BEZEL,
            drawn_frame.origin.y + FRAME_BEZEL,
        ),
        size: size(
            (drawn_frame.size.width - 2.0 * FRAME_BEZEL).max(1.0),
            (drawn_frame.size.height - 2.0 * FRAME_BEZEL).max(1.0),
        ),
    };
    if let Some(table) = item
        .screen
        .table
        .as_ref()
        .filter(|_| item.screen.is_table())
    {
        emit_table_card(
            ops,
            img_bounds,
            table,
            input.colors,
            frame_alpha,
            what,
            measure,
        );
    } else if let Some(image) = item.screen.image.as_ref() {
        // Plots & diagrams with transparent PNG backgrounds often use black
        // axis labels; give them a crisp paper matte so they stay sharp on dark themes.
        if image.has_transparency()
            && matches!(item.screen.kind, ArtifactKind::Plot | ArtifactKind::Diagram)
        {
            ops.push(DrawOp::Rect {
                bounds: img_bounds,
                radius: IMAGE_RADIUS,
                fill: hsla(
                    PLOT_MATTE_H,
                    PLOT_MATTE_S,
                    PLOT_MATTE_L,
                    PLOT_MATTE_A * frame_alpha,
                ),
                border: None,
                what,
            });
        }
        ops.push(DrawOp::Image {
            bounds: img_bounds,
            radius: IMAGE_RADIUS,
            alpha: frame_alpha,
            image: image.clone(),
            what,
        });
    }

    // Multi-output stack badge (e.g. "1 of 6 · chart") perched cleanly ABOVE
    // the top-right corner of the card so it never covers content inside the frame.
    if item.stack_len > 1 {
        let badge_text = format!(
            "{} of {} · {}",
            item.stack_idx + 1,
            item.stack_len,
            item.screen.kind_badge()
        );
        let text_w = measure.width(&badge_text, BADGE_FONT_SIZE, FontWeight::MEDIUM, true);
        let bw = (text_w + 12.0).min(drawn_frame.size.width);
        let badge_rect = Bounds {
            origin: point(
                drawn_frame.origin.x + drawn_frame.size.width + stack.back_off - bw,
                drawn_frame.origin.y - stack.back_off - BADGE_HEIGHT - 3.0,
            ),
            size: size(bw, BADGE_HEIGHT),
        };
        ops.push(DrawOp::Rect {
            bounds: badge_rect,
            radius: BADGE_RADIUS,
            fill: mix(input.colors.canvas, input.colors.slab.top, 0.35).opacity(0.94 * frame_alpha),
            border: Some(if highlighted {
                input.colors.accent.opacity(0.95 * frame_alpha)
            } else {
                input.colors.text.opacity(0.38 * frame_alpha)
            }),
            what,
        });
        let fitted_badge = fit_mono_text(
            &badge_text,
            BADGE_FONT_SIZE,
            FontWeight::MEDIUM,
            bw - 8.0,
            measure,
        );
        if !fitted_badge.is_empty() {
            ops.push(DrawOp::Text {
                text: fitted_badge,
                at: point(
                    badge_rect.origin.x + 6.0,
                    badge_rect.origin.y + (BADGE_HEIGHT - BADGE_LINE_HEIGHT) * 0.5,
                ),
                size: BADGE_FONT_SIZE,
                line_height: BADGE_LINE_HEIGHT,
                color: input.colors.text.opacity(frame_alpha),
                weight: FontWeight::MEDIUM,
                mono: true,
                halo: None,
                what,
            });
        }
    }

    hits.push(Hit {
        target: Target::Screen(item.screen.id),
        area: drawn_frame,
        group: 0,
    });
    if let Some(pin_hit) = item.pin_hit_rect {
        hits.push(Hit {
            target: Target::Screen(item.screen.id),
            area: pin_hit,
            group: 0,
        });
    }

    if let Some(callout) = callout {
        emit_callout(
            ops,
            callout,
            drawn_frame,
            item.screen.out_of_date,
            input.colors,
            note_alpha,
            what,
        );
    }
}

fn emit_local_note(
    ops: &mut Vec<DrawOp>,
    local_note: &str,
    local_bounds: Bounds<f32>,
    input: &ScreenEmit<'_>,
) {
    if input.suppress_local_note {
        return;
    }
    let local_alpha = if input.reduce_motion {
        1.0
    } else {
        crate::anim::ease_out_cubic(span(input.t, SCREEN_RISE_START + 0.25, 0.4))
    };
    if local_alpha > 0.0 {
        ops.push(DrawOp::Text {
            text: local_note.to_string(),
            at: local_bounds.origin,
            size: NOTE_SIZE,
            line_height: local_bounds.size.height,
            color: input.colors.text_quiet.opacity(local_alpha),
            weight: FontWeight::NORMAL,
            mono: false,
            halo: None,
            what: Thing::ScreensLocal,
        });
    }
}

/// Places and emits every active visual anchor (grouping multiple outputs on
/// the same block into a crisp stack) with a focused hierarchy:
/// - `<= 2` stacks: all stacks show as full expanded 3D preview cards.
/// - `> 2` stacks: at most 1-2 stacks expand at once (selected, hovered, or
///   top-priority focused/lead stack), while every other stack renders as a
///   compact Liquid Glass visual pin directly above its block.
/// - During 3D orbit drag (`orbiting == true`), expanded cards and pins remain
///   smoothly anchored to their projected 3D blocks without viewport-edge
///   teleportation, while strictly honoring hard exclusion zones.
pub(crate) fn emit_screens(
    ops: &mut Vec<DrawOp>,
    hits: &mut Vec<Hit>,
    input: &ScreenEmit<'_>,
    measure: &dyn Measure,
) -> ScreenEmitOut {
    if input.active.is_empty() {
        return ScreenEmitOut {
            hovered: None,
            goals: Vec::new(),
        };
    }

    let layout = compute_visual_layout(ops, input, measure);
    if layout.placed_expanded.is_empty() && layout.placed_pins.is_empty() {
        return ScreenEmitOut {
            hovered: None,
            goals: Vec::new(),
        };
    }

    // Emit compact 3D visual pins first in `ops` (so expanded cards draw
    // cleanly in front), while recording expanded card `Hit`s first in `hits`
    // so pointer hit-testing always prioritizes expanded cards.
    let mut hovered_screen: Option<Target> = None;
    let mut pin_hits: Vec<Hit> = Vec::with_capacity(layout.placed_pins.len());
    for pin in &layout.placed_pins {
        emit_compact_pin(
            ops,
            &mut pin_hits,
            &mut hovered_screen,
            pin,
            layout.limits.bottom,
            input,
            measure,
        );
    }

    let mut goals: Vec<(i64, Pt)> = Vec::with_capacity(layout.placed_expanded.len());
    for (item, callout) in layout.placed_expanded.iter().zip(layout.placed_callouts) {
        emit_expanded_card(
            ops,
            hits,
            &mut goals,
            &mut hovered_screen,
            item,
            callout,
            input,
            measure,
        );
    }
    hits.extend(pin_hits);

    emit_local_note(ops, layout.local_note, layout.local_bounds, input);

    ScreenEmitOut {
        hovered: hovered_screen,
        goals,
    }
}
