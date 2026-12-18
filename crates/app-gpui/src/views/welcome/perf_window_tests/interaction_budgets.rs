//! Gate 3 interactive pan/zoom, virtualization, hover-cache, lightbox, and
//! Story-stepping budget tests (Tests 2, 3, 5, and 6).

use std::time::Instant;

use gpui::{point, px, Modifiers, ScrollDelta, ScrollWheelEvent, TestAppContext, TouchPhase};

use super::super::*;
use super::{attach_synthetic_project, open_shell_window, synthetic_impact};
use crate::config::TestConfigFolder;
use crate::perf_counters;
use crate::qa::harness::{assert_zero_idle_for_2s, settle_entrance_animations, TempDir};
use crate::qa::perf_fixtures::synthetic_notebook_picture;
use crate::state::ActiveTab;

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

/// Gate 3 Test 5: Sweeping mouse hover across toolbar, Settings, and canvas
/// must NOT trigger unbounded render storms or redundant 3D `build_frame`
/// rebuilds, and Quiz repaints must NEVER re-read disk or re-run tree-sitter.
#[gpui::test]
fn perf_hover_sweep_frame_cache_and_quiz_proof_no_storm(cx: &mut TestAppContext) {
    let _config = TestConfigFolder::new();
    let (window, cx) = open_shell_window(false, cx);

    // Create a tiny real temp source file so Quiz proof highlighting actually runs once.
    let tmp = TempDir::new("perf", "quiz");
    std::fs::create_dir_all(tmp.path().join("src/app")).unwrap();
    std::fs::write(
        tmp.path().join("src/app/hover_000.rs"),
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
            proj.root = tmp.path().to_path_buf();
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
        view.overlays.themes.close_now();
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
            if let Some(q) = proj.quiz.current_question().cloned() {
                proj.quiz.pick_choice(&proj.index, q.answer);
            }
        }
        cx.notify();
    });
    cx.run_until_parked();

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
}

/// Gate 3 Test 6: Opening & rendering a 40x16 Visual Lightbox DataFrame table
/// (+ code snippet) and full-canvas `story_explained` stay under strict frame-count,
/// latency, cache-hit, and zero-idle budgets.
#[gpui::test]
fn perf_visual_lightbox_table_and_story_explained_budget(cx: &mut TestAppContext) {
    let _config = TestConfigFolder::new();
    let (window, cx) = open_shell_window(true, cx);

    let tmp = TempDir::new("perf", "lightbox");
    std::fs::create_dir_all(tmp.path().join("src/core")).unwrap();
    std::fs::write(
        tmp.path().join("src/core/api.rs"),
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
            proj.root = tmp.path().to_path_buf();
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
}
