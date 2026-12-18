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

#[cfg(test)]
mod qa_v031_audit {
    use std::collections::{BTreeMap, HashMap};
    use std::path::PathBuf;

    use gpui::{point, size, Bounds};
    use und_core::store::Store;
    use und_core::view::GraphIndex;
    use und_core::ScanOptions;

    use crate::canvas::draw::shape::Pt;
    use crate::canvas::parts::{PartsPicture, StoryFocus, TabFocus};
    use crate::canvas::parts_frame::{
        build_frame, DrawOp, Frame, FrameInput, Measure, NoteKind, PartsColors, PartsMode, Target,
        Thing, FIRST_CAMERA,
    };
    use crate::canvas::parts_svg::{fonts_folder, to_svg, write_svg_and_png, FontMeasure};
    use crate::canvas::stack::StackCamera;
    use crate::theme::ThemeTokens;

    #[derive(Clone, Debug)]
    struct LabeledRect {
        label: String,
        rect: Bounds<f32>,
    }

    #[derive(Default, Debug)]
    struct FrameAudit {
        /// (a) Screen caption note detached (>160px), card offscreen, or overlapping anything
        a_callout_offscreen_card: Vec<String>,
        a_callout_detached: Vec<String>,
        a_callout_overlap: Vec<String>,
        /// (b) Intro/bridge note (`each bridge links code across parts` / `Thing::Note(_)`) overlapping anything
        b_note_overlap: Vec<String>,
        /// (c) Expanded screen card (+ badge) overlapping blocks, bridge tags, ground/file/block labels, notes, pins, cards
        c_card_overlap: Vec<String>,
        /// (d) Compact pins (`chart · 7`, `chart · 21`) overlapping labels, notes, cards, or each other
        d_pin_overlap: Vec<String>,
        d_pin_block_overlap: Vec<String>,
        /// (e) Ground labels (`notebook`, `code`) overlapping 3D block hulls, file labels, bridge tags, pins, cards, notes
        e_ground_overlap: Vec<String>,
        /// (f) Bridge tags (`Thing::Tag(_)`) overlapping each other or block/file labels
        f_tag_overlap: Vec<String>,
        /// (g) File labels overlapping block labels or each other
        g_file_overlap: Vec<String>,
    }

    impl FrameAudit {
        fn counts(&self) -> [usize; 7] {
            [
                self.a_callout_offscreen_card.len()
                    + self.a_callout_detached.len()
                    + self.a_callout_overlap.len(),
                self.b_note_overlap.len(),
                self.c_card_overlap.len(),
                self.d_pin_overlap.len(),
                self.e_ground_overlap.len(),
                self.f_tag_overlap.len(),
                self.g_file_overlap.len(),
            ]
        }

        fn total_defects(&self) -> usize {
            self.counts().iter().sum()
        }

        fn all_messages(&self) -> Vec<(&'static str, &str)> {
            let mut out = Vec::new();
            for s in &self.a_callout_offscreen_card {
                out.push(("a-offscreen", s.as_str()));
            }
            for s in &self.a_callout_detached {
                out.push(("a-detached", s.as_str()));
            }
            for s in &self.a_callout_overlap {
                out.push(("a-overlap", s.as_str()));
            }
            for s in &self.b_note_overlap {
                out.push(("b-note", s.as_str()));
            }
            for s in &self.c_card_overlap {
                out.push(("c-card", s.as_str()));
            }
            for s in &self.d_pin_overlap {
                out.push(("d-pin", s.as_str()));
            }
            for s in &self.e_ground_overlap {
                out.push(("e-ground", s.as_str()));
            }
            for s in &self.f_tag_overlap {
                out.push(("f-tag", s.as_str()));
            }
            for s in &self.g_file_overlap {
                out.push(("g-file", s.as_str()));
            }
            out
        }
    }

    fn fmt_rect(r: Bounds<f32>) -> String {
        format!(
            "({:.0},{:.0} {:.0}x{:.0})",
            r.origin.x, r.origin.y, r.size.width, r.size.height
        )
    }

    fn rect_union(a: Bounds<f32>, b: Bounds<f32>) -> Bounds<f32> {
        let min_x = a.origin.x.min(b.origin.x);
        let min_y = a.origin.y.min(b.origin.y);
        let max_x = (a.origin.x + a.size.width).max(b.origin.x + b.size.width);
        let max_y = (a.origin.y + a.size.height).max(b.origin.y + b.size.height);
        Bounds {
            origin: point(min_x, min_y),
            size: size((max_x - min_x).max(0.0), (max_y - min_y).max(0.0)),
        }
    }

    fn rects_overlap(a: Bounds<f32>, b: Bounds<f32>) -> bool {
        let ix =
            (a.origin.x + a.size.width).min(b.origin.x + b.size.width) - a.origin.x.max(b.origin.x);
        let iy = (a.origin.y + a.size.height).min(b.origin.y + b.size.height)
            - a.origin.y.max(b.origin.y);
        ix > 0.75 && iy > 0.75
    }

    fn rect_distance(a: Bounds<f32>, b: Bounds<f32>) -> f32 {
        let dx = (a.origin.x - (b.origin.x + b.size.width))
            .max(b.origin.x - (a.origin.x + a.size.width))
            .max(0.0);
        let dy = (a.origin.y - (b.origin.y + b.size.height))
            .max(b.origin.y - (a.origin.y + a.size.height))
            .max(0.0);
        dx.hypot(dy)
    }

    fn rect_visible_in_viewport(r: Bounds<f32>, room: (f32, f32)) -> bool {
        let ix = (r.origin.x + r.size.width).min(room.0) - r.origin.x.max(0.0);
        let iy = (r.origin.y + r.size.height).min(room.1) - r.origin.y.max(0.0);
        ix > 2.0 && iy > 2.0
    }

    fn point_in_poly(p: Pt, poly: &[Pt]) -> bool {
        let n = poly.len();
        if n < 3 {
            return false;
        }
        let mut inside = false;
        let mut j = n - 1;
        for i in 0..n {
            let pi = poly[i];
            let pj = poly[j];
            let intersects = ((pi.y > p.y) != (pj.y > p.y))
                && (p.x < (pj.x - pi.x) * (p.y - pi.y) / ((pj.y - pi.y) + 1e-12) + pi.x);
            if intersects {
                inside = !inside;
            }
            j = i;
        }
        inside
    }

    fn segs_intersect(a1: Pt, a2: Pt, b1: Pt, b2: Pt) -> bool {
        fn cross(o: Pt, a: Pt, b: Pt) -> f32 {
            (a.x - o.x) * (b.y - o.y) - (a.y - o.y) * (b.x - o.x)
        }
        let d1 = cross(b1, b2, a1);
        let d2 = cross(b1, b2, a2);
        let d3 = cross(a1, a2, b1);
        let d4 = cross(a1, a2, b2);
        ((d1 > 0.0 && d2 < 0.0) || (d1 < 0.0 && d2 > 0.0))
            && ((d3 > 0.0 && d4 < 0.0) || (d3 < 0.0 && d4 > 0.0))
    }

    fn poly_overlaps_rect(poly: &[Pt], r: Bounds<f32>) -> bool {
        if poly.len() < 3 {
            return false;
        }
        // Inset slightly so sub-pixel edge touching does not false-positive.
        let inset = 0.75;
        let x0 = r.origin.x + inset;
        let y0 = r.origin.y + inset;
        let x1 = r.origin.x + r.size.width - inset;
        let y1 = r.origin.y + r.size.height - inset;
        if x1 <= x0 || y1 <= y0 {
            return false;
        }
        // Quick AABB reject
        let (mut px0, mut py0, mut px1, mut py1) = (
            f32::INFINITY,
            f32::INFINITY,
            f32::NEG_INFINITY,
            f32::NEG_INFINITY,
        );
        for &p in poly {
            px0 = px0.min(p.x);
            py0 = py0.min(p.y);
            px1 = px1.max(p.x);
            py1 = py1.max(p.y);
        }
        if px1 <= x0 || px0 >= x1 || py1 <= y0 || py0 >= y1 {
            return false;
        }
        let rc = [point(x0, y0), point(x1, y0), point(x1, y1), point(x0, y1)];
        // Any rect corner inside polygon?
        if rc.iter().any(|&c| point_in_poly(c, poly)) {
            return true;
        }
        // Any polygon vertex inside rect?
        if poly
            .iter()
            .any(|p| p.x >= x0 && p.x <= x1 && p.y >= y0 && p.y <= y1)
        {
            return true;
        }
        // Any edge intersects any rect edge?
        for i in 0..poly.len() {
            let a1 = poly[i];
            let a2 = poly[(i + 1) % poly.len()];
            for j in 0..4 {
                if segs_intersect(a1, a2, rc[j], rc[(j + 1) % 4]) {
                    return true;
                }
            }
        }
        false
    }

    fn text_rect(
        text: &str,
        at: Pt,
        font_size: f32,
        line_height: f32,
        weight: gpui::FontWeight,
        mono: bool,
        measure: &dyn Measure,
    ) -> Bounds<f32> {
        let w = measure.width(text, font_size, weight, mono).max(4.0);
        Bounds {
            origin: at,
            size: size(w, line_height.max(font_size)),
        }
    }

    fn audit_frame(frame: &Frame, room: (f32, f32), measure: &dyn Measure) -> FrameAudit {
        let mut audit = FrameAudit::default();

        // 1. Collect 3D block polygons.
        let mut block_polys: Vec<(String, Vec<Pt>)> = Vec::new();
        for op in &frame.ops {
            if let DrawOp::Polygon {
                points,
                what: Thing::Block(bref),
                ..
            } = op
            {
                if points.len() >= 3 {
                    block_polys.push((
                        format!("block(g={},s={},b={})", bref.ground, bref.slab, bref.block),
                        points.clone(),
                    ));
                }
            }
        }

        // 2. Collect screen hits to classify expanded cards vs compact pins.
        let mut expanded_cards: BTreeMap<i64, Bounds<f32>> = BTreeMap::new();
        let mut expanded_card_with_badge: BTreeMap<i64, Bounds<f32>> = BTreeMap::new();
        let mut compact_pins: BTreeMap<i64, (Bounds<f32>, String)> = BTreeMap::new();
        for hit in &frame.hits {
            if let Target::Screen(id) = hit.target {
                if hit.area.size.height >= 40.0 {
                    expanded_cards.insert(id, hit.area);
                    expanded_card_with_badge.insert(id, hit.area);
                } else if hit.area.size.height >= 12.0 {
                    compact_pins.insert(id, (hit.area, format!("pin#{id}")));
                }
            }
        }
        // Fallback: also catch expanded cards from DrawOp::Image if not in hits.
        for op in &frame.ops {
            if let DrawOp::Image {
                bounds,
                what: Thing::Screen(id),
                ..
            } = op
            {
                expanded_cards.entry(*id).or_insert(*bounds);
                expanded_card_with_badge.entry(*id).or_insert(*bounds);
            }
        }

        // Collect screen badge rects + pin labels + screen callout texts.
        let mut badge_rects: HashMap<i64, Bounds<f32>> = HashMap::new();
        let mut screen_callouts: BTreeMap<i64, (Bounds<f32>, Vec<String>)> = BTreeMap::new();
        for op in &frame.ops {
            match op {
                DrawOp::Rect {
                    bounds,
                    what: Thing::Screen(id),
                    ..
                } => {
                    if let Some(&card) = expanded_cards.get(id) {
                        // Badge sits right above the card top-right (`height <= 24`).
                        if bounds.size.height <= 26.0
                            && bounds.origin.y + bounds.size.height <= card.origin.y + 4.0
                            && bounds.origin.y >= card.origin.y - 45.0
                        {
                            badge_rects.insert(*id, *bounds);
                            if let Some(u) = expanded_card_with_badge.get_mut(id) {
                                *u = rect_union(*u, *bounds);
                            }
                        }
                    }
                }
                DrawOp::Text {
                    text,
                    at,
                    size: fsize,
                    line_height,
                    weight,
                    mono,
                    what: Thing::Screen(id),
                    ..
                } => {
                    let tr = text_rect(text, *at, *fsize, *line_height, *weight, *mono, measure);
                    // Is it inside a compact pin?
                    if let Some((pin_rect, pin_label)) = compact_pins.get_mut(id) {
                        if rects_overlap(tr, *pin_rect) {
                            *pin_label = text.clone();
                            continue;
                        }
                    }
                    // Is it inside an expanded card or its stack badge?
                    if let Some(&card) = expanded_cards.get(id) {
                        let card_expanded = Bounds {
                            origin: point(card.origin.x - 4.0, card.origin.y - 30.0),
                            size: size(card.size.width + 8.0, card.size.height + 34.0),
                        };
                        if rects_overlap(tr, card_expanded) {
                            continue;
                        }
                    }
                    if let Some(&badge) = badge_rects.get(id) {
                        if rects_overlap(tr, badge) {
                            continue;
                        }
                    }
                    // Otherwise, this is a screen callout (`fitted line...` / `03-FinalProject.ipynb#cell-...`)!
                    screen_callouts
                        .entry(*id)
                        .and_modify(|(r, words)| {
                            *r = rect_union(*r, tr);
                            words.push(text.clone());
                        })
                        .or_insert_with(|| (tr, vec![text.clone()]));
                }
                _ => {}
            }
        }

        // 3. Collect Notes (`Thing::Note(kind)`), grouping by NoteKind.
        let mut notes_by_kind: HashMap<NoteKind, (Bounds<f32>, Vec<String>)> = HashMap::new();
        for op in &frame.ops {
            if let DrawOp::Text {
                text,
                at,
                size: fsize,
                line_height,
                weight,
                mono,
                what: Thing::Note(kind),
                ..
            } = op
            {
                let tr = text_rect(text, *at, *fsize, *line_height, *weight, *mono, measure);
                notes_by_kind
                    .entry(*kind)
                    .and_modify(|(r, words)| {
                        *r = rect_union(*r, tr);
                        words.push(text.clone());
                    })
                    .or_insert_with(|| (tr, vec![text.clone()]));
            }
        }
        let notes: Vec<(NoteKind, LabeledRect)> = notes_by_kind
            .into_iter()
            .map(|(k, (rect, words))| {
                (
                    k,
                    LabeledRect {
                        label: format!("note({k:?}: \"{}\")", words.join(" ")),
                        rect,
                    },
                )
            })
            .collect();

        // 4. Collect Ground labels, File labels, Block labels, Bridge tags.
        let mut ground_labels: Vec<LabeledRect> = Vec::new();
        let mut file_labels: Vec<LabeledRect> = Vec::new();
        let mut block_labels: Vec<LabeledRect> = Vec::new();
        let mut bridge_tags: BTreeMap<usize, (Bounds<f32>, String)> = BTreeMap::new();

        for op in &frame.ops {
            match op {
                DrawOp::Text {
                    text,
                    at,
                    size: fsize,
                    line_height,
                    weight,
                    mono,
                    what: Thing::GroundName(_),
                    ..
                } => {
                    ground_labels.push(LabeledRect {
                        label: format!("ground(\"{text}\")"),
                        rect: text_rect(text, *at, *fsize, *line_height, *weight, *mono, measure),
                    });
                }
                DrawOp::Text {
                    text,
                    at,
                    size: fsize,
                    line_height,
                    weight,
                    mono,
                    what: Thing::FileName(_),
                    ..
                } => {
                    file_labels.push(LabeledRect {
                        label: format!("file(\"{text}\")"),
                        rect: text_rect(text, *at, *fsize, *line_height, *weight, *mono, measure),
                    });
                }
                DrawOp::Text {
                    text,
                    at,
                    size: fsize,
                    line_height,
                    weight,
                    mono,
                    what: Thing::BlockName(_),
                    ..
                } => {
                    block_labels.push(LabeledRect {
                        label: format!("block_label(\"{text}\")"),
                        rect: text_rect(text, *at, *fsize, *line_height, *weight, *mono, measure),
                    });
                }
                DrawOp::Rect {
                    bounds,
                    what: Thing::Tag(idx),
                    ..
                } => {
                    bridge_tags
                        .entry(*idx)
                        .and_modify(|(r, _)| *r = rect_union(*r, *bounds))
                        .or_insert_with(|| (*bounds, format!("tag#{idx}")));
                }
                DrawOp::Text {
                    text,
                    at,
                    size: fsize,
                    line_height,
                    weight,
                    mono,
                    what: Thing::Tag(idx),
                    ..
                } => {
                    let tr = text_rect(text, *at, *fsize, *line_height, *weight, *mono, measure);
                    bridge_tags
                        .entry(*idx)
                        .and_modify(|(r, label)| {
                            *r = rect_union(*r, tr);
                            *label = text.clone();
                        })
                        .or_insert_with(|| (tr, text.clone()));
                }
                _ => {}
            }
        }

        let tag_rects: Vec<LabeledRect> = bridge_tags
            .into_iter()
            .map(|(idx, (rect, name))| LabeledRect {
                label: format!("tag#{idx}(\"{name}\")"),
                rect,
            })
            .collect();

        let pin_rects: Vec<(i64, LabeledRect)> = compact_pins
            .into_iter()
            .map(|(id, (rect, name))| {
                (
                    id,
                    LabeledRect {
                        label: format!("pin#{id}(\"{name}\")"),
                        rect,
                    },
                )
            })
            .collect();

        let card_rects: Vec<(i64, LabeledRect)> = expanded_card_with_badge
            .iter()
            .map(|(&id, &rect)| {
                (
                    id,
                    LabeledRect {
                        label: format!("card#{id}"),
                        rect,
                    },
                )
            })
            .collect();

        // ---- Audit (a): Screen callouts ----
        let callout_list: Vec<(i64, LabeledRect)> = screen_callouts
            .iter()
            .map(|(&id, (rect, words))| {
                let preview: String = words.join(" ").chars().take(48).collect();
                (
                    id,
                    LabeledRect {
                        label: format!("callout#{id}(\"{preview}\")"),
                        rect: *rect,
                    },
                )
            })
            .collect();

        for (i, (id, co)) in callout_list.iter().enumerate() {
            match expanded_cards.get(id) {
                None => {
                    audit.a_callout_offscreen_card.push(format!(
                        "{} {} drawn with NO expanded card",
                        co.label,
                        fmt_rect(co.rect)
                    ));
                }
                Some(&card) => {
                    if !rect_visible_in_viewport(card, room) {
                        audit.a_callout_offscreen_card.push(format!(
                            "{} {} drawn while card#{id} {} is OFF-SCREEN",
                            co.label,
                            fmt_rect(co.rect),
                            fmt_rect(card)
                        ));
                    }
                    let dist = rect_distance(co.rect, card);
                    if dist > 160.0 {
                        audit.a_callout_detached.push(format!(
                            "{} {} is {:.0}px detached from card#{id} {}",
                            co.label,
                            fmt_rect(co.rect),
                            dist,
                            fmt_rect(card)
                        ));
                    }
                }
            }
            for (_, other) in &callout_list[i + 1..] {
                if rects_overlap(co.rect, other.rect) {
                    audit.a_callout_overlap.push(format!(
                        "{} {} overlaps {} {}",
                        co.label,
                        fmt_rect(co.rect),
                        other.label,
                        fmt_rect(other.rect)
                    ));
                }
            }
            for (_, n) in &notes {
                if rects_overlap(co.rect, n.rect) {
                    audit.a_callout_overlap.push(format!(
                        "{} {} overlaps {} {}",
                        co.label,
                        fmt_rect(co.rect),
                        n.label,
                        fmt_rect(n.rect)
                    ));
                }
            }
            for (_, p) in &pin_rects {
                if rects_overlap(co.rect, p.rect) {
                    audit.a_callout_overlap.push(format!(
                        "{} {} overlaps {} {}",
                        co.label,
                        fmt_rect(co.rect),
                        p.label,
                        fmt_rect(p.rect)
                    ));
                }
            }
            for (cid, c) in &card_rects {
                if cid != id && rects_overlap(co.rect, c.rect) {
                    audit.a_callout_overlap.push(format!(
                        "{} {} overlaps {} {}",
                        co.label,
                        fmt_rect(co.rect),
                        c.label,
                        fmt_rect(c.rect)
                    ));
                }
            }
            for lbl in ground_labels
                .iter()
                .chain(file_labels.iter())
                .chain(block_labels.iter())
                .chain(tag_rects.iter())
            {
                if rects_overlap(co.rect, lbl.rect) {
                    audit.a_callout_overlap.push(format!(
                        "{} {} overlaps {} {}",
                        co.label,
                        fmt_rect(co.rect),
                        lbl.label,
                        fmt_rect(lbl.rect)
                    ));
                }
            }
            if let Some((bname, _)) = block_polys
                .iter()
                .find(|(_, poly)| poly_overlaps_rect(poly, co.rect))
            {
                audit.a_callout_overlap.push(format!(
                    "{} {} overlaps 3D {bname}",
                    co.label,
                    fmt_rect(co.rect)
                ));
            }
        }

        // ---- Audit (b): Notes (`each bridge links code across parts`, etc.) ----
        for (i, (_, n)) in notes.iter().enumerate() {
            for (_, other) in &notes[i + 1..] {
                if rects_overlap(n.rect, other.rect) {
                    audit.b_note_overlap.push(format!(
                        "{} {} overlaps {} {}",
                        n.label,
                        fmt_rect(n.rect),
                        other.label,
                        fmt_rect(other.rect)
                    ));
                }
            }
            for (_, c) in &card_rects {
                if rects_overlap(n.rect, c.rect) {
                    audit.b_note_overlap.push(format!(
                        "{} {} overlaps {} {}",
                        n.label,
                        fmt_rect(n.rect),
                        c.label,
                        fmt_rect(c.rect)
                    ));
                }
            }
            for (_, co) in &callout_list {
                if rects_overlap(n.rect, co.rect) {
                    audit.b_note_overlap.push(format!(
                        "{} {} overlaps {} {}",
                        n.label,
                        fmt_rect(n.rect),
                        co.label,
                        fmt_rect(co.rect)
                    ));
                }
            }
            for (_, p) in &pin_rects {
                if rects_overlap(n.rect, p.rect) {
                    audit.b_note_overlap.push(format!(
                        "{} {} overlaps {} {}",
                        n.label,
                        fmt_rect(n.rect),
                        p.label,
                        fmt_rect(p.rect)
                    ));
                }
            }
            for lbl in ground_labels
                .iter()
                .chain(file_labels.iter())
                .chain(block_labels.iter())
                .chain(tag_rects.iter())
            {
                if rects_overlap(n.rect, lbl.rect) {
                    audit.b_note_overlap.push(format!(
                        "{} {} overlaps {} {}",
                        n.label,
                        fmt_rect(n.rect),
                        lbl.label,
                        fmt_rect(lbl.rect)
                    ));
                }
            }
            if let Some((bname, _)) = block_polys
                .iter()
                .find(|(_, poly)| poly_overlaps_rect(poly, n.rect))
            {
                audit.b_note_overlap.push(format!(
                    "{} {} overlaps 3D {bname}",
                    n.label,
                    fmt_rect(n.rect)
                ));
            }
        }

        // ---- Audit (c): Expanded screen cards ----
        for (i, (_, c)) in card_rects.iter().enumerate() {
            for (_, other) in &card_rects[i + 1..] {
                if rects_overlap(c.rect, other.rect) {
                    audit.c_card_overlap.push(format!(
                        "{} {} overlaps {} {}",
                        c.label,
                        fmt_rect(c.rect),
                        other.label,
                        fmt_rect(other.rect)
                    ));
                }
            }
            if let Some((bname, _)) = block_polys
                .iter()
                .find(|(_, poly)| poly_overlaps_rect(poly, c.rect))
            {
                audit.c_card_overlap.push(format!(
                    "{} {} overlaps 3D {bname}",
                    c.label,
                    fmt_rect(c.rect)
                ));
            }
            for lbl in tag_rects
                .iter()
                .chain(ground_labels.iter())
                .chain(file_labels.iter())
                .chain(block_labels.iter())
            {
                if rects_overlap(c.rect, lbl.rect) {
                    audit.c_card_overlap.push(format!(
                        "{} {} overlaps {} {}",
                        c.label,
                        fmt_rect(c.rect),
                        lbl.label,
                        fmt_rect(lbl.rect)
                    ));
                }
            }
            for (_, n) in &notes {
                if rects_overlap(c.rect, n.rect) {
                    audit.c_card_overlap.push(format!(
                        "{} {} overlaps {} {}",
                        c.label,
                        fmt_rect(c.rect),
                        n.label,
                        fmt_rect(n.rect)
                    ));
                }
            }
        }

        // ---- Audit (d): Compact pins ----
        for (i, (_, p)) in pin_rects.iter().enumerate() {
            for (_, other) in &pin_rects[i + 1..] {
                if rects_overlap(p.rect, other.rect) {
                    audit.d_pin_overlap.push(format!(
                        "{} {} overlaps {} {}",
                        p.label,
                        fmt_rect(p.rect),
                        other.label,
                        fmt_rect(other.rect)
                    ));
                }
            }
            for (_, c) in &card_rects {
                if rects_overlap(p.rect, c.rect) {
                    audit.d_pin_overlap.push(format!(
                        "{} {} overlaps {} {}",
                        p.label,
                        fmt_rect(p.rect),
                        c.label,
                        fmt_rect(c.rect)
                    ));
                }
            }
            for (_, n) in &notes {
                if rects_overlap(p.rect, n.rect) {
                    audit.d_pin_overlap.push(format!(
                        "{} {} overlaps {} {}",
                        p.label,
                        fmt_rect(p.rect),
                        n.label,
                        fmt_rect(n.rect)
                    ));
                }
            }
            for lbl in ground_labels
                .iter()
                .chain(file_labels.iter())
                .chain(block_labels.iter())
                .chain(tag_rects.iter())
            {
                if rects_overlap(p.rect, lbl.rect) {
                    audit.d_pin_overlap.push(format!(
                        "{} {} overlaps {} {}",
                        p.label,
                        fmt_rect(p.rect),
                        lbl.label,
                        fmt_rect(lbl.rect)
                    ));
                }
            }
            if let Some((bname, _)) = block_polys
                .iter()
                .find(|(_, poly)| poly_overlaps_rect(poly, p.rect))
            {
                audit.d_pin_block_overlap.push(format!(
                    "{} {} overlaps 3D {bname}",
                    p.label,
                    fmt_rect(p.rect)
                ));
            }
        }

        // ---- Audit (e): Ground labels ----
        for (i, g) in ground_labels.iter().enumerate() {
            for other in &ground_labels[i + 1..] {
                if rects_overlap(g.rect, other.rect) {
                    audit.e_ground_overlap.push(format!(
                        "{} {} overlaps {} {}",
                        g.label,
                        fmt_rect(g.rect),
                        other.label,
                        fmt_rect(other.rect)
                    ));
                }
            }
            if let Some((bname, _)) = block_polys
                .iter()
                .find(|(_, poly)| poly_overlaps_rect(poly, g.rect))
            {
                audit.e_ground_overlap.push(format!(
                    "{} {} overlaps 3D {bname}",
                    g.label,
                    fmt_rect(g.rect)
                ));
            }
            for lbl in file_labels.iter().chain(tag_rects.iter()) {
                if rects_overlap(g.rect, lbl.rect) {
                    audit.e_ground_overlap.push(format!(
                        "{} {} overlaps {} {}",
                        g.label,
                        fmt_rect(g.rect),
                        lbl.label,
                        fmt_rect(lbl.rect)
                    ));
                }
            }
            for (_, p) in &pin_rects {
                if rects_overlap(g.rect, p.rect) {
                    audit.e_ground_overlap.push(format!(
                        "{} {} overlaps {} {}",
                        g.label,
                        fmt_rect(g.rect),
                        p.label,
                        fmt_rect(p.rect)
                    ));
                }
            }
            for (_, c) in &card_rects {
                if rects_overlap(g.rect, c.rect) {
                    audit.e_ground_overlap.push(format!(
                        "{} {} overlaps {} {}",
                        g.label,
                        fmt_rect(g.rect),
                        c.label,
                        fmt_rect(c.rect)
                    ));
                }
            }
        }

        // ---- Audit (f): Bridge tags ----
        for (i, t) in tag_rects.iter().enumerate() {
            for other in &tag_rects[i + 1..] {
                // Flag both direct overlaps and < 3px vertical/horizontal pill crowding.
                let padded = Bounds {
                    origin: point(t.rect.origin.x - 1.5, t.rect.origin.y - 1.5),
                    size: size(t.rect.size.width + 3.0, t.rect.size.height + 3.0),
                };
                if rects_overlap(padded, other.rect) {
                    audit.f_tag_overlap.push(format!(
                        "{} {} overlaps/crowds {} {}",
                        t.label,
                        fmt_rect(t.rect),
                        other.label,
                        fmt_rect(other.rect)
                    ));
                }
            }
            for lbl in block_labels.iter().chain(file_labels.iter()) {
                if rects_overlap(t.rect, lbl.rect) {
                    audit.f_tag_overlap.push(format!(
                        "{} {} overlaps {} {}",
                        t.label,
                        fmt_rect(t.rect),
                        lbl.label,
                        fmt_rect(lbl.rect)
                    ));
                }
            }
        }

        // ---- Audit (g): File labels vs block labels, each other, and block-vs-block ----
        for (i, f) in file_labels.iter().enumerate() {
            for other in &file_labels[i + 1..] {
                if rects_overlap(f.rect, other.rect) {
                    audit.g_file_overlap.push(format!(
                        "{} {} overlaps {} {}",
                        f.label,
                        fmt_rect(f.rect),
                        other.label,
                        fmt_rect(other.rect)
                    ));
                }
            }
            for b in &block_labels {
                if rects_overlap(f.rect, b.rect) {
                    audit.g_file_overlap.push(format!(
                        "{} {} overlaps {} {}",
                        f.label,
                        fmt_rect(f.rect),
                        b.label,
                        fmt_rect(b.rect)
                    ));
                }
            }
        }
        for (i, b) in block_labels.iter().enumerate() {
            for other in &block_labels[i + 1..] {
                if rects_overlap(b.rect, other.rect) {
                    audit.g_file_overlap.push(format!(
                        "{} {} overlaps {} {}",
                        b.label,
                        fmt_rect(b.rect),
                        other.label,
                        fmt_rect(other.rect)
                    ));
                }
            }
        }

        audit
    }

    struct AuditCase {
        name: String,
        room: (f32, f32),
        camera: StackCamera,
        is_story: bool,
        orbiting: bool,
        save_png: bool,
    }

    #[test]
    #[ignore = "audits a real project across orbit/zoom/pan/map/story when UND_QA_PROJECT is set"]
    fn qa_v031_audit_real_project() {
        let Some(project_dir) = std::env::var_os("UND_QA_PROJECT")
            .or_else(|| std::env::var_os("UND_VERIFY_PROJECT"))
            .map(PathBuf::from)
        else {
            return;
        };
        assert!(
            project_dir.exists(),
            "UND_QA_PROJECT missing at {}",
            project_dir.display()
        );

        let png_dir = std::env::var_os("UND_QA_PNG_DIR").map(PathBuf::from);
        if let Some(ref d) = png_dir {
            let _ = std::fs::create_dir_all(d);
        }
        let strict = std::env::var("UND_QA_STRICT").ok().as_deref() == Some("1");

        let scratch = std::env::temp_dir().join(format!("und-qa-v031-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&scratch);
        std::fs::create_dir_all(&scratch).expect("create temp dir");

        let db = scratch.join("graph.db");
        let shelf = und_core::screens::Shelf::at(&scratch.join("shelf"));
        let report = und_core::scan::scan_with_shelf(
            &ScanOptions {
                root: project_dir.clone(),
                db_path: Some(db),
                force: true,
            },
            &shelf,
        )
        .expect("scan project with shelf");
        let store = Store::open(&report.db_path).expect("open graph.db");
        let index = GraphIndex::new(store.load_graph().expect("load graph"));
        let project_name = project_dir
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("project");
        let picture = PartsPicture::from_store_with_shelf(
            &index,
            &store,
            project_name,
            &project_dir,
            Some(&shelf),
        )
        .expect("build PartsPicture");

        println!(
            "=== QA v0.3.1 AUDIT: {} (screens={}, grounds={}, bridges={}) ===",
            project_name,
            picture.screens.len(),
            picture.scene.grounds.len(),
            picture.scene.bridges.len()
        );

        let theme = ThemeTokens::static_noir();
        let colors = PartsColors::of(&theme);
        let fonts = fonts_folder();
        let measure = FontMeasure::new(&fonts);
        let story_focus = TabFocus::Story(StoryFocus {
            step: 0,
            ..StoryFocus::default()
        });

        let mut cases: Vec<AuditCase> = Vec::new();
        let map_room = (1280.0, 740.0);
        let story_room = (1280.0, 520.0);

        // 1. Map rest (0° offset = FIRST_CAMERA turn=45°) at 1280x740 & 1424x838
        cases.push(AuditCase {
            name: "map-rest-000".into(),
            room: map_room,
            camera: FIRST_CAMERA,
            is_story: false,
            orbiting: false,
            save_png: true,
        });
        cases.push(AuditCase {
            name: "map-rest-1424".into(),
            room: (1424.0, 838.0),
            camera: FIRST_CAMERA,
            is_story: false,
            orbiting: false,
            save_png: false,
        });

        // 2. Map orbiting drag & settled across full 360° every 15° (24 angles)
        for deg in (0_i32..360).step_by(15) {
            if deg == 0 {
                continue;
            }
            let turn = (FIRST_CAMERA.turn + deg as f32) % 360.0;
            cases.push(AuditCase {
                name: format!("map-orbit-{deg:03}"),
                room: map_room,
                camera: StackCamera {
                    turn,
                    ..FIRST_CAMERA
                },
                is_story: false,
                orbiting: true,
                save_png: matches!(deg, 45 | 90 | 180 | 270),
            });
            cases.push(AuditCase {
                name: format!("map-settled-{deg:03}"),
                room: map_room,
                camera: StackCamera {
                    turn,
                    ..FIRST_CAMERA
                },
                is_story: false,
                orbiting: false,
                save_png: matches!(deg, 90 | 135 | 180 | 225 | 270),
            });
        }

        // 3. Map tilted + smaller window (1040x680) across key angles
        for (tilt, deg, orbiting) in [
            (20.0_f32, 0_i32, false),
            (20.0, 60, false),
            (20.0, 150, true),
            (20.0, 240, false),
            (48.0, 30, false),
            (48.0, 120, false),
            (48.0, 210, true),
            (48.0, 300, false),
        ] {
            let turn = (FIRST_CAMERA.turn + deg as f32) % 360.0;
            cases.push(AuditCase {
                name: format!(
                    "map-t{:.0}-{deg:03}-{}",
                    tilt,
                    if orbiting { "orb" } else { "set" }
                ),
                room: (1040.0, 680.0),
                camera: StackCamera {
                    turn,
                    tilt,
                    ..FIRST_CAMERA
                },
                is_story: false,
                orbiting,
                save_png: tilt == 48.0 && deg == 120,
            });
        }

        // 4. Map zoomed-in (zoom 1.6, 2.0, 2.4 matching video 00:08, including off-center pan)
        for (zoom, deg, px, py, orbiting, save_png) in [
            (1.6_f32, 0_i32, 0.0_f32, 0.0_f32, false, false),
            (1.6, 120, 0.0, 0.0, false, false),
            (2.0, 0, 0.0, 0.0, false, false),
            (2.0, 45, 0.0, 0.0, false, false),
            (2.0, 135, 0.0, 0.0, false, true),
            (2.0, 225, 0.0, 0.0, false, false),
            (2.4, 0, 0.0, 0.0, false, true),
            (2.4, 45, 0.0, 0.0, false, true),
            (2.4, 90, 0.0, 0.0, true, false),
            (2.4, 180, 0.0, 0.0, false, true),
            (2.4, 270, 0.0, 0.0, false, false),
            (2.4, 30, -240.0, -140.0, false, true),
            (2.4, 165, 220.0, 120.0, false, false),
        ] {
            let turn = (FIRST_CAMERA.turn + deg as f32) % 360.0;
            cases.push(AuditCase {
                name: format!(
                    "map-z{:.1}-{deg:03}{}-{}",
                    zoom,
                    if px != 0.0 || py != 0.0 { "p" } else { "" },
                    if orbiting { "orb" } else { "set" }
                ),
                room: map_room,
                camera: StackCamera {
                    turn,
                    zoom,
                    pan_x: px,
                    pan_y: py,
                    ..FIRST_CAMERA
                },
                is_story: false,
                orbiting,
                save_png,
            });
        }

        // 5. Map panned
        for (label, px, py) in [
            ("map-pan-pos", 160.0_f32, 80.0_f32),
            ("map-pan-neg", -160.0, -80.0),
            ("map-pan-down", 0.0, 185.0),
        ] {
            cases.push(AuditCase {
                name: label.into(),
                room: map_room,
                camera: StackCamera {
                    pan_x: px,
                    pan_y: py,
                    ..FIRST_CAMERA
                },
                is_story: false,
                orbiting: false,
                save_png: false,
            });
        }

        // 6. Story rest & orbiting
        cases.push(AuditCase {
            name: "story-rest-000".into(),
            room: story_room,
            camera: FIRST_CAMERA,
            is_story: true,
            orbiting: false,
            save_png: true,
        });
        for deg in [45_i32, 90, 135, 180, 225, 270, 315] {
            let turn = (FIRST_CAMERA.turn + deg as f32) % 360.0;
            cases.push(AuditCase {
                name: format!("story-orbit-{deg:03}"),
                room: story_room,
                camera: StackCamera {
                    turn,
                    ..FIRST_CAMERA
                },
                is_story: true,
                orbiting: true,
                save_png: matches!(deg, 90 | 180),
            });
            cases.push(AuditCase {
                name: format!("story-settled-{deg:03}"),
                room: story_room,
                camera: StackCamera {
                    turn,
                    ..FIRST_CAMERA
                },
                is_story: true,
                orbiting: false,
                save_png: false,
            });
        }

        let mut totals = [0usize; 7];
        let mut total_pin_blocks = 0usize;
        let mut worst_frames: Vec<(usize, String, [usize; 7])> = Vec::new();
        let mut failing_details: Vec<String> = Vec::new();

        println!(
            "{:<22} {:>4} {:>4} {:>4} {:>4} {:>4} {:>4} {:>4} | {:>5} (pinBlk)",
            "CASE", "a:CO", "b:NT", "c:CD", "d:PN", "e:GR", "f:TG", "g:FL", "TOTAL"
        );
        for case in &cases {
            let frame = build_frame(
                &FrameInput {
                    scene: &picture.scene,
                    words: &picture.words,
                    camera: case.camera,
                    colors: &colors,
                    size: case.room,
                    t: 30.0,
                    reduce_motion: true,
                    pointer: None,
                    press: None,
                    follow: [None; 3],
                    mode: PartsMode {
                        screens: &picture.screens,
                        general: picture.general,
                        tab_focus: case.is_story.then_some(&story_focus),
                        orbiting: case.orbiting,
                        ..Default::default()
                    },
                },
                &measure,
            );

            let audit = audit_frame(&frame, case.room, &measure);
            let c = audit.counts();
            for i in 0..7 {
                totals[i] += c[i];
            }
            total_pin_blocks += audit.d_pin_block_overlap.len();
            let tot = audit.total_defects();
            if tot > 0 {
                worst_frames.push((tot, case.name.clone(), c));
                for (cat, msg) in audit.all_messages().into_iter().take(8) {
                    failing_details.push(format!("[{}] {}: {}", case.name, cat, msg));
                }
            }
            println!(
                "{:<22} {:>4} {:>4} {:>4} {:>4} {:>4} {:>4} {:>4} | {:>5} ({})",
                case.name,
                c[0],
                c[1],
                c[2],
                c[3],
                c[4],
                c[5],
                c[6],
                tot,
                audit.d_pin_block_overlap.len()
            );

            if let Some(ref dir) = png_dir {
                if case.save_png {
                    let svg = to_svg(&frame.ops, case.room.0, case.room.1, colors.canvas, &fonts);
                    let (_, png) = write_svg_and_png(dir, &case.name, &svg);
                    if let Some(p) = png {
                        println!("  -> PNG: {}", p.display());
                    }
                }
            }
        }

        let grand_total: usize = totals.iter().sum();
        println!("--------------------------------------------------------------------");
        println!(
            "{:<22} {:>4} {:>4} {:>4} {:>4} {:>4} {:>4} {:>4} | {:>5} ({})",
            "TOTAL",
            totals[0],
            totals[1],
            totals[2],
            totals[3],
            totals[4],
            totals[5],
            totals[6],
            grand_total,
            total_pin_blocks
        );

        worst_frames.sort_by_key(|a| std::cmp::Reverse(a.0));
        println!("\nWORST FRAMES:");
        for (tot, name, c) in worst_frames.iter().take(12) {
            println!(
                "  {name:<22} total={tot:>3}  [a={} b={} c={} d={} e={} f={} g={}]",
                c[0], c[1], c[2], c[3], c[4], c[5], c[6]
            );
        }

        println!("\nSAMPLE VIOLATIONS (first 60):");
        for line in failing_details.iter().take(60) {
            println!("  {line}");
        }

        let _ = std::fs::remove_dir_all(&scratch);

        if strict {
            assert_eq!(
                grand_total, 0,
                "QA v0.3.1 strict audit found {grand_total} defects across {} cases (totals={totals:?})",
                cases.len()
            );
            assert_eq!(
                total_pin_blocks, 0,
                "QA v0.3.1 strict audit found {total_pin_blocks} pin-vs-3D-block overlaps"
            );
        }
    }
}
