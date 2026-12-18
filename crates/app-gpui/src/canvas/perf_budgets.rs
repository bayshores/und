//! Gate 2 pure-data frame and draw-op budget tests (issue #604).
//!
//! These tests run purely in memory with zero disk I/O, zero git subprocesses,
//! and no GPUI window so they stay deterministic and well under 250ms in CI.

use std::cell::{Cell, RefCell};
use std::collections::HashSet;

use gpui::{point, size, Bounds, FontWeight};
use und_core::layout_parts::{
    BlockRef, BlockRole, BlockSize, Box3, GroundSide, PartsBlock, PartsBridge, PartsGround,
    PartsScene, PartsSlab, SlabRef,
};
use und_core::parts::PartKind;
use und_core::requests::CodePlace;

use crate::canvas::parts_frame::{
    build_frame, DrawOp, FrameInput, FrameView, Measure, PartsColors, PartsMode, PartsWords,
    Target, Thing, FIRST_CAMERA,
};
use crate::canvas::parts_paint::count_visible_ops;
use crate::canvas::parts_tray::{
    block_content, block_rows, inside_ops, tray_box, BlockCode, CodeColors, NO_BUTTONS,
};
use crate::canvas::stack::StackCamera;
use crate::canvas::ways_lines::{
    add_lines, place_anew_count, reset_place_anew_count, LinesInput, WayLine,
};
use crate::theme::ThemeTokens;

/// Deterministic, zero-disk-I/O `Measure` wrapper that counts total calls and
/// unique `(text, size, weight, mono)` keys.
struct CountingMeasure {
    calls: Cell<usize>,
    unique: RefCell<HashSet<(String, u32, u16, bool)>>,
}

impl CountingMeasure {
    fn new() -> Self {
        Self {
            calls: Cell::new(0),
            unique: RefCell::new(HashSet::new()),
        }
    }

    fn reset(&self) {
        self.calls.set(0);
        self.unique.borrow_mut().clear();
    }

    fn total_calls(&self) -> usize {
        self.calls.get()
    }

    fn unique_keys(&self) -> usize {
        self.unique.borrow().len()
    }
}

impl Measure for CountingMeasure {
    fn width(&self, text: &str, font_size: f32, weight: FontWeight, mono: bool) -> f32 {
        self.calls.set(self.calls.get() + 1);
        self.unique.borrow_mut().insert((
            text.to_string(),
            font_size.to_bits(),
            weight.0 as u16,
            mono,
        ));
        let factor = if mono { 0.6 } else { 0.56 };
        text.chars().count() as f32 * font_size * factor
    }
}

/// Builds a deterministic in-memory `PartsScene` + `PartsWords` with
/// `grounds * slabs_per_ground * blocks_per_slab` blocks (default 4 * 5 * 10 = 200).
fn synthetic_scene(
    grounds_count: usize,
    slabs_per_ground: usize,
    blocks_per_slab: usize,
) -> (PartsScene, PartsWords) {
    let mut grounds = Vec::with_capacity(grounds_count);
    let mut ground_names = Vec::with_capacity(grounds_count);
    let mut ground_kinds = Vec::with_capacity(grounds_count);
    let mut file_names = Vec::with_capacity(grounds_count);
    let mut file_ids = Vec::with_capacity(grounds_count);
    let mut block_names = Vec::with_capacity(grounds_count);

    let mut next_node = 1usize;
    let block_w = 24.0_f32;
    let block_d = 18.0_f32;
    let block_gap = 6.0_f32;
    let slab_pad = 8.0_f32;
    let slab_w = blocks_per_slab as f32 * (block_w + block_gap) + slab_pad * 2.0;
    let slab_d = block_d + slab_pad * 2.0;
    let ground_w = slab_w + 24.0;
    let ground_d = slabs_per_ground as f32 * (slab_d + 12.0) + 24.0;

    for g in 0..grounds_count {
        let side = if g == 0 {
            GroundSide::Sends
        } else {
            GroundSide::Answers
        };
        let kind = if g == 0 {
            PartKind::WebApp
        } else {
            PartKind::Server
        };
        let gx = if g == 0 {
            0.0
        } else {
            (g - 1) as f32 * (ground_w + 32.0)
        };
        let gz = if g == 0 { 0.0 } else { ground_d + 70.0 };

        let mut slabs = Vec::with_capacity(slabs_per_ground);
        let mut g_files = Vec::with_capacity(slabs_per_ground);
        let mut g_file_ids = Vec::with_capacity(slabs_per_ground);
        let mut g_blocks = Vec::with_capacity(slabs_per_ground);

        for s in 0..slabs_per_ground {
            let file_node = next_node;
            next_node += 1;
            let sx = gx + 12.0;
            let sz = gz + 12.0 + s as f32 * (slab_d + 12.0);
            let mut blocks = Vec::with_capacity(blocks_per_slab);
            let mut s_block_names = Vec::with_capacity(blocks_per_slab);
            for b in 0..blocks_per_slab {
                let node = next_node;
                next_node += 1;
                let bx = sx + slab_pad + b as f32 * (block_w + block_gap);
                let bz = sz + slab_pad;
                let h = 14.0 + ((g + s + b) % 4) as f32 * 5.0;
                blocks.push(PartsBlock {
                    node,
                    role: BlockRole::Used,
                    lines: 42,
                    size: BlockSize::Medium,
                    starts: g == 0 && s == 0 && b == 0,
                    requests: usize::from(b == 0),
                    marks: Vec::new(),
                    area: Box3 {
                        x: bx,
                        y: 12.0,
                        z: bz,
                        width: block_w,
                        height: h,
                        depth: block_d,
                    },
                });
                s_block_names.push(format!("fn_{g}_{s}_{b}"));
            }
            slabs.push(PartsSlab {
                file: file_node,
                row: s,
                blocks,
                left_out_functions: 0,
                drawn: true,
                side,
                area: Box3 {
                    x: sx,
                    y: 6.0,
                    z: sz,
                    width: slab_w,
                    height: 6.0,
                    depth: slab_d,
                },
            });
            g_files.push(format!("mod_{g}_{s}.rs"));
            g_file_ids.push(format!("src/part_{g}/mod_{s}.rs"));
            g_blocks.push(s_block_names);
        }

        grounds.push(PartsGround {
            part: g,
            kind,
            name: format!("part {g}"),
            side,
            slabs,
            quiet_files: 0,
            left_out_functions: 0,
            feature: None,
            area: Box3 {
                x: gx,
                y: 0.0,
                z: gz,
                width: ground_w,
                height: 6.0,
                depth: ground_d,
            },
        });
        ground_names.push(format!("service {g}"));
        ground_kinds.push(kind);
        file_names.push(g_files);
        file_ids.push(g_file_ids);
        block_names.push(g_blocks);
    }

    let mut bridges = Vec::new();
    let mut tags = Vec::new();
    if grounds_count >= 2 {
        for i in 0..4usize.min(blocks_per_slab) {
            let from_block = BlockRef {
                ground: 0,
                slab: 0,
                block: i,
            };
            let to_block = BlockRef {
                ground: 1,
                slab: 0,
                block: i,
            };
            let from_area = grounds[0].slabs[0].blocks[i].area;
            let to_area = grounds[1].slabs[0].blocks[i].area;
            bridges.push(PartsBridge {
                method: Some("POST".to_string()),
                path: format!("/api/item/{i}"),
                from: CodePlace {
                    part: 0,
                    file: grounds[0].slabs[0].file,
                    function: Some(grounds[0].slabs[0].blocks[i].node),
                    line: 10 + i as u32,
                },
                to: CodePlace {
                    part: 1,
                    file: grounds[1].slabs[0].file,
                    function: Some(grounds[1].slabs[0].blocks[i].node),
                    line: 20 + i as u32,
                },
                from_slab: SlabRef { ground: 0, slab: 0 },
                from_block: Some(from_block),
                to_block,
                area: Box3 {
                    x: from_area.x + from_area.width * 0.5 - 3.0,
                    y: 8.0,
                    z: from_area.z + from_area.depth,
                    width: 6.0,
                    height: 3.0,
                    depth: (to_area.z - (from_area.z + from_area.depth)).max(10.0),
                },
            });
            tags.push(format!("POST /api/item/{i}"));
        }
    }

    let scene = PartsScene {
        grounds,
        bridges,
        left_out_bridges: 0,
        other_requests: 0,
        left_out_features: 0,
    };
    let words = PartsWords {
        project: "synthetic-budget".to_string(),
        grounds: ground_names,
        kinds: ground_kinds,
        files: file_names,
        file_ids,
        blocks: block_names,
        tags,
        start: None,
        warning: None,
    };
    (scene, words)
}

#[test]
fn parts_build_frame_measure_ratio_stays_tight() {
    let (scene, words) = synthetic_scene(4, 5, 10);
    let theme = ThemeTokens::static_noir();
    let colors = PartsColors::of(&theme);
    let measure = CountingMeasure::new();

    // Selecting a block exercises `block_key_spot`, note wrapping, and tags.
    let selected_block = Target::Block(BlockRef {
        ground: 0,
        slab: 0,
        block: 0,
    });
    let frame = build_frame(
        &FrameInput {
            scene: &scene,
            words: &words,
            camera: FIRST_CAMERA,
            colors: &colors,
            size: (1424.0, 838.0),
            t: 30.0,
            reduce_motion: true,
            pointer: None,
            press: None,
            follow: [None; 3],
            mode: PartsMode {
                can_follow: true,
                selected: Some(selected_block),
                ..PartsMode::default()
            },
        },
        &measure,
    );

    assert!(!frame.ops.is_empty(), "frame produced draw ops");
    let calls = measure.total_calls();
    let unique = measure.unique_keys();
    assert!(unique > 0, "at least some strings were measured");
    assert!(
        calls <= unique.saturating_mul(2),
        "Measure::width call ratio blew up: {calls} calls for {unique} unique keys (expected <= 2x)"
    );
    assert!(
        calls < 600,
        "200-block frame called Measure::width {calls} times (budget < 600)"
    );
}

#[test]
fn way_lines_cache_hits_across_20_pan_and_zoom_steps() {
    let (scene, words) = synthetic_scene(2, 3, 4);
    let theme = ThemeTokens::static_noir();
    let colors = PartsColors::of(&theme);
    let measure = CountingMeasure::new();
    let room = (1424.0_f32, 838.0_f32);

    let lines = vec![
        WayLine {
            feature: 0,
            lead: true,
            stops: vec![
                BlockRef {
                    ground: 0,
                    slab: 0,
                    block: 0,
                },
                BlockRef {
                    ground: 1,
                    slab: 0,
                    block: 0,
                },
                BlockRef {
                    ground: 1,
                    slab: 1,
                    block: 2,
                },
            ],
            walk_stops: vec![0, 1, 2],
            segments: vec![(0, 1), (1, 2)],
        },
        WayLine {
            feature: 1,
            lead: false,
            stops: vec![
                BlockRef {
                    ground: 0,
                    slab: 1,
                    block: 1,
                },
                BlockRef {
                    ground: 1,
                    slab: 2,
                    block: 3,
                },
            ],
            walk_stops: vec![0, 1],
            segments: vec![(0, 1)],
        },
    ];

    reset_place_anew_count();
    for step in 0..20 {
        let camera = StackCamera {
            pan_x: (step as f32 - 10.0) * 35.0,
            pan_y: (step as f32 - 5.0) * 22.0,
            zoom: 0.75 + step as f32 * 0.12,
            ..FIRST_CAMERA
        };
        let view = FrameView::framed(&scene, camera, room, false, None).expect("framed view");
        let mut ops = vec![DrawOp::Text {
            text: words.grounds[0].clone(),
            at: point(80.0, 80.0),
            size: 16.0,
            line_height: 22.0,
            color: colors.text,
            weight: FontWeight::BOLD,
            mono: false,
            halo: None,
            what: Thing::GroundName(0),
        }];
        let input = LinesInput {
            scene: &scene,
            view: &view,
            lines: &lines,
            colors: &colors,
            t: 30.0,
            reduce_motion: true,
            walked: None,
            selected: None,
            lights: None,
        };
        add_lines(&mut ops, &input, &measure);
    }

    assert_eq!(
        place_anew_count(),
        1,
        "way-lines router must hit cache across all 20 pan/zoom steps"
    );

    // Orbiting changes the projection orientation and cleanly recomputes routes.
    let orbited = StackCamera {
        turn: FIRST_CAMERA.turn + 0.35,
        ..FIRST_CAMERA
    };
    let view = FrameView::framed(&scene, orbited, room, false, None).expect("orbited view");
    let mut ops = Vec::new();
    add_lines(
        &mut ops,
        &LinesInput {
            scene: &scene,
            view: &view,
            lines: &lines,
            colors: &colors,
            t: 30.0,
            reduce_motion: true,
            walked: None,
            selected: None,
            lights: None,
        },
        &measure,
    );
    assert_eq!(
        place_anew_count(),
        2,
        "orbiting camera must invalidate route cache"
    );
}

#[test]
fn code_tray_emits_one_styled_line_per_visible_row() {
    let mut source = String::new();
    for i in 0..400 {
        source.push_str(&format!(
            "pub fn process_item_{i}(input: &str, count: usize) -> Result<String, MyError> {{ /* note {i} */ Ok(format!(\"ok-{{}}\", input)) }}\n"
        ));
    }
    let block_code = BlockCode::of(
        BlockRef {
            ground: 0,
            slab: 0,
            block: 0,
        },
        "src/worker.rs",
        &source,
        Some(1),
        Some(400),
    );
    assert_eq!(block_code.code.len(), 400);

    let theme = ThemeTokens::static_noir();
    let colors = PartsColors::of(&theme);
    let code_colors = CodeColors::of(&theme);
    let measure = CountingMeasure::new();
    let room = (1424.0_f32, 838.0_f32);
    let expected_rows = block_rows(room);

    // Warm once, then measure steady-state scroll/paint frame.
    let _ = block_content(&block_code, 0, room, &colors, &measure);
    measure.reset();

    let content = block_content(&block_code, 10, room, &colors, &measure);
    let content_measures = measure.total_calls();
    assert!(
        content_measures <= 16,
        "block_content measured {content_measures} times on 400-line file (must stay O(1), not O(400))"
    );
    assert_eq!(content.lines.len(), expected_rows);

    let r = tray_box(content.width, content.height, room);
    let ops = inside_ops(
        r,
        NO_BUTTONS,
        &content,
        1.0,
        &colors,
        &code_colors,
        &measure,
    );

    let styled_rows = ops
        .iter()
        .filter(|op| {
            matches!(
                op,
                DrawOp::StyledLine {
                    what: Thing::PanelCode,
                    ..
                }
            )
        })
        .count();
    let non_number_text_code_ops = ops
        .iter()
        .filter(|op| {
            matches!(
                op,
                DrawOp::Text {
                    text,
                    what: Thing::PanelCode,
                    ..
                } if !text.chars().all(|c| c.is_ascii_digit())
            )
        })
        .count();

    assert_eq!(
        styled_rows, expected_rows,
        "code tray must emit exactly one DrawOp::StyledLine per visible row"
    );
    assert_eq!(
        non_number_text_code_ops, 0,
        "code tray must not emit per-token DrawOp::Text ops for code lines"
    );
}

#[test]
fn conservative_viewport_culling_reduces_painted_ops_when_zoomed_in() {
    let (scene, words) = synthetic_scene(4, 5, 10);
    let theme = ThemeTokens::static_noir();
    let colors = PartsColors::of(&theme);
    let measure = CountingMeasure::new();
    let room = (1424.0_f32, 838.0_f32);
    let viewport = Bounds {
        origin: point(0.0, 0.0),
        size: size(room.0, room.1),
    };
    let origin = point(0.0, 0.0);

    let full_frame = build_frame(
        &FrameInput {
            scene: &scene,
            words: &words,
            camera: FIRST_CAMERA,
            colors: &colors,
            size: room,
            t: 30.0,
            reduce_motion: true,
            pointer: None,
            press: None,
            follow: [None; 3],
            mode: PartsMode::default(),
        },
        &measure,
    );
    let full_visible = count_visible_ops(&full_frame.ops, origin, viewport);
    assert!(
        full_visible * 100 >= full_frame.ops.len() * 80,
        "at zoom=1.0 nearly all ops must stay visible ({full_visible}/{})",
        full_frame.ops.len()
    );

    // Zoom 4x and pan far into one corner of the 200-block scene.
    let zoomed_camera = StackCamera {
        zoom: 4.0,
        pan_x: 1800.0,
        pan_y: 1200.0,
        ..FIRST_CAMERA
    };
    let zoomed_frame = build_frame(
        &FrameInput {
            scene: &scene,
            words: &words,
            camera: zoomed_camera,
            colors: &colors,
            size: room,
            t: 30.0,
            reduce_motion: true,
            pointer: None,
            press: None,
            follow: [None; 3],
            mode: PartsMode::default(),
        },
        &measure,
    );
    let zoomed_visible = count_visible_ops(&zoomed_frame.ops, origin, viewport);
    assert!(
        zoomed_visible * 100 < zoomed_frame.ops.len() * 45,
        "zoomed-in corner view must cull most offscreen ops: {zoomed_visible}/{} remained visible",
        zoomed_frame.ops.len()
    );
}

fn synthetic_heavy_visuals(
    scene: &PartsScene,
    plot_count: usize,
    table_count: usize,
) -> Vec<crate::canvas::screens::LoadedScreen> {
    use crate::canvas::screens::{LoadedScreen, ScreenImage};
    use und_core::screens::{ArtifactKind, Source, TableSnapshot};

    let mut nodes: Vec<usize> = Vec::new();
    for g in &scene.grounds {
        for s in &g.slabs {
            for b in &s.blocks {
                nodes.push(b.node);
            }
        }
    }
    let mut rgba = vec![0u8; 160 * 100 * 4];
    for chunk in rgba.as_chunks_mut::<4>().0 {
        *chunk = [60, 120, 200, 255];
    }
    let sample_img = ScreenImage::from_rgba(160, 100, rgba).expect("sample img");
    let sample_table = TableSnapshot {
        headers: vec![
            "city".to_string(),
            "population".to_string(),
            "median_age".to_string(),
            "avg_income".to_string(),
            "growth_pct".to_string(),
            "region".to_string(),
        ],
        rows: (0..12)
            .map(|r| {
                vec![
                    format!("San Diego Sector {r}"),
                    format!("{}", 125_000 + r * 4321),
                    format!("{:.1}", 31.2 + r as f32 * 0.7),
                    format!("${}", 78_000 + r * 1900),
                    format!("{:.2}%", 2.1 + r as f32 * 0.35),
                    format!("West-{r}"),
                ]
            })
            .collect(),
        total_rows: 1200,
        total_cols: 6,
        caption: Some("summary stats".to_string()),
    };

    let mut out = Vec::with_capacity(plot_count + table_count);
    let mut id = 1i64;
    for i in 0..plot_count {
        let node = nodes[i % nodes.len()];
        out.push(LoadedScreen {
            id,
            node,
            fallback_node: None,
            target_id: format!("notebooks/analysis.ipynb#plot_cell_{i}"),
            file: "notebooks/analysis.ipynb".to_string(),
            function_name: format!("plot_cell_{i}"),
            place: format!("analysis.ipynb · cell {}", i + 1),
            label: Some(format!("plot {i}")),
            source: Source::Project,
            kind: ArtifactKind::Plot,
            caption: Some(format!("distribution chart for metric {i}")),
            cell_ref: Some(format!("cell:{i}")),
            start_line: None,
            end_line: None,
            out_of_date: false,
            image: Some(sample_img.clone()),
            table: None,
        });
        id += 1;
    }
    for i in 0..table_count {
        let node = nodes[(plot_count + i) % nodes.len()];
        out.push(LoadedScreen {
            id,
            node,
            fallback_node: None,
            target_id: format!("notebooks/analysis.ipynb#table_cell_{i}"),
            file: "notebooks/analysis.ipynb".to_string(),
            function_name: format!("table_cell_{i}"),
            place: format!("analysis.ipynb · cell {}", plot_count + i + 1),
            label: Some(format!("table {i}")),
            source: Source::Project,
            kind: ArtifactKind::Table,
            caption: Some(format!("summary dataframe table {i}")),
            cell_ref: Some(format!("cell:{}", plot_count + i)),
            start_line: None,
            end_line: None,
            out_of_date: false,
            image: None,
            table: Some(sample_table.clone()),
        });
        id += 1;
    }
    out
}

fn p95_ms(mut samples: Vec<f64>) -> (f64, f64, f64) {
    samples.sort_by(|a, b| a.total_cmp(b));
    let p50 = samples[samples.len() / 2];
    let p95 = samples[((samples.len() - 1) as f64 * 0.95).round() as usize];
    let max = *samples.last().unwrap_or(&0.0);
    (p50, p95, max)
}

/// Gate 2A: Permanent CI frame-build budget on a heavy 300-block codebase
/// across 30 simulated 3D camera orbit-drag frames (zero disk I/O).
#[test]
fn heavy_300_block_orbit_drag_frame_budget() {
    use std::time::Instant;

    let (scene, words) = synthetic_scene(4, 15, 5);
    let block_count: usize = scene
        .grounds
        .iter()
        .flat_map(|g| &g.slabs)
        .map(|s| s.blocks.len())
        .sum();
    assert_eq!(block_count, 300);

    let theme = ThemeTokens::static_noir();
    let colors = PartsColors::of(&theme);
    let measure = CountingMeasure::new();
    let room = (1424.0_f32, 838.0_f32);

    // Warm 1 frame so allocator/caches settle.
    let _ = build_frame(
        &FrameInput {
            scene: &scene,
            words: &words,
            camera: FIRST_CAMERA,
            colors: &colors,
            size: room,
            t: 30.0,
            reduce_motion: true,
            pointer: Some(point(500.0, 400.0)),
            press: None,
            follow: [None; 3],
            mode: PartsMode {
                orbiting: true,
                ..PartsMode::default()
            },
        },
        &measure,
    );

    let mut times_ms = Vec::with_capacity(30);
    for step in 0..30 {
        let camera = StackCamera {
            turn: FIRST_CAMERA.turn + step as f32 * 0.04,
            tilt: FIRST_CAMERA.tilt + (step as f32 * 0.1).sin() * 0.03,
            ..FIRST_CAMERA
        };
        measure.reset();
        let started = Instant::now();
        let frame = build_frame(
            &FrameInput {
                scene: &scene,
                words: &words,
                camera,
                colors: &colors,
                size: room,
                t: 30.0,
                reduce_motion: true,
                pointer: Some(point(500.0 + step as f32 * 4.0, 400.0)),
                press: None,
                follow: [None; 3],
                mode: PartsMode {
                    orbiting: true,
                    ..PartsMode::default()
                },
            },
            &measure,
        );
        times_ms.push(started.elapsed().as_secs_f64() * 1000.0);
        assert!(
            frame.ops.len() > 300,
            "300-block scene must emit full geometry"
        );
    }

    let (p50, p95, max) = p95_ms(times_ms);
    let budget_ms = if cfg!(debug_assertions) { 80.0 } else { 4.0 };
    assert!(
        p95 < budget_ms,
        "300-block 30-frame orbit p95={p95:.2}ms (p50={p50:.2}ms max={max:.2}ms) exceeded budget < {budget_ms:.1}ms"
    );
}

/// Gate 2B: Permanent CI frame-build budget on a multi-visual data-science
/// notebook scene (57 visuals: 24 PNG plots + 33 DataFrame tables, matching
/// real `cogs108`) across 30 simulated 3D orbit-drag frames.
#[test]
fn heavy_multi_visual_notebook_orbit_drag_frame_budget() {
    use std::time::Instant;

    let (scene, words) = synthetic_scene(4, 5, 5);
    let visuals = synthetic_heavy_visuals(&scene, 24, 33);
    assert_eq!(visuals.len(), 57);

    let theme = ThemeTokens::static_noir();
    let colors = PartsColors::of(&theme);
    let measure = CountingMeasure::new();
    let room = (1424.0_f32, 838.0_f32);

    // Warm 1 frame.
    let warm = build_frame(
        &FrameInput {
            scene: &scene,
            words: &words,
            camera: FIRST_CAMERA,
            colors: &colors,
            size: room,
            t: 30.0,
            reduce_motion: true,
            pointer: Some(point(500.0, 400.0)),
            press: None,
            follow: [None; 3],
            mode: PartsMode {
                orbiting: true,
                screens: &visuals,
                ..PartsMode::default()
            },
        },
        &measure,
    );
    let screen_hits = warm
        .hits
        .iter()
        .filter(|h| matches!(h.target, Target::Screen(_)))
        .count();
    assert!(
        screen_hits >= 4,
        "expected multiple placed visual cards on 57-visual scene, got {screen_hits}"
    );

    let mut times_ms = Vec::with_capacity(30);
    for step in 0..30 {
        let camera = StackCamera {
            turn: FIRST_CAMERA.turn + step as f32 * 0.04,
            tilt: FIRST_CAMERA.tilt + (step as f32 * 0.1).sin() * 0.03,
            ..FIRST_CAMERA
        };
        measure.reset();
        let started = Instant::now();
        let frame = build_frame(
            &FrameInput {
                scene: &scene,
                words: &words,
                camera,
                colors: &colors,
                size: room,
                t: 30.0,
                reduce_motion: true,
                pointer: Some(point(500.0 + step as f32 * 4.0, 400.0)),
                press: None,
                follow: [None; 3],
                mode: PartsMode {
                    orbiting: true,
                    screens: &visuals,
                    ..PartsMode::default()
                },
            },
            &measure,
        );
        times_ms.push(started.elapsed().as_secs_f64() * 1000.0);
        assert!(!frame.ops.is_empty());
    }

    let (p50, p95, max) = p95_ms(times_ms);
    let budget_ms = if cfg!(debug_assertions) { 80.0 } else { 4.0 };
    assert!(
        p95 < budget_ms,
        "57-visual notebook 30-frame orbit p95={p95:.2}ms (p50={p50:.2}ms max={max:.2}ms) exceeded budget < {budget_ms:.1}ms"
    );
}

#[test]
#[ignore = "profiling report across real fixtures, synthetic heavy scenes, and local cogs108"]
fn baseline_profile_heavy_scenes() {
    use crate::canvas::parts::{PartsPicture, PartsState};
    use std::path::PathBuf;
    use std::time::Instant;
    use und_core::scan::scan_with_shelf;
    use und_core::screens::Shelf;
    use und_core::store::Store;
    use und_core::view::GraphIndex;
    use und_core::ScanOptions;

    let theme = ThemeTokens::static_noir();
    let colors = PartsColors::of(&theme);
    let measure = CountingMeasure::new();
    let room = (1424.0_f32, 838.0_f32);
    let rounds = 30usize;

    // 1. Synthetic 400-block scene (4 grounds x 10 slabs x 10 blocks), 0 visuals, 30 orbit frames.
    {
        let (scene, words) = synthetic_scene(4, 10, 10);
        let mut times = Vec::with_capacity(rounds);
        let mut ops_len = 0;
        for step in 0..rounds {
            let camera = StackCamera {
                turn: FIRST_CAMERA.turn + step as f32 * 0.04,
                tilt: FIRST_CAMERA.tilt + (step as f32 * 0.1).sin() * 0.03,
                ..FIRST_CAMERA
            };
            measure.reset();
            let t0 = Instant::now();
            let frame = build_frame(
                &FrameInput {
                    scene: &scene,
                    words: &words,
                    camera,
                    colors: &colors,
                    size: room,
                    t: 30.0,
                    reduce_motion: true,
                    pointer: Some(point(500.0 + step as f32 * 5.0, 400.0)),
                    press: None,
                    follow: [None; 3],
                    mode: PartsMode {
                        orbiting: true,
                        ..PartsMode::default()
                    },
                },
                &measure,
            );
            times.push(t0.elapsed().as_secs_f64() * 1000.0);
            ops_len = frame.ops.len();
        }
        let (p50, p95, max) = p95_ms(times);
        eprintln!(
            "[PROFILE] synth-400-blocks (0 visuals): p50={p50:.2}ms p95={p95:.2}ms max={max:.2}ms ops={ops_len} measure={}",
            measure.total_calls()
        );
    }

    // 2. Synthetic 100-block + 57 visuals (24 plots + 33 tables), 30 orbit frames.
    {
        let (scene, words) = synthetic_scene(4, 5, 5);
        let visuals = synthetic_heavy_visuals(&scene, 24, 33);
        let mut times = Vec::with_capacity(rounds);
        let mut ops_len = 0;
        for step in 0..rounds {
            let camera = StackCamera {
                turn: FIRST_CAMERA.turn + step as f32 * 0.04,
                tilt: FIRST_CAMERA.tilt + (step as f32 * 0.1).sin() * 0.03,
                ..FIRST_CAMERA
            };
            measure.reset();
            let t0 = Instant::now();
            let frame = build_frame(
                &FrameInput {
                    scene: &scene,
                    words: &words,
                    camera,
                    colors: &colors,
                    size: room,
                    t: 30.0,
                    reduce_motion: true,
                    pointer: Some(point(500.0 + step as f32 * 5.0, 400.0)),
                    press: None,
                    follow: [None; 3],
                    mode: PartsMode {
                        orbiting: true,
                        screens: &visuals,
                        ..PartsMode::default()
                    },
                },
                &measure,
            );
            times.push(t0.elapsed().as_secs_f64() * 1000.0);
            ops_len = frame.ops.len();
        }
        let (p50, p95, max) = p95_ms(times);
        eprintln!(
            "[PROFILE] synth-100-blocks + 57 visuals (24 plots, 33 tables): p50={p50:.2}ms p95={p95:.2}ms max={max:.2}ms ops={ops_len} measure={}",
            measure.total_calls()
        );
    }

    // 3. Synthetic 300-block + 57 visuals across 15 distinct blocks, 30 orbit frames.
    {
        let (scene, words) = synthetic_scene(4, 15, 5);
        let visuals = synthetic_heavy_visuals(&scene, 24, 33);
        let mut times = Vec::with_capacity(rounds);
        let mut ops_len = 0;
        for step in 0..rounds {
            let camera = StackCamera {
                turn: FIRST_CAMERA.turn + step as f32 * 0.04,
                ..FIRST_CAMERA
            };
            measure.reset();
            let t0 = Instant::now();
            let frame = build_frame(
                &FrameInput {
                    scene: &scene,
                    words: &words,
                    camera,
                    colors: &colors,
                    size: room,
                    t: 30.0,
                    reduce_motion: true,
                    pointer: None,
                    press: None,
                    follow: [None; 3],
                    mode: PartsMode {
                        orbiting: true,
                        screens: &visuals,
                        ..PartsMode::default()
                    },
                },
                &measure,
            );
            times.push(t0.elapsed().as_secs_f64() * 1000.0);
            ops_len = frame.ops.len();
        }
        let (p50, p95, max) = p95_ms(times);
        eprintln!(
            "[PROFILE] synth-300-blocks + 57 visuals: p50={p50:.2}ms p95={p95:.2}ms max={max:.2}ms ops={ops_len} measure={}",
            measure.total_calls()
        );
    }

    // 4. Real fixtures + real cogs108 with Shelf::for_db (so auto-extracted visuals ACTUALLY LOAD!).
    let repo = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let tmp = std::env::temp_dir().join(format!("und-perf-profile-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).unwrap();

    let mut targets = vec![
        ("webapp", repo.join("fixtures/webapp")),
        ("notebook-ds", repo.join("fixtures/notebook-ds")),
    ];
    if let Some(extra) = std::env::var_os("UND_PERF_EXTRA_REPO") {
        let path = PathBuf::from(extra);
        if path.exists() {
            targets.push(("extra-repo", path));
        }
    }

    for (name, root) in targets {
        let dir = tmp.join(name);
        std::fs::create_dir_all(&dir).unwrap();
        let db = dir.join("graph.db");
        let shelf = Shelf::at(&dir.join("shelf"));
        let t_scan = Instant::now();
        let report = scan_with_shelf(
            &ScanOptions {
                root: root.clone(),
                db_path: Some(db.clone()),
                force: true,
            },
            &shelf,
        )
        .expect("scan succeeds");
        let scan_ms = t_scan.elapsed().as_secs_f64() * 1000.0;
        let store = Store::open(&report.db_path).unwrap();
        let index = GraphIndex::new(store.load_graph().unwrap());
        let t_load = Instant::now();
        let Some(picture) =
            PartsPicture::from_store_with_shelf(&index, &store, name, &root, Some(&shelf))
        else {
            eprintln!("[PROFILE] {name}: no parts picture");
            continue;
        };
        let load_ms = t_load.elapsed().as_secs_f64() * 1000.0;
        let active = crate::canvas::screens::active_screens(&picture.scene, &picture.screens);
        let plots = picture.screens.iter().filter(|s| !s.is_table()).count();
        let tables = picture.screens.iter().filter(|s| s.is_table()).count();
        let blocks: usize = picture
            .scene
            .grounds
            .iter()
            .flat_map(|g| &g.slabs)
            .map(|s| s.blocks.len())
            .sum();

        let mut state = PartsState::new();
        state.open(&root, Some(picture.clone()));
        let mode_now = state.mode_now();
        let (scene, words) = mode_now.scene(&picture);
        let mut times = Vec::with_capacity(rounds);
        let mut ops_len = 0;
        for step in 0..rounds {
            let camera = StackCamera {
                turn: FIRST_CAMERA.turn + step as f32 * 0.04,
                ..FIRST_CAMERA
            };
            measure.reset();
            let t0 = Instant::now();
            let frame = build_frame(
                &FrameInput {
                    scene,
                    words,
                    camera,
                    colors: &colors,
                    size: room,
                    t: 30.0,
                    reduce_motion: true,
                    pointer: Some(point(500.0, 400.0)),
                    press: None,
                    follow: [None; 3],
                    mode: mode_now.with(&picture, room.0, true),
                },
                &measure,
            );
            times.push(t0.elapsed().as_secs_f64() * 1000.0);
            ops_len = frame.ops.len();
        }
        let (p50, p95, max) = p95_ms(times);
        eprintln!(
            "[PROFILE] {name}: scan={scan_ms:.0}ms load={load_ms:.0}ms blocks={blocks} screens={} (plots={plots} tables={tables} active={}) | p50={p50:.2}ms p95={p95:.2}ms max={max:.2}ms ops={ops_len} measure={}",
            picture.screens.len(),
            active.len(),
            measure.total_calls()
        );
    }

    let _ = std::fs::remove_dir_all(&tmp);
}
