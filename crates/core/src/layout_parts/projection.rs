//! Camera projection, painter's order, and hit testing on `PartsScene`.

use std::cmp::Reverse;
use std::collections::BinaryHeap;

use crate::layout_stack::StackProjection;

use super::{BlockRef, Box3, PartsBlock, PartsItem, PartsScene, PartsSlab, SlabRef};

/// The camera of a `StackProjection` as three directions in the scene, each
/// one unit long and at right angles to the others: one unit to the right
/// in the picture, one unit down in the picture, and away from the viewer.
pub(super) struct View {
    right: [f32; 3],
    down: [f32; 3],
    away: [f32; 3],
}

impl View {
    pub(super) fn of(projection: &StackProjection) -> View {
        let (xr, xd) = projection.project(1.0, 0.0, 0.0);
        let (yr, yd) = projection.project(0.0, 1.0, 0.0);
        let (zr, zd) = projection.project(0.0, 0.0, 1.0);
        let right = [xr, yr, zr];
        let down = [xd, yd, zd];
        let away = [
            down[1] * right[2] - down[2] * right[1],
            down[2] * right[0] - down[0] * right[2],
            down[0] * right[1] - down[1] * right[0],
        ];
        View { right, down, away }
    }

    /// The sine and the cosine of how far the viewer looks down.
    fn tilt(&self) -> (f32, f32) {
        (self.down[0].hypot(self.down[2]), -self.down[1])
    }

    /// Where the line of sight through the place `(x, y)` of the picture
    /// enters and leaves `area`, as distances along `away`. `None` when it
    /// misses.
    pub(super) fn hit(&self, area: &Box3, x: f32, y: f32) -> Option<(f32, f32)> {
        let start: [f32; 3] =
            std::array::from_fn(|axis| x * self.right[axis] + y * self.down[axis]);
        let (low, high) = (area.low(), area.high());
        let (mut enter, mut leave) = (f32::NEG_INFINITY, f32::INFINITY);
        for axis in 0..3 {
            let step = self.away[axis];
            if step.abs() < 1e-7 {
                if start[axis] < low[axis] || start[axis] > high[axis] {
                    return None;
                }
                continue;
            }
            let a = (low[axis] - start[axis]) / step;
            let b = (high[axis] - start[axis]) / step;
            enter = enter.max(a.min(b));
            leave = leave.min(a.max(b));
        }
        (enter <= leave).then_some((enter, leave))
    }

    /// `Some(true)` when `a` is behind `b`, `Some(false)` when it is in
    /// front, `None` when neither can hide the other. Two boxes that do not
    /// overlap are apart along at least one axis, and along such an axis
    /// the one farther along `away` is behind. When two such axes disagree,
    /// no line of sight goes through both boxes.
    fn behind(&self, a: &Box3, b: &Box3) -> Option<bool> {
        let (a_low, a_high, b_low, b_high) = (a.low(), a.high(), b.low(), b.high());
        let mut answer = None;
        for axis in 0..3 {
            let step = self.away[axis];
            if step.abs() < 1e-6 {
                continue;
            }
            let here = match (
                a_high[axis] <= b_low[axis] + 1e-4,
                b_high[axis] <= a_low[axis] + 1e-4,
            ) {
                (true, false) => step < 0.0,
                (false, true) => step > 0.0,
                _ => continue,
            };
            match answer {
                Some(before) if before != here => return None,
                _ => answer = Some(here),
            }
        }
        answer
    }

    /// The outline of a box in the picture: the corners of its shadow on
    /// the picture, around, as `(right, down)`.
    fn shape(&self, area: &Box3) -> Vec<(f32, f32)> {
        let mut points: Vec<(f32, f32)> = area
            .corners()
            .iter()
            .map(|&(x, y, z)| {
                (
                    x * self.right[0] + y * self.right[1] + z * self.right[2],
                    x * self.down[0] + y * self.down[1] + z * self.down[2],
                )
            })
            .collect();
        points.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
        let turn = |o: (f32, f32), a: (f32, f32), b: (f32, f32)| {
            (a.0 - o.0) * (b.1 - o.1) - (a.1 - o.1) * (b.0 - o.0)
        };
        let mut hull: Vec<(f32, f32)> = Vec::with_capacity(8);
        for pass in 0..2 {
            let start = hull.len();
            let ordered: Vec<(f32, f32)> = if pass == 0 {
                points.clone()
            } else {
                points.iter().rev().copied().collect()
            };
            for point in ordered {
                while hull.len() >= start + 2
                    && turn(hull[hull.len() - 2], hull[hull.len() - 1], point) <= 1e-6
                {
                    hull.pop();
                }
                hull.push(point);
            }
            hull.pop();
        }
        hull
    }

    /// The smallest rectangle around a box in the picture: left, top,
    /// right, bottom.
    pub(super) fn outline(&self, area: &Box3) -> [f32; 4] {
        let mut out = [
            f32::INFINITY,
            f32::INFINITY,
            f32::NEG_INFINITY,
            f32::NEG_INFINITY,
        ];
        for (x, y, z) in area.corners() {
            let px = x * self.right[0] + y * self.right[1] + z * self.right[2];
            let py = x * self.down[0] + y * self.down[1] + z * self.down[2];
            out = [
                out[0].min(px),
                out[1].min(py),
                out[2].max(px),
                out[3].max(py),
            ];
        }
        out
    }
}

/// True when two outlines (`View::shape`) share more than an edge: no
/// side of either one has the other wholly on its outer side.
fn shapes_meet(a: &[(f32, f32)], b: &[(f32, f32)]) -> bool {
    if a.len() < 3 || b.len() < 3 {
        return true;
    }
    for shape in [a, b] {
        for (number, &p) in shape.iter().enumerate() {
            let q = shape[(number + 1) % shape.len()];
            let normal = (q.1 - p.1, p.0 - q.0);
            let along = |points: &[(f32, f32)]| {
                points
                    .iter()
                    .map(|&(x, y)| normal.0 * x + normal.1 * y)
                    .fold((f32::INFINITY, f32::NEG_INFINITY), |(low, high), v| {
                        (low.min(v), high.max(v))
                    })
            };
            let (a_low, a_high) = along(a);
            let (b_low, b_high) = along(b);
            let slack = 1e-3 * normal.0.hypot(normal.1);
            if a_high <= b_low + slack || b_high <= a_low + slack {
                return false;
            }
        }
    }
    true
}

impl PartsScene {
    pub(super) fn shift_x(&mut self, by: f32) {
        self.shift(by, 0.0);
    }

    /// Moves every box by `x` and `z`.
    pub(crate) fn shift(&mut self, x: f32, z: f32) {
        let move_box = |area: &mut Box3| {
            area.x += x;
            area.z += z;
        };
        for ground in &mut self.grounds {
            move_box(&mut ground.area);
            for slab in &mut ground.slabs {
                move_box(&mut slab.area);
                for block in &mut slab.blocks {
                    move_box(&mut block.area);
                }
            }
        }
        for bridge in &mut self.bridges {
            move_box(&mut bridge.area);
        }
    }

    pub fn block(&self, at: BlockRef) -> &PartsBlock {
        &self.grounds[at.ground].slabs[at.slab].blocks[at.block]
    }

    pub fn slab(&self, at: SlabRef) -> &PartsSlab {
        &self.grounds[at.ground].slabs[at.slab]
    }

    /// The box of one item.
    pub fn area(&self, item: PartsItem) -> Box3 {
        match item {
            PartsItem::Ground(ground) => self.grounds[ground].area,
            PartsItem::Slab(at) => self.slab(at).area,
            PartsItem::Block(at) => self.block(at).area,
            PartsItem::Bridge(bridge) => self.bridges[bridge].area,
        }
    }

    /// Every box of the picture: the grounds, then each slab followed by
    /// its blocks, then the bridges.
    pub fn items(&self) -> Vec<PartsItem> {
        let mut items: Vec<PartsItem> = (0..self.grounds.len()).map(PartsItem::Ground).collect();
        for (ground, on_ground) in self.grounds.iter().enumerate() {
            for (slab, on_slab) in on_ground.slabs.iter().enumerate() {
                items.push(PartsItem::Slab(SlabRef { ground, slab }));
                items.extend((0..on_slab.blocks.len()).map(|block| {
                    PartsItem::Block(BlockRef {
                        ground,
                        slab,
                        block,
                    })
                }));
            }
        }
        items.extend((0..self.bridges.len()).map(PartsItem::Bridge));
        items
    }

    /// The box around the whole picture.
    pub fn bounds(&self) -> Box3 {
        self.items()
            .into_iter()
            .map(|item| self.area(item))
            .reduce(|a, b| a.union(&b))
            .unwrap_or(Box3 {
                x: 0.0,
                y: 0.0,
                z: 0.0,
                width: 0.0,
                height: 0.0,
                depth: 0.0,
            })
    }

    /// The middle of the ground plan, `(x, z)`. The picture turns around it.
    pub fn middle(&self) -> (f32, f32) {
        let bounds = self.bounds();
        (bounds.x + bounds.width / 2.0, bounds.z + bounds.depth / 2.0)
    }

    /// The scale and the offset that fit the picture into `width` by
    /// `height`, as `StackProjection::fit` does for the Stack: the scale
    /// does not change while it turns. A place `(x, y, z)` lands at
    /// `offset + scale * project(x - middle.0, y, z - middle.1)`.
    pub fn fit(&self, projection: &StackProjection, width: f32, height: f32) -> (f32, (f32, f32)) {
        let bounds = self.bounds();
        let (sin_tilt, cos_tilt) = View::of(projection).tilt();
        let reach = bounds.width.hypot(bounds.depth);
        let needs_height = reach * sin_tilt + bounds.height * cos_tilt;
        let scale = (width / reach.max(1.0)).min(height / needs_height.max(1.0));
        let middle_y = bounds.y + bounds.height / 2.0;
        (
            scale,
            (width / 2.0, height / 2.0 + middle_y * cos_tilt * scale),
        )
    }

    /// Every box in the order to paint it, farthest first, as `projection`
    /// sees the scene. It holds for any turn and tilt.
    ///
    /// A sort by one number goes wrong for long boxes, like a bridge beside
    /// a short block. So each two boxes whose pictures may overlap are
    /// compared along the axis that keeps them apart (a ground is under its
    /// slabs, a slab under its blocks), and the boxes are put in an order
    /// that keeps every such pair right. Of the boxes that may come next,
    /// the first in `items` order comes first, so the order is stable.
    pub fn paint_order(&self, projection: &StackProjection) -> Vec<PartsItem> {
        let view = View::of(projection);
        let items = self.items();
        let areas: Vec<Box3> = items.iter().map(|&item| self.area(item)).collect();
        let outlines: Vec<[f32; 4]> = areas.iter().map(|area| view.outline(area)).collect();
        let shapes: Vec<Vec<(f32, f32)>> = areas.iter().map(|area| view.shape(area)).collect();
        let count = items.len();
        let mut later: Vec<Vec<usize>> = vec![Vec::new(); count];
        let mut waiting = vec![0usize; count];
        for a in 0..count {
            for b in a + 1..count {
                let (p, q) = (outlines[a], outlines[b]);
                if p[2] <= q[0] || q[2] <= p[0] || p[3] <= q[1] || q[3] <= p[1] {
                    continue;
                }
                // Two rectangles around long boxes may meet where the boxes
                // do not. Such a pair needs no order, and ordering it anyway
                // can close a loop.
                if !shapes_meet(&shapes[a], &shapes[b]) {
                    continue;
                }
                let (first, then) = match view.behind(&areas[a], &areas[b]) {
                    Some(true) => (a, b),
                    Some(false) => (b, a),
                    None => continue,
                };
                later[first].push(then);
                waiting[then] += 1;
            }
        }
        let mut ready: BinaryHeap<Reverse<usize>> = (0..count)
            .filter(|&i| waiting[i] == 0)
            .map(Reverse)
            .collect();
        let mut order = Vec::with_capacity(count);
        let mut done = vec![false; count];
        while let Some(Reverse(next)) = ready.pop() {
            order.push(next);
            done[next] = true;
            for &after in &later[next] {
                waiting[after] -= 1;
                if waiting[after] == 0 {
                    ready.push(Reverse(after));
                }
            }
        }
        // Boxes that do not overlap in space leave no loop here. Should one
        // appear anyway, the rest is still painted, farthest first.
        if order.len() < count {
            let distance = |area: &Box3| {
                let middle = [
                    area.x + area.width / 2.0,
                    area.y + area.height / 2.0,
                    area.z + area.depth / 2.0,
                ];
                (0..3)
                    .map(|axis| middle[axis] * view.away[axis])
                    .sum::<f32>()
            };
            let mut rest: Vec<usize> = (0..count).filter(|&i| !done[i]).collect();
            rest.sort_by(|&a, &b| distance(&areas[b]).total_cmp(&distance(&areas[a])));
            order.extend(rest);
        }
        order.into_iter().map(|i| items[i]).collect()
    }

    /// The box seen at a place of the picture: the nearest one that the
    /// line of sight through it meets. `x` and `y` are in the units of
    /// `StackProjection::project`, for the scene turned around its middle
    /// (see `fit`).
    pub fn item_at(&self, projection: &StackProjection, x: f32, y: f32) -> Option<PartsItem> {
        let view = View::of(projection);
        let (middle_x, middle_z) = self.middle();
        let mut best: Option<(f32, PartsItem)> = None;
        for item in self.items() {
            if let PartsItem::Slab(at) = item {
                if !self.slab(at).drawn {
                    continue;
                }
            }
            let mut area = self.area(item);
            area.x -= middle_x;
            area.z -= middle_z;
            if let Some((enter, _)) = view.hit(&area, x, y) {
                // Of two boxes that touch where the line enters, the later
                // one in `items` stands on the other.
                if best.is_none_or(|(nearest, _)| enter <= nearest + 1e-3) {
                    best = Some((enter, item));
                }
            }
        }
        best.map(|(_, item)| item)
    }
}
