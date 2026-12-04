//! The picture under the agent screen's lists: what happens when und runs
//! the chosen agent, drawn with the boxes of the exact picture.
//!
//! Each piece stands for a fact of `und_core::agents`:
//! - the project's exact picture, small and dim: und reads it, and the
//!   agent never runs in it;
//! - one block alone on a small empty ground, "an empty folder": the agent
//!   runs in a temporary folder of its own, never in the project;
//! - a bridge "your code, as text" to the block: the task holds the code
//!   and goes in on standard input;
//! - a bridge "its answer" back, with the note "und checks every line of
//!   it against the map": und checks the answer before it shows it;
//! - for another command, a gold note "und can't make this program read
//!   only": only the known agents have a read-only mode und turns on.
//!
//! With no agent there is no block and no bridge: the picture stays as it
//! is read from the code.

use gpui::{point, size, Bounds, FontWeight, Hsla};
use und_core::layout_parts::{
    Box3, PartsScene, BRIDGE_HEIGHT, BRIDGE_WIDTH, GAP, GROUND_THICKNESS,
};

/// Between the blocks of the plain project, as on a slab.
const BLOCK_GAP: f32 = 18.0;
use crate::theme::ThemeMode;
use und_core::layout_stack::StackProjection;

use crate::anim::motion::{ease_in_out_sine, span};
use crate::canvas::draw::shape::Pt;
use crate::canvas::draw::Faces;
use crate::canvas::parts_frame::{
    build_frame, mix, DrawOp, FrameInput, FrameView, Measure, PartsColors, PartsMode, PartsWords,
    Thing, FIRST_CAMERA,
};

pub const EMPTY_FOLDER: &str = "an empty folder";
pub const TO_AGENT: &str = "your code, as text";
pub const FROM_AGENT: &str = "its answer";
pub const CHECKS: &str = "und checks every line of it against the map";
pub const NOT_READ_ONLY: &str = "und can't stop this program from changing your files";
pub const SPENDS_NOTHING: &str =
    "und shows the exact map, read from the code, and spends no tokens";

/// The size of every word of the picture: the quiet size of the screen.
pub const WORDS_SIZE: f32 = 16.0;
const WORDS_HEIGHT: f32 = 23.0;
/// Words on a block are in the code font, as the block names are.
const TAG_HEIGHT: f32 = 26.0;
const TAG_PAD: f32 = 11.0;
/// How far a tag stands off its bridge, on screen.
const TAG_OFF: f32 = 22.0;
const DOT: f32 = 4.0;
/// The largest scale of the picture: it stays small.
const MOST_SCALE: f32 = 1.1;

/// Who the block stands for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Runs {
    /// A known agent, by its name.
    Agent(String),
    /// Another command: its program's file name.
    Command(String),
    /// Still looking for agents: the block is an outline.
    Looking,
    /// No agent: no block, no bridge.
    Nobody,
}

/// What a drawing command is part of, for the tests.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Piece {
    Project,
    Ground,
    GroundName,
    Block,
    BlockName,
    /// Bridge 0 goes to the agent, bridge 1 comes back.
    Bridge(u8),
    Tag(u8),
    Light,
    /// The note on the returning bridge, the gold note on the block, or
    /// the note on the project when no agent runs.
    Note,
}

pub struct RunsInput<'a> {
    /// The project's exact picture and its words; `None` draws three
    /// plain blocks.
    pub project: Option<(&'a PartsScene, &'a PartsWords)>,
    pub runs: &'a Runs,
    pub colors: &'a PartsColors,
    pub mode: ThemeMode,
    /// Where the picture may go, on screen.
    pub room: Bounds<f32>,
    /// Seconds since the screen appeared.
    pub t: f32,
    pub reduce_motion: bool,
}

pub struct RunsPicture {
    pub ops: Vec<DrawOp>,
    pub pieces: Vec<Piece>,
}

/// The plain project when none is open: one ground with three blocks.
fn plain_project() -> (Box3, Vec<Box3>) {
    let ground = Box3 {
        x: 0.0,
        y: -GROUND_THICKNESS,
        z: 0.0,
        width: 3.0 * 44.0 + 4.0 * BLOCK_GAP,
        height: GROUND_THICKNESS,
        depth: 88.0 + 2.0 * BLOCK_GAP,
    };
    let blocks = [26.0, 50.0, 38.0]
        .iter()
        .enumerate()
        .map(|(k, &height)| Box3 {
            x: BLOCK_GAP + k as f32 * (44.0 + BLOCK_GAP),
            y: 0.0,
            z: BLOCK_GAP,
            width: 44.0,
            height,
            depth: 88.0,
        })
        .collect();
    (ground, blocks)
}

/// A place on the floor, `(x, z)`.
type Floor = (f32, f32);

/// The way to the right on screen, along the floor: `x` up and `z` down
/// by as much, so a bridge along it stays level in the picture.
const RIGHT: Floor = (
    std::f32::consts::FRAC_1_SQRT_2,
    -std::f32::consts::FRAC_1_SQRT_2,
);
/// Across it, up the screen.
const ACROSS: Floor = (
    std::f32::consts::FRAC_1_SQRT_2,
    std::f32::consts::FRAC_1_SQRT_2,
);

fn step(at: Floor, way: Floor, by: f32) -> Floor {
    (at.0 + way.0 * by, at.1 + way.1 * by)
}

/// The agent's side, in the project's coordinates: its ground and block
/// to the right of the project's rightmost corner, and the two bridges
/// from the project's edges to the block, level on screen.
struct Folder {
    ground: Box3,
    block: Box3,
    /// Each from the project's edge to the side of the block.
    bridges: [(Floor, Floor); 2],
}

impl Folder {
    /// `corner`: the project's rightmost corner on screen, the corner of
    /// a ground at its largest `x` and smallest `z`. `side`: the block's.
    /// `gap`: from the corner to the folder's ground.
    fn of(corner: Floor, side: f32, gap: f32) -> Self {
        let lane = (side * 0.18).max(BRIDGE_WIDTH * 1.5);
        let margin = 30.0;
        let ground_side = side + 2.0 * margin;
        // The block's middle, on the level line through the corner.
        let half_diagonal = ground_side * std::f32::consts::FRAC_1_SQRT_2;
        let middle = step(corner, RIGHT, gap + half_diagonal);
        let ground = Box3 {
            x: middle.0 - ground_side / 2.0,
            y: -GROUND_THICKNESS,
            z: middle.1 - ground_side / 2.0,
            width: ground_side,
            height: GROUND_THICKNESS,
            depth: ground_side,
        };
        let block = Box3 {
            x: middle.0 - side / 2.0,
            y: 0.0,
            z: middle.1 - side / 2.0,
            width: side,
            height: 38.0,
            depth: side,
        };
        // Each lane leaves the project where its line crosses the edge of
        // the corner's ground: the upper lane at the ground's largest `x`,
        // the lower one at its smallest `z`.
        let s2 = std::f32::consts::SQRT_2;
        // They start a little inside it, on its top.
        let into = -18.0;
        // A lane meets the block's side this far before its middle: the
        // square block is a diamond along these ways.
        let short = side * std::f32::consts::FRAC_1_SQRT_2 - lane;
        let upper = (
            step((corner.0, corner.1 + s2 * lane), RIGHT, into),
            step(step(middle, ACROSS, lane), RIGHT, -short),
        );
        let lower = (
            step((corner.0 - s2 * lane, corner.1), RIGHT, into),
            step(step(middle, ACROSS, -lane), RIGHT, -short),
        );
        // To the agent on the upper lane, back on the lower one.
        Folder {
            ground,
            block,
            bridges: [upper, lower],
        }
    }

    fn boxes(&self) -> Vec<Box3> {
        vec![self.ground, self.block]
    }

    /// The point `share` of the way along bridge `n`'s open part, from
    /// the project to the block's side, on its top.
    fn along(&self, n: usize, share: f32) -> (f32, f32, f32) {
        let (from, to) = self.bridges[n];
        let length = (to.0 - from.0).hypot(to.1 - from.1);
        let p = step(from, RIGHT, length * share);
        (p.0, BRIDGE_HEIGHT, p.1)
    }
}

/// A level bridge from `from` to `to` on the floor: its top and the side
/// toward the viewer.
fn bar_ops(
    ops: &mut Vec<DrawOp>,
    view: &FrameView,
    (from, to): (Floor, Floor),
    faces: Faces,
    what: Thing,
) {
    let (dx, dz) = (to.0 - from.0, to.1 - from.1);
    let length = dx.hypot(dz).max(1e-3);
    let across = (-dz / length, dx / length);
    // The side toward the viewer is the nearer one: smaller x + z.
    let near = if across.0 + across.1 < 0.0 { 1.0 } else { -1.0 };
    let half = BRIDGE_WIDTH / 2.0;
    let (y0, y1) = (0.0, BRIDGE_HEIGHT);
    let at = |p: Floor, side: f32, y: f32| {
        view.at(
            p.0 + across.0 * half * side,
            y,
            p.1 + across.1 * half * side,
        )
    };
    ops.push(DrawOp::Polygon {
        points: vec![
            at(from, near, y1),
            at(to, near, y1),
            at(to, near, y0),
            at(from, near, y0),
        ],
        fill: faces.left,
        edge: Some(faces.edge),
        what,
    });
    ops.push(DrawOp::Polygon {
        points: vec![
            at(from, 1.0, y1),
            at(to, 1.0, y1),
            at(to, -1.0, y1),
            at(from, -1.0, y1),
        ],
        fill: faces.top,
        edge: Some(faces.edge),
        what,
    });
}

/// The screen box around the corners of `boxes` under `projection`, at
/// scale 1, around `middle`.
fn extent(projection: &StackProjection, middle: (f32, f32), boxes: &[Box3]) -> Bounds<f32> {
    let (mut low_x, mut low_y) = (f32::MAX, f32::MAX);
    let (mut high_x, mut high_y) = (f32::MIN, f32::MIN);
    for b in boxes {
        for (x, y, z) in b.corners() {
            let (px, py) = projection.project(x - middle.0, y, z - middle.1);
            low_x = low_x.min(px);
            high_x = high_x.max(px);
            low_y = low_y.min(py);
            high_y = high_y.max(py);
        }
    }
    Bounds {
        origin: point(low_x, low_y),
        size: size(high_x - low_x, high_y - low_y),
    }
}

/// The three visible faces of `b`, as the exact picture draws a box.
fn box_ops(ops: &mut Vec<DrawOp>, view: &FrameView, b: &Box3, faces: Faces, what: Thing) {
    let (x0, x1) = (b.x, b.x + b.width);
    let (y0, y1) = (b.y, b.y + b.height);
    let (z0, z1) = (b.z, b.z + b.depth);
    let at = |x, y, z| view.at(x, y, z);
    let side_x = if view.projection.sees_low_x() { x0 } else { x1 };
    let side_z = if view.projection.sees_low_z() { z0 } else { z1 };
    for (points, fill) in [
        (
            vec![
                at(side_x, y1, z0),
                at(side_x, y1, z1),
                at(side_x, y0, z1),
                at(side_x, y0, z0),
            ],
            faces.left,
        ),
        (
            vec![
                at(x0, y1, side_z),
                at(x1, y1, side_z),
                at(x1, y0, side_z),
                at(x0, y0, side_z),
            ],
            faces.right,
        ),
        (
            vec![
                at(x0, y1, z0),
                at(x1, y1, z0),
                at(x1, y1, z1),
                at(x0, y1, z1),
            ],
            faces.top,
        ),
    ] {
        ops.push(DrawOp::Polygon {
            points,
            fill,
            edge: Some(faces.edge),
            what,
        });
    }
}

/// The outline of `b` on screen: its silhouette and its roof.
fn outline_ops(ops: &mut Vec<DrawOp>, view: &FrameView, b: &Box3, color: Hsla) {
    let c: Vec<Pt> = b
        .corners()
        .iter()
        .map(|&(x, y, z)| view.at(x, y, z))
        .collect();
    // Corners: 0 (x0,y0,z0) 1 (x1,y0,z0) 2 (x0,y1,z0) 3 (x1,y1,z0)
    // 4 (x0,y0,z1) 5 (x1,y0,z1) 6 (x0,y1,z1) 7 (x1,y1,z1).
    let silhouette = vec![c[1], c[0], c[4], c[6], c[7], c[3]];
    ops.push(DrawOp::Ring {
        points: silhouette,
        width: 1.5,
        color,
        what: Thing::TopLine,
    });
    ops.push(DrawOp::Ring {
        points: vec![c[2], c[3], c[7], c[6]],
        width: 1.0,
        color,
        what: Thing::TopLine,
    });
    ops.push(DrawOp::Line {
        from: c[2],
        to: c[0],
        width: 1.0,
        color,
        what: Thing::TopLine,
    });
}

/// The dim look of the project, as on the first screen's small pictures.
fn dim_faces(faces: Faces, colors: &PartsColors, mode: ThemeMode) -> Faces {
    let dim = |c: Hsla| crate::canvas::ways_in::dim(c, colors.web_app, mode);
    Faces {
        top: dim(faces.top),
        left: dim(faces.left),
        right: dim(faces.right),
        edge: colors.tag_edge,
    }
}

fn plain_text(text: &str, at: Pt, color: Hsla, mono: bool) -> DrawOp {
    DrawOp::Text {
        text: text.to_string(),
        at,
        size: WORDS_SIZE,
        line_height: WORDS_HEIGHT,
        color,
        weight: FontWeight::NORMAL,
        mono,
        halo: None,
        what: Thing::TopLine,
    }
}

/// The light on a bridge: the same glow as on the request bridges.
fn light_ops(ops: &mut Vec<DrawOp>, center: Pt, strength: f32, colors: &PartsColors) {
    for (rx, ry, tint, alpha) in [
        (10.0, 6.5, colors.light, 0.18),
        (6.0, 3.9, colors.light, 0.35),
        (3.5, 2.3, mix(colors.light, colors.white, 0.6), 0.6),
        (1.9, 1.3, colors.white, 0.95),
    ] {
        ops.push(DrawOp::Ellipse {
            center,
            rx,
            ry,
            color: tint.opacity(alpha * strength),
            what: Thing::Light(0),
        });
    }
}

/// When the light starts, and how long one trip takes.
const LIGHT_START: f32 = 2.4;
const LIGHT_TRIP: f32 = 1.4;
const LIGHT_PAUSE: f32 = 0.3;

/// Where the light is: on which bridge (0 out, 1 back), how far along
/// from the project, and how strong. `None` between trips and with less
/// motion.
pub fn light_at(t: f32, reduce_motion: bool) -> Option<(u8, f32, f32)> {
    if reduce_motion || t < LIGHT_START {
        return None;
    }
    let period = 2.0 * (LIGHT_TRIP + LIGHT_PAUSE) + 0.6;
    let u = (t - LIGHT_START).rem_euclid(period);
    let (bridge, q) = if u < LIGHT_TRIP {
        (0, u / LIGHT_TRIP)
    } else if (LIGHT_TRIP + LIGHT_PAUSE..2.0 * LIGHT_TRIP + LIGHT_PAUSE).contains(&u) {
        (1, (u - LIGHT_TRIP - LIGHT_PAUSE) / LIGHT_TRIP)
    } else {
        return None;
    };
    let along = ease_in_out_sine(q);
    let from_project = if bridge == 0 { along } else { 1.0 - along };
    Some((
        bridge,
        from_project,
        (std::f32::consts::PI * q).sin().powf(0.7),
    ))
}

/// Draws the picture. Nothing when the room is too small for it.
pub fn build_runs(input: &RunsInput, measure: &dyn Measure) -> RunsPicture {
    let mut ops: Vec<DrawOp> = Vec::new();
    let mut pieces: Vec<Piece> = Vec::new();
    let colors = input.colors;
    let room = input.room;
    let room_w = room.size.width;
    let room_h = room.size.height;
    if room_w < 200.0 || room_h < 120.0 {
        return RunsPicture { ops, pieces };
    }
    let projection = StackProjection::new(FIRST_CAMERA.turn, FIRST_CAMERA.tilt);
    let arrive = if input.reduce_motion {
        1.0
    } else {
        crate::anim::ease_out_cubic(span(input.t, 1.3, 0.6))
    };

    // The project's boxes, and the edge the bridges leave from: the side
    // of its nearest ground toward the viewer.
    let (project_boxes, near, middle) = match input.project {
        Some((scene, _)) => {
            let boxes: Vec<Box3> = scene.items().into_iter().map(|i| scene.area(i)).collect();
            let near = scene
                .grounds
                .iter()
                .map(|g| g.area)
                .max_by(|a, b| (a.x + a.width - a.z).total_cmp(&(b.x + b.width - b.z)))
                .unwrap_or_else(|| scene.bounds());
            (boxes, near, scene.middle())
        }
        None => {
            let (ground, blocks) = plain_project();
            let mut boxes = vec![ground];
            boxes.extend(blocks);
            (boxes, ground, (ground.width / 2.0, ground.depth / 2.0))
        }
    };
    let whole = project_boxes
        .iter()
        .copied()
        .reduce(|a, b| {
            let x0 = a.x.min(b.x);
            let z0 = a.z.min(b.z);
            Box3 {
                x: x0,
                y: 0.0,
                z: z0,
                width: (a.x + a.width).max(b.x + b.width) - x0,
                height: a.height.max(b.height),
                depth: (a.z + a.depth).max(b.z + b.depth) - z0,
            }
        })
        .unwrap_or(near);
    let shows_folder = *input.runs != Runs::Nobody;
    // The block is as wide as its name needs at the scale that fits, so
    // work the scale out twice.
    let name = match input.runs {
        Runs::Agent(name) | Runs::Command(name) => name.as_str(),
        _ => "",
    };
    let name_w = measure.width(name, WORDS_SIZE, FontWeight::NORMAL, true);
    let corner = (near.x + near.width, near.z);
    let tags_w = [TO_AGENT, FROM_AGENT]
        .iter()
        .map(|words| measure.width(words, WORDS_SIZE, FontWeight::NORMAL, true) + 2.0 * TAG_PAD)
        .fold(0.0, f32::max);
    let mut side = 130.0;
    let mut gap = GAP;
    let mut scale = 1.0;
    let mut view_at = (0.0, 0.0);
    // Room kept beside the picture for the words: the folder's name below
    // it, a note to its right.
    let words_room = (24.0, WORDS_HEIGHT + 16.0);
    for _ in 0..4 {
        let folder = Folder::of(corner, side, gap);
        let mut all = project_boxes.clone();
        if shows_folder {
            all.extend(folder.boxes());
        }
        let seen = extent(&projection, middle, &all);
        let fit_w = room_w - 2.0 * words_room.0;
        let fit_h = room_h - words_room.1;
        scale = (fit_w / seen.size.width)
            .min(fit_h / seen.size.height)
            .min(MOST_SCALE);
        // The picture's middle at the room's middle, a little up for the
        // folder's name.
        let mid_x = room.origin.x + room_w / 2.0;
        let mid_y = room.origin.y + fit_h / 2.0;
        let seen_mid = (
            seen.origin.x + seen.size.width / 2.0,
            seen.origin.y + seen.size.height / 2.0,
        );
        view_at = (mid_x - seen_mid.0 * scale, mid_y - seen_mid.1 * scale);
        // A square roof seen from this camera is a diamond: its middle
        // band of one line of words is this wide.
        let band = 1.414 * side * scale - 2.0 * (WORDS_HEIGHT / 2.0) / 0.577;
        let wants = name_w + 2.0 * TAG_PAD;
        // The bridges are long enough on screen for their tags.
        let gap_wants = (tags_w + 80.0) / scale;
        if !shows_folder || (band >= wants || name.is_empty()) && gap >= gap_wants * 0.98 {
            break;
        }
        if !name.is_empty() && band < wants {
            side = (wants + 2.0 * (WORDS_HEIGHT / 2.0) / 0.577) / (1.414 * scale);
        }
        gap = gap_wants;
    }
    let view = FrameView {
        projection,
        left: view_at.0,
        top: view_at.1,
        scale,
        middle,
    };

    // The project, dim.
    match input.project {
        Some((scene, words)) => ops.extend(project_ops(scene, words, &view, input, measure)),
        None => {
            let (ground, blocks) = plain_project();
            box_ops(
                &mut ops,
                &view,
                &ground,
                dim_faces(colors.ground, colors, input.mode),
                Thing::TopLine,
            );
            // Farthest first: the block with the largest `x`.
            for block in blocks.iter().rev() {
                box_ops(
                    &mut ops,
                    &view,
                    block,
                    dim_faces(colors.sends, colors, input.mode),
                    Thing::TopLine,
                );
            }
        }
    }
    fade(&mut ops, arrive);
    pieces.resize(ops.len(), Piece::Project);

    if !shows_folder {
        // The note on the project: und spends nothing.
        let dot = view.at(middle.0, whole.height, middle.1);
        let text_w = measure.width(SPENDS_NOTHING, WORDS_SIZE, FontWeight::NORMAL, false);
        let seen = extent(&projection, middle, &project_boxes);
        let right = view_at.0 + (seen.origin.x + seen.size.width) * scale;
        let to = point(
            (right + 40.0).min(room.origin.x + room_w - text_w - 4.0),
            dot.y - 40.0,
        );
        note_ops(
            &mut ops,
            dot,
            to,
            SPENDS_NOTHING,
            colors.text,
            colors,
            arrive,
        );
        pieces.resize(ops.len(), Piece::Note);
        return RunsPicture { ops, pieces };
    }

    let right_edge = room.origin.x + room_w;
    let folder = Folder::of(corner, side, gap);
    // The empty folder's ground, and its quiet name below its near corner.
    box_ops(
        &mut ops,
        &view,
        &folder.ground,
        faded_faces(colors.ground, arrive),
        Thing::TopLine,
    );
    pieces.resize(ops.len(), Piece::Ground);
    let g = folder.ground;
    let right_corner = view.at(g.x + g.width, g.y, g.z);
    ops.push(plain_text(
        EMPTY_FOLDER,
        point(right_corner.x + 14.0, right_corner.y - WORDS_HEIGHT / 2.0),
        colors.text_quiet.opacity(arrive),
        false,
    ));
    pieces.resize(ops.len(), Piece::GroundName);

    // The two bridges, then the block they meet.
    for (n, bridge) in folder.bridges.iter().enumerate() {
        bar_ops(
            &mut ops,
            &view,
            *bridge,
            faded_faces(colors.bridge, arrive),
            Thing::Bridge(n),
        );
        pieces.resize(ops.len(), Piece::Bridge(n as u8));
    }
    let lit = Faces {
        top: mix(colors.accent, colors.white, 0.4),
        left: mix(colors.accent, colors.canvas, 0.25),
        right: mix(colors.accent, colors.canvas, 0.45),
        edge: colors.white.opacity(0.3),
    };
    let b = folder.block;
    match input.runs {
        Runs::Looking => {
            outline_ops(&mut ops, &view, &b, colors.text_quiet.opacity(0.8 * arrive));
            pieces.resize(ops.len(), Piece::Block);
        }
        _ => {
            box_ops(
                &mut ops,
                &view,
                &b,
                faded_faces(lit, arrive),
                Thing::TopLine,
            );
            pieces.resize(ops.len(), Piece::Block);
            let roof = view.at(b.x + b.width / 2.0, b.y + b.height, b.z + b.depth / 2.0);
            ops.push(DrawOp::Text {
                text: name.to_string(),
                at: point(roof.x - name_w / 2.0, roof.y - WORDS_HEIGHT / 2.0),
                size: WORDS_SIZE,
                line_height: WORDS_HEIGHT,
                color: colors.canvas.opacity(arrive),
                weight: FontWeight::NORMAL,
                mono: true,
                halo: None,
                what: Thing::TopLine,
            });
            pieces.resize(ops.len(), Piece::BlockName);
        }
    }

    // The light: out on bridge 0, back on bridge 1.
    let along = |n: usize, from_project: f32| {
        let (x, y, z) = folder.along(n, from_project);
        view.at(x, y, z)
    };
    if let Some((n, from_project, strength)) = light_at(input.t, input.reduce_motion) {
        light_ops(
            &mut ops,
            along(usize::from(n), from_project),
            strength * arrive,
            colors,
        );
        pieces.resize(ops.len(), Piece::Light);
    }

    // The tags: above the far bridge, below the near one.
    for (n, words) in [TO_AGENT, FROM_AGENT].into_iter().enumerate() {
        let w = measure.width(words, WORDS_SIZE, FontWeight::NORMAL, true) + 2.0 * TAG_PAD;
        let at = along(n, if n == 0 { 0.5 } else { 0.32 });
        let y = if n == 0 {
            at.y - TAG_OFF - TAG_HEIGHT
        } else {
            at.y + TAG_OFF
        };
        let bounds = Bounds {
            origin: point(at.x - w / 2.0, y),
            size: size(w, TAG_HEIGHT),
        };
        ops.push(DrawOp::Rect {
            bounds,
            radius: TAG_HEIGHT / 2.0,
            fill: colors.tag_fill.opacity(arrive),
            border: Some(colors.tag_edge.opacity(arrive)),
            what: Thing::Tag(n),
        });
        ops.push(DrawOp::Text {
            text: words.to_string(),
            at: point(
                at.x - w / 2.0 + TAG_PAD,
                y + (TAG_HEIGHT - WORDS_HEIGHT) / 2.0,
            ),
            size: WORDS_SIZE,
            line_height: WORDS_HEIGHT,
            color: colors.text_quiet.opacity(arrive),
            weight: FontWeight::NORMAL,
            mono: true,
            halo: None,
            what: Thing::Tag(n),
        });
        pieces.resize(ops.len(), Piece::Tag(n as u8));
    }

    // The note on the returning bridge, near the block: its words go
    // below it, right of the tag.
    let dot = along(1, 0.74);
    let text_w = measure.width(CHECKS, WORDS_SIZE, FontWeight::NORMAL, false);
    let to = point(
        (dot.x + 24.0).min(right_edge - text_w),
        dot.y + TAG_OFF + TAG_HEIGHT + 30.0,
    );
    note_ops(&mut ops, dot, to, CHECKS, colors.text, colors, arrive);
    pieces.resize(ops.len(), Piece::Note);

    // Another command: und cannot make it read only.
    if matches!(input.runs, Runs::Command(_)) {
        let dot = view.at(b.x + b.width * 0.8, b.y + b.height, b.z + b.depth * 0.8);
        let top = view.at(b.x + b.width, b.y + b.height, b.z + b.depth);
        let text_w = measure.width(NOT_READ_ONLY, WORDS_SIZE, FontWeight::NORMAL, false);
        let to = point(
            (dot.x + 24.0).min(right_edge - text_w),
            top.y - 30.0 - WORDS_HEIGHT,
        );
        note_ops(
            &mut ops,
            dot,
            to,
            NOT_READ_ONLY,
            colors.warning,
            colors,
            arrive,
        );
        pieces.resize(ops.len(), Piece::Note);
    }
    RunsPicture { ops, pieces }
}

fn faded_faces(faces: Faces, alpha: f32) -> Faces {
    Faces {
        top: faces.top.opacity(alpha),
        left: faces.left.opacity(alpha),
        right: faces.right.opacity(alpha),
        edge: faces.edge.opacity(alpha),
    }
}

fn fade(ops: &mut [DrawOp], alpha: f32) {
    if alpha >= 1.0 {
        return;
    }
    for op in ops {
        match op {
            DrawOp::Polygon { fill, edge, .. } => {
                *fill = fill.opacity(fill.a * alpha);
                *edge = edge.map(|e| e.opacity(e.a * alpha));
            }
            DrawOp::Line { color, .. }
            | DrawOp::Ring { color, .. }
            | DrawOp::Ellipse { color, .. }
            | DrawOp::Text { color, .. } => *color = color.opacity(color.a * alpha),
            _ => {}
        }
    }
}

/// A note: a dot on the thing, a thin line, and one line of words whose
/// left end the line reaches.
fn note_ops(
    ops: &mut Vec<DrawOp>,
    dot: Pt,
    words_at: Pt,
    words: &str,
    color: Hsla,
    colors: &PartsColors,
    alpha: f32,
) {
    let middle = point(words_at.x - 6.0, words_at.y + WORDS_HEIGHT / 2.0);
    let end = if words_at.x > dot.x {
        middle
    } else {
        point(words_at.x + 40.0, words_at.y)
    };
    ops.push(DrawOp::Line {
        from: dot,
        to: end,
        width: 1.0,
        color: colors.note_line.opacity(colors.note_line.a * alpha),
        what: Thing::TopLine,
    });
    ops.push(DrawOp::Ellipse {
        center: dot,
        rx: DOT,
        ry: DOT,
        color: colors.text.opacity(alpha),
        what: Thing::TopLine,
    });
    ops.push(plain_text(words, words_at, color.opacity(alpha), false));
}

/// The project's exact picture with this view, dim, as the first screen
/// draws its small pictures.
fn project_ops(
    scene: &PartsScene,
    words: &PartsWords,
    view: &FrameView,
    input: &RunsInput,
    measure: &dyn Measure,
) -> Vec<DrawOp> {
    // `build_frame` fits the picture to its room itself; a camera with
    // the right zoom and pan makes its view this one.
    let room = (input.room.size.width, input.room.size.height);
    let Some(base) = FrameView::framed(scene, FIRST_CAMERA, room, true, None) else {
        return Vec::new();
    };
    let origin = (input.room.origin.x, input.room.origin.y);
    let zoom = view.scale / base.scale;
    let center_x = (room.0 / 2.0 - base.left) / base.scale;
    let center_y = (room.1 / 2.0 - base.top) / base.scale;
    let camera = crate::canvas::stack::StackCamera {
        zoom,
        pan_x: view.left - origin.0 - (room.0 / 2.0 - center_x * view.scale),
        pan_y: view.top - origin.1 - (room.1 / 2.0 - center_y * view.scale),
        ..FIRST_CAMERA
    };
    let frame = build_frame(
        &FrameInput {
            scene,
            words,
            camera,
            colors: input.colors,
            size: room,
            t: 30.0,
            reduce_motion: true,
            pointer: None,
            press: None,
            follow: [None; 3],
            mode: PartsMode {
                bare: true,
                ..PartsMode::default()
            },
        },
        measure,
    );
    frame
        .ops
        .into_iter()
        .map(|op| {
            let op = crate::canvas::ways_in::moved(op, point(origin.0, origin.1));
            match op {
                DrawOp::Polygon {
                    points,
                    fill,
                    edge,
                    what,
                } => DrawOp::Polygon {
                    points,
                    fill: crate::canvas::ways_in::dim(fill, input.colors.web_app, input.mode),
                    edge: edge.map(|_| input.colors.tag_edge.opacity(fill.a)),
                    what,
                },
                other => other,
            }
        })
        .collect()
}
