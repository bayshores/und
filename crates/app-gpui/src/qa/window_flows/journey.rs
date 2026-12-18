//! Full cross-screen, cross-theme, and cross-viewport user journey tests.

use std::time::Duration;

use gpui::{Bounds, Entity, Pixels, TestAppContext, VisualTestContext};

use super::geometry::{
    assert_bespoke_canvas, assert_no_horizontal_overlap, assert_settings_geometry, right,
};
use crate::config::TestConfigFolder;
use crate::qa::harness::{
    init_test_globals, set_theme_and_size, tick, wait_for_selector, QaFixtureProject,
};
use crate::state::LaunchOverrides;
use crate::theme::ThemeId;
use crate::views::settings::SettingsSection;
use crate::views::welcome::ShellWindow;
use crate::{CloseOverlay, TabChanges, TabMap, TabQuiz, TabStory};

/// Opens a fresh headless `ShellWindow` on Welcome, then walks the entire user
/// flow on `project` at both `1424x838` and `1100x720` in Dark & Light themes.
fn walk_full_user_journey(project: &QaFixtureProject, cx: &mut TestAppContext) {
    let _config = TestConfigFolder::new();
    init_test_globals(true, cx);

    // 1. Welcome screen opens cleanly and draws the main Open a folder button.
    let (window, cx): (Entity<ShellWindow>, &mut VisualTestContext) = cx
        .add_window_view(|w, cx| ShellWindow::new(None, false, LaunchOverrides::default(), w, cx));
    set_theme_and_size(cx, ThemeId::StaticNoir, 1424.0, 838.0);
    let open_btn = wait_for_selector(cx, "open-project-folder-btn");
    assert!(
        f32::from(open_btn.size.width) > 40.0 && f32::from(open_btn.size.height) >= 32.0,
        "welcome Open a folder button has degenerate size: {open_btn:?}"
    );
    assert!(cx.debug_bounds("titlebar-settings-btn").is_some());

    // 2. Open the fixture project and wait until scan completes and toolbar mounts.
    let path = project.path().to_path_buf();
    window.update(cx, |view, cx| view.start_scan(path, cx));
    for _ in 0..400 {
        if cx.debug_bounds("toolbar-agent-pill").is_some()
            && cx.debug_bounds("open-project-folder-btn").is_none()
        {
            break;
        }
        tick(cx);
        std::thread::sleep(Duration::from_millis(5));
    }

    // Dismiss Ways In (if shown) to land on Map.
    cx.update(|window, cx| window.dispatch_action(Box::new(CloseOverlay), cx));
    tick(cx);

    // 3. Exercise both window sizes and both Dark + Light themes across every screen.
    for &(w, h) in &[(1424.0_f32, 838.0_f32), (1100.0_f32, 720.0_f32)] {
        for theme_id in [ThemeId::StaticNoir, ThemeId::CoastalLinen] {
            set_theme_and_size(cx, theme_id.clone(), w, h);

            // Map tab
            cx.update(|window, cx| window.dispatch_action(Box::new(TabMap), cx));
            tick(cx);
            assert_bespoke_canvas(cx, &format!("Map {theme_id:?} {w}x{h}"));

            // Story tab: step through all 6 stops and check button geometry + stop rows.
            cx.update(|window, cx| window.dispatch_action(Box::new(TabStory), cx));
            tick(cx);
            let prev_btn = wait_for_selector(cx, "story-prev-btn");
            let next_btn = wait_for_selector(cx, "story-next-btn");
            assert_no_horizontal_overlap(prev_btn, next_btn, "Story prev/next buttons");
            assert!(cx.debug_bounds("story-stop-in-full").is_some());

            let story_rows: Vec<(&str, Bounds<Pixels>)> = [
                "story-stop-row-0",
                "story-stop-row-1",
                "story-stop-row-2",
                "story-stop-row-3",
                "story-stop-row-4",
                "story-stop-row-5",
            ]
            .into_iter()
            .filter_map(|sel| cx.debug_bounds(sel).map(|b| (sel, b)))
            .collect();
            assert!(
                story_rows.len() >= 2,
                "expected Story beat pills to draw at {w}x{h}"
            );
            let first_y = f32::from(story_rows[0].1.origin.y);
            let first_h = f32::from(story_rows[0].1.size.height);
            for pair in story_rows.windows(2) {
                assert_no_horizontal_overlap(pair[0].1, pair[1].1, "Story beat pills");
            }
            for &(name, bounds) in &story_rows {
                let y = f32::from(bounds.origin.y);
                let h = f32::from(bounds.size.height);
                assert!(
                    h >= 20.0 && (h - first_h).abs() <= 4.0,
                    "Story beat pill `{name}` height {h:.1}px misaligned from {first_h:.1}px"
                );
                assert!(
                    (y - first_y).abs() <= 0.5,
                    "Story beat pill `{name}` y={y:.1}px misaligned from baseline {first_y:.1}px"
                );
            }
            assert_bespoke_canvas(cx, &format!("Story step 1 {theme_id:?} {w}x{h}"));

            for step_idx in 1..6 {
                cx.simulate_keystrokes("right");
                tick(cx);
                assert_bespoke_canvas(
                    cx,
                    &format!("Story step {} {theme_id:?} {w}x{h}", step_idx + 1),
                );
            }
            for _ in 1..6 {
                cx.simulate_keystrokes("left");
            }
            tick(cx);

            // Quiz tab
            cx.update(|window, cx| window.dispatch_action(Box::new(TabQuiz), cx));
            tick(cx);
            assert_bespoke_canvas(cx, &format!("Quiz {theme_id:?} {w}x{h}"));

            // Changes tab
            cx.update(|window, cx| window.dispatch_action(Box::new(TabChanges), cx));
            tick(cx);
            assert_bespoke_canvas(cx, &format!("Changes {theme_id:?} {w}x{h}"));

            // Back to Map, then open all 4 Settings tabs and check layout geometry.
            cx.update(|window, cx| window.dispatch_action(Box::new(TabMap), cx));
            tick(cx);

            for section in [
                SettingsSection::Themes,
                SettingsSection::Agents,
                SettingsSection::General,
                SettingsSection::Updates,
            ] {
                window.update(cx, |view, cx| view.open_settings(section, cx));
                tick(cx);
                assert_settings_geometry(
                    cx,
                    w,
                    section,
                    &format!("Settings::{section:?} {theme_id:?} {w}x{h}"),
                );
                if section == SettingsSection::Agents {
                    let refresh = wait_for_selector(cx, "settings-agents-refresh");
                    assert!(right(refresh) <= w);
                }
                if section == SettingsSection::General {
                    let cli_row = wait_for_selector(cx, "cli-tool-row");
                    assert!(right(cli_row) <= w);
                }
            }
            window.update(cx, |view, cx| view.close_themes(cx));
            tick(cx);

            // Search modal open & close
            window.update_in(cx, |view, window, cx| view.open_search(window, cx));
            tick(cx);
            window.update_in(cx, |view, window, cx| view.close_search(window, cx));
            tick(cx);

            // Projects popover open & close
            window.update(cx, |view, cx| view.toggle_projects(cx));
            tick(cx);
            window.update(cx, |view, cx| view.close_projects(cx));
            tick(cx);
        }
    }
}

#[gpui::test]
fn qa_full_user_journey_webapp_dark_and_light(cx: &mut TestAppContext) {
    let project = QaFixtureProject::from_fixture("webapp", "webapp");
    walk_full_user_journey(&project, cx);
}

#[gpui::test]
fn qa_full_user_journey_plain_library_dark_and_light(cx: &mut TestAppContext) {
    let project = QaFixtureProject::from_fixture("typescript", "library");
    walk_full_user_journey(&project, cx);
}
