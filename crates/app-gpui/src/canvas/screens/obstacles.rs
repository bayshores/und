//! Spatial obstacle indexing, geometry helpers, and placement search primitives
//! shared by visual cards, compact pins, callouts, and pending-screen prompts.

use std::cell::RefCell;

use gpui::{point, size, Bounds};
use und_core::layout_parts::{BlockRef, PartsScene};

use crate::canvas::draw::note::TEXT_GAP;
use crate::canvas::draw::shape::Pt;
use crate::canvas::parts_frame::{
    note_dot, op_bounds, overlaps, DrawOp, FrameView, Measure, Thing,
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

/// Collects screen-space bounds of rendered major scene labels (`GroundName`,
/// `FileName`, `FeatureName`, and bridge `Tag`s) so orbiting expanded cards
/// never cover readable labels without jumping around tiny roof block names.
pub(super) fn collect_major_label_exclusions(
    ops: &[DrawOp],
    measure: &dyn Measure,
) -> Vec<Bounds<f32>> {
    let mut labels = Vec::new();
    for op in ops {
        if matches!(
            op.what(),
            Thing::GroundName(_) | Thing::FileName(_) | Thing::FeatureName(_) | Thing::Tag(_)
        ) {
            if let Some(b) = op_bounds(op, measure) {
                labels.push(inflated(&b, 4.0));
            }
        }
    }
    labels
}

/// Collects screen-space bounds of every rendered ground, file, block,
/// feature, bridge-tag, and callout-note label so neither expanded visual cards
/// nor compact visual pins ever cover text at rest or during 3D orbit.
pub(super) fn collect_label_exclusions(ops: &[DrawOp], measure: &dyn Measure) -> Vec<Bounds<f32>> {
    let mut labels = Vec::new();
    for op in ops {
        let is_label = matches!(
            op.what(),
            Thing::GroundName(_)
                | Thing::FileName(_)
                | Thing::BlockName(_)
                | Thing::FeatureName(_)
                | Thing::Tag(_)
                | Thing::Sign(_)
                | Thing::Note(_)
                | Thing::Stub(_)
                | Thing::Flag(_)
                | Thing::WalkWarningPill
                | Thing::WalkExplain
        );
        if is_label {
            if let Some(b) = op_bounds(op, measure) {
                labels.push(inflated(&b, 4.0));
            }
        }
    }
    labels
}

pub(super) fn compute_limits(
    room: (f32, f32),
    line_bounds: Bounds<f32>,
    row_bounds: Bounds<f32>,
    story_exclusion: Option<Bounds<f32>>,
) -> ViewportLimits {
    let top = if line_bounds.size.height > 0.0 {
        (line_bounds.origin.y + line_bounds.size.height + 12.0).max(SCREEN_EDGE)
    } else {
        SCREEN_EDGE
    };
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

/// Settled-mode obstacle data (hulls, label/UI forbidden rects, and the spatial
/// acceleration index). Constructed ONLY when `!orbiting` so 60fps orbit drag
/// pays zero hull, `op_bounds`, or prefix-sum allocation cost.
pub(super) struct SettledObstacles<'a> {
    pub block_hulls: HullSlice<'a>,
    pub bridge_hulls: HullSlice<'a>,
    pub forbidden_rects: Vec<Bounds<f32>>,
    pub index: ScreenObstacleIndex,
}

impl<'a> SettledObstacles<'a> {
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

        let mut forbidden_rects = hard_exclusions.to_vec();
        if let Some(lb) = local_bounds {
            forbidden_rects.push(inflated(lb, 10.0));
        }
        for op in ops {
            let keep = matches!(
                op.what(),
                Thing::BlockName(_)
                    | Thing::FileName(_)
                    | Thing::GroundName(_)
                    | Thing::FeatureName(_)
                    | Thing::Tag(_)
                    | Thing::Sign(_)
                    | Thing::Note(_)
                    | Thing::Mark
                    | Thing::LeftOut
                    | Thing::Gone
                    | Thing::Stub(_)
                    | Thing::Flag(_)
                    | Thing::WalkWarningPill
                    | Thing::WalkExplain
            );
            if keep {
                if let Some(b) = op_bounds(op, measure) {
                    forbidden_rects.push(inflated(&b, NAME_PAD));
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
    for dy in [0.0_f32, -14.0, 14.0, -28.0, 28.0, -42.0] {
        let y = (py + dy).clamp(y_range.0, max_y);
        for dx in [0.0_f32, -20.0, 20.0, -40.0, 40.0, -60.0, 60.0] {
            consider((px + dx).clamp(x_range.0, max_x), y);
        }
    }

    // Scan from the bottom of y_range upward (closest above block first) across
    // x_range so we never miss an available sky pocket.
    let step_x = 20.0;
    let step_y = 14.0;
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
