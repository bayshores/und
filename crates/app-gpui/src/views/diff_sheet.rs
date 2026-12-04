//! The Changes panel: what changed in one file, shown in its code.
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
use crate::views::changes::{affected_links_to_changed, file_role_label, path_line};
use crate::views::frame::{actions_row, main_pill, quiet_pill};
use crate::views::quiz_sheet::{dedent_highlighted_line, truncate_gloss};

pub type DiffStringAction = Rc<dyn Fn(String, &mut Window, &mut gpui::App)>;
pub type DiffUnitAction = Rc<dyn Fn(&mut Window, &mut gpui::App)>;
pub type DiffOpenEditorAction = Rc<dyn Fn(String, u32, &mut Window, &mut gpui::App)>;

/// Callbacks emitted by the docked Diff Proof sheet.
pub struct DiffSheetActions {
    pub on_copy_claude_note: DiffStringAction,
    pub on_show_on_map: DiffStringAction,
    pub on_open_in_editor: DiffOpenEditorAction,
    /// Back to the list of all changes.
    pub on_back: DiffUnitAction,
}

/// Inputs required to render one frame of the docked Diff Proof sheet.
pub struct DiffSheetProps<'a> {
    pub project_root: &'a Path,
    pub index: &'a GraphIndex,
    pub impact: &'a Impact,
    pub selected: &'a ChangedFile,
    pub copied_notice: Option<&'a str>,
    /// The agent the note is for, by name (`theme::note_agent`).
    pub agent: &'a str,
    pub theme: &'a ThemeTokens,
}

/// Renders the Changes panel. `frame::workspace` gives it its width and frame.
pub fn render_diff_sheet(props: DiffSheetProps<'_>, actions: DiffSheetActions) -> AnyElement {
    let theme = props.theme;
    let file = props.selected;
    let role = file_role_label(props.index, &file.path);
    let file_path_line = path_line(&role, &file.path);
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
                "paste this note into {} so it checks {} against your edit",
                props.agent, caller_names[0]
            )
        } else {
            format!(
                "paste this note into {} so it checks {} and the other files that use this one",
                props.agent,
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
                    .child("before you commit"),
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
        .size_full()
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
                .child({
                    let on_back = actions.on_back.clone();
                    div()
                        .id("diff-sheet-back-btn")
                        .flex_shrink_0()
                        .cursor_pointer()
                        .font_family(FONT_UI_FAMILY)
                        .text_size(px(12.5))
                        .font_weight(FontWeight::NORMAL)
                        .text_color(rgb(theme.text_muted))
                        .hover(|s| s.text_color(rgb(theme.text_primary)))
                        .on_click(move |_: &ClickEvent, window, cx| on_back(window, cx))
                        .child("All changes")
                })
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
                                                .font_weight(FontWeight::BOLD)
                                                .text_color(rgb(theme.accent_success))
                                                .child(label)
                                        }))
                                        .children(deleted_label.map(|label| {
                                            div()
                                                .font_family(FONT_MONO_FAMILY)
                                                .text_size(px(12.5))
                                                .font_weight(FontWeight::BOLD)
                                                .text_color(rgb(theme.accent_danger))
                                                .child(label)
                                        })),
                                ),
                        )
                        .children(file_path_line.map(|line| {
                            div()
                                .truncate()
                                .font_family(FONT_MONO_FAMILY)
                                .text_size(px(11.5))
                                .text_color(rgb(theme.text_muted))
                                .child(line)
                        })),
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
                                        .child("what changed in the code"),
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
        // The actions stay at the bottom while the rest scrolls.
        .child(
            div()
                .flex_shrink_0()
                .px(px(22.0))
                .pt(px(10.0))
                .pb(px(16.0))
                .flex()
                .flex_col()
                .gap(px(8.0))
                .children(props.copied_notice.map(|notice| {
                    div()
                        .font_family(FONT_UI_FAMILY)
                        .text_size(px(12.0))
                        .font_weight(FontWeight::NORMAL)
                        .text_color(rgb(theme.accent_success))
                        .child(notice.to_string())
                }))
                .child(
                    actions_row()
                        .child(
                            main_pill(
                                "diff-copy-claude-note-btn",
                                format!("Copy note for {}", props.agent),
                                theme,
                            )
                            .on_click(
                                move |_: &ClickEvent, window, cx| {
                                    on_copy(claude_note.clone(), window, cx);
                                },
                            ),
                        )
                        .child(
                            quiet_pill("diff-show-on-map-btn", "Show on map", theme).on_click(
                                move |_: &ClickEvent, window, cx| {
                                    on_map(map_path.clone(), window, cx);
                                },
                            ),
                        )
                        .child(
                            quiet_pill("diff-open-in-editor-btn", "Open in editor", theme)
                                .on_click(move |_: &ClickEvent, window, cx| {
                                    on_open(editor_path.clone(), first_line, window, cx);
                                }),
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
            .child("no changed lines to show here")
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
                    .child(format!("line {}, {}", hunk.new_start, hunk.header))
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
                    "{} more lines changed, open the file to see them",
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
        ChangeStatus::Added => format!("this is a new file with {} lines", file.added_lines),
        ChangeStatus::Deleted => {
            format!("this file was deleted, it had {} lines", file.deleted_lines)
        }
        ChangeStatus::Renamed => "this file was renamed or moved".to_string(),
        ChangeStatus::Modified => {
            if file.symbols.is_empty() {
                format!(
                    "{} lines added and {} removed",
                    file.added_lines, file.deleted_lines
                )
            } else {
                let names: Vec<&str> = file
                    .symbols
                    .iter()
                    .take(3)
                    .map(|s| s.name.as_str())
                    .collect();
                format!("{} changed", names.join(", "))
            }
        }
    };

    if linked_callers.is_empty() {
        format!("{base}. no other file uses this code")
    } else if linked_callers.len() == 1 {
        let caller = file_role_label(index, &linked_callers[0].path);
        format!("{base}. {caller} uses this file and wasn't changed")
    } else {
        let first = file_role_label(index, &linked_callers[0].path);
        format!(
            "{base}. {first} and {} other files use this code and weren't changed",
            linked_callers.len() - 1
        )
    }
}

/// Formats the header line range label (`Lines 41 to 47` or `3 sections`).
pub fn format_hunk_range_label(hunks: &[DiffHunk]) -> String {
    match hunks {
        [] => "no changes".to_string(),
        [only] => {
            let start = only.new_start.max(1);
            let span = only.new_count.max(only.old_count).max(1);
            let end = start + span - 1;
            if start == end {
                format!("line {start}")
            } else {
                format!("lines {start} to {end}")
            }
        }
        many => format!("{} places", many.len()),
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
                Some(("uses code from another file".to_string(), false))
            } else if trimmed.starts_with("return ") {
                Some(("returns something new".to_string(), false))
            } else if trimmed.starts_with("pub fn ")
                || trimmed.starts_with("fn ")
                || trimmed.starts_with("export function ")
                || trimmed.starts_with("function ")
            {
                Some(("adds a new function".to_string(), false))
            } else {
                None
            }
        }
        DiffLineKind::Deleted => {
            let trimmed = line.text.trim();
            if trimmed.starts_with("return ") {
                Some(("no longer returns this".to_string(), true))
            } else if trimmed.starts_with("import ") || trimmed.starts_with("use ") {
                Some(("stops using code from another file".to_string(), true))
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
        assert_eq!(format_hunk_range_label(&single), "lines 41 to 47");
        assert_eq!(first_changed_line(&single), 43);
        assert_eq!(format_hunk_range_label(&[]), "no changes");
        assert_eq!(first_changed_line(&[]), 1);
    }
}
