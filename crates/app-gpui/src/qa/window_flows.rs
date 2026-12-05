//! Layer 1: Always-on fast CI headless user-flow, layout geometry, and 3D
//! scene-mode regression tests.
//!
//! Runs 100% in memory via GPUI's `TestAppContext` / `VisualTestContext` with
//! zero visible windows, zero Dock icon, and zero desktop input control.
//! Designed to execute in ~1-2 seconds so CI stays well under the 3-minute budget.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use gpui::{px, size, BorrowAppContext, Bounds, Entity, Pixels, TestAppContext, VisualTestContext};

use crate::config::TestConfigFolder;
use crate::state::LaunchOverrides;
use crate::theme::{AppSettings, ThemeId, ThemeMode, ThemeStore, ThemeTokens};
use crate::views::settings::SettingsSection;
use crate::views::welcome::ShellWindow;
use crate::{CloseOverlay, TabChanges, TabMap, TabQuiz, TabStory};

struct QaFixtureProject {
    root: PathBuf,
}

impl QaFixtureProject {
    fn from_fixture(fixture_name: &str, test_tag: &str) -> Self {
        let root = std::env::temp_dir().join(format!(
            "und-qa-flow-{test_tag}-{fixture_name}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&root);
        let repo = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
        copy_dir(&repo.join("fixtures").join(fixture_name), &root);

        // Give the fixture a real git history + one uncommitted edit so the
        // Changes tab exercises its full changed-file list and diff UI.
        let run_git = |args: &[&str]| {
            let status = Command::new("git")
                .args(["-c", "user.name=QA", "-c", "user.email=qa@example.com"])
                .args(args)
                .current_dir(&root)
                .output()
                .expect("git must be installed for QA flow tests");
            assert!(status.status.success(), "git {args:?} failed");
        };
        run_git(&["init", "-q"]);
        run_git(&["add", "-A"]);
        run_git(&["commit", "-q", "-m", "Initial fixture"]);

        let candidate = if root.join("src/api.ts").exists() {
            root.join("src/api.ts")
        } else {
            root.join("src/app.ts")
        };
        if let Ok(mut src) = std::fs::read_to_string(&candidate) {
            src.push_str("\nexport const qaFlowMarker = true;\n");
            let _ = std::fs::write(&candidate, src);
        }

        Self { root }
    }

    fn path(&self) -> &Path {
        &self.root
    }
}

impl Drop for QaFixtureProject {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).expect("mkdir fixture copy");
    for entry in std::fs::read_dir(from).expect("read fixture dir") {
        let entry = entry.expect("fixture entry");
        let path = entry.path();
        let dest = to.join(entry.file_name());
        if path.is_dir() {
            copy_dir(&path, &dest);
        } else {
            std::fs::copy(&path, &dest).expect("copy fixture file");
        }
    }
}

fn tick(cx: &mut VisualTestContext) {
    cx.update(|window, _| window.refresh());
    cx.executor().advance_clock(Duration::from_millis(40));
    crate::clock::advance(Duration::from_millis(40));
    cx.run_until_parked();
}

fn wait_for_selector(cx: &mut VisualTestContext, selector: &'static str) -> Bounds<Pixels> {
    for _ in 0..250 {
        if let Some(bounds) = cx.debug_bounds(selector) {
            return bounds;
        }
        tick(cx);
        std::thread::sleep(Duration::from_millis(1));
    }
    panic!("selector `{selector}` was never drawn");
}

fn set_theme_and_size(cx: &mut VisualTestContext, theme_id: ThemeId, width: f32, height: f32) {
    let tokens = ThemeTokens::builtin(&theme_id).expect("built-in theme");
    cx.simulate_resize(size(px(width), px(height)));
    cx.update(|window, cx| {
        cx.update_global::<ThemeStore, _>(|store, _| {
            store.settings.select_theme(theme_id.clone(), tokens.mode);
            store.active = tokens;
        });
        window.refresh();
    });
    tick(cx);
}

// ---------------------------------------------------------------------------
// Reusable geometry & scene-mode assertion helpers
// ---------------------------------------------------------------------------

fn right(b: Bounds<Pixels>) -> f32 {
    f32::from(b.origin.x) + f32::from(b.size.width)
}

fn bottom(b: Bounds<Pixels>) -> f32 {
    f32::from(b.origin.y) + f32::from(b.size.height)
}

fn assert_no_right_overflow(
    container: Bounds<Pixels>,
    child: Bounds<Pixels>,
    min_inset: f32,
    label: &str,
) {
    let child_r = right(child);
    let container_r = right(container);
    assert!(
        child_r <= container_r - min_inset + 0.5,
        "{label}: child right edge ({child_r:.1}px) overflows container right ({container_r:.1}px, min inset {min_inset:.1}px)"
    );
}

fn assert_equal_row_heights_and_left_edge(
    rows: &[(&str, Bounds<Pixels>)],
    min_height: f32,
    max_height_delta: f32,
    max_x_delta: f32,
    group_label: &str,
) {
    if rows.is_empty() {
        return;
    }
    let first_x = f32::from(rows[0].1.origin.x);
    let first_h = f32::from(rows[0].1.size.height);
    for &(name, bounds) in rows {
        let x = f32::from(bounds.origin.x);
        let h = f32::from(bounds.size.height);
        assert!(
            h >= min_height - 0.5,
            "{group_label}: `{name}` height {h:.1}px is below minimum {min_height:.1}px"
        );
        assert!(
            (x - first_x).abs() <= max_x_delta,
            "{group_label}: `{name}` left edge ({x:.1}px) misaligned from `{}` ({first_x:.1}px)",
            rows[0].0
        );
        assert!(
            (h - first_h).abs() <= max_height_delta,
            "{group_label}: `{name}` height ({h:.1}px) differs from `{}` ({first_h:.1}px) by more than {max_height_delta:.1}px",
            rows[0].0
        );
    }
}

fn assert_vertical_breathing_room(
    row: Bounds<Pixels>,
    track: Bounds<Pixels>,
    min_gap: f32,
    label: &str,
) {
    let top_gap = f32::from(track.origin.y) - f32::from(row.origin.y);
    let bottom_gap = bottom(row) - bottom(track);
    assert!(
        top_gap >= min_gap - 0.5 && bottom_gap >= min_gap - 0.5,
        "{label}: switch track vertical clearance too tight (top={top_gap:.1}px, bottom={bottom_gap:.1}px, need >={min_gap:.1}px)"
    );
}

fn assert_no_horizontal_overlap(left_box: Bounds<Pixels>, right_box: Bounds<Pixels>, label: &str) {
    assert!(
        right(left_box) <= f32::from(right_box.origin.x) + 0.5,
        "{label}: left element right edge ({:.1}px) overlaps right element left edge ({:.1}px)",
        right(left_box),
        f32::from(right_box.origin.x)
    );
}

/// Strictly checks Settings/Themes geometry invariants across every section.
fn assert_settings_geometry(
    cx: &mut VisualTestContext,
    viewport_w: f32,
    section: SettingsSection,
    section_label: &str,
) {
    // 1. Left navigation rail items must always exist, share a left edge, and share equal height.
    let nav_items: Vec<(&str, Bounds<Pixels>)> = [
        "settings-nav-themes",
        "settings-nav-agents",
        "settings-nav-general",
    ]
    .into_iter()
    .map(|sel| {
        (
            sel,
            cx.debug_bounds(sel).unwrap_or_else(|| {
                panic!("{section_label}: missing settings nav selector `{sel}`")
            }),
        )
    })
    .collect();
    assert_equal_row_heights_and_left_edge(&nav_items, 28.0, 1.0, 0.5, "settings nav rail");
    for &(name, b) in &nav_items {
        assert!(
            right(b) <= viewport_w + 0.5,
            "{section_label}: nav item `{name}` ({b:?}) overflows viewport width {viewport_w}"
        );
    }

    // 2. Outer Liquid Glass Settings card must always be mounted and inside the viewport.
    let card = cx
        .debug_bounds("settings-card")
        .unwrap_or_else(|| panic!("{section_label}: missing `settings-card` selector"));
    assert!(
        right(card) <= viewport_w + 0.5,
        "{section_label}: settings-card right ({:.1}) overflows viewport ({viewport_w})",
        right(card)
    );

    match section {
        SettingsSection::Themes => {
            let mode_track = cx
                .debug_bounds("settings-switch-track-mode")
                .unwrap_or_else(|| panic!("{section_label}: missing `settings-switch-track-mode`"));
            assert_no_right_overflow(card, mode_track, 10.0, "settings-switch-track-mode");

            let motion_row = cx
                .debug_bounds("settings-row-motion")
                .unwrap_or_else(|| panic!("{section_label}: missing `settings-row-motion`"));
            let motion_track = cx
                .debug_bounds("settings-switch-track-motion")
                .unwrap_or_else(|| {
                    panic!("{section_label}: missing `settings-switch-track-motion`")
                });
            assert!(
                f32::from(motion_row.size.height) >= 48.0 - 0.5,
                "{section_label}: `settings-row-motion` height too small: {:?}",
                motion_row.size.height
            );
            assert_no_right_overflow(card, motion_row, 0.0, "settings-row-motion");
            assert_vertical_breathing_room(
                motion_row,
                motion_track,
                6.0,
                "settings-switch-track-motion",
            );
            assert_no_right_overflow(card, motion_track, 10.0, "settings-switch-track-motion");
        }
        SettingsSection::Agents => {
            let rows: Vec<(&str, Bounds<Pixels>)> = ["settings-row-spend", "settings-row-agent"]
                .into_iter()
                .map(|sel| {
                    (
                        sel,
                        cx.debug_bounds(sel)
                            .unwrap_or_else(|| panic!("{section_label}: missing selector `{sel}`")),
                    )
                })
                .collect();
            assert_equal_row_heights_and_left_edge(&rows, 48.0, 1.5, 0.5, section_label);
            for &(name, row_bounds) in &rows {
                assert_no_right_overflow(card, row_bounds, 0.0, name);
            }
            for (row_sel, track_sel) in [
                ("settings-row-spend", "settings-switch-track-spend"),
                ("settings-row-agent", "settings-switch-track-agent"),
            ] {
                let row_b = cx.debug_bounds(row_sel).unwrap();
                let track_b = cx
                    .debug_bounds(track_sel)
                    .unwrap_or_else(|| panic!("{section_label}: missing `{track_sel}`"));
                assert_vertical_breathing_room(row_b, track_b, 6.0, track_sel);
                assert_no_right_overflow(card, track_b, 10.0, track_sel);
            }
        }
        SettingsSection::General => {
            let single_line_rows: Vec<(&str, Bounds<Pixels>)> = [
                "settings-row-sounds",
                "settings-row-updates",
                "settings-row-auto-updates",
                "settings-row-prereleases",
            ]
            .into_iter()
            .map(|sel| {
                (
                    sel,
                    cx.debug_bounds(sel)
                        .unwrap_or_else(|| panic!("{section_label}: missing selector `{sel}`")),
                )
            })
            .collect();
            assert_equal_row_heights_and_left_edge(
                &single_line_rows,
                48.0,
                1.5,
                0.5,
                section_label,
            );
            for &(name, row_bounds) in &single_line_rows {
                assert_no_right_overflow(card, row_bounds, 0.0, name);
            }

            let editor_row = cx
                .debug_bounds("settings-row-editor")
                .unwrap_or_else(|| panic!("{section_label}: missing `settings-row-editor`"));
            assert!(
                (f32::from(editor_row.origin.x) - f32::from(single_line_rows[0].1.origin.x)).abs()
                    <= 0.5,
                "{section_label}: `settings-row-editor` left edge misaligned from single-line rows"
            );
            assert_no_right_overflow(card, editor_row, 0.0, "settings-row-editor");

            let editor_track = cx
                .debug_bounds("settings-switch-track-editor")
                .unwrap_or_else(|| {
                    panic!("{section_label}: missing `settings-switch-track-editor`")
                });
            assert_no_right_overflow(card, editor_track, 10.0, "settings-switch-track-editor");

            let editor_last_pill = cx
                .debug_bounds("settings-editor-last-pill")
                .unwrap_or_else(|| panic!("{section_label}: missing `settings-editor-last-pill`"));
            assert_no_right_overflow(card, editor_last_pill, 10.0, "settings-editor-last-pill");

            for (row_sel, track_sel) in [
                ("settings-row-sounds", "settings-switch-track-sounds"),
                (
                    "settings-row-auto-updates",
                    "settings-switch-track-auto-updates",
                ),
                (
                    "settings-row-prereleases",
                    "settings-switch-track-prereleases",
                ),
            ] {
                let row_b = cx.debug_bounds(row_sel).unwrap();
                let track_b = cx
                    .debug_bounds(track_sel)
                    .unwrap_or_else(|| panic!("{section_label}: missing `{track_sel}`"));
                assert_vertical_breathing_room(row_b, track_b, 6.0, track_sel);
                assert_no_right_overflow(card, track_b, 10.0, track_sel);
            }
        }
    }
}

/// Strictly verifies bespoke 3D `Parts` canvas mode is mounted and legacy
/// `Stack` building is NEVER rendered on workspace tabs.
fn assert_bespoke_canvas(cx: &mut VisualTestContext, tab_label: &str) {
    let has_parts = cx.debug_bounds("canvas-mode-parts").is_some();
    let has_stack = cx.debug_bounds("canvas-mode-stack").is_some();
    assert!(
        has_parts && !has_stack,
        "{tab_label}: expected bespoke `canvas-mode-parts` and NO `canvas-mode-stack` (parts={has_parts}, stack={has_stack})"
    );
}

/// Opens a fresh headless `ShellWindow` on Welcome, then walks the entire user
/// flow on `project` at both `1424x838` and `1100x720` in Dark & Light themes.
fn walk_full_user_journey(project: &QaFixtureProject, cx: &mut TestAppContext) {
    let _config = TestConfigFolder::new();

    cx.update(|cx| {
        let _ = crate::assets::load_bundled_fonts(cx);
        let settings = AppSettings {
            less_motion: true,
            sounds: false,
            ..AppSettings::default()
        };
        cx.set_global(ThemeStore::new(settings, ThemeMode::Dark, false));
        cx.set_global(crate::updates::center::UpdateCenter::real());
        crate::register_menus(cx);
        crate::cli_tool::start(cx);
    });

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
            // Full-canvas Story beat pills sit on one horizontal baseline with equal height.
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

            // Back to Map, then open all 3 Settings tabs and check layout geometry.
            cx.update(|window, cx| window.dispatch_action(Box::new(TabMap), cx));
            tick(cx);

            for section in [
                SettingsSection::Themes,
                SettingsSection::Agents,
                SettingsSection::General,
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
