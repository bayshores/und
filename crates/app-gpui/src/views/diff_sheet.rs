//! Docked 440px right-hand Diff Proof sheet matching `AeLRk.png`.
//!
//! Renders the selected `ChangedFile`'s plain-English summary, real unified
//! diff hunks (`ChangedFile::diff_hunks`) with tree-sitter syntax highlighting
//! strictly mapped to `ThemeTokens`, a `Recommended before committing` callout
//! when untouched callers depend on the edit, and 1-click `Copy note for
//! Claude`, `Show on Map`, and `Open in editor` actions.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::rc::Rc;

use gpui::prelude::FluentBuilder;
use gpui::{
    div, px, rgb, rgba, svg, AnyElement, ClickEvent, FontWeight, InteractiveElement, IntoElement,
    ParentElement, SharedString, StatefulInteractiveElement, Styled, Window,
};
use und_core::impact::{
    format_claude_note, AffectedFile, ChangeStatus, ChangedFile, DiffHunk, DiffLine, DiffLineKind,
    Impact,
};
use und_core::lang::is_test_path;
use und_core::plain::line_glosses;
use und_core::view::GraphIndex;

use crate::assets::{FONT_MONO_FAMILY, FONT_UI_FAMILY};
use crate::canvas::territory::{icon_for_card, icon_tint};
use crate::syntax::highlight_source;
use crate::theme::{ThemeMode, ThemeTokens};
use crate::views::changes::{affected_links_to_changed, file_role_label};
use crate::views::quiz_sheet::{dedent_highlighted_line, truncate_gloss};

pub type DiffStringAction = Rc<dyn Fn(String, &mut Window, &mut gpui::App)>;
pub type DiffOpenEditorAction = Rc<dyn Fn(String, u32, &mut Window, &mut gpui::App)>;

/// Callbacks emitted by the docked Diff Proof sheet.
pub struct DiffSheetActions {
    pub on_copy_claude_note: DiffStringAction,
    pub on_show_on_map: DiffStringAction,
    pub on_open_in_editor: DiffOpenEditorAction,
}

/// Inputs required to render one frame of the docked Diff Proof sheet.
pub struct DiffSheetProps<'a> {
    pub project_root: &'a Path,
    pub index: &'a GraphIndex,
    pub impact: &'a Impact,
    pub selected: &'a ChangedFile,
    pub copied_notice: Option<&'a str>,
    pub theme: &'a ThemeTokens,
}

/// Renders the docked 440px right-hand Diff Proof sheet.
pub fn render_diff_sheet(props: DiffSheetProps<'_>, actions: DiffSheetActions) -> AnyElement {
    let theme = props.theme;
    let file = props.selected;
    let role = file_role_label(props.index, &file.path);
    let icon = icon_for_card("file", &file.path);

    let linked_callers: Vec<&AffectedFile> = props
        .impact
        .affected
        .iter()
        .filter(|aff| !is_test_path(&aff.path) && affected_links_to_changed(aff, file))
        .collect();

    let summary_copy = build_diff_summary_copy(props.index, file, &linked_callers);
    let range_label = format_hunk_range_label(&file.diff_hunks);
    let first_line = first_changed_line(&file.diff_hunks);
    let claude_note = format_claude_note(props.impact, Some(&file.path));

    // Load optional line glosses from the current working file for added/context lines.
    let gloss_map = load_file_gloss_map(props.project_root, props.index, &file.path);

    let diff_box = render_diff_hunks_block(
        &file.path,
        &file.diff_hunks,
        &gloss_map,
        theme,
        Rc::clone(&actions.on_open_in_editor),
    );

    let recommendation_card = (!linked_callers.is_empty()).then(|| {
        let caller_names: Vec<String> = linked_callers
            .iter()
            .take(2)
            .map(|a| file_role_label(props.index, &a.path))
            .collect();
        let body = if linked_callers.len() == 1 {
            format!(
                "Paste the note below into Claude Code so it checks {} against this edit before you commit.",
                caller_names[0]
            )
        } else {
            format!(
                "Paste the note below into Claude Code so it checks {} and other untouched callers before you commit.",
                caller_names.join(", ")
            )
        };
        div()
            .w_full()
            .rounded(px(12.0))
            .bg(rgb(theme.surface_primary))
            .border_1()
            .border_color(rgba(theme.border_subtle))
            .px(px(14.0))
            .py(px(12.0))
            .flex()
            .flex_col()
            .gap(px(5.0))
            .child(
                div()
                    .font_family(FONT_UI_FAMILY)
                    .text_size(px(13.0))
                    .font_weight(FontWeight::BOLD)
                    .text_color(rgb(theme.text_primary))
                    .child("Recommended before committing"),
            )
            .child(
                div()
                    .font_family(FONT_UI_FAMILY)
                    .text_size(px(12.5))
                    .line_height(px(18.5))
                    .text_color(rgb(theme.text_secondary))
                    .child(body),
            )
    });

    let added_label = (file.added_lines > 0).then(|| format!("+{}", file.added_lines));
    let deleted_label = (file.deleted_lines > 0).then(|| format!("-{}", file.deleted_lines));

    let on_copy = actions.on_copy_claude_note;
    let on_map = actions.on_show_on_map;
    let on_open = actions.on_open_in_editor;
    let map_path = file.path.clone();
    let editor_path = file.path.clone();

    div()
        .id("docked-diff-proof-sheet")
        .w(px(440.0))
        .flex_shrink_0()
        .h_full()
        .bg(rgb(theme.surface_sheet))
        .border_l_1()
        .border_color(rgba(theme.border_subtle))
        .flex()
        .flex_col()
        .child(
            div()
                .id("diff-sheet-scroll-body")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .px(px(22.0))
                .pt(px(20.0))
                .pb(px(16.0))
                .flex()
                .flex_col()
                .gap(px(15.0))
                // 1. Header with icon, role, path, and +N -M counts
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(4.0))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap(px(10.0))
                                .child(
                                    div()
                                        .min_w_0()
                                        .flex_1()
                                        .flex()
                                        .items_center()
                                        .gap(px(9.0))
                                        .children(icon.map(|path| {
                                            svg()
                                                .path(path)
                                                .w(px(17.0))
                                                .h(px(17.0))
                                                .flex_shrink_0()
                                                .text_color(rgb(icon_tint(path, theme)))
                                        }))
                                        .child(
                                            div()
                                                .truncate()
                                                .font_family(FONT_UI_FAMILY)
                                                .text_size(px(16.0))
                                                .font_weight(FontWeight::BOLD)
                                                .text_color(rgb(theme.text_primary))
                                                .child(role),
                                        ),
                                )
                                .child(
                                    div()
                                        .flex_shrink_0()
                                        .flex()
                                        .items_center()
                                        .gap(px(7.0))
                                        .children(added_label.map(|label| {
                                            div()
                                                .font_family(FONT_MONO_FAMILY)
                                                .text_size(px(12.5))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(rgb(theme.accent_success))
                                                .child(label)
                                        }))
                                        .children(deleted_label.map(|label| {
                                            div()
                                                .font_family(FONT_MONO_FAMILY)
                                                .text_size(px(12.5))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(rgb(theme.accent_danger))
                                                .child(label)
                                        })),
                                ),
                        )
                        .child(
                            div()
                                .truncate()
                                .font_family(FONT_MONO_FAMILY)
                                .text_size(px(11.5))
                                .text_color(rgb(theme.text_muted))
                                .child(file.path.clone()),
                        ),
                )
                // 2. Plain-English summary
                .child(
                    div()
                        .font_family(FONT_UI_FAMILY)
                        .text_size(px(13.0))
                        .line_height(px(19.5))
                        .text_color(rgb(theme.text_secondary))
                        .child(summary_copy),
                )
                // 3. What changed in code header + unified diff hunks
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(8.0))
                        .child(
                            div()
                                .flex()
                                .items_baseline()
                                .justify_between()
                                .gap(px(8.0))
                                .child(
                                    div()
                                        .font_family(FONT_UI_FAMILY)
                                        .text_size(px(13.0))
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(rgb(theme.text_primary))
                                        .child("What changed in code"),
                                )
                                .child(
                                    div()
                                        .font_family(FONT_UI_FAMILY)
                                        .text_size(px(11.5))
                                        .text_color(rgb(theme.text_muted))
                                        .child(range_label),
                                ),
                        )
                        .child(diff_box),
                )
                // 4. Optional recommendation before committing
                .children(recommendation_card),
        )
        // Sticky bottom actions matching `AeLRk.png`
        .child(
            div()
                .flex_shrink_0()
                .px(px(22.0))
                .py(px(15.0))
                .bg(rgb(theme.surface_sheet))
                .border_t_1()
                .border_color(rgba(theme.border_subtle))
                .flex()
                .flex_col()
                .gap(px(9.0))
                .children(props.copied_notice.map(|notice| {
                    div()
                        .font_family(FONT_UI_FAMILY)
                        .text_size(px(12.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(theme.accent_success))
                        .child(notice.to_string())
                }))
                .child(
                    div()
                        .id("diff-copy-claude-note-btn")
                        .w_full()
                        .h(px(40.0))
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
                        .on_click(move |_: &ClickEvent, window, cx| {
                            on_copy(claude_note.clone(), window, cx);
                        })
                        .child("Copy note for Claude"),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .child(
                            div()
                                .id("diff-show-on-map-btn")
                                .flex_1()
                                .h(px(34.0))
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
                                .on_click(move |_: &ClickEvent, window, cx| {
                                    on_map(map_path.clone(), window, cx);
                                })
                                .child("Show on Map"),
                        )
                        .child(
                            div()
                                .id("diff-open-in-editor-btn")
                                .flex_1()
                                .h(px(34.0))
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
                                .on_click(move |_: &ClickEvent, window, cx| {
                                    on_open(editor_path.clone(), first_line, window, cx);
                                })
                                .child("Open in editor"),
                        ),
                ),
        )
        .into_any_element()
}

/// Renders real unified diff hunks with horizontal scrolling, line numbers,
/// `+`/`-` prefixes, ThemeTokens tinting, tree-sitter syntax colors, and
/// click-line-to-open in your editor.
fn render_diff_hunks_block(
    file_path: &str,
    hunks: &[DiffHunk],
    gloss_map: &BTreeMap<u32, String>,
    theme: &ThemeTokens,
    on_open_in_editor: DiffOpenEditorAction,
) -> AnyElement {
    const MAX_VISIBLE_LINES: usize = 60;

    let added_bg = match theme.mode {
        ThemeMode::Dark => rgba((theme.accent_success << 8) | 0x22),
        ThemeMode::Light => rgba((theme.accent_success << 8) | 0x1A),
    };
    let deleted_bg = match theme.mode {
        ThemeMode::Dark => rgba((theme.accent_danger << 8) | 0x24),
        ThemeMode::Light => rgba((theme.accent_danger << 8) | 0x1A),
    };

    if hunks.is_empty() {
        return div()
            .w_full()
            .rounded(px(12.0))
            .bg(rgb(theme.surface_code))
            .border_1()
            .border_color(rgba(theme.border_subtle))
            .px(px(14.0))
            .py(px(14.0))
            .font_family(FONT_UI_FAMILY)
            .text_size(px(12.5))
            .text_color(rgb(theme.text_muted))
            .child("No text diff lines to display for this file.")
            .into_any_element();
    }

    let mut rows: Vec<AnyElement> = Vec::new();
    let mut rendered_count = 0usize;

    for (hunk_idx, hunk) in hunks.iter().enumerate() {
        if rendered_count >= MAX_VISIBLE_LINES {
            break;
        }
        if hunk_idx > 0 && !hunk.header.is_empty() {
            rows.push(
                div()
                    .w_full()
                    .px(px(10.0))
                    .py(px(4.0))
                    .bg(rgb(theme.surface_elevated))
                    .font_family(FONT_MONO_FAMILY)
                    .text_size(px(10.5))
                    .text_color(rgb(theme.text_muted))
                    .truncate()
                    .child(format!("Line {}: {}", hunk.new_start, hunk.header))
                    .into_any_element(),
            );
        }

        // Batch-highlight all lines of the hunk together for accurate tree-sitter tokens.
        let joined: String = hunk
            .lines
            .iter()
            .map(|l| l.text.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        let highlighted = highlight_source(file_path, &joined);
        let min_indent = highlighted
            .lines
            .iter()
            .filter(|l| !l.text.trim().is_empty())
            .map(|l| l.text.bytes().take_while(|&b| b == b' ').count())
            .min()
            .unwrap_or(0);

        for (line_idx, diff_line) in hunk.lines.iter().enumerate() {
            if rendered_count >= MAX_VISIBLE_LINES {
                break;
            }
            rendered_count += 1;

            let gloss = diff_line_gloss(diff_line, gloss_map)
                .map(|(text, is_del)| (truncate_gloss(&text, 22), is_del));
            let styled_code = highlighted.lines.get(line_idx).map(|hl| {
                let dedented = dedent_highlighted_line(hl, min_indent);
                dedented.styled_text_truncated(160, theme)
            });

            let target_line = diff_line.new_line.or(diff_line.old_line).unwrap_or(1);
            let line_num = diff_line
                .new_line
                .or(diff_line.old_line)
                .map(|n| format!("{n:>3}"))
                .unwrap_or_else(|| "   ".to_string());

            let (prefix, prefix_color, row_tint) = match diff_line.kind {
                DiffLineKind::Added => ("+", rgb(theme.accent_success), Some(added_bg)),
                DiffLineKind::Deleted => ("-", rgb(theme.accent_danger), Some(deleted_bg)),
                DiffLineKind::Context => (" ", rgb(theme.text_muted), None),
            };

            let code_el: AnyElement = match styled_code {
                Some(st) => div()
                    .flex_shrink_0()
                    .whitespace_nowrap()
                    .font_family(FONT_MONO_FAMILY)
                    .text_size(px(11.5))
                    .line_height(px(18.0))
                    .text_color(rgb(theme.syntax_code))
                    .child(st)
                    .into_any_element(),
                None => div()
                    .flex_shrink_0()
                    .whitespace_nowrap()
                    .font_family(FONT_MONO_FAMILY)
                    .text_size(px(11.5))
                    .line_height(px(18.0))
                    .text_color(rgb(theme.syntax_code))
                    .child(diff_line.text.clone())
                    .into_any_element(),
            };

            let open_cb = Rc::clone(&on_open_in_editor);
            let open_path = file_path.to_string();
            let row_hover_bg = rgba(theme.control_hover_bg);

            rows.push(
                div()
                    .id(SharedString::from(format!(
                        "diff-hunk-line-{rendered_count}"
                    )))
                    .min_w_full()
                    .px(px(10.0))
                    .py(px(3.0))
                    .flex()
                    .items_baseline()
                    .gap(px(7.0))
                    .cursor_pointer()
                    .hover(move |s| s.bg(row_hover_bg))
                    .on_click(move |_: &ClickEvent, window, cx| {
                        open_cb(open_path.clone(), target_line, window, cx);
                    })
                    .when_some(row_tint, |row, tint| row.bg(tint))
                    .child(
                        div()
                            .w(px(24.0))
                            .flex_shrink_0()
                            .font_family(FONT_MONO_FAMILY)
                            .text_size(px(11.0))
                            .text_color(rgb(theme.text_muted))
                            .child(line_num),
                    )
                    .child(
                        div()
                            .w(px(10.0))
                            .flex_shrink_0()
                            .font_family(FONT_MONO_FAMILY)
                            .text_size(px(11.5))
                            .font_weight(FontWeight::BOLD)
                            .text_color(prefix_color)
                            .child(prefix),
                    )
                    .child(code_el)
                    .children(gloss.map(|(text, is_del)| {
                        div()
                            .ml_auto()
                            .pl(px(14.0))
                            .flex_shrink_0()
                            .whitespace_nowrap()
                            .font_family(FONT_UI_FAMILY)
                            .text_size(px(10.5))
                            .text_color(if is_del {
                                rgb(theme.accent_danger)
                            } else {
                                rgb(theme.accent_success)
                            })
                            .child(text)
                    }))
                    .into_any_element(),
            );
        }
    }

    let total_lines: usize = hunks.iter().map(|h| h.lines.len()).sum();
    if total_lines > MAX_VISIBLE_LINES {
        rows.push(
            div()
                .w_full()
                .px(px(10.0))
                .pt(px(6.0))
                .font_family(FONT_UI_FAMILY)
                .text_size(px(11.5))
                .text_color(rgb(theme.text_muted))
                .child(format!(
                    "{} more diff lines available in editor",
                    total_lines - MAX_VISIBLE_LINES
                ))
                .into_any_element(),
        );
    }

    div()
        .id("diff-proof-scroll-x")
        .w_full()
        .rounded(px(12.0))
        .bg(rgb(theme.surface_code))
        .border_1()
        .border_color(rgba(theme.border_subtle))
        .py(px(8.0))
        .overflow_x_scroll()
        .child(div().min_w_full().flex().flex_col().children(rows))
        .into_any_element()
}

/// Builds a concise plain-English summary of what changed and what relies on it.
pub fn build_diff_summary_copy(
    index: &GraphIndex,
    file: &ChangedFile,
    linked_callers: &[&AffectedFile],
) -> String {
    let base = match file.status {
        ChangeStatus::Added => format!("Added {} new lines in this file.", file.added_lines),
        ChangeStatus::Deleted => {
            format!("Removed this file ({} lines deleted).", file.deleted_lines)
        }
        ChangeStatus::Renamed => "Renamed or moved this file in the repository.".to_string(),
        ChangeStatus::Modified => {
            if file.symbols.is_empty() {
                format!(
                    "Edited {} added and {} removed lines in this file.",
                    file.added_lines, file.deleted_lines
                )
            } else {
                let names: Vec<&str> = file
                    .symbols
                    .iter()
                    .take(3)
                    .map(|s| s.name.as_str())
                    .collect();
                format!("Changed {}.", names.join(", "))
            }
        }
    };

    if linked_callers.is_empty() {
        format!("{base} No untouched files in the map rely on these changes.")
    } else if linked_callers.len() == 1 {
        let caller = file_role_label(index, &linked_callers[0].path);
        format!("{base} {caller} still relies on this file and was not edited.")
    } else {
        let first = file_role_label(index, &linked_callers[0].path);
        format!(
            "{base} {first} and {} other untouched files rely on this code.",
            linked_callers.len() - 1
        )
    }
}

/// Formats the header line range label (`Lines 41 to 47` or `3 sections`).
pub fn format_hunk_range_label(hunks: &[DiffHunk]) -> String {
    match hunks {
        [] => "No hunks".to_string(),
        [only] => {
            let start = only.new_start.max(1);
            let span = only.new_count.max(only.old_count).max(1);
            let end = start + span - 1;
            if start == end {
                format!("Line {start}")
            } else {
                format!("Lines {start} to {end}")
            }
        }
        many => format!("{} sections", many.len()),
    }
}

/// Returns the first changed 1-based line number in `hunks` for `Open in editor`.
pub fn first_changed_line(hunks: &[DiffHunk]) -> u32 {
    for hunk in hunks {
        for line in &hunk.lines {
            if matches!(line.kind, DiffLineKind::Added | DiffLineKind::Deleted) {
                if let Some(n) = line.new_line.or(line.old_line) {
                    return n.max(1);
                }
            }
        }
        if hunk.new_start > 0 {
            return hunk.new_start;
        }
    }
    1
}

fn load_file_gloss_map(
    project_root: &Path,
    index: &GraphIndex,
    file_path: &str,
) -> BTreeMap<u32, String> {
    let mut map = BTreeMap::new();
    let Some(file_idx) = index.node_index(file_path) else {
        return map;
    };
    let Ok(source) = fs::read_to_string(project_root.join(file_path)) else {
        return map;
    };
    for gloss in line_glosses(index, file_idx, &source) {
        map.insert(gloss.line, gloss.text);
    }
    map
}

fn diff_line_gloss(line: &DiffLine, gloss_map: &BTreeMap<u32, String>) -> Option<(String, bool)> {
    match line.kind {
        DiffLineKind::Context => None,
        DiffLineKind::Added => {
            if let Some(n) = line.new_line {
                if let Some(gloss) = gloss_map.get(&n) {
                    return Some((gloss.clone(), false));
                }
            }
            let trimmed = line.text.trim();
            if trimmed.starts_with("import ") || trimmed.starts_with("use ") {
                Some(("adds link".to_string(), false))
            } else if trimmed.starts_with("return ") {
                Some(("new return".to_string(), false))
            } else if trimmed.starts_with("pub fn ")
                || trimmed.starts_with("fn ")
                || trimmed.starts_with("export function ")
                || trimmed.starts_with("function ")
            {
                Some(("new function".to_string(), false))
            } else {
                None
            }
        }
        DiffLineKind::Deleted => {
            let trimmed = line.text.trim();
            if trimmed.starts_with("return ") {
                Some(("old return".to_string(), true))
            } else if trimmed.starts_with("import ") || trimmed.starts_with("use ") {
                Some(("removed link".to_string(), true))
            } else {
                None
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_hunk_ranges_and_finds_first_changed_line() {
        let single = vec![DiffHunk {
            old_start: 41,
            old_count: 5,
            new_start: 41,
            new_count: 7,
            header: "export async function fetchDeck()".to_string(),
            lines: vec![
                DiffLine {
                    kind: DiffLineKind::Context,
                    old_line: Some(41),
                    new_line: Some(41),
                    text: "export async function fetchDeck() {".to_string(),
                },
                DiffLine {
                    kind: DiffLineKind::Deleted,
                    old_line: Some(43),
                    new_line: None,
                    text: "  return res.json()".to_string(),
                },
                DiffLine {
                    kind: DiffLineKind::Added,
                    old_line: None,
                    new_line: Some(44),
                    text: "  const data = await res.json()".to_string(),
                },
            ],
        }];
        assert_eq!(format_hunk_range_label(&single), "Lines 41 to 47");
        assert_eq!(first_changed_line(&single), 43);
        assert_eq!(format_hunk_range_label(&[]), "No hunks");
        assert_eq!(first_changed_line(&[]), 1);
    }
}
