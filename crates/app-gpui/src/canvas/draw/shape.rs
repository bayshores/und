//! Filled shapes with any number of corners, and thin lines.
//!
//! GPUI's `Path::line_to` fills a shape as a fan of triangles from its
//! first corner. GPUI paints those triangles one over the other (it does
//! not count how often a pixel is covered), so a fan only fills a shape
//! right when the shape is convex: for an L or a letter, some fan
//! triangles reach outside the shape and get painted too. So this file
//! cuts a shape into triangles that lie inside it ("ear clipping"),
//! joins each hole to the outer edge first so a letter like "A" keeps its
//! hole, and hands GPUI the finished triangles.
//!
//! Points are plain screen pixels (`Point<f32>`), so the geometry can be
//! tested without a window.

use gpui::{point, px, Background, Hsla, Path, Point, Window};

/// A point on screen, in pixels.
pub type Pt = Point<f32>;

/// Twice the signed area of a triangle: above zero when `a`, `b`, `c` turn
/// counterclockwise in a y-up frame (clockwise on screen, where y points
/// down). Only the sign matters for the tests below, and it is used the
/// same way everywhere.
fn cross(a: Pt, b: Pt, c: Pt) -> f32 {
    (b.x - a.x) * (c.y - a.y) - (b.y - a.y) * (c.x - a.x)
}

/// The signed area of a closed ring of points (same sign rule as `cross`).
pub fn signed_area(ring: &[Pt]) -> f32 {
    let mut sum = 0.0;
    for (index, &here) in ring.iter().enumerate() {
        let next = ring[(index + 1) % ring.len()];
        sum += here.x * next.y - next.x * here.y;
    }
    sum / 2.0
}

/// Whether `at` lies inside the closed ring (even-odd rule).
pub fn ring_contains(ring: &[Pt], at: Pt) -> bool {
    let mut inside = false;
    for (index, &b) in ring.iter().enumerate() {
        let a = ring[(index + ring.len() - 1) % ring.len()];
        if (a.y > at.y) != (b.y > at.y) && at.x < a.x + (at.y - a.y) * (b.x - a.x) / (b.y - a.y) {
            inside = !inside;
        }
    }
    inside
}

/// The ring turned so that its area is positive (`positive`) or negative.
fn oriented(ring: &[Pt], positive: bool) -> Vec<Pt> {
    let mut out: Vec<Pt> = Vec::with_capacity(ring.len());
    for &corner in ring {
        if out.last() != Some(&corner) {
            out.push(corner);
        }
    }
    while out.len() > 1 && out.first() == out.last() {
        out.pop();
    }
    if (signed_area(&out) > 0.0) != positive {
        out.reverse();
    }
    out
}

/// Whether `p` lies in the triangle `a`, `b`, `c` (positive turn), edges
/// included.
fn in_triangle(p: Pt, a: Pt, b: Pt, c: Pt) -> bool {
    cross(a, b, p) >= 0.0 && cross(b, c, p) >= 0.0 && cross(c, a, p) >= 0.0
}

/// Joins a hole to the outer ring with a two-way cut, so that ring and
/// hole become one ring that ear clipping can handle. The cut runs from
/// the hole's rightmost corner to a corner of the ring it can see
/// (Eberly, "Triangulation by Ear Clipping", section 3).
fn bridge(ring: Vec<Pt>, hole: &[Pt]) -> Vec<Pt> {
    let Some((m_index, &m)) = hole
        .iter()
        .enumerate()
        .max_by(|a, b| a.1.x.total_cmp(&b.1.x))
    else {
        return ring;
    };

    // The nearest edge of the ring that a ray from `m` to the right hits.
    let mut best: Option<(f32, usize)> = None;
    for index in 0..ring.len() {
        let a = ring[index];
        let b = ring[(index + 1) % ring.len()];
        if (a.y > m.y) == (b.y > m.y) {
            continue;
        }
        let x = a.x + (m.y - a.y) * (b.x - a.x) / (b.y - a.y);
        if x >= m.x && best.is_none_or(|(best_x, _)| x < best_x) {
            best = Some((x, index));
        }
    }
    let Some((hit_x, edge)) = best else {
        return ring;
    };
    let hit = point(hit_x, m.y);
    let (a, b) = (edge, (edge + 1) % ring.len());
    // The end of the hit edge that lies right of the ray is a candidate;
    // a corner of the ring inside the triangle (m, hit, candidate) would
    // block the view, and then the one closest in angle to the ray wins.
    let mut chosen = if ring[a].x > ring[b].x { a } else { b };
    let candidate = ring[chosen];
    let (t0, t1, t2) = if cross(m, hit, candidate) >= 0.0 {
        (m, hit, candidate)
    } else {
        (m, candidate, hit)
    };
    let mut best_angle = f32::INFINITY;
    let mut best_distance = f32::INFINITY;
    for (index, &corner) in ring.iter().enumerate() {
        if index == chosen || corner == m {
            continue;
        }
        let previous = ring[(index + ring.len() - 1) % ring.len()];
        let next = ring[(index + 1) % ring.len()];
        let reflex = cross(previous, corner, next) <= 0.0;
        if reflex && corner.x >= m.x && in_triangle(corner, t0, t1, t2) {
            let dx = corner.x - m.x;
            let dy = corner.y - m.y;
            let angle = dy.abs().atan2(dx);
            let distance = dx * dx + dy * dy;
            if angle < best_angle || (angle == best_angle && distance < best_distance) {
                best_angle = angle;
                best_distance = distance;
                chosen = index;
            }
        }
    }

    let mut out = Vec::with_capacity(ring.len() + hole.len() + 2);
    out.extend_from_slice(&ring[..=chosen]);
    for step in 0..=hole.len() {
        out.push(hole[(m_index + step) % hole.len()]);
    }
    out.extend_from_slice(&ring[chosen..]);
    out
}

/// Cuts a simple ring, turned positive, into triangles by clipping one
/// "ear" (a corner whose triangle holds no other corner) at a time.
fn ear_clip(mut ring: Vec<Pt>) -> Vec<[Pt; 3]> {
    let mut triangles = Vec::with_capacity(ring.len().saturating_sub(2));
    let mut index = 0;
    let mut misses = 0;
    while ring.len() > 3 {
        let count = ring.len();
        let a = ring[(index + count - 1) % count];
        let b = ring[index % count];
        let c = ring[(index + 1) % count];
        let turn = cross(a, b, c);
        if turn == 0.0 {
            // A corner on a straight line (or a spike) holds no area.
            ring.remove(index % count);
            misses = 0;
            continue;
        }
        let is_ear = turn > 0.0
            && ring
                .iter()
                .all(|&p| p == a || p == b || p == c || !in_triangle(p, a, b, c));
        // A broken shape (one that crosses itself) can run out of ears;
        // then any convex corner is taken, so the loop always ends.
        if is_ear || (misses > count && turn > 0.0) {
            triangles.push([a, b, c]);
            ring.remove(index % count);
            misses = 0;
        } else if misses > 2 * count {
            break;
        } else {
            index += 1;
            misses += 1;
        }
        index %= ring.len().max(1);
    }
    if ring.len() == 3 && cross(ring[0], ring[1], ring[2]) > 0.0 {
        triangles.push([ring[0], ring[1], ring[2]]);
    }
    triangles
}

/// Fast triangulation for simple 3- and strictly convex 4-vertex polygons,
/// bypassing `oriented` + `ear_clip` allocations. Returns `None` for concave,
/// degenerate, or 5+-vertex rings so the caller falls back to `ear_clip`.
#[inline]
fn try_convex_small(outer: &[Pt]) -> Option<([Pt; 3], Option<[Pt; 3]>)> {
    match *outer {
        [a, b, c] => {
            let turn = cross(a, b, c);
            if turn > 0.0 {
                Some(([a, b, c], None))
            } else if turn < 0.0 {
                Some(([a, c, b], None))
            } else {
                None
            }
        }
        [a, b, c, d] => {
            let c0 = cross(d, a, b);
            let c1 = cross(a, b, c);
            let c2 = cross(b, c, d);
            let c3 = cross(c, d, a);
            if c0 > 0.0 && c1 > 0.0 && c2 > 0.0 && c3 > 0.0 {
                Some(([a, b, c], Some([a, c, d])))
            } else if c0 < 0.0 && c1 < 0.0 && c2 < 0.0 && c3 < 0.0 {
                Some(([d, c, b], Some([d, b, a])))
            } else {
                None
            }
        }
        _ => None,
    }
}

/// Appends triangles covering `outer` directly into `out`, using a
/// zero-allocation fast path for 3-vertex and strictly convex 4-vertex
/// polygons.
pub fn triangulate_into(outer: &[Pt], out: &mut Vec<[Pt; 3]>) {
    if let Some((t0, t1)) = try_convex_small(outer) {
        out.push(t0);
        if let Some(t1) = t1 {
            out.push(t1);
        }
        return;
    }
    out.extend(triangulate_with_holes(outer, &[]));
}

/// Triangles that exactly cover a simple polygon, convex or not.
pub fn triangulate(outer: &[Pt]) -> Vec<[Pt; 3]> {
    let mut out = Vec::with_capacity(outer.len().saturating_sub(2).max(2));
    triangulate_into(outer, &mut out);
    out
}

/// Triangles that exactly cover a simple polygon minus its holes. The
/// holes must lie inside the polygon and not touch each other. Either
/// turning direction works for the outer ring and for the holes.
pub fn triangulate_with_holes(outer: &[Pt], holes: &[Vec<Pt>]) -> Vec<[Pt; 3]> {
    let mut ring = oriented(outer, true);
    if ring.len() < 3 {
        return Vec::new();
    }
    let mut holes: Vec<Vec<Pt>> = holes
        .iter()
        .map(|hole| oriented(hole, false))
        .filter(|hole| hole.len() >= 3)
        .collect();
    // Holes are joined from the right: each cut then stays clear of the
    // holes that are not joined yet.
    holes.sort_by(|a, b| {
        let right = |hole: &Vec<Pt>| hole.iter().map(|p| p.x).fold(f32::MIN, f32::max);
        right(b).total_cmp(&right(a))
    });
    for hole in &holes {
        ring = bridge(ring, hole);
    }
    ear_clip(ring)
}

/// The two triangles of a straight line `width` pixels wide.
pub fn line_triangles(from: Pt, to: Pt, width: f32) -> Option<[[Pt; 3]; 2]> {
    let (dx, dy) = (to.x - from.x, to.y - from.y);
    let length = (dx * dx + dy * dy).sqrt();
    if length < 0.01 {
        return None;
    }
    let side = point(-dy / length * width / 2.0, dx / length * width / 2.0);
    let (a, b) = (from - side, from + side);
    let (c, d) = (to + side, to - side);
    Some([[a, b, c], [a, c, d]])
}

/// Paints triangles as one shape, shifted by `origin`. Does nothing when there
/// are none.
pub fn paint_triangles_at(
    window: &mut Window,
    origin: Pt,
    triangles: &[[Pt; 3]],
    color: impl Into<Background>,
) {
    let Some(first) = triangles.first() else {
        return;
    };
    let to_px = |p: Pt| point(px(p.x + origin.x), px(p.y + origin.y));
    let mut path = Path::new(to_px(first[0]));
    // A fill with no curve: every corner sits at the "inside" spot of
    // GPUI's curve shader.
    let inside = (point(0.0, 1.0), point(0.0, 1.0), point(0.0, 1.0));
    for [a, b, c] in triangles {
        path.push_triangle((to_px(*a), to_px(*b), to_px(*c)), inside);
    }
    #[cfg(test)]
    crate::perf_counters::record_path();
    window.paint_path(path, color);
}

/// Paints triangles as one shape. Does nothing when there are none.
pub fn paint_triangles(window: &mut Window, triangles: &[[Pt; 3]], color: impl Into<Background>) {
    paint_triangles_at(window, point(0.0, 0.0), triangles, color);
}

/// Batches consecutive triangles or polygons whose colors fall within the same
/// smooth opacity/color band into a single GPU path submission, avoiding
/// per-segment `Path` and temporary `Vec` allocations.
pub struct TriangleBatch {
    origin: Pt,
    tris: Vec<[Pt; 3]>,
    color: Option<Hsla>,
}

impl TriangleBatch {
    /// Creates an empty batch shifted by `origin`, pre-allocating space for
    /// `capacity` triangles.
    pub fn new(origin: Pt, capacity: usize) -> Self {
        Self {
            origin,
            tris: Vec::with_capacity(capacity),
            color: None,
        }
    }

    #[inline]
    fn same_band(a: Hsla, b: Hsla, alpha_tol: f32) -> bool {
        (a.a - b.a).abs() < alpha_tol
            && (a.h - b.h).abs() < 0.01
            && (a.s - b.s).abs() < 0.01
            && (a.l - b.l).abs() < 0.01
    }

    /// Appends pre-built `triangles` tinted with `color`, flushing the current
    /// GPU path first if `color` leaves the active tolerance band.
    pub fn push_triangles(
        &mut self,
        window: &mut Window,
        triangles: &[[Pt; 3]],
        color: Hsla,
        alpha_tol: f32,
    ) {
        if triangles.is_empty() {
            return;
        }
        if !self
            .color
            .is_some_and(|cur| Self::same_band(cur, color, alpha_tol))
        {
            self.flush(window);
            self.color = Some(color);
        }
        self.tris.extend_from_slice(triangles);
    }

    /// Triangulates `polygon` directly into the batch without allocating for
    /// 3-vertex and strictly convex 4-vertex polygons, flushing first if
    /// `color` leaves the active tolerance band.
    #[allow(dead_code)]
    pub fn push_polygon(
        &mut self,
        window: &mut Window,
        polygon: &[Pt],
        color: Hsla,
        alpha_tol: f32,
    ) {
        if polygon.len() < 3 {
            return;
        }
        if !self
            .color
            .is_some_and(|cur| Self::same_band(cur, color, alpha_tol))
        {
            self.flush(window);
            self.color = Some(color);
        }
        triangulate_into(polygon, &mut self.tris);
    }

    /// Submits any buffered triangles to `window` as one GPU path and clears
    /// the buffer.
    pub fn flush(&mut self, window: &mut Window) {
        if let Some(color) = self.color.take() {
            if !self.tris.is_empty() {
                paint_triangles_at(window, self.origin, &self.tris, color);
                self.tris.clear();
            }
        }
    }
}

/// Fills a polygon shifted by `origin` without allocating an offset copy of
/// `points`. Uses a zero-allocation stack fast-path for 3-vertex and strictly
/// convex 4-vertex polygons.
pub fn fill_polygon_at(
    window: &mut Window,
    origin: Pt,
    points: &[Pt],
    color: impl Into<Background>,
) {
    if let Some((t0, t1)) = try_convex_small(points) {
        match t1 {
            Some(t1) => paint_triangles_at(window, origin, &[t0, t1], color),
            None => paint_triangles_at(window, origin, &[t0], color),
        }
        return;
    }
    paint_triangles_at(window, origin, &triangulate(points), color);
}

/// Fills a polygon with any number of corners, also one that is not
/// convex. The corners must not cross each other.
pub fn fill_polygon(window: &mut Window, points: &[Pt], color: impl Into<Background>) {
    fill_polygon_at(window, point(0.0, 0.0), points, color);
}

/// Fills a convex ellipse centered at `center + origin` with radii `(rx, ry)`
/// as a direct triangle fan, bypassing `ear_clip` and `Vec<Pt>` allocation.
pub fn fill_ellipse_at(
    window: &mut Window,
    origin: Pt,
    center: Pt,
    rx: f32,
    ry: f32,
    color: impl Into<Background>,
) {
    if rx <= 0.0 || ry <= 0.0 {
        return;
    }
    let steps: usize = if rx.max(ry) < 3.0 { 12 } else { 24 };
    let cx = center.x + origin.x;
    let cy = center.y + origin.y;
    let to_px = |x: f32, y: f32| point(px(x), px(y));
    let p0 = to_px(cx + rx, cy);
    let mut path = Path::new(p0);
    let inside = (point(0.0, 1.0), point(0.0, 1.0), point(0.0, 1.0));
    let step_angle = std::f32::consts::TAU / steps as f32;
    let mut prev = to_px(cx + step_angle.cos() * rx, cy + step_angle.sin() * ry);
    for k in 2..steps {
        let a = k as f32 * step_angle;
        let next = to_px(cx + a.cos() * rx, cy + a.sin() * ry);
        path.push_triangle((p0, prev, next), inside);
        prev = next;
    }
    #[cfg(test)]
    crate::perf_counters::record_path();
    window.paint_path(path, color);
}

/// Fills a polygon with holes in it, like a letter.
pub fn fill_polygon_with_holes(
    window: &mut Window,
    outer: &[Pt],
    holes: &[Vec<Pt>],
    color: impl Into<Background>,
) {
    paint_triangles(window, &triangulate_with_holes(outer, holes), color);
}

/// Draws the edges of closed rings shifted by `origin` as thin lines, all in
/// one shape, without allocating offset copies of the rings.
pub fn stroke_rings_at(
    window: &mut Window,
    origin: Pt,
    rings: &[&[Pt]],
    width: f32,
    color: impl Into<Background>,
) {
    let total_edges: usize = rings.iter().map(|r| r.len()).sum();
    let mut triangles = Vec::with_capacity(total_edges * 2);
    for ring in rings {
        if ring.len() < 2 {
            continue;
        }
        for (index, &from) in ring.iter().enumerate() {
            let to = ring[(index + 1) % ring.len()];
            let a = point(from.x + origin.x, from.y + origin.y);
            let b = point(to.x + origin.x, to.y + origin.y);
            if let Some(pair) = line_triangles(a, b, width) {
                triangles.extend(pair);
            }
        }
    }
    paint_triangles(window, &triangles, color);
}

/// Draws the edges of closed rings as thin lines, all in one shape.
pub fn stroke_rings(
    window: &mut Window,
    rings: &[&[Pt]],
    width: f32,
    color: impl Into<Background>,
) {
    stroke_rings_at(window, point(0.0, 0.0), rings, width, color);
}

/// Draws one thin straight line.
pub fn stroke_line(
    window: &mut Window,
    from: Pt,
    to: Pt,
    width: f32,
    color: impl Into<Background>,
) {
    if let Some(pair) = line_triangles(from, to, width) {
        paint_triangles(window, &pair, color);
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) fn ring(points: &[(f32, f32)]) -> Vec<Pt> {
        points.iter().map(|&(x, y)| point(x, y)).collect()
    }

    /// Checks that the triangles cover exactly the shape: none is turned
    /// the wrong way, their areas add up to the shape's area, and each
    /// one's middle lies inside the shape and outside every hole.
    pub(crate) fn assert_covers(outer: &[Pt], holes: &[Vec<Pt>], triangles: &[[Pt; 3]]) {
        let expected =
            signed_area(outer).abs() - holes.iter().map(|h| signed_area(h).abs()).sum::<f32>();
        let mut total = 0.0;
        for &[a, b, c] in triangles {
            let area = cross(a, b, c) / 2.0;
            assert!(area >= -1e-3, "a triangle is turned the wrong way: {area}");
            total += area;
            let middle = point((a.x + b.x + c.x) / 3.0, (a.y + b.y + c.y) / 3.0);
            if area > 1e-2 {
                assert!(ring_contains(outer, middle), "a triangle lies outside");
                assert!(
                    holes.iter().all(|hole| !ring_contains(hole, middle)),
                    "a triangle lies in a hole"
                );
            }
        }
        let error = (total - expected).abs();
        assert!(
            error <= expected.abs() * 1e-4 + 1e-2,
            "triangles cover {total}, the shape {expected}"
        );
    }

    #[test]
    fn a_square_becomes_two_triangles() {
        let square = ring(&[(0.0, 0.0), (10.0, 0.0), (10.0, 10.0), (0.0, 10.0)]);
        let triangles = triangulate(&square);
        assert_eq!(triangles.len(), 2);
        assert_covers(&square, &[], &triangles);
    }

    #[test]
    fn a_concave_shape_is_covered_exactly_in_either_direction() {
        // An L, where a fan from the first corner would reach outside.
        let shape = ring(&[
            (0.0, 0.0),
            (30.0, 0.0),
            (30.0, 10.0),
            (10.0, 10.0),
            (10.0, 30.0),
            (0.0, 30.0),
        ]);
        assert_covers(&shape, &[], &triangulate(&shape));
        let mut backward = shape.clone();
        backward.reverse();
        assert_covers(&backward, &[], &triangulate(&backward));
    }

    #[test]
    fn a_star_is_covered_exactly() {
        let star: Vec<Pt> = (0..10)
            .map(|k| {
                let angle = k as f32 * std::f32::consts::PI / 5.0;
                let radius = if k % 2 == 0 { 50.0 } else { 18.0 };
                point(radius * angle.cos(), radius * angle.sin())
            })
            .collect();
        let triangles = triangulate(&star);
        assert_eq!(triangles.len(), 8);
        assert_covers(&star, &[], &triangles);
    }

    #[test]
    fn corners_on_a_straight_line_do_no_harm() {
        let shape = ring(&[
            (0.0, 0.0),
            (5.0, 0.0),
            (10.0, 0.0),
            (10.0, 10.0),
            (0.0, 10.0),
            (0.0, 10.0),
        ]);
        assert_covers(&shape, &[], &triangulate(&shape));
    }

    #[test]
    fn holes_stay_empty() {
        let outer = ring(&[(0.0, 0.0), (100.0, 0.0), (100.0, 60.0), (0.0, 60.0)]);
        let holes = vec![
            ring(&[(10.0, 10.0), (30.0, 10.0), (30.0, 50.0), (10.0, 50.0)]),
            ring(&[(60.0, 20.0), (80.0, 20.0), (70.0, 40.0)]),
        ];
        assert_covers(&outer, &holes, &triangulate_with_holes(&outer, &holes));
    }

    #[test]
    fn too_few_corners_give_no_triangles() {
        assert!(triangulate(&ring(&[(0.0, 0.0), (1.0, 1.0)])).is_empty());
        assert!(triangulate(&[]).is_empty());
    }

    #[test]
    fn a_line_is_a_box_of_its_width() {
        let [first, second] =
            line_triangles(point(0.0, 0.0), point(10.0, 0.0), 2.0).expect("a line");
        let area = (cross(first[0], first[1], first[2]).abs()
            + cross(second[0], second[1], second[2]).abs())
            / 2.0;
        assert!((area - 20.0).abs() < 1e-4);
        assert!(line_triangles(point(1.0, 1.0), point(1.0, 1.0), 2.0).is_none());
    }

    #[test]
    fn triangulate_into_appends_convex_and_concave_rings() {
        let square = ring(&[(0.0, 0.0), (10.0, 0.0), (10.0, 10.0), (0.0, 10.0)]);
        let tri = ring(&[(20.0, 0.0), (30.0, 0.0), (25.0, 10.0)]);
        let mut out = Vec::new();
        triangulate_into(&square, &mut out);
        assert_eq!(out.len(), 2);
        triangulate_into(&tri, &mut out);
        assert_eq!(out.len(), 3);
    }
}
