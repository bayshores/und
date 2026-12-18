//! Spatial obstacle indexing, geometry helpers, and placement search primitives
//! shared by visual cards, compact pins, callouts, and pending-screen prompts.

use std::cell::RefCell;

use gpui::{point, size, Bounds};
use und_core::layout_parts::{BlockRef, PartsScene};

use crate::canvas::draw::note::TEXT_GAP;
use crate::canvas::draw::shape::Pt;
use crate::canvas::parts_frame::{
    bounds_of, box_outline, note_dot, op_bounds, overlaps, DrawOp, FrameView, Measure, Thing,
};
use crate::canvas::parts_geom::{rect_length_inside, scene_bounded_hulls, BoundedHull};
use crate::canvas::parts_looks as looks;

use super::{FOOT_H, FOOT_RY, NAME_PAD, NOTE_HEIGHT, POST_HEIGHT, SCREEN_EDGE};

/// Allowed viewport rectangle for placing visual cards, pins, and callouts.
#[derive(Clone, Copy)]
pub(super) struct ViewportLimits {
    pub min_x: f32,
    pub max_x: f32,
    pub top: f32,
    pub bottom: f32,
}

pub(super) fn collect_hard_exclusions(
    ops: &[DrawOp],
    line_bounds: Bounds<f32>,
    row_bounds: Bounds<f32>,
    story_exclusion: Option<Bounds<f32>>,
    headline_exclusion: Option<Bounds<f32>>,
    measure: &dyn Measure,
) -> Vec<Bounds<f32>> {
    let mut hard_exclusions: Vec<Bounds<f32>> = Vec::new();
    if line_bounds.size.width > 0.0 && line_bounds.size.height > 0.0 {
        hard_exclusions.push(inflated(&line_bounds, 10.0));
    }
    if row_bounds.size.width > 0.0 && row_bounds.size.height > 0.0 {
        hard_exclusions.push(inflated(&row_bounds, 8.0));
    }
    if let Some(story_rect) = story_exclusion {
        hard_exclusions.push(inflated(&story_rect, 6.0));
    }
    if let Some(hl_rect) = headline_exclusion {
        hard_exclusions.push(inflated(&hl_rect, 8.0));
    }
    for op in ops {
        if matches!(op.what(), Thing::QuizBadge(_) | Thing::Tray) {
            if let Some(b) = op_bounds(op, measure) {
                hard_exclusions.push(inflated(&b, NAME_PAD));
            }
        }
    }
    hard_exclusions
}

/// Collects screen-space bounds of every rendered ground, file, block,
/// feature, bridge-tag, and callout-note label so neither expanded visual cards
/// nor compact visual pins ever cover text at rest or during 3D orbit.
pub(super) fn collect_label_exclusions(ops: &[DrawOp], measure: &dyn Measure) -> Vec<Bounds<f32>> {
    let mut labels = Vec::new();
    for op in ops {
        let is_label = match op.what() {
            Thing::Note(_) => matches!(
                op,
                DrawOp::Text { .. } | DrawOp::StyledLine { .. } | DrawOp::Rect { .. }
            ),
            Thing::GroundName(_)
            | Thing::FileName(_)
            | Thing::BlockName(_)
            | Thing::FeatureName(_)
            | Thing::Tag(_)
            | Thing::Sign(_)
            | Thing::NoteBacking(_)
            | Thing::Stub(_)
            | Thing::Flag(_)
            | Thing::WalkWarningPill
            | Thing::WalkExplain => true,
            _ => false,
        };
        if is_label {
            if let Some(b) = op_bounds(op, measure) {
                labels.push(inflated(&b, NAME_PAD));
            }
        }
    }
    labels
}

pub(super) fn compute_limits(
    room: (f32, f32),
    row_bounds: Bounds<f32>,
    story_exclusion: Option<Bounds<f32>>,
) -> ViewportLimits {
    // `line_bounds` and `headline_exclusion` are enforced per-rect in
    // `hard_exclusions`, so the top-right sky beside a top-left headline stays
    // usable for cards and callouts instead of carving a full-width dead band.
    let top = SCREEN_EDGE;
    let story_bottom = story_exclusion.map(|r| r.origin.y - 8.0);
    let mut bottom = (row_bounds.origin.y - 10.0).min(room.1 - SCREEN_EDGE);
    if let Some(sb) = story_bottom {
        bottom = bottom.min(sb);
    }
    bottom = bottom.max(top + 40.0);
    let min_x = SCREEN_EDGE;
    let max_x = (room.0 - SCREEN_EDGE).max(min_x + 40.0);
    ViewportLimits {
        min_x,
        max_x,
        top,
        bottom,
    }
}

/// Where the leader line anchors on a function block.
pub(super) fn block_anchor(scene: &PartsScene, view: &FrameView, at: BlockRef) -> Pt {
    let a = scene.block(at).area;
    if looks::is_window(&a) {
        if let Some(face) = looks::name_face(view, &a, a.y + a.height) {
            // Near the upper corner of the window's face, clear of its centered name.
            let right_mid = point((face[1].x + face[2].x) / 2.0, (face[1].y + face[2].y) / 2.0);
            let left_mid = point((face[0].x + face[3].x) / 2.0, (face[0].y + face[3].y) / 2.0);
            return if right_mid.x >= left_mid.x {
                right_mid
            } else {
                left_mid
            };
        }
    }
    note_dot(view, &a)
}

/// Outer bounds of the entire stand (frame + post + foot) for collision checks.
pub(super) fn stand_bounds(frame: Bounds<f32>) -> Bounds<f32> {
    Bounds {
        origin: frame.origin,
        size: size(
            frame.size.width,
            frame.size.height + POST_HEIGHT + FOOT_RY + FOOT_H,
        ),
    }
}

pub(super) fn rect_inside(r: &Bounds<f32>, min_x: f32, min_y: f32, max_x: f32, max_y: f32) -> bool {
    r.origin.x >= min_x
        && r.origin.y >= min_y
        && r.origin.x + r.size.width <= max_x
        && r.origin.y + r.size.height <= max_y
}

pub(super) fn inflated(r: &Bounds<f32>, pad: f32) -> Bounds<f32> {
    Bounds {
        origin: point(r.origin.x - pad, r.origin.y - pad),
        size: size(r.size.width + 2.0 * pad, r.size.height + 2.0 * pad),
    }
}

pub(super) fn point_in_bounds(p: Pt, r: Bounds<f32>) -> bool {
    p.x >= r.origin.x
        && p.x < r.origin.x + r.size.width
        && p.y >= r.origin.y
        && p.y < r.origin.y + r.size.height
}

/// Point on the edge of `frame` facing `target` for the screen-to-block leader.
pub(super) fn frame_edge_toward(frame: Bounds<f32>, target: Pt) -> Pt {
    let cx = frame.origin.x + frame.size.width / 2.0;
    let cy = frame.origin.y + frame.size.height / 2.0;
    let dx = target.x - cx;
    let dy = target.y - cy;
    let hw = frame.size.width / 2.0;
    let hh = frame.size.height / 2.0;
    if dx.abs() < 1e-3 && dy.abs() < 1e-3 {
        return point(cx, frame.origin.y + frame.size.height);
    }
    let tx = if dx.abs() > 1e-3 {
        hw / dx.abs()
    } else {
        f32::MAX
    };
    let ty = if dy.abs() > 1e-3 {
        hh / dy.abs()
    } else {
        f32::MAX
    };
    let k = tx.min(ty);
    point(cx + dx * k, cy + dy * k)
}

/// Borrowed or lazily-built hull slice so callers with precomputed hulls pay
/// zero allocation cost while standalone callers reuse `scene_bounded_hulls`.
pub(super) enum HullSlice<'a> {
    Borrowed(&'a [BoundedHull]),
    Owned(Vec<BoundedHull>),
}

impl HullSlice<'_> {
    #[inline]
    pub(super) fn as_slice(&self) -> &[BoundedHull] {
        match self {
            Self::Borrowed(s) => s,
            Self::Owned(v) => v.as_slice(),
        }
    }
}

/// Scene-wide obstacle data (block, bridge, and ground hulls, label/UI
/// forbidden rects, projected scene bounds/center, and the spatial acceleration
/// index). Reuses precomputed `block_hulls` / `bridge_hulls` from `parts_frame`
/// so both settled frames and 60fps orbit drag stay fast and 100% obstacle-aware.
pub(super) struct SceneObstacles<'a> {
    pub block_hulls: HullSlice<'a>,
    pub bridge_hulls: HullSlice<'a>,
    pub ground_hulls: Vec<BoundedHull>,
    pub orbit_repel_labels: Vec<Bounds<f32>>,
    pub scene_bounds: Bounds<f32>,
    pub scene_center: Pt,
    pub forbidden_rects: Vec<Bounds<f32>>,
    pub index: ScreenObstacleIndex,
}

impl<'a> SceneObstacles<'a> {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn build(
        scene: &PartsScene,
        view: &FrameView,
        room: (f32, f32),
        ops: &[DrawOp],
        hard_exclusions: &[Bounds<f32>],
        local_bounds: Option<&Bounds<f32>>,
        pre_block_hulls: Option<&'a [BoundedHull]>,
        pre_bridge_hulls: Option<&'a [BoundedHull]>,
        label_pad: f32,
        measure: &dyn Measure,
    ) -> Self {
        let (block_hulls, bridge_hulls) = match (pre_block_hulls, pre_bridge_hulls) {
            (Some(bh), Some(br)) => (HullSlice::Borrowed(bh), HullSlice::Borrowed(br)),
            (bh_opt, br_opt) => {
                let (blocks, bridges) = scene_bounded_hulls(scene, view);
                (
                    bh_opt.map_or(HullSlice::Owned(blocks), HullSlice::Borrowed),
                    br_opt.map_or(HullSlice::Owned(bridges), HullSlice::Borrowed),
                )
            }
        };

        let ground_hulls: Vec<BoundedHull> = scene
            .grounds
            .iter()
            .map(|g| BoundedHull::of(box_outline(view, &g.area)))
            .collect();

        // Compute projected union AABB of all 3D geometry and a C∞-smooth
        // projected 3D midpoint of the grounds for continuous orbit guiding.
        let mut lo_x = f32::MAX;
        let mut lo_y = f32::MAX;
        let mut hi_x = f32::MIN;
        let mut hi_y = f32::MIN;
        for h in block_hulls
            .as_slice()
            .iter()
            .chain(bridge_hulls.as_slice().iter())
            .chain(ground_hulls.iter())
        {
            if h.hull.len() >= 3 {
                lo_x = lo_x.min(h.bounds.origin.x);
                lo_y = lo_y.min(h.bounds.origin.y);
                hi_x = hi_x.max(h.bounds.origin.x + h.bounds.size.width);
                hi_y = hi_y.max(h.bounds.origin.y + h.bounds.size.height);
            }
        }
        let scene_bounds = if lo_x < hi_x && lo_y < hi_y {
            Bounds {
                origin: point(lo_x, lo_y),
                size: size(hi_x - lo_x, hi_y - lo_y),
            }
        } else {
            bounds_of(&[point(0.0, 0.0), point(room.0, room.1)])
        };

        let scene_center = if !scene.grounds.is_empty() {
            let (mut gx0, mut gy0, mut gz0) = (f32::MAX, f32::MAX, f32::MAX);
            let (mut gx1, mut gy1, mut gz1) = (f32::MIN, f32::MIN, f32::MIN);
            for g in &scene.grounds {
                let a = g.area;
                gx0 = gx0.min(a.x);
                gy0 = gy0.min(a.y);
                gz0 = gz0.min(a.z);
                gx1 = gx1.max(a.x + a.width);
                gy1 = gy1.max(a.y + a.height);
                gz1 = gz1.max(a.z + a.depth);
            }
            view.at((gx0 + gx1) * 0.5, (gy0 + gy1) * 0.5, (gz0 + gz1) * 0.5)
        } else {
            point(
                scene_bounds.origin.x + scene_bounds.size.width * 0.5,
                scene_bounds.origin.y + scene_bounds.size.height * 0.5,
            )
        };

        let mut forbidden_rects = hard_exclusions.to_vec();
        if let Some(lb) = local_bounds {
            forbidden_rects.push(inflated(lb, 10.0));
        }
        let mut orbit_repel_labels = Vec::new();
        for op in ops {
            let keep = match op.what() {
                Thing::Note(_) => matches!(
                    op,
                    DrawOp::Text { .. } | DrawOp::StyledLine { .. } | DrawOp::Rect { .. }
                ),
                Thing::BlockName(_)
                | Thing::FileName(_)
                | Thing::GroundName(_)
                | Thing::FeatureName(_)
                | Thing::Tag(_)
                | Thing::Sign(_)
                | Thing::NoteBacking(_)
                | Thing::Mark
                | Thing::LeftOut
                | Thing::Gone
                | Thing::Stub(_)
                | Thing::Flag(_)
                | Thing::WalkWarningPill
                | Thing::WalkExplain => true,
                _ => false,
            };
            if keep {
                if let Some(b) = op_bounds(op, measure) {
                    if matches!(op.what(), Thing::GroundName(_) | Thing::FileName(_)) {
                        orbit_repel_labels.push(b);
                    }
                    forbidden_rects.push(inflated(&b, label_pad));
                }
            }
        }

        let index = ScreenObstacleIndex::new(
            room,
            block_hulls.as_slice(),
            bridge_hulls.as_slice(),
            &forbidden_rects,
        );
        Self {
            block_hulls,
            bridge_hulls,
            ground_hulls,
            orbit_repel_labels,
            scene_bounds,
            scene_center,
            forbidden_rects,
            index,
        }
    }

    #[inline]
    pub(super) fn definitely_blocked(&self, r: &Bounds<f32>) -> bool {
        self.index.definitely_blocked(r)
    }

    #[inline]
    pub(super) fn is_clear(&self, stand: &Bounds<f32>, padded_stand: &Bounds<f32>) -> bool {
        self.index.is_clear(
            stand,
            padded_stand,
            self.block_hulls.as_slice(),
            self.bridge_hulls.as_slice(),
            &self.forbidden_rects,
        )
    }

    /// Exact Euclidean penetration depth (in pixels) of `stand` into convex
    /// polygon `hull` via Separating Axis Theorem (0.0 outside, strictly
    /// C⁰-continuous across diagonal edges).
    fn rect_hull_penetration(stand: &Bounds<f32>, hull: &[Pt], hull_bounds: &Bounds<f32>) -> f32 {
        if hull.len() < 3 {
            return 0.0;
        }
        let rx0 = stand.origin.x;
        let rx1 = rx0 + stand.size.width;
        let ry0 = stand.origin.y;
        let ry1 = ry0 + stand.size.height;
        let ox0 = hull_bounds.origin.x;
        let ox1 = ox0 + hull_bounds.size.width;
        let oy0 = hull_bounds.origin.y;
        let oy1 = oy0 + hull_bounds.size.height;
        let pen_x = (rx1.min(ox1) - rx0.max(ox0)).max(0.0);
        let pen_y = (ry1.min(oy1) - ry0.max(oy0)).max(0.0);
        if pen_x <= 0.01 || pen_y <= 0.01 {
            return 0.0;
        }
        let mut min_pen = pen_x.min(pen_y);
        let n = hull.len();
        for k in 0..n {
            let p = hull[k];
            let q = hull[(k + 1) % n];
            let ax = q.y - p.y;
            let ay = p.x - q.x;
            let len = ax.hypot(ay);
            if len < 1e-4 {
                continue;
            }
            let (nx, ny) = (ax / len, ay / len);
            let (a0, a1) = {
                let (x0, x1) = if nx >= 0.0 {
                    (rx0 * nx, rx1 * nx)
                } else {
                    (rx1 * nx, rx0 * nx)
                };
                let (y0, y1) = if ny >= 0.0 {
                    (ry0 * ny, ry1 * ny)
                } else {
                    (ry1 * ny, ry0 * ny)
                };
                (x0 + y0, x1 + y1)
            };
            let mut b0 = f32::MAX;
            let mut b1 = f32::MIN;
            for pt in hull {
                let v = pt.x * nx + pt.y * ny;
                if v < b0 {
                    b0 = v;
                }
                if v > b1 {
                    b1 = v;
                }
            }
            let overlap = a1.min(b1) - a0.max(b0);
            if overlap <= 0.01 {
                return 0.0;
            }
            if overlap < min_pen {
                min_pen = overlap;
            }
        }
        min_pen
    }

    /// Smooth non-negative penalty proportional to how deeply `stand` (plus a
    /// soft outer label cushion) overlaps any projected 3D ground slab (0.0
    /// outside, rising continuously with exact Euclidean penetration depth at
    /// slope > 1.0 so orbiting cards smoothly glide outside ground rims and
    /// their outer ground labels without any step-function jump).
    #[inline]
    pub(super) fn ground_overlap_penalty(&self, stand: &Bounds<f32>) -> f32 {
        // Cushion (~112px horizontal, ~38px vertical) matches outer ground-label
        // dimensions so orbiting cards glide cleanly outside the ground-label
        // ring, plus a smooth 28px proximity cushion around GroundName/FileName
        // labels so cards proactively steer clear before an orbiting label hits.
        let cushioned = Bounds {
            origin: point(stand.origin.x - 112.0, stand.origin.y - 38.0),
            size: size(stand.size.width + 224.0, stand.size.height + 76.0),
        };
        let mut depth = 0.0_f32;
        for g in &self.ground_hulls {
            depth += Self::rect_hull_penetration(&cushioned, &g.hull, &g.bounds);
        }
        let mut label_pen = 0.0_f32;
        let rx0 = stand.origin.x - 28.0;
        let rx1 = stand.origin.x + stand.size.width + 28.0;
        let ry0 = stand.origin.y - 28.0;
        let ry1 = stand.origin.y + stand.size.height + 28.0;
        let card_cx = stand.origin.x + stand.size.width * 0.5;
        let on_right = card_cx >= self.scene_center.x;
        for lbl in &self.orbit_repel_labels {
            let ox = (rx1.min(lbl.origin.x + lbl.size.width) - rx0.max(lbl.origin.x)).max(0.0);
            let oy = (ry1.min(lbl.origin.y + lbl.size.height) - ry0.max(lbl.origin.y)).max(0.0);
            if ox > 0.0 && oy > 0.0 {
                // Steer outward away from `scene_center.x` into open outer sky
                // instead of inward into the rotating scene peak.
                let outward = if on_right {
                    (lbl.origin.x + lbl.size.width + 28.0 - stand.origin.x).max(0.0)
                } else {
                    (stand.origin.x + stand.size.width - (lbl.origin.x - 28.0)).max(0.0)
                };
                let v_share = (oy / 28.0).clamp(0.0, 1.0);
                label_pen += ox.min(oy) + outward * v_share * 0.85;
            }
        }
        depth * 2.2 + label_pen * 3.0
    }

    /// True when `stand` clears every block hull (with padding), bridge hull,
    /// label/UI forbidden rect, AND every 3D ground slab hull (clean outer sky).
    #[inline]
    pub(super) fn is_outer_sky(&self, stand: &Bounds<f32>, padded_stand: &Bounds<f32>) -> bool {
        self.is_clear(stand, padded_stand) && !self.ground_hulls.iter().any(|g| g.meets_rect(stand))
    }

    /// True when a compact pin clears all block hulls (when `check_blocks`) and
    /// all bridge hulls with a small breathing margin.
    #[inline]
    pub(super) fn pin_clears_hulls(&self, pin: &Bounds<f32>, check_blocks: bool) -> bool {
        let padded = inflated(pin, 2.0);
        if self
            .bridge_hulls
            .as_slice()
            .iter()
            .any(|h| h.meets_rect(&padded))
        {
            return false;
        }
        if check_blocks
            && self
                .block_hulls
                .as_slice()
                .iter()
                .any(|h| h.meets_rect(&padded))
        {
            return false;
        }
        true
    }

    #[inline]
    pub(super) fn crossed_blocks_length(&self, from: Pt, to: Pt) -> f32 {
        self.index
            .crossed_blocks_length(from, to, self.block_hulls.as_slice())
    }

    #[inline]
    pub(super) fn add_blocked_rect(&mut self, r: &Bounds<f32>) {
        self.index.add_blocked_rect(r);
    }
}

/// Spatial acceleration structure for settled visual placement:
/// 1. A 64px coarse cell grid indexing `block_hulls`, `bridge_hulls`, and `forbidden_rects`
///    so `is_clear` tests only overlapping nearby obstacles.
/// 2. A conservative 8px interior-blocked 2D prefix-sum grid so any candidate
///    overlapping the interior of a `forbidden_rect` or placed `taken_stand`
///    is rejected in O(1) (4 array lookups) with zero false negatives.
pub(super) struct ScreenObstacleIndex {
    grid_w: usize,
    grid_h: usize,
    block_cells: Vec<Vec<u32>>,
    bridge_cells: Vec<Vec<u32>>,
    forbidden_cells: Vec<Vec<u32>>,
    // 8px conservative interior-blocked occupancy + prefix sum.
    occ_w: usize,
    occ_h: usize,
    occ: Vec<u8>,
    prefix: Vec<u32>,
    // Deduplication stamp array for spatial segment-crossing queries.
    seen_block: RefCell<(u32, Vec<u32>)>,
}

impl ScreenObstacleIndex {
    const CELL: f32 = 64.0;
    const OCC_CELL: f32 = 8.0;

    #[inline]
    fn cell_range_for(
        r: &Bounds<f32>,
        grid_w: usize,
        grid_h: usize,
    ) -> (usize, usize, usize, usize) {
        let x0 =
            ((r.origin.x / Self::CELL).floor() as isize).clamp(0, grid_w as isize - 1) as usize;
        let x1 = (((r.origin.x + r.size.width) / Self::CELL).floor() as isize)
            .clamp(0, grid_w as isize - 1) as usize;
        let y0 =
            ((r.origin.y / Self::CELL).floor() as isize).clamp(0, grid_h as isize - 1) as usize;
        let y1 = (((r.origin.y + r.size.height) / Self::CELL).floor() as isize)
            .clamp(0, grid_h as isize - 1) as usize;
        (x0, x1, y0, y1)
    }

    pub(super) fn new(
        room: (f32, f32),
        block_hulls: &[BoundedHull],
        bridge_hulls: &[BoundedHull],
        forbidden_rects: &[Bounds<f32>],
    ) -> Self {
        let grid_w = ((room.0 / Self::CELL).ceil() as usize).clamp(1, 128);
        let grid_h = ((room.1 / Self::CELL).ceil() as usize).clamp(1, 128);
        let total = grid_w * grid_h;
        let mut block_cells = vec![Vec::new(); total];
        let mut bridge_cells = vec![Vec::new(); total];
        let mut forbidden_cells = vec![Vec::new(); total];

        let insert = |cells: &mut [Vec<u32>], bounds: &Bounds<f32>, idx: u32| {
            let (x0, x1, y0, y1) = Self::cell_range_for(bounds, grid_w, grid_h);
            for cy in y0..=y1 {
                let row = cy * grid_w;
                for cx in x0..=x1 {
                    cells[row + cx].push(idx);
                }
            }
        };

        for (i, h) in block_hulls.iter().enumerate() {
            insert(&mut block_cells, &h.bounds, i as u32);
        }
        for (i, h) in bridge_hulls.iter().enumerate() {
            insert(&mut bridge_cells, &h.bounds, i as u32);
        }
        for (i, r) in forbidden_rects.iter().enumerate() {
            insert(&mut forbidden_cells, r, i as u32);
        }

        let occ_w = ((room.0 / Self::OCC_CELL).ceil() as usize).clamp(1, 512);
        let occ_h = ((room.1 / Self::OCC_CELL).ceil() as usize).clamp(1, 512);
        let mut this = Self {
            grid_w,
            grid_h,
            block_cells,
            bridge_cells,
            forbidden_cells,
            occ_w,
            occ_h,
            occ: vec![0u8; occ_w * occ_h],
            prefix: vec![0u32; (occ_w + 1) * (occ_h + 1)],
            seen_block: RefCell::new((0, vec![0u32; block_hulls.len()])),
        };
        for r in forbidden_rects {
            this.mark_interior_rect(r);
        }
        this.rebuild_prefix();
        this
    }

    /// Strict-interior occupancy cell range `(x0, x1, y0, y1)` where every cell
    /// `[cx*8, (cx+1)*8] x [cy*8, (cy+1)*8]` lies completely inside `r`.
    #[inline]
    fn occ_range(&self, r: &Bounds<f32>) -> Option<(usize, usize, usize, usize)> {
        let x0 = (r.origin.x / Self::OCC_CELL).ceil().max(0.0) as usize;
        let x1 = (((r.origin.x + r.size.width) / Self::OCC_CELL)
            .floor()
            .max(0.0) as usize)
            .min(self.occ_w);
        let y0 = (r.origin.y / Self::OCC_CELL).ceil().max(0.0) as usize;
        let y1 = (((r.origin.y + r.size.height) / Self::OCC_CELL)
            .floor()
            .max(0.0) as usize)
            .min(self.occ_h);
        (x0 < x1 && y0 < y1).then_some((x0, x1, y0, y1))
    }

    fn mark_interior_rect(&mut self, r: &Bounds<f32>) {
        let Some((x0, x1, y0, y1)) = self.occ_range(r) else {
            return;
        };
        for cy in y0..y1 {
            let row = cy * self.occ_w;
            for cx in x0..x1 {
                self.occ[row + cx] = 1;
            }
        }
    }

    fn rebuild_prefix(&mut self) {
        let stride = self.occ_w + 1;
        for v in &mut self.prefix[..stride] {
            *v = 0;
        }
        for y in 0..self.occ_h {
            let mut row_sum = 0u32;
            let occ_row = y * self.occ_w;
            let prev_row = y * stride;
            let cur_row = (y + 1) * stride;
            self.prefix[cur_row] = 0;
            for x in 0..self.occ_w {
                row_sum += self.occ[occ_row + x] as u32;
                self.prefix[cur_row + x + 1] = self.prefix[prev_row + x + 1] + row_sum;
            }
        }
    }

    pub(super) fn add_blocked_rect(&mut self, r: &Bounds<f32>) {
        self.mark_interior_rect(r);
        self.rebuild_prefix();
    }

    #[inline]
    pub(super) fn definitely_blocked(&self, r: &Bounds<f32>) -> bool {
        let Some((x0, x1, y0, y1)) = self.occ_range(r) else {
            return false;
        };
        let stride = self.occ_w + 1;
        let count = self.prefix[y1 * stride + x1] + self.prefix[y0 * stride + x0]
            - self.prefix[y0 * stride + x1]
            - self.prefix[y1 * stride + x0];
        count > 0
    }

    #[inline]
    fn cell_range(&self, r: &Bounds<f32>) -> (usize, usize, usize, usize) {
        Self::cell_range_for(r, self.grid_w, self.grid_h)
    }

    pub(super) fn is_clear(
        &self,
        stand: &Bounds<f32>,
        padded_stand: &Bounds<f32>,
        block_hulls: &[BoundedHull],
        bridge_hulls: &[BoundedHull],
        forbidden_rects: &[Bounds<f32>],
    ) -> bool {
        let (fx0, fx1, fy0, fy1) = self.cell_range(stand);
        for cy in fy0..=fy1 {
            let row = cy * self.grid_w;
            for cx in fx0..=fx1 {
                for &idx in &self.forbidden_cells[row + cx] {
                    if overlaps(stand, &forbidden_rects[idx as usize], 0.0) {
                        return false;
                    }
                }
            }
        }
        let (bx0, bx1, by0, by1) = self.cell_range(padded_stand);
        for cy in by0..=by1 {
            let row = cy * self.grid_w;
            for cx in bx0..=bx1 {
                for &idx in &self.block_cells[row + cx] {
                    if block_hulls[idx as usize].meets_rect(padded_stand) {
                        return false;
                    }
                }
            }
        }
        if !bridge_hulls.is_empty() {
            for cy in fy0..=fy1 {
                let row = cy * self.grid_w;
                for cx in fx0..=fx1 {
                    for &idx in &self.bridge_cells[row + cx] {
                        if bridge_hulls[idx as usize].meets_rect(stand) {
                            return false;
                        }
                    }
                }
            }
        }
        true
    }

    /// Computes total length of `from..to` passing through `block_hulls` by
    /// visiting only the 64px cells intersecting the segment's AABB.
    pub(super) fn crossed_blocks_length(
        &self,
        from: Pt,
        to: Pt,
        block_hulls: &[BoundedHull],
    ) -> f32 {
        if block_hulls.is_empty() {
            return 0.0;
        }
        let seg_bounds = Bounds {
            origin: point(from.x.min(to.x), from.y.min(to.y)),
            size: size((from.x - to.x).abs(), (from.y - to.y).abs()),
        };
        let (x0, x1, y0, y1) = self.cell_range(&seg_bounds);
        let mut seen = self.seen_block.borrow_mut();
        seen.0 = seen.0.wrapping_add(1);
        if seen.0 == 0 {
            seen.1.fill(0);
            seen.0 = 1;
        }
        let stamp = seen.0;
        let marks = &mut seen.1;
        let mut total = 0.0f32;
        for cy in y0..=y1 {
            let row = cy * self.grid_w;
            for cx in x0..=x1 {
                for &idx in &self.block_cells[row + cx] {
                    let i = idx as usize;
                    if marks[i] == stamp {
                        continue;
                    }
                    marks[i] = stamp;
                    total += block_hulls[i].length_inside(from, to);
                }
            }
        }
        total
    }
}

/// Local offset search around `pref`, clamping every candidate into
/// `[x_bounds.0..x_bounds.1] x [y_bounds.0..y_bounds.1]` and picking the lowest
/// `cost(cx, cy)` spot satisfying `is_clear`. Shared across orbit-drag placement,
/// dense-card fallback, and compact pin placement.
#[allow(clippy::too_many_arguments)]
pub(super) fn search_local_offsets(
    pref: (f32, f32),
    dims: (f32, f32),
    x_bounds: (f32, f32),
    y_bounds: (f32, f32),
    dx_steps: &[f32],
    dy_steps: &[f32],
    extra: &[(f32, f32)],
    stop_after_first_row: bool,
    is_clear: impl Fn(Bounds<f32>) -> bool,
    cost: impl Fn(f32, f32) -> f32,
) -> Option<Bounds<f32>> {
    let mut best: Option<(f32, Bounds<f32>)> = None;
    let try_pos = |best: &mut Option<(f32, Bounds<f32>)>, x: f32, y: f32| {
        let cx = x.clamp(x_bounds.0, x_bounds.1);
        let cy = y.clamp(y_bounds.0, y_bounds.1);
        let cand = Bounds {
            origin: point(cx, cy),
            size: size(dims.0, dims.1),
        };
        if !is_clear(cand) {
            return;
        }
        let c = cost(cx, cy);
        if best.is_none_or(|(b, _)| c < b) {
            *best = Some((c, cand));
        }
    };

    for &dy in dy_steps {
        for &dx in dx_steps {
            try_pos(&mut best, pref.0 + dx, pref.1 + dy);
        }
        if stop_after_first_row && best.is_some() {
            break;
        }
    }
    for &(ex, ey) in extra {
        try_pos(&mut best, ex, ey);
    }
    best.map(|(_, b)| b)
}

/// Grid search for the best overlap-free frame position within the allowed
/// rectangle `[x_range.0..x_range.1] x [y_range.0..y_range.1]`.
/// Uses exact branch-and-bound pruning (`lower_bound(x, y) >= best_s`) so once
/// a valid spot near `preferred` is found, distant grid cells are skipped in O(1).
#[allow(clippy::too_many_arguments)]
pub(super) fn search_frame_place(
    fw: f32,
    fh: f32,
    x_range: (f32, f32),
    y_range: (f32, f32),
    preferred: (f32, f32),
    lower_bound: impl Fn(f32, f32) -> f32,
    is_clear: impl Fn(Bounds<f32>) -> bool,
    score: impl Fn(Bounds<f32>, f32) -> f32,
) -> Option<Bounds<f32>> {
    let max_x = x_range.1 - fw;
    let max_y = y_range.1;
    if max_x < x_range.0 || max_y < y_range.0 {
        return None;
    }
    let mut best: Option<(f32, Bounds<f32>)> = None;
    let mut consider = |x: f32, y: f32| {
        let lb = lower_bound(x, y);
        if best.is_some_and(|(best_s, _)| lb >= best_s) {
            return;
        }
        let candidate = Bounds {
            origin: point(x, y),
            size: size(fw, fh),
        };
        if !is_clear(candidate) {
            return;
        }
        let s = score(candidate, lb);
        if best.is_none_or(|(best_s, _)| s < best_s) {
            best = Some((s, candidate));
        }
    };

    // Try the exact preferred point and a tight local neighborhood first so
    // branch-and-bound immediately gets a strong upper bound when sky is open.
    let px = preferred.0.clamp(x_range.0, max_x);
    let py = preferred.1.clamp(y_range.0, max_y);
    consider(px, py);
    for dy in [0.0_f32, -10.0, 10.0, -22.0, 22.0, -36.0, 36.0] {
        let y = (py + dy).clamp(y_range.0, max_y);
        for dx in [0.0_f32, -12.0, 12.0, -24.0, 24.0, -40.0, 40.0, -60.0, 60.0] {
            consider((px + dx).clamp(x_range.0, max_x), y);
        }
    }

    // Scan from the bottom of y_range upward (closest above block first) across
    // x_range so we never miss an available sky pocket.
    let step_x = 12.0;
    let step_y = 10.0;
    let mut y = max_y;
    loop {
        let mut x = x_range.0;
        loop {
            consider(x, y);
            if x >= max_x {
                break;
            }
            x = (x + step_x).min(max_x);
        }
        if y <= y_range.0 {
            break;
        }
        y = (y - step_y).max(y_range.0);
    }

    best.map(|(_, b)| b)
}

/// Finds a strictly adjacent, collision-free place for a visual card's caption
/// callout right beside `frame` (within `max_dist` pixels, never teleporting
/// across the viewport or slicing across 3D blocks or other stands).
pub(super) fn find_adjacent_callout_place(
    frame: Bounds<f32>,
    callout_size: (f32, f32),
    max_dist: f32,
    is_clear: &impl Fn(Bounds<f32>) -> bool,
    crossed_blocks_len: &impl Fn(Pt, Pt) -> f32,
    taken_stands: &[Bounds<f32>],
) -> Option<(Bounds<f32>, bool)> {
    let (cw, ch) = callout_size;
    let frame_mid_y = frame.origin.y + frame.size.height / 2.0;

    let mut best: Option<(f32, Bounds<f32>, bool)> = None;
    let consider = |best: &mut Option<(f32, Bounds<f32>, bool)>, x: f32, y: f32, on_left: bool| {
        let from = if on_left {
            point(frame.origin.x, frame_mid_y)
        } else {
            point(frame.origin.x + frame.size.width, frame_mid_y)
        };
        let to = if on_left {
            point(x + cw + TEXT_GAP, y + NOTE_HEIGHT / 2.0)
        } else {
            point(x - TEXT_GAP, y + NOTE_HEIGHT / 2.0)
        };
        let dist = (to.x - from.x).hypot(to.y - from.y);
        if dist > max_dist {
            return;
        }
        if best.is_some_and(|(best_cost, _, _)| dist >= best_cost) {
            return;
        }
        let bounds = Bounds {
            origin: point(x, y),
            size: size(cw, ch),
        };
        if !is_clear(bounds) {
            return;
        }
        let crossed_blocks = crossed_blocks_len(from, to);
        if crossed_blocks > 24.0 {
            return;
        }
        let crossed_screens: f32 = taken_stands
            .iter()
            .filter(|s| !overlaps(s, &frame, 0.0))
            .map(|s| rect_length_inside(s, from, to))
            .sum();
        if crossed_screens > 0.5 {
            return;
        }
        let cost = dist + crossed_blocks * 4.0;
        if best.is_none_or(|(best_cost, _, _)| cost < best_cost) {
            *best = Some((cost, bounds, on_left));
        }
    };

    for gap in [18.0_f32, 28.0, 42.0, 60.0, 82.0, 108.0, 134.0] {
        for dy in [
            0.0_f32, -16.0, 16.0, -32.0, 32.0, -48.0, 48.0, -64.0, 64.0, -84.0, 84.0, -104.0, 104.0,
        ] {
            let y = frame.origin.y + dy;
            consider(&mut best, frame.origin.x + frame.size.width + gap, y, false);
            consider(&mut best, frame.origin.x - gap - cw, y, true);
        }
    }

    best.map(|(_, bounds, on_left)| (bounds, on_left))
}

/// Finds a clear place for a screenshot's callout beside its frame.
pub(super) fn find_callout_place(
    frame: Bounds<f32>,
    callout_size: (f32, f32),
    limits: (f32, f32, f32, f32),
    is_clear: &impl Fn(Bounds<f32>) -> bool,
    crossed_blocks_len: &impl Fn(Pt, Pt) -> f32,
    taken_stands: &[Bounds<f32>],
) -> Option<(Bounds<f32>, bool)> {
    let (cw, ch) = callout_size;
    let (min_x, top_limit, max_x, bottom_limit) = limits;
    let frame_mid_y = frame.origin.y + frame.size.height / 2.0;

    let mut best: Option<(f32, Bounds<f32>, bool)> = None;
    let consider = |best: &mut Option<(f32, Bounds<f32>, bool)>, x: f32, y: f32, on_left: bool| {
        let from = if on_left {
            point(frame.origin.x, frame_mid_y)
        } else {
            point(frame.origin.x + frame.size.width, frame_mid_y)
        };
        let to = if on_left {
            point(x + cw + TEXT_GAP, y + NOTE_HEIGHT / 2.0)
        } else {
            point(x - TEXT_GAP, y + NOTE_HEIGHT / 2.0)
        };
        let dist = (to.x - from.x).hypot(to.y - from.y);
        if best.is_some_and(|(best_cost, _, _)| dist >= best_cost) {
            return;
        }
        let bounds = Bounds {
            origin: point(x, y),
            size: size(cw, ch),
        };
        if !is_clear(bounds) {
            return;
        }
        let crossed_blocks = crossed_blocks_len(from, to);
        let crossed_screens: f32 = taken_stands
            .iter()
            .filter(|s| {
                (s.origin.x - frame.origin.x).abs() > 1.0
                    || (s.origin.y - frame.origin.y).abs() > 1.0
            })
            .map(|s| rect_length_inside(s, from, to))
            .sum();
        let cost = dist + crossed_blocks * 4.0 + crossed_screens * 8.0;
        if best.is_none_or(|(best_cost, _, _)| cost < best_cost) {
            *best = Some((cost, bounds, on_left));
        }
    };

    // Prefer right or left directly beside the frame at modest gaps.
    for gap in [22.0_f32, 42.0, 68.0, 100.0, 140.0, 190.0] {
        for dy in [
            0.0_f32, -16.0, 16.0, -32.0, 32.0, -52.0, 52.0, -76.0, 76.0, -104.0, 104.0,
        ] {
            let y = frame.origin.y + dy;
            consider(&mut best, frame.origin.x + frame.size.width + gap, y, false);
            consider(&mut best, frame.origin.x - gap - cw, y, true);
        }
    }

    if let Some((_, bounds, on_left)) = best {
        return Some((bounds, on_left));
    }

    // Fallback: scan the full canvas for any clear spot.
    let frame_cx = frame.origin.x + frame.size.width / 2.0;
    let mut y = top_limit;
    while y + ch <= bottom_limit {
        let mut x = min_x;
        while x + cw <= max_x {
            let on_left = x + cw / 2.0 < frame_cx;
            consider(&mut best, x, y, on_left);
            x += 28.0;
        }
        y += 20.0;
    }

    best.map(|(_, bounds, on_left)| (bounds, on_left))
}
