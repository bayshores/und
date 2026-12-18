//! Shared deterministic in-memory 3D scene, visual artifact, and orbit-benchmark
//! fixtures for Gate 2 (`canvas/perf_budgets`) and Gate 3 (`perf_window_tests`).

#![allow(dead_code)]

use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::time::Instant;

use gpui::{point, FontWeight};
use und_core::layout_parts::{
    BlockRef, BlockRole, BlockSize, Box3, GroundSide, PartsBlock, PartsBridge, PartsGround,
    PartsScene, PartsSlab, SlabRef,
};
use und_core::parts::PartKind;
use und_core::requests::{CodePlace, Requests};
use und_core::screens::{ArtifactKind, Source, TableSnapshot};

use crate::canvas::parts::PartsPicture;
use crate::canvas::parts_frame::{
    build_frame, FrameInput, Measure, PartsColors, PartsMode, PartsWords, FIRST_CAMERA,
};
use crate::canvas::screens::{LoadedScreen, ScreenImage};
use crate::canvas::stack::StackCamera;

/// Deterministic, zero-disk-I/O `Measure` wrapper that counts total calls and
/// unique `(text, size, weight, mono)` keys.
pub(crate) struct CountingMeasure {
    calls: Cell<usize>,
    unique: RefCell<HashSet<(String, u32, u16, bool)>>,
}

impl CountingMeasure {
    pub(crate) fn new() -> Self {
        Self {
            calls: Cell::new(0),
            unique: RefCell::new(HashSet::new()),
        }
    }

    pub(crate) fn reset(&self) {
        self.calls.set(0);
        self.unique.borrow_mut().clear();
    }

    pub(crate) fn total_calls(&self) -> usize {
        self.calls.get()
    }

    pub(crate) fn unique_keys(&self) -> usize {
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
/// `grounds_count * slabs_per_ground * blocks_per_slab` blocks.
pub(crate) fn synthetic_scene(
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

/// Builds a deterministic solid-color `160x100` `ScreenImage` without disk I/O.
pub(crate) fn sample_plot_image(rgba_pixel: [u8; 4]) -> ScreenImage {
    let mut rgba = vec![0u8; 160 * 100 * 4];
    for chunk in rgba.as_chunks_mut::<4>().0 {
        *chunk = rgba_pixel;
    }
    ScreenImage::from_rgba(160, 100, rgba).expect("sample plot rgba")
}

/// Builds a synthetic `TableSnapshot` with `rows x cols` deterministic cells.
pub(crate) fn sample_table(rows: usize, cols: usize, caption: &str) -> TableSnapshot {
    let headers: Vec<String> = (0..cols).map(|c| format!("metric_{c}")).collect();
    let table_rows: Vec<Vec<String>> = (0..rows)
        .map(|r| {
            (0..cols)
                .map(|c| {
                    if c == 0 {
                        format!("group_{r:02}")
                    } else {
                        format!("{:.2}", (r * cols + c) as f32 * 1.37)
                    }
                })
                .collect()
        })
        .collect();
    TableSnapshot {
        headers,
        rows: table_rows,
        total_rows: 1200,
        total_cols: cols,
        caption: Some(caption.to_string()),
    }
}

/// Builds `plot_count` PNG plots and `table_count` DataFrame tables distributed
/// across all blocks in `scene`.
pub(crate) fn synthetic_heavy_visuals(
    scene: &PartsScene,
    plot_count: usize,
    table_count: usize,
) -> Vec<LoadedScreen> {
    let mut nodes: Vec<usize> = Vec::new();
    for g in &scene.grounds {
        for s in &g.slabs {
            for b in &s.blocks {
                nodes.push(b.node);
            }
        }
    }
    let sample_img = sample_plot_image([60, 120, 200, 255]);
    let table = sample_table(12, 6, "summary stats");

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
            table: Some(table.clone()),
        });
        id += 1;
    }
    out
}

/// Builds a tiny deterministic in-memory `PartsPicture` with 2 grounds and 4
/// blocks, optionally including a live request bridge between them.
pub(crate) fn synthetic_parts_picture(with_bridges: bool) -> PartsPicture {
    let make_block = |node: usize, x: f32, z: f32, starts: bool, requests: usize| PartsBlock {
        node,
        role: BlockRole::Used,
        lines: 32,
        size: BlockSize::Medium,
        starts,
        requests,
        marks: Vec::new(),
        area: Box3 {
            x,
            y: 12.0,
            z,
            width: 24.0,
            height: 16.0,
            depth: 18.0,
        },
    };

    let web_ground = PartsGround {
        part: 0,
        kind: PartKind::WebApp,
        name: "web app".to_string(),
        side: GroundSide::Sends,
        slabs: vec![PartsSlab {
            file: 1,
            row: 0,
            blocks: vec![
                make_block(2, 20.0, 20.0, true, usize::from(with_bridges)),
                make_block(3, 52.0, 20.0, false, 0),
            ],
            left_out_functions: 0,
            drawn: true,
            side: GroundSide::Sends,
            area: Box3 {
                x: 12.0,
                y: 6.0,
                z: 12.0,
                width: 80.0,
                height: 6.0,
                depth: 34.0,
            },
        }],
        quiet_files: 0,
        left_out_functions: 0,
        feature: None,
        area: Box3 {
            x: 0.0,
            y: 0.0,
            z: 0.0,
            width: 104.0,
            height: 6.0,
            depth: 58.0,
        },
    };

    let server_ground = PartsGround {
        part: 1,
        kind: PartKind::Server,
        name: "server".to_string(),
        side: GroundSide::Answers,
        slabs: vec![PartsSlab {
            file: 4,
            row: 0,
            blocks: vec![
                make_block(5, 20.0, 140.0, false, 0),
                make_block(6, 52.0, 140.0, false, 0),
            ],
            left_out_functions: 0,
            drawn: true,
            side: GroundSide::Answers,
            area: Box3 {
                x: 12.0,
                y: 6.0,
                z: 132.0,
                width: 80.0,
                height: 6.0,
                depth: 34.0,
            },
        }],
        quiet_files: 0,
        left_out_functions: 0,
        feature: None,
        area: Box3 {
            x: 0.0,
            y: 0.0,
            z: 120.0,
            width: 104.0,
            height: 6.0,
            depth: 58.0,
        },
    };

    let bridges = if with_bridges {
        vec![PartsBridge {
            from: CodePlace {
                part: 0,
                file: 1,
                function: Some(2),
                line: 10,
            },
            to: CodePlace {
                part: 1,
                file: 4,
                function: Some(5),
                line: 20,
            },
            from_slab: SlabRef { ground: 0, slab: 0 },
            from_block: Some(BlockRef {
                ground: 0,
                slab: 0,
                block: 0,
            }),
            to_block: BlockRef {
                ground: 1,
                slab: 0,
                block: 0,
            },
            method: Some("POST".to_string()),
            path: "/items".to_string(),
            area: Box3 {
                x: 29.0,
                y: 8.0,
                z: 38.0,
                width: 6.0,
                height: 3.0,
                depth: 102.0,
            },
        }]
    } else {
        Vec::new()
    };

    let tags = if with_bridges {
        vec!["POST /items".to_string()]
    } else {
        Vec::new()
    };

    let scene = PartsScene {
        grounds: vec![web_ground, server_ground],
        bridges,
        left_out_bridges: 0,
        other_requests: 0,
        left_out_features: 0,
    };
    let words = PartsWords {
        project: "perf-synth".to_string(),
        grounds: vec!["web app".to_string(), "server".to_string()],
        kinds: vec![PartKind::WebApp, PartKind::Server],
        files: vec![vec!["app.ts".to_string()], vec!["api.rs".to_string()]],
        file_ids: vec![
            vec!["src/app/app.ts".to_string()],
            vec!["src/core/api.rs".to_string()],
        ],
        blocks: vec![
            vec![vec!["load".to_string(), "render".to_string()]],
            vec![vec!["create_item".to_string(), "save_item".to_string()]],
        ],
        tags,
        start: None,
        warning: None,
    };

    PartsPicture {
        ways: vec![None; scene.bridges.len()],
        scene,
        words,
        requests: Requests {
            requests: Vec::new(),
            unused_routes: Vec::new(),
        },
        features: None,
        commands: None,
        foreign: false,
        from_folder: None,
        screens: Vec::new(),
        has_app: true,
        general: false,
        stopped_missing: Vec::new(),
    }
}

/// Builds a synthetic `PartsPicture` populated with both a PNG plot (id `101`)
/// and a DataFrame `TableSnapshot` (id `102`, `40x16` when `with_large_table`).
pub(crate) fn synthetic_notebook_picture(with_large_table: bool) -> PartsPicture {
    let mut pic = synthetic_parts_picture(false);
    let img = sample_plot_image([55, 130, 210, 255]);
    let (rows, cols) = if with_large_table { (40, 16) } else { (8, 6) };
    let table = sample_table(rows, cols, "cleaned cohort metrics");

    pic.screens = vec![
        LoadedScreen {
            id: 101,
            node: 2,
            fallback_node: Some(1),
            target_id: "src/app/app.ts#load".to_string(),
            file: "src/app/app.ts".to_string(),
            start_line: Some(1),
            end_line: Some(20),
            function_name: "load".to_string(),
            place: "analysis.ipynb · cell 2".to_string(),
            kind: ArtifactKind::Plot,
            source: Source::NotebookOutput,
            caption: Some("distribution of cohort scores".to_string()),
            cell_ref: Some("cell:1:0".to_string()),
            label: None,
            out_of_date: false,
            image: Some(img),
            table: None,
        },
        LoadedScreen {
            id: 102,
            node: 5,
            fallback_node: Some(4),
            target_id: "src/core/api.rs#create_item".to_string(),
            file: "src/core/api.rs".to_string(),
            start_line: Some(1),
            end_line: Some(20),
            function_name: "create_item".to_string(),
            place: "analysis.ipynb · cell 5".to_string(),
            kind: ArtifactKind::Table,
            source: Source::NotebookOutput,
            caption: Some("summary dataframe table".to_string()),
            cell_ref: Some("cell:4:0".to_string()),
            label: None,
            out_of_date: false,
            image: None,
            table: Some(table),
        },
    ];
    pic
}

pub(crate) fn p95_ms(mut samples: Vec<f64>) -> (f64, f64, f64) {
    samples.sort_by(|a, b| a.total_cmp(b));
    let p50 = samples[samples.len() / 2];
    let p95 = samples[((samples.len() - 1) as f64 * 0.95).round() as usize];
    let max = *samples.last().unwrap_or(&0.0);
    (p50, p95, max)
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct OrbitBenchParams {
    pub(crate) room: (f32, f32),
    pub(crate) rounds: usize,
    pub(crate) with_pointer: bool,
    pub(crate) with_tilt: bool,
    pub(crate) warm_frame: bool,
}

impl Default for OrbitBenchParams {
    fn default() -> Self {
        Self {
            room: (1424.0, 838.0),
            rounds: 30,
            with_pointer: true,
            with_tilt: true,
            warm_frame: true,
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct OrbitBenchStats {
    pub(crate) p50_ms: f64,
    pub(crate) p95_ms: f64,
    pub(crate) max_ms: f64,
    pub(crate) min_ops: usize,
    pub(crate) last_ops: usize,
    pub(crate) last_measure_calls: usize,
}

/// Runs `params.rounds` simulated 3D camera orbit-drag frames through
/// `build_frame` and returns latency percentiles and draw-op/measure counts.
pub(crate) fn bench_orbit_frames<'a>(
    scene: &'a PartsScene,
    words: &'a PartsWords,
    colors: &'a PartsColors,
    params: OrbitBenchParams,
    make_mode: impl Fn() -> PartsMode<'a>,
) -> OrbitBenchStats {
    let measure = CountingMeasure::new();
    if params.warm_frame {
        let _ = build_frame(
            &FrameInput {
                scene,
                words,
                camera: FIRST_CAMERA,
                colors,
                size: params.room,
                t: 30.0,
                reduce_motion: true,
                pointer: params.with_pointer.then_some(point(500.0, 400.0)),
                press: None,
                follow: [None; 3],
                mode: make_mode(),
            },
            &measure,
        );
    }

    let mut times_ms = Vec::with_capacity(params.rounds);
    let mut min_ops = usize::MAX;
    let mut last_ops = 0usize;
    for step in 0..params.rounds {
        let camera = StackCamera {
            turn: FIRST_CAMERA.turn + step as f32 * 0.04,
            tilt: if params.with_tilt {
                FIRST_CAMERA.tilt + (step as f32 * 0.1).sin() * 0.03
            } else {
                FIRST_CAMERA.tilt
            },
            ..FIRST_CAMERA
        };
        measure.reset();
        let started = Instant::now();
        let frame = build_frame(
            &FrameInput {
                scene,
                words,
                camera,
                colors,
                size: params.room,
                t: 30.0,
                reduce_motion: true,
                pointer: params
                    .with_pointer
                    .then_some(point(500.0 + step as f32 * 4.0, 400.0)),
                press: None,
                follow: [None; 3],
                mode: make_mode(),
            },
            &measure,
        );
        times_ms.push(started.elapsed().as_secs_f64() * 1000.0);
        last_ops = frame.ops.len();
        min_ops = min_ops.min(last_ops);
    }

    let (p50_ms, p95_ms, max_ms) = p95_ms(times_ms);
    OrbitBenchStats {
        p50_ms,
        p95_ms,
        max_ms,
        min_ops: if params.rounds == 0 { 0 } else { min_ops },
        last_ops,
        last_measure_calls: measure.total_calls(),
    }
}
