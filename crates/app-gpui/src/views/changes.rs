//! Plain-English Git Changes main canvas matching `AeLRk.png`.
//!
//! Displays two unified macOS-style inset grouped sheets:
//! 1. `Changed in your app`: clickable modified/added/deleted files with
//!    official Simple Icons, plain-English roles, and 5-block proportional
//!    diff meters (`+N -M`).
//! 2. `What else uses these changes`: untouched connected files (with real
//!    `Inspect link` buttons) and related tests (with real `Copy test` buttons),
//!    bridged to the selected changed file by a crisp coral connector wire.

use std::path::Path;
use std::process::Command;
use std::rc::Rc;

use gpui::{
    canvas, div, point, px, rgb, rgba, svg, AnyElement, ClickEvent, FontWeight, InteractiveElement,
    IntoElement, ParentElement, PathBuilder, SharedString, StatefulInteractiveElement, Styled,
    Window,
};
use und_core::impact::{AffectedFile, ChangeStatus, ChangedFile, Impact};
use und_core::lang::is_test_path;
use und_core::plain::plain_role_for_file;
use und_core::view::GraphIndex;

use crate::assets::{FONT_MONO_FAMILY, FONT_UI_FAMILY};
use crate::canvas::territory::{icon_for_card, icon_tint, RESPONSIVE_STACK_WIDTH};
use crate::state::{ChangesStateSlot, GitCommitOption};
use crate::theme::{ThemeMode, ThemeTokens};

/// Uniform height (px) for rows in the two inset grouped sheets so the center
/// coral connector wire aligns cleanly between selected and affected rows.
const SHEET_ROW_H: f32 = 82.0;
const SHEET_ROW_GAP: f32 = 8.0;
const SHEET_INNER_PAD: f32 = 10.0;

/// One block inside the 5-block proportional Git diff meter.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiffBlockKind {
    Added,
    Deleted,
    Neutral,
}

/// Computes the exact 5-block proportional diff meter for `+added -deleted`.
pub fn compute_diff_meter(added: u32, deleted: u32) -> [DiffBlockKind; 5] {
    let total = added.saturating_add(deleted);
    if total == 0 {
        return [DiffBlockKind::Neutral; 5];
    }

    let mut blocks = [DiffBlockKind::Neutral; 5];
    if deleted == 0 {
        let filled = (added as usize).min(5);
        for slot in blocks.iter_mut().take(filled) {
            *slot = DiffBlockKind::Added;
        }
        return blocks;
    }
    if added == 0 {
        let filled = (deleted as usize).min(5);
        for slot in blocks.iter_mut().take(filled) {
            *slot = DiffBlockKind::Deleted;
        }
        return blocks;
    }

    let filled = (total as usize).clamp(2, 5);
    let raw_added = ((added as f64 / total as f64) * filled as f64).round() as usize;
    let add_count = raw_added.clamp(1, filled - 1);
    let del_count = filled - add_count;

    for slot in blocks.iter_mut().take(add_count) {
        *slot = DiffBlockKind::Added;
    }
    for slot in blocks.iter_mut().skip(add_count).take(del_count) {
        *slot = DiffBlockKind::Deleted;
    }
    blocks
}

/// High-level display category for the Changes tab (used by UI and unit tests).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChangesViewKind {
    Loading,
    NotGitRepo,
    NoCommitsYet,
    Error,
    EmptyCleanTree,
    HasChanges,
}

/// Classifies the current `ChangesStateSlot` into its exact visual state.
pub fn classify_changes_state(state: &ChangesStateSlot) -> ChangesViewKind {
    if state.loading && state.impact.is_none() {
        return ChangesViewKind::Loading;
    }
    if let Some(ref err) = state.error {
        let lower = err.to_ascii_lowercase();
        if lower.contains("not a git project") || lower.contains("not a git repository") {
            return ChangesViewKind::NotGitRepo;
        }
        if lower.contains("no commits yet") {
            return ChangesViewKind::NoCommitsYet;
        }
        return ChangesViewKind::Error;
    }
    match &state.impact {
        Some(impact) if !impact.changed.is_empty() => ChangesViewKind::HasChanges,
        Some(_) => ChangesViewKind::EmptyCleanTree,
        None => ChangesViewKind::Loading,
    }
}

pub type ChangesUnitAction = Rc<dyn Fn(&mut Window, &mut gpui::App)>;
pub type ChangesStringAction = Rc<dyn Fn(String, &mut Window, &mut gpui::App)>;

/// Callbacks emitted by the Changes main canvas.
pub struct ChangesActions {
    pub on_select_changed_file: ChangesStringAction,
    pub on_inspect_link: ChangesStringAction,
    pub on_copy_test: ChangesStringAction,
    pub on_refresh: ChangesUnitAction,
    pub on_toggle_commit_picker: ChangesUnitAction,
    pub on_select_commit: ChangesStringAction,
    pub on_return_to_map: ChangesUnitAction,
}

/// Inputs required to render one frame of the Changes main canvas.
pub struct ChangesCanvasProps<'a> {
    pub index: &'a GraphIndex,
    pub state: &'a ChangesStateSlot,
    pub theme: &'a ThemeTokens,
    pub window_width: f32,
}

/// Renders the left-hand plain-English Git Changes workspace.
pub fn render_changes_canvas(props: ChangesCanvasProps<'_>, actions: ChangesActions) -> AnyElement {
    let theme = props.theme;
    let kind = classify_changes_state(props.state);

    match kind {
        ChangesViewKind::Loading => render_status_card(
            "Checking Git changes",
            "Reading modified files and matching them against your code map.",
            theme,
            None,
            None,
        ),
        ChangesViewKind::NotGitRepo => render_status_card(
            "Not a Git project",
            "This folder does not track Git history yet. Run git init and make a first commit to review code changes here.",
            theme,
            Some(("Return to Map", actions.on_return_to_map)),
            None,
        ),
        ChangesViewKind::NoCommitsYet => render_status_card(
            "No Git commits yet",
            "Make a first commit in this folder so und has a baseline to compare your edits against.",
            theme,
            Some(("Return to Map", actions.on_return_to_map)),
            Some(("Refresh", actions.on_refresh)),
        ),
        ChangesViewKind::Error => render_status_card(
            "Could not compare changes",
            props
                .state
                .error
                .as_deref()
                .unwrap_or("Git could not read changes for this comparison target."),
            theme,
            Some(("Compare with HEAD", {
                let cb = Rc::clone(&actions.on_select_commit);
                Rc::new(move |w, cx| cb("HEAD".to_string(), w, cx))
            })),
            Some(("Return to Map", actions.on_return_to_map)),
        ),
        ChangesViewKind::EmptyCleanTree => {
            let can_compare_prev = props
                .state
                .recent_commits
                .iter()
                .any(|c| c.rev == "HEAD~1");
            let secondary = if can_compare_prev && props.state.since == "HEAD" {
                let cb = Rc::clone(&actions.on_select_commit);
                Some((
                    "Compare with previous commit",
                    Rc::new(move |w: &mut Window, cx: &mut gpui::App| {
                        cb("HEAD~1".to_string(), w, cx);
                    }) as ChangesUnitAction,
                ))
            } else {
                Some(("Return to Map", actions.on_return_to_map))
            };
            render_status_card(
                "No changes yet",
                "Edit any file and press Refresh to see what changed and what else relies on it.",
                theme,
                Some(("Refresh", actions.on_refresh)),
                secondary,
            )
        }
        ChangesViewKind::HasChanges => {
            let Some(impact) = props.state.impact.as_ref() else {
                return div().flex_1().into_any_element();
            };
            render_populated_changes(props.index, props.state, impact, theme, props.window_width, actions)
        }
    }
}

/// Renders the populated 2-sheet Changes workspace matching `AeLRk.png`.
fn render_populated_changes(
    index: &GraphIndex,
    state: &ChangesStateSlot,
    impact: &Impact,
    theme: &ThemeTokens,
    window_width: f32,
    actions: ChangesActions,
) -> AnyElement {
    let selected_path = state
        .selected_file
        .as_deref()
        .or_else(|| impact.changed.first().map(|f| f.path.as_str()));
    let selected_changed =
        selected_path.and_then(|path| impact.changed.iter().find(|f| f.path == path));

    // Separate untouched non-test dependents from related test files so nothing duplicates.
    let non_test_affected: Vec<&AffectedFile> = impact
        .affected
        .iter()
        .filter(|aff| !is_test_path(&aff.path))
        .collect();

    let summary_line = format_changes_summary(
        impact.changed.len(),
        non_test_affected.len(),
        impact.tests.len(),
    );

    let comparison_heading = comparison_title(&impact.since);
    let on_refresh = Rc::clone(&actions.on_refresh);
    let on_toggle_picker = Rc::clone(&actions.on_toggle_commit_picker);

    let header_bar = div()
        .w_full()
        .rounded(px(14.0))
        .bg(rgb(theme.surface_primary))
        .border_1()
        .border_color(rgba(theme.border_subtle))
        .px(px(18.0))
        .py(px(14.0))
        .flex()
        .items_center()
        .justify_between()
        .gap(px(12.0))
        .child(
            div()
                .min_w_0()
                .flex_1()
                .flex()
                .flex_col()
                .gap(px(4.0))
                .child(
                    div()
                        .flex()
                        .items_baseline()
                        .gap(px(9.0))
                        .child(
                            div()
                                .font_family(FONT_UI_FAMILY)
                                .text_size(px(14.0))
                                .font_weight(FontWeight::BOLD)
                                .text_color(rgb(theme.text_primary))
                                .child(comparison_heading),
                        )
                        .child(
                            div()
                                .font_family(FONT_MONO_FAMILY)
                                .text_size(px(12.0))
                                .text_color(rgb(theme.text_muted))
                                .child(impact.since.clone()),
                        ),
                )
                .child(
                    div()
                        .font_family(FONT_UI_FAMILY)
                        .text_size(px(12.5))
                        .text_color(rgb(theme.text_secondary))
                        .child(summary_line),
                ),
        )
        .child(
            div()
                .flex_shrink_0()
                .flex()
                .items_center()
                .gap(px(8.0))
                .child(
                    div()
                        .id("changes-refresh-btn")
                        .h(px(34.0))
                        .px(px(13.0))
                        .rounded(px(9.0))
                        .bg(rgb(theme.surface_elevated))
                        .border_1()
                        .border_color(rgba(theme.border_subtle))
                        .cursor_pointer()
                        .flex()
                        .items_center()
                        .justify_center()
                        .font_family(FONT_UI_FAMILY)
                        .text_size(px(12.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(theme.text_primary))
                        .hover(|s| s.border_color(rgba(theme.border_strong)))
                        .on_click(move |_: &ClickEvent, window, cx| on_refresh(window, cx))
                        .child(if state.loading {
                            "Refreshing..."
                        } else {
                            "Refresh"
                        }),
                )
                .child(
                    div()
                        .id("changes-commit-picker-btn")
                        .h(px(34.0))
                        .px(px(14.0))
                        .rounded(px(9.0))
                        .bg(rgb(theme.surface_elevated))
                        .border_1()
                        .border_color(if state.commit_picker_open {
                            rgba(theme.border_strong)
                        } else {
                            rgba(theme.border_subtle)
                        })
                        .cursor_pointer()
                        .flex()
                        .items_center()
                        .justify_center()
                        .font_family(FONT_UI_FAMILY)
                        .text_size(px(12.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(theme.text_primary))
                        .hover(|s| s.border_color(rgba(theme.border_strong)))
                        .on_click(move |_: &ClickEvent, window, cx| on_toggle_picker(window, cx))
                        .child("Change commit"),
                ),
        );

    let commit_picker = state.commit_picker_open.then(|| {
        render_commit_picker(
            &state.recent_commits,
            &state.since,
            theme,
            Rc::clone(&actions.on_select_commit),
        )
    });

    // Left sheet rows: Edited files (`Changed in your app`)
    let selected_changed_idx =
        selected_path.and_then(|sel| impact.changed.iter().position(|f| f.path == sel));
    let changed_rows: Vec<AnyElement> = impact
        .changed
        .iter()
        .enumerate()
        .map(|(idx, file)| {
            let is_selected = selected_path == Some(file.path.as_str());
            render_changed_file_row(
                idx,
                file,
                is_selected,
                index,
                theme,
                Rc::clone(&actions.on_select_changed_file),
            )
        })
        .collect();

    // Right sheet rows: Connected files + Related tests (`What else uses these changes`)
    let mut connected_right_indices: Vec<usize> = Vec::new();
    let mut right_rows: Vec<AnyElement> = Vec::new();

    for (idx, aff) in non_test_affected.iter().enumerate() {
        let is_linked = selected_changed.is_some_and(|sel| affected_links_to_changed(aff, sel));
        if is_linked {
            connected_right_indices.push(idx);
        }
        right_rows.push(render_affected_file_row(
            idx,
            aff,
            is_linked,
            index,
            theme,
            Rc::clone(&actions.on_inspect_link),
        ));
    }

    for (test_idx, test_path) in impact.tests.iter().enumerate() {
        right_rows.push(render_test_file_row(
            test_idx,
            test_path,
            index,
            theme,
            Rc::clone(&actions.on_copy_test),
        ));
    }

    let right_sheet_body: AnyElement = if right_rows.is_empty() {
        div()
            .w_full()
            .rounded(px(14.0))
            .bg(rgb(theme.surface_primary))
            .border_1()
            .border_color(rgba(theme.border_subtle))
            .p(px(18.0))
            .flex()
            .flex_col()
            .gap(px(6.0))
            .child(
                div()
                    .font_family(FONT_UI_FAMILY)
                    .text_size(px(13.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(theme.text_primary))
                    .child("No untouched callers found"),
            )
            .child(
                div()
                    .font_family(FONT_UI_FAMILY)
                    .text_size(px(12.5))
                    .line_height(px(18.0))
                    .text_color(rgb(theme.text_secondary))
                    .child("Other files in this project do not rely on the edited symbols."),
            )
            .into_any_element()
    } else {
        div()
            .w_full()
            .rounded(px(14.0))
            .bg(rgb(theme.surface_primary))
            .border_1()
            .border_color(rgba(theme.border_subtle))
            .p(px(SHEET_INNER_PAD))
            .flex()
            .flex_col()
            .gap(px(SHEET_ROW_GAP))
            .children(right_rows)
            .into_any_element()
    };

    let left_sheet = div()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .gap(px(10.0))
        .child(
            div()
                .px(px(4.0))
                .font_family(FONT_UI_FAMILY)
                .text_size(px(13.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(theme.text_primary))
                .child("Changed in your app"),
        )
        .child(
            div()
                .w_full()
                .rounded(px(14.0))
                .bg(rgb(theme.surface_primary))
                .border_1()
                .border_color(rgba(theme.border_subtle))
                .p(px(SHEET_INNER_PAD))
                .flex()
                .flex_col()
                .gap(px(SHEET_ROW_GAP))
                .children(changed_rows),
        );

    let right_sheet = div()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .gap(px(10.0))
        .child(
            div()
                .px(px(4.0))
                .font_family(FONT_UI_FAMILY)
                .text_size(px(13.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(theme.text_primary))
                .child("What else uses these changes"),
        )
        .child(right_sheet_body);

    let stack_sheets = window_width < RESPONSIVE_STACK_WIDTH;
    let sheets_grid: AnyElement = if stack_sheets {
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(18.0))
            .child(left_sheet)
            .child(right_sheet)
            .into_any_element()
    } else {
        let left_count = impact.changed.len();
        let right_count = non_test_affected.len() + impact.tests.len();
        let max_rows = left_count.max(right_count).max(1);
        let bridge_h = SHEET_INNER_PAD * 2.0
            + (max_rows as f32) * SHEET_ROW_H
            + (max_rows.saturating_sub(1) as f32) * SHEET_ROW_GAP;
        let coral_color = theme.accent_danger;

        let connector = div().w(px(30.0)).flex_shrink_0().pt(px(28.0)).child(
            canvas(
                |_, _, _| (),
                move |b, _, window, _| {
                    let Some(src_idx) = selected_changed_idx else {
                        return;
                    };
                    if connected_right_indices.is_empty() {
                        return;
                    }
                    let src_y = f32::from(b.origin.y)
                        + SHEET_INNER_PAD
                        + (src_idx as f32) * (SHEET_ROW_H + SHEET_ROW_GAP)
                        + SHEET_ROW_H * 0.5;
                    let left_x = f32::from(b.origin.x);
                    let right_x = left_x + f32::from(b.size.width);
                    let mid_x = left_x + f32::from(b.size.width) * 0.5;

                    for &dst_idx in &connected_right_indices {
                        let dst_y = f32::from(b.origin.y)
                            + SHEET_INNER_PAD
                            + (dst_idx as f32) * (SHEET_ROW_H + SHEET_ROW_GAP)
                            + SHEET_ROW_H * 0.5;
                        let pts = [
                            (left_x, src_y),
                            (mid_x, src_y),
                            (mid_x, dst_y),
                            (right_x, dst_y),
                        ];
                        if let Some(path) = build_orthogonal_connector(&pts, 7.0, 2.0) {
                            window.paint_path(path, rgb(coral_color));
                        }
                    }
                },
            )
            .w_full()
            .h(px(bridge_h)),
        );

        div()
            .w_full()
            .flex()
            .items_start()
            .child(left_sheet)
            .child(connector)
            .child(right_sheet)
            .into_any_element()
    };

    // Bottom risk callout card when untouched non-test files rely on edited code.
    let risk_banner =
        build_risk_callout(index, selected_changed, &non_test_affected).map(|(title, detail)| {
            div()
                .w_full()
                .rounded(px(14.0))
                .bg(rgb(theme.surface_primary))
                .border_1()
                .border_color(rgba(theme.border_subtle))
                .px(px(18.0))
                .py(px(14.0))
                .flex()
                .flex_col()
                .gap(px(5.0))
                .child(
                    div()
                        .font_family(FONT_UI_FAMILY)
                        .text_size(px(13.5))
                        .font_weight(FontWeight::BOLD)
                        .text_color(rgb(theme.text_primary))
                        .child(title),
                )
                .child(
                    div()
                        .font_family(FONT_UI_FAMILY)
                        .text_size(px(12.5))
                        .line_height(px(18.5))
                        .text_color(rgb(theme.text_secondary))
                        .child(detail),
                )
        });

    div()
        .id("changes-canvas-scroll")
        .flex_1()
        .min_w_0()
        .h_full()
        .overflow_y_scroll()
        .bg(rgb(theme.canvas_bg))
        .p(px(22.0))
        .child(
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(18.0))
                .child(header_bar)
                .children(commit_picker)
                .child(sheets_grid)
                .children(risk_banner),
        )
        .into_any_element()
}

/// Renders one clickable changed file row with official Simple Icon and 5-block diff meter.
fn render_changed_file_row(
    idx: usize,
    file: &ChangedFile,
    is_selected: bool,
    index: &GraphIndex,
    theme: &ThemeTokens,
    on_select: ChangesStringAction,
) -> AnyElement {
    let icon = icon_for_card("file", &file.path);
    let role = file_role_label(index, &file.path);
    let file_path_line = path_line(&role, &file.path);
    let summary = describe_changed_file(file);
    let meter = compute_diff_meter(file.added_lines, file.deleted_lines);
    let target = file.path.clone();

    let meter_blocks = meter
        .into_iter()
        .map(|block| {
            let color = match block {
                DiffBlockKind::Added => rgb(theme.accent_success),
                DiffBlockKind::Deleted => rgb(theme.accent_danger),
                DiffBlockKind::Neutral => rgba(theme.border_subtle),
            };
            div().w(px(6.5)).h(px(10.0)).rounded(px(2.0)).bg(color)
        })
        .collect::<Vec<_>>();

    let added_label = (file.added_lines > 0).then(|| format!("+{}", file.added_lines));
    let deleted_label = (file.deleted_lines > 0).then(|| format!("-{}", file.deleted_lines));

    div()
        .id(SharedString::from(format!("changed-file-row-{idx}")))
        .w_full()
        .h(px(SHEET_ROW_H))
        .rounded(px(11.0))
        .px(px(13.0))
        .py(px(10.0))
        .bg(if is_selected {
            rgb(theme.surface_elevated)
        } else {
            rgba(0x0000_0000)
        })
        .border_1()
        .border_color(if is_selected {
            rgba(theme.border_strong)
        } else {
            rgba(0x0000_0000)
        })
        .cursor_pointer()
        .hover(|s| {
            s.bg(rgb(theme.surface_elevated))
                .border_color(rgba(theme.border_subtle))
        })
        .on_click(move |_: &ClickEvent, window, cx| on_select(target.clone(), window, cx))
        .flex()
        .flex_col()
        .justify_between()
        .child(
            div()
                .w_full()
                .flex()
                .items_start()
                .justify_between()
                .gap(px(10.0))
                .child(
                    div()
                        .min_w_0()
                        .flex_1()
                        .flex()
                        .items_start()
                        .gap(px(9.0))
                        .children(icon.map(|path| {
                            svg()
                                .path(path)
                                .w(px(15.0))
                                .h(px(15.0))
                                .mt(px(2.0))
                                .flex_shrink_0()
                                .text_color(rgb(icon_tint(path, theme)))
                        }))
                        .child(
                            div()
                                .min_w_0()
                                .flex_1()
                                .flex()
                                .flex_col()
                                .gap(px(2.0))
                                .child(
                                    div()
                                        .truncate()
                                        .font_family(FONT_UI_FAMILY)
                                        .text_size(px(13.5))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(theme.text_primary))
                                        .child(role),
                                )
                                .children(file_path_line.map(|line| {
                                    div()
                                        .truncate()
                                        .font_family(FONT_MONO_FAMILY)
                                        .text_size(px(11.0))
                                        .text_color(rgb(theme.text_muted))
                                        .child(line)
                                })),
                        ),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .gap(px(7.0))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(2.5))
                                .children(meter_blocks),
                        )
                        .children(added_label.map(|label| {
                            div()
                                .font_family(FONT_MONO_FAMILY)
                                .text_size(px(11.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(theme.accent_success))
                                .child(label)
                        }))
                        .children(deleted_label.map(|label| {
                            div()
                                .font_family(FONT_MONO_FAMILY)
                                .text_size(px(11.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(theme.accent_danger))
                                .child(label)
                        })),
                ),
        )
        .child(
            div()
                .truncate()
                .font_family(FONT_UI_FAMILY)
                .text_size(px(12.0))
                .text_color(rgb(theme.text_secondary))
                .child(summary),
        )
        .into_any_element()
}

/// Renders one untouched connected file row with real `Inspect link` button.
fn render_affected_file_row(
    idx: usize,
    aff: &AffectedFile,
    is_linked: bool,
    index: &GraphIndex,
    theme: &ThemeTokens,
    on_inspect: ChangesStringAction,
) -> AnyElement {
    let icon = icon_for_card("file", &aff.path);
    let role = file_role_label(index, &aff.path);
    let aff_path_line = path_line(&role, &aff.path);
    let reason = describe_affected_file(aff, index);
    let target = aff.path.clone();

    let linked_border = match theme.mode {
        ThemeMode::Dark => rgba((theme.accent_danger << 8) | 0x66),
        ThemeMode::Light => rgba((theme.accent_danger << 8) | 0x55),
    };
    let linked_bg = match theme.mode {
        ThemeMode::Dark => rgba((theme.accent_danger << 8) | 0x10),
        ThemeMode::Light => rgba((theme.accent_danger << 8) | 0x0C),
    };

    div()
        .id(SharedString::from(format!("affected-file-row-{idx}")))
        .w_full()
        .h(px(SHEET_ROW_H))
        .rounded(px(11.0))
        .px(px(13.0))
        .py(px(10.0))
        .bg(if is_linked {
            linked_bg
        } else {
            rgba(0x0000_0000)
        })
        .border_1()
        .border_color(if is_linked {
            linked_border
        } else {
            rgba(0x0000_0000)
        })
        .flex()
        .flex_col()
        .justify_between()
        .child(
            div()
                .w_full()
                .flex()
                .items_start()
                .justify_between()
                .gap(px(10.0))
                .child(
                    div()
                        .min_w_0()
                        .flex_1()
                        .flex()
                        .items_start()
                        .gap(px(9.0))
                        .children(icon.map(|path| {
                            svg()
                                .path(path)
                                .w(px(15.0))
                                .h(px(15.0))
                                .mt(px(2.0))
                                .flex_shrink_0()
                                .text_color(rgb(icon_tint(path, theme)))
                        }))
                        .child(
                            div()
                                .min_w_0()
                                .flex_1()
                                .flex()
                                .flex_col()
                                .gap(px(2.0))
                                .child(
                                    div()
                                        .truncate()
                                        .font_family(FONT_UI_FAMILY)
                                        .text_size(px(13.5))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(theme.text_primary))
                                        .child(role),
                                )
                                .children(aff_path_line.map(|line| {
                                    div()
                                        .truncate()
                                        .font_family(FONT_MONO_FAMILY)
                                        .text_size(px(11.0))
                                        .text_color(rgb(theme.text_muted))
                                        .child(line)
                                })),
                        ),
                )
                .child(
                    div()
                        .id(SharedString::from(format!("inspect-link-btn-{idx}")))
                        .flex_shrink_0()
                        .h(px(30.0))
                        .px(px(12.0))
                        .rounded(px(8.0))
                        .bg(rgb(theme.surface_elevated))
                        .border_1()
                        .border_color(rgba(theme.border_subtle))
                        .cursor_pointer()
                        .flex()
                        .items_center()
                        .justify_center()
                        .font_family(FONT_UI_FAMILY)
                        .text_size(px(12.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(theme.text_primary))
                        .hover(|s| s.border_color(rgba(theme.border_strong)))
                        .on_click(move |_: &ClickEvent, window, cx| {
                            on_inspect(target.clone(), window, cx);
                        })
                        .child("Inspect link"),
                ),
        )
        .child(
            div()
                .truncate()
                .font_family(FONT_UI_FAMILY)
                .text_size(px(12.0))
                .text_color(rgb(theme.text_secondary))
                .child(reason),
        )
        .into_any_element()
}

/// Renders one related test file row with real `Copy test` button.
fn render_test_file_row(
    idx: usize,
    test_path: &str,
    index: &GraphIndex,
    theme: &ThemeTokens,
    on_copy_test: ChangesStringAction,
) -> AnyElement {
    let icon = icon_for_card("file", test_path);
    let role = file_role_label(index, test_path);
    let cmd = suggested_test_command(test_path);

    div()
        .id(SharedString::from(format!("related-test-row-{idx}")))
        .w_full()
        .h(px(SHEET_ROW_H))
        .rounded(px(11.0))
        .px(px(13.0))
        .py(px(10.0))
        .flex()
        .flex_col()
        .justify_between()
        .child(
            div()
                .w_full()
                .flex()
                .items_start()
                .justify_between()
                .gap(px(10.0))
                .child(
                    div()
                        .min_w_0()
                        .flex_1()
                        .flex()
                        .items_start()
                        .gap(px(9.0))
                        .children(icon.map(|path| {
                            svg()
                                .path(path)
                                .w(px(15.0))
                                .h(px(15.0))
                                .mt(px(2.0))
                                .flex_shrink_0()
                                .text_color(rgb(icon_tint(path, theme)))
                        }))
                        .child(
                            div()
                                .min_w_0()
                                .flex_1()
                                .flex()
                                .flex_col()
                                .gap(px(2.0))
                                .child(
                                    div()
                                        .truncate()
                                        .font_family(FONT_UI_FAMILY)
                                        .text_size(px(13.5))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(theme.text_primary))
                                        .child(role),
                                )
                                .child(
                                    div()
                                        .truncate()
                                        .font_family(FONT_MONO_FAMILY)
                                        .text_size(px(11.0))
                                        .text_color(rgb(theme.text_muted))
                                        .child(test_path.to_string()),
                                ),
                        ),
                )
                .child(
                    div()
                        .id(SharedString::from(format!("copy-test-btn-{idx}")))
                        .flex_shrink_0()
                        .h(px(30.0))
                        .px(px(12.0))
                        .rounded(px(8.0))
                        .bg(rgb(theme.surface_elevated))
                        .border_1()
                        .border_color(rgba(theme.border_subtle))
                        .cursor_pointer()
                        .flex()
                        .items_center()
                        .justify_center()
                        .font_family(FONT_UI_FAMILY)
                        .text_size(px(12.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(theme.text_primary))
                        .hover(|s| s.border_color(rgba(theme.border_strong)))
                        .on_click(move |_: &ClickEvent, window, cx| {
                            on_copy_test(cmd.clone(), window, cx);
                        })
                        .child("Copy test"),
                ),
        )
        .child(
            div()
                .truncate()
                .font_family(FONT_UI_FAMILY)
                .text_size(px(12.0))
                .text_color(rgb(theme.text_secondary))
                .child("Covers edited code paths and verifies links"),
        )
        .into_any_element()
}

/// Renders the inline Git commit selector tray toggled by `Change commit`.
fn render_commit_picker(
    commits: &[GitCommitOption],
    active_since: &str,
    theme: &ThemeTokens,
    on_select: ChangesStringAction,
) -> AnyElement {
    let rows = commits
        .iter()
        .enumerate()
        .map(|(idx, commit)| {
            let selected = commit.rev == active_since;
            let rev = commit.rev.clone();
            let cb = Rc::clone(&on_select);
            div()
                .id(SharedString::from(format!("commit-option-{idx}")))
                .w_full()
                .rounded(px(9.0))
                .px(px(12.0))
                .py(px(8.0))
                .bg(if selected {
                    rgb(theme.surface_elevated)
                } else {
                    rgba(0x0000_0000)
                })
                .border_1()
                .border_color(if selected {
                    rgba(theme.border_strong)
                } else {
                    rgba(0x0000_0000)
                })
                .cursor_pointer()
                .hover(|s| s.bg(rgb(theme.surface_elevated)))
                .on_click(move |_: &ClickEvent, window, cx| cb(rev.clone(), window, cx))
                .flex()
                .items_center()
                .justify_between()
                .gap(px(12.0))
                .child(
                    div()
                        .min_w_0()
                        .flex_1()
                        .flex()
                        .items_baseline()
                        .gap(px(10.0))
                        .child(
                            div()
                                .flex_shrink_0()
                                .font_family(FONT_MONO_FAMILY)
                                .text_size(px(12.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(theme.accent_outgoing))
                                .child(commit.rev.clone()),
                        )
                        .child(
                            div()
                                .truncate()
                                .font_family(FONT_UI_FAMILY)
                                .text_size(px(12.5))
                                .text_color(rgb(theme.text_primary))
                                .child(commit.subject.clone()),
                        ),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .font_family(FONT_UI_FAMILY)
                        .text_size(px(11.5))
                        .text_color(rgb(theme.text_muted))
                        .child(commit.label.clone()),
                )
        })
        .collect::<Vec<_>>();

    div()
        .w_full()
        .rounded(px(14.0))
        .bg(rgb(theme.surface_primary))
        .border_1()
        .border_color(rgba(theme.border_subtle))
        .p(px(8.0))
        .flex()
        .flex_col()
        .gap(px(3.0))
        .children(rows)
        .into_any_element()
}

/// Renders a clean centered status card for empty working tree, non-Git folder, or loading.
fn render_status_card(
    title: &str,
    body: &str,
    theme: &ThemeTokens,
    primary_action: Option<(&str, ChangesUnitAction)>,
    secondary_action: Option<(&str, ChangesUnitAction)>,
) -> AnyElement {
    let has_actions = primary_action.is_some() || secondary_action.is_some();

    div()
        .flex_1()
        .min_w_0()
        .h_full()
        .bg(rgb(theme.canvas_bg))
        .p(px(32.0))
        .flex()
        .items_center()
        .justify_center()
        .child(
            div()
                .w_full()
                .max_w(px(500.0))
                .rounded(px(16.0))
                .bg(rgb(theme.surface_primary))
                .border_1()
                .border_color(rgba(theme.border_subtle))
                .p(px(26.0))
                .flex()
                .flex_col()
                .gap(px(14.0))
                .child(
                    div()
                        .font_family(FONT_UI_FAMILY)
                        .text_size(px(19.0))
                        .font_weight(FontWeight::BOLD)
                        .text_color(rgb(theme.text_primary))
                        .child(title.to_string()),
                )
                .child(
                    div()
                        .font_family(FONT_UI_FAMILY)
                        .text_size(px(13.5))
                        .line_height(px(20.0))
                        .text_color(rgb(theme.text_secondary))
                        .child(body.to_string()),
                )
                .children(has_actions.then(|| {
                    div()
                        .pt(px(4.0))
                        .flex()
                        .items_center()
                        .gap(px(10.0))
                        .children(primary_action.map(|(label, cb)| {
                            div()
                                .id("changes-status-primary-btn")
                                .h(px(38.0))
                                .px(px(18.0))
                                .rounded(px(10.0))
                                .bg(rgb(theme.primary_cta_bg))
                                .border_1()
                                .border_color(rgba(theme.border_strong))
                                .cursor_pointer()
                                .flex()
                                .items_center()
                                .justify_center()
                                .font_family(FONT_UI_FAMILY)
                                .text_size(px(13.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(theme.primary_cta_text))
                                .on_click(move |_: &ClickEvent, window, cx| cb(window, cx))
                                .child(label.to_string())
                        }))
                        .children(secondary_action.map(|(label, cb)| {
                            div()
                                .id("changes-status-secondary-btn")
                                .h(px(38.0))
                                .px(px(16.0))
                                .rounded(px(10.0))
                                .bg(rgb(theme.surface_elevated))
                                .border_1()
                                .border_color(rgba(theme.border_subtle))
                                .cursor_pointer()
                                .flex()
                                .items_center()
                                .justify_center()
                                .font_family(FONT_UI_FAMILY)
                                .text_size(px(12.5))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(rgb(theme.text_primary))
                                .hover(|s| s.border_color(rgba(theme.border_strong)))
                                .on_click(move |_: &ClickEvent, window, cx| cb(window, cx))
                                .child(label.to_string())
                        }))
                })),
        )
        .into_any_element()
}

/// Loads recent Git commit options for the `Change commit` picker (runs off-thread).
pub fn load_recent_commits(root: &Path) -> Vec<GitCommitOption> {
    let mut options = vec![GitCommitOption {
        rev: "HEAD".to_string(),
        label: "Working tree".to_string(),
        subject: "Uncommitted edits since last commit".to_string(),
    }];

    let output = Command::new("git")
        .arg("-C")
        .arg(root)
        .args([
            "-c",
            "core.fsmonitor=false",
            "log",
            "-n",
            "6",
            "--format=%h\t%s",
        ])
        .output();

    let Ok(output) = output else {
        return options;
    };
    if !output.status.success() {
        return options;
    }

    let stdout = String::from_utf8_lossy(&output.stdout);
    let log_lines: Vec<(&str, &str)> = stdout
        .lines()
        .filter_map(|line| line.split_once('\t'))
        .collect();

    if log_lines.len() >= 2 {
        options.push(GitCommitOption {
            rev: "HEAD~1".to_string(),
            label: "Previous commit".to_string(),
            subject: log_lines[1].1.to_string(),
        });
    }
    for (idx, &(hash, subject)) in log_lines.iter().skip(1).take(5).enumerate() {
        options.push(GitCommitOption {
            rev: hash.to_string(),
            label: if idx == 0 {
                "1 commit ago".to_string()
            } else {
                format!("{} commits ago", idx + 1)
            },
            subject: subject.to_string(),
        });
    }
    options
}

/// Returns `true` when untouched file `aff` directly calls or imports `changed`.
pub fn affected_links_to_changed(aff: &AffectedFile, changed: &ChangedFile) -> bool {
    if aff.imports.iter().any(|imp| imp == &changed.path) {
        return true;
    }
    let file_prefix = format!("{}#", changed.path);
    aff.uses.iter().any(|sym| {
        sym.id.starts_with(&file_prefix)
            || changed
                .symbols
                .iter()
                .any(|changed_sym| changed_sym.id == sym.id)
    })
}

/// Builds the bottom plain-English warning callout if untouched callers exist.
pub fn build_risk_callout(
    index: &GraphIndex,
    selected_changed: Option<&ChangedFile>,
    non_test_affected: &[&AffectedFile],
) -> Option<(String, String)> {
    if non_test_affected.is_empty() {
        return None;
    }

    let focused_affected: Vec<&AffectedFile> = match selected_changed {
        Some(changed) => {
            let matching: Vec<&AffectedFile> = non_test_affected
                .iter()
                .copied()
                .filter(|aff| affected_links_to_changed(aff, changed))
                .collect();
            if matching.is_empty() {
                non_test_affected.to_vec()
            } else {
                matching
            }
        }
        None => non_test_affected.to_vec(),
    };

    let first_aff = focused_affected.first()?;
    let aff_role = file_role_label(index, &first_aff.path);
    let changed_role = selected_changed
        .map(|f| file_role_label(index, &f.path))
        .unwrap_or_else(|| "Edited code".to_string());

    if focused_affected.len() == 1 {
        Some((
            format!("{aff_role} may break if you commit right now"),
            format!(
                "{changed_role} changed, and {aff_role} still relies on it without being edited."
            ),
        ))
    } else {
        let count = focused_affected.len();
        Some((
            format!("{count} connected files may need updates before committing"),
            format!(
                "{changed_role} changed, and {aff_role} plus {} other files rely on it without being edited.",
                count - 1
            ),
        ))
    }
}

/// Concise plain-English summary line for one edited file row.
pub fn describe_changed_file(file: &ChangedFile) -> String {
    match file.status {
        ChangeStatus::Added => "New file added to this project".to_string(),
        ChangeStatus::Deleted => "Removed from this project".to_string(),
        ChangeStatus::Renamed => "Renamed or moved in this project".to_string(),
        ChangeStatus::Modified => match file.symbols.as_slice() {
            [] if file.whole_file => "Updated imports or file-level code".to_string(),
            [] => "Edited lines inside this file".to_string(),
            [one] => format!("Updated {}", one.name),
            [one, two] => format!("Updated {} and {}", one.name, two.name),
            [one, two, rest @ ..] => {
                format!(
                    "Updated {}, {}, and {} more",
                    one.name,
                    two.name,
                    rest.len()
                )
            }
        },
    }
}

/// Concise plain-English explanation of why an untouched file is connected.
pub fn describe_affected_file(aff: &AffectedFile, index: &GraphIndex) -> String {
    if !aff.uses.is_empty() {
        let names: Vec<&str> = aff.uses.iter().take(2).map(|s| s.name.as_str()).collect();
        return format!("Calls {} and was not edited", names.join(", "));
    }
    if let Some(first_import) = aff.imports.first() {
        let imported_role = file_role_label(index, first_import);
        return format!("Imports {imported_role} and was not edited");
    }
    "Uses changed code and was not edited".to_string()
}

/// Returns a clean runnable test command for a related test file path.
pub fn suggested_test_command(test_path: &str) -> String {
    let lower = test_path.to_ascii_lowercase();
    if lower.ends_with(".rs") {
        if let Some(rest) = test_path.strip_prefix("crates/") {
            if let Some((crate_dir, _)) = rest.split_once('/') {
                return format!("cargo test -p und-{crate_dir}");
            }
        }
        let stem = test_path
            .rsplit('/')
            .next()
            .unwrap_or(test_path)
            .trim_end_matches(".rs");
        return format!("cargo test {stem}");
    }
    if lower.ends_with(".ts")
        || lower.ends_with(".tsx")
        || lower.ends_with(".js")
        || lower.ends_with(".jsx")
    {
        return format!("npx vitest run {test_path}");
    }
    if lower.ends_with(".py") {
        return format!("pytest {test_path}");
    }
    if lower.ends_with(".go") {
        let dir = test_path.rsplit_once('/').map(|(d, _)| d).unwrap_or(".");
        return format!("go test ./{dir}/...");
    }
    format!("Run test file {test_path}")
}

/// Formats the comparison header title for a Git ref.
pub fn comparison_title(since: &str) -> String {
    if since == "HEAD" {
        "Since last commit".to_string()
    } else if since == "HEAD~1" {
        "Since previous commit".to_string()
    } else {
        "Since commit".to_string()
    }
}

/// Formats the top summary count line (`3 files changed, 1 other screen affected, 2 tests to run`).
pub fn format_changes_summary(changed: usize, affected: usize, tests: usize) -> String {
    let changed_part = if changed == 1 {
        "1 file changed".to_string()
    } else {
        format!("{changed} files changed")
    };
    let affected_part = if affected == 1 {
        "1 connected file affected".to_string()
    } else {
        format!("{affected} connected files affected")
    };
    let tests_part = if tests == 1 {
        "1 test to run".to_string()
    } else {
        format!("{tests} tests to run")
    };
    format!("{changed_part}, {affected_part}, {tests_part}")
}

/// Resolves the plain-English role for a file path inside `GraphIndex`.
/// The second line under a file's name: where the file is. When the name
/// already is the file name, only the folder is left to say, and a file
/// at the top of the project has no second line.
pub fn path_line(role: &str, path: &str) -> Option<String> {
    let file_name = path.rsplit('/').next().unwrap_or(path);
    if role != file_name {
        return Some(path.to_string());
    }
    path.rsplit_once('/')
        .map(|(folder, _)| format!("{folder}/"))
}

pub fn file_role_label(index: &GraphIndex, path: &str) -> String {
    if let Some(idx) = index.node_index(path) {
        return plain_role_for_file(&index.nodes()[idx]);
    }
    path.rsplit('/').next().unwrap_or(path).to_string()
}

/// Builds a smooth rounded orthogonal stroke connector between two sheet rows.
fn build_orthogonal_connector(
    pts: &[(f32, f32)],
    corner_radius: f32,
    stroke_width: f32,
) -> Option<gpui::Path<gpui::Pixels>> {
    if pts.len() < 2 {
        return None;
    }
    let mut builder = PathBuilder::stroke(px(stroke_width));
    builder.move_to(point(px(pts[0].0), px(pts[0].1)));

    for i in 1..pts.len() - 1 {
        let prev = pts[i - 1];
        let curr = pts[i];
        let next = pts[i + 1];
        let dx1 = curr.0 - prev.0;
        let dy1 = curr.1 - prev.1;
        let len1 = (dx1 * dx1 + dy1 * dy1).sqrt();
        let dx2 = next.0 - curr.0;
        let dy2 = next.1 - curr.1;
        let len2 = (dx2 * dx2 + dy2 * dy2).sqrt();
        if len1 < 0.5 || len2 < 0.5 {
            builder.line_to(point(px(curr.0), px(curr.1)));
            continue;
        }
        let r = corner_radius.min(len1 * 0.45).min(len2 * 0.45);
        let p_in = (curr.0 - (dx1 / len1) * r, curr.1 - (dy1 / len1) * r);
        let p_out = (curr.0 + (dx2 / len2) * r, curr.1 + (dy2 / len2) * r);
        builder.line_to(point(px(p_in.0), px(p_in.1)));
        builder.curve_to(
            point(px(p_out.0), px(p_out.1)),
            point(px(curr.0), px(curr.1)),
        );
    }

    let last = pts[pts.len() - 1];
    builder.line_to(point(px(last.0), px(last.1)));
    builder.build().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_path_line_does_not_repeat_the_file_name() {
        assert_eq!(
            path_line("Quiz Sheet", "src/views/quiz_sheet.rs").as_deref(),
            Some("src/views/quiz_sheet.rs"),
            "a plain name says nothing about the file"
        );
        assert_eq!(
            path_line("logo.svg", "docs/assets/logo.svg").as_deref(),
            Some("docs/assets/"),
            "the name is the file name: only the folder is new"
        );
        assert_eq!(path_line(".gitignore", ".gitignore"), None);
    }
    use und_core::impact::Symbol;

    #[test]
    fn diff_meter_handles_zero_add_only_delete_only_and_mixed_ratios() {
        use DiffBlockKind::{Added as A, Deleted as D, Neutral as N};

        // 0 lines changed -> all neutral slots
        assert_eq!(compute_diff_meter(0, 0), [N, N, N, N, N]);

        // Additions only
        assert_eq!(compute_diff_meter(1, 0), [A, N, N, N, N]);
        assert_eq!(compute_diff_meter(3, 0), [A, A, A, N, N]);
        assert_eq!(compute_diff_meter(48, 0), [A, A, A, A, A]);

        // Deletions only
        assert_eq!(compute_diff_meter(0, 2), [D, D, N, N, N]);
        assert_eq!(compute_diff_meter(0, 12), [D, D, D, D, D]);

        // Mixed ratios: always shows at least 1 block for each non-zero side
        assert_eq!(compute_diff_meter(1, 1), [A, D, N, N, N]);
        assert_eq!(compute_diff_meter(24, 11), [A, A, A, D, D]);
        assert_eq!(compute_diff_meter(19, 7), [A, A, A, A, D]);
        assert_eq!(compute_diff_meter(100, 1), [A, A, A, A, D]);
        assert_eq!(compute_diff_meter(1, 100), [A, D, D, D, D]);
    }

    #[test]
    fn classifies_loading_empty_non_git_and_populated_states() {
        let mut slot = ChangesStateSlot {
            loading: true,
            ..ChangesStateSlot::default()
        };
        assert_eq!(classify_changes_state(&slot), ChangesViewKind::Loading);

        slot.apply_error(
            "/tmp/plain is not a git project, so there is no earlier version to compare with"
                .to_string(),
        );
        assert_eq!(classify_changes_state(&slot), ChangesViewKind::NotGitRepo);

        slot.apply_error("this project has no commits yet.".to_string());
        assert_eq!(classify_changes_state(&slot), ChangesViewKind::NoCommitsYet);

        slot.apply_impact(
            Impact {
                since: "HEAD".to_string(),
                changed: Vec::new(),
                affected: Vec::new(),
                tests: Vec::new(),
            },
            Vec::new(),
        );
        assert_eq!(
            classify_changes_state(&slot),
            ChangesViewKind::EmptyCleanTree
        );

        slot.apply_impact(
            Impact {
                since: "HEAD".to_string(),
                changed: vec![ChangedFile {
                    path: "ui/src/api.ts".to_string(),
                    status: ChangeStatus::Modified,
                    layer: None,
                    in_map: true,
                    symbols: vec![Symbol {
                        id: "ui/src/api.ts#fetchDeck".to_string(),
                        name: "fetchDeck".to_string(),
                    }],
                    whole_file: false,
                    added_lines: 24,
                    deleted_lines: 11,
                    diff_hunks: Vec::new(),
                }],
                affected: Vec::new(),
                tests: Vec::new(),
            },
            Vec::new(),
        );
        assert_eq!(classify_changes_state(&slot), ChangesViewKind::HasChanges);
        assert_eq!(slot.selected_file.as_deref(), Some("ui/src/api.ts"));
    }

    #[test]
    fn suggests_language_appropriate_test_commands() {
        assert_eq!(
            suggested_test_command("crates/core/src/rehearse.rs"),
            "cargo test -p und-core"
        );
        assert_eq!(
            suggested_test_command("ui/src/api.test.ts"),
            "npx vitest run ui/src/api.test.ts"
        );
        assert_eq!(
            suggested_test_command("tests/test_api.py"),
            "pytest tests/test_api.py"
        );
        assert_eq!(
            suggested_test_command("pkg/auth/auth_test.go"),
            "go test ./pkg/auth/..."
        );
    }

    #[test]
    fn changes_summary_has_zero_banned_glyphs() {
        let summary = format_changes_summary(3, 1, 2);
        assert_eq!(
            summary,
            "3 files changed, 1 connected file affected, 2 tests to run"
        );
        for banned in [
            '\u{2014}', '\u{00b7}', '\u{25cf}', '\u{25a1}', '\u{2190}', '\u{2192}',
        ] {
            assert!(!summary.contains(banned));
        }
    }
}
