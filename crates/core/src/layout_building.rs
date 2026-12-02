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
//! Each floor stands on the one below and is set back from it on every
//! side, so a ledge runs around it; the floor's name lies on the ledge in
//! front of the floor above it (the top floor's name on its roof). A floor
//! is as large as its own windows, its name and the floors above it need,
//! so the building is a stepped pyramid that every floor fits on. This file
//! places the boxes and draws nothing.

use crate::explain::{Explained, Feature};
use crate::layout_features::{feature_blocks, NAME_DEPTH};
use crate::layout_parts::{
    lines_of, BlockRole, BlockSize, Box3, DoesNotFit, GroundSide, PartsBlock, PartsGround,
    PartsScene, PartsSlab, BLOCK_DEPTH, BLOCK_GAP, GROUND_MARGIN,
};
use crate::parts::PartKind;
use crate::view::GraphIndex;

/// How tall one floor is: room for a window and a little wall above and
/// below it.
pub const FLOOR_HEIGHT: f32 = WINDOW_HEIGHT + 2.0 * WINDOW_SILL;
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
/// How far a floor is set back from the floor below, on every side: the
/// margin of a ground. In front, more: the ledge there holds the name of
/// the floor below.
pub const SETBACK: f32 = GROUND_MARGIN;

/// One floor before it is placed.
struct Floor {
    feature: usize,
    part: usize,
    kind: PartKind,
    name: String,
    /// The functions, in order, as blocks with their file.
    windows: Vec<(usize, PartsBlock)>,
    left_out_functions: usize,
    name_depth: f32,
}

impl Floor {
    /// The fewest windows the left face must hold so that the floor is as
    /// small as it can be: half, the odd one on the left.
    fn least_on_left(&self) -> usize {
        self.windows.len().div_ceil(2)
    }
}

/// How many of `windows` windows go on the left face of a floor whose left
/// face is `depth` long and right face `width` long: the share that leaves
/// the gaps on the two faces most alike, so a long face does not stand
/// empty. Of two equal shares, the one with more on the left.
fn on_left(windows: usize, width: f32, depth: f32) -> usize {
    let gap =
        |length: f32, count: usize| (length - count as f32 * WINDOW_LENGTH) / (count as f32 + 1.0);
    (0..=windows)
        .filter(|&left| {
            face_length(left) <= depth + 1e-3 && face_length(windows - left) <= width + 1e-3
        })
        .min_by(|&a, &b| {
            let unlike = |left: usize| (gap(depth, left) - gap(width, windows - left)).abs();
            unlike(a).total_cmp(&unlike(b)).then(b.cmp(&a))
        })
        .unwrap_or(windows.div_ceil(2))
}

/// The least length of a face that holds `windows` windows: at least one
/// window's room, so a floor without windows still has a face.
fn face_length(windows: usize) -> f32 {
    let windows = windows.max(1) as f32;
    windows * WINDOW_LENGTH + (windows + 1.0) * WINDOW_GAP
}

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
/// `name_depth` is the room a feature's name needs, as for strips: here
/// it is the depth of the ledge in front of the floor above (or of the
/// roof of the top floor). This never fails; a project with no feature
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
                        (index.file_of(node).unwrap_or(node), block)
                    })
                    .collect(),
                left_out_functions: chosen.left_out_functions,
                name_depth: name_depth(&explained.features[chosen.feature]).max(NAME_DEPTH),
            }
        })
        .collect();
    let mut scene = place_floors(&floors);
    scene.left_out_features = left_out_features;
    Ok(scene)
}

/// The room in front of the floor above floor `k`: the ledge its name
/// lies on.
fn front_ledge(floor: &Floor) -> f32 {
    SETBACK.max(GROUND_MARGIN + floor.name_depth)
}

/// Places the floors, bottom floor first, and their windows.
fn place_floors(floors: &[Floor]) -> PartsScene {
    let count = floors.len();
    // The size of each floor, from the top down: its own windows, and room
    // for the floor above with the ledges around it.
    let mut sizes = vec![(0.0f32, 0.0f32); count];
    for k in (0..count).rev() {
        let floor = &floors[k];
        let left = floor.least_on_left();
        let right = floor.windows.len() - left;
        // Along `x` the right face, along `z` the left face.
        let mut width = face_length(right);
        let mut depth = face_length(left);
        if k + 1 < count {
            let (above_width, above_depth) = sizes[k + 1];
            width = width.max(above_width + 2.0 * SETBACK);
            depth = depth.max(above_depth + SETBACK + front_ledge(floor));
        } else {
            // The top floor's name lies on its roof, at the far edge.
            depth = depth.max(2.0 * GROUND_MARGIN + floor.name_depth);
        }
        sizes[k] = (width, depth);
    }
    // The corner of each floor, from the bottom up: centered along `x`;
    // along `z`, the ledge in front and any room left over shared evenly.
    let mut corners = vec![(0.0f32, 0.0f32); count];
    for k in 1..count {
        let (x, z) = corners[k - 1];
        let (width, depth) = sizes[k - 1];
        let (above_width, above_depth) = sizes[k];
        let front = front_ledge(&floors[k - 1]);
        let spare = depth - above_depth - SETBACK - front;
        corners[k] = (x + (width - above_width) / 2.0, z + front + spare / 2.0);
    }

    let mut scene = PartsScene {
        grounds: Vec::with_capacity(count),
        bridges: Vec::new(),
        left_out_bridges: 0,
        other_requests: 0,
        left_out_features: 0,
    };
    for (k, floor) in floors.iter().enumerate() {
        let (x, z) = corners[k];
        let (width, depth) = sizes[k];
        let base = k as f32 * FLOOR_HEIGHT;
        let left = on_left(floor.windows.len(), width, depth);
        let window_y = base + WINDOW_SILL;
        let spread = |length: f32, windows: usize| {
            (length - windows as f32 * WINDOW_LENGTH) / (windows as f32 + 1.0)
        };
        let mut slabs = Vec::with_capacity(floor.windows.len());
        for (number, (file, block)) in floor.windows.iter().enumerate() {
            let area = if number < left {
                // The left face, from its far end toward the corner.
                let gap = spread(depth, left);
                let step = number as f32 + 1.0;
                Box3 {
                    x: x - WINDOW_DEPTH,
                    y: window_y,
                    z: z + depth - step * (gap + WINDOW_LENGTH),
                    width: WINDOW_DEPTH,
                    height: WINDOW_HEIGHT,
                    depth: WINDOW_LENGTH,
                }
            } else {
                // The right face, from the corner on.
                let on_right = floor.windows.len() - left;
                let gap = spread(width, on_right);
                let at = (number - left) as f32;
                Box3 {
                    x: x + gap * (at + 1.0) + WINDOW_LENGTH * at,
                    y: window_y,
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
                x,
                y: base,
                z,
                width,
                height: FLOOR_HEIGHT,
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
    use crate::layout_features::{MAX_BLOCKS_PER_STRIP, MAX_STRIPS};
    use crate::layout_parts::tests::{assert_no_box_overlaps, owned, project, SAMPLE};
    use crate::layout_parts::{BlockRef, PartsItem};
    use crate::layout_stack::StackProjection;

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

    /// Everything the building promises.
    fn assert_tidy(scene: &PartsScene, label: &str) {
        assert_no_box_overlaps(scene);
        assert!(scene.bridges.is_empty(), "{label}: no bridges");
        for (k, ground) in scene.grounds.iter().enumerate() {
            let a = ground.area;
            assert!(ground.feature.is_some(), "{label}");
            assert_eq!(
                a.y,
                k as f32 * FLOOR_HEIGHT,
                "{label}: floor {k} stands on the one below"
            );
            assert_eq!(a.height, FLOOR_HEIGHT);
            if k > 0 {
                // Set back on every side, smaller or equal.
                let b = scene.grounds[k - 1].area;
                assert!(a.x - b.x >= SETBACK - 0.01, "{label}: floor {k} left");
                assert!(
                    b.x + b.width - (a.x + a.width) >= SETBACK - 0.01,
                    "{label}: floor {k} right"
                );
                assert!(a.z - b.z >= SETBACK - 0.01, "{label}: floor {k} front");
                assert!(
                    b.z + b.depth - (a.z + a.depth) >= SETBACK - 0.01,
                    "{label}: floor {k} back"
                );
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

    /// Writes SVG pictures of the building when `UND_FEATURE_SVG` names a
    /// folder; without it, the test does nothing.
    #[test]
    fn write_building_pictures_to_look_at() {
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
        let (index, _, explained) = webapp("building-pictures");
        let scene = build_feature_building(&index, &explained, &least).unwrap();
        write("building-webapp", &index, &scene, &explained);
        let (index, _, explained) = fixture(
            "typescript",
            "typescript-areas.json",
            "building-pictures-ts",
        );
        let scene = build_feature_building(&index, &explained, &least).unwrap();
        write("building-typescript", &index, &scene, &explained);
        for count in [1, 3, 8] {
            let (index, _, explained) = many(count);
            let scene = build_feature_building(&index, &explained, &least).unwrap();
            write(&format!("building-{count}"), &index, &scene, &explained);
        }
    }
}
