//! Each feature's way as a line (board B5, "draw it like a subway map"):
//! when the recipe says `ways: lines`, every feature with a stored way
//! runs as a line from block to block in the order of its stops, like
//! the lines of a subway map with the blocks as stations.
//!
//! The line stays exact: a segment between two stops is drawn only where
//! the map has a call between those two functions, in either direction.
//! Where there is none, the line breaks and starts again at the next
//! stop, so a line never shows a link the code does not have.
//!
//! The stops are the walk's (`parts_follow::walks_of`), so a line and a
//! walk through the same feature go through the same blocks.
//!
//! Like `parts_frame.rs`, everything here is worked out without a window,
//! as drawing commands.

use std::collections::HashSet;

use gpui::{point, Bounds, Hsla};
use und_core::explain::Ways;
use und_core::layout_parts::{BlockRef, Box3, GroundSide, PartsScene};
use und_core::model::EdgeKind;
use und_core::view::GraphIndex;

use crate::anim::motion::line_draw;
use crate::canvas::draw::shape::Pt;
use crate::canvas::parts::{FeaturePicture, ModeNow, PartsPicture, WayAt};
use crate::canvas::parts_follow::{StopOn, Way};
use crate::canvas::parts_frame::{mix, DrawOp, FrameView, Measure, PartsColors, Thing};
use crate::canvas::parts_looks::{is_building, is_window};

/// One feature's way as a line.
#[derive(Clone, Debug, PartialEq)]
pub struct WayLine {
    /// The feature's place in `Explained::features`.
    pub feature: usize,
    /// The recipe's lead feature: its line is in the accent color.
    pub lead: bool,
    /// The blocks of its stops, in order. A stop with no block of its own
    /// is left out, and so is a stop on the same block as the one before.
    pub stops: Vec<BlockRef>,
    /// The place of each of `stops` in the feature's walk
    /// (`Way::stops`).
    pub walk_stops: Vec<usize>,
    /// The drawn segments, as places in `stops`: each from one stop to
    /// the next, only where the map has a call between them.
    pub segments: Vec<(usize, usize)>,
}

/// The segments of a way through `nodes`, in order: from each node to the
/// next where `calls` says one of the two calls the other.
pub fn segments(nodes: &[usize], calls: impl Fn(usize, usize) -> bool) -> Vec<(usize, usize)> {
    (1..nodes.len())
        .filter(|&n| calls(nodes[n - 1], nodes[n]) || calls(nodes[n], nodes[n - 1]))
        .map(|n| (n - 1, n))
        .collect()
}

/// The calls of the map, as (caller, called) nodes.
fn calls_of(index: &GraphIndex) -> HashSet<(usize, usize)> {
    index
        .edges()
        .iter()
        .zip(index.edge_ends())
        .filter(|(edge, _)| edge.kind == EdgeKind::Calls)
        .map(|(_, &ends)| ends)
        .collect()
}

/// The line of each feature of `explained` that has a stored way, on
/// `scene`, from its walk in `walks` (`parts_follow::walks_of`, by
/// feature).
pub fn lines_of(
    index: &GraphIndex,
    scene: &PartsScene,
    explained: &und_core::explain::Explained,
    walks: &[Way],
) -> Vec<WayLine> {
    let _ = scene;
    if explained.recipe.ways != Ways::Lines {
        return Vec::new();
    }
    let calls = calls_of(index);
    let lead = explained
        .features
        .iter()
        .position(|feature| feature.key == explained.recipe.lead);
    explained
        .features
        .iter()
        .zip(walks)
        .enumerate()
        // A walk with no stored way goes through the blocks in order;
        // that is no way of the code, so it gets no line.
        .filter(|(_, (feature, _))| !feature.body.way.is_empty())
        .filter_map(|(f, (_, walk))| {
            let mut stops: Vec<(usize, BlockRef, usize)> = Vec::new();
            for (n, stop) in walk.stops.iter().enumerate() {
                let StopOn::Block(at) = stop.on else {
                    continue;
                };
                if stops.last().is_some_and(|&(_, last, _)| last == at) {
                    continue;
                }
                stops.push((stop.node, at, n));
            }
            if stops.is_empty() {
                return None;
            }
            let nodes: Vec<usize> = stops.iter().map(|&(node, _, _)| node).collect();
            Some(WayLine {
                feature: f,
                lead: lead == Some(f),
                segments: segments(&nodes, |a, b| calls.contains(&(a, b))),
                stops: stops.iter().map(|&(_, at, _)| at).collect(),
                walk_stops: stops.iter().map(|&(_, _, n)| n).collect(),
            })
        })
        .collect()
}

// ---------------------------------------------------------------------------
// Where the lines run
// ---------------------------------------------------------------------------

/// A point on the surface the lines run on: on the ground, `(x, z)`; on
/// the building, `(u, y)`, where `u` runs along a floor's two faces the
/// camera sees (`Surface::Building`).
type P2 = (f32, f32);

/// How far apart two lines run side by side, in the scene's units.
const TRACK: f32 = 6.0;
/// How far out from its block a stop's dot sits.
const OUT: f32 = 5.0;
/// How far a line keeps from a block it does not stop at.
const CLEAR: f32 = 3.0;
/// The dot of a stop, in pixels.
const DOT: f32 = 3.2;
/// A line's width, in pixels.
const WIDTH: f32 = 2.0;
/// When the lines start to draw in, and how long one takes, in seconds.
/// Each next one starts a little later, and the last is done before the
/// build ends (`anim::motion::BUILD_END`).
const DRAW_START: f32 = 2.2;
const DRAW_LEN: f32 = 1.2;

/// When line number `rank` of `count` starts to draw in.
fn draw_start(rank: usize, count: usize) -> f32 {
    DRAW_START + rank as f32 * (0.2_f32).min(1.0 / count.max(1) as f32)
}

/// A box on the surface: `(a0, b0, a1, b1)`.
#[derive(Clone, Copy, Debug)]
struct Rect {
    a0: f32,
    b0: f32,
    a1: f32,
    b1: f32,
}

impl Rect {
    fn grown(self, by: f32) -> Rect {
        Rect {
            a0: self.a0 - by,
            b0: self.b0 - by,
            a1: self.a1 + by,
            b1: self.b1 + by,
        }
    }

    fn middle(self) -> P2 {
        ((self.a0 + self.a1) / 2.0, (self.b0 + self.b1) / 2.0)
    }

    fn holds(self, p: P2) -> bool {
        p.0 >= self.a0 && p.0 <= self.a1 && p.1 >= self.b0 && p.1 <= self.b1
    }
}

/// A side of a stop's box, where a line leaves it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Side {
    LowA,
    HighA,
    LowB,
    HighB,
}

impl Side {
    const ALL: [Side; 4] = [Side::LowA, Side::LowB, Side::HighA, Side::HighB];

    /// `true` when a line leaves along `a`.
    fn along_a(self) -> bool {
        matches!(self, Side::LowA | Side::HighA)
    }

    /// The point `off` along this side of `r`, `OUT` outside it.
    fn point(self, r: Rect, off: f32) -> P2 {
        let (ma, mb) = r.middle();
        match self {
            Side::LowA => (r.a0 - OUT, mb + off),
            Side::HighA => (r.a1 + OUT, mb + off),
            Side::LowB => (ma + off, r.b0 - OUT),
            Side::HighB => (ma + off, r.b1 + OUT),
        }
    }

    /// `true` when `c` lies outward of `p` from this side, by `gap`.
    fn outward(self, p: P2, c: P2, gap: f32) -> bool {
        match self {
            Side::LowA => c.0 <= p.0 - gap,
            Side::HighA => c.0 >= p.0 + gap,
            Side::LowB => c.1 <= p.1 - gap,
            Side::HighB => c.1 >= p.1 + gap,
        }
    }
}

/// One straight piece of a route, along `a` or along `b`.
#[derive(Clone, Copy, Debug)]
struct Leg {
    from: P2,
    to: P2,
}

impl Leg {
    fn along_a(&self) -> bool {
        (self.from.1 - self.to.1).abs() < 1e-3
    }

    fn length(&self) -> f32 {
        (self.to.0 - self.from.0).abs() + (self.to.1 - self.from.1).abs()
    }

    /// `true` when it runs through the inside of `r`.
    fn crosses(&self, r: Rect) -> bool {
        let (lo_a, hi_a) = (self.from.0.min(self.to.0), self.from.0.max(self.to.0));
        let (lo_b, hi_b) = (self.from.1.min(self.to.1), self.from.1.max(self.to.1));
        lo_a < r.a1 && hi_a > r.a0 && lo_b < r.b1 && hi_b > r.b0
            || (self.length() < 1e-3 && r.holds(self.from))
    }

    /// How long a stretch of it lies inside `r`.
    fn inside(&self, r: Rect) -> f32 {
        let (lo_a, hi_a) = (self.from.0.min(self.to.0), self.from.0.max(self.to.0));
        let (lo_b, hi_b) = (self.from.1.min(self.to.1), self.from.1.max(self.to.1));
        let a = hi_a.min(r.a1) - lo_a.max(r.a0);
        let b = hi_b.min(r.b1) - lo_b.max(r.b0);
        if a < 0.0 || b < 0.0 {
            return 0.0;
        }
        a.max(b)
    }

    /// `true` when it runs on top of `other`: along the same line, closer
    /// than a track, over some length.
    fn on_top_of(&self, other: &Leg) -> bool {
        if self.along_a() != other.along_a() || self.length() < 1e-3 || other.length() < 1e-3 {
            return false;
        }
        let (k, at) = if self.along_a() { (0, 1) } else { (1, 0) };
        let get = |p: P2, i: usize| if i == 0 { p.0 } else { p.1 };
        if (get(self.from, at) - get(other.from, at)).abs() >= TRACK * 0.8 {
            return false;
        }
        let (a0, a1) = (
            get(self.from, k).min(get(self.to, k)),
            get(self.from, k).max(get(self.to, k)),
        );
        let (b0, b1) = (
            get(other.from, k).min(get(other.to, k)),
            get(other.from, k).max(get(other.to, k)),
        );
        a1.min(b1) - a0.max(b0) > 1.0
    }
}

/// The surface the lines of one picture run on.
enum Surface {
    /// The ground of strips and islands, at `y`.
    Ground { y: f32 },
    /// The building's floors: on each, `u` runs along its face at the
    /// smallest `z` up to the corner, then along its face at the smallest
    /// `x`. `u` is `z` on that face, and `floor.z - (x - floor.x)` on the
    /// other.
    Building { floors: Vec<(usize, Box3)> },
}

impl Surface {
    /// The point of the scene at `p`, on floor or ground `g`.
    fn at(&self, p: P2, g: usize, scene: &PartsScene) -> (f32, f32, f32) {
        match self {
            Surface::Ground { y } => (p.0, *y, p.1),
            Surface::Building { .. } => {
                let floor = scene.grounds[g].area;
                if p.0 >= floor.z {
                    (floor.x - 0.5, p.1, p.0)
                } else {
                    (floor.x + (floor.z - p.0), p.1, floor.z - 0.5)
                }
            }
        }
    }

    /// The box a block takes on the surface.
    fn rect_of(&self, a: &Box3, g: usize, scene: &PartsScene) -> Rect {
        match self {
            Surface::Ground { .. } => Rect {
                a0: a.x,
                b0: a.z,
                a1: a.x + a.width,
                b1: a.z + a.depth,
            },
            Surface::Building { .. } => {
                let floor = scene.grounds[g].area;
                let (u0, u1) = if a.width <= a.depth {
                    // A window on the face at the smallest `x`.
                    (a.z, a.z + a.depth)
                } else {
                    (
                        floor.z - (a.x + a.width - floor.x),
                        floor.z - (a.x - floor.x),
                    )
                };
                Rect {
                    a0: u0,
                    b0: a.y,
                    a1: u1,
                    b1: a.y + a.height,
                }
            }
        }
    }

    /// The floor or ground under `p`, if any. On the building, a point on
    /// a floor's face; on the ground, the ground whose top holds it.
    fn host(&self, p: P2, scene: &PartsScene) -> Option<usize> {
        match self {
            Surface::Ground { .. } => scene.grounds.iter().position(|ground| {
                let a = ground.area;
                p.0 >= a.x && p.0 <= a.x + a.width && p.1 >= a.z && p.1 <= a.z + a.depth
            }),
            Surface::Building { floors } => floors
                .iter()
                .find(|(_, a)| {
                    p.1 >= a.y
                        && p.1 <= a.y + a.height
                        && p.0 >= a.z - a.width
                        && p.0 <= a.z + a.depth
                })
                .map(|&(g, _)| g),
        }
    }

    /// `true` when `leg` can run there. On the building a line stays on
    /// the faces: along `u` inside one floor, and from floor to floor only
    /// on the face at the smallest `x`, where every floor it passes has
    /// that face.
    fn allows(&self, leg: &Leg) -> bool {
        let Surface::Building { floors } = self else {
            return true;
        };
        let inside = |p: P2| {
            floors.iter().any(|(_, a)| {
                p.1 >= a.y + 2.0
                    && p.1 <= a.y + a.height - 2.0
                    && p.0 >= a.z - a.width + 2.0
                    && p.0 <= a.z + a.depth - 2.0
            })
        };
        if leg.along_a() {
            let y = leg.from.1;
            return floors.iter().any(|(_, a)| {
                y >= a.y + 2.0
                    && y <= a.y + a.height - 2.0
                    && leg.from.0.min(leg.to.0) >= a.z - a.width + 2.0
                    && leg.from.0.max(leg.to.0) <= a.z + a.depth - 2.0
            });
        }
        let u = leg.from.0;
        let (lo, hi) = (leg.from.1.min(leg.to.1), leg.from.1.max(leg.to.1));
        inside(leg.from)
            && inside(leg.to)
            && floors
                .iter()
                .filter(|(_, a)| a.y < hi && a.y + a.height > lo)
                .all(|(_, a)| {
                    let one = lo >= a.y && hi <= a.y + a.height;
                    (one && u >= a.z - a.width + 2.0 || u >= a.z + 2.0) && u <= a.z + a.depth - 2.0
                })
    }

    /// `true` when a line may leave a box by `side`: on the ground, not
    /// by the far sides, which are behind the block, where its dot would
    /// hide.
    fn side_shows(&self, side: Side) -> bool {
        !matches!(
            (self, side),
            (Surface::Ground { .. }, Side::HighA | Side::HighB)
        )
    }
}

/// One routed segment: its legs, and the two dots it ends at.
#[derive(Clone, Debug)]
struct Routed {
    legs: Vec<Leg>,
}

/// Where a line meets a block: the side and the point.
type End = (Side, P2);

/// What the routes of one picture are worked out from.
struct Router<'a> {
    surface: &'a Surface,
    scene: &'a PartsScene,
    view: &'a FrameView,
    /// Every block, with its ground and its box on the surface.
    blocks: Vec<(BlockRef, Rect)>,
    /// The ground behind each block, which it hides from the camera.
    behind: Vec<Rect>,
    /// The bridges, which a line may pass under but not run along.
    bridges: Vec<Rect>,
    cand_a: Vec<f32>,
    cand_b: Vec<f32>,
    /// The words on the screen, which no line may cross.
    words: Vec<Bounds<f32>>,
    /// The pills of the requests' tags, drawn over the lines.
    pills: Vec<Bounds<f32>>,
    /// The names on the blocks, which a dot keeps off as well.
    names: Vec<Bounds<f32>>,
    /// The legs and dots placed so far, by line.
    placed: Vec<(usize, Leg)>,
    dots: Vec<(usize, P2)>,
}

impl Router<'_> {
    fn rect(&self, at: BlockRef) -> Rect {
        self.blocks
            .iter()
            .find(|(b, _)| *b == at)
            .map(|&(_, r)| r)
            .expect("a block of the scene")
    }

    fn screen(&self, p: P2, g: usize) -> Pt {
        let (x, y, z) = self.surface.at(p, g, self.scene);
        self.view.at(x, y, z)
    }

    /// Whether a leg crosses words on the screen, and whether it passes
    /// under the pill of a request's tag.
    fn over_words(&self, leg: &Leg, g: usize) -> (bool, bool) {
        let (p, q) = (self.screen(leg.from, g), self.screen(leg.to, g));
        let meets = |w: &Bounds<f32>| {
            let w = Bounds {
                origin: point(w.origin.x - 3.0, w.origin.y - 3.0),
                size: gpui::size(w.size.width + 6.0, w.size.height + 6.0),
            };
            segment_meets(p, q, w)
        };
        (self.words.iter().any(meets), self.pills.iter().any(meets))
    }

    /// The cost of `legs` from stop `a` to stop `b` of line `line`, or
    /// `None` when they cannot run there. `strict` keeps the words and the
    /// other lines clear.
    fn cost(
        &self,
        legs: &[Leg],
        ends: (BlockRef, BlockRef),
        line: usize,
        strict: bool,
    ) -> Option<f32> {
        let mut cost = 0.0;
        for leg in legs {
            if !self.surface.allows(leg) {
                return None;
            }
            for (&(at, r), &behind) in self.blocks.iter().zip(&self.behind) {
                let ours = at == ends.0 || at == ends.1;
                if leg.crosses(if ours { r } else { r.grown(CLEAR) }) {
                    return None;
                }
                // Behind a block the line hides: a short pass under it
                // costs a little, a long run there a lot. Behind one of
                // its own stops it would hide where it arrives.
                cost += leg.inside(behind) * 4.0;
            }
            for r in &self.bridges {
                let along_a = r.a1 - r.a0 > r.b1 - r.b0;
                // A bridge stands above the ground: a line just behind it
                // hides, so it keeps further off.
                if leg.along_a() == along_a && leg.crosses(r.grown(CLEAR + 9.0)) {
                    return None;
                }
            }
            // Strict, these rule a route out; else they cost a lot.
            let on_top = self
                .placed
                .iter()
                .any(|(other, placed)| *other != line && leg.on_top_of(placed));
            let (over, under) = self.over_words(leg, ends.0.ground);
            if strict && (on_top || over) {
                return None;
            }
            // Under a tag's pill the line hides: better not, but it may.
            cost += if on_top { 600.0 } else { 0.0 }
                + if over { 1000.0 } else { 0.0 }
                + if under { 150.0 } else { 0.0 };
            cost += leg.length();
            let middle = ((leg.from.0 + leg.to.0) / 2.0, (leg.from.1 + leg.to.1) / 2.0);
            match self.surface.host(middle, self.scene) {
                None => cost += leg.length() * 1.5,
                // Across another feature's ground, where it is not one
                // of its blocks' way.
                Some(g) if self.scene.grounds[g].feature.is_some_and(|f| f != line) => {
                    cost += leg.length() * 0.6
                }
                _ => {}
            }
        }
        Some(cost + 25.0 * legs.len().saturating_sub(1) as f32)
    }

    /// The ends a segment may leave stop `at` from, with what each costs.
    /// `kept`: the dot the line already has on this stop, which it may
    /// reuse for free.
    fn ends(&self, at: BlockRef, line: usize, kept: Option<(Side, P2)>) -> Vec<(Side, P2, f32)> {
        let r = self.rect(at);
        let mut ends = Vec::new();
        if let Some((side, p)) = kept {
            ends.push((side, p, 0.0));
        }
        let half = |side: Side| {
            if side.along_a() {
                (r.b1 - r.b0) / 2.0
            } else {
                (r.a1 - r.a0) / 2.0
            }
        };
        for side in Side::ALL
            .into_iter()
            .filter(|&side| self.surface.side_shows(side))
        {
            for k in [0.0, -1.0, 1.0, -2.0, 2.0] {
                let off = k * TRACK;
                if off.abs() > half(side) - 2.0 && k != 0.0 {
                    continue;
                }
                let p = side.point(r, off);
                let dot = self.screen(p, at.ground);
                let near = |w: &Bounds<f32>| {
                    dot.x > w.origin.x - DOT - 2.0
                        && dot.x < w.origin.x + w.size.width + DOT + 2.0
                        && dot.y > w.origin.y - DOT - 2.0
                        && dot.y < w.origin.y + w.size.height + DOT + 2.0
                };
                if self.words.iter().chain(&self.names).any(near) {
                    continue;
                }
                let taken = self.dots.iter().any(|&(other, d)| {
                    (other != line || kept.is_none()) && (d.0 - p.0).hypot(d.1 - p.1) < TRACK * 0.9
                });
                if taken {
                    continue;
                }
                ends.push((side, p, off.abs() * 0.5 + 5.0));
            }
        }
        ends
    }

    /// The legs from `p` (leaving by `s`) to `q` (arriving by `t`).
    fn shapes(&self, (s, p): (Side, P2), (t, q): (Side, P2)) -> Vec<Vec<Leg>> {
        let leg = |from: P2, to: P2| Leg { from, to };
        let mut shapes = Vec::new();
        match (s.along_a(), t.along_a()) {
            (true, true) => {
                if (p.1 - q.1).abs() < 1e-3 && s.outward(p, q, 1.0) && t.outward(q, p, 1.0) {
                    shapes.push(vec![leg(p, q)]);
                }
                for &c in &self.cand_a {
                    let (m, n) = ((c, p.1), (c, q.1));
                    if s.outward(p, m, 2.0) && t.outward(q, n, 2.0) {
                        shapes.push(vec![leg(p, m), leg(m, n), leg(n, q)]);
                    }
                }
            }
            (false, false) => {
                if (p.0 - q.0).abs() < 1e-3 && s.outward(p, q, 1.0) && t.outward(q, p, 1.0) {
                    shapes.push(vec![leg(p, q)]);
                }
                for &c in &self.cand_b {
                    let (m, n) = ((p.0, c), (q.0, c));
                    if s.outward(p, m, 2.0) && t.outward(q, n, 2.0) {
                        shapes.push(vec![leg(p, m), leg(m, n), leg(n, q)]);
                    }
                }
            }
            (true, false) => {
                let m = (q.0, p.1);
                if s.outward(p, m, 2.0) && t.outward(q, m, 2.0) {
                    shapes.push(vec![leg(p, m), leg(m, q)]);
                }
            }
            (false, true) => {
                let m = (p.0, q.1);
                if s.outward(p, m, 2.0) && t.outward(q, m, 2.0) {
                    shapes.push(vec![leg(p, m), leg(m, q)]);
                }
            }
        }
        shapes
    }

    /// Routes of four pieces from `p` (leaving by `s`) to `q` (arriving by
    /// `t`), for a side along `a` and one along `b`: out, across, along,
    /// in. Only the turns near the two ends are tried.
    fn four_pieces(&self, (s, p): (Side, P2), (t, q): (Side, P2)) -> Vec<Vec<Leg>> {
        let leg = |from: P2, to: P2| Leg { from, to };
        let near = |all: &[f32], x: f32, y: f32| -> Vec<f32> {
            let mut some: Vec<f32> = all.to_vec();
            some.sort_by(|a, b| {
                (a - x)
                    .abs()
                    .min((a - y).abs())
                    .total_cmp(&(b - x).abs().min((b - y).abs()))
            });
            some.truncate(40);
            some
        };
        let mut shapes = Vec::new();
        match (s.along_a(), t.along_a()) {
            (true, false) => {
                for c1 in near(&self.cand_a, p.0, q.0) {
                    for c2 in near(&self.cand_b, p.1, q.1) {
                        let (m, n, o) = ((c1, p.1), (c1, c2), (q.0, c2));
                        if s.outward(p, m, 2.0) && t.outward(q, o, 2.0) {
                            shapes.push(vec![leg(p, m), leg(m, n), leg(n, o), leg(o, q)]);
                        }
                    }
                }
            }
            (false, true) => {
                for c1 in near(&self.cand_b, p.1, q.1) {
                    for c2 in near(&self.cand_a, p.0, q.0) {
                        let (m, n, o) = ((p.0, c1), (c2, c1), (c2, q.1));
                        if s.outward(p, m, 2.0) && t.outward(q, o, 2.0) {
                            shapes.push(vec![leg(p, m), leg(m, n), leg(n, o), leg(o, q)]);
                        }
                    }
                }
            }
            _ => {}
        }
        shapes
    }

    /// The best route of the segment from stop `a` to stop `b` of line
    /// `line`, with the side and point it leaves `a` from and arrives at
    /// `b` by.
    fn route(
        &self,
        a: BlockRef,
        b: BlockRef,
        line: usize,
        kept: (Option<End>, Option<End>),
    ) -> Option<(Routed, End, End)> {
        let from = self.ends(a, line, kept.0);
        let to = self.ends(b, line, kept.1);
        // Up to three pieces, keeping clear; then four; then anyhow.
        for (strict, more) in [(true, false), (true, true), (false, false)] {
            let mut best: Option<(f32, Routed, End, End)> = None;
            for &(s, p, cs) in &from {
                for &(t, q, ct) in &to {
                    let mut shapes = if more {
                        self.four_pieces((s, p), (t, q))
                    } else {
                        self.shapes((s, p), (t, q))
                    };
                    if !strict {
                        shapes.extend(self.four_pieces((s, p), (t, q)));
                    }
                    for legs in shapes {
                        let Some(cost) = self.cost(&legs, (a, b), line, strict) else {
                            continue;
                        };
                        let cost = cost + cs + ct;
                        if best.as_ref().is_none_or(|(c, ..)| cost < *c) {
                            best = Some((cost, Routed { legs }, (s, p), (t, q)));
                        }
                    }
                }
            }
            if let Some((_, routed, start, end)) = best {
                return Some((routed, start, end));
            }
        }
        None
    }
}

/// `true` when the screen segment `p`–`q` meets the box `w`.
fn segment_meets(p: Pt, q: Pt, w: Bounds<f32>) -> bool {
    let (x0, y0) = (w.origin.x, w.origin.y);
    let (x1, y1) = (x0 + w.size.width, y0 + w.size.height);
    let (dx, dy) = (q.x - p.x, q.y - p.y);
    let mut lo = 0.0_f32;
    let mut hi = 1.0_f32;
    for (step, near, far) in [(dx, p.x - x0, x1 - p.x), (dy, p.y - y0, y1 - p.y)] {
        if step.abs() < 1e-6 {
            if near < 0.0 || far < 0.0 {
                return false;
            }
            continue;
        }
        let (t0, t1) = (-near / step, far / step);
        lo = lo.max(t0.min(t1));
        hi = hi.min(t0.max(t1));
        if lo > hi {
            return false;
        }
    }
    true
}

/// A line placed on the picture: its routed segments, each with the stops
/// it joins, and its dots.
struct Placed {
    line: usize,
    segments: Vec<((usize, usize), Routed)>,
    dots: Vec<(usize, P2)>,
}

/// The candidate places of a turn, along one axis: beside every box's
/// edge, a track or more out.
fn candidates(edges: impl Iterator<Item = (f32, f32)>) -> Vec<f32> {
    let mut all = Vec::new();
    for (lo, hi) in edges {
        for k in 1..=3 {
            let out = CLEAR + 4.0 + TRACK * (k - 1) as f32;
            all.push(lo - out);
            all.push(hi + out);
        }
    }
    all.sort_by(f32::total_cmp);
    all.dedup_by(|a, b| (*a - *b).abs() < 0.5);
    all
}

/// Every line of `lines` routed on `scene`.
fn place(
    scene: &PartsScene,
    view: &FrameView,
    lines: &[WayLine],
    (words, pills, names): Words,
) -> (Surface, Vec<Placed>) {
    let surface = if is_building(scene) {
        Surface::Building {
            floors: scene
                .grounds
                .iter()
                .enumerate()
                .filter(|(_, ground)| ground.feature.is_some())
                .map(|(g, ground)| (g, ground.area))
                .collect(),
        }
    } else {
        let ground = scene
            .grounds
            .first()
            .map_or(0.0, |g| g.area.y + g.area.height);
        Surface::Ground { y: ground }
    };
    let mut blocks = Vec::new();
    let mut behind = Vec::new();
    for (g, ground) in scene.grounds.iter().enumerate() {
        for (s, slab) in ground.slabs.iter().enumerate() {
            for (b, block) in slab.blocks.iter().enumerate() {
                let at = BlockRef {
                    ground: g,
                    slab: s,
                    block: b,
                };
                if matches!(surface, Surface::Building { .. }) && !is_window(&block.area) {
                    continue;
                }
                blocks.push((at, surface.rect_of(&block.area, g, scene)));
                let r = surface.rect_of(&block.area, g, scene);
                behind.push(match surface {
                    // The camera looks from the low `x` and `z` sides: a
                    // block hides about its height of ground behind it.
                    Surface::Ground { .. } => Rect {
                        a1: r.a1 + block.area.height * 0.9,
                        b1: r.b1 + block.area.height * 0.9,
                        ..r
                    },
                    Surface::Building { .. } => Rect {
                        a1: r.a0,
                        b1: r.b0,
                        ..r
                    },
                });
            }
        }
    }
    // Beside every block, and just inside every ground or floor's edges.
    let grounds: Vec<Rect> = match &surface {
        Surface::Ground { .. } => scene
            .grounds
            .iter()
            .enumerate()
            .map(|(g, ground)| surface.rect_of(&ground.area, g, scene))
            .collect(),
        Surface::Building { floors } => floors
            .iter()
            .map(|&(_, a)| Rect {
                a0: a.z - a.width,
                b0: a.y,
                a1: a.z + a.depth,
                b1: a.y + a.height,
            })
            .collect(),
    };
    let inside = |lo: f32, hi: f32| {
        (
            hi + CLEAR + 4.0 + TRACK * 2.0,
            lo - CLEAR - 4.0 - TRACK * 2.0,
        )
    };
    let cand_a = candidates(
        blocks
            .iter()
            .map(|(_, r)| (r.a0, r.a1))
            .chain(grounds.iter().map(|r| inside(r.a0, r.a1))),
    );
    let cand_b = candidates(
        blocks
            .iter()
            .map(|(_, r)| (r.b0, r.b1))
            .chain(grounds.iter().map(|r| inside(r.b0, r.b1))),
    );
    let bridges = match surface {
        Surface::Ground { .. } => scene
            .bridges
            .iter()
            .map(|bridge| surface.rect_of(&bridge.area, 0, scene))
            .collect(),
        Surface::Building { .. } => Vec::new(),
    };
    let mut router = Router {
        surface: &surface,
        scene,
        view,
        blocks,
        behind,
        bridges,
        cand_a,
        cand_b,
        words,
        pills,
        names,
        placed: Vec::new(),
        dots: Vec::new(),
    };
    // The lead line first: it gets the shortest ways.
    let mut order: Vec<usize> = (0..lines.len()).collect();
    order.sort_by_key(|&n| !lines[n].lead);
    let mut placed = Vec::new();
    for n in order {
        let line = &lines[n];
        let mut dots: Vec<(usize, Side, P2)> = Vec::new();
        let mut segments = Vec::new();
        for &(i, j) in &line.segments {
            let kept = |dots: &[(usize, Side, P2)], stop: usize| {
                dots.iter()
                    .find(|(s, ..)| *s == stop)
                    .map(|&(_, side, p)| (side, p))
            };
            let Some((routed, start, end)) = router.route(
                line.stops[i],
                line.stops[j],
                line.feature,
                (kept(&dots, i), kept(&dots, j)),
            ) else {
                continue;
            };
            for (stop, (side, p)) in [(i, start), (j, end)] {
                if kept(&dots, stop).is_none_or(|(_, q)| q != p) {
                    dots.push((stop, side, p));
                    router.dots.push((line.feature, p));
                }
            }
            for leg in &routed.legs {
                router.placed.push((line.feature, *leg));
            }
            segments.push(((i, j), routed));
        }
        // A stop no segment reaches still gets its dot.
        for (stop, &at) in line.stops.iter().enumerate() {
            if dots.iter().any(|(s, ..)| *s == stop) {
                continue;
            }
            let ends = router.ends(at, line.feature, None);
            let best = ends
                .iter()
                .min_by(|x, y| x.2.total_cmp(&y.2))
                .copied()
                .or_else(|| Some((Side::LowA, Side::LowA.point(router.rect(at), 0.0), 0.0)));
            if let Some((side, p, _)) = best {
                dots.push((stop, side, p));
                router.dots.push((line.feature, p));
            }
        }
        placed.push(Placed {
            line: n,
            segments,
            dots: dots.into_iter().map(|(stop, _, p)| (stop, p)).collect(),
        });
    }
    (surface, placed)
}

// ---------------------------------------------------------------------------
// Drawing
// ---------------------------------------------------------------------------

/// What the lines of one frame are drawn from.
pub struct LinesInput<'a> {
    pub scene: &'a PartsScene,
    pub view: &'a FrameView,
    pub lines: &'a [WayLine],
    pub colors: &'a PartsColors,
    pub t: f32,
    pub reduce_motion: bool,
    /// The feature being walked, by its place in `Explained::features`.
    pub walked: Option<usize>,
}

/// The color of a line: the lead's in the accent color, the others in the
/// color of the part their first stop stands in, quieter.
fn line_color(line: &WayLine, scene: &PartsScene, colors: &PartsColors) -> Hsla {
    if line.lead {
        return colors.accent;
    }
    let side = line.stops.first().map_or(GroundSide::Sends, |&at| {
        scene.grounds[at.ground].slabs[at.slab].side
    });
    mix(colors.part_color(side), colors.canvas, 0.2)
}

/// The words on the screen that the lines keep clear of: the words no
/// line may cross, the pills of the requests' tags, and the names on the
/// blocks.
type Words = (Vec<Bounds<f32>>, Vec<Bounds<f32>>, Vec<Bounds<f32>>);

/// The words of a frame on the screen (`Words`). No line may cross any
/// but the names on the blocks, which the blocks cover the lines under,
/// and the requests' tags, whose pills cover them.
fn words_of(ops: &[DrawOp], measure: &dyn Measure) -> Words {
    let names = ops
        .iter()
        .filter_map(|op| match op {
            DrawOp::Text {
                text,
                at,
                size,
                line_height,
                weight,
                mono,
                what: Thing::BlockName(_) | Thing::FileName(_),
                ..
            } => Some(Bounds {
                origin: *at,
                size: gpui::size(measure.width(text, *size, *weight, *mono), *line_height),
            }),
            _ => None,
        })
        .collect();
    let pills = ops
        .iter()
        .filter_map(|op| match op {
            DrawOp::Rect {
                bounds,
                what: Thing::Tag(_),
                ..
            } => Some(*bounds),
            _ => None,
        })
        .collect();
    let words = ops
        .iter()
        .filter_map(|op| match op {
            DrawOp::Text {
                text,
                at,
                size,
                line_height,
                weight,
                mono,
                what,
                ..
            } if !matches!(
                what,
                Thing::BlockName(_) | Thing::FileName(_) | Thing::Tag(_)
            ) =>
            {
                Some(Bounds {
                    origin: *at,
                    size: gpui::size(measure.width(text, *size, *weight, *mono), *line_height),
                })
            }
            _ => None,
        })
        .collect();
    (words, pills, names)
}

/// Adds the lines to the drawing commands `ops` of a frame of `input`'s
/// scene: each piece right after the ground or floor it lies on, so the
/// blocks standing there cover it. While a feature is walked, the calls
/// the walk draws (`Thing::Call`) that its line already shows are taken
/// out.
pub fn add_lines(ops: &mut Vec<DrawOp>, input: &LinesInput, measure: &dyn Measure) {
    if input.lines.is_empty() {
        return;
    }
    let LinesInput {
        scene,
        view,
        lines,
        colors,
        t,
        reduce_motion: rm,
        walked,
    } = *input;
    let (surface, placed) = place(scene, view, lines, words_of(ops, measure));
    // What each ground or floor gets drawn after it.
    let mut after: Vec<Vec<DrawOp>> = vec![Vec::new(); scene.grounds.len()];
    for (rank, one) in placed.iter().enumerate() {
        let line = &lines[one.line];
        let lit = walked == Some(line.feature);
        let dim = walked.is_some() && !lit;
        let mut color = line_color(line, scene, colors);
        if lit {
            color = mix(color, colors.white, 0.25);
        }
        let color = color.opacity(if dim { 0.25 } else { 1.0 });
        let width = if lit { WIDTH + 0.8 } else { WIDTH };
        let what = Thing::WayLine(line.feature);
        // The legs on the screen, in order, with their floor or ground.
        let mut pieces: Vec<(Pt, Pt, usize)> = Vec::new();
        let mut reach: Vec<(usize, f32)> = Vec::new();
        let mut total = 0.0;
        for ((i, j), routed) in &one.segments {
            let (ga, gb) = (line.stops[*i].ground, line.stops[*j].ground);
            if reach.iter().all(|(s, _)| s != i) {
                reach.push((*i, total));
            }
            for leg in &routed.legs {
                for (from, to) in split(&surface, scene, leg) {
                    let middle = ((from.0 + to.0) / 2.0, (from.1 + to.1) / 2.0);
                    let g = route_host(&surface, scene, middle, ga, gb);
                    let (p, q) = (
                        point3(&surface, scene, from, g, view),
                        point3(&surface, scene, to, g, view),
                    );
                    total += (q.x - p.x).hypot(q.y - p.y);
                    pieces.push((p, q, g));
                }
            }
            reach.push((*j, total));
        }
        let share = if lit || rm {
            1.0
        } else {
            line_draw(t, draw_start(rank, placed.len()), DRAW_LEN, rm)
        };
        let mut left = total * share;
        for (p, q, g) in pieces {
            if left <= 0.0 {
                break;
            }
            let length = (q.x - p.x).hypot(q.y - p.y);
            let k = (left / length.max(1e-3)).min(1.0);
            after[g].push(DrawOp::Line {
                from: p,
                to: point(p.x + (q.x - p.x) * k, p.y + (q.y - p.y) * k),
                width,
                color,
                what,
            });
            left -= length;
        }
        let drawn = total * share;
        for &(stop, d) in &one.dots {
            let at = reach
                .iter()
                .filter(|(s, _)| *s == stop)
                .map(|&(_, at)| at)
                .fold(f32::MAX, f32::min);
            // No dot before its line begins; a stop no segment reaches
            // shows with the line's start.
            let shows = share > 0.0 && (at == f32::MAX || drawn >= at - 0.5);
            if !shows {
                continue;
            }
            let g = line.stops[stop].ground;
            let center = point3(&surface, scene, d, g, view);
            after[g].push(DrawOp::Ellipse {
                center,
                rx: DOT + 1.2,
                ry: DOT + 1.2,
                color: colors.canvas.opacity(if dim { 0.25 } else { 1.0 }),
                what,
            });
            after[g].push(DrawOp::Ellipse {
                center,
                rx: DOT,
                ry: DOT,
                color,
                what,
            });
        }
    }
    // The walk's own calls, where the walked line already runs.
    if let Some(line) = walked.and_then(|f| lines.iter().find(|line| line.feature == f)) {
        let shown: HashSet<usize> = line
            .segments
            .iter()
            .filter(|(i, j)| line.walk_stops[*j] == line.walk_stops[*i] + 1)
            .map(|&(_, j)| line.walk_stops[j])
            .collect();
        ops.retain(|op| !matches!(thing(op), Thing::Call(n) if shown.contains(&n)));
    }
    // Into the frame, from the last ground back, so the places found stay
    // right.
    let mut places: Vec<(usize, usize)> = after
        .iter()
        .enumerate()
        .filter(|(_, more)| !more.is_empty())
        .filter_map(|(g, _)| Some((end_of_ground(ops, g)?, g)))
        .collect();
    places.sort_by_key(|place| std::cmp::Reverse(place.0));
    for (at, g) in places {
        let more = std::mem::take(&mut after[g]);
        ops.splice(at..at, more);
    }
}

/// The screen point of `p` on floor or ground `g`.
fn point3(surface: &Surface, scene: &PartsScene, p: P2, g: usize, view: &FrameView) -> Pt {
    let (x, y, z) = surface.at(p, g, scene);
    view.at(x, y, z)
}

/// The floor or ground a piece with its middle at `p` lies on, between
/// stops on `ga` and `gb`.
fn route_host(surface: &Surface, scene: &PartsScene, p: P2, ga: usize, gb: usize) -> usize {
    surface.host(p, scene).unwrap_or(ga.max(gb))
}

/// `leg` cut where it passes from one ground or floor to another, and on
/// the building where it turns round a floor's corner.
fn split(surface: &Surface, scene: &PartsScene, leg: &Leg) -> Vec<(P2, P2)> {
    let along_a = leg.along_a();
    let (from, to) = if along_a {
        (leg.from.0, leg.to.0)
    } else {
        (leg.from.1, leg.to.1)
    };
    let mut cuts = vec![0.0, 1.0];
    let mut cut_at = |value: f32| {
        if (to - from).abs() > 1e-3 {
            let k = (value - from) / (to - from);
            if k > 0.0 && k < 1.0 {
                cuts.push(k);
            }
        }
    };
    match surface {
        Surface::Ground { .. } => {
            for ground in &scene.grounds {
                let a = ground.area;
                if along_a {
                    cut_at(a.x);
                    cut_at(a.x + a.width);
                } else {
                    cut_at(a.z);
                    cut_at(a.z + a.depth);
                }
            }
        }
        Surface::Building { floors } => {
            for (_, a) in floors {
                if along_a {
                    cut_at(a.z);
                } else {
                    cut_at(a.y);
                    cut_at(a.y + a.height);
                }
            }
        }
    }
    cuts.sort_by(f32::total_cmp);
    cuts.dedup_by(|a, b| (*a - *b).abs() < 1e-4);
    let at = |k: f32| {
        (
            leg.from.0 + (leg.to.0 - leg.from.0) * k,
            leg.from.1 + (leg.to.1 - leg.from.1) * k,
        )
    };
    cuts.windows(2).map(|w| (at(w[0]), at(w[1]))).collect()
}

/// What a drawing command draws.
fn thing(op: &DrawOp) -> Thing {
    match op {
        DrawOp::Polygon { what, .. }
        | DrawOp::Line { what, .. }
        | DrawOp::Ring { what, .. }
        | DrawOp::Ellipse { what, .. }
        | DrawOp::Rect { what, .. }
        | DrawOp::Text { what, .. }
        | DrawOp::Key { what, .. } => *what,
    }
}

/// The place in `ops` right after ground `g` and what is drawn on it
/// before its slabs: its rim and the walk's calls.
fn end_of_ground(ops: &[DrawOp], g: usize) -> Option<usize> {
    let last = ops.iter().rposition(|op| thing(op) == Thing::Ground(g))?;
    let mut at = last + 1;
    while at < ops.len() && matches!(thing(&ops[at]), Thing::Call(_) | Thing::Rim(_)) {
        at += 1;
    }
    Some(at)
}

/// The lines of the picture in `picture` as `mode` shows it, added to a
/// frame's `ops`: only on the picture by feature, when its recipe says
/// `ways: lines`, and not while places are found.
#[allow(clippy::too_many_arguments)]
pub fn add_to_frame(
    ops: &mut Vec<DrawOp>,
    picture: &PartsPicture,
    mode: &ModeNow,
    view: Option<&FrameView>,
    colors: &PartsColors,
    t: f32,
    reduce_motion: bool,
    measure: &dyn Measure,
) {
    let Some(view) = view else {
        return;
    };
    let Some(features) = picture
        .features
        .as_ref()
        .filter(|_| mode.by_feature == Some(true) && mode.found.is_none())
    else {
        return;
    };
    let walked = match mode.follow {
        Some((WayAt::Feature(f), ..)) => Some(f),
        Some((WayAt::Request(_), ..)) => return,
        None => None,
    };
    add_lines(
        ops,
        &lines_input(features, view, colors, t, reduce_motion, walked),
        measure,
    );
}

/// The input of `add_lines` for a picture by feature.
pub fn lines_input<'a>(
    features: &'a FeaturePicture,
    view: &'a FrameView,
    colors: &'a PartsColors,
    t: f32,
    reduce_motion: bool,
    walked: Option<usize>,
) -> LinesInput<'a> {
    LinesInput {
        scene: &features.scene,
        view,
        lines: &features.lines,
        colors,
        t,
        reduce_motion,
        walked,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_way_breaks_where_the_map_has_no_call() {
        // Stops 1, 2, 3: 1 calls 2, nothing links 2 and 3.
        let calls = |a: usize, b: usize| (a, b) == (1, 2);
        assert_eq!(segments(&[1, 2, 3], calls), [(0, 1)]);
        // A call back counts as well.
        let back = |a: usize, b: usize| (a, b) == (3, 2);
        assert_eq!(segments(&[1, 2, 3], back), [(1, 2)]);
        assert!(segments(&[1], calls).is_empty());
    }

    use crate::anim::motion::BUILD_END;
    use crate::canvas::parts_features::{ExplainedMode, Progress};
    use crate::canvas::parts_follow::Following;
    use crate::canvas::parts_frame::{build_frame, Frame, FrameInput, PartsMode, FIRST_CAMERA};
    use crate::canvas::parts_svg::{fonts_folder, FontMeasure};
    use crate::theme::ThemeTokens;

    const LOOKS: [&str; 3] = ["strips", "islands", "building"];
    const SIZES: [(f32, f32); 3] = [(1100.0, 720.0), (1424.0, 838.0), (1920.0, 1080.0)];
    const ALL_WAYS: [&str; 3] = [
        "uploading-a-video",
        "looking-at-past-scans",
        "keeping-scans-on-the-server",
    ];

    fn measure() -> &'static FontMeasure {
        static MEASURE: std::sync::OnceLock<FontMeasure> = std::sync::OnceLock::new();
        MEASURE.get_or_init(|| FontMeasure::new(&fonts_folder()))
    }

    fn colors() -> PartsColors {
        PartsColors::of(&ThemeTokens::static_noir())
    }

    /// The web app sample in `look` with every way stored, made once.
    fn picture(look: &'static str) -> &'static FeaturePicture {
        static MADE: std::sync::OnceLock<
            std::sync::Mutex<Vec<(&'static str, &'static FeaturePicture)>>,
        > = std::sync::OnceLock::new();
        let lock = MADE.get_or_init(Default::default);
        let mut made = lock.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((_, picture)) = made.iter().find(|(name, _)| *name == look) {
            return picture;
        }
        let picture: &'static FeaturePicture =
            Box::leak(Box::new(sample::subway(look, "lines", &ALL_WAYS)));
        made.push((look, picture));
        picture
    }

    /// A frame of `picture` with its lines, at `t`; `walked`: the feature
    /// walked and its stop, as the app shows it beside the reading panel.
    fn frame(
        picture: &FeaturePicture,
        size: (f32, f32),
        t: f32,
        reduce_motion: bool,
        walked: Option<(usize, usize)>,
    ) -> Frame {
        let colors = colors();
        let following = walked.map(|(f, stop)| Following {
            way: &picture.walks[f],
            stop,
            since: 5.0,
            came_from: None,
        });
        let mut frame = build_frame(
            &FrameInput {
                scene: &picture.scene,
                words: &picture.words,
                camera: FIRST_CAMERA,
                colors: &colors,
                size,
                t,
                reduce_motion,
                pointer: None,
                press: None,
                follow: [None; 3],
                mode: PartsMode {
                    can_follow: true,
                    following,
                    explained: Some(ExplainedMode {
                        agent: "Claude Code",
                        words: Some(&picture.said),
                        progress: Progress::Shown,
                    }),
                    walk_view: walked.map(|(f, stop)| (&picture.walks[f], stop, 1.0)),
                    ..PartsMode::default()
                },
            },
            measure(),
        );
        let view = frame.view.expect("a view");
        add_lines(
            &mut frame.ops,
            &lines_input(
                picture,
                &view,
                &colors,
                t,
                reduce_motion,
                walked.map(|(f, _)| f),
            ),
            measure(),
        );
        frame
    }

    /// The lines of a frame on the screen, by feature.
    fn line_ops(frame: &Frame) -> Vec<(usize, Pt, Pt, Hsla, f32)> {
        frame
            .ops
            .iter()
            .filter_map(|op| match op {
                DrawOp::Line {
                    from,
                    to,
                    color,
                    width,
                    what: Thing::WayLine(f),
                } => Some((*f, *from, *to, *color, *width)),
                _ => None,
            })
            .collect()
    }

    /// The dots of a frame, by feature: the colored ones, not their rims.
    fn dot_count(frame: &Frame, feature: usize) -> usize {
        frame
            .ops
            .iter()
            .filter(|op| {
                matches!(op, DrawOp::Ellipse { rx, what: Thing::WayLine(f), .. } if *f == feature && *rx < DOT + 0.5)
            })
            .count()
    }

    /// The boxes of the letters of every text but the names on blocks.
    fn word_boxes(frame: &Frame) -> Vec<(String, Bounds<f32>)> {
        frame
            .ops
            .iter()
            .filter_map(|op| match op {
                DrawOp::Text {
                    text,
                    at,
                    size,
                    line_height,
                    weight,
                    mono,
                    what,
                    ..
                } if !text.trim().is_empty()
                    && !matches!(
                        what,
                        Thing::BlockName(_) | Thing::FileName(_) | Thing::Tag(_)
                    ) =>
                {
                    let width = measure().width(text, *size, *weight, *mono);
                    let top = at.y + (line_height - size) / 2.0;
                    Some((
                        text.clone(),
                        Bounds {
                            origin: point(at.x, top),
                            size: gpui::size(width, *size),
                        },
                    ))
                }
                _ => None,
            })
            .collect()
    }

    /// `true` when two screen lines run on top of each other.
    fn on_top(a: (Pt, Pt), b: (Pt, Pt)) -> bool {
        let d = (a.1.x - a.0.x, a.1.y - a.0.y);
        let length = d.0.hypot(d.1);
        if length < 1.0 {
            return false;
        }
        let (ux, uy) = (d.0 / length, d.1 / length);
        let across = |p: Pt| ((p.x - a.0.x) * -uy + (p.y - a.0.y) * ux).abs();
        let along = |p: Pt| (p.x - a.0.x) * ux + (p.y - a.0.y) * uy;
        if across(b.0) > 1.5 || across(b.1) > 1.5 {
            return false;
        }
        let (lo, hi) = (along(b.0).min(along(b.1)), along(b.0).max(along(b.1)));
        hi.min(length) - lo.max(0.0) > 2.0
    }

    #[test]
    fn a_line_for_each_feature_with_a_way_and_its_segments_follow_the_calls() {
        for look in LOOKS {
            let picture = picture(look);
            assert_eq!(picture.look.as_str(), look);
            let lines = &picture.lines;
            assert_eq!(lines.len(), 3, "{look}");
            // start calls createScan, createScan calls postJson.
            assert_eq!(lines[0].segments, [(0, 1), (1, 2)], "{look}");
            assert!(lines[0].lead);
            // listScans calls getJson; the server answers a request,
            // which is no call: the line breaks there.
            assert_eq!(lines[1].stops.len(), 3, "{look}");
            assert_eq!(lines[1].segments, [(0, 1)], "{look}");
            // createScan only sends the request create_scan answers.
            assert_eq!(lines[2].stops.len(), 2, "{look}");
            assert!(lines[2].segments.is_empty(), "{look}");
        }
    }

    #[test]
    fn a_feature_without_a_way_and_a_recipe_without_lines_draw_none() {
        let one = sample::subway("strips", "lines", &["looking-at-past-scans"]);
        assert_eq!(
            one.lines
                .iter()
                .map(|line| line.feature)
                .collect::<Vec<_>>(),
            [1]
        );
        let shown = frame(&one, (1424.0, 838.0), 30.0, true, None);
        let drawn: HashSet<usize> = line_ops(&shown).iter().map(|l| l.0).collect();
        assert_eq!(drawn, HashSet::from([1]));
        assert_eq!(dot_count(&shown, 1), 3);

        let off = sample::subway("strips", "off", &ALL_WAYS);
        assert!(off.lines.is_empty());
        let frame = frame(&off, (1424.0, 838.0), 30.0, true, None);
        assert!(frame
            .ops
            .iter()
            .all(|op| !matches!(thing(op), Thing::WayLine(_))));
    }

    #[test]
    fn on_each_look_the_lines_have_dots_and_cross_no_words_and_no_other_line() {
        let colors = colors();
        for look in LOOKS {
            let picture = picture(look);
            for size in SIZES {
                let frame = frame(picture, size, 30.0, true, None);
                let lines = line_ops(&frame);
                for line in &picture.lines {
                    let mine: Vec<_> = lines.iter().filter(|l| l.0 == line.feature).collect();
                    assert_eq!(
                        mine.is_empty(),
                        line.segments.is_empty(),
                        "{look} {size:?}: feature {} has a line where it has segments",
                        line.feature
                    );
                    assert!(
                        dot_count(&frame, line.feature) >= line.stops.len(),
                        "{look} {size:?}: a dot on each stop of feature {}",
                        line.feature
                    );
                    let want = if line.lead {
                        colors.accent
                    } else {
                        line_color(line, &picture.scene, &colors)
                    };
                    assert!(mine.iter().all(|l| l.3 == want), "{look}: one color a line");
                }
                // A line under a request's tag hides under its pill, which
                // is drawn after it.
                let first_line = frame
                    .ops
                    .iter()
                    .position(|op| matches!(thing(op), Thing::WayLine(_)));
                let first_pill = frame.ops.iter().position(|op| {
                    matches!(
                        op,
                        DrawOp::Rect {
                            what: Thing::Tag(_),
                            ..
                        }
                    )
                });
                if let (Some(line), Some(pill)) = (first_line, first_pill) {
                    assert!(line < pill, "{look} {size:?}: the pills over the lines");
                }
                for (words, bounds) in word_boxes(&frame) {
                    for l in &lines {
                        assert!(
                            !segment_meets(l.1, l.2, bounds),
                            "{look} {size:?}: the line of feature {} crosses \"{words}\"",
                            l.0
                        );
                    }
                }
                for (n, a) in lines.iter().enumerate() {
                    for b in &lines[n + 1..] {
                        assert!(
                            a.0 == b.0 || !on_top((a.1, a.2), (b.1, b.2)),
                            "{look} {size:?}: features {} and {} run on top of each other",
                            a.0,
                            b.0
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn lines_that_share_a_segment_run_side_by_side() {
        // Two lines through the same two blocks of the strips.
        let picture = picture("strips");
        let shared = picture.lines[0].clone();
        let mut twin = shared.clone();
        twin.feature = 1;
        twin.lead = false;
        let lines = [shared, twin];
        let view =
            FrameView::framed(&picture.scene, FIRST_CAMERA, (1424.0, 838.0), false, None).unwrap();
        let (_, placed) = place(
            &picture.scene,
            &view,
            &lines,
            (Vec::new(), Vec::new(), Vec::new()),
        );
        let legs = |n: usize| -> Vec<Leg> {
            placed[n]
                .segments
                .iter()
                .flat_map(|(_, r)| r.legs.clone())
                .collect()
        };
        let (a, b) = (legs(0), legs(1));
        assert!(!a.is_empty() && !b.is_empty());
        for x in &a {
            for y in &b {
                assert!(!x.on_top_of(y), "{x:?} on top of {y:?}");
            }
        }
    }

    #[test]
    fn on_the_building_the_lines_stay_on_the_faces() {
        let picture = picture("building");
        let view =
            FrameView::framed(&picture.scene, FIRST_CAMERA, (1424.0, 838.0), false, None).unwrap();
        let (surface, placed) = place(
            &picture.scene,
            &view,
            &picture.lines,
            (Vec::new(), Vec::new(), Vec::new()),
        );
        assert!(matches!(surface, Surface::Building { .. }));
        let mut count = 0;
        for one in &placed {
            for (_, routed) in &one.segments {
                for leg in &routed.legs {
                    assert!(surface.allows(leg), "{leg:?}");
                    for (from, to) in split(&surface, &picture.scene, leg) {
                        let middle = ((from.0 + to.0) / 2.0, (from.1 + to.1) / 2.0);
                        assert!(
                            surface.host(middle, &picture.scene).is_some(),
                            "{leg:?} in the air"
                        );
                        count += 1;
                    }
                }
            }
        }
        assert!(count > 0);
    }

    #[test]
    fn while_a_feature_is_walked_its_line_is_lit_and_its_calls_are_not_drawn_twice() {
        let colors = colors();
        for look in LOOKS {
            let picture = picture(look);
            let last = picture.walks[0].stops.len() - 1;
            let frame = frame(picture, (1000.0, 838.0), 30.0, true, Some((0, last)));
            let lines = line_ops(&frame);
            assert!(lines.iter().any(|l| l.0 == 0));
            for l in &lines {
                if l.0 == 0 {
                    assert!(l.4 > WIDTH, "{look}: the walked line is wider");
                    assert!(l.3.a > 0.99, "{look}: the walked line is lit");
                } else {
                    assert!(l.3.a < 0.3, "{look}: the others are dim");
                }
            }
            let _ = colors;
            // Every step of the way is a call here, so the walk draws no
            // call line of its own.
            assert!(
                frame
                    .ops
                    .iter()
                    .all(|op| !matches!(thing(op), Thing::Call(_))),
                "{look}: a call drawn twice"
            );
        }
    }

    #[test]
    fn the_lines_draw_in_as_the_picture_arrives_and_are_there_at_once_with_less_motion() {
        let picture = picture("strips");
        let size = (1424.0, 838.0);
        let count = |t: f32, rm: bool| line_ops(&frame(picture, size, t, rm, None)).len();
        let full = count(30.0, true);
        assert!(full > 0);
        assert_eq!(count(DRAW_START, false), 0, "nothing before they start");
        let early = frame(picture, size, DRAW_START, false, None);
        assert!(
            !early
                .ops
                .iter()
                .any(|op| matches!(thing(op), Thing::WayLine(_))),
            "no dot before its line"
        );
        let middle = count(DRAW_START + DRAW_LEN * 0.4, false);
        assert!(middle > 0 && middle <= full);
        assert_eq!(
            count(BUILD_END, false),
            full,
            "all drawn when the build ends"
        );
        assert_eq!(count(0.0, true), full, "with less motion at once");
        for rank in 0..12 {
            assert!(draw_start(rank, 12) + DRAW_LEN <= BUILD_END);
        }
    }

    /// `UND_WAYS_OUT=<folder> cargo test -p und-app-gpui
    /// ways_lines_writes_the_stills -- --ignored` writes the web app
    /// sample with its lines, on strips, islands and the building, at
    /// three widths, and walked on each.
    #[test]
    #[ignore]
    fn ways_lines_writes_the_stills() {
        let Ok(out) = std::env::var("UND_WAYS_OUT") else {
            eprintln!("UND_WAYS_OUT is not set: nothing to write");
            return;
        };
        let folder = std::path::PathBuf::from(out);
        std::fs::create_dir_all(&folder).unwrap();
        let colors = colors();
        let fonts = fonts_folder();
        let write = |name: String, frame: &Frame, size: (f32, f32)| {
            let svg =
                crate::canvas::parts_svg::to_svg(&frame.ops, size.0, size.1, colors.canvas, &fonts);
            std::fs::write(folder.join(format!("{name}.svg")), svg).unwrap();
        };
        for look in LOOKS {
            let picture = picture(look);
            for size in SIZES {
                write(
                    format!("{look}-{}", size.0),
                    &frame(picture, size, 30.0, true, None),
                    size,
                );
            }
            let last = picture.walks[0].stops.len() - 1;
            let size = (1000.0, 838.0);
            write(
                format!("{look}-walked"),
                &frame(picture, size, 30.0, true, Some((0, last))),
                size,
            );
        }
    }

    /// `UND_WAYS_OUT=<folder> cargo test -p und-app-gpui
    /// ways_lines_writes_the_clip -- --ignored` writes one SVG a frame, at
    /// 30 frames a second, into `UND_WAYS_OUT/frames`: the web app sample
    /// arriving as strips, then islands, then the building, its lines
    /// drawing in each time.
    #[test]
    #[ignore]
    fn ways_lines_writes_the_clip() {
        let Ok(out) = std::env::var("UND_WAYS_OUT") else {
            eprintln!("UND_WAYS_OUT is not set: nothing to write");
            return;
        };
        let folder = std::path::PathBuf::from(out).join("frames");
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        let colors = colors();
        let fonts = fonts_folder();
        let size = (1424.0_f32, 838.0_f32);
        const FPS: f32 = 30.0;
        const HOLD: f32 = 5.5;
        let total = (HOLD * LOOKS.len() as f32 * FPS) as usize;
        for i in 0..total {
            let time = i as f32 / FPS;
            let k = ((time / HOLD) as usize).min(LOOKS.len() - 1);
            let frame = frame(picture(LOOKS[k]), size, time - k as f32 * HOLD, false, None);
            let svg =
                crate::canvas::parts_svg::to_svg(&frame.ops, size.0, size.1, colors.canvas, &fonts);
            std::fs::write(folder.join(format!("f{i:04}.svg")), svg).unwrap();
        }
    }
}

/// The web app sample with the three ways stored and `ways: lines`, for
/// the tests and the check pictures.
#[cfg(test)]
pub(crate) mod sample {
    use std::fs;
    use std::path::{Path, PathBuf};

    use und_core::explain::{apply_features, apply_way};
    use und_core::requests::requests_in_store;
    use und_core::store::Store;
    use und_core::view::GraphIndex;
    use und_core::{scan, ScanOptions};

    use crate::canvas::parts::FeaturePicture;

    fn repository() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
    }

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

    /// `fixtures/webapp` with the features of `good.json`, the recipe's
    /// arrangement `look` and `ways` ("lines" or "off"), and the way of
    /// each feature in `keys` stored.
    pub fn subway(look: &str, ways: &str, keys: &[&str]) -> FeaturePicture {
        static COUNT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let number = COUNT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let root =
            std::env::temp_dir().join(format!("und-subway-{look}-{}-{number}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        copy_folder(&repository().join("fixtures/webapp"), &root);
        let answers = repository().join("crates/core/tests/explain");
        let mut answer: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(answers.join("good.json")).unwrap()).unwrap();
        answer["recipe"]["arrangement"] = look.into();
        answer["recipe"]["ways"] = ways.into();
        let report = scan(&ScanOptions {
            root: root.clone(),
            db_path: None,
            force: true,
        })
        .expect("the fixture scans");
        let mut store = Store::open(&report.db_path).unwrap();
        apply_features(&mut store, &answer.to_string(), "Claude Code")
            .expect("the answer is stored");
        for &key in keys {
            let way = fs::read_to_string(answers.join(format!("way-{key}.json"))).unwrap();
            let stored = apply_way(&mut store, key, &way).expect("the way is stored");
            assert!(stored.dropped.is_empty(), "{key}: {:?}", stored.dropped);
        }
        let explained = store.explained().unwrap().expect("features are stored");
        let index = GraphIndex::new(store.load_graph().unwrap());
        let requests = requests_in_store(&index, &store).unwrap();
        drop(store);
        let picture = FeaturePicture::of(&index, &requests, &explained, "scan-videos", Some(&root))
            .expect("a picture by feature");
        let _ = fs::remove_dir_all(&root);
        picture
    }
}
