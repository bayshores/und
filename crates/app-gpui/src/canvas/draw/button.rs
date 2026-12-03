//! The buttons of the picture's screens: a round button with one of und's
//! marks in it, or a capsule of the same height with a short word.
//!
//! A button has a little physical depth, and nothing else that moves or
//! glows: a fill with a slight vertical gradient (the top lighter), a 1 px
//! border brighter along the top than along the bottom, and a thin hard
//! edge under it that stands it a little off the background. Pressed, it
//! sinks onto that edge (the edge disappears, the gradient flips) and
//! comes back up on release. The main action is a solid light shape with a
//! dark mark or word.
//!
//! Worked out in plain functions that need no window: `button_drawing`
//! gives the shapes in painting order, and the painter (and the SVG check)
//! only hands them on.

use gpui::{
    fill, linear_color_stop, linear_gradient, point, px, size, Background, Bounds, Hsla, Window,
};

use super::marks::{mark_polygons, MarkId};
use super::shape::{fill_polygon, Pt};
use crate::anim::button::{cannot_dip, cannot_shake_dx, ButtonBeat};
use crate::canvas::parts_frame::mix;
use crate::theme::ThemeMode;

/// The height of every button, and the diameter of a round one.
pub const HEIGHT: f32 = 32.0;
/// How far the edge under a button shows, and how far a pressed button
/// sinks.
pub const EDGE: f32 = 2.0;
/// One step of the 8 by 8 grid of a mark, in px.
pub const MARK_UNIT: f32 = 1.8;
/// The size of a short word on a button.
pub const WORDS_SIZE: f32 = 15.0;
/// Room left and right of a short word, inside its capsule.
pub const WORDS_PAD: f32 = 14.0;
/// The gap between two buttons of a row.
pub const GAP: f32 = 10.0;
/// How much the gradient shades the fill at the top and the bottom.
const GRADIENT: f32 = 0.11;
/// How bright the border is along the top and along the bottom.
const RING_TOP: f32 = 0.42;
const RING_BOTTOM: f32 = 0.10;
/// A hit box reaches this far above and below the button.
pub const HIT_REACH: f32 = 4.0;

/// The colors of the buttons, from the screen's own.
#[derive(Clone, Copy, Debug)]
pub struct ButtonColors {
    pub canvas: Hsla,
    /// The fill of a plain button, its mark or word, and the hard edge
    /// under it.
    pub fill: Hsla,
    pub ink: Hsla,
    pub under: Hsla,
    /// The fill and the ink of the main button.
    pub main_fill: Hsla,
    pub main_ink: Hsla,
    /// The color of the mark or word of a button that cannot be pressed.
    pub dim: Hsla,
    /// The border along the top and along the bottom: the color, and how
    /// much of it shows (0 to 1).
    pub ring_top: (Hsla, f32),
    pub ring_bottom: (Hsla, f32),
    /// Highlights go toward `light` (white) and shadows toward `shadow`.
    pub light: Hsla,
    pub shadow: Hsla,
}

impl ButtonColors {
    /// From the screen's canvas, its text and its quiet text. Like the
    /// app's tag pills (the canvas with a white edge), with depth.
    pub fn of(canvas: Hsla, text: Hsla, quiet: Hsla, mode: ThemeMode) -> Self {
        let white = Hsla {
            h: 0.0,
            s: 0.0,
            l: 1.0,
            a: 1.0,
        };
        let black = Hsla {
            h: 0.0,
            s: 0.0,
            l: 0.0,
            a: 1.0,
        };
        match mode {
            ThemeMode::Dark => ButtonColors {
                canvas,
                fill: mix(canvas, white, 0.11),
                ink: mix(text, canvas, 0.08),
                under: mix(canvas, black, 0.6),
                main_fill: mix(white, canvas, 0.18),
                main_ink: canvas,
                dim: mix(quiet, canvas, 0.5),
                ring_top: (white, RING_TOP),
                ring_bottom: (white, RING_BOTTOM),
                light: white,
                shadow: black,
            },
            ThemeMode::Light => ButtonColors {
                canvas,
                fill: mix(canvas, white, 0.55),
                ink: mix(text, canvas, 0.08),
                under: mix(canvas, black, 0.22),
                main_fill: mix(text, canvas, 0.1),
                main_ink: canvas,
                dim: mix(quiet, canvas, 0.4),
                ring_top: (white, 0.9),
                ring_bottom: (black, 0.16),
                light: white,
                shadow: black,
            },
        }
    }
}

/// What to draw: where the button is and what it is doing now.
#[derive(Clone, Debug)]
pub struct ButtonSpec {
    /// The left edge of the button at rest, and the middle of its row.
    pub left: f32,
    pub middle: f32,
    pub width: f32,
    /// The mark in it, or `None` for a short word (drawn by the caller as
    /// text centered on `ButtonDrawing::center`).
    pub mark: Option<MarkId>,
    pub main: bool,
    /// `false` for an action that cannot be done now.
    pub can: bool,
    pub beat: ButtonBeat,
    pub reduce_motion: bool,
    /// How visible it is while it arrives, 0 to 1, and how far above its
    /// place it still is.
    pub opacity: f32,
    pub drop_px: f32,
}

/// A rounded shape with a vertical gradient, top color to bottom color.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RoundShape {
    pub bounds: Bounds<f32>,
    pub radius: f32,
    pub top: Hsla,
    pub bottom: Hsla,
}

/// The button's shapes in painting order: the edge under it, the border
/// (a shape a pixel larger than the face, brighter on top), the face, and
/// the mark's pieces.
#[derive(Clone, Debug)]
pub struct ButtonDrawing {
    pub under: Option<RoundShape>,
    pub ring: RoundShape,
    pub face: RoundShape,
    pub marks: Vec<Vec<Pt>>,
    /// The main button of its row (a light shape with dark ink).
    pub main: bool,
    /// The mark's or the word's color, and the middle of the face.
    pub ink: Hsla,
    pub center: Pt,
    /// Where a click counts: the button at rest and the edge under it,
    /// with `HIT_REACH` above and below.
    pub hit: Bounds<f32>,
}

impl RoundShape {
    fn moved(mut self, by: Pt) -> Self {
        self.bounds.origin = point(self.bounds.origin.x + by.x, self.bounds.origin.y + by.y);
        self
    }
}

impl ButtonDrawing {
    /// The same drawing moved by `by`.
    pub fn moved(mut self, by: Pt) -> Self {
        self.under = self.under.map(|shape| shape.moved(by));
        self.ring = self.ring.moved(by);
        self.face = self.face.moved(by);
        for piece in &mut self.marks {
            for p in piece {
                *p = point(p.x + by.x, p.y + by.y);
            }
        }
        self.center = point(self.center.x + by.x, self.center.y + by.y);
        self.hit.origin = point(self.hit.origin.x + by.x, self.hit.origin.y + by.y);
        self
    }
}

fn faded(color: Hsla, opacity: f32) -> Hsla {
    Hsla {
        a: color.a * opacity,
        ..color
    }
}

fn clear_of(color: Hsla) -> Hsla {
    Hsla { a: 0.0, ..color }
}

/// The hit box of a button at `left`, `middle`, `width`: its drawn shape
/// plus `HIT_REACH` above and below.
pub fn hit_box(left: f32, middle: f32, width: f32) -> Bounds<f32> {
    Bounds {
        origin: point(left, middle - HEIGHT / 2.0 - HIT_REACH),
        size: size(width, HEIGHT + EDGE + 2.0 * HIT_REACH),
    }
}

pub fn button_drawing(spec: &ButtonSpec, colors: &ButtonColors) -> ButtonDrawing {
    let ButtonSpec {
        left,
        middle,
        width,
        mark,
        main,
        can,
        beat,
        reduce_motion,
        opacity,
        drop_px,
    } = *spec;
    let lit = if can { beat.lit } else { 0.0 };
    let sunk = if can { beat.sink } else { 0.0 };
    let dx = beat
        .cannot_since
        .map_or(0.0, |since| cannot_shake_dx(since, reduce_motion));
    let dip = beat.cannot_since.map_or(0.0, cannot_dip);
    let radius = HEIGHT / 2.0;
    let top_y = middle - HEIGHT / 2.0 - drop_px;
    let x = left + dx;
    let dy = EDGE * sunk;
    let face_bounds = Bounds {
        origin: point(x, top_y + dy),
        size: size(width, HEIGHT),
    };
    let shape = |bounds: Bounds<f32>, radius: f32, top: Hsla, bottom: Hsla| RoundShape {
        bounds,
        radius,
        top: faded(top, opacity),
        bottom: faded(bottom, opacity),
    };
    // The shade of the face from the top to the bottom: lighter on top,
    // and flipped when pressed.
    let shaded = |fill: Hsla, flip: f32| {
        let step = |lighter: bool| {
            let toward = if (flip >= 0.0) == lighter {
                colors.light
            } else {
                colors.shadow
            };
            mix(fill, toward, GRADIENT * flip.abs())
        };
        (step(true), step(false))
    };
    let center = point(x + width / 2.0, top_y + dy + HEIGHT / 2.0);
    let marks = mark
        .map(|mark| mark_polygons(mark, center, MARK_UNIT))
        .unwrap_or_default();
    let hit = hit_box(left, middle, width);

    if !can {
        // Flat, dim, and with no edge to sink on.
        let (ring, share) = (colors.ring_top.0, 0.14);
        let line = mix(colors.fill, ring, share);
        let ink = mix(colors.dim, colors.canvas, 0.25 + 0.3 * dip);
        return ButtonDrawing {
            under: None,
            ring: shape(face_bounds, radius, line, line),
            face: shape(
                Bounds {
                    origin: point(x + 1.0, top_y + 1.0),
                    size: size(width - 2.0, HEIGHT - 2.0),
                },
                radius - 1.0,
                colors.fill,
                colors.fill,
            ),
            marks,
            main: false,
            ink: faded(ink, opacity),
            center,
            hit,
        };
    }

    let flip = 1.0 - 2.0 * sunk;
    if main {
        // A solid light shape with a dark ink, no border.
        let fill = mix(colors.main_fill, colors.light, 0.7 * lit);
        let (top, bottom) = shaded(fill, flip);
        let under = (sunk < 1.0 - 1e-3).then(|| {
            let under = mix(fill, colors.shadow, 0.55);
            shape(
                Bounds {
                    origin: point(x, top_y + EDGE),
                    size: size(width, HEIGHT),
                },
                radius,
                under,
                under,
            )
        });
        return ButtonDrawing {
            under,
            ring: shape(face_bounds, radius, clear_of(top), clear_of(bottom)),
            face: shape(face_bounds, radius, top, bottom),
            marks,
            main: true,
            ink: faded(colors.main_ink, opacity),
            center,
            hit,
        };
    }

    // A plain button: the fill goes a step lighter when pointed at and
    // pressed, with a border brighter on top, and the edge under it.
    let fill = mix(colors.fill, colors.light, 0.07 * lit + 0.05 * sunk);
    let (top, bottom) = shaded(fill, flip);
    let ring_top = mix(
        top,
        colors.ring_top.0,
        (colors.ring_top.1 + 0.12 * lit).min(1.0),
    );
    let ring_bottom = mix(
        bottom,
        colors.ring_bottom.0,
        (colors.ring_bottom.1 + 0.06 * lit).min(1.0),
    );
    let under = (sunk < 1.0 - 1e-3).then(|| {
        shape(
            Bounds {
                origin: point(x, top_y + EDGE),
                size: size(width, HEIGHT),
            },
            radius,
            colors.under,
            colors.under,
        )
    });
    ButtonDrawing {
        under,
        ring: shape(face_bounds, radius, ring_top, ring_bottom),
        face: shape(
            Bounds {
                origin: point(x + 1.0, top_y + dy + 1.0),
                size: size(width - 2.0, HEIGHT - 2.0),
            },
            radius - 1.0,
            top,
            bottom,
        ),
        marks,
        main: false,
        ink: faded(mix(colors.ink, colors.light, lit.max(sunk)), opacity),
        center,
        hit,
    }
}

fn background_of(shape: &RoundShape) -> Background {
    if shape.top == shape.bottom {
        return shape.top.into();
    }
    linear_gradient(
        180.0,
        linear_color_stop(shape.top, 0.0),
        linear_color_stop(shape.bottom, 1.0),
    )
}

/// Paints a button's shapes, moved by `origin`: the edge, the border, the
/// face and the mark.
pub fn paint_button(window: &mut Window, origin: Pt, drawing: &ButtonDrawing) {
    let quad = |window: &mut Window, shape: &RoundShape| {
        if shape.top.a <= 0.0 && shape.bottom.a <= 0.0 {
            return;
        }
        let bounds = Bounds {
            origin: point(
                px(shape.bounds.origin.x + origin.x),
                px(shape.bounds.origin.y + origin.y),
            ),
            size: size(px(shape.bounds.size.width), px(shape.bounds.size.height)),
        };
        window.paint_quad(fill(bounds, background_of(shape)).corner_radii(px(shape.radius)));
    };
    if let Some(under) = &drawing.under {
        quad(window, under);
    }
    quad(window, &drawing.ring);
    quad(window, &drawing.face);
    for piece in &drawing.marks {
        let moved: Vec<Pt> = piece
            .iter()
            .map(|p| point(p.x + origin.x, p.y + origin.y))
            .collect();
        fill_polygon(window, &moved, drawing.ink);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::canvas::draw::marks::mark_box;
    use gpui::hsla;

    fn colors() -> ButtonColors {
        ButtonColors::of(
            hsla(0.66, 0.2, 0.05, 1.0),
            hsla(0.0, 0.0, 0.9, 1.0),
            hsla(0.0, 0.0, 0.6, 1.0),
            ThemeMode::Dark,
        )
    }

    fn spec(mark: Option<MarkId>) -> ButtonSpec {
        ButtonSpec {
            left: 100.0,
            middle: 200.0,
            width: if mark.is_some() { HEIGHT } else { 120.0 },
            mark,
            main: false,
            can: true,
            beat: ButtonBeat::default(),
            reduce_motion: false,
            opacity: 1.0,
            drop_px: 0.0,
        }
    }

    fn lightness(color: Hsla) -> f32 {
        color.l
    }

    #[test]
    fn a_resting_button_has_a_lighter_top_a_bright_top_border_and_an_edge_under_it() {
        let drawing = button_drawing(&spec(Some(MarkId::Next)), &colors());
        assert!(lightness(drawing.face.top) > lightness(drawing.face.bottom));
        assert!(lightness(drawing.ring.top) > lightness(drawing.ring.bottom));
        let under = drawing.under.expect("an edge under it");
        assert_eq!(
            under.bounds.origin.y - drawing.face.bounds.origin.y,
            EDGE - 1.0
        );
        assert_eq!(drawing.ring.bounds.size.height, HEIGHT);
        assert_eq!(drawing.face.bounds.size.height, HEIGHT - 2.0);
    }

    #[test]
    fn a_pressed_button_sits_on_its_edge_with_the_gradient_flipped() {
        let mut pressed = spec(Some(MarkId::Next));
        pressed.beat = ButtonBeat {
            lit: 1.0,
            sink: 1.0,
            cannot_since: None,
        };
        let rest = button_drawing(&spec(Some(MarkId::Next)), &colors());
        let down = button_drawing(&pressed, &colors());
        assert_eq!(
            down.ring.bounds.origin.y - rest.ring.bounds.origin.y,
            EDGE,
            "it moved down by the edge"
        );
        assert!(down.under.is_none(), "the edge is gone");
        assert!(lightness(down.face.top) < lightness(down.face.bottom));
        // Half way down it is half way flat.
        pressed.beat.sink = 0.5;
        let half = button_drawing(&pressed, &colors());
        assert!((lightness(half.face.top) - lightness(half.face.bottom)).abs() < 1e-3);
    }

    #[test]
    fn the_main_button_is_a_solid_light_shape_with_a_dark_ink() {
        let mut main = spec(None);
        main.main = true;
        let plain = button_drawing(&spec(None), &colors());
        let drawing = button_drawing(&main, &colors());
        assert!(lightness(drawing.face.top) > lightness(plain.face.top) + 0.4);
        assert!(lightness(drawing.ink) < 0.2);
        assert_eq!(drawing.face.bounds.size.width, 120.0, "no border inside it");
    }

    #[test]
    fn a_mark_is_in_the_middle_of_its_circle_within_half_a_pixel() {
        for mark in MarkId::ALL {
            let drawing = button_drawing(&spec(Some(mark)), &colors());
            let (left, top, right, bottom) = mark_box(&drawing.marks);
            let face = drawing.ring.bounds;
            let (mid_x, mid_y) = ((left + right) / 2.0, (top + bottom) / 2.0);
            let (want_x, want_y) = (
                face.origin.x + face.size.width / 2.0,
                face.origin.y + face.size.height / 2.0,
            );
            assert!((mid_x - want_x).abs() <= 0.5, "{mark:?} x {mid_x} {want_x}");
            assert!((mid_y - want_y).abs() <= 0.5, "{mark:?} y {mid_y} {want_y}");
            // Under half of the circle, so it has air around it.
            assert!(right - left <= HEIGHT * 0.5 + 0.01);
            assert!(bottom - top <= HEIGHT * 0.5 + 0.01);
        }
    }

    #[test]
    fn a_button_that_cannot_dims_shakes_two_pixels_and_has_no_edge_to_sink_on() {
        let mut cannot = spec(Some(MarkId::Back));
        cannot.can = false;
        cannot.beat.cannot_since = Some(30.0);
        let drawing = button_drawing(&cannot, &colors());
        let moved = (drawing.ring.bounds.origin.x - 100.0).abs();
        assert!(moved > 0.1 && moved <= 2.0, "{moved}");
        // With Motion: Less it only dims.
        cannot.reduce_motion = true;
        let still = button_drawing(&cannot, &colors());
        assert_eq!(still.ring.bounds.origin.x, 100.0);
        assert!(lightness(still.ink) < lightness(colors().ink));
    }

    #[test]
    fn the_hit_box_is_the_drawn_shape_plus_at_most_four_pixels() {
        let drawing = button_drawing(&spec(None), &colors());
        let hit = drawing.hit;
        let shape = drawing.ring.bounds;
        let under = drawing.under.unwrap().bounds;
        let (bottom, top) = (under.origin.y + under.size.height, shape.origin.y);
        assert!(hit.origin.y <= top && top - hit.origin.y <= 4.0 + 1e-4);
        let hit_bottom = hit.origin.y + hit.size.height;
        assert!(hit_bottom >= bottom && hit_bottom - bottom <= 4.0 + 1e-4);
        assert_eq!(
            (hit.origin.x, hit.size.width),
            (shape.origin.x, shape.size.width)
        );
    }

    #[test]
    fn an_arriving_button_is_faded_and_above_its_place() {
        let mut arriving = spec(Some(MarkId::Hide));
        arriving.opacity = 0.5;
        arriving.drop_px = 6.0;
        let drawing = button_drawing(&arriving, &colors());
        assert!((drawing.face.top.a - 0.5).abs() < 1e-5);
        let at_rest = button_drawing(&spec(Some(MarkId::Hide)), &colors());
        assert_eq!(
            at_rest.ring.bounds.origin.y - drawing.ring.bounds.origin.y,
            6.0
        );
    }
}
