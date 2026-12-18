//! The buttons of the picture's screens: a round button with one of und's
//! marks in it, or a capsule of the same height with a short word, drawn
//! as glass in the manner of Apple's Liquid Glass.
//!
//! What makes it read as glass: a clear, lightly tinted body (the picture
//! under it shows through, a little larger and brighter: `lens`), a thin
//! bright rim that follows the curve and is strongest along the top left
//! and fades round the sides, a soft highlight just inside the top, and a
//! faint darker edge inside the bottom. No outer glow and no rings. The
//! main action has a lighter tint. Pressed, the glass squashes a little
//! (wider than tall) and brightens, and springs back with a small
//! overshoot; with Motion: Less only the brightness changes.
//!
//! Worked out in plain functions that need no window: `button_drawing`
//! gives the shapes in painting order, and the painter (and the SVG check)
//! only hands them on.

use gpui::{fill, point, px, size, Background, Bounds, Hsla, Window};

use super::marks::{mark_polygons, MarkId};
use super::shape::{fill_polygon_at, Pt, TriangleBatch};
use crate::anim::button::{cannot_dip, cannot_shake_dx, ButtonBeat};
use crate::canvas::parts_frame::mix;
use crate::theme::ThemeMode;

/// The height of every button, and the diameter of a round one.
pub const HEIGHT: f32 = 40.0;
/// Glass has no hard edge under it.
pub const EDGE: f32 = 0.0;
/// One step of the 8 by 8 grid of a mark, in px.
pub const MARK_UNIT: f32 = 2.25;
/// The size of a short word on a button.
pub const WORDS_SIZE: f32 = 15.0;
/// Room left and right of a short word, inside its capsule.
pub const WORDS_PAD: f32 = 16.0;
/// The gap between two buttons of a row.
pub const GAP: f32 = 10.0;
/// The width of the rim, in px.
const RIM: f32 = 1.0;
/// How much a pressed button squashes: wider by this share, lower by it.
pub const SQUASH: f32 = 0.05;
/// A hit box reaches this far above and below the button.
pub const HIT_REACH: f32 = 4.0;
/// Where the light comes from: up and to the left.
pub const LIGHT: (f32, f32) = (-0.5, -0.866);

/// Where the light on the glass comes from, and how strong it is: at rest
/// from the top left, and turned toward the pointer when it is near.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ButtonLight {
    /// The direction toward the light, a unit vector.
    pub dir: (f32, f32),
    /// 1 at rest, more near the pointer.
    pub boost: f32,
}

impl ButtonLight {
    pub const REST: ButtonLight = ButtonLight {
        dir: LIGHT,
        boost: 1.0,
    };
}

/// The tint of a button that says which choice is on (a chosen look,
/// agent or rule): clearly lighter frosted glass than the choices beside it,
/// paired with dark ink so the label stays readable.
pub const CHOSEN_TINT: f32 = 0.74;

/// The colors of the buttons, from the screen's own.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ButtonColors {
    pub canvas: Hsla,
    /// The tint of the glass: the color, and how much of it a plain button
    /// and the main button show at rest (0 to 1).
    pub tint: Hsla,
    pub tint_plain: f32,
    pub tint_main: f32,
    /// The mark or word on the glass, and on the main button's glass.
    pub ink: Hsla,
    pub main_ink: Hsla,
    /// The color of the mark or word of a button that cannot be pressed.
    pub dim: Hsla,
    /// Highlights go toward `light` (white) and shadows toward `shadow`.
    pub light: Hsla,
    pub shadow: Hsla,
}

impl ButtonColors {
    /// From the screen's canvas, its text and its quiet text.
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
                tint: white,
                tint_plain: 0.06,
                tint_main: 0.17,
                ink: mix(text, white, 0.35),
                main_ink: white,
                dim: mix(quiet, canvas, 0.5),
                light: white,
                shadow: black,
            },
            ThemeMode::Light => ButtonColors {
                canvas,
                tint: white,
                tint_plain: 0.34,
                tint_main: 0.62,
                ink: mix(text, canvas, 0.08),
                main_ink: text,
                dim: mix(quiet, canvas, 0.4),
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
    /// Where the light comes from now (`ButtonLight::REST` with Motion:
    /// Less).
    pub light: ButtonLight,
    /// How far a pressed button stretches along its width, as a share of
    /// it, anchored at its left edge (it leads that way).
    pub stretch: f32,
}

/// A rounded shape with a vertical gradient, top color to bottom color.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RoundShape {
    pub bounds: Bounds<f32>,
    pub radius: f32,
    pub top: Hsla,
    pub bottom: Hsla,
}

/// The button's shapes in painting order: the body (a translucent tint),
/// the rim in short pieces of their own brightness, the highlight and the
/// shade inside it, and the mark's pieces. The lens under the body is made
/// from the picture by `lens::lens_ops`, from `outline`.
#[derive(Clone, Debug)]
pub struct ButtonDrawing {
    /// Where the button stands: its box and its roundness. Nothing is
    /// painted from this shape; the glass is `face`, `rim` and `glints`.
    pub ring: RoundShape,
    pub face: RoundShape,
    pub rim: Vec<(Vec<Pt>, Hsla)>,
    /// Light that spreads from the middle while the button is pressed:
    /// shapes inside the face, each smaller than the one before.
    pub glow: Vec<RoundShape>,
    /// The soft highlight inside the top and the shade inside the bottom.
    pub glints: Vec<(Vec<Pt>, Hsla)>,
    /// The corners of the shape, for cutting the lens to it.
    pub outline: Vec<Pt>,
    pub marks: Vec<Vec<Pt>>,
    /// The main button of its row (a lighter tint).
    pub main: bool,
    /// The mark's or the word's color, and the middle of the face.
    pub ink: Hsla,
    pub center: Pt,
    /// How visible the button is while it arrives, 0 to 1.
    pub opacity: f32,
    /// Where a click counts: the button at rest, with `HIT_REACH` above
    /// and below.
    pub hit: Bounds<f32>,
}

impl RoundShape {
    fn moved(mut self, by: Pt) -> Self {
        self.bounds.origin = point(self.bounds.origin.x + by.x, self.bounds.origin.y + by.y);
        self
    }
}

fn shift(points: &mut [Pt], by: Pt) {
    for p in points {
        *p = point(p.x + by.x, p.y + by.y);
    }
}

impl ButtonDrawing {
    /// The same drawing moved by `by`.
    pub fn moved(mut self, by: Pt) -> Self {
        self.ring = self.ring.moved(by);
        self.face = self.face.moved(by);
        for shape in &mut self.glow {
            *shape = shape.moved(by);
        }
        for (piece, _) in self.rim.iter_mut().chain(self.glints.iter_mut()) {
            shift(piece, by);
        }
        shift(&mut self.outline, by);
        for piece in &mut self.marks {
            shift(piece, by);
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

fn clear() -> Hsla {
    Hsla {
        h: 0.0,
        s: 0.0,
        l: 0.0,
        a: 0.0,
    }
}

/// The hit box of a button at `left`, `middle`, `width`: its drawn shape
/// plus `HIT_REACH` above and below.
pub fn hit_box(left: f32, middle: f32, width: f32) -> Bounds<f32> {
    Bounds {
        origin: point(left, middle - HEIGHT / 2.0 - HIT_REACH),
        size: size(width, HEIGHT + EDGE + 2.0 * HIT_REACH),
    }
}

/// The outline of a capsule (a circle when it is as wide as high) as
/// corners, each with the angle of its outward normal in radians, going
/// clockwise on a screen from the bottom left.
fn outline_of(bounds: Bounds<f32>) -> Vec<(Pt, f32)> {
    const STEPS: usize = 18;
    let r = bounds.size.height / 2.0;
    let (left_c, right_c) = (
        point(bounds.origin.x + r, bounds.origin.y + r),
        point(bounds.origin.x + bounds.size.width - r, bounds.origin.y + r),
    );
    let mut out = Vec::new();
    for (center, from) in [(left_c, 90.0_f32), (right_c, 270.0)] {
        for i in 0..=STEPS {
            let theta = (from + 180.0 * i as f32 / STEPS as f32).to_radians();
            out.push((
                point(center.x + r * theta.cos(), center.y + r * theta.sin()),
                theta,
            ));
        }
    }
    out
}

/// How bright the rim is where the outward normal has angle `theta`: a
/// strong highlight toward the light (top left), a faint one opposite it
/// (bottom right), and a little all round.
fn rim_light(theta: f32, dir: (f32, f32)) -> f32 {
    let toward = theta.cos() * dir.0 + theta.sin() * dir.1;
    0.10 + 0.70 * toward.max(0.0).powf(1.6) + 0.26 * (-toward).max(0.0).powf(2.2)
}

fn rim_pieces(
    outline: &[(Pt, f32)],
    light: Hsla,
    opacity: f32,
    strength: f32,
    dir: (f32, f32),
) -> Vec<(Vec<Pt>, Hsla)> {
    let n = outline.len();
    (0..n)
        .map(|i| {
            let (a, ta) = outline[i];
            let (b, tb) = outline[(i + 1) % n];
            // The closing piece across the straight bottom takes the
            // angle of the bottom, the one across the top the angle of the top.
            let theta = if (ta - tb).abs() > 3.0 {
                if ta.sin() > 0.0 {
                    std::f32::consts::FRAC_PI_2
                } else {
                    -std::f32::consts::FRAC_PI_2
                }
            } else {
                (ta + tb) / 2.0
            };
            let inward = |p: Pt, t: f32| point(p.x - t.cos() * RIM, p.y - t.sin() * RIM);
            let (ia, ib) = if (ta - tb).abs() > 3.0 {
                (inward(a, theta), inward(b, theta))
            } else {
                (inward(a, ta), inward(b, tb))
            };
            let alpha = (rim_light(theta, dir) * strength).min(1.0);
            (
                vec![a, b, ib, ia],
                faded(Hsla { a: alpha, ..light }, opacity),
            )
        })
        .collect()
}

/// The highlight inside the side facing `dir` (toward the light), or the
/// shade inside the opposite side when `dir` points away from the light:
/// a thin crescent that tapers to nothing at its ends.
fn crescent(outline: &[(Pt, f32)], dir: (f32, f32), inset: f32, depth: f32) -> Vec<Pt> {
    let angle = dir.1.atan2(dir.0);
    // The corners whose outward normal is within about 63 degrees of the
    // direction, in order round the loop.
    let mut chain: Vec<(Pt, f32, f32)> = outline
        .iter()
        .filter_map(|&(p, t)| {
            let mut around = t - angle;
            while around > std::f32::consts::PI {
                around -= std::f32::consts::TAU;
            }
            while around < -std::f32::consts::PI {
                around += std::f32::consts::TAU;
            }
            (around.abs() < 1.1).then_some((p, t, around))
        })
        .collect();
    if chain.len() < 3 {
        return Vec::new();
    }
    chain.sort_by(|a, b| a.2.total_cmp(&b.2));
    let count = chain.len() as f32 - 1.0;
    let outer: Vec<Pt> = chain
        .iter()
        .map(|(p, t, _)| point(p.x - t.cos() * inset, p.y - t.sin() * inset))
        .collect();
    let mut shape = outer.clone();
    for (i, p) in outer.iter().enumerate().rev() {
        let k = (std::f32::consts::PI * i as f32 / count).sin();
        shape.push(point(p.x - dir.0 * depth * k, p.y - dir.1 * depth * k));
    }
    shape
}

fn srgb_luminance(c: Hsla) -> f32 {
    let rgba = gpui::Rgba::from(c);
    let lin = |u: f32| {
        let u = u.clamp(0.0, 1.0);
        if u <= 0.04045 {
            u / 12.92
        } else {
            ((u + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * lin(rgba.r) + 0.7152 * lin(rgba.g) + 0.0722 * lin(rgba.b)
}

fn blend_over(fg: Hsla, bg: Hsla) -> Hsla {
    let f = gpui::Rgba::from(fg);
    let b = gpui::Rgba::from(bg);
    let a = f.a.clamp(0.0, 1.0);
    gpui::Rgba {
        r: f.r * a + b.r * (1.0 - a),
        g: f.g * a + b.g * (1.0 - a),
        b: f.b * a + b.b * (1.0 - a),
        a: 1.0,
    }
    .into()
}

fn wcag_contrast(a: Hsla, b: Hsla) -> f32 {
    let (la, lb) = (srgb_luminance(a), srgb_luminance(b));
    let (hi, lo) = if la >= lb { (la, lb) } else { (lb, la) };
    (hi + 0.05) / (lo + 0.05)
}

/// Picks label/mark ink that stays readable against the tinted glass face
/// across dark and light themes, including brightly frosted chosen buttons
/// and hovered/pressed states.
fn button_ink(
    colors: &ButtonColors,
    face: &RoundShape,
    main: bool,
    can: bool,
    lit: f32,
    sunk: f32,
    dip: f32,
) -> Hsla {
    if !can {
        return mix(colors.dim, colors.canvas, 0.25 + 0.3 * dip);
    }
    let mid_bg = blend_over(mix(face.top, face.bottom, 0.5), colors.canvas);
    let base_ink = if main { colors.main_ink } else { colors.ink };
    let chosen_ink = if wcag_contrast(base_ink, mid_bg) >= 4.5 {
        base_ink
    } else {
        let dark_pole = if srgb_luminance(colors.main_ink) < 0.15 {
            colors.main_ink
        } else {
            mix(colors.shadow, colors.canvas, 0.15)
        };
        if wcag_contrast(dark_pole, mid_bg) >= wcag_contrast(colors.light, mid_bg) {
            dark_pole
        } else {
            colors.light
        }
    };
    let accent_share = if main { 0.5 } else { 0.6 };
    let toward = if srgb_luminance(chosen_ink) > srgb_luminance(mid_bg) {
        colors.light
    } else {
        colors.shadow
    };
    mix(chosen_ink, toward, accent_share * lit.max(sunk))
}

/// Computes the WCAG AA readable ink color for a glass pill of arbitrary height
/// using the exact same tint gradient and contrast guarantee as `button_drawing`.
pub(crate) fn pill_ink_for(colors: &ButtonColors, main: bool, can: bool, lit: f32) -> Hsla {
    let base = if main {
        colors.tint_main
    } else {
        colors.tint_plain
    };
    let alpha = if can { base + 0.10 * lit } else { 0.04 };
    let tint = |share: f32| Hsla {
        a: (alpha * share).min(1.0),
        ..colors.tint
    };
    let face = RoundShape {
        bounds: Bounds {
            origin: point(0.0, 0.0),
            size: size(100.0, HEIGHT),
        },
        radius: HEIGHT / 2.0,
        top: tint(1.25),
        bottom: tint(0.8),
    };
    button_ink(colors, &face, main, can, lit, 0.0, 0.0)
}

pub fn button_drawing(spec: &ButtonSpec, colors: &ButtonColors) -> ButtonDrawing {
    button_drawing_with_height(spec, HEIGHT, 1.0, colors)
}

/// Generalizes `button_drawing` to compact glass heights (`34px`, `32px`, `26px`)
/// and restrained rim strength (`rim_scale < 1.0` for top toolbar controls) while
/// preserving `HEIGHT = 40.0` with `rim_scale = 1.0` byte-identical.
pub fn button_drawing_with_height(
    spec: &ButtonSpec,
    height: f32,
    rim_scale: f32,
    colors: &ButtonColors,
) -> ButtonDrawing {
    let height = height.max(8.0);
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
        light,
        stretch,
    } = *spec;
    let lit = if can { beat.lit } else { 0.0 };
    // How far the glass is squashed: 1 pressed, a little under 0 as it
    // springs back past its rest.
    let squash = if can { beat.sink } else { 0.0 };
    let sunk = squash.max(0.0);
    let dx = beat
        .cannot_since
        .map_or(0.0, |since| cannot_shake_dx(since, reduce_motion));
    let dip = beat.cannot_since.map_or(0.0, cannot_dip);
    let top_y = middle - height / 2.0 - drop_px;
    let x = left + dx;
    let center = point(x + width / 2.0, top_y + height / 2.0);
    let (sx, sy) = (1.0 + SQUASH * squash, 1.0 - SQUASH * squash);
    // Pressed it also leads a little to the right, from its left edge.
    let lead = 1.0 + stretch * sunk;
    let (w, h) = (width * sx * lead, height * sy);
    let bounds = Bounds {
        origin: point(x + (width - width * sx) / 2.0, top_y + (height - h) / 2.0),
        size: size(w, h),
    };
    let outline = outline_of(bounds);
    let squashed = |points: Vec<Pt>| -> Vec<Pt> {
        points
            .into_iter()
            .map(|p| {
                point(
                    center.x + (p.x - center.x) * sx,
                    center.y + (p.y - center.y) * sy,
                )
            })
            .collect()
    };
    let mark_scale = (height / HEIGHT).clamp(0.55, 1.0);
    let marks: Vec<Vec<Pt>> = mark
        .map(|mark| mark_polygons(mark, center, MARK_UNIT * mark_scale))
        .unwrap_or_default()
        .into_iter()
        .map(squashed)
        .collect();
    let hit = Bounds {
        origin: point(left, middle - height / 2.0 - HIT_REACH),
        size: size(width, height + EDGE + 2.0 * HIT_REACH),
    };
    let points: Vec<Pt> = outline.iter().map(|(p, _)| *p).collect();

    // The tint: lighter when pointed at and pressed.
    let base = if main {
        colors.tint_main
    } else {
        colors.tint_plain
    };
    let alpha = if can {
        base + 0.10 * lit + 0.12 * sunk
    } else {
        0.04
    };
    let tint = |share: f32| {
        faded(
            Hsla {
                a: (alpha * share).min(1.0),
                ..colors.tint
            },
            opacity,
        )
    };
    let face = RoundShape {
        bounds,
        radius: h / 2.0,
        top: tint(1.25),
        bottom: tint(0.8),
    };
    // Pressed, it lights up from within: seven shapes, each smaller and
    // a little brighter than the one around it, so the light thickens
    // toward the middle.
    let glow: Vec<RoundShape> = if can && sunk > 0.0 {
        (0..7)
            .map(|i| {
                let inset = (2.0 + 2.6 * i as f32) * mark_scale;
                let inner = Bounds {
                    origin: point(bounds.origin.x + inset, bounds.origin.y + inset),
                    size: size(
                        (bounds.size.width - 2.0 * inset).max(1.0),
                        (bounds.size.height - 2.0 * inset).max(1.0),
                    ),
                };
                let color = faded(
                    Hsla {
                        a: 0.035 * sunk,
                        ..colors.light
                    },
                    opacity,
                );
                RoundShape {
                    bounds: inner,
                    radius: inner.size.height / 2.0,
                    top: color,
                    bottom: color,
                }
            })
            .collect()
    } else {
        Vec::new()
    };
    let strength = if can {
        (1.0 + 0.25 * lit + 0.25 * sunk) * rim_scale
    } else {
        0.35 * rim_scale
    };
    let rim = rim_pieces(
        &outline,
        colors.light,
        opacity,
        strength * light.boost,
        light.dir,
    );
    let glint_alpha = if can {
        (0.11 + 0.05 * lit + 0.05 * sunk) * rim_scale.clamp(0.55, 1.0)
    } else {
        0.03 * rim_scale.clamp(0.55, 1.0)
    };
    let glints = vec![
        (
            crescent(
                &outline,
                light.dir,
                RIM + 1.4 * mark_scale,
                3.4 * mark_scale,
            ),
            faded(
                Hsla {
                    a: glint_alpha,
                    ..colors.light
                },
                opacity,
            ),
        ),
        (
            crescent(
                &outline,
                (-light.dir.0, -light.dir.1),
                RIM + 0.6 * mark_scale,
                2.2 * mark_scale,
            ),
            faded(
                Hsla {
                    a: 0.12 * rim_scale.clamp(0.55, 1.0),
                    ..colors.shadow
                },
                opacity,
            ),
        ),
    ]
    .into_iter()
    .filter(|(piece, _)| piece.len() >= 3)
    .collect();
    let ink = button_ink(colors, &face, main, can, lit, sunk, dip);
    ButtonDrawing {
        ring: RoundShape {
            bounds,
            radius: h / 2.0,
            top: clear(),
            bottom: clear(),
        },
        face,
        rim,
        glow,
        glints,
        outline: points,
        marks,
        main: main && can,
        ink: faded(ink, opacity),
        center: point(center.x + (w - width * sx) / 2.0, center.y),
        opacity,
        hit,
    }
}

fn background_of(shape: &RoundShape) -> Background {
    use gpui::{linear_color_stop, linear_gradient};
    if shape.top == shape.bottom {
        return shape.top.into();
    }
    linear_gradient(
        180.0,
        linear_color_stop(shape.top, 0.0),
        linear_color_stop(shape.bottom, 1.0),
    )
}

/// Color-band merge tolerances when batching consecutive glass rim segments
/// into a single GPU path.
const RIM_ALPHA_TOL: f32 = 0.025;
const RIM_HUE_TOL: f32 = 0.01;
const RIM_SAT_TOL: f32 = 0.01;
const RIM_LIGHT_TOL: f32 = 0.01;

/// Circular hue distance on the `[0, 1)` color wheel.
#[inline]
fn hue_distance(a: f32, b: f32) -> f32 {
    let diff = (a - b).abs().rem_euclid(1.0);
    diff.min(1.0 - diff)
}

#[inline]
fn rim_same_band(a: Hsla, b: Hsla) -> bool {
    (a.a - b.a).abs() < RIM_ALPHA_TOL
        && hue_distance(a.h, b.h) < RIM_HUE_TOL
        && (a.s - b.s).abs() < RIM_SAT_TOL
        && (a.l - b.l).abs() < RIM_LIGHT_TOL
}

/// Paints a button's shapes, moved by `origin`: the body, the rim, the
/// highlight and shade, and the mark. The lens under the body is painted
/// before, from its own drawing commands.
pub fn paint_button(window: &mut Window, origin: Pt, drawing: &ButtonDrawing) {
    let shape = &drawing.face;
    if shape.top.a > 0.0 || shape.bottom.a > 0.0 {
        let bounds = Bounds {
            origin: point(
                px(shape.bounds.origin.x + origin.x),
                px(shape.bounds.origin.y + origin.y),
            ),
            size: size(px(shape.bounds.size.width), px(shape.bounds.size.height)),
        };
        window.paint_quad(fill(bounds, background_of(shape)).corner_radii(px(shape.radius)));
    }
    for shape in &drawing.glow {
        let bounds = Bounds {
            origin: point(
                px(shape.bounds.origin.x + origin.x),
                px(shape.bounds.origin.y + origin.y),
            ),
            size: size(px(shape.bounds.size.width), px(shape.bounds.size.height)),
        };
        window.paint_quad(fill(bounds, shape.top).corner_radii(px(shape.radius)));
    }
    // Batch consecutive rim quads with nearly identical HSLA into one GPU path
    // via `TriangleBatch::push_polygon` (`triangulate_into` zero-alloc fast
    // path for convex quads), merging cleanly across hue wraparound.
    let mut batch = TriangleBatch::new(origin, 16);
    let mut band_color: Option<Hsla> = None;
    for (piece, color) in &drawing.rim {
        let active = match band_color {
            Some(cur) if rim_same_band(cur, *color) => cur,
            _ => {
                batch.flush(window);
                band_color = Some(*color);
                *color
            }
        };
        batch.push_polygon(window, piece, active, RIM_ALPHA_TOL);
    }
    batch.flush(window);

    for (piece, color) in &drawing.glints {
        fill_polygon_at(window, origin, piece, *color);
    }
    for piece in &drawing.marks {
        fill_polygon_at(window, origin, piece, drawing.ink);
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
            light: ButtonLight::REST,
            stretch: 0.0,
        }
    }

    fn pressed(sink: f32) -> ButtonBeat {
        ButtonBeat {
            lit: 1.0,
            sink,
            cannot_since: None,
        }
    }

    fn width_of(drawing: &ButtonDrawing) -> f32 {
        let (mut lo, mut hi) = (f32::MAX, f32::MIN);
        for p in &drawing.outline {
            lo = lo.min(p.x);
            hi = hi.max(p.x);
        }
        hi - lo
    }

    #[test]
    fn buttons_are_forty_pixels_high_and_a_mark_button_is_a_circle() {
        assert_eq!(HEIGHT, 40.0);
        let circle = button_drawing(&spec(Some(MarkId::Next)), &colors());
        assert_eq!(circle.ring.bounds.size.width, 40.0);
        assert_eq!(circle.ring.bounds.size.height, 40.0);
        let capsule = button_drawing(&spec(None), &colors());
        assert_eq!(capsule.ring.bounds.size.height, 40.0);
        assert_eq!(capsule.ring.bounds.size.width, 120.0);
        assert_eq!(WORDS_SIZE, 15.0);
    }

    #[test]
    fn the_glass_has_a_clear_tint_a_rim_brightest_at_the_top_left_and_a_highlight() {
        let drawing = button_drawing(&spec(Some(MarkId::Next)), &colors());
        // Clear: the tint lets most of what is under it through.
        assert!(drawing.face.top.a > 0.05 && drawing.face.top.a < 0.3);
        // The rim: pieces all round, the brightest of them on the upper
        // left, a faint one on the lower right, the lowest at the sides.
        assert!(drawing.rim.len() >= 30);
        let center = drawing.center;
        let alpha_at = |dx: f32, dy: f32| {
            drawing
                .rim
                .iter()
                .min_by(|a, b| {
                    let d = |piece: &Vec<Pt>| {
                        let m = piece[0];
                        (m.x - center.x - dx).powi(2) + (m.y - center.y - dy).powi(2)
                    };
                    d(&a.0).total_cmp(&d(&b.0))
                })
                .unwrap()
                .1
                .a
        };
        let upper_left = alpha_at(-14.0, -14.0);
        let bottom_right = alpha_at(14.0, 14.0);
        let right = alpha_at(20.0, 0.0);
        assert!(upper_left > 0.6, "{upper_left}");
        assert!(
            upper_left > bottom_right && bottom_right > right,
            "{upper_left} {bottom_right} {right}"
        );
        // A highlight inside the top and a shade inside the bottom.
        assert_eq!(drawing.glints.len(), 2);
        assert!(drawing.glints[0].1.l > 0.9 && drawing.glints[1].1.l < 0.1);
        // No hard edge and no outer glow: nothing is drawn outside the box.
        let b = drawing.ring.bounds;
        for (piece, _) in drawing.rim.iter().chain(&drawing.glints) {
            for p in piece {
                assert!(p.x >= b.origin.x - 0.01 && p.x <= b.origin.x + b.size.width + 0.01);
                assert!(p.y >= b.origin.y - 0.01 && p.y <= b.origin.y + b.size.height + 0.01);
            }
        }
    }

    #[test]
    fn a_pressed_button_squashes_wider_than_tall_and_brightens() {
        let mut press = spec(Some(MarkId::Next));
        let rest = button_drawing(&press, &colors());
        press.beat = pressed(1.0);
        let down = button_drawing(&press, &colors());
        let (rest_w, down_w) = (width_of(&rest), width_of(&down));
        assert!((down_w / rest_w - 1.05).abs() < 0.005, "{down_w} {rest_w}");
        assert!((down.ring.bounds.size.height / rest.ring.bounds.size.height - 0.95).abs() < 0.005);
        assert_eq!(down.center, rest.center, "it squashes in place");
        assert!(down.face.top.a > rest.face.top.a, "the tint brightens");
        // Sprung back past rest: a little taller than at rest.
        press.beat = pressed(-0.12);
        let over = button_drawing(&press, &colors());
        assert!(over.ring.bounds.size.height > rest.ring.bounds.size.height);
        assert!(over.ring.bounds.size.height < rest.ring.bounds.size.height * 1.01);
        // With Motion: Less nothing squashes (the beat never sinks), the
        // tint still brightens with the light.
        press.beat = ButtonBeat {
            lit: 1.0,
            sink: 0.0,
            cannot_since: None,
        };
        let calm = button_drawing(&press, &colors());
        assert_eq!(calm.ring.bounds, rest.ring.bounds);
        assert!(calm.face.top.a > rest.face.top.a);
    }

    #[test]
    fn the_main_button_has_a_lighter_tint_not_a_solid_white() {
        let mut main = spec(None);
        main.main = true;
        let plain = button_drawing(&spec(None), &colors());
        let drawing = button_drawing(&main, &colors());
        assert!(drawing.face.top.a > plain.face.top.a * 2.0);
        assert!(drawing.face.top.a < 0.5, "still clear glass");
        assert!(drawing.main);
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
            // Under half of the circle, so it has air around it, and
            // bigger than before the buttons grew to 40 px.
            assert!(right - left <= HEIGHT * 0.5 + 0.01);
            assert!(bottom - top <= HEIGHT * 0.5 + 0.01);
            assert!(right - left >= 12.0 && bottom - top >= 12.0, "{mark:?}");
        }
    }

    #[test]
    fn a_button_that_cannot_dims_and_shakes_two_pixels() {
        let mut cannot = spec(Some(MarkId::Back));
        cannot.can = false;
        cannot.beat.cannot_since = Some(30.0);
        let drawing = button_drawing(&cannot, &colors());
        let moved = (drawing.ring.bounds.origin.x - 100.0).abs();
        assert!(moved > 0.1 && moved <= 2.0, "{moved}");
        assert!(drawing.face.top.a < 0.08, "flat and quiet");
        // With Motion: Less it only dims.
        cannot.reduce_motion = true;
        let still = button_drawing(&cannot, &colors());
        assert_eq!(still.ring.bounds.origin.x, 100.0);
        assert!(still.ink.l < colors().ink.l);
    }

    #[test]
    fn the_hit_box_is_the_drawn_shape_plus_at_most_four_pixels() {
        let drawing = button_drawing(&spec(None), &colors());
        let hit = drawing.hit;
        let shape = drawing.ring.bounds;
        let (bottom, top) = (shape.origin.y + shape.size.height, shape.origin.y);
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
        let at_rest = button_drawing(&spec(Some(MarkId::Hide)), &colors());
        assert!((drawing.face.top.a - at_rest.face.top.a * 0.5).abs() < 1e-5);
        assert_eq!(
            at_rest.ring.bounds.origin.y - drawing.ring.bounds.origin.y,
            6.0
        );
    }

    #[test]
    fn chosen_and_active_glass_buttons_keep_at_least_aa_text_contrast() {
        use crate::canvas::parts_frame::color;
        use crate::theme::{ThemeId, ThemeTokens};
        let themes: Vec<ThemeTokens> = ThemeId::builtin_dark()
            .iter()
            .chain(ThemeId::builtin_light().iter())
            .filter_map(ThemeTokens::builtin)
            .collect();
        assert!(!themes.is_empty());
        for theme in themes {
            let label = theme.name.as_str();
            let base = ButtonColors::of(
                color(theme.canvas_bg),
                color(theme.text_primary),
                color(theme.text_secondary),
                theme.mode,
            );
            let mut chosen = base;
            chosen.tint_main = chosen.tint_main.max(CHOSEN_TINT);
            for (kind, palette, is_main) in [
                ("plain", base, false),
                ("main", base, true),
                ("chosen", chosen, true),
            ] {
                for (state, beat) in [
                    ("rest", ButtonBeat::default()),
                    (
                        "hover",
                        ButtonBeat {
                            lit: 1.0,
                            sink: 0.0,
                            cannot_since: None,
                        },
                    ),
                    ("press", pressed(1.0)),
                ] {
                    let mut s = spec(None);
                    s.main = is_main;
                    s.beat = beat;
                    let drawing = button_drawing(&s, &palette);
                    let mid_face = mix(drawing.face.top, drawing.face.bottom, 0.5);
                    let mid_bg = blend_over(mid_face, palette.canvas);
                    let ink_mid = blend_over(drawing.ink, mid_bg);
                    let mid_ratio = wcag_contrast(ink_mid, mid_bg);
                    assert!(
                        mid_ratio >= 4.5,
                        "{label} {kind} ({state}): mid contrast too low ({mid_ratio:.2}, ink={:?})",
                        drawing.ink
                    );
                    if kind == "chosen" {
                        let top_bg = blend_over(drawing.face.top, palette.canvas);
                        let bot_bg = blend_over(drawing.face.bottom, palette.canvas);
                        let top_ratio = wcag_contrast(blend_over(drawing.ink, top_bg), top_bg);
                        let bot_ratio = wcag_contrast(blend_over(drawing.ink, bot_bg), bot_bg);
                        assert!(
                            top_ratio >= 4.5 && bot_ratio >= 4.5,
                            "{label} chosen ({state}): gradient contrast too low (top={top_ratio:.2}, bottom={bot_ratio:.2}, ink={:?})",
                            drawing.ink
                        );
                        if state == "rest" {
                            assert!(
                                drawing.face.top.a < 1.0
                                    && drawing.face.bottom.a < drawing.face.top.a,
                                "{label} chosen (rest): expected translucent glass gradient, got top={} bottom={}",
                                drawing.face.top.a,
                                drawing.face.bottom.a
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn compact_glass_heights_preserve_geometry_and_aa_contrast() {
        use crate::canvas::parts_frame::color;
        use crate::theme::{ThemeId, ThemeTokens};
        let default_spec = spec(None);
        let dark = colors();
        let at_40 = button_drawing(&default_spec, &dark);
        let at_40_explicit = button_drawing_with_height(&default_spec, HEIGHT, 1.0, &dark);
        assert_eq!(at_40.face, at_40_explicit.face);
        assert_eq!(at_40.rim.len(), at_40_explicit.rim.len());

        for h in [34.0_f32, 32.0, 26.0] {
            let d = button_drawing_with_height(&default_spec, h, 0.72, &dark);
            assert!((d.face.bounds.size.height - h).abs() < 1e-4);
            assert!((d.face.radius - h / 2.0).abs() < 1e-4);
            assert!(!d.rim.is_empty());
            assert_eq!(d.glints.len(), 2);
        }

        let themes: Vec<ThemeTokens> = ThemeId::builtin_dark()
            .iter()
            .chain(ThemeId::builtin_light().iter())
            .filter_map(ThemeTokens::builtin)
            .collect();
        for theme in themes {
            let palette = ButtonColors::of(
                color(theme.surface_sheet),
                color(theme.text_primary),
                color(theme.text_secondary),
                theme.mode,
            );
            for (main, lit) in [(false, 0.0), (true, 0.0), (true, 1.0)] {
                let mut s = spec(None);
                s.main = main;
                s.beat.lit = lit;
                let drawing = button_drawing_with_height(&s, 34.0, 1.0, &palette);
                let ink = pill_ink_for(&palette, main, true, lit);
                let mid_face = mix(drawing.face.top, drawing.face.bottom, 0.5);
                let mid_bg = blend_over(mid_face, palette.canvas);
                let ratio = wcag_contrast(blend_over(ink, mid_bg), mid_bg);
                assert!(
                    ratio >= 4.5,
                    "{} main={main} lit={lit}: compact pill AA contrast too low ({ratio:.2})",
                    theme.name
                );
            }
        }
    }

    #[test]
    fn rim_band_merges_across_hue_wraparound_and_respects_alpha_tolerance() {
        let near_zero = hsla(0.003, 0.5, 0.5, 0.40);
        let near_one = hsla(0.996, 0.5, 0.5, 0.41);
        assert!(rim_same_band(near_zero, near_one));

        let far_hue = hsla(0.50, 0.5, 0.5, 0.40);
        assert!(!rim_same_band(near_zero, far_hue));

        let far_alpha = hsla(0.003, 0.5, 0.5, 0.45);
        assert!(!rim_same_band(near_zero, far_alpha));
    }
}
