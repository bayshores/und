//! Gate 2 pure-data frame and draw-op budget tests (issue #604).
//!
//! These tests run purely in memory with zero disk I/O, zero git subprocesses,
//! and no GPUI window so they stay deterministic and well under 250ms in CI.

mod profile;

use gpui::{point, size, Bounds, FontWeight};
use und_core::layout_parts::BlockRef;

use crate::canvas::parts_frame::{
    build_frame, DrawOp, FrameInput, FrameView, PartsColors, PartsMode, Target, Thing, FIRST_CAMERA,
};
use crate::canvas::parts_paint::count_visible_ops;
use crate::canvas::parts_tray::{
    block_content, block_rows, inside_ops, tray_box, BlockCode, CodeColors, NO_BUTTONS,
};
use crate::canvas::stack::StackCamera;
use crate::canvas::ways_lines::{
    add_lines, place_anew_count, reset_place_anew_count, LinesInput, WayLine,
};
use crate::qa::perf_fixtures::{
    bench_orbit_frames, synthetic_heavy_visuals, synthetic_scene, CountingMeasure, OrbitBenchParams,
};
use crate::theme::ThemeTokens;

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

/// Gate 2A: Permanent CI frame-build budget on a heavy 300-block codebase
/// across 30 simulated 3D camera orbit-drag frames (zero disk I/O).
#[test]
fn heavy_300_block_orbit_drag_frame_budget() {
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
    let stats = bench_orbit_frames(&scene, &words, &colors, OrbitBenchParams::default(), || {
        PartsMode {
            orbiting: true,
            ..PartsMode::default()
        }
    });
    assert!(
        stats.min_ops > 300,
        "300-block scene must emit full geometry (min_ops={})",
        stats.min_ops
    );
    assert!(
        stats.last_measure_calls < 2_000,
        "300-block orbit frame called Measure::width {} times (budget < 2000)",
        stats.last_measure_calls
    );
    let (p50_budget_ms, p95_budget_ms) = if cfg!(debug_assertions) {
        (120.0, 500.0)
    } else {
        (4.0, 16.0)
    };
    assert!(
        stats.p50_ms < p50_budget_ms && stats.p95_ms < p95_budget_ms,
        "300-block 30-frame orbit p50={:.2}ms (budget < {p50_budget_ms:.1}ms) p95={:.2}ms (budget < {p95_budget_ms:.1}ms, max={:.2}ms)",
        stats.p50_ms,
        stats.p95_ms,
        stats.max_ms
    );
}

/// Gate 2B: Permanent CI frame-build budget on a multi-visual data-science
/// notebook scene (57 visuals: 24 PNG plots + 33 DataFrame tables) across
/// 30 simulated 3D orbit-drag frames.
#[test]
fn heavy_multi_visual_notebook_orbit_drag_frame_budget() {
    let (scene, words) = synthetic_scene(4, 5, 5);
    let visuals = synthetic_heavy_visuals(&scene, 24, 33);
    assert_eq!(visuals.len(), 57);

    let theme = ThemeTokens::static_noir();
    let colors = PartsColors::of(&theme);
    let measure = CountingMeasure::new();
    let room = (1424.0_f32, 838.0_f32);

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

    let stats = bench_orbit_frames(
        &scene,
        &words,
        &colors,
        OrbitBenchParams {
            warm_frame: false,
            ..OrbitBenchParams::default()
        },
        || PartsMode {
            orbiting: true,
            screens: &visuals,
            ..PartsMode::default()
        },
    );
    assert!(stats.min_ops > 0);
    assert!(
        stats.last_measure_calls < 2_000,
        "57-visual orbit frame called Measure::width {} times (budget < 2000)",
        stats.last_measure_calls
    );
    let (p50_budget_ms, p95_budget_ms) = if cfg!(debug_assertions) {
        (120.0, 500.0)
    } else {
        (4.0, 16.0)
    };
    assert!(
        stats.p50_ms < p50_budget_ms && stats.p95_ms < p95_budget_ms,
        "57-visual notebook 30-frame orbit p50={:.2}ms (budget < {p50_budget_ms:.1}ms) p95={:.2}ms (budget < {p95_budget_ms:.1}ms, max={:.2}ms)",
        stats.p50_ms,
        stats.p95_ms,
        stats.max_ms
    );
}
