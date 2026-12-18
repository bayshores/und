//! Paints the frame of `parts_frame.rs` in one `canvas()`: each drawing
//! command becomes one call of `canvas::draw`, or a shaped line of text.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::f32::consts::TAU;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::rc::Rc;
use std::sync::Arc;

use gpui::prelude::FluentBuilder;
use gpui::{
    canvas, div, fill, font, point, px, rgb, size, AnyElement, App, Bounds, Corners, Font,
    FontWeight, Hsla, InteractiveElement, IntoElement, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, ParentElement, Pixels, Point, ScrollWheelEvent, ShapedLine, SharedString,
    StatefulInteractiveElement, Styled, TextRun, Window,
};

use crate::assets::{FONT_MONO_FAMILY, FONT_UI_FAMILY};
use crate::canvas::draw::button::paint_button;
use crate::canvas::draw::shape::{
    fill_ellipse_at, fill_polygon_at, stroke_line, stroke_rings_at, Pt,
};
use crate::canvas::parts::{CachedFrameKey, ModeNow, PartsMemo, PartsPicture};
use crate::canvas::parts_frame::{
    build_frame, ActionKey, DrawOp, FrameInput, Measure, PartsColors,
};
use crate::canvas::stack::{BackAction, MoveAction, PointAction, ScrollAction, StackCamera};

/// Measures text with the window's text system.
pub struct WindowMeasure<'a> {
    pub window: &'a Window,
}

fn text_run(len: usize, weight: FontWeight, mono: bool, color: Hsla) -> TextRun {
    let family = if mono {
        FONT_MONO_FAMILY
    } else {
        FONT_UI_FAMILY
    };
    TextRun {
        len,
        font: Font {
            weight,
            ..font(family)
        },
        color,
        background_color: None,
        underline: None,
        strikethrough: None,
    }
}

const WIDTH_CACHE_MAX: usize = 4096;
const SHAPED_TEXT_CACHE_MAX: usize = 1024;
const SHAPED_STYLED_CACHE_MAX: usize = 512;

/// Generous overscan margin (in logical pixels) around the window viewport so
/// conservative culling never clips shadows, wide glyphs, or partially visible shapes.
pub(crate) const VIEWPORT_CULL_PAD: f32 = 160.0;

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct WidthBucketKey {
    text_system: usize,
    scale_bits: u32,
    size_bits: u32,
    weight: u16,
    mono: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct ShapedTextBucketKey {
    text_system: usize,
    scale_bits: u32,
    size_bits: u32,
    weight: u16,
    mono: bool,
    color_bits: [u32; 4],
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct ShapedStyledBucketKey {
    text_system: usize,
    scale_bits: u32,
    size_bits: u32,
    weight: u16,
    mono: bool,
    runs_hash: u64,
}

struct WidthCache {
    buckets: HashMap<WidthBucketKey, HashMap<String, f32>>,
    total: usize,
}

struct ShapedTextCache {
    buckets: HashMap<ShapedTextBucketKey, HashMap<String, Rc<ShapedLine>>>,
    total: usize,
}

type StyledEntry = (Vec<(usize, Hsla)>, Rc<ShapedLine>);
type StyledBucket = HashMap<String, StyledEntry>;

struct ShapedStyledCache {
    buckets: HashMap<ShapedStyledBucketKey, StyledBucket>,
    total: usize,
}

thread_local! {
    static WIDTH_CACHE: RefCell<WidthCache> = RefCell::new(WidthCache {
        buckets: HashMap::new(),
        total: 0,
    });
    static SHAPED_TEXT_CACHE: RefCell<ShapedTextCache> = RefCell::new(ShapedTextCache {
        buckets: HashMap::new(),
        total: 0,
    });
    static SHAPED_STYLED_CACHE: RefCell<ShapedStyledCache> = RefCell::new(ShapedStyledCache {
        buckets: HashMap::new(),
        total: 0,
    });
}

#[inline]
fn color_bits(c: Hsla) -> [u32; 4] {
    [c.h.to_bits(), c.s.to_bits(), c.l.to_bits(), c.a.to_bits()]
}

fn hash_styled_runs(runs: &[(usize, Hsla)]) -> u64 {
    let mut h = DefaultHasher::new();
    runs.len().hash(&mut h);
    for &(len, color) in runs {
        len.hash(&mut h);
        color_bits(color).hash(&mut h);
    }
    h.finish()
}

fn shape_plain_cached(
    window: &Window,
    text: &str,
    font_size: f32,
    weight: FontWeight,
    mono: bool,
    color: Hsla,
) -> Rc<ShapedLine> {
    let key = ShapedTextBucketKey {
        text_system: Arc::as_ptr(window.text_system()) as usize,
        scale_bits: window.scale_factor().to_bits(),
        size_bits: font_size.to_bits(),
        weight: weight.0 as u16,
        mono,
        color_bits: color_bits(color),
    };
    if let Some(hit) = SHAPED_TEXT_CACHE.with(|cache| {
        cache
            .borrow()
            .buckets
            .get(&key)
            .and_then(|bucket| bucket.get(text))
            .cloned()
    }) {
        return hit;
    }
    let shared: SharedString = text.to_string().into();
    let len = shared.len();
    #[cfg(test)]
    crate::perf_counters::record_shape_line();
    let shaped = Rc::new(window.text_system().shape_line(
        shared,
        px(font_size),
        &[text_run(len, weight, mono, color)],
        None,
    ));
    SHAPED_TEXT_CACHE.with(|cache| {
        let mut c = cache.borrow_mut();
        if c.total >= SHAPED_TEXT_CACHE_MAX {
            c.buckets.clear();
            c.total = 0;
        }
        c.buckets
            .entry(key)
            .or_default()
            .insert(text.to_string(), Rc::clone(&shaped));
        c.total += 1;
    });
    shaped
}

fn shape_styled_cached(
    window: &Window,
    text: &str,
    runs: &[(usize, Hsla)],
    font_size: f32,
    weight: FontWeight,
    mono: bool,
) -> Rc<ShapedLine> {
    let key = ShapedStyledBucketKey {
        text_system: Arc::as_ptr(window.text_system()) as usize,
        scale_bits: window.scale_factor().to_bits(),
        size_bits: font_size.to_bits(),
        weight: weight.0 as u16,
        mono,
        runs_hash: hash_styled_runs(runs),
    };
    if let Some(hit) = SHAPED_STYLED_CACHE.with(|cache| {
        cache
            .borrow()
            .buckets
            .get(&key)
            .and_then(|bucket| bucket.get(text))
            .filter(|(cached_runs, _)| cached_runs.as_slice() == runs)
            .map(|(_, line)| Rc::clone(line))
    }) {
        return hit;
    }
    let shared: SharedString = text.to_string().into();
    let text_runs: Vec<TextRun> = runs
        .iter()
        .map(|&(len, color)| text_run(len, weight, mono, color))
        .collect();
    #[cfg(test)]
    crate::perf_counters::record_shape_line();
    let shaped = Rc::new(
        window
            .text_system()
            .shape_line(shared, px(font_size), &text_runs, None),
    );
    SHAPED_STYLED_CACHE.with(|cache| {
        let mut c = cache.borrow_mut();
        if c.total >= SHAPED_STYLED_CACHE_MAX {
            c.buckets.clear();
            c.total = 0;
        }
        c.buckets
            .entry(key)
            .or_default()
            .insert(text.to_string(), (runs.to_vec(), Rc::clone(&shaped)));
        c.total += 1;
    });
    shaped
}

impl Measure for WindowMeasure<'_> {
    fn width(&self, text: &str, size: f32, weight: FontWeight, mono: bool) -> f32 {
        let key = WidthBucketKey {
            text_system: Arc::as_ptr(self.window.text_system()) as usize,
            scale_bits: self.window.scale_factor().to_bits(),
            size_bits: size.to_bits(),
            weight: weight.0 as u16,
            mono,
        };
        if let Some(w) = WIDTH_CACHE.with(|cache| {
            cache
                .borrow()
                .buckets
                .get(&key)
                .and_then(|bucket| bucket.get(text))
                .copied()
        }) {
            return w;
        }
        let shared: SharedString = text.to_string().into();
        let len = shared.len();
        let run = text_run(len, weight, mono, Hsla::default());
        #[cfg(test)]
        crate::perf_counters::record_shape_line();
        let w = f32::from(
            self.window
                .text_system()
                .shape_line(shared, px(size), &[run], None)
                .width,
        );
        WIDTH_CACHE.with(|cache| {
            let mut c = cache.borrow_mut();
            if c.total >= WIDTH_CACHE_MAX {
                c.buckets.clear();
                c.total = 0;
            }
            c.buckets
                .entry(key)
                .or_default()
                .insert(text.to_string(), w);
            c.total += 1;
        });
        w
    }
}

/// Conservative viewport visibility predicate used by `paint_ops` (and tested
/// directly in `perf_budgets.rs`). Uses a generous `VIEWPORT_CULL_PAD` margin
/// and an upper-bound text width so nothing visible or partially visible is
/// ever clipped.
pub(crate) fn op_visible_in_viewport(op: &DrawOp, origin: Pt, viewport: Bounds<f32>) -> bool {
    if viewport.size.width <= 0.0 || viewport.size.height <= 0.0 {
        return true;
    }
    let min_x = viewport.origin.x - VIEWPORT_CULL_PAD;
    let min_y = viewport.origin.y - VIEWPORT_CULL_PAD;
    let max_x = viewport.origin.x + viewport.size.width + VIEWPORT_CULL_PAD;
    let max_y = viewport.origin.y + viewport.size.height + VIEWPORT_CULL_PAD;

    let overlaps = |x0: f32, y0: f32, x1: f32, y1: f32| {
        x1 >= min_x && x0 <= max_x && y1 >= min_y && y0 <= max_y
    };

    match op {
        DrawOp::Polygon { points, .. } | DrawOp::Ring { points, .. } => {
            let Some(&first) = points.first() else {
                return false;
            };
            let (mut x0, mut x1) = (first.x, first.x);
            let (mut y0, mut y1) = (first.y, first.y);
            for &p in &points[1..] {
                x0 = x0.min(p.x);
                x1 = x1.max(p.x);
                y0 = y0.min(p.y);
                y1 = y1.max(p.y);
            }
            overlaps(x0 + origin.x, y0 + origin.y, x1 + origin.x, y1 + origin.y)
        }
        DrawOp::Line {
            from, to, width, ..
        } => {
            let hw = width * 0.5 + 2.0;
            overlaps(
                from.x.min(to.x) + origin.x - hw,
                from.y.min(to.y) + origin.y - hw,
                from.x.max(to.x) + origin.x + hw,
                from.y.max(to.y) + origin.y + hw,
            )
        }
        DrawOp::Ellipse { center, rx, ry, .. } => overlaps(
            center.x + origin.x - *rx,
            center.y + origin.y - *ry,
            center.x + origin.x + *rx,
            center.y + origin.y + *ry,
        ),
        DrawOp::Rect { bounds, .. } | DrawOp::Image { bounds, .. } => overlaps(
            bounds.origin.x + origin.x,
            bounds.origin.y + origin.y,
            bounds.origin.x + bounds.size.width + origin.x,
            bounds.origin.y + bounds.size.height + origin.y,
        ),
        DrawOp::Text {
            text,
            at,
            size: font_size,
            line_height,
            ..
        }
        | DrawOp::StyledLine {
            text,
            at,
            size: font_size,
            line_height,
            ..
        } => {
            // Conservative 1.0em-per-char upper bound + halo margin so wide
            // labels are never falsely culled before scrolling into view.
            let est_w = text.chars().count() as f32 * (*font_size) + 32.0;
            let x0 = at.x + origin.x - 4.0;
            let y0 = at.y + origin.y - 4.0;
            overlaps(x0, y0, x0 + est_w, y0 + *line_height + 8.0)
        }
        DrawOp::Button { drawing, .. } => {
            let b = drawing.face.bounds;
            overlaps(
                b.origin.x + origin.x - 32.0,
                b.origin.y + origin.y - 32.0,
                b.origin.x + b.size.width + origin.x + 32.0,
                b.origin.y + b.size.height + origin.y + 32.0,
            )
        }
    }
}

/// Counts how many drawing commands survive conservative viewport culling.
#[cfg(test)]
pub(crate) fn count_visible_ops(ops: &[DrawOp], origin: Pt, viewport: Bounds<f32>) -> usize {
    ops.iter()
        .filter(|op| op_visible_in_viewport(op, origin, viewport))
        .count()
}

/// The corners of an ellipse, enough of them to look round.
pub fn ellipse_points(center: Pt, rx: f32, ry: f32) -> Vec<Pt> {
    let steps = if rx.max(ry) < 3.0 { 12 } else { 24 };
    (0..steps)
        .map(|k| {
            let a = k as f32 / steps as f32 * TAU;
            point(center.x + a.cos() * rx, center.y + a.sin() * ry)
        })
        .collect()
}

/// Paints the commands, each moved by `origin`.
pub fn paint_ops(ops: &[DrawOp], origin: Pt, window: &mut Window, cx: &mut App) {
    paint_ops_on(ops, origin, gpui::hsla(0.0, 0.0, 0.05, 1.0), window, cx);
}

/// Paints the commands onto a canvas with background `canvas_bg` (used for
/// theme-matched image opacity veils on both dark and light themes).
pub fn paint_ops_on(
    ops: &[DrawOp],
    origin: Pt,
    canvas_bg: Hsla,
    window: &mut Window,
    cx: &mut App,
) {
    let vp_size = window.viewport_size();
    let viewport = Bounds {
        origin: point(0.0, 0.0),
        size: size(f32::from(vp_size.width), f32::from(vp_size.height)),
    };
    let at = |p: Pt| point(p.x + origin.x, p.y + origin.y);
    for op in ops {
        if !op_visible_in_viewport(op, origin, viewport) {
            continue;
        }
        match op {
            DrawOp::Polygon {
                points, fill, edge, ..
            } => {
                fill_polygon_at(window, origin, points, *fill);
                if let Some(edge) = edge {
                    stroke_rings_at(window, origin, &[points.as_slice()], 1.0, *edge);
                }
            }
            DrawOp::Line {
                from,
                to,
                width,
                color,
                ..
            } => stroke_line(window, at(*from), at(*to), *width, *color),
            DrawOp::Ring {
                points,
                width,
                color,
                ..
            } => {
                stroke_rings_at(window, origin, &[points.as_slice()], *width, *color);
            }
            DrawOp::Ellipse {
                center,
                rx,
                ry,
                color,
                ..
            } => fill_ellipse_at(window, origin, *center, *rx, *ry, *color),
            DrawOp::Rect {
                bounds,
                radius,
                fill: color,
                border,
                ..
            } => {
                let corner = at(bounds.origin);
                let mut quad = fill(
                    Bounds {
                        origin: point(px(corner.x), px(corner.y)),
                        size: size(px(bounds.size.width), px(bounds.size.height)),
                    },
                    *color,
                )
                .corner_radii(px(*radius));
                if let Some(border) = border {
                    quad = quad.border_widths(px(1.0)).border_color(*border);
                }
                window.paint_quad(quad);
            }
            DrawOp::Text {
                text,
                at: corner,
                size: font_size,
                line_height,
                color,
                weight,
                mono,
                halo,
                ..
            } => {
                let corner = at(*corner);
                // A dark rim: the text drawn in the dark color around it.
                if let Some(halo) = halo {
                    let line = shape_plain_cached(window, text, *font_size, *weight, *mono, *halo);
                    for (dx, dy) in [(-1.0, 0.0), (1.0, 0.0), (0.0, -1.0), (0.0, 1.0)] {
                        let _ = line.paint(
                            point(px(corner.x + dx), px(corner.y + dy)),
                            px(*line_height),
                            window,
                            cx,
                        );
                    }
                }
                let line = shape_plain_cached(window, text, *font_size, *weight, *mono, *color);
                let _ = line.paint(
                    point(px(corner.x), px(corner.y)),
                    px(*line_height),
                    window,
                    cx,
                );
            }
            DrawOp::StyledLine {
                text,
                runs,
                at: corner,
                size: font_size,
                line_height,
                weight,
                mono,
                ..
            } => {
                if text.is_empty() || runs.is_empty() {
                    continue;
                }
                let corner = at(*corner);
                let line = shape_styled_cached(window, text, runs, *font_size, *weight, *mono);
                let _ = line.paint(
                    point(px(corner.x), px(corner.y)),
                    px(*line_height),
                    window,
                    cx,
                );
            }
            DrawOp::Button { drawing, .. } => paint_button(window, origin, drawing),
            DrawOp::Image {
                bounds,
                radius,
                alpha,
                image,
                ..
            } => {
                if *alpha <= 0.0 {
                    continue;
                }
                let corner = at(bounds.origin);
                let target = Bounds {
                    origin: point(px(corner.x), px(corner.y)),
                    size: size(px(bounds.size.width), px(bounds.size.height)),
                };
                let _ = window.paint_image(
                    target,
                    Corners::all(px(*radius)),
                    image.render_image(),
                    0,
                    false,
                );
                if *alpha < 0.99 {
                    let veil = canvas_bg.opacity((1.0 - *alpha).clamp(0.0, 1.0));
                    window.paint_quad(fill(target, veil).corner_radii(px(*radius)));
                }
            }
        }
    }
}

pub struct PartsActions {
    pub on_press: PointAction,
    pub on_move: MoveAction,
    pub on_release: PointAction,
    pub on_scroll: ScrollAction,
    /// The pointer left the picture.
    pub on_leave: BackAction,
}

pub struct PartsCanvasProps {
    pub picture: Rc<PartsPicture>,
    pub camera: StackCamera,
    pub colors: PartsColors,
    pub background: u32,
    pub t: f32,
    pub reduce_motion: bool,
    pub pointer: Option<Point<Pixels>>,
    pub press: Option<(ActionKey, f32)>,
    /// The pointer is on a button: it shows a pointing hand.
    pub over_button: bool,
    pub mode: ModeNow,
    /// While the picture by feature changes its look: the old picture and
    /// seconds since the change began (`PartsState::fading`).
    pub fading: Option<(Rc<PartsPicture>, f32)>,
    /// `true` when `PartsState` is completely settled (no active animations or
    /// entrance/bridge-light motion), so the built `Frame` can be cached and
    /// reused across non-canvas repaints.
    pub cache_settled: bool,
    pub memo: Rc<RefCell<PartsMemo>>,
    pub painted_at: Rc<Cell<Option<Bounds<Pixels>>>>,
    pub actions: PartsActions,
}

pub fn render_parts_canvas(props: PartsCanvasProps) -> AnyElement {
    let PartsCanvasProps {
        picture,
        camera,
        colors,
        background,
        t,
        reduce_motion,
        pointer,
        press,
        over_button,
        mode,
        fading,
        cache_settled,
        memo,
        painted_at,
        actions,
    } = props;
    let PartsActions {
        on_press,
        on_move,
        on_release,
        on_scroll,
        on_leave,
    } = actions;
    div()
        .id("parts-picture")
        .debug_selector(|| "canvas-mode-parts".to_string())
        .relative()
        .flex_1()
        .min_w_0()
        .h_full()
        .overflow_hidden()
        .bg(rgb(background))
        .when(over_button, |picture| picture.cursor_pointer())
        .on_mouse_down(
            MouseButton::Left,
            move |event: &MouseDownEvent, window, cx| {
                on_press(event.position, window, cx);
            },
        )
        .on_mouse_move(move |event: &MouseMoveEvent, window, cx| {
            let pressed = event.pressed_button == Some(MouseButton::Left);
            on_move(event.position, pressed, window, cx);
        })
        .on_mouse_up(
            MouseButton::Left,
            move |event: &MouseUpEvent, window, cx| {
                on_release(event.position, window, cx);
            },
        )
        .on_hover(move |hovered: &bool, window, cx| {
            if !hovered {
                on_leave(window, cx);
            }
        })
        .on_scroll_wheel(move |event: &ScrollWheelEvent, window, cx| {
            let delta = event.delta.pixel_delta(px(24.0));
            let zooms = event.modifiers.platform || event.modifiers.control;
            on_scroll(f32::from(delta.x), f32::from(delta.y), zooms, window, cx);
        })
        .child(
            canvas(
                |_, _, _| (),
                move |bounds, _, window, cx| {
                    painted_at.set(Some(bounds));
                    let origin = point(f32::from(bounds.origin.x), f32::from(bounds.origin.y));
                    let room = (f32::from(bounds.size.width), f32::from(bounds.size.height));
                    let local_pointer = pointer
                        .map(|p| point(f32::from(p.x) - origin.x, f32::from(p.y) - origin.y));
                    let scale = window.scale_factor();
                    let (follow, memo_following) = {
                        let m = memo.borrow();
                        (m.follow(), m.following)
                    };
                    let can_cache_inputs = cache_settled
                        && fading.is_none()
                        && press.is_none()
                        && (reduce_motion || t >= crate::anim::motion::BUILD_END)
                        && mode.is_settled_for_cache(reduce_motion);
                    if can_cache_inputs && !memo_following {
                        let hit = {
                            let m = memo.borrow();
                            m.cached_frame.as_ref().is_some_and(|(k, _)| {
                                k.matches(
                                    &picture,
                                    camera,
                                    room,
                                    scale,
                                    reduce_motion,
                                    &colors,
                                    local_pointer,
                                    follow,
                                    &mode,
                                )
                            })
                        };
                        if hit {
                            let mut m = memo.borrow_mut();
                            m.origin = Some(origin);
                            if let Some((_, ops)) = m.cached_frame.as_ref() {
                                paint_ops_on(ops, origin, colors.canvas, window, cx);
                            }
                            return;
                        }
                    }

                    let (scene, words) = mode.scene(&picture);
                    let input = FrameInput {
                        scene,
                        words,
                        camera,
                        colors: &colors,
                        size: room,
                        t,
                        reduce_motion,
                        pointer: local_pointer,
                        press,
                        follow,
                        mode: mode.with(&picture, room.0, reduce_motion),
                    };
                    let mut frame = build_frame(&input, &WindowMeasure { window });
                    // Each feature's way as a line, when the recipe asks.
                    crate::canvas::ways_lines::add_to_frame(
                        &mut frame,
                        &picture,
                        &mode,
                        &colors,
                        t,
                        reduce_motion,
                        &WindowMeasure { window },
                    );
                    // The old look fades under the new one when no smooth
                    // matching-node transition is already gliding its items.
                    if mode.transition.is_none() {
                        if let Some((old, since)) = fading.as_ref().filter(|_| !reduce_motion) {
                            let (scene, words) = mode.scene(old);
                            let before = build_frame(
                                &FrameInput {
                                    scene,
                                    words,
                                    t: 30.0,
                                    pointer: None,
                                    press: None,
                                    mode: mode.with(old, room.0, reduce_motion),
                                    ..input
                                },
                                &WindowMeasure { window },
                            );
                            let ops = crate::canvas::parts_looks::fading(before.ops, *since);
                            paint_ops_on(&ops, origin, colors.canvas, window, cx);
                        }
                    }
                    paint_ops_on(&frame.ops, origin, colors.canvas, window, cx);
                    let mut memo = memo.borrow_mut();
                    memo.cannot = frame.cannot;
                    memo.hover_hull = frame.hover_hull;
                    memo.tray = frame.tray;
                    memo.tray_well = frame.tray_well;
                    memo.pointed = frame.pointed;
                    memo.take_with_screens(
                        frame.view,
                        frame.hits,
                        frame.notes,
                        &frame.screen_goals,
                        mode.orbiting,
                        origin,
                        reduce_motion,
                        room,
                    );
                    if can_cache_inputs && !memo.following {
                        let post_follow = memo.follow();
                        let mut cached_mode = mode.clone();
                        cached_mode.note_sides = memo.note_sides;
                        cached_mode.screen_anchors = memo.screen_anchors();
                        let key = CachedFrameKey::new(
                            Rc::clone(&picture),
                            camera,
                            room,
                            scale,
                            reduce_motion,
                            colors,
                            local_pointer,
                            post_follow,
                            cached_mode,
                        );
                        memo.cached_frame = Some((key, frame.ops));
                    } else {
                        memo.cached_frame = None;
                    }
                },
            )
            .absolute()
            .inset_0(),
        )
        .into_any_element()
}
