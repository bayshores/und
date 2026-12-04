//! The three looks of the picture by feature (board B5): strips, islands
//! and the building. The recipe's `arrangement` chooses one
//! (`feature_scene`); `und_core` places the boxes of each, and the frame
//! (`parts_frame.rs`) draws them all like any picture of grounds, slabs,
//! blocks and bridges. What differs between the looks is here:
//!
//! - On islands and on the building, web app and server code stand on one
//!   ground, so a block takes its color from its slab's side, and the
//!   parts are not named below the grounds.
//! - On the building a function is a window: a thin box standing out of a
//!   floor's front face. Its name is written on that face, and a warning
//!   points at it there.
//! - The building's floors are named beside it, at the left, one name per
//!   floor in one column, as the Stack names its floors.
//! - Under the mark line, one plain sentence says what the picture leaves
//!   out, when it leaves anything out.
//!
//! Like `parts_frame.rs`, everything here is worked out without a window.

use gpui::{point, Bounds, FontWeight};
use und_core::explain::{Arrangement, Explained, Feature};
use und_core::layout_building::{build_feature_building, WINDOW_DEPTH};
use und_core::layout_features::{build_feature_areas, build_feature_strips};
use und_core::layout_islands::build_feature_islands;
use und_core::layout_parts::{BlockRef, Box3, GroundSide, PartsScene};
use und_core::requests::Requests;
use und_core::view::GraphIndex;

use crate::canvas::draw::shape::Pt;
use crate::canvas::parts_features::{self as features, FeatureWords, SaidWarning, NAME_SIZE};
use crate::canvas::parts_follow::{StopOn, Way};
use crate::canvas::parts_frame::{DrawOp, FrameView, Measure, PartsColors, Piece, Thing};

/// The picture by feature of `explained`, in the look its recipe says:
/// strips (areas for a project with no server), islands or the building.
/// A look that does not fit the project, or gives an empty picture, falls
/// back to strips. Returns the look it is drawn in. `name_depth` gives each feature's name its room on
/// strips and islands; the building names its floors beside it, so it
/// needs none.
pub fn feature_scene(
    index: &GraphIndex,
    requests: &Requests,
    explained: &Explained,
    name_depth: &dyn Fn(&Feature) -> f32,
) -> (Arrangement, PartsScene) {
    let look = explained.recipe.arrangement;
    let built = match look {
        Arrangement::Strips => None,
        Arrangement::Islands => build_feature_islands(index, requests, explained, name_depth).ok(),
        Arrangement::Building => build_feature_building(index, explained, &|_| 0.0).ok(),
    };
    pick(look, built, || {
        build_feature_strips(index, requests, explained, name_depth)
            .unwrap_or_else(|_| build_feature_areas(index, explained, name_depth))
    })
}

/// `built` in `look`, or `strips` when it did not fit (`None`) or came
/// out empty.
fn pick(
    look: Arrangement,
    built: Option<PartsScene>,
    strips: impl FnOnce() -> PartsScene,
) -> (Arrangement, PartsScene) {
    match built.filter(|scene| !scene.grounds.is_empty()) {
        Some(scene) => (look, scene),
        None => (Arrangement::Strips, strips()),
    }
}

/// `true` for a picture by feature laid out as a building: its functions
/// are windows.
pub fn is_building(scene: &PartsScene) -> bool {
    scene.grounds.iter().any(|ground| {
        ground.feature.is_some()
            && ground
                .slabs
                .iter()
                .flat_map(|slab| &slab.blocks)
                .any(|block| is_window(&block.area))
    })
}

/// `true` for a window of the building: a box no deeper than a window
/// along `x` or `z`.
pub fn is_window(area: &Box3) -> bool {
    area.width <= WINDOW_DEPTH + 1e-3 || area.depth <= WINDOW_DEPTH + 1e-3
}

/// The camera turn (in degrees) that faces the left (`-x`) front face of
/// the building while keeping the right (`-z`) face visible.
pub const WALK_LEFT_FACE_TURN: f32 = 70.0;
/// The camera turn (in degrees) that faces the right (`-z`) front face of
/// the building while keeping the left (`-x`) face visible.
pub const WALK_RIGHT_FACE_TURN: f32 = 20.0;

/// `true` when window `a` sits on the building's left (`-x`) front face.
fn window_on_left_face(area: &Box3) -> bool {
    area.width <= WINDOW_DEPTH + 1e-3
}

/// `true` when two windows sit on the same front face of the building.
pub fn same_window_face(a: &Box3, b: &Box3) -> bool {
    is_window(a) && is_window(b) && window_on_left_face(a) == window_on_left_face(b)
}

/// The camera turn that faces the front of the building floor holding
/// `stop` of `way`, or `None` when `scene` is not a building or no stop
/// stands on a window.
pub fn walk_turn(scene: &PartsScene, way: &Way, stop: usize) -> Option<f32> {
    if !is_building(scene) {
        return None;
    }
    let area = match way.flag_on(stop) {
        StopOn::Block(at) => scene.block(at).area,
        StopOn::Slab(at) => scene.slab(at).area,
        StopOn::Nowhere => return None,
    };
    if !is_window(&area) {
        return None;
    }
    Some(if window_on_left_face(&area) {
        WALK_LEFT_FACE_TURN
    } else {
        WALK_RIGHT_FACE_TURN
    })
}

/// `false` where the parts are not named below the grounds: on a picture
/// by feature whose grounds hold both parts (islands, the building) or
/// stand for no part (areas). Strips keep the names of their two parts.
pub fn shows_part_names(scene: &PartsScene) -> bool {
    !features::by_feature(scene)
        || scene
            .grounds
            .iter()
            .any(|ground| ground.side == GroundSide::Answers)
}

/// The side whose color a block takes: its slab's.
pub fn block_side(scene: &PartsScene, at: BlockRef) -> GroundSide {
    scene.grounds[at.ground].slabs[at.slab].side
}

/// `true` when `E` shows the exact picture: a picture by feature with an
/// exact picture behind it. Strips and islands show it by their bridges;
/// a building has none, so `can_follow` (the exact picture has a request
/// to follow) tells.
pub fn shows_exact_key(scene: &PartsScene, can_follow: bool) -> bool {
    !features::areas_only(scene) || (is_building(scene) && can_follow)
}

/// The four corners of the face a window shows (the one away from its
/// floor), on the screen; `None` when the camera does not see that face.
fn window_face(view: &FrameView, a: &Box3) -> Option<[Pt; 4]> {
    let (y0, y1) = (a.y, a.y + a.height);
    if a.width <= WINDOW_DEPTH + 1e-3 {
        // On the floor's face at the smallest `x`.
        view.projection.sees_low_x().then(|| {
            [
                view.at(a.x, y1, a.z),
                view.at(a.x, y1, a.z + a.depth),
                view.at(a.x, y0, a.z + a.depth),
                view.at(a.x, y0, a.z),
            ]
        })
    } else {
        // On the floor's face at the smallest `z`.
        view.projection.sees_low_z().then(|| {
            [
                view.at(a.x, y1, a.z),
                view.at(a.x + a.width, y1, a.z),
                view.at(a.x + a.width, y0, a.z),
                view.at(a.x, y0, a.z),
            ]
        })
    }
}

/// Where a block's name is written: on its roof (`top` is the roof's
/// height), or for a window on the face it shows. `None` for a window
/// whose face the camera does not see.
pub fn name_face(view: &FrameView, a: &Box3, top: f32) -> Option<[Pt; 4]> {
    if is_window(a) {
        return window_face(view, a);
    }
    Some([
        view.at(a.x, top, a.z),
        view.at(a.x + a.width, top, a.z),
        view.at(a.x + a.width, top, a.z + a.depth),
        view.at(a.x, top, a.z + a.depth),
    ])
}

/// Where the line of a warning's note starts: on a strip or an island the
/// free end of its stub, on the building the window's face, near its
/// left end, clear of its name in the middle.
pub fn warning_dot(scene: &PartsScene, view: &FrameView, warning: &SaidWarning) -> Pt {
    let a = scene.block(warning.block).area;
    match is_window(&a).then(|| window_face(view, &a)).flatten() {
        Some(face) => {
            // The two ends of the face: corners 0 and 3, and 1 and 2.
            let ends = [
                point((face[0].x + face[3].x) / 2.0, (face[0].y + face[3].y) / 2.0),
                point((face[1].x + face[2].x) / 2.0, (face[1].y + face[2].y) / 2.0),
            ];
            let (near, far) = if ends[0].x <= ends[1].x {
                (ends[0], ends[1])
            } else {
                (ends[1], ends[0])
            };
            point(
                near.x + (far.x - near.x) * 0.1,
                near.y + (far.y - near.y) * 0.1,
            )
        }
        None => features::stub_dot(scene, view, warning),
    }
}

/// The stub of a warning, on a strip or an island. A window has none: the
/// note's line ends on its face.
pub fn stub_ops(
    ops: &mut Vec<DrawOp>,
    scene: &PartsScene,
    view: &FrameView,
    warning: &SaidWarning,
    colors: &PartsColors,
) {
    if !is_window(&scene.block(warning.block).area) {
        features::stub_ops(ops, scene, view, warning, 0, colors);
    }
}

/// Between a floor's name and the building, in pixels.
const NAME_GAP: f32 = 24.0;
/// The smallest size of a feature's name beside a floor or on an island,
/// in pixels.
const LEAST_NAME_SIZE: f32 = 16.0;

/// The features' names: lying on their strips or islands at the far end
/// (`parts_features::feature_name_ops`), or beside the building, one per
/// floor. `typed` is a name being typed in place of ground's. Returns
/// where each name is, by ground, for the clicks that walk a feature.
#[allow(clippy::too_many_arguments)]
pub fn feature_name_ops(
    ops: &mut Vec<DrawOp>,
    scene: &PartsScene,
    view: &FrameView,
    words: &FeatureWords,
    colors: &PartsColors,
    measure: &dyn Measure,
    typed: Option<(usize, &str)>,
    alpha: impl Fn(usize) -> f32,
) -> Vec<(usize, Bounds<f32>)> {
    if is_building(scene) {
        return floor_name_ops(ops, scene, view, words, colors, measure, typed, alpha);
    }
    let from = ops.len();
    let mut boxes =
        features::feature_name_ops(ops, scene, view, words, colors, measure, typed, alpha);
    if !shows_part_names(scene) {
        at_least_least_size(&mut ops[from..], &mut boxes, measure);
    }
    boxes
}

/// On islands, a feature's name is never smaller than
/// `LEAST_NAME_SIZE`: a name that grows keeps its top left corner, at the
/// far edge.
fn at_least_least_size(
    ops: &mut [DrawOp],
    boxes: &mut [(usize, Bounds<f32>)],
    measure: &dyn Measure,
) {
    for op in ops {
        if let DrawOp::Text {
            text,
            size,
            line_height,
            what: Thing::FeatureName(g),
            ..
        } = op
        {
            if *size < LEAST_NAME_SIZE {
                *line_height *= LEAST_NAME_SIZE / *size;
                *size = LEAST_NAME_SIZE;
                if let Some((_, area)) = boxes.iter_mut().find(|(n, _)| n == g) {
                    area.size = gpui::size(
                        measure.width(text, *size, FontWeight::BOLD, false),
                        *line_height,
                    );
                }
            }
        }
    }
}

/// Where a note's dot stands on a floor of the building (`a`): on the
/// corner at the right end of its right face, half way up, the side
/// across from the floor names. Its windows end a gap before the corner.
pub fn floor_dot(view: &FrameView, a: &Box3) -> Pt {
    view.at(a.x + a.width, a.y + a.height / 2.0, a.z)
}

/// Most a floor's name grows to, in pixels.
const MOST_NAME_SIZE: f32 = 26.0;

/// Each floor's name beside the building, at the left, in white bold, all
/// of one size: in one column, their right ends one gap left of the
/// building, each in the middle of its floor's height. The size grows
/// and shrinks with the picture, as the names on strips do, but never past
/// the height of the lowest floor on the screen or `MOST_NAME_SIZE`, nor
/// below `LEAST_NAME_SIZE`.
#[allow(clippy::too_many_arguments)]
fn floor_name_ops(
    ops: &mut Vec<DrawOp>,
    scene: &PartsScene,
    view: &FrameView,
    words: &FeatureWords,
    colors: &PartsColors,
    measure: &dyn Measure,
    typed: Option<(usize, &str)>,
    alpha: impl Fn(usize) -> f32,
) -> Vec<(usize, Bounds<f32>)> {
    const LINE: f32 = 1.3;
    // The left edge of the building and its windows, on the screen.
    let left = scene
        .items()
        .into_iter()
        .flat_map(|item| scene.area(item).corners())
        .map(|(x, y, z)| view.at(x, y, z).x)
        .fold(f32::MAX, f32::min);
    let right = left - NAME_GAP;
    // Each floor's height on the screen, at its leftmost corner.
    let floors: Vec<(usize, &Feature, Pt, Pt)> = scene
        .grounds
        .iter()
        .enumerate()
        .filter_map(|(g, ground)| {
            let feature = words.explained.features.get(ground.feature?)?;
            let a = ground.area;
            let (x, z) = [
                (a.x, a.z),
                (a.x + a.width, a.z),
                (a.x + a.width, a.z + a.depth),
                (a.x, a.z + a.depth),
            ]
            .into_iter()
            .min_by(|p, q| {
                view.at(p.0, a.y, p.1)
                    .x
                    .total_cmp(&view.at(q.0, a.y, q.1).x)
            })?;
            Some((
                g,
                feature,
                view.at(x, a.y, z),
                view.at(x, a.y + a.height, z),
            ))
        })
        .collect();
    let lowest = floors
        .iter()
        .map(|(_, _, low, high)| (low.y - high.y).abs())
        .fold(f32::MAX, f32::min);
    let size = (NAME_SIZE * view.scale)
        .min(lowest / LINE)
        .clamp(LEAST_NAME_SIZE, MOST_NAME_SIZE);
    let mut boxes = Vec::new();
    for (g, feature, low, high) in floors {
        let opacity = alpha(g);
        if opacity <= 0.0 {
            continue;
        }
        // A name being typed stands where the name stands; a name the
        // person gave is in the accent color, as on strips.
        let (name, color) = match typed {
            Some((at, text)) if at == g => (text.to_string(), colors.text),
            _ if features::renamed(feature) => (feature.name.to_lowercase(), colors.accent),
            _ => (feature.name.to_lowercase(), colors.text),
        };
        let width = measure.width(&name, size, FontWeight::BOLD, false);
        let at = point(right - width, (low.y + high.y) / 2.0 - size * LINE / 2.0);
        boxes.push((
            g,
            Bounds {
                origin: at,
                size: gpui::size(width, size * LINE),
            },
        ));
        ops.push(DrawOp::Text {
            text: name,
            at,
            size,
            line_height: size * LINE,
            color: color.opacity(opacity),
            weight: FontWeight::BOLD,
            mono: false,
            halo: None,
            what: Thing::FeatureName(g),
        });
    }
    boxes
}

/// `view`, made smaller and moved right where the building's floor
/// names would reach out of `across` (the left and right ends of the room
/// on the screen), so the names and the building fit in it side by side,
/// in its middle, with `right_room` pixels free at the building's right
/// (for the gold notes of board B6). Any other picture keeps `view`.
pub fn room_for_floor_names(
    mut view: FrameView,
    scene: &PartsScene,
    words: &FeatureWords,
    colors: &PartsColors,
    measure: &dyn Measure,
    across: (f32, f32),
    right_room: f32,
) -> FrameView {
    if !is_building(scene) {
        return view;
    }
    // The names keep a least size, so the room they need shrinks less
    // than the building: a few rounds find the scale.
    for _ in 0..6 {
        let mut probe = Vec::new();
        let names = feature_name_ops(
            &mut probe,
            scene,
            &view,
            words,
            colors,
            measure,
            None,
            |_| 1.0,
        );
        let (mut low, mut high) = (f32::MAX, f32::MIN);
        let (mut up, mut down) = (f32::MAX, f32::MIN);
        for (_, area) in &names {
            low = low.min(area.origin.x);
            high = high.max(area.origin.x + area.size.width);
        }
        for item in scene.items() {
            for (x, y, z) in scene.area(item).corners() {
                let at = view.at(x, y, z);
                low = low.min(at.x);
                high = high.max(at.x);
                up = up.min(at.y);
                down = down.max(at.y);
            }
        }
        // And room at the right, beside the building, as wide as asked.
        high += right_room;
        let room = across.1 - across.0;
        let k = (room / (high - low).max(1.0)).min(1.0);
        if k > 0.999 && low >= across.0 - 0.5 {
            // It fits: in the middle of the room.
            view.left += (across.0 + across.1) / 2.0 - (low + high) / 2.0;
            break;
        }
        // Smaller about the building's middle, then into the middle.
        let middle = ((low + high) / 2.0, (up + down) / 2.0);
        view.left = middle.0 - (middle.0 - view.left) * k;
        view.top = middle.1 - (middle.1 - view.top) * k;
        view.scale *= k;
        view.left += (across.0 + across.1) / 2.0 - middle.0;
    }
    view
}

/// How long a change of look takes, in seconds: the new look builds
/// (its grounds settle and its blocks rise) while the old one fades in
/// the first `LOOK_FADE` of it. The words around the picture, which the
/// new look says again word by word, stay all that time, until the new
/// ones are all there.
pub const LOOK_CHANGE: f32 = 3.0;
const LOOK_FADE: f32 = 0.6;

/// The old look's frame, `since` seconds into a change of look: its
/// boxes and their words fade out; the words around the picture (the top
/// line, the mark and the keys), which the new look says again, stay
/// until the new ones have come.
pub fn fading(old: Vec<DrawOp>, since: f32) -> Vec<DrawOp> {
    let k = 1.0 - crate::anim::ease_out_cubic((since / LOOK_FADE).clamp(0.0, 1.0));
    old.into_iter()
        .filter_map(|op| {
            let stays = matches!(
                op,
                DrawOp::Button { .. }
                    | DrawOp::Polygon {
                        what: Thing::KeyLens(_),
                        ..
                    }
                    | DrawOp::Line {
                        what: Thing::KeyLens(_),
                        ..
                    }
                    | DrawOp::Rect {
                        what: Thing::KeyLens(_),
                        ..
                    }
                    | DrawOp::Text {
                        what: Thing::TopLine
                            | Thing::Mark
                            | Thing::LeftOut
                            | Thing::KeyWords(_)
                            | Thing::KeyHint(_)
                            | Thing::PointerHint,
                        ..
                    }
            );
            if stays {
                return (since < LOOK_CHANGE).then_some(op);
            }
            if k <= 0.0 {
                return None;
            }
            Some(match op {
                DrawOp::Polygon {
                    points,
                    fill,
                    edge,
                    what,
                } => DrawOp::Polygon {
                    points,
                    fill: fill.opacity(k),
                    edge: edge.map(|e| e.opacity(k)),
                    what,
                },
                DrawOp::Line {
                    from,
                    to,
                    width,
                    color,
                    what,
                } => DrawOp::Line {
                    from,
                    to,
                    width,
                    color: color.opacity(k),
                    what,
                },
                DrawOp::Ring {
                    points,
                    width,
                    color,
                    what,
                } => DrawOp::Ring {
                    points,
                    width,
                    color: color.opacity(k),
                    what,
                },
                DrawOp::Ellipse {
                    center,
                    rx,
                    ry,
                    color,
                    what,
                } => DrawOp::Ellipse {
                    center,
                    rx,
                    ry,
                    color: color.opacity(k),
                    what,
                },
                DrawOp::Rect {
                    bounds,
                    radius,
                    fill,
                    border,
                    what,
                } => DrawOp::Rect {
                    bounds,
                    radius,
                    fill: fill.opacity(k),
                    border: border.map(|b| b.opacity(k)),
                    what,
                },
                DrawOp::Text {
                    text,
                    at,
                    size,
                    line_height,
                    color,
                    weight,
                    mono,
                    halo,
                    what,
                } => DrawOp::Text {
                    text,
                    at,
                    size,
                    line_height,
                    color: color.opacity(k),
                    weight,
                    mono,
                    halo: halo.map(|h| h.opacity(k)),
                    what,
                },
                DrawOp::StyledLine {
                    text,
                    runs,
                    at,
                    size,
                    line_height,
                    weight,
                    mono,
                    what,
                } => DrawOp::StyledLine {
                    text,
                    runs: runs
                        .into_iter()
                        .map(|(len, c)| (len, c.opacity(k)))
                        .collect(),
                    at,
                    size,
                    line_height,
                    weight,
                    mono,
                    what,
                },
                button @ DrawOp::Button { .. } => button,
                DrawOp::Image {
                    bounds,
                    radius,
                    alpha,
                    image,
                    what,
                } => DrawOp::Image {
                    bounds,
                    radius,
                    alpha: alpha * k,
                    image,
                    what,
                },
            })
        })
        .collect()
}

/// What the picture leaves out, as one plain sentence: "2 more features
/// and 3 requests are not shown here". `None` when it leaves nothing out.
pub fn left_out_pieces(scene: &PartsScene, colors: &PartsColors, size: f32) -> Option<Vec<Piece>> {
    let functions: usize = scene
        .grounds
        .iter()
        .filter(|ground| ground.feature.is_some())
        .map(|ground| {
            ground.left_out_functions
                + ground
                    .slabs
                    .iter()
                    .map(|slab| slab.left_out_functions)
                    .sum::<usize>()
        })
        .sum();
    let counted = |count: usize, one: &str, more: &str| match count {
        0 => None,
        1 => Some(one.to_string()),
        n => Some(format!("{n} {more}")),
    };
    let parts: Vec<String> = [
        counted(scene.left_out_features, "1 more feature", "more features"),
        counted(scene.left_out_bridges, "1 request", "requests"),
        counted(functions, "1 function", "functions"),
    ]
    .into_iter()
    .flatten()
    .collect();
    let one = parts.len() == 1
        && [scene.left_out_features, scene.left_out_bridges, functions].contains(&1);
    let list = match parts.as_slice() {
        [] => return None,
        [only] => only.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    };
    let verb = if one { "is" } else { "are" };
    Some(vec![Piece::plain(
        &format!("{list} {verb} not shown here"),
        colors.text,
        size,
    )])
}

/// Projects in each look, for the tests and the check pictures.
#[cfg(test)]
pub(crate) mod sample {
    use std::fs;
    use std::path::{Path, PathBuf};

    use und_core::explain::{apply_features, Arrangement, Note, NoteKind};
    use und_core::requests::requests_in_store;
    use und_core::store::Store;
    use und_core::view::GraphIndex;
    use und_core::{scan, ScanOptions};

    use crate::canvas::parts::{FeaturePicture, PartsPicture};

    /// A project of the tests.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum Project {
        /// `fixtures/webapp` with `good.json`; the agent also warns about
        /// `listScans`.
        Webapp,
        /// `fixtures/typescript`, a project with no server.
        Typescript,
        /// A web app with a server and this many features, one file each.
        Many(usize),
    }

    impl Project {
        pub fn name(self) -> String {
            match self {
                Project::Webapp => "webapp".to_string(),
                Project::Typescript => "typescript".to_string(),
                Project::Many(count) => count.to_string(),
            }
        }
    }

    /// A project in a look: its picture by feature, and whether its exact
    /// picture has a request to follow.
    pub struct InLook {
        pub features: FeaturePicture,
        pub can_follow: bool,
        /// The whole picture, as the app opens it, when the project has
        /// an exact picture.
        pub whole: Option<PartsPicture>,
    }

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

    /// Writes `project` into `root` and gives the agent's answer for it,
    /// with the recipe's arrangement `look`.
    fn write(project: Project, root: &Path, look: &str) -> String {
        let answers = repository().join("crates/core/tests/explain");
        let with_look = |answer: String| {
            let mut value: serde_json::Value = serde_json::from_str(&answer).unwrap();
            value
                .as_object_mut()
                .unwrap()
                .entry("recipe")
                .or_insert_with(|| serde_json::json!({}))["arrangement"] = look.into();
            value.to_string()
        };
        match project {
            Project::Webapp => {
                copy_folder(&repository().join("fixtures/webapp"), root);
                with_look(fs::read_to_string(answers.join("good.json")).unwrap())
            }
            Project::Typescript => {
                copy_folder(&repository().join("fixtures/typescript"), root);
                with_look(fs::read_to_string(answers.join("typescript-areas.json")).unwrap())
            }
            Project::Many(count) => {
                let put = |path: &str, text: &str| {
                    let file = root.join(path);
                    fs::create_dir_all(file.parent().unwrap()).unwrap();
                    fs::write(file, text).unwrap();
                };
                put(
                    "web/package.json",
                    "{ \"name\": \"web\", \"dependencies\": { \"react\": \"^19.0.0\" } }\n",
                );
                put(
                    "server/pyproject.toml",
                    "[project]\nname = \"server\"\nversion = \"0.1.0\"\ndependencies = [\"fastapi>=0.115\"]\n",
                );
                let mut server = String::from("from fastapi import FastAPI\n\napp = FastAPI()\n\n");
                let mut features = Vec::new();
                for file in 0..count {
                    let mut web = String::new();
                    for function in 0..2 {
                        web.push_str(&format!(
                            "export async function f{file}_{function}() {{\n  await fetch('/r{file}/{function}');\n}}\n"
                        ));
                        server.push_str(&format!(
                            "@app.get(\"/r{file}/{function}\")\ndef h{file}_{function}():\n    pass\n\n"
                        ));
                    }
                    put(&format!("web/src/f{file:02}.ts"), &web);
                    features.push(format!(
                        "{{ \"name\": \"doing thing {file}\", \"about\": \"thing {file}\", \"functions\": [\"web/src/f{file:02}.ts#f{file}_0\", \"web/src/f{file:02}.ts#f{file}_1\", \"server/app.py#h{file}_0\"], \"requests\": [\"GET /r{file}/0\", \"GET /r{file}/1\"] }}"
                    ));
                }
                put("server/app.py", &server);
                with_look(format!(
                    "{{ \"summary\": \"web keeps {count} things\", \"features\": [{}] }}",
                    features.join(", ")
                ))
            }
        }
    }

    /// `project` scanned in a folder of its own, with its answer stored
    /// in the look `look` ("strips", "islands", "building", or a word
    /// und does not know).
    pub fn in_look(project: Project, look: &str) -> InLook {
        static COUNT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let number = COUNT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!(
            "und-looks-{}-{look}-{}-{number}",
            project.name(),
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&root);
        let answer = write(project, &root, look);
        let report = scan(&ScanOptions {
            root: root.clone(),
            db_path: None,
            force: true,
        })
        .expect("the project scans");
        let mut store = Store::open(&report.db_path).unwrap();
        apply_features(&mut store, &answer, "Claude Code").expect("the answer is stored");
        let mut explained = store.explained().unwrap().expect("features are stored");
        if project == Project::Webapp {
            let past = explained
                .features
                .iter_mut()
                .find(|feature| feature.key == "looking-at-past-scans")
                .expect("the feature of past scans");
            past.body.notes.push(Note {
                at: "src/api.ts#listScans".to_string(),
                line: 21,
                kind: NoteKind::Warning,
                text: "older scans never show, listScans asks for ten at most".to_string(),
            });
        }
        let index = GraphIndex::new(store.load_graph().unwrap());
        let requests = requests_in_store(&index, &store).unwrap();
        drop(store);
        let project_name = match project {
            Project::Webapp => "scan-videos",
            Project::Typescript => "typescript",
            Project::Many(_) => "web",
        };
        let exact = PartsPicture::of(&index, &requests, project_name, Some(&root));
        let features = FeaturePicture::of(&index, &requests, &explained, project_name, Some(&root))
            .expect("a picture by feature");
        let _ = fs::remove_dir_all(&root);
        let wanted = serde_json::from_value(look.into()).unwrap_or_default();
        assert!(
            features.look == wanted || wanted == Arrangement::Strips,
            "{project:?} in {look} came out as {:?}",
            features.look
        );
        InLook {
            can_follow: exact
                .as_ref()
                .is_some_and(|exact| exact.first_way().is_some()),
            whole: exact.map(|mut whole| {
                whole.features = Some(features.clone());
                whole
            }),
            features,
        }
    }
}

#[cfg(test)]
mod tests {
    use gpui::{Bounds, Hsla};
    use und_core::explain::Arrangement;
    use und_core::layout_parts::{BlockRef, GroundSide, PartsScene};

    use super::sample::{in_look, InLook, Project};
    use super::*;
    use crate::canvas::parts_features::{ExplainedMode, Progress};
    use crate::canvas::parts_frame::{
        box_meets_outline, build_frame, ActionKey, Frame, FrameInput, NoteKind, PartsMode, Target,
        FIRST_CAMERA,
    };
    use crate::canvas::parts_svg::{fonts_folder, FontMeasure};
    use crate::theme::ThemeTokens;

    /// The three window sizes the picture is checked at.
    const SIZES: [(f32, f32); 3] = [(1100.0, 720.0), (1424.0, 838.0), (1920.0, 1080.0)];

    fn measure() -> &'static FontMeasure {
        static MEASURE: std::sync::OnceLock<FontMeasure> = std::sync::OnceLock::new();
        MEASURE.get_or_init(|| FontMeasure::new(&fonts_folder()))
    }

    fn colors() -> PartsColors {
        PartsColors::of(&ThemeTokens::static_noir())
    }

    /// The projects of the checks in one look.
    type Pictures = &'static [(Project, InLook)];

    /// Every project of the checks in `look`, made once.
    fn all(look: &'static str) -> Pictures {
        static PICTURES: std::sync::OnceLock<std::sync::Mutex<Vec<(&'static str, Pictures)>>> =
            std::sync::OnceLock::new();
        let lock = PICTURES.get_or_init(Default::default);
        let mut made = lock.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((_, pictures)) = made.iter().find(|(name, _)| *name == look) {
            return pictures;
        }
        let pictures: Pictures = Vec::leak(
            [
                Project::Webapp,
                Project::Typescript,
                Project::Many(1),
                Project::Many(3),
                Project::Many(5),
                Project::Many(7),
                Project::Many(8),
            ]
            .into_iter()
            .map(|project| (project, in_look(project, look)))
            .collect(),
        );
        made.push((look, pictures));
        pictures
    }

    fn picture(project: Project, look: &'static str) -> &'static InLook {
        &all(look)
            .iter()
            .find(|(p, _)| *p == project)
            .expect("a project")
            .1
    }

    fn frame_at(
        picture: &InLook,
        progress: Progress,
        size: (f32, f32),
        t: f32,
        reduce_motion: bool,
    ) -> Frame {
        let colors = colors();
        let features = &picture.features;
        build_frame(
            &FrameInput {
                scene: &features.scene,
                words: &features.words,
                camera: FIRST_CAMERA,
                colors: &colors,
                size,
                t,
                reduce_motion,
                pointer: None,
                press: None,
                follow: [None; 3],
                mode: PartsMode {
                    can_follow: picture.can_follow,
                    explained: Some(ExplainedMode {
                        agent: "Claude Code",
                        words: Some(&features.said),
                        progress,
                    }),
                    ..PartsMode::default()
                },
            },
            measure(),
        )
    }

    fn shown(picture: &InLook, size: (f32, f32)) -> Frame {
        frame_at(picture, Progress::Shown, size, 30.0, true)
    }

    /// Each text's words and the box of its letters on the screen.
    fn text_boxes(frame: &Frame) -> Vec<(String, Thing, Bounds<f32>)> {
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
                } if !text.trim().is_empty() => {
                    let width = measure().width(text, *size, *weight, *mono);
                    // The letters, without the room of the line.
                    let top = at.y + (line_height - size) / 2.0;
                    Some((
                        text.clone(),
                        *what,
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

    fn meet(a: &Bounds<f32>, b: &Bounds<f32>) -> bool {
        a.origin.x < b.origin.x + b.size.width - 0.5
            && b.origin.x < a.origin.x + a.size.width - 0.5
            && a.origin.y < b.origin.y + b.size.height - 0.5
            && b.origin.y < a.origin.y + a.size.height - 0.5
    }

    fn texts(frame: &Frame, what: impl Fn(Thing) -> bool) -> Vec<String> {
        text_boxes(frame)
            .into_iter()
            .filter(|(_, w, _)| what(*w))
            .map(|(text, _, _)| text)
            .collect()
    }

    /// The words of `what`, as one sentence.
    fn sentence(frame: &Frame, what: Thing) -> String {
        texts(frame, |w| w == what).join(" ")
    }

    #[test]
    fn the_recipe_chooses_the_look() {
        for look in ["strips", "islands", "building"] {
            let picture = picture(Project::Webapp, look);
            let wanted: Arrangement = serde_json::from_value(look.into()).unwrap();
            assert_eq!(picture.features.look, wanted, "{look}");
            assert_eq!(
                is_building(&picture.features.scene),
                wanted == Arrangement::Building,
                "{look}"
            );
        }
        // Strips are those of `parts_features`, as before.
        let strips = &picture(Project::Webapp, "strips").features.scene;
        let before = crate::canvas::parts_features::sample::webapp(
            "looks",
            true,
            &crate::canvas::parts_features::WideMeasure,
        );
        assert_eq!(strips.grounds.len(), before.scene.grounds.len());
    }

    #[test]
    fn a_look_und_does_not_know_is_drawn_as_strips() {
        let unknown = in_look(Project::Webapp, "towers");
        let strips = picture(Project::Webapp, "strips");
        assert_eq!(unknown.features.look, Arrangement::Strips);
        assert_eq!(unknown.features.scene, strips.features.scene);
    }

    #[test]
    fn a_look_that_does_not_fit_falls_back_to_strips() {
        let strips = picture(Project::Many(3), "strips").features.scene.clone();
        let fits = picture(Project::Many(3), "islands").features.scene.clone();
        let mut empty = fits.clone();
        empty.grounds.clear();
        // `build_feature_islands` answered `DoesNotFit`.
        let (look, scene) = pick(Arrangement::Islands, None, || strips.clone());
        assert_eq!((look, scene), (Arrangement::Strips, strips.clone()));
        let (look, _) = pick(Arrangement::Building, Some(empty), || strips.clone());
        assert_eq!(look, Arrangement::Strips, "an empty picture");
        let (look, scene) = pick(Arrangement::Islands, Some(fits.clone()), || strips.clone());
        assert_eq!((look, scene), (Arrangement::Islands, fits));
    }

    #[test]
    fn both_looks_fit_the_window_with_no_text_over_text() {
        for look in ["islands", "building"] {
            for (project, picture) in all(look) {
                for size in SIZES {
                    let frame = shown(picture, size);
                    let boxes = text_boxes(&frame);
                    let at = format!("{project:?} in {look} at {}", size.0);
                    for (text, _, b) in &boxes {
                        assert!(
                            b.origin.x >= 0.0
                                && b.origin.y >= 0.0
                                && b.origin.x + b.size.width <= size.0
                                && b.origin.y + b.size.height <= size.1,
                            "{at}: {text:?} at {b:?} is outside the window"
                        );
                    }
                    for (i, (one, _, a)) in boxes.iter().enumerate() {
                        for (other, _, b) in &boxes[i + 1..] {
                            assert!(!meet(a, b), "{at}: {one:?} lies over {other:?}");
                        }
                    }
                    for op in &frame.ops {
                        if let DrawOp::Polygon { points, what, .. } = op {
                            for p in points {
                                assert!(
                                    p.x >= 0.0 && p.y >= 0.0 && p.x <= size.0 && p.y <= size.1,
                                    "{at}: {what:?} reaches out of the window"
                                );
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn a_tag_covers_no_name_on_any_look() {
        for look in ["strips", "islands"] {
            for (project, picture) in all(look) {
                for size in SIZES {
                    let frame = shown(picture, size);
                    let names: Vec<(String, Bounds<f32>)> = text_boxes(&frame)
                        .into_iter()
                        .filter(|(_, what, _)| {
                            matches!(what, Thing::BlockName(_) | Thing::FeatureName(_))
                        })
                        .map(|(text, _, b)| (text, b))
                        .collect();
                    for op in &frame.ops {
                        if let DrawOp::Rect {
                            bounds,
                            what: Thing::Tag(_),
                            ..
                        } = op
                        {
                            for (name, b) in &names {
                                assert!(
                                    !meet(bounds, b),
                                    "{project:?} in {look} at {}: a tag covers {name:?}",
                                    size.0
                                );
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn feature_names_and_window_names_are_at_least_16_px_at_1424() {
        for look in ["islands", "building"] {
            for (project, picture) in all(look) {
                let frame = shown(picture, (1424.0, 838.0));
                for op in &frame.ops {
                    if let DrawOp::Text {
                        text, size, what, ..
                    } = op
                    {
                        if matches!(what, Thing::FeatureName(_) | Thing::LeftOut) {
                            assert!(
                                *size >= 16.0 - 1e-3,
                                "{project:?} in {look}: {text:?} is {size} px"
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn every_feature_is_named_once_and_the_parts_not_at_all() {
        for look in ["islands", "building"] {
            for (project, picture) in all(look) {
                let frame = shown(picture, (1424.0, 838.0));
                let names = texts(&frame, |what| matches!(what, Thing::FeatureName(_)));
                let features = &picture.features;
                let mut wanted: Vec<String> = features
                    .scene
                    .grounds
                    .iter()
                    .filter_map(|ground| ground.feature)
                    .map(|f| features.said.explained.features[f].name.to_lowercase())
                    .collect();
                let mut names_sorted = names.clone();
                names_sorted.sort();
                wanted.sort();
                assert_eq!(names_sorted, wanted, "{project:?} in {look}");
                assert!(
                    texts(&frame, |what| matches!(what, Thing::GroundName(_))).is_empty(),
                    "{project:?} in {look}: web app and server stand on one ground"
                );
            }
        }
    }

    #[test]
    fn the_buttons_of_every_look_are_where_they_are_drawn_and_none_overlap() {
        use crate::canvas::parts_buttons::button_faults;
        let mut buttons = 0;
        let mut faults = Vec::new();
        for look in ["strips", "islands", "building"] {
            for (project, picture) in all(look) {
                for size in SIZES {
                    let frame = shown(picture, size);
                    buttons += frame
                        .ops
                        .iter()
                        .filter(|op| matches!(op, DrawOp::Button { .. }))
                        .count();
                    faults.extend(button_faults(
                        &frame.hits,
                        &frame.ops,
                        size,
                        colors().canvas,
                        &format!("{project:?} in {look} at {}", size.0),
                    ));
                }
            }
        }
        assert!(buttons >= 20, "{buttons} buttons were checked");
        assert!(faults.is_empty(), "{} faults: {faults:#?}", faults.len());
    }

    #[test]
    fn floor_names_stand_in_one_column_beside_the_building() {
        for (project, picture) in all("building") {
            for size in SIZES {
                let frame = shown(picture, size);
                let names: Vec<Bounds<f32>> = text_boxes(&frame)
                    .into_iter()
                    .filter(|(_, what, _)| matches!(what, Thing::FeatureName(_)))
                    .map(|(_, _, b)| b)
                    .collect();
                assert_eq!(
                    names.len(),
                    picture.features.scene.grounds.len(),
                    "{project:?}: every floor is named beside the building"
                );
                let Some(first) = names.first() else {
                    continue;
                };
                let right = first.origin.x + first.size.width;
                for name in &names {
                    assert!(
                        (name.origin.x + name.size.width - right).abs() < 0.5,
                        "{project:?} at {}: the names share their right edge",
                        size.0
                    );
                }
                // Left of every box of the building.
                let left = frame
                    .ops
                    .iter()
                    .filter_map(|op| match op {
                        // (Not the glass of the buttons.)
                        DrawOp::Polygon { points, what, .. }
                            if !matches!(what, Thing::KeyLens(_)) =>
                        {
                            points.iter().map(|p| p.x).reduce(f32::min)
                        }
                        _ => None,
                    })
                    .fold(f32::MAX, f32::min);
                assert!(right <= left, "{project:?} at {}", size.0);
            }
        }
    }

    #[test]
    fn a_window_has_its_name_on_it_and_over_no_other_window() {
        for (project, picture) in all("building") {
            let scene = &picture.features.scene;
            for size in SIZES {
                let frame = shown(picture, size);
                let view = frame.view.expect("a view");
                // Each window's face on the screen, as a box.
                let faces: Vec<(BlockRef, Bounds<f32>)> = scene
                    .grounds
                    .iter()
                    .enumerate()
                    .flat_map(|(g, ground)| {
                        ground.slabs.iter().enumerate().flat_map(move |(s, slab)| {
                            (0..slab.blocks.len()).map(move |b| BlockRef {
                                ground: g,
                                slab: s,
                                block: b,
                            })
                        })
                    })
                    .filter_map(|at| {
                        let a = scene.block(at).area;
                        let face = name_face(&view, &a, a.y + a.height)?;
                        let (lx, hx) = (
                            face.iter().map(|p| p.x).fold(f32::MAX, f32::min),
                            face.iter().map(|p| p.x).fold(f32::MIN, f32::max),
                        );
                        let (ly, hy) = (
                            face.iter().map(|p| p.y).fold(f32::MAX, f32::min),
                            face.iter().map(|p| p.y).fold(f32::MIN, f32::max),
                        );
                        Some((
                            at,
                            Bounds {
                                origin: point(lx, ly),
                                size: gpui::size(hx - lx, hy - ly),
                            },
                        ))
                    })
                    .collect();
                let names: Vec<(BlockRef, Bounds<f32>)> = text_boxes(&frame)
                    .into_iter()
                    .filter_map(|(_, what, b)| match what {
                        Thing::BlockName(at) => Some((at, b)),
                        _ => None,
                    })
                    .collect();
                assert_eq!(
                    names.len(),
                    faces.len(),
                    "{project:?}: every window is named"
                );
                for (at, name) in &names {
                    let middle = point(
                        name.origin.x + name.size.width / 2.0,
                        name.origin.y + name.size.height / 2.0,
                    );
                    let own = faces.iter().find(|(f, _)| f == at).unwrap().1;
                    assert!(
                        own.contains(&middle),
                        "{project:?} at {}: a name lies on its window",
                        size.0
                    );
                    for (other, _) in &faces {
                        if other != at {
                            let a = scene.block(*other).area;
                            let outline = name_face(&view, &a, a.y + a.height).unwrap();
                            assert!(
                                !crate::canvas::parts_frame::rect_meets_outline(name, &outline),
                                "{project:?} at {}: {:?} lies over another window",
                                size.0,
                                picture.features.words.blocks[at.ground][at.slab][at.block]
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn server_code_takes_the_server_color_on_one_ground() {
        let colors = colors();
        for look in ["islands", "building"] {
            let picture = picture(Project::Webapp, look);
            let scene = &picture.features.scene;
            assert!(scene.grounds.iter().all(|g| g.side == GroundSide::Sends));
            let frame = shown(picture, (1424.0, 838.0));
            let mut sides = [0, 0];
            for op in &frame.ops {
                if let DrawOp::Polygon {
                    fill,
                    what: Thing::Block(at),
                    ..
                } = op
                {
                    let faces = match block_side(scene, *at) {
                        GroundSide::Sends => {
                            sides[0] += 1;
                            colors.sends
                        }
                        GroundSide::Answers => {
                            sides[1] += 1;
                            colors.answers
                        }
                    };
                    let near = |c: Hsla| (c.h - fill.h).abs() + (c.l - fill.l).abs() < 1e-3;
                    assert!(
                        near(faces.top) || near(faces.left) || near(faces.right),
                        "{look}: a block in its part's color"
                    );
                }
            }
            assert!(sides[0] > 0 && sides[1] > 0, "{look}: {sides:?}");
        }
    }

    #[test]
    fn the_warning_shows_on_both_looks_and_no_mark_line_stands_under_the_headline() {
        let colors = colors();
        for look in ["islands", "building"] {
            let picture = picture(Project::Webapp, look);
            let frame = shown(picture, (1424.0, 838.0));
            // Who wrote the words shows on hover only (#339): no line under
            // the headline in either look.
            assert_eq!(sentence(&frame, Thing::Mark), "", "{look}");
            let said: Vec<Hsla> = frame
                .ops
                .iter()
                .filter_map(|op| match op {
                    DrawOp::Text {
                        color,
                        what: Thing::Note(NoteKind::Said(_)),
                        ..
                    } => Some(*color),
                    _ => None,
                })
                .collect();
            assert!(!said.is_empty(), "{look}: the warning is drawn");
            assert!(
                said.contains(&colors.claim),
                "{look}: the warning is in the claim red"
            );
            // The note's line ends on the block it is about.
            let warning = picture.features.said.warnings.first().expect("a warning");
            let a = picture.features.scene.block(warning.block).area;
            let view = frame.view.expect("a view");
            let dot = warning_dot(&picture.features.scene, &view, warning);
            if look == "building" {
                let face = name_face(&view, &a, a.y + a.height).unwrap();
                let xs = face.iter().map(|p| p.x);
                let (lx, hx) = (
                    xs.clone().fold(f32::MAX, f32::min),
                    xs.fold(f32::MIN, f32::max),
                );
                assert!(dot.x > lx && dot.x < hx, "{look}: on the window");
            }
        }
    }

    #[test]
    fn what_is_left_out_is_said_in_one_sentence() {
        let colors = colors();
        let mut scene = picture(Project::Many(3), "islands").features.scene.clone();
        let said_of = |scene: &PartsScene| {
            left_out_pieces(scene, &colors, 16.0).map(|pieces| {
                pieces
                    .iter()
                    .map(|piece| format!("{piece:?}"))
                    .collect::<String>()
            })
        };
        let base = said_of(&scene);
        scene.left_out_bridges = 3;
        let said = said_of(&scene).unwrap();
        assert!(
            said.contains("3 requests are not shown here"),
            "{said} after {base:?}"
        );
        scene.left_out_bridges = 1;
        scene.left_out_features = 0;
        for ground in &mut scene.grounds {
            ground.left_out_functions = 0;
            for slab in &mut ground.slabs {
                slab.left_out_functions = 0;
            }
        }
        assert!(said_of(&scene)
            .unwrap()
            .contains("\"1 request is not shown here\""));
        scene.left_out_features = 2;
        assert!(said_of(&scene)
            .unwrap()
            .contains("\"2 more features and 1 request are not shown here\""));
        // Drawn under the mark, inside the window, on no other words.
        let mut picture = in_look(Project::Many(3), "building");
        picture.features.scene.left_out_bridges = 3;
        let frame = shown(&picture, (1100.0, 720.0));
        assert_eq!(
            sentence(&frame, Thing::LeftOut),
            "3 requests are not shown here"
        );
    }

    #[test]
    fn the_run_dims_and_lights_both_looks() {
        for look in ["islands", "building"] {
            let picture = picture(Project::Webapp, look);
            let scene = &picture.features.scene;
            let lightness = |frame: &Frame, g: usize| {
                frame
                    .ops
                    .iter()
                    .filter_map(|op| match op {
                        DrawOp::Polygon {
                            fill,
                            what: Thing::Block(at),
                            ..
                        } if at.ground == g => Some(fill.l),
                        _ => None,
                    })
                    .fold(0.0_f32, f32::max)
            };
            let size = (1424.0, 838.0);
            let shown = shown(picture, size);
            let waiting = frame_at(picture, Progress::Waiting, size, 30.0, true);
            let first = scene
                .grounds
                .iter()
                .position(|ground| ground.feature.is_some())
                .unwrap();
            let key = &picture.features.said.explained.features
                [scene.grounds[first].feature.unwrap()]
            .key;
            let done = vec![key.clone()];
            let finished = frame_at(picture, Progress::Done(&done), size, 30.0, true);
            assert!(
                lightness(&waiting, first) < lightness(&shown, first),
                "{look}: waiting is dim"
            );
            assert!(
                lightness(&finished, first) > lightness(&waiting, first),
                "{look}: a feature done is light"
            );
            assert!(
                texts(&waiting, |what| what == Thing::Mark).is_empty(),
                "{look}: no mark before the agent's words"
            );
            assert!(
                finished
                    .ops
                    .iter()
                    .any(|op| op.what() == Thing::Check(first)),
                "{look}: a check on the feature done"
            );
        }
    }

    /// The frame of `picture` with the feature of ground `g` selected.
    fn selected_frame(picture: &InLook, g: usize, size: (f32, f32)) -> Frame {
        let colors = colors();
        let features = &picture.features;
        build_frame(
            &FrameInput {
                scene: &features.scene,
                words: &features.words,
                camera: FIRST_CAMERA,
                colors: &colors,
                size,
                t: 30.0,
                reduce_motion: true,
                pointer: None,
                press: None,
                follow: [None; 3],
                mode: PartsMode {
                    can_follow: picture.can_follow,
                    explained: Some(ExplainedMode {
                        agent: "Claude Code",
                        words: Some(&features.said),
                        progress: Progress::Shown,
                    }),
                    edit: Some(crate::canvas::parts_frame::EditView {
                        ground: g,
                        typing: None,
                        refused: None,
                        block: None,
                        lift: 0.0,
                        carrying: false,
                    }),
                    ..PartsMode::default()
                },
            },
            measure(),
        )
    }

    #[test]
    fn a_step_s_flag_covers_no_name_on_any_look() {
        use crate::canvas::parts_follow::Following;
        let colors = colors();
        let mut checked = 0;
        for look in ["strips", "islands", "building"] {
            for (project, picture) in all(look) {
                let features = &picture.features;
                for way in features.walks.iter().take(3) {
                    for stop in 0..way.stops.len() {
                        for size in [(1100.0, 720.0), (1424.0, 838.0), (1920.0, 1080.0)] {
                            let frame = build_frame(
                                &FrameInput {
                                    scene: &features.scene,
                                    words: &features.words,
                                    camera: FIRST_CAMERA,
                                    colors: &colors,
                                    size,
                                    t: 30.0,
                                    reduce_motion: true,
                                    pointer: None,
                                    press: None,
                                    follow: [None; 3],
                                    mode: PartsMode {
                                        can_follow: picture.can_follow,
                                        following: Some(Following {
                                            way,
                                            stop,
                                            since: 30.0,
                                            came_from: None,
                                        }),
                                        walk_view: Some((way, stop, 1.0)),
                                        explained: Some(ExplainedMode {
                                            agent: "Claude Code",
                                            words: Some(&features.said),
                                            progress: Progress::Shown,
                                        }),
                                        ..PartsMode::default()
                                    },
                                },
                                measure(),
                            );
                            let names: Vec<(String, Bounds<f32>)> = text_boxes(&frame)
                                .into_iter()
                                .filter(|(_, what, _)| {
                                    matches!(
                                        what,
                                        Thing::BlockName(_)
                                            | Thing::FileName(_)
                                            | Thing::FeatureName(_)
                                    )
                                })
                                .map(|(text, _, b)| (text, b))
                                .collect();
                            for op in &frame.ops {
                                let DrawOp::Ellipse {
                                    center,
                                    rx,
                                    ry,
                                    what: Thing::Flag(n),
                                    ..
                                } = op
                                else {
                                    continue;
                                };
                                checked += 1;
                                let disc = Bounds {
                                    origin: gpui::point(center.x - rx, center.y - ry),
                                    size: gpui::size(2.0 * rx, 2.0 * ry),
                                };
                                for (text, b) in &names {
                                    assert!(
                                        !meet(&disc, b),
                                        "{project:?} {look} {size:?} stop {stop}: flag {n} on {text}"
                                    );
                                }
                            }
                        }
                    }
                }
            }
        }
        assert!(checked > 100, "{checked} flags checked");
    }

    #[test]
    fn the_keys_of_a_selected_feature_cover_nothing_on_any_look() {
        for look in ["strips", "islands", "building"] {
            for (project, picture) in all(look) {
                let scene = &picture.features.scene;
                let building = is_building(scene);
                for size in [(1424.0, 838.0), (1100.0, 720.0)] {
                    for (g, ground) in scene.grounds.iter().enumerate() {
                        if ground.feature.is_none() {
                            continue;
                        }
                        let frame = selected_frame(picture, g, size);
                        let mut keys: Vec<Bounds<f32>> = text_boxes(&frame)
                            .into_iter()
                            .filter(|(_, what, _)| {
                                matches!(
                                    what,
                                    Thing::KeyWords(
                                        ActionKey::WalkThis | ActionKey::Rename | ActionKey::Hide
                                    )
                                )
                            })
                            .map(|(_, _, area)| area)
                            .collect();
                        // Each key with its words: the band its hit covers,
                        // without the room the hit adds above and below.
                        keys.extend(
                            frame
                                .hits
                                .iter()
                                .filter(|hit| {
                                    matches!(
                                        hit.target,
                                        Target::Key(
                                            ActionKey::WalkThis
                                                | ActionKey::Rename
                                                | ActionKey::Hide
                                        )
                                    )
                                })
                                .map(|hit| Bounds {
                                    origin: point(hit.area.origin.x, hit.area.origin.y + 15.0),
                                    size: gpui::size(hit.area.size.width, 30.0),
                                }),
                        );
                        assert!(!keys.is_empty(), "{look} {project:?}: no keys");
                        let words: Vec<(String, Thing, Bounds<f32>)> = text_boxes(&frame)
                            .into_iter()
                            .filter(|(_, what, _)| match what {
                                Thing::BlockName(_)
                                | Thing::FileName(_)
                                | Thing::GroundName(_)
                                | Thing::Tag(_)
                                | Thing::Note(_)
                                | Thing::TopLine
                                | Thing::Mark => true,
                                Thing::FeatureName(other) => *other != g,
                                _ => false,
                            })
                            .collect();
                        for key in &keys {
                            for (text, what, area) in &words {
                                assert!(
                                    !meet(key, area),
                                    "{look} {project:?} at {size:?}, feature {g}: a key covers {what:?} {text}"
                                );
                            }
                            for op in &frame.ops {
                                let DrawOp::Polygon {
                                    points, fill, what, ..
                                } = op
                                else {
                                    continue;
                                };
                                let hard = match what {
                                    Thing::Block(_) | Thing::Bridge(_) | Thing::Stub(_) => true,
                                    Thing::Ground(_) | Thing::Slab(_) => building,
                                    _ => false,
                                };
                                if hard && fill.a > 0.05 && box_meets_outline(key, points) {
                                    panic!(
                                        "{look} {project:?} at {size:?}, feature {g}: a key covers {what:?}"
                                    );
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn with_less_motion_the_first_frame_is_the_settled_one() {
        for look in ["islands", "building"] {
            let picture = picture(Project::Webapp, look);
            let size = (1424.0, 838.0);
            let first = frame_at(picture, Progress::Shown, size, 0.0, true);
            let settled = frame_at(picture, Progress::Shown, size, 30.0, true);
            assert_eq!(
                format!("{:?}", first.ops),
                format!("{:?}", settled.ops),
                "{look}"
            );
            // With motion, the grounds settle and the blocks rise.
            let moving = frame_at(picture, Progress::Shown, size, 0.2, false);
            assert_ne!(format!("{:?}", moving.ops), format!("{:?}", settled.ops));
        }
    }

    #[test]
    fn the_exact_key_shows_where_there_is_an_exact_picture() {
        use crate::canvas::parts_frame::ActionKey;
        for look in ["strips", "islands", "building"] {
            for (project, picture) in all(look) {
                let frame = shown(picture, (1424.0, 838.0));
                let exact = frame
                    .ops
                    .iter()
                    .any(|op| op.what() == Thing::Key(ActionKey::Exact));
                assert_eq!(
                    exact,
                    *project != Project::Typescript,
                    "{project:?} in {look}"
                );
            }
        }
    }

    #[test]
    fn a_new_look_builds_while_the_old_one_fades() {
        use crate::canvas::parts::PartsState;
        let strips = in_look(Project::Webapp, "strips")
            .whole
            .expect("an exact picture");
        let islands = in_look(Project::Webapp, "islands")
            .whole
            .expect("an exact picture");
        let root = std::path::Path::new("project");
        crate::platform::set_less_motion(false);
        let mut state = PartsState::new();
        state.open(root, Some(strips.clone()));
        assert!(state.show_by_feature());
        let _ = state.seconds();
        crate::clock::advance(std::time::Duration::from_secs(6));
        assert!(
            state.fading().is_none(),
            "nothing fades when a project opens"
        );
        state.read_again(root, Some(strips));
        assert!(
            state.transition_share(false).is_none(),
            "the same look stays"
        );
        state.read_again(root, Some(islands));
        let (old, old_by_feature, share) = state
            .transition_share(false)
            .expect("the look glides smoothly");
        assert!(old_by_feature);
        assert_eq!(old.features.as_ref().unwrap().look, Arrangement::Strips);
        assert!(share < 1.0);
        // No ghost fading layer pops back, and `shown_since` stays settled.
        assert!(state.fading().is_none());
        assert!(state.seconds() >= 5.0);

        // `fading()` still fades boxes while keeping chrome words for LOOK_CHANGE.
        let frame = shown(picture(Project::Webapp, "strips"), (1424.0, 838.0));
        let at_start = fading(frame.ops.clone(), 0.0);
        assert_eq!(at_start.len(), frame.ops.len());
        let later = fading(frame.ops.clone(), LOOK_FADE + 0.1);
        assert!(later.iter().all(|op| matches!(
            op.what(),
            Thing::TopLine
                | Thing::Mark
                | Thing::Key(_)
                | Thing::KeyWords(_)
                | Thing::KeyLens(_)
                | Thing::KeyHint(_)
        )));
        assert!(!later.is_empty());
        assert!(fading(frame.ops, LOOK_CHANGE).is_empty());
    }

    #[test]
    fn look_switch_read_again_and_features_changed_glide_without_vanish_or_flash() {
        use std::time::Duration;

        use crate::canvas::parts::PartsState;
        use crate::canvas::parts_frame::{build_frame, FrameInput, FIRST_CAMERA};

        let strips = in_look(Project::Webapp, "strips")
            .whole
            .expect("an exact picture");
        let islands = in_look(Project::Webapp, "islands")
            .whole
            .expect("an exact picture");
        let building = in_look(Project::Webapp, "building")
            .whole
            .expect("an exact picture");
        let root = std::path::Path::new("project");
        let colors = colors();

        crate::platform::set_less_motion(false);
        let mut state = PartsState::new();
        state.open(root, Some(strips.clone()));
        assert!(state.show_by_feature());
        let _ = state.seconds();
        crate::clock::advance(Duration::from_secs(6));

        // 1. `read_again` switching strips -> building glides smoothly and stays
        //    fully drawn both mid-transition (~0.15s) and after VIEW_TRANSITION_SECS (~0.45s).
        state.read_again(root, Some(building.clone()));
        assert!(state.fading().is_none());
        let pic = state.picture(root).expect("building picture");

        crate::clock::advance(Duration::from_millis(150));
        assert!(
            state.transition_share(false).is_some(),
            "mid-transition active at 150ms"
        );
        let mode_mid = state.mode_now();
        let (scene_mid, words_mid) = mode_mid.scene(&pic);
        let frame_mid = build_frame(
            &FrameInput {
                scene: scene_mid,
                words: words_mid,
                camera: FIRST_CAMERA,
                colors: &colors,
                size: (1424.0, 838.0),
                t: state.seconds(),
                reduce_motion: false,
                pointer: None,
                press: None,
                follow: [None; 3],
                mode: mode_mid.with(&pic, 1424.0, false),
            },
            measure(),
        );
        let blocks_mid = frame_mid
            .ops
            .iter()
            .filter(|op| matches!(op.what(), Thing::Block(_)))
            .count();
        let top_mid = frame_mid
            .ops
            .iter()
            .filter(|op| op.what() == Thing::TopLine)
            .count();
        assert!(blocks_mid > 0, "blocks drawn during mid-transition");
        assert!(top_mid > 0, "top line stays visible during mid-transition");

        // Advance past VIEW_TRANSITION_SECS (0.38s) to ~0.45s: nothing vanishes,
        // rebuilds from scratch, or flashes `old_look`.
        crate::clock::advance(Duration::from_millis(300));
        assert!(state.transition_share(false).is_none());
        assert!(state.fading().is_none());
        let mode_after = state.mode_now();
        let (scene_after, words_after) = mode_after.scene(&pic);
        let frame_after = build_frame(
            &FrameInput {
                scene: scene_after,
                words: words_after,
                camera: FIRST_CAMERA,
                colors: &colors,
                size: (1424.0, 838.0),
                t: state.seconds(),
                reduce_motion: false,
                pointer: None,
                press: None,
                follow: [None; 3],
                mode: mode_after.with(&pic, 1424.0, false),
            },
            measure(),
        );
        let blocks_after = frame_after
            .ops
            .iter()
            .filter(|op| matches!(op.what(), Thing::Block(_)))
            .count();
        let names_after = frame_after
            .ops
            .iter()
            .filter(|op| matches!(op.what(), Thing::FeatureName(_)))
            .count();
        assert_eq!(
            blocks_after, blocks_mid,
            "blocks do not vanish or rebuild after VIEW_TRANSITION_SECS"
        );
        assert!(names_after > 0, "feature names remain visible after switch");

        // 2. Make It Yours path: `features_changed(..., closes = false)` switching
        //    building -> islands starts a smooth `view_transition` and resets item beats.
        state.item_cannot(crate::canvas::parts_frame::Target::Feature(0));
        state.features_changed(root, Some(islands.clone()), false);
        let (old, old_by_feature, _) = state
            .transition_share(false)
            .expect("features_changed starts view_transition on look switch");
        assert!(old_by_feature);
        assert_eq!(old.features.as_ref().unwrap().look, Arrangement::Building);
        assert!(
            state
                .item_beat(crate::canvas::parts_frame::Target::Feature(0))
                .cannot_since
                .is_none(),
            "stale item beats cleared on look switch"
        );

        // Under Motion: Less, `features_changed` snaps immediately.
        crate::platform::set_less_motion(true);
        state.features_changed(root, Some(strips.clone()), false);
        assert!(state.transition_share(true).is_none());
        assert!(state.transition_share(false).is_none());

        // While viewing the exact picture (`by_feature == Some(false)`), a look
        // change in the background must not start a feature-look transition.
        crate::platform::set_less_motion(false);
        assert!(state.switch_exact());
        assert_eq!(state.by_feature, Some(false));
        crate::clock::advance(Duration::from_secs(1));
        state.read_again(root, Some(islands));
        assert!(
            state.transition_share(false).is_none(),
            "exact picture stays put when background feature look changes"
        );
    }

    /// The frame of `picture` walking `way` at `stop`.
    #[allow(clippy::too_many_arguments)]
    fn walk_frame(
        picture: &InLook,
        way: &Way,
        stop: usize,
        came_from: Option<usize>,
        since: f32,
        walk_share: f32,
        size: (f32, f32),
        reduce_motion: bool,
    ) -> Frame {
        use crate::canvas::parts_follow::Following;
        let colors = colors();
        let features = &picture.features;
        build_frame(
            &FrameInput {
                scene: &features.scene,
                words: &features.words,
                camera: FIRST_CAMERA,
                colors: &colors,
                size,
                t: 30.0,
                reduce_motion,
                pointer: None,
                press: None,
                follow: [None; 3],
                mode: PartsMode {
                    can_follow: picture.can_follow,
                    following: Some(Following {
                        way,
                        stop,
                        since,
                        came_from,
                    }),
                    walk_view: Some((way, stop, walk_share)),
                    explained: Some(ExplainedMode {
                        agent: "Claude Code",
                        words: Some(&features.said),
                        progress: Progress::Shown,
                    }),
                    ..PartsMode::default()
                },
            },
            measure(),
        )
    }

    /// The frame of `picture` gliding back out of a walk of `way` at `stop`.
    fn walk_exit_frame(
        picture: &InLook,
        way: &Way,
        stop: usize,
        walk_share: f32,
        size: (f32, f32),
        reduce_motion: bool,
    ) -> Frame {
        let colors = colors();
        let features = &picture.features;
        build_frame(
            &FrameInput {
                scene: &features.scene,
                words: &features.words,
                camera: FIRST_CAMERA,
                colors: &colors,
                size,
                t: 30.0,
                reduce_motion,
                pointer: None,
                press: None,
                follow: [None; 3],
                mode: PartsMode {
                    can_follow: picture.can_follow,
                    walk_view: Some((way, stop, walk_share)),
                    explained: Some(ExplainedMode {
                        agent: "Claude Code",
                        words: Some(&features.said),
                        progress: Progress::Shown,
                    }),
                    ..PartsMode::default()
                },
            },
            measure(),
        )
    }

    /// The brightest polygon fill of block `at` in `frame`.
    fn block_fill_max_l(frame: &Frame, at: BlockRef) -> Option<f32> {
        frame
            .ops
            .iter()
            .filter_map(|op| match op {
                DrawOp::Polygon {
                    fill,
                    what: Thing::Block(b),
                    ..
                } if *b == at => Some(fill.l),
                _ => None,
            })
            .reduce(f32::max)
    }

    /// The lowest screen y (furthest down) of any polygon matching `what`.
    fn max_polygon_y(frame: &Frame, what: impl Fn(Thing) -> bool) -> Option<f32> {
        frame
            .ops
            .iter()
            .filter_map(|op| match op {
                DrawOp::Polygon {
                    points, what: w, ..
                } if what(*w) => points.iter().map(|p| p.y).reduce(f32::max),
                _ => None,
            })
            .reduce(f32::max)
    }

    #[test]
    fn walking_on_islands_and_building_lights_each_stop_and_shows_its_code() {
        use crate::canvas::parts_follow::{faces_for, Look};
        let colors = colors();
        for look in ["islands", "building"] {
            let picture = picture(Project::Webapp, look);
            let features = &picture.features;
            let scene = &features.scene;
            assert!(!features.walks.is_empty(), "{look}: walks exist");
            let mut saw_server_stop = false;
            for way in &features.walks {
                assert!(!way.stops.is_empty(), "{look}: {} has stops", way.title);
                for (stop_idx, stop) in way.stops.iter().enumerate() {
                    let StopOn::Block(active_block) = stop.on else {
                        continue;
                    };
                    let expected_side = block_side(scene, active_block);
                    assert_eq!(
                        stop.side,
                        Some(expected_side),
                        "{look} {} stop {stop_idx}: stop side matches its slab",
                        way.title
                    );
                    if expected_side == GroundSide::Answers {
                        saw_server_stop = true;
                    }
                    let base = match expected_side {
                        GroundSide::Sends => colors.sends,
                        GroundSide::Answers => colors.answers,
                    };
                    let now_faces = faces_for(Look::Now, base, &colors);
                    let dim_faces = faces_for(Look::Dim, base, &colors);
                    for size in SIZES {
                        let frame = walk_frame(picture, way, stop_idx, None, 30.0, 1.0, size, true);
                        // Active block is lit with Look::Now.
                        let active_l = block_fill_max_l(&frame, active_block)
                            .expect("active stop block is drawn");
                        let expected_l =
                            now_faces.top.l.max(now_faces.left.l).max(now_faces.right.l);
                        assert!(
                            (active_l - expected_l).abs() < 1e-3,
                            "{look} {} stop {stop_idx} at {size:?}: active stop lit as Look::Now ({active_l} vs {expected_l})",
                            way.title
                        );
                        assert!(
                            active_l > dim_faces.top.l + 0.1,
                            "{look} {} stop {stop_idx}: active stop brighter than dim",
                            way.title
                        );
                        // Code tray is drawn with the active stop's file and code.
                        let tray = frame.tray.expect("code tray is drawn while walking");
                        assert!(
                            frame.ops.iter().any(|op| op.what() == Thing::Tray),
                            "{look}: tray glass is drawn"
                        );
                        assert!(
                            frame.ops.iter().any(|op| op.what() == Thing::PanelBand),
                            "{look}: active code line band is drawn"
                        );
                        let place = sentence(&frame, Thing::PanelPlace);
                        assert!(
                            place.contains(&stop.path),
                            "{look} {} stop {stop_idx}: tray place {place:?} names {}",
                            way.title,
                            stop.path
                        );
                        let code_text = sentence(&frame, Thing::PanelCode);
                        assert!(
                            !code_text.is_empty(),
                            "{look} {} stop {stop_idx}: tray shows code",
                            way.title
                        );
                        // The active stop (and on the building its entire floor) sits above the tray.
                        let block_bottom =
                            max_polygon_y(&frame, |w| w == Thing::Block(active_block))
                                .expect("active block polygon");
                        assert!(
                            block_bottom <= tray.origin.y + 0.5,
                            "{look} {} stop {stop_idx} at {size:?}: active block bottom {block_bottom} hidden by tray at {}",
                            way.title,
                            tray.origin.y
                        );
                        if look == "building" {
                            let floor_bottom =
                                max_polygon_y(&frame, |w| w == Thing::Ground(active_block.ground))
                                    .expect("active floor polygon");
                            assert!(
                                floor_bottom <= tray.origin.y + 0.5,
                                "building {} stop {stop_idx} at {size:?}: active floor bottom {floor_bottom} hidden by tray at {}",
                                way.title,
                                tray.origin.y
                            );
                            // Active window name is drawn on its window at readable size.
                            let window_name = frame.ops.iter().find_map(|op| match op {
                                DrawOp::Text {
                                    text,
                                    size,
                                    what: Thing::BlockName(b),
                                    ..
                                } if *b == active_block => Some((text.as_str(), *size)),
                                _ => None,
                            });
                            let (name_text, name_size) = window_name.unwrap_or_else(|| {
                                panic!(
                                    "building {} stop {stop_idx} at {size:?}: active window name missing",
                                    way.title
                                )
                            });
                            assert!(
                                !name_text.is_empty() && name_size >= 10.0 - 1e-3,
                                "building {} stop {stop_idx} at {size:?}: name {name_text:?} size {name_size}",
                                way.title
                            );
                        }
                    }
                }
            }
            assert!(saw_server_stop, "{look}: checked server-side stops too");
        }
    }

    #[test]
    fn a_shared_function_stop_lights_on_its_own_floor_and_island() {
        use crate::canvas::parts_follow::{faces_for, Look};
        let colors = colors();
        for look in ["islands", "building"] {
            let picture = picture(Project::Webapp, look);
            let features = &picture.features;
            let scene = &features.scene;
            let upload = features
                .walks
                .iter()
                .find(|w| w.title == "uploading a video")
                .expect("uploading a video walk");
            let StopOn::Block(first) = upload.stops[0].on else {
                panic!("{look}: first stop stands on a block");
            };
            // `createScan` belongs to `keeping-scans-on-the-server` (home),
            // so it stands on a different floor / island than stop 0.
            let (shared_idx, shared_block) = upload
                .stops
                .iter()
                .enumerate()
                .find_map(|(i, s)| match s.on {
                    StopOn::Block(at) if at.ground != first.ground => Some((i, at)),
                    _ => None,
                })
                .unwrap_or_else(|| {
                    panic!("{look}: expected a cross-floor/island shared-function stop")
                });
            let shared_stop = &upload.stops[shared_idx];
            assert_eq!(shared_stop.name, "createScan", "{look}");

            // At the shared-function stop, its block on the other floor/island
            // lights as Look::Now while the earlier stop on the first floor is
            // Look::Done and unrelated blocks on both floors are Look::Dim.
            let frame = walk_frame(
                picture,
                upload,
                shared_idx,
                None,
                30.0,
                1.0,
                (1424.0, 838.0),
                true,
            );
            let expected_l = |at: BlockRef, kind: Look| {
                let base = match block_side(scene, at) {
                    GroundSide::Sends => colors.sends,
                    GroundSide::Answers => colors.answers,
                };
                let f = faces_for(kind, base, &colors);
                f.top.l.max(f.left.l).max(f.right.l)
            };
            assert!(
                (block_fill_max_l(&frame, shared_block).unwrap()
                    - expected_l(shared_block, Look::Now))
                .abs()
                    < 1e-3,
                "{look}: shared stop on ground {} is Look::Now",
                shared_block.ground
            );
            assert!(
                (block_fill_max_l(&frame, first).unwrap() - expected_l(first, Look::Done)).abs()
                    < 1e-3,
                "{look}: earlier stop on ground {} is Look::Done",
                first.ground
            );
            // Unrelated block on the shared stop's floor/island stays Look::Dim.
            let on_way = |at: BlockRef| upload.stops.iter().any(|s| s.on == StopOn::Block(at));
            let unrelated = (0..scene.grounds[shared_block.ground].slabs.len())
                .flat_map(|s| {
                    (0..scene.grounds[shared_block.ground].slabs[s].blocks.len()).map(move |b| {
                        BlockRef {
                            ground: shared_block.ground,
                            slab: s,
                            block: b,
                        }
                    })
                })
                .find(|&at| !on_way(at))
                .expect("an unrelated block on the shared stop's floor/island");
            assert!(
                (block_fill_max_l(&frame, unrelated).unwrap() - expected_l(unrelated, Look::Dim))
                    .abs()
                    < 1e-3,
                "{look}: unrelated block on ground {} stays Look::Dim",
                shared_block.ground
            );
            // Tray shows the shared function's code below the active floor.
            let tray = frame.tray.expect("tray is drawn");
            assert!(sentence(&frame, Thing::PanelPlace).contains(&shared_stop.path));
            assert!(sentence(&frame, Thing::PanelCode).contains("createScan"));
            if look == "building" {
                let floor_bottom =
                    max_polygon_y(&frame, |w| w == Thing::Ground(shared_block.ground))
                        .expect("shared stop floor polygon");
                assert!(
                    floor_bottom <= tray.origin.y + 0.5,
                    "building: shared floor bottom {floor_bottom} is above tray {}",
                    tray.origin.y
                );
            }

            // Stepping on to the next stop returns focus cleanly to the first floor/island.
            let next_idx = shared_idx + 1;
            let StopOn::Block(next_block) = upload.stops[next_idx].on else {
                panic!("{look}: next stop on a block");
            };
            assert_eq!(next_block.ground, first.ground);
            let next_frame = walk_frame(
                picture,
                upload,
                next_idx,
                None,
                30.0,
                1.0,
                (1424.0, 838.0),
                true,
            );
            assert!(
                (block_fill_max_l(&next_frame, next_block).unwrap()
                    - expected_l(next_block, Look::Now))
                .abs()
                    < 1e-3,
                "{look}: next stop on ground {} is Look::Now",
                next_block.ground
            );
            assert!(
                (block_fill_max_l(&next_frame, shared_block).unwrap()
                    - expected_l(shared_block, Look::Done))
                .abs()
                    < 1e-3,
                "{look}: passed shared stop on ground {} becomes Look::Done",
                shared_block.ground
            );
        }
    }

    #[test]
    fn walking_on_the_building_turns_toward_the_active_floor_front_face() {
        use und_core::layout_stack::StackProjection;

        let proj_turn_deg = |proj: &StackProjection| {
            // project(1, 0, 0).0 = cos(turn), project(0, 0, -1).0 = sin(turn)
            let cos_t = proj.project(1.0, 0.0, 0.0).0;
            let sin_t = proj.project(0.0, 0.0, -1.0).0;
            sin_t.atan2(cos_t).to_degrees()
        };

        let size = (1424.0, 838.0);
        let picture = picture(Project::Webapp, "building");
        let scene = &picture.features.scene;
        let way = &picture.features.walks[0];
        let stop = 0;
        let target_turn = walk_turn(scene, way, stop).expect("building walk has a target turn");
        assert_ne!(
            (target_turn - FIRST_CAMERA.turn).abs(),
            0.0,
            "building walk turns away from the 45-degree rest camera"
        );

        let rest = shown(picture, size);
        let rest_turn = proj_turn_deg(&rest.view.unwrap().projection);
        assert!((rest_turn - FIRST_CAMERA.turn).abs() < 1e-2);

        // Smooth glide in with motion enabled.
        let at_start = walk_frame(picture, way, stop, None, 0.0, 0.0, size, false);
        let at_mid = walk_frame(picture, way, stop, None, 0.2, 0.5, size, false);
        let at_end = walk_frame(picture, way, stop, None, 30.0, 1.0, size, false);
        let start_turn = proj_turn_deg(&at_start.view.unwrap().projection);
        let mid_turn = proj_turn_deg(&at_mid.view.unwrap().projection);
        let end_turn = proj_turn_deg(&at_end.view.unwrap().projection);
        assert!((start_turn - FIRST_CAMERA.turn).abs() < 1e-2);
        let expected_mid = (FIRST_CAMERA.turn + target_turn) / 2.0;
        assert!(
            (mid_turn - expected_mid).abs() < 1e-2,
            "mid-glide turn {mid_turn} is halfway ({expected_mid}) between {} and {target_turn}",
            FIRST_CAMERA.turn
        );
        assert!(
            (end_turn - target_turn).abs() < 1e-2,
            "settled walk turn {end_turn} faces active floor front ({target_turn})"
        );
        // Active window's front face projects wider per unit scale when turned toward it.
        let StopOn::Block(active_block) = way.stops[stop].on else {
            panic!("stop on a block");
        };
        let active_area = scene.block(active_block).area;
        let face_unit_span = |view: &FrameView| {
            let face = name_face(view, &active_area, active_area.y + active_area.height)
                .expect("window front face visible");
            let span = face.iter().map(|p| p.x).fold(f32::MIN, f32::max)
                - face.iter().map(|p| p.x).fold(f32::MAX, f32::min);
            span / view.scale
        };
        assert!(
            face_unit_span(&at_end.view.unwrap()) > face_unit_span(&rest.view.unwrap()) * 1.2,
            "turning toward the front face opens up the active window"
        );

        // Smooth return on walk exit with motion enabled.
        let exit_mid = walk_exit_frame(picture, way, stop, 0.5, size, false);
        let exit_done = walk_exit_frame(picture, way, stop, 0.0, size, false);
        assert!(
            (proj_turn_deg(&exit_mid.view.unwrap().projection) - expected_mid).abs() < 1e-2,
            "walk exit glides smoothly back toward rest"
        );
        assert!(
            (proj_turn_deg(&exit_done.view.unwrap().projection) - FIRST_CAMERA.turn).abs() < 1e-2,
            "walk exit finishes back at rest turn"
        );

        // Under Motion: Less, both enter and exit snap immediately with no glide.
        let less_enter = walk_frame(picture, way, stop, None, 0.0, 0.25, size, true);
        let less_settled = walk_frame(picture, way, stop, None, 30.0, 1.0, size, true);
        assert!(
            (proj_turn_deg(&less_enter.view.unwrap().projection) - target_turn).abs() < 1e-2,
            "Motion: Less snaps to target turn immediately on walk enter"
        );
        assert_eq!(
            format!("{:?}", less_enter.ops),
            format!("{:?}", less_settled.ops),
            "Motion: Less enter frame equals settled walk frame"
        );
        let less_exit = walk_exit_frame(picture, way, stop, 0.5, size, true);
        assert!(
            (proj_turn_deg(&less_exit.view.unwrap().projection) - FIRST_CAMERA.turn).abs() < 1e-2,
            "Motion: Less snaps back to rest turn immediately on walk exit"
        );

        // If any building sample has a feature spanning both front faces, verify
        // mid-step turn glide between faces (smooth with motion, instant with Motion: Less).
        for (_, sample_pic) in all("building") {
            let s = &sample_pic.features.scene;
            for w in &sample_pic.features.walks {
                for pair in (0..w.stops.len()).collect::<Vec<_>>().windows(2) {
                    let (a, b) = (pair[0], pair[1]);
                    let (Some(ta), Some(tb)) = (walk_turn(s, w, a), walk_turn(s, w, b)) else {
                        continue;
                    };
                    if (ta - tb).abs() > 1.0 {
                        let mid = walk_frame(sample_pic, w, b, Some(a), 0.15, 1.0, size, false);
                        let mt = proj_turn_deg(&mid.view.unwrap().projection);
                        assert!(
                            (mt - ta).abs() > 0.5 && (mt - tb).abs() > 0.5,
                            "stepping across faces glides smoothly: {ta} -> {mt} -> {tb}"
                        );
                        let snap = walk_frame(sample_pic, w, b, Some(a), 0.05, 1.0, size, true);
                        let st = proj_turn_deg(&snap.view.unwrap().projection);
                        assert!(
                            (st - tb).abs() < 1e-2,
                            "Motion: Less snaps immediately across faces: {st} vs {tb}"
                        );
                        return;
                    }
                }
            }
        }
    }

    /// `UND_PARTS_OUT=<folder> cargo test -p und-app-gpui
    /// parts_looks_writes_the_stills -- --ignored` writes one SVG for each
    /// project in each look into `UND_PARTS_OUT/looks`, at 1424 wide, and
    /// the web app also at 1100 and 1920, plus walked states on islands and
    /// the building.
    #[test]
    #[ignore]
    fn parts_looks_writes_the_stills() {
        let Ok(out) = std::env::var("UND_PARTS_OUT") else {
            eprintln!("UND_PARTS_OUT is not set: nothing to write");
            return;
        };
        let folder = std::path::PathBuf::from(out).join("looks");
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        let colors = colors();
        let fonts = fonts_folder();
        for look in ["strips", "islands", "building"] {
            for (project, picture) in all(look) {
                for size in SIZES {
                    if size.0 != 1424.0 && *project != Project::Webapp {
                        continue;
                    }
                    let frame = shown(picture, size);
                    let svg = crate::canvas::parts_svg::to_svg(
                        &frame.ops,
                        size.0,
                        size.1,
                        colors.canvas,
                        &fonts,
                    );
                    let name = format!("{}-{look}-{}.svg", project.name(), size.0);
                    std::fs::write(folder.join(name), svg).unwrap();
                }
                // The web app sample with "looking at past scans" selected,
                // its keys where there is room.
                for size in SIZES
                    .into_iter()
                    .filter(|size| *project == Project::Webapp && size.0 <= 1424.0)
                {
                    let features = &picture.features;
                    let g = features.scene.grounds.iter().position(|ground| {
                        ground.feature.is_some_and(|f| {
                            features.said.explained.features[f].key == "looking-at-past-scans"
                        })
                    });
                    if let Some(g) = g {
                        let frame = selected_frame(picture, g, size);
                        let svg = crate::canvas::parts_svg::to_svg(
                            &frame.ops,
                            size.0,
                            size.1,
                            colors.canvas,
                            &fonts,
                        );
                        let name = format!("{}-{look}-{}-selected.svg", project.name(), size.0);
                        std::fs::write(folder.join(name), svg).unwrap();
                    }
                }
                // Walked states on islands and the building: stop 0 and the
                // cross-floor/island stop on webapp, plus stop 0 on typescript
                // and eight features.
                if matches!(look, "islands" | "building")
                    && matches!(
                        project,
                        Project::Webapp | Project::Typescript | Project::Many(8)
                    )
                {
                    if let Some(way) = picture.features.walks.first() {
                        let stops: &[usize] = if *project == Project::Webapp && way.stops.len() > 1
                        {
                            &[0, 1]
                        } else {
                            &[0]
                        };
                        for &stop in stops {
                            for size in SIZES {
                                if size.0 != 1424.0 && *project != Project::Webapp {
                                    continue;
                                }
                                let frame =
                                    walk_frame(picture, way, stop, None, 30.0, 1.0, size, true);
                                let svg = crate::canvas::parts_svg::to_svg(
                                    &frame.ops,
                                    size.0,
                                    size.1,
                                    colors.canvas,
                                    &fonts,
                                );
                                let name =
                                    format!("{}-{look}-{}-walk-{stop}.svg", project.name(), size.0);
                                std::fs::write(folder.join(name), svg).unwrap();
                            }
                        }
                    }
                }
            }
        }
    }

    /// `UND_PARTS_OUT=<folder> cargo test -p und-app-gpui
    /// parts_looks_writes_the_clip -- --ignored` writes one SVG a frame,
    /// at 30 frames a second, into `UND_PARTS_OUT/looks-frames`: the web
    /// app sample as strips, then islands (with a short walk), then the
    /// building (with a full walk across its floors, including the shared
    /// function stop, and the camera turning toward the active floor's
    /// front face and gliding back out at the end).
    #[test]
    #[ignore]
    fn parts_looks_writes_the_clip() {
        use crate::anim::ease_out_cubic;
        use crate::canvas::stack::StackCamera;

        let Ok(out) = std::env::var("UND_PARTS_OUT") else {
            eprintln!("UND_PARTS_OUT is not set: nothing to write");
            return;
        };
        let folder = std::path::PathBuf::from(out).join("looks-frames");
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        let colors = colors();
        let fonts = fonts_folder();
        let size = (1424.0_f32, 838.0_f32);
        let looks = ["strips", "islands", "building"];
        const FPS: f32 = 30.0;
        // Each look shows this long; a change takes `CHANGE` of it.
        const HOLD: f32 = 8.0;
        const CHANGE: f32 = LOOK_CHANGE;
        // The camera comes round in this long.
        const SWING_TIME: f32 = 1.2;
        const SWING: f32 = 10.0;
        // Each walked stop shows this long, and entering/exiting glides over `GLIDE`.
        const STEP_HOLD: f32 = 1.6;
        const EXIT_HOLD: f32 = 0.8;
        const GLIDE: f32 = crate::anim::CAMERA_GLIDE_MS as f32 / 1000.0;
        let camera = |turn: f32| StackCamera {
            turn,
            ..FIRST_CAMERA
        };
        let frame_in = |look: &'static str, t: f32, turn: f32| {
            let picture = picture(Project::Webapp, look);
            let features = &picture.features;
            build_frame(
                &FrameInput {
                    scene: &features.scene,
                    words: &features.words,
                    camera: camera(turn),
                    colors: &colors,
                    size,
                    t,
                    reduce_motion: false,
                    pointer: None,
                    press: None,
                    follow: [None; 3],
                    mode: PartsMode {
                        can_follow: picture.can_follow,
                        explained: Some(ExplainedMode {
                            agent: "Claude Code",
                            words: Some(&features.said),
                            progress: Progress::Shown,
                        }),
                        ..PartsMode::default()
                    },
                },
                measure(),
            )
        };
        let mut frame_index = 0usize;
        let mut write_frame = |ops: &[DrawOp]| {
            let svg = crate::canvas::parts_svg::to_svg(ops, size.0, size.1, colors.canvas, &fonts);
            std::fs::write(folder.join(format!("f{frame_index:04}.svg")), svg).unwrap();
            frame_index += 1;
        };
        let write_walk =
            |look: &'static str, max_stops: usize, write: &mut dyn FnMut(&[DrawOp])| {
                let pic = picture(Project::Webapp, look);
                let Some(way) = pic.features.walks.first() else {
                    return;
                };
                let count = way.stops.len().min(max_stops);
                if count == 0 {
                    return;
                }
                let walk_len = count as f32 * STEP_HOLD;
                let total_walk = ((walk_len + EXIT_HOLD) * FPS) as usize;
                for f in 0..total_walk {
                    let elapsed = f as f32 / FPS;
                    let frame = if elapsed < walk_len {
                        let stop = ((elapsed / STEP_HOLD) as usize).min(count - 1);
                        let since = elapsed - stop as f32 * STEP_HOLD;
                        let came_from = stop.checked_sub(1);
                        let share = ease_out_cubic((elapsed / GLIDE).clamp(0.0, 1.0));
                        walk_frame(pic, way, stop, came_from, since, share, size, false)
                    } else {
                        let since_exit = elapsed - walk_len;
                        let share = ease_out_cubic((1.0 - since_exit / GLIDE).clamp(0.0, 1.0));
                        walk_exit_frame(pic, way, count - 1, share, size, false)
                    };
                    write(&frame.ops);
                }
            };
        for (k, &look) in looks.iter().enumerate() {
            let hold_frames = (HOLD * FPS) as usize;
            for f in 0..hold_frames {
                let since = f as f32 / FPS;
                let share = ease_out_cubic((since / SWING_TIME).clamp(0.0, 1.0));
                // The new look comes round to the first camera.
                let turn = FIRST_CAMERA.turn - SWING * (1.0 - share) * f32::from(k > 0);
                let new = frame_in(look, since, turn);
                let mut ops = Vec::new();
                if k > 0 && since < CHANGE {
                    // The old look turns on and fades, as `PartsState::fading`
                    // has the app draw it.
                    let old = frame_in(looks[k - 1], 30.0, FIRST_CAMERA.turn + SWING * share);
                    ops = fading(old.ops, since);
                }
                ops.extend(new.ops);
                write_frame(&ops);
            }
            if look == "islands" {
                write_walk("islands", 2, &mut write_frame);
            } else if look == "building" {
                write_walk("building", usize::MAX, &mut write_frame);
            }
        }
    }
}
