//! Gate 3 idle-tick and idle-render budget tests (Tests 1 & 4).

use std::time::Duration;

use gpui::{Entity, TestAppContext, VisualTestContext};

use super::super::*;
use super::{attach_synthetic_project, open_shell_window};
use crate::config::TestConfigFolder;
use crate::perf_counters;
use crate::qa::harness::{
    advance_idle_without_refresh, assert_zero_idle_for_2s, settle_entrance_animations,
};
use crate::qa::perf_fixtures::{synthetic_notebook_picture, synthetic_parts_picture};
use crate::state::ActiveTab;

fn assert_core_screens_zero_idle(
    window: &Entity<ShellWindow>,
    cx: &mut VisualTestContext,
    tag: &str,
    mode_label: &str,
) {
    assert_zero_idle_for_2s(cx, &format!("Welcome ({mode_label})"));

    // Parts Map (with live request bridge).
    attach_synthetic_project(
        window,
        cx,
        tag,
        12,
        Some(synthetic_parts_picture(true)),
        false,
        ActiveTab::Map,
    );
    assert!(window.read_with(cx, |view, _| view.shows_parts()));
    settle_entrance_animations(cx);
    assert_zero_idle_for_2s(cx, &format!("Parts Map with bridges ({mode_label})"));

    // Territory Map.
    window.update(cx, |view, cx| {
        let root = view.project.as_ref().unwrap().root.clone();
        view.parts.open(&root, None);
        view.map_flat = true;
        cx.notify();
    });
    settle_entrance_animations(cx);
    assert!(window.read_with(cx, |view, _| view.map_flat && !view.shows_parts()));
    assert_zero_idle_for_2s(cx, &format!("Territory Map ({mode_label})"));

    // Search Modal.
    window.update_in(cx, |view, window, cx| {
        view.open_search(window, cx);
    });
    settle_entrance_animations(cx);
    assert!(window.read_with(cx, |view, _| view.overlays.search.is_visible()));
    assert_zero_idle_for_2s(cx, &format!("Search Modal ({mode_label})"));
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

        assert_core_screens_zero_idle(&window, cx, "idle-inactive", "inactive");
    }

    // --- B. Active window under `less_motion = true` ---
    {
        let (window, cx) = open_shell_window(true, cx);
        settle_entrance_animations(cx);
        assert_core_screens_zero_idle(&window, cx, "idle-less", "active, less_motion");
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
            if !view.overlays.themes.is_visible() {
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
        view.overlays.themes.close_now();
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
