//! Reusable geometry, layout, scene-mode, Story anti-slop, and Quiz-sync
//! assertion helpers shared across `qa/window_flows`.

use gpui::{Bounds, Entity, Pixels, VisualTestContext};

use crate::views::settings::SettingsSection;
use crate::views::welcome::ShellWindow;

pub(super) fn right(b: Bounds<Pixels>) -> f32 {
    f32::from(b.origin.x) + f32::from(b.size.width)
}

pub(super) fn bottom(b: Bounds<Pixels>) -> f32 {
    f32::from(b.origin.y) + f32::from(b.size.height)
}

pub(super) fn assert_no_right_overflow(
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

pub(super) fn assert_equal_row_heights_and_left_edge(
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

pub(super) fn assert_vertical_breathing_room(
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

pub(super) fn assert_no_horizontal_overlap(
    left_box: Bounds<Pixels>,
    right_box: Bounds<Pixels>,
    label: &str,
) {
    assert!(
        right(left_box) <= f32::from(right_box.origin.x) + 0.5,
        "{label}: left element right edge ({:.1}px) overlaps right element left edge ({:.1}px)",
        right(left_box),
        f32::from(right_box.origin.x)
    );
}

fn require_bounds(cx: &mut VisualTestContext, selector: &'static str, ctx: &str) -> Bounds<Pixels> {
    cx.debug_bounds(selector)
        .unwrap_or_else(|| panic!("{ctx}: missing selector `{selector}`"))
}

fn assert_switch_rows(
    cx: &mut VisualTestContext,
    card: Bounds<Pixels>,
    pairs: &[(&'static str, &'static str)],
    section_label: &str,
) {
    for &(row_sel, track_sel) in pairs {
        let row_b = require_bounds(cx, row_sel, section_label);
        let track_b = require_bounds(cx, track_sel, section_label);
        assert_vertical_breathing_room(row_b, track_b, 6.0, track_sel);
        assert_no_right_overflow(card, track_b, 10.0, track_sel);
    }
}

/// Strictly checks Settings/Themes geometry invariants across every section.
pub(super) fn assert_settings_geometry(
    cx: &mut VisualTestContext,
    viewport_w: f32,
    section: SettingsSection,
    section_label: &str,
) {
    let nav_items: Vec<(&str, Bounds<Pixels>)> = [
        "settings-nav-themes",
        "settings-nav-agents",
        "settings-nav-general",
        "settings-nav-updates",
    ]
    .into_iter()
    .map(|sel| (sel, require_bounds(cx, sel, section_label)))
    .collect();
    assert_equal_row_heights_and_left_edge(&nav_items, 28.0, 1.0, 0.5, "settings nav rail");
    for &(name, b) in &nav_items {
        assert!(
            right(b) <= viewport_w + 0.5,
            "{section_label}: nav item `{name}` ({b:?}) overflows viewport width {viewport_w}"
        );
    }

    let card = require_bounds(cx, "settings-card", section_label);
    assert!(
        right(card) <= viewport_w + 0.5,
        "{section_label}: settings-card right ({:.1}) overflows viewport ({viewport_w})",
        right(card)
    );

    match section {
        SettingsSection::Themes => {
            let mode_track = require_bounds(cx, "settings-switch-track-mode", section_label);
            assert_no_right_overflow(card, mode_track, 10.0, "settings-switch-track-mode");

            let motion_row = require_bounds(cx, "settings-row-motion", section_label);
            assert!(
                f32::from(motion_row.size.height) >= 48.0 - 0.5,
                "{section_label}: `settings-row-motion` height too small: {:?}",
                motion_row.size.height
            );
            assert_no_right_overflow(card, motion_row, 0.0, "settings-row-motion");
            assert_switch_rows(
                cx,
                card,
                &[("settings-row-motion", "settings-switch-track-motion")],
                section_label,
            );
        }
        SettingsSection::Agents => {
            let rows: Vec<(&str, Bounds<Pixels>)> = ["settings-row-spend", "settings-row-agent"]
                .into_iter()
                .map(|sel| (sel, require_bounds(cx, sel, section_label)))
                .collect();
            assert_equal_row_heights_and_left_edge(&rows, 48.0, 1.5, 0.5, section_label);
            for &(name, row_bounds) in &rows {
                assert_no_right_overflow(card, row_bounds, 0.0, name);
            }
            assert_switch_rows(
                cx,
                card,
                &[
                    ("settings-row-spend", "settings-switch-track-spend"),
                    ("settings-row-agent", "settings-switch-track-agent"),
                ],
                section_label,
            );
        }
        SettingsSection::General => {
            let sounds_row = require_bounds(cx, "settings-row-sounds", section_label);
            assert!(
                f32::from(sounds_row.size.height) >= 48.0 - 0.5,
                "{section_label}: `settings-row-sounds` height too small: {:?}",
                sounds_row.size.height
            );
            assert_no_right_overflow(card, sounds_row, 0.0, "settings-row-sounds");

            let editor_row = require_bounds(cx, "settings-row-editor", section_label);
            assert!(
                (f32::from(editor_row.origin.x) - f32::from(sounds_row.origin.x)).abs() <= 0.5,
                "{section_label}: `settings-row-editor` left edge misaligned from sounds row"
            );
            assert_no_right_overflow(card, editor_row, 0.0, "settings-row-editor");

            let editor_track = require_bounds(cx, "settings-switch-track-editor", section_label);
            assert_no_right_overflow(card, editor_track, 10.0, "settings-switch-track-editor");

            let editor_last_pill = require_bounds(cx, "settings-editor-last-pill", section_label);
            assert_no_right_overflow(card, editor_last_pill, 10.0, "settings-editor-last-pill");

            assert_switch_rows(
                cx,
                card,
                &[("settings-row-sounds", "settings-switch-track-sounds")],
                section_label,
            );
        }
        SettingsSection::Updates => {
            let updates_row = require_bounds(cx, "settings-row-updates", section_label);
            assert!(
                f32::from(updates_row.size.height) >= 48.0 - 0.5,
                "{section_label}: `settings-row-updates` height too small: {:?}",
                updates_row.size.height
            );
            assert_no_right_overflow(card, updates_row, 0.0, "settings-row-updates");

            let switch_rows: Vec<(&str, Bounds<Pixels>)> =
                ["settings-row-auto-updates", "settings-row-prereleases"]
                    .into_iter()
                    .map(|sel| (sel, require_bounds(cx, sel, section_label)))
                    .collect();
            assert_equal_row_heights_and_left_edge(&switch_rows, 48.0, 1.5, 0.5, section_label);
            for &(name, row_bounds) in &switch_rows {
                assert!(
                    (f32::from(row_bounds.origin.x) - f32::from(updates_row.origin.x)).abs() <= 0.5,
                    "{section_label}: `{name}` left edge misaligned from updates status row"
                );
                assert_no_right_overflow(card, row_bounds, 0.0, name);
            }
            assert_switch_rows(
                cx,
                card,
                &[
                    (
                        "settings-row-auto-updates",
                        "settings-switch-track-auto-updates",
                    ),
                    (
                        "settings-row-prereleases",
                        "settings-switch-track-prereleases",
                    ),
                ],
                section_label,
            );
            let changelog = require_bounds(cx, "settings-updates-changelog", section_label);
            assert!(
                (f32::from(changelog.origin.x) - f32::from(updates_row.origin.x)).abs() <= 0.5,
                "{section_label}: changelog left edge misaligned from updates status row"
            );
            assert_no_right_overflow(card, changelog, 0.0, "settings-updates-changelog");
        }
    }
}

/// Strictly verifies bespoke 3D `Parts` canvas mode is mounted and legacy
/// `Stack` building is NEVER rendered on workspace tabs.
pub(super) fn assert_bespoke_canvas(cx: &mut VisualTestContext, tab_label: &str) {
    let has_parts = cx.debug_bounds("canvas-mode-parts").is_some();
    let has_stack = cx.debug_bounds("canvas-mode-stack").is_some();
    assert!(
        has_parts && !has_stack,
        "{tab_label}: expected bespoke `canvas-mode-parts` and NO `canvas-mode-stack` (parts={has_parts}, stack={has_stack})"
    );
}

pub(super) fn assert_toolbar_left_wing_clean(
    cx: &mut VisualTestContext,
    viewport_w: f32,
    label: &str,
) {
    let mark = require_bounds(cx, "toolbar-brand-mark", label);
    let text = require_bounds(cx, "toolbar-brand-text", label);
    let tabs = require_bounds(cx, "toolbar-tabs-capsule", label);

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

/// Asserts that Story prose never emits robotic `"it has code in "` filler.
pub(super) fn assert_story_anti_slop(
    window: &Entity<ShellWindow>,
    cx: &mut VisualTestContext,
    label: &str,
) {
    let texts = window.read_with(cx, |w, cx| w.qa_story_texts(cx));
    assert!(!texts.is_empty(), "{label}: expected Story prose");
    for text in &texts {
        assert!(
            !text.to_ascii_lowercase().contains("it has code in "),
            "{label}: anti-slop violation — found robotic `it has code in ` filler in {text:?}"
        );
    }
}

/// Asserts Quiz choice labels are synced 1-to-1 with 3D `QuizFocus` markers.
pub(super) fn assert_quiz_sync(
    window: &Entity<ShellWindow>,
    cx: &mut VisualTestContext,
    expect_exact_four: bool,
    label: &str,
) {
    let (sheet, focus) = window.read_with(cx, |w, _| w.qa_quiz_labels_and_focus());
    if expect_exact_four {
        assert_eq!(
            sheet,
            vec!["A", "B", "C", "D"],
            "{label}: Quiz sheet must display 4 strictly unique ordered labels A/B/C/D"
        );
    } else {
        assert!(
            sheet.len() >= 2,
            "{label}: expected quiz choices, got {sheet:?}"
        );
    }
    assert_eq!(
        focus, sheet,
        "{label}: 3D QuizFocus markers must stay synced 1-to-1 with Quiz sheet choices"
    );
}
