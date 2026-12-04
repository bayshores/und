//! The picture by feature (board B3): once a coding agent has found the
//! features of a project (`explain`), each feature becomes one long
//! ground, a strip, and the functions it covers stand on it as blocks in
//! one row. The server stays a ground of its own, and the bridges are the
//! same exact requests as in the exact picture (`layout_parts`).
//!
//! The axes are those of `layout_parts`: bridges run along `z`, the
//! strips lie at the larger `z` and the server across the gap at the
//! smaller `z`. A strip is long along `z`; its far end (the larger `z`)
//! holds the feature's name, then its blocks follow one behind the other
//! toward the gap. The strips lie side by side along `x`, the first in the
//! recipe's order at the back (the largest `x`). Every strip has the same
//! far end and the same near end, so the bridges cross one straight gap.
//!
//! A strip keeps room beside its blocks, at its smaller `x` (the side the
//! first camera sees), for the bridges that start on it. Each bridge runs
//! there, straight along `z`, from beside its sending block to the face of
//! the block that answers it. So that every bridge stays straight, the
//! blocks that answer stand across the gap from the strip their bridges
//! start on; the rest of the server is laid out as `build_parts` lays it.
//!
//! The agent chooses which features there are, which functions each one
//! covers and the recipe. Everything else is read from the exact map. This
//! file places the boxes and draws nothing.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use crate::explain::{Arrangement, Explained, Feature};
use crate::layout_parts::{
    build_parts, lines_of, sending_facts, BlockRef, BlockRole, BlockSize, Box3, DoesNotFit,
    GroundSide, PartsBlock, PartsBridge, PartsGround, PartsScene, PartsSlab, SlabRef, BLOCK_DEPTH,
    BLOCK_GAP, BLOCK_WIDTH, BRIDGE_HEIGHT, BRIDGE_WIDTH, GAP, GROUND_GAP_X, GROUND_MARGIN,
    GROUND_THICKNESS, LANE_GAP, ROW_GAP, SLAB_DEPTH, SLAB_GAP, SLAB_HEIGHT, SLAB_PAD,
};
use crate::model::{EdgeKind, NodeKind};
use crate::parts::PartKind;
use crate::requests::Requests;
use crate::view::GraphIndex;

/// The most strips in the picture. More features are counted in
/// `PartsScene::left_out_features`.
pub const MAX_STRIPS: usize = 8;
/// The most blocks on one strip. More are counted in
/// `PartsGround::left_out_functions`.
pub const MAX_BLOCKS_PER_STRIP: usize = 8;
/// The least room at the far end of a strip for the feature's name, which
/// the frame lays on the ground there. A longer name asks for more
/// (`FeatureArea::name_depth`).
pub const NAME_DEPTH: f32 = BLOCK_DEPTH;
/// Between two strips side by side.
pub const STRIP_GAP: f32 = 30.0;
/// The gap between two answering blocks side by side on one slab: wider
/// than between other blocks, so both names stay readable.
pub const HANDLER_GAP: f32 = 34.0;

/// One block before it is placed, with the file it is in.
#[derive(Debug, Clone, PartialEq)]
pub struct AreaBlock {
    pub file: usize,
    /// Its `area` is set by `place_feature_areas`.
    pub block: PartsBlock,
}

/// One feature before it is placed: which ground it is, and its blocks.
#[derive(Debug, Clone, PartialEq)]
pub struct FeatureArea {
    /// Its place in `Explained::features`.
    pub feature: usize,
    /// The part its blocks are in, for the ground's `part`, `kind` and
    /// `name`.
    pub part: usize,
    pub kind: PartKind,
    pub name: String,
    /// In order from the far end of the strip.
    pub blocks: Vec<AreaBlock>,
    /// Functions of the feature that did not fit.
    pub left_out_functions: usize,
    /// Room to keep free beside the blocks, along `x`, at the strip's
    /// smaller `x`. It starts at the strip's margin. 0 for none.
    pub aside: f32,
    /// The room its name needs at the far end, along `z`. Every strip
    /// gets the most any strip needs, at least `NAME_DEPTH`, so that they
    /// still share both ends.
    pub name_depth: f32,
}

/// Places one strip per area, side by side along `x`, the first area at
/// the back (the largest `x`). Every strip is as long as the one with the
/// most blocks, so they share both ends; their near end is at `z = 0`. On
/// a strip, the blocks stand in one row along `z`, each on a slab of its
/// own file that has no height and is not drawn, so that the slab still
/// says which file the block is in. The scene has no bridge.
///
/// This knows nothing of requests, sides or bridges, so a project with no
/// server is laid out with it too.
pub fn place_feature_areas(areas: &[FeatureArea]) -> PartsScene {
    place_areas(areas, true)
}

/// `place_feature_areas`, where with `shared_ends` false each area is only
/// as long as its own blocks need. The far ends still line up, so the
/// names of the features lie in one band that no block stands in, and
/// every block stands where it would on shared ends; only the near end of
/// an area with few blocks comes less far forward. A picture with no
/// bridges needs no shared near end, and a short feature then leaves no
/// empty ground in front of its blocks.
fn place_areas(areas: &[FeatureArea], shared_ends: bool) -> PartsScene {
    let most = areas
        .iter()
        .map(|area| area.blocks.len())
        .max()
        .unwrap_or(0);
    let name_depth = name_room(areas);
    let length = strip_length(most, name_depth);
    let mut grounds: Vec<PartsGround> = Vec::with_capacity(areas.len());
    let mut x = 0.0;
    // From the front, so that the first area ends up at the back.
    for area in areas.iter().rev() {
        let own = if shared_ends {
            length
        } else {
            strip_length(area.blocks.len(), name_depth)
        };
        let beside = if area.aside > 0.0 {
            area.aside + BLOCK_GAP
        } else {
            0.0
        };
        let width = 2.0 * GROUND_MARGIN + beside + BLOCK_WIDTH;
        let column_x = x + GROUND_MARGIN + beside;
        let slabs = area
            .blocks
            .iter()
            .enumerate()
            .map(|(number, placed)| {
                let z = length
                    - GROUND_MARGIN
                    - name_depth
                    - (number + 1) as f32 * BLOCK_DEPTH
                    - number as f32 * BLOCK_GAP;
                let mut block = placed.block.clone();
                block.area = Box3 {
                    x: column_x,
                    y: 0.0,
                    z,
                    width: BLOCK_WIDTH,
                    height: block.size.height(),
                    depth: BLOCK_DEPTH,
                };
                PartsSlab {
                    file: placed.file,
                    row: 0,
                    blocks: vec![block],
                    left_out_functions: 0,
                    drawn: false,
                    side: GroundSide::Sends,
                    area: Box3 {
                        x: column_x,
                        y: 0.0,
                        z,
                        width: BLOCK_WIDTH,
                        height: 0.0,
                        depth: BLOCK_DEPTH,
                    },
                }
            })
            .collect();
        grounds.push(PartsGround {
            part: area.part,
            kind: area.kind,
            name: area.name.clone(),
            // The side gives the blocks their color. In a project with no
            // server, the features are all there is: the one side.
            side: GroundSide::Sends,
            slabs,
            quiet_files: 0,
            left_out_functions: area.left_out_functions,
            feature: Some(area.feature),
            area: Box3 {
                x,
                y: -GROUND_THICKNESS,
                z: 0.0,
                width,
                height: GROUND_THICKNESS,
                depth: own,
            },
        });
        grounds.last_mut().expect("just pushed").area.z = length - own;
        x += width + STRIP_GAP;
    }
    grounds.reverse();
    PartsScene {
        grounds,
        bridges: Vec::new(),
        left_out_bridges: 0,
        other_requests: 0,
        left_out_features: 0,
    }
}

/// The room for the names at the far end of every strip: the most any
/// area asks for, at least `NAME_DEPTH`.
pub fn name_room(areas: &[FeatureArea]) -> f32 {
    areas
        .iter()
        .map(|area| area.name_depth)
        .fold(NAME_DEPTH, f32::max)
}

/// The length of a strip with `blocks` blocks and `name_depth` of room
/// for its name, along `z`.
fn strip_length(blocks: usize, name_depth: f32) -> f32 {
    let blocks = blocks.max(1) as f32;
    2.0 * GROUND_MARGIN + name_depth + blocks * BLOCK_DEPTH + (blocks - 1.0) * BLOCK_GAP
}

/// One feature that gets a strip, with the functions that stand on it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FeatureBlocks {
    /// Its place in `Explained::features`.
    pub feature: usize,
    /// Node indexes, in the order the functions are first reached.
    pub nodes: Vec<usize>,
    pub left_out_functions: usize,
}

/// The features in the order of the picture, from the back: the recipe's
/// `order`, each key once and only keys of stored features, then any
/// feature it does not name, in the stored order.
fn picture_order(explained: &Explained) -> Vec<usize> {
    let mut order: Vec<usize> = Vec::new();
    let mut seen = BTreeSet::new();
    let named = explained.recipe.order.iter().filter_map(|key| {
        explained
            .features
            .iter()
            .position(|feature| &feature.key == key)
    });
    for feature in named.chain(0..explained.features.len()) {
        if seen.insert(feature) {
            order.push(feature);
        }
    }
    order
}

/// Chooses the features that get a strip and the functions on each.
///
/// - At most `MAX_STRIPS` features, in `picture_order`; the count of the
///   others is returned beside them.
/// - A function id that is not in the map is skipped.
/// - A function that two strips cover stands on one: the recipe's `home`
///   when it names one of those strips, else the first of them in the
///   order of the picture.
/// - `may_stand(node, shown)` says whether a function gets a block;
///   `shown` is true when the recipe's `show` names it.
/// - On a strip, the functions come in the order they are first reached
///   (`reach_order`), at most `MAX_BLOCKS_PER_STRIP`; the rest are
///   counted.
pub(crate) fn feature_blocks(
    index: &GraphIndex,
    explained: &Explained,
    may_stand: impl Fn(usize, bool) -> bool,
) -> (Vec<FeatureBlocks>, usize) {
    let order = picture_order(explained);
    let placed = &order[..order.len().min(MAX_STRIPS)];
    let left_out_features = order.len() - placed.len();
    let node_of = |id: &str| {
        index.node_index(id).filter(|&node| {
            matches!(
                index.nodes()[node].kind,
                NodeKind::Function | NodeKind::Class | NodeKind::File
            )
        })
    };
    let covers: Vec<Vec<usize>> = placed
        .iter()
        .map(|&feature| {
            let mut seen = BTreeSet::new();
            explained.features[feature]
                .body
                .functions
                .iter()
                .filter_map(|id| node_of(id))
                .filter(|&node| seen.insert(node))
                .collect()
        })
        .collect();
    let mut home: BTreeMap<usize, usize> = BTreeMap::new();
    for (strip, nodes) in covers.iter().enumerate() {
        for &node in nodes {
            home.entry(node).or_insert(strip);
        }
    }
    for (id, key) in &explained.recipe.home {
        let Some(node) = node_of(id) else {
            continue;
        };
        let strip = placed
            .iter()
            .position(|&feature| &explained.features[feature].key == key);
        if let Some(strip) = strip.filter(|&strip| covers[strip].contains(&node)) {
            home.insert(node, strip);
        }
    }
    let shown: BTreeSet<usize> = explained
        .recipe
        .show
        .iter()
        .filter_map(|id| node_of(id))
        .collect();
    let calls = call_lists(index);
    let chosen = placed
        .iter()
        .enumerate()
        .map(|(strip, &feature)| {
            let standing: Vec<usize> = covers[strip]
                .iter()
                .copied()
                .filter(|node| home[node] == strip)
                .filter(|&node| may_stand(node, shown.contains(&node)))
                .collect();
            let mut nodes = reach_order(&calls, &standing);
            let left_out_functions = nodes.len().saturating_sub(MAX_BLOCKS_PER_STRIP);
            nodes.truncate(MAX_BLOCKS_PER_STRIP);
            FeatureBlocks {
                feature,
                nodes,
                left_out_functions,
            }
        })
        .collect();
    (chosen, left_out_features)
}

/// Who each function calls (or renders), in the order of the files' paths
/// and then of the lines.
fn call_lists(index: &GraphIndex) -> BTreeMap<usize, Vec<usize>> {
    let nodes = index.nodes();
    let place = |node: usize| {
        let file = index.file_of(node).unwrap_or(node);
        (
            nodes[file].id.as_str(),
            nodes[node].start_line.unwrap_or(0),
            nodes[node].id.as_str(),
        )
    };
    let mut calls: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for (edge, &(from, to)) in index.edges().iter().zip(index.edge_ends()) {
        if matches!(edge.kind, EdgeKind::Calls | EdgeKind::Renders) && from != to {
            calls.entry(from).or_default().push(to);
        }
    }
    for callees in calls.values_mut() {
        callees.sort_by_key(|&node| place(node));
        callees.dedup();
    }
    calls
}

/// `nodes` in the order they are first reached through calls: first the
/// ones no other of them reaches, in the given order (the agent's), then
/// what they call, step by step, so a caller comes before what it calls.
/// The calls may pass through functions that are not in `nodes`. Nodes
/// that only reach each other (a loop) follow in the given order.
fn reach_order(calls: &BTreeMap<usize, Vec<usize>>, nodes: &[usize]) -> Vec<usize> {
    let members: BTreeSet<usize> = nodes.iter().copied().collect();
    let reached_from = |start: usize| {
        let mut seen = BTreeSet::from([start]);
        let mut queue = VecDeque::from([start]);
        while let Some(node) = queue.pop_front() {
            for &next in calls.get(&node).into_iter().flatten() {
                if seen.insert(next) {
                    queue.push_back(next);
                }
            }
        }
        seen.remove(&start);
        seen
    };
    let mut reached_by_other: BTreeSet<usize> = BTreeSet::new();
    for &node in nodes {
        reached_by_other.extend(reached_from(node).intersection(&members));
    }
    let roots: Vec<usize> = nodes
        .iter()
        .copied()
        .filter(|node| !reached_by_other.contains(node))
        .collect();
    let mut order: Vec<usize> = Vec::with_capacity(nodes.len());
    let mut listed: BTreeSet<usize> = BTreeSet::new();
    let mut seen: BTreeSet<usize> = roots.iter().copied().collect();
    let mut queue: VecDeque<usize> = roots.into_iter().collect();
    while let Some(node) = queue.pop_front() {
        if members.contains(&node) && listed.insert(node) {
            order.push(node);
        }
        for &next in calls.get(&node).into_iter().flatten() {
            if seen.insert(next) {
                queue.push_back(next);
            }
        }
    }
    for &node in nodes {
        if listed.insert(node) {
            order.push(node);
        }
    }
    order
}

/// True when `feature` lists the request of `bridge`, written as
/// `METHOD /path` with each part that changes as `*`, as `explain` stores
/// it.
pub(crate) fn covers_request(feature: &Feature, bridge: &PartsBridge) -> bool {
    lists_request(feature, bridge.method.as_deref(), &bridge.path)
}

/// `covers_request` for a request given by its method (`None` when the
/// code does not say) and its address as the route writes it.
pub(crate) fn lists_request(feature: &Feature, method: Option<&str>, path_in_route: &str) -> bool {
    feature.body.requests.iter().any(|request| {
        let Some((listed, path)) = request.split_once(' ') else {
            return false;
        };
        path == path_in_route && method.is_none_or(|own| own.eq_ignore_ascii_case(listed))
    })
}

/// A bridge of the exact picture and the strip it starts on.
#[derive(Debug, Clone, Copy)]
struct Start {
    /// Its place in the exact picture's `bridges`.
    bridge: usize,
    strip: usize,
    /// The sending block's place on the strip, when it has one.
    block: Option<usize>,
}

/// Lays out the project in `index` by the features in `explained`: one
/// strip per feature on the sending side, the answering grounds across
/// the gap, and a bridge for each linked request of the exact picture
/// (`build_parts`, whose answer for a project that does not fit is
/// returned as it is).
///
/// - A strip holds the functions its feature covers that are on the
///   exact picture's sending ground, or that the recipe's `show` names and
///   are in the sending part. A function in no feature gets no block.
/// - Each block keeps the exact facts of `build_parts`: role, lines, size,
///   start, requests and marks.
/// - A feature with no function on the sending side still gets its strip,
///   with no block on it.
/// - A bridge starts beside the block of its sending function, on the
///   strip that function stands on, whichever feature lists the request.
///   When that function has no block, it starts on the first strip whose
///   feature lists the request and that has a block; with none, it is
///   left out.
/// - A block that answers stands across from one strip: the one with the
///   most bridges to it, of two the one further back. Bridges to it from
///   other strips are left out, so that no bridge bends or crosses.
/// - When the bridges to two answering parts would put their grounds on
///   top of each other, the part with fewer bridges loses its bridges and
///   lies beside the others.
/// - Left out bridges are counted in `left_out_bridges`, left out
///   features in `left_out_features`.
///
/// `name_depth` says how much room, along `z`, a feature's name needs at
/// the far end of its strip; core cannot measure text, so the caller
/// does. `|_| NAME_DEPTH` keeps the least room.
///
/// All three arrangements of the recipe are laid out as strips for now:
/// islands and building come with step 4. The same input gives the same
/// scene every time.
pub fn build_feature_strips(
    index: &GraphIndex,
    requests: &Requests,
    explained: &Explained,
    name_depth: &dyn Fn(&Feature) -> f32,
) -> Result<PartsScene, DoesNotFit> {
    match explained.recipe.arrangement {
        Arrangement::Strips | Arrangement::Islands | Arrangement::Building => {}
    }
    let exact = build_parts(index, requests)?;
    let sending = &exact.grounds[0];
    let part = sending.part;
    let on_picture: BTreeMap<usize, &PartsBlock> = sending
        .slabs
        .iter()
        .flat_map(|slab| &slab.blocks)
        .map(|block| (block.node, block))
        .collect();
    let in_part = |node: usize| {
        index
            .file_of(node)
            .and_then(|file| index.part_number_of(file))
            == Some(part)
    };
    let (chosen, left_out_features) = feature_blocks(index, explained, |node, shown| {
        on_picture.contains_key(&node) || (shown && in_part(node))
    });
    let facts = sending_facts(index, requests, part);
    let block_of = |node: usize| -> PartsBlock {
        if let Some(&block) = on_picture.get(&node) {
            return block.clone();
        }
        let (role, linked, marks) =
            facts
                .get(&node)
                .cloned()
                .unwrap_or((BlockRole::Used, 0, Vec::new()));
        let lines = lines_of(index, node);
        PartsBlock {
            node,
            role,
            lines,
            size: BlockSize::of_lines(lines),
            starts: false,
            requests: linked,
            marks,
            area: Box3 {
                x: 0.0,
                y: 0.0,
                z: 0.0,
                width: 0.0,
                height: 0.0,
                depth: 0.0,
            },
        }
    };
    let info = &index.parts()[part];
    let mut areas: Vec<FeatureArea> = chosen
        .iter()
        .map(|strip| FeatureArea {
            feature: strip.feature,
            part,
            kind: info.kind,
            name: info.name.clone(),
            blocks: strip
                .nodes
                .iter()
                .map(|&node| AreaBlock {
                    file: index.file_of(node).unwrap_or(node),
                    block: block_of(node),
                })
                .collect(),
            left_out_functions: strip.left_out_functions,
            aside: 0.0,
            name_depth: name_depth(&explained.features[strip.feature]),
        })
        .collect();

    // Where each bridge starts.
    let mut stands_on: BTreeMap<usize, (usize, usize)> = BTreeMap::new();
    for (strip, area) in areas.iter().enumerate() {
        for (at, placed) in area.blocks.iter().enumerate() {
            stands_on.insert(placed.block.node, (strip, at));
        }
    }
    let mut left_out = exact.left_out_bridges;
    let mut starts: Vec<Start> = Vec::new();
    for (number, bridge) in exact.bridges.iter().enumerate() {
        let sender = bridge.from.function.unwrap_or(bridge.from.file);
        if let Some(&(strip, at)) = stands_on.get(&sender) {
            starts.push(Start {
                bridge: number,
                strip,
                block: Some(at),
            });
        } else if let Some(strip) = (0..areas.len()).find(|&strip| {
            !areas[strip].blocks.is_empty()
                && covers_request(&explained.features[areas[strip].feature], bridge)
        }) {
            starts.push(Start {
                bridge: number,
                strip,
                block: None,
            });
        } else {
            left_out += 1;
        }
    }
    // Each answering block stands across from one strip.
    let mut per_handler: BTreeMap<BlockRef, BTreeMap<usize, usize>> = BTreeMap::new();
    for start in &starts {
        *per_handler
            .entry(exact.bridges[start.bridge].to_block)
            .or_default()
            .entry(start.strip)
            .or_default() += 1;
    }
    let owner: BTreeMap<BlockRef, usize> = per_handler
        .iter()
        .map(|(&handler, strips)| {
            let (&strip, _) = strips
                .iter()
                .max_by_key(|&(&strip, &count)| (count, std::cmp::Reverse(strip)))
                .expect("a handler has a bridge");
            (handler, strip)
        })
        .collect();
    let before = starts.len();
    starts.retain(|start| owner[&exact.bridges[start.bridge].to_block] == start.strip);
    left_out += before - starts.len();

    // Lay out until no two answering grounds lie on top of each other.
    let answering: Vec<usize> = (1..exact.grounds.len()).collect();
    let mut dropped: BTreeSet<usize> = BTreeSet::new();
    loop {
        let kept: Vec<Start> = starts
            .iter()
            .copied()
            .filter(|start| !dropped.contains(&exact.bridges[start.bridge].to_block.ground))
            .collect();
        // The answering blocks across from each strip, in the order of the
        // exact picture, and where along the strip's room each stands.
        let mut handlers: Vec<Vec<BlockRef>> = vec![Vec::new(); areas.len()];
        for start in &kept {
            let handler = exact.bridges[start.bridge].to_block;
            if !handlers[start.strip].contains(&handler) {
                handlers[start.strip].push(handler);
            }
        }
        // The bridges lie in the middle of their block's face, so the room
        // of a strip runs from its first bridge to its last: the margin of
        // the strip is the same on both sides.
        let filled = |handler: BlockRef| {
            let count = kept
                .iter()
                .filter(|start| exact.bridges[start.bridge].to_block == handler)
                .count() as f32;
            count * BRIDGE_WIDTH + (count - 1.0) * LANE_GAP
        };
        let mut offsets: BTreeMap<BlockRef, (usize, f32)> = BTreeMap::new();
        for (strip, list) in handlers.iter_mut().enumerate() {
            list.sort_by(|a, b| {
                (a.ground, exact.block(*a).area.x)
                    .partial_cmp(&(b.ground, exact.block(*b).area.x))
                    .expect("places are numbers")
            });
            let (Some(&first), Some(&last)) = (list.first(), list.last()) else {
                areas[strip].aside = 0.0;
                continue;
            };
            let inset = |handler: BlockRef| (BLOCK_WIDTH - filled(handler)) / 2.0;
            let mut offset = -inset(first);
            for (number, &handler) in list.iter().enumerate() {
                if number > 0 {
                    offset += BLOCK_WIDTH + handler_gap(&exact, list[number - 1], handler);
                }
                offsets.insert(handler, (strip, offset));
            }
            areas[strip].aside = offset + inset(last) + filled(last);
        }
        let mut scene = place_feature_areas(&areas);
        let handler_x: BTreeMap<BlockRef, f32> = offsets
            .iter()
            .map(|(&handler, &(strip, offset))| {
                (
                    handler,
                    scene.grounds[strip].area.x + GROUND_MARGIN + offset,
                )
            })
            .collect();

        let mut placed: Vec<(usize, PartsGround, Moved)> = answering
            .iter()
            .map(|&g| {
                let (ground, moved) = place_answering(&exact, g, &handler_x);
                (g, ground, moved)
            })
            .collect();
        let bridges_to = |g: usize| {
            kept.iter()
                .filter(|start| exact.bridges[start.bridge].to_block.ground == g)
                .count()
        };
        // Two grounds with bridges that come too close: the one with
        // fewer bridges (of two equal ones, the later) gives them up.
        let mut with_bridges: Vec<&(usize, PartsGround, _)> = placed
            .iter()
            .filter(|(g, _, _)| bridges_to(*g) > 0)
            .collect();
        with_bridges.sort_by(|a, b| a.1.area.x.total_cmp(&b.1.area.x));
        let clash = with_bridges.windows(2).find_map(|pair| {
            let (a, b) = (&pair[0], &pair[1]);
            let apart = b.1.area.x - (a.1.area.x + a.1.area.width);
            (apart < GROUND_GAP_X - 1e-3).then(|| {
                if (bridges_to(a.0), std::cmp::Reverse(a.0))
                    < (bridges_to(b.0), std::cmp::Reverse(b.0))
                {
                    a.0
                } else {
                    b.0
                }
            })
        });
        if let Some(g) = clash {
            dropped.insert(g);
            continue;
        }
        // Grounds with no bridge lie beside the others, at the back.
        let mut right = scene
            .grounds
            .iter()
            .chain(
                placed
                    .iter()
                    .filter(|(g, _, _)| bridges_to(*g) > 0)
                    .map(|p| &p.1),
            )
            .map(|ground| ground.area.x + ground.area.width)
            .fold(f32::NEG_INFINITY, f32::max);
        for (g, ground, _) in &mut placed {
            if bridges_to(*g) == 0 {
                let by = right + GROUND_GAP_X - ground.area.x;
                shift_ground(ground, by);
                right = ground.area.x + ground.area.width;
            }
        }

        // The bridges, two or three side by side on the face of a block.
        let strips = scene.grounds.len();
        let mut lanes: Vec<(f32, Start)> = Vec::new();
        let mut per_face: BTreeMap<BlockRef, Vec<Start>> = BTreeMap::new();
        for start in &kept {
            per_face
                .entry(exact.bridges[start.bridge].to_block)
                .or_default()
                .push(*start);
        }
        for (handler, on_face) in per_face {
            let count = on_face.len() as f32;
            let filled = count * BRIDGE_WIDTH + (count - 1.0) * LANE_GAP;
            let mut lane_x = handler_x[&handler] + (BLOCK_WIDTH - filled) / 2.0;
            for start in on_face {
                lanes.push((lane_x, start));
                lane_x += BRIDGE_WIDTH + LANE_GAP;
            }
        }
        lanes.sort_by(|a, b| a.0.total_cmp(&b.0));
        let ground_number: BTreeMap<usize, usize> = placed
            .iter()
            .enumerate()
            .map(|(number, (g, _, _))| (*g, strips + number))
            .collect();
        let mut bridges: Vec<PartsBridge> = Vec::with_capacity(lanes.len());
        for (lane_x, start) in lanes {
            let exact_bridge = &exact.bridges[start.bridge];
            let handler = exact_bridge.to_block;
            let to_ground = ground_number[&handler.ground];
            let (slab, block) = placed[to_ground - strips].2[&handler];
            let to_block = BlockRef {
                ground: to_ground,
                slab,
                block,
            };
            let strip = &scene.grounds[start.strip];
            let from_slab = match start.block {
                Some(at) => at,
                None => strip
                    .slabs
                    .iter()
                    .position(|slab| slab.file == exact_bridge.from.file)
                    .unwrap_or(0),
            };
            let begin = strip.slabs[from_slab].area;
            let end = placed[to_ground - strips].1.slabs[slab].blocks[block].area;
            let end_z = end.z + end.depth;
            bridges.push(PartsBridge {
                method: exact_bridge.method.clone(),
                path: exact_bridge.path.clone(),
                from: exact_bridge.from.clone(),
                to: exact_bridge.to.clone(),
                from_slab: SlabRef {
                    ground: start.strip,
                    slab: from_slab,
                },
                from_block: start.block.map(|at| BlockRef {
                    ground: start.strip,
                    slab: at,
                    block: 0,
                }),
                to_block,
                area: Box3 {
                    x: lane_x,
                    y: SLAB_HEIGHT,
                    z: end_z,
                    width: BRIDGE_WIDTH,
                    height: BRIDGE_HEIGHT,
                    depth: begin.z + begin.depth - end_z,
                },
            });
        }

        scene
            .grounds
            .extend(placed.into_iter().map(|(_, ground, _)| ground));
        scene.bridges = bridges;
        scene.left_out_bridges = left_out + (starts.len() - kept.len());
        scene.other_requests = exact.other_requests;
        scene.left_out_features = left_out_features;
        // Like the exact picture, the scene starts at `x = 0` and `z = 0`.
        let bounds = scene.bounds();
        scene.shift(-bounds.x, -bounds.z);
        return Ok(scene);
    }
}

/// Lays out a project by the features in `explained` as areas, with no
/// server and no requests: one area per feature, its functions as blocks
/// in one row, no answering ground and no bridge. Any project the scan
/// can read is laid out this way, a command-line tool, a library or a
/// program alike.
///
/// - At most `MAX_STRIPS` areas, in the recipe's order; the others are
///   counted in `left_out_features`.
/// - A function, class or file the map does not know is skipped.
/// - A function two features cover stands on one area: the recipe's
///   `home` when it names one of them, else the first in the picture's
///   order (`feature_blocks`).
/// - At most `MAX_BLOCKS_PER_STRIP` blocks on an area, in the order they
///   are first reached through calls; the rest are counted in the
///   ground's `left_out_functions`.
/// - A block's size comes from its lines, as on the exact picture.
/// - Each area is as long as its own blocks need (`place_areas`).
///
/// `name_depth` is the room a feature's name needs at the far end, as for
/// `build_feature_strips`. The same input gives the same scene every
/// time.
pub fn build_feature_areas(
    index: &GraphIndex,
    explained: &Explained,
    name_depth: &dyn Fn(&Feature) -> f32,
) -> PartsScene {
    let (chosen, left_out_features) = feature_blocks(index, explained, |_, _| true);
    let part_of = |nodes: &[usize]| {
        nodes
            .iter()
            .filter_map(|&node| {
                index
                    .file_of(node)
                    .and_then(|file| index.part_number_of(file))
            })
            .next()
    };
    let areas: Vec<FeatureArea> = chosen
        .iter()
        .map(|strip| {
            let part = part_of(&strip.nodes);
            let (kind, name) = part
                .and_then(|part| index.parts().get(part))
                .map_or((PartKind::Code, String::new()), |info| {
                    (info.kind, info.name.clone())
                });
            FeatureArea {
                feature: strip.feature,
                part: part.unwrap_or(0),
                kind,
                name,
                blocks: strip
                    .nodes
                    .iter()
                    .map(|&node| {
                        let lines = lines_of(index, node);
                        AreaBlock {
                            file: index.file_of(node).unwrap_or(node),
                            block: PartsBlock {
                                node,
                                role: BlockRole::Used,
                                lines,
                                size: BlockSize::of_lines(lines),
                                starts: false,
                                requests: 0,
                                marks: Vec::new(),
                                area: Box3 {
                                    x: 0.0,
                                    y: 0.0,
                                    z: 0.0,
                                    width: 0.0,
                                    height: 0.0,
                                    depth: 0.0,
                                },
                            },
                        }
                    })
                    .collect(),
                left_out_functions: strip.left_out_functions,
                aside: 0.0,
                name_depth: name_depth(&explained.features[strip.feature]),
            }
        })
        .collect();
    let mut scene = place_areas(&areas, false);
    scene.left_out_features = left_out_features;
    scene
}

/// How far apart two answering blocks that stand side by side across from
/// one strip must be: on one slab, the gap between blocks; on two slabs,
/// room for both slabs' edges and the gap between slabs; on two grounds,
/// room for both grounds' margins and the gap between grounds.
fn handler_gap(exact: &PartsScene, a: BlockRef, b: BlockRef) -> f32 {
    if a.ground != b.ground {
        2.0 * (SLAB_PAD + GROUND_MARGIN) + GROUND_GAP_X
    } else if exact
        .slab(SlabRef {
            ground: a.ground,
            slab: a.slab,
        })
        .file
        != exact
            .slab(SlabRef {
                ground: b.ground,
                slab: b.slab,
            })
            .file
    {
        2.0 * SLAB_PAD + SLAB_GAP
    } else {
        HANDLER_GAP
    }
}

fn shift_ground(ground: &mut PartsGround, by: f32) {
    ground.area.x += by;
    for slab in &mut ground.slabs {
        slab.area.x += by;
        for block in &mut slab.blocks {
            block.area.x += by;
        }
    }
}

/// Where each block of an answering ground of the exact picture went:
/// its slab and its place on the slab.
type Moved = BTreeMap<BlockRef, (usize, usize)>;

/// How many blocks of `slab` stand in its first row, the one nearest the
/// gap, whose slab top is at `z`.
fn slab_front(slab: &PartsSlab, z: f32) -> usize {
    slab.blocks
        .iter()
        .filter(|block| (block.area.z - (z + SLAB_PAD)).abs() < 1e-3)
        .count()
}

/// Lays out the answering ground `g` of the exact picture again. Its
/// blocks with bridges stand in the row nearest the gap, each at the `x`
/// that `handler_x` gives it; next blocks of one file share a slab. The
/// other blocks of a file in that row stand on the same slab, in rows
/// behind its first, so a file has one slab and one name. The other
/// blocks keep their slabs and rows of the exact picture, behind that
/// row, each row centered. The ground's far edge lies at `z = -GAP`,
/// across the gap from the strips. Returns the ground and, for each block
/// of the exact picture, its slab and place on the new ground.
fn place_answering(
    exact: &PartsScene,
    g: usize,
    handler_x: &BTreeMap<BlockRef, f32>,
) -> (PartsGround, Moved) {
    let old = &exact.grounds[g];
    // The front row: (x, file, the block's place in the exact picture).
    let mut front: Vec<(f32, usize, BlockRef)> = Vec::new();
    // The other rows: row -> slabs of (file, blocks).
    let mut behind: BTreeMap<usize, Vec<(usize, Vec<BlockRef>)>> = BTreeMap::new();
    for (s, slab) in old.slabs.iter().enumerate() {
        let mut rest = Vec::new();
        for b in 0..slab.blocks.len() {
            let at = BlockRef {
                ground: g,
                slab: s,
                block: b,
            };
            match handler_x.get(&at) {
                Some(&x) => front.push((x, slab.file, at)),
                None => rest.push(at),
            }
        }
        if !rest.is_empty() {
            behind.entry(slab.row).or_default().push((slab.file, rest));
        }
    }
    front.sort_by(|a, b| a.0.total_cmp(&b.0));
    let far = -GAP;
    let row_z = |row: usize| far - GROUND_MARGIN - SLAB_DEPTH - row as f32 * (SLAB_DEPTH + ROW_GAP);
    let block_at = |at: BlockRef, x: f32, z: f32| {
        let mut block = exact.block(at).clone();
        block.area.x = x;
        block.area.z = z + SLAB_PAD;
        block
    };

    let mut slabs: Vec<PartsSlab> = Vec::new();
    let mut moved: Moved = BTreeMap::new();
    let mut row = 0;
    if !front.is_empty() {
        let z = row_z(0);
        for (x, file, at) in front.iter().copied() {
            let joins = slabs
                .last()
                .is_some_and(|slab: &PartsSlab| slab.file == file);
            if !joins {
                slabs.push(PartsSlab {
                    file,
                    row: 0,
                    blocks: Vec::new(),
                    left_out_functions: 0,
                    drawn: true,
                    side: old.side,
                    area: Box3 {
                        x: x - SLAB_PAD,
                        y: 0.0,
                        z,
                        width: 0.0,
                        height: SLAB_HEIGHT,
                        depth: SLAB_DEPTH,
                    },
                });
            }
            let number = slabs.len() - 1;
            let slab = &mut slabs[number];
            moved.insert(at, (number, slab.blocks.len()));
            slab.blocks.push(block_at(at, x, z));
            slab.area.width = x + BLOCK_WIDTH + SLAB_PAD - slab.area.x;
        }
        row = 1;
    }
    // The other blocks of a file of the front row join its slab, in rows
    // behind its first, as many to a row as its width holds.
    let mut deepest = 0.0_f32;
    for row_slabs in behind.values_mut() {
        row_slabs.retain(|(file, blocks)| {
            let Some(number) = slabs.iter().position(|slab| slab.file == *file) else {
                return true;
            };
            let z = row_z(0);
            let slab = &mut slabs[number];
            let per_row = (((slab.area.width - 2.0 * SLAB_PAD + BLOCK_GAP)
                / (BLOCK_WIDTH + BLOCK_GAP))
                .floor() as usize)
                .max(1);
            for &at in blocks {
                let place = slab.blocks.len() - slab_front(slab, z);
                let (inner_row, column) = (place / per_row + 1, place % per_row);
                let x = slab.area.x + SLAB_PAD + column as f32 * (BLOCK_WIDTH + BLOCK_GAP);
                // As far apart as two rows of slabs, so that the taller
                // blocks of the front row do not hide the ones behind.
                let back = inner_row as f32 * (SLAB_DEPTH + ROW_GAP);
                moved.insert(at, (number, slab.blocks.len()));
                slab.blocks.push(block_at(at, x, z - back));
                let extra = back;
                slab.area.z = slab.area.z.min(z - extra);
                slab.area.depth = SLAB_DEPTH + extra;
                deepest = deepest.max(extra);
            }
            false
        });
    }
    behind.retain(|_, row_slabs| !row_slabs.is_empty());
    let row_z = |row: usize| {
        if row == 0 {
            row_z(0)
        } else {
            row_z(row) - deepest
        }
    };
    let front_span = slabs
        .first()
        .zip(slabs.last())
        .map(|(first, last)| (first.area.x, last.area.x + last.area.width));
    let middle = front_span.map_or(0.0, |(left, right)| (left + right) / 2.0);
    let slab_width = |blocks: usize| {
        let blocks = blocks as f32;
        blocks * BLOCK_WIDTH + (blocks - 1.0) * BLOCK_GAP + 2.0 * SLAB_PAD
    };
    // A row behind is no wider than the front row or the widest slab: a
    // longer one wraps, in order, so the ground stays compact.
    let limit = behind
        .values()
        .flatten()
        .map(|(_, blocks)| slab_width(blocks.len()))
        .fold(
            front_span.map_or(0.0, |(left, right)| right - left),
            f32::max,
        );
    let mut wrapped: Vec<Vec<(usize, Vec<BlockRef>)>> = Vec::new();
    for row_slabs in behind.into_values() {
        let mut current: Vec<(usize, Vec<BlockRef>)> = Vec::new();
        let mut used = 0.0;
        for slab in row_slabs {
            let w = slab_width(slab.1.len());
            if !current.is_empty() && used + SLAB_GAP + w > limit + 1e-3 {
                wrapped.push(std::mem::take(&mut current));
                used = 0.0;
            }
            used += if current.is_empty() { w } else { SLAB_GAP + w };
            current.push(slab);
        }
        wrapped.push(current);
    }
    let mut widest = front_span.map_or(0.0, |(left, right)| right - left);
    for row_slabs in &wrapped {
        let z = row_z(row);
        let width: f32 = row_slabs
            .iter()
            .map(|(_, blocks)| slab_width(blocks.len()))
            .sum::<f32>()
            + (row_slabs.len() - 1) as f32 * SLAB_GAP;
        widest = widest.max(width);
        let mut x = middle - width / 2.0;
        for (file, blocks) in row_slabs {
            let w = slab_width(blocks.len());
            let mut slab = PartsSlab {
                file: *file,
                row,
                blocks: Vec::new(),
                left_out_functions: 0,
                drawn: true,
                side: old.side,
                area: Box3 {
                    x,
                    y: 0.0,
                    z,
                    width: w,
                    height: SLAB_HEIGHT,
                    depth: SLAB_DEPTH,
                },
            };
            for (number, &at) in blocks.iter().enumerate() {
                moved.insert(at, (slabs.len(), number));
                let block_x = x + SLAB_PAD + number as f32 * (BLOCK_WIDTH + BLOCK_GAP);
                slab.blocks.push(block_at(at, block_x, z));
            }
            slabs.push(slab);
            x += w + SLAB_GAP;
        }
        row += 1;
    }
    // What did not fit stays counted, on the first slab of its file.
    for slab in &old.slabs {
        if let Some(first) = slabs.iter_mut().find(|new| new.file == slab.file) {
            first.left_out_functions += slab.left_out_functions;
        }
    }
    let rows = row.max(1) as f32;
    let depth = rows * SLAB_DEPTH + (rows - 1.0) * ROW_GAP + 2.0 * GROUND_MARGIN + deepest;
    let width = widest + 2.0 * GROUND_MARGIN;
    let ground = PartsGround {
        part: old.part,
        kind: old.kind,
        name: old.name.clone(),
        side: old.side,
        slabs,
        quiet_files: old.quiet_files,
        left_out_functions: old.left_out_functions,
        feature: None,
        area: Box3 {
            x: middle - width / 2.0,
            y: -GROUND_THICKNESS,
            z: far - depth,
            width,
            height: GROUND_THICKNESS,
            depth,
        },
    };
    (ground, moved)
}

#[cfg(test)]
pub(crate) mod tests {
    use std::fs;
    use std::path::{Path, PathBuf};

    use super::*;
    use crate::explain::{apply_features, FeatureBody, Recipe};
    use crate::layout_parts::tests::{
        assert_no_box_overlaps, assert_paints_back_to_front, owned, project, SAMPLE,
    };
    use crate::layout_parts::PartsItem;
    use crate::layout_stack::StackProjection;
    use crate::requests::requests_in_store;
    use crate::store::Store;
    use crate::{scan, ScanOptions};

    // -----------------------------------------------------------------
    // Inputs
    // -----------------------------------------------------------------

    fn copy_folder(from: &Path, to: &Path) {
        fs::create_dir_all(to).unwrap();
        for entry in fs::read_dir(from).unwrap() {
            let entry = entry.unwrap();
            let target = to.join(entry.file_name());
            if entry.file_type().unwrap().is_dir() {
                copy_folder(&entry.path(), &target);
            } else {
                fs::copy(entry.path(), target).unwrap();
            }
        }
    }

    /// A fixture scanned in a folder of its own, with a canned answer of an
    /// agent stored: its map, its requests and the stored features.
    pub(crate) fn fixture(
        name: &str,
        answer: &str,
        test: &str,
    ) -> (GraphIndex, Requests, Explained) {
        let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let work =
            std::env::temp_dir().join(format!("und-layout-features-{test}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&work);
        let root = work.join("project");
        copy_folder(&manifest.join("../../fixtures").join(name), &root);
        let db = work.join("graph.db");
        scan(&ScanOptions {
            root,
            db_path: Some(db.clone()),
            force: false,
        })
        .unwrap();
        let mut store = Store::open(&db).unwrap();
        let text = fs::read_to_string(manifest.join("tests/explain").join(answer)).unwrap();
        apply_features(&mut store, &text, "Claude Code").unwrap();
        let explained = store.explained().unwrap().unwrap();
        let index = GraphIndex::new(store.load_graph().unwrap());
        let requests = requests_in_store(&index, &store).unwrap();
        drop(store);
        let _ = fs::remove_dir_all(&work);
        (index, requests, explained)
    }

    pub(crate) fn webapp(test: &str) -> (GraphIndex, Requests, Explained) {
        fixture("webapp", "good.json", test)
    }

    pub(crate) fn feature(key: &str, functions: &[&str], requests: &[&str]) -> Feature {
        Feature {
            key: key.to_string(),
            name: key.replace('-', " "),
            about: String::new(),
            place: 0,
            body: FeatureBody {
                functions: functions.iter().map(|id| id.to_string()).collect(),
                requests: requests.iter().map(|r| r.to_string()).collect(),
                way: Vec::new(),
                notes: Vec::new(),
                stages: Vec::new(),
            },
            agent: "Claude Code".to_string(),
            made_at: 0,
            run: 1,
            files: Vec::new(),
            stale_files: Vec::new(),
            edited: Vec::new(),
            hidden: false,
            gone: false,
        }
    }

    pub(crate) fn explained(
        features: Vec<Feature>,
        home: &[(&str, &str)],
        show: &[&str],
    ) -> Explained {
        let order: Vec<String> = features.iter().map(|f| f.key.clone()).collect();
        Explained {
            agent: "Claude Code".to_string(),
            summary: String::new(),
            recipe: Recipe {
                arrangement: Arrangement::Strips,
                lead: order[0].clone(),
                order,
                home: home
                    .iter()
                    .map(|(id, key)| (id.to_string(), key.to_string()))
                    .collect(),
                show: show.iter().map(|id| id.to_string()).collect(),
                ways: Default::default(),
            },
            features,
            hidden: Vec::new(),
            gone: Vec::new(),
            recipe_edited: Vec::new(),
        }
    }

    // -----------------------------------------------------------------
    // What every picture by feature must hold
    // -----------------------------------------------------------------

    fn name(index: &GraphIndex, node: usize) -> &str {
        &index.nodes()[node].name
    }

    fn strips(scene: &PartsScene) -> Vec<&PartsGround> {
        scene
            .grounds
            .iter()
            .filter(|ground| ground.feature.is_some())
            .collect()
    }

    fn strip_blocks<'a>(index: &'a GraphIndex, ground: &PartsGround) -> Vec<&'a str> {
        ground
            .slabs
            .iter()
            .flat_map(|slab| &slab.blocks)
            .map(|block| name(index, block.node))
            .collect()
    }

    /// The exact facts of a bridge, to compare two pictures.
    fn bridge_facts(scene: &PartsScene) -> BTreeSet<String> {
        scene
            .bridges
            .iter()
            .map(|b| format!("{:?} {} {:?} {:?}", b.method, b.path, b.from, b.to))
            .collect()
    }

    /// Everything the layout promises about a picture by feature.
    fn assert_tidy(scene: &PartsScene, label: &str) {
        assert_no_box_overlaps(scene);
        let strips = strips(scene);
        // The strips come first, in the order of the picture from the back:
        // along `x`, from the largest. They share both ends (with no
        // bridges, only the far end, where the names lie: each area is as
        // long as its blocks need), and the gaps between them are equal.
        let areas_only = scene.bridges.is_empty() && strips.len() == scene.grounds.len();
        assert!(scene.grounds[..strips.len()]
            .iter()
            .all(|ground| ground.feature.is_some()));
        for pair in strips.windows(2) {
            let (back, front) = (pair[0].area, pair[1].area);
            assert!(
                (back.x - (front.x + front.width) - STRIP_GAP).abs() < 0.01,
                "{label}: the gap between two strips"
            );
            if areas_only {
                let far = |a: Box3| a.z + a.depth;
                assert!((far(back) - far(front)).abs() < 0.01, "{label}");
            } else {
                assert_eq!((back.z, back.depth), (front.z, front.depth), "{label}");
            }
        }
        let mut name_room: Option<f32> = None;
        for (g, strip) in strips.iter().enumerate() {
            let a = strip.area;
            let blocks: Vec<Box3> = strip
                .slabs
                .iter()
                .flat_map(|slab| &slab.blocks)
                .map(|block| block.area)
                .collect();
            // One row along `z`, the first block at the far end below the
            // name, every block on the ground.
            for pair in blocks.windows(2) {
                assert_eq!(pair[0].x, pair[1].x, "{label}");
                assert!(
                    (pair[0].z - (pair[1].z + pair[1].depth) - BLOCK_GAP).abs() < 0.01,
                    "{label}"
                );
            }
            // Every strip keeps the same room for its name, at least
            // `NAME_DEPTH`.
            if let Some(first) = blocks.first() {
                let room = a.z + a.depth - (first.z + first.depth) - GROUND_MARGIN;
                assert!(room >= NAME_DEPTH - 0.01, "{label}: strip {g} far margin");
                let shared = *name_room.get_or_insert(room);
                assert!((room - shared).abs() < 0.01, "{label}: strip {g} name room");
            }
            for slab in &strip.slabs {
                assert!(!slab.drawn && slab.area.height == 0.0 && slab.blocks.len() == 1);
                assert_eq!(slab.area.y, 0.0);
                assert_eq!(slab.blocks[0].area.y, 0.0);
            }
            assert!(blocks.len() <= MAX_BLOCKS_PER_STRIP, "{label}");
            // An area holds its blocks and its name, and no empty ground.
            if areas_only {
                let room = name_room.unwrap_or(NAME_DEPTH);
                assert!(
                    (a.depth - strip_length(blocks.len(), room)).abs() < 0.01,
                    "{label}: area {g} is longer than its blocks"
                );
            }
            // The same margin on both long sides, around the blocks and the
            // bridges that start on the strip.
            let mut left = blocks.iter().map(|b| b.x).fold(f32::INFINITY, f32::min);
            let mut right = blocks
                .iter()
                .map(|b| b.x + b.width)
                .fold(f32::NEG_INFINITY, f32::max);
            for bridge in scene.bridges.iter().filter(|b| b.from_slab.ground == g) {
                left = left.min(bridge.area.x);
                right = right.max(bridge.area.x + bridge.area.width);
            }
            if blocks.is_empty() {
                assert!((a.width - BLOCK_WIDTH - 2.0 * GROUND_MARGIN).abs() < 0.01);
            } else {
                assert!(
                    (left - a.x - GROUND_MARGIN).abs() < 0.01
                        && (a.x + a.width - right - GROUND_MARGIN).abs() < 0.01,
                    "{label}: strip {g} has the margins {} and {}",
                    left - a.x,
                    a.x + a.width - right
                );
                assert!(blocks.iter().all(|b| b.z - a.z >= GROUND_MARGIN - 0.01));
            }
        }
        // The answering grounds: the same margin all around, every row
        // centered, every slab of a row at one `z`.
        for ground in &scene.grounds[strips.len()..] {
            assert_eq!(ground.feature, None);
            let mut content = ground.slabs[0].area;
            for slab in &ground.slabs {
                assert!(slab.drawn);
                let (low, high) = (
                    content.x.min(slab.area.x),
                    (content.x + content.width).max(slab.area.x + slab.area.width),
                );
                let (near, far) = (
                    content.z.min(slab.area.z),
                    (content.z + content.depth).max(slab.area.z + slab.area.depth),
                );
                content = Box3 {
                    x: low,
                    z: near,
                    width: high - low,
                    depth: far - near,
                    ..content
                };
                // Blocks of one row of a slab stand apart, in order; a slab
                // may have more rows, one behind the other.
                for pair in slab.blocks.windows(2) {
                    if (pair[0].area.z - pair[1].area.z).abs() < 0.01 {
                        assert!(
                            pair[0].area.x + pair[0].area.width + BLOCK_GAP
                                <= pair[1].area.x + 0.01
                        );
                    } else {
                        assert!(
                            pair[1].area.z + pair[1].area.depth + ROW_GAP <= pair[0].area.z + 0.01
                        );
                    }
                }
            }
            let a = ground.area;
            let margins = [
                content.x - a.x,
                a.x + a.width - (content.x + content.width),
                content.z - a.z,
                a.z + a.depth - (content.z + content.depth),
            ];
            for margin in margins {
                assert!(
                    (margin - GROUND_MARGIN).abs() < 0.01,
                    "{label}: {} has the margins {margins:?}",
                    ground.name
                );
            }
            let rows: BTreeSet<usize> = ground.slabs.iter().map(|slab| slab.row).collect();
            for row in rows {
                let slabs: Vec<&PartsSlab> =
                    ground.slabs.iter().filter(|slab| slab.row == row).collect();
                let last = slabs[slabs.len() - 1].area;
                let middle = (slabs[0].area.x + last.x + last.width) / 2.0;
                assert!(
                    (middle - (a.x + a.width / 2.0)).abs() < 0.01,
                    "{label}: row {row} of {} is not centered",
                    ground.name
                );
                // Their near edges line up; a slab with more rows of blocks
                // reaches further back.
                let near = |slab: &PartsSlab| slab.area.z + slab.area.depth;
                assert!(slabs
                    .iter()
                    .all(|slab| (near(slab) - near(slabs[0])).abs() < 0.01));
            }
        }
        // Bridges: parallel, never crossing, each from its strip to the face
        // of the block that answers, without bending.
        for pair in scene.bridges.windows(2) {
            assert!(
                pair[0].area.x + pair[0].area.width < pair[1].area.x,
                "{label}: two bridges share an x"
            );
        }
        for bridge in &scene.bridges {
            let strip = scene.grounds[bridge.from_slab.ground].area;
            let end = scene.block(bridge.to_block).area;
            let start = scene.slab(bridge.from_slab).area;
            assert!(scene.grounds[bridge.from_slab.ground].feature.is_some());
            assert!(
                strip.x <= bridge.area.x
                    && bridge.area.x + bridge.area.width <= strip.x + strip.width
            );
            assert!(
                end.x <= bridge.area.x && bridge.area.x + bridge.area.width <= end.x + end.width
            );
            assert_eq!(bridge.area.z, end.z + end.depth, "{label}");
            assert_eq!(
                bridge.area.z + bridge.area.depth,
                start.z + start.depth,
                "{label}"
            );
            if let Some(at) = bridge.from_block {
                assert_eq!(at.slab, bridge.from_slab.slab);
                assert_eq!(at.ground, bridge.from_slab.ground);
            }
            assert_eq!(
                scene.grounds[bridge.to_block.ground].side,
                GroundSide::Answers
            );
        }
        // Painted right, and the picture starts at `x = 0` and `z = 0`.
        for (turn, tilt) in [(45.0, 35.264), (-30.0, 27.0), (120.0, 60.0), (0.0, 90.0)] {
            let projection = StackProjection::new(turn, tilt);
            assert_paints_back_to_front(scene, &projection, &format!("{label}, turn {turn}"));
        }
        let bounds = scene.bounds();
        assert_eq!((bounds.x, bounds.z), (0.0, 0.0), "{label}");
    }

    // -----------------------------------------------------------------
    // The sample project with its canned answer (board B3)
    // -----------------------------------------------------------------

    #[test]
    fn the_sample_project_is_three_strips_the_server_and_its_bridges() {
        let (index, requests, explained) = webapp("b3");
        let scene = build_feature_strips(&index, &requests, &explained, &|_| NAME_DEPTH).unwrap();
        let exact = build_parts(&index, &requests).unwrap();

        // Three strips in the recipe's order, from the back, then the
        // server.
        let keys: Vec<&str> = strips(&scene)
            .iter()
            .map(|ground| explained.features[ground.feature.unwrap()].key.as_str())
            .collect();
        assert_eq!(
            keys,
            [
                "uploading-a-video",
                "looking-at-past-scans",
                "keeping-scans-on-the-server"
            ]
        );
        assert_eq!(scene.grounds.len(), 4);
        let server = &scene.grounds[3];
        assert_eq!(
            (server.side, server.kind),
            (GroundSide::Answers, PartKind::Server)
        );
        assert_eq!(server.part, exact.grounds[1].part);
        assert!(
            scene.grounds[..3]
                .iter()
                .all(|ground| ground.part == exact.grounds[0].part
                    && ground.side == GroundSide::Sends)
        );

        // On each strip, its functions in the order they are first reached.
        // `createScan` is in two features and stands once, on its home.
        let on = |g: usize| strip_blocks(&index, &scene.grounds[g]);
        assert_eq!(on(0), ["start", "uploadVideo", "postJson"]);
        assert_eq!(on(1), ["listScans", "getScan", "getJson"]);
        assert_eq!(on(2), ["createScan"]);
        // The blocks keep the facts of the exact picture.
        let exact_block = |node: usize| {
            exact.grounds[0]
                .slabs
                .iter()
                .flat_map(|slab| &slab.blocks)
                .find(|block| block.node == node)
                .unwrap()
        };
        for strip in strips(&scene) {
            for slab in &strip.slabs {
                let block = &slab.blocks[0];
                let was = exact_block(block.node);
                assert_eq!(
                    (
                        block.role,
                        block.lines,
                        block.size,
                        block.starts,
                        block.requests,
                        &block.marks
                    ),
                    (
                        was.role,
                        was.lines,
                        was.size,
                        was.starts,
                        was.requests,
                        &was.marks
                    )
                );
                assert_eq!(Some(slab.file), index.file_of(block.node));
            }
        }

        // The same bridges as the exact picture, each from the block of its
        // sending function.
        assert_eq!(bridge_facts(&scene), bridge_facts(&exact));
        assert_eq!(scene.left_out_bridges, exact.left_out_bridges);
        let bridges: Vec<String> = scene
            .bridges
            .iter()
            .map(|b| {
                format!(
                    "{} {} {} -> {}",
                    b.method.as_deref().unwrap_or("?"),
                    b.path,
                    name(&index, scene.block(b.from_block.unwrap()).node),
                    name(&index, scene.block(b.to_block).node)
                )
            })
            .collect();
        // Along `x`: the front strip's first, the back strip's last.
        assert_eq!(
            bridges,
            [
                "POST /scans createScan -> create_scan",
                "GET /scans/* getScan -> get_scan",
                "GET /scans listScans -> list_scans",
                "POST /scans/*/video uploadVideo -> upload_video",
            ]
        );
        assert_eq!(scene.left_out_features, 0);
        assert_tidy(&scene, "board B3");

        // The same input gives the same scene.
        assert_eq!(
            build_feature_strips(&index, &requests, &explained, &|_| NAME_DEPTH).unwrap(),
            scene
        );
    }

    #[test]
    fn every_arrangement_is_laid_out_as_strips_for_now() {
        let (index, requests, mut explained) = webapp("arrangements");
        let strips = build_feature_strips(&index, &requests, &explained, &|_| NAME_DEPTH).unwrap();
        for arrangement in [Arrangement::Islands, Arrangement::Building] {
            explained.recipe.arrangement = arrangement;
            assert_eq!(
                build_feature_strips(&index, &requests, &explained, &|_| NAME_DEPTH).unwrap(),
                strips
            );
        }
    }

    #[test]
    fn a_feature_with_out_of_date_files_is_still_placed() {
        let (index, requests, mut explained) = webapp("stale");
        let fresh = build_feature_strips(&index, &requests, &explained, &|_| NAME_DEPTH).unwrap();
        explained.features[0].stale_files = vec!["src/main.tsx".to_string()];
        assert!(explained.features[0].is_stale());
        assert_eq!(
            build_feature_strips(&index, &requests, &explained, &|_| NAME_DEPTH).unwrap(),
            fresh
        );
    }

    #[test]
    fn a_project_that_does_not_fit_the_exact_picture_does_not_fit_this_one() {
        let (index, requests) = project(&owned(&[(
            "web/src/main.ts",
            "export function start() {\n  return 1;\n}\n",
        )]));
        let none = explained(
            vec![feature("starting", &["web/src/main.ts#start"], &[])],
            &[],
            &[],
        );
        let answer = build_feature_strips(&index, &requests, &none, &|_| NAME_DEPTH).unwrap_err();
        assert_eq!(answer, build_parts(&index, &requests).unwrap_err());
    }

    // -----------------------------------------------------------------
    // Special cases, on the sample of `layout_parts`
    // -----------------------------------------------------------------

    fn sample(
        features: Vec<Feature>,
        home: &[(&str, &str)],
        show: &[&str],
    ) -> (GraphIndex, PartsScene) {
        let mut sources = owned(SAMPLE);
        sources.push((
            "web/src/format.ts".to_string(),
            "export function formatDate(day: string) {\n  return day.trim();\n}\n".to_string(),
        ));
        let (index, requests) = project(&sources);
        let scene =
            build_feature_strips(&index, &requests, &explained(features, home, show), &|_| {
                NAME_DEPTH
            })
            .unwrap();
        (index, scene)
    }

    #[test]
    fn each_special_case_has_its_rule() {
        let features = vec![
            // Lists `GET /scans`, whose sender stands on another strip.
            feature(
                "uploading",
                &[
                    "web/src/main.tsx#start",
                    "web/src/api.ts#createScan",
                    "web/src/api.ts#uploadVideo",
                ],
                &["POST /scans", "POST /scans/*/video", "GET /scans"],
            ),
            // No request; covers `createScan` too, which is its home.
            feature(
                "looking",
                &[
                    "web/src/api.ts#listScans",
                    "web/src/client.ts#getJson",
                    "web/src/api.ts#createScan",
                ],
                &[],
            ),
            // Only functions of the server.
            feature(
                "keeping",
                &["server/scans.py#create_scan", "server/scans.py#list_scans"],
                &["POST /scans"],
            ),
            // Lists `GET /scans/*`, whose sender `getScan` is in no feature.
            feature(
                "deleting",
                &["web/src/api.ts#deleteScan", "web/src/api.ts#nothing"],
                &["GET /scans/*"],
            ),
        ];
        let (index, scene) = sample(features, &[("web/src/api.ts#createScan", "looking")], &[]);
        let on = |g: usize| strip_blocks(&index, &scene.grounds[g]);
        // A function in two features stands once, on its home.
        assert_eq!(on(0), ["start", "uploadVideo"]);
        assert_eq!(on(1), ["listScans", "createScan", "getJson"]);
        // A feature with no function on the sending side keeps its strip.
        assert!(on(2).is_empty());
        // An id the map does not have is skipped and not counted.
        assert_eq!(on(3), ["deleteScan"]);
        assert_eq!(scene.grounds[3].left_out_functions, 0);
        // A function in no feature gets no block: `postJson`, `getScan`.
        let all: Vec<&str> = (0..4).flat_map(on).collect();
        assert!(!all.contains(&"postJson") && !all.contains(&"getScan"));

        let start = |path: &str| {
            let bridge = scene.bridges.iter().find(|b| b.path == path).unwrap();
            (
                bridge.from_slab.ground,
                bridge
                    .from_block
                    .map(|at| name(&index, scene.block(at).node)),
            )
        };
        // A bridge starts where its sending block stands, whichever feature
        // lists the request.
        assert_eq!(start("/scans/*/video"), (0, Some("uploadVideo")));
        assert_eq!(
            start("/scans"),
            (1, Some("createScan")),
            "POST and GET /scans"
        );
        assert!(scene
            .bridges
            .iter()
            .filter(|b| b.path == "/scans")
            .all(|b| b.from_slab.ground == 1));
        // A sender with no block: the strip whose feature lists the request.
        assert_eq!(start("/scans/*"), (3, None));
        assert_eq!(scene.bridges.len(), 4);
        assert_eq!(scene.left_out_bridges, 0);
        assert_tidy(&scene, "special cases");
    }

    #[test]
    fn a_home_that_does_not_cover_the_function_falls_back_to_the_first_strip() {
        let features = vec![
            feature("uploading", &["web/src/api.ts#createScan"], &[]),
            feature(
                "looking",
                &["web/src/api.ts#createScan", "web/src/api.ts#listScans"],
                &[],
            ),
            feature("other", &["web/src/api.ts#getScan"], &[]),
        ];
        for home in ["other", "no-such-feature"] {
            let (index, scene) = sample(
                features.clone(),
                &[("web/src/api.ts#createScan", home)],
                &[],
            );
            assert_eq!(strip_blocks(&index, &scene.grounds[0]), ["createScan"]);
            assert_eq!(strip_blocks(&index, &scene.grounds[1]), ["listScans"]);
        }
    }

    #[test]
    fn a_function_off_the_exact_picture_gets_a_block_only_when_shown() {
        let features = vec![feature(
            "formatting",
            &["web/src/format.ts#formatDate", "web/src/api.ts#getScan"],
            &[],
        )];
        let (index, hidden) = sample(features.clone(), &[], &[]);
        assert_eq!(strip_blocks(&index, &hidden.grounds[0]), ["getScan"]);
        // `show` names it, and a function of the server and one of no
        // feature, which are ignored.
        let (index, shown) = sample(
            features,
            &[],
            &[
                "web/src/format.ts#formatDate",
                "server/scans.py#get_scan",
                "web/src/api.ts#listScans",
            ],
        );
        assert_eq!(
            strip_blocks(&index, &shown.grounds[0]),
            ["formatDate", "getScan"]
        );
        let block = &shown.grounds[0].slabs[0].blocks[0];
        assert_eq!(
            (block.role, block.requests, block.starts),
            (BlockRole::Used, 0, false)
        );
        assert_eq!(block.size, BlockSize::Short);
        assert_tidy(&shown, "shown");
    }

    #[test]
    fn a_handler_sent_to_from_two_strips_keeps_the_bridges_of_one() {
        // `createScan` and `deleteScan` both lead to `POST /scans`; with
        // two requests to one route from two strips, only one strip keeps
        // its bridge, so no bridge bends.
        let mut sources = owned(SAMPLE);
        for (path, source) in &mut sources {
            if path == "web/src/api.ts" {
                source.push_str("export function resend(name: string) {\n  return postJson('/scans', { name });\n}\n");
            }
        }
        let (index, requests) = project(&sources);
        let both = explained(
            vec![
                feature("first", &["web/src/api.ts#createScan"], &[]),
                feature("second", &["web/src/api.ts#resend"], &[]),
            ],
            &[],
            &[],
        );
        let scene = build_feature_strips(&index, &requests, &both, &|_| NAME_DEPTH).unwrap();
        let exact = build_parts(&index, &requests).unwrap();
        let to_create: Vec<usize> = scene
            .bridges
            .iter()
            .filter(|b| b.path == "/scans" && b.method.as_deref() == Some("POST"))
            .map(|b| b.from_slab.ground)
            .collect();
        assert_eq!(to_create, [0], "the one further back wins a tie");
        // The other linked requests have no block to start from.
        assert_eq!(
            scene.left_out_bridges,
            exact.left_out_bridges + exact.bridges.len() - scene.bridges.len()
        );
        assert_eq!(scene.bridges.len(), 1);
        assert_tidy(&scene, "two strips to one handler");
    }

    // -----------------------------------------------------------------
    // Many features
    // -----------------------------------------------------------------

    /// A web app of 16 files with two senders each, `f{k}_0` and `f{k}_1`,
    /// and a server of four files that answers them, and `count`
    /// features: feature `k` covers both functions of file `k` and its
    /// requests.
    pub(crate) fn many(count: usize) -> (GraphIndex, Requests, Explained) {
        let mut sources: Vec<(String, String)> = Vec::new();
        let mut servers = vec![String::from("from fastapi import FastAPI\napp = FastAPI()\n\n"); 4];
        for file in 0..16 {
            let mut web = String::new();
            for function in 0..2 {
                web.push_str(&format!(
                    "export async function f{file}_{function}() {{\n  await fetch('/r{file}/{function}');\n}}\n"
                ));
                servers[file % 4].push_str(&format!(
                    "@app.get(\"/r{file}/{function}\")\ndef h{file}_{function}():\n    pass\n\n"
                ));
            }
            sources.push((format!("web/src/f{file:02}.ts"), web));
        }
        for (number, server) in servers.into_iter().enumerate() {
            sources.push((format!("server/routes{number}.py"), server));
        }
        let (index, requests) = project(&sources);
        let features = (0..count)
            .map(|k| {
                feature(
                    &format!("feature-{k:02}"),
                    &[
                        &format!("web/src/f{k:02}.ts#f{k}_0"),
                        &format!("web/src/f{k:02}.ts#f{k}_1"),
                    ],
                    &[&format!("GET /r{k}/0"), &format!("GET /r{k}/1")],
                )
            })
            .collect();
        (index, requests, explained(features, &[], &[]))
    }

    #[test]
    fn one_eight_and_sixteen_features_stay_tidy() {
        for count in [1, 8, 16] {
            let (index, requests, explained) = many(count);
            let scene =
                build_feature_strips(&index, &requests, &explained, &|_| NAME_DEPTH).unwrap();
            let exact = build_parts(&index, &requests).unwrap();
            let shown = count.min(MAX_STRIPS);
            assert_eq!(strips(&scene).len(), shown, "{count} features");
            assert_eq!(scene.left_out_features, count - shown);
            // Every bridge is the exact picture's, and every exact bridge is
            // drawn or counted.
            assert!(bridge_facts(&scene).is_subset(&bridge_facts(&exact)));
            assert_eq!(
                scene.bridges.len() + scene.left_out_bridges,
                exact.bridges.len() + exact.left_out_bridges
            );
            assert_tidy(&scene, &format!("{count} features"));
            assert_eq!(
                build_feature_strips(&index, &requests, &explained, &|_| NAME_DEPTH).unwrap(),
                scene
            );
        }
    }

    #[test]
    fn a_long_name_gets_room_on_every_strip() {
        let (index, requests, explained) = many(3);
        let short = build_feature_strips(&index, &requests, &explained, &|_| NAME_DEPTH).unwrap();
        // The second feature's name needs 300 along `z`; the others less
        // than the least room.
        let long = |feature: &Feature| {
            if feature.key == "feature-01" {
                300.0
            } else {
                10.0
            }
        };
        let scene = build_feature_strips(&index, &requests, &explained, &long).unwrap();
        assert_tidy(&scene, "a long name");
        for (g, strip) in strips(&scene).iter().enumerate() {
            let a = strip.area;
            let far = strip
                .slabs
                .iter()
                .flat_map(|slab| &slab.blocks)
                .map(|block| block.area.z + block.area.depth)
                .fold(f32::MIN, f32::max);
            assert!(
                (a.z + a.depth - far - GROUND_MARGIN - 300.0).abs() < 0.01,
                "strip {g}"
            );
            // Only the far end grows: the near end stays where it was.
            assert_eq!(a.z, strips(&short)[g].area.z);
            assert!((a.depth - strips(&short)[g].area.depth - (300.0 - NAME_DEPTH)).abs() < 0.01);
        }
        // Every bridge is still the exact picture's.
        assert_eq!(scene.bridges.len(), short.bridges.len());
    }

    #[test]
    fn a_strip_keeps_at_most_eight_blocks_and_counts_the_rest() {
        let mut sources: Vec<(String, String)> = Vec::new();
        let mut web = String::new();
        let mut server = String::from("from fastapi import FastAPI\napp = FastAPI()\n\n");
        for function in 0..11 {
            web.push_str(&format!(
                "export async function g{function}() {{\n  await fetch('/g/{function}');\n}}\n"
            ));
            server.push_str(&format!(
                "@app.get(\"/g/{function}\")\ndef h{function}():\n    pass\n\n"
            ));
        }
        sources.push(("web/src/a.ts".to_string(), web.clone()));
        sources.push((
            "web/src/b.ts".to_string(),
            web.replace("function g", "function k")
                .replace("/g/", "/k/"),
        ));
        sources.push(("server/routes.py".to_string(), server.clone()));
        sources.push((
            "server/more.py".to_string(),
            server.replace("/g/", "/k/").replace("def h", "def m"),
        ));
        let (index, requests) = project(&sources);
        let ids: Vec<String> = (0..11)
            .map(|n| format!("web/src/a.ts#g{n}"))
            .chain((0..11).map(|n| format!("web/src/b.ts#k{n}")))
            .collect();
        let ids: Vec<&str> = ids.iter().map(String::as_str).collect();
        let all = explained(vec![feature("everything", &ids, &[])], &[], &[]);
        let scene = build_feature_strips(&index, &requests, &all, &|_| NAME_DEPTH).unwrap();
        let exact = build_parts(&index, &requests).unwrap();
        let on_exact: usize = exact.grounds[0].slabs.iter().map(|s| s.blocks.len()).sum();
        assert_eq!(on_exact, 16, "eight on each file's slab");
        let strip = &scene.grounds[0];
        assert_eq!(strip.slabs.len(), MAX_BLOCKS_PER_STRIP);
        assert_eq!(strip.left_out_functions, on_exact - MAX_BLOCKS_PER_STRIP);
        assert_tidy(&scene, "a full strip");
    }

    // -----------------------------------------------------------------
    // A project with no server
    // -----------------------------------------------------------------

    #[test]
    fn features_of_a_project_without_a_server_are_laid_out_as_areas() {
        let (index, requests, explained) = fixture("typescript", "typescript.json", "no-server");
        assert!(requests.requests.is_empty());
        let scene = build_feature_areas(&index, &explained, &|_| NAME_DEPTH);
        assert_eq!(scene.grounds.len(), 2);
        assert!(scene.bridges.is_empty());
        assert_eq!(
            strip_blocks(&index, &scene.grounds[0]),
            ["main", "add", "Circle", "describe"]
        );
        assert_eq!(
            strip_blocks(&index, &scene.grounds[1]),
            ["Store", "keep", "report"]
        );
        assert_tidy(&scene, "no server");
        assert_eq!(scene.left_out_features, 0);
        assert_eq!(
            build_feature_areas(&index, &explained, &|_| NAME_DEPTH),
            scene
        );
        // The area with fewer blocks is shorter: no empty ground in front of
        // them.
        assert!(scene.grounds[1].area.depth < scene.grounds[0].area.depth);

        // The frame can find its boxes: a block, the bare ground, nothing.
        let projection = StackProjection::new(45.0, 35.264);
        let (middle_x, middle_z) = scene.middle();
        let at = |x: f32, y: f32, z: f32| {
            let (px, py) = projection.project(x - middle_x, y, z - middle_z);
            scene.item_at(&projection, px, py)
        };
        let block = scene.grounds[1].slabs[0].blocks[0].area;
        assert_eq!(
            at(
                block.x + block.width / 2.0,
                block.height,
                block.z + block.depth / 2.0
            ),
            Some(PartsItem::Block(BlockRef {
                ground: 1,
                slab: 0,
                block: 0
            }))
        );
        let ground = scene.grounds[0].area;
        assert_eq!(
            at(ground.x + 4.0, 0.0, ground.z + 4.0),
            Some(PartsItem::Ground(0))
        );
        // From above, a slab that is not drawn is never found.
        let above = StackProjection::new(0.0, 90.0);
        let (px, py) = above.project(block.x + 1.0 - middle_x, 0.0, block.z + 1.0 - middle_z);
        assert_ne!(
            scene.item_at(&above, px, py),
            Some(PartsItem::Slab(SlabRef { ground: 1, slab: 0 }))
        );
        let (scale, _) = scene.fit(&projection, 900.0, 600.0);
        assert!(scale > 0.0);
    }

    #[test]
    fn eight_areas_at_most_eight_blocks_each_and_a_shared_function_stands_at_home() {
        // A program with no server: ten files of functions, the first with
        // eleven, each other with two.
        let mut sources: Vec<(String, String)> = Vec::new();
        for file in 0..10 {
            let count = if file == 0 { 11 } else { 2 };
            let mut code = String::new();
            for function in 0..count {
                code.push_str(&format!(
                    "export function f{file}x{function}() {{\n  return {function};\n}}\n"
                ));
            }
            sources.push((format!("src/m{file}.ts"), code));
        }
        let (index, requests) = project(&sources);
        assert!(requests.requests.is_empty());
        let ids = |file: usize, count: usize| -> Vec<String> {
            (0..count)
                .map(|function| format!("src/m{file}.ts#f{file}x{function}"))
                .collect()
        };
        let mut features: Vec<Feature> = Vec::new();
        for file in 0..10 {
            let mut own = ids(file, if file == 0 { 11 } else { 2 });
            // The second feature also covers a function of the third, whose
            // home is the third.
            if file == 1 {
                own.push("src/m2.ts#f2x0".to_string());
            }
            // And one that points at nothing is skipped.
            own.push(format!("src/m{file}.ts#missing"));
            let own: Vec<&str> = own.iter().map(String::as_str).collect();
            features.push(feature(&format!("feature-{file:02}"), &own, &[]));
        }
        let all = explained(features, &[("src/m2.ts#f2x0", "feature-02")], &[]);
        let scene = build_feature_areas(&index, &all, &|_| NAME_DEPTH);
        assert_eq!(scene.grounds.len(), MAX_STRIPS);
        assert_eq!(scene.left_out_features, 2);
        assert!(scene.bridges.is_empty());
        let first = &scene.grounds[0];
        assert_eq!(first.slabs.len(), MAX_BLOCKS_PER_STRIP);
        assert_eq!(first.left_out_functions, 11 - MAX_BLOCKS_PER_STRIP);
        assert_eq!(strip_blocks(&index, &scene.grounds[1]), ["f1x0", "f1x1"]);
        assert_eq!(strip_blocks(&index, &scene.grounds[2]), ["f2x0", "f2x1"]);
        assert_tidy(&scene, "eight areas");
        assert_eq!(build_feature_areas(&index, &all, &|_| NAME_DEPTH), scene);
        // A long name gets its room on every area.
        let long = build_feature_areas(&index, &all, &|_| 300.0);
        assert_tidy(&long, "eight areas, long names");
        for (short, long) in scene.grounds.iter().zip(&long.grounds) {
            assert!((long.area.depth - short.area.depth - (300.0 - NAME_DEPTH)).abs() < 0.01);
        }
    }

    #[test]
    fn no_areas_make_an_empty_scene() {
        let scene = place_feature_areas(&[]);
        assert!(scene.grounds.is_empty() && scene.items().is_empty());
        assert_eq!(scene.paint_order(&StackProjection::new(45.0, 35.0)), []);
    }

    #[test]
    fn functions_come_in_the_order_they_are_first_reached() {
        // 0 calls 1, 1 calls 2, 3 calls 2; given in the order 2, 3, 1, 0.
        // 3 and 0 are reached by no other; 2 is one call from 3.
        let calls = BTreeMap::from([(0, vec![1]), (1, vec![2]), (3, vec![2])]);
        assert_eq!(reach_order(&calls, &[2, 3, 1, 0]), [3, 0, 2, 1]);
        // Through a function that is not on the strip.
        assert_eq!(reach_order(&calls, &[2, 0]), [0, 2]);
        // A loop keeps the given order.
        let ring = BTreeMap::from([(0, vec![1]), (1, vec![0])]);
        assert_eq!(reach_order(&ring, &[1, 0]), [1, 0]);
    }

    // -----------------------------------------------------------------
    // A picture to look at, without a window
    // -----------------------------------------------------------------

    /// Writes SVG pictures of the scene when `UND_FEATURE_SVG` names a
    /// folder: `cargo test -p und-core layout_features -- --nocapture`
    /// with it set. Without it, the test does nothing.
    #[test]
    fn write_pictures_to_look_at() {
        let Some(folder) = std::env::var_os("UND_FEATURE_SVG") else {
            return;
        };
        let folder = PathBuf::from(folder);
        fs::create_dir_all(&folder).unwrap();
        let (index, requests, explained) = webapp("pictures");
        let scene = build_feature_strips(&index, &requests, &explained, &|_| NAME_DEPTH).unwrap();
        let names: Vec<String> = explained.features.iter().map(|f| f.name.clone()).collect();
        fs::write(
            folder.join("webapp-b3.svg"),
            picture(&index, &scene, &names),
        )
        .unwrap();
        fs::write(folder.join("webapp-plan.svg"), plan(&index, &scene)).unwrap();
        let exact = build_parts(&index, &requests).unwrap();
        fs::write(
            folder.join("webapp-exact.svg"),
            picture(&index, &exact, &names),
        )
        .unwrap();
        for count in [1, 8, 16] {
            let (index, requests, explained) = many(count);
            let scene =
                build_feature_strips(&index, &requests, &explained, &|_| NAME_DEPTH).unwrap();
            let names: Vec<String> = explained.features.iter().map(|f| f.name.clone()).collect();
            fs::write(
                folder.join(format!("many-{count}.svg")),
                picture(&index, &scene, &names),
            )
            .unwrap();
        }
    }

    const FEATURE_COLORS: [&str; 8] = [
        "#5b7bd5", "#4fa39a", "#9a6fc4", "#c9a640", "#d0705a", "#6aa84f", "#c06090", "#5aa0c8",
    ];

    fn color_of(scene: &PartsScene, item: PartsItem) -> (&'static str, &'static str) {
        let ground = match item {
            PartsItem::Ground(g) => g,
            PartsItem::Slab(at) => at.ground,
            PartsItem::Block(at) => at.ground,
            PartsItem::Bridge(_) => return ("#8fb3ff", "#8fb3ff"),
        };
        let ground = &scene.grounds[ground];
        let base = match (ground.feature, ground.side) {
            (Some(f), _) => FEATURE_COLORS[f % FEATURE_COLORS.len()],
            (None, GroundSide::Sends) => "#4a6aa8",
            (None, GroundSide::Answers) => "#8a6a48",
        };
        match item {
            PartsItem::Ground(_) => ("#1b1e26", base),
            PartsItem::Slab(_) => ("#2a2f3a", base),
            _ => (base, "#0d0f14"),
        }
    }

    /// The scene as the first camera sees it: each box as its three seen
    /// faces, in paint order, with the names of blocks, strips and
    /// bridges.
    pub(crate) fn picture(index: &GraphIndex, scene: &PartsScene, names: &[String]) -> String {
        let projection = StackProjection::new(45.0, 35.264);
        let (mx, mz) = scene.middle();
        let point = |x: f32, y: f32, z: f32| projection.project(x - mx, y, z - mz);
        let mut shapes: Vec<String> = Vec::new();
        let (mut low, mut high) = ((f32::MAX, f32::MAX), (f32::MIN, f32::MIN));
        let mut polygon =
            |points: &[(f32, f32)], fill: &str, stroke: &str, shapes: &mut Vec<String>| {
                let text: Vec<String> = points
                    .iter()
                    .map(|&(x, y)| {
                        low = (low.0.min(x), low.1.min(y));
                        high = (high.0.max(x), high.1.max(y));
                        format!("{x:.1},{y:.1}")
                    })
                    .collect();
                shapes.push(format!(
                "<polygon points=\"{}\" fill=\"{fill}\" stroke=\"{stroke}\" stroke-width=\"0.8\"/>",
                text.join(" ")
            ));
            };
        let mut labels: Vec<String> = Vec::new();
        for item in scene.paint_order(&projection) {
            if let PartsItem::Slab(at) = item {
                if !scene.slab(at).drawn {
                    continue;
                }
            }
            let a = scene.area(item);
            let (x0, y0, z0) = (a.x, a.y, a.z);
            let (x1, y1, z1) = (a.x + a.width, a.y + a.height, a.z + a.depth);
            let (fill, stroke) = color_of(scene, item);
            // Seen at this turn: the top, the side at the smaller `x` and
            // the side at the smaller `z`.
            polygon(
                &[
                    point(x0, y1, z0),
                    point(x1, y1, z0),
                    point(x1, y1, z1),
                    point(x0, y1, z1),
                ],
                fill,
                stroke,
                &mut shapes,
            );
            polygon(
                &[
                    point(x0, y0, z0),
                    point(x0, y1, z0),
                    point(x0, y1, z1),
                    point(x0, y0, z1),
                ],
                fill,
                stroke,
                &mut shapes,
            );
            polygon(
                &[
                    point(x0, y0, z0),
                    point(x1, y0, z0),
                    point(x1, y1, z0),
                    point(x0, y1, z0),
                ],
                fill,
                stroke,
                &mut shapes,
            );
            shapes.push(format!(
                "<polygon points=\"{0:.1},{1:.1} {2:.1},{3:.1} {4:.1},{5:.1} {6:.1},{7:.1}\" fill=\"#000\" opacity=\"0.25\"/>",
                point(x0, y0, z0).0, point(x0, y0, z0).1,
                point(x0, y1, z0).0, point(x0, y1, z0).1,
                point(x0, y1, z1).0, point(x0, y1, z1).1,
                point(x0, y0, z1).0, point(x0, y0, z1).1,
            ));
            let (cx, cy) = point(a.x + a.width / 2.0, y1, a.z + a.depth / 2.0);
            match item {
                PartsItem::Block(at) => labels.push(format!(
                    "<text x=\"{cx:.1}\" y=\"{cy:.1}\" font-size=\"9\" fill=\"#fff\" text-anchor=\"middle\" font-family=\"monospace\">{}</text>",
                    index.nodes()[scene.block(at).node].name
                )),
                PartsItem::Ground(g) => {
                    let ground = &scene.grounds[g];
                    let text = match ground.feature {
                        Some(f) => names[f].clone(),
                        None => ground.name.to_lowercase(),
                    };
                    let (nx, ny) = point(x1 - 6.0, 0.0, z1 - 10.0);
                    labels.push(format!(
                        "<text x=\"{nx:.1}\" y=\"{ny:.1}\" font-size=\"13\" fill=\"#e8e8e8\" font-family=\"sans-serif\" font-weight=\"bold\">{text}</text>"
                    ));
                }
                PartsItem::Bridge(b) => {
                    let bridge = &scene.bridges[b];
                    let (bx, by) = point(a.x, y1, a.z + 30.0);
                    labels.push(format!(
                        "<text x=\"{bx:.1}\" y=\"{by:.1}\" font-size=\"8\" fill=\"#cfe0ff\" font-family=\"monospace\">{} {}</text>",
                        bridge.method.as_deref().unwrap_or("?"),
                        bridge.path
                    ));
                }
                PartsItem::Slab(_) => {}
            }
        }
        let pad = 40.0;
        format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"{:.1} {:.1} {:.1} {:.1}\" width=\"{:.0}\" height=\"{:.0}\"><rect x=\"{:.1}\" y=\"{:.1}\" width=\"100%\" height=\"100%\" fill=\"#0d0f14\"/>{}{}</svg>",
            low.0 - pad,
            low.1 - pad,
            high.0 - low.0 + 2.0 * pad,
            high.1 - low.1 + 2.0 * pad,
            (high.0 - low.0 + 2.0 * pad) * 1.5,
            (high.1 - low.1 + 2.0 * pad) * 1.5,
            low.0 - pad,
            low.1 - pad,
            shapes.join(""),
            labels.join("")
        )
    }

    /// The ground plan seen from above, larger `z` at the top.
    pub(crate) fn plan(index: &GraphIndex, scene: &PartsScene) -> String {
        let bounds = scene.bounds();
        let top = bounds.z + bounds.depth;
        let mut shapes = Vec::new();
        for item in scene.paint_order(&StackProjection::new(0.0, 90.0)) {
            let a = scene.area(item);
            let (fill, stroke) = color_of(scene, item);
            shapes.push(format!(
                "<rect x=\"{:.1}\" y=\"{:.1}\" width=\"{:.1}\" height=\"{:.1}\" fill=\"{fill}\" stroke=\"{stroke}\" opacity=\"0.9\"/>",
                a.x,
                top - a.z - a.depth,
                a.width,
                a.depth
            ));
            if let PartsItem::Block(at) = item {
                shapes.push(format!(
                    "<text x=\"{:.1}\" y=\"{:.1}\" font-size=\"8\" fill=\"#fff\" transform=\"rotate(-90 {0:.1} {1:.1})\" font-family=\"monospace\">{}</text>",
                    a.x + a.width / 2.0 + 3.0,
                    top - a.z - 4.0,
                    index.nodes()[scene.block(at).node].name
                ));
            }
        }
        format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"-20 -20 {:.1} {:.1}\" width=\"{:.0}\" height=\"{:.0}\"><rect x=\"-20\" y=\"-20\" width=\"100%\" height=\"100%\" fill=\"#0d0f14\"/>{}</svg>",
            bounds.width + 40.0,
            bounds.depth + 40.0,
            bounds.width + 40.0,
            bounds.depth + 40.0,
            shapes.join("")
        )
    }
}
