//! Pure 2D screen-space geometry, convex hulls, and segment/rectangle clipping
//! helpers shared across the 3D parts frame builder and visual anchor layout.

use gpui::{point, size, Bounds};
use und_core::layout_parts::{Box3, PartsScene};

use crate::canvas::draw::shape::Pt;
use crate::canvas::parts_frame::FrameView;

/// `true` when axis-aligned rectangles `a` and `b` overlap (expanded by `pad`).
#[inline]
pub(crate) fn overlaps(a: &Bounds<f32>, b: &Bounds<f32>, pad: f32) -> bool {
    a.origin.x < b.origin.x + b.size.width + pad
        && b.origin.x < a.origin.x + a.size.width + pad
        && a.origin.y < b.origin.y + b.size.height + pad
        && b.origin.y < a.origin.y + a.size.height + pad
}

/// `true` when `at` lies inside `area` (half-open on the right and bottom).
#[inline]
pub(crate) fn contains(area: &Bounds<f32>, at: Pt) -> bool {
    at.x >= area.origin.x
        && at.x < area.origin.x + area.size.width
        && at.y >= area.origin.y
        && at.y < area.origin.y + area.size.height
}

/// `true` when the segments `a`-`b` and `c`-`d` strictly cross (not at an end).
#[inline]
pub(crate) fn segments_cross(a: Pt, b: Pt, c: Pt, d: Pt) -> bool {
    let cross = |o: Pt, p: Pt, q: Pt| (p.x - o.x) * (q.y - o.y) - (p.y - o.y) * (q.x - o.x);
    let (d1, d2) = (cross(c, d, a), cross(c, d, b));
    let (d3, d4) = (cross(a, b, c), cross(a, b, d));
    d1 * d2 < 0.0 && d3 * d4 < 0.0
}

/// Convex hull of `points` via Andrew's monotone chain (counterclockwise on screen),
/// sorting `points` in place to avoid extra temporary allocations.
pub(crate) fn convex_hull(points: &mut [Pt]) -> Vec<Pt> {
    if points.len() <= 1 {
        return points.to_vec();
    }
    points.sort_by(|a, b| a.x.total_cmp(&b.x).then(a.y.total_cmp(&b.y)));
    let cross = |o: Pt, a: Pt, b: Pt| (a.x - o.x) * (b.y - o.y) - (a.y - o.y) * (b.x - o.x);
    let mut hull: Vec<Pt> = Vec::with_capacity(points.len() + 1);
    for &p in points.iter() {
        while hull.len() >= 2 && cross(hull[hull.len() - 2], hull[hull.len() - 1], p) <= 0.0 {
            hull.pop();
        }
        hull.push(p);
    }
    hull.pop();
    let upper_start = hull.len();
    for &p in points.iter().rev() {
        while hull.len() >= upper_start + 2
            && cross(hull[hull.len() - 2], hull[hull.len() - 1], p) <= 0.0
        {
            hull.pop();
        }
        hull.push(p);
    }
    hull.pop();
    hull
}

/// The outline around `points` (Andrew's monotone chain), counterclockwise on screen.
pub(crate) fn hull_of(mut points: Vec<Pt>) -> Vec<Pt> {
    convex_hull(&mut points)
}

/// The outline of 3D box `a` on screen: the convex hull of its eight projected
/// corners, in order around it.
pub(crate) fn box_outline(view: &FrameView, a: &Box3) -> Vec<Pt> {
    let mut corners = [
        view.at(a.x, a.y, a.z),
        view.at(a.x, a.y, a.z + a.depth),
        view.at(a.x, a.y + a.height, a.z),
        view.at(a.x, a.y + a.height, a.z + a.depth),
        view.at(a.x + a.width, a.y, a.z),
        view.at(a.x + a.width, a.y, a.z + a.depth),
        view.at(a.x + a.width, a.y + a.height, a.z),
        view.at(a.x + a.width, a.y + a.height, a.z + a.depth),
    ];
    convex_hull(&mut corners)
}

/// Axis-aligned bounding box around `points`.
pub(crate) fn bounds_of(points: &[Pt]) -> Bounds<f32> {
    let (mut low, mut high) = (point(f32::MAX, f32::MAX), point(f32::MIN, f32::MIN));
    for p in points {
        low = point(low.x.min(p.x), low.y.min(p.y));
        high = point(high.x.max(p.x), high.y.max(p.y));
    }
    Bounds {
        origin: low,
        size: size(high.x - low.x, high.y - low.y),
    }
}

/// Vertex centroid of `hull`.
#[inline]
pub(crate) fn hull_center(hull: &[Pt]) -> Pt {
    if hull.is_empty() {
        return point(0.0, 0.0);
    }
    let inv = 1.0 / hull.len() as f32;
    let mut sx = 0.0f32;
    let mut sy = 0.0f32;
    for p in hull {
        sx += p.x;
        sy += p.y;
    }
    point(sx * inv, sy * inv)
}

/// `true` when `p` is inside the convex outline `hull` (either winding).
#[inline]
pub(crate) fn in_hull(hull: &[Pt], p: Pt) -> bool {
    let n = hull.len();
    if n < 3 {
        return false;
    }
    let mut all_non_neg = true;
    let mut all_non_pos = true;
    for i in 0..n {
        let a = hull[i];
        let b = hull[(i + 1) % n];
        let c = (b.x - a.x) * (p.y - a.y) - (b.y - a.y) * (p.x - a.x);
        if c < 0.0 {
            all_non_neg = false;
        }
        if c > 0.0 {
            all_non_pos = false;
        }
        if !all_non_neg && !all_non_pos {
            return false;
        }
    }
    true
}

/// A convex 2D hull paired with its precomputed axis-aligned bounding box and
/// centroid so collision and segment-clipping checks reject non-overlapping
/// pairs in O(1) without heap allocation.
#[derive(Clone, Debug)]
pub(crate) struct BoundedHull {
    pub bounds: Bounds<f32>,
    pub hull: Vec<Pt>,
    pub center: Pt,
}

impl BoundedHull {
    pub(crate) fn of(hull: Vec<Pt>) -> Self {
        let bounds = if hull.is_empty() {
            Bounds {
                origin: point(0.0, 0.0),
                size: size(0.0, 0.0),
            }
        } else {
            bounds_of(&hull)
        };
        let center = hull_center(&hull);
        Self {
            bounds,
            hull,
            center,
        }
    }

    #[inline]
    pub(crate) fn meets_rect(&self, r: &Bounds<f32>) -> bool {
        if self.hull.len() < 3 {
            return false;
        }
        let rx0 = r.origin.x;
        let rx1 = rx0 + r.size.width;
        let ry0 = r.origin.y;
        let ry1 = ry0 + r.size.height;
        let ox0 = self.bounds.origin.x;
        let ox1 = ox0 + self.bounds.size.width;
        let oy0 = self.bounds.origin.y;
        let oy1 = oy0 + self.bounds.size.height;
        if rx1 <= ox0 + 0.01 || ox1 <= rx0 + 0.01 || ry1 <= oy0 + 0.01 || oy1 <= ry0 + 0.01 {
            return false;
        }
        rect_meets_outline_edges(rx0, rx1, ry0, ry1, &self.hull)
    }

    #[inline]
    pub(crate) fn length_inside(&self, from: Pt, to: Pt) -> f32 {
        if self.hull.len() < 3 {
            return 0.0;
        }
        let sx0 = from.x.min(to.x);
        let sx1 = from.x.max(to.x);
        let sy0 = from.y.min(to.y);
        let sy1 = from.y.max(to.y);
        let bx0 = self.bounds.origin.x;
        let bx1 = bx0 + self.bounds.size.width;
        let by0 = self.bounds.origin.y;
        let by1 = by0 + self.bounds.size.height;
        if sx1 < bx0 || sx0 > bx1 || sy1 < by0 || sy0 > by1 {
            return 0.0;
        }
        length_inside_with_center(&self.hull, self.center, from, to)
    }
}

/// Separating-axis edge test between an axis-aligned rectangle `[rx0..rx1] x
/// [ry0..ry1]` and convex polygon `outline` (after AABB overlap has been checked).
#[inline]
pub(crate) fn rect_meets_outline_edges(
    rx0: f32,
    rx1: f32,
    ry0: f32,
    ry1: f32,
    outline: &[Pt],
) -> bool {
    let n = outline.len();
    for k in 0..n {
        let p = outline[k];
        let q = outline[(k + 1) % n];
        let ax = q.y - p.y;
        let ay = p.x - q.x;
        let (ax_lo, ax_hi) = if ax >= 0.0 {
            (rx0 * ax, rx1 * ax)
        } else {
            (rx1 * ax, rx0 * ax)
        };
        let (ay_lo, ay_hi) = if ay >= 0.0 {
            (ry0 * ay, ry1 * ay)
        } else {
            (ry1 * ay, ry0 * ay)
        };
        let a0 = ax_lo + ay_lo;
        let a1 = ax_hi + ay_hi;

        let mut b0 = f32::MAX;
        let mut b1 = f32::MIN;
        for pt in outline {
            let v = pt.x * ax + pt.y * ay;
            if v < b0 {
                b0 = v;
            }
            if v > b1 {
                b1 = v;
            }
        }
        if a1 <= b0 + 0.01 || b1 <= a0 + 0.01 {
            return false;
        }
    }
    true
}

/// `true` when the rectangle `r` and the convex outline `outline` share more
/// than an edge.
#[allow(dead_code)]
pub(crate) fn rect_meets_outline(r: &Bounds<f32>, outline: &[Pt]) -> bool {
    if outline.len() < 3 {
        return false;
    }
    let rx0 = r.origin.x;
    let rx1 = rx0 + r.size.width;
    let ry0 = r.origin.y;
    let ry1 = ry0 + r.size.height;
    let (mut ox0, mut ox1) = (f32::MAX, f32::MIN);
    let (mut oy0, mut oy1) = (f32::MAX, f32::MIN);
    for pt in outline {
        if pt.x < ox0 {
            ox0 = pt.x;
        }
        if pt.x > ox1 {
            ox1 = pt.x;
        }
        if pt.y < oy0 {
            oy0 = pt.y;
        }
        if pt.y > oy1 {
            oy1 = pt.y;
        }
    }
    if rx1 <= ox0 + 0.01 || ox1 <= rx0 + 0.01 || ry1 <= oy0 + 0.01 || oy1 <= ry0 + 0.01 {
        return false;
    }
    rect_meets_outline_edges(rx0, rx1, ry0, ry1, outline)
}

/// Fast zero-allocation Liang-Barsky clip returning the pixel length of the
/// segment `from..to` that lies inside axis-aligned rectangle `r`.
#[inline]
pub(crate) fn rect_length_inside(r: &Bounds<f32>, from: Pt, to: Pt) -> f32 {
    let x0 = r.origin.x;
    let x1 = x0 + r.size.width;
    let y0 = r.origin.y;
    let y1 = y0 + r.size.height;
    let sx0 = from.x.min(to.x);
    let sx1 = from.x.max(to.x);
    let sy0 = from.y.min(to.y);
    let sy1 = from.y.max(to.y);
    if sx1 < x0 || sx0 > x1 || sy1 < y0 || sy0 > y1 {
        return 0.0;
    }
    let dx = to.x - from.x;
    let dy = to.y - from.y;
    let (mut t0, mut t1) = (0.0f32, 1.0f32);
    for (p, q) in [
        (-dx, from.x - x0),
        (dx, x1 - from.x),
        (-dy, from.y - y0),
        (dy, y1 - from.y),
    ] {
        if p == 0.0 {
            if q < 0.0 {
                return 0.0;
            }
        } else {
            let t = q / p;
            if p < 0.0 {
                if t > t1 {
                    return 0.0;
                }
                if t > t0 {
                    t0 = t;
                }
            } else {
                if t < t0 {
                    return 0.0;
                }
                if t < t1 {
                    t1 = t;
                }
            }
        }
    }
    (t1 - t0).max(0.0) * dx.hypot(dy)
}

/// Pixel length of the segment `from..to` inside convex `hull` whose interior
/// centroid is `middle`.
#[inline]
pub(crate) fn length_inside_with_center(hull: &[Pt], middle: Pt, from: Pt, to: Pt) -> f32 {
    let cross = |a: Pt, b: Pt, p: Pt| (b.x - a.x) * (p.y - a.y) - (b.y - a.y) * (p.x - a.x);
    let (mut low, mut high) = (0.0f32, 1.0f32);
    let n = hull.len();
    for k in 0..n {
        let a = hull[k];
        let b = hull[(k + 1) % n];
        let side = cross(a, b, middle).signum();
        let start = side * cross(a, b, from);
        let end = side * cross(a, b, to);
        if start < 0.0 && end < 0.0 {
            return 0.0;
        }
        if start < 0.0 {
            low = low.max(start / (start - end));
        } else if end < 0.0 {
            high = high.min(start / (start - end));
        }
        if high <= low {
            return 0.0;
        }
    }
    (high - low).max(0.0) * (to.x - from.x).hypot(to.y - from.y)
}

/// Pixel length of the segment `from..to` that runs inside the convex `hull`.
pub(crate) fn length_inside(hull: &[Pt], from: Pt, to: Pt) -> f32 {
    if hull.len() < 3 {
        return 0.0;
    }
    let sx0 = from.x.min(to.x);
    let sx1 = from.x.max(to.x);
    let sy0 = from.y.min(to.y);
    let sy1 = from.y.max(to.y);
    let (mut hx0, mut hx1) = (f32::MAX, f32::MIN);
    let (mut hy0, mut hy1) = (f32::MAX, f32::MIN);
    let (mut cx, mut cy) = (0.0f32, 0.0f32);
    for p in hull {
        if p.x < hx0 {
            hx0 = p.x;
        }
        if p.x > hx1 {
            hx1 = p.x;
        }
        if p.y < hy0 {
            hy0 = p.y;
        }
        if p.y > hy1 {
            hy1 = p.y;
        }
        cx += p.x;
        cy += p.y;
    }
    if sx1 < hx0 || sx0 > hx1 || sy1 < hy0 || sy0 > hy1 {
        return 0.0;
    }
    let inv = 1.0 / hull.len() as f32;
    length_inside_with_center(hull, point(cx * inv, cy * inv), from, to)
}

enum PolyBuf {
    Stack([Pt; 16], usize),
    Heap(Vec<Pt>),
}

impl PolyBuf {
    fn from_slice(pts: &[Pt]) -> Self {
        if pts.len() <= 12 {
            let mut buf = [point(0.0, 0.0); 16];
            buf[..pts.len()].copy_from_slice(pts);
            Self::Stack(buf, pts.len())
        } else {
            Self::Heap(pts.to_vec())
        }
    }

    fn empty_matching(&self) -> Self {
        match self {
            Self::Stack(..) => Self::Stack([point(0.0, 0.0); 16], 0),
            Self::Heap(v) => Self::Heap(Vec::with_capacity(v.len() + 4)),
        }
    }

    #[inline]
    fn as_slice(&self) -> &[Pt] {
        match self {
            Self::Stack(buf, len) => &buf[..*len],
            Self::Heap(v) => v.as_slice(),
        }
    }

    #[inline]
    fn clear(&mut self) {
        match self {
            Self::Stack(_, len) => *len = 0,
            Self::Heap(v) => v.clear(),
        }
    }

    #[inline]
    fn push(&mut self, p: Pt) {
        match self {
            Self::Stack(buf, len) => {
                if *len < buf.len() {
                    buf[*len] = p;
                    *len += 1;
                } else {
                    let mut v = Vec::with_capacity(buf.len() * 2);
                    v.extend_from_slice(buf);
                    v.push(p);
                    *self = Self::Heap(v);
                }
            }
            Self::Heap(v) => v.push(p),
        }
    }
}

/// How many square pixels of `rect` the convex `hull` covers (Sutherland-Hodgman
/// clip against the four sides of `rect`, stack-allocated for `<= 12` vertices).
pub(crate) fn covered_area(hull: &[Pt], rect: &Bounds<f32>) -> f32 {
    if hull.len() < 3 {
        return 0.0;
    }
    let (x0, y0) = (rect.origin.x, rect.origin.y);
    let (x1, y1) = (x0 + rect.size.width, y0 + rect.size.height);
    let mut poly = PolyBuf::from_slice(hull);
    let mut next = poly.empty_matching();
    for (across_x, way, value) in [
        (true, 1.0, x0),
        (true, -1.0, x1),
        (false, 1.0, y0),
        (false, -1.0, y1),
    ] {
        let src = poly.as_slice();
        if src.is_empty() {
            return 0.0;
        }
        next.clear();
        let n = src.len();
        for k in 0..n {
            let a = src[k];
            let b = src[(k + 1) % n];
            let da = way * (if across_x { a.x } else { a.y } - value);
            let db = way * (if across_x { b.x } else { b.y } - value);
            if da >= 0.0 {
                next.push(a);
            }
            if (da >= 0.0) != (db >= 0.0) {
                let t = da / (da - db);
                next.push(point(a.x + (b.x - a.x) * t, a.y + (b.y - a.y) * t));
            }
        }
        std::mem::swap(&mut poly, &mut next);
    }
    let clipped = poly.as_slice();
    if clipped.len() < 3 {
        return 0.0;
    }
    let mut sum = 0.0f32;
    let n = clipped.len();
    for k in 0..n {
        let a = clipped[k];
        let b = clipped[(k + 1) % n];
        sum += a.x * b.y - b.x * a.y;
    }
    sum.abs() * 0.5
}

/// Bounded outlines of all blocks and all bridges separately, computed once per frame.
pub(crate) fn scene_bounded_hulls(
    scene: &PartsScene,
    view: &FrameView,
) -> (Vec<BoundedHull>, Vec<BoundedHull>) {
    let blocks: Vec<BoundedHull> = scene
        .grounds
        .iter()
        .flat_map(|ground| ground.slabs.iter())
        .flat_map(|slab| slab.blocks.iter())
        .map(|block| BoundedHull::of(box_outline(view, &block.area)))
        .collect();
    let bridges: Vec<BoundedHull> = scene
        .bridges
        .iter()
        .map(|bridge| BoundedHull::of(box_outline(view, &bridge.area)))
        .collect();
    (blocks, bridges)
}
