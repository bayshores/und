//! Paints the frame of `parts_frame.rs` in one `canvas()`: each drawing
//! command becomes one call of `canvas::draw`, or a shaped line of text.

use std::cell::{Cell, RefCell};
use std::f32::consts::TAU;
use std::rc::Rc;

use gpui::prelude::FluentBuilder;
use gpui::{
    canvas, div, fill, font, point, px, rgb, size, AnyElement, App, Bounds, Font, FontWeight, Hsla,
    InteractiveElement, IntoElement, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
    ParentElement, Pixels, Point, ScrollWheelEvent, SharedString, StatefulInteractiveElement,
    Styled, TextRun, Window,
};

use crate::assets::{FONT_MONO_FAMILY, FONT_UI_FAMILY};
use crate::canvas::draw::button::paint_button;
use crate::canvas::draw::shape::{fill_polygon, stroke_line, stroke_rings, Pt};
use crate::canvas::parts::{ModeNow, PartsMemo, PartsPicture};
use crate::canvas::parts_follow::{build_panel, PanelInput};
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

impl Measure for WindowMeasure<'_> {
    fn width(&self, text: &str, size: f32, weight: FontWeight, mono: bool) -> f32 {
        let text: SharedString = text.to_string().into();
        let len = text.len();
        let run = text_run(len, weight, mono, Hsla::default());
        f32::from(
            self.window
                .text_system()
                .shape_line(text, px(size), &[run], None)
                .width,
        )
    }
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
    let at = |p: Pt| point(p.x + origin.x, p.y + origin.y);
    for op in ops {
        match op {
            DrawOp::Polygon {
                points, fill, edge, ..
            } => {
                let points: Vec<Pt> = points.iter().map(|&p| at(p)).collect();
                fill_polygon(window, &points, *fill);
                if let Some(edge) = edge {
                    stroke_rings(window, &[points.as_slice()], 1.0, *edge);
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
                let points: Vec<Pt> = points.iter().map(|&p| at(p)).collect();
                stroke_rings(window, &[points.as_slice()], *width, *color);
            }
            DrawOp::Ellipse {
                center,
                rx,
                ry,
                color,
                ..
            } => fill_polygon(window, &ellipse_points(at(*center), *rx, *ry), *color),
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
                let shape = |tint: Hsla, window: &mut Window| {
                    let text: SharedString = text.clone().into();
                    let len = text.len();
                    window.text_system().shape_line(
                        text,
                        px(*font_size),
                        &[text_run(len, *weight, *mono, tint)],
                        None,
                    )
                };
                // A dark rim: the text drawn in the dark color around it.
                if let Some(halo) = halo {
                    let line = shape(*halo, window);
                    for (dx, dy) in [(-1.0, 0.0), (1.0, 0.0), (0.0, -1.0), (0.0, 1.0)] {
                        let _ = line.paint(
                            point(px(corner.x + dx), px(corner.y + dy)),
                            px(*line_height),
                            window,
                            cx,
                        );
                    }
                }
                let line = shape(*color, window);
                let _ = line.paint(
                    point(px(corner.x), px(corner.y)),
                    px(*line_height),
                    window,
                    cx,
                );
            }
            DrawOp::Button { drawing, .. } => paint_button(window, origin, drawing),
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
                    let follow = memo.borrow().follow();
                    let (scene, words) = mode.scene(&picture);
                    let input = FrameInput {
                        scene,
                        words,
                        camera,
                        colors: &colors,
                        size: room,
                        t,
                        reduce_motion,
                        pointer: pointer
                            .map(|p| point(f32::from(p.x) - origin.x, f32::from(p.y) - origin.y)),
                        press,
                        follow,
                        mode: mode.with(&picture, room.0, reduce_motion),
                    };
                    let mut frame = build_frame(&input, &WindowMeasure { window });
                    // Each feature's way as a line, when the recipe asks.
                    crate::canvas::ways_lines::add_to_frame(
                        &mut frame.ops,
                        &picture,
                        &mode,
                        frame.view.as_ref(),
                        &colors,
                        t,
                        reduce_motion,
                        &WindowMeasure { window },
                    );
                    // The old look fades under the new one as it builds.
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
                        paint_ops(&ops, origin, window, cx);
                    }
                    paint_ops(&frame.ops, origin, window, cx);
                    let mut memo = memo.borrow_mut();
                    memo.cannot = frame.cannot;
                    memo.hover_hull = frame.hover_hull;
                    memo.take(
                        frame.view,
                        frame.hits,
                        frame.notes,
                        origin,
                        reduce_motion,
                        room,
                    );
                },
            )
            .absolute()
            .inset_0(),
        )
        .into_any_element()
}

/// The reading panel while a request is followed: its sentence, the
/// file's place and the code, painted from `parts_follow::build_panel`.
pub fn render_parts_panel(
    picture: Rc<PartsPicture>,
    mode: ModeNow,
    colors: PartsColors,
    reduce_motion: bool,
) -> AnyElement {
    div()
        .id("parts-reading")
        .relative()
        .size_full()
        .overflow_hidden()
        .child(
            canvas(
                |_, _, _| (),
                move |bounds, _, window, cx| {
                    let Some(following) = mode.with(&picture, 0.0, true).following else {
                        return;
                    };
                    let origin = point(f32::from(bounds.origin.x), f32::from(bounds.origin.y));
                    let room = (f32::from(bounds.size.width), f32::from(bounds.size.height));
                    let (ops, _) = build_panel(
                        &PanelInput {
                            following,
                            colors: &colors,
                            size: room,
                            reduce_motion,
                        },
                        &WindowMeasure { window },
                    );
                    paint_ops(&ops, origin, window, cx);
                },
            )
            .absolute()
            .inset_0(),
        )
        .into_any_element()
}
