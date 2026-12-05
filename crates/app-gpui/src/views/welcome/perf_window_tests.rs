//! Gate 3 headless GPUI performance budget tests (issue #606).
//!
//! All tests run 100% headlessly via `#[gpui::test]` (`TestAppContext` /
//! `VisualTestContext`) on tiny synthetic in-memory fixtures with zero `git`
//! subprocesses and zero desktop windows so the entire Gate 3 suite finishes
//! well under the CI budget (`< 2.5s`).

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use gpui::{
    point, px, size, Entity, Modifiers, ScrollDelta, ScrollWheelEvent, TestAppContext, TouchPhase,
    VisualTestContext,
};
use und_core::impact::{AffectedFile, ChangeStatus, ChangedFile, Impact};
use und_core::layout_parts::{
    BlockRef, BlockRole, BlockSize, Box3, GroundSide, PartsBlock, PartsBridge, PartsGround,
    PartsScene, PartsSlab, SlabRef,
};
use und_core::model::{Confidence, Edge, EdgeKind, Graph, Node, NodeKind};
use und_core::parts::PartKind;
use und_core::requests::{CodePlace, Requests};
use und_core::view::GraphIndex;

use super::*;
use crate::canvas::parts::PartsPicture;
use crate::canvas::parts_frame::PartsWords;
use crate::config::TestConfigFolder;
use crate::perf_counters;
use crate::state::{ActiveTab, LaunchOverrides, ProjectState, RepoPreferencesStore};
use crate::theme::{AppSettings, ThemeMode, ThemeStore};

/// Builds a synthetic multi-folder in-memory `Graph` with `file_count` files
/// and layered `Imports` edges so Territory shelves, Stack floors, and Outline
/// rows all populate deterministically without touching disk or running `git`.
fn synthetic_graph(tag: &str, file_count: usize) -> Graph {
    let folders = ["src/app", "src/ui", "src/data", "src/core"];
    let mut nodes = Vec::with_capacity(folders.len() + file_count);
    let mut edges = Vec::with_capacity(file_count * 2);

    for folder in folders {
        nodes.push(Node {
            id: format!("{folder}/"),
            kind: NodeKind::Module,
            subkind: None,
            name: folder.rsplit('/').next().unwrap_or(folder).to_string(),
            path: None,
            start_line: None,
            end_line: None,
            parent: None,
            exported: false,
            signature: None,
            doc: None,
            summary: None,
            loc: None,
            body_hash: None,
        });
    }

    let mut file_ids = Vec::with_capacity(file_count);
    for i in 0..file_count {
        let folder = folders[i % folders.len()];
        let id = format!("{folder}/{tag}_{i:03}.rs");
        let name = format!("{tag}_{i:03}.rs");
        nodes.push(Node {
            id: id.clone(),
            kind: NodeKind::File,
            subkind: Some("rust".to_string()),
            name,
            path: Some(id.clone()),
            start_line: Some(1),
            end_line: Some(80),
            parent: Some(format!("{folder}/")),
            exported: true,
            signature: None,
            doc: Some(format!("Synthetic module {i} for headless perf testing.")),
            summary: None,
            loc: Some(80),
            body_hash: None,
        });
        edges.push(Edge {
            src: format!("{folder}/"),
            dst: id.clone(),
            kind: EdgeKind::Contains,
            confidence: Confidence::Exact,
            line: None,
        });
        file_ids.push(id);
    }

    // Add layered import edges so files span multiple Territory shelves and
    // Stack floors (top-level entry points -> middle callers -> shared core).
    for i in 0..file_count {
        if i + 4 < file_count {
            edges.push(Edge {
                src: file_ids[i].clone(),
                dst: file_ids[i + 4].clone(),
                kind: EdgeKind::Imports,
                confidence: Confidence::Exact,
                line: Some(1),
            });
        }
        if i % 3 == 0 && i + 1 < file_count {
            edges.push(Edge {
                src: file_ids[i].clone(),
                dst: file_ids[i + 1].clone(),
                kind: EdgeKind::Imports,
                confidence: Confidence::Exact,
                line: Some(2),
            });
        }
    }

    Graph {
        nodes,
        edges,
        ..Graph::default()
    }
}

/// Builds a tiny deterministic in-memory `PartsPicture` with 2 grounds and 4
/// blocks, optionally including a live request bridge between them.
fn synthetic_parts_picture(with_bridges: bool) -> PartsPicture {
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
        let from_block = BlockRef {
            ground: 0,
            slab: 0,
            block: 0,
        };
        let to_block = BlockRef {
            ground: 1,
            slab: 0,
            block: 0,
        };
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
            from_block: Some(from_block),
            to_block,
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

/// Builds a synthetic in-memory `Impact` with `changed_count` changed files so
/// Changes virtualization can be verified without calling `git`.
fn synthetic_impact(tag: &str, changed_count: usize) -> Impact {
    let folders = ["src/app", "src/ui", "src/data", "src/core"];
    let changed = (0..changed_count)
        .map(|i| {
            let folder = folders[i % folders.len()];
            ChangedFile {
                path: format!("{folder}/{tag}_{i:03}.rs"),
                status: if i % 5 == 0 {
                    ChangeStatus::Added
                } else {
                    ChangeStatus::Modified
                },
                layer: None,
                in_map: true,
                symbols: Vec::new(),
                whole_file: false,
                added_lines: 6,
                deleted_lines: 2,
                diff_hunks: Vec::new(),
            }
        })
        .collect();

    let affected = (0..10)
        .map(|i| AffectedFile {
            path: format!("src/ui/{tag}_{:03}.rs", i + 20),
            layer: None,
            symbols: Vec::new(),
            uses: Vec::new(),
            imports: vec![format!("src/app/{tag}_{i:03}.rs")],
        })
        .collect();

    let tests = (0..8)
        .map(|i| format!("crates/core/tests/{tag}_test_{i}.rs"))
        .collect();

    Impact {
        since: "HEAD".to_string(),
        changed,
        affected,
        tests,
    }
}

/// Opens a headless 1440x900 `ShellWindow` on the Welcome screen with zero disk
/// scans or `git` calls.
fn open_shell_window(
    less_motion: bool,
    cx: &mut TestAppContext,
) -> (Entity<ShellWindow>, &mut VisualTestContext) {
    cx.update(|cx| {
        let _ = crate::assets::load_bundled_fonts(cx);
        let settings = AppSettings {
            less_motion,
            ..AppSettings::default()
        };
        cx.set_global(ThemeStore::new(settings, ThemeMode::Dark, false));
        crate::register_menus(cx);
    });
    let (window, cx) = cx.add_window_view(|window, cx| {
        ShellWindow::new(None, false, LaunchOverrides::default(), window, cx)
    });
    cx.update(|window, _| window.activate_window());
    cx.simulate_resize(size(px(1440.0), px(900.0)));
    cx.run_until_parked();
    (window, cx)
}

/// Attaches a purely in-memory synthetic `ProjectState` to `ShellWindow`.
fn attach_synthetic_project(
    window: &Entity<ShellWindow>,
    cx: &mut VisualTestContext,
    tag: &str,
    file_count: usize,
    parts_picture: Option<PartsPicture>,
    map_flat: bool,
    active_tab: ActiveTab,
) {
    let graph = synthetic_graph(tag, file_count);
    let node_count = graph.nodes.len();
    let edge_count = graph.edges.len();
    let index = Arc::new(GraphIndex::new(graph));
    let overview = index.overview();
    let root = PathBuf::from(format!("/virtual/perf-synth-{tag}"));
    let mut prefs = RepoPreferencesStore::default();
    let overrides = LaunchOverrides {
        initial_tab: Some(active_tab),
        ..LaunchOverrides::default()
    };
    let state = ProjectState::new(
        root.clone(),
        format!("perf-{tag}"),
        index,
        overview,
        node_count,
        edge_count,
        1,
        &mut prefs,
        &overrides,
    );

    window.update(cx, |view, cx| {
        view.parts.open(&root, parts_picture);
        view.map_flat = map_flat;
        view.ways_in = None;
        view.make_yours = None;
        view.agent_screen = None;
        view.parts_code_sheet = false;
        view.cached_proof = None;
        view.cached_diff_proof = None;
        view.changes_list_cache.invalidate();
        view.visual_camera = state.camera;
        view.last_target_camera = state.camera;
        view.camera_tween = None;
        view.snap_territory_camera = false;
        view.welcome_tick_pending = false;
        view.search_caret_pending = false;
        view.prev_tab = active_tab;
        view.project = Some(state);
        cx.notify();
    });
    cx.run_until_parked();
}

/// Advances both `TestDispatcher` and `crate::clock` with forced refreshes so
/// finite entrance animations settle before measuring idle behavior.
fn settle_entrance_animations(cx: &mut VisualTestContext) {
    for _ in 0..16 {
        cx.update(|window, _| window.refresh());
        cx.executor().advance_clock(Duration::from_millis(200));
        crate::clock::advance(Duration::from_millis(200));
        cx.run_until_parked();
    }
}

/// Advances both clocks for `total` WITHOUT calling `window.refresh()`, so any
/// frame request or root render comes strictly from app-scheduled timers/loops.
fn advance_idle_without_refresh(cx: &mut VisualTestContext, total: Duration) {
    let step = Duration::from_millis(50);
    let mut elapsed = Duration::ZERO;
    while elapsed < total {
        cx.executor().advance_clock(step);
        crate::clock::advance(step);
        cx.run_until_parked();
        elapsed += step;
    }
}

fn assert_zero_idle_for_2s(cx: &mut VisualTestContext, label: &str) {
    // Let any in-flight one-shot timer scheduled before deactivation drain once.
    advance_idle_without_refresh(cx, Duration::from_millis(120));
    perf_counters::reset();
    advance_idle_without_refresh(cx, Duration::from_secs(2));
    let snap = perf_counters::snapshot();
    assert_eq!(
        snap.next_frame_requests, 0,
        "{label}: expected 0 idle next_frame_requests over 2s, got {snap:?}"
    );
    assert_eq!(
        snap.root_renders, 0,
        "{label}: expected 0 idle root_renders over 2s, got {snap:?}"
    );
}

/// Gate 3 Test 1: Zero idle frame ticks and zero idle root renders across
/// Welcome, Parts Map, Territory Map, and Search Modal when inactive, under
/// `less_motion`, and in active settled idle states.
#[gpui::test]
fn perf_zero_idle_ticks_and_zero_idle_root_renders(cx: &mut TestAppContext) {
    let _config = TestConfigFolder::new();

    // --- A. Inactive window (`less_motion = false`) ---
    {
        let (window, cx) = open_shell_window(false, cx);
        assert!(
            cx.update(|window, _| window.is_window_active()),
            "test window should start active before deactivation"
        );
        settle_entrance_animations(cx);
        cx.deactivate_window();
        assert!(
            !cx.update(|window, _| window.is_window_active()),
            "test window should report inactive after deactivate_window()"
        );
        // One render after deactivation so views observe `is_window_active() == false`.
        cx.update(|window, _| window.refresh());
        cx.run_until_parked();

        assert_zero_idle_for_2s(cx, "Welcome (inactive)");

        // Parts Map (with live request bridge) while inactive.
        attach_synthetic_project(
            &window,
            cx,
            "idle-inactive",
            12,
            Some(synthetic_parts_picture(true)),
            false,
            ActiveTab::Map,
        );
        assert!(window.read_with(cx, |view, _| view.shows_parts()));
        settle_entrance_animations(cx);
        assert_zero_idle_for_2s(cx, "Parts Map with bridges (inactive)");

        // Territory Map while inactive.
        window.update(cx, |view, cx| {
            let root = view.project.as_ref().unwrap().root.clone();
            view.parts.open(&root, None);
            view.map_flat = true;
            cx.notify();
        });
        settle_entrance_animations(cx);
        assert!(window.read_with(cx, |view, _| view.map_flat && !view.shows_parts()));
        assert_zero_idle_for_2s(cx, "Territory Map (inactive)");

        // Search Modal while inactive.
        window.update_in(cx, |view, window, cx| {
            view.open_search(window, cx);
        });
        settle_entrance_animations(cx);
        assert!(window.read_with(cx, |view, _| view.project.as_ref().unwrap().search_open));
        assert_zero_idle_for_2s(cx, "Search Modal (inactive)");
    }

    // --- B. Active window under `less_motion = true` ---
    {
        let (window, cx) = open_shell_window(true, cx);
        settle_entrance_animations(cx);
        assert_zero_idle_for_2s(cx, "Welcome (active, less_motion)");

        attach_synthetic_project(
            &window,
            cx,
            "idle-less",
            12,
            Some(synthetic_parts_picture(true)),
            false,
            ActiveTab::Map,
        );
        settle_entrance_animations(cx);
        assert_zero_idle_for_2s(cx, "Parts Map with bridges (active, less_motion)");

        window.update(cx, |view, cx| {
            let root = view.project.as_ref().unwrap().root.clone();
            view.parts.open(&root, None);
            view.map_flat = true;
            cx.notify();
        });
        settle_entrance_animations(cx);
        assert_zero_idle_for_2s(cx, "Territory Map (active, less_motion)");

        window.update_in(cx, |view, window, cx| {
            view.open_search(window, cx);
        });
        settle_entrance_animations(cx);
        assert_zero_idle_for_2s(cx, "Search Modal (active, less_motion)");
    }

    // --- C. Active window with `less_motion = false` on settled idle screens ---
    {
        let (window, cx) = open_shell_window(false, cx);
        assert!(cx.update(|window, _| window.is_window_active()));

        // Territory Map (settled active idle).
        attach_synthetic_project(&window, cx, "idle-active", 12, None, true, ActiveTab::Map);
        settle_entrance_animations(cx);
        assert_zero_idle_for_2s(cx, "Territory Map (active idle)");

        // Parts Map with 0 bridges (settled active idle — no bridge-light loop).
        window.update(cx, |view, cx| {
            let root = view.project.as_ref().unwrap().root.clone();
            view.map_flat = false;
            view.parts.open(&root, Some(synthetic_parts_picture(false)));
            cx.notify();
        });
        settle_entrance_animations(cx);
        assert!(window.read_with(cx, |view, _| view.shows_parts()));
        assert_zero_idle_for_2s(cx, "Parts Map 0-bridge (active idle)");

        // Search Modal (active, normal motion): stepped 550ms caret timer must
        // never request 60-120 Hz frames (<= 5 stepped flips over 2s).
        window.update_in(cx, |view, window, cx| {
            view.open_search(window, cx);
        });
        settle_entrance_animations(cx);
        perf_counters::reset();
        advance_idle_without_refresh(cx, Duration::from_secs(2));
        let search_snap = perf_counters::snapshot();
        assert_eq!(
            search_snap.next_frame_requests, 0,
            "Search Modal stepped caret must not call request_next_frame: {search_snap:?}"
        );
        assert!(
            search_snap.root_renders <= 6,
            "Search Modal stepped 550ms caret must render <= 6 times in 2s (not 120-240): {search_snap:?}"
        );
    }
}

/// Gate 3 Test 2: Territory pan/zoom budget (`quads < 100`, 0 `build_territory`
/// rebuilds, 0 `next_frame_requests` for continuous pixel trackpad wheel) plus
/// verification that discrete `ScrollDelta::Lines` still smoothly tweens.
#[gpui::test]
fn perf_territory_pan_zoom_budget_and_discrete_wheel_tween(cx: &mut TestAppContext) {
    let _config = TestConfigFolder::new();
    let (window, cx) = open_shell_window(false, cx);
    perf_counters::reset();
    attach_synthetic_project(&window, cx, "territory-t2", 24, None, true, ActiveTab::Map);

    // Render initial frame and confirm Territory built + painted dot-grid tiles.
    cx.update(|window, _| window.refresh());
    cx.run_until_parked();
    let initial_snap = perf_counters::snapshot();
    assert!(
        initial_snap.build_territory_calls >= 1,
        "initial Territory render should invoke build_territory once: {initial_snap:?}"
    );
    let initial_quads_per_frame = initial_snap.quads / initial_snap.root_renders.max(1);
    assert!(
        initial_snap.quads > 0 && initial_quads_per_frame < 100,
        "initial Territory dot-grid tile draws per frame should be > 0 and < 100 (was 3,240-25,560): {initial_snap:?}"
    );

    let initial_camera = window.read_with(cx, |view, _| view.project.as_ref().unwrap().camera);
    let canvas_center = point(px(640.0), px(450.0));

    // Simulate 5 continuous pixel scroll events (3 pans + 2 zooms).
    perf_counters::reset();
    let pixel_events = [
        (point(px(-28.0), px(-16.0)), Modifiers::none()),
        (point(px(-22.0), px(-14.0)), Modifiers::none()),
        (point(px(18.0), px(-20.0)), Modifiers::none()),
        (point(px(0.0), px(26.0)), Modifiers::command()),
        (point(px(0.0), px(22.0)), Modifiers::command()),
    ];
    for (delta, modifiers) in pixel_events {
        cx.simulate_event(ScrollWheelEvent {
            position: canvas_center,
            delta: ScrollDelta::Pixels(delta),
            modifiers,
            touch_phase: TouchPhase::Moved,
        });
        cx.run_until_parked();
    }

    let pan_zoom_snap = perf_counters::snapshot();
    let after_pixels = window.read_with(cx, |view, _| {
        (
            view.project.as_ref().unwrap().camera,
            view.camera_tween.is_some(),
        )
    });
    assert_ne!(
        after_pixels.0.pan_x, initial_camera.pan_x,
        "pixel scroll events must pan Territory camera"
    );
    assert_ne!(
        after_pixels.0.zoom, initial_camera.zoom,
        "cmd/ctrl pixel scroll events must zoom Territory camera"
    );
    assert!(
        !after_pixels.1,
        "continuous ScrollDelta::Pixels must snap directly without starting a 220ms CameraTween"
    );
    let renders = pan_zoom_snap.root_renders.max(1);
    let quads_per_frame = pan_zoom_snap.quads / renders;
    assert!(
        pan_zoom_snap.quads > 0 && quads_per_frame < 100,
        "Territory dot-grid draws per frame must stay < 100 during pan/zoom (got {quads_per_frame}, snap={pan_zoom_snap:?})"
    );
    assert_eq!(
        pan_zoom_snap.build_territory_calls, 0,
        "build_territory must not re-run during pan/zoom: {pan_zoom_snap:?}"
    );
    assert_eq!(
        pan_zoom_snap.next_frame_requests, 0,
        "continuous pixel wheel pan/zoom must not schedule redundant CameraTween frames: {pan_zoom_snap:?}"
    );

    // Discrete mouse wheel (`ScrollDelta::Lines`) MUST still smoothly tween
    // via `CameraTween` (zero UX regression).
    perf_counters::reset();
    cx.simulate_event(ScrollWheelEvent {
        position: canvas_center,
        delta: ScrollDelta::Lines(point(0.0, 2.0)),
        modifiers: Modifiers::command(),
        touch_phase: TouchPhase::Moved,
    });
    cx.run_until_parked();

    let discrete_snap = perf_counters::snapshot();
    let has_tween = window.read_with(cx, |view, _| view.camera_tween.is_some());
    assert!(
        has_tween,
        "discrete ScrollDelta::Lines must still engage smooth CameraTween"
    );
    assert!(
        discrete_snap.next_frame_requests >= 1,
        "discrete ScrollDelta::Lines must schedule smooth tween frames: {discrete_snap:?}"
    );
    assert_eq!(
        discrete_snap.build_territory_calls, 0,
        "build_territory must stay memoized during discrete wheel zoom: {discrete_snap:?}"
    );
}

/// Gate 3 Test 3: Virtualized Outline (320+ files/blocks) and Changes (220+
/// changed files) build only viewport + overscan rows per render (`< 80`),
/// both initially and after scrolling deep into the list.
#[gpui::test]
fn perf_virtualized_outline_and_changes_list_row_budget(cx: &mut TestAppContext) {
    let _config = TestConfigFolder::new();
    let (window, cx) = open_shell_window(true, cx);
    attach_synthetic_project(
        &window,
        cx,
        "virt-t3",
        320,
        None,
        false, // Stack building mode shows the docked Outline list
        ActiveTab::Map,
    );

    // Populate 220 synthetic changed files on the project without running git.
    window.update(cx, |view, cx| {
        let proj = view.project.as_mut().unwrap();
        proj.changes
            .apply_impact(synthetic_impact("virt-t3", 220), Vec::new());
        cx.notify();
    });
    cx.run_until_parked();

    // --- Part A: Outline list virtualization (320+ entries) ---
    let outline_total = window.read_with(cx, |view, _| view.outline_cache.entries().len());
    assert!(
        outline_total > 300,
        "expected > 300 Outline entries for virtualization test, got {outline_total}"
    );

    perf_counters::reset();
    cx.update(|window, _| window.refresh());
    cx.run_until_parked();
    let outline_top = perf_counters::snapshot();
    assert!(
        outline_top.list_rows_built > 0 && outline_top.list_rows_built < 80,
        "Outline initial render must build < 80 rows for {outline_total} entries (got {outline_top:?})"
    );

    // Scroll deep into the Outline list and render again.
    window.update(cx, |view, cx| {
        view.outline_cache.list_state().scroll_to_reveal_item(200);
        cx.notify();
    });
    cx.run_until_parked();
    perf_counters::reset();
    cx.update(|window, _| window.refresh());
    cx.run_until_parked();
    let outline_scrolled = perf_counters::snapshot();
    assert!(
        outline_scrolled.list_rows_built > 0 && outline_scrolled.list_rows_built < 80,
        "Outline scrolled render must build < 80 rows for {outline_total} entries (got {outline_scrolled:?})"
    );

    // --- Part B: Changes list virtualization (220+ entries) ---
    window.update(cx, |view, cx| {
        let proj = view.project.as_mut().unwrap();
        proj.set_tab(ActiveTab::Changes);
        proj.changes.selected_file = None;
        cx.notify();
    });
    cx.run_until_parked();

    let changes_total = window.read_with(cx, |view, _| view.changes_list_cache.entry_count());
    assert!(
        changes_total > 200,
        "expected > 200 Changes list entries for virtualization test, got {changes_total}"
    );

    perf_counters::reset();
    cx.update(|window, _| window.refresh());
    cx.run_until_parked();
    let changes_top = perf_counters::snapshot();
    assert!(
        changes_top.list_rows_built > 0 && changes_top.list_rows_built < 80,
        "Changes initial render must build < 80 rows for {changes_total} entries (got {changes_top:?})"
    );

    // Scroll deep into the Changes list and render again.
    window.update(cx, |view, cx| {
        view.changes_list_cache
            .list_state_for_test()
            .scroll_to_reveal_item(140);
        cx.notify();
    });
    cx.run_until_parked();
    perf_counters::reset();
    cx.update(|window, _| window.refresh());
    cx.run_until_parked();
    let changes_scrolled = perf_counters::snapshot();
    assert!(
        changes_scrolled.list_rows_built > 0 && changes_scrolled.list_rows_built < 80,
        "Changes scrolled render must build < 80 rows for {changes_total} entries (got {changes_scrolled:?})"
    );
}

/// Builds a synthetic `PartsPicture` populated with both a PNG plot and a
/// realistic `40 x 16` DataFrame `TableSnapshot` visual anchored to its blocks.
fn synthetic_notebook_picture(with_large_table: bool) -> PartsPicture {
    use crate::canvas::screens::{LoadedScreen, ScreenImage};
    use und_core::screens::{ArtifactKind, Source, TableSnapshot};

    let mut pic = synthetic_parts_picture(false);
    let mut rgba = vec![0u8; 160 * 100 * 4];
    for chunk in rgba.as_chunks_mut::<4>().0 {
        *chunk = [55, 130, 210, 255];
    }
    let img = ScreenImage::from_rgba(160, 100, rgba).expect("sample plot rgba");

    let cols = if with_large_table { 16 } else { 6 };
    let rows = if with_large_table { 40 } else { 8 };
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
    let table = TableSnapshot {
        headers,
        rows: table_rows,
        total_rows: 1200,
        total_cols: cols,
        caption: Some("cleaned cohort metrics".to_string()),
    };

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

/// Gate 3 Test 4: Zero idle ticks and zero idle root renders across Map, Story,
/// Quiz, Settings (Themes / Agents / General), Notebook (with plots & tables),
/// and the Agent chooser screen.
#[gpui::test]
fn perf_zero_idle_ticks_across_story_quiz_settings_notebook_and_agent(cx: &mut TestAppContext) {
    let _config = TestConfigFolder::new();
    let (window, cx) = open_shell_window(false, cx);

    // 1. Notebook Map with active plots + DataFrame tables (settled idle).
    attach_synthetic_project(
        &window,
        cx,
        "idle-views",
        12,
        Some(synthetic_notebook_picture(false)),
        false,
        ActiveTab::Map,
    );
    window.update(cx, |view, cx| {
        if let Some(proj) = view.project.take() {
            view.attach_story_views(&proj, cx);
            view.project = Some(proj);
        }
        cx.notify();
    });
    settle_entrance_animations(cx);
    assert_zero_idle_for_2s(cx, "Notebook Map with visuals (active idle)");

    // 2. Full-canvas Story tab (settled idle).
    window.update(cx, |view, cx| {
        view.select_tab(ActiveTab::Story, cx);
    });
    settle_entrance_animations(cx);
    assert_zero_idle_for_2s(cx, "Story tab (active idle)");

    // 3. Quiz tab (settled idle).
    window.update(cx, |view, cx| {
        view.select_tab(ActiveTab::Quiz, cx);
    });
    settle_entrance_animations(cx);
    assert_zero_idle_for_2s(cx, "Quiz tab (active idle)");

    // 4. Settings overlay across Themes, Agents, and General sections (settled idle).
    for (section, name) in [
        (SettingsSection::Themes, "Settings Themes (active idle)"),
        (SettingsSection::Agents, "Settings Agents (active idle)"),
        (SettingsSection::General, "Settings General (active idle)"),
    ] {
        window.update(cx, |view, cx| {
            if !view.themes_open {
                view.open_settings(section, cx);
            } else {
                view.themes_popover.update(cx, |panel, cx| {
                    panel.set_section(section, cx);
                });
                cx.notify();
            }
        });
        settle_entrance_animations(cx);
        assert_zero_idle_for_2s(cx, name);
    }
    window.update(cx, |view, cx| {
        view.themes_open = false;
        view.themes_closing = false;
        cx.notify();
    });
    settle_entrance_animations(cx);

    // 5. Agent chooser screen (active settled idle — previously looped forever at 120Hz!).
    window.update(cx, |view, cx| {
        view.open_agent_screen(cx);
    });
    settle_entrance_animations(cx);
    assert!(window.read_with(cx, |view, _| view.agent_screen.is_some()));
    assert_zero_idle_for_2s(cx, "Agent screen (active idle)");
}

/// Gate 3 Test 5: Sweeping mouse hover across toolbar, Settings, and canvas
/// must NOT trigger unbounded render storms or redundant 3D `build_frame`
/// rebuilds, and Quiz repaints must NEVER re-read disk or re-run tree-sitter.
#[gpui::test]
fn perf_hover_sweep_frame_cache_and_quiz_proof_no_storm(cx: &mut TestAppContext) {
    let _config = TestConfigFolder::new();
    let (window, cx) = open_shell_window(false, cx);

    // Create a tiny real temp source file so Quiz proof highlighting actually runs once.
    let tmp = std::env::temp_dir().join(format!("und-perf-quiz-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(tmp.join("src/app")).unwrap();
    std::fs::write(
        tmp.join("src/app/hover_000.rs"),
        "pub fn entry_point() {\n    let x = 42;\n    println!(\"{x}\");\n}\n",
    )
    .unwrap();

    attach_synthetic_project(
        &window,
        cx,
        "hover",
        12,
        Some(synthetic_notebook_picture(false)),
        false,
        ActiveTab::Map,
    );
    window.update(cx, |view, cx| {
        if let Some(proj) = view.project.as_mut() {
            proj.root = tmp.clone();
        }
        cx.notify();
    });
    settle_entrance_animations(cx);

    // Warm one settled frame so `PartsMemo::cached_frame` is populated.
    cx.update(|window, _| window.refresh());
    cx.run_until_parked();

    // --- A. Toolbar & Settings hover sweep: 0 redundant 3D `build_frame` rebuilds ---
    perf_counters::reset();
    for x in [1120.0_f32, 1210.0, 1295.0, 1380.0, 1295.0, 1210.0, 720.0] {
        cx.simulate_mouse_move(point(px(x), px(26.0)), None, Modifiers::none());
        cx.run_until_parked();
    }
    window.update(cx, |view, cx| {
        view.open_settings(SettingsSection::Themes, cx);
    });
    settle_entrance_animations(cx);
    perf_counters::reset();
    for y in [140.0_f32, 190.0, 240.0, 290.0, 340.0, 390.0] {
        cx.simulate_mouse_move(point(px(1180.0), px(y)), None, Modifiers::none());
        cx.run_until_parked();
    }
    let settings_hover = perf_counters::snapshot();
    assert_eq!(
        settings_hover.build_frame_calls, 0,
        "hovering Settings overlay must hit 3D Frame cache (0 build_frame calls), got {settings_hover:?}"
    );
    assert!(
        settings_hover.root_renders <= 12,
        "hovering 6 Settings positions must not trigger render storm, got {settings_hover:?}"
    );

    window.update(cx, |view, cx| {
        view.themes_open = false;
        view.themes_closing = false;
        cx.notify();
    });
    settle_entrance_animations(cx);

    // --- B. Canvas mouse sweep: bounded renders, no 100-frame glass trail storm ---
    perf_counters::reset();
    for i in 0..25 {
        let x = 220.0 + i as f32 * 10.0;
        let y = 260.0 + (i % 3) as f32 * 6.0;
        cx.simulate_mouse_move(point(px(x), px(y)), None, Modifiers::none());
        cx.run_until_parked();
    }
    let sweep = perf_counters::snapshot();
    assert!(
        sweep.root_renders <= 30,
        "25-step canvas hover sweep must stay bounded (<= 30 renders), got {sweep:?}"
    );
    assert!(
        sweep.next_frame_requests <= 40,
        "25-step canvas hover sweep must not trigger unbounded next_frame storm, got {sweep:?}"
    );

    // --- C. Answered Quiz repaints: 0 disk I/O / tree-sitter re-parses ---
    window.update(cx, |view, cx| {
        view.select_tab(ActiveTab::Quiz, cx);
    });
    settle_entrance_animations(cx);
    window.update(cx, |view, cx| {
        if let Some(proj) = view.project.as_mut() {
            // Answer the first question (if available) to show code proof.
            if let Some(q) = proj.quiz.current_question().cloned() {
                proj.quiz.pick_choice(&proj.index, q.answer);
            }
        }
        cx.notify();
    });
    cx.run_until_parked();

    // First answered render populates the bounded quiz proof cache; subsequent
    // repaints must perform ZERO disk reads and ZERO tree-sitter re-parses.
    perf_counters::reset();
    for _ in 0..5 {
        cx.update(|window, _| window.refresh());
        cx.run_until_parked();
    }
    let quiz_repaints = perf_counters::snapshot();
    assert_eq!(
        quiz_repaints.quiz_proof_builds, 0,
        "answered Quiz repaints must hit proof cache (0 disk reads / tree-sitter parses), got {quiz_repaints:?}"
    );
    assert_eq!(
        quiz_repaints.build_frame_calls, 0,
        "settled Quiz repaints must hit 3D Frame cache (0 build_frame calls), got {quiz_repaints:?}"
    );

    let _ = std::fs::remove_dir_all(&tmp);
}

/// Gate 3 Test 6: Opening & rendering a 40x16 Visual Lightbox DataFrame table
/// (+ code snippet) and full-canvas `story_explained` stay under strict frame-count,
/// latency, cache-hit, and zero-idle budgets.
#[gpui::test]
fn perf_visual_lightbox_table_and_story_explained_budget(cx: &mut TestAppContext) {
    use std::time::Instant;

    let _config = TestConfigFolder::new();
    let (window, cx) = open_shell_window(true, cx);

    let tmp = std::env::temp_dir().join(format!("und-perf-lightbox-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(tmp.join("src/core")).unwrap();
    std::fs::write(
        tmp.join("src/core/api.rs"),
        "pub fn create_item(rows: usize) -> Vec<f64> {\n    (0..rows).map(|i| i as f64 * 1.5).collect()\n}\n",
    )
    .unwrap();

    attach_synthetic_project(
        &window,
        cx,
        "lightbox",
        12,
        Some(synthetic_notebook_picture(true)),
        false,
        ActiveTab::Map,
    );
    window.update(cx, |view, cx| {
        if let Some(mut proj) = view.project.take() {
            proj.root = tmp.clone();
            view.attach_story_views(&proj, cx);
            view.project = Some(proj);
        }
        cx.notify();
    });
    settle_entrance_animations(cx);

    // --- A. Visual Lightbox (40 x 16 DataFrame table + generating code) ---
    let open_t0 = Instant::now();
    window.update(cx, |view, cx| {
        view.parts.selected = Some(crate::canvas::parts_frame::Target::Screen(102));
        cx.notify();
    });
    cx.run_until_parked();
    let open_ms = open_t0.elapsed().as_secs_f64() * 1000.0;
    let open_budget = if cfg!(debug_assertions) { 150.0 } else { 20.0 };
    assert!(
        open_ms < open_budget,
        "opening 40x16 visual_lightbox_table took {open_ms:.2}ms (budget < {open_budget:.1}ms)"
    );

    // Steady repaints while Lightbox is open must be fast and reuse the cached 3D frame.
    perf_counters::reset();
    let repaint_t0 = Instant::now();
    for _ in 0..5 {
        cx.update(|window, _| window.refresh());
        cx.run_until_parked();
    }
    let avg_repaint_ms = repaint_t0.elapsed().as_secs_f64() * 1000.0 / 5.0;
    let lb_snap = perf_counters::snapshot();
    assert_eq!(
        lb_snap.build_frame_calls, 0,
        "40x16 Visual Lightbox repaints must reuse cached 3D frame (0 build_frame calls), got {lb_snap:?}"
    );
    let repaint_budget = if cfg!(debug_assertions) { 60.0 } else { 8.0 };
    assert!(
        avg_repaint_ms < repaint_budget,
        "40x16 Visual Lightbox avg repaint took {avg_repaint_ms:.2}ms (budget < {repaint_budget:.1}ms)"
    );
    assert_zero_idle_for_2s(cx, "Visual Lightbox 40x16 table (idle)");

    // Close Lightbox and verify full-canvas Story (`story_explained`) beat stepping.
    window.update(cx, |view, cx| {
        view.parts.selected = None;
        view.select_tab(ActiveTab::Story, cx);
    });
    settle_entrance_animations(cx);

    let story_steps = window
        .read_with(cx, |view, cx| {
            view.story_state
                .as_ref()
                .map_or(0, |s| s.read(cx).total_steps())
        })
        .min(5);
    assert!(
        story_steps >= 2,
        "expected multi-beat Story for perf budget test"
    );

    perf_counters::reset();
    let story_t0 = Instant::now();
    for step in 0..story_steps {
        window.update(cx, |view, cx| {
            if let Some(story) = view.story_state.as_ref() {
                story.update(cx, |s, cx| {
                    s.go_to_step(step);
                    cx.notify();
                });
            }
        });
        cx.run_until_parked();
    }
    let avg_story_ms = story_t0.elapsed().as_secs_f64() * 1000.0 / story_steps as f64;
    let story_snap = perf_counters::snapshot();
    assert!(
        story_snap.root_renders <= story_steps * 3,
        "Story beat stepping triggered too many root renders: {story_snap:?} for {story_steps} beats"
    );
    let story_budget = if cfg!(debug_assertions) { 60.0 } else { 8.0 };
    assert!(
        avg_story_ms < story_budget,
        "Story beat step avg latency {avg_story_ms:.2}ms exceeded budget < {story_budget:.1}ms"
    );
    assert_zero_idle_for_2s(cx, "Full-canvas Story (idle)");

    let _ = std::fs::remove_dir_all(&tmp);
}
