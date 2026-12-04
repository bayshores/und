//! The parts picture: a web app and its server drawn as two grounds, with
//! one bridge for each request the web app sends to the server.
//!
//! A ground is the flat plate of one part. On it lies one low slab for each
//! file that matters, and on a slab stands one block for each function that
//! matters. A bridge runs from the sending file's slab across the gap
//! between the grounds to the block of the function that answers the
//! request.
//!
//! The axes and units are those of the Stack (`layout_stack`), so the app
//! turns and frames this picture with the same camera: `x` and `z` lie on
//! the ground, `y` is the height, and a picture is made with
//! `StackProjection`. Bridges run along `z`. The sending ground lies at the
//! larger `z` (far left at the Stack's first turn), the answering grounds
//! at the smaller `z` (near right).
//!
//! This file places the boxes and answers which box is where. It draws
//! nothing.

use std::cmp::Reverse;
use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, BTreeSet, BinaryHeap, VecDeque};

use crate::layout_stack::StackProjection;
use crate::model::{EdgeKind, NodeKind};
use crate::parts::PartKind;
use crate::requests::{CodePlace, Request, RequestStatus, Requests};
use crate::view::GraphIndex;

/// How thick the plate of a ground is. Its top is at `y = 0`.
pub const GROUND_THICKNESS: f32 = 14.0;
/// How high a slab stands on its ground.
pub const SLAB_HEIGHT: f32 = 5.0;
/// The footprint of every block, along `x`.
pub const BLOCK_WIDTH: f32 = 44.0;
/// The footprint of every block, along `z`.
pub const BLOCK_DEPTH: f32 = 88.0;
/// A bridge's width along `x`. It lies on the height of the top of a slab.
pub const BRIDGE_WIDTH: f32 = 12.0;
pub const BRIDGE_HEIGHT: f32 = 4.0;
/// The gap between the sending ground and the answering grounds, which the
/// bridges cross.
pub const GAP: f32 = 140.0;

/// The most blocks on one ground. More functions that matter are counted
/// in `PartsGround::left_out_functions`.
pub const MAX_BLOCKS_PER_GROUND: usize = 24;
/// The most blocks on one slab.
pub const MAX_BLOCKS_PER_SLAB: usize = 8;
/// The most bridges in the picture. More are counted in
/// `PartsScene::left_out_bridges`.
pub const MAX_BRIDGES: usize = 12;
/// The most bridges that end on one block: that many fit side by side on
/// its face.
pub const MAX_BRIDGES_PER_BLOCK: usize = 3;

/// A function of at most this many lines is short.
pub const SHORT_LINES: u32 = 15;
/// A function of more than `SHORT_LINES` and at most this many lines is of
/// medium length. A longer one is long.
pub const MEDIUM_LINES: u32 = 60;

pub(crate) const BLOCK_GAP: f32 = 18.0;
pub(crate) const SLAB_PAD: f32 = 10.0;
/// Between two slabs in a row: room for the second one's file name,
/// which stands at its corner beside the first.
pub(crate) const SLAB_GAP: f32 = 48.0;
pub(crate) const ROW_GAP: f32 = 26.0;
/// The margin of a ground around what stands on it: the same on all four
/// sides, measured from its outermost slabs, and on the sending ground
/// also from the ends of its bridges.
pub const GROUND_MARGIN: f32 = 24.0;
/// Between two answering grounds that lie side by side.
pub(crate) const GROUND_GAP_X: f32 = 60.0;
/// Between two bridges that end on the same block.
pub(crate) const LANE_GAP: f32 = 4.0;
pub(crate) const SLAB_DEPTH: f32 = BLOCK_DEPTH + 2.0 * SLAB_PAD;

/// A box with its sides along the axes: the corner with the smallest
/// `x`, `y` and `z`, and its size along each.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Box3 {
    pub x: f32,
    pub y: f32,
    pub z: f32,
    /// Along `x`.
    pub width: f32,
    /// Along `y`, upward.
    pub height: f32,
    /// Along `z`.
    pub depth: f32,
}

impl Box3 {
    fn low(&self) -> [f32; 3] {
        [self.x, self.y, self.z]
    }

    fn high(&self) -> [f32; 3] {
        [
            self.x + self.width,
            self.y + self.height,
            self.z + self.depth,
        ]
    }

    /// The eight corners, as `(x, y, z)`.
    pub fn corners(&self) -> [(f32, f32, f32); 8] {
        let ([x0, y0, z0], [x1, y1, z1]) = (self.low(), self.high());
        [
            (x0, y0, z0),
            (x1, y0, z0),
            (x0, y1, z0),
            (x1, y1, z0),
            (x0, y0, z1),
            (x1, y0, z1),
            (x0, y1, z1),
            (x1, y1, z1),
        ]
    }

    fn union(&self, other: &Box3) -> Box3 {
        let (a, b) = (self.low(), self.high());
        let (c, d) = (other.low(), other.high());
        let low: [f32; 3] = std::array::from_fn(|axis| a[axis].min(c[axis]));
        let high: [f32; 3] = std::array::from_fn(|axis| b[axis].max(d[axis]));
        Box3 {
            x: low[0],
            y: low[1],
            z: low[2],
            width: high[0] - low[0],
            height: high[1] - low[1],
            depth: high[2] - low[2],
        }
    }
}

/// Which way a ground's requests go.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GroundSide {
    /// The part that sends the requests: a web app.
    Sends,
    /// A part that answers them: a server.
    Answers,
}

/// Why a block is in the picture. When more than one holds, the first one
/// in this order is the block's role.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum BlockRole {
    /// It answers a route.
    Handles,
    /// It sends a request.
    Sends,
    /// It calls a function that sends a request, maybe through others.
    LeadsToSender,
    /// None of the above, but the code that sends or answers requests uses
    /// its file, or the part starts in its file. In a file whose functions
    /// the senders call (directly, or through the calls that lead to the
    /// request), there is one such block for each of those functions.
    /// Otherwise the block stands for the file's main function or class
    /// (`main`, else the one that code uses the most), or for the whole
    /// file when it has none.
    Used,
}

/// A function's length in lines, in three steps. Short is up to
/// `SHORT_LINES` lines, medium up to `MEDIUM_LINES`, long is more. The
/// height of a block shows it, and nothing else does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum BlockSize {
    Short,
    Medium,
    Long,
}

impl BlockSize {
    pub fn of_lines(lines: u32) -> BlockSize {
        if lines <= SHORT_LINES {
            BlockSize::Short
        } else if lines <= MEDIUM_LINES {
            BlockSize::Medium
        } else {
            BlockSize::Long
        }
    }

    /// How tall a block of this size stands.
    pub fn height(self) -> f32 {
        match self {
            BlockSize::Short => 26.0,
            BlockSize::Medium => 38.0,
            BlockSize::Long => 50.0,
        }
    }
}

/// Something about a block that no bridge can show.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MarkKind {
    /// A request no route of the project answers.
    NoRoute,
    /// A request that too many routes fit, so it is linked to none.
    TooManyRoutes,
    /// A route no request of the project is linked to.
    UnusedRoute,
}

/// A request or a route kept on its block, for a warning note.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlockMark {
    pub kind: MarkKind,
    pub method: Option<String>,
    /// The address as the code writes it, with `*` for each part that
    /// changes.
    pub path: String,
    pub place: CodePlace,
}

/// One function (or the main symbol of a file) standing on a slab.
#[derive(Debug, Clone, PartialEq)]
pub struct PartsBlock {
    /// Its node index. Equal to its slab's `file` when the block stands
    /// for the whole file, because the file has no function or class.
    pub node: usize,
    pub role: BlockRole,
    /// Its length in lines.
    pub lines: u32,
    pub size: BlockSize,
    /// `true` on the block where its part starts: in a file that
    /// `GraphIndex::entry_files` names, the `main` function, else the
    /// first block in source order.
    pub starts: bool,
    /// How many linked requests it sends, answers, or leads to.
    pub requests: usize,
    pub marks: Vec<BlockMark>,
    pub area: Box3,
}

/// One file that matters, lying on its ground.
#[derive(Debug, Clone, PartialEq)]
pub struct PartsSlab {
    /// Its node index.
    pub file: usize,
    /// Its row on the ground: 0 is nearest the gap. Row 0 holds the files
    /// that send or answer; short files behind it may share a row.
    pub row: usize,
    /// In order along `x`.
    pub blocks: Vec<PartsBlock>,
    /// Functions of this file that matter but did not fit.
    pub left_out_functions: usize,
    /// `false` for a slab that only holds its block on a feature ground
    /// (`layout_features`): it has no height and is not painted, and no
    /// place of the picture finds it.
    pub drawn: bool,
    /// Whether its file's code sends requests or answers them: on the
    /// exact picture and on strips, its ground's side; where the two
    /// stand on one ground (the islands and the building of
    /// `layout_islands` and `layout_building`), the side of its own part.
    pub side: GroundSide,
    pub area: Box3,
}

/// The ground of one part.
#[derive(Debug, Clone, PartialEq)]
pub struct PartsGround {
    /// Its place in `GraphIndex::parts()`.
    pub part: usize,
    pub kind: PartKind,
    pub name: String,
    pub side: GroundSide,
    /// Row by row from the gap, in order along `x` in a row.
    pub slabs: Vec<PartsSlab>,
    /// Files of the part that take no part in a request. They get no slab.
    pub quiet_files: usize,
    /// Functions that matter but did not fit: "and 31 more functions".
    pub left_out_functions: usize,
    /// On a feature ground (`layout_features`), the feature's place in
    /// `Explained::features`. `None` on the grounds of the exact picture.
    pub feature: Option<usize>,
    pub area: Box3,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SlabRef {
    pub ground: usize,
    pub slab: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct BlockRef {
    pub ground: usize,
    pub slab: usize,
    pub block: usize,
}

/// One linked request, from the sending file to the function that
/// answers it.
#[derive(Debug, Clone, PartialEq)]
pub struct PartsBridge {
    /// The route's method, or the request's when the route does not say.
    pub method: Option<String>,
    /// The address as the route writes it: `/scans/*/video`.
    pub path: String,
    /// Where the request is sent.
    pub from: CodePlace,
    /// Where the route is answered.
    pub to: CodePlace,
    /// The slab of the sending file. The bridge starts at its edge. On a
    /// feature ground where the sending function has no block, the first
    /// slab of the feature's ground.
    pub from_slab: SlabRef,
    /// The block of the sending function. `None` when that block did not
    /// fit on its slab.
    pub from_block: Option<BlockRef>,
    /// The block of the function that answers. The bridge ends at its face.
    pub to_block: BlockRef,
    pub area: Box3,
}

/// The whole picture.
#[derive(Debug, Clone, PartialEq)]
pub struct PartsScene {
    /// The sending ground first, then the answering grounds along `x`.
    pub grounds: Vec<PartsGround>,
    /// In order along `x`. Bridges run along `z` and never share an `x`,
    /// so they never cross.
    pub bridges: Vec<PartsBridge>,
    /// Linked requests of the sending part that have no bridge, because
    /// there were too many.
    pub left_out_bridges: usize,
    /// Linked requests that other parts send. The picture shows the part
    /// that sends the most.
    pub other_requests: usize,
    /// Features that got no ground of their own, because there were too
    /// many. Always 0 in the exact picture.
    pub left_out_features: usize,
}

/// One box of the picture.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum PartsItem {
    Ground(usize),
    Slab(SlabRef),
    Block(BlockRef),
    Bridge(usize),
}

/// Why a project is not drawn as grounds and bridges.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoFitReason {
    /// The scan found no request at all.
    NoRequests,
    /// It found requests, but no part of the project answers one that
    /// another part sends.
    NoLinkedRequest,
    /// A command-line tool's picture (`layout_commands`): fewer than two
    /// commands were found.
    NoCommands,
}

/// The answer for a project that does not fit this picture.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DoesNotFit {
    pub reason: NoFitReason,
    /// A plain sentence the app can show.
    pub message: String,
}

/// What the layout knows about one block before it is placed.
#[derive(Debug, Clone)]
struct Candidate {
    file: usize,
    role: BlockRole,
    /// Linked requests it sends, answers or leads to.
    linked: usize,
    /// All requests it sends or leads to, linked or not.
    total: usize,
    /// Its place in its file's source order.
    order: usize,
    marks: Vec<BlockMark>,
}

/// One ground before it is placed.
#[derive(Debug, Default)]
struct Draft {
    /// Node -> candidate.
    candidates: BTreeMap<usize, Candidate>,
    /// File -> its row key: 0 for a file that sends or answers, the
    /// number of calls to a sender, 1 for a file that is used, and
    /// `usize::MAX` for a file where the part starts.
    rows: BTreeMap<usize, usize>,
    starts: BTreeSet<usize>,
    /// The blocks of each file that fit.
    kept: BTreeMap<usize, Vec<usize>>,
    /// How many blocks of each file did not fit.
    left_out: BTreeMap<usize, usize>,
}

/// A slab before it is placed: its file and its blocks in order.
struct SlabDraft {
    file: usize,
    blocks: Vec<usize>,
}

/// Lays out the project in `index` as grounds and bridges, from its
/// `requests` (`find_requests` or `requests_in_store` with the same index).
///
/// The sending ground is the part that sends the most linked requests to
/// other parts, and the answering grounds are the parts that answer them.
/// The same input gives the same scene every time.
pub fn build_parts(index: &GraphIndex, requests: &Requests) -> Result<PartsScene, DoesNotFit> {
    let linked: Vec<&Request> = requests
        .requests
        .iter()
        .filter(|request| {
            request.status == RequestStatus::Linked
                && index.parts()[request.from.part].kind.is_program()
                && request.route.as_ref().is_some_and(|route| {
                    route.place.part != request.from.part
                        && index.parts()[route.place.part].kind.is_program()
                })
        })
        .collect();
    if linked.is_empty() {
        let (reason, message) = if requests.requests.is_empty() {
            (
                NoFitReason::NoRequests,
                "The scan found no request that one part of this project sends to another.",
            )
        } else {
            (
                NoFitReason::NoLinkedRequest,
                "This project sends requests, but no part of it answers them.",
            )
        };
        return Err(DoesNotFit {
            reason,
            message: message.to_string(),
        });
    }

    // The part that sends the most; of two equal ones, the first.
    let mut per_part: BTreeMap<usize, usize> = BTreeMap::new();
    for request in &linked {
        *per_part.entry(request.from.part).or_default() += 1;
    }
    let sender = per_part
        .iter()
        .max_by_key(|&(&part, &count)| (count, Reverse(part)))
        .map_or(0, |(&part, _)| part);
    let other_requests = linked.len() - per_part[&sender];
    // The requests that may get a bridge, in the order of `requests`: by
    // sending file, then by line. Its place in this list is a request's
    // rank, which orders the answering blocks and the bridges alike.
    let wanted: Vec<&Request> = linked
        .into_iter()
        .filter(|request| request.from.part == sender)
        .collect();
    let route_of = |rank: usize| {
        wanted[rank]
            .route
            .as_ref()
            .expect("a linked request has a route")
    };
    let answer_parts: BTreeSet<usize> = (0..wanted.len())
        .map(|rank| route_of(rank).place.part)
        .collect();

    let mut send_draft = sending_draft(index, sender, requests, &answer_parts);
    let mut answer_drafts: BTreeMap<usize, Draft> = answer_parts
        .iter()
        .map(|&part| (part, answering_draft(index, part, sender, requests)))
        .collect();
    for (&part, draft) in
        std::iter::once((&sender, &mut send_draft)).chain(answer_drafts.iter_mut())
    {
        add_used_files(index, part, draft);
        apply_caps(index, draft);
    }

    // The bridges: those whose answering block fit, the ones that end on
    // the blocks with the most requests first, at most
    // `MAX_BRIDGES_PER_BLOCK` to a block and `MAX_BRIDGES` in all.
    let block_of = |place: &CodePlace| place.function.unwrap_or(place.file);
    let answered = |rank: usize| -> Option<(usize, usize)> {
        let place = &route_of(rank).place;
        let node = block_of(place);
        let draft = &answer_drafts[&place.part];
        let kept = draft.kept.get(&place.file)?.contains(&node);
        kept.then(|| (node, draft.candidates[&node].linked))
    };
    let mut by_weight: Vec<usize> = (0..wanted.len()).collect();
    by_weight.sort_by_key(|&rank| (Reverse(answered(rank).map_or(0, |(_, n)| n)), rank));
    let mut chosen: Vec<usize> = Vec::new();
    let mut per_block: BTreeMap<usize, usize> = BTreeMap::new();
    for rank in by_weight {
        let Some((node, _)) = answered(rank) else {
            continue;
        };
        let count = per_block.entry(node).or_default();
        if *count < MAX_BRIDGES_PER_BLOCK && chosen.len() < MAX_BRIDGES {
            *count += 1;
            chosen.push(rank);
        }
    }
    chosen.sort_unstable();
    let left_out_bridges = wanted.len() - chosen.len();
    // The rank of the first bridge to each answering block and file.
    let mut first_rank: BTreeMap<usize, usize> = BTreeMap::new();
    for &rank in chosen.iter().rev() {
        let place = &route_of(rank).place;
        first_rank.insert(block_of(place), rank);
        first_rank.insert(place.file, rank);
    }
    // A sending file keeps its slab for its bridges, even with no block.
    for &rank in &chosen {
        send_draft.kept.entry(wanted[rank].from.file).or_default();
    }

    // The answering grounds, side by side along `x`: the one with the
    // first bridge first. Their edges at the gap line up.
    let mut answer_order: Vec<usize> = answer_parts.iter().copied().collect();
    answer_order.sort_by_key(|&part| {
        let first = chosen
            .iter()
            .copied()
            .find(|&rank| route_of(rank).place.part == part);
        (first.unwrap_or(usize::MAX), part)
    });
    let answer_rows: Vec<Vec<Vec<SlabDraft>>> = answer_order
        .iter()
        .map(|part| pack_rows(rows_of(index, &answer_drafts[part], &first_rank), 0.0))
        .collect();
    let gap_edge = answer_rows
        .iter()
        .map(|rows| ground_depth(rows.len()))
        .fold(0.0, f32::max);
    let mut grounds: Vec<PartsGround> = Vec::new();
    let mut x = 0.0;
    for (part, rows) in answer_order.iter().zip(answer_rows) {
        let width = content_width(&rows) + 2.0 * GROUND_MARGIN;
        let depth = ground_depth(rows.len());
        let ground = place_ground(
            index,
            (*part, GroundSide::Answers),
            &answer_drafts[part],
            rows,
            (x, width),
            (gap_edge - depth, depth),
            |row| gap_edge - GROUND_MARGIN - SLAB_DEPTH - row as f32 * (SLAB_DEPTH + ROW_GAP),
        );
        grounds.push(ground);
        x += width + GROUND_GAP_X;
    }

    // The lanes: the bridges to one block lie side by side on its face.
    // Ground numbers count the sending ground, which comes first.
    let mut to_blocks: BTreeMap<BlockRef, Vec<usize>> = BTreeMap::new();
    for &rank in &chosen {
        let place = &route_of(rank).place;
        let node = block_of(place);
        let found = grounds.iter().enumerate().find_map(|(g, ground)| {
            if ground.part != place.part {
                return None;
            }
            ground.slabs.iter().enumerate().find_map(|(s, slab)| {
                let b = slab.blocks.iter().position(|block| block.node == node)?;
                Some(BlockRef {
                    ground: g + 1,
                    slab: s,
                    block: b,
                })
            })
        });
        to_blocks
            .entry(found.expect("a chosen bridge ends on a block that fit"))
            .or_default()
            .push(rank);
    }
    let mut lanes: Vec<(usize, BlockRef, f32)> = Vec::new();
    for (block, ranks) in to_blocks {
        let area = grounds[block.ground - 1].slabs[block.slab].blocks[block.block].area;
        let count = ranks.len() as f32;
        let filled = count * BRIDGE_WIDTH + (count - 1.0) * LANE_GAP;
        let mut lane_x = area.x + (area.width - filled) / 2.0;
        for rank in ranks {
            lanes.push((rank, block, lane_x));
            lane_x += BRIDGE_WIDTH + LANE_GAP;
        }
    }
    lanes.sort_by(|a, b| a.2.total_cmp(&b.2));

    // The sending ground across the gap: centered on the bridges, and wide
    // enough for every bridge to reach it.
    let lane_low = lanes
        .iter()
        .map(|lane| lane.2)
        .fold(f32::INFINITY, f32::min);
    let lane_high = lanes
        .iter()
        .map(|lane| lane.2 + BRIDGE_WIDTH)
        .fold(f32::NEG_INFINITY, f32::max);
    let send_rows = pack_rows(
        rows_of(index, &send_draft, &first_rank),
        lane_high - lane_low,
    );
    let width = content_width(&send_rows).max(lane_high - lane_low) + 2.0 * GROUND_MARGIN;
    let middle = (lane_low + lane_high) / 2.0;
    let near = gap_edge + GAP;
    let send_depth = ground_depth(send_rows.len());
    let send_ground = place_ground(
        index,
        (sender, GroundSide::Sends),
        &send_draft,
        send_rows,
        (middle - width / 2.0, width),
        (near, send_depth),
        |row| near + GROUND_MARGIN + row as f32 * (SLAB_DEPTH + ROW_GAP),
    );
    grounds.insert(0, send_ground);

    let mut bridges = Vec::with_capacity(lanes.len());
    for (rank, to_block, lane_x) in lanes {
        let request = wanted[rank];
        let route = route_of(rank);
        let from_slab = grounds[0]
            .slabs
            .iter()
            .position(|slab| slab.file == request.from.file)
            .expect("a sending file of a bridge keeps its slab");
        let from_block = grounds[0].slabs[from_slab]
            .blocks
            .iter()
            .position(|block| block.node == block_of(&request.from))
            .map(|block| BlockRef {
                ground: 0,
                slab: from_slab,
                block,
            });
        let end = grounds[to_block.ground].slabs[to_block.slab].blocks[to_block.block].area;
        let start_z = end.z + end.depth;
        bridges.push(PartsBridge {
            method: route.method.clone().or_else(|| request.method.clone()),
            path: route.path.clone(),
            from: request.from.clone(),
            to: route.place.clone(),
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
    Ok(scene)
}

/// Maximum number of grounds in the general bespoke 3D layout so any repo
/// stays balanced, legible, and airy.
const GENERAL_MAX_GROUNDS: usize = 5;
/// Maximum slabs per ground in the general bespoke 3D layout.
const GENERAL_MAX_SLABS_PER_GROUND: usize = 8;
/// Maximum blocks per slab in the general bespoke 3D layout.
const GENERAL_MAX_BLOCKS_PER_SLAB: usize = 4;
/// Maximum inter-ground dependency bridges in the general bespoke 3D layout.
const GENERAL_MAX_BRIDGES: usize = 8;

/// One logical group of files before it becomes a `PartsGround` in
/// `layout_general`.
struct GeneralGroup {
    part: usize,
    kind: PartKind,
    name: String,
    files: Vec<usize>,
}

/// Builds a pipeline-oriented 3D `PartsScene` for Jupyter Notebook / data
/// science projects:
/// - Ground 0 (`GroundSide::Sends`, `PartKind::Notebook`): `.ipynb` notebooks,
///   each laid out with its `NotebookSection` blocks in analytical pipeline
///   order (`Data` -> `Clean` -> `Explore` -> `Analyze` -> `Model` -> `Results`).
/// - Answering grounds (`GroundSide::Answers`): structured `Datasets` (`.csv`,
///   `.tsv`, `.parquet`, `.feather`) and linked helper code modules (`.py`,
///   etc.) anchored across the gap with bridges for real `Calls`/`Imports`/
///   `Reads`/`Writes` edges.
///
/// Returns `None` when `index` has no `.ipynb` notebook files.
pub fn layout_notebook(index: &GraphIndex) -> Option<PartsScene> {
    let nodes = index.nodes();
    let mut notebooks: Vec<usize> = nodes
        .iter()
        .enumerate()
        .filter(|&(idx, node)| {
            node.kind == NodeKind::File
                && index.file_of(idx) == Some(idx)
                && node.subkind.as_deref() == Some("notebook")
                && !index.is_test(idx)
        })
        .map(|(idx, _)| idx)
        .collect();
    if notebooks.is_empty() {
        return None;
    }

    let datasets: Vec<usize> = nodes
        .iter()
        .enumerate()
        .filter(|&(idx, node)| node.is_dataset() && index.file_of(idx) == Some(idx))
        .map(|(idx, _)| idx)
        .collect();

    let helper_files: Vec<usize> = nodes
        .iter()
        .enumerate()
        .filter(|&(idx, node)| {
            node.kind == NodeKind::File
                && index.file_of(idx) == Some(idx)
                && node.subkind.as_deref() != Some("notebook")
                && !node.is_dataset()
                && !index.is_test(idx)
        })
        .map(|(idx, _)| idx)
        .collect();

    let nb_set: BTreeSet<usize> = notebooks.iter().copied().collect();
    let ds_set: BTreeSet<usize> = datasets.iter().copied().collect();
    let helper_set: BTreeSet<usize> = helper_files.iter().copied().collect();

    // Count cross-links between notebooks, datasets, and helper modules.
    let mut nb_to_target: BTreeMap<(usize, usize), (usize, usize, usize)> = BTreeMap::new();
    let mut file_degree: BTreeMap<usize, usize> = BTreeMap::new();
    let mut sym_in: BTreeMap<usize, usize> = BTreeMap::new();

    for (edge, &(src, dst)) in index.edges().iter().zip(index.edge_ends()) {
        if matches!(edge.kind, EdgeKind::Contains | EdgeKind::TestedBy) {
            continue;
        }
        let (Some(from_file), Some(to_file)) = (index.file_of(src), index.file_of(dst)) else {
            continue;
        };
        if from_file == to_file {
            continue;
        }
        if nb_set.contains(&from_file)
            && (ds_set.contains(&to_file) || helper_set.contains(&to_file))
        {
            *file_degree.entry(from_file).or_default() += 1;
            *file_degree.entry(to_file).or_default() += 1;
            if dst != to_file {
                *sym_in.entry(dst).or_default() += 1;
            }
            let entry = nb_to_target
                .entry((from_file, to_file))
                .or_insert((0, src, dst));
            entry.0 += 1;
            // Prefer section/symbol endpoints over bare file nodes when available.
            if entry.1 == from_file && src != from_file {
                entry.1 = src;
            }
            if entry.2 == to_file && dst != to_file {
                entry.2 = dst;
            }
        }
    }

    // Order notebooks: those with sections & cross-links first (so the main
    // analysis/final notebook leads), then by section count and filename.
    notebooks.sort_by_key(|&f| {
        let sections = index
            .symbols_of_file(f)
            .iter()
            .filter(|&&s| nodes[s].is_notebook_section())
            .count();
        let deg = file_degree.get(&f).copied().unwrap_or(0);
        (
            sections == 0,
            Reverse(deg),
            Reverse(sections),
            nodes[f].id.as_str(),
        )
    });

    let nb_part = index
        .parts()
        .iter()
        .position(|p| p.kind == PartKind::Notebook)
        .unwrap_or(0);
    let mut groups: Vec<GeneralGroup> = vec![GeneralGroup {
        part: nb_part,
        kind: PartKind::Notebook,
        name: "Notebooks".to_string(),
        files: notebooks.clone(),
    }];

    if !helper_files.is_empty() {
        let helper_part = index.part_number_of(helper_files[0]).unwrap_or(0);
        let helper_kind = index
            .parts()
            .get(helper_part)
            .map_or(PartKind::Code, |p| p.kind);
        let helper_name = index
            .parts()
            .get(helper_part)
            .map(|p| p.name.trim_end_matches('/').to_string())
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| "Modules".to_string());
        groups.push(GeneralGroup {
            part: helper_part,
            kind: helper_kind,
            name: helper_name,
            files: helper_files.clone(),
        });
    }

    if !datasets.is_empty() {
        let ds_part = index.part_number_of(datasets[0]).unwrap_or(0);
        groups.push(GeneralGroup {
            part: ds_part,
            kind: PartKind::Docs,
            name: "Datasets".to_string(),
            files: datasets.clone(),
        });
    }

    let mut file_group: BTreeMap<usize, usize> = BTreeMap::new();
    for (g, group) in groups.iter().enumerate() {
        for &f in &group.files {
            file_group.insert(f, g);
        }
    }

    // Build Draft per group.
    let mut drafts: Vec<Draft> = Vec::with_capacity(groups.len());
    for (g, group) in groups.iter().enumerate() {
        let mut draft = Draft::default();
        let mut ranked = group.files.clone();
        if g > 0 {
            ranked.sort_by_key(|&f| {
                let deg = file_degree.get(&f).copied().unwrap_or(0);
                let loc = lines_of(index, f);
                (Reverse(deg), Reverse(loc), nodes[f].id.as_str())
            });
        }
        let mut kept_blocks_total = 0usize;
        for (rank_pos, &file) in ranked.iter().enumerate() {
            if rank_pos >= GENERAL_MAX_SLABS_PER_GROUND
                || kept_blocks_total >= MAX_BLOCKS_PER_GROUND
            {
                break;
            }
            let deg = file_degree.get(&file).copied().unwrap_or(0);
            let role = if g == 0 {
                if deg > 0 {
                    BlockRole::Sends
                } else {
                    BlockRole::Used
                }
            } else if deg > 0 {
                BlockRole::Handles
            } else {
                BlockRole::Used
            };
            if g == 0 && rank_pos == 0 {
                draft.starts.insert(file);
            }

            let chosen_nodes: Vec<usize> = if g == 0 {
                // Keep NotebookSections in exact analytical pipeline/source order!
                let mut secs: Vec<usize> = index
                    .symbols_of_file(file)
                    .iter()
                    .copied()
                    .filter(|&s| nodes[s].is_notebook_section())
                    .collect();
                secs.sort_by_key(|&s| source_order(index, s));
                if secs.is_empty() {
                    vec![file]
                } else {
                    let budget =
                        (MAX_BLOCKS_PER_GROUND - kept_blocks_total).min(MAX_BLOCKS_PER_SLAB);
                    let kept_count = secs.len().min(budget).max(1);
                    let left_out = secs.len().saturating_sub(kept_count);
                    if left_out > 0 {
                        draft.left_out.insert(file, left_out);
                    }
                    secs.into_iter().take(kept_count).collect()
                }
            } else if nodes[file].is_dataset() {
                vec![file]
            } else {
                let mut syms: Vec<usize> = index
                    .symbols_of_file(file)
                    .iter()
                    .copied()
                    .filter(|&s| {
                        matches!(nodes[s].kind, NodeKind::Function | NodeKind::Class)
                            && !index.is_test(s)
                    })
                    .collect();
                if syms.is_empty() {
                    vec![file]
                } else {
                    syms.sort_by_key(|&s| {
                        let called = sym_in.get(&s).copied().unwrap_or(0);
                        let loc = lines_of(index, s);
                        (
                            Reverse(called),
                            !nodes[s].exported,
                            Reverse(loc),
                            source_order(index, s),
                        )
                    });
                    let budget = (MAX_BLOCKS_PER_GROUND - kept_blocks_total)
                        .min(GENERAL_MAX_BLOCKS_PER_SLAB);
                    let kept_count = syms.len().min(budget).max(1);
                    let left_out = syms.len().saturating_sub(kept_count);
                    if left_out > 0 {
                        draft.left_out.insert(file, left_out);
                    }
                    syms.into_iter().take(kept_count).collect()
                }
            };

            let row = if deg > 0 { 0 } else { 1 };
            draft.rows.insert(file, row);
            for &node in &chosen_nodes {
                let mut cand = candidate(index, node, file, role);
                cand.linked = deg;
                cand.total = deg;
                draft.candidates.insert(node, cand);
                draft.kept.entry(file).or_default().push(node);
                kept_blocks_total += 1;
            }
        }
        drafts.push(draft);
    }

    // Collect bridges from notebooks (group 0) to datasets and helper modules.
    struct NbBridge {
        from_file: usize,
        from_node: usize,
        to_file: usize,
        to_group: usize,
        to_node: usize,
        weight: usize,
    }
    let mut bridge_cands: Vec<NbBridge> = Vec::new();
    for (&(from_file, to_file), &(weight, raw_src, raw_dst)) in &nb_to_target {
        let Some(&to_group) = file_group.get(&to_file) else {
            continue;
        };
        if to_group == 0 {
            continue;
        }
        let Some(send_blocks) = drafts[0].kept.get(&from_file) else {
            continue;
        };
        let Some(ans_blocks) = drafts[to_group].kept.get(&to_file) else {
            continue;
        };
        let from_node = if send_blocks.contains(&raw_src) {
            raw_src
        } else {
            *send_blocks.first()?
        };
        let to_node = if ans_blocks.contains(&raw_dst) {
            raw_dst
        } else {
            *ans_blocks.first()?
        };
        bridge_cands.push(NbBridge {
            from_file,
            from_node,
            to_file,
            to_group,
            to_node,
            weight,
        });
    }
    bridge_cands.sort_by_key(|c| {
        (
            Reverse(c.weight),
            nodes[c.from_file].id.as_str(),
            nodes[c.to_file].id.as_str(),
        )
    });

    let mut chosen_bridges: Vec<NbBridge> = Vec::new();
    let mut per_target: BTreeMap<usize, usize> = BTreeMap::new();
    for cand in bridge_cands {
        if chosen_bridges.len() >= GENERAL_MAX_BRIDGES {
            break;
        }
        let count = per_target.entry(cand.to_node).or_default();
        if *count < MAX_BRIDGES_PER_BLOCK {
            *count += 1;
            chosen_bridges.push(cand);
        }
    }

    let mut first_rank: BTreeMap<usize, usize> = BTreeMap::new();
    for (rank, cand) in chosen_bridges.iter().enumerate().rev() {
        first_rank.insert(cand.to_node, rank);
        first_rank.insert(cand.to_file, rank);
        first_rank.insert(cand.from_node, rank);
        first_rank.insert(cand.from_file, rank);
    }

    if groups.len() == 1 {
        let rows = pack_rows(rows_of(index, &drafts[0], &first_rank), 0.0);
        let width = content_width(&rows) + 2.0 * GROUND_MARGIN;
        let depth = ground_depth(rows.len());
        let ground = place_general_ground(
            index,
            &groups[0],
            GroundSide::Sends,
            &drafts[0],
            rows,
            (0.0, width),
            (0.0, depth),
            |row| GROUND_MARGIN + row as f32 * (SLAB_DEPTH + ROW_GAP),
        );
        return Some(PartsScene {
            grounds: vec![ground],
            bridges: Vec::new(),
            left_out_bridges: 0,
            other_requests: 0,
            left_out_features: 0,
        });
    }

    let answer_order: Vec<usize> = (1..groups.len()).collect();
    let answer_rows: Vec<Vec<Vec<SlabDraft>>> = answer_order
        .iter()
        .map(|&g| pack_rows(rows_of(index, &drafts[g], &first_rank), 0.0))
        .collect();
    let gap_edge = answer_rows
        .iter()
        .map(|rows| ground_depth(rows.len()))
        .fold(0.0, f32::max);

    let mut grounds: Vec<PartsGround> = Vec::with_capacity(groups.len());
    let mut x = 0.0_f32;
    for (&g, rows) in answer_order.iter().zip(answer_rows) {
        let width = content_width(&rows) + 2.0 * GROUND_MARGIN;
        let depth = ground_depth(rows.len());
        let ground = place_general_ground(
            index,
            &groups[g],
            GroundSide::Answers,
            &drafts[g],
            rows,
            (x, width),
            (gap_edge - depth, depth),
            |row| gap_edge - GROUND_MARGIN - (row + 1) as f32 * SLAB_DEPTH - row as f32 * ROW_GAP,
        );
        x += width + GROUND_GAP_X;
        grounds.push(ground);
    }
    let answer_span_right = (x - GROUND_GAP_X).max(0.0);

    let mut to_blocks: BTreeMap<BlockRef, Vec<usize>> = BTreeMap::new();
    for (idx, cand) in chosen_bridges.iter().enumerate() {
        let final_g = cand.to_group;
        let ans_ground = &grounds[final_g - 1];
        let found = ans_ground.slabs.iter().enumerate().find_map(|(s, slab)| {
            if slab.file != cand.to_file {
                return None;
            }
            let b = slab
                .blocks
                .iter()
                .position(|block| block.node == cand.to_node)
                .unwrap_or(0);
            (!slab.blocks.is_empty()).then_some(BlockRef {
                ground: final_g,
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
    let send_rows = pack_rows(rows_of(index, &drafts[0], &first_rank), min_bridge_width);
    let send_width = content_width(&send_rows).max(min_bridge_width) + 2.0 * GROUND_MARGIN;
    let middle = (lane_low + lane_high) / 2.0;
    let near = gap_edge + GAP;
    let send_depth = ground_depth(send_rows.len());
    let send_ground = place_general_ground(
        index,
        &groups[0],
        GroundSide::Sends,
        &drafts[0],
        send_rows,
        (middle - send_width / 2.0, send_width),
        (near, send_depth),
        |row| near + GROUND_MARGIN + row as f32 * (SLAB_DEPTH + ROW_GAP),
    );
    grounds.insert(0, send_ground);

    let mut bridges = Vec::with_capacity(lanes.len());
    for (idx, to_block, lane_x) in lanes {
        let cand = &chosen_bridges[idx];
        let Some(from_slab) = grounds[0]
            .slabs
            .iter()
            .position(|slab| slab.file == cand.from_file)
        else {
            continue;
        };
        let from_block = grounds[0].slabs[from_slab]
            .blocks
            .iter()
            .position(|block| block.node == cand.from_node)
            .map(|block| BlockRef {
                ground: 0,
                slab: from_slab,
                block,
            });
        let end = grounds[to_block.ground].slabs[to_block.slab].blocks[to_block.block].area;
        let start_z = end.z + end.depth;
        let target_name = if cand.to_node != cand.to_file {
            nodes[cand.to_node].name.clone()
        } else {
            let p = nodes[cand.to_file]
                .path
                .as_deref()
                .unwrap_or(&nodes[cand.to_file].id);
            p.rsplit('/').next().unwrap_or(p).to_string()
        };
        bridges.push(PartsBridge {
            method: None,
            path: target_name,
            from: CodePlace {
                part: groups[0].part,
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
        left_out_bridges: 0,
        other_requests: 0,
        left_out_features: 0,
    };
    let left = scene
        .grounds
        .iter()
        .map(|ground| ground.area.x)
        .fold(f32::INFINITY, f32::min);
    scene.shift_x(-left);
    Some(scene)
}

/// Builds a bespoke 3D `PartsScene` for any scanned codebase with at least
/// one file — used whenever the web-app/server (`build_parts`), CLI command
/// (`layout_commands`), or agent-explained feature layouts do not apply.
///
/// Groups the project's real parts or top-level directories into 1–5 balanced
/// 3D island grounds, curates key entry/hub/connected file slabs and symbol
/// blocks, and spans real inter-ground dependency bridges across the gap.
/// Deterministic for a given `GraphIndex`. Returns `None` only when `index`
/// contains no files.
pub fn layout_general(index: &GraphIndex) -> Option<PartsScene> {
    if let Some(notebook_scene) = layout_notebook(index) {
        return Some(notebook_scene);
    }
    let nodes = index.nodes();
    let mut files: Vec<usize> = nodes
        .iter()
        .enumerate()
        .filter(|&(idx, node)| {
            node.kind == NodeKind::File && index.file_of(idx) == Some(idx) && !index.is_test(idx)
        })
        .map(|(idx, _)| idx)
        .collect();
    // If a repo only has test files, still give it a bespoke 3D scene.
    if files.is_empty() {
        files = nodes
            .iter()
            .enumerate()
            .filter(|&(idx, node)| node.kind == NodeKind::File && index.file_of(idx) == Some(idx))
            .map(|(idx, _)| idx)
            .collect();
    }
    if files.is_empty() {
        return None;
    }

    let entry_set: BTreeSet<usize> = index.entry_files().iter().copied().collect();
    let (used_by, uses) = index.file_links();
    let file_set: BTreeSet<usize> = files.iter().copied().collect();

    let groups = general_groups(index, &files, &entry_set, &used_by, &uses);
    if groups.is_empty() {
        return None;
    }

    // Map each file to its group index.
    let mut file_group: BTreeMap<usize, usize> = BTreeMap::new();
    for (g, group) in groups.iter().enumerate() {
        for &f in &group.files {
            file_group.insert(f, g);
        }
    }

    // Collect directed inter-group edges `(from_file, to_file, count)` from
    // non-test code edges.
    let mut pair_edges: BTreeMap<(usize, usize), usize> = BTreeMap::new();
    let mut file_cross_degree: BTreeMap<usize, usize> = BTreeMap::new();
    let mut group_out_count: Vec<usize> = vec![0; groups.len()];
    let mut group_in_count: Vec<usize> = vec![0; groups.len()];
    for (edge, &(src, dst)) in index.edges().iter().zip(index.edge_ends()) {
        if matches!(edge.kind, EdgeKind::Contains | EdgeKind::TestedBy) {
            continue;
        }
        let (Some(from_file), Some(to_file)) = (index.file_of(src), index.file_of(dst)) else {
            continue;
        };
        if from_file == to_file || !file_set.contains(&from_file) || !file_set.contains(&to_file) {
            continue;
        }
        let (Some(&from_g), Some(&to_g)) = (file_group.get(&from_file), file_group.get(&to_file))
        else {
            continue;
        };
        if from_g == to_g {
            continue;
        }
        *pair_edges.entry((from_file, to_file)).or_default() += 1;
        *file_cross_degree.entry(from_file).or_default() += 1;
        *file_cross_degree.entry(to_file).or_default() += 1;
        group_out_count[from_g] += 1;
        group_in_count[to_g] += 1;
    }

    // Choose the primary sending ground (ground 0): prefers a ground with
    // outgoing edges to other grounds, tie-breaking by having an entry file
    // and then by size.
    let sender_idx = (0..groups.len())
        .max_by_key(|&g| {
            let has_entry = groups[g].files.iter().any(|f| entry_set.contains(f));
            (
                group_out_count[g],
                has_entry,
                groups[g].files.len(),
                Reverse(g),
            )
        })
        .unwrap_or(0);

    // Build curated drafts per group.
    let mut drafts: Vec<Draft> = Vec::with_capacity(groups.len());
    for (g, group) in groups.iter().enumerate() {
        let mut draft = Draft::default();
        let group_files: BTreeSet<usize> = group.files.iter().copied().collect();
        let mut ranked = group.files.clone();
        ranked.sort_by_key(|&f| {
            let is_entry = entry_set.contains(&f);
            let cross = file_cross_degree.get(&f).copied().unwrap_or(0);
            let incoming = used_by.get(&f).map_or(0, BTreeSet::len);
            let outgoing = uses.get(&f).map_or(0, BTreeSet::len);
            let loc = lines_of(index, f);
            (
                !is_entry,
                Reverse(cross),
                Reverse(incoming),
                Reverse(outgoing),
                Reverse(loc),
                nodes[f].id.as_str(),
            )
        });

        let mut kept_blocks_total = 0usize;
        for (rank_pos, &file) in ranked.iter().enumerate() {
            if rank_pos >= GENERAL_MAX_SLABS_PER_GROUND
                || kept_blocks_total >= MAX_BLOCKS_PER_GROUND
            {
                break;
            }
            let is_entry = entry_set.contains(&file);
            if is_entry {
                draft.starts.insert(file);
            }
            let cross = file_cross_degree.get(&file).copied().unwrap_or(0);
            let role = if g == sender_idx && cross > 0 {
                BlockRole::Sends
            } else if g != sender_idx && cross > 0 {
                BlockRole::Handles
            } else {
                BlockRole::Used
            };

            let mut sym_list: Vec<usize> = index
                .symbols_of_file(file)
                .iter()
                .copied()
                .filter(|&s| {
                    matches!(nodes[s].kind, NodeKind::Function | NodeKind::Class)
                        && !index.is_test(s)
                })
                .collect();
            let chosen_nodes: Vec<usize> = if sym_list.is_empty() {
                vec![file]
            } else {
                // Prefer `main`, exported symbols, and symbols called by other files.
                let mut sym_in: BTreeMap<usize, usize> = BTreeMap::new();
                for (edge, &(from, to)) in index.edges().iter().zip(index.edge_ends()) {
                    if edge.kind != EdgeKind::Contains
                        && index.file_of(to) == Some(file)
                        && index.file_of(from) != Some(file)
                    {
                        *sym_in.entry(to).or_default() += 1;
                    }
                }
                sym_list.sort_by_key(|&s| {
                    let is_main = nodes[s].name == "main" && nodes[s].kind == NodeKind::Function;
                    let called = sym_in.get(&s).copied().unwrap_or(0);
                    let exported = nodes[s].exported;
                    let loc = lines_of(index, s);
                    (
                        !is_main,
                        Reverse(called),
                        !exported,
                        Reverse(loc),
                        source_order(index, s),
                    )
                });
                let budget =
                    (MAX_BLOCKS_PER_GROUND - kept_blocks_total).min(GENERAL_MAX_BLOCKS_PER_SLAB);
                let kept_count = sym_list.len().min(budget).max(1);
                let left_out = sym_list.len().saturating_sub(kept_count);
                if left_out > 0 {
                    draft.left_out.insert(file, left_out);
                }
                sym_list.into_iter().take(kept_count).collect()
            };

            let row = if cross > 0 {
                0
            } else if is_entry {
                2
            } else {
                1
            };
            draft.rows.insert(file, row);
            for &node in &chosen_nodes {
                let mut cand = candidate(index, node, file, role);
                cand.linked = cross;
                cand.total = cross + used_by.get(&file).map_or(0, BTreeSet::len);
                draft.candidates.insert(node, cand);
                draft.kept.entry(file).or_default().push(node);
                kept_blocks_total += 1;
            }
        }
        // Make sure `quiet_files` counts files in this group that didn't get a slab.
        let _ = group_files;
        drafts.push(draft);
    }

    // Collect candidate inter-ground bridges from `sender_idx` to other grounds
    // (or in either direction if `sender_idx` only receives, normalizing direction
    // from ground 0 across the gap to the answering grounds).
    struct BridgeCandidate {
        from_file: usize,
        to_file: usize,
        to_group: usize,
        to_node: usize,
        from_node: usize,
        weight: usize,
    }
    let mut bridge_cands: Vec<BridgeCandidate> = Vec::new();
    for (&(f1, f2), &weight) in &pair_edges {
        let g1 = file_group[&f1];
        let g2 = file_group[&f2];
        let (send_f, ans_f, ans_g) = if g1 == sender_idx && g2 != sender_idx {
            (f1, f2, g2)
        } else if g2 == sender_idx && g1 != sender_idx {
            (f2, f1, g1)
        } else {
            continue;
        };
        let Some(send_blocks) = drafts[sender_idx].kept.get(&send_f) else {
            continue;
        };
        let Some(ans_blocks) = drafts[ans_g].kept.get(&ans_f) else {
            continue;
        };
        let (Some(&from_node), Some(&to_node)) = (send_blocks.first(), ans_blocks.first()) else {
            continue;
        };
        // Avoid duplicate bridges between the same file pair.
        if bridge_cands
            .iter()
            .any(|c| c.from_file == send_f && c.to_file == ans_f)
        {
            continue;
        }
        bridge_cands.push(BridgeCandidate {
            from_file: send_f,
            to_file: ans_f,
            to_group: ans_g,
            to_node,
            from_node,
            weight,
        });
    }
    bridge_cands.sort_by_key(|c| {
        (
            Reverse(c.weight),
            nodes[c.from_file].id.as_str(),
            nodes[c.to_file].id.as_str(),
        )
    });

    let mut chosen_bridges: Vec<BridgeCandidate> = Vec::new();
    let mut per_target_block: BTreeMap<usize, usize> = BTreeMap::new();
    for cand in bridge_cands {
        if chosen_bridges.len() >= GENERAL_MAX_BRIDGES {
            break;
        }
        let count = per_target_block.entry(cand.to_node).or_default();
        if *count < MAX_BRIDGES_PER_BLOCK {
            *count += 1;
            chosen_bridges.push(cand);
        }
    }
    let left_out_bridges = 0;

    let mut first_rank: BTreeMap<usize, usize> = BTreeMap::new();
    for (rank, cand) in chosen_bridges.iter().enumerate().rev() {
        first_rank.insert(cand.to_node, rank);
        first_rank.insert(cand.to_file, rank);
        first_rank.insert(cand.from_node, rank);
        first_rank.insert(cand.from_file, rank);
    }

    // Order the other (answering) grounds: those with bridges first, then by size.
    let mut answer_order: Vec<usize> = (0..groups.len()).filter(|&g| g != sender_idx).collect();
    answer_order.sort_by_key(|&g| {
        let first = chosen_bridges.iter().position(|c| c.to_group == g);
        (
            first.unwrap_or(usize::MAX),
            Reverse(groups[g].files.len()),
            g,
        )
    });

    // Single-ground codebase: place cleanly at origin.
    if answer_order.is_empty() {
        let rows = pack_rows(rows_of(index, &drafts[sender_idx], &first_rank), 0.0);
        let width = content_width(&rows) + 2.0 * GROUND_MARGIN;
        let depth = ground_depth(rows.len());
        let ground = place_general_ground(
            index,
            &groups[sender_idx],
            GroundSide::Sends,
            &drafts[sender_idx],
            rows,
            (0.0, width),
            (0.0, depth),
            |row| GROUND_MARGIN + row as f32 * (SLAB_DEPTH + ROW_GAP),
        );
        return Some(PartsScene {
            grounds: vec![ground],
            bridges: Vec::new(),
            left_out_bridges: 0,
            other_requests: 0,
            left_out_features: 0,
        });
    }

    // Multi-ground codebase: answering grounds side-by-side along `x`,
    // sending ground across `GAP` centered on the bridges (or answering span).
    let answer_rows: Vec<Vec<Vec<SlabDraft>>> = answer_order
        .iter()
        .map(|&g| pack_rows(rows_of(index, &drafts[g], &first_rank), 0.0))
        .collect();
    let gap_edge = answer_rows
        .iter()
        .map(|rows| ground_depth(rows.len()))
        .fold(0.0, f32::max);

    let mut grounds: Vec<PartsGround> = Vec::with_capacity(groups.len());
    let mut x = 0.0_f32;
    for (&g, rows) in answer_order.iter().zip(answer_rows) {
        let width = content_width(&rows) + 2.0 * GROUND_MARGIN;
        let depth = ground_depth(rows.len());
        let ground = place_general_ground(
            index,
            &groups[g],
            GroundSide::Answers,
            &drafts[g],
            rows,
            (x, width),
            (gap_edge - depth, depth),
            |row| gap_edge - GROUND_MARGIN - SLAB_DEPTH - row as f32 * (SLAB_DEPTH + ROW_GAP),
        );
        grounds.push(ground);
        x += width + GROUND_GAP_X;
    }
    let answer_span_right = (x - GROUND_GAP_X).max(0.0);

    // Map group index -> ground index in final `grounds` (where 0 will be sender).
    let mut group_to_final: BTreeMap<usize, usize> = BTreeMap::new();
    group_to_final.insert(sender_idx, 0);
    for (pos, &g) in answer_order.iter().enumerate() {
        group_to_final.insert(g, pos + 1);
    }

    // Compute bridge lanes across the gap.
    let mut to_blocks: BTreeMap<BlockRef, Vec<usize>> = BTreeMap::new();
    for (idx, cand) in chosen_bridges.iter().enumerate() {
        let final_g = group_to_final[&cand.to_group];
        let ans_ground = &grounds[final_g - 1];
        let found = ans_ground.slabs.iter().enumerate().find_map(|(s, slab)| {
            if slab.file != cand.to_file {
                return None;
            }
            let b = slab
                .blocks
                .iter()
                .position(|block| block.node == cand.to_node)
                .unwrap_or(0);
            (!slab.blocks.is_empty()).then_some(BlockRef {
                ground: final_g,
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
        rows_of(index, &drafts[sender_idx], &first_rank),
        min_bridge_width,
    );
    let send_width = content_width(&send_rows).max(min_bridge_width) + 2.0 * GROUND_MARGIN;
    let middle = (lane_low + lane_high) / 2.0;
    let near = gap_edge + GAP;
    let send_depth = ground_depth(send_rows.len());
    let send_ground = place_general_ground(
        index,
        &groups[sender_idx],
        GroundSide::Sends,
        &drafts[sender_idx],
        send_rows,
        (middle - send_width / 2.0, send_width),
        (near, send_depth),
        |row| near + GROUND_MARGIN + row as f32 * (SLAB_DEPTH + ROW_GAP),
    );
    grounds.insert(0, send_ground);

    let mut bridges = Vec::with_capacity(lanes.len());
    for (idx, to_block, lane_x) in lanes {
        let cand = &chosen_bridges[idx];
        let Some(from_slab) = grounds[0]
            .slabs
            .iter()
            .position(|slab| slab.file == cand.from_file)
        else {
            continue;
        };
        let from_block = grounds[0].slabs[from_slab]
            .blocks
            .iter()
            .position(|block| block.node == cand.from_node)
            .map(|block| BlockRef {
                ground: 0,
                slab: from_slab,
                block,
            });
        let end = grounds[to_block.ground].slabs[to_block.slab].blocks[to_block.block].area;
        let start_z = end.z + end.depth;
        let target_name = if cand.to_node != cand.to_file {
            nodes[cand.to_node].name.clone()
        } else {
            let p = nodes[cand.to_file]
                .path
                .as_deref()
                .unwrap_or(&nodes[cand.to_file].id);
            p.rsplit('/').next().unwrap_or(p).to_string()
        };
        let from_place = CodePlace {
            part: groups[sender_idx].part,
            file: cand.from_file,
            function: (cand.from_node != cand.from_file).then_some(cand.from_node),
            line: nodes[cand.from_node].start_line.unwrap_or(1),
        };
        let to_place = CodePlace {
            part: groups[cand.to_group].part,
            file: cand.to_file,
            function: (cand.to_node != cand.to_file).then_some(cand.to_node),
            line: nodes[cand.to_node].start_line.unwrap_or(1),
        };
        bridges.push(PartsBridge {
            method: None,
            path: target_name,
            from: from_place,
            to: to_place,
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
        other_requests: 0,
        left_out_features: 0,
    };
    let left = scene
        .grounds
        .iter()
        .map(|ground| ground.area.x)
        .fold(f32::INFINITY, f32::min);
    scene.shift_x(-left);
    Some(scene)
}

/// Groups a codebase's files into 1–5 balanced grounds for `layout_general`.
fn general_groups(
    index: &GraphIndex,
    files: &[usize],
    entry_set: &BTreeSet<usize>,
    used_by: &BTreeMap<usize, BTreeSet<usize>>,
    uses: &BTreeMap<usize, BTreeSet<usize>>,
) -> Vec<GeneralGroup> {
    let nodes = index.nodes();
    let parts = index.parts();

    // 1. First try real `GraphIndex::parts()` when the project has >= 2
    //    non-empty parts.
    let mut by_part: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for &f in files {
        let part = index.part_number_of(f).unwrap_or(0);
        by_part.entry(part).or_default().push(f);
    }
    if by_part.len() >= 2 {
        let mut groups: Vec<GeneralGroup> = by_part
            .into_iter()
            .map(|(part, pfiles)| {
                let (kind, name) = parts
                    .get(part)
                    .map(|p| (p.kind, p.name.clone()))
                    .unwrap_or((PartKind::Code, format!("part {}", part + 1)));
                GeneralGroup {
                    part,
                    kind,
                    name,
                    files: pfiles,
                }
            })
            .collect();
        collapse_groups(&mut groups, GENERAL_MAX_GROUNDS);
        return groups;
    }

    // 2. Single-part project: group by top-level meaningful directory.
    let single_part = by_part.keys().next().copied().unwrap_or(0);
    let (single_kind, single_name) = parts
        .get(single_part)
        .map(|p| (p.kind, p.name.clone()))
        .unwrap_or((PartKind::Library, "project".to_string()));

    let rel_paths: Vec<(usize, Vec<&str>)> = files
        .iter()
        .map(|&f| {
            let raw = nodes[f].path.as_deref().unwrap_or(&nodes[f].id);
            let segs: Vec<&str> = raw.split('/').filter(|s| !s.is_empty()).collect();
            (f, segs)
        })
        .collect();

    // Strip any shared leading directory prefix (such as `src/` or `lib/`)
    // as long as every file still has at least one segment left.
    let mut prefix_len = 0usize;
    loop {
        let first_dir = rel_paths
            .first()
            .and_then(|(_, segs)| (segs.len() > prefix_len + 1).then_some(segs[prefix_len]));
        let Some(dir) = first_dir else {
            break;
        };
        if rel_paths
            .iter()
            .all(|(_, segs)| segs.len() > prefix_len + 1 && segs[prefix_len] == dir)
        {
            prefix_len += 1;
        } else {
            break;
        }
    }

    let mut by_dir: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    for (f, segs) in &rel_paths {
        let key = if segs.len() > prefix_len + 1 {
            segs[prefix_len].to_string()
        } else {
            "core".to_string()
        };
        by_dir.entry(key).or_default().push(*f);
    }

    if by_dir.len() >= 2 {
        let mut groups: Vec<GeneralGroup> = by_dir
            .into_iter()
            .map(|(dir, dfiles)| GeneralGroup {
                part: single_part,
                kind: single_kind,
                name: dir,
                files: dfiles,
            })
            .collect();
        collapse_groups(&mut groups, GENERAL_MAX_GROUNDS);
        return groups;
    }

    // 3. Flat single-directory project: split into 2 balanced grounds when
    //    there are >= 4 files and clear entry/caller vs core/shared files.
    if files.len() >= 4 {
        let mut entry_side = Vec::new();
        let mut core_side = Vec::new();
        for &f in files {
            let incoming = used_by.get(&f).map_or(0, BTreeSet::len);
            let outgoing = uses.get(&f).map_or(0, BTreeSet::len);
            if entry_set.contains(&f) || (outgoing > incoming && incoming == 0) {
                entry_side.push(f);
            } else {
                core_side.push(f);
            }
        }
        if !entry_side.is_empty() && !core_side.is_empty() {
            return vec![
                GeneralGroup {
                    part: single_part,
                    kind: single_kind,
                    name: "entry".to_string(),
                    files: entry_side,
                },
                GeneralGroup {
                    part: single_part,
                    kind: single_kind,
                    name: "core".to_string(),
                    files: core_side,
                },
            ];
        }
    }

    vec![GeneralGroup {
        part: single_part,
        kind: single_kind,
        name: single_name,
        files: files.to_vec(),
    }]
}

/// Keeps at most `max_grounds` balanced groups, merging the smallest overflow
/// groups into one `"other"` group so the 3D scene stays clean and readable.
fn collapse_groups(groups: &mut Vec<GeneralGroup>, max_grounds: usize) {
    if groups.len() <= max_grounds {
        return;
    }
    groups.sort_by(|a, b| b.files.len().cmp(&a.files.len()).then(a.name.cmp(&b.name)));
    let overflow = groups.split_off(max_grounds - 1);
    let mut merged_files = Vec::new();
    let part = overflow.first().map_or(0, |g| g.part);
    let kind = overflow.first().map_or(PartKind::Code, |g| g.kind);
    for g in overflow {
        merged_files.extend(g.files);
    }
    if !merged_files.is_empty() {
        groups.push(GeneralGroup {
            part,
            kind,
            name: "other".to_string(),
            files: merged_files,
        });
    }
}

/// Places a `PartsGround` for `layout_general`, preserving the group's own
/// name and counting `quiet_files` against that group's file list.
#[allow(clippy::too_many_arguments)]
fn place_general_ground(
    index: &GraphIndex,
    group: &GeneralGroup,
    side: GroundSide,
    draft: &Draft,
    rows: Vec<Vec<SlabDraft>>,
    across: (f32, f32),
    along: (f32, f32),
    row_z: impl Fn(usize) -> f32,
) -> PartsGround {
    let mut ground = place_ground(index, (group.part, side), draft, rows, across, along, row_z);
    ground.name = group.name.clone();
    ground.kind = group.kind;
    let shown: BTreeSet<usize> = ground.slabs.iter().map(|s| s.file).collect();
    ground.quiet_files = group.files.iter().filter(|f| !shown.contains(f)).count();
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
/// others in the order of their paths. On a slab, the blocks with bridges
/// come in the order of their first bridge, so that the bridges do not
/// cross, then the others in source order.
fn rows_of(
    index: &GraphIndex,
    draft: &Draft,
    first_rank: &BTreeMap<usize, usize>,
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
                    blocks.sort_by_key(|&node| (rank(node), draft.candidates[&node].order));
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

/// The length of a function, or of a file, in lines.
pub(crate) fn lines_of(index: &GraphIndex, node: usize) -> u32 {
    let node = &index.nodes()[node];
    match (node.start_line, node.end_line) {
        (Some(start), Some(end)) if end >= start => end - start + 1,
        _ => node.loc.unwrap_or(1),
    }
}

/// The place of a node in its file's source order. A file comes first.
pub(crate) fn source_order(index: &GraphIndex, node: usize) -> usize {
    match index.file_of(node) {
        Some(file) if file != node => index
            .symbols_of_file(file)
            .iter()
            .position(|&symbol| symbol == node)
            .map_or(usize::MAX, |at| at + 1),
        _ => 0,
    }
}

fn candidate(index: &GraphIndex, node: usize, file: usize, role: BlockRole) -> Candidate {
    Candidate {
        file,
        role,
        linked: 0,
        total: 0,
        order: source_order(index, node),
        marks: Vec::new(),
    }
}

fn mark(kind: MarkKind, method: &Option<String>, path: &str, place: &CodePlace) -> BlockMark {
    BlockMark {
        kind,
        method: method.clone(),
        path: path.to_string(),
        place: place.clone(),
    }
}

/// The sending part: every function that sends a request, and every
/// function of the part that calls one of them, maybe through others.
fn sending_draft(
    index: &GraphIndex,
    part: usize,
    requests: &Requests,
    answer_parts: &BTreeSet<usize>,
) -> Draft {
    let mut draft = Draft::default();
    for request in requests.requests.iter().filter(|r| r.from.part == part) {
        let from = &request.from;
        let node = from.function.unwrap_or(from.file);
        let entry = draft
            .candidates
            .entry(node)
            .or_insert_with(|| candidate(index, node, from.file, BlockRole::Sends));
        entry.total += 1;
        let kind = match request.status {
            RequestStatus::Linked => {
                if request
                    .route
                    .as_ref()
                    .is_some_and(|route| answer_parts.contains(&route.place.part))
                {
                    entry.linked += 1;
                }
                None
            }
            RequestStatus::NoRoute => Some(MarkKind::NoRoute),
            RequestStatus::TooManyRoutes => Some(MarkKind::TooManyRoutes),
        };
        if let Some(kind) = kind {
            entry
                .marks
                .push(mark(kind, &request.method, &request.path, from));
        }
        draft.rows.insert(from.file, 0);
    }

    // Who calls whom inside the part, read backward from the senders.
    let in_part = |node: usize| {
        matches!(
            index.nodes()[node].kind,
            NodeKind::Function | NodeKind::Class
        ) && !index.is_test(node)
            && index
                .file_of(node)
                .and_then(|file| index.part_number_of(file))
                == Some(part)
    };
    let mut callers: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for (edge, &(from, to)) in index.edges().iter().zip(index.edge_ends()) {
        if matches!(edge.kind, EdgeKind::Calls | EdgeKind::Renders) && in_part(from) && in_part(to)
        {
            callers.entry(to).or_default().push(from);
        }
    }
    let senders: Vec<(usize, usize, usize)> = draft
        .candidates
        .iter()
        .map(|(&node, c)| (node, c.linked, c.total))
        .collect();
    // For each function that leads to a sender: the fewest calls to one,
    // and the requests of all the senders it leads to.
    let mut leads: BTreeMap<usize, (usize, usize, usize)> = BTreeMap::new();
    for (sender, linked, total) in senders {
        let mut steps: BTreeMap<usize, usize> = BTreeMap::from([(sender, 0)]);
        let mut queue = VecDeque::from([sender]);
        while let Some(node) = queue.pop_front() {
            let here = steps[&node];
            for &caller in callers.get(&node).into_iter().flatten() {
                if let Entry::Vacant(step) = steps.entry(caller) {
                    step.insert(here + 1);
                    queue.push_back(caller);
                }
            }
        }
        for (node, step) in steps {
            if node != sender {
                let lead = leads.entry(node).or_insert((step, 0, 0));
                lead.0 = lead.0.min(step);
                lead.1 += linked;
                lead.2 += total;
            }
        }
    }
    for (node, (step, linked, total)) in leads {
        let file = index.file_of(node).expect("a function is in a file");
        let entry = draft
            .candidates
            .entry(node)
            .or_insert_with(|| candidate(index, node, file, BlockRole::LeadsToSender));
        entry.linked = entry.linked.max(linked);
        entry.total = entry.total.max(total);
        let row = draft.rows.entry(file).or_insert(step);
        *row = (*row).min(step);
    }
    draft
}

/// An answering part: every function that answers a route of it, linked
/// or not.
fn answering_draft(index: &GraphIndex, part: usize, sender: usize, requests: &Requests) -> Draft {
    let mut draft = Draft::default();
    let linked = requests
        .requests
        .iter()
        .filter(|request| request.from.part == sender)
        .filter_map(|request| request.route.as_ref());
    for route in linked.filter(|route| route.place.part == part) {
        let place = &route.place;
        let node = place.function.unwrap_or(place.file);
        let entry = draft
            .candidates
            .entry(node)
            .or_insert_with(|| candidate(index, node, place.file, BlockRole::Handles));
        entry.linked += 1;
        entry.total += 1;
        draft.rows.insert(place.file, 0);
    }
    for route in requests
        .unused_routes
        .iter()
        .filter(|route| route.place.part == part)
    {
        let place = &route.place;
        let node = place.function.unwrap_or(place.file);
        draft
            .candidates
            .entry(node)
            .or_insert_with(|| candidate(index, node, place.file, BlockRole::Handles))
            .marks
            .push(mark(
                MarkKind::UnusedRoute,
                &route.method,
                &route.path,
                place,
            ));
        draft.rows.insert(place.file, 0);
    }
    draft
}

/// Adds the files of the part that the files with blocks use, and the
/// files where the part starts. A file whose functions the senders call
/// gets one block for each of them, so that the way of a request can
/// stand on the function that sends it (`postJson` in `client.ts`). Any
/// other such file gets one block, for its main symbol. A used file lies
/// one row behind the files that send or answer; a file where the part
/// starts lies in the last row, unless it sends or answers itself.
fn add_used_files(index: &GraphIndex, part: usize, draft: &mut Draft) {
    let (_, uses) = index.file_links();
    let mattering: BTreeSet<usize> = draft.candidates.values().map(|c| c.file).collect();
    let in_part = |file: usize| index.part_number_of(file) == Some(part) && !index.is_test(file);
    let used: BTreeSet<usize> = mattering
        .iter()
        .filter_map(|file| uses.get(file))
        .flatten()
        .copied()
        .filter(|&file| in_part(file) && !mattering.contains(&file))
        .collect();
    let starts: BTreeSet<usize> = index
        .entry_files()
        .iter()
        .copied()
        .filter(|&file| in_part(file))
        .collect();
    let called = called_by_senders(index, draft, &used);
    for &file in used.union(&starts) {
        if !draft.candidates.values().any(|c| c.file == file) {
            let in_file: Vec<(usize, (usize, usize))> = called
                .iter()
                .filter(|(&node, _)| index.file_of(node) == Some(file))
                .map(|(&node, &counts)| (node, counts))
                .collect();
            if in_file.is_empty() {
                let node = main_symbol(index, file, &mattering);
                draft
                    .candidates
                    .insert(node, candidate(index, node, file, BlockRole::Used));
            }
            for (node, (linked, total)) in in_file {
                let mut block = candidate(index, node, file, BlockRole::Used);
                block.linked = linked;
                block.total = total;
                draft.candidates.insert(node, block);
            }
        }
        let row = draft.rows.entry(file).or_insert(1);
        if starts.contains(&file) && *row != 0 {
            *row = usize::MAX;
        } else {
            *row = (*row).min(1);
        }
    }
    draft.starts = starts;
}

/// The functions of the files in `used` that the functions that send a
/// request call, directly or through others in those files, each with the
/// linked and all requests of the senders that reach it.
fn called_by_senders(
    index: &GraphIndex,
    draft: &Draft,
    used: &BTreeSet<usize>,
) -> BTreeMap<usize, (usize, usize)> {
    let nodes = index.nodes();
    let in_used = |node: usize| {
        matches!(nodes[node].kind, NodeKind::Function | NodeKind::Class)
            && index.file_of(node).is_some_and(|file| used.contains(&file))
    };
    let mut calls: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for (edge, &(from, to)) in index.edges().iter().zip(index.edge_ends()) {
        if edge.kind == EdgeKind::Calls && from != to && in_used(to) {
            calls.entry(from).or_default().push(to);
        }
    }
    let mut called: BTreeMap<usize, (usize, usize)> = BTreeMap::new();
    let senders = draft
        .candidates
        .iter()
        .filter(|(_, c)| c.role == BlockRole::Sends);
    for (&sender, c) in senders {
        let mut seen = BTreeSet::from([sender]);
        let mut queue = VecDeque::from([sender]);
        while let Some(node) = queue.pop_front() {
            for &next in calls.get(&node).into_iter().flatten() {
                if seen.insert(next) {
                    let counts = called.entry(next).or_default();
                    counts.0 += c.linked;
                    counts.1 += c.total;
                    queue.push_back(next);
                }
            }
        }
    }
    called
}

/// The symbol a file is known by: its `main` function, else the symbol the
/// files in `users` use the most, else its first exported symbol, else its
/// first symbol. The file itself when it has no symbol.
fn main_symbol(index: &GraphIndex, file: usize, users: &BTreeSet<usize>) -> usize {
    let symbols = index.symbols_of_file(file);
    let nodes = index.nodes();
    if let Some(&main) = symbols
        .iter()
        .find(|&&s| nodes[s].name == "main" && nodes[s].kind == NodeKind::Function)
    {
        return main;
    }
    let mut used: BTreeMap<usize, usize> = BTreeMap::new();
    for (edge, &(from, to)) in index.edges().iter().zip(index.edge_ends()) {
        if edge.kind != EdgeKind::Contains
            && symbols.contains(&to)
            && index.file_of(from).is_some_and(|f| users.contains(&f))
        {
            *used.entry(to).or_default() += 1;
        }
    }
    symbols
        .iter()
        .enumerate()
        .filter_map(|(at, s)| used.get(s).map(|&count| (count, Reverse(at), *s)))
        .max()
        .map(|(_, _, s)| s)
        .or_else(|| symbols.iter().copied().find(|&s| nodes[s].exported))
        .or_else(|| symbols.first().copied())
        .unwrap_or(file)
}

/// Keeps at most `MAX_BLOCKS_PER_SLAB` blocks on a slab and
/// `MAX_BLOCKS_PER_GROUND` on the ground: the blocks of the files where
/// the part starts first, then the ones with the most requests.
fn apply_caps(index: &GraphIndex, draft: &mut Draft) {
    let path = |file: usize| index.nodes()[file].id.as_str();
    let mut order: Vec<usize> = draft.candidates.keys().copied().collect();
    order.sort_by_key(|node| {
        let c = &draft.candidates[node];
        (
            !draft.starts.contains(&c.file),
            Reverse(c.linked),
            Reverse(c.total),
            draft.rows.get(&c.file).copied().unwrap_or(0),
            path(c.file),
            c.order,
        )
    });
    let mut kept = 0;
    for node in order {
        let file = draft.candidates[&node].file;
        let on_slab = draft.kept.get(&file).map_or(0, Vec::len);
        if kept < MAX_BLOCKS_PER_GROUND && on_slab < MAX_BLOCKS_PER_SLAB {
            draft.kept.entry(file).or_default().push(node);
            kept += 1;
        } else {
            *draft.left_out.entry(file).or_default() += 1;
        }
    }
}

/// What `build_parts` knows about each function of the sending `part`
/// that matters, before any cap: its role, the linked requests it sends,
/// answers or leads to, and its marks. The same code as the exact picture,
/// so a block placed elsewhere (`layout_features`) shows the same facts.
pub(crate) fn sending_facts(
    index: &GraphIndex,
    requests: &Requests,
    part: usize,
) -> BTreeMap<usize, (BlockRole, usize, Vec<BlockMark>)> {
    let answer_parts: BTreeSet<usize> = requests
        .requests
        .iter()
        .filter(|request| request.status == RequestStatus::Linked && request.from.part == part)
        .filter_map(|request| request.route.as_ref())
        .map(|route| route.place.part)
        .filter(|&answers| answers != part)
        .collect();
    let mut draft = sending_draft(index, part, requests, &answer_parts);
    add_used_files(index, part, &mut draft);
    draft
        .candidates
        .into_iter()
        .map(|(node, c)| (node, (c.role, c.linked, c.marks)))
        .collect()
}

/// The camera of a `StackProjection` as three directions in the scene, each
/// one unit long and at right angles to the others: one unit to the right
/// in the picture, one unit down in the picture, and away from the viewer.
struct View {
    right: [f32; 3],
    down: [f32; 3],
    away: [f32; 3],
}

impl View {
    fn of(projection: &StackProjection) -> View {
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
    fn hit(&self, area: &Box3, x: f32, y: f32) -> Option<(f32, f32)> {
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
    fn outline(&self, area: &Box3) -> [f32; 4] {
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
    fn shift_x(&mut self, by: f32) {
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

#[cfg(test)]
pub(crate) mod tests {
    use std::path::Path;

    use super::*;
    use crate::extract::extract;
    use crate::lang::{classify, FileClass};
    use crate::manifest::{Family, Manifest};
    use crate::model::FileFacts;
    use crate::requests::find_requests;
    use crate::resolve::{build_graph, ProjectFile};

    /// Like board A1: a web app whose `main.tsx` calls into `api.ts`, where
    /// five functions use `client.ts` to send four requests, and a FastAPI
    /// server with four handlers in `scans.py` and its `app` in `main.py`.
    pub(crate) const SAMPLE: &[(&str, &str)] = &[
        (
            "web/src/main.tsx",
            "import { listScans } from './api';\nexport function start() {\n  listScans();\n}\nstart();\n",
        ),
        (
            "web/src/client.ts",
            "export async function getJson(path: string) {\n  const answer = await window.fetch(path);\n  return answer.json();\n}\n\
             export async function postJson(path: string, body: unknown) {\n  const answer = await window.fetch(path, { method: 'POST', body: JSON.stringify(body) });\n  return answer.json();\n}\n",
        ),
        (
            "web/src/api.ts",
            "import { getJson, postJson } from './client';\n\
             export function createScan(name: string) {\n  return postJson('/scans', { name });\n}\n\
             export function uploadVideo(id: string, video: Blob) {\n  return postJson(`/scans/${id}/video`, video);\n}\n\
             export function getScan(id: string) {\n  return getJson(`/scans/${id}`);\n}\n\
             export function listScans() {\n  return getJson('/scans');\n}\n\
             export function deleteScan(name: string) {\n  return createScan(name);\n}\n",
        ),
        ("server/main.py", "from fastapi import FastAPI\n\napp = FastAPI()\n"),
        (
            "server/scans.py",
            "from main import app\n\n\
             @app.post(\"/scans\")\ndef create_scan():\n    pass\n\n\
             @app.post(\"/scans/{scan_id}/video\")\ndef upload_video(scan_id: str):\n    pass\n\n\
             @app.get(\"/scans/{scan_id}\")\ndef get_scan(scan_id: str):\n    pass\n\n\
             @app.get(\"/scans\")\ndef list_scans():\n    pass\n",
        ),
    ];

    /// The graph and the requests of `sources`. Files under `web/` are a
    /// React web app, files under `server/` a FastAPI server.
    pub(crate) fn project(sources: &[(String, String)]) -> (GraphIndex, Requests) {
        let mut files: Vec<ProjectFile> = sources
            .iter()
            .map(|(path, source)| {
                let class = classify(path).unwrap();
                let facts = match class {
                    FileClass::Code(_, grammar) => Some(extract(grammar, source).unwrap()),
                    _ => None,
                };
                ProjectFile {
                    path: path.clone(),
                    class,
                    facts,
                    loc: Some(crate::extract::count_lines(source)),
                }
            })
            .collect();
        files.sort_by(|a, b| a.path.cmp(&b.path));
        let mut graph = build_graph(Path::new("/none"), &files).graph;
        let has = |folder: &str| sources.iter().any(|(path, _)| path.starts_with(folder));
        if has("web/") {
            graph.manifests.push(Manifest {
                folder: "web/".to_string(),
                file: "web/package.json".to_string(),
                family: Family::Js,
                name: None,
                deps: vec!["react".to_string()],
                program: false,
            });
        }
        if has("server/") {
            graph.manifests.push(Manifest {
                folder: "server/".to_string(),
                file: "server/pyproject.toml".to_string(),
                family: Family::Python,
                name: None,
                deps: vec!["fastapi".to_string()],
                program: false,
            });
        }
        let index = GraphIndex::new(graph);
        let facts: Vec<(String, FileFacts)> = files
            .iter()
            .filter_map(|file| Some((file.path.clone(), file.facts.clone()?)))
            .collect();
        let requests = find_requests(&index, &facts);
        (index, requests)
    }

    pub(crate) fn owned(sources: &[(&str, &str)]) -> Vec<(String, String)> {
        sources
            .iter()
            .map(|(path, source)| (path.to_string(), source.to_string()))
            .collect()
    }

    fn sample() -> (GraphIndex, PartsScene) {
        let (index, requests) = project(&owned(SAMPLE));
        let scene = build_parts(&index, &requests).expect("the sample fits");
        (index, scene)
    }

    fn name(index: &GraphIndex, node: usize) -> &str {
        &index.nodes()[node].name
    }

    fn files<'a>(index: &'a GraphIndex, ground: &PartsGround) -> Vec<&'a str> {
        ground
            .slabs
            .iter()
            .map(|slab| index.nodes()[slab.file].id.as_str())
            .collect()
    }

    fn blocks<'a>(index: &'a GraphIndex, slab: &PartsSlab) -> Vec<&'a str> {
        slab.blocks
            .iter()
            .map(|block| index.nodes()[block.node].name.as_str())
            .collect()
    }

    pub(crate) fn overlap(a: &Box3, b: &Box3) -> bool {
        let (a_low, a_high, b_low, b_high) = (a.low(), a.high(), b.low(), b.high());
        (0..3).all(|axis| a_low[axis] < b_high[axis] - 1e-3 && b_low[axis] < a_high[axis] - 1e-3)
    }

    pub(crate) fn assert_no_box_overlaps(scene: &PartsScene) {
        let items = scene.items();
        for (number, &a) in items.iter().enumerate() {
            for &b in &items[number + 1..] {
                assert!(
                    !overlap(&scene.area(a), &scene.area(b)),
                    "{a:?} and {b:?} overlap"
                );
            }
        }
    }

    /// Every ground is only as large as what stands on it, plus the same
    /// margin on all four sides, and each row of slabs is centered on it.
    /// On the sending ground the ends of the bridges count too.
    fn assert_grounds_are_compact(scene: &PartsScene) {
        for (g, ground) in scene.grounds.iter().enumerate() {
            let mut content = ground.slabs[0].area;
            for slab in &ground.slabs {
                content = content.union(&slab.area);
            }
            if ground.side == GroundSide::Sends {
                for bridge in &scene.bridges {
                    let end = Box3 {
                        z: content.z,
                        depth: 0.0,
                        ..bridge.area
                    };
                    content = content.union(&end);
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
                    (margin - margins[0]).abs() < 0.01 && margin <= GROUND_MARGIN + 0.01,
                    "ground {g} has the margins {margins:?}"
                );
            }
            let middle = a.x + a.width / 2.0;
            let rows: BTreeSet<usize> = ground.slabs.iter().map(|slab| slab.row).collect();
            for row in rows {
                let slabs: Vec<&PartsSlab> =
                    ground.slabs.iter().filter(|slab| slab.row == row).collect();
                let left = slabs[0].area.x;
                let last = slabs[slabs.len() - 1].area;
                let right = last.x + last.width;
                assert!(
                    ((left + right) / 2.0 - middle).abs() < 0.01,
                    "row {row} of ground {g} is not centered"
                );
                assert!(slabs.iter().all(|slab| slab.area.z == slabs[0].area.z));
            }
        }
    }

    #[test]
    fn the_sample_is_a_web_app_and_a_server_with_four_bridges() {
        let (index, scene) = sample();
        assert_eq!(scene.grounds.len(), 2);
        let (web, server) = (&scene.grounds[0], &scene.grounds[1]);
        assert_eq!(
            (web.side, web.kind, web.name.as_str()),
            (GroundSide::Sends, PartKind::WebApp, "Web app")
        );
        assert_eq!(
            (server.side, server.kind, server.name.as_str()),
            (GroundSide::Answers, PartKind::Server, "Server")
        );
        assert_eq!(index.parts()[web.part].kind, PartKind::WebApp);
        // The web app lies across the gap, at the larger `z`.
        assert_eq!(web.area.z, server.area.z + server.area.depth + GAP);

        // The file that sends is nearest the gap. The two short files
        // behind it share one row, which keeps the ground small: the file
        // that uses the senders first, then the one where the part starts.
        assert_eq!(
            files(&index, web),
            ["web/src/api.ts", "web/src/client.ts", "web/src/main.tsx"]
        );
        assert_eq!(files(&index, server), ["server/scans.py", "server/main.py"]);
        let rows = |ground: &PartsGround| ground.slabs.iter().map(|s| s.row).collect::<Vec<_>>();
        assert_eq!(rows(web), [0, 1, 1]);
        assert_eq!(rows(server), [0, 1]);
        assert!(web.slabs[0].area.z < web.slabs[1].area.z);
        assert_eq!(web.slabs[1].area.z, web.slabs[2].area.z);
        assert!(web.slabs[1].area.x < web.slabs[2].area.x);
        assert!(server.slabs[0].area.z > server.slabs[1].area.z);
        assert_grounds_are_compact(&scene);

        // The blocks, in source order along `x`.
        assert_eq!(
            blocks(&index, &web.slabs[0]),
            [
                "createScan",
                "uploadVideo",
                "getScan",
                "listScans",
                "deleteScan"
            ]
        );
        let roles: Vec<BlockRole> = web.slabs[0].blocks.iter().map(|b| b.role).collect();
        assert_eq!(
            roles,
            [
                BlockRole::Sends,
                BlockRole::Sends,
                BlockRole::Sends,
                BlockRole::Sends,
                BlockRole::LeadsToSender
            ]
        );
        assert_eq!(
            web.slabs[0].blocks[4].requests, 1,
            "deleteScan leads to one"
        );
        // `client.ts` is used by the senders: one block for each of its
        // functions that they call.
        assert_eq!(blocks(&index, &web.slabs[1]), ["getJson", "postJson"]);
        assert!(web.slabs[1]
            .blocks
            .iter()
            .all(|block| block.role == BlockRole::Used));
        assert_eq!(blocks(&index, &web.slabs[2]), ["start"]);
        assert_eq!(
            blocks(&index, &server.slabs[0]),
            ["create_scan", "upload_video", "get_scan", "list_scans"]
        );
        assert!(server.slabs[0]
            .blocks
            .iter()
            .all(|block| block.role == BlockRole::Handles && block.requests == 1));
        // `main.py` has no function: its block stands for the whole file.
        let main_py = &server.slabs[1].blocks[0];
        assert_eq!(main_py.node, server.slabs[1].file);
        assert_eq!(main_py.role, BlockRole::Used);
        for ground in &scene.grounds {
            for slab in &ground.slabs {
                assert!(slab
                    .blocks
                    .windows(2)
                    .all(|w| w[0].area.x + w[0].area.width < w[1].area.x));
                for block in &slab.blocks {
                    // One footprint, and short functions are short blocks.
                    assert_eq!(
                        (block.area.width, block.area.depth),
                        (BLOCK_WIDTH, BLOCK_DEPTH)
                    );
                    assert_eq!(block.size, BlockSize::Short);
                    assert_eq!(block.area.y, slab.area.y + slab.area.height);
                }
            }
            assert_eq!(ground.quiet_files, 0);
            assert_eq!(ground.left_out_functions, 0);
        }

        // Where each part starts.
        let starts: Vec<&str> = scene
            .grounds
            .iter()
            .flat_map(|ground| &ground.slabs)
            .flat_map(|slab| &slab.blocks)
            .filter(|block| block.starts)
            .map(|block| index.nodes()[block.node].id.as_str())
            .collect();
        assert_eq!(starts, ["web/src/main.tsx#start", "server/main.py"]);

        // Four bridges with their labels, each from the sending function
        // to its handler.
        let bridges: Vec<String> = scene
            .bridges
            .iter()
            .map(|bridge| {
                format!(
                    "{} {} {} -> {}",
                    bridge.method.as_deref().unwrap_or("?"),
                    bridge.path,
                    name(&index, scene.block(bridge.from_block.unwrap()).node),
                    name(&index, scene.block(bridge.to_block).node)
                )
            })
            .collect();
        assert_eq!(
            bridges,
            [
                "POST /scans createScan -> create_scan",
                "POST /scans/*/video uploadVideo -> upload_video",
                "GET /scans/* getScan -> get_scan",
                "GET /scans listScans -> list_scans",
            ]
        );
        let first = &scene.bridges[0];
        assert_eq!((first.from.line, first.to.line), (3, 3));
        assert_eq!(index.nodes()[first.from.file].id, "web/src/api.ts");
        assert_eq!(index.nodes()[first.to.file].id, "server/scans.py");
        for bridge in &scene.bridges {
            let start = scene.slab(bridge.from_slab).area;
            let end = scene.block(bridge.to_block).area;
            assert_eq!(bridge.from_slab, SlabRef { ground: 0, slab: 0 });
            // From the edge of the sending slab to the face of the handler.
            assert_eq!(bridge.area.z + bridge.area.depth, start.z);
            assert_eq!(bridge.area.z, end.z + end.depth);
            assert!(
                end.x <= bridge.area.x && bridge.area.x + bridge.area.width <= end.x + end.width
            );
            assert_eq!(bridge.area.y, SLAB_HEIGHT);
            // The bridge reaches over its ground on both ends.
            assert!(
                web.area.x <= bridge.area.x
                    && bridge.area.x + bridge.area.width <= web.area.x + web.area.width
            );
        }
        // Parallel and never crossing: along `x`, their sending blocks and
        // their handlers come in the same order as the bridges.
        for pair in scene.bridges.windows(2) {
            assert!(pair[0].area.x + pair[0].area.width < pair[1].area.x);
            let x_of = |at: BlockRef| scene.block(at).area.x;
            assert!(x_of(pair[0].from_block.unwrap()) < x_of(pair[1].from_block.unwrap()));
            assert!(x_of(pair[0].to_block) <= x_of(pair[1].to_block));
        }
        assert_eq!((scene.left_out_bridges, scene.other_requests), (0, 0));
        assert_no_box_overlaps(&scene);

        // The same input gives the same scene.
        assert_eq!(sample().1, scene);
        let bounds = scene.bounds();
        assert_eq!(
            (bounds.x, bounds.y, bounds.z),
            (0.0, -GROUND_THICKNESS, 0.0)
        );
    }

    #[test]
    fn the_item_under_a_place_of_the_picture_is_found() {
        let (index, scene) = sample();
        let (middle_x, middle_z) = scene.middle();
        let at = |projection: &StackProjection, x: f32, y: f32, z: f32| {
            let (px, py) = projection.project(x - middle_x, y, z - middle_z);
            scene.item_at(projection, px, py)
        };
        for projection in [
            StackProjection::new(32.0, 27.0),
            StackProjection::new(-50.0, 90.0),
        ] {
            // The middle of the top of every handler block.
            for (number, block) in scene.grounds[1].slabs[0].blocks.iter().enumerate() {
                let area = block.area;
                assert_eq!(
                    at(
                        &projection,
                        area.x + area.width / 2.0,
                        area.y + area.height,
                        area.z + area.depth / 2.0
                    ),
                    Some(PartsItem::Block(BlockRef {
                        ground: 1,
                        slab: 0,
                        block: number
                    })),
                    "{}",
                    name(&index, block.node)
                );
            }
            // The middle of each bridge, over the gap.
            for (number, bridge) in scene.bridges.iter().enumerate() {
                let area = bridge.area;
                assert_eq!(
                    at(
                        &projection,
                        area.x + area.width / 2.0,
                        area.y + area.height,
                        area.z + area.depth / 2.0
                    ),
                    Some(PartsItem::Bridge(number))
                );
            }
            // The bare corner of the web app's ground.
            let ground = scene.grounds[0].area;
            assert_eq!(
                at(
                    &projection,
                    ground.x + 4.0,
                    0.0,
                    ground.z + ground.depth - 4.0
                ),
                Some(PartsItem::Ground(0))
            );
            // Far away: nothing.
            assert_eq!(scene.item_at(&projection, 1.0e6, 0.0), None);
        }
        // From above, a slab shows between its blocks.
        let above = StackProjection::new(0.0, 90.0);
        let slab = scene.grounds[0].slabs[0].area;
        assert_eq!(
            at(&above, slab.x + 3.0, SLAB_HEIGHT, slab.z + 3.0),
            Some(PartsItem::Slab(SlabRef { ground: 0, slab: 0 }))
        );
    }

    /// Checks `paint_order` by looking: at many places where two boxes
    /// overlap in the picture, the one painted first must not be nearer.
    pub(crate) fn assert_paints_back_to_front(
        scene: &PartsScene,
        projection: &StackProjection,
        label: &str,
    ) {
        let order = scene.paint_order(projection);
        let mut all = scene.items();
        all.sort();
        let mut seen = order.clone();
        seen.sort();
        assert_eq!(seen, all, "{label}: every box once");
        let view = View::of(projection);
        // A little smaller, so that boxes that only touch do not count.
        let areas: Vec<Box3> = order
            .iter()
            .map(|&item| {
                let area = scene.area(item);
                Box3 {
                    x: area.x + 0.01,
                    y: area.y + 0.01,
                    z: area.z + 0.01,
                    width: area.width - 0.02,
                    height: area.height - 0.02,
                    depth: area.depth - 0.02,
                }
            })
            .collect();
        let outlines: Vec<[f32; 4]> = areas.iter().map(|area| view.outline(area)).collect();
        const STEPS: usize = 9;
        for a in 0..order.len() {
            for b in a + 1..order.len() {
                let (p, q) = (outlines[a], outlines[b]);
                let (left, top) = (p[0].max(q[0]), p[1].max(q[1]));
                let (right, bottom) = (p[2].min(q[2]), p[3].min(q[3]));
                if left >= right || top >= bottom {
                    continue;
                }
                for i in 0..STEPS {
                    for j in 0..STEPS {
                        let x = left + (right - left) * (i as f32 + 0.5) / STEPS as f32;
                        let y = top + (bottom - top) * (j as f32 + 0.5) / STEPS as f32;
                        let (Some(first), Some(then)) =
                            (view.hit(&areas[a], x, y), view.hit(&areas[b], x, y))
                        else {
                            continue;
                        };
                        if first.1 - first.0 < 1e-2 || then.1 - then.0 < 1e-2 {
                            continue;
                        }
                        assert!(
                            first.0 >= then.0 - 1e-2,
                            "{label}: {:?} is painted before {:?} but is in front of it",
                            order[a],
                            order[b]
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn the_paint_order_is_right_from_every_side() {
        let (_, scene) = sample();
        let (_, big) = big_project();
        let turns = [
            -170.0, -135.0, -90.0, -60.0, -20.0, 0.0, 32.0, 45.0, 89.5, 90.0, 135.0, 180.0, 260.0,
        ];
        for turn in turns {
            for tilt in [10.0, 27.0, 60.0, 90.0] {
                let projection = StackProjection::new(turn, tilt);
                let label = format!("turn {turn}, tilt {tilt}");
                assert_paints_back_to_front(&scene, &projection, &label);
                assert_paints_back_to_front(&big, &projection, &label);
            }
        }
        // A box with a bridge in front of it: painted first.
        let projection = StackProjection::new(32.0, 27.0);
        let order = scene.paint_order(&projection);
        assert_eq!(order, scene.paint_order(&projection), "stable");
        let at = |item: PartsItem| order.iter().position(|&i| i == item).unwrap();
        assert!(at(PartsItem::Ground(0)) < at(PartsItem::Slab(SlabRef { ground: 0, slab: 0 })));
    }

    #[test]
    fn a_long_bridge_beside_a_tall_block_is_painted_right() {
        // One number per box (the distance of its middle) gets this wrong:
        // a long bridge's middle lies far behind a short box beside its
        // near end, which the bridge's near end is in front of.
        let scene = PartsScene {
            grounds: Vec::new(),
            bridges: vec![
                PartsBridge {
                    method: None,
                    path: String::new(),
                    from: CodePlace {
                        part: 0,
                        file: 0,
                        function: None,
                        line: 1,
                    },
                    to: CodePlace {
                        part: 0,
                        file: 0,
                        function: None,
                        line: 1,
                    },
                    from_slab: SlabRef { ground: 0, slab: 0 },
                    from_block: None,
                    to_block: BlockRef {
                        ground: 0,
                        slab: 0,
                        block: 0,
                    },
                    area: Box3 {
                        x: 0.0,
                        y: 0.0,
                        z: 0.0,
                        width: 10.0,
                        height: 4.0,
                        depth: 600.0,
                    },
                },
                PartsBridge {
                    method: None,
                    path: String::new(),
                    from: CodePlace {
                        part: 0,
                        file: 0,
                        function: None,
                        line: 1,
                    },
                    to: CodePlace {
                        part: 0,
                        file: 0,
                        function: None,
                        line: 1,
                    },
                    from_slab: SlabRef { ground: 0, slab: 0 },
                    from_block: None,
                    to_block: BlockRef {
                        ground: 0,
                        slab: 0,
                        block: 0,
                    },
                    area: Box3 {
                        x: 14.0,
                        y: 0.0,
                        z: 0.0,
                        width: 40.0,
                        height: 40.0,
                        depth: 40.0,
                    },
                },
            ],
            left_out_bridges: 0,
            other_requests: 0,
            left_out_features: 0,
        };
        for turn in [-150.0, -100.0, -45.0, 10.0, 32.0, 80.0, 120.0, 200.0] {
            let projection = StackProjection::new(turn, 27.0);
            assert_paints_back_to_front(&scene, &projection, &format!("turn {turn}"));
        }
    }

    /// A web app of four files that send 30 requests from 28 functions,
    /// and a server of four files that answers them. `f0_9` sends three
    /// requests, every other function one. Three files take no part.
    fn big_project() -> (GraphIndex, PartsScene) {
        let mut sources: Vec<(String, String)> = Vec::new();
        for file in 0..4 {
            let functions = if file == 0 { 10 } else { 6 };
            let mut web = String::new();
            let mut server = String::from("from fastapi import FastAPI\napp = FastAPI()\n\n");
            for function in 0..functions {
                let times = if file == 0 && function == 9 { 3 } else { 1 };
                web.push_str(&format!("export async function f{file}_{function}() {{\n"));
                for _ in 0..times {
                    web.push_str(&format!("  await fetch('/r{file}/{function}');\n"));
                }
                web.push_str("}\n");
                server.push_str(&format!(
                    "@app.get(\"/r{file}/{function}\")\ndef h{file}_{function}():\n    pass\n\n"
                ));
            }
            sources.push((format!("web/src/api{file}.ts"), web));
            sources.push((format!("server/routes{file}.py"), server));
        }
        for quiet in 0..3 {
            sources.push((
                format!("web/src/util{quiet}.ts"),
                format!("export function u{quiet}() {{ return {quiet}; }}\n"),
            ));
        }
        let (index, requests) = project(&sources);
        let scene = build_parts(&index, &requests).expect("it fits");
        (index, scene)
    }

    #[test]
    fn a_large_project_keeps_the_blocks_and_bridges_with_the_most_requests() {
        let (index, scene) = big_project();
        let (web, server) = (&scene.grounds[0], &scene.grounds[1]);
        for ground in [web, server] {
            let count: usize = ground.slabs.iter().map(|slab| slab.blocks.len()).sum();
            assert_eq!(count, MAX_BLOCKS_PER_GROUND);
            assert!(ground
                .slabs
                .iter()
                .all(|s| s.blocks.len() <= MAX_BLOCKS_PER_SLAB));
            // 28 functions matter, 24 fit.
            assert_eq!(ground.left_out_functions, 4);
            assert_eq!(
                ground
                    .slabs
                    .iter()
                    .map(|s| s.left_out_functions)
                    .sum::<usize>(),
                4
            );
        }
        assert_eq!(web.quiet_files, 3);
        assert_eq!(server.quiet_files, 0);
        // The first file has ten senders; eight fit, and the one with three
        // requests is among them though it comes last in the file.
        let first = &web.slabs[0];
        assert_eq!(index.nodes()[first.file].id, "web/src/api0.ts");
        assert_eq!(first.blocks.len(), MAX_BLOCKS_PER_SLAB);
        assert_eq!(first.left_out_functions, 2);
        assert!(blocks(&index, first).contains(&"f0_9"));
        assert!(!blocks(&index, first).contains(&"f0_8"));

        assert_eq!(scene.bridges.len(), MAX_BRIDGES);
        assert_eq!(scene.left_out_bridges, 30 - MAX_BRIDGES);
        let to_busy = scene
            .bridges
            .iter()
            .filter(|bridge| name(&index, scene.block(bridge.to_block).node) == "h0_9")
            .count();
        assert_eq!(to_busy, MAX_BRIDGES_PER_BLOCK);
        assert!(scene
            .bridges
            .windows(2)
            .all(|w| w[0].area.x + w[0].area.width < w[1].area.x));
        assert_no_box_overlaps(&scene);
        assert_grounds_are_compact(&scene);
    }

    #[test]
    fn a_project_with_only_a_web_app_does_not_fit() {
        let (index, requests) = project(&owned(&[(
            "web/src/api.ts",
            "export function load() {\n  return fetch('/scans');\n}\n",
        )]));
        let answer = build_parts(&index, &requests).unwrap_err();
        assert_eq!(answer.reason, NoFitReason::NoLinkedRequest);
        assert!(!answer.message.is_empty());

        let (index, requests) = project(&owned(&[(
            "web/src/main.ts",
            "export function start() {\n  return 1;\n}\n",
        )]));
        let answer = build_parts(&index, &requests).unwrap_err();
        assert_eq!(answer.reason, NoFitReason::NoRequests);
    }

    #[test]
    fn a_request_with_no_route_and_a_route_with_no_request_are_marks() {
        let mut sources = owned(SAMPLE);
        for (path, source) in &mut sources {
            if path == "web/src/api.ts" {
                source.push_str(
                    "export function readWeather() {\n  return getJson('/weather/today');\n}\n",
                );
            }
            if path == "server/scans.py" {
                source.push_str("\n@app.delete(\"/scans/{scan_id}\")\ndef delete_scan(scan_id: str):\n    pass\n");
            }
        }
        let (index, requests) = project(&sources);
        let scene = build_parts(&index, &requests).unwrap();
        assert_eq!(scene.bridges.len(), 4);
        let (web, server) = (&scene.grounds[0], &scene.grounds[1]);
        let weather = web.slabs[0]
            .blocks
            .iter()
            .find(|block| name(&index, block.node) == "readWeather")
            .expect("a sender with no route still has its block");
        assert_eq!(weather.requests, 0);
        let marks: Vec<(MarkKind, Option<&str>, &str)> = weather
            .marks
            .iter()
            .map(|m| (m.kind, m.method.as_deref(), m.path.as_str()))
            .collect();
        assert_eq!(marks, [(MarkKind::NoRoute, Some("GET"), "/weather/today")]);
        // The unused route is on its handler, after the ones with bridges.
        let handlers = &server.slabs[0];
        assert_eq!(
            blocks(&index, handlers),
            [
                "create_scan",
                "upload_video",
                "get_scan",
                "list_scans",
                "delete_scan"
            ]
        );
        let unused = &handlers.blocks[4];
        assert_eq!(unused.marks.len(), 1);
        assert_eq!(unused.marks[0].kind, MarkKind::UnusedRoute);
        assert_eq!(unused.marks[0].path, "/scans/*");
        assert!(scene
            .bridges
            .iter()
            .all(|bridge| scene.block(bridge.to_block).node != unused.node));
        assert_no_box_overlaps(&scene);
        assert_grounds_are_compact(&scene);
    }

    #[test]
    fn block_heights_have_three_steps() {
        assert_eq!(BlockSize::of_lines(1), BlockSize::Short);
        assert_eq!(BlockSize::of_lines(SHORT_LINES), BlockSize::Short);
        assert_eq!(BlockSize::of_lines(SHORT_LINES + 1), BlockSize::Medium);
        assert_eq!(BlockSize::of_lines(MEDIUM_LINES), BlockSize::Medium);
        assert_eq!(BlockSize::of_lines(MEDIUM_LINES + 1), BlockSize::Long);
        // The proportions of board A1.
        assert_eq!(
            [BlockSize::Short, BlockSize::Medium, BlockSize::Long].map(BlockSize::height),
            [26.0, 38.0, 50.0]
        );
    }

    #[test]
    fn the_picture_fits_its_frame_at_every_turn() {
        let (_, scene) = sample();
        let (middle_x, middle_z) = scene.middle();
        for turn in [0.0, 32.0, 77.0, 200.0] {
            let projection = StackProjection::new(turn, 27.0);
            let (scale, (ox, oy)) = scene.fit(&projection, 900.0, 600.0);
            for item in scene.items() {
                for (x, y, z) in scene.area(item).corners() {
                    let (px, py) = projection.project(x - middle_x, y, z - middle_z);
                    let (sx, sy) = (ox + px * scale, oy + py * scale);
                    assert!((-0.01..=900.01).contains(&sx), "turn {turn}: x {sx}");
                    assert!((-0.01..=600.01).contains(&sy), "turn {turn}: y {sy}");
                }
            }
        }
    }

    #[test]
    fn test_folders_are_never_chosen_as_the_server() {
        let root = std::env::temp_dir().join(format!("und-outline-shape-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let files = [
            (
                "package.json",
                r#"{"name":"outline","dependencies":{"react":"^19.0.0","koa":"^3.0.0"}}"#,
            ),
            (
                "app/stores/DocumentsStore.ts",
                "export async function listDocuments() {\n  return await client.post('/documents.list');\n}\n\
                 export async function createAttachment() {\n  return await client.post('/api/attachments.create');\n}\n",
            ),
            (
                "server/routes/api/documents.ts",
                "router.post(\"documents.list\", async (ctx) => {\n  ctx.body = [];\n});\n",
            ),
            (
                "server/routes/api/attachments.ts",
                "router.post(\"attachments.create\", async (ctx) => {\n  ctx.body = {};\n});\n",
            ),
            (
                "server/storage/files/presignedPut.test.ts",
                "it('creates attachment', async () => {\n  await server.post('/api/attachments.create', user, {});\n});\n",
            ),
        ];
        for (rel, content) in files {
            let path = root.join(rel);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, content).unwrap();
        }
        let report = crate::scan(&crate::ScanOptions {
            root: root.clone(),
            db_path: None,
            force: true,
        })
        .unwrap();
        let store = crate::store::Store::open(&report.db_path).unwrap();
        let index = GraphIndex::new(store.load_graph().unwrap());
        let requests = crate::requests::requests_in_store(&index, &store).unwrap();
        let scene = build_parts(&index, &requests).unwrap();
        assert_eq!(scene.grounds.len(), 2);
        assert_eq!(scene.grounds[0].kind, PartKind::WebApp);
        assert_eq!(scene.grounds[1].kind, PartKind::Server);
        assert_eq!(scene.bridges.len(), 2);
        assert!(scene
            .bridges
            .iter()
            .all(|bridge| index.parts()[bridge.to.part].kind == PartKind::Server));
        drop(store);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn full_stack_fastapi_template_builds_web_app_and_server() {
        let root =
            std::env::temp_dir().join(format!("und-fastapi-template-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let files = [
            (
                "frontend/package.json",
                r#"{"name":"frontend","dependencies":{"react":"^19.0.0"}}"#,
            ),
            (
                "frontend/src/client/sdk.gen.ts",
                r#"
export class ItemsService {
    public static readItems(options?: Options) {
        return (options?.client ?? client).get<Res>({
            url: '/api/v1/items/',
            ...options
        });
    }
    public static createItem(options: Options) {
        return (options.client ?? client).post<Res>({
            url: '/api/v1/items/',
            ...options
        });
    }
}
export class LoginService {
    public static loginAccessToken(options: Options) {
        return (options.client ?? client).post<Res>({
            url: '/api/v1/login/access-token',
            ...options
        });
    }
}
"#,
            ),
            (
                "backend/pyproject.toml",
                "[project]\nname = \"app\"\ndependencies = [\"fastapi>=0.110.0\"]\n",
            ),
            (
                "backend/app/api/routes/items.py",
                "from fastapi import APIRouter\n\n\
                 router = APIRouter(prefix=\"/items\", tags=[\"items\"])\n\n\
                 @router.get(\"/\")\ndef read_items():\n    return []\n\n\
                 @router.post(\"/\")\ndef create_item():\n    return {}\n",
            ),
            (
                "backend/app/api/routes/login.py",
                "from fastapi import APIRouter\n\n\
                 router = APIRouter(tags=[\"login\"])\n\n\
                 @router.post(\"/login/access-token\")\ndef login_access_token():\n    return {}\n",
            ),
            (
                "scripts/prepare_release.py",
                "import typer\n\napp = typer.Typer()\n\n\
                 @app.command()\ndef prepare():\n    pass\n\n\
                 @app.command()\ndef current_version():\n    pass\n\n\
                 @app.command()\ndef release_notes():\n    pass\n",
            ),
        ];
        for (rel, content) in files {
            let path = root.join(rel);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, content).unwrap();
        }
        let report = crate::scan(&crate::ScanOptions {
            root: root.clone(),
            db_path: None,
            force: true,
        })
        .unwrap();
        let store = crate::store::Store::open(&report.db_path).unwrap();
        let index = GraphIndex::new(store.load_graph().unwrap());
        let requests = crate::requests::requests_in_store(&index, &store).unwrap();
        let scene = build_parts(&index, &requests).unwrap();
        assert_eq!(scene.grounds.len(), 2);
        assert_eq!(scene.grounds[0].kind, PartKind::WebApp);
        assert_eq!(scene.grounds[1].kind, PartKind::Server);
        assert_eq!(scene.bridges.len(), 3);
        let commands = crate::commands::find_commands(&index, &store).unwrap();
        assert!(commands.commands.is_empty());
        drop(store);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn layout_general_groups_plain_multi_folder_library_with_bridges() {
        let root =
            std::env::temp_dir().join(format!("und-layout-general-folders-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let files = [
            (
                "src/app/main.ts",
                "import { formatTitle } from '../util/format';\n\
                 import { loadStore } from '../data/store';\n\
                 export function main() {\n  const s = loadStore();\n  return formatTitle(s);\n}\n",
            ),
            (
                "src/util/format.ts",
                "export function formatTitle(name: string) {\n  return name.trim().toLowerCase();\n}\n",
            ),
            (
                "src/data/store.ts",
                "export function loadStore() {\n  return 'ready';\n}\n",
            ),
        ];
        for (rel, content) in files {
            let path = root.join(rel);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, content).unwrap();
        }
        let report = crate::scan(&crate::ScanOptions {
            root: root.clone(),
            db_path: None,
            force: true,
        })
        .unwrap();
        let store = crate::store::Store::open(&report.db_path).unwrap();
        let index = GraphIndex::new(store.load_graph().unwrap());
        let scene =
            layout_general(&index).expect("general bespoke layout builds for plain library");
        assert!(
            scene.grounds.len() >= 2 && scene.grounds.len() <= GENERAL_MAX_GROUNDS,
            "expected 2..=5 grounds, got {}",
            scene.grounds.len()
        );
        assert!(
            scene.grounds.iter().all(|g| !g.slabs.is_empty()),
            "every ground holds at least one curated slab"
        );
        assert!(
            !scene.bridges.is_empty(),
            "cross-folder imports produce real inter-ground dependency bridges"
        );
        // Deterministic across repeated calls.
        assert_eq!(scene, layout_general(&index).unwrap());
        drop(store);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn layout_general_handles_single_file_and_empty_graph() {
        let empty = GraphIndex::new(crate::model::Graph::default());
        assert!(layout_general(&empty).is_none());

        let root =
            std::env::temp_dir().join(format!("und-layout-general-single-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(
            root.join("index.ts"),
            "export function greet(who: string) {\n  return `hi ${who}`;\n}\n",
        )
        .unwrap();
        let report = crate::scan(&crate::ScanOptions {
            root: root.clone(),
            db_path: None,
            force: true,
        })
        .unwrap();
        let store = crate::store::Store::open(&report.db_path).unwrap();
        let index = GraphIndex::new(store.load_graph().unwrap());
        let scene =
            layout_general(&index).expect("single-file project still gets bespoke 3D scene");
        assert_eq!(scene.grounds.len(), 1);
        assert_eq!(scene.grounds[0].slabs.len(), 1);
        assert!(!scene.grounds[0].slabs[0].blocks.is_empty());
        drop(store);
        let _ = std::fs::remove_dir_all(&root);
    }
}
