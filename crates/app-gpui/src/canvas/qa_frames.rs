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

/// Writes headless visual verification frames for the UX overhaul:
/// - 3D Map (Dark & Light) with blocks, backed warning note, de-overlapped
///   feature labels, calm hover credit pill, and Move mode lifted block.
/// - Baked 48×48 metallic-shine agent logo PNGs (Claude, Codex, Antigravity)
///   for resting, mid-glint, and Disconnected states in Dark & Light themes.
#[test]
#[ignore]
fn qa_writes_ux_overhaul_frames() {
    use crate::canvas::parts::sample;
    use crate::canvas::parts_features::{ExplainedMode, OutOfDate, Progress};
    use crate::canvas::parts_frame::{EditView, PartsMode, Target};
    use crate::views::agent_logo::{
        bake_colored_shine_rgba_frames, bake_disconnected_rgba_frame, AgentBrand,
    };
    use und_core::layout_parts::BlockRef;

    let Ok(out) = std::env::var("UND_QA_OUT") else {
        eprintln!("UND_QA_OUT is not set: nothing to write");
        return;
    };
    let out = PathBuf::from(out);
    std::fs::create_dir_all(&out).unwrap();

    let fonts = fonts_folder();
    let measure = FontMeasure::new(&fonts);
    let (_root, picture) = sample::explained("ux-overhaul-qa", |_| {});
    let features = picture
        .features
        .as_ref()
        .expect("explained webapp fixture has features");
    let room = (1280.0_f32, 748.0_f32);

    // 1. Export Dark & Light 3D Maps with blocks, backed warning note,
    //    de-overlapped feature labels, and calm hover credit pill.
    let stale_key = features
        .said
        .explained
        .features
        .first()
        .map(|f| f.key.clone())
        .unwrap_or_default();
    let out_of_date = OutOfDate {
        features: vec![(stale_key, vec!["src/server/routes.ts".to_string()])],
        gone: Vec::new(),
        estimate: 1_200,
    };

    for (tag, theme) in [
        ("dark", ThemeTokens::static_noir()),
        ("light", ThemeTokens::coastal_linen()),
    ] {
        let colors = PartsColors::of(&theme);
        // First build with no pointer to find a real projected block center.
        let probe = build_frame(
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
                        progress: Progress::OutOfDate(&out_of_date),
                    }),
                    can_follow: true,
                    ..PartsMode::default()
                },
            },
            &measure,
        );
        let hovered_block = probe
            .hits
            .iter()
            .find(|h| matches!(h.target, Target::Block(_)))
            .map(|h| h.target);
        let pointer = hovered_block.and_then(|target| {
            probe
                .hits
                .iter()
                .find(|h| h.target == target)
                .map(|h| h.area.center())
        });
        let frame = build_frame(
            &FrameInput {
                scene: &features.scene,
                words: &features.words,
                camera: FIRST_CAMERA,
                colors: &colors,
                size: room,
                t: 30.0,
                reduce_motion: true,
                pointer,
                press: None,
                follow: [None; 3],
                mode: PartsMode {
                    explained: Some(ExplainedMode {
                        agent: "Claude Code",
                        words: Some(&features.said),
                        progress: Progress::OutOfDate(&out_of_date),
                    }),
                    can_follow: true,
                    ..PartsMode::default()
                },
            },
            &measure,
        );
        let svg = to_svg(&frame.ops, room.0, room.1, colors.canvas, &fonts);
        std::fs::write(out.join(format!("map-3d-{tag}.svg")), svg).unwrap();

        // Also export a calm-hover Progress::Shown frame showing the backed
        // warning note, de-overlapped feature labels, and bottom-left calm hover credit pill.
        let shown_probe = build_frame(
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
                    can_follow: true,
                    ..PartsMode::default()
                },
            },
            &measure,
        );
        let shown_pointer = shown_probe
            .hits
            .iter()
            .find(|h| matches!(h.target, Target::Feature(_)))
            .or_else(|| {
                shown_probe
                    .hits
                    .iter()
                    .find(|h| matches!(h.target, Target::Block(_)))
            })
            .map(|h| h.area.center());
        let shown_frame = build_frame(
            &FrameInput {
                scene: &features.scene,
                words: &features.words,
                camera: FIRST_CAMERA,
                colors: &colors,
                size: room,
                t: 30.0,
                reduce_motion: true,
                pointer: shown_pointer,
                press: None,
                follow: [None; 3],
                mode: PartsMode {
                    explained: Some(ExplainedMode {
                        agent: "Claude Code",
                        words: Some(&features.said),
                        progress: Progress::Shown,
                    }),
                    can_follow: true,
                    ..PartsMode::default()
                },
            },
            &measure,
        );
        let shown_svg = to_svg(&shown_frame.ops, room.0, room.1, colors.canvas, &fonts);
        std::fs::write(out.join(format!("map-3d-hover-{tag}.svg")), shown_svg).unwrap();
    }

    // 2. Move mode lifted block (Dark theme) with accent silhouette + drop-zone ring.
    let dark_theme = ThemeTokens::static_noir();
    let dark_colors = PartsColors::of(&dark_theme);
    let move_ground = if features.scene.grounds.len() > 1 {
        1
    } else {
        0
    };
    let move_block = BlockRef {
        ground: move_ground,
        slab: 0,
        block: 0,
    };
    let move_frame = build_frame(
        &FrameInput {
            scene: &features.scene,
            words: &features.words,
            camera: FIRST_CAMERA,
            colors: &dark_colors,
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
                edit: Some(EditView {
                    ground: move_ground,
                    typing: None,
                    refused: None,
                    block: Some(move_block),
                    lift: 1.0,
                    carrying: true,
                }),
                carry_at_origin: false,
                can_follow: true,
                ..PartsMode::default()
            },
        },
        &measure,
    );
    let move_svg = to_svg(&move_frame.ops, room.0, room.1, dark_colors.canvas, &fonts);
    std::fs::write(out.join("map-3d-move-dark.svg"), move_svg).unwrap();

    // 3. Export real baked 48×48 metallic-shine agent logo frames (Dark & Light).
    let logos_dir = out.join("logos");
    std::fs::create_dir_all(&logos_dir).unwrap();
    for (mode_tag, theme) in [
        ("dark", ThemeTokens::static_noir()),
        ("light", ThemeTokens::coastal_linen()),
    ] {
        for brand in AgentBrand::ALL {
            let frames = bake_colored_shine_rgba_frames(brand, theme.mode);
            for (frame_tag, idx) in [
                ("rest", 0usize),
                ("glint12", 12),
                ("glint18", 18),
                ("glint24", 24),
            ] {
                frames[idx]
                    .save(logos_dir.join(format!("{}-{}-{frame_tag}.png", brand.id(), mode_tag)))
                    .unwrap();
            }
            let disc = bake_disconnected_rgba_frame(brand, theme.text_muted);
            disc.save(logos_dir.join(format!("{}-{}-disconnected.png", brand.id(), mode_tag)))
                .unwrap();
        }
    }
}

/// Gate 4 — Opt-in multi-repo wall-clock and draw-op benchmark (issue #606).
///
/// Scans `und` (`crates/`) and every project in `fixtures/` (plus any extra
/// `UND_QA_PROJECTS=name=path,...` entries) and prints a summary table with
/// frame latency `p50` / `p95` (ms), total `DrawOp` count, `StyledLine` count,
/// and per-frame `Measure::width` calls for both whole-picture and code-tray
/// frames at 1424x838.
///
/// Run with:
/// ```text
/// cargo test -p und-app-gpui perf_report -- --ignored --nocapture
/// ```
#[test]
#[ignore]
fn perf_report() {
    use std::cell::Cell;

    use gpui::FontWeight;

    use crate::canvas::parts_frame::{DrawOp, Measure};

    struct CountingFontMeasure<'a> {
        inner: &'a FontMeasure,
        calls: Cell<usize>,
    }

    impl CountingFontMeasure<'_> {
        fn reset(&self) {
            self.calls.set(0);
        }

        fn calls(&self) -> usize {
            self.calls.get()
        }
    }

    impl Measure for CountingFontMeasure<'_> {
        fn width(&self, text: &str, size: f32, weight: FontWeight, mono: bool) -> f32 {
            self.calls.set(self.calls.get() + 1);
            self.inner.width(text, size, weight, mono)
        }
    }

    struct TempDirGuard(PathBuf);
    impl Drop for TempDirGuard {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn percentile(sorted: &[f64], pct: f64) -> f64 {
        if sorted.is_empty() {
            return 0.0;
        }
        let idx = ((sorted.len() - 1) as f64 * pct).round() as usize;
        sorted[idx.min(sorted.len() - 1)]
    }

    let tmp_root = std::env::temp_dir().join(format!("und-perf-report-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp_root);
    std::fs::create_dir_all(&tmp_root).unwrap();
    let _cleanup = TempDirGuard(tmp_root.clone());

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
    let base_measure = FontMeasure::new(&fonts);
    let measure = CountingFontMeasure {
        inner: &base_measure,
        calls: Cell::new(0),
    };
    let theme = ThemeTokens::static_noir();
    let colors = PartsColors::of(&theme);
    let room = (1424.0, 838.0);
    let rounds = 25usize;

    println!();
    println!(
        "{:<22} {:<11} {:>8} {:>8} {:>8} {:>10} {:>10}",
        "Project", "Mode", "p50 ms", "p95 ms", "ops", "StyledLine", "Measure()"
    );
    println!("{}", "-".repeat(83));

    for (name, root) in &projects {
        let dir = tmp_root.join(name);
        std::fs::create_dir_all(&dir).unwrap();
        let Ok(report) = scan(&ScanOptions {
            root: root.clone(),
            db_path: Some(dir.join("graph.db")),
            force: true,
        }) else {
            println!("{:<22} {:<11} (scan skipped)", name, "-");
            continue;
        };
        let store = Store::open(&report.db_path).unwrap();
        let index = GraphIndex::new(store.load_graph().unwrap());
        let Some(picture) = PartsPicture::from_store(&index, &store, name, root) else {
            println!(
                "{:<22} {:<11} (building-only: {} nodes)",
                name,
                "-",
                index.nodes().len()
            );
            continue;
        };

        let mut state = PartsState::new();
        state.open(root, Some(picture.clone()));

        let mut scenarios: Vec<(&'static str, ModeNow)> = vec![("whole", state.mode_now())];
        if let Some(code) = biggest_block(&picture, &index, root) {
            let mut tray_mode = state.mode_now();
            tray_mode.block_code = Some((std::rc::Rc::new(code), 0, 30.0, false));
            scenarios.push(("code-tray", tray_mode));
        }

        for (label, mode) in scenarios {
            let (scene, words) = mode.scene(&picture);
            // Warm one frame so one-time syntax/steady caches settle before measuring.
            let _ = build_frame(
                &FrameInput {
                    scene,
                    words,
                    camera: FIRST_CAMERA,
                    colors: &colors,
                    size: room,
                    t: 30.0,
                    reduce_motion: false,
                    pointer: None,
                    press: None,
                    follow: [None; 3],
                    mode: mode.with(&picture, room.0, false),
                },
                &measure,
            );

            let mut times_ms = Vec::with_capacity(rounds);
            let mut last_ops = 0usize;
            let mut last_styled = 0usize;
            let mut last_measures = 0usize;

            for _ in 0..rounds {
                measure.reset();
                let started = Instant::now();
                let frame = build_frame(
                    &FrameInput {
                        scene,
                        words,
                        camera: FIRST_CAMERA,
                        colors: &colors,
                        size: room,
                        t: 30.0,
                        reduce_motion: false,
                        pointer: None,
                        press: None,
                        follow: [None; 3],
                        mode: mode.with(&picture, room.0, false),
                    },
                    &measure,
                );
                times_ms.push(started.elapsed().as_secs_f64() * 1000.0);
                last_ops = frame.ops.len();
                last_styled = frame
                    .ops
                    .iter()
                    .filter(|op| matches!(op, DrawOp::StyledLine { .. }))
                    .count();
                last_measures = measure.calls();
            }

            times_ms.sort_by(|a, b| a.total_cmp(b));
            let p50 = percentile(&times_ms, 0.50);
            let p95 = percentile(&times_ms, 0.95);
            println!(
                "{:<22} {:<11} {:>8.2} {:>8.2} {:>8} {:>10} {:>10}",
                name, label, p50, p95, last_ops, last_styled, last_measures
            );
        }
    }
    println!();
}
