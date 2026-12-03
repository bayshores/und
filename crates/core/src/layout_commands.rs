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
//! The commands stand in two rows on the tool's ground. Along `x` they
//! come one after the other, half a step apart, by turns in the front row
//! (near the library) and the back row; so each back block stands across
//! from a gap of the front row, and its bridge runs through that gap. The commands that lead to one library file come
//! one after the other, so that the file's block lies right across from
//! all of their bridges, each bridge lands on its own place on it, and no
//! two bridges cross. Between two files the commands are a whole step
//! apart (one slot stays empty), to make room for the gap between the
//! files' blocks. Each
//! command's block stands on its own slab, which is not drawn (as on a
//! feature ground).
//!
//! This file places the boxes. It draws nothing.

use std::collections::BTreeMap;

use crate::commands::{Command, Commands};
use crate::layout_parts::{
    lines_of, BlockRef, BlockRole, BlockSize, Box3, DoesNotFit, GroundSide, NoFitReason,
    PartsBlock, PartsBridge, PartsGround, PartsScene, PartsSlab, SlabRef, BLOCK_DEPTH, BLOCK_WIDTH,
    BRIDGE_HEIGHT, BRIDGE_WIDTH, GROUND_MARGIN, GROUND_THICKNESS, SLAB_HEIGHT,
};
use crate::view::GraphIndex;

/// The most commands in the picture at once: a page. The commands of the
/// other pages are counted in the tool ground's `left_out_functions`.
pub const MAX_COMMANDS: usize = 20;
/// The fewest commands that make a project a command-line tool for this
/// picture.
pub const LEAST_COMMANDS: usize = 2;
/// Between two command blocks side by side, and between two library
/// blocks.
pub const COMMAND_GAP: f32 = 18.0;
/// Between the two rows of command blocks.
pub const ROW_GAP: f32 = 30.0;
/// The gap between the two grounds, which the bridges cross.
pub const COMMAND_BRIDGE_GAP: f32 = 120.0;
/// How far along `z` a library file's block reaches.
pub const LIBRARY_DEPTH: f32 = 56.0;
/// One step along `x`: a block and a gap. Two commands one after the
/// other stand half a step apart, in the two rows.
pub const STEP: f32 = BLOCK_WIDTH + COMMAND_GAP;

/// Lays out the first page of the commands of a command-line tool
/// (`find_commands` with the same index): `build_commands_page` with page
/// 0.
pub fn build_commands_scene(
    index: &GraphIndex,
    commands: &Commands,
) -> Result<PartsScene, DoesNotFit> {
    build_commands_page(index, commands, 0)
}

/// The number of pages of `MAX_COMMANDS` commands.
pub fn pages(commands: &Commands) -> usize {
    commands.commands.len().div_ceil(MAX_COMMANDS).max(1)
}

/// Lays out page `page` of the commands of a command-line tool: the
/// commands `page * MAX_COMMANDS` and on, by name, at most `MAX_COMMANDS`.
/// The same input gives the same scene every time.
///
/// The tool's ground comes first, then the library's when any command
/// leads to a library file or `Commands::shared` names one. Slab `k` of
/// the tool's ground is command `drawn_commands(commands, page)[k]`. A
/// command whose code leads to no library file has a block and no bridge.
/// A library function that many commands reach (`Commands::shared`) has
/// the block of its file in the picture even when no command leads there
/// first.
pub fn build_commands_page(
    index: &GraphIndex,
    commands: &Commands,
    page: usize,
) -> Result<PartsScene, DoesNotFit> {
    if commands.commands.len() < LEAST_COMMANDS {
        return Err(DoesNotFit {
            reason: NoFitReason::NoCommands,
            message: "The scan found fewer than two commands in this project.".to_string(),
        });
    }
    let drawn = drawn_commands(commands, page);
    if drawn.is_empty() {
        return Err(DoesNotFit {
            reason: NoFitReason::NoCommands,
            message: format!("The commands have no page {page}."),
        });
    }
    let left_out = commands.commands.len() - drawn.len();
    let tool_part = commands.commands[drawn[0]].handler.part;
    let file_of = |k: usize| commands.commands[drawn[k]].first_library_file;

    // Along `x`: the commands stand in slots half a step apart, slot `j`
    // in the front row when `j` is even, else in the back row. Where the
    // library file changes, one slot stays empty, for the gap between the
    // files' blocks.
    let mut slots: Vec<usize> = Vec::with_capacity(drawn.len());
    for k in 0..drawn.len() {
        let slot = match k {
            0 => 0,
            _ if file_of(k) == file_of(k - 1) => slots[k - 1] + 1,
            _ => slots[k - 1] + 2,
        };
        slots.push(slot);
    }
    let xs: Vec<f32> = slots.iter().map(|&j| j as f32 * STEP / 2.0).collect();
    let lane_x = |k: usize| xs[k] + (BLOCK_WIDTH - BRIDGE_WIDTH) / 2.0;

    // The library files, in the order of their commands along `x`; the
    // shared function's file last when no command leads to it.
    let mut files: Vec<usize> = Vec::new();
    for k in 0..drawn.len() {
        if let Some(file) = file_of(k) {
            if !files.contains(&file) {
                files.push(file);
            }
        }
    }
    let shared_file = commands
        .shared
        .as_ref()
        .and_then(|shared| index.file_of(shared.function));
    let mut right = xs[drawn.len() - 1] + BLOCK_WIDTH;
    let library_part = files
        .first()
        .or(shared_file.as_ref())
        .and_then(|&file| index.part_number_of(file))
        .unwrap_or(tool_part);

    // The library's ground, near the camera: one row of file blocks, each
    // reaching across the bridges of its commands.
    let library_depth = LIBRARY_DEPTH + 2.0 * GROUND_MARGIN;
    let mut library_slabs = Vec::with_capacity(files.len() + 1);
    let mut library_block = |file: usize, x: f32, width: f32, requests: usize| {
        let lines = lines_of(index, file);
        let size = BlockSize::of_lines(lines);
        let area = Box3 {
            x,
            y: 0.0,
            z: GROUND_MARGIN,
            width,
            height: size.height(),
            depth: LIBRARY_DEPTH,
        };
        library_slabs.push(PartsSlab {
            file,
            row: 0,
            side: GroundSide::Answers,
            blocks: vec![PartsBlock {
                node: file,
                role: BlockRole::Used,
                lines,
                size,
                starts: false,
                requests,
                marks: Vec::new(),
                area,
            }],
            left_out_functions: 0,
            drawn: false,
            area: Box3 {
                height: 0.0,
                ..area
            },
        });
    };
    for &file in &files {
        let leading: Vec<usize> = (0..drawn.len())
            .filter(|&k| file_of(k) == Some(file))
            .collect();
        let (first, last) = (leading[0], leading[leading.len() - 1]);
        library_block(
            file,
            xs[first],
            xs[last] + BLOCK_WIDTH - xs[first],
            leading.len(),
        );
    }
    if let Some(file) = shared_file.filter(|file| !files.contains(file)) {
        let x = right + COMMAND_GAP;
        library_block(file, x, BLOCK_WIDTH, 0);
        files.push(file);
        right = x + BLOCK_WIDTH;
    }

    let has_library = !library_slabs.is_empty();

    // The tool's ground, across the gap (or at z = 0 when there is no
    // library ground): one block per command, by turns in the front row
    // and the back row.
    let near = if has_library {
        library_depth + COMMAND_BRIDGE_GAP
    } else {
        0.0
    };
    let row_z = |k: usize| near + GROUND_MARGIN + (slots[k] % 2) as f32 * (BLOCK_DEPTH + ROW_GAP);
    let mut tool_slabs = Vec::with_capacity(drawn.len());
    for (k, &number) in drawn.iter().enumerate() {
        let command = &commands.commands[number];
        let node = command.handler.function.unwrap_or(command.handler.file);
        let lines = lines_of(index, node);
        let size = BlockSize::of_lines(lines);
        let area = Box3 {
            x: xs[k],
            y: 0.0,
            z: row_z(k),
            width: BLOCK_WIDTH,
            height: size.height(),
            depth: BLOCK_DEPTH,
        };
        tool_slabs.push(PartsSlab {
            file: command.handler.file,
            row: slots[k] % 2,
            side: GroundSide::Sends,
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
            area: Box3 {
                height: 0.0,
                ..area
            },
        });
    }

    let rows = drawn.len().min(2) as f32;
    let tool_depth = rows * BLOCK_DEPTH + (rows - 1.0) * ROW_GAP + 2.0 * GROUND_MARGIN;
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
            y: -GROUND_THICKNESS,
            z,
            width: right + 2.0 * GROUND_MARGIN,
            height: GROUND_THICKNESS,
            depth,
        },
    };
    let mut grounds = vec![ground(
        tool_part,
        GroundSide::Sends,
        tool_slabs,
        near,
        tool_depth,
        left_out,
    )];
    if has_library {
        grounds.push(ground(
            library_part,
            GroundSide::Answers,
            library_slabs,
            0.0,
            library_depth,
            0,
        ));
    }

    // One bridge per command that leads to a library file, from the file's
    // block to the command's block, in the command's own lane.
    let mut bridges = Vec::new();
    for k in 0..drawn.len() {
        let command = &commands.commands[drawn[k]];
        let Some(file) = command.first_library_file else {
            continue;
        };
        let slab = files
            .iter()
            .position(|&f| f == file)
            .expect("each first library file has a block");
        bridges.push(bridge(command, k, slab, lane_x(k), row_z(k)));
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
/// order along `x` (slab `k` of the tool's ground is the `k`th): the
/// commands that lead to one library file together, those files in the
/// order of their first command by name, and the commands that lead to no
/// library file last. The commands of page `page`: at most `MAX_COMMANDS`,
/// from command `page * MAX_COMMANDS` on, by name.
pub fn drawn_commands(commands: &Commands, page: usize) -> Vec<usize> {
    let first = (page * MAX_COMMANDS).min(commands.commands.len());
    let kept: Vec<usize> = (first..commands.commands.len().min(first + MAX_COMMANDS)).collect();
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
/// face to the command block's near face at `block_z`.
fn bridge(command: &Command, k: usize, slab: usize, x: f32, block_z: f32) -> PartsBridge {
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
        from_block: Some(BlockRef {
            ground: 0,
            slab: k,
            block: 0,
        }),
        to_block: BlockRef {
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
            depth: block_z - start_z,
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
    use crate::layout_parts::PartsItem;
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

    fn slab_number(ground: &PartsGround, slab: &PartsSlab) -> usize {
        ground
            .slabs
            .iter()
            .position(|other| std::ptr::eq(other, slab))
            .unwrap()
    }

    /// Everything the picture promises.
    fn assert_tidy(index: &GraphIndex, commands: &Commands, scene: &PartsScene, label: &str) {
        assert_no_box_overlaps(scene);
        let drawn_indices = drawn_commands(commands, 0);
        let has_library = drawn_indices
            .iter()
            .any(|&n| commands.commands[n].first_library_file.is_some())
            || commands.shared.is_some();
        assert_eq!(
            scene.grounds.len(),
            if has_library { 2 } else { 1 },
            "{label}"
        );
        let tool = &scene.grounds[0];
        assert_eq!(tool.side, GroundSide::Sends);
        if let Some(library) = scene.grounds.get(1) {
            assert_eq!(library.side, GroundSide::Answers);
        }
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
        // The command blocks stand in slots half a step apart along `x`, by
        // turns in the front row and the back row; one slot stays empty
        // where the library file changes.
        let blocks: Vec<Box3> = tool.slabs.iter().map(|s| s.blocks[0].area).collect();
        let files: Vec<Option<usize>> = tool
            .slabs
            .iter()
            .map(|slab| {
                scene
                    .bridges
                    .iter()
                    .find(|b| b.from_slab.slab == slab_number(tool, slab))
                    .map(|b| {
                        scene
                            .slab(SlabRef {
                                ground: 1,
                                slab: b.to_block.slab,
                            })
                            .file
                    })
            })
            .collect();
        let front = blocks[0].z;
        for k in 1..blocks.len() {
            let slots = if files[k] == files[k - 1] { 1.0 } else { 2.0 };
            assert!(
                (blocks[k].x - blocks[k - 1].x - slots * STEP / 2.0).abs() < 0.01,
                "{label}"
            );
            let slot = (blocks[k].x - blocks[0].x) / (STEP / 2.0);
            let back = slot.round() as usize % 2 == 1;
            assert_eq!(blocks[k].z > front, back, "{label}");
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
            assert!(
                b.x >= from.x && b.x + b.width <= from.x + from.width,
                "{label}"
            );
            assert!(b.x >= to.x && b.x + b.width <= to.x + to.width, "{label}");
            assert!((b.z - (to.z + to.depth)).abs() < 0.01, "{label}");
            assert!((b.z + b.depth - from.z).abs() < 0.01, "{label}");
            let command = commands
                .commands
                .iter()
                .find(|c| c.name == bridge.path)
                .unwrap();
            assert_eq!(
                Some(
                    scene
                        .slab(SlabRef {
                            ground: 1,
                            slab: bridge.to_block.slab
                        })
                        .file
                ),
                command.first_library_file,
                "{label}: {}",
                command.name
            );
        }
        // The shared function's file has its block.
        if let Some(shared) = &commands.shared {
            let file = index.file_of(shared.function).unwrap();
            assert!(
                scene.grounds[1].slabs.iter().any(|slab| slab.file == file),
                "{label}"
            );
        }
        for (turn, tilt) in [
            (45.0, 35.264),
            (35.0, 35.264),
            (55.0, 35.264),
            (-30.0, 27.0),
        ] {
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
        assert_eq!(
            scene.grounds[0].slabs.len(),
            MAX_COMMANDS.min(commands.commands.len())
        );
        let drawn = drawn_commands(&commands, 0);
        // The library files in the order of their first command by name,
        // each once.
        let files: Vec<usize> = scene.grounds[1]
            .slabs
            .iter()
            .map(|slab| slab.file)
            .collect();
        let mut firsts: Vec<(usize, usize)> = files
            .iter()
            .filter_map(|&file| {
                let first = drawn
                    .iter()
                    .copied()
                    .filter(|&n| commands.commands[n].first_library_file == Some(file))
                    .min()?;
                Some((first, file))
            })
            .collect();
        let in_order = firsts.clone();
        firsts.sort_unstable();
        assert_eq!(firsts, in_order);
        // `mcp` leads to no library file: the last block, with no bridge.
        let last = scene.grounds[0].slabs.len() - 1;
        assert_eq!(commands.commands[drawn[last]].name, "mcp");
        let block = BlockRef {
            ground: 0,
            slab: last,
            block: 0,
        };
        assert!(scene.bridges.iter().all(|b| b.from_block != Some(block)));
        let leading = drawn
            .iter()
            .filter(|&&n| commands.commands[n].first_library_file.is_some())
            .count();
        assert_eq!(scene.bridges.len(), leading);
        let _ = PartsItem::Block(block);
    }

    #[test]
    fn one_command_is_not_a_tool() {
        let (index, mut commands) =
            commands_of(&tool(&[("scan", "scan", true), ("pack", "pack", true)]));
        commands.commands.truncate(1);
        let no = build_commands_scene(&index, &commands).unwrap_err();
        assert_eq!(no.reason, NoFitReason::NoCommands);
    }

    #[test]
    fn a_tool_with_no_library_draws_no_empty_library_ground() {
        let main = "import click\n\n@click.group()\ndef cli():\n    pass\n\n\
                    @cli.command(\"alpha\")\ndef alpha():\n    return 1\n\n\
                    @cli.command(\"beta\")\ndef beta():\n    return 2\n"
            .to_string();
        let (index, commands) = commands_of(&[("tool/main.py", main)]);
        let scene = build_commands_scene(&index, &commands).unwrap();
        assert_eq!(scene.grounds.len(), 1);
        assert_eq!(scene.grounds[0].side, GroundSide::Sends);
        assert!(scene.bridges.is_empty());
        assert_tidy(&index, &commands, &scene, "no-library");
    }
}
