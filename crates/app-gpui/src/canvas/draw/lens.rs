//! The lens of a glass button: the part of the picture that lies under the
//! button, drawn again inside the button's shape a little larger and a
//! little brighter, so the button reads as a piece of clear glass and not
//! as a tinted shape.
//!
//! GPUI 0.2.2 has no blur of what is behind a shape and clips to
//! rectangles only, so und does it with what it has: it draws the picture
//! itself, so it can take the filled shapes and the lines it drew under the
//! button, move them away from the button's middle by `ZOOM`, cut them to
//! the button's outline and hand them on as ordinary drawing commands (the
//! painter and the SVG check need nothing new). Words are not drawn again;
//! the layout keeps the buttons off every name.

use gpui::{point, Hsla};

use super::shape::Pt;
use crate::canvas::parts_frame::{mix, DrawOp, Thing};

/// How much larger the glass shows what is under it.
pub const ZOOM: f32 = 1.14;
/// How much brighter, toward white (0 to 1).
pub const BRIGHTER: f32 = 0.16;

/// For the cost test: the lenses can be left out to time the frame
/// without them.
#[cfg(test)]
pub static OFF: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// The twice-signed area of a polygon: positive when its corners run
/// clockwise on a screen (y down).
fn orientation(outline: &[Pt]) -> f32 {
    let mut sum = 0.0;
    for (i, a) in outline.iter().enumerate() {
        let b = outline[(i + 1) % outline.len()];
        sum += a.x * b.y - b.x * a.y;
    }
    sum
}

/// Which side of the edge `a` to `b` the point `p` is on: positive inside
/// when `sign` is 1.
fn side(a: Pt, b: Pt, p: Pt, sign: f32) -> f32 {
    sign * ((b.x - a.x) * (p.y - a.y) - (b.y - a.y) * (p.x - a.x))
}

/// The polygon `points` cut to the convex `outline` (Sutherland-Hodgman).
pub fn clip_polygon(points: &[Pt], outline: &[Pt]) -> Vec<Pt> {
    if points.len() < 3 || outline.len() < 3 {
        return Vec::new();
    }
    let sign = if orientation(outline) >= 0.0 {
        1.0
    } else {
        -1.0
    };
    let mut cur: Vec<Pt> = points.to_vec();
    let mut next: Vec<Pt> = Vec::with_capacity(points.len() + 4);
    for (i, &a) in outline.iter().enumerate() {
        let b = outline[(i + 1) % outline.len()];
        next.clear();
        let len = cur.len();
        for j in 0..len {
            let p = cur[j];
            let q = cur[(j + 1) % len];
            let (sp, sq) = (side(a, b, p, sign), side(a, b, q, sign));
            if sp >= 0.0 {
                next.push(p);
            }
            if (sp >= 0.0) != (sq >= 0.0) {
                let k = sp / (sp - sq);
                next.push(point(p.x + (q.x - p.x) * k, p.y + (q.y - p.y) * k));
            }
        }
        if next.len() < 3 {
            return Vec::new();
        }
        std::mem::swap(&mut cur, &mut next);
    }
    cur
}

/// The segment `from` to `to` cut to the convex `outline` (Cyrus-Beck).
pub fn clip_segment(from: Pt, to: Pt, outline: &[Pt]) -> Option<(Pt, Pt)> {
    let sign = if orientation(outline) >= 0.0 {
        1.0
    } else {
        -1.0
    };
    let (mut enter, mut leave) = (0.0_f32, 1.0_f32);
    for (i, &a) in outline.iter().enumerate() {
        let b = outline[(i + 1) % outline.len()];
        let (sf, st) = (side(a, b, from, sign), side(a, b, to, sign));
        if sf < 0.0 && st < 0.0 {
            return None;
        }
        if (sf >= 0.0) != (st >= 0.0) {
            let k = sf / (sf - st);
            if sf < 0.0 {
                enter = enter.max(k);
            } else {
                leave = leave.min(k);
            }
        }
    }
    (enter < leave).then(|| {
        let at = |k: f32| point(from.x + (to.x - from.x) * k, from.y + (to.y - from.y) * k);
        (at(enter), at(leave))
    })
}

fn brighter(color: Hsla, white: Hsla, opacity: f32) -> Hsla {
    let lit = mix(color, white, BRIGHTER);
    Hsla {
        a: color.a * opacity,
        ..lit
    }
}

fn is_the_buttons_own(what: Thing) -> bool {
    matches!(
        what,
        Thing::Key(_) | Thing::KeyWords(_) | Thing::KeyHint(_) | Thing::KeyLens(_)
    )
}

/// The drawing commands of the lens of a button whose shape is `outline`
/// and middle `center`, from what was drawn before it (`under`): the
/// canvas color over the whole shape first, then the filled shapes and
/// lines of the picture, enlarged about `center`, brighter, and cut to the
/// shape. `opacity` is the button's.
pub fn lens_ops(
    under: &[DrawOp],
    outline: &[Pt],
    center: Pt,
    canvas: Hsla,
    white: Hsla,
    opacity: f32,
    what: Thing,
) -> Vec<DrawOp> {
    #[cfg(test)]
    if OFF.load(std::sync::atomic::Ordering::Relaxed) {
        return Vec::new();
    }
    if outline.is_empty() {
        return Vec::new();
    }
    let (mut low, mut high) = (outline[0], outline[0]);
    for p in outline {
        low = point(low.x.min(p.x), low.y.min(p.y));
        high = point(high.x.max(p.x), high.y.max(p.y));
    }
    let apart = |a: Pt, b: Pt| {
        // Both ends on the same outer side of the shape's box.
        (a.x < low.x && b.x < low.x)
            || (a.x > high.x && b.x > high.x)
            || (a.y < low.y && b.y < low.y)
            || (a.y > high.y && b.y > high.y)
    };
    let zoom = |p: Pt| {
        point(
            center.x + (p.x - center.x) * ZOOM,
            center.y + (p.y - center.y) * ZOOM,
        )
    };
    let mut ops = vec![DrawOp::Polygon {
        points: outline.to_vec(),
        fill: Hsla {
            a: canvas.a * opacity,
            ..canvas
        },
        edge: None,
        what,
    }];
    for op in under {
        match op {
            DrawOp::Polygon {
                points,
                fill,
                what: of,
                ..
            } if !is_the_buttons_own(*of) => {
                let Some(&first) = points.first() else {
                    continue;
                };
                // Compute zoomed AABB without allocating before rejecting off-button polygons.
                let first_z = zoom(first);
                let (mut lo, mut hi) = (first_z, first_z);
                for &p in &points[1..] {
                    let z = zoom(p);
                    lo = point(lo.x.min(z.x), lo.y.min(z.y));
                    hi = point(hi.x.max(z.x), hi.y.max(z.y));
                }
                if hi.x < low.x || lo.x > high.x || hi.y < low.y || lo.y > high.y {
                    continue;
                }
                let moved: Vec<Pt> = points.iter().copied().map(zoom).collect();
                let cut = clip_polygon(&moved, outline);
                if cut.len() >= 3 {
                    ops.push(DrawOp::Polygon {
                        points: cut,
                        fill: brighter(*fill, white, opacity),
                        edge: None,
                        what,
                    });
                }
            }
            DrawOp::Line {
                from,
                to,
                width,
                color,
                what: of,
            } if !is_the_buttons_own(*of) => {
                let (a, b) = (zoom(*from), zoom(*to));
                if apart(a, b) {
                    continue;
                }
                if let Some((from, to)) = clip_segment(a, b, outline) {
                    ops.push(DrawOp::Line {
                        from,
                        to,
                        width: *width * ZOOM,
                        color: brighter(*color, white, opacity),
                        what,
                    });
                }
            }
            _ => {}
        }
    }
    ops
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::hsla;

    fn square() -> Vec<Pt> {
        vec![
            point(0.0, 0.0),
            point(10.0, 0.0),
            point(10.0, 10.0),
            point(0.0, 10.0),
        ]
    }

    #[test]
    fn a_polygon_is_cut_to_the_outline_either_way_round() {
        let big = vec![
            point(-5.0, -5.0),
            point(15.0, -5.0),
            point(15.0, 15.0),
            point(-5.0, 15.0),
        ];
        for outline in [square(), square().into_iter().rev().collect()] {
            let cut = clip_polygon(&big, &outline);
            assert_eq!(cut.len(), 4);
            assert!(cut
                .iter()
                .all(|p| (0.0..=10.0).contains(&p.x) && (0.0..=10.0).contains(&p.y)));
        }
        let outside = vec![point(20.0, 0.0), point(30.0, 0.0), point(30.0, 5.0)];
        assert!(clip_polygon(&outside, &square()).is_empty());
    }

    #[test]
    fn a_line_is_cut_to_the_outline() {
        let (a, b) = clip_segment(point(-5.0, 5.0), point(15.0, 5.0), &square()).unwrap();
        assert!((a.x - 0.0).abs() < 1e-4 && (b.x - 10.0).abs() < 1e-4);
        assert!(clip_segment(point(-5.0, -5.0), point(-1.0, 20.0), &square()).is_none());
    }

    #[test]
    fn the_lens_shows_the_picture_larger_brighter_and_inside_the_shape() {
        let canvas = hsla(0.6, 0.2, 0.05, 1.0);
        let white = hsla(0.0, 0.0, 1.0, 1.0);
        let under = vec![DrawOp::Polygon {
            points: vec![
                point(-50.0, -50.0),
                point(60.0, -50.0),
                point(60.0, 60.0),
                point(-50.0, 60.0),
            ],
            fill: hsla(0.6, 0.3, 0.3, 1.0),
            edge: None,
            what: Thing::Shadow,
        }];
        let ops = lens_ops(
            &under,
            &square(),
            point(5.0, 5.0),
            canvas,
            white,
            1.0,
            Thing::Shadow,
        );
        assert_eq!(ops.len(), 2, "the canvas under it, and the picture");
        let DrawOp::Polygon { fill, points, .. } = &ops[1] else {
            panic!("a polygon")
        };
        assert!(fill.l > 0.3, "brighter");
        assert!(points
            .iter()
            .all(|p| (-1e-3..=10.001).contains(&p.x) && (-1e-3..=10.001).contains(&p.y)));
    }
}
