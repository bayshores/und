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

mod assemble;
mod general;
mod notebook;
mod projection;
mod requests;
#[cfg(test)]
pub(crate) mod tests;

use std::collections::{BTreeMap, BTreeSet};

use crate::parts::PartKind;
use crate::requests::CodePlace;
use crate::view::GraphIndex;

pub use general::layout_general;
pub use notebook::layout_notebook;
pub use requests::build_parts;
pub(crate) use requests::sending_facts;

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
    pub(super) fn low(&self) -> [f32; 3] {
        [self.x, self.y, self.z]
    }

    pub(super) fn high(&self) -> [f32; 3] {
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

    pub(super) fn union(&self, other: &Box3) -> Box3 {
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
pub(super) struct Candidate {
    pub(super) file: usize,
    pub(super) role: BlockRole,
    /// Linked requests it sends, answers or leads to.
    pub(super) linked: usize,
    /// All requests it sends or leads to, linked or not.
    pub(super) total: usize,
    /// Its place in its file's source order.
    pub(super) order: usize,
    pub(super) marks: Vec<BlockMark>,
}

/// One ground before it is placed.
#[derive(Debug, Default)]
pub(super) struct Draft {
    /// Node -> candidate.
    pub(super) candidates: BTreeMap<usize, Candidate>,
    /// File -> its row key: 0 for a file that sends or answers, the
    /// number of calls to a sender, 1 for a file that is used, and
    /// `usize::MAX` for a file where the part starts.
    pub(super) rows: BTreeMap<usize, usize>,
    pub(super) starts: BTreeSet<usize>,
    /// The blocks of each file that fit.
    pub(super) kept: BTreeMap<usize, Vec<usize>>,
    /// How many blocks of each file did not fit.
    pub(super) left_out: BTreeMap<usize, usize>,
}

/// A slab before it is placed: its file and its blocks in order.
pub(super) struct SlabDraft {
    pub(super) file: usize,
    pub(super) blocks: Vec<usize>,
}

/// Maximum number of grounds in the general bespoke 3D layout so any repo
/// stays balanced, legible, and airy.
pub(super) const GENERAL_MAX_GROUNDS: usize = 5;
/// Maximum slabs per ground in the general bespoke 3D layout.
pub(super) const GENERAL_MAX_SLABS_PER_GROUND: usize = 8;
/// Maximum blocks per slab in the general bespoke 3D layout.
pub(super) const GENERAL_MAX_BLOCKS_PER_SLAB: usize = 4;
/// Maximum inter-ground dependency bridges in the general bespoke 3D layout.
pub(super) const GENERAL_MAX_BRIDGES: usize = 8;

/// One logical group of files before it becomes a `PartsGround` in
/// `layout_general`.
pub(super) struct GeneralGroup {
    pub(super) part: usize,
    pub(super) kind: PartKind,
    pub(super) name: String,
    pub(super) files: Vec<usize>,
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

pub(super) fn candidate(
    index: &GraphIndex,
    node: usize,
    file: usize,
    role: BlockRole,
) -> Candidate {
    Candidate {
        file,
        role,
        linked: 0,
        total: 0,
        order: source_order(index, node),
        marks: Vec::new(),
    }
}

pub(super) fn mark(
    kind: MarkKind,
    method: &Option<String>,
    path: &str,
    place: &CodePlace,
) -> BlockMark {
    BlockMark {
        kind,
        method: method.clone(),
        path: path.to_string(),
        place: place.clone(),
    }
}
