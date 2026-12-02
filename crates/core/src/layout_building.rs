//! The picture by feature as a building (board B5, the right look): one
//! floor per feature a coding agent found, stacked like the floors of the
//! Stack (`layout_stack`), and one window per function on the floor's two
//! front faces. `layout_features` lays the same features out as strips and
//! `layout_islands` as islands.
//!
//! The axes are those of `layout_parts`: `x` and `z` lie on the ground and
//! `y` is up. The two front faces are the ones the first camera sees: the
//! face at the smallest `x` (on the left of the screen) and the face at the
//! smallest `z` (on the right). The windows of a floor run in the order of
//! the feature's functions, first along the left face from its far end to
//! the corner, then along the right face from the corner on, so they read
//! from left to right on the screen.
//!
//! The building is a staircase: every floor is as wide as the others and
//! stands on the one below, flush with it at the left and at the back, and
//! set back from it in front by a ledge. So the right faces of all floors
//! are equally long, and their windows stand in columns, one above the
//! other; the left faces form one wall with a stepped edge.
//!
//! A floor's name can stand beside the building, at the left of its floor,
//! as the Stack names its floors; then every ledge is `GROUND_MARGIN` deep
//! and the left faces stay short. Or it can lie on the ledge in front of
//! the floor above (the top floor's name on its roof); then the caller's
//! `name_depth` makes each ledge deeper, and the lower floors' left faces
//! grow by every ledge above them. This file places the boxes and draws
//! nothing.

use crate::explain::{Explained, Feature};
use crate::layout_features::{feature_blocks, MAX_BLOCKS_PER_STRIP};
use crate::layout_parts::{
    lines_of, BlockRole, BlockSize, Box3, DoesNotFit, GroundSide, PartsBlock, PartsGround,
    PartsScene, PartsSlab, BLOCK_DEPTH, BLOCK_GAP, GROUND_MARGIN,
};
use crate::parts::PartKind;
use crate::view::GraphIndex;

/// How tall a floor with one row of windows is: room for a window and a
/// little wall above and below it.
pub const FLOOR_HEIGHT: f32 = WINDOW_HEIGHT + 2.0 * WINDOW_SILL;
/// The most rows of windows a floor holds.
pub const MAX_WINDOW_ROWS: usize = 3;
/// Between two rows of windows on one face.
const ROW_GAP: f32 = 18.0;

/// How tall a floor with `rows` rows of windows is.
pub fn floor_height(rows: usize) -> f32 {
    let rows = rows.max(1) as f32;
    rows * WINDOW_HEIGHT + (rows - 1.0) * ROW_GAP + 2.0 * WINDOW_SILL
}
/// How tall a window is: the height of a short block, so a name written
/// on the window has the room it has on a block.
pub const WINDOW_HEIGHT: f32 = 26.0;
/// How far a window stands out of its face.
pub const WINDOW_DEPTH: f32 = 6.0;
/// How long a window is along its face: as long as a block, so the names
/// that fit on a block fit on a window.
pub const WINDOW_LENGTH: f32 = BLOCK_DEPTH;
/// The wall between the foot of a floor and its windows, and above them.
const WINDOW_SILL: f32 = 9.0;
/// The least room between two windows of a face, and at each end of it.
pub const WINDOW_GAP: f32 = BLOCK_GAP;
/// Lays out the project in `index` by the features in `explained` as a
/// building, one floor per feature, at most `MAX_STRIPS`, the others
/// counted in `left_out_features`.
///
/// - The first feature in the recipe's order is the bottom floor.
/// - The functions of a floor are chosen as for the areas
///   (`build_feature_areas`): a function the map does not know is skipped,
///   a function two features cover stands on its `home` only, at most
///   `MAX_BLOCKS_PER_STRIP` in the order they are first reached, the rest
///   counted in the floor's `left_out_functions`.
/// - A window is a `PartsBlock` with the function's lines and size class.
///   Without the requests every role is `Used`; the frame colors a window
///   by the part of its slab's file, web app or server.
/// - Each window stands on its own undrawn slab, which keeps its file.
/// - No bridges.
///
/// `name_depth` is the room a feature's name needs on the ledge in front
/// of the floor above (or on the top floor's roof), as for strips; each
/// ledge is `GROUND_MARGIN` deeper. For names that stand beside the
/// building, as the Stack's, pass 0: the ledges are then `GROUND_MARGIN`
/// deep, and the windows cover at least about a third of every floor's
/// front faces on the samples the tests measure. This never fails; a project with no feature
/// gives a scene with no floors. The same input gives the same scene
/// every time.
pub fn build_feature_building(
    index: &GraphIndex,
    explained: &Explained,
    name_depth: &dyn Fn(&Feature) -> f32,
) -> Result<PartsScene, DoesNotFit> {
    let (chosen, left_out_features) = feature_blocks(index, explained, |_, _| true);
    let floors: Vec<Floor> = chosen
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
            Floor {
                feature: chosen.feature,
                part: part.unwrap_or(0),
                kind,
                name,
                windows: chosen
                    .nodes
                    .iter()
                    .map(|&node| {
                        let lines = lines_of(index, node);
                        let block = PartsBlock {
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
                        };
                        let file = index.file_of(node).unwrap_or(node);
                        // Server code answers requests: its window takes the
                        // server's color, as its block does on the exact
                        // picture.
                        let server = index
                            .part_number_of(file)
                            .and_then(|part| index.parts().get(part))
                            .is_some_and(|part| part.kind == PartKind::Server);
                        let side = if server {
                            GroundSide::Answers
                        } else {
                            GroundSide::Sends
                        };
                        (file, side, block)
                    })
                    .collect(),
                left_out_functions: chosen.left_out_functions,
                name_depth: name_depth(&explained.features[chosen.feature]).max(0.0),
            }
        })
        .collect();
    let mut scene = place_floors(&floors);
    scene.left_out_features = left_out_features;
    Ok(scene)
}

/// One floor before it is placed.
struct Floor {
    feature: usize,
    part: usize,
    kind: PartKind,
    name: String,
    /// The functions, in order, as blocks with their file and side.
    windows: Vec<(usize, GroundSide, PartsBlock)>,
    left_out_functions: usize,
    name_depth: f32,
}

/// The least length of a face that holds `windows` windows: at least one
/// window's room, so a floor without windows still has a face.
fn face_length(windows: usize) -> f32 {
    let windows = windows.max(1) as f32;
    windows * WINDOW_LENGTH + (windows + 1.0) * WINDOW_GAP
}

/// How many of a floor's `windows` go on its right face, at most `columns`
/// a row. With more than one row, about half go on the left face, so
/// that neither front face stands as a blank wall.
fn on_right(windows: usize, columns: usize, rows: usize) -> usize {
    let most = columns * rows;
    if rows > 1 {
        windows.div_ceil(2).min(most)
    } else {
        windows.min(most)
    }
}

/// The ledge in front of the floor above `floor`, which holds its name.
fn ledge(floor: &Floor) -> f32 {
    GROUND_MARGIN + floor.name_depth
}

/// The sizes of a staircase whose faces hold `rows` rows of windows, its
/// right faces at most `columns` windows a row: the width of every floor,
/// and the place along `z` and the depth of each, bottom floor first.
struct Stairs {
    columns: usize,
    /// The rows the faces may hold.
    rows: usize,
    /// The rows the windows of the floor with the most really fill: the
    /// right face's from the top, the left face's from the bottom.
    used: usize,
    width: f32,
    /// `(z, depth)` of each floor; all end at the same back edge.
    floors: Vec<(f32, f32)>,
}

impl Stairs {
    fn of(floors: &[Floor], columns: usize, rows: usize) -> Stairs {
        let on_right = |floor: &Floor| on_right(floor.windows.len(), columns, rows);
        let width = floors
            .iter()
            .map(|floor| face_length(on_right(floor).min(columns)))
            .fold(face_length(1), f32::max);
        let mut fronts = Vec::with_capacity(floors.len());
        let mut z = 0.0;
        for floor in floors {
            fronts.push(z);
            z += ledge(floor);
        }
        // The back edge: far enough for the top floor's name on its roof
        // and for the windows on every floor's left face.
        let top = floors.len().saturating_sub(1);
        let mut back = floors.last().map_or(0.0, |floor| {
            fronts[top] + (2.0 * GROUND_MARGIN + floor.name_depth).max(face_length(1))
        });
        for (k, floor) in floors.iter().enumerate() {
            let left = floor.windows.len() - on_right(floor);
            back = back.max(fronts[k] + face_length(left.div_ceil(rows)));
        }
        let used = floors
            .iter()
            .map(|floor| {
                let right = on_right(floor);
                let left = floor.windows.len() - right;
                let left_columns = left.div_ceil(rows).max(1);
                (right.div_ceil(columns) + left.div_ceil(left_columns)).min(rows)
            })
            .fold(1, usize::max);
        Stairs {
            columns,
            rows,
            used,
            width,
            floors: fronts.iter().map(|&z| (z, back - z)).collect(),
        }
    }

    /// The smallest share of the rows of the two front faces of a floor
    /// that its windows cover.
    fn covered(&self, floors: &[Floor]) -> f32 {
        // (Of each row's length.)
        floors
            .iter()
            .zip(&self.floors)
            .map(|(floor, &(_, depth))| {
                floor.windows.len() as f32 * WINDOW_LENGTH
                    / ((self.width + depth) * self.used as f32)
            })
            .fold(1.0, f32::min)
    }
}

/// Places the floors, bottom floor first, and their windows.
///
/// A floor's windows go on its right face first, at most `columns` a row
/// (with more than one row, about half of them), and the others on its
/// left face. `columns` is chosen so that the
/// floor whose windows cover the least of its front faces covers as much
/// as it can (of two equal choices, more columns): the building is only
/// as wide as the floors' windows need, and a long left face holds
/// windows rather than standing empty.
fn place_floors(floors: &[Floor]) -> PartsScene {
    let count = floors.len();
    // Of the choices whose windows fill all `rows` rows (none for rows
    // the windows cannot fill), the best covered.
    let best_for = |rows: usize| {
        (1..=MAX_BLOCKS_PER_STRIP)
            .map(|columns| Stairs::of(floors, columns, rows))
            .filter(|stairs| stairs.used == rows)
            .reduce(|best, next| {
                if next.covered(floors) >= best.covered(floors) - 1e-4 {
                    next
                } else {
                    best
                }
            })
    };
    // As few rows as make the building about as tall as its footprint is
    // long; else the most the windows fill.
    let tall = |stairs: &Stairs| {
        let long = stairs
            .width
            .max(stairs.floors.first().map_or(0.0, |&(_, depth)| depth));
        count as f32 * floor_height(stairs.used) / long.max(1.0)
    };
    let choices: Vec<Stairs> = (1..=MAX_WINDOW_ROWS).filter_map(best_for).collect();
    let tall_enough = choices.iter().position(|stairs| tall(stairs) >= 1.0 - 1e-4);
    let mut choices = choices.into_iter();
    let stairs = match tall_enough {
        Some(at) => choices.nth(at),
        None => choices.last(),
    }
    .expect("one row is always filled");
    let rows = stairs.rows;
    let height = floor_height(stairs.used);

    let mut scene = PartsScene {
        grounds: Vec::with_capacity(count),
        bridges: Vec::new(),
        left_out_bridges: 0,
        other_requests: 0,
        left_out_features: 0,
    };
    for (k, floor) in floors.iter().enumerate() {
        let (z, depth) = stairs.floors[k];
        let width = stairs.width;
        let base = k as f32 * height;
        let right = on_right(floor.windows.len(), stairs.columns, rows);
        let left = floor.windows.len() - right;
        // The rows from the top, so the windows read like lines of text.
        let window_y = |row: usize| {
            base + height - WINDOW_SILL - (row + 1) as f32 * WINDOW_HEIGHT - row as f32 * ROW_GAP
        };
        let left_columns = left.div_ceil(rows).max(1);
        // The left face's rows end at the bottom row, so that with the
        // right face's rows from the top every row holds a window.
        let first_left_row = rows - left.div_ceil(left_columns).min(rows);
        let mut slabs = Vec::with_capacity(floor.windows.len());
        for (number, (file, side, block)) in floor.windows.iter().enumerate() {
            let area = if number < left {
                // The left face, from its far end toward the corner, with
                // equal gaps.
                let columns = left_columns as f32;
                let gap = (depth - columns * WINDOW_LENGTH) / (columns + 1.0);
                let (row, column) = (
                    first_left_row + number / left_columns,
                    number % left_columns,
                );
                let step = column as f32 + 1.0;
                Box3 {
                    x: -WINDOW_DEPTH,
                    y: window_y(row),
                    z: z + depth - step * (gap + WINDOW_LENGTH),
                    width: WINDOW_DEPTH,
                    height: WINDOW_HEIGHT,
                    depth: WINDOW_LENGTH,
                }
            } else {
                // The right face, from the corner on, in the columns that
                // every floor shares.
                let at = number - left;
                let (row, column) = (at / stairs.columns, at % stairs.columns);
                Box3 {
                    x: WINDOW_GAP + column as f32 * (WINDOW_LENGTH + WINDOW_GAP),
                    y: window_y(row),
                    z: z - WINDOW_DEPTH,
                    width: WINDOW_LENGTH,
                    height: WINDOW_HEIGHT,
                    depth: WINDOW_DEPTH,
                }
            };
            let mut block = block.clone();
            block.area = area;
            slabs.push(PartsSlab {
                file: *file,
                row: 0,
                blocks: vec![block],
                left_out_functions: 0,
                drawn: false,
                side: *side,
                area: Box3 {
                    height: 0.0,
                    ..area
                },
            });
        }
        scene.grounds.push(PartsGround {
            part: floor.part,
            kind: floor.kind,
            name: floor.name.clone(),
            side: GroundSide::Sends,
            slabs,
            quiet_files: 0,
            left_out_functions: floor.left_out_functions,
            feature: Some(floor.feature),
            area: Box3 {
                x: 0.0,
                y: base,
                z,
                width,
                height,
                depth,
            },
        });
    }
    // Like the other pictures, the scene starts at `x = 0` and `z = 0`.
    if !scene.grounds.is_empty() {
        let bounds = scene.bounds();
        scene.shift(-bounds.x, -bounds.z);
    }
    scene
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::PathBuf;

    use super::*;
    use crate::layout_features::tests::{explained, feature, fixture, many, picture, plan, webapp};
    use crate::layout_features::{MAX_BLOCKS_PER_STRIP, MAX_STRIPS, NAME_DEPTH};
    use crate::layout_parts::tests::{assert_no_box_overlaps, owned, project, SAMPLE};
    use crate::layout_parts::{BlockRef, PartsItem};
    use crate::layout_stack::StackProjection;

    /// Between a name beside the building and the building.
    const NAME_BESIDE_GAP: f32 = 16.0;

    fn beside(_: &Feature) -> f32 {
        0.0
    }

    fn least(_: &Feature) -> f32 {
        NAME_DEPTH
    }

    fn windows(scene: &PartsScene, floor: usize) -> Vec<Box3> {
        scene.grounds[floor]
            .slabs
            .iter()
            .map(|slab| slab.blocks[0].area)
            .collect()
    }

    /// The room the app gives a feature's name (`name_depth` of the app's
    /// `parts_features`, with its wide estimate of a bold name): the name
    /// is 24 units tall on a 1.3 line and 0.62 of its size wide a letter,
    /// and runs to the right on the screen.
    fn app_depth(feature: &Feature) -> f32 {
        let (width, height) = name_size(&feature.name);
        let (right, up) = name_steps();
        let tallest = BlockSize::Long.height() * 35.264f32.to_radians().cos() * up.1;
        6.0 + height * up.1 - width * right.1 + tallest + 16.0 - GROUND_MARGIN
    }

    fn name_size(name: &str) -> (f32, f32) {
        (
            name.to_lowercase().chars().count() as f32 * 24.0 * 0.62,
            24.0 * 1.3,
        )
    }

    fn name_steps() -> ((f32, f32), (f32, f32)) {
        let (sin_turn, cos_turn) = 45f32.to_radians().sin_cos();
        let sin_tilt = 35.264f32.to_radians().sin();
        (
            (cos_turn, -sin_turn),
            (sin_turn / sin_tilt, cos_turn / sin_tilt),
        )
    }

    /// Where each floor's name is drawn at the first camera, as the app
    /// draws a strip's name at its far edge: here the far edge of the
    /// ledge in front of the floor above, or of the top floor's roof. The
    /// left, top, right and bottom of the name on the screen.
    fn name_boxes(scene: &PartsScene, explained: &Explained, beside: bool) -> Vec<[f32; 4]> {
        let projection = StackProjection::new(45.0, 35.264);
        let (middle_x, middle_z) = scene.middle();
        let (_, up) = name_steps();
        (0..scene.grounds.len())
            .map(|k| {
                let a = scene.grounds[k].area;
                if beside {
                    // Beside the building, as the Stack names its floors:
                    // ending a gap left of the floor's back left corner,
                    // in the middle of the floor's height.
                    let name = &explained.features[scene.grounds[k].feature.unwrap()].name;
                    let (width, height) = name_size(name);
                    let (x, y) = projection.project(
                        a.x - WINDOW_DEPTH - middle_x,
                        a.y + a.height / 2.0,
                        a.z + a.depth - middle_z,
                    );
                    let right = x - NAME_BESIDE_GAP;
                    return [right - width, y - height / 2.0, right, y + height / 2.0];
                }
                let far = match scene.grounds.get(k + 1) {
                    Some(above) => above.area.z,
                    None => a.z + a.depth,
                };
                let name = &explained.features[scene.grounds[k].feature.unwrap()].name;
                let (width, height) = name_size(name);
                let (x, y) = projection.project(
                    a.x + 6.0 + height * up.0 - middle_x,
                    a.y + a.height,
                    far - 6.0 - middle_z,
                );
                [x, y, x + width, y + height]
            })
            .collect()
    }

    /// The outline of a box on the screen at the first camera.
    fn screen_shape(scene: &PartsScene, a: Box3) -> Vec<(f32, f32)> {
        let projection = StackProjection::new(45.0, 35.264);
        let (middle_x, middle_z) = scene.middle();
        let mut points: Vec<(f32, f32)> = Vec::new();
        for x in [a.x, a.x + a.width] {
            for y in [a.y, a.y + a.height] {
                for z in [a.z, a.z + a.depth] {
                    points.push(projection.project(x - middle_x, y, z - middle_z));
                }
            }
        }
        points
    }

    /// Whether a rectangle on the screen and the hull of some points meet,
    /// by the axes of the rectangle and of every pair of points.
    fn meets(rect: [f32; 4], points: &[(f32, f32)]) -> bool {
        let corners = [
            (rect[0], rect[1]),
            (rect[2], rect[1]),
            (rect[2], rect[3]),
            (rect[0], rect[3]),
        ];
        let mut axes = vec![(1.0, 0.0), (0.0, 1.0)];
        for (i, p) in points.iter().enumerate() {
            for q in &points[i + 1..] {
                axes.push((q.1 - p.1, p.0 - q.0));
            }
        }
        axes.iter().all(|&(ax, ay)| {
            let span = |set: &[(f32, f32)]| {
                set.iter()
                    .fold((f32::MAX, f32::MIN), |(low, high), &(x, y)| {
                        let d = x * ax + y * ay;
                        (low.min(d), high.max(d))
                    })
            };
            let (a0, a1) = span(&corners);
            let (b0, b1) = span(points);
            // Only an axis that really separates the two counts; with all
            // pairs of points tried, the hull's own edges are among them.
            !(a1 <= b0 + 1e-3 || b1 <= a0 + 1e-3)
        })
    }

    /// No floor's name lies over a window or over another name.
    fn assert_names_clear(scene: &PartsScene, explained: &Explained, beside: bool, label: &str) {
        let names = name_boxes(scene, explained, beside);
        for (k, name) in names.iter().enumerate() {
            for (j, other) in names.iter().enumerate().skip(k + 1) {
                let apart = name[2] <= other[0]
                    || other[2] <= name[0]
                    || name[3] <= other[1]
                    || other[3] <= name[1];
                assert!(apart, "{label}: the names of floors {k} and {j} meet");
            }
            for g in 0..scene.grounds.len() {
                for (slab, w) in windows(scene, g).into_iter().enumerate() {
                    assert!(
                        !meets(*name, &screen_shape(scene, w)),
                        "{label}: the name of floor {k} lies over window {slab} of floor {g}"
                    );
                }
            }
        }
    }

    /// The share of the two front faces of each floor its windows cover.
    fn covered(scene: &PartsScene) -> Vec<f32> {
        scene
            .grounds
            .iter()
            .map(|ground| {
                let a = ground.area;
                ground.slabs.len() as f32 * WINDOW_LENGTH / (a.width + a.depth)
            })
            .collect()
    }

    /// Everything the building promises.
    fn assert_tidy(scene: &PartsScene, label: &str) {
        assert_no_box_overlaps(scene);
        assert!(scene.bridges.is_empty(), "{label}: no bridges");
        for (k, ground) in scene.grounds.iter().enumerate() {
            let a = ground.area;
            assert!(ground.feature.is_some(), "{label}");
            let floor = scene.grounds[0].area.height;
            assert!(
                (1..=MAX_WINDOW_ROWS).any(|rows| floor == floor_height(rows)),
                "{label}"
            );
            assert_eq!(
                a.y,
                k as f32 * floor,
                "{label}: floor {k} stands on the one below"
            );
            assert_eq!(a.height, floor);
            if k > 0 {
                // As wide as the floor below, flush with it at the left and
                // at the back, set back in front by at least the margin.
                let b = scene.grounds[k - 1].area;
                assert_eq!((a.x, a.width), (b.x, b.width), "{label}: floor {k}");
                assert!(
                    (a.z + a.depth - (b.z + b.depth)).abs() < 0.01,
                    "{label}: floor {k} back"
                );
                assert!(
                    a.z - b.z >= GROUND_MARGIN - 0.01,
                    "{label}: floor {k} front"
                );
            }
            // The windows of the right face stand in the shared columns.
            for w in windows(scene, k).iter().filter(|w| w.width > w.depth) {
                let column = (w.x - a.x - WINDOW_GAP) / (WINDOW_LENGTH + WINDOW_GAP);
                assert!((column - column.round()).abs() < 1e-3, "{label}: floor {k}");
            }
            for slab in &ground.slabs {
                assert!(!slab.drawn && slab.area.height == 0.0 && slab.blocks.len() == 1);
            }
            // Windows on the two front faces only, within the face and
            // within the floor's height, never at an edge.
            for w in windows(scene, k) {
                assert!(
                    a.y < w.y && w.y + w.height < a.y + a.height,
                    "{label}: floor {k}"
                );
                let on_left = w.x + w.width == a.x
                    && a.z + WINDOW_GAP - 0.01 <= w.z
                    && w.z + w.depth <= a.z + a.depth - WINDOW_GAP + 0.01;
                let on_right = w.z + w.depth == a.z
                    && a.x + WINDOW_GAP - 0.01 <= w.x
                    && w.x + w.width <= a.x + a.width - WINDOW_GAP + 0.01;
                assert!(
                    on_left != on_right,
                    "{label}: floor {k}: a window off the front faces"
                );
            }
        }
        for (turn, tilt) in [(45.0, 35.264), (-30.0, 27.0), (120.0, 60.0), (0.0, 90.0)] {
            let projection = StackProjection::new(turn, tilt);
            crate::layout_parts::tests::assert_paints_back_to_front(
                scene,
                &projection,
                &format!("{label}, turn {turn}"),
            );
            // Each window on a face the camera sees is painted after the
            // floor it stands out of. (A window on a face turned away is
            // behind its floor, and `assert_paints_back_to_front` checks
            // that it comes first where they meet.)
            let order = scene.paint_order(&projection);
            let at = |item: PartsItem| order.iter().position(|&i| i == item).unwrap();
            for g in 0..scene.grounds.len() {
                for (slab, w) in windows(scene, g).into_iter().enumerate() {
                    let seen = if w.width < w.depth {
                        projection.sees_low_x()
                    } else {
                        projection.sees_low_z()
                    };
                    if !seen || tilt >= 90.0 {
                        continue;
                    }
                    let window = PartsItem::Block(BlockRef {
                        ground: g,
                        slab,
                        block: 0,
                    });
                    assert!(
                        at(PartsItem::Ground(g)) < at(window),
                        "{label}, turn {turn}"
                    );
                }
            }
        }
        if !scene.grounds.is_empty() {
            let bounds = scene.bounds();
            assert_eq!((bounds.x, bounds.z), (0.0, 0.0), "{label}");
        }
    }

    #[test]
    fn the_sample_project_is_one_floor_per_feature() {
        let (index, _, explained) = webapp("building");
        let scene = build_feature_building(&index, &explained, &least).unwrap();
        let keys: Vec<&str> = scene
            .grounds
            .iter()
            .map(|g| explained.features[g.feature.unwrap()].key.as_str())
            .collect();
        assert_eq!(keys, explained.recipe.order);
        // As many windows as the functions shown, in their order.
        let (chosen, _) = feature_blocks(&index, &explained, |_, _| true);
        for (k, chosen) in chosen.iter().enumerate() {
            let nodes: Vec<usize> = scene.grounds[k]
                .slabs
                .iter()
                .map(|slab| slab.blocks[0].node)
                .collect();
            assert_eq!(nodes, chosen.nodes, "floor {k}");
            assert_eq!(
                scene.grounds[k].left_out_functions,
                chosen.left_out_functions
            );
        }
        let names = |k: usize| -> Vec<&str> {
            scene.grounds[k]
                .slabs
                .iter()
                .map(|slab| index.nodes()[slab.blocks[0].node].name.as_str())
                .collect()
        };
        assert_eq!(names(0), ["start", "uploadVideo", "postJson"]);
        // Server functions are windows too, on the floor of their feature.
        assert!(names(2).contains(&"create_scan"));
        // A window keeps its file, which tells web app from server.
        for ground in &scene.grounds {
            for slab in &ground.slabs {
                assert_eq!(Some(slab.file), index.file_of(slab.blocks[0].node));
            }
        }
        assert_tidy(&scene, "webapp");
        assert_eq!(
            build_feature_building(&index, &explained, &least).unwrap(),
            scene
        );
    }

    #[test]
    fn a_project_without_a_server_is_a_building_too() {
        let (index, _, explained) = fixture("typescript", "typescript-areas.json", "building-ts");
        let scene = build_feature_building(&index, &explained, &least).unwrap();
        assert_eq!(
            scene.grounds.len(),
            explained.features.len().min(MAX_STRIPS)
        );
        assert!(scene.grounds.iter().any(|g| !g.slabs.is_empty()));
        assert_tidy(&scene, "typescript");
    }

    #[test]
    fn ten_features_are_eight_floors_and_two_counted() {
        let (index, _, explained) = many(10);
        let scene = build_feature_building(&index, &explained, &least).unwrap();
        assert_eq!(scene.grounds.len(), MAX_STRIPS);
        assert_eq!(scene.left_out_features, 2);
        assert_tidy(&scene, "10 features");
    }

    #[test]
    fn a_feature_with_twenty_functions_shows_eight_windows() {
        let mut source = String::new();
        for k in 0..20 {
            source.push_str(&format!(
                "export function step{k}() {{\n  return {k};\n}}\n"
            ));
        }
        let (index, _) = project(&owned(&[("src/steps.ts", source.as_str())]));
        let ids: Vec<String> = (0..20).map(|k| format!("src/steps.ts#step{k}")).collect();
        let ids: Vec<&str> = ids.iter().map(String::as_str).collect();
        let explained = explained(vec![feature("stepping", &ids, &[])], &[], &[]);
        let scene = build_feature_building(&index, &explained, &least).unwrap();
        assert_eq!(scene.grounds[0].slabs.len(), MAX_BLOCKS_PER_STRIP);
        assert_eq!(scene.grounds[0].left_out_functions, 12);
        assert_tidy(&scene, "twenty functions");
    }

    #[test]
    fn a_floor_without_windows_and_a_long_name_keep_their_room() {
        let (index, _) = project(&owned(SAMPLE));
        let features = vec![
            feature(
                "uploading",
                &["web/src/api.ts#createScan", "web/src/api.ts#uploadVideo"],
                &[],
            ),
            // Its only function stands on its home, the first floor.
            feature("again", &["web/src/api.ts#createScan"], &[]),
            feature("listing", &["web/src/api.ts#listScans"], &[]),
        ];
        let explained = explained(features, &[], &[]);
        let long = |feature: &Feature| {
            if feature.key == "uploading" {
                300.0
            } else {
                NAME_DEPTH
            }
        };
        let scene = build_feature_building(&index, &explained, &long).unwrap();
        assert!(scene.grounds[1].slabs.is_empty());
        let ledge = scene.grounds[1].area.z - scene.grounds[0].area.z;
        assert!(ledge >= GROUND_MARGIN + 300.0 - 0.01);
        let roof = scene.grounds[2].area.depth;
        assert!(roof >= 2.0 * GROUND_MARGIN + NAME_DEPTH - 0.01);
        assert_tidy(&scene, "no windows, long name");
    }

    #[test]
    fn one_to_sixteen_features_stay_tidy_and_item_at_finds_a_window() {
        for count in [1, 3, 8, 16] {
            let (index, _, explained) = many(count);
            let scene = build_feature_building(&index, &explained, &least).unwrap();
            assert_eq!(scene.grounds.len(), count.min(MAX_STRIPS));
            assert_tidy(&scene, &format!("{count} features"));
            let projection = StackProjection::new(45.0, 35.264);
            let (middle_x, middle_z) = scene.middle();
            let top = scene.grounds.len() - 1;
            for slab in 0..scene.grounds[top].slabs.len() {
                // The middle of the window's outer face.
                let w = scene.grounds[top].slabs[slab].blocks[0].area;
                let (x, z) = if w.width < w.depth {
                    (w.x, w.z + w.depth / 2.0)
                } else {
                    (w.x + w.width / 2.0, w.z)
                };
                let (px, py) = projection.project(x - middle_x, w.y + w.height / 2.0, z - middle_z);
                assert_eq!(
                    scene.item_at(&projection, px, py),
                    Some(PartsItem::Block(BlockRef {
                        ground: top,
                        slab,
                        block: 0
                    })),
                    "{count} features"
                );
            }
        }
    }

    /// The samples the covering is measured on: both fixtures and 1, 3
    /// and 8 features.
    fn samples(test: &str) -> Vec<(String, GraphIndex, Explained)> {
        let mut cases: Vec<(String, GraphIndex, Explained)> = Vec::new();
        let (index, _, e) = webapp(&format!("{test}-webapp"));
        cases.push(("webapp".into(), index, e));
        let (index, _, e) = fixture("typescript", "typescript-areas.json", &format!("{test}-ts"));
        cases.push(("typescript".into(), index, e));
        for count in [1, 3, 8] {
            let (index, _, e) = many(count);
            cases.push((format!("{count} features"), index, e));
        }
        cases
    }

    #[test]
    fn few_floors_take_more_rows_so_the_building_is_about_as_tall_as_long() {
        for (label, index, explained) in samples("building-tall") {
            let scene = build_feature_building(&index, &explained, &beside).unwrap();
            let a = scene.grounds[0].area;
            let rows = (1..=MAX_WINDOW_ROWS)
                .find(|&rows| a.height == floor_height(rows))
                .expect("a floor of whole rows");
            let tall = scene.grounds.len() as f32 * a.height;
            let long = a.width.max(a.depth);
            // As tall as long, or as many rows as the windows fill.
            assert!(
                tall >= long - 1e-3 || rows > 1,
                "{label}: {tall} tall, {long} long"
            );
            // No floor with as many windows as rows has an empty row.
            for ground in &scene.grounds {
                if ground.slabs.len() < rows {
                    continue;
                }
                let base = ground.area.y;
                for row in 0..rows {
                    let top = base + ground.area.height
                        - WINDOW_SILL
                        - row as f32 * (WINDOW_HEIGHT + ROW_GAP);
                    assert!(
                        ground.slabs.iter().any(|slab| {
                            let a = slab.blocks[0].area;
                            (a.y + a.height - top).abs() < 1e-3
                        }),
                        "{label}: row {row} of {} is empty",
                        ground.name
                    );
                }
            }
            if scene.grounds.len() >= 8 {
                assert_eq!(rows, 1, "{label}: eight floors keep one row");
            }
        }
    }

    #[test]
    fn with_names_beside_windows_cover_a_third_of_the_front_faces() {
        for (label, index, explained) in samples("building-beside") {
            let scene = build_feature_building(&index, &explained, &beside).unwrap();
            for (k, share) in covered(&scene).into_iter().enumerate() {
                assert!(share >= 0.35, "{label}: floor {k} is {share:.2} covered");
            }
            assert_names_clear(&scene, &explained, true, &label);
            assert_tidy(&scene, &label);
        }
    }

    #[test]
    fn names_on_the_ledges_lie_over_no_window_and_no_name() {
        for (label, index, explained) in samples("building-ledges") {
            let scene = build_feature_building(&index, &explained, &app_depth).unwrap();
            assert_names_clear(&scene, &explained, false, &label);
            assert_tidy(&scene, &label);
        }
    }

    /// A picture of the building with each name where the app draws it.
    fn building_picture(
        index: &GraphIndex,
        scene: &PartsScene,
        explained: &Explained,
        beside: bool,
    ) -> String {
        let blank = vec![String::new(); explained.features.len()];
        let svg = picture(index, scene, &blank);
        let names: String = name_boxes(scene, explained, beside)
            .iter()
            .zip(&scene.grounds)
            .map(|(name, ground)| {
                let text = explained.features[ground.feature.unwrap()].name.to_lowercase();
                format!(
                    "<text x=\"{:.1}\" y=\"{:.1}\" font-size=\"24\" fill=\"#f2f2f2\" font-family=\"sans-serif\" font-weight=\"bold\" text-anchor=\"{}\">{text}</text>",
                    if beside { name[2] } else { name[0] },
                    name[1] + 24.0,
                    if beside { "end" } else { "start" }
                )
            })
            .collect();
        // The names may reach past the boxes: widen the view to the left.
        let svg = svg.replace("</svg>", &format!("{names}</svg>"));
        let left = name_boxes(scene, explained, beside)
            .iter()
            .map(|name| name[0])
            .fold(f32::MAX, f32::min);
        widen(&svg, left - 20.0)
    }

    /// Moves the left edge of an SVG's view to `left` when that is further
    /// left, keeping its right edge.
    fn widen(svg: &str, left: f32) -> String {
        let start = svg.find("viewBox=\"").unwrap() + 9;
        let end = start + svg[start..].find('"').unwrap();
        let numbers: Vec<f32> = svg[start..end]
            .split(' ')
            .map(|n| n.parse().unwrap())
            .collect();
        if left >= numbers[0] {
            return svg.to_string();
        }
        let width = numbers[2] + numbers[0] - left;
        let view = format!("{left:.1} {:.1} {width:.1} {:.1}", numbers[1], numbers[3]);
        let svg = format!("{}{}{}", &svg[..start], view, &svg[end..]);
        svg.replacen(
            &format!("width=\"{:.0}\"", numbers[2] * 1.5),
            &format!("width=\"{:.0}\"", width * 1.5),
            1,
        )
        .replacen(
            &format!("<rect x=\"{:.1}\"", numbers[0]),
            &format!("<rect x=\"{left:.1}\""),
            1,
        )
    }

    /// Writes SVG pictures of the building when `UND_FEATURE_SVG` names a
    /// folder; without it, the test does nothing.
    #[test]
    fn write_building_pictures_to_look_at() {
        let Some(folder) = std::env::var_os("UND_FEATURE_SVG") else {
            return;
        };
        let folder = PathBuf::from(folder);
        fs::create_dir_all(&folder).unwrap();
        for (label, index, explained) in samples("building-pictures") {
            let file = label.replace(" features", "");
            for (how, depth, beside_names) in [
                ("beside", beside as fn(&Feature) -> f32, true),
                ("ledges", app_depth as fn(&Feature) -> f32, false),
            ] {
                let scene = build_feature_building(&index, &explained, &depth).unwrap();
                fs::write(
                    folder.join(format!("building-{file}-{how}.svg")),
                    building_picture(&index, &scene, &explained, beside_names),
                )
                .unwrap();
                fs::write(
                    folder.join(format!("building-{file}-{how}-plan.svg")),
                    plan(&index, &scene),
                )
                .unwrap();
            }
        }
    }
}
