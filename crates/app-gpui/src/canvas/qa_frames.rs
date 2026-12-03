//! Draws the screens of the picture for a set of projects, for a QA pass
//! before a release (#374, #461): for each project the whole picture
//! (settled and arriving), a walk's first, middle and last stop, and the
//! code of its biggest block, at 1100x720, 1424x838 and 1920x1080, with
//! and without "Motion: Less", as SVG. It also prints how long a scan,
//! the picture and one frame take.
//!
//! The fixtures and und itself are drawn by default; name other project
//! folders (cloned by you, anywhere) to draw them too:
//!
//! ```text
//! UND_QA_OUT=/tmp/und-qa \
//! UND_QA_PROJECTS=outline=/path/to/outline,gh=/path/to/cli \
//!   cargo test -p und-app-gpui qa_writes_every_picture -- --ignored --nocapture
//! ```
//!
//! Nothing is written without `UND_QA_OUT`. Each project gets a folder of
//! SVG files there, and its scan's `graph.db`; turn the SVGs into PNGs with
//! any browser.

use std::path::{Path, PathBuf};
use std::time::Instant;

use und_core::store::Store;
use und_core::view::GraphIndex;
use und_core::{scan, ScanOptions};

use crate::canvas::parts::{ModeNow, PartsPicture, PartsState, WayAt};
use crate::canvas::parts_frame::{build_frame, Frame, FrameInput, PartsColors, FIRST_CAMERA};
use crate::canvas::parts_svg::{fonts_folder, to_svg, FontMeasure};
use crate::canvas::parts_tray::BlockCode;
use crate::theme::ThemeTokens;

const SIZES: [(f32, f32); 3] = [(1100.0, 720.0), (1424.0, 838.0), (1920.0, 1080.0)];

fn frame_of(
    picture: &PartsPicture,
    mode: &ModeNow,
    room: (f32, f32),
    t: f32,
    rm: bool,
    measure: &FontMeasure,
) -> Frame {
    let colors = PartsColors::of(&ThemeTokens::static_noir());
    let (scene, words) = mode.scene(picture);
    build_frame(
        &FrameInput {
            scene,
            words,
            camera: FIRST_CAMERA,
            colors: &colors,
            size: room,
            t,
            reduce_motion: rm,
            pointer: None,
            press: None,
            follow: [None; 3],
            mode: mode.with(picture, room.0, rm),
        },
        measure,
    )
}

/// The block with the most lines, and its code.
fn biggest_block(picture: &PartsPicture, index: &GraphIndex, root: &Path) -> Option<BlockCode> {
    let mut best: Option<(u32, BlockCode)> = None;
    for (g, ground) in picture.scene.grounds.iter().enumerate() {
        for (s, slab) in ground.slabs.iter().enumerate() {
            for (b, block) in slab.blocks.iter().enumerate() {
                let node = &index.nodes()[block.node];
                let (Some(path), Some(start), Some(end)) =
                    (node.path.clone(), node.start_line, node.end_line)
                else {
                    continue;
                };
                let lines = end.saturating_sub(start);
                if best.as_ref().is_some_and(|(n, _)| *n >= lines) {
                    continue;
                }
                let Ok(text) = std::fs::read_to_string(root.join(&path)) else {
                    continue;
                };
                let at = und_core::layout_parts::BlockRef {
                    ground: g,
                    slab: s,
                    block: b,
                };
                best = Some((
                    lines,
                    BlockCode::of(at, &path, &text, Some(start), Some(end)),
                ));
            }
        }
    }
    best.map(|(_, code)| code)
}

#[test]
#[ignore]
fn qa_writes_every_picture() {
    let Ok(out) = std::env::var("UND_QA_OUT") else {
        eprintln!("UND_QA_OUT is not set: nothing to write");
        return;
    };
    let out = PathBuf::from(out);
    // The fixtures and und itself, then the folders named.
    let repo = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut projects: Vec<(String, PathBuf)> = vec![("und".to_string(), repo.join("crates"))];
    let mut fixtures: Vec<PathBuf> = std::fs::read_dir(repo.join("fixtures"))
        .map(|dir| {
            dir.filter_map(Result::ok)
                .map(|entry| entry.path())
                .filter(|path| path.is_dir())
                .collect()
        })
        .unwrap_or_default();
    fixtures.sort();
    for path in fixtures {
        let name = path.file_name().unwrap().to_string_lossy().to_string();
        projects.push((name, path));
    }
    for item in std::env::var("UND_QA_PROJECTS")
        .unwrap_or_default()
        .split(',')
        .filter(|item| !item.is_empty())
    {
        let (name, root) = item
            .split_once('=')
            .expect("UND_QA_PROJECTS: name=path,...");
        projects.push((name.to_string(), PathBuf::from(root)));
    }
    let theme = ThemeTokens::static_noir();
    let colors = PartsColors::of(&theme);
    let fonts = fonts_folder();
    let measure = FontMeasure::new(&fonts);
    for (name, root) in &projects {
        let name = name.as_str();
        let root = root.clone();
        let dir = out.join(name);
        std::fs::create_dir_all(&dir).unwrap();
        let started = Instant::now();
        let report = scan(&ScanOptions {
            root: root.clone(),
            db_path: Some(dir.join("graph.db")),
            force: true,
        })
        .expect("the project scans");
        let scanned = started.elapsed().as_secs_f64();
        let store = Store::open(&report.db_path).unwrap();
        let index = GraphIndex::new(store.load_graph().unwrap());
        let started = Instant::now();
        let picture = PartsPicture::from_store(&index, &store, name, &root);
        let made = started.elapsed().as_secs_f64();
        let Some(picture) = picture else {
            eprintln!(
                "QA {name}: no picture (scan {scanned:.2} s, {} nodes)",
                index.nodes().len()
            );
            continue;
        };
        let blocks: usize = picture
            .scene
            .grounds
            .iter()
            .flat_map(|g| g.slabs.iter())
            .map(|s| s.blocks.len())
            .sum();
        let ways = picture.ways.iter().filter(|w| w.is_some()).count();
        let write = |file: &str, frame: &Frame, room: (f32, f32)| {
            let svg = to_svg(&frame.ops, room.0, room.1, colors.canvas, &fonts);
            std::fs::write(dir.join(format!("{file}.svg")), svg).unwrap();
        };
        let mut state = PartsState::new();
        state.open(&root, Some(picture.clone()));
        // How long a frame of the whole picture takes.
        let mode = state.mode_now();
        let rounds = 20;
        let started = Instant::now();
        for _ in 0..rounds {
            let _ = frame_of(&picture, &mode, (1424.0, 838.0), 30.0, false, &measure);
        }
        let each = started.elapsed().as_secs_f64() * 1000.0 / f64::from(rounds);
        eprintln!(
            "QA {name}: scan {scanned:.2} s, picture {made:.2} s, {} grounds, {blocks} blocks, \
             {} bridges, {ways} ways, commands {}, features {}, one frame {each:.2} ms",
            picture.scene.grounds.len(),
            picture.scene.bridges.len(),
            picture.commands.is_some(),
            picture.features.is_some(),
        );
        let first = picture.first_way();
        let block = biggest_block(&picture, &index, &root);
        for room in SIZES {
            let w = room.0 as u32;
            for rm in [false, true] {
                let less = if rm { "-less" } else { "" };
                let whole = state.mode_now();
                write(
                    &format!("whole-{w}{less}"),
                    &frame_of(&picture, &whole, room, 30.0, rm, &measure),
                    room,
                );
                if !rm {
                    write(
                        &format!("arriving-{w}"),
                        &frame_of(&picture, &whole, room, 1.2, rm, &measure),
                        room,
                    );
                }
                // A walk: its first, middle and last stop, settled.
                if let Some(bridge) = first {
                    let count = picture.ways[bridge].as_ref().unwrap().stops.len();
                    for stop in [0, count / 2, count - 1] {
                        let mut mode = state.mode_now();
                        mode.follow = Some((WayAt::Request(bridge), stop, 30.0, None));
                        mode.tray = (Some(30.0), None);
                        write(
                            &format!("walk-stop{}-{w}{less}", stop + 1),
                            &frame_of(&picture, &mode, room, 30.0, rm, &measure),
                            room,
                        );
                    }
                }
                // The code of the biggest block.
                if let Some(code) = &block {
                    let mut mode = state.mode_now();
                    mode.block_code = Some((std::rc::Rc::new(code.clone()), 0, 30.0, false));
                    write(
                        &format!("block-code-{w}{less}"),
                        &frame_of(&picture, &mode, room, 30.0, rm, &measure),
                        room,
                    );
                }
            }
        }
    }
}
