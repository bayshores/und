//! The picture of a command-line tool (board A3): the tool's ground with
//! one block per command, its library's ground with one block per library
//! file a command leads to, and one bridge per command from its block to
//! that file.
//!
//! The axes, units and boxes are those of the web app picture
//! (`layout_parts`), so the app turns, frames and paints both alike. The
//! tool's ground lies at the larger `z` (far left at the first turn), the
//! library's at the smaller `z` (near right), and the bridges run along
//! `z` between them.
//!
//! The commands stand side by side along `x`, the commands that lead to
//! one library file next to each other, so that the file's block lies
//! right across from them and no two bridges cross. Each command's block
//! stands on its own slab, which is not drawn (as on a feature ground).
//!
//! This file places the boxes. It draws nothing.

use std::collections::BTreeMap;

use crate::commands::{Command, Commands};
use crate::layout_parts::{
    lines_of, BlockRole, BlockSize, Box3, DoesNotFit, GroundSide, NoFitReason, PartsBlock,
    PartsBridge, PartsGround, PartsScene, PartsSlab, SlabRef, BLOCK_DEPTH, BLOCK_WIDTH,
    BRIDGE_HEIGHT, BRIDGE_WIDTH, GROUND_MARGIN, SLAB_HEIGHT,
};
use crate::view::GraphIndex;

/// The most commands in the picture. More are counted in the tool
/// ground's `left_out_functions`.
pub const MAX_COMMANDS: usize = 20;
/// The fewest commands that make a project a command-line tool for this
/// picture.
pub const LEAST_COMMANDS: usize = 2;
/// Between two command blocks side by side, and between two library
/// blocks.
pub const COMMAND_GAP: f32 = 18.0;
/// The gap between the two grounds, which the bridges cross.
pub const COMMAND_BRIDGE_GAP: f32 = 120.0;
/// How far along `z` a library file's block reaches.
pub const LIBRARY_DEPTH: f32 = 56.0;

/// Lays out the commands of a command-line tool (`find_commands` with the
/// same index). The same input gives the same scene every time.
///
/// The tool's ground comes first, then the library's. A command whose
/// code leads to no library file has a block and no bridge. A library
/// function that many commands reach (`Commands::shared`) has the block
/// of its file in the picture even when no command leads there first.
pub fn build_commands_scene(
    index: &GraphIndex,
    commands: &Commands,
) -> Result<PartsScene, DoesNotFit> {
    if commands.commands.len() < LEAST_COMMANDS {
        return Err(DoesNotFit {
            reason: NoFitReason::NoCommands,
            message: "The scan found fewer than two commands in this project.".to_string(),
        });
    }
    let drawn = command_order(commands);
    let left_out = commands.commands.len() - drawn.len();
    let tool_part = commands.commands[drawn[0]].handler.part;

    // The library files, in the order of their first command along `x`;
    // the shared function's file last when no command leads to it first.
    let mut files: Vec<usize> = Vec::new();
    for &number in &drawn {
        if let Some(file) = commands.commands[number].first_library_file {
            if !files.contains(&file) {
                files.push(file);
            }
        }
    }
    let shared_file = commands
        .shared
        .as_ref()
        .and_then(|shared| index.file_of(shared.function));
    if let Some(file) = shared_file {
        if !files.contains(&file) {
            files.push(file);
        }
    }
    let library_part = files
        .first()
        .and_then(|&file| index.part_number_of(file))
        .unwrap_or(tool_part);

    // Along `x`: command `k` at `k * STEP`.
    const STEP: f32 = BLOCK_WIDTH + COMMAND_GAP;
    let command_x = |k: usize| k as f32 * STEP;
    let lane_x = |k: usize| command_x(k) + (BLOCK_WIDTH - BRIDGE_WIDTH) / 2.0;

    // The library's ground, near the camera: one row of file blocks, each
    // as wide as the commands that lead to it.
    let library_depth = LIBRARY_DEPTH + 2.0 * GROUND_MARGIN;
    let block_z = GROUND_MARGIN;
    let mut next_x = command_x(drawn.len());
    let mut library_slabs = Vec::with_capacity(files.len());
    for &file in &files {
        let leading: Vec<usize> = (0..drawn.len())
            .filter(|&k| commands.commands[drawn[k]].first_library_file == Some(file))
            .collect();
        let (x, width) = match (leading.first(), leading.last()) {
            (Some(&first), Some(&last)) => {
                (command_x(first), command_x(last) + BLOCK_WIDTH - command_x(first))
            }
            // Only the shared function's file: after the others.
            _ => {
                let x = next_x;
                next_x += STEP;
                (x, BLOCK_WIDTH)
            }
        };
        let lines = lines_of(index, file);
        let size = BlockSize::of_lines(lines);
        let area = Box3 {
            x,
            y: 0.0,
            z: block_z,
            width,
            height: size.height(),
            depth: LIBRARY_DEPTH,
        };
        library_slabs.push(PartsSlab {
            file,
            row: 0,
            blocks: vec![PartsBlock {
                node: file,
                role: BlockRole::Used,
                lines,
                size,
                starts: false,
                requests: leading.len(),
                marks: Vec::new(),
                area,
            }],
            left_out_functions: 0,
            drawn: false,
            area: Box3 { height: 0.0, ..area },
        });
    }

    // The tool's ground, across the gap: one block per command.
    let near = library_depth + COMMAND_BRIDGE_GAP;
    let mut tool_slabs = Vec::with_capacity(drawn.len());
    for (k, &number) in drawn.iter().enumerate() {
        let command = &commands.commands[number];
        let node = command.handler.function.unwrap_or(command.handler.file);
        let lines = lines_of(index, node);
        let size = BlockSize::of_lines(lines);
        let area = Box3 {
            x: command_x(k),
            y: 0.0,
            z: near + GROUND_MARGIN,
            width: BLOCK_WIDTH,
            height: size.height(),
            depth: BLOCK_DEPTH,
        };
        tool_slabs.push(PartsSlab {
            file: command.handler.file,
            row: 0,
            blocks: vec![PartsBlock {
                node,
                role: BlockRole::Sends,
                lines,
                size,
                starts: false,
                requests: usize::from(command.first_library_file.is_some()),
                marks: Vec::new(),
                area,
            }],
            left_out_functions: 0,
            drawn: false,
            area: Box3 { height: 0.0, ..area },
        });
    }

    let right = command_x(drawn.len()).max(next_x) - COMMAND_GAP;
    let ground = |part: usize, side, slabs, z: f32, depth: f32, left_out| PartsGround {
        part,
        kind: index.parts()[part].kind,
        name: index.parts()[part].name.clone(),
        side,
        slabs,
        quiet_files: 0,
        left_out_functions: left_out,
        feature: None,
        area: Box3 {
            x: -GROUND_MARGIN,
            y: -crate::layout_parts::GROUND_THICKNESS,
            z,
            width: right + 2.0 * GROUND_MARGIN,
            height: crate::layout_parts::GROUND_THICKNESS,
            depth,
        },
    };
    let tool_depth = BLOCK_DEPTH + 2.0 * GROUND_MARGIN;
    let grounds = vec![
        ground(
            tool_part,
            GroundSide::Sends,
            tool_slabs,
            near,
            tool_depth,
            left_out,
        ),
        ground(
            library_part,
            GroundSide::Answers,
            library_slabs,
            0.0,
            library_depth,
            0,
        ),
    ];

    // One bridge per command that leads to a library file, from the file's
    // block to the command's block.
    let mut bridges = Vec::new();
    for (k, &number) in drawn.iter().enumerate() {
        let command = &commands.commands[number];
        let Some(file) = command.first_library_file else {
            continue;
        };
        let slab = files
            .iter()
            .position(|&f| f == file)
            .expect("each first library file has a block");
        bridges.push(bridge(command, k, slab, lane_x(k), near));
    }

    let mut scene = PartsScene {
        grounds,
        bridges,
        left_out_bridges: 0,
        other_requests: 0,
        left_out_features: 0,
    };
    scene.shift(GROUND_MARGIN, 0.0);
    Ok(scene)
}

/// The commands drawn, by their place in `commands.commands`, in their
/// order along `x`: the commands that lead to one library file together,
/// those files in the order of their first command by name, and the
/// commands that lead to no library file last. At most `MAX_COMMANDS`,
/// the first ones by name.
fn command_order(commands: &Commands) -> Vec<usize> {
    let kept: Vec<usize> = (0..commands.commands.len().min(MAX_COMMANDS)).collect();
    let mut first_of_file: BTreeMap<usize, usize> = BTreeMap::new();
    for &number in &kept {
        if let Some(file) = commands.commands[number].first_library_file {
            first_of_file.entry(file).or_insert(number);
        }
    }
    let mut order = kept;
    order.sort_by_key(|&number| {
        let group = commands.commands[number]
            .first_library_file
            .map_or(usize::MAX, |file| first_of_file[&file]);
        (group, number)
    });
    order
}

/// The bridge of `command`, the `k`th along `x`, to the block of library
/// slab `slab`, in the lane at `x`. It runs from the library block's far
/// face to the command block's near face.
fn bridge(command: &Command, k: usize, slab: usize, x: f32, near: f32) -> PartsBridge {
    let start_z = GROUND_MARGIN + LIBRARY_DEPTH;
    let to = command
        .chain
        .last()
        .cloned()
        .unwrap_or_else(|| command.handler.clone());
    PartsBridge {
        method: None,
        path: command.name.clone(),
        from: command.handler.clone(),
        to,
        from_slab: SlabRef { ground: 0, slab: k },
        from_block: Some(crate::layout_parts::BlockRef {
            ground: 0,
            slab: k,
            block: 0,
        }),
        to_block: crate::layout_parts::BlockRef {
            ground: 1,
            slab,
            block: 0,
        },
        area: Box3 {
            x,
            y: SLAB_HEIGHT,
            z: start_z,
            width: BRIDGE_WIDTH,
            height: BRIDGE_HEIGHT,
            depth: near + GROUND_MARGIN - start_z,
        },
    }
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use super::*;
    use crate::commands::find_commands;
    use crate::commands::tests::{commands_of, tool};
    use crate::layout_parts::tests::{assert_no_box_overlaps, assert_paints_back_to_front};
    use crate::layout_parts::{BlockRef, PartsItem};
    use crate::layout_stack::StackProjection;
    use crate::store::Store;
    use crate::{scan, ScanOptions};

    /// The commands of the project in `root`, scanned.
    fn scanned(root: &Path, label: &str) -> (GraphIndex, Commands) {
        let db = std::env::temp_dir().join(format!(
            "und-layout-commands-{label}-{}.db",
            std::process::id()
        ));
        scan(&ScanOptions {
            root: root.to_path_buf(),
            db_path: Some(db.clone()),
            force: true,
        })
        .unwrap();
        let store = Store::open(&db).unwrap();
        let index = GraphIndex::new(store.load_graph().unwrap());
        let found = find_commands(&index, &store).unwrap();
        drop(store);
        for suffix in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(format!("{}{suffix}", db.display()));
        }
        (index, found)
    }

    fn fixture(name: &str) -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures")
            .join(name)
    }

    /// und's own tool, its library, and the samples.
    fn samples() -> Vec<(&'static str, GraphIndex, Commands)> {
        let (rust_index, rust) = scanned(&fixture("cli-rust"), "rust");
        let (python_index, python) = scanned(&fixture("cli-python"), "python");
        let crates = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..");
        let (und_index, und) = scanned(&crates, "und");
        let (both_index, both) = commands_of(&tool(&[
            ("scan", "scan", true),
            ("pack", "pack", true),
            ("tour", "tour", true),
            ("diff", "impact", true),
        ]));
        vec![
            ("cli-rust", rust_index, rust),
            ("cli-python", python_index, python),
            ("und", und_index, und),
            ("both facts", both_index, both),
        ]
    }

    /// Everything the picture promises.
    fn assert_tidy(index: &GraphIndex, commands: &Commands, scene: &PartsScene, label: &str) {
        assert_no_box_overlaps(scene);
        assert_eq!(scene.grounds.len(), 2, "{label}");
        let (tool, library) = (&scene.grounds[0], &scene.grounds[1]);
        assert_eq!(tool.side, GroundSide::Sends);
        assert_eq!(library.side, GroundSide::Answers);
        let drawn = commands.commands.len().min(MAX_COMMANDS);
        assert_eq!(tool.slabs.len(), drawn, "{label}: one block per command");
        assert_eq!(
            tool.left_out_functions,
            commands.commands.len() - drawn,
            "{label}"
        );
        // Every block stands inside its ground, the margin all around.
        for ground in &scene.grounds {
            let g = ground.area;
            for slab in &ground.slabs {
                assert!(!slab.drawn && slab.blocks.len() == 1, "{label}");
                let b = slab.blocks[0].area;
                assert!(
                    b.x >= g.x + GROUND_MARGIN - 0.01
                        && b.x + b.width <= g.x + g.width - GROUND_MARGIN + 0.01
                        && b.z >= g.z + GROUND_MARGIN - 0.01
                        && b.z + b.depth <= g.z + g.depth - GROUND_MARGIN + 0.01,
                    "{label}: a block off its ground"
                );
            }
        }
        // The command blocks stand in one line along `x`, with equal gaps.
        let blocks: Vec<Box3> = tool.slabs.iter().map(|s| s.blocks[0].area).collect();
        for pair in blocks.windows(2) {
            assert!(
                (pair[1].x - pair[0].x - (BLOCK_WIDTH + COMMAND_GAP)).abs() < 0.01
                    && pair[1].z == pair[0].z,
                "{label}"
            );
        }
        // One bridge per command that leads to a library file, straight
        // across from its block to that file's block, which lies across
        // from it.
        let leading = tool
            .slabs
            .iter()
            .filter(|slab| slab.blocks[0].requests == 1)
            .count();
        assert_eq!(scene.bridges.len(), leading, "{label}");
        for bridge in &scene.bridges {
            let from = scene.block(bridge.from_block.unwrap()).area;
            let to = scene.block(bridge.to_block).area;
            let b = bridge.area;
            assert!(b.x >= from.x && b.x + b.width <= from.x + from.width, "{label}");
            assert!(b.x >= to.x && b.x + b.width <= to.x + to.width, "{label}");
            assert!((b.z - (to.z + to.depth)).abs() < 0.01, "{label}");
            assert!((b.z + b.depth - from.z).abs() < 0.01, "{label}");
            let command = commands
                .commands
                .iter()
                .find(|c| c.name == bridge.path)
                .unwrap();
            assert_eq!(
                Some(scene.slab(SlabRef {
                    ground: 1,
                    slab: bridge.to_block.slab
                })
                .file),
                command.first_library_file,
                "{label}: {}",
                command.name
            );
        }
        // The shared function's file has its block.
        if let Some(shared) = &commands.shared {
            let file = index.file_of(shared.function).unwrap();
            assert!(library.slabs.iter().any(|slab| slab.file == file), "{label}");
        }
        for (turn, tilt) in [(45.0, 35.264), (35.0, 35.264), (55.0, 35.264), (-30.0, 27.0)] {
            let projection = StackProjection::new(turn, tilt);
            assert_paints_back_to_front(scene, &projection, &format!("{label}, turn {turn}"));
        }
        let bounds = scene.bounds();
        assert_eq!((bounds.x, bounds.z), (0.0, 0.0), "{label}");
    }

    #[test]
    fn every_sample_is_tidy_and_the_same_twice() {
        for (label, index, commands) in samples() {
            let scene = build_commands_scene(&index, &commands)
                .unwrap_or_else(|e| panic!("{label}: {}", e.message));
            assert_eq!(build_commands_scene(&index, &commands).unwrap(), scene);
            assert_tidy(&index, &commands, &scene, label);
        }
    }

    #[test]
    fn und_has_one_block_per_command_and_its_library_files() {
        let crates = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..");
        let (index, commands) = scanned(&crates, "und-files");
        let scene = build_commands_scene(&index, &commands).unwrap();
        assert_eq!(scene.grounds[0].slabs.len(), 20);
        let files: Vec<&str> = scene.grounds[1]
            .slabs
            .iter()
            .map(|slab| index.nodes()[slab.file].id.as_str())
            .collect();
        // In the order of their first command by name.
        assert_eq!(
            files,
            [
                "core/src/project_file.rs",
                "core/src/impact.rs",
                "core/src/store.rs",
                "core/src/scan.rs",
                "core/src/pins.rs",
                "core/src/trail.rs",
            ]
        );
        // `mcp` leads to no library file: the last block, with no bridge.
        let last = scene.grounds[0].slabs.len() - 1;
        let block = BlockRef {
            ground: 0,
            slab: last,
            block: 0,
        };
        assert!(scene.bridges.iter().all(|b| b.from_block != Some(block)));
        assert_eq!(scene.bridges.len(), 19);
        let _ = PartsItem::Block(block);
    }

    #[test]
    fn one_command_is_not_a_tool() {
        let (index, mut commands) = commands_of(&tool(&[("scan", "scan", true), ("pack", "pack", true)]));
        commands.commands.truncate(1);
        let no = build_commands_scene(&index, &commands).unwrap_err();
        assert_eq!(no.reason, NoFitReason::NoCommands);
    }
}
