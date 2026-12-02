//! The picture by feature as islands (board B5, the middle look): each
//! feature a coding agent found is one island of ground, with its web app
//! blocks and, in front of them, the server blocks that answer its
//! requests. `layout_features` lays the same features out as strips.
//!
//! The axes are those of `layout_parts`, and on every island the web app
//! lies at the larger `z` and the server at the smaller `z`, as in the
//! exact picture, so a bridge runs along `z` from the web app's end (the
//! frame grows bridges from there). An island holds, from its far edge:
//! room for the feature's name, its web app blocks in one or two columns
//! along `z`, a gap, the blocks that answer its bridges in one row, and the
//! other server blocks of the feature in rows in front.
//!
//! Between the two columns of web app blocks (beside the one column, when
//! there is one) runs a band where the bridges lie. Each answering block
//! stands right in front of the band, at the place of its bridges, so
//! every bridge is straight, starts beside its sending block, ends on the
//! face of its answering block and passes no other block.
//!
//! The islands lie on a loose grid in the recipe's order: two columns for
//! up to four islands, three for more, the first at the back left (the
//! largest `z`, the smallest `x`). This file places the boxes and draws
//! nothing.

use std::collections::BTreeMap;

use crate::explain::{Explained, Feature};
use crate::layout_features::{
    covers_request, feature_blocks, AreaBlock, FeatureBlocks, HANDLER_GAP, MAX_BLOCKS_PER_STRIP,
    NAME_DEPTH, STRIP_GAP,
};
use crate::layout_parts::{
    build_parts, lines_of, sending_facts, BlockRef, BlockRole, BlockSize, Box3, DoesNotFit,
    GroundSide, PartsBlock, PartsBridge, PartsGround, PartsScene, PartsSlab, SlabRef, BLOCK_DEPTH,
    BLOCK_GAP, BLOCK_WIDTH, BRIDGE_HEIGHT, BRIDGE_WIDTH, GROUND_MARGIN, GROUND_THICKNESS, LANE_GAP,
    SLAB_HEIGHT,
};
use crate::parts::PartKind;
use crate::requests::Requests;
use crate::view::GraphIndex;

/// Between two islands of the grid, along `x` and along `z`.
pub const ISLAND_GAP: f32 = 2.0 * STRIP_GAP;
/// On an island, between its web app blocks and the blocks that answer
/// them: the stretch of ground the bridges cross.
pub const INNER_GAP: f32 = HANDLER_GAP;
/// Up to this many islands lie in two columns; more in three.
const TWO_COLUMNS_UP_TO: usize = 4;

/// One island before it is placed.
struct Island {
    feature: usize,
    part: usize,
    kind: PartKind,
    name: String,
    /// The web app blocks, in the order of the feature's functions.
    web: Vec<AreaBlock>,
    /// The blocks that answer a bridge of this island, in the order of the
    /// bridges along `x`, each with its number of bridges.
    handlers: Vec<(AreaBlock, usize)>,
    /// The feature's other server blocks.
    server: Vec<AreaBlock>,
    left_out_functions: usize,
    name_depth: f32,
}

/// Where the parts of a placed island are, for the bridges: its ground's
/// number, and the slab of each handler (the web app's slabs come first,
/// in order).
struct Placed {
    ground: usize,
    handler_slabs: Vec<usize>,
}

/// Lays out the project in `index` by the features in `explained` as
/// islands: one per feature, at most `MAX_STRIPS`, the others counted in
/// `left_out_features`.
///
/// - The web app blocks of an island are chosen as on a strip
///   (`build_feature_strips`): the functions its feature covers that are
///   on the exact picture's sending ground, or that the recipe's `show`
///   names; a function two features cover stands on its `home` only; at
///   most `MAX_BLOCKS_PER_STRIP`, in the order they are first reached.
/// - A bridge starts where its sending function stands; when that has no
///   block, on the first island whose feature lists the request and has a
///   web app block. With neither, it is left out.
/// - The block that answers a bridge stands on one island: the one the
///   recipe's `home` names, when that feature lists it; else the island
///   that sends it the most bridges (of two, the first). A bridge from any
///   other island would have to bend or pass over blocks, so it is left
///   out and counted.
/// - The other server blocks of the exact picture that a feature lists
///   stand on that feature's island (its `home` when two list it), in
///   front of the answering blocks. A server block no feature lists and no
///   bridge ends on is not shown.
/// - At most `MAX_BLOCKS_PER_STRIP` server blocks on an island, the
///   answering ones first; the rest are counted in the island's
///   `left_out_functions`, and their bridges in `left_out_bridges`.
/// - Every block keeps the exact facts of `build_parts`. A server block is
///   told apart by its slab's file, which is in the server's part.
///
/// A project that does not fit the exact picture (no server, or none that
/// answers) gets islands of its functions only, as `build_feature_areas`
/// chooses them, on the same grid; this never fails. `name_depth` is the
/// room a feature's name needs at the island's far edge, as for strips.
/// The same input gives the same scene every time.
pub fn build_feature_islands(
    index: &GraphIndex,
    requests: &Requests,
    explained: &Explained,
    name_depth: &dyn Fn(&Feature) -> f32,
) -> Result<PartsScene, DoesNotFit> {
    let Ok(exact) = build_parts(index, requests) else {
        return Ok(functions_only(index, explained, name_depth));
    };
    let sending = &exact.grounds[0];
    let part = sending.part;
    let on_picture: BTreeMap<usize, &PartsBlock> = sending
        .slabs
        .iter()
        .flat_map(|slab| &slab.blocks)
        .map(|block| (block.node, block))
        .collect();
    // The answering blocks of the exact picture, by node, with their file.
    let answering: BTreeMap<usize, (usize, &PartsBlock)> = exact.grounds[1..]
        .iter()
        .flat_map(|ground| &ground.slabs)
        .flat_map(|slab| slab.blocks.iter().map(move |block| (slab.file, block)))
        .map(|(file, block)| (block.node, (file, block)))
        .collect();
    let in_part = |node: usize| {
        index
            .file_of(node)
            .and_then(|file| index.part_number_of(file))
            == Some(part)
    };
    let (web_chosen, left_out_features) = feature_blocks(index, explained, |node, shown| {
        on_picture.contains_key(&node) || (shown && in_part(node))
    });
    let (server_listed, _) =
        feature_blocks(index, explained, |node, _| answering.contains_key(&node));
    let facts = sending_facts(index, requests, part);
    let web_block = |node: usize| -> AreaBlock {
        let block = match on_picture.get(&node) {
            Some(&block) => block.clone(),
            None => {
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
                    area: unplaced(),
                }
            }
        };
        AreaBlock {
            file: index.file_of(node).unwrap_or(node),
            block,
        }
    };
    let server_block = |node: usize| -> AreaBlock {
        let (file, block) = answering[&node];
        AreaBlock {
            file,
            block: block.clone(),
        }
    };
    let count = web_chosen.len();

    // Where each bridge of the exact picture starts: (island, web block).
    let mut stands_on: BTreeMap<usize, (usize, usize)> = BTreeMap::new();
    for (island, chosen) in web_chosen.iter().enumerate() {
        for (at, &node) in chosen.nodes.iter().enumerate() {
            stands_on.insert(node, (island, at));
        }
    }
    let mut left_out = exact.left_out_bridges;
    let mut starts: Vec<(usize, usize, Option<usize>)> = Vec::new();
    for (number, bridge) in exact.bridges.iter().enumerate() {
        let sender = bridge.from.function.unwrap_or(bridge.from.file);
        if let Some(&(island, at)) = stands_on.get(&sender) {
            starts.push((number, island, Some(at)));
        } else if let Some(island) = (0..count).find(|&island| {
            !web_chosen[island].nodes.is_empty()
                && covers_request(&explained.features[web_chosen[island].feature], bridge)
        }) {
            starts.push((number, island, None));
        } else {
            left_out += 1;
        }
    }

    // The island of each answering block with a bridge.
    let handler_node = |bridge: usize| exact.block(exact.bridges[bridge].to_block).node;
    let listed_on = |node: usize| {
        server_listed
            .iter()
            .position(|chosen| chosen.nodes.contains(&node))
    };
    let explicit_home = |node: usize| {
        let key = explained.recipe.home.get(&index.nodes()[node].id)?;
        let island = web_chosen
            .iter()
            .position(|chosen| &explained.features[chosen.feature].key == key)?;
        (listed_on(node) == Some(island)).then_some(island)
    };
    let mut sends: BTreeMap<usize, BTreeMap<usize, usize>> = BTreeMap::new();
    for &(bridge, island, _) in &starts {
        *sends
            .entry(handler_node(bridge))
            .or_default()
            .entry(island)
            .or_default() += 1;
    }
    let handler_island: BTreeMap<usize, usize> = sends
        .iter()
        .map(|(&node, islands)| {
            let most = islands
                .iter()
                .max_by_key(|&(&island, &n)| (n, std::cmp::Reverse(island)))
                .map(|(&island, _)| island)
                .expect("a handler has a bridge");
            (node, explicit_home(node).unwrap_or(most))
        })
        .collect();
    let before = starts.len();
    starts.retain(|&(bridge, island, _)| handler_island[&handler_node(bridge)] == island);
    left_out += before - starts.len();

    // Each island's server blocks: the answering ones in the order of
    // their bridges along the exact picture, then the listed ones.
    let info = &index.parts()[part];
    let mut islands: Vec<Island> = Vec::with_capacity(count);
    let mut kept_starts: Vec<(usize, usize, Option<usize>)> = Vec::new();
    for (island, chosen) in web_chosen.iter().enumerate() {
        let mut handlers: Vec<usize> = Vec::new();
        for &(bridge, from, _) in &starts {
            let node = handler_node(bridge);
            if from == island && !handlers.contains(&node) {
                handlers.push(node);
            }
        }
        handlers.sort_by(|a, b| {
            let at = |node: usize| {
                let block = answering[&node].1;
                (exact_ground_of(&exact, node), block.area.x)
            };
            at(*a).partial_cmp(&at(*b)).expect("places are numbers")
        });
        let cut = handlers.len().saturating_sub(MAX_BLOCKS_PER_STRIP);
        handlers.truncate(MAX_BLOCKS_PER_STRIP);
        let listed: Vec<usize> = server_listed
            .iter()
            .find(|listed| listed.feature == chosen.feature)
            .map(|listed: &FeatureBlocks| listed.nodes.clone())
            .unwrap_or_default()
            .into_iter()
            .filter(|node| !handler_island.contains_key(node))
            .collect();
        let room = MAX_BLOCKS_PER_STRIP - handlers.len();
        let server: Vec<usize> = listed.iter().copied().take(room).collect();
        let server_left_out = cut + listed.len() - server.len();
        for &(bridge, from, at) in &starts {
            if from == island && handlers.contains(&handler_node(bridge)) {
                kept_starts.push((bridge, from, at));
            }
        }
        islands.push(Island {
            feature: chosen.feature,
            part,
            kind: info.kind,
            name: info.name.clone(),
            web: chosen.nodes.iter().map(|&node| web_block(node)).collect(),
            handlers: handlers
                .iter()
                .map(|&node| {
                    let bridges = starts
                        .iter()
                        .filter(|&&(bridge, from, _)| {
                            from == island && handler_node(bridge) == node
                        })
                        .count();
                    (server_block(node), bridges)
                })
                .collect(),
            server: server.iter().map(|&node| server_block(node)).collect(),
            left_out_functions: chosen.left_out_functions + server_left_out,
            name_depth: name_depth(&explained.features[chosen.feature]),
        });
    }
    left_out += starts.len() - kept_starts.len();

    let (mut scene, placed) = place_islands(&islands);
    // The bridges, side by side on the face of their answering block.
    let mut bridges: Vec<PartsBridge> = Vec::with_capacity(kept_starts.len());
    for (island, at) in placed.iter().enumerate() {
        let ground = &scene.grounds[at.ground];
        for (h, &slab) in at.handler_slabs.iter().enumerate() {
            let node = islands[island].handlers[h].0.block.node;
            let face = ground.slabs[slab].blocks[0].area;
            let mine: Vec<&(usize, usize, Option<usize>)> = kept_starts
                .iter()
                .filter(|&&(bridge, from, _)| from == island && handler_node(bridge) == node)
                .collect();
            let lanes = mine.len() as f32;
            let filled = lanes * BRIDGE_WIDTH + (lanes - 1.0) * LANE_GAP;
            let mut lane_x = face.x + (BLOCK_WIDTH - filled) / 2.0;
            for &&(bridge, _, from_at) in &mine {
                let exact_bridge = &exact.bridges[bridge];
                let from_slab = match from_at {
                    Some(web) => web,
                    None => ground.slabs[..islands[island].web.len()]
                        .iter()
                        .position(|slab| slab.file == exact_bridge.from.file)
                        .unwrap_or(0),
                };
                let begin = ground.slabs[from_slab].area;
                let end_z = face.z + face.depth;
                bridges.push(PartsBridge {
                    method: exact_bridge.method.clone(),
                    path: exact_bridge.path.clone(),
                    from: exact_bridge.from.clone(),
                    to: exact_bridge.to.clone(),
                    from_slab: SlabRef {
                        ground: at.ground,
                        slab: from_slab,
                    },
                    from_block: from_at.map(|web| BlockRef {
                        ground: at.ground,
                        slab: web,
                        block: 0,
                    }),
                    to_block: BlockRef {
                        ground: at.ground,
                        slab,
                        block: 0,
                    },
                    area: Box3 {
                        x: lane_x,
                        y: SLAB_HEIGHT,
                        z: end_z,
                        width: BRIDGE_WIDTH,
                        height: BRIDGE_HEIGHT,
                        depth: begin.z + begin.depth - end_z,
                    },
                });
                lane_x += BRIDGE_WIDTH + LANE_GAP;
            }
        }
    }
    bridges.sort_by(|a, b| {
        (a.area.x, a.area.z)
            .partial_cmp(&(b.area.x, b.area.z))
            .expect("places are numbers")
    });
    scene.bridges = bridges;
    scene.left_out_bridges = left_out;
    scene.other_requests = exact.other_requests;
    scene.left_out_features = left_out_features;
    Ok(scene)
}

/// The answering ground of the exact picture a node stands on.
fn exact_ground_of(exact: &PartsScene, node: usize) -> usize {
    exact
        .grounds
        .iter()
        .position(|ground| {
            ground
                .slabs
                .iter()
                .any(|slab| slab.blocks.iter().any(|block| block.node == node))
        })
        .unwrap_or(usize::MAX)
}

fn unplaced() -> Box3 {
    Box3 {
        x: 0.0,
        y: 0.0,
        z: 0.0,
        width: 0.0,
        height: 0.0,
        depth: 0.0,
    }
}

/// Islands of functions only, for a project with no server that answers:
/// the blocks `build_feature_areas` chooses, on the grid.
fn functions_only(
    index: &GraphIndex,
    explained: &Explained,
    name_depth: &dyn Fn(&Feature) -> f32,
) -> PartsScene {
    let (chosen, left_out_features) = feature_blocks(index, explained, |_, _| true);
    let islands: Vec<Island> = chosen
        .iter()
        .map(|chosen| {
            let part = chosen.nodes.iter().find_map(|&node| {
                index
                    .file_of(node)
                    .and_then(|file| index.part_number_of(file))
            });
            let (kind, name) = part
                .and_then(|part| index.parts().get(part))
                .map_or((PartKind::Code, String::new()), |info| {
                    (info.kind, info.name.clone())
                });
            Island {
                feature: chosen.feature,
                part: part.unwrap_or(0),
                kind,
                name,
                web: chosen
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
                                area: unplaced(),
                            },
                        }
                    })
                    .collect(),
                handlers: Vec::new(),
                server: Vec::new(),
                left_out_functions: chosen.left_out_functions,
                name_depth: name_depth(&explained.features[chosen.feature]),
            }
        })
        .collect();
    let (mut scene, _) = place_islands(&islands);
    scene.left_out_features = left_out_features;
    scene
}

/// One island laid out on its own, its far edge at `z = 0` and its low-`x`
/// edge at `x = 0`: the ground, its slabs (web app, answering, other
/// server, in that order) and its size.
fn lay_out_island(island: &Island) -> PartsGround {
    let pitch = BLOCK_WIDTH + BLOCK_GAP;
    let columns = if island.web.len() <= 2 { 1 } else { 2 };
    let handlers = island.handlers.len();
    let band = if handlers == 0 {
        0.0
    } else {
        handlers as f32 * BLOCK_WIDTH + (handlers - 1) as f32 * HANDLER_GAP
    };
    // Along `x`, inside the web app part: the columns and the band.
    let (column_x, band_x, web_width): ([f32; 2], f32, f32) = if columns == 1 {
        let column = if band > 0.0 { band + BLOCK_GAP } else { 0.0 };
        ([column, column], 0.0, column + BLOCK_WIDTH)
    } else if band > 0.0 {
        let right = BLOCK_WIDTH + BLOCK_GAP + band + BLOCK_GAP;
        ([0.0, right], BLOCK_WIDTH + BLOCK_GAP, right + BLOCK_WIDTH)
    } else {
        ([0.0, pitch], 0.0, pitch + BLOCK_WIDTH)
    };
    let web_width = if island.web.is_empty() {
        0.0
    } else {
        web_width
    };
    // The other server blocks in rows no wider than the rest of the
    // island, at least one block to a row.
    let limit = web_width.max(band).max(BLOCK_WIDTH);
    let per_row = (((limit + BLOCK_GAP) / pitch).floor() as usize).max(1);
    let server_rows: Vec<&[AreaBlock]> = island.server.chunks(per_row).collect();
    let row_width = |n: usize| n as f32 * BLOCK_WIDTH + (n.max(1) - 1) as f32 * BLOCK_GAP;
    let content = server_rows
        .iter()
        .map(|row| row_width(row.len()))
        .fold(web_width.max(band).max(BLOCK_WIDTH), f32::max);
    let width = content + 2.0 * GROUND_MARGIN;
    // The web app part is centered; the band, and so the answering row,
    // move with it.
    let web_left = GROUND_MARGIN + (content - web_width.max(band)) / 2.0;

    let name_depth = island.name_depth.max(NAME_DEPTH);
    let mut slabs: Vec<PartsSlab> = Vec::new();
    let stand = |placed: &AreaBlock, x: f32, z: f32, side: GroundSide| {
        let mut block = placed.block.clone();
        block.area = Box3 {
            x,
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
            side,
            area: Box3 {
                x,
                y: 0.0,
                z,
                width: BLOCK_WIDTH,
                height: 0.0,
                depth: BLOCK_DEPTH,
            },
        }
    };
    // From the far edge (`z = 0`) toward the front (negative `z`).
    let mut z = -GROUND_MARGIN - name_depth;
    let web_rows = island.web.len().div_ceil(columns);
    for (number, placed) in island.web.iter().enumerate() {
        let (row, column) = (number / columns, number % columns);
        let top = z - row as f32 * (BLOCK_DEPTH + BLOCK_GAP);
        slabs.push(stand(
            placed,
            web_left + column_x[column],
            top - BLOCK_DEPTH,
            GroundSide::Sends,
        ));
    }
    if web_rows > 0 {
        z -= web_rows as f32 * BLOCK_DEPTH + (web_rows - 1) as f32 * BLOCK_GAP;
    }
    let behind_web = |z: f32| if web_rows > 0 { z - INNER_GAP } else { z };
    if handlers > 0 {
        z = behind_web(z);
        for (number, (placed, _)) in island.handlers.iter().enumerate() {
            let x = web_left + band_x + number as f32 * (BLOCK_WIDTH + HANDLER_GAP);
            slabs.push(stand(placed, x, z - BLOCK_DEPTH, GroundSide::Answers));
        }
        z -= BLOCK_DEPTH;
    }
    if !server_rows.is_empty() {
        z = if handlers > 0 {
            z - BLOCK_GAP
        } else {
            behind_web(z)
        };
        for (row, blocks) in server_rows.iter().enumerate() {
            let top = z - row as f32 * (BLOCK_DEPTH + BLOCK_GAP);
            let left = GROUND_MARGIN + (content - row_width(blocks.len())) / 2.0;
            for (number, placed) in blocks.iter().enumerate() {
                slabs.push(stand(
                    placed,
                    left + number as f32 * pitch,
                    top - BLOCK_DEPTH,
                    GroundSide::Answers,
                ));
            }
        }
        z -= server_rows.len() as f32 * BLOCK_DEPTH + (server_rows.len() - 1) as f32 * BLOCK_GAP;
    }
    if slabs.is_empty() {
        z -= BLOCK_DEPTH;
    }
    let depth = -(z - GROUND_MARGIN);
    PartsGround {
        part: island.part,
        kind: island.kind,
        name: island.name.clone(),
        // The ground's side colors it as the web app's; a server block on
        // it is known by the part of its slab's file.
        side: GroundSide::Sends,
        slabs,
        quiet_files: 0,
        left_out_functions: island.left_out_functions,
        feature: Some(island.feature),
        area: Box3 {
            x: 0.0,
            y: -GROUND_THICKNESS,
            z: -depth,
            width,
            height: GROUND_THICKNESS,
            depth,
        },
    }
}

/// Places the islands on the grid, in order: row by row from the back (the
/// largest `z`), and in a row from the left (the smallest `x`). In a
/// column the islands share their left edge, in a row their far edge, so
/// the names lie in lines. The scene starts at `x = 0` and `z = 0`.
fn place_islands(islands: &[Island]) -> (PartsScene, Vec<Placed>) {
    let grounds: Vec<PartsGround> = islands.iter().map(lay_out_island).collect();
    let columns = if islands.len() <= TWO_COLUMNS_UP_TO {
        2
    } else {
        3
    }
    .min(islands.len().max(1));
    let rows = islands.len().div_ceil(columns);
    let mut widths = vec![0.0f32; columns];
    let mut depths = vec![0.0f32; rows];
    for (number, ground) in grounds.iter().enumerate() {
        let (row, column) = (number / columns, number % columns);
        widths[column] = widths[column].max(ground.area.width);
        depths[row] = depths[row].max(ground.area.depth);
    }
    let column_x: Vec<f32> = (0..columns)
        .map(|column| widths[..column].iter().sum::<f32>() + column as f32 * ISLAND_GAP)
        .collect();
    let row_far: Vec<f32> = (0..rows)
        .map(|row| -(depths[..row].iter().sum::<f32>() + row as f32 * ISLAND_GAP))
        .collect();
    // A last row with fewer islands stands in the middle under the others.
    let full = column_x[columns - 1] + widths[columns - 1];
    let in_last = grounds.len() - (rows - 1) * columns;
    let last_shift = if rows > 1 && in_last < columns {
        let used = column_x[in_last - 1] + grounds[grounds.len() - 1].area.width;
        (full - used) / 2.0
    } else {
        0.0
    };
    let mut scene = PartsScene {
        grounds: Vec::with_capacity(grounds.len()),
        bridges: Vec::new(),
        left_out_bridges: 0,
        other_requests: 0,
        left_out_features: 0,
    };
    let mut placed = Vec::with_capacity(grounds.len());
    for (number, mut ground) in grounds.into_iter().enumerate() {
        let (row, column) = (number / columns, number % columns);
        let shift = if row + 1 == rows { last_shift } else { 0.0 };
        let (dx, dz) = (column_x[column] + shift, row_far[row]);
        ground.area.x += dx;
        ground.area.z += dz;
        for slab in &mut ground.slabs {
            slab.area.x += dx;
            slab.area.z += dz;
            for block in &mut slab.blocks {
                block.area.x += dx;
                block.area.z += dz;
            }
        }
        let web = islands[number].web.len();
        placed.push(Placed {
            ground: number,
            handler_slabs: (web..web + islands[number].handlers.len()).collect(),
        });
        scene.grounds.push(ground);
    }
    if !scene.grounds.is_empty() {
        let bounds = scene.bounds();
        scene.shift(-bounds.x, -bounds.z);
    }
    (scene, placed)
}

/// The nodes that stand on islands, to compare two scenes in tests.
#[cfg(test)]
fn nodes_on(scene: &PartsScene, ground: usize) -> Vec<usize> {
    scene.grounds[ground]
        .slabs
        .iter()
        .flat_map(|slab| &slab.blocks)
        .map(|block| block.node)
        .collect()
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::PathBuf;

    use std::collections::BTreeSet;

    use super::*;
    use crate::explain::Arrangement;
    use crate::layout_features::tests::{feature, fixture, many, picture, plan, webapp};
    use crate::layout_features::{build_feature_areas, MAX_STRIPS};
    use crate::layout_parts::tests::{
        assert_no_box_overlaps, assert_paints_back_to_front, owned, project, SAMPLE,
    };
    use crate::layout_parts::PartsItem;
    use crate::layout_stack::StackProjection;

    fn least(_: &Feature) -> f32 {
        NAME_DEPTH
    }

    fn names<'a>(index: &'a GraphIndex, scene: &PartsScene, ground: usize) -> Vec<&'a str> {
        nodes_on(scene, ground)
            .into_iter()
            .map(|node| index.nodes()[node].name.as_str())
            .collect()
    }

    /// The blocks of an island that stand for server code.
    fn server_names<'a>(
        index: &'a GraphIndex,
        scene: &PartsScene,
        ground: usize,
        web_part: usize,
    ) -> Vec<&'a str> {
        scene.grounds[ground]
            .slabs
            .iter()
            .filter(|slab| index.part_number_of(slab.file) != Some(web_part))
            .map(|slab| index.nodes()[slab.blocks[0].node].name.as_str())
            .collect()
    }

    /// Everything the islands promise.
    fn assert_tidy(scene: &PartsScene, label: &str) {
        assert_no_box_overlaps(scene);
        // Islands do not touch: at least the gap apart along `x` or `z`.
        for (a, first) in scene.grounds.iter().enumerate() {
            assert!(
                first.feature.is_some(),
                "{label}: every ground is an island"
            );
            for second in &scene.grounds[a + 1..] {
                let (p, q) = (first.area, second.area);
                let apart_x = (q.x - (p.x + p.width)).max(p.x - (q.x + q.width));
                let apart_z = (q.z - (p.z + p.depth)).max(p.z - (q.z + q.depth));
                assert!(
                    apart_x >= ISLAND_GAP - 0.01 || apart_z >= ISLAND_GAP - 0.01,
                    "{label}: two islands are too close"
                );
            }
        }
        for (g, ground) in scene.grounds.iter().enumerate() {
            let a = ground.area;
            let blocks: Vec<Box3> = ground
                .slabs
                .iter()
                .flat_map(|slab| &slab.blocks)
                .map(|block| block.area)
                .collect();
            for slab in &ground.slabs {
                assert!(!slab.drawn && slab.area.height == 0.0 && slab.blocks.len() == 1);
            }
            if blocks.is_empty() {
                continue;
            }
            // On its island, inside its margin, below the name's room.
            let low_x = blocks.iter().map(|b| b.x).fold(f32::INFINITY, f32::min);
            let high_x = blocks
                .iter()
                .map(|b| b.x + b.width)
                .fold(f32::NEG_INFINITY, f32::max);
            let low_z = blocks.iter().map(|b| b.z).fold(f32::INFINITY, f32::min);
            let high_z = blocks
                .iter()
                .map(|b| b.z + b.depth)
                .fold(f32::NEG_INFINITY, f32::max);
            assert!(
                (low_x - a.x - (a.x + a.width - high_x)).abs() < 0.01,
                "{label}: island {g} is not centered"
            );
            assert!(low_x - a.x >= GROUND_MARGIN - 0.01, "{label}: island {g}");
            assert!(
                (low_z - a.z - GROUND_MARGIN).abs() < 0.01,
                "{label}: island {g} front margin"
            );
            assert!(
                a.z + a.depth - high_z >= GROUND_MARGIN + NAME_DEPTH - 0.01,
                "{label}: island {g} has no room for its name"
            );
            // No island is mostly empty: its blocks cover about a quarter or more of
            // the ground inside its margins, below the name; the rest is the
            // stretch the bridges cross.
            let filled: f32 = blocks.iter().map(|b| b.width * b.depth).sum();
            let inner = (a.width - 2.0 * GROUND_MARGIN) * (high_z - low_z);
            assert!(
                filled >= 0.24 * inner,
                "{label}: island {g} is mostly empty"
            );
        }
        // Bridges: straight along `z`, from beside the sending block to the
        // face of the answering block, on one island, over no block.
        for bridge in &scene.bridges {
            let ground = bridge.from_slab.ground;
            assert_eq!(bridge.to_block.ground, ground, "{label}");
            let end = scene.block(bridge.to_block).area;
            let start = scene.slab(bridge.from_slab).area;
            assert_eq!(bridge.area.z, end.z + end.depth, "{label}");
            assert_eq!(
                bridge.area.z + bridge.area.depth,
                start.z + start.depth,
                "{label}"
            );
            assert!(
                end.x <= bridge.area.x && bridge.area.x + bridge.area.width <= end.x + end.width
            );
            let island = scene.grounds[ground].area;
            assert!(
                island.x <= bridge.area.x
                    && bridge.area.x + bridge.area.width <= island.x + island.width
            );
            for slab in &scene.grounds[ground].slabs {
                let block = slab.blocks[0].area;
                let beside = bridge.area.x + bridge.area.width <= block.x + 1e-3
                    || block.x + block.width <= bridge.area.x + 1e-3;
                let outside_z = block.z + block.depth <= bridge.area.z + 1e-3
                    || bridge.area.z + bridge.area.depth <= block.z + 1e-3;
                assert!(beside || outside_z, "{label}: a bridge passes a block");
            }
        }
        for (turn, tilt) in [(45.0, 35.264), (-30.0, 27.0), (120.0, 60.0), (0.0, 90.0)] {
            let projection = StackProjection::new(turn, tilt);
            assert_paints_back_to_front(scene, &projection, &format!("{label}, turn {turn}"));
        }
        if !scene.grounds.is_empty() {
            let bounds = scene.bounds();
            assert_eq!((bounds.x, bounds.z), (0.0, 0.0), "{label}");
        }
    }

    #[test]
    fn the_sample_project_is_three_islands_with_their_server_blocks() {
        let (index, requests, explained) = webapp("islands");
        let scene = build_feature_islands(&index, &requests, &explained, &least).unwrap();
        let exact = build_parts(&index, &requests).unwrap();
        let web_part = exact.grounds[0].part;
        let keys: Vec<&str> = scene
            .grounds
            .iter()
            .map(|g| explained.features[g.feature.unwrap()].key.as_str())
            .collect();
        assert_eq!(
            keys,
            [
                "uploading-a-video",
                "looking-at-past-scans",
                "keeping-scans-on-the-server"
            ]
        );
        // The web app blocks as on the strips, and in front of them the
        // server blocks that answer each island's requests.
        assert_eq!(
            names(&index, &scene, 0),
            ["start", "uploadVideo", "postJson", "upload_video"]
        );
        assert_eq!(
            names(&index, &scene, 1),
            ["listScans", "getScan", "getJson", "get_scan", "list_scans"]
        );
        assert_eq!(names(&index, &scene, 2), ["createScan", "create_scan"]);
        assert_eq!(server_names(&index, &scene, 0, web_part), ["upload_video"]);
        // Every linked request has its bridge, inside one island.
        let facts = |scene: &PartsScene| -> BTreeSet<String> {
            scene
                .bridges
                .iter()
                .map(|b| format!("{:?} {} {:?} {:?}", b.method, b.path, b.from, b.to))
                .collect()
        };
        assert_eq!(facts(&scene), facts(&exact));
        assert_eq!(scene.left_out_bridges, 0);
        for bridge in &scene.bridges {
            let from = scene.block(bridge.from_block.unwrap()).node;
            assert_eq!(Some(from), bridge.from.function);
        }
        // The blocks keep the exact facts.
        for ground in &scene.grounds {
            for slab in &ground.slabs {
                let block = &slab.blocks[0];
                let was = exact
                    .grounds
                    .iter()
                    .flat_map(|g| &g.slabs)
                    .flat_map(|s| &s.blocks)
                    .find(|b| b.node == block.node)
                    .unwrap();
                assert_eq!(
                    (
                        block.role,
                        block.lines,
                        block.size,
                        block.requests,
                        &block.marks
                    ),
                    (was.role, was.lines, was.size, was.requests, &was.marks)
                );
            }
        }
        // The first island at the back left: the largest `z`, the smallest `x`.
        let (first, second, third) = (
            scene.grounds[0].area,
            scene.grounds[1].area,
            scene.grounds[2].area,
        );
        assert!(first.x < second.x && first.z + first.depth == second.z + second.depth);
        // The third in front, in the middle under the two.
        assert!(third.z + third.depth < first.z);
        let middle = (first.x + second.x + second.width) / 2.0;
        assert!((third.x + third.width / 2.0 - middle).abs() < 1.0);
        assert_tidy(&scene, "webapp");
        assert_eq!(
            build_feature_islands(&index, &requests, &explained, &least).unwrap(),
            scene
        );
    }

    #[test]
    fn a_feature_that_sends_nothing_is_a_small_island_of_web_app_blocks() {
        let mut sources = owned(SAMPLE);
        sources.push((
            "web/src/format.ts".to_string(),
            "export function formatDate(day: string) {\n  return day.trim();\n}\n".to_string(),
        ));
        let (index, requests) = project(&sources);
        let features = vec![
            feature(
                "uploading",
                &[
                    "web/src/main.tsx#start",
                    "web/src/api.ts#createScan",
                    "web/src/api.ts#uploadVideo",
                ],
                &["POST /scans", "POST /scans/*/video"],
            ),
            // `deleteScan` sends no request of its own.
            feature("deleting", &["web/src/api.ts#deleteScan"], &[]),
            // Lists a handler that `uploading` sends to: it stands where the
            // bridge starts, and the listing loses.
            feature(
                "keeping",
                &[
                    "web/src/api.ts#listScans",
                    "server/scans.py#create_scan",
                    "server/scans.py#get_scan",
                ],
                &["GET /scans"],
            ),
        ];
        let explained = crate::layout_features::tests::explained(features, &[], &[]);
        let scene = build_feature_islands(&index, &requests, &explained, &least).unwrap();
        let web_part = index
            .part_number_of(index.node_index("web/src/api.ts").unwrap())
            .unwrap();
        assert_eq!(names(&index, &scene, 1), ["deleteScan"]);
        assert!(server_names(&index, &scene, 1, web_part).is_empty());
        assert_eq!(
            server_names(&index, &scene, 0, web_part),
            ["create_scan", "upload_video"]
        );
        // `get_scan` is listed by `keeping`, which does not send to it: it
        // stands there without a bridge; `getScan` is in no feature, so
        // `GET /scans/*` has no block to start from and is counted.
        assert_eq!(
            server_names(&index, &scene, 2, web_part),
            ["list_scans", "get_scan"]
        );
        assert_eq!(scene.bridges.len(), 3);
        assert_eq!(scene.left_out_bridges, 1);
        assert!(scene.bridges.iter().all(|b| b.to_block.ground != 1));
        assert_tidy(&scene, "a feature that sends nothing");
    }

    #[test]
    fn a_handler_two_islands_send_to_stands_on_one_and_the_other_bridge_is_counted() {
        let mut sources = owned(SAMPLE);
        for (path, source) in &mut sources {
            if path == "web/src/api.ts" {
                source.push_str("export function resend(name: string) {\n  return postJson('/scans', { name });\n}\n");
            }
        }
        let (index, requests) = project(&sources);
        let both = crate::layout_features::tests::explained(
            vec![
                feature("first", &["web/src/api.ts#createScan"], &[]),
                feature(
                    "second",
                    &["web/src/api.ts#resend", "server/scans.py#create_scan"],
                    &[],
                ),
            ],
            &[("server/scans.py#create_scan", "second")],
            &[],
        );
        let scene = build_feature_islands(&index, &requests, &both, &least).unwrap();
        let to_create: Vec<usize> = scene
            .bridges
            .iter()
            .filter(|b| b.path == "/scans" && b.method.as_deref() == Some("POST"))
            .map(|b| b.from_slab.ground)
            .collect();
        // The recipe's home names the second island, which lists it.
        assert_eq!(to_create, [1]);
        let exact = build_parts(&index, &requests).unwrap();
        assert_eq!(
            scene.bridges.len() + scene.left_out_bridges,
            exact.bridges.len() + exact.left_out_bridges
        );
        assert_tidy(&scene, "a shared handler");
    }

    #[test]
    fn a_project_without_a_server_is_islands_of_its_functions() {
        let (index, requests, explained) =
            fixture("typescript", "typescript.json", "islands-no-server");
        let scene = build_feature_islands(&index, &requests, &explained, &least).unwrap();
        let areas = build_feature_areas(&index, &explained, &least);
        assert_eq!(scene.grounds.len(), explained.features.len());
        assert!(scene.bridges.is_empty());
        for g in 0..scene.grounds.len() {
            assert_eq!(
                nodes_on(&scene, g),
                nodes_on(&areas, g),
                "the same blocks as the areas"
            );
        }
        assert_tidy(&scene, "no server");
        // The frame finds a block and the bare ground.
        let projection = StackProjection::new(45.0, 35.264);
        let (middle_x, middle_z) = scene.middle();
        let at = |x: f32, y: f32, z: f32| {
            let (px, py) = projection.project(x - middle_x, y, z - middle_z);
            scene.item_at(&projection, px, py)
        };
        let block = scene.grounds[0].slabs[0].blocks[0].area;
        assert_eq!(
            at(
                block.x + block.width / 2.0,
                block.height,
                block.z + block.depth / 2.0
            ),
            Some(PartsItem::Block(BlockRef {
                ground: 0,
                slab: 0,
                block: 0
            }))
        );
        let ground = scene.grounds[0].area;
        assert_eq!(
            at(ground.x + 4.0, 0.0, ground.z + 4.0),
            Some(PartsItem::Ground(0))
        );
    }

    #[test]
    fn ten_features_are_eight_islands_and_two_counted() {
        let (index, requests, explained) = many(10);
        let scene = build_feature_islands(&index, &requests, &explained, &least).unwrap();
        assert_eq!(scene.grounds.len(), MAX_STRIPS);
        assert_eq!(scene.left_out_features, 2);
        assert_tidy(&scene, "10 features");
    }

    #[test]
    fn one_to_sixteen_features_stay_tidy() {
        for count in [1, 3, 4, 5, 7, 8, 16] {
            let (index, requests, explained) = many(count);
            let scene = build_feature_islands(&index, &requests, &explained, &least).unwrap();
            let exact = build_parts(&index, &requests).unwrap();
            assert_eq!(scene.grounds.len(), count.min(MAX_STRIPS));
            // Every exact bridge is drawn or counted.
            assert_eq!(
                scene.bridges.len() + scene.left_out_bridges,
                exact.bridges.len() + exact.left_out_bridges,
                "{count} features"
            );
            // Two columns up to four islands, three for more: as many
            // islands in a row (one far edge), and a last row with fewer
            // in the middle under the others.
            let columns = count.min(MAX_STRIPS).min(if count <= 4 { 2 } else { 3 });
            let mut rows: Vec<(i64, Vec<Box3>)> = Vec::new();
            for ground in &scene.grounds {
                let far = (ground.area.z + ground.area.depth).round() as i64;
                match rows.iter_mut().find(|(f, _)| *f == far) {
                    Some((_, row)) => row.push(ground.area),
                    None => rows.push((far, vec![ground.area])),
                }
            }
            let span = |row: &[Box3]| {
                let low = row.iter().map(|a| a.x).fold(f32::MAX, f32::min);
                let high = row.iter().map(|a| a.x + a.width).fold(f32::MIN, f32::max);
                (low, high)
            };
            let all: Vec<Box3> = scene.grounds.iter().map(|g| g.area).collect();
            let (first_low, first_high) = span(&all);
            for (k, (_, row)) in rows.iter().enumerate() {
                if k + 1 < rows.len() {
                    assert_eq!(row.len(), columns, "{count} features");
                } else {
                    let (low, high) = span(row);
                    assert!(
                        ((low + high) - (first_low + first_high)).abs() < 1.0
                            || row.len() == columns,
                        "{count} features: the last row in the middle"
                    );
                }
            }
            assert_tidy(&scene, &format!("{count} features"));
            assert_eq!(
                build_feature_islands(&index, &requests, &explained, &least).unwrap(),
                scene
            );
        }
    }

    #[test]
    fn a_long_name_gets_room_on_its_island_only() {
        let (index, requests, explained) = many(3);
        let long = |feature: &Feature| {
            if feature.key == "feature-01" {
                300.0
            } else {
                NAME_DEPTH
            }
        };
        let scene = build_feature_islands(&index, &requests, &explained, &long).unwrap();
        let room = |g: usize| {
            let ground = &scene.grounds[g];
            let top = ground
                .slabs
                .iter()
                .map(|slab| slab.area.z + slab.area.depth)
                .fold(f32::NEG_INFINITY, f32::max);
            ground.area.z + ground.area.depth - top - GROUND_MARGIN
        };
        assert!((room(1) - 300.0).abs() < 0.01);
        assert!((room(0) - NAME_DEPTH).abs() < 0.01);
        assert_tidy(&scene, "a long name");
    }

    #[test]
    fn the_same_islands_for_every_arrangement_value() {
        let (index, requests, mut explained) = webapp("islands-arrangement");
        let scene = build_feature_islands(&index, &requests, &explained, &least).unwrap();
        for arrangement in [Arrangement::Strips, Arrangement::Building] {
            explained.recipe.arrangement = arrangement;
            assert_eq!(
                build_feature_islands(&index, &requests, &explained, &least).unwrap(),
                scene
            );
        }
    }

    /// Writes SVG pictures of islands when `UND_FEATURE_SVG` names a
    /// folder; without it, the test does nothing.
    #[test]
    fn write_island_pictures_to_look_at() {
        let Some(folder) = std::env::var_os("UND_FEATURE_SVG") else {
            return;
        };
        let folder = PathBuf::from(folder);
        fs::create_dir_all(&folder).unwrap();
        let write = |name: &str, index: &GraphIndex, scene: &PartsScene, explained: &Explained| {
            let names: Vec<String> = explained.features.iter().map(|f| f.name.clone()).collect();
            fs::write(
                folder.join(format!("{name}.svg")),
                picture(index, scene, &names),
            )
            .unwrap();
            fs::write(folder.join(format!("{name}-plan.svg")), plan(index, scene)).unwrap();
        };
        let (index, requests, explained) = webapp("island-pictures");
        let scene = build_feature_islands(&index, &requests, &explained, &least).unwrap();
        write("islands-webapp", &index, &scene, &explained);
        let (index, requests, explained) =
            fixture("typescript", "typescript.json", "island-pictures-ts");
        let scene = build_feature_islands(&index, &requests, &explained, &least).unwrap();
        write("islands-typescript", &index, &scene, &explained);
        for count in [1, 3, 8, 16] {
            let (index, requests, explained) = many(count);
            let scene = build_feature_islands(&index, &requests, &explained, &least).unwrap();
            write(&format!("islands-{count}"), &index, &scene, &explained);
        }
    }
}
