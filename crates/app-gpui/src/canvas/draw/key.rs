//! A low keycap seen at the picture's angle: a base and a cap, each a box
//! with three visible faces, and its label lying on the cap's top face.
//!
//! The key is measured in picture units: one unit is one step along a
//! ground axis of the picture. The caller hands in where one unit along
//! each axis lands on screen (`Axes`), so the key takes whatever angle
//! the picture has. Text from the text system cannot be sheared onto the
//! top face, so the labels are drawn from stored letter outlines
//! (`key_glyphs.rs`), mapped point by point onto that face.

use gpui::{point, Hsla, Window};

use super::key_glyphs::{CAP_HEIGHT, GLYPHS, UNITS_PER_EM};
use super::shape::{paint_triangles, stroke_rings, triangulate_with_holes, Pt};
use super::Glyph;

/// The depth of every key, along the picture's second ground axis.
pub const KEY_DEPTH: f32 = 46.0;
/// The height of the base.
pub const BASE_HEIGHT: f32 = 3.0;
/// The height of the cap.
pub const CAP_BOX_HEIGHT: f32 = 4.0;
/// How far the cap sits in from the base's edge on every side.
pub const CAP_INSET: f32 = 3.0;
/// How far a fully pressed cap goes down.
pub const PRESS_DEPTH: f32 = 3.0;
/// The width of the 1 px edge line around each face, in screen pixels.
const EDGE_WIDTH: f32 = 1.0;

/// Where one picture unit along each axis lands on screen. `x` and `y`
/// are the two ground axes, `up` points up.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Axes {
    pub x: Pt,
    pub y: Pt,
    pub up: Pt,
}

impl Axes {
    /// The screen point of picture point (`x`, `y`, `z`), measured from
    /// `origin`, the screen point of (0, 0, 0).
    pub fn at(&self, origin: Pt, x: f32, y: f32, z: f32) -> Pt {
        point(
            origin.x + self.x.x * x + self.y.x * y + self.up.x * z,
            origin.y + self.x.y * x + self.y.y * y + self.up.y * z,
        )
    }
}

/// The colors of a box's three visible faces and of its edge lines.
#[derive(Clone, Copy, Debug)]
pub struct Faces {
    pub top: Hsla,
    /// The side across the second ground axis (y = depth): on the left at
    /// the reference angle.
    pub left: Hsla,
    /// The end across the first ground axis (x = width): on the right at
    /// the reference angle.
    pub right: Hsla,
    pub edge: Hsla,
}

/// The colors of one kind of key.
#[derive(Clone, Copy, Debug)]
pub struct KeyColors {
    pub base: Faces,
    pub cap: Faces,
    pub label: Hsla,
}

/// The colors of the main key (the one the row is about) and of the
/// other keys.
#[derive(Clone, Copy, Debug)]
pub struct KeyPalette {
    pub main: KeyColors,
    pub plain: KeyColors,
}

/// What the key is doing right now.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct KeyState {
    /// The main key gets the main colors.
    pub main: bool,
    /// 0 is up, 1 is all the way down (`PRESS_DEPTH`).
    pub pressed: f32,
    /// How far the cap floats up, in picture units, for a breathing motion.
    pub lift: f32,
}

/// The width of a key along the first ground axis: wider for longer
/// labels, as on a keyboard.
pub fn key_width(label: &str) -> f32 {
    match label.chars().count() {
        0 | 1 => 46.0,
        2 | 3 => 60.0,
        _ => 84.0,
    }
}

/// The label's letter size in picture units: words are set smaller than a
/// single letter or digit.
pub fn label_size(label: &str) -> f32 {
    if label.chars().count() > 1 {
        14.0
    } else {
        22.0
    }
}

/// The stored outline of one character, if the label set has it.
pub fn glyph(ch: char) -> Option<&'static Glyph> {
    GLYPHS
        .binary_search_by(|glyph| glyph.ch.cmp(&ch))
        .ok()
        .map(|index| &GLYPHS[index])
}

/// One filled piece of a label: an outer ring and its holes.
#[derive(Clone, Debug, PartialEq)]
pub struct LabelShape {
    pub outer: Vec<Pt>,
    pub holes: Vec<Vec<Pt>>,
}

/// The label's outlines in picture units on the key's top face: (x, y)
/// with the label centered at (`center_x`, `center_y`), its baseline
/// along the first ground axis and its top toward smaller y. Characters
/// the set does not have leave a gap.
pub fn label_outline(label: &str, size: f32, center_x: f32, center_y: f32) -> Vec<LabelShape> {
    let scale = size / UNITS_PER_EM;
    let fallback = UNITS_PER_EM * 0.6;
    let total: f32 = label
        .chars()
        .map(|ch| glyph(ch).map_or(fallback, |g| g.advance))
        .sum();
    let mut pen = 0.0;
    let mut shapes = Vec::new();
    for ch in label.chars() {
        let Some(glyph) = glyph(ch) else {
            pen += fallback;
            continue;
        };
        let map = |&[u, v]: &[i16; 2]| {
            point(
                center_x + (pen + f32::from(u) - total / 2.0) * scale,
                center_y - (f32::from(v) - CAP_HEIGHT / 2.0) * scale,
            )
        };
        for piece in glyph.shapes {
            shapes.push(LabelShape {
                outer: piece.outer.iter().map(map).collect(),
                holes: piece
                    .holes
                    .iter()
                    .map(|hole| hole.iter().map(map).collect())
                    .collect(),
            });
        }
        pen += glyph.advance;
    }
    shapes
}

/// Which face of a box a quad is, for its color.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Face {
    Top,
    /// A face across the first ground axis (x = 0 or x = width).
    XSide,
    /// A face across the second ground axis (y = 0 or y = depth).
    YSide,
}

/// The faces of a box that face the viewer, sides first and the top
/// last, so painting them in order covers correctly. The box starts at
/// picture point `min` and measures `size` (x, y, z).
pub fn box_faces(axes: &Axes, origin: Pt, min: [f32; 3], size: [f32; 3]) -> Vec<(Face, [Pt; 4])> {
    let [x0, y0, z0] = min;
    let [x1, y1, z1] = [x0 + size[0], y0 + size[1], z0 + size[2]];
    let at = |x, y, z| axes.at(origin, x, y, z);
    let area = |quad: &[Pt; 4]| super::shape::signed_area(quad);
    // Every face's corners run counterclockwise seen from outside the box.
    // A face whose corners land on screen turning the same way as the
    // top's faces the viewer (the viewer looks from above).
    let top = [
        at(x0, y0, z1),
        at(x1, y0, z1),
        at(x1, y1, z1),
        at(x0, y1, z1),
    ];
    let sides = [
        (
            Face::XSide,
            [
                at(x1, y0, z0),
                at(x1, y1, z0),
                at(x1, y1, z1),
                at(x1, y0, z1),
            ],
        ),
        (
            Face::XSide,
            [
                at(x0, y0, z1),
                at(x0, y1, z1),
                at(x0, y1, z0),
                at(x0, y0, z0),
            ],
        ),
        (
            Face::YSide,
            [
                at(x0, y1, z0),
                at(x0, y1, z1),
                at(x1, y1, z1),
                at(x1, y1, z0),
            ],
        ),
        (
            Face::YSide,
            [
                at(x1, y0, z0),
                at(x1, y0, z1),
                at(x0, y0, z1),
                at(x0, y0, z0),
            ],
        ),
    ];
    let facing = area(&top).signum();
    let mut out: Vec<(Face, [Pt; 4])> = sides
        .into_iter()
        .filter(|(_, quad)| area(quad) * facing > 1e-6)
        .collect();
    out.push((Face::Top, top));
    out
}

/// Everything a key paints, in painting order, worked out without a
/// window: faces with their colors, edge rings, and the label's shapes.
pub struct KeyDrawing {
    pub faces: Vec<([Pt; 4], Hsla)>,
    pub edges: Vec<([Pt; 4], Hsla)>,
    pub label: Vec<LabelShape>,
    pub label_color: Hsla,
}

/// Works out the key at `origin`, the screen point of the key's corner
/// where both ground axes start, on the ground.
pub fn key_drawing(
    axes: &Axes,
    origin: Pt,
    label: &str,
    state: KeyState,
    palette: &KeyPalette,
) -> KeyDrawing {
    let colors = if state.main {
        palette.main
    } else {
        palette.plain
    };
    let width = key_width(label);
    let mut faces = Vec::new();
    let mut edges = Vec::new();
    let mut add_box = |min: [f32; 3], size: [f32; 3], colors: &Faces| {
        for (face, quad) in box_faces(axes, origin, min, size) {
            let color = match face {
                Face::Top => colors.top,
                Face::XSide => colors.right,
                Face::YSide => colors.left,
            };
            faces.push((quad, color));
            edges.push((quad, colors.edge));
        }
    };
    add_box(
        [0.0, 0.0, 0.0],
        [width, KEY_DEPTH, BASE_HEIGHT],
        &colors.base,
    );

    // The cap sinks into the base when pressed; the part below the base's
    // top is hidden by it, so only the part above is drawn.
    let cap_bottom = BASE_HEIGHT + state.lift - PRESS_DEPTH * state.pressed.clamp(0.0, 1.0);
    let cap_top = cap_bottom + CAP_BOX_HEIGHT;
    let shown_bottom = cap_bottom.max(BASE_HEIGHT);
    add_box(
        [CAP_INSET, CAP_INSET, shown_bottom],
        [
            width - 2.0 * CAP_INSET,
            KEY_DEPTH - 2.0 * CAP_INSET,
            (cap_top - shown_bottom).max(0.0),
        ],
        &colors.cap,
    );

    let flat = label_outline(label, label_size(label), width / 2.0, KEY_DEPTH / 2.0);
    let to_screen = |p: &Pt| axes.at(origin, p.x, p.y, cap_top);
    let label = flat
        .iter()
        .map(|shape| LabelShape {
            outer: shape.outer.iter().map(to_screen).collect(),
            holes: shape
                .holes
                .iter()
                .map(|hole| hole.iter().map(to_screen).collect())
                .collect(),
        })
        .collect();
    KeyDrawing {
        faces,
        edges,
        label,
        label_color: colors.label,
    }
}

/// Paints a key. See `key_drawing` for what the arguments mean.
pub fn paint_key(
    window: &mut Window,
    axes: &Axes,
    origin: Pt,
    label: &str,
    state: KeyState,
    palette: &KeyPalette,
) {
    let drawing = key_drawing(axes, origin, label, state, palette);
    for ((quad, color), (ring, edge)) in drawing.faces.iter().zip(&drawing.edges) {
        paint_triangles(
            window,
            &[[quad[0], quad[1], quad[2]], [quad[0], quad[2], quad[3]]],
            *color,
        );
        stroke_rings(window, &[ring.as_slice()], EDGE_WIDTH, *edge);
    }
    let mut triangles = Vec::new();
    for shape in &drawing.label {
        triangles.extend(triangulate_with_holes(&shape.outer, &shape.holes));
    }
    paint_triangles(window, &triangles, drawing.label_color);
}

#[cfg(test)]
mod tests {
    use super::super::shape::{ring_contains, signed_area, tests::assert_covers};
    use super::*;
    use gpui::hsla;

    /// The fixed angle of the reference drawing: 30 degrees each way.
    fn iso() -> Axes {
        Axes {
            x: point(0.866, 0.5),
            y: point(-0.866, 0.5),
            up: point(0.0, -1.0),
        }
    }

    fn all_labels() -> Vec<String> {
        let mut labels: Vec<String> = ["Enter", "Esc", "Tab", "Space", "\u{2190}", "\u{2192}"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        labels.extend(('0'..='9').chain('A'..='Z').map(String::from));
        labels
    }

    fn palette() -> KeyPalette {
        let faces = Faces {
            top: hsla(0.0, 0.0, 0.9, 1.0),
            left: hsla(0.0, 0.0, 0.7, 1.0),
            right: hsla(0.0, 0.0, 0.6, 1.0),
            edge: hsla(0.0, 0.0, 1.0, 0.4),
        };
        let colors = KeyColors {
            base: faces,
            cap: faces,
            label: hsla(0.0, 0.0, 0.1, 1.0),
        };
        KeyPalette {
            main: colors,
            plain: colors,
        }
    }

    #[test]
    fn every_label_character_is_stored_in_order() {
        assert!(GLYPHS.windows(2).all(|pair| pair[0].ch < pair[1].ch));
        for label in all_labels() {
            for ch in label.chars() {
                assert!(glyph(ch).is_some(), "no outline for {ch:?}");
            }
        }
    }

    #[test]
    fn every_glyph_is_covered_exactly_by_its_triangles() {
        for glyph in GLYPHS {
            for piece in glyph.shapes {
                let to_pt = |&[u, v]: &[i16; 2]| point(f32::from(u), f32::from(v));
                let outer: Vec<Pt> = piece.outer.iter().map(to_pt).collect();
                let holes: Vec<Vec<Pt>> = piece
                    .holes
                    .iter()
                    .map(|hole| hole.iter().map(to_pt).collect())
                    .collect();
                assert_covers(&outer, &holes, &triangulate_with_holes(&outer, &holes));
            }
        }
    }

    #[test]
    fn letters_with_holes_keep_them() {
        for ch in ['A', 'B', '0', '8', 'e', 'p'] {
            let holes: usize = glyph(ch)
                .unwrap()
                .shapes
                .iter()
                .map(|s| s.holes.len())
                .sum();
            assert!(holes >= 1, "{ch:?} lost its hole");
        }
    }

    #[test]
    fn widths_follow_the_label_length() {
        assert_eq!(key_width("A"), 46.0);
        assert_eq!(key_width("\u{2192}"), 46.0);
        assert_eq!(key_width("Esc"), 60.0);
        assert_eq!(key_width("Tab"), 60.0);
        assert_eq!(key_width("Enter"), 84.0);
        assert_eq!(key_width("Space"), 84.0);
    }

    #[test]
    fn every_label_stays_inside_its_cap_top() {
        for label in all_labels() {
            let width = key_width(&label);
            let flat = label_outline(&label, label_size(&label), width / 2.0, KEY_DEPTH / 2.0);
            assert!(!flat.is_empty());
            for shape in &flat {
                for p in &shape.outer {
                    assert!(
                        p.x > CAP_INSET
                            && p.x < width - CAP_INSET
                            && p.y > CAP_INSET
                            && p.y < KEY_DEPTH - CAP_INSET,
                        "{label:?} reaches past its cap at {p:?}"
                    );
                }
            }
            // The same holds on screen, where the label is sheared with the top.
            let drawing = key_drawing(
                &iso(),
                point(100.0, 100.0),
                &label,
                KeyState::default(),
                &palette(),
            );
            let (top, _) = drawing.faces.last().copied().unwrap();
            for shape in &drawing.label {
                for p in &shape.outer {
                    assert!(
                        ring_contains(&top, *p),
                        "{label:?} leaves the top face at {p:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn the_label_reads_along_the_long_edge() {
        let flat = label_outline("Enter", 14.0, 42.0, 23.0);
        let first = flat
            .first()
            .unwrap()
            .outer
            .iter()
            .map(|p| p.x)
            .fold(f32::MAX, f32::min);
        let last = flat
            .last()
            .unwrap()
            .outer
            .iter()
            .map(|p| p.x)
            .fold(f32::MIN, f32::max);
        assert!(last - first > 30.0, "the word runs along x");
    }

    #[test]
    fn at_the_reference_angle_the_two_near_sides_and_the_top_show() {
        let faces = box_faces(&iso(), point(0.0, 0.0), [0.0, 0.0, 0.0], [84.0, 46.0, 3.0]);
        let kinds: Vec<Face> = faces.iter().map(|(face, _)| *face).collect();
        assert_eq!(kinds, vec![Face::XSide, Face::YSide, Face::Top]);
        // The shown side faces are the near ones: x = width and y = depth.
        let near_x = iso().at(point(0.0, 0.0), 84.0, 0.0, 0.0);
        assert!(faces[0].1.contains(&near_x));
        for (_, quad) in &faces {
            assert!(signed_area(quad).abs() > 1.0);
        }
    }

    #[test]
    fn a_turned_picture_shows_other_sides() {
        // Turned half way round, the far sides become the near ones.
        let turned = Axes {
            x: point(-0.866, -0.5),
            y: point(0.866, -0.5),
            up: point(0.0, -1.0),
        };
        let faces = box_faces(&turned, point(0.0, 0.0), [0.0, 0.0, 0.0], [10.0, 10.0, 3.0]);
        assert_eq!(faces.len(), 3);
        let far_corner = turned.at(point(0.0, 0.0), 0.0, 0.0, 0.0);
        assert!(faces[0].1.contains(&far_corner) || faces[1].1.contains(&far_corner));
    }

    #[test]
    fn a_pressed_cap_is_lower() {
        let up = key_drawing(
            &iso(),
            point(0.0, 0.0),
            "Enter",
            KeyState::default(),
            &palette(),
        );
        let down = key_drawing(
            &iso(),
            point(0.0, 0.0),
            "Enter",
            KeyState {
                pressed: 1.0,
                ..KeyState::default()
            },
            &palette(),
        );
        let top_y = |d: &KeyDrawing| d.faces.last().unwrap().0[0].y;
        assert!((top_y(&down) - top_y(&up) - PRESS_DEPTH).abs() < 1e-4);
    }
}
