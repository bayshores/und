//! Shared 3D geometry assembly for `build_parts`, `layout_general`, and `layout_notebook`.

use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet};

use crate::model::{Node, NodeKind};
use crate::parts::PartKind;
use crate::requests::CodePlace;
use crate::view::GraphIndex;

use super::{
    lines_of, BlockRef, BlockSize, Box3, Draft, GeneralGroup, GroundSide, PartsBlock, PartsBridge,
    PartsGround, PartsScene, PartsSlab, SlabDraft, SlabRef, BLOCK_DEPTH, BLOCK_GAP, BLOCK_WIDTH,
    BRIDGE_HEIGHT, BRIDGE_WIDTH, GAP, GENERAL_MAX_BRIDGES, GROUND_GAP_X, GROUND_MARGIN,
    GROUND_THICKNESS, LANE_GAP, MAX_BRIDGES_PER_BLOCK, ROW_GAP, SLAB_DEPTH, SLAB_GAP, SLAB_HEIGHT,
    SLAB_PAD,
};

pub(super) struct GroundInput<'a> {
    pub(super) part: usize,
    pub(super) general: Option<(&'a str, PartKind, &'a [usize])>,
    pub(super) draft: &'a Draft,
}

impl<'a> GroundInput<'a> {
    pub(super) fn for_group(group: &'a GeneralGroup, draft: &'a Draft) -> Self {
        Self {
            part: group.part,
            general: Some((group.name.as_str(), group.kind, group.files.as_slice())),
            draft,
        }
    }
}

pub(super) struct BridgeSpec {
    pub(super) answer_pos: usize,
    pub(super) from_file: usize,
    pub(super) from_node: usize,
    pub(super) to_file: usize,
    pub(super) to_node: usize,
    pub(super) method: Option<String>,
    pub(super) path: String,
    pub(super) from: CodePlace,
    pub(super) to: CodePlace,
}

pub(super) struct GeneralBridge {
    pub(super) from_file: usize,
    pub(super) from_group: usize,
    pub(super) from_node: usize,
    pub(super) to_file: usize,
    pub(super) to_group: usize,
    pub(super) to_node: usize,
    pub(super) weight: usize,
}

pub(super) struct GeneralBridgeSpec {
    pub(super) sender_pos: usize,
    pub(super) answer_pos: usize,
    pub(super) from_file: usize,
    pub(super) from_node: usize,
    pub(super) to_file: usize,
    pub(super) to_node: usize,
    pub(super) path: String,
    pub(super) from: CodePlace,
    pub(super) to: CodePlace,
}

pub(super) fn cap_general_bridges(
    nodes: &[Node],
    mut cands: Vec<GeneralBridge>,
) -> (Vec<GeneralBridge>, usize) {
    cands.sort_by_key(|c| {
        (
            Reverse(c.weight),
            nodes[c.from_file].id.as_str(),
            nodes[c.to_file].id.as_str(),
        )
    });
    let total = cands.len();
    let mut chosen = Vec::new();
    let mut per_target: BTreeMap<usize, usize> = BTreeMap::new();
    for cand in cands {
        if chosen.len() >= GENERAL_MAX_BRIDGES {
            break;
        }
        let count = per_target.entry(cand.to_node).or_default();
        if *count < MAX_BRIDGES_PER_BLOCK {
            *count += 1;
            chosen.push(cand);
        }
    }
    let left_out = total.saturating_sub(chosen.len());
    (chosen, left_out)
}

pub(super) fn general_first_rank(chosen: &[GeneralBridge]) -> BTreeMap<usize, usize> {
    let mut first_rank: BTreeMap<usize, usize> = BTreeMap::new();
    for (rank, cand) in chosen.iter().enumerate().rev() {
        first_rank.insert(cand.to_node, rank);
        first_rank.insert(cand.to_file, rank);
        first_rank.insert(cand.from_node, rank);
        first_rank.insert(cand.from_file, rank);
    }
    first_rank
}

fn bridge_target_name(nodes: &[Node], to_file: usize, to_node: usize) -> String {
    if to_node != to_file {
        nodes[to_node].name.clone()
    } else {
        let p = nodes[to_file].path.as_deref().unwrap_or(&nodes[to_file].id);
        p.rsplit('/').next().unwrap_or(p).to_string()
    }
}

pub(super) fn build_general_bridge_specs(
    nodes: &[Node],
    groups: &[GeneralGroup],
    sender_idx: usize,
    group_to_answer_pos: &BTreeMap<usize, usize>,
    chosen: &[GeneralBridge],
) -> Vec<BridgeSpec> {
    chosen
        .iter()
        .filter_map(|cand| {
            let &answer_pos = group_to_answer_pos.get(&cand.to_group)?;
            Some(BridgeSpec {
                answer_pos,
                from_file: cand.from_file,
                from_node: cand.from_node,
                to_file: cand.to_file,
                to_node: cand.to_node,
                method: None,
                path: bridge_target_name(nodes, cand.to_file, cand.to_node),
                from: CodePlace {
                    part: groups[sender_idx].part,
                    file: cand.from_file,
                    function: (cand.from_node != cand.from_file).then_some(cand.from_node),
                    line: nodes[cand.from_node].start_line.unwrap_or(1),
                },
                to: CodePlace {
                    part: groups[cand.to_group].part,
                    file: cand.to_file,
                    function: (cand.to_node != cand.to_file).then_some(cand.to_node),
                    line: nodes[cand.to_node].start_line.unwrap_or(1),
                },
            })
        })
        .collect()
}

pub(super) fn build_general_bank_bridge_specs(
    nodes: &[Node],
    groups: &[GeneralGroup],
    group_to_sender_pos: &BTreeMap<usize, usize>,
    group_to_answer_pos: &BTreeMap<usize, usize>,
    chosen: &[GeneralBridge],
) -> Vec<GeneralBridgeSpec> {
    chosen
        .iter()
        .filter_map(|cand| {
            let &sender_pos = group_to_sender_pos.get(&cand.from_group)?;
            let &answer_pos = group_to_answer_pos.get(&cand.to_group)?;
            Some(GeneralBridgeSpec {
                sender_pos,
                answer_pos,
                from_file: cand.from_file,
                from_node: cand.from_node,
                to_file: cand.to_file,
                to_node: cand.to_node,
                path: bridge_target_name(nodes, cand.to_file, cand.to_node),
                from: CodePlace {
                    part: groups[cand.from_group].part,
                    file: cand.from_file,
                    function: (cand.from_node != cand.from_file).then_some(cand.from_node),
                    line: nodes[cand.from_node].start_line.unwrap_or(1),
                },
                to: CodePlace {
                    part: groups[cand.to_group].part,
                    file: cand.to_file,
                    function: (cand.to_node != cand.to_file).then_some(cand.to_node),
                    line: nodes[cand.to_node].start_line.unwrap_or(1),
                },
            })
        })
        .collect()
}

/// 2D-clustered assembly for `layout_general`: arranges sending grounds on the
/// back bank (`z = near`) and answering grounds on the front bank (`z <= gap_edge`),
/// keeps every ground in a compact 2D row/column footprint, and routes straight
/// non-crossing bridges across the central aisle (`GAP`).
#[allow(clippy::too_many_arguments)]
pub(super) fn assemble_general_scene(
    index: &GraphIndex,
    senders: &[GroundInput<'_>],
    answers: &[GroundInput<'_>],
    bridge_specs: &[GeneralBridgeSpec],
    first_rank: &BTreeMap<usize, usize>,
    left_out_bridges: usize,
) -> PartsScene {
    if senders.is_empty() {
        return PartsScene {
            grounds: Vec::new(),
            bridges: Vec::new(),
            left_out_bridges,
            other_requests: 0,
            left_out_features: 0,
        };
    }
    if answers.is_empty() {
        let rows = rows_of_ordered(index, senders[0].draft, first_rank, false);
        let width = content_width(&rows) + 2.0 * GROUND_MARGIN;
        let depth = ground_depth(rows.len());
        let ground = place_input_ground(
            index,
            &senders[0],
            GroundSide::Sends,
            rows,
            (0.0, width),
            (0.0, depth),
            |row| GROUND_MARGIN + row as f32 * (SLAB_DEPTH + ROW_GAP),
        );
        return PartsScene {
            grounds: vec![ground],
            bridges: Vec::new(),
            left_out_bridges,
            other_requests: 0,
            left_out_features: 0,
        };
    }

    let sender_count = senders.len();

    // 1. Place answering grounds side by side along `x`, flush along the gap
    //    edge (`z = gap_edge`). Rows are already shaped into a compact 2D grid
    //    by `layout_general`, so we preserve those explicit rows directly.
    let answer_rows: Vec<Vec<Vec<SlabDraft>>> = answers
        .iter()
        .map(|ans| rows_of_ordered(index, ans.draft, first_rank, false))
        .collect();
    let gap_edge = answer_rows
        .iter()
        .map(|rows| ground_depth(rows.len()))
        .fold(0.0_f32, f32::max);

    let mut answer_grounds: Vec<PartsGround> = Vec::with_capacity(answers.len());
    let mut x = 0.0_f32;
    for (ans, rows) in answers.iter().zip(answer_rows) {
        let width = content_width(&rows) + 2.0 * GROUND_MARGIN;
        let depth = ground_depth(rows.len());
        let ground = place_input_ground(
            index,
            ans,
            GroundSide::Answers,
            rows,
            (x, width),
            (gap_edge - depth, depth),
            |row| gap_edge - GROUND_MARGIN - SLAB_DEPTH - row as f32 * (SLAB_DEPTH + ROW_GAP),
        );
        answer_grounds.push(ground);
        x += width + GROUND_GAP_X;
    }
    let answer_span_right = (x - GROUND_GAP_X).max(0.0);

    // 2. Map each bridge spec to its landing block on row 0 of an answering
    //    ground so bridges cross only open aisle air without intersecting blocks.
    let mut to_blocks: BTreeMap<BlockRef, Vec<usize>> = BTreeMap::new();
    for (idx, spec) in bridge_specs.iter().enumerate() {
        let Some(ans_ground) = answer_grounds.get(spec.answer_pos) else {
            continue;
        };
        let found = ans_ground.slabs.iter().enumerate().find_map(|(s, slab)| {
            if slab.file != spec.to_file || slab.row != 0 {
                return None;
            }
            let b = slab
                .blocks
                .iter()
                .position(|block| block.node == spec.to_node)
                .unwrap_or(0);
            (!slab.blocks.is_empty()).then_some(BlockRef {
                ground: sender_count + spec.answer_pos,
                slab: s,
                block: b,
            })
        });
        if let Some(block_ref) = found {
            to_blocks.entry(block_ref).or_default().push(idx);
        }
    }

    let mut lanes: Vec<(usize, BlockRef, f32)> = Vec::new();
    for (block, indices) in to_blocks {
        let ans_idx = block.ground - sender_count;
        let area = answer_grounds[ans_idx].slabs[block.slab].blocks[block.block].area;
        let count = indices.len() as f32;
        let filled = count * BRIDGE_WIDTH + (count - 1.0) * LANE_GAP;
        let mut lane_x = area.x + (area.width - filled) / 2.0;
        for idx in indices {
            lanes.push((idx, block, lane_x));
            lane_x += BRIDGE_WIDTH + LANE_GAP;
        }
    }
    lanes.sort_by(|a, b| a.2.total_cmp(&b.2));

    // 3. Measure and horizontally position the sending bank (`1..=3` grounds)
    //    directly across the aisle from their target bridge lanes.
    let sender_rows: Vec<Vec<Vec<SlabDraft>>> = senders
        .iter()
        .map(|s| rows_of_ordered(index, s.draft, first_rank, false))
        .collect();
    let mut sender_widths: Vec<f32> = Vec::with_capacity(sender_count);
    let mut sender_xs: Vec<f32> = Vec::with_capacity(sender_count);

    for (i, rows) in sender_rows.iter().enumerate() {
        let natural_w = content_width(rows) + 2.0 * GROUND_MARGIN;
        let my_lanes: Vec<f32> = lanes
            .iter()
            .filter(|(idx, _, _)| bridge_specs[*idx].sender_pos == i)
            .map(|&(_, _, lx)| lx)
            .collect();
        let (width, desired_center) = if my_lanes.is_empty() {
            let slot = if sender_count == 1 {
                answer_span_right / 2.0
            } else {
                answer_span_right * (i as f32 + 0.5) / sender_count as f32
            };
            (natural_w, slot)
        } else {
            let low = my_lanes.iter().copied().fold(f32::INFINITY, f32::min);
            let high = my_lanes
                .iter()
                .map(|lx| lx + BRIDGE_WIDTH)
                .fold(f32::NEG_INFINITY, f32::max);
            let span_w = (high - low) + 2.0 * GROUND_MARGIN;
            let max_expanded = if sender_count == 1 {
                natural_w.max(span_w)
            } else {
                natural_w.max(span_w.min(natural_w + 180.0))
            };
            (max_expanded, (low + high) / 2.0)
        };
        sender_widths.push(width);
        sender_xs.push(desired_center - width / 2.0);
    }

    // Keep multiple sending grounds cleanly separated by `GROUND_GAP_X` and
    // balanced over the answering bank.
    if sender_count >= 2 {
        for i in 1..sender_count {
            let min_x = sender_xs[i - 1] + sender_widths[i - 1] + GROUND_GAP_X;
            if sender_xs[i] < min_x {
                sender_xs[i] = min_x;
            }
        }
        let bank_left = sender_xs[0];
        let bank_right = sender_xs[sender_count - 1] + sender_widths[sender_count - 1];
        let bank_mid = (bank_left + bank_right) / 2.0;
        let ans_mid = answer_span_right / 2.0;
        let shift = (ans_mid - bank_mid).clamp(-120.0, 120.0);
        // Apply centering shift only if it doesn't reduce the number of
        // bridges landing cleanly on their sending ground.
        let count_hits = |delta: f32| -> usize {
            lanes
                .iter()
                .filter(|&&(idx, _, lx)| {
                    let s = bridge_specs[idx].sender_pos;
                    let left = sender_xs[s] + delta + GROUND_MARGIN - 0.5;
                    let right = sender_xs[s] + delta + sender_widths[s] - GROUND_MARGIN + 0.5;
                    lx >= left && lx + BRIDGE_WIDTH <= right
                })
                .count()
        };
        if count_hits(shift) >= count_hits(0.0) {
            for sx in &mut sender_xs {
                *sx += shift;
            }
        }
    }

    let near = gap_edge + GAP;
    let mut grounds: Vec<PartsGround> = Vec::with_capacity(sender_count + answer_grounds.len());
    for ((sender, rows), (&sx, &sw)) in senders
        .iter()
        .zip(sender_rows)
        .zip(sender_xs.iter().zip(sender_widths.iter()))
    {
        let depth = ground_depth(rows.len());
        let ground = place_input_ground(
            index,
            sender,
            GroundSide::Sends,
            rows,
            (sx, sw),
            (near, depth),
            |row| near + GROUND_MARGIN + row as f32 * (SLAB_DEPTH + ROW_GAP),
        );
        grounds.push(ground);
    }
    grounds.extend(answer_grounds);

    // 4. Emit only bridges that start cleanly on their sending ground's front
    //    edge and land unobstructed on their target block's gap-facing wall.
    let mut bridges = Vec::with_capacity(lanes.len());
    let mut dropped_bridges = 0usize;
    for (idx, to_block, lane_x) in lanes {
        let spec = &bridge_specs[idx];
        let from_ground = &grounds[spec.sender_pos];
        let left_bound = from_ground.area.x + GROUND_MARGIN - 0.5;
        let right_bound = from_ground.area.x + from_ground.area.width - GROUND_MARGIN + 0.5;
        if lane_x < left_bound || lane_x + BRIDGE_WIDTH > right_bound {
            dropped_bridges += 1;
            continue;
        }
        let Some(from_slab) = from_ground
            .slabs
            .iter()
            .position(|slab| slab.file == spec.from_file)
        else {
            dropped_bridges += 1;
            continue;
        };
        let from_block = from_ground.slabs[from_slab]
            .blocks
            .iter()
            .position(|block| block.node == spec.from_node)
            .map(|block| BlockRef {
                ground: spec.sender_pos,
                slab: from_slab,
                block,
            });
        let end = grounds[to_block.ground].slabs[to_block.slab].blocks[to_block.block].area;
        let start_z = end.z + end.depth;
        bridges.push(PartsBridge {
            method: None,
            path: spec.path.clone(),
            from: spec.from.clone(),
            to: spec.to.clone(),
            from_slab: SlabRef {
                ground: spec.sender_pos,
                slab: from_slab,
            },
            from_block,
            to_block,
            area: Box3 {
                x: lane_x,
                y: SLAB_HEIGHT,
                z: start_z,
                width: BRIDGE_WIDTH,
                height: BRIDGE_HEIGHT,
                depth: near + GROUND_MARGIN - start_z,
            },
        });
    }

    let mut scene = PartsScene {
        grounds,
        bridges,
        left_out_bridges: left_out_bridges + dropped_bridges,
        other_requests: 0,
        left_out_features: 0,
    };
    let left = scene
        .grounds
        .iter()
        .map(|ground| ground.area.x)
        .fold(f32::INFINITY, f32::min);
    scene.shift_x(-left);
    scene
}

/// Shared 3D geometry assembly for `build_parts`, `layout_general`, and
/// `layout_notebook`: packs rows, lays out answering grounds side-by-side
/// along `x`, routes bridge lanes across `GAP`, centers the sending ground,
/// emits `PartsBridge` boxes, and shifts the scene to start at `x = 0`.
#[allow(clippy::too_many_arguments)]
pub(super) fn assemble_parts_scene(
    index: &GraphIndex,
    sender: GroundInput<'_>,
    answers: &[GroundInput<'_>],
    bridge_specs: &[BridgeSpec],
    first_rank: &BTreeMap<usize, usize>,
    preserve_sender_block_order: bool,
    left_out_bridges: usize,
    other_requests: usize,
) -> PartsScene {
    if answers.is_empty() {
        let rows = pack_rows(
            rows_of_ordered(index, sender.draft, first_rank, preserve_sender_block_order),
            0.0,
        );
        let width = content_width(&rows) + 2.0 * GROUND_MARGIN;
        let depth = ground_depth(rows.len());
        let ground = place_input_ground(
            index,
            &sender,
            GroundSide::Sends,
            rows,
            (0.0, width),
            (0.0, depth),
            |row| GROUND_MARGIN + row as f32 * (SLAB_DEPTH + ROW_GAP),
        );
        return PartsScene {
            grounds: vec![ground],
            bridges: Vec::new(),
            left_out_bridges,
            other_requests,
            left_out_features: 0,
        };
    }

    let answer_rows: Vec<Vec<Vec<SlabDraft>>> = answers
        .iter()
        .map(|ans| pack_rows(rows_of_ordered(index, ans.draft, first_rank, false), 0.0))
        .collect();
    let gap_edge = answer_rows
        .iter()
        .map(|rows| ground_depth(rows.len()))
        .fold(0.0, f32::max);

    let mut grounds: Vec<PartsGround> = Vec::with_capacity(answers.len() + 1);
    let mut x = 0.0_f32;
    for (ans, rows) in answers.iter().zip(answer_rows) {
        let width = content_width(&rows) + 2.0 * GROUND_MARGIN;
        let depth = ground_depth(rows.len());
        let ground = place_input_ground(
            index,
            ans,
            GroundSide::Answers,
            rows,
            (x, width),
            (gap_edge - depth, depth),
            |row| gap_edge - GROUND_MARGIN - SLAB_DEPTH - row as f32 * (SLAB_DEPTH + ROW_GAP),
        );
        grounds.push(ground);
        x += width + GROUND_GAP_X;
    }
    let answer_span_right = (x - GROUND_GAP_X).max(0.0);

    // Map each bridge spec to its landing block on an answering ground.
    // Final ground indices are offset by +1 because the sending ground is inserted at 0.
    let mut to_blocks: BTreeMap<BlockRef, Vec<usize>> = BTreeMap::new();
    for (idx, spec) in bridge_specs.iter().enumerate() {
        let Some(ans_ground) = grounds.get(spec.answer_pos) else {
            continue;
        };
        let found = ans_ground.slabs.iter().enumerate().find_map(|(s, slab)| {
            if slab.file != spec.to_file {
                return None;
            }
            let b = slab
                .blocks
                .iter()
                .position(|block| block.node == spec.to_node)
                .unwrap_or(0);
            (!slab.blocks.is_empty()).then_some(BlockRef {
                ground: spec.answer_pos + 1,
                slab: s,
                block: b,
            })
        });
        if let Some(block_ref) = found {
            to_blocks.entry(block_ref).or_default().push(idx);
        }
    }

    let mut lanes: Vec<(usize, BlockRef, f32)> = Vec::new();
    for (block, indices) in to_blocks {
        let area = grounds[block.ground - 1].slabs[block.slab].blocks[block.block].area;
        let count = indices.len() as f32;
        let filled = count * BRIDGE_WIDTH + (count - 1.0) * LANE_GAP;
        let mut lane_x = area.x + (area.width - filled) / 2.0;
        for idx in indices {
            lanes.push((idx, block, lane_x));
            lane_x += BRIDGE_WIDTH + LANE_GAP;
        }
    }
    lanes.sort_by(|a, b| a.2.total_cmp(&b.2));

    let (lane_low, lane_high) = if lanes.is_empty() {
        (0.0_f32, answer_span_right)
    } else {
        (
            lanes.iter().map(|l| l.2).fold(f32::INFINITY, f32::min),
            lanes
                .iter()
                .map(|l| l.2 + BRIDGE_WIDTH)
                .fold(f32::NEG_INFINITY, f32::max),
        )
    };
    let min_bridge_width = if lanes.is_empty() {
        0.0
    } else {
        lane_high - lane_low
    };
    let send_rows = pack_rows(
        rows_of_ordered(index, sender.draft, first_rank, preserve_sender_block_order),
        min_bridge_width,
    );
    let send_width = content_width(&send_rows).max(min_bridge_width) + 2.0 * GROUND_MARGIN;
    let middle = (lane_low + lane_high) / 2.0;
    let near = gap_edge + GAP;
    let send_depth = ground_depth(send_rows.len());
    let send_ground = place_input_ground(
        index,
        &sender,
        GroundSide::Sends,
        send_rows,
        (middle - send_width / 2.0, send_width),
        (near, send_depth),
        |row| near + GROUND_MARGIN + row as f32 * (SLAB_DEPTH + ROW_GAP),
    );
    grounds.insert(0, send_ground);

    let mut bridges = Vec::with_capacity(lanes.len());
    for (idx, to_block, lane_x) in lanes {
        let spec = &bridge_specs[idx];
        let Some(from_slab) = grounds[0]
            .slabs
            .iter()
            .position(|slab| slab.file == spec.from_file)
        else {
            continue;
        };
        let from_block = grounds[0].slabs[from_slab]
            .blocks
            .iter()
            .position(|block| block.node == spec.from_node)
            .map(|block| BlockRef {
                ground: 0,
                slab: from_slab,
                block,
            });
        let end = grounds[to_block.ground].slabs[to_block.slab].blocks[to_block.block].area;
        let start_z = end.z + end.depth;
        bridges.push(PartsBridge {
            method: spec.method.clone(),
            path: spec.path.clone(),
            from: spec.from.clone(),
            to: spec.to.clone(),
            from_slab: SlabRef {
                ground: 0,
                slab: from_slab,
            },
            from_block,
            to_block,
            area: Box3 {
                x: lane_x,
                y: SLAB_HEIGHT,
                z: start_z,
                width: BRIDGE_WIDTH,
                height: BRIDGE_HEIGHT,
                depth: near + GROUND_MARGIN - start_z,
            },
        });
    }

    let mut scene = PartsScene {
        grounds,
        bridges,
        left_out_bridges,
        other_requests,
        left_out_features: 0,
    };
    // Like the Stack, the picture starts at `x = 0`.
    let left = scene
        .grounds
        .iter()
        .map(|ground| ground.area.x)
        .fold(f32::INFINITY, f32::min);
    scene.shift_x(-left);
    scene
}

fn place_input_ground(
    index: &GraphIndex,
    input: &GroundInput<'_>,
    side: GroundSide,
    rows: Vec<Vec<SlabDraft>>,
    across: (f32, f32),
    along: (f32, f32),
    row_z: impl Fn(usize) -> f32,
) -> PartsGround {
    let mut ground = place_ground(
        index,
        (input.part, side),
        input.draft,
        rows,
        across,
        along,
        row_z,
    );
    if let Some((name, kind, files)) = input.general {
        ground.name = name.to_string();
        ground.kind = kind;
        let shown: BTreeSet<usize> = ground.slabs.iter().map(|s| s.file).collect();
        ground.quiet_files = files.iter().filter(|f| !shown.contains(f)).count();
    }
    ground
}

fn slab_width(blocks: usize) -> f32 {
    let blocks = blocks.max(1) as f32;
    blocks * BLOCK_WIDTH + (blocks - 1.0) * BLOCK_GAP + 2.0 * SLAB_PAD
}

fn row_width(row: &[SlabDraft]) -> f32 {
    row.iter()
        .map(|slab| slab_width(slab.blocks.len()))
        .sum::<f32>()
        + row.len().saturating_sub(1) as f32 * SLAB_GAP
}

fn content_width(rows: &[Vec<SlabDraft>]) -> f32 {
    rows.iter().map(|row| row_width(row)).fold(0.0, f32::max)
}

fn ground_depth(rows: usize) -> f32 {
    let rows = rows.max(1) as f32;
    rows * SLAB_DEPTH + (rows - 1.0) * ROW_GAP + 2.0 * GROUND_MARGIN
}

/// The slabs of a ground that fit, row by row from the gap. In a row, the
/// files with bridges come in the order of their first bridge, then the
/// others in the order of their paths. On a slab, blocks normally follow
/// their first bridge so bridges do not cross, then source order; when
/// `preserve_block_order` is true (e.g. Jupyter notebook pipelines), blocks
/// keep exact source/pipeline order on their slab.
fn rows_of_ordered(
    index: &GraphIndex,
    draft: &Draft,
    first_rank: &BTreeMap<usize, usize>,
    preserve_block_order: bool,
) -> Vec<Vec<SlabDraft>> {
    let path = |file: usize| index.nodes()[file].id.as_str();
    let rank = |node: usize| first_rank.get(&node).copied().unwrap_or(usize::MAX);
    let mut by_row: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for &file in draft.kept.keys() {
        by_row
            .entry(draft.rows.get(&file).copied().unwrap_or(0))
            .or_default()
            .push(file);
    }
    by_row
        .into_values()
        .map(|mut files| {
            files.sort_by_key(|&file| (rank(file), path(file)));
            files
                .into_iter()
                .map(|file| {
                    let mut blocks = draft.kept[&file].clone();
                    if preserve_block_order {
                        blocks.sort_by_key(|&node| draft.candidates[&node].order);
                    } else {
                        blocks.sort_by_key(|&node| (rank(node), draft.candidates[&node].order));
                    }
                    SlabDraft { file, blocks }
                })
                .collect()
        })
        .collect()
}

/// Lets short rows share one row where that makes the ground smaller.
/// The first row, of the files that send or answer, stays alone, so that
/// they keep nearest the gap. Each later row joins the one before it when
/// the ground's area, margin included, shrinks; the ground is never less
/// wide than `min_width`, the room its bridges need. The rows keep their
/// order, and so do the slabs in a row.
fn pack_rows(rows: Vec<Vec<SlabDraft>>, min_width: f32) -> Vec<Vec<SlabDraft>> {
    let area =
        |width: f32, rows: usize| (width.max(min_width) + 2.0 * GROUND_MARGIN) * ground_depth(rows);
    let mut packed: Vec<Vec<SlabDraft>> = Vec::new();
    for row in rows {
        let (count, width, added) = (packed.len(), content_width(&packed), row_width(&row));
        if let Some(last) = packed.last_mut().filter(|_| count >= 2) {
            let joined = row_width(last) + SLAB_GAP + added;
            if area(width.max(joined), count) < area(width.max(added), count + 1) {
                last.extend(row);
                continue;
            }
        }
        packed.push(row);
    }
    packed
}

/// Places a ground: `across` is its `x` and width, `along` its `z` and
/// depth, and `row_z` gives the `z` of the slabs of a row.
fn place_ground(
    index: &GraphIndex,
    (part, side): (usize, GroundSide),
    draft: &Draft,
    rows: Vec<Vec<SlabDraft>>,
    across: (f32, f32),
    along: (f32, f32),
    row_z: impl Fn(usize) -> f32,
) -> PartsGround {
    let (x0, width) = across;
    let mut slabs = Vec::new();
    for (row, slabs_of_row) in rows.into_iter().enumerate() {
        let z = row_z(row);
        let mut x = x0 + (width - row_width(&slabs_of_row)) / 2.0;
        for slab in slabs_of_row {
            let slab_w = slab_width(slab.blocks.len());
            let mut blocks: Vec<PartsBlock> = slab
                .blocks
                .iter()
                .enumerate()
                .map(|(number, &node)| {
                    let candidate = &draft.candidates[&node];
                    let lines = lines_of(index, node);
                    let size = BlockSize::of_lines(lines);
                    PartsBlock {
                        node,
                        role: candidate.role,
                        lines,
                        size,
                        starts: false,
                        requests: candidate.linked,
                        marks: candidate.marks.clone(),
                        area: Box3 {
                            x: x + SLAB_PAD + number as f32 * (BLOCK_WIDTH + BLOCK_GAP),
                            y: SLAB_HEIGHT,
                            z: z + SLAB_PAD,
                            width: BLOCK_WIDTH,
                            height: size.height(),
                            depth: BLOCK_DEPTH,
                        },
                    }
                })
                .collect();
            if draft.starts.contains(&slab.file) {
                let main = blocks.iter().position(|block| {
                    block.node != slab.file
                        && index.nodes()[block.node].kind == NodeKind::Function
                        && index.nodes()[block.node].name == "main"
                });
                let first =
                    (0..blocks.len()).min_by_key(|&b| draft.candidates[&blocks[b].node].order);
                if let Some(start) = main.or(first) {
                    blocks[start].starts = true;
                }
            }
            slabs.push(PartsSlab {
                file: slab.file,
                row,
                blocks,
                left_out_functions: draft.left_out.get(&slab.file).copied().unwrap_or(0),
                drawn: true,
                side,
                area: Box3 {
                    x,
                    y: 0.0,
                    z,
                    width: slab_w,
                    height: SLAB_HEIGHT,
                    depth: SLAB_DEPTH,
                },
            });
            x += slab_w + SLAB_GAP;
        }
    }
    let (kind, name) = index
        .parts()
        .get(part)
        .map(|info| (info.kind, info.name.clone()))
        .unwrap_or((PartKind::Code, "project".to_string()));
    let mattering: BTreeSet<usize> = draft.candidates.values().map(|c| c.file).collect();
    PartsGround {
        part,
        kind,
        name,
        side,
        slabs,
        quiet_files: if part < index.parts().len() {
            index
                .files_of_part(part)
                .iter()
                .filter(|file| !mattering.contains(file))
                .count()
        } else {
            0
        },
        left_out_functions: draft.left_out.values().sum(),
        feature: None,
        area: Box3 {
            x: x0,
            y: -GROUND_THICKNESS,
            z: along.0,
            width,
            height: GROUND_THICKNESS,
            depth: along.1,
        },
    }
}
