//! Draws the screens of the picture for a set of projects, for a QA pass
//! before a release (#374, #461): for each project the whole picture
//! (settled and arriving), a walk's first, middle and last stop, and the
//! code of its biggest block, at 1100x720, 1424x838 and 1920x1080, with
//! and without "Motion: Less", in BOTH Dark (`StaticNoir`) and Light
//! (`CoastalLinen`) themes, as SVG and (when `rsvg-convert` is installed)
//! crisp rasterized PNGs. It also emits standalone Liquid Glass specimen
//! sheets and prints how long a scan, the picture and one frame take.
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
//! SVG + PNG files there, and its scan's `graph.db`.

use std::path::{Path, PathBuf};
use std::time::Instant;

use und_core::store::Store;
use und_core::view::GraphIndex;
use und_core::{scan, ScanOptions};

use crate::canvas::parts::{ModeNow, PartsPicture, PartsState, WayAt};
use crate::canvas::parts_frame::{build_frame, Frame, FrameInput, PartsColors, FIRST_CAMERA};
use crate::canvas::parts_svg::{
    find_rsvg_convert, fonts_folder, render_glass_specimen, to_svg, write_svg_and_png, FontMeasure,
};
use crate::canvas::parts_tray::BlockCode;
use crate::theme::ThemeTokens;

const SIZES: [(f32, f32); 3] = [(1100.0, 720.0), (1424.0, 838.0), (1920.0, 1080.0)];

fn qa_themes() -> [(&'static str, ThemeTokens); 2] {
    [
        ("dark", ThemeTokens::static_noir()),
        ("light", ThemeTokens::coastal_linen()),
    ]
}

fn frame_of(
    picture: &PartsPicture,
    mode: &ModeNow,
    theme: &ThemeTokens,
    room: (f32, f32),
    t: f32,
    rm: bool,
    measure: &FontMeasure,
) -> Frame {
    let colors = PartsColors::of(theme);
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

/// Writes standalone Dark (`StaticNoir`) and Light (`CoastalLinen`) Liquid
/// Glass specimen SVGs (and PNGs when `rsvg-convert` is available) into `dir`.
fn write_glass_specimens_into(dir: &Path, fonts: &Path, measure: &FontMeasure) -> usize {
    let mut png_count = 0usize;
    for (tag, theme) in qa_themes() {
        let svg = render_glass_specimen(&theme, fonts, measure);
        let (_, png) = write_svg_and_png(dir, &format!("glass-specimen-{tag}"), &svg);
        if png.is_some() {
            png_count += 1;
        }
    }
    png_count
}

#[test]
#[ignore]
fn qa_writes_glass_specimens() {
    let Ok(out) = std::env::var("UND_QA_OUT") else {
        eprintln!("UND_QA_OUT is not set: nothing to write");
        return;
    };
    let out = PathBuf::from(out);
    let fonts = fonts_folder();
    let measure = FontMeasure::new(&fonts);
    let pngs = write_glass_specimens_into(&out, &fonts, &measure);
    eprintln!(
        "QA glass specimens written to {} ({pngs} PNGs via rsvg-convert: {:?})",
        out.display(),
        find_rsvg_convert()
    );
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
    let fonts = fonts_folder();
    let measure = FontMeasure::new(&fonts);
    let themes = qa_themes();
    let rsvg = find_rsvg_convert();
    eprintln!("QA rsvg-convert: {:?}", rsvg);

    write_glass_specimens_into(&out, &fonts, &measure);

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
        let mut state = PartsState::new();
        state.open(&root, Some(picture.clone()));
        // How long a frame of the whole picture takes (Dark baseline).
        let mode = state.mode_now();
        let rounds = 20;
        let started = Instant::now();
        for _ in 0..rounds {
            let _ = frame_of(
                &picture,
                &mode,
                &themes[0].1,
                (1424.0, 838.0),
                30.0,
                false,
                &measure,
            );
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

        for (theme_tag, theme) in &themes {
            let colors = PartsColors::of(theme);
            let write = |file: &str, frame: &Frame, room: (f32, f32)| {
                let svg = to_svg(&frame.ops, room.0, room.1, colors.canvas, &fonts);
                let _ = write_svg_and_png(&dir, &format!("{file}-{theme_tag}"), &svg);
            };
            for room in SIZES {
                let w = room.0 as u32;
                for rm in [false, true] {
                    let less = if rm { "-less" } else { "" };
                    let whole = state.mode_now();
                    write(
                        &format!("whole-{w}{less}"),
                        &frame_of(&picture, &whole, theme, room, 30.0, rm, &measure),
                        room,
                    );
                    if !rm {
                        write(
                            &format!("arriving-{w}"),
                            &frame_of(&picture, &whole, theme, room, 1.2, rm, &measure),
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
                                &frame_of(&picture, &mode, theme, room, 30.0, rm, &measure),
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
                            &frame_of(&picture, &mode, theme, room, 30.0, rm, &measure),
                            room,
                        );
                    }
                }
            }
        }
    }
}

/// Writes full-window SVG + PNG verification frames for saved-progress UI states
/// (issue #598) at 1100x720 and 1424x838 in Dark and Light themes into `UND_QA_OUT`.
#[test]
#[ignore]
fn qa_writes_saved_progress_pictures() {
    use crate::canvas::parts::sample;
    use crate::canvas::parts_features::{ExplainedMode, Progress};
    use crate::canvas::parts_frame::{PartsMode, RunRow, RunTarget};
    use crate::canvas::ways_in::{build_ways_in, Changed, Lit, Small, WayOne, WayTwo, WaysInput};
    use und_core::layout_parts::SlabRef;

    let Ok(out) = std::env::var("UND_QA_OUT") else {
        eprintln!("UND_QA_OUT is not set: nothing to write");
        return;
    };
    let out = PathBuf::from(out);
    std::fs::create_dir_all(&out).unwrap();

    let (_, picture) = sample::explained("qa-saved-progress", |_| {});
    let features = picture.features.as_ref().expect("explained sample");
    let fonts = fonts_folder();
    let measure = FontMeasure::new(&fonts);
    let warning = picture.words.warning.as_ref().map(|w| w.spot.block);
    let changed: Vec<Changed> = warning
        .map(|at| {
            Changed::Slab(SlabRef {
                ground: at.ground,
                slab: at.slab,
            })
        })
        .into_iter()
        .collect();
    let lit: Vec<Lit> = picture
        .words
        .start
        .iter()
        .map(|spot| Lit::Block(spot.block))
        .collect();

    for (theme_tag, theme) in qa_themes() {
        let colors = PartsColors::of(&theme);
        let write_frame =
            |name: &str, ops: &[crate::canvas::parts_frame::DrawOp], room: (f32, f32)| {
                let svg = to_svg(ops, room.0, room.1, colors.canvas, &fonts);
                let _ = write_svg_and_png(&out, &format!("{name}-{theme_tag}"), &svg);
            };

        for room in [(1100.0, 720.0), (1424.0, 838.0)] {
            let w = room.0 as u32;

            // 1. ways_in states: unexplained, saved, stopped early, out of date.
            for (label, way_one) in [
                (
                    "ways-in-unexplained",
                    WayOne::Unexplained { minutes: Some(5) },
                ),
                ("ways-in-saved", WayOne::Saved { features: 3 }),
                (
                    "ways-in-stopped-early",
                    WayOne::StoppedEarly {
                        done: 1,
                        missing: 2,
                        can_continue: true,
                    },
                ),
                ("ways-in-out-of-date", WayOne::OutOfDate { count: 2 }),
            ] {
                let input = WaysInput {
                    small: Some(Small {
                        picture: &picture,
                        changed: &changed,
                        lit: &lit,
                    }),
                    way_one,
                    changed: Some(WayTwo::Changed {
                        files: 1,
                        since_last_commit: true,
                    }),
                    colors: &colors,
                    mode: theme.mode,
                    size: room,
                    t: 6.0,
                    reduce_motion: true,
                    chosen: 0,
                    was: None,
                    press: None,
                    buttons: &[],
                    typed: "",
                    typing: false,
                    typing_hovered: false,
                    nothing_found: false,
                };
                let frame = build_ways_in(&input, &measure);
                write_frame(&format!("{label}-{w}"), &frame.ops, room);
            }

            // 2. Explain running (board B2) with quiet save-progress sub-line.
            let done = vec![features.said.explained.features[0].key.clone()];
            let reading_key = features.said.explained.features[1].key.as_str();
            let running = build_frame(
                &FrameInput {
                    scene: &features.scene,
                    words: &features.words,
                    camera: FIRST_CAMERA,
                    colors: &colors,
                    size: room,
                    t: 30.0,
                    reduce_motion: true,
                    pointer: None,
                    press: None,
                    follow: [None; 3],
                    mode: PartsMode {
                        explained: Some(ExplainedMode {
                            agent: "Claude Code",
                            words: Some(&features.said),
                            progress: Progress::Reading {
                                key: reading_key,
                                done: &done,
                            },
                        }),
                        run: Some(RunRow::Working {
                            agent: "Claude Code",
                            used: 1900,
                            estimate: 3000,
                            target: RunTarget::Project,
                        }),
                        ..PartsMode::default()
                    },
                },
                &measure,
            );
            write_frame(&format!("explain-running-{w}"), &running.ops, room);

            // 3. B3 right after explain finishes cleanly ("saved in this project").
            let just_saved = build_frame(
                &FrameInput {
                    scene: &features.scene,
                    words: &features.words,
                    camera: FIRST_CAMERA,
                    colors: &colors,
                    size: room,
                    t: 30.0,
                    reduce_motion: true,
                    pointer: None,
                    press: None,
                    follow: [None; 3],
                    mode: PartsMode {
                        explained: Some(ExplainedMode {
                            agent: "Claude Code",
                            words: Some(&features.said),
                            progress: Progress::Shown,
                        }),
                        walk: features
                            .lead()
                            .map(|lead| features.said.explained.features[lead].name.as_str()),
                        can_follow: true,
                        just_saved: true,
                        ..PartsMode::default()
                    },
                },
                &measure,
            );
            write_frame(&format!("b3-just-saved-{w}"), &just_saved.ops, room);

            // 4. B3 stopped early ("stopped early, 1 saved, 2 features left to read" + Continue).
            let stopped_early = build_frame(
                &FrameInput {
                    scene: &features.scene,
                    words: &features.words,
                    camera: FIRST_CAMERA,
                    colors: &colors,
                    size: room,
                    t: 30.0,
                    reduce_motion: true,
                    pointer: None,
                    press: None,
                    follow: [None; 3],
                    mode: PartsMode {
                        explained: Some(ExplainedMode {
                            agent: "Claude Code",
                            words: Some(&features.said),
                            progress: Progress::Shown,
                        }),
                        walk: features
                            .lead()
                            .map(|lead| features.said.explained.features[lead].name.as_str()),
                        can_follow: true,
                        stopped_missing: 2,
                        can_continue: true,
                        ..PartsMode::default()
                    },
                },
                &measure,
            );
            write_frame(&format!("b3-stopped-early-{w}"), &stopped_early.ops, room);
        }
    }
}
