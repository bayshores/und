//! Callout note placement, obstacle scoring, and tray leader-line clearance
//! for the 3D parts canvas.

use gpui::{point, size, Bounds, FontWeight};
use und_core::layout_parts::{PartsItem, PartsScene};

use crate::canvas::draw::note::TEXT_GAP;
use crate::canvas::draw::shape::{ring_contains, Pt};
use crate::canvas::parts_features as features;
use crate::canvas::parts_frame::{
    FrameView, Measure, NoteKind, PartsWords, EDGE, FILE_NAME_SIZE, NOTE_HEIGHT, NOTE_PAD,
    NOTE_WIDTH, PART_NAME_CLEAR, WARNING_WIDTH,
};
use crate::canvas::parts_geom::{
    box_outline, covered_area, hull_of, in_hull, length_inside, length_inside_with_center,
    overlaps, segments_cross, BoundedHull,
};
use crate::canvas::parts_labels::{file_name_place, TagPlace};
use crate::canvas::parts_looks as looks;

/// What a note's place pays when the line from its dot runs across a block, a
/// bridge, a tag or a name: more than any other place costs.
const LINE_BLOCKED: f32 = 1.0e6;
/// Between a building's right side and a gold note of board B6 beside it.
pub(crate) const NOTE_ROOM_GAP: f32 = 60.0;
/// What a note's line pays for crossing the line of another note.
const LINE_CROSSING: f32 = 400.0;
/// How far apart, side to side, the notes of board B6 keep.
pub(crate) const NOTES_APART: f32 = 60.0;
/// At most this many features of board B6 get a gold note; the others keep the
/// gold edge alone, so the notes do not crowd the picture.
pub(crate) const CHANGED_NOTES: usize = 3;
/// How far a block's leader to the tray keeps from a name it passes.
pub(crate) const LEADER_CLEAR: f32 = 6.0;
/// Minimum clearance between a strict hint note (`NoteKind::Bridge`) and any
/// rendered ground, file, block, feature, bridge-tag, sign, or flag label.
pub(crate) const BRIDGE_NOTE_LABEL_CLEAR: f32 = 6.0;
/// Minimum clearance between a strict hint note and any 3D block or bridge hull.
pub(crate) const BRIDGE_NOTE_HULL_CLEAR: f32 = 4.0;
/// Maximum leader length for a strict hint note so it stays visually anchored
/// near its bridge instead of teleporting across the viewport.
pub(crate) const BRIDGE_NOTE_MAX_LEADER: f32 = 380.0;

/// A shape of the picture on screen that a note's sentence should not cover: a
/// block or a bridge with its tag (`hard`), or a ground.
pub(crate) struct Busy {
    pub shape: BoundedHull,
    pub hard: bool,
    /// What a note's line pays for each pixel it runs across this shape.
    pub line_cost: f32,
    /// A note's line never runs across it: a block, a bridge or a tag.
    pub no_line: bool,
}

impl Busy {
    pub(crate) fn new(shape: BoundedHull, hard: bool, line_cost: f32, no_line: bool) -> Self {
        Self {
            shape,
            hard,
            line_cost,
            no_line,
        }
    }

    pub(crate) fn from_rect(
        bounds: Bounds<f32>,
        hard: bool,
        line_cost: f32,
        no_line: bool,
    ) -> Self {
        let (o, z) = (bounds.origin, bounds.size);
        let hull = vec![
            o,
            point(o.x + z.width, o.y),
            point(o.x + z.width, o.y + z.height),
            point(o.x, o.y + z.height),
        ];
        Self {
            shape: BoundedHull {
                bounds,
                hull,
                center: point(o.x + z.width * 0.5, o.y + z.height * 0.5),
            },
            hard,
            line_cost,
            no_line,
        }
    }
}

/// Which side of its line a note's sentence is on, and where the line ends at
/// rest, from the dot, in pixels. From board A1.
pub(crate) fn note_offset(kind: NoteKind) -> (bool, Pt, f32) {
    match kind {
        NoteKind::Start => (true, point(-110.0, -31.0), NOTE_WIDTH),
        NoteKind::Bridge => (false, point(105.0, -93.0), NOTE_WIDTH),
        NoteKind::Warning => (true, point(-92.0, 183.0), WARNING_WIDTH),
        NoteKind::Match(n) if n % 2 == 0 => (true, point(-110.0, -60.0), WARNING_WIDTH),
        NoteKind::Match(_) => (false, point(105.0, -60.0), WARNING_WIDTH),
        NoteKind::Said(_) => (true, point(-92.0, 183.0), WARNING_WIDTH),
        NoteKind::Reading => (false, point(170.0, 220.0), NOTE_WIDTH),
        NoteKind::Finished => (false, point(260.0, -170.0), NOTE_WIDTH),
        NoteKind::Changed(n) if n % 2 == 0 => (true, point(-120.0, -70.0), WARNING_WIDTH),
        NoteKind::Changed(_) => (false, point(120.0, 70.0), WARNING_WIDTH),
        NoteKind::Dimmed(n) if n % 2 == 0 => (true, point(-140.0, 150.0), WARNING_WIDTH),
        NoteKind::Dimmed(_) => (false, point(140.0, 150.0), WARNING_WIDTH),
        NoteKind::Unchanged => (false, point(150.0, -90.0), NOTE_WIDTH),
        NoteKind::Shared => (false, point(150.0, 90.0), WARNING_WIDTH),
        NoteKind::Odd => (true, point(-150.0, 90.0), WARNING_WIDTH),
    }
}

/// The corners of `b`, as a counterclockwise convex outline.
pub(crate) fn rect_hull(b: &Bounds<f32>) -> Vec<Pt> {
    hull_of(vec![
        b.origin,
        point(b.origin.x + b.size.width, b.origin.y),
        point(b.origin.x + b.size.width, b.origin.y + b.size.height),
        point(b.origin.x, b.origin.y + b.size.height),
    ])
}

/// `true` when a note's line from `from` to `to` crosses no block, bridge, tag
/// or name. The thing its dot stands on does not count.
pub(crate) fn line_is_free(from: Pt, to: Pt, busy: &[Busy], names: &[Vec<Pt>]) -> bool {
    let crosses = |hull: &[Pt]| !ring_contains(hull, from) && length_inside(hull, from, to) > 0.5;
    !busy
        .iter()
        .filter(|entry| entry.no_line)
        .any(|entry| crosses(&entry.shape.hull))
        && !names.iter().any(|hull| crosses(hull))
}

/// Where a note's dot stands on ground `g`: on its top, as near its far end as
/// it can, where it is clear of every block, bridge and feature name, so the
/// dot reads as on the ground itself.
pub(crate) fn ground_dot(
    scene: &PartsScene,
    view: &FrameView,
    g: usize,
    names: &[Bounds<f32>],
) -> Pt {
    let a = scene.grounds[g].area;
    // A floor of the building shows no top but the floor above's: the dot
    // stands on its right corner, half way up, so the note stands beside
    // the building, across from the floor names.
    if looks::is_building(scene) {
        return looks::floor_dot(view, &a);
    }
    let top = a.y + a.height;
    let hulls: Vec<Vec<Pt>> = scene
        .items()
        .into_iter()
        .filter(|item| matches!(item, PartsItem::Block(_) | PartsItem::Bridge(_)))
        .map(|item| {
            hull_of(
                scene
                    .area(item)
                    .corners()
                    .iter()
                    .map(|&(x, y, z)| view.at(x, y, z))
                    .collect(),
            )
        })
        .collect();
    let clear = |p: Pt| {
        let near = [
            p,
            point(p.x - 10.0, p.y),
            point(p.x + 10.0, p.y),
            point(p.x, p.y - 10.0),
            point(p.x, p.y + 10.0),
        ];
        near.iter()
            .all(|q| !hulls.iter().any(|hull| in_hull(hull, *q)))
            && !names.iter().any(|name| {
                overlaps(
                    name,
                    &Bounds {
                        origin: p,
                        size: size(0.0, 0.0),
                    },
                    8.0,
                )
            })
    };
    let steps = 24;
    for k in 1..steps {
        let z = a.z + a.depth * (1.0 - k as f32 / steps as f32);
        for share in [0.5, 0.3, 0.7, 0.15, 0.85] {
            let p = view.at(a.x + a.width * share, top, z);
            if clear(p) {
                return p;
            }
        }
    }
    view.at(a.x + a.width / 2.0, top, a.z + a.depth / 2.0)
}

/// The top left of a note's sentence of `width` whose line ends at `text_at`.
pub(crate) fn note_origin(text_at: Pt, on_left: bool, width: f32) -> Pt {
    let x = if on_left {
        text_at.x - TEXT_GAP - width
    } else {
        text_at.x + TEXT_GAP
    };
    point(x, text_at.y - NOTE_HEIGHT / 2.0)
}

/// Keeps a note's sentence inside the window: moves the end of its line as
/// little as that takes.
pub(crate) fn keep_inside(text_at: Pt, on_left: bool, laid: (f32, f32), room: (f32, f32)) -> Pt {
    let (width, height) = laid;
    let origin = note_origin(text_at, on_left, width);
    let max_x = (room.0 - EDGE - width).max(EDGE);
    let max_y = (room.1 - EDGE - height).max(EDGE);
    point(
        text_at.x + origin.x.clamp(EDGE, max_x) - origin.x,
        text_at.y + origin.y.clamp(EDGE, max_y) - origin.y,
    )
}

fn padded_hull(b: &Bounds<f32>, clear: f32) -> Vec<Pt> {
    rect_hull(&Bounds {
        origin: point(b.origin.x - clear, b.origin.y - clear),
        size: size(b.size.width + 2.0 * clear, b.size.height + 2.0 * clear),
    })
}

pub(crate) fn line_meets_box(from: Pt, to: Pt, b: &Bounds<f32>, clear: f32) -> bool {
    length_inside(&padded_hull(b, clear), from, to) > 0.0
}

/// Where the leader from a chosen block's dot at `from` meets the tray's top
/// edge, at height `y` between `edge.0` and `edge.1`: straight down when that
/// line crosses none of `names` (with `LEADER_CLEAR` room), else the nearest
/// place along the edge from which it passes them all (#507). `None` when no
/// place does.
pub(crate) fn leader_end(from: Pt, y: f32, edge: (f32, f32), names: &[Bounds<f32>]) -> Option<Pt> {
    let straight = from.x.clamp(edge.0, edge.1);
    let hulls: Vec<Vec<Pt>> = names.iter().map(|b| padded_hull(b, LEADER_CLEAR)).collect();
    let free = |x: f32| {
        (edge.0..=edge.1).contains(&x)
            && !hulls
                .iter()
                .any(|hull| length_inside(hull, from, point(x, y)) > 0.0)
    };
    let mut step = 0.0;
    while step <= edge.1 - edge.0 {
        for x in [straight - step, straight + step] {
            if free(x) {
                return Some(point(x, y));
            }
        }
        step += 4.0;
    }
    None
}

/// Like [`leader_end`], clearing every box in `must_clear` (ground names) and
/// as many in `prefer_clear` (file names) as one straight line can (#512):
/// prefers zero crossings, else the place clearing `must_clear` with the fewest
/// `prefer_clear` crossings, nearest straight down.
pub(crate) fn leader_end_avoiding(
    from: Pt,
    y: f32,
    edge: (f32, f32),
    must_clear: &[Bounds<f32>],
    prefer_clear: &[Bounds<f32>],
) -> Option<Pt> {
    let mut all = Vec::with_capacity(must_clear.len() + prefer_clear.len());
    all.extend_from_slice(must_clear);
    all.extend_from_slice(prefer_clear);
    if let Some(to) = leader_end(from, y, edge, &all) {
        return Some(to);
    }
    let straight = from.x.clamp(edge.0, edge.1);
    let must_hulls: Vec<Vec<Pt>> = must_clear
        .iter()
        .map(|b| padded_hull(b, LEADER_CLEAR))
        .collect();
    let prefer_hulls: Vec<Vec<Pt>> = prefer_clear
        .iter()
        .map(|b| padded_hull(b, LEADER_CLEAR))
        .collect();
    let mut best: Option<(usize, Pt)> = None;
    let mut step = 0.0;
    while step <= edge.1 - edge.0 {
        for x in [straight - step, straight + step] {
            if !(edge.0..=edge.1).contains(&x) {
                continue;
            }
            let to = point(x, y);
            if must_hulls
                .iter()
                .any(|hull| length_inside(hull, from, to) > 0.0)
            {
                continue;
            }
            let hits = prefer_hulls
                .iter()
                .filter(|hull| length_inside(hull, from, to) > 0.0)
                .count();
            if best.is_none_or(|(prev, _)| hits < prev) {
                best = Some((hits, to));
                if hits == 0 {
                    return Some(to);
                }
            }
        }
        step += 4.0;
    }
    best.map(|(_, to)| to)
}

/// The shapes of the picture at rest, as the first view puts them.
#[allow(clippy::too_many_arguments)]
pub(crate) fn busy_shapes(
    scene: &PartsScene,
    view: &FrameView,
    words: &PartsWords,
    measure: &dyn Measure,
    sides: (f32, f32),
    rest_names: &[Bounds<f32>],
    rest_tags: &[Option<TagPlace>],
    block_hulls: &[BoundedHull],
    bridge_hulls: &[BoundedHull],
) -> Vec<Busy> {
    let mut busy = Vec::new();
    // Each bridge's tag, where it lies at rest.
    for place in rest_tags.iter().flatten() {
        // A line through a tag's words reads as crossed out.
        busy.push(Busy::from_rect(place.bounds, true, 60.0, true));
    }
    // Every block name (and on feature views, file names too) must stay clear
    // of callout note text and leader lines so notes never hug or cover names.
    for &bounds in rest_names {
        let padded = Bounds {
            origin: point(bounds.origin.x - 4.0, bounds.origin.y - 4.0),
            size: size(bounds.size.width + 8.0, bounds.size.height + 8.0),
        };
        busy.push(Busy::from_rect(padded, true, 400.0, true));
    }
    // Collect visible file names for ALL views (both exact Map and feature
    // views) so callout notes and leaders never hug or cover file labels.
    {
        let mut names = Vec::new();
        for (g, ground) in scene.grounds.iter().enumerate() {
            for (s, slab) in ground.slabs.iter().enumerate() {
                if matches!(slab.blocks.as_slice(), [only] if only.node == slab.file) || !slab.drawn
                {
                    continue;
                }
                let a = slab.area;
                let corners = [
                    view.at(a.x, a.y, a.z),
                    view.at(a.x + a.width, a.y, a.z),
                    view.at(a.x + a.width, a.y, a.z + a.depth),
                    view.at(a.x, a.y, a.z + a.depth),
                ];
                let name = &words.files[g][s];
                let width = measure.width(name, FILE_NAME_SIZE, FontWeight::NORMAL, true);
                if let Some(origin) =
                    file_name_place(&corners, width, block_hulls, bridge_hulls, sides)
                {
                    names.push(Bounds {
                        origin: point(origin.x - 4.0, origin.y - 4.0),
                        size: size(width + 8.0, 18.0 + 8.0),
                    });
                }
            }
        }
        for bounds in names {
            busy.push(Busy::from_rect(bounds, true, 400.0, true));
        }
    }
    // On the picture by feature the grounds are full of names and lanes: a note
    // keeps off them as off a block, in the free room around them.
    let grounds_count = features::by_feature(scene);
    for h in block_hulls {
        busy.push(Busy::new(h.clone(), true, 12.0, true));
    }
    for h in bridge_hulls {
        busy.push(Busy::new(h.clone(), true, 12.0, true));
    }
    for ground in &scene.grounds {
        let bh = BoundedHull::of(box_outline(view, &ground.area));
        busy.push(Busy::new(bh, grounds_count, 12.0, false));
    }
    busy
}

/// Where a note's sentence goes: near the place of board A1, but where it
/// covers as little of the picture as it can, never another note or the top
/// line, and inside the window. Near where it was in the last frame (`was`), so
/// it does not jump while the picture turns. When `cluster` is provided (for
/// warning notes), strongly prefers placing the text outside the projected
/// block cluster hull so warning copy never blends into block labels behind it.
/// Returns the end of its line and whether the sentence is left of it.
#[allow(clippy::too_many_arguments)]
pub(crate) fn choose_note_place(
    (anchor, more): (Pt, &[Pt]),
    lines: &[(Pt, Pt)],
    preferred: (bool, Pt),
    laid: (f32, f32),
    room: (f32, f32),
    taken: &[Bounds<f32>],
    busy: &[Busy],
    cluster: Option<Bounds<f32>>,
    (was, stay, prev_on_left, orbiting): (Option<Pt>, f32, Option<bool>, bool),
    strict: bool,
) -> (Pt, bool) {
    let (width, height) = laid;
    let (preferred_left, offset) = preferred;
    let is_warning = cluster.is_some();
    let wanted = point(anchor.x + offset.x, anchor.y + offset.y);
    let mut from_pts: Vec<Pt> = Vec::with_capacity(1 + more.len());
    from_pts.push(anchor);
    from_pts.extend_from_slice(more);
    // Hoist ring_contains out of the ~150-candidate loop: it depends only on
    // the fixed anchor/more dots, never on candidate `text_at`.
    let stride = from_pts.len();
    let mut shape_contains_from = vec![false; busy.len() * stride];
    for (si, entry) in busy.iter().enumerate() {
        for (fi, &from) in from_pts.iter().enumerate() {
            let b = &entry.shape.bounds;
            if from.x >= b.origin.x
                && from.x <= b.origin.x + b.size.width
                && from.y >= b.origin.y
                && from.y <= b.origin.y + b.size.height
                && ring_contains(&entry.shape.hull, from)
            {
                shape_contains_from[si * stride + fi] = true;
            }
        }
    }
    let score = |text_at: Pt, on_left: bool, best_cost: f32| -> Option<f32> {
        // Freeze callout side during active 3D orbit so labels never snap
        // across blocks while rotating the scene.
        if orbiting {
            if let Some(prev) = prev_on_left {
                if on_left != prev {
                    return None;
                }
            }
        }
        let origin = note_origin(text_at, on_left, width);
        let mine = Bounds {
            origin,
            size: size(width, height),
        };
        if origin.x < EDGE
            || origin.y < EDGE
            || origin.x + width > room.0 - EDGE
            || origin.y + height > room.1 - EDGE
            || taken.iter().any(|other| overlaps(&mine, other, NOTE_PAD))
        {
            return None;
        }
        let mut cost = 0.6 * (text_at.x - wanted.x).hypot(text_at.y - wanted.y);
        if let Some(was) = was {
            cost += stay * (text_at.x - was.x).hypot(text_at.y - was.y);
        }
        if !orbiting && prev_on_left.is_some_and(|prev| prev != on_left) {
            cost += 90.0;
        }
        if cost >= best_cost {
            return None;
        }
        let padded = Bounds {
            origin: point(origin.x - NOTE_PAD, origin.y - NOTE_PAD),
            size: size(width + 2.0 * NOTE_PAD, height + 2.0 * NOTE_PAD),
        };
        if let Some(cluster_rect) = cluster {
            if overlaps(&padded, &cluster_rect, 10.0) {
                let x0 = padded.origin.x.max(cluster_rect.origin.x - 10.0);
                let y0 = padded.origin.y.max(cluster_rect.origin.y - 10.0);
                let x1 = (padded.origin.x + padded.size.width)
                    .min(cluster_rect.origin.x + cluster_rect.size.width + 10.0);
                let y1 = (padded.origin.y + padded.size.height)
                    .min(cluster_rect.origin.y + cluster_rect.size.height + 10.0);
                let overlap_area = (x1 - x0).max(0.0) * (y1 - y0).max(0.0);
                cost += overlap_area * 6.0;
                if cost >= best_cost {
                    return None;
                }
            }
        }
        // Nor across the lines of the notes placed before it.
        for &from in &from_pts {
            for &(a, b) in lines {
                if segments_cross(from, text_at, a, b) {
                    cost += LINE_CROSSING;
                }
            }
        }
        if cost >= best_cost {
            return None;
        }
        let anchor_sx0 = anchor.x.min(text_at.x);
        let anchor_sx1 = anchor.x.max(text_at.x);
        let anchor_sy0 = anchor.y.min(text_at.y);
        let anchor_sy1 = anchor.y.max(text_at.y);
        for (si, entry) in busy.iter().enumerate() {
            let sb = &entry.shape.bounds;
            let bx0 = sb.origin.x;
            let bx1 = bx0 + sb.size.width;
            let by0 = sb.origin.y;
            let by1 = by0 + sb.size.height;
            if overlaps(&padded, sb, 0.0) {
                let area = covered_area(&entry.shape.hull, &padded);
                cost += if entry.hard {
                    if is_warning {
                        area * 12.0
                    } else {
                        area
                    }
                } else {
                    area * 0.15
                };
            }
            // The line should not run across other blocks and bridges either;
            // it starts on its own thing. So for each line of a note with more
            // than one dot.
            let mut anchor_len: Option<f32> = None;
            if entry.hard && entry.shape.hull.len() >= 3 {
                for (fi, &from) in from_pts.iter().enumerate() {
                    if !shape_contains_from[si * stride + fi] {
                        let (sx0, sx1, sy0, sy1) = if fi == 0 {
                            (anchor_sx0, anchor_sx1, anchor_sy0, anchor_sy1)
                        } else {
                            (
                                from.x.min(text_at.x),
                                from.x.max(text_at.x),
                                from.y.min(text_at.y),
                                from.y.max(text_at.y),
                            )
                        };
                        if sx1 >= bx0 && sx0 <= bx1 && sy1 >= by0 && sy0 <= by1 {
                            let len = length_inside_with_center(
                                &entry.shape.hull,
                                entry.shape.center,
                                from,
                                text_at,
                            );
                            if fi == 0 {
                                anchor_len = Some(len);
                            }
                            cost += entry.line_cost * len;
                        } else if fi == 0 {
                            anchor_len = Some(0.0);
                        }
                    }
                }
            }
            // On board B6 the line from its own dot never runs across a block,
            // a bridge, a tag or a name, where any place is free; warning notes
            // also avoid running their leader over names.
            if (strict || (is_warning && entry.line_cost >= 200.0))
                && entry.no_line
                && !shape_contains_from[si * stride]
                && anchor_sx1 >= bx0
                && anchor_sx0 <= bx1
                && anchor_sy1 >= by0
                && anchor_sy0 <= by1
            {
                let len = anchor_len.unwrap_or_else(|| {
                    if entry.shape.hull.len() >= 3 {
                        length_inside_with_center(
                            &entry.shape.hull,
                            entry.shape.center,
                            anchor,
                            text_at,
                        )
                    } else {
                        0.0
                    }
                });
                if len > 0.5 {
                    cost += LINE_BLOCKED;
                }
            }
            if cost >= best_cost {
                return None;
            }
        }
        Some(cost)
    };
    let mut best: Option<(f32, Pt, bool)> = None;
    let consider = |best: &mut Option<(f32, Pt, bool)>, text_at: Pt, on_left: bool| {
        let limit = best.map_or(f32::INFINITY, |(least, _, _)| least);
        if let Some(cost) = score(text_at, on_left, limit) {
            if best.is_none_or(|(least, _, _)| cost < least) {
                *best = Some((cost, text_at, on_left));
            }
        }
    };
    consider(
        &mut best,
        point(anchor.x + offset.x, anchor.y + offset.y),
        preferred_left,
    );
    for radius in [110.0, 160.0, 220.0, 290.0, 370.0] {
        for step in 0..16 {
            let angle = step as f32 / 16.0 * std::f32::consts::TAU;
            let (dx, dy) = (radius * angle.cos(), radius * 0.75 * angle.sin());
            // The sentence is on the far side of its line from the dot.
            consider(&mut best, point(anchor.x + dx, anchor.y + dy), dx < 0.0);
        }
    }
    // For warning notes, also probe clean spots directly outside the projected
    // block cluster hull (left, right, above, below) so red text sits on open canvas.
    if let Some(c) = cluster {
        let gap = 32.0;
        let left_edge = c.origin.x - gap;
        let right_edge = c.origin.x + c.size.width + gap;
        let top_edge = c.origin.y - gap - height / 2.0;
        let bottom_edge = c.origin.y + c.size.height + gap + height / 2.0;
        for &dy in &[0.0_f32, -48.0, 48.0, -96.0, 96.0] {
            consider(&mut best, point(left_edge, anchor.y + dy), true);
            consider(&mut best, point(right_edge, anchor.y + dy), false);
        }
        for &dx in &[0.0_f32, -80.0, 80.0, -160.0, 160.0] {
            let tx = anchor.x + dx;
            consider(
                &mut best,
                point(tx, top_edge),
                tx < c.origin.x + c.size.width / 2.0,
            );
            consider(
                &mut best,
                point(tx, bottom_edge),
                tx < c.origin.x + c.size.width / 2.0,
            );
        }
    }
    // Then near the best place, in finer steps, so a line can pass beside a tag
    // instead of through it.
    if let Some((_, at, on_left)) = best {
        for kx in -6..=6 {
            for ky in -2..=2 {
                let moved = point(at.x + kx as f32 * 12.0, at.y + ky as f32 * 12.0);
                consider(&mut best, moved, on_left);
            }
        }
    }
    match best {
        Some((_, text_at, on_left)) => (text_at, on_left),
        // Nowhere free: as before, moved past what it covers.
        None => (
            place_note(
                point(anchor.x + offset.x, anchor.y + offset.y),
                preferred_left,
                laid,
                room,
                taken,
            ),
            preferred_left,
        ),
    }
}

/// Moves a note's sentence into the picture and off the other text: first
/// inside the edges, then up or down past what it covers, the shorter way that
/// stays inside. Returns the moved line end.
pub(crate) fn place_note(
    text_at: Pt,
    on_left: bool,
    laid: (f32, f32),
    room: (f32, f32),
    taken: &[Bounds<f32>],
) -> Pt {
    let (width, height) = laid;
    let mut at = text_at;
    let clamp = |at: &mut Pt| {
        let origin = note_origin(*at, on_left, width);
        let min_x = EDGE;
        let max_x = (room.0 - EDGE - width).max(min_x);
        let min_y = EDGE;
        let max_y = (room.1 - EDGE - height).max(min_y);
        at.x += origin.x.clamp(min_x, max_x) - origin.x;
        at.y += origin.y.clamp(min_y, max_y) - origin.y;
    };
    clamp(&mut at);
    for _ in 0..8 {
        let origin = note_origin(at, on_left, width);
        let mine = Bounds {
            origin,
            size: size(width, height),
        };
        let Some(other) = taken.iter().find(|other| overlaps(&mine, other, NOTE_PAD)) else {
            break;
        };
        let down = other.origin.y + other.size.height + NOTE_PAD - origin.y;
        let up = other.origin.y - NOTE_PAD - (origin.y + height);
        let fits = |dy: f32| origin.y + dy >= EDGE && origin.y + dy + height <= room.1 - EDGE;
        let dy = match (fits(down), fits(up)) {
            (true, true) if down.abs() <= up.abs() => down,
            (true, true) | (false, true) => up,
            (true, false) => down,
            // No room above or below: beside it instead.
            (false, false) => {
                let right = other.origin.x + other.size.width + NOTE_PAD - origin.x;
                at.x += right;
                clamp(&mut at);
                continue;
            }
        };
        at.y += dy;
        clamp(&mut at);
    }
    at
}

/// Complete rendered obstacle set for strict collision-free placement of
/// optional hint notes (such as `NoteKind::Bridge`).
pub(crate) struct StrictNoteObstacles<'a> {
    /// Hard chrome, screens (cards, badges, stands, pins, screen callouts),
    /// privacy note, and already-placed notes; cleared by `NOTE_PAD`.
    pub hard_rects: &'a [Bounds<f32>],
    /// Rendered ground, file, block, feature, tag, sign, flag, and badge
    /// labels; cleared by `BRIDGE_NOTE_LABEL_CLEAR`.
    pub label_rects: &'a [Bounds<f32>],
    /// Rendered ground names (for soft `PART_NAME_CLEAR` preference).
    pub ground_rects: &'a [Bounds<f32>],
    /// Projected 3D block and bridge hulls; cleared by `BRIDGE_NOTE_HULL_CLEAR`.
    pub hard_hulls: &'a [BoundedHull],
    /// Rendered screen leader line segments; avoided by the note box and
    /// penalized if crossed by the note leader.
    pub screen_lines: &'a [(Pt, Pt)],
    /// Full `Busy` list (blocks, bridges, tags, labels, screens, grounds)
    /// used for leader-line crossing penalties and ground preference.
    pub busy: &'a [Busy],
    /// Bounding box of the 3D block cluster for clean sky-perimeter probing.
    pub cluster: Option<Bounds<f32>>,
}

/// Returns `true` iff placing a strict hint note at `(text_at, on_left)` stays
/// strictly inside the viewport, within `BRIDGE_NOTE_MAX_LEADER` of `anchor`,
/// and has zero overlap with every hard obstacle, rendered label, 3D block or
/// bridge hull, and screen leader line.
pub(crate) fn strict_note_spot_is_clear(
    anchor: Pt,
    text_at: Pt,
    on_left: bool,
    laid: (f32, f32),
    room: (f32, f32),
    obs: &StrictNoteObstacles<'_>,
) -> bool {
    let (width, height) = laid;
    if anchor.x < 0.0 || anchor.x > room.0 || anchor.y < 0.0 || anchor.y > room.1 {
        return false;
    }
    if (text_at.x - anchor.x).hypot(text_at.y - anchor.y) > BRIDGE_NOTE_MAX_LEADER {
        return false;
    }
    let origin = note_origin(text_at, on_left, width);
    if origin.x < EDGE
        || origin.y < EDGE
        || origin.x + width > room.0 - EDGE
        || origin.y + height > room.1 - EDGE
    {
        return false;
    }
    let mine = Bounds {
        origin,
        size: size(width, height),
    };
    if obs
        .hard_rects
        .iter()
        .any(|other| overlaps(&mine, other, NOTE_PAD))
    {
        return false;
    }
    if obs
        .label_rects
        .iter()
        .any(|other| overlaps(&mine, other, BRIDGE_NOTE_LABEL_CLEAR))
    {
        return false;
    }
    let hull_padded = Bounds {
        origin: point(
            origin.x - BRIDGE_NOTE_HULL_CLEAR,
            origin.y - BRIDGE_NOTE_HULL_CLEAR,
        ),
        size: size(
            width + 2.0 * BRIDGE_NOTE_HULL_CLEAR,
            height + 2.0 * BRIDGE_NOTE_HULL_CLEAR,
        ),
    };
    if obs.hard_hulls.iter().any(|h| h.meets_rect(&hull_padded)) {
        return false;
    }
    if obs
        .screen_lines
        .iter()
        .any(|&(a, b)| line_meets_box(a, b, &mine, 4.0))
    {
        return false;
    }
    true
}

/// Finds a strictly collision-free sky spot near `anchor` for an optional hint
/// note (`NoteKind::Bridge`). Returns `None` when no truly clear spot exists
/// so the caller omits the note cleanly instead of colliding with visuals,
/// labels, or 3D blocks.
pub(crate) fn choose_strict_note_place(
    anchor: Pt,
    lines: &[(Pt, Pt)],
    preferred: (bool, Pt),
    laid: (f32, f32),
    room: (f32, f32),
    obs: &StrictNoteObstacles<'_>,
    history: (Option<Pt>, f32, Option<bool>),
) -> Option<(Pt, bool)> {
    if anchor.x < 0.0 || anchor.x > room.0 || anchor.y < 0.0 || anchor.y > room.1 {
        return None;
    }
    let (width, height) = laid;
    let (preferred_left, offset) = preferred;
    let (was, stay, prev_on_left) = history;
    let wanted = point(anchor.x + offset.x, anchor.y + offset.y);

    let shape_contains_anchor: Vec<bool> = obs
        .busy
        .iter()
        .map(|entry| {
            let b = &entry.shape.bounds;
            anchor.x >= b.origin.x
                && anchor.x <= b.origin.x + b.size.width
                && anchor.y >= b.origin.y
                && anchor.y <= b.origin.y + b.size.height
                && ring_contains(&entry.shape.hull, anchor)
        })
        .collect();

    let score = |text_at: Pt, on_left: bool, best_cost: f32| -> Option<f32> {
        if !strict_note_spot_is_clear(anchor, text_at, on_left, laid, room, obs) {
            return None;
        }
        let origin = note_origin(text_at, on_left, width);
        let mine = Bounds {
            origin,
            size: size(width, height),
        };
        let mut cost = 0.6 * (text_at.x - wanted.x).hypot(text_at.y - wanted.y);
        if let Some(was) = was {
            cost += stay * (text_at.x - was.x).hypot(text_at.y - was.y);
        }
        if prev_on_left.is_some_and(|prev| prev != on_left) {
            cost += 90.0;
        }
        // Prefer generous breathing room from ground names when available.
        let part_clear = PART_NAME_CLEAR - NOTE_PAD;
        if obs
            .ground_rects
            .iter()
            .any(|g| overlaps(&mine, g, part_clear))
        {
            cost += 250.0;
        }
        if cost >= best_cost {
            return None;
        }
        for &(a, b) in lines {
            if segments_cross(anchor, text_at, a, b) {
                cost += LINE_CROSSING;
            }
        }
        for &(a, b) in obs.screen_lines {
            if segments_cross(anchor, text_at, a, b) {
                cost += 250.0;
            }
        }
        if cost >= best_cost {
            return None;
        }
        let padded = Bounds {
            origin: point(origin.x - NOTE_PAD, origin.y - NOTE_PAD),
            size: size(width + 2.0 * NOTE_PAD, height + 2.0 * NOTE_PAD),
        };
        let sx0 = anchor.x.min(text_at.x);
        let sx1 = anchor.x.max(text_at.x);
        let sy0 = anchor.y.min(text_at.y);
        let sy1 = anchor.y.max(text_at.y);
        for (si, entry) in obs.busy.iter().enumerate() {
            let sb = &entry.shape.bounds;
            if !entry.hard && overlaps(&padded, sb, 0.0) {
                cost += covered_area(&entry.shape.hull, &padded) * 0.15;
            }
            if entry.hard && entry.shape.hull.len() >= 3 && !shape_contains_anchor[si] {
                let bx0 = sb.origin.x;
                let bx1 = bx0 + sb.size.width;
                let by0 = sb.origin.y;
                let by1 = by0 + sb.size.height;
                if sx1 >= bx0 && sx0 <= bx1 && sy1 >= by0 && sy0 <= by1 {
                    let len = length_inside_with_center(
                        &entry.shape.hull,
                        entry.shape.center,
                        anchor,
                        text_at,
                    );
                    cost += entry.line_cost * len;
                }
            }
            if cost >= best_cost {
                return None;
            }
        }
        Some(cost)
    };

    let mut best: Option<(f32, Pt, bool)> = None;
    let consider = |best: &mut Option<(f32, Pt, bool)>, text_at: Pt, on_left: bool| {
        let limit = best.map_or(f32::INFINITY, |(least, _, _)| least);
        if let Some(cost) = score(text_at, on_left, limit) {
            if best.is_none_or(|(least, _, _)| cost < least) {
                *best = Some((cost, text_at, on_left));
            }
        }
    };

    consider(&mut best, wanted, preferred_left);
    for radius in [90.0_f32, 120.0, 155.0, 195.0, 240.0, 290.0, 345.0] {
        for step in 0..24 {
            let angle = step as f32 / 24.0 * std::f32::consts::TAU;
            let (dx, dy) = (radius * angle.cos(), radius * 0.8 * angle.sin());
            let pt = point(anchor.x + dx, anchor.y + dy);
            let natural_left = dx < 0.0;
            consider(&mut best, pt, natural_left);
            // Near the vertical axis (directly above/below the bridge), both
            // text sides can reach open sky cleanly.
            if dx.abs() < radius * 0.55 {
                consider(&mut best, pt, !natural_left);
            }
        }
    }
    if let Some(c) = obs.cluster {
        let gap = 24.0;
        let left_edge = c.origin.x - gap;
        let right_edge = c.origin.x + c.size.width + gap;
        let top_edge = c.origin.y - gap - height / 2.0;
        let bottom_edge = c.origin.y + c.size.height + gap + height / 2.0;
        for &dy in &[0.0_f32, -48.0, 48.0, -96.0, 96.0, -144.0, 144.0] {
            consider(&mut best, point(left_edge, anchor.y + dy), true);
            consider(&mut best, point(right_edge, anchor.y + dy), false);
        }
        for &dx in &[0.0_f32, -80.0, 80.0, -160.0, 160.0] {
            let tx = anchor.x + dx;
            consider(&mut best, point(tx, top_edge), false);
            consider(&mut best, point(tx, top_edge), true);
            consider(&mut best, point(tx, bottom_edge), false);
            consider(&mut best, point(tx, bottom_edge), true);
        }
    }
    // If radial + cluster probes missed a clean pocket (e.g. a narrow sky band
    // on a compact window), scan the bounded neighborhood around `anchor` on a
    // regular grid while keeping every strict clearance invariant intact.
    if best.is_none() {
        let min_x = EDGE;
        let max_x = (room.0 - EDGE - width).max(min_x);
        let min_y = EDGE;
        let max_y = (room.1 - EDGE - height).max(min_y);
        let mut y = min_y;
        while y <= max_y {
            let ty = y + NOTE_HEIGHT / 2.0;
            if (ty - anchor.y).abs() <= BRIDGE_NOTE_MAX_LEADER {
                let mut x = min_x;
                while x <= max_x {
                    // Right-aligned text (`on_left = true`): line ends at right edge + TEXT_GAP.
                    let tx_left = x + width + TEXT_GAP;
                    if (tx_left - anchor.x).hypot(ty - anchor.y) <= BRIDGE_NOTE_MAX_LEADER {
                        consider(&mut best, point(tx_left, ty), true);
                    }
                    // Left-aligned text (`on_left = false`): line ends at left edge - TEXT_GAP.
                    let tx_right = x - TEXT_GAP;
                    if (tx_right - anchor.x).hypot(ty - anchor.y) <= BRIDGE_NOTE_MAX_LEADER {
                        consider(&mut best, point(tx_right, ty), false);
                    }
                    x += 14.0;
                }
            }
            y += 10.0;
        }
    }
    if let Some((_, at, on_left)) = best {
        for kx in -5..=5 {
            for ky in -2..=2 {
                consider(
                    &mut best,
                    point(at.x + kx as f32 * 12.0, at.y + ky as f32 * 12.0),
                    on_left,
                );
            }
        }
    }
    best.map(|(_, text_at, on_left)| (text_at, on_left))
}
