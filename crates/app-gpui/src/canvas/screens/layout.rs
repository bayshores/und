//! Visual anchor grouping, focused dense-scene hierarchy planning, and
//! overlap-free layout of expanded cards, compact 3D pins, and side callouts.

use std::collections::HashMap;

use gpui::{point, size, Bounds, FontWeight};
use und_core::layout_parts::BlockRef;
use und_core::parts::PartKind;
use und_core::screens::ArtifactKind;

use crate::canvas::draw::shape::Pt;
use crate::canvas::parts_frame::{
    bounds_of, box_outline, lay_out, overlaps, DrawOp, Laid, Measure, Piece, Target,
};
use crate::canvas::parts_looks as looks;

use super::model::LoadedScreen;
use super::obstacles::{
    block_anchor, collect_hard_exclusions, collect_label_exclusions, compute_limits,
    find_adjacent_callout_place, frame_edge_toward, inflated, point_in_bounds, rect_inside,
    search_frame_place, search_local_offsets, stand_bounds, SceneObstacles, ViewportLimits,
};
use super::render::ScreenEmit;
use super::{
    BLOCK_PAD, CALLOUT_MAX_W, FOOT_H, FOOT_RY, FRAME_BEZEL, LOCAL_MARGIN, LOCAL_NOTE,
    MAX_EXPANDED_CARDS, MAX_IMAGE_H, MAX_IMAGE_W, MIN_IMAGE_H, MIN_IMAGE_W, NAME_PAD, NOTE_HEIGHT,
    NOTE_SIZE, OUT_OF_DATE_NOTE, PIN_FONT_SIZE, PIN_GAP, PIN_HEIGHT, PIN_MAX_W, PIN_MIN_W,
    PIN_POST_H, PLACE_SIZE, POST_HEIGHT, SCREEN_EDGE, SCREEN_GAP, TABLE_CARD_H, TABLE_CARD_W,
    VISUALS_LOCAL_NOTE,
};

const COMPACT_ROOM_W: f32 = 1050.0;
const COMPACT_ROOM_H: f32 = 680.0;
const COMPACT_SCALE: f32 = 0.82;

const BUILDING_OFFSET_X: f32 = 150.0;
const PREV_ORIGIN_ORBIT_WEIGHT: f32 = 0.35;
const PREV_ORIGIN_SETTLED_WEIGHT: f32 = 0.15;
const CENTER_X_WEIGHT: f32 = 0.25;
const CROSSED_BLOCK_WEIGHT: f32 = 1.5;
const CALLOUT_REVEAL_MIN: f32 = 0.85;
const CALLOUT_GAP: f32 = 10.0;
/// Maximum distance (in pixels) from an expanded card's edge to its caption
/// callout text so callouts stay visibly tethered to their card and never
/// teleport across the canvas.
const MAX_CALLOUT_DIST: f32 = 156.0;
/// Outer margin around the projected 3D scene bounds when guiding expanded
/// cards smoothly around the clean sky perimeter.
const OUTER_SKY_PAD: f32 = 14.0;
/// Minimum screen inset for a block anchor to be considered on-screen for
/// expanded card placement.
const ANCHOR_VISIBLE_MARGIN: f32 = 8.0;
const PIN_TEXT_PAD_LEFT: f32 = 18.0;
const PIN_TEXT_PAD_RIGHT: f32 = 8.0;

pub(super) const STACK_LAYER_OFFSET: f32 = 4.0;
const STACK_BADGE_HEADROOM: f32 = 24.0;
/// Maximum simultaneous compact visual pins shown in dense scenes so dense
/// multi-visual repos never collapse into an overlapping pile of pills.
const MAX_COMPACT_PINS: usize = 6;
/// Maximum pixel distance from a pin to its 3D block anchor so pins always
/// stay honestly tethered to their block instead of floating in empty sky.
const MAX_PIN_TETHER_DIST: f32 = 148.0;

const PIN_DY: &[f32] = &[
    0.0, -18.0, 18.0, -36.0, 36.0, -56.0, 56.0, -78.0, 78.0, -104.0, 104.0, -130.0, 130.0,
];
const PIN_DX: &[f32] = &[
    0.0, -24.0, 24.0, -52.0, 52.0, -84.0, 84.0, -116.0, 116.0, -144.0, 144.0,
];

/// Geometry offsets for multi-output stacked cards (1..=2 back layers + top badge).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct StackMetrics {
    pub back_layers: usize,
    pub back_off: f32,
    pub pad_top: f32,
    pub pad_right: f32,
}

impl StackMetrics {
    pub(super) fn for_len(stack_len: usize) -> Self {
        let back_layers = if stack_len >= 3 {
            2
        } else if stack_len >= 2 {
            1
        } else {
            0
        };
        let back_off = back_layers as f32 * STACK_LAYER_OFFSET;
        let pad_top = if stack_len > 1 {
            back_off + STACK_BADGE_HEADROOM
        } else {
            0.0
        };
        Self {
            back_layers,
            back_off,
            pad_top,
            pad_right: back_off,
        }
    }

    pub(super) fn stand_bounds(self, frame: Bounds<f32>) -> Bounds<f32> {
        let mut stand = stand_bounds(frame);
        if self.pad_top > 0.0 {
            stand.origin.y -= self.pad_top;
            stand.size.height += self.pad_top;
            stand.size.width += self.pad_right;
        }
        stand
    }
}

pub(super) struct StackGroup<'a> {
    pub at: BlockRef,
    pub block_rect: Bounds<f32>,
    pub anchor: Pt,
    pub members: Vec<&'a LoadedScreen>,
    pub min_id: i64,
    pub lead_idx: usize,
    pub emphasized: bool,
    pub pin_label: String,
    pub pin_w: f32,
    pub pin_pref: Bounds<f32>,
}

pub(super) struct PlacedScreen<'a> {
    pub rank: usize,
    pub screen: &'a LoadedScreen,
    pub stack_idx: usize,
    pub stack_len: usize,
    pub emphasized: bool,
    pub at: BlockRef,
    pub anchor: Pt,
    pub frame: Bounds<f32>,
    pub goal_origin: Pt,
    pub reveal: f32,
    pub pin_hit_rect: Option<Bounds<f32>>,
}

pub(super) struct PlacedPin<'a> {
    pub rank: usize,
    pub screen: &'a LoadedScreen,
    pub label: String,
    pub emphasized: bool,
    pub at: BlockRef,
    pub anchor: Pt,
    pub rect: Bounds<f32>,
}

pub(super) struct PlacedCallout {
    pub pieces: Vec<Piece>,
    pub laid: Laid,
    pub bounds: Bounds<f32>,
    pub on_left: bool,
}

pub(super) struct VisualLayout<'a> {
    pub local_note: &'static str,
    pub local_bounds: Bounds<f32>,
    pub limits: ViewportLimits,
    pub placed_expanded: Vec<PlacedScreen<'a>>,
    pub placed_pins: Vec<PlacedPin<'a>>,
    pub placed_callouts: Vec<Option<PlacedCallout>>,
}

/// Outer frame dimensions for a 3D visual card (bezel + image or native table),
/// targeting up to `160 x 105` on normal viewports and gently compacting on
/// smaller windows so cards stay overlap-free.
fn card_size_for(screen: &LoadedScreen, room: (f32, f32)) -> (f32, f32) {
    let scale_room = if room.0 < COMPACT_ROOM_W || room.1 < COMPACT_ROOM_H {
        COMPACT_SCALE
    } else {
        1.0
    };
    if screen.is_table() {
        return (
            (TABLE_CARD_W * scale_room).round(),
            (TABLE_CARD_H * scale_room).round(),
        );
    }
    let Some(image) = screen.image.as_ref() else {
        return (
            (TABLE_CARD_W * scale_room).round(),
            (TABLE_CARD_H * scale_room).round(),
        );
    };
    let max_w = MAX_IMAGE_W * scale_room;
    let max_h = MAX_IMAGE_H * scale_room;
    let (iw, ih) = image.dimensions();
    let (w, h) = (iw.max(1) as f32, ih.max(1) as f32);
    let scale = (max_w / w).min(max_h / h);
    let img_w = (w * scale).clamp(MIN_IMAGE_W, max_w);
    let img_h = (h * scale).clamp(MIN_IMAGE_H, max_h);
    (img_w + 2.0 * FRAME_BEZEL, img_h + 2.0 * FRAME_BEZEL)
}

fn pin_label_for(lead: &LoadedScreen, stack_len: usize) -> String {
    if stack_len > 1 {
        format!("{} · {}", lead.kind_badge(), stack_len)
    } else {
        lead.kind_badge().to_string()
    }
}

fn item_lit_for(items: &[(Target, crate::anim::button::ItemBeat)], target: Target) -> f32 {
    items
        .iter()
        .find(|(t, _)| *t == target)
        .map_or(0.0, |(_, beat)| beat.lit)
}

fn group_visual_stacks<'a>(
    input: &ScreenEmit<'a>,
    limits: ViewportLimits,
    measure: &dyn Measure,
) -> Vec<StackGroup<'a>> {
    let has_emphasis_filter = input.emphasized_ids.is_some_and(|ids| !ids.is_empty());
    let is_id_emphasized = |id: i64| -> bool {
        match input.emphasized_ids {
            Some(ids) if !ids.is_empty() => ids.contains(&id),
            _ => true,
        }
    };

    let mut groups: Vec<StackGroup<'a>> = Vec::new();
    // Consolidate multi-section Jupyter notebook outputs by slab (one clean
    // visual stack per `.ipynb` notebook) when a project has multiple notebooks
    // with visuals OR more than 4 visual blocks total, so multi-notebook repos
    // like Group036_FA26 produce 1 crisp stack per notebook instead of 8-10
    // overlapping pills, while small single-notebook repos keep each section's
    // chart and DataFrame table visible side by side.
    let (distinct_blocks, distinct_nb_slabs) = {
        let mut seen_blocks: Vec<BlockRef> = Vec::new();
        let mut seen_nb_slabs: Vec<(usize, usize)> = Vec::new();
        for &(_, at) in input.active {
            if !seen_blocks.contains(&at) {
                seen_blocks.push(at);
            }
            if input
                .scene
                .grounds
                .get(at.ground)
                .is_some_and(|g| g.kind == PartKind::Notebook)
                && !seen_nb_slabs.contains(&(at.ground, at.slab))
            {
                seen_nb_slabs.push((at.ground, at.slab));
            }
        }
        (seen_blocks.len(), seen_nb_slabs.len())
    };
    let consolidate_notebooks =
        distinct_blocks > MAX_EXPANDED_CARDS && (distinct_nb_slabs >= 2 || distinct_blocks > 4);
    #[derive(Clone, Copy, PartialEq, Eq, Hash)]
    enum StackKey {
        NotebookSlab(usize, usize),
        Block(BlockRef),
    }
    let mut group_by_key: HashMap<StackKey, usize> = HashMap::new();
    let mut member_blocks: Vec<Vec<BlockRef>> = Vec::new();
    for &(screen, at) in input.active {
        let is_notebook = consolidate_notebooks
            && input
                .scene
                .grounds
                .get(at.ground)
                .is_some_and(|g| g.kind == PartKind::Notebook);
        let key = if is_notebook {
            StackKey::NotebookSlab(at.ground, at.slab)
        } else {
            StackKey::Block(at)
        };
        if let Some(&idx) = group_by_key.get(&key) {
            groups[idx].members.push(screen);
            member_blocks[idx].push(at);
            groups[idx].min_id = groups[idx].min_id.min(screen.id);
        } else {
            let hull = box_outline(input.view, &input.scene.block(at).area);
            let rect = bounds_of(&hull);
            let anchor = block_anchor(input.scene, input.view, at);
            let idx = groups.len();
            group_by_key.insert(key, idx);
            member_blocks.push(vec![at]);
            groups.push(StackGroup {
                at,
                block_rect: rect,
                anchor,
                members: vec![screen],
                min_id: screen.id,
                lead_idx: 0,
                emphasized: true,
                pin_label: String::new(),
                pin_w: PIN_MIN_W,
                pin_pref: Bounds {
                    origin: point(0.0, 0.0),
                    size: size(PIN_MIN_W, PIN_HEIGHT),
                },
            });
        }
    }

    for (idx, group) in groups.iter_mut().enumerate() {
        // When a notebook slab consolidates multiple sections, order visual
        // images (charts/diagrams/screens) before plain tables while keeping
        // original cell order within each kind, so the hero badge reads
        // "1 of N · chart" instead of starting at "3 of N · chart".
        if consolidate_notebooks && group.members.len() > 1 {
            let mut order: Vec<usize> = (0..group.members.len()).collect();
            order.sort_by_key(|&i| group.members[i].is_table());
            let sorted_members: Vec<&'a LoadedScreen> =
                order.iter().map(|&i| group.members[i]).collect();
            let sorted_blocks: Vec<BlockRef> =
                order.iter().map(|&i| member_blocks[idx][i]).collect();
            group.members = sorted_members;
            member_blocks[idx] = sorted_blocks;
        }
        group.emphasized = group.members.iter().any(|s| is_id_emphasized(s.id));
        group.lead_idx = input
            .selected
            .and_then(|sel| group.members.iter().position(|s| s.id == sel))
            .or_else(|| match input.pointed {
                Some(Target::Screen(pid)) => group.members.iter().position(|s| s.id == pid),
                _ => None,
            })
            .or_else(|| {
                input
                    .hovered_block
                    .and_then(|hb| member_blocks[idx].iter().position(|&b| b == hb))
            })
            .or_else(|| {
                group
                    .members
                    .iter()
                    .position(|s| item_lit_for(input.items, Target::Screen(s.id)) > 0.01)
            })
            .or_else(|| {
                has_emphasis_filter
                    .then(|| {
                        group
                            .members
                            .iter()
                            .position(|s| is_id_emphasized(s.id) && !s.is_table())
                            .or_else(|| group.members.iter().position(|s| is_id_emphasized(s.id)))
                    })
                    .flatten()
            })
            // When consolidated across multiple notebook sections, prefer a
            // rich chart/screenshot/diagram over a plain table as the lead
            // visual; single-block stacks keep their exact first output.
            .or_else(|| {
                consolidate_notebooks
                    .then(|| group.members.iter().position(|s| !s.is_table()))
                    .flatten()
            })
            .unwrap_or(0);
        // Anchor the stack at the exact block owning its lead visual.
        let lead_block = member_blocks[idx][group.lead_idx];
        if lead_block != group.at {
            group.at = lead_block;
            let hull = box_outline(input.view, &input.scene.block(lead_block).area);
            group.block_rect = bounds_of(&hull);
            group.anchor = block_anchor(input.scene, input.view, lead_block);
        }
        let lead = group.members[group.lead_idx];
        group.pin_label = pin_label_for(lead, group.members.len());
        let text_w = measure.width(&group.pin_label, PIN_FONT_SIZE, FontWeight::MEDIUM, true);
        group.pin_w = (PIN_TEXT_PAD_LEFT + text_w + PIN_TEXT_PAD_RIGHT).clamp(PIN_MIN_W, PIN_MAX_W);
        let px = (group.anchor.x - group.pin_w * 0.5)
            .clamp(limits.min_x, (limits.max_x - group.pin_w).max(limits.min_x));
        let py = (group.block_rect.origin.y - PIN_POST_H - PIN_HEIGHT)
            .clamp(limits.top, (limits.bottom - PIN_HEIGHT).max(limits.top));
        group.pin_pref = Bounds {
            origin: point(px, py),
            size: size(group.pin_w, PIN_HEIGHT),
        };
    }

    // Hide stacks whose 3D block anchor has been panned completely off-screen
    // so panning/zooming never leaves orphaned pins frozen in empty sky.
    let (rw, rh) = input.room;
    groups.retain(|g| {
        g.anchor.x >= -24.0
            && g.anchor.x <= rw + 24.0
            && g.anchor.y >= -24.0
            && g.anchor.y <= rh + 36.0
    });

    // Order stacks by a 100% camera-invariant key (emphasized first, then
    // stacks with a real chart/screenshot, then richest visual stack, then
    // deterministic lowest screen id) so rotating the 3D scene NEVER swaps
    // which stack leads or flips placement priority.
    groups.sort_by(|a, b| {
        let a_has_visual = a.members.iter().any(|s| !s.is_table());
        let b_has_visual = b.members.iter().any(|s| !s.is_table());
        b.emphasized
            .cmp(&a.emphasized)
            .then_with(|| b_has_visual.cmp(&a_has_visual))
            .then_with(|| b.members.len().cmp(&a.members.len()))
            .then_with(|| a.min_id.cmp(&b.min_id))
    });
    groups
}

/// Plans which stacks expand into full 3D preview cards (at most 2 in dense
/// scenes) vs remain compact 3D pins. Returns `(dense, [(group_idx, reveal, interactive)])`.
fn plan_visual_hierarchy(
    groups: &[StackGroup<'_>],
    input: &ScreenEmit<'_>,
) -> (bool, Vec<(usize, f32, bool)>) {
    let dense = groups.len() > MAX_EXPANDED_CARDS;
    let mut expand_plan: Vec<(usize, f32, bool)> = Vec::new();

    if !dense {
        for idx in 0..groups.len() {
            expand_plan.push((idx, 1.0, false));
        }
        return (false, expand_plan);
    }

    let selected_idx = input.selected.and_then(|sel| {
        groups
            .iter()
            .position(|g| g.members.iter().any(|s| s.id == sel))
    });
    let hovered_idx = if input.orbiting {
        None
    } else {
        match input.pointed {
            Some(Target::Screen(pid)) => groups
                .iter()
                .position(|g| g.members.iter().any(|s| s.id == pid)),
            _ => input
                .hovered_block
                .and_then(|hb| groups.iter().position(|g| g.at == hb))
                .or_else(|| {
                    input
                        .pointer
                        .and_then(|p| groups.iter().position(|g| point_in_bounds(p, g.pin_pref)))
                }),
        }
    };
    let animating_idx = if input.orbiting || hovered_idx.is_some() {
        None
    } else {
        groups.iter().enumerate().find_map(|(i, g)| {
            let lit = g
                .members
                .iter()
                .map(|s| item_lit_for(input.items, Target::Screen(s.id)))
                .fold(item_lit_for(input.items, Target::Block(g.at)), f32::max);
            (lit > 0.01).then_some((i, lit))
        })
    };

    if let Some(i) = selected_idx {
        expand_plan.push((i, 1.0, true));
    }
    if let Some(i) = hovered_idx {
        if !expand_plan.iter().any(|&(idx, _, _)| idx == i)
            && expand_plan.len() < MAX_EXPANDED_CARDS
        {
            let g = &groups[i];
            let lead_id = g.members[g.lead_idx].id;
            let beat_lit = item_lit_for(input.items, Target::Screen(lead_id))
                .max(item_lit_for(input.items, Target::Block(g.at)));
            let reveal = if input.reduce_motion {
                1.0
            } else if beat_lit > 0.001 {
                beat_lit.clamp(0.08, 1.0)
            } else {
                1.0
            };
            expand_plan.push((i, reveal, true));
        }
    } else if let Some((i, lit)) = animating_idx {
        if !expand_plan.iter().any(|&(idx, _, _)| idx == i)
            && expand_plan.len() < MAX_EXPANDED_CARDS
        {
            let reveal = if input.reduce_motion {
                1.0
            } else {
                lit.clamp(0.0, 1.0)
            };
            expand_plan.push((i, reveal, true));
        }
    }

    // Always keep the single top-priority focused/lead stack expanded when
    // there is an open slot (so resting state has 1 card, and hovering a
    // different pin keeps at most 2 cards without flickering the lead card).
    if expand_plan.is_empty()
        || (expand_plan.len() < MAX_EXPANDED_CARDS
            && !expand_plan.iter().any(|&(idx, _, _)| idx == 0)
            && (!input.orbiting || selected_idx.is_none()))
    {
        let lead_slot = 0usize;
        if !expand_plan.iter().any(|&(idx, _, _)| idx == lead_slot) {
            expand_plan.push((lead_slot, 1.0, false));
        }
    }

    (true, expand_plan)
}

/// Computes a C¹-continuous preferred card origin `(x, y)` gliding along the
/// clean outer sky perimeter outside the projected 3D scene bounds while
/// staying closely aligned with `anchor.x` so cards never yank away from their
/// block or jump across narrow headline/scene gaps.
#[allow(clippy::too_many_arguments)]
fn outer_sky_guide(
    anchor: Pt,
    prev_origin: Option<Pt>,
    scene_bounds: Bounds<f32>,
    scene_center: Pt,
    fw: f32,
    stand_h: f32,
    pad_top: f32,
    headline_exclusion: Option<Bounds<f32>>,
    x_bounds: (f32, f32),
    y_bounds: (f32, f32),
) -> (f32, f32) {
    let half_w = (scene_bounds.size.width * 0.5).max(120.0);
    let u = ((anchor.x - scene_center.x) / half_w).clamp(-1.0, 1.0);
    let side_raw = ((u.abs() - 0.55) / 0.45).clamp(0.0, 1.0);
    let mut t_side = side_raw * side_raw * (3.0 - 2.0 * side_raw);

    // As a rotating 3D diamond peak rises toward the top edge of the viewport,
    // smoothly steer outward into the open left/right sky flank BEFORE the top
    // channel pinches shut (using a wide 180px ramp so guide_x never whips).
    let top_clearance = scene_bounds.origin.y - stand_h - OUTER_SKY_PAD - y_bounds.0;
    let pinch_raw = ((72.0 - top_clearance) / 190.0).clamp(0.0, 1.0);
    let top_pinch = pinch_raw * pinch_raw * (3.0 - 2.0 * pinch_raw);
    t_side = t_side.max(top_pinch * 0.85);

    // Stay centered over `anchor.x`, gently drifting outward toward the left or
    // right sky rail as `anchor` nears the flanks or the top peak narrows.
    let anchor_x = (anchor.x - fw * 0.5).clamp(x_bounds.0, x_bounds.1);
    let go_left = if top_pinch > 0.25 {
        prev_origin.map_or(u < 0.0, |p| p.x + fw * 0.5 < scene_center.x)
    } else {
        u < 0.0
    };
    let flank_x = if go_left {
        (scene_bounds.origin.x - fw - OUTER_SKY_PAD).clamp(x_bounds.0, x_bounds.1)
    } else {
        (scene_bounds.origin.x + scene_bounds.size.width + OUTER_SKY_PAD)
            .clamp(x_bounds.0, x_bounds.1)
    };
    let guide_x = (anchor_x + t_side * (flank_x - anchor_x)).clamp(x_bounds.0, x_bounds.1);

    let mut y_top_rail =
        (scene_bounds.origin.y - stand_h - OUTER_SKY_PAD).clamp(y_bounds.0, y_bounds.1);
    if let Some(hl) = headline_exclusion {
        let hl_right = hl.origin.x + hl.size.width + 10.0;
        let hl_y = (hl.origin.y + hl.size.height + 10.0 + pad_top).clamp(y_bounds.0, y_bounds.1);
        let hl_raw = ((hl_right + 160.0 - guide_x) / 180.0).clamp(0.0, 1.0);
        let hl_blend = hl_raw * hl_raw * (3.0 - 2.0 * hl_raw);
        let smooth_hl_y = y_top_rail + hl_blend * (hl_y - y_top_rail);
        y_top_rail = y_top_rail.max(smooth_hl_y);
    }
    let guide_y = y_top_rail.clamp(y_bounds.0, y_bounds.1);
    (guide_x, guide_y)
}

#[allow(clippy::too_many_arguments)]
fn place_expanded_cards<'a>(
    groups: &[StackGroup<'a>],
    dense: bool,
    expand_plan: &[(usize, f32, bool)],
    input: &ScreenEmit<'a>,
    limits: ViewportLimits,
    hard_exclusions: &[Bounds<f32>],
    obs: &mut SceneObstacles<'_>,
) -> (Vec<PlacedScreen<'a>>, Vec<usize>, Vec<Bounds<f32>>) {
    let building = looks::is_building(input.scene);
    let mut placed_expanded: Vec<PlacedScreen<'a>> = Vec::with_capacity(expand_plan.len());
    let mut expanded_group_set: Vec<usize> = Vec::with_capacity(expand_plan.len());
    let mut taken_stands: Vec<Bounds<f32>> = Vec::new();
    let deep_zoom = obs.scene_bounds.size.width > input.room.0 * 1.45
        || obs.scene_bounds.size.height > input.room.1 * 1.45;

    let hard_clear = |stand: &Bounds<f32>, taken: &[Bounds<f32>]| -> bool {
        rect_inside(stand, limits.min_x, limits.top, limits.max_x, limits.bottom)
            && !hard_exclusions
                .iter()
                .any(|excl| overlaps(stand, excl, 0.0))
            && !taken.iter().any(|other| overlaps(stand, other, SCREEN_GAP))
    };

    for (rank, &(group_idx, reveal, interactive)) in expand_plan.iter().enumerate() {
        let group = &groups[group_idx];
        // Cleanly hide expanded cards whose 3D block anchor has left the visible
        // viewport (e.g. deep zoom or aggressive pan).
        if group.anchor.x < ANCHOR_VISIBLE_MARGIN
            || group.anchor.x > input.room.0 - ANCHOR_VISIBLE_MARGIN
            || group.anchor.y < ANCHOR_VISIBLE_MARGIN
            || group.anchor.y > input.room.1 - ANCHOR_VISIBLE_MARGIN
        {
            continue;
        }

        let screen = group.members[group.lead_idx];
        let stack_len = group.members.len();
        let stack = StackMetrics::for_len(stack_len);
        let (fw, fh) = card_size_for(screen, input.room);
        let stand_h = fh + POST_HEIGHT + FOOT_RY + FOOT_H;
        let total_w = fw + stack.pad_right;
        let block_cx = group.block_rect.origin.x + group.block_rect.size.width / 2.0;
        let block_top = group.block_rect.origin.y;

        let y_min = limits.top + stack.pad_top;
        let y_max = (limits.bottom - stand_h).max(y_min);
        let x_max = (limits.max_x - total_w).max(limits.min_x);
        if x_max < limits.min_x || y_max < y_min {
            continue;
        }

        let prev_origin = input
            .screen_anchors
            .iter()
            .find(|(id, _)| *id == screen.id)
            .map(|(_, p)| *p);

        let x_span = (limits.min_x, limits.max_x - stack.pad_right);

        let hovering_pin = interactive && input.selected != Some(screen.id);
        let top_headline = input.headline_exclusion.or_else(|| {
            (input.line_bounds.size.width > 0.0 && input.line_bounds.size.height > 0.0)
                .then_some(input.line_bounds)
        });

        // Preferred resting anchor directly above the block's 3D post.
        let pref_center_x = if !input.orbiting && !hovering_pin && building {
            block_cx + BUILDING_OFFSET_X
        } else if !dense && !input.orbiting {
            block_cx - fw * 0.05
        } else if hovering_pin {
            // Center over the pin so hovering the pin keeps pointer inside card.
            group.pin_pref.origin.x + group.pin_pref.size.width * 0.5
        } else {
            block_cx
        };
        let anchored_x = (pref_center_x - fw * 0.5).clamp(limits.min_x, x_max);
        let anchored_y = if hovering_pin {
            (group.pin_pref.origin.y + group.pin_pref.size.height - fh).clamp(y_min, y_max)
        } else {
            (block_top - stand_h - 10.0).clamp(y_min, y_max)
        };

        let is_clear_tier = |frame: Bounds<f32>, strict_above: bool, outer_sky: bool| -> bool {
            let stand = stack.stand_bounds(frame);
            if !hard_clear(&stand, &taken_stands) {
                return false;
            }
            if strict_above && frame.origin.y + frame.size.height > block_top - 4.0 {
                return false;
            }
            if obs.definitely_blocked(&stand) {
                return false;
            }
            let padded = inflated(&stand, BLOCK_PAD);
            if outer_sky {
                obs.is_outer_sky(&stand, &padded)
            } else {
                obs.is_clear(&stand, &padded)
            }
        };

        let placed_frame: Option<Bounds<f32>> = if input.orbiting {
            // Smooth outer-sky perimeter glide during 3D orbit drag:
            // strictly clears every 3D block, bridge, bridge tag, label, and
            // UI exclusion, strongly preferring pure outer sky outside ground
            // slabs (+48px penalty for grazing a ground apron so narrow
            // headline pinches glide smoothly instead of teleporting), and
            // hides cleanly when zoomed in with zero open sky.
            let (guide_x, guide_y) = outer_sky_guide(
                group.anchor,
                prev_origin,
                obs.scene_bounds,
                obs.scene_center,
                fw,
                stand_h,
                stack.pad_top,
                top_headline,
                (limits.min_x, x_max),
                (y_min, y_max),
            );
            let orbit_lb = |x: f32, y: f32| -> f32 {
                let base = (x - guide_x).hypot(y - guide_y);
                if let Some(prev) = prev_origin {
                    base + (x - prev.x).hypot(y - prev.y) * PREV_ORIGIN_ORBIT_WEIGHT
                } else {
                    base
                }
            };
            let orbit_score = |frame: Bounds<f32>, lb: f32| -> f32 {
                let stand = stack.stand_bounds(frame);
                lb + obs.ground_overlap_penalty(&stand)
            };
            const MAX_ORBIT_STEP: f32 = 56.0;
            let upper_y_max = (obs.scene_center.y - stand_h - 48.0).clamp(y_min, y_max);
            let local_step = prev_origin.and_then(|prev| {
                let lx0 = (prev.x - MAX_ORBIT_STEP).max(limits.min_x);
                let lx1 = (prev.x + fw + MAX_ORBIT_STEP).min(limits.max_x - stack.pad_right);
                let ly0 = (prev.y - MAX_ORBIT_STEP).max(y_min);
                let ly1_upper = (prev.y + MAX_ORBIT_STEP).min(upper_y_max);
                let ly1_full = (prev.y + MAX_ORBIT_STEP).min(y_max);
                let try_local = |ly1: f32| {
                    if ly1 < ly0 {
                        return None;
                    }
                    search_frame_place(
                        fw,
                        fh,
                        (lx0, lx1),
                        (ly0, ly1),
                        (
                            guide_x.clamp(lx0, (lx1 - fw).max(lx0)),
                            guide_y.clamp(ly0, ly1),
                        ),
                        orbit_lb,
                        |f| {
                            (f.origin.x - prev.x).hypot(f.origin.y - prev.y) <= MAX_ORBIT_STEP + 0.5
                                && is_clear_tier(f, false, false)
                        },
                        orbit_score,
                    )
                };
                try_local(ly1_upper).or_else(|| try_local(ly1_full))
            });
            local_step.or_else(|| {
                search_frame_place(
                    fw,
                    fh,
                    x_span,
                    (y_min, y_max),
                    (guide_x, guide_y),
                    orbit_lb,
                    |f| is_clear_tier(f, false, false),
                    orbit_score,
                )
            })
        } else {
            // Settled placement: prefer clean outer sky directly above the block
            // first (preserving Board B7, Notebook-DS, and 00:00 rest look), then
            // cleanly place along the outer sky perimeter (never dropping onto
            // 3D blocks, bridges, bridge tags, or labels!).
            let (guide_x, guide_y) = if interactive {
                (anchored_x, anchored_y)
            } else {
                outer_sky_guide(
                    group.anchor,
                    prev_origin,
                    obs.scene_bounds,
                    obs.scene_center,
                    fw,
                    stand_h,
                    stack.pad_top,
                    input.headline_exclusion,
                    (limits.min_x, x_max),
                    (y_min, y_max),
                )
            };
            let pref_x = pref_center_x;
            let pref_y = anchored_y;
            let pref_cy = pref_y + fh * 0.5;
            let above_lb = |x: f32, y: f32| -> f32 {
                let cx = x + fw * 0.5;
                let cy = y + fh * 0.5;
                let base =
                    (cx - pref_x).hypot(cy - pref_cy) + (cx - block_cx).abs() * CENTER_X_WEIGHT;
                if let Some(prev) = prev_origin {
                    base + (x - prev.x).hypot(y - prev.y) * PREV_ORIGIN_SETTLED_WEIGHT
                } else {
                    base
                }
            };
            let perimeter_lb = |x: f32, y: f32| -> f32 {
                let base = (x - guide_x).hypot(y - guide_y);
                if let Some(prev) = prev_origin {
                    base + (x - prev.x).hypot(y - prev.y) * PREV_ORIGIN_SETTLED_WEIGHT
                } else {
                    base
                }
            };
            let score = |frame: Bounds<f32>, lb: f32| -> f32 {
                let from = frame_edge_toward(frame, group.anchor);
                lb + obs.crossed_blocks_length(from, group.anchor) * CROSSED_BLOCK_WEIGHT
            };

            let pass1_max_y = (block_top - 4.0 - fh).min(y_max);
            let block_cy = group.block_rect.origin.y + group.block_rect.size.height / 2.0;
            let pass2_max_y = (block_cy - fh / 2.0).min(y_max);
            let pref_origin_x = pref_x - fw / 2.0;

            if hovering_pin {
                // Hovered/selected pin expansion: prefer right over its pin in
                // block/bridge/label-free sky, expanding outward to full sky if
                // needed so hovering any pin always reveals cleanly.
                search_frame_place(
                    fw,
                    fh,
                    x_span,
                    (y_min, y_max),
                    (anchored_x, anchored_y),
                    above_lb,
                    |f| is_clear_tier(f, false, true),
                    score,
                )
                .or_else(|| {
                    search_frame_place(
                        fw,
                        fh,
                        x_span,
                        (y_min, y_max),
                        (anchored_x, anchored_y),
                        above_lb,
                        |f| is_clear_tier(f, false, false),
                        score,
                    )
                })
            } else {
                // 1. Clean outer sky above the block (keeps 00:00 rest & all 4
                //    Board B7 looks perched cleanly above their blocks).
                search_frame_place(
                    fw,
                    fh,
                    x_span,
                    (y_min, pass1_max_y),
                    (pref_origin_x, pref_y),
                    above_lb,
                    |f| is_clear_tier(f, true, true),
                    score,
                )
                // 2. Clean outer sky anywhere along the outer sky perimeter
                //    (left, right, top-left, top-right margins).
                .or_else(|| {
                    search_frame_place(
                        fw,
                        fh,
                        x_span,
                        (y_min, y_max),
                        (guide_x, guide_y),
                        perimeter_lb,
                        |f| is_clear_tier(f, false, true),
                        score,
                    )
                })
                // 3. Block/bridge/label-free sky above block (for tall strips or
                //    building scenes whose ground slab extends beneath the post).
                .or_else(|| {
                    search_frame_place(
                        fw,
                        fh,
                        x_span,
                        (y_min, pass1_max_y),
                        (pref_origin_x, pref_y),
                        above_lb,
                        |f| is_clear_tier(f, true, false),
                        score,
                    )
                })
                // 4. Block/bridge/label-free sky anywhere in viewport.
                .or_else(|| {
                    let y_lo = if pass1_max_y >= y_min {
                        (pass1_max_y + 1.0).max(y_min)
                    } else {
                        y_min
                    };
                    search_frame_place(
                        fw,
                        fh,
                        x_span,
                        (y_lo, pass2_max_y),
                        (pref_origin_x, y_lo),
                        above_lb,
                        |f| is_clear_tier(f, false, false),
                        score,
                    )
                })
                .or_else(|| {
                    search_frame_place(
                        fw,
                        fh,
                        x_span,
                        (y_min, y_max),
                        (guide_x, guide_y),
                        perimeter_lb,
                        |f| is_clear_tier(f, false, false),
                        score,
                    )
                })
            }
        };

        let Some(goal_frame) = placed_frame else {
            continue;
        };

        // When zoomed in deeply so the 3D scene overflows the viewport, hide an
        // expanded card if the only available sky pocket is far from its block.
        if deep_zoom && !interactive {
            let edge = frame_edge_toward(goal_frame, group.anchor);
            if (edge.x - group.anchor.x).hypot(edge.y - group.anchor.y) > 360.0 {
                continue;
            }
        }

        // Use spring-damped resting origin from PartsMemo ONLY when it also
        // clears every 3D block hull, bridge hull, hard exclusion, label, and
        // placed stand so damped transitions never drift across 3D geometry.
        let frame = if let Some(prev) = prev_origin.filter(|_| !input.reduce_motion) {
            let candidate = Bounds {
                origin: point(
                    prev.x.clamp(limits.min_x, x_max),
                    prev.y.clamp(y_min, y_max),
                ),
                size: goal_frame.size,
            };
            if is_clear_tier(candidate, false, false) {
                candidate
            } else {
                goal_frame
            }
        } else {
            goal_frame
        };

        let taken = stack.stand_bounds(frame);
        obs.add_blocked_rect(&inflated(&taken, SCREEN_GAP));
        taken_stands.push(taken);
        expanded_group_set.push(group_idx);
        placed_expanded.push(PlacedScreen {
            rank,
            screen,
            stack_idx: group.lead_idx,
            stack_len,
            emphasized: group.emphasized,
            at: group.at,
            anchor: group.anchor,
            frame,
            goal_origin: goal_frame.origin,
            reveal,
            pin_hit_rect: (dense && interactive).then_some(group.pin_pref),
        });
    }

    (placed_expanded, expanded_group_set, taken_stands)
}

#[allow(clippy::too_many_arguments)]
fn place_compact_pins<'a>(
    groups: &[StackGroup<'a>],
    dense: bool,
    expanded_group_set: &[usize],
    expanded_count: usize,
    limits: ViewportLimits,
    hard_exclusions: &[Bounds<f32>],
    label_exclusions: &[Bounds<f32>],
    obs: &SceneObstacles<'_>,
    taken_stands: &[Bounds<f32>],
    room: (f32, f32),
) -> (Vec<PlacedPin<'a>>, Vec<Bounds<f32>>) {
    let mut placed_pins: Vec<PlacedPin<'a>> = Vec::new();
    let mut taken_pins: Vec<Bounds<f32>> = Vec::new();
    if !dense {
        return (placed_pins, taken_pins);
    }

    let pin_clear_labels = |r: &Bounds<f32>, anchor: Pt, taken_pins: &[Bounds<f32>]| -> bool {
        let edge = frame_edge_toward(*r, anchor);
        if (edge.x - anchor.x).hypot(edge.y - anchor.y) > MAX_PIN_TETHER_DIST {
            return false;
        }
        rect_inside(r, limits.min_x, limits.top, limits.max_x, limits.bottom)
            && !hard_exclusions.iter().any(|excl| overlaps(r, excl, 0.0))
            && !label_exclusions.iter().any(|lbl| overlaps(r, lbl, 0.0))
            && !taken_stands.iter().any(|s| overlaps(r, s, PIN_GAP))
            && !taken_pins.iter().any(|p| overlaps(r, p, PIN_GAP))
    };
    let pin_clear_all = |r: &Bounds<f32>, anchor: Pt, taken_pins: &[Bounds<f32>]| -> bool {
        pin_clear_labels(r, anchor, taken_pins) && obs.pin_clears_hulls(r, true)
    };

    for (group_idx, group) in groups.iter().enumerate() {
        if expanded_group_set.contains(&group_idx) {
            continue;
        }
        if placed_pins.len() >= MAX_COMPACT_PINS {
            break;
        }
        if group.anchor.x < ANCHOR_VISIBLE_MARGIN
            || group.anchor.x > room.0 - ANCHOR_VISIBLE_MARGIN
            || group.anchor.y < ANCHOR_VISIBLE_MARGIN
            || group.anchor.y > room.1 - ANCHOR_VISIBLE_MARGIN
        {
            continue;
        }
        let screen = group.members[group.lead_idx];
        let pw = group.pin_w;
        let ph = PIN_HEIGHT;
        let pref_x = group.pin_pref.origin.x;
        let pref_y = group.pin_pref.origin.y;
        let pin_max_x = (limits.max_x - pw).max(limits.min_x);
        let pin_max_y = (limits.bottom - ph).max(limits.top);

        let pref_rect = Bounds {
            origin: point(
                pref_x.clamp(limits.min_x, pin_max_x),
                pref_y.clamp(limits.top, pin_max_y),
            ),
            size: size(pw, ph),
        };
        // Strictly prefer spots clearing EVERY block hull, bridge hull, label,
        // expanded stand, and other pin. Only allow a non-block-free spot if
        // the scene has many densely packed stacks (> 4) so dense 8-stack test
        // scenes can still surface pins without covering any label or bridge.
        let found = if pin_clear_all(&pref_rect, group.anchor, &taken_pins) {
            Some(pref_rect)
        } else {
            search_local_offsets(
                (pref_x, pref_y),
                (pw, ph),
                (limits.min_x, pin_max_x),
                (limits.top, pin_max_y),
                PIN_DX,
                PIN_DY,
                &[],
                false,
                |cand| pin_clear_all(&cand, group.anchor, &taken_pins),
                |cx, cy| (cx - pref_x).hypot(cy - pref_y),
            )
            .or_else(|| {
                if groups.len() <= 4 {
                    return None;
                }
                search_local_offsets(
                    (pref_x, pref_y),
                    (pw, ph),
                    (limits.min_x, pin_max_x),
                    (limits.top, pin_max_y),
                    PIN_DX,
                    PIN_DY,
                    &[],
                    false,
                    |cand| {
                        pin_clear_labels(&cand, group.anchor, &taken_pins)
                            && obs.pin_clears_hulls(&cand, false)
                    },
                    |cx, cy| (cx - pref_x).hypot(cy - pref_y),
                )
            })
        };

        if let Some(rect) = found {
            taken_pins.push(rect);
            placed_pins.push(PlacedPin {
                rank: expanded_count + placed_pins.len(),
                screen,
                label: group.pin_label.clone(),
                emphasized: group.emphasized,
                at: group.at,
                anchor: group.anchor,
                rect,
            });
        }
    }

    (placed_pins, taken_pins)
}

#[allow(clippy::too_many_arguments)]
fn place_callouts(
    placed_expanded: &[PlacedScreen<'_>],
    input: &ScreenEmit<'_>,
    limits: ViewportLimits,
    obs: &SceneObstacles<'_>,
    taken_stands: &[Bounds<f32>],
    taken_pins: &[Bounds<f32>],
    measure: &dyn Measure,
) -> Vec<Option<PlacedCallout>> {
    let mut callout_rects: Vec<Bounds<f32>> = Vec::new();
    let mut placed_callouts: Vec<Option<PlacedCallout>> = Vec::with_capacity(placed_expanded.len());

    for item in placed_expanded {
        if input.suppress_callouts
            || input.orbiting
            || item.reveal < CALLOUT_REVEAL_MIN
            || !rect_inside(
                &item.frame,
                limits.min_x - 1.0,
                limits.top - 1.0,
                limits.max_x + 1.0,
                limits.bottom + 1.0,
            )
        {
            placed_callouts.push(None);
            continue;
        }
        let side = looks::block_side(input.scene, item.at);
        let fn_color = input.colors.part_color(side);
        let mut pieces = if let Some(cap) = item
            .screen
            .caption
            .as_deref()
            .filter(|s| !s.trim().is_empty())
        {
            vec![
                Piece::plain(&cap.to_lowercase(), input.colors.text, NOTE_SIZE),
                Piece::plain(&item.screen.place, input.colors.accent, PLACE_SIZE)
                    .mono()
                    .on_new_row(),
            ]
        } else {
            let verb = match item.screen.kind {
                ArtifactKind::UiScreen => "runs from this screen",
                ArtifactKind::Plot => "draws this chart",
                ArtifactKind::Table => "produces this table",
                ArtifactKind::Diagram => "shows this diagram",
            };
            vec![
                Piece::plain(&item.screen.function_name, fn_color, NOTE_SIZE).mono(),
                Piece::plain(verb, input.colors.text, NOTE_SIZE),
                Piece::plain(&item.screen.place, input.colors.accent, PLACE_SIZE)
                    .mono()
                    .on_new_row(),
            ]
        };
        if item.screen.out_of_date {
            pieces
                .push(Piece::plain(OUT_OF_DATE_NOTE, input.colors.warning, NOTE_SIZE).on_new_row());
        }
        let callout_clear = |r: Bounds<f32>| -> bool {
            if !rect_inside(&r, limits.min_x, limits.top, limits.max_x, limits.bottom) {
                return false;
            }
            if obs.definitely_blocked(&r) {
                return false;
            }
            if taken_stands.iter().any(|s| overlaps(&r, s, SCREEN_GAP)) {
                return false;
            }
            if taken_pins.iter().any(|p| overlaps(&r, p, PIN_GAP)) {
                return false;
            }
            if callout_rects.iter().any(|c| overlaps(&r, c, CALLOUT_GAP)) {
                return false;
            }
            obs.is_clear(&r, &inflated(&r, BLOCK_PAD))
        };

        // Try default callout width first; if the card sits near a viewport
        // edge (leaving a narrower clean margin right beside it), also try a
        // slightly tighter wrap width so the callout stays tucked next to the
        // card instead of disappearing or detaching across the canvas.
        let right_margin =
            (limits.max_x - (item.frame.origin.x + item.frame.size.width + 20.0)).max(0.0);
        let left_margin = (item.frame.origin.x - limits.min_x - 20.0).max(0.0);
        let narrow_margin = right_margin.min(left_margin);
        let alt_w = narrow_margin.clamp(140.0, CALLOUT_MAX_W);
        let try_widths: &[f32] = if narrow_margin >= 130.0 && alt_w < CALLOUT_MAX_W - 12.0 {
            &[CALLOUT_MAX_W, alt_w]
        } else {
            &[CALLOUT_MAX_W]
        };

        let mut chosen: Option<(Laid, Bounds<f32>, bool)> = None;
        for &max_w in try_widths {
            let laid = lay_out(&pieces, max_w, NOTE_HEIGHT, measure);
            let (cw, ch) = laid.size();
            if let Some((bounds, on_left)) = find_adjacent_callout_place(
                item.frame,
                (cw, ch),
                MAX_CALLOUT_DIST,
                &callout_clear,
                &|from, to| obs.crossed_blocks_length(from, to),
                taken_stands,
            ) {
                chosen = Some((laid, bounds, on_left));
                break;
            }
        }
        if let Some((mut laid, bounds, on_left)) = chosen {
            if on_left {
                laid.align_right();
            }
            callout_rects.push(bounds);
            placed_callouts.push(Some(PlacedCallout {
                pieces,
                laid,
                bounds,
                on_left,
            }));
        } else {
            placed_callouts.push(None);
        }
    }

    placed_callouts
}

/// Computes the complete overlap-free visual layout (expanded cards, compact
/// 3D pins, and side callouts) for `emit_screens`.
pub(super) fn compute_visual_layout<'a>(
    ops: &[DrawOp],
    input: &ScreenEmit<'a>,
    measure: &dyn Measure,
) -> VisualLayout<'a> {
    let local_note = if input
        .active
        .iter()
        .all(|(s, _)| s.kind == ArtifactKind::UiScreen)
    {
        LOCAL_NOTE
    } else {
        VISUALS_LOCAL_NOTE
    };
    let local_w = measure.width(local_note, NOTE_SIZE, FontWeight::NORMAL, false);
    let local_h = NOTE_HEIGHT;
    let local_x = (input.room.0 - LOCAL_MARGIN - local_w).max(SCREEN_EDGE);
    let local_y = (input.row_bounds.origin.y - local_h - 10.0)
        .min(input.room.1 - local_h - SCREEN_EDGE)
        .max(input.line_bounds.origin.y + input.line_bounds.size.height + 12.0);
    let local_bounds = Bounds {
        origin: point(local_x, local_y),
        size: size(local_w, local_h),
    };

    let hard_exclusions = collect_hard_exclusions(
        ops,
        input.line_bounds,
        input.row_bounds,
        input.story_exclusion,
        input.headline_exclusion,
        measure,
    );
    let label_exclusions = collect_label_exclusions(ops, measure);
    let limits = compute_limits(input.room, input.row_bounds, input.story_exclusion);
    let mut obs = SceneObstacles::build(
        input.scene,
        input.view,
        input.room,
        ops,
        &hard_exclusions,
        (!input.suppress_local_note).then_some(&local_bounds),
        input.block_hulls,
        input.bridge_hulls,
        if input.orbiting { 2.0 } else { NAME_PAD },
        measure,
    );

    let groups = group_visual_stacks(input, limits, measure);
    let (dense, expand_plan) = plan_visual_hierarchy(&groups, input);
    let (placed_expanded, expanded_group_set, taken_stands) = place_expanded_cards(
        &groups,
        dense,
        &expand_plan,
        input,
        limits,
        &hard_exclusions,
        &mut obs,
    );
    let (placed_pins, taken_pins) = place_compact_pins(
        &groups,
        dense,
        &expanded_group_set,
        placed_expanded.len(),
        limits,
        &hard_exclusions,
        &label_exclusions,
        &obs,
        &taken_stands,
        input.room,
    );
    let placed_callouts = if placed_expanded.is_empty() && placed_pins.is_empty() {
        Vec::new()
    } else {
        place_callouts(
            &placed_expanded,
            input,
            limits,
            &obs,
            &taken_stands,
            &taken_pins,
            measure,
        )
    };

    VisualLayout {
        local_note,
        local_bounds,
        limits,
        placed_expanded,
        placed_pins,
        placed_callouts,
    }
}
