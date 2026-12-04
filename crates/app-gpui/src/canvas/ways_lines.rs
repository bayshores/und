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
use crate::canvas::parts_frame::{
    mix, op_bounds, DrawOp, Frame, FrameView, Measure, PartsColors, Target, Thing,
};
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

/// A line's width in the scene's units, about a bridge's; the lead line
/// is a little wider.
const RIBBON: f32 = 9.0;
const LEAD_RIBBON: f32 = 12.0;
/// The soft glow under the lead line: its width and strength.
const GLOW: f32 = 24.0;
const GLOW_ALPHA: f32 = 0.22;
/// How far apart the middles of two lines side by side are: the lead's
/// width and a clear gap.
const PITCH: f32 = LEAD_RIBBON + 5.0;
/// How far a line keeps from a block it does not stop at.
const CLEAR: f32 = 3.0;
/// A stop's ring: its radius and its bright edge, in the scene's units.
const RING: f32 = 10.0;
const RING_EDGE: f32 = 3.5;
/// How far the blocks and bridges step back toward the canvas while the
/// lines are shown, so the lines carry the picture.
const STEP_BACK: f32 = 0.35;
/// While a feature is walked, how strong the other lines stay.
const QUIET: f32 = 0.3;
/// When the lines start to draw in, and how long one takes, in seconds.
/// Each next one starts a little later, and the last is done before the
/// build ends (`anim::motion::BUILD_END`). The blocks have risen by then,
/// so the rings on their roofs do not float.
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
}

/// One straight piece of a route, along `a` or along `b`.
#[derive(Clone, Copy, Debug, PartialEq)]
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

    /// Where it runs across: `b` for a leg along `a`, and the other way.
    fn level(&self) -> f32 {
        if self.along_a() {
            self.from.1
        } else {
            self.from.0
        }
    }

    /// Its stretch along the way it runs.
    fn span(&self) -> (f32, f32) {
        let (p, q) = if self.along_a() {
            (self.from.0, self.to.0)
        } else {
            (self.from.1, self.to.1)
        };
        (p.min(q), p.max(q))
    }

    /// `true` when it runs through the inside of `r`.
    fn crosses(&self, r: Rect) -> bool {
        let (lo_a, hi_a) = (self.from.0.min(self.to.0), self.from.0.max(self.to.0));
        let (lo_b, hi_b) = (self.from.1.min(self.to.1), self.from.1.max(self.to.1));
        lo_a < r.a1 && hi_a > r.a0 && lo_b < r.b1 && hi_b > r.b0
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

    /// `true` when it runs along `other`, closer than `within` across,
    /// over some length.
    fn beside(&self, other: &Leg, within: f32) -> bool {
        if self.along_a() != other.along_a() || self.length() < 1e-3 || other.length() < 1e-3 {
            return false;
        }
        if (self.level() - other.level()).abs() >= within {
            return false;
        }
        let ((a0, a1), (b0, b1)) = (self.span(), other.span());
        a1.min(b1) - a0.max(b0) > 1.0
    }

    /// `true` when it crosses `other` square on, away from both ends.
    fn meets(&self, other: &Leg) -> bool {
        if self.along_a() == other.along_a() {
            return false;
        }
        let ((a0, a1), (b0, b1)) = (self.span(), other.span());
        let (at_self, at_other) = (other.level(), self.level());
        at_self > a0 + 1.0 && at_self < a1 - 1.0 && at_other > b0 + 1.0 && at_other < b1 - 1.0
    }
}

/// The legs from `p` through `turns` to `q`, without the empty ones, and
/// two in a row that go on the same way made one.
fn legs_through(p: P2, turns: &[P2], q: P2) -> Vec<Leg> {
    let mut points = vec![p];
    points.extend_from_slice(turns);
    points.push(q);
    let mut legs: Vec<Leg> = Vec::new();
    for w in points.windows(2) {
        let leg = Leg {
            from: w[0],
            to: w[1],
        };
        if leg.length() <= 0.5 {
            continue;
        }
        if let Some(last) = legs.last_mut() {
            let same = |a: f32, b: f32| sign(a) == sign(b);
            let d0 = (last.to.0 - last.from.0, last.to.1 - last.from.1);
            let d1 = (leg.to.0 - leg.from.0, leg.to.1 - leg.from.1);
            if last.along_a() == leg.along_a() && same(d0.0, d1.0) && same(d0.1, d1.1) {
                last.to = leg.to;
                continue;
            }
        }
        legs.push(leg);
    }
    legs
}

/// -1, 0 or 1, as `v` is below, at or above zero (`f32::signum` gives 1
/// for zero).
fn sign(v: f32) -> f32 {
    if v.abs() < 1e-4 {
        0.0
    } else {
        v.signum()
    }
}

/// `true` when every leg runs along `a` or along `b`, and no two in a row
/// run the same way.
fn square(legs: &[Leg]) -> bool {
    legs.iter()
        .all(|leg| (leg.from.0 - leg.to.0).abs() < 1e-3 || (leg.from.1 - leg.to.1).abs() < 1e-3)
        && legs.windows(2).all(|w| w[0].along_a() != w[1].along_a())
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

    /// `true` when `leg`, `half` wide on each side, can run there. On the
    /// building a line stays on the faces: along `u` inside one floor, and
    /// from floor to floor only on the face at the smallest `x`, where
    /// every floor it passes has that face, clear of the corner.
    fn allows(&self, leg: &Leg, half: f32) -> bool {
        let Surface::Building { floors } = self else {
            return true;
        };
        let edge = half + 1.0;
        if leg.along_a() {
            let y = leg.from.1;
            let (lo, hi) = leg.span();
            return floors.iter().any(|(_, a)| {
                y >= a.y + edge
                    && y <= a.y + a.height - edge
                    && lo >= a.z - a.width + edge
                    && hi <= a.z + a.depth - edge
            });
        }
        let u = leg.from.0;
        let (lo, hi) = leg.span();
        let passed: Vec<&Box3> = floors
            .iter()
            .map(|(_, a)| a)
            .filter(|a| a.y < hi && a.y + a.height > lo)
            .collect();
        let bottom = passed.iter().map(|a| a.y).fold(f32::MAX, f32::min);
        let top = passed
            .iter()
            .map(|a| a.y + a.height)
            .fold(f32::MIN, f32::max);
        !passed.is_empty()
            && lo >= bottom + edge
            && hi <= top - edge
            && passed.iter().all(|a| {
                let one = lo >= a.y && hi <= a.y + a.height;
                // Inside one floor it may run on either face, clear of
                // the corner; across floors, on the face at the smallest
                // `x` only.
                let face = if one {
                    u >= a.z - a.width + edge && (u <= a.z - edge || u >= a.z + edge)
                } else {
                    u >= a.z + edge
                };
                face && u <= a.z + a.depth - edge
            })
    }
}

/// What the routes of one picture are worked out from.
struct Router<'a> {
    surface: &'a Surface,
    scene: &'a PartsScene,
    view: &'a FrameView,
    /// Every block, with its box on the surface.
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
    /// Pixels on the screen for one unit of the scene.
    scale: f32,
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
        let grow = LEAD_RIBBON / 2.0 * self.scale + 3.0;
        let meets = |w: &Bounds<f32>| {
            let w = Bounds {
                origin: point(w.origin.x - grow, w.origin.y - grow),
                size: gpui::size(w.size.width + 2.0 * grow, w.size.height + 2.0 * grow),
            };
            segment_meets(p, q, w)
        };
        (self.words.iter().any(meets), self.pills.iter().any(meets))
    }

    /// The cost of `legs` from stop `a` to stop `b`, or `None` when they
    /// cannot run there. `own`: the legs this line has so far, which it
    /// never runs back along. `hard`: blocks and words rule a route out,
    /// else they cost a lot.
    fn cost(
        &self,
        legs: &[Leg],
        ends: (BlockRef, BlockRef),
        own: &[Leg],
        hard: bool,
    ) -> Option<f32> {
        let half = LEAD_RIBBON / 2.0;
        let mut cost = 0.0;
        let mut hidden = 0.0;
        for (n, leg) in legs.iter().enumerate() {
            if !self.surface.allows(leg, half) {
                return None;
            }
            // Not back along itself within one segment. Coming back
            // beside an earlier segment it gets a lane of its own
            // (`lanes`), which reads better than a box around the blocks.
            for other in &legs[..n] {
                if leg.beside(other, half) {
                    return None;
                }
            }
            for other in own {
                if leg.beside(other, half) {
                    cost += 40.0;
                }
            }
            for other in own.iter().chain(&legs[..n]) {
                // A line that crosses itself reads as a loop: a lane
                // beside the way out is better, even off the ground.
                if leg.meets(other) {
                    cost += 700.0;
                }
            }
            for (&(at, r), &behind) in self.blocks.iter().zip(&self.behind) {
                hidden += leg.inside(r) + leg.inside(behind);
                if at == ends.0 || at == ends.1 {
                    continue;
                }
                if leg.crosses(r.grown(half + CLEAR)) {
                    if hard {
                        return None;
                    }
                    cost += 400.0;
                }
                // Behind a block the line hides.
                cost += leg.inside(behind) * 3.0;
            }
            for r in &self.bridges {
                let along_a = r.a1 - r.a0 > r.b1 - r.b0;
                // A bridge stands above the ground: a line along it, or
                // just behind it, hides; in front of it, it shows. A short
                // stretch as it leaves its block may hide.
                let near = half + CLEAR;
                let zone = Rect {
                    a0: r.a0 - near,
                    b0: r.b0 - near,
                    a1: r.a1 + near + 8.0,
                    b1: r.b1 + near + 8.0,
                };
                let under = leg.inside(zone);
                if leg.along_a() == along_a && under > 0.0 {
                    if hard && under > 30.0 {
                        return None;
                    }
                    cost += 100.0 + under * 4.0;
                }
            }
            let (over, under) = self.over_words(leg, ends.0.ground);
            if hard && over {
                return None;
            }
            // Under a tag's pill the line hides: better not, but it may.
            cost += if over { 1000.0 } else { 0.0 } + if under { 120.0 } else { 0.0 };
            cost += leg.length();
            let middle = ((leg.from.0 + leg.to.0) / 2.0, (leg.from.1 + leg.to.1) / 2.0);
            if self.surface.host(middle, self.scene).is_none() {
                // Across the gap between grounds: the short way.
                cost += leg.length() * 1.5;
            }
        }
        // A segment that hides all the way, under its own two blocks and
        // behind others, cannot be followed.
        let length: f32 = legs.iter().map(Leg::length).sum();
        if length - hidden < 40.0 {
            cost += 500.0;
        }
        Some(cost + 30.0 * legs.len().saturating_sub(1) as f32)
    }

    /// The routes worth trying from `p` to `q`: straight, the two L
    /// shapes, and Z shapes turning at the candidates; with `more`, the
    /// shapes of four pieces as well.
    /// `own`: the line's legs so far, beside which it may come back.
    fn shapes(&self, p: P2, q: P2, more: bool, own: &[Leg]) -> Vec<Vec<Leg>> {
        // Beside the line's own legs, a lane over.
        let lanes = |along_a: bool| -> Vec<f32> {
            own.iter()
                .filter(|leg| leg.along_a() != along_a)
                .flat_map(|leg| [leg.level() - PITCH, leg.level(), leg.level() + PITCH])
                .collect()
        };
        let (own_a, own_b) = (lanes(true), lanes(false));
        let mut shapes = vec![
            legs_through(p, &[(q.0, p.1)], q),
            legs_through(p, &[(p.0, q.1)], q),
        ];
        for &c in self.cand_a.iter().chain(&own_a) {
            shapes.push(legs_through(p, &[(c, p.1), (c, q.1)], q));
        }
        for &c in self.cand_b.iter().chain(&own_b) {
            shapes.push(legs_through(p, &[(p.0, c), (q.0, c)], q));
        }
        if more {
            let near = |all: &[f32], mine: &[f32], x: f32, y: f32| -> Vec<f32> {
                let mut some = all.to_vec();
                some.sort_by(|a, b| {
                    (a - x)
                        .abs()
                        .min((a - y).abs())
                        .total_cmp(&(b - x).abs().min((b - y).abs()))
                });
                some.truncate(40);
                some.extend_from_slice(mine);
                some
            };
            for c1 in near(&self.cand_a, &own_a, p.0, q.0) {
                for c2 in near(&self.cand_b, &own_b, p.1, q.1) {
                    shapes.push(legs_through(p, &[(c1, p.1), (c1, c2), (q.0, c2)], q));
                    shapes.push(legs_through(p, &[(p.0, c2), (c1, c2), (c1, q.1)], q));
                }
            }
        }
        shapes.retain(|legs| !legs.is_empty() && square(legs));
        shapes
    }

    /// On the building, the route of a pipe on the wall: from the window
    /// to the ledge beside its row, along the ledge to the corner where
    /// the two faces meet, up or down along each floor's corner, along the
    /// other floor's ledge and to its window.
    fn pipes(&self, a: BlockRef, b: BlockRef) -> Vec<Vec<Leg>> {
        let Surface::Building { .. } = self.surface else {
            return Vec::new();
        };
        let (p, q) = (self.rect(a).middle(), self.rect(b).middle());
        let (la, lb) = (self.ledge(a), self.ledge(b));
        if a.ground == b.ground {
            return vec![legs_through(p, &[(p.0, la), (q.0, la)], q)];
        }
        let half = LEAD_RIBBON / 2.0;
        let floor = |g: usize| self.scene.grounds[g].area;
        let up = floor(b.ground).y > floor(a.ground).y;
        // The floors from `a`'s to `b`'s, in order.
        let mut chain: Vec<Box3> = self
            .scene
            .grounds
            .iter()
            .map(|ground| ground.area)
            .filter(|f| {
                let (lo, hi) = (
                    floor(a.ground).y.min(floor(b.ground).y),
                    floor(a.ground).y.max(floor(b.ground).y),
                );
                f.y >= lo - 0.5 && f.y <= hi + 0.5
            })
            .collect();
        chain.sort_by(|x, y| x.y.total_cmp(&y.y));
        if !up {
            chain.reverse();
        }
        (0..4)
            .map(|k| {
                let off = half + 3.0 + k as f32 * PITCH;
                // Where it passes from floor `i` to the next: by the corner
                // of the one that steps further in.
                let cross: Vec<f32> = chain.windows(2).map(|w| w[0].z.max(w[1].z) + off).collect();
                let mut turns = vec![(p.0, la), (cross[0], la)];
                for i in 0..cross.len() {
                    let end = if i + 1 < cross.len() {
                        let f = chain[i + 1];
                        if up {
                            f.y + f.height - half - 2.0
                        } else {
                            f.y + half + 2.0
                        }
                    } else {
                        lb
                    };
                    turns.push((cross[i], end));
                    if i + 1 < cross.len() {
                        turns.push((cross[i + 1], end));
                    }
                }
                turns.push((q.0, lb));
                legs_through(p, &turns, q)
            })
            .collect()
    }

    /// On the building, the height of the ledge beside the row of window
    /// `at`: in the middle of the gap under its row, or over it when there
    /// is no room under.
    fn ledge(&self, at: BlockRef) -> f32 {
        let floor = self.scene.grounds[at.ground].area;
        let r = self.rect(at);
        let rows: Vec<Rect> = self
            .blocks
            .iter()
            .filter(|(b, _)| b.ground == at.ground)
            .map(|&(_, r)| r)
            .collect();
        let room = 2.0 * (LEAD_RIBBON / 2.0 + CLEAR);
        let below = rows
            .iter()
            .map(|w| w.b1)
            .filter(|&y| y <= r.b0 + 0.5)
            .fold(floor.y, f32::max);
        if r.b0 - below >= room {
            return (below + r.b0) / 2.0;
        }
        let above = rows
            .iter()
            .map(|w| w.b0)
            .filter(|&y| y >= r.b1 - 0.5)
            .fold(floor.y + floor.height, f32::min);
        (r.b1 + above) / 2.0
    }

    /// The best route of the segment from stop `a` to stop `b`, after the
    /// line's legs `own`. `before`: the route of the segment that ends at
    /// `a`, if any.
    fn route(
        &self,
        a: BlockRef,
        b: BlockRef,
        own: &[Leg],
        before: Option<&[Leg]>,
    ) -> Option<Vec<Leg>> {
        self.routes(a, b, own, before, 1)
            .into_iter()
            .next()
            .map(|(_, legs)| legs)
    }

    /// The `keep` best routes of the segment from `a` to `b`, cheapest
    /// first, with what each costs.
    fn routes(
        &self,
        a: BlockRef,
        b: BlockRef,
        own: &[Leg],
        before: Option<&[Leg]>,
        keep: usize,
    ) -> Vec<(f32, Vec<Leg>)> {
        let (p, q) = (self.rect(a).middle(), self.rect(b).middle());
        // What a route costs at the least: its length and its turns.
        let least = |legs: &[Leg]| {
            legs.iter().map(Leg::length).sum::<f32>() + 30.0 * legs.len().saturating_sub(1) as f32
        };
        let best_of = |shapes: &[Vec<Leg>], hard: bool| -> Vec<(f32, Vec<Leg>)> {
            // The cheapest at the least first, so the rest can stop early.
            let mut order: Vec<(f32, &Vec<Leg>)> =
                shapes.iter().map(|legs| (least(legs), legs)).collect();
            order.sort_by(|x, y| x.0.total_cmp(&y.0));
            let mut best: Vec<(f32, Vec<Leg>)> = Vec::new();
            for (floor, legs) in order {
                if best.len() >= keep && best.last().is_some_and(|(c, _)| floor >= *c) {
                    break;
                }
                let Some(cost) = self.cost(legs, (a, b), own, hard) else {
                    continue;
                };
                let cost = cost + enclosed(before, legs) * 0.004;
                let at = best.partition_point(|(c, _)| *c <= cost);
                if at < keep {
                    best.insert(at, (cost, legs.clone()));
                    best.truncate(keep);
                }
            }
            best
        };
        // On the building, a pipe if one fits, clear or not. Else clear;
        // then anyhow.
        let pipes = self.pipes(a, b);
        for hard in [true, false] {
            let best = best_of(&pipes, hard);
            if !best.is_empty() {
                return best;
            }
        }
        let shapes = self.shapes(p, q, true, own);
        for hard in [true, false] {
            let best = best_of(&shapes, hard);
            if !best.is_empty() {
                return best;
            }
        }
        Vec::new()
    }
}

/// The area a line closes in when it comes back near where it came from:
/// the segment `before` it and the route `legs` that goes on from its end,
/// when that route ends near where `before` starts. A box around the
/// blocks closes in much; a way back beside the way out, little.
fn enclosed(before: Option<&[Leg]>, legs: &[Leg]) -> f32 {
    let Some(before) = before.filter(|b| !b.is_empty()) else {
        return 0.0;
    };
    let (start, end) = (before[0].from, legs[legs.len() - 1].to);
    if (start.0 - end.0).abs() + (start.1 - end.1).abs() > 400.0 {
        return 0.0;
    }
    let points: Vec<P2> = before
        .iter()
        .map(|leg| leg.from)
        .chain(legs.iter().map(|leg| leg.from))
        .chain([end])
        .collect();
    let twice: f32 = points
        .iter()
        .zip(points.iter().cycle().skip(1))
        .map(|(p, q)| p.0 * q.1 - q.0 * p.1)
        .sum();
    twice.abs() / 2.0
}

/// `true` when the screen segment `p`–`q` meets the box `w`.
pub(crate) fn segment_meets(p: Pt, q: Pt, w: Bounds<f32>) -> bool {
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

/// A stop's ring: a disc lying on a block's roof or on a window, as its
/// middle in the scene and the two directions of its plane.
#[derive(Clone, Copy, Debug)]
struct RingAt {
    stop: usize,
    block: BlockRef,
    middle: (f32, f32, f32),
    across: (f32, f32, f32),
    up: (f32, f32, f32),
    radius: f32,
}

/// A line placed on the picture: its routed segments, each with the stops
/// it joins, and its rings.
#[derive(Clone)]
struct Placed {
    line: usize,
    segments: Vec<((usize, usize), Vec<Leg>)>,
    rings: Vec<RingAt>,
}

/// The candidate places of a turn, along one axis: beside every block, in
/// the middle of the gap between two, and just inside every ground's
/// edges.
fn candidates(blocks: &[(f32, f32)], grounds: &[(f32, f32)]) -> Vec<f32> {
    let half = LEAD_RIBBON / 2.0;
    let mut all = Vec::new();
    for &(lo, hi) in blocks {
        for k in 0..2 {
            let out = half + CLEAR + 1.0 + PITCH * k as f32;
            all.push(lo - out);
            all.push(hi + out);
        }
        for &(other_lo, _) in blocks {
            let gap = other_lo - hi;
            if gap > 2.0 * (half + CLEAR) && gap < 80.0 {
                all.push(hi + gap / 2.0);
            }
        }
    }
    for &(lo, hi) in grounds {
        for k in 0..2 {
            let inside = half + CLEAR + 2.0 + PITCH * k as f32;
            all.push(lo + inside);
            all.push(hi - inside);
        }
        // Just outside, and in the middle of the gap to the next one.
        all.push(lo - half - CLEAR);
        all.push(hi + half + CLEAR);
        for &(other_lo, _) in grounds {
            let gap = other_lo - hi;
            if gap > 0.0 && gap < 200.0 {
                all.push(hi + gap / 2.0);
            }
        }
    }
    all.sort_by(f32::total_cmp);
    all.dedup_by(|a, b| (*a - *b).abs() < 0.5);
    all
}

/// Lines that run along the same stretch, set side by side: each leg's
/// shift across, by line and segment, in the order of `placed`. The first
/// pass along a stretch keeps its place; each later one moves a lane over,
/// to the side where it crosses no other pass and, by `over_words` (line,
/// segment, leg), no word.
fn lanes(placed: &[Placed], over_words: &dyn Fn(usize, usize, &Leg) -> bool) -> Vec<Vec<Vec<f32>>> {
    // Every leg, as (line, segment, leg).
    let mut all: Vec<(usize, usize, usize, Leg)> = Vec::new();
    for (n, one) in placed.iter().enumerate() {
        for (s, (_, legs)) in one.segments.iter().enumerate() {
            for (k, leg) in legs.iter().enumerate() {
                all.push((n, s, k, *leg));
            }
        }
    }
    let mut shifts: Vec<Vec<Vec<f32>>> = placed
        .iter()
        .map(|one| {
            one.segments
                .iter()
                .map(|(_, legs)| vec![0.0; legs.len()])
                .collect()
        })
        .collect();
    // The passes in the order they were placed: the lead line first.
    let mut done: Vec<(usize, usize)> = Vec::new();
    for (n, one) in placed.iter().enumerate() {
        for (s, (_, legs)) in one.segments.iter().enumerate() {
            // How many lanes over each leg goes: one more than the passes
            // already placed along it.
            let over: Vec<f32> = legs
                .iter()
                .map(|leg| {
                    let mut taken: Vec<(usize, usize)> = all
                        .iter()
                        .filter(|&&(m, t, _, other)| {
                            done.contains(&(m, t)) && leg.beside(&other, PITCH)
                        })
                        .map(|&(m, t, _, _)| (m, t))
                        .collect();
                    taken.sort_unstable();
                    taken.dedup();
                    taken.len() as f32
                })
                .collect();
            let placed_legs = |shifts: &Vec<Vec<Vec<f32>>>| -> Vec<Leg> {
                done.iter()
                    .flat_map(|&(m, t)| shifted(&placed[m].segments[t].1, &shifts[m][t]))
                    .collect()
            };
            let others = placed_legs(&shifts);
            // A lane to the left or to the right of the way it goes, the
            // same on every leg, so its turns nest in the other pass's.
            let lane = |side: f32| -> Vec<f32> {
                legs.iter()
                    .zip(&over)
                    .map(|(leg, k)| {
                        let left = if leg.along_a() {
                            sign(leg.to.0 - leg.from.0)
                        } else {
                            -sign(leg.to.1 - leg.from.1)
                        };
                        k * PITCH * side * left
                    })
                    .collect()
            };
            // The side where it crosses fewer passes, and no word.
            let crossings = |side: f32| {
                shifted(legs, &lane(side))
                    .iter()
                    .map(|leg| {
                        others.iter().filter(|other| leg.meets(other)).count()
                            + if over_words(n, s, leg) { 10 } else { 0 }
                    })
                    .sum::<usize>()
            };
            let side = if crossings(-1.0) < crossings(1.0) {
                -1.0
            } else {
                1.0
            };
            shifts[n][s] = lane(side);
            done.push((n, s));
        }
    }
    shifts
}

/// `legs` with each leg shifted across by its `shifts`, the turns moved
/// to match.
fn shifted(legs: &[Leg], shifts: &[f32]) -> Vec<Leg> {
    let across = |leg: &Leg, by: f32, p: P2| {
        if leg.along_a() {
            (p.0, p.1 + by)
        } else {
            (p.0 + by, p.1)
        }
    };
    let n = legs.len();
    let mut points = vec![across(&legs[0], shifts[0], legs[0].from)];
    for k in 0..n.saturating_sub(1) {
        let (this, next) = (&legs[k], &legs[k + 1]);
        points.push(if this.along_a() {
            (next.from.0 + shifts[k + 1], this.from.1 + shifts[k])
        } else {
            (this.from.0 + shifts[k], next.from.1 + shifts[k + 1])
        });
    }
    points.push(across(&legs[n - 1], shifts[n - 1], legs[n - 1].to));
    points
        .windows(2)
        .map(|w| Leg {
            from: w[0],
            to: w[1],
        })
        .collect()
}

/// Every line of `lines` routed on `scene`, set side by side where they
/// share a stretch, with a ring on each stop.
/// The routes of `line`'s segments, in its order, each the best after the
/// ones before it. `first`: the route of the first segment, if it is set.
fn route_line(
    router: &Router,
    line: &WayLine,
    mut first: Option<Vec<Leg>>,
) -> Vec<((usize, usize), Vec<Leg>)> {
    let mut own: Vec<Leg> = Vec::new();
    let mut segments: Vec<((usize, usize), Vec<Leg>)> = Vec::new();
    for &(i, j) in &line.segments {
        let before = segments
            .last()
            .filter(|((_, end), _)| *end == i)
            .map(|(_, legs)| legs.as_slice());
        let Some(legs) = first
            .take()
            .or_else(|| router.route(line.stops[i], line.stops[j], &own, before))
        else {
            continue;
        };
        own.extend(&legs);
        segments.push(((i, j), legs));
    }
    segments
}

/// How often the segments of one line cross each other, once the passes
/// along one stretch are set side by side.
fn self_crossings(segments: &[((usize, usize), Vec<Leg>)]) -> usize {
    let alone = [Placed {
        line: 0,
        segments: segments.to_vec(),
        rings: Vec::new(),
    }];
    let shifts = lanes(&alone, &|_, _, _| false);
    let segments: Vec<((usize, usize), Vec<Leg>)> = segments
        .iter()
        .zip(&shifts[0])
        .map(|((at, legs), shifts)| (*at, shifted(legs, shifts)))
        .collect();
    let mut count = 0;
    for (k, (_, legs)) in segments.iter().enumerate() {
        for (_, other) in &segments[k + 1..] {
            count += legs
                .iter()
                .map(|leg| other.iter().filter(|o| leg.meets(o)).count())
                .sum::<usize>();
        }
    }
    count
}

#[cfg(test)]
thread_local! {
    static PLACE_ANEW_CALLS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
pub(crate) fn reset_place_anew_count() {
    PLACE_ANEW_CALLS.with(|c| c.set(0));
}

#[cfg(test)]
pub(crate) fn place_anew_count() -> usize {
    PLACE_ANEW_CALLS.with(std::cell::Cell::get)
}

fn hash_box3(b: &und_core::layout_parts::Box3, h: &mut std::hash::DefaultHasher) {
    use std::hash::Hash as _;
    b.x.to_bits().hash(h);
    b.y.to_bits().hash(h);
    b.z.to_bits().hash(h);
    b.width.to_bits().hash(h);
    b.height.to_bits().hash(h);
    b.depth.to_bits().hash(h);
}

/// Fast structural cache key for `place`: hashes scene geometry, `lines`, and
/// the pan/zoom-invariant projection orientation (normalized basis axes
/// quantized to ~0.3°) instead of `Debug`-formatting the whole scene or
/// hashing screen-space pan/zoom coordinates.
fn route_cache_key(
    scene: &PartsScene,
    view: &FrameView,
    lines: &[WayLine],
    has_words: bool,
) -> u64 {
    use std::hash::{Hash as _, Hasher as _};
    let mut h = std::hash::DefaultHasher::new();
    has_words.hash(&mut h);
    scene.grounds.len().hash(&mut h);
    for ground in &scene.grounds {
        hash_box3(&ground.area, &mut h);
        ground.feature.is_some().hash(&mut h);
        ground.slabs.len().hash(&mut h);
        for slab in &ground.slabs {
            hash_box3(&slab.area, &mut h);
            slab.blocks.len().hash(&mut h);
            for block in &slab.blocks {
                hash_box3(&block.area, &mut h);
            }
        }
    }
    scene.bridges.len().hash(&mut h);
    for bridge in &scene.bridges {
        hash_box3(&bridge.area, &mut h);
    }
    lines.len().hash(&mut h);
    for line in lines {
        line.feature.hash(&mut h);
        line.lead.hash(&mut h);
        line.stops.len().hash(&mut h);
        for stop in &line.stops {
            (stop.ground, stop.slab, stop.block).hash(&mut h);
        }
        line.segments.hash(&mut h);
    }
    // Extract pan- and zoom-invariant projection orientation (depends only on
    // orbit turn/tilt, so panning and zooming hit the cache 100% of the time).
    let o = view.at(0.0, 0.0, 0.0);
    let dx = view.at(100.0, 0.0, 0.0) - o;
    let dy = view.at(0.0, 100.0, 0.0) - o;
    let dz = view.at(0.0, 0.0, 100.0) - o;
    let norm = (dx.x.hypot(dx.y) + dy.x.hypot(dy.y) + dz.x.hypot(dz.y)).max(1e-6);
    for v in [
        dx.x / norm,
        dx.y / norm,
        dy.x / norm,
        dy.y / norm,
        dz.x / norm,
        dz.y / norm,
    ] {
        ((v * 200.0).round() as i32).hash(&mut h);
    }
    h.finish()
}

fn place_cached(
    scene: &PartsScene,
    view: &FrameView,
    lines: &[WayLine],
    has_words: bool,
    build_words: impl FnOnce() -> Words,
) -> (Surface, Vec<Placed>) {
    // The routes stay the same from frame to frame: the last ones are kept
    // and used again while scene, lines, and orbit orientation stay the same.
    thread_local! {
        static LAST: std::cell::RefCell<Option<(u64, Vec<Placed>)>> =
            const { std::cell::RefCell::new(None) };
    }
    let key = route_cache_key(scene, view, lines, has_words);
    let (surface, placed) = LAST.with_borrow(|last| match last {
        Some((k, placed)) if *k == key => (surface_of(scene), Some(placed.clone())),
        _ => (surface_of(scene), None),
    });
    if let Some(placed) = placed {
        return (surface, placed);
    }
    let words = build_words();
    #[cfg(test)]
    PLACE_ANEW_CALLS.with(|c| c.set(c.get() + 1));
    let placed = place_anew(scene, view, lines, words, &surface);
    LAST.with_borrow_mut(|last| *last = Some((key, placed.clone())));
    (surface, placed)
}

#[cfg(test)]
fn place(
    scene: &PartsScene,
    view: &FrameView,
    lines: &[WayLine],
    words: Words,
) -> (Surface, Vec<Placed>) {
    let has_words = !words.0.is_empty() || !words.1.is_empty() || !words.2.is_empty();
    place_cached(scene, view, lines, has_words, || words)
}

/// The surface the lines of `scene` run on.
fn surface_of(scene: &PartsScene) -> Surface {
    if is_building(scene) {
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
    }
}

/// [`place`], worked out again.
fn place_anew(
    scene: &PartsScene,
    view: &FrameView,
    lines: &[WayLine],
    words: Words,
    surface: &Surface,
) -> Vec<Placed> {
    let (words, pills, names) = words;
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
                let r = surface.rect_of(&block.area, g, scene);
                blocks.push((at, r));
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
    let along = |pick: fn(&Rect) -> (f32, f32), rects: &[Rect]| -> Vec<(f32, f32)> {
        rects.iter().map(pick).collect()
    };
    let block_rects: Vec<Rect> = blocks.iter().map(|&(_, r)| r).collect();
    let cand_a = candidates(
        &along(|r| (r.a0, r.a1), &block_rects),
        &along(|r| (r.a0, r.a1), &grounds),
    );
    let cand_b = candidates(
        &along(|r| (r.b0, r.b1), &block_rects),
        &along(|r| (r.b0, r.b1), &grounds),
    );
    let bridges = match surface {
        Surface::Ground { .. } => scene
            .bridges
            .iter()
            .map(|bridge| surface.rect_of(&bridge.area, 0, scene))
            .collect(),
        Surface::Building { .. } => Vec::new(),
    };
    let scale = {
        let (p, q) = (view.at(0.0, 0.0, 0.0), view.at(100.0, 0.0, 0.0));
        (q.x - p.x).hypot(q.y - p.y) / 100.0
    };
    let router = Router {
        surface,
        scene,
        view,
        blocks,
        behind,
        bridges,
        cand_a,
        cand_b,
        words,
        pills,
        scale,
    };
    // The lead line first: it gets the shortest ways.
    let mut order: Vec<usize> = (0..lines.len()).collect();
    order.sort_by_key(|&n| !lines[n].lead);
    let mut placed = Vec::new();
    let mut taken: Vec<(f32, f32, f32)> = Vec::new();
    for n in order {
        let line = &lines[n];
        // Each segment in turn. A line that then crosses itself is routed
        // again from its last segment back, so the way out can go around
        // the way back.
        let mut segments = route_line(&router, line, None);
        if self_crossings(&segments) > 0 {
            if let Some(&(i, j)) = line.segments.first() {
                let firsts = router.routes(line.stops[i], line.stops[j], &[], None, 12);
                let mut best = (self_crossings(&segments), f32::MAX);
                for (cost, first) in firsts {
                    let other = route_line(&router, line, Some(first));
                    let crossings = self_crossings(&other);
                    if (crossings, cost) < best {
                        best = (crossings, cost);
                        segments = other;
                    }
                }
            }
        }
        let rings = line
            .stops
            .iter()
            .enumerate()
            .map(|(stop, &at)| {
                let ring = ring_on(&router, at, stop, &names, &taken);
                taken.push(ring.middle);
                ring
            })
            .collect();
        placed.push(Placed {
            line: n,
            segments,
            rings,
        });
    }
    let shifts = lanes(&placed, &|n, s, leg| {
        let one = &placed[n];
        let ground = lines[one.line].stops[one.segments[s].0 .0].ground;
        router.over_words(leg, ground).0
    });
    for (one, shifts) in placed.iter_mut().zip(&shifts) {
        for ((_, legs), shifts) in one.segments.iter_mut().zip(shifts) {
            *legs = shifted(legs, shifts);
        }
    }
    placed
}

/// Where the ring of stop `stop` on block `at` lies: on its roof, or on
/// the window, toward one end, clear of the block's name and of the rings
/// already `taken`.
fn ring_on(
    router: &Router,
    at: BlockRef,
    stop: usize,
    names: &[(BlockRef, Bounds<f32>)],
    taken: &[(f32, f32, f32)],
) -> RingAt {
    let scene = router.scene;
    let a = scene.grounds[at.ground].slabs[at.slab].blocks[at.block].area;
    let building = matches!(router.surface, Surface::Building { .. });
    // The plane of the ring, the way along it and the place across it.
    let (radius, spots): (f32, Vec<RingAt>) = if building {
        let radius = RING.min(a.height / 2.0 - 1.0).max(4.0);
        let y = a.y + a.height / 2.0;
        let on_x_face = a.width <= a.depth;
        let (lo, hi) = if on_x_face {
            (a.z, a.z + a.depth)
        } else {
            (a.x, a.x + a.width)
        };
        let spots = ring_spots(lo, hi, radius)
            .into_iter()
            .map(|t| RingAt {
                stop,
                block: at,
                middle: if on_x_face {
                    (a.x - 0.3, y, t)
                } else {
                    (t, y, a.z - 0.3)
                },
                across: if on_x_face {
                    (0.0, 0.0, 1.0)
                } else {
                    (1.0, 0.0, 0.0)
                },
                up: (0.0, 1.0, 0.0),
                radius,
            })
            .collect();
        (radius, spots)
    } else {
        let radius = RING.min(a.width.min(a.depth) / 2.0 - 2.0).max(4.0);
        let top = a.y + a.height + 0.3;
        let along_z = a.depth >= a.width;
        let (lo, hi) = if along_z {
            (a.z, a.z + a.depth)
        } else {
            (a.x, a.x + a.width)
        };
        let spots = ring_spots(lo, hi, radius)
            .into_iter()
            .map(|t| RingAt {
                stop,
                block: at,
                middle: if along_z {
                    (a.x + a.width / 2.0, top, t)
                } else {
                    (t, top, a.z + a.depth / 2.0)
                },
                across: (1.0, 0.0, 0.0),
                up: (0.0, 0.0, 1.0),
                radius,
            })
            .collect();
        (radius, spots)
    };
    let px = radius * router.scale + 3.0;
    let clear_of_name = |ring: &RingAt| {
        let c = router.view.at(ring.middle.0, ring.middle.1, ring.middle.2);
        names.iter().filter(|(b, _)| *b == at).all(|(_, w)| {
            c.x + px < w.origin.x
                || c.x - px > w.origin.x + w.size.width
                || c.y + px < w.origin.y
                || c.y - px > w.origin.y + w.size.height
        })
    };
    let free = |ring: &RingAt| {
        taken.iter().all(|t| {
            let d = (
                t.0 - ring.middle.0,
                t.1 - ring.middle.1,
                t.2 - ring.middle.2,
            );
            (d.0 * d.0 + d.1 * d.1 + d.2 * d.2).sqrt() > 2.0 * radius + 2.0
        })
    };
    // Clear of the name if it fits; else as far from it as it can be.
    let off_name = |ring: &RingAt| {
        let c = router.view.at(ring.middle.0, ring.middle.1, ring.middle.2);
        names
            .iter()
            .filter(|(b, _)| *b == at)
            .map(|(_, w)| {
                let m = (
                    w.origin.x + w.size.width / 2.0,
                    w.origin.y + w.size.height / 2.0,
                );
                (c.x - m.0).hypot(c.y - m.1)
            })
            .fold(f32::MAX, f32::min)
    };
    spots
        .iter()
        .find(|ring| free(ring) && clear_of_name(ring))
        .or_else(|| {
            spots
                .iter()
                .filter(|ring| free(ring))
                .max_by(|x, y| off_name(x).total_cmp(&off_name(y)))
        })
        .or(spots.first())
        .copied()
        .expect("a block has room for a ring")
}

/// The places along a block from `lo` to `hi` where a ring of `radius`
/// fits, from the low end, which is nearer the camera, inward.
fn ring_spots(lo: f32, hi: f32, radius: f32) -> Vec<f32> {
    let first = lo + radius + 3.0;
    let last = hi - radius - 3.0;
    if last <= first {
        return vec![(lo + hi) / 2.0];
    }
    let mut spots = Vec::new();
    let mut t = first;
    while t <= last + 0.01 {
        spots.push(t);
        t += 2.0 * radius + 3.0;
    }
    spots.push(last);
    spots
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
    /// The feature selected on the picture, by the same place. Its line is
    /// lit like a walked one, unless another feature is walked.
    pub selected: Option<usize>,
    /// With the lights on (board C2), the lit features: their lines are
    /// lit, the others quiet.
    pub lights: Option<&'a [usize]>,
}

/// The color of a line: the lead's in the accent color, the others in the
/// color of the part their first stop stands in, at full strength.
fn line_color(line: &WayLine, scene: &PartsScene, colors: &PartsColors) -> Hsla {
    if line.lead {
        return colors.accent;
    }
    let side = line.stops.first().map_or(GroundSide::Sends, |&at| {
        scene.grounds[at.ground].slabs[at.slab].side
    });
    colors.part_color(side)
}

/// The words on the screen that the lines keep clear of: the words no
/// line may cross, the pills of the requests' tags, and the names on the
/// blocks, which the rings keep clear of.
type Words = (
    Vec<Bounds<f32>>,
    Vec<Bounds<f32>>,
    Vec<(BlockRef, Bounds<f32>)>,
);

/// The words of a frame on the screen (`Words`). No line may cross any
/// but the names on the blocks, which the blocks cover the lines under,
/// and the requests' tags, whose pills cover them.
fn words_of(ops: &[DrawOp], measure: &dyn Measure) -> Words {
    let mut words = Vec::new();
    let mut pills = Vec::new();
    let mut names = Vec::new();
    for op in ops {
        match op {
            DrawOp::Rect {
                bounds,
                what: Thing::Tag(_),
                ..
            } => pills.push(*bounds),
            DrawOp::Text {
                text,
                at,
                size,
                line_height,
                weight,
                mono,
                what,
                ..
            }
            | DrawOp::StyledLine {
                text,
                at,
                size,
                line_height,
                weight,
                mono,
                what,
                ..
            } => {
                let bounds = Bounds {
                    origin: *at,
                    size: gpui::size(measure.width(text, *size, *weight, *mono), *line_height),
                };
                match what {
                    Thing::BlockName(block) => names.push((*block, bounds)),
                    // The walk's flags come and go with it; a line keeps
                    // its way whether it is walked or not.
                    Thing::FileName(_) | Thing::Tag(_) | Thing::Flag(_) => {}
                    _ => words.push(bounds),
                }
            }
            _ => {}
        }
    }
    (words, pills, names)
}

/// The four corners of a leg drawn `half` wide on each side, from `start`
/// to `end` along it.
fn band(leg: &Leg, half: f32) -> [P2; 4] {
    let (f, t) = (leg.from, leg.to);
    if leg.along_a() {
        [
            (f.0, f.1 - half),
            (t.0, t.1 - half),
            (t.0, t.1 + half),
            (f.0, f.1 + half),
        ]
    } else {
        [
            (f.0 - half, f.1),
            (t.0 - half, t.1),
            (t.0 + half, t.1),
            (f.0 + half, f.1),
        ]
    }
}

/// The legs of a route made ready to fill `half` wide: each but the first
/// starts `half` past its turn, and each but the last ends `half` past
/// it, so the turns are filled once and the pieces never overlap.
fn filled(legs: &[Leg], half: f32) -> Vec<Leg> {
    let n = legs.len();
    legs.iter()
        .enumerate()
        .map(|(k, leg)| {
            let towards = |p: P2, q: P2, by: f32| {
                let d = (sign(q.0 - p.0), sign(q.1 - p.1));
                (p.0 + d.0 * by, p.1 + d.1 * by)
            };
            let from = if k > 0 {
                towards(leg.from, leg.to, half.min(leg.length() / 2.0))
            } else {
                leg.from
            };
            let to = if k + 1 < n {
                towards(leg.to, leg.from, -half)
            } else {
                leg.to
            };
            Leg { from, to }
        })
        .collect()
}

/// Adds the lines to the drawing commands `ops` of a frame of `input`'s
/// scene: each piece right after the ground or floor it lies on, so the
/// blocks standing there cover it, and each ring right after its block.
/// While the lines are shown, the blocks and bridges step back. While a
/// feature is walked, the calls the walk draws (`Thing::Call`) that its
/// line already shows are taken out.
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
        selected,
        lights,
    } = *input;
    let lit_one = walked.or(selected);
    let has_words = ops.iter().any(|op| {
        matches!(
            op,
            DrawOp::Text { .. }
                | DrawOp::StyledLine { .. }
                | DrawOp::Rect {
                    what: Thing::Tag(_),
                    ..
                }
        )
    });
    let (surface, placed) = place_cached(scene, view, lines, has_words, || words_of(ops, measure));
    // What each ground or floor gets drawn after it, and each block.
    let mut after: Vec<Vec<DrawOp>> = vec![Vec::new(); scene.grounds.len()];
    let mut on_block: Vec<(BlockRef, DrawOp)> = Vec::new();
    let draw_at = |rank: usize, lit: bool| {
        if lit || rm {
            1.0
        } else {
            line_draw(t, draw_start(rank, placed.len()), DRAW_LEN, rm)
        }
    };
    // The glow of the lead line under all the lines.
    let mut glows: Vec<Vec<DrawOp>> = vec![Vec::new(); scene.grounds.len()];
    for (rank, one) in placed.iter().enumerate() {
        let line = &lines[one.line];
        let lit = match lit_one {
            Some(one) => one == line.feature,
            None => lights.is_some_and(|lit| lit.contains(&line.feature)),
        };
        let quiet = (lit_one.is_some() || lights.is_some()) && !lit;
        let mut color = line_color(line, scene, colors);
        if lit {
            color = mix(color, colors.white, 0.25);
        }
        let strength = if quiet { QUIET } else { 1.0 };
        let color = color.opacity(strength);
        let half = if line.lead || lit {
            LEAD_RIBBON / 2.0
        } else {
            RIBBON / 2.0
        };
        let glow = (line.lead && !quiet) || lit;
        let what = Thing::WayLine(line.feature);
        let share = draw_at(rank, lit && lit_one.is_some());
        let total: f32 = one
            .segments
            .iter()
            .flat_map(|(_, legs)| legs)
            .map(Leg::length)
            .sum();
        let drawn = total * share;
        // Where along the line each stop is reached.
        let mut reach: Vec<(usize, f32)> = Vec::new();
        let mut walked_so_far = 0.0;
        for ((i, j), legs) in &one.segments {
            reach.push((*i, walked_so_far));
            walked_so_far += legs.iter().map(Leg::length).sum::<f32>();
            reach.push((*j, walked_so_far));
            let (ga, gb) = (line.stops[*i].ground, line.stops[*j].ground);
            // The part of this segment drawn so far.
            let start = walked_so_far - legs.iter().map(Leg::length).sum::<f32>();
            let mut left = drawn - start;
            let mut part: Vec<Leg> = Vec::new();
            for leg in legs {
                if left <= 0.0 {
                    break;
                }
                let k = (left / leg.length().max(1e-3)).min(1.0);
                part.push(Leg {
                    from: leg.from,
                    to: (
                        leg.from.0 + (leg.to.0 - leg.from.0) * k,
                        leg.from.1 + (leg.to.1 - leg.from.1) * k,
                    ),
                });
                left -= leg.length();
            }
            part.retain(|leg| leg.length() > 0.01);
            let paint = |legs: Vec<Leg>, half: f32, fill: Hsla, into: &mut Vec<Vec<DrawOp>>| {
                for leg in legs {
                    for (from, to) in split(&surface, scene, &leg) {
                        let piece = Leg { from, to };
                        let middle = ((from.0 + to.0) / 2.0, (from.1 + to.1) / 2.0);
                        let g = route_host(&surface, scene, middle, ga, gb);
                        let points = band(&piece, half)
                            .iter()
                            .map(|&p| point3(&surface, scene, p, g, view))
                            .collect();
                        into[g].push(DrawOp::Polygon {
                            points,
                            fill,
                            edge: None,
                            what,
                        });
                    }
                }
            };
            if glow {
                let fill = color.opacity(GLOW_ALPHA * strength);
                paint(filled(&part, GLOW / 2.0), GLOW / 2.0, fill, &mut glows);
            }
            paint(filled(&part, half), half, color, &mut after);
        }
        for ring in &one.rings {
            let at = reach
                .iter()
                .filter(|(s, _)| *s == ring.stop)
                .map(|&(_, at)| at)
                .fold(f32::MAX, f32::min);
            // No ring before its line begins; a stop no segment reaches
            // shows with the line's start.
            let shows = share > 0.0 && (at == f32::MAX || drawn >= at - 0.5);
            if !shows {
                continue;
            }
            let disc = |radius: f32| -> Vec<Pt> {
                (0..28)
                    .map(|k| {
                        let a = k as f32 / 28.0 * std::f32::consts::TAU;
                        let (c, s) = (a.cos() * radius, a.sin() * radius);
                        let m = ring.middle;
                        view.at(
                            m.0 + ring.across.0 * c + ring.up.0 * s,
                            m.1 + ring.across.1 * c + ring.up.1 * s,
                            m.2 + ring.across.2 * c + ring.up.2 * s,
                        )
                    })
                    .collect()
            };
            on_block.push((
                ring.block,
                DrawOp::Polygon {
                    points: disc(ring.radius),
                    fill: color,
                    edge: None,
                    what,
                },
            ));
            on_block.push((
                ring.block,
                DrawOp::Polygon {
                    points: disc(ring.radius - RING_EDGE),
                    fill: colors.canvas.opacity(strength),
                    edge: None,
                    what,
                },
            ));
        }
    }
    // The blocks and bridges step back as the lines draw in, so the lines
    // carry the picture. While a feature is walked, the walk sets them.
    if walked.is_none() && lights.is_none() {
        let back = STEP_BACK * draw_at(0, false);
        let canvas = colors.canvas;
        for op in ops.iter_mut() {
            if !matches!(
                thing(op),
                Thing::Block(_) | Thing::Bridge(_) | Thing::Light(_)
            ) {
                continue;
            }
            match op {
                DrawOp::Polygon { fill, edge, .. } => {
                    *fill = mix(*fill, canvas, back);
                    if let Some(edge) = edge {
                        *edge = mix(*edge, canvas, back);
                    }
                }
                DrawOp::Line { color, .. }
                | DrawOp::Ring { color, .. }
                | DrawOp::Ellipse { color, .. } => {
                    *color = mix(*color, canvas, back);
                }
                _ => {}
            }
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
    // The rings, each right after its block; then the lines, after their
    // ground. From the end back, so the places found stay right.
    let mut places: Vec<(usize, Vec<DrawOp>)> = Vec::new();
    let mut blocks_ringed: Vec<BlockRef> = Vec::new();
    for (block, _) in &on_block {
        if !blocks_ringed.contains(block) {
            blocks_ringed.push(*block);
        }
    }
    for block in blocks_ringed {
        let Some(last) = ops.iter().rposition(|op| thing(op) == Thing::Block(block)) else {
            continue;
        };
        let more: Vec<DrawOp> = on_block
            .iter()
            .filter(|(b, _)| *b == block)
            .map(|(_, op)| op.clone())
            .collect();
        places.push((last + 1, more));
    }
    for (g, more) in after.into_iter().enumerate() {
        let mut more_all = std::mem::take(&mut glows[g]);
        more_all.extend(more);
        if more_all.is_empty() {
            continue;
        }
        if let Some(at) = end_of_ground(ops, g) {
            places.push((at, more_all));
        }
    }
    places.sort_by_key(|place| std::cmp::Reverse(place.0));
    for (at, more) in places {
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
        | DrawOp::StyledLine { what, .. }
        | DrawOp::Button { what, .. }
        | DrawOp::Image { what, .. } => *what,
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
    frame: &mut Frame,
    picture: &PartsPicture,
    mode: &ModeNow,
    colors: &PartsColors,
    t: f32,
    reduce_motion: bool,
    measure: &dyn Measure,
) {
    let Some(view) = frame.view else {
        return;
    };
    let view = &view;
    let Some(features) = picture
        .features
        .as_ref()
        .filter(|_| mode.by_feature == Some(true) && mode.found.is_none())
    else {
        return;
    };
    let walked = match mode.follow {
        Some((WayAt::Feature(f), ..)) => Some(f),
        Some((WayAt::Request(_) | WayAt::Lesson | WayAt::Change, ..)) => return,
        None => None,
    };
    let selected = mode
        .edit
        .as_ref()
        .and_then(|edit| edit.selected.as_deref())
        .and_then(|key| {
            let explained = &features.said.explained;
            explained.features.iter().position(|f| f.key == key)
        });
    let mut input = lines_input(features, view, colors, t, reduce_motion, walked);
    input.selected = selected;
    add_lines(&mut frame.ops, &input, measure);
    // While a name is typed it stays where the typing is.
    if mode.edit.is_none() {
        move_names_off_lines(frame, &features.scene, measure);
    }
}

/// A feature's name on its ground's far end that a line runs across
/// moves along that edge, the least way that clears every line and every
/// other word, and its click box with it. A name no place clears stays.
pub fn move_names_off_lines(frame: &mut Frame, scene: &PartsScene, measure: &dyn Measure) {
    let Some(view) = frame.view else {
        return;
    };
    if is_building(scene) {
        return;
    }
    let lines: Vec<Vec<Pt>> = frame
        .ops
        .iter()
        .filter_map(|op| match op {
            DrawOp::Polygon {
                points,
                what: Thing::WayLine(_),
                ..
            } => Some(points.clone()),
            _ => None,
        })
        .collect();
    if lines.is_empty() {
        return;
    }
    let crosses_a_line = |b: Bounds<f32>| {
        lines.iter().any(|points| {
            let n = points.len();
            (0..n).any(|i| segment_meets(points[i], points[(i + 1) % n], b))
        })
    };
    let colliding: Vec<(usize, usize, Bounds<f32>)> = frame
        .ops
        .iter()
        .enumerate()
        .filter_map(|(i, op)| match op {
            DrawOp::Text {
                what: Thing::FeatureName(g),
                ..
            } => {
                let area = op_bounds(op, measure)?;
                crosses_a_line(area).then_some((i, *g, area))
            }
            _ => None,
        })
        .collect();
    if colliding.is_empty() {
        return;
    }
    // Precompute every text/tag/block obstacle ONCE across all colliding
    // feature names (`O(ops)` instead of `O(F * ops)`).
    let mut all_others: Vec<(usize, Bounds<f32>)> = frame
        .ops
        .iter()
        .enumerate()
        .filter_map(|(j, op)| {
            let bounds = match op {
                DrawOp::Text { .. }
                | DrawOp::StyledLine { .. }
                | DrawOp::Rect {
                    what: Thing::Tag(_),
                    ..
                } => op_bounds(op, measure),
                DrawOp::Polygon {
                    points,
                    what: Thing::Block(_),
                    ..
                } if !points.is_empty() => {
                    let (x0, x1) = points.iter().fold((f32::MAX, f32::MIN), |(lo, hi), p| {
                        (lo.min(p.x), hi.max(p.x))
                    });
                    let (y0, y1) = points.iter().fold((f32::MAX, f32::MIN), |(lo, hi), p| {
                        (lo.min(p.y), hi.max(p.y))
                    });
                    Some(Bounds {
                        origin: point(x0, y0),
                        size: gpui::size(x1 - x0, y1 - y0),
                    })
                }
                _ => None,
            }?;
            Some((j, bounds))
        })
        .collect();
    for (i, g, area) in colliding {
        // Along the far edge, and from it toward the near end: on its
        // ground, by the least way.
        let a = scene.grounds[g].area;
        let (y, z) = (a.y + a.height, a.z + a.depth);
        let unit = |p: Pt, q: Pt| {
            let length = (q.x - p.x).hypot(q.y - p.y);
            (
                length,
                Pt::new(
                    (q.x - p.x) / length.max(1e-3),
                    (q.y - p.y) / length.max(1e-3),
                ),
            )
        };
        let corner = view.at(a.x, y, z);
        let (edge, along) = unit(corner, view.at(a.x + a.width, y, z));
        let (depth, inward) = unit(corner, view.at(a.x, y, a.z));
        let pad = 4.0;
        let free = |b: Bounds<f32>| {
            let grown = Bounds {
                origin: point(b.origin.x - pad, b.origin.y - pad),
                size: gpui::size(b.size.width + 2.0 * pad, b.size.height + 2.0 * pad),
            };
            !crosses_a_line(grown)
                && !all_others.iter().any(|&(j, o)| {
                    j != i
                        && o.origin.x < b.origin.x + b.size.width
                        && b.origin.x < o.origin.x + o.size.width
                        && o.origin.y < b.origin.y + b.size.height
                        && b.origin.y < o.origin.y + o.size.height
                })
        };
        const STEP: f32 = 6.0;
        let mut moves: Vec<Pt> = Vec::new();
        for ii in 0..=(edge / STEP) as usize {
            for jj in 0..=(depth / 2.0 / STEP) as usize {
                let (s, d) = (ii as f32 * STEP, jj as f32 * STEP);
                moves.push(Pt::new(
                    along.x * s + inward.x * d,
                    along.y * s + inward.y * d,
                ));
            }
        }
        moves.sort_by(|p, q| p.x.hypot(p.y).total_cmp(&q.x.hypot(q.y)));
        let Some(by) = moves.into_iter().skip(1).find(|d| {
            free(Bounds {
                origin: point(area.origin.x + d.x, area.origin.y + d.y),
                size: area.size,
            })
        }) else {
            continue;
        };
        if let DrawOp::Text { at, .. } = &mut frame.ops[i] {
            *at = point(at.x + by.x, at.y + by.y);
        }
        if let Some((_, entry)) = all_others.iter_mut().find(|(j, _)| *j == i) {
            entry.origin = point(entry.origin.x + by.x, entry.origin.y + by.y);
        }
        for hit in &mut frame.hits {
            if hit.target == Target::Feature(g) {
                hit.area.origin = point(hit.area.origin.x + by.x, hit.area.origin.y + by.y);
            }
        }
    }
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
        selected: None,
        lights: None,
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
        frame_selected(picture, size, t, reduce_motion, walked, None)
    }

    /// [`frame`], with feature `selected` selected on the picture, its
    /// keys beside its name.
    fn frame_selected(
        picture: &FeaturePicture,
        size: (f32, f32),
        t: f32,
        reduce_motion: bool,
        walked: Option<(usize, usize)>,
        selected: Option<usize>,
    ) -> Frame {
        let colors = colors();
        let edit = selected.and_then(|f| {
            Some(crate::canvas::parts_frame::EditView {
                ground: picture
                    .scene
                    .grounds
                    .iter()
                    .position(|ground| ground.feature == Some(f))?,
                typing: None,
                refused: None,
                block: None,
                lift: 0.0,
                carrying: false,
            })
        });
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
                    edit,
                    ..PartsMode::default()
                },
            },
            measure(),
        );
        let view = frame.view.expect("a view");
        let mut input = lines_input(
            picture,
            &view,
            &colors,
            t,
            reduce_motion,
            walked.map(|(f, _)| f),
        );
        input.selected = selected;
        add_lines(&mut frame.ops, &input, measure());
        frame
    }

    /// A piece of a line on the screen: its feature, the middle line of
    /// the band, its half width in pixels and its color.
    type Piece = (usize, (Pt, Pt), f32, Hsla);

    /// The pieces of the lines of a frame, without the glow.
    fn pieces(frame: &Frame) -> Vec<Piece> {
        frame
            .ops
            .iter()
            .filter_map(|op| match op {
                DrawOp::Polygon {
                    points,
                    fill,
                    what: Thing::WayLine(f),
                    ..
                } if points.len() == 4 && fill.a > GLOW_ALPHA + 0.01 => {
                    let mid = |a: Pt, b: Pt| point((a.x + b.x) / 2.0, (a.y + b.y) / 2.0);
                    let half = (points[3].x - points[0].x).hypot(points[3].y - points[0].y) / 2.0;
                    Some((
                        *f,
                        (mid(points[0], points[3]), mid(points[1], points[2])),
                        half,
                        *fill,
                    ))
                }
                _ => None,
            })
            .collect()
    }

    /// The rings of a frame, by feature: each is a bright disc and its
    /// dark middle.
    fn ring_count(frame: &Frame, feature: usize) -> usize {
        frame
            .ops
            .iter()
            .filter(|op| {
                matches!(op, DrawOp::Polygon { points, what: Thing::WayLine(f), .. } if *f == feature && points.len() == 28)
            })
            .count()
            / 2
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

    /// `true` when two screen bands run on top of each other: along the
    /// same way, closer across than `within`, over some length.
    fn on_top(a: (Pt, Pt), b: (Pt, Pt), within: f32) -> bool {
        let d = (a.1.x - a.0.x, a.1.y - a.0.y);
        let length = d.0.hypot(d.1);
        let e = (b.1.x - b.0.x, b.1.y - b.0.y);
        if length < 1.0 || e.0.hypot(e.1) < 1.0 {
            return false;
        }
        let (ux, uy) = (d.0 / length, d.1 / length);
        // Not along the same way: they cross, which is fine.
        if ((e.0 * -uy + e.1 * ux) / e.0.hypot(e.1)).abs() > 0.2 {
            return false;
        }
        let across = |p: Pt| ((p.x - a.0.x) * -uy + (p.y - a.0.y) * ux).abs();
        let along = |p: Pt| (p.x - a.0.x) * ux + (p.y - a.0.y) * uy;
        if across(b.0) >= within || across(b.1) >= within {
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
        let drawn: HashSet<usize> = pieces(&shown).iter().map(|l| l.0).collect();
        assert_eq!(drawn, HashSet::from([1]));
        assert_eq!(ring_count(&shown, 1), 3);

        let off = sample::subway("strips", "off", &ALL_WAYS);
        assert!(off.lines.is_empty());
        let frame = frame(&off, (1424.0, 838.0), 30.0, true, None);
        assert!(frame
            .ops
            .iter()
            .all(|op| !matches!(thing(op), Thing::WayLine(_))));
    }

    #[test]
    fn on_each_look_the_lines_have_rings_and_cross_no_words_and_no_other_line() {
        let colors = colors();
        for look in LOOKS {
            let picture = picture(look);
            for size in SIZES {
                let frame = frame(picture, size, 30.0, true, None);
                let lines = pieces(&frame);
                for line in &picture.lines {
                    let mine: Vec<_> = lines.iter().filter(|l| l.0 == line.feature).collect();
                    assert_eq!(
                        mine.is_empty(),
                        line.segments.is_empty(),
                        "{look} {size:?}: feature {} has a line where it has segments",
                        line.feature
                    );
                    assert_eq!(
                        ring_count(&frame, line.feature),
                        line.stops.len(),
                        "{look} {size:?}: a ring on each stop of feature {}",
                        line.feature
                    );
                    // At full strength, the lead's a step wider.
                    let want = line_color(line, &picture.scene, &colors);
                    assert!(mine.iter().all(|l| l.3 == want), "{look}: one color a line");
                    for l in &mine {
                        let wide = if line.lead { LEAD_RIBBON } else { RIBBON };
                        assert!(l.2 > wide / 2.0 * 0.3, "{look}: a band, not a hairline");
                    }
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
                            !segment_meets(l.1 .0, l.1 .1, bounds),
                            "{look} {size:?}: the line of feature {} crosses \"{words}\"",
                            l.0
                        );
                    }
                }
                for (n, a) in lines.iter().enumerate() {
                    for b in &lines[n + 1..] {
                        assert!(
                            a.0 == b.0 || !on_top(a.1, b.1, a.2 + b.2),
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
    fn a_line_runs_square_never_back_along_itself_and_never_in_a_loop() {
        for look in LOOKS {
            let picture = picture(look);
            let view =
                FrameView::framed(&picture.scene, FIRST_CAMERA, (1424.0, 838.0), false, None)
                    .unwrap();
            let (_, placed) = place(
                &picture.scene,
                &view,
                &picture.lines,
                (Vec::new(), Vec::new(), Vec::new()),
            );
            for one in &placed {
                let legs: Vec<Leg> = one.segments.iter().flat_map(|(_, l)| l.clone()).collect();
                for (_, segment) in &one.segments {
                    assert!(square(segment), "{look}: {segment:?}");
                    // On the building, a pipe turns at each floor.
                    let most = if look == "building" { 9 } else { 5 };
                    assert!(segment.len() <= most, "{look}: few turns");
                }
                for (n, a) in legs.iter().enumerate() {
                    for b in &legs[n + 1..] {
                        assert!(!a.beside(b, 1.0), "{look}: back along itself, on top");
                        assert!(!a.meets(b), "{look}: a loop, {a:?} and {b:?}");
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
                .flat_map(|(_, legs)| legs.clone())
                .collect()
        };
        let (a, b) = (legs(0), legs(1));
        assert!(!a.is_empty() && !b.is_empty());
        // Side by side, with a clear gap between the two bands.
        let gap = (LEAD_RIBBON + RIBBON) / 2.0 + 2.0;
        let mut beside = 0;
        for x in &a {
            for y in &b {
                assert!(!x.beside(y, gap), "{x:?} on top of {y:?}");
                beside += usize::from(x.beside(y, PITCH * 1.5));
            }
        }
        assert!(beside > 0, "they run along each other");
    }

    #[test]
    fn on_the_building_the_lines_run_as_pipes_on_the_faces() {
        let picture = picture("building");
        let view =
            FrameView::framed(&picture.scene, FIRST_CAMERA, (1424.0, 838.0), false, None).unwrap();
        let (surface, placed) = place(
            &picture.scene,
            &view,
            &picture.lines,
            (Vec::new(), Vec::new(), Vec::new()),
        );
        let Surface::Building { floors } = &surface else {
            panic!("a building");
        };
        let mut count = 0;
        for one in &placed {
            for ((i, j), legs) in &one.segments {
                let line = &picture.lines[one.line];
                let (a, b) = (line.stops[*i], line.stops[*j]);
                for leg in legs {
                    assert!(surface.allows(leg, 0.0), "{leg:?} off the faces");
                    for (from, to) in split(&surface, &picture.scene, leg) {
                        let middle = ((from.0 + to.0) / 2.0, (from.1 + to.1) / 2.0);
                        assert!(
                            surface.host(middle, &picture.scene).is_some(),
                            "{leg:?} in the air"
                        );
                        count += 1;
                    }
                }
                // From floor to floor it runs by the corner, and keeps off
                // the outer edges of the faces.
                for leg in legs.iter().filter(|l| !l.along_a()) {
                    let (lo, hi) = leg.span();
                    for w in floors.windows(2) {
                        let (low, high) = (w[0].1, w[1].1);
                        if lo < high.y && hi > high.y {
                            let corner = low.z.max(high.z);
                            assert!(
                                leg.from.0 > corner && leg.from.0 < corner + PITCH * 4.0,
                                "{leg:?} by the corner"
                            );
                        }
                    }
                }
                assert_ne!(a, b);
                for leg in legs {
                    let lowest = floors.iter().map(|(_, f)| f.y).fold(f32::MAX, f32::min);
                    assert!(
                        leg.from.1.min(leg.to.1) > lowest + 2.0,
                        "{leg:?} on the bottom edge"
                    );
                }
            }
        }
        assert!(count > 0);
    }

    #[test]
    fn while_a_feature_is_walked_its_line_is_lit_and_its_calls_are_not_drawn_twice() {
        for look in LOOKS {
            let picture = picture(look);
            let last = picture.walks[0].stops.len() - 1;
            let frame = frame(picture, (1000.0, 838.0), 30.0, true, Some((0, last)));
            let lines = pieces(&frame);
            assert!(lines.iter().any(|l| l.0 == 0));
            for l in &lines {
                if l.0 == 0 {
                    assert!(l.3.a > 0.99, "{look}: the walked line is lit");
                } else {
                    assert!(
                        (l.3.a - QUIET).abs() < 0.01,
                        "{look}: the others one quiet step"
                    );
                }
            }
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
    fn a_selected_feature_has_the_lit_line_and_the_others_go_quiet() {
        for look in LOOKS {
            let picture = picture(look);
            let frame = frame_selected(picture, (1424.0, 838.0), 30.0, true, None, Some(1));
            let lines = pieces(&frame);
            assert!(lines.iter().any(|l| l.0 == 1), "{look}: a selected line");
            for l in &lines {
                if l.0 == 1 {
                    assert!(l.3.a > 0.99, "{look}: the selected line is lit");
                } else {
                    assert!((l.3.a - QUIET).abs() < 0.01, "{look}: the others quiet");
                }
            }
        }
    }

    #[test]
    fn while_the_lines_are_shown_the_blocks_step_back() {
        let picture = picture("strips");
        let size = (1424.0, 838.0);
        let fills = |frame: &Frame| -> Vec<Hsla> {
            frame
                .ops
                .iter()
                .filter_map(|op| match op {
                    DrawOp::Polygon {
                        fill,
                        what: Thing::Block(_),
                        ..
                    } => Some(*fill),
                    _ => None,
                })
                .collect()
        };
        let before = fills(&frame(picture, size, DRAW_START, false, None));
        let after = fills(&frame(picture, size, 30.0, false, None));
        assert_eq!(before.len(), after.len());
        assert!(before.iter().zip(&after).any(|(b, a)| a.l < b.l - 0.01));
    }

    #[test]
    fn the_lines_draw_in_as_the_picture_arrives_and_are_there_at_once_with_less_motion() {
        let picture = picture("strips");
        let size = (1424.0, 838.0);
        let count = |t: f32, rm: bool| pieces(&frame(picture, size, t, rm, None)).len();
        let full = count(30.0, true);
        assert!(full > 0);
        assert_eq!(count(DRAW_START, false), 0, "nothing before they start");
        let early = frame(picture, size, DRAW_START, false, None);
        assert!(
            !early
                .ops
                .iter()
                .any(|op| matches!(thing(op), Thing::WayLine(_))),
            "no ring before its line"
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
            let size = (1424.0, 838.0);
            write(
                format!("{look}-selected"),
                &frame_selected(picture, size, 30.0, true, None, Some(1)),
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
        subway_parts(look, ways, keys).0
    }

    /// [`subway`], with its map and its requests.
    pub fn subway_parts(
        look: &str,
        ways: &str,
        keys: &[&str],
    ) -> (FeaturePicture, GraphIndex, und_core::requests::Requests) {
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
        (picture, index, requests)
    }
}
