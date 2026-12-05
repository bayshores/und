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

// ===========================================================================
// Proactive 5-Gate QA Regression Suite (Gates 1 - 5)
// ===========================================================================

fn tick_ms(cx: &mut VisualTestContext, ms: u64) {
    cx.update(|window, _| window.refresh());
    cx.executor().advance_clock(Duration::from_millis(ms));
    crate::clock::advance(Duration::from_millis(ms));
    cx.run_until_parked();
}

fn simulate_text(cx: &mut VisualTestContext, phrase: &str) {
    for ch in phrase.chars() {
        if ch == ' ' {
            cx.simulate_keystrokes("space");
        } else {
            cx.simulate_keystrokes(&ch.to_string());
        }
    }
    tick(cx);
}

fn open_project_window<'a>(
    project_path: &Path,
    less_motion: bool,
    cx: &'a mut TestAppContext,
) -> (Entity<ShellWindow>, &'a mut VisualTestContext) {
    crate::platform::set_less_motion(less_motion);
    cx.update(|cx| {
        let _ = crate::assets::load_bundled_fonts(cx);
        let settings = AppSettings {
            less_motion,
            sounds: false,
            ..AppSettings::default()
        };
        cx.set_global(ThemeStore::new(settings, ThemeMode::Dark, false));
        cx.set_global(crate::updates::center::UpdateCenter::real());
        crate::register_menus(cx);
        crate::cli_tool::start(cx);
    });

    let path = project_path.to_path_buf();
    let (window, cx): (Entity<ShellWindow>, &mut VisualTestContext) =
        cx.add_window_view(|w, cx| {
            ShellWindow::new(Some(path), false, LaunchOverrides::default(), w, cx)
        });
    set_theme_and_size(cx, ThemeId::StaticNoir, 1424.0, 838.0);
    for _ in 0..400 {
        if cx.debug_bounds("toolbar-agent-pill").is_some()
            && cx.debug_bounds("open-project-folder-btn").is_none()
        {
            break;
        }
        tick(cx);
        std::thread::sleep(Duration::from_millis(5));
    }
    // Dismiss Ways In overlay if present so workspace tabs are active.
    cx.update(|window, cx| window.dispatch_action(Box::new(CloseOverlay), cx));
    tick(cx);
    (window, cx)
}

/// Builds an explained `fixtures/webapp` copy with canned features (`good.json`),
/// all canned ways (`way-*.json`), and an optional UI screenshot PNG attached.
fn make_explained_webapp(test_tag: &str, with_screenshot: bool) -> QaFixtureProject {
    let project = QaFixtureProject::from_fixture("webapp", test_tag);
    let report = und_core::scan(&und_core::ScanOptions {
        root: project.path().to_path_buf(),
        db_path: None,
        force: true,
    })
    .expect("scan webapp fixture");
    let mut store = und_core::store::Store::open(&report.db_path).expect("open webapp store");
    let repo = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let good = std::fs::read_to_string(repo.join("crates/core/tests/explain/good.json"))
        .expect("read good.json");
    und_core::explain::apply_features(&mut store, &good, "Claude Code")
        .expect("apply canned features");
    for key in [
        "uploading-a-video",
        "looking-at-past-scans",
        "keeping-scans-on-the-server",
    ] {
        let way =
            std::fs::read_to_string(repo.join(format!("crates/core/tests/explain/way-{key}.json")))
                .expect("read canned way");
        und_core::explain::apply_way(&mut store, key, &way).expect("apply canned way");
    }
    if with_screenshot {
        let img = image::RgbaImage::from_fn(320, 200, |x, y| {
            image::Rgba([((x * 255) / 320) as u8, ((y * 255) / 200) as u8, 160, 255])
        });
        let mut png_bytes = Vec::new();
        {
            let mut cursor = std::io::Cursor::new(&mut png_bytes);
            img.write_to(&mut cursor, image::ImageFormat::Png)
                .expect("encode test screenshot PNG");
        }
        let shelf = crate::canvas::screens::app_shelf().expect("app shelf in TestConfigFolder");
        let graph = store.load_graph().expect("load graph");
        let index = und_core::view::GraphIndex::new(graph);
        let target = index
            .nodes()
            .iter()
            .find(|n| {
                n.path.as_deref() == Some("src/main.tsx")
                    && n.kind == und_core::model::NodeKind::Function
            })
            .or_else(|| {
                index
                    .nodes()
                    .iter()
                    .find(|n| n.path.as_deref() == Some("src/main.tsx"))
            })
            .expect("src/main.tsx node")
            .id
            .clone();
        und_core::screens::add_visual_bytes(
            &store,
            &shelf,
            &png_bytes,
            &target,
            und_core::screens::AddVisualOptions {
                source: Some(und_core::screens::Source::Person),
                kind: und_core::screens::ArtifactKind::UiScreen,
                caption: Some("upload screen preview"),
                ..Default::default()
            },
        )
        .expect("attach UI screenshot");
    }
    project
}

/// Creates a manifest-less, README-less multi-folder plain repo with colliding
/// filenames (`alpha/words.c` vs `beta/words.c`, `alpha/helpers.c` vs `beta/helpers.c`).
fn make_manifestless_colliding_repo(test_tag: &str) -> QaFixtureProject {
    let root = std::env::temp_dir().join(format!(
        "und-qa-flow-{test_tag}-plain-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&root);
    let files = [
        (
            "alpha/main.c",
            "#include \"words.h\"\n#include \"helpers.h\"\nint main(void) { return count_words(trim_copy(\"hello world\")); }\n",
        ),
        (
            "alpha/words.c",
            "int count_words(const char *s) { int n = 0; while (*s) { if (*s == ' ') n++; s++; } return n + 1; }\n",
        ),
        (
            "alpha/helpers.c",
            "const char *trim_copy(const char *s) { while (*s == ' ') s++; return s; }\n",
        ),
        (
            "beta/runner.py",
            "from words import tokenize\nfrom helpers import clean\n\ndef run(text):\n    return tokenize(clean(text))\n",
        ),
        (
            "beta/words.c",
            "int longest_word(const char *s) { int best = 0, cur = 0; while (*s) { if (*s == ' ') cur = 0; else if (++cur > best) best = cur; s++; } return best; }\n",
        ),
        (
            "beta/helpers.c",
            "int is_blank(const char *s) { while (*s) { if (*s != ' ') return 0; s++; } return 1; }\n",
        ),
        (
            "beta/words.py",
            "def tokenize(text):\n    return [w for w in text.split(' ') if w]\n",
        ),
        (
            "beta/helpers.py",
            "def clean(text):\n    return text.strip().lower()\n",
        ),
    ];
    for (rel, body) in files {
        let dest = root.join(rel);
        std::fs::create_dir_all(dest.parent().unwrap()).expect("mkdir plain repo");
        std::fs::write(&dest, body).expect("write plain file");
    }
    QaFixtureProject { root }
}

fn assert_toolbar_left_wing_clean(cx: &mut VisualTestContext, viewport_w: f32, label: &str) {
    let mark = cx
        .debug_bounds("toolbar-brand-mark")
        .unwrap_or_else(|| panic!("{label}: missing toolbar-brand-mark"));
    let text = cx
        .debug_bounds("toolbar-brand-text")
        .unwrap_or_else(|| panic!("{label}: missing toolbar-brand-text"));
    let tabs = cx
        .debug_bounds("toolbar-tabs-capsule")
        .unwrap_or_else(|| panic!("{label}: missing toolbar-tabs-capsule"));

    let mark_r = right(mark);
    let text_l = f32::from(text.origin.x);
    let text_r = right(text);
    let text_w = f32::from(text.size.width);
    let tabs_l = f32::from(tabs.origin.x);
    let tabs_w = f32::from(tabs.size.width);

    assert!(
        mark_r + 8.0 <= text_l + 0.5,
        "{label}: toolbar-brand-mark ({mark:?}) overlaps toolbar-brand-text ({text:?})"
    );
    assert!(
        text_w >= 40.0,
        "{label}: toolbar-brand-text collapsed to {text_w:.1}px"
    );
    assert!(
        text_r + 8.0 <= tabs_l + 0.5,
        "{label}: toolbar-brand-text right ({text_r:.1}px) + 8px exceeds toolbar-tabs-capsule left ({tabs_l:.1}px)"
    );

    // Cross-platform inset parity check: verify both macOS (88px) and Linux (16px)
    // leading insets leave comfortable left-wing room at this viewport width.
    let actual_inset = f32::from(crate::platform::leading_titlebar_inset());
    if cfg!(target_os = "macos") {
        assert!(
            (actual_inset - 88.0).abs() < 0.5,
            "macOS leading inset must be 88px"
        );
    } else {
        assert!(
            (actual_inset - 16.0).abs() < 0.5,
            "Linux/Windows leading inset must be 16px"
        );
    }
    let macos_left_wing_budget = (viewport_w - tabs_w) * 0.5 - 88.0;
    let history_w = cx
        .debug_bounds("toolbar-history")
        .map_or(0.0, |b| f32::from(b.size.width) + 10.0);
    let min_needed = history_w + f32::from(mark.size.width) + 12.0 + 48.0 + 8.0;
    assert!(
        macos_left_wing_budget >= min_needed,
        "{label}: macOS 88px inset leaves only {macos_left_wing_budget:.1}px for left wing (need >={min_needed:.1}px)"
    );
}

/// Gate 1: Toolbar left-wing non-overlap at 1100x720 & 1424x838 (macOS 88px &
/// Linux 16px inset parity) + exhaustive 1-click overlay switching across
/// Find, Projects, Settings, and Agent + double-click toggle + mid-close recovery.
#[gpui::test]
fn gate1_toolbar_non_overlap_and_one_click_overlay_contract(cx: &mut TestAppContext) {
    let _config = TestConfigFolder::new();
    let project = QaFixtureProject::from_fixture("webapp", "gate1");
    let (window, cx) = open_project_window(project.path(), true, cx);

    // 1. Non-overlap across both resolutions + both themes.
    for &(w, h) in &[(1100.0_f32, 720.0_f32), (1424.0_f32, 838.0_f32)] {
        for theme_id in [ThemeId::StaticNoir, ThemeId::CoastalLinen] {
            set_theme_and_size(cx, theme_id.clone(), w, h);
            assert_toolbar_left_wing_clean(cx, w, &format!("Gate1 {theme_id:?} {w}x{h}"));
        }
    }

    // Also test simulating tighter macOS 88px margin on non-macOS CI by shrinking width by 2*(88-16)=144px
    // down to 956px (equivalent left wing to 1100px on macOS).
    if !cfg!(target_os = "macos") {
        set_theme_and_size(cx, ThemeId::StaticNoir, 956.0, 720.0);
        let mark = wait_for_selector(cx, "toolbar-brand-mark");
        let text = wait_for_selector(cx, "toolbar-brand-text");
        let tabs = wait_for_selector(cx, "toolbar-tabs-capsule");
        assert!(right(mark) + 8.0 <= f32::from(text.origin.x) + 0.5);
        assert!(right(text) + 8.0 <= f32::from(tabs.origin.x) + 0.5);
    }

    set_theme_and_size(cx, ThemeId::StaticNoir, 1424.0, 838.0);

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum Trigger {
        Find,
        Projects,
        Settings,
        Agent,
    }
    impl Trigger {
        const ALL: [Self; 4] = [Self::Find, Self::Projects, Self::Settings, Self::Agent];
        fn selector(self) -> &'static str {
            match self {
                Self::Find => "toolbar-find-btn",
                Self::Projects => "toolbar-projects-btn",
                Self::Settings => "titlebar-settings-btn",
                Self::Agent => "toolbar-agent-pill",
            }
        }
    }

    let click_trigger = |cx: &mut VisualTestContext, trigger: Trigger| {
        let pt = wait_for_selector(cx, trigger.selector()).center();
        cx.simulate_click(pt, gpui::Modifiers::none());
        tick(cx);
    };

    let assert_active = |window: &Entity<ShellWindow>,
                         cx: &mut VisualTestContext,
                         expected: Option<Trigger>,
                         ctx: &str| {
        let (
            search_open,
            search_closing,
            proj_open,
            proj_closing,
            themes_open,
            themes_closing,
            agent_open,
        ) = window.read_with(cx, |w, cx| w.qa_overlay_flags(cx));
        let find_on = search_open && !search_closing;
        let proj_on = proj_open && !proj_closing;
        let settings_on = themes_open && !themes_closing;
        match expected {
            None => assert!(
                !find_on && !proj_on && !settings_on && !agent_open,
                "{ctx}: expected all overlays closed, got find={find_on} proj={proj_on} settings={settings_on} agent={agent_open}"
            ),
            Some(Trigger::Find) => assert!(
                find_on && !proj_on && !settings_on && !agent_open,
                "{ctx}: expected Find active, got find={find_on} proj={proj_on} settings={settings_on} agent={agent_open}"
            ),
            Some(Trigger::Projects) => assert!(
                !find_on && proj_on && !settings_on && !agent_open,
                "{ctx}: expected Projects active, got find={find_on} proj={proj_on} settings={settings_on} agent={agent_open}"
            ),
            Some(Trigger::Settings) => assert!(
                !find_on && !proj_on && settings_on && !agent_open,
                "{ctx}: expected Settings(Themes) active, got find={find_on} proj={proj_on} settings={settings_on} agent={agent_open}"
            ),
            Some(Trigger::Agent) => assert!(
                !find_on && !proj_on && settings_on && agent_open,
                "{ctx}: expected Settings(Agents) active, got find={find_on} proj={proj_on} settings={settings_on} agent={agent_open}"
            ),
        }
    };

    // 2. Double-click open -> close toggle on every trigger.
    for trigger in Trigger::ALL {
        click_trigger(cx, trigger);
        assert_active(&window, cx, Some(trigger), &format!("open {trigger:?}"));
        click_trigger(cx, trigger);
        assert_active(&window, cx, None, &format!("toggle close {trigger:?}"));
    }

    // 3. Exhaustive 1-click switching across ALL directed pairs (no eaten clicks!).
    for &from in &Trigger::ALL {
        for &to in &Trigger::ALL {
            if from == to {
                continue;
            }
            click_trigger(cx, from);
            assert_active(&window, cx, Some(from), &format!("start {from:?}->{to:?}"));
            // Note: Settings(Agents) -> Settings button closes Settings (`toggle_themes`),
            // while Find/Projects <-> Settings/Agent/Find/Projects all switch in 1 click.
            click_trigger(cx, to);
            if from == Trigger::Agent && to == Trigger::Settings {
                assert_active(
                    &window,
                    cx,
                    None,
                    "Agent -> Settings button closes Settings",
                );
            } else {
                assert_active(
                    &window,
                    cx,
                    Some(to),
                    &format!("1-click switch {from:?} -> {to:?}"),
                );
                // Clean up before next pair.
                click_trigger(cx, to);
                assert_active(&window, cx, None, &format!("close {to:?}"));
            }
        }
    }

    // 4. Mid-close-animation click recovery under Full motion (`less_motion: false`).
    crate::platform::set_less_motion(false);
    cx.update(|_, cx| {
        cx.update_global::<ThemeStore, _>(|store, _| {
            store.settings.less_motion = false;
        });
    });
    tick(cx);

    for trigger in [Trigger::Find, Trigger::Projects, Trigger::Settings] {
        click_trigger(cx, trigger);
        assert_active(
            &window,
            cx,
            Some(trigger),
            &format!("mid-close open {trigger:?}"),
        );
        // First click starts close animation (`*_closing == true`, 140ms timer).
        click_trigger(cx, trigger);
        // Advance 40ms (mid-close animation, well before POPOVER_CLOSE_MS=140ms).
        tick_ms(cx, 40);
        // Click again mid-close: must immediately recover to open!
        click_trigger(cx, trigger);
        assert_active(
            &window,
            cx,
            Some(trigger),
            &format!("mid-close reopen {trigger:?}"),
        );
        // Advance past original close timer (200ms) to prove stale close timer did NOT close it!
        tick_ms(cx, 200);
        assert_active(
            &window,
            cx,
            Some(trigger),
            &format!("mid-close stays open after stale timer {trigger:?}"),
        );
        // Close cleanly.
        click_trigger(cx, trigger);
        tick_ms(cx, 200);
        assert_active(
            &window,
            cx,
            None,
            &format!("mid-close final close {trigger:?}"),
        );
    }
}

/// Gate 2: Quiz unique A/B/C/D synced 1-to-1 with 3D markers, Walkthrough final
/// step clickable input & KeepSaid guard, Code tray 120-char line wrapping with
/// zero truncation, and Projects popover / config path hygiene.
#[gpui::test]
fn gate2_behavioral_ui_contracts(cx: &mut TestAppContext) {
    use crate::canvas::parts_follow::{Way, WaySource, WayStop};
    use crate::canvas::parts_frame::{ActionKey, DrawOp, PartsColors, Target, Thing};
    use crate::canvas::parts_tray;

    let _config = TestConfigFolder::new();
    let project = make_explained_webapp("gate2", false);
    let (window, cx) = open_project_window(project.path(), true, cx);

    // 1. Quiz: 4 strictly unique ordered labels ["A", "B", "C", "D"] synced 1-to-1 with 3D QuizFocus.
    cx.update(|window, cx| window.dispatch_action(Box::new(TabQuiz), cx));
    tick(cx);
    let (sheet_labels, focus_labels) = window.read_with(cx, |w, _| w.qa_quiz_labels_and_focus());
    assert_eq!(
        sheet_labels,
        vec!["A", "B", "C", "D"],
        "Quiz sheet must display 4 strictly unique ordered labels A/B/C/D"
    );
    assert_eq!(
        focus_labels, sheet_labels,
        "3D QuizFocus markers must stay synced 1-to-1 with Quiz sheet choice labels"
    );
    let mut prev_bottom = 0.0f32;
    for idx in 0..4 {
        let btn = wait_for_selector(
            cx,
            match idx {
                0 => "quiz-choice-btn-0",
                1 => "quiz-choice-btn-1",
                2 => "quiz-choice-btn-2",
                _ => "quiz-choice-btn-3",
            },
        );
        let badge = wait_for_selector(
            cx,
            match idx {
                0 => "quiz-choice-letter-0",
                1 => "quiz-choice-letter-1",
                2 => "quiz-choice-letter-2",
                _ => "quiz-choice-letter-3",
            },
        );
        assert!(f32::from(badge.size.width) >= 24.0 && f32::from(badge.size.height) >= 24.0);
        assert!(
            f32::from(btn.origin.y) >= prev_bottom - 0.5,
            "Quiz choice {idx} overlaps previous choice"
        );
        prev_bottom = bottom(btn);
    }

    // 2. Walkthrough final step: clickable Target::WalkExplainInput bounds exist;
    //    ActionKey::KeepSaid stays dimmed/refused while empty and enables cleanly on valid input.
    cx.update(|window, cx| window.dispatch_action(Box::new(TabMap), cx));
    tick(cx);
    assert!(
        window.update(cx, |w, cx| w.qa_start_feature_walk(cx)),
        "explained webapp must start feature walkthrough"
    );
    tick(cx);
    for _ in 0..16 {
        if window.read_with(cx, |w, _| w.qa_at_feature_last_stop()) {
            break;
        }
        cx.simulate_keystrokes("right");
        tick(cx);
    }
    assert!(
        window.read_with(cx, |w, _| w.qa_at_feature_last_stop()),
        "walkthrough must reach final stop"
    );

    let input_bounds = window
        .read_with(cx, |w, _| w.qa_parts_hit_bounds(Target::WalkExplainInput))
        .expect("final walkthrough stop must paint clickable Target::WalkExplainInput bounds");
    assert!(
        f32::from(input_bounds.size.width) >= 120.0 && f32::from(input_bounds.size.height) >= 24.0,
        "WalkExplainInput bounds too small: {input_bounds:?}"
    );
    assert!(
        window.read_with(cx, |w, _| w.qa_action_is_dimmed(ActionKey::KeepSaid)),
        "KeepSaid must be visually dimmed while input is empty"
    );
    let keep_bounds = window
        .read_with(cx, |w, _| {
            w.qa_parts_hit_bounds(Target::Key(ActionKey::KeepSaid))
        })
        .expect("KeepSaid button must have clickable hit bounds");
    cx.simulate_click(keep_bounds.center(), gpui::Modifiers::none());
    tick(cx);
    assert!(
        window.read_with(cx, |w, _| w.qa_at_feature_last_stop()
            && w.qa_walk_explain_refused().is_some()),
        "clicking KeepSaid while empty must refuse inline and stay on final stop"
    );

    // Click the input field, type a valid explanation, verify KeepSaid enables and saves!
    cx.simulate_click(input_bounds.center(), gpui::Modifiers::none());
    tick(cx);
    simulate_text(cx, "you pick a video and send it to the server");
    assert!(
        !window.read_with(cx, |w, _| w.qa_action_is_dimmed(ActionKey::KeepSaid)),
        "KeepSaid must become visually enabled once valid input is typed"
    );
    let keep_bounds = window
        .read_with(cx, |w, _| {
            w.qa_parts_hit_bounds(Target::Key(ActionKey::KeepSaid))
        })
        .expect("KeepSaid hit bounds after typing");
    cx.simulate_click(keep_bounds.center(), gpui::Modifiers::none());
    tick(cx);
    assert!(
        window.read_with(cx, |w, _| w.qa_walk_has_lit()),
        "clicking enabled KeepSaid must save explanation and light up the feature"
    );

    // 3. Code tray: 120-char real code line wraps cleanly with zero silent truncation.
    let long_line = "export async function uploadVideoStreamWithRetry(scanId: string, payload: Blob, attemptLimit: number): Promise<Response> {";
    assert!(
        long_line.chars().count() >= 120,
        "test line must be >= 120 chars (got {})",
        long_line.chars().count()
    );
    struct MonoMeasure;
    impl crate::canvas::parts_frame::Measure for MonoMeasure {
        fn width(&self, text: &str, size: f32, _weight: gpui::FontWeight, _mono: bool) -> f32 {
            text.chars().count() as f32 * size * 0.62
        }
    }
    let way = Way {
        source: WaySource::Feature("uploading-a-video".to_string()),
        title: "uploading a video".to_string(),
        about: None,
        from_start: true,
        stages: Vec::new(),
        stops: vec![WayStop {
            node: 0,
            name: "uploadVideoStreamWithRetry".to_string(),
            path: "src/api.ts".to_string(),
            line: 12,
            last: 12,
            leads: und_core::request_chain::Leads::Sends,
            side: None,
            on: crate::canvas::parts_follow::StopOn::Nowhere,
            code: vec![
                (11, "// upload helper".to_string()),
                (12, long_line.to_string()),
                (13, "  return fetch('/scans');".to_string()),
            ],
            diff_kinds: Vec::new(),
            change: None,
            said: Some("uploads the selected video".to_string()),
            notes: Vec::new(),
        }],
        agent: None,
    };
    let tokens = ThemeTokens::builtin(&ThemeId::StaticNoir).expect("StaticNoir theme");
    let colors = PartsColors::of(&tokens);
    let measure = MonoMeasure;
    let content = parts_tray::content(&way, 0, 120.0, &colors, &measure);
    let tray_bounds = gpui::Bounds {
        origin: gpui::point(0.0_f32, 0.0_f32),
        size: gpui::size(content.width, content.height),
    };
    let ops = parts_tray::inside_ops(
        tray_bounds,
        120.0,
        &content,
        1.0,
        &colors,
        &colors.code,
        &measure,
    );
    let mut wrapped_rows: Vec<(f32, String)> = Vec::new();
    for op in &ops {
        if let DrawOp::StyledLine {
            text,
            at,
            what: Thing::PanelCode,
            ..
        } = op
        {
            if !text.starts_with("// upload") && !text.contains("fetch('/scans')") {
                assert!(
                    !text.contains('…'),
                    "120-char code line was truncated instead of wrapped: {text:?}"
                );
                wrapped_rows.push((at.y, text.clone()));
            }
        }
    }
    let unique_y: std::collections::BTreeSet<i32> = wrapped_rows
        .iter()
        .map(|(y, _)| (*y * 10.0).round() as i32)
        .collect();
    assert!(
        unique_y.len() >= 2,
        "expected 120-char line to wrap across >=2 rows, got {wrapped_rows:?}"
    );
    let joined: String = wrapped_rows
        .iter()
        .map(|(_, s)| s.as_str())
        .collect::<Vec<_>>()
        .join("");
    for token in [
        "uploadVideoStreamWithRetry",
        "scanId: string",
        "payload: Blob",
        "attemptLimit: number",
        "Promise<Response>",
    ] {
        assert!(
            joined.contains(token),
            "wrapped 120-char line silently dropped `{token}`; got {joined:?}"
        );
    }

    // 4. Projects popover & config path hygiene: zero /private/var/folders/ or temp paths survive load/prune or show in Projects popover.
    assert!(crate::theme::is_temporary_project_path(Path::new(
        "/private/var/folders/ab/cd/T/und-qa-capture/webapp"
    )));
    assert!(crate::theme::is_temporary_project_path(Path::new(
        "/var/folders/ab/cd/T/scratch"
    )));
    assert!(crate::theme::is_temporary_project_path(Path::new(
        "/tmp/ephemeral-repo"
    )));
    assert!(crate::theme::is_temporary_project_path(project.path()));
    assert!(!crate::theme::is_temporary_project_path(Path::new(
        "/Users/example/Code/my-real-app"
    )));

    cx.update(|_, cx| {
        cx.update_global::<ThemeStore, _>(|store, _| {
            store
                .settings
                .record_recent_project(crate::theme::RecentProject {
                    path: PathBuf::from("/private/var/folders/ab/cd/T/und-qa-capture/webapp"),
                    name: "webapp".to_string(),
                    summary: "temp scratch".to_string(),
                    file_count: 10,
                    code_file_count: 8,
                    opened_at: Some(1_700_000_000),
                    explain_progress: crate::theme::ExplainProgress::None,
                });
            // Simulates AppSettings::load() startup pruning.
            store.settings.prune_recent_projects();
        });
    });
    window.update(cx, |w, cx| w.toggle_projects(cx));
    tick(cx);
    assert!(cx.debug_bounds("projects-popover-card").is_some());
    let recorded = cx.update(|_, cx| cx.global::<ThemeStore>().settings.recent_projects.clone());
    assert!(
        recorded.iter().all(|r| {
            let s = r.path.to_string_lossy().to_ascii_lowercase();
            !s.contains("/private/var/folders/")
                && !s.contains("/var/folders/")
                && !crate::theme::is_temporary_project_path(&r.path)
        }),
        "temporary paths leaked into recent_projects: {recorded:?}"
    );
}

/// Gate 3: Runtime animation & motion parity test with `less_motion: false` (Full)
/// vs `less_motion: true` (Less) across Settings segmented switches (`appearance`,
/// `motion`, `spend limit`, `sounds`).
#[gpui::test]
fn gate3_settings_switch_animation_and_motion_parity(cx: &mut TestAppContext) {
    let _config = TestConfigFolder::new();
    let project = QaFixtureProject::from_fixture("webapp", "gate3");
    let (window, cx) = open_project_window(project.path(), false, cx);

    // Helper: clicks a fractional horizontal position inside a switch track and
    // checks indicator glide under Full motion (less_motion=false) vs snap under Less.
    let exercise_switch = |cx: &mut VisualTestContext,
                           track_sel: &'static str,
                           indicator_sel: &'static str,
                           target_frac: f32,
                           expect_glide: bool,
                           label: &str| {
        let track = wait_for_selector(cx, track_sel);
        let ind_before = wait_for_selector(cx, indicator_sel);
        let x0 = f32::from(ind_before.origin.x);

        let click_pt = gpui::point(
            track.origin.x + px(f32::from(track.size.width) * target_frac),
            track.center().y,
        );
        cx.simulate_click(click_pt, gpui::Modifiers::none());
        cx.update(|window, _| window.refresh());

        if expect_glide {
            // Sample ~45ms into the 210ms TAB_PILL_MS animation so the indicator
            // is actively gliding (real wall-clock GPUI animation).
            std::thread::sleep(Duration::from_millis(45));
            tick_ms(cx, 45);
            let ind_mid = wait_for_selector(cx, indicator_sel);
            let x_mid = f32::from(ind_mid.origin.x);

            std::thread::sleep(Duration::from_millis(240));
            tick_ms(cx, 240);
            let ind_end = wait_for_selector(cx, indicator_sel);
            let x_end = f32::from(ind_end.origin.x);

            assert!(
                (x_end - x0).abs() > 12.0,
                "{label}: indicator failed to move (x0={x0:.1}, x_end={x_end:.1})"
            );
            let min_x = x0.min(x_end);
            let max_x = x0.max(x_end);
            assert!(
                x_mid >= min_x - 0.5 && x_mid <= max_x + 0.5,
                "{label}: mid-glide indicator out of range (x0={x0:.1}, x_mid={x_mid:.1}, x_end={x_end:.1})"
            );
            assert!(
                (x_mid - x0).abs() > 0.5,
                "{label}: indicator did not start gliding under Full motion (x0={x0:.1}, x_mid={x_mid:.1}, x_end={x_end:.1})"
            );
        } else {
            // Under Less motion (1ms snap), a brief tick lands directly on x_end.
            std::thread::sleep(Duration::from_millis(12));
            tick_ms(cx, 20);
            let ind_after = wait_for_selector(cx, indicator_sel);
            let x_after = f32::from(ind_after.origin.x);
            std::thread::sleep(Duration::from_millis(80));
            tick_ms(cx, 80);
            let ind_settled = wait_for_selector(cx, indicator_sel);
            let x_settled = f32::from(ind_settled.origin.x);
            assert!(
                (x_settled - x0).abs() > 12.0,
                "{label} (Less): indicator failed to move (x0={x0:.1}, x_settled={x_settled:.1})"
            );
            assert!(
                (x_after - x_settled).abs() <= 1.0,
                "{label} (Less): indicator failed to snap immediately (x_after={x_after:.1}, x_settled={x_settled:.1})"
            );
        }
    };

    // 1. Appearance (Themes section) under Full motion: click Light (left) -> Dark (middle).
    window.update(cx, |w, cx| w.open_settings(SettingsSection::Themes, cx));
    tick(cx);
    exercise_switch(
        cx,
        "settings-switch-track-mode",
        "settings-switch-track-mode-indicator",
        0.15,
        true,
        "appearance -> Light",
    );

    // 2. Spend limit (Agents section) under Full motion: Ask once -> Go ahead (right).
    window.update(cx, |w, cx| w.open_settings(SettingsSection::Agents, cx));
    tick(cx);
    exercise_switch(
        cx,
        "settings-switch-track-spend",
        "settings-switch-track-spend-indicator",
        0.85,
        true,
        "spend -> Go ahead",
    );

    // 3. Sounds (General section) under Full motion: Off -> Loud (right).
    window.update(cx, |w, cx| w.open_settings(SettingsSection::General, cx));
    tick(cx);
    exercise_switch(
        cx,
        "settings-switch-track-sounds",
        "settings-switch-track-sounds-indicator",
        0.85,
        true,
        "sounds -> Loud",
    );

    // 4. Motion switch (Themes section): toggle Full -> Less and verify snap parity!
    window.update(cx, |w, cx| w.open_settings(SettingsSection::Themes, cx));
    tick(cx);
    exercise_switch(
        cx,
        "settings-switch-track-motion",
        "settings-switch-track-motion-indicator",
        0.80,
        false,
        "motion -> Less",
    );
    assert!(
        crate::platform::reduce_motion_enabled(),
        "clicking Less must enable reduce_motion"
    );

    // With Less motion now active, switching Appearance -> System must snap immediately.
    exercise_switch(
        cx,
        "settings-switch-track-mode",
        "settings-switch-track-mode-indicator",
        0.85,
        false,
        "appearance -> System under Less motion",
    );
}

/// Gate 4: Anti-slop Story assertion on both unexplained and explained repos:
/// NEVER emits `"it has code in "` filler and always renders full-canvas (zero 440px sidebar).
#[gpui::test]
fn gate4_anti_slop_full_canvas_story(cx: &mut TestAppContext) {
    let _config = TestConfigFolder::new();

    for (label, explained) in [("unexplained", false), ("explained", true)] {
        let project = if explained {
            make_explained_webapp("gate4-exp", false)
        } else {
            QaFixtureProject::from_fixture("webapp", "gate4-unexp")
        };
        let (window, cx) = open_project_window(project.path(), true, cx);
        cx.update(|window, cx| window.dispatch_action(Box::new(TabStory), cx));
        tick(cx);

        let canvas_bounds = wait_for_selector(cx, "canvas-mode-parts");
        assert!(
            f32::from(canvas_bounds.size.width) >= 1400.0,
            "Gate4 {label}: Story canvas width ({:.1}px) shrunk — must be full-canvas with no 440px sidebar",
            f32::from(canvas_bounds.size.width)
        );
        assert!(
            cx.debug_bounds("story-floating-bar").is_some(),
            "Gate4 {label}: missing story-floating-bar"
        );
        assert!(
            cx.debug_bounds("story-canvas-headline").is_some(),
            "Gate4 {label}: missing story-canvas-headline"
        );

        let texts = window.read_with(cx, |w, cx| w.qa_story_texts(cx));
        assert!(!texts.is_empty(), "Gate4 {label}: expected Story prose");
        for text in &texts {
            let lower = text.to_ascii_lowercase();
            assert!(
                !lower.contains("it has code in "),
                "Gate4 {label}: anti-slop violation — found robotic `it has code in ` filler in {text:?}"
            );
        }
    }
}

/// Gate 5: Extensive 4-archetype comprehension matrix (zero overfitting):
/// 1. Full-stack web app (`fixtures/webapp` — explained + UI screenshot)
/// 2. CLI / script repo (`fixtures/cli-rust` & `fixtures/python`)
/// 3. Jupyter Notebook / Data Science repo (`fixtures/notebook-ds`)
/// 4. Manifest-less / README-less multi-folder plain repo with colliding filenames
#[gpui::test]
fn gate5_multi_project_comprehension_matrix(cx: &mut TestAppContext) {
    let _config = TestConfigFolder::new();

    // --- Archetype 1: Explained full-stack web app + UI screenshot ---
    {
        let project = make_explained_webapp("gate5-webapp", true);
        let (window, cx) = open_project_window(project.path(), true, cx);
        assert_bespoke_canvas(cx, "Gate5 webapp Map");

        // Attached UI screenshot stands in 3D and opens Liquid Glass Visual Lightbox.
        let visuals = window.read_with(cx, |w, _| w.qa_active_visual_ids());
        assert!(
            !visuals.is_empty(),
            "Gate5 webapp: expected attached UI screenshot standing in 3D"
        );
        assert!(window.update(cx, |w, cx| w.qa_open_visual_lightbox(false, cx)));
        tick(cx);
        assert!(wait_for_selector(cx, "visual-lightbox-panel").size.width > px(200.0));
        assert!(cx.debug_bounds("visual-lightbox-image").is_some());
        window.update(cx, |w, cx| w.qa_close_visual_lightbox(cx));
        tick(cx);

        // Layered How it works: conceptual stages first (bottom code tray hidden),
        // then Show code reveals the single full wrapped canvas code tray (no duplicate well).
        assert!(window.update(cx, |w, cx| w.qa_start_feature_walk(cx)));
        tick(cx);
        assert!(wait_for_selector(cx, "walk-stage-card").size.width > px(200.0));
        assert!(
            !window.read_with(cx, |w, _| w.qa_has_walk_tray()),
            "Gate5 webapp: walkthrough must hide bottom code tray until Show code is clicked"
        );
        assert!(
            cx.debug_bounds("walk-stage-code-well").is_none(),
            "Gate5 webapp: must never render a duplicate clipped code well inside walk-stage-card"
        );
        let toggle_code = wait_for_selector(cx, "walk-toggle-code-btn").center();
        cx.simulate_click(toggle_code, gpui::Modifiers::none());
        tick(cx);
        assert!(
            window.read_with(cx, |w, _| w.qa_has_walk_tray()),
            "Gate5 webapp: clicking Show code must reveal the full wrapped bottom code tray"
        );
        assert!(
            cx.debug_bounds("walk-stage-code-well").is_none(),
            "Gate5 webapp: Show code must reveal the canvas tray, never a second code preview"
        );
        window.update(cx, |w, cx| w.qa_stop_walk(cx));
        tick(cx);

        // Ask bar trigger opens Ask card.
        let ask_btn = wait_for_selector(cx, "ask-bar-trigger-btn").center();
        cx.simulate_click(ask_btn, gpui::Modifiers::none());
        tick(cx);
        assert!(window.read_with(cx, |w, _| w.qa_ask_bar_open()));
        assert!(cx.debug_bounds("ask-bar-card").is_some());
        cx.update(|w, cx| w.dispatch_action(Box::new(CloseOverlay), cx));
        tick(cx);

        // Story + Quiz work cleanly.
        cx.update(|w, cx| w.dispatch_action(Box::new(TabStory), cx));
        tick(cx);
        assert!(cx.debug_bounds("story-floating-bar").is_some());
        for t in window.read_with(cx, |w, cx| w.qa_story_texts(cx)) {
            assert!(!t.to_ascii_lowercase().contains("it has code in "));
        }
        cx.update(|w, cx| w.dispatch_action(Box::new(TabQuiz), cx));
        tick(cx);
        let (sheet, focus) = window.read_with(cx, |w, _| w.qa_quiz_labels_and_focus());
        assert_eq!(sheet, vec!["A", "B", "C", "D"]);
        assert_eq!(focus, sheet);
    }

    // --- Archetype 2: CLI / script repos (`fixtures/cli-rust` & `fixtures/python`) ---
    for fixture_name in ["cli-rust", "python"] {
        let project = QaFixtureProject::from_fixture(fixture_name, "gate5-cli");
        let (window, cx) = open_project_window(project.path(), true, cx);
        assert_bespoke_canvas(cx, &format!("Gate5 {fixture_name} Map"));

        // Ask bar works on Map.
        let ask_btn = wait_for_selector(cx, "ask-bar-trigger-btn").center();
        cx.simulate_click(ask_btn, gpui::Modifiers::none());
        tick(cx);
        assert!(cx.debug_bounds("ask-bar-card").is_some());
        cx.update(|w, cx| w.dispatch_action(Box::new(CloseOverlay), cx));
        tick(cx);

        // Find modal returns results.
        window.update_in(cx, |w, win, cx| w.open_search(win, cx));
        tick(cx);
        assert!(cx.debug_bounds("search-result-0").is_some());
        window.update_in(cx, |w, win, cx| w.close_search(win, cx));
        tick(cx);

        // Story renders full-canvas with zero boilerplate.
        cx.update(|w, cx| w.dispatch_action(Box::new(TabStory), cx));
        tick(cx);
        assert_bespoke_canvas(cx, &format!("Gate5 {fixture_name} Story"));
        assert!(cx.debug_bounds("story-floating-bar").is_some());
        for t in window.read_with(cx, |w, cx| w.qa_story_texts(cx)) {
            assert!(
                !t.to_ascii_lowercase().contains("it has code in "),
                "Gate5 {fixture_name}: Story filler found in {t:?}"
            );
        }

        // Quiz badges synced 1-to-1 with 3D QuizFocus markers.
        cx.update(|w, cx| w.dispatch_action(Box::new(TabQuiz), cx));
        tick(cx);
        let (sheet, focus) = window.read_with(cx, |w, _| w.qa_quiz_labels_and_focus());
        assert!(
            sheet.len() >= 2,
            "Gate5 {fixture_name}: expected quiz choices, got {sheet:?}"
        );
        assert_eq!(
            focus, sheet,
            "Gate5 {fixture_name}: 3D QuizFocus must sync 1-to-1 with sheet choices"
        );
    }

    // --- Archetype 3: Jupyter Notebook / Data Science repo (`fixtures/notebook-ds`) ---
    {
        let project = QaFixtureProject::from_fixture("notebook-ds", "gate5-nb");
        let (window, cx) = open_project_window(project.path(), true, cx);
        assert_bespoke_canvas(cx, "Gate5 notebook-ds Map");

        let visuals = window.read_with(cx, |w, _| w.qa_active_visual_ids());
        let has_plot = visuals.iter().any(|(_, is_table)| !*is_table);
        let has_table = visuals.iter().any(|(_, is_table)| *is_table);
        assert!(
            has_plot && has_table,
            "Gate5 notebook-ds: expected auto-loaded PNG plot AND native DataFrame table in 3D, got {visuals:?}"
        );

        // Click/open native DataFrame table card -> opens visual-lightbox-panel with scrollable table + generating cell code.
        let table_id = visuals
            .iter()
            .find(|(_, is_table)| *is_table)
            .map(|(id, _)| *id)
            .unwrap();
        let table_hit = window.read_with(cx, |w, _| {
            w.qa_parts_hit_bounds(crate::canvas::parts_frame::Target::Screen(table_id))
        });
        if let Some(bounds) = table_hit {
            cx.simulate_click(bounds.center(), gpui::Modifiers::none());
            tick(cx);
        } else {
            assert!(window.update(cx, |w, cx| w.qa_open_visual_lightbox(true, cx)));
            tick(cx);
        }
        assert!(wait_for_selector(cx, "visual-lightbox-panel").size.width > px(240.0));
        assert!(
            cx.debug_bounds("visual-lightbox-table").is_some(),
            "Gate5 notebook-ds: missing visual-lightbox-table"
        );
        assert!(
            cx.debug_bounds("visual-lightbox-table-header").is_some(),
            "Gate5 notebook-ds: missing visual-lightbox-table-header"
        );
        assert!(
            cx.debug_bounds("visual-lightbox-code").is_some(),
            "Gate5 notebook-ds: missing generating cell code in visual-lightbox-code"
        );

        // Also open plot lightbox and verify image + generating cell code.
        assert!(window.update(cx, |w, cx| w.qa_open_visual_lightbox(false, cx)));
        tick(cx);
        assert!(cx.debug_bounds("visual-lightbox-image").is_some());
        assert!(cx.debug_bounds("visual-lightbox-code").is_some());
        window.update(cx, |w, cx| w.qa_close_visual_lightbox(cx));
        tick(cx);

        // Story & Quiz work cleanly on notebooks.
        cx.update(|w, cx| w.dispatch_action(Box::new(TabStory), cx));
        tick(cx);
        assert!(cx.debug_bounds("story-floating-bar").is_some());
        for t in window.read_with(cx, |w, cx| w.qa_story_texts(cx)) {
            assert!(!t.to_ascii_lowercase().contains("it has code in "));
        }
        cx.update(|w, cx| w.dispatch_action(Box::new(TabQuiz), cx));
        tick(cx);
        let (sheet, focus) = window.read_with(cx, |w, _| w.qa_quiz_labels_and_focus());
        assert!(sheet.len() >= 2);
        assert_eq!(focus, sheet);
    }

    // --- Archetype 4: Manifest-less / README-less multi-folder plain repo ---
    {
        let project = make_manifestless_colliding_repo("gate5-plain");
        let (window, cx) = open_project_window(project.path(), true, cx);
        assert_bespoke_canvas(cx, "Gate5 manifestless Map");

        // Disambiguated Find on colliding filename `words.c`.
        window.update_in(cx, |w, win, cx| w.open_search(win, cx));
        window.update(cx, |w, cx| w.qa_set_search_query("words.c", cx));
        tick(cx);
        let results = window.read_with(cx, |w, _| w.qa_search_results());
        let paths: Vec<&str> = results.iter().map(|(_, p)| p.as_str()).collect();
        assert!(
            paths.contains(&"alpha/words.c") && paths.contains(&"beta/words.c"),
            "Gate5 manifestless: Find must return both colliding words.c files, got {results:?}"
        );
        window.update_in(cx, |w, win, cx| w.close_search(win, cx));
        tick(cx);

        // Full-canvas Story with zero `"it has code in "` filler.
        cx.update(|w, cx| w.dispatch_action(Box::new(TabStory), cx));
        tick(cx);
        let canvas_w = f32::from(wait_for_selector(cx, "canvas-mode-parts").size.width);
        assert!(
            canvas_w >= 1400.0,
            "Gate5 manifestless: Story must be full-canvas"
        );
        for t in window.read_with(cx, |w, cx| w.qa_story_texts(cx)) {
            assert!(
                !t.to_ascii_lowercase().contains("it has code in "),
                "Gate5 manifestless: found Story boilerplate in {t:?}"
            );
        }

        // Quiz produces valid unique badges synced with 3D QuizFocus.
        cx.update(|w, cx| w.dispatch_action(Box::new(TabQuiz), cx));
        tick(cx);
        let (sheet, focus) = window.read_with(cx, |w, _| w.qa_quiz_labels_and_focus());
        assert_eq!(sheet, vec!["A", "B", "C", "D"]);
        assert_eq!(focus, sheet);
    }
}

/// Gate 6: Zero-button-shift Story footer + smart Ask prefill & canvas-click
/// persistence across BOTH unexplained (notebook) and explained repos.
#[gpui::test]
fn gate6_story_zero_button_shift_and_smart_ask_prefill(cx: &mut TestAppContext) {
    let _config = TestConfigFolder::new();

    for (label, explained) in [("unexplained-notebook", false), ("explained-webapp", true)] {
        let project = if explained {
            make_explained_webapp("gate6-exp", false)
        } else {
            QaFixtureProject::from_fixture("notebook-ds", "gate6-nb")
        };
        let (window, cx) = open_project_window(project.path(), true, cx);

        cx.update(|w, cx| w.dispatch_action(Box::new(TabStory), cx));
        tick(cx);
        tick(cx);

        let total_steps = window.read_with(cx, |w, cx| w.qa_story_step_count(cx));
        assert!(
            total_steps >= 3,
            "Gate6 {label}: expected >= 3 Story beats, got {total_steps}"
        );

        let back_0 = wait_for_selector(cx, "story-prev-btn");
        let next_0 = wait_for_selector(cx, "story-next-btn");
        assert!(
            cx.debug_bounds("story-copy-summary-btn").is_none()
                && cx.debug_bounds("story-explore-map-btn").is_none(),
            "Gate6 {label}: final-beat buttons must not appear on beat 0"
        );
        assert!(
            (f32::from(back_0.size.width) - crate::views::story_sheet::STORY_BACK_BTN_W).abs()
                <= 1.0,
            "Gate6 {label}: Back button width must be fixed at 76px, got {back_0:?}"
        );
        assert!(
            (f32::from(next_0.size.width) - crate::views::story_sheet::STORY_NEXT_BTN_W).abs()
                <= 1.0,
            "Gate6 {label}: Next/Quiz button width must be fixed at 92px, got {next_0:?}"
        );

        let mut last_ask_center: Option<gpui::Point<Pixels>> = None;

        for step_idx in 0..total_steps {
            window.update(cx, |w, cx| w.qa_story_go_to_step(step_idx, cx));
            tick(cx);
            tick(cx);

            let back_now = wait_for_selector(cx, "story-prev-btn");
            let next_now = wait_for_selector(cx, "story-next-btn");
            assert!(
                (f32::from(back_now.origin.x) - f32::from(back_0.origin.x)).abs() <= 1.0
                    && (f32::from(back_now.origin.y) - f32::from(back_0.origin.y)).abs() <= 1.0
                    && (f32::from(back_now.size.width) - f32::from(back_0.size.width)).abs() <= 1.0,
                "Gate6 {label} beat {step_idx}: Back shifted from {back_0:?} to {back_now:?}"
            );
            assert!(
                (f32::from(next_now.origin.x) - f32::from(next_0.origin.x)).abs() <= 1.0
                    && (f32::from(next_now.origin.y) - f32::from(next_0.origin.y)).abs() <= 1.0
                    && (f32::from(next_now.size.width) - f32::from(next_0.size.width)).abs() <= 1.0,
                "Gate6 {label} beat {step_idx}: Next/Quiz shifted from {next_0:?} to {next_now:?}"
            );

            let is_last = step_idx + 1 == total_steps;
            let right_slots = crate::views::story_sheet::story_right_footer_buttons(
                is_last, explained, explained, true, true, true, true,
            );
            assert!(
                right_slots.len() <= 2,
                "Gate6 {label} beat {step_idx}: expected <= 2 right footer buttons, got {right_slots:?}"
            );

            if is_last {
                let copy_btn = wait_for_selector(cx, "story-copy-summary-btn");
                let explore_btn = wait_for_selector(cx, "story-explore-map-btn");
                let bar = wait_for_selector(cx, "story-floating-bar");
                assert_no_horizontal_overlap(
                    next_now,
                    copy_btn,
                    "Gate6 final beat Quiz me / Copy summary",
                );
                assert_no_horizontal_overlap(
                    copy_btn,
                    explore_btn,
                    "Gate6 final beat Copy summary / Explore map",
                );
                assert_no_right_overflow(
                    bar,
                    explore_btn,
                    12.0,
                    "Gate6 final beat Explore map inside bar",
                );
                assert!(
                    (f32::from(copy_btn.origin.y) - f32::from(back_now.origin.y)).abs() <= 1.0
                        && (f32::from(explore_btn.origin.y) - f32::from(back_now.origin.y)).abs()
                            <= 1.0,
                    "Gate6 {label} final beat: Copy summary and Explore map must sit on the single footer row"
                );
                // Verify via real hitbox that clicking `story-copy-summary-btn` works
                // and does NOT open Ask (confirming `story-ask-btn` is gone on beat N-1).
                if let Some(old_ask_pt) = last_ask_center {
                    if !explore_btn.contains(&old_ask_pt) {
                        cx.simulate_click(old_ask_pt, gpui::Modifiers::none());
                        tick(cx);
                        assert!(
                            !window.read_with(cx, |w, _| w.qa_ask_bar_open()),
                            "Gate6 {label} final beat: old story-ask-btn slot must not open Ask"
                        );
                    }
                }

                // Opening Ask via top-right trigger on Beat N-1 ("explain it in 30 seconds")
                // must open with empty input + quick chips (NEVER nonsense prefill).
                let ask_trigger = wait_for_selector(cx, "ask-bar-trigger-btn").center();
                cx.simulate_click(ask_trigger, gpui::Modifiers::none());
                tick(cx);
                let query = window.read_with(cx, |w, _| w.qa_ask_bar_query());
                let q_lower = query.to_ascii_lowercase();
                assert!(
                    query.is_empty(),
                    "Gate6 {label} final beat: Ask must open empty, got {query:?}"
                );
                assert!(
                    !q_lower.contains("how does explain it in 30 seconds")
                        && !q_lower.contains("how does what this project is"),
                    "Gate6 {label} final beat: nonsense Ask prefill {query:?}"
                );
                assert!(
                    cx.debug_bounds("ask-quick-chip-0").is_some()
                        && cx.debug_bounds("ask-quick-chip-1").is_some(),
                    "Gate6 {label} final beat: expected clickable quick-question chips"
                );
                let close_btn = wait_for_selector(cx, "ask-bar-close-btn").center();
                cx.simulate_click(close_btn, gpui::Modifiers::none());
                tick(cx);
                assert!(!window.read_with(cx, |w, _| w.qa_ask_bar_open()));
            } else {
                // Click footer `Ask` button on every non-final beat and verify smart prefill.
                let ask_btn = wait_for_selector(cx, "story-ask-btn").center();
                last_ask_center = Some(ask_btn);
                cx.simulate_click(ask_btn, gpui::Modifiers::none());
                tick(cx);
                assert!(
                    window.read_with(cx, |w, _| w.qa_ask_bar_open()),
                    "Gate6 {label} beat {step_idx}: clicking story-ask-btn must open Ask"
                );
                let query = window.read_with(cx, |w, _| w.qa_ask_bar_query());
                let q_lower = query.to_ascii_lowercase();
                assert!(
                    !q_lower.contains("how does explain it in 30 seconds")
                        && !q_lower.contains("how does what this project is")
                        && !q_lower.contains("how does what it's made of"),
                    "Gate6 {label} beat {step_idx}: nonsense Ask prefill {query:?}"
                );
                if step_idx == 0 || !explained {
                    assert!(
                        query.is_empty(),
                        "Gate6 {label} beat {step_idx}: overview/structural beat must open Ask empty, got {query:?}"
                    );
                    assert!(
                        cx.debug_bounds("ask-quick-chip-0").is_some()
                            && cx.debug_bounds("ask-quick-chip-1").is_some(),
                        "Gate6 {label} beat {step_idx}: expected quick-question chips on empty Ask"
                    );
                } else if step_idx == 1 {
                    assert!(
                        q_lower.starts_with("how does ") && q_lower.ends_with(" work?"),
                        "Gate6 {label} beat {step_idx}: real explained feature chapter must pre-fill contextual question, got {query:?}"
                    );
                }

                // Hovering and gently clicking the 3D scene MUST NOT auto-dismiss Ask.
                if step_idx == 0 {
                    let canvas = wait_for_selector(cx, "canvas-mode-parts");
                    let scene_pt =
                        gpui::point(canvas.origin.x + px(260.0), canvas.origin.y + px(240.0));
                    cx.simulate_mouse_move(scene_pt, None, gpui::Modifiers::none());
                    tick(cx);
                    cx.simulate_click(scene_pt, gpui::Modifiers::none());
                    tick(cx);
                    assert!(
                        window.read_with(cx, |w, _| w.qa_ask_bar_open()),
                        "Gate6 {label}: moving/clicking on the 3D scene must NOT auto-dismiss Ask"
                    );
                }

                // Closing via Close button dismisses cleanly.
                let close_btn = wait_for_selector(cx, "ask-bar-close-btn").center();
                cx.simulate_click(close_btn, gpui::Modifiers::none());
                tick(cx);
                assert!(!window.read_with(cx, |w, _| w.qa_ask_bar_open()));
            }
        }
    }
}

/// Gate 7: Story gliding Liquid Glass beat pill + content reveal under Full
/// motion (`less_motion: false`), plus zero idle frame ticks at rest.
#[gpui::test]
fn gate7_story_gliding_pill_reveal_and_zero_idle_ticks(cx: &mut TestAppContext) {
    let _config = TestConfigFolder::new();
    let project = QaFixtureProject::from_fixture("webapp", "gate7-story-glide");
    let (window, cx) = open_project_window(project.path(), false, cx);

    cx.update(|w, cx| w.dispatch_action(Box::new(TabStory), cx));
    // Wait for the 180ms Story bar entrance rise animation (`SHEET_TRANSITION_MS`)
    // to finish settling in real wall-clock time before sampling resting geometry.
    std::thread::sleep(Duration::from_millis(220));
    for _ in 0..6 {
        tick_ms(cx, 40);
    }

    let _track = wait_for_selector(cx, "story-beat-switch");
    let ind_0 = wait_for_selector(cx, "story-beat-switch-indicator");
    let x0 = f32::from(ind_0.origin.x);
    let back_before = wait_for_selector(cx, "story-prev-btn");
    let next_before = wait_for_selector(cx, "story-next-btn");

    // Click Beat 5 (`story-stop-row-4`) to trigger the gliding pill + beat reveal.
    let target_pill = wait_for_selector(cx, "story-stop-row-4").center();
    cx.simulate_click(target_pill, gpui::Modifiers::none());

    // Sample mid-glide (35ms) and settled (280ms).
    std::thread::sleep(Duration::from_millis(35));
    tick_ms(cx, 35);
    let x_mid = f32::from(
        wait_for_selector(cx, "story-beat-switch-indicator")
            .origin
            .x,
    );

    std::thread::sleep(Duration::from_millis(260));
    for _ in 0..6 {
        tick_ms(cx, 50);
    }
    let x_end = f32::from(
        wait_for_selector(cx, "story-beat-switch-indicator")
            .origin
            .x,
    );
    assert!(
        (x_end - x0).abs() > 60.0,
        "Gate7: Story beat indicator failed to move from beat 1 to beat 5 (x0={x0:.1}, x_end={x_end:.1})"
    );
    if !crate::platform::system_reduce_motion() {
        assert!(
            x_mid >= x0 - 0.5 && x_mid <= x_end + 0.5 && (x_mid - x0).abs() > 0.5,
            "Gate7: Story beat indicator must glide smoothly under Full motion (x0={x0:.1}, x_mid={x_mid:.1}, x_end={x_end:.1})"
        );
    }

    // Even after animated beat-content reveal, Back & Next stay pixel-locked.
    let back_after = wait_for_selector(cx, "story-prev-btn");
    let next_after = wait_for_selector(cx, "story-next-btn");
    assert!(
        (f32::from(back_after.origin.x) - f32::from(back_before.origin.x)).abs() <= 1.0
            && (f32::from(back_after.origin.y) - f32::from(back_before.origin.y)).abs() <= 1.0,
        "Gate7: Back shifted during Full-motion reveal ({back_before:?} -> {back_after:?})"
    );
    assert!(
        (f32::from(next_after.origin.x) - f32::from(next_before.origin.x)).abs() <= 1.0
            && (f32::from(next_after.origin.y) - f32::from(next_before.origin.y)).abs() <= 1.0,
        "Gate7: Next shifted during Full-motion reveal ({next_before:?} -> {next_after:?})"
    );

    // Zero idle frame ticks and zero idle root renders at rest (2s with no refresh).
    for _ in 0..4 {
        cx.executor().advance_clock(Duration::from_millis(50));
        crate::clock::advance(Duration::from_millis(50));
        cx.run_until_parked();
    }
    crate::perf_counters::reset();
    for _ in 0..40 {
        cx.executor().advance_clock(Duration::from_millis(50));
        crate::clock::advance(Duration::from_millis(50));
        cx.run_until_parked();
    }
    let idle = crate::perf_counters::snapshot();
    assert_eq!(
        idle.next_frame_requests, 0,
        "Gate7: Story at rest must have 0 idle next_frame_requests, got {idle:?}"
    );
    assert_eq!(
        idle.root_renders, 0,
        "Gate7: Story at rest must have 0 idle root_renders, got {idle:?}"
    );
    let _ = window;
}
