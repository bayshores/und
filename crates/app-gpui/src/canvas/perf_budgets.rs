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
