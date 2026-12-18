//! Opt-in (`#[ignore]`) profiling report across synthetic heavy scenes,
//! real fixtures, and an optional `UND_PERF_EXTRA_REPO` checkout.

use std::path::PathBuf;
use std::time::Instant;

use und_core::scan::scan_with_shelf;
use und_core::screens::Shelf;
use und_core::store::Store;
use und_core::view::GraphIndex;
use und_core::ScanOptions;

use crate::canvas::parts::{PartsPicture, PartsState};
use crate::canvas::parts_frame::{PartsColors, PartsMode};
use crate::qa::harness::{repo_root, TempDir};
use crate::qa::perf_fixtures::{
    bench_orbit_frames, synthetic_heavy_visuals, synthetic_scene, OrbitBenchParams,
};
use crate::theme::ThemeTokens;

struct SynthScenario {
    label: &'static str,
    grounds: usize,
    slabs: usize,
    blocks: usize,
    plots: usize,
    tables: usize,
    with_pointer: bool,
    with_tilt: bool,
}

#[test]
#[ignore = "profiling report across real fixtures, synthetic heavy scenes, and optional UND_PERF_EXTRA_REPO"]
fn baseline_profile_heavy_scenes() {
    let theme = ThemeTokens::static_noir();
    let colors = PartsColors::of(&theme);
    let room = (1424.0_f32, 838.0_f32);

    let synth_scenarios = [
        SynthScenario {
            label: "synth-400-blocks (0 visuals)",
            grounds: 4,
            slabs: 10,
            blocks: 10,
            plots: 0,
            tables: 0,
            with_pointer: true,
            with_tilt: true,
        },
        SynthScenario {
            label: "synth-100-blocks + 57 visuals (24 plots, 33 tables)",
            grounds: 4,
            slabs: 5,
            blocks: 5,
            plots: 24,
            tables: 33,
            with_pointer: true,
            with_tilt: true,
        },
        SynthScenario {
            label: "synth-300-blocks + 57 visuals",
            grounds: 4,
            slabs: 15,
            blocks: 5,
            plots: 24,
            tables: 33,
            with_pointer: false,
            with_tilt: false,
        },
    ];

    for scenario in &synth_scenarios {
        let (scene, words) = synthetic_scene(scenario.grounds, scenario.slabs, scenario.blocks);
        let visuals = if scenario.plots + scenario.tables > 0 {
            synthetic_heavy_visuals(&scene, scenario.plots, scenario.tables)
        } else {
            Vec::new()
        };
        let stats = bench_orbit_frames(
            &scene,
            &words,
            &colors,
            OrbitBenchParams {
                room,
                rounds: 30,
                with_pointer: scenario.with_pointer,
                with_tilt: scenario.with_tilt,
                warm_frame: false,
            },
            || PartsMode {
                orbiting: true,
                screens: &visuals,
                ..PartsMode::default()
            },
        );
        eprintln!(
            "[PROFILE] {}: p50={:.2}ms p95={:.2}ms max={:.2}ms ops={} measure={}",
            scenario.label,
            stats.p50_ms,
            stats.p95_ms,
            stats.max_ms,
            stats.last_ops,
            stats.last_measure_calls
        );
    }

    let repo = repo_root();
    let tmp = TempDir::new("perf", "profile");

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
        let dir = tmp.path().join(name);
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
        let stats = bench_orbit_frames(
            scene,
            words,
            &colors,
            OrbitBenchParams {
                room,
                rounds: 30,
                with_pointer: true,
                with_tilt: false,
                warm_frame: false,
            },
            || mode_now.with(&picture, room.0, true),
        );
        eprintln!(
            "[PROFILE] {name}: scan={scan_ms:.0}ms load={load_ms:.0}ms blocks={blocks} screens={} (plots={plots} tables={tables} active={}) | p50={:.2}ms p95={:.2}ms max={:.2}ms ops={} measure={}",
            picture.screens.len(),
            active.len(),
            stats.p50_ms,
            stats.p95_ms,
            stats.max_ms,
            stats.last_ops,
            stats.last_measure_calls
        );
    }
}
