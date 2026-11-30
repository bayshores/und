//! Docked 440px right-hand inline Code Proof sheet matching `wCzIU.png` and
//! `EFPzU.png`.
//!
//! Shows the selected file's official Simple Icon, plain-English role, real
//! relative path, line count, 1-sentence summary, reconciled clickable `Used by`
//! and `Uses` lists (jumping straight to target files even across parts),
//! clickable `From the start` breadcrumb trace, real tree-sitter syntax-colored
//! `Code proof` with inline `line_glosses`, and direct `Open in editor`,
//! `Practice with Quiz`, and `Copy summary` actions.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;
use std::rc::Rc;

use gpui::prelude::FluentBuilder;
use gpui::{
    div, px, rgb, rgba, svg, AnyElement, ClickEvent, FontWeight, InteractiveElement, IntoElement,
    MouseButton, ParentElement, SharedString, StatefulInteractiveElement, Styled, Window,
};
use und_core::plain::{
    line_glosses, plain_role_for_file, plain_summary_for_file, GlossKind, LineGloss,
};
use und_core::view::{GraphIndex, Neighbor, NodeDetail};

use crate::assets::{FONT_MONO_FAMILY, FONT_UI_FAMILY};
use crate::canvas::territory::{icon_for_card, icon_tint};
use crate::syntax::{highlight_source, HighlightedDocument};
use crate::theme::{ThemeMode, ThemeTokens};

/// Which neighbor drawer is currently expanded inside the Code Proof sheet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NeighborListTab {
    UsedBy,
    Uses,
}

/// Cached parsed source document and line glosses for the currently selected file.
#[derive(Debug, Clone)]
pub struct CachedCodeProof {
    pub file_id: String,
    pub document: HighlightedDocument,
    pub glosses_by_line: BTreeMap<u32, LineGloss>,
    pub map_match_lines: BTreeSet<u32>,
    pub map_match_targets: BTreeMap<u32, String>,
    pub first_proof_line: Option<u32>,
    pub read_error: Option<String>,
}

impl CachedCodeProof {
    /// Reads `file_id` from `project_root`, runs tree-sitter syntax highlighting
    /// once, and computes deterministic `line_glosses` + map-matching lines.
    pub fn load(project_root: &Path, index: &GraphIndex, file_id: &str) -> Self {
        let full_path = project_root.join(file_id);
        let source = match fs::read_to_string(&full_path) {
            Ok(text) => text,
            Err(err) => {
                return Self {
                    file_id: file_id.to_string(),
                    document: HighlightedDocument { lines: Vec::new() },
                    glosses_by_line: BTreeMap::new(),
                    map_match_lines: BTreeSet::new(),
                    map_match_targets: BTreeMap::new(),
                    first_proof_line: None,
                    read_error: Some(format!("Could not read file: {err}")),
                };
            }
        };

        let document = highlight_source(file_id, &source);
        let mut glosses_by_line = BTreeMap::new();
        let mut map_match_lines = BTreeSet::new();
        let mut map_match_targets = BTreeMap::new();

        if let Some(file_idx) = index.node_index(file_id) {
            let glosses = line_glosses(index, file_idx, &source);
            for gloss in glosses {
                let matches_map = gloss.target_id.is_some()
                    && matches!(
                        gloss.kind,
                        GlossKind::Import
                            | GlossKind::Call
                            | GlossKind::Render
                            | GlossKind::Request
                            | GlossKind::Inherit
                    );
                if matches_map {
                    if let Some(ref target) = gloss.target_id {
                        let resolved = resolve_target_file_id(index, target);
                        map_match_lines.insert(gloss.line);
                        map_match_targets.insert(gloss.line, resolved);
                    }
                }
                glosses_by_line.insert(gloss.line, gloss);
            }
        }

        let first_proof_line = map_match_lines
            .iter()
            .next()
            .copied()
            .or_else(|| glosses_by_line.keys().next().copied())
            .or(Some(1));

        Self {
            file_id: file_id.to_string(),
            document,
            glosses_by_line,
            map_match_lines,
            map_match_targets,
            first_proof_line,
            read_error: None,
        }
    }
}

fn resolve_target_file_id(index: &GraphIndex, target_id: &str) -> String {
    if let Some(idx) = index.node_index(target_id) {
        if let Some(file_idx) = index.file_of(idx) {
            return index.nodes()[file_idx].id.clone();
        }
    }
    target_id.to_string()
}

pub type SheetUnitAction = Rc<dyn Fn(&mut Window, &mut gpui::App)>;
pub type SheetStringAction = Rc<dyn Fn(String, &mut Window, &mut gpui::App)>;
pub type SheetOpenEditorAction = Rc<dyn Fn(String, u32, &mut Window, &mut gpui::App)>;
pub type SheetNeighborTabAction = Rc<dyn Fn(NeighborListTab, &mut Window, &mut gpui::App)>;
pub type SheetHoverAction = Rc<dyn Fn(Option<String>, &mut Window, &mut gpui::App)>;

/// Callbacks emitted by the docked Code Proof sheet.
pub struct CodeSheetActions {
    pub on_close: SheetUnitAction,
    pub on_jump_to_file: SheetStringAction,
    pub on_open_in_editor: SheetOpenEditorAction,
    pub on_practice_quiz: SheetUnitAction,
    pub on_copy_summary: SheetStringAction,
    pub on_toggle_neighbor_list: SheetNeighborTabAction,
    pub on_toggle_full_file: SheetUnitAction,
    pub on_hover_target: SheetHoverAction,
}

/// All data needed to render the 440px docked inline Code Proof sheet.
pub struct CodeSheetProps<'a> {
    pub index: &'a GraphIndex,
    pub active_view_id: &'a str,
    pub detail: &'a NodeDetail,
    pub proof: &'a CachedCodeProof,
    pub expanded_neighbors: Option<NeighborListTab>,
    pub show_full_file: bool,
    pub copied_notice: Option<&'a str>,
    pub theme: &'a ThemeTokens,
}

/// Renders the docked 440px right-hand inline Code Proof sheet.
pub fn render_code_sheet(props: CodeSheetProps<'_>, actions: CodeSheetActions) -> AnyElement {
    let theme = props.theme;
    let node = &props.detail.node;
    let rel_path = node.path.as_deref().unwrap_or(&node.id);
    let plain_title = plain_role_for_file(node);
    let summary = plain_summary_for_file(node);
    let icon_kind = node
        .subkind
        .as_deref()
        .unwrap_or_else(|| node.kind.as_str());
    let icon_path = icon_for_card(icon_kind, rel_path);

    let used_by_non_test: Vec<&Neighbor> =
        props.detail.used_by.iter().filter(|n| !n.test).collect();
    let uses_non_test: Vec<&Neighbor> = props.detail.uses.iter().filter(|n| !n.test).collect();

    let loc_label = node
        .loc
        .or_else(|| {
            (!props.proof.document.lines.is_empty())
                .then_some(props.proof.document.lines.len() as u32)
        })
        .map(format_line_count);

    let route = props.index.route(&node.id, props.active_view_id);
    let open_line = props.proof.first_proof_line.unwrap_or(1);

    let clipboard_summary = build_plain_clipboard_summary(
        &plain_title,
        rel_path,
        &summary,
        used_by_non_test.len(),
        uses_non_test.len(),
    );

    let on_close = Rc::clone(&actions.on_close);
    let on_open = Rc::clone(&actions.on_open_in_editor);
    let open_path = rel_path.to_string();
    let on_quiz = Rc::clone(&actions.on_practice_quiz);
    let on_copy = Rc::clone(&actions.on_copy_summary);

    div()
        .id("docked-code-proof-sheet")
        .w(px(440.0))
        .flex_shrink_0()
        .h_full()
        .bg(rgb(theme.surface_sheet))
        .border_l_1()
        .border_color(rgba(theme.border_subtle))
        .flex()
        .flex_col()
        // Scrollable top + middle content
        .child(
            div()
                .id("code-proof-scroll-body")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .px(px(22.0))
                .pt(px(20.0))
                .pb(px(16.0))
                .flex()
                .flex_col()
                .gap(px(14.0))
                // 1. File header: icon, plain title, LOC, Close button, relative path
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
                                .gap(px(8.0))
                                .child(
                                    div()
                                        .min_w_0()
                                        .flex_1()
                                        .flex()
                                        .items_center()
                                        .gap(px(9.0))
                                        .children(icon_path.map(|path| {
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
                                                .child(plain_title),
                                        ),
                                )
                                .child(
                                    div()
                                        .flex_shrink_0()
                                        .flex()
                                        .items_center()
                                        .gap(px(8.0))
                                        .children(loc_label.map(|label| {
                                            div()
                                                .font_family(FONT_UI_FAMILY)
                                                .text_size(px(12.0))
                                                .text_color(rgb(theme.text_muted))
                                                .child(label)
                                        }))
                                        .child(
                                            div()
                                                .id("code-sheet-close-btn")
                                                .h(px(26.0))
                                                .px(px(9.0))
                                                .rounded(px(7.0))
                                                .bg(rgba(theme.control_bg))
                                                .border_1()
                                                .border_color(rgba(theme.border_subtle))
                                                .cursor_pointer()
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .font_family(FONT_UI_FAMILY)
                                                .text_size(px(12.5))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(rgb(theme.text_secondary))
                                                .hover(|s| {
                                                    s.bg(rgba(theme.control_hover_bg))
                                                        .text_color(rgb(theme.text_primary))
                                                })
                                                .on_click(move |_: &ClickEvent, window, cx| {
                                                    on_close(window, cx);
                                                })
                                                .child("Close"),
                                        ),
                                ),
                        )
                        .child(
                            div()
                                .truncate()
                                .font_family(FONT_MONO_FAMILY)
                                .text_size(px(11.5))
                                .text_color(rgb(theme.text_muted))
                                .child(rel_path.to_string()),
                        ),
                )
                // 2. Plain-English summary paragraph
                .child(
                    div()
                        .font_family(FONT_UI_FAMILY)
                        .text_size(px(13.0))
                        .line_height(px(19.0))
                        .text_color(rgb(theme.text_secondary))
                        .child(summary),
                )
                // 3. Reconciled Used by / Uses metric tiles + clickable neighbor rows
                .child(render_neighbor_tiles(
                    props.index,
                    &used_by_non_test,
                    &uses_non_test,
                    props.expanded_neighbors,
                    theme,
                    Rc::clone(&actions.on_toggle_neighbor_list),
                    Rc::clone(&actions.on_jump_to_file),
                ))
                // 4. Clickable "From the start" breadcrumb trace
                .children(route.and_then(|r| {
                    if r.reason == "ok" && !r.steps.is_empty() {
                        Some(render_from_start_trace(
                            props.index,
                            &r.steps,
                            &node.id,
                            theme,
                            Rc::clone(&actions.on_jump_to_file),
                        ))
                    } else {
                        None
                    }
                }))
                // 5. Real syntax-highlighted inline Code Proof block with line glosses
                .child(render_code_proof_block(
                    rel_path,
                    props.proof,
                    props.show_full_file,
                    theme,
                    Rc::clone(&actions.on_toggle_full_file),
                    Rc::clone(&actions.on_jump_to_file),
                    Rc::clone(&actions.on_open_in_editor),
                    Rc::clone(&actions.on_copy_summary),
                    Rc::clone(&actions.on_hover_target),
                )),
        )
        // Sticky bottom direct action buttons
        .child(
            div()
                .flex_shrink_0()
                .px(px(22.0))
                .py(px(14.0))
                .bg(rgb(theme.surface_sheet))
                .border_t_1()
                .border_color(rgba(theme.border_subtle))
                .flex()
                .flex_col()
                .gap(px(8.0))
                .children(props.copied_notice.map(|msg| {
                    div()
                        .font_family(FONT_UI_FAMILY)
                        .text_size(px(12.0))
                        .text_color(rgb(theme.text_muted))
                        .child(msg.to_string())
                }))
                .child(
                    div()
                        .id("code-sheet-open-editor-btn")
                        .w_full()
                        .h(px(38.0))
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
                            on_open(open_path.clone(), open_line, window, cx);
                        })
                        .child("Open in editor"),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .child(
                            div()
                                .id("code-sheet-practice-quiz-btn")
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
                                    on_quiz(window, cx);
                                })
                                .child("Practice with Quiz"),
                        )
                        .child(
                            div()
                                .id("code-sheet-copy-summary-btn")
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
                                    on_copy(clipboard_summary.clone(), window, cx);
                                })
                                .child("Copy summary"),
                        ),
                ),
        )
        .into_any_element()
}

/// Renders the side-by-side `Used by` and `Uses` metric tiles with left accent
/// rails, plus clickable neighbor rows that jump directly to the target file.
fn render_neighbor_tiles(
    index: &GraphIndex,
    used_by: &[&Neighbor],
    uses: &[&Neighbor],
    expanded: Option<NeighborListTab>,
    theme: &ThemeTokens,
    on_toggle: SheetNeighborTabAction,
    on_jump: SheetStringAction,
) -> AnyElement {
    let used_by_preview = summarize_neighbors(index, used_by);
    let uses_preview = summarize_neighbors(index, uses);

    let on_toggle_in = Rc::clone(&on_toggle);
    let on_toggle_out = on_toggle;
    let in_active = expanded == Some(NeighborListTab::UsedBy);
    let out_active = expanded == Some(NeighborListTab::Uses);

    let used_by_tile = div()
        .id("code-sheet-used-by-tile")
        .flex_1()
        .min_w_0()
        .rounded(px(11.0))
        .bg(rgb(theme.surface_primary))
        .border_1()
        .border_color(if in_active {
            rgba(theme.border_strong)
        } else {
            rgba(theme.border_subtle)
        })
        .overflow_hidden()
        .cursor_pointer()
        .hover(|s| s.border_color(rgba(theme.border_strong)))
        .on_click(move |_: &ClickEvent, window, cx| {
            on_toggle_in(NeighborListTab::UsedBy, window, cx);
        })
        .flex()
        .child(
            div()
                .w(px(3.0))
                .flex_shrink_0()
                .bg(rgb(theme.accent_incoming)),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .px(px(11.0))
                .py(px(9.0))
                .flex()
                .flex_col()
                .gap(px(4.0))
                .child(
                    div()
                        .flex()
                        .items_baseline()
                        .justify_between()
                        .child(
                            div()
                                .font_family(FONT_UI_FAMILY)
                                .text_size(px(12.0))
                                .text_color(rgb(theme.text_muted))
                                .child("Used by"),
                        )
                        .child(
                            div()
                                .font_family(FONT_UI_FAMILY)
                                .text_size(px(15.0))
                                .font_weight(FontWeight::BOLD)
                                .text_color(rgb(theme.text_primary))
                                .child(used_by.len().to_string()),
                        ),
                )
                .child(
                    div()
                        .truncate()
                        .font_family(FONT_UI_FAMILY)
                        .text_size(px(12.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(theme.text_primary))
                        .child(used_by_preview),
                ),
        );

    let uses_tile = div()
        .id("code-sheet-uses-tile")
        .flex_1()
        .min_w_0()
        .rounded(px(11.0))
        .bg(rgb(theme.surface_primary))
        .border_1()
        .border_color(if out_active {
            rgba(theme.border_strong)
        } else {
            rgba(theme.border_subtle)
        })
        .overflow_hidden()
        .cursor_pointer()
        .hover(|s| s.border_color(rgba(theme.border_strong)))
        .on_click(move |_: &ClickEvent, window, cx| {
            on_toggle_out(NeighborListTab::Uses, window, cx);
        })
        .flex()
        .child(
            div()
                .w(px(3.0))
                .flex_shrink_0()
                .bg(rgb(theme.accent_outgoing)),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .px(px(11.0))
                .py(px(9.0))
                .flex()
                .flex_col()
                .gap(px(4.0))
                .child(
                    div()
                        .flex()
                        .items_baseline()
                        .justify_between()
                        .child(
                            div()
                                .font_family(FONT_UI_FAMILY)
                                .text_size(px(12.0))
                                .text_color(rgb(theme.text_muted))
                                .child("Uses"),
                        )
                        .child(
                            div()
                                .font_family(FONT_UI_FAMILY)
                                .text_size(px(15.0))
                                .font_weight(FontWeight::BOLD)
                                .text_color(rgb(theme.text_primary))
                                .child(uses.len().to_string()),
                        ),
                )
                .child(
                    div()
                        .truncate()
                        .font_family(FONT_UI_FAMILY)
                        .text_size(px(12.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(theme.text_primary))
                        .child(uses_preview),
                ),
        );

    let expanded_list = expanded.and_then(|tab| {
        let items = match tab {
            NeighborListTab::UsedBy => used_by,
            NeighborListTab::Uses => uses,
        };
        if items.is_empty() {
            return None;
        }
        let rows = items
            .iter()
            .enumerate()
            .map(|(idx, neighbor)| {
                let target_id = neighbor.id.clone();
                let cb = Rc::clone(&on_jump);
                let label = neighbor_display_role(index, neighbor);
                let path_hint = neighbor.path.as_deref().unwrap_or(&neighbor.id);
                let icon = icon_for_card(neighbor.kind, path_hint);

                div()
                    .id(SharedString::from(format!(
                        "neighbor-jump-{idx}-{}",
                        neighbor.id
                    )))
                    .w_full()
                    .rounded(px(8.0))
                    .px(px(10.0))
                    .py(px(7.0))
                    .cursor_pointer()
                    .hover(|s| s.bg(rgb(theme.surface_elevated)))
                    .on_click(move |_: &ClickEvent, window, cx| {
                        cb(target_id.clone(), window, cx);
                    })
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .children(icon.map(|p| {
                                svg()
                                    .path(p)
                                    .w(px(13.0))
                                    .h(px(13.0))
                                    .flex_shrink_0()
                                    .text_color(rgb(icon_tint(p, theme)))
                            }))
                            .child(
                                div()
                                    .truncate()
                                    .font_family(FONT_UI_FAMILY)
                                    .text_size(px(12.5))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(theme.text_primary))
                                    .child(label),
                            ),
                    )
                    .child(
                        div()
                            .max_w(px(150.0))
                            .truncate()
                            .font_family(FONT_MONO_FAMILY)
                            .text_size(px(11.0))
                            .text_color(rgb(theme.text_muted))
                            .child(neighbor.name.clone()),
                    )
            })
            .collect::<Vec<_>>();

        Some(
            div()
                .w_full()
                .rounded(px(11.0))
                .bg(rgb(theme.surface_primary))
                .border_1()
                .border_color(rgba(theme.border_subtle))
                .p(px(6.0))
                .flex()
                .flex_col()
                .gap(px(2.0))
                .children(rows),
        )
    });

    div()
        .flex()
        .flex_col()
        .gap(px(8.0))
        .child(
            div()
                .flex()
                .gap(px(10.0))
                .child(used_by_tile)
                .child(uses_tile),
        )
        .children(expanded_list)
        .into_any_element()
}

/// Renders the clickable `From the start` breadcrumb trace.
fn render_from_start_trace(
    index: &GraphIndex,
    steps: &[und_core::route::RouteStep],
    current_id: &str,
    theme: &ThemeTokens,
    on_jump: SheetStringAction,
) -> AnyElement {
    let mut items: Vec<AnyElement> = Vec::new();
    for (idx, step) in steps.iter().enumerate() {
        if idx > 0 {
            items.push(
                div()
                    .font_family(FONT_UI_FAMILY)
                    .text_size(px(12.0))
                    .text_color(rgb(theme.text_muted))
                    .child(">")
                    .into_any_element(),
            );
        }
        let is_current = step.id == current_id;
        let label = index
            .node_index(&step.id)
            .map(|i| plain_role_for_file(&index.nodes()[i]))
            .unwrap_or_else(|| step.name.clone());
        let step_id = step.id.clone();
        let cb = Rc::clone(&on_jump);

        let mut crumb = div()
            .id(SharedString::from(format!("from-start-step-{idx}")))
            .px(px(4.0))
            .py(px(2.0))
            .rounded(px(5.0))
            .font_family(FONT_UI_FAMILY)
            .text_size(px(12.5))
            .font_weight(if is_current {
                FontWeight::BOLD
            } else {
                FontWeight::MEDIUM
            })
            .text_color(if is_current {
                rgb(theme.text_primary)
            } else {
                rgb(theme.text_secondary)
            })
            .child(label);

        if !is_current {
            crumb = crumb
                .cursor_pointer()
                .hover(|s| {
                    s.bg(rgb(theme.surface_elevated))
                        .text_color(rgb(theme.text_primary))
                })
                .on_click(move |_: &ClickEvent, window, cx| {
                    cb(step_id.clone(), window, cx);
                });
        }
        items.push(crumb.into_any_element());
    }

    div()
        .w_full()
        .rounded(px(11.0))
        .bg(rgb(theme.surface_primary))
        .border_1()
        .border_color(rgba(theme.border_subtle))
        .px(px(12.0))
        .py(px(10.0))
        .flex()
        .flex_col()
        .gap(px(5.0))
        .child(
            div()
                .font_family(FONT_UI_FAMILY)
                .text_size(px(11.5))
                .text_color(rgb(theme.text_muted))
                .child("From the start"),
        )
        .child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(5.0))
                .children(items),
        )
        .into_any_element()
}

/// Renders the syntax-colored `Code proof` block with horizontal scrolling,
/// inline plain-English glosses, one-click snippet copy, and click-line-to-open.
#[allow(clippy::too_many_arguments)]
fn render_code_proof_block(
    rel_path: &str,
    proof: &CachedCodeProof,
    show_full_file: bool,
    theme: &ThemeTokens,
    on_toggle_full_file: SheetUnitAction,
    on_jump: SheetStringAction,
    on_open_in_editor: SheetOpenEditorAction,
    on_copy_code: SheetStringAction,
    on_hover_target: SheetHoverAction,
) -> AnyElement {
    let match_count = proof.map_match_lines.len();
    let total_lines = proof.document.lines.len();
    let (start_idx, end_idx) = select_proof_window(proof, show_full_file);
    let can_expand = total_lines > 14;
    let visible_snippet: String = if proof.document.lines.is_empty() {
        String::new()
    } else {
        proof.document.lines[start_idx..end_idx]
            .iter()
            .map(|l| l.text.as_str())
            .collect::<Vec<_>>()
            .join("\n")
    };

    let match_caption = if match_count == 1 {
        "1 highlighted line matches map".to_string()
    } else if match_count > 1 {
        format!("{match_count} highlighted lines match map")
    } else {
        format_line_count(total_lines as u32)
    };

    let highlight_band_bg = match theme.mode {
        ThemeMode::Dark => rgba((theme.accent_outgoing << 8) | 0x22),
        ThemeMode::Light => rgba((theme.accent_outgoing << 8) | 0x16),
    };
    let row_hover_bg = rgba(theme.control_hover_bg);

    let code_rows: Vec<AnyElement> = if let Some(ref err) = proof.read_error {
        vec![div()
            .px(px(12.0))
            .py(px(12.0))
            .font_family(FONT_UI_FAMILY)
            .text_size(px(12.5))
            .text_color(rgb(theme.text_muted))
            .child(err.clone())
            .into_any_element()]
    } else if proof.document.lines.is_empty() {
        vec![div()
            .px(px(12.0))
            .py(px(12.0))
            .font_family(FONT_UI_FAMILY)
            .text_size(px(12.5))
            .text_color(rgb(theme.text_muted))
            .child("This file is empty.")
            .into_any_element()]
    } else {
        proof.document.lines[start_idx..end_idx]
            .iter()
            .map(|line| {
                let is_match = proof.map_match_lines.contains(&line.line_number);
                let gloss = proof.glosses_by_line.get(&line.line_number);
                let target_file = proof.map_match_targets.get(&line.line_number).cloned();
                let styled = line.styled_text_truncated(160, theme);

                let row_id = SharedString::from(format!("code-proof-line-{}", line.line_number));
                let mut row = div()
                    .id(row_id)
                    .min_w_full()
                    .px(px(10.0))
                    .py(px(3.0))
                    .flex()
                    .items_baseline()
                    .gap(px(10.0))
                    .cursor_pointer()
                    .hover(move |s| s.bg(row_hover_bg))
                    .when(is_match, |el| el.bg(highlight_band_bg));

                if let Some(target_for_hover) = target_file.clone() {
                    let hover_cb = Rc::clone(&on_hover_target);
                    let jump_cb = Rc::clone(&on_jump);
                    let target_for_click = target_for_hover.clone();
                    row = row
                        .on_hover(move |hovered, window, cx| {
                            if *hovered {
                                hover_cb(Some(target_for_hover.clone()), window, cx);
                            } else {
                                hover_cb(None, window, cx);
                            }
                        })
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(move |_: &ClickEvent, window, cx| {
                            jump_cb(target_for_click.clone(), window, cx);
                        });
                } else {
                    let open_cb = Rc::clone(&on_open_in_editor);
                    let open_path = rel_path.to_string();
                    let line_no = line.line_number;
                    row = row
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(move |_: &ClickEvent, window, cx| {
                            open_cb(open_path.clone(), line_no, window, cx);
                        });
                }

                row.child(
                    div()
                        .w(px(28.0))
                        .flex_shrink_0()
                        .font_family(FONT_MONO_FAMILY)
                        .text_size(px(11.0))
                        .text_color(rgb(theme.text_muted))
                        .child(format!("{:>3}", line.line_number)),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .whitespace_nowrap()
                        .font_family(FONT_MONO_FAMILY)
                        .text_size(px(11.5))
                        .line_height(px(18.0))
                        .text_color(rgb(theme.syntax_code))
                        .child(styled),
                )
                .children(gloss.map(|g| {
                    div()
                        .ml_auto()
                        .pl(px(14.0))
                        .flex_shrink_0()
                        .whitespace_nowrap()
                        .font_family(FONT_UI_FAMILY)
                        .text_size(px(11.0))
                        .text_color(rgb(theme.text_muted))
                        .child(g.text.clone())
                }))
                .into_any_element()
            })
            .collect()
    };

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
                        .child("Code proof"),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .child(
                            div()
                                .font_family(FONT_UI_FAMILY)
                                .text_size(px(11.5))
                                .text_color(rgb(theme.text_muted))
                                .child(match_caption),
                        )
                        .when(!visible_snippet.is_empty(), |row| {
                            let snippet = visible_snippet.clone();
                            let copy_cb = Rc::clone(&on_copy_code);
                            row.child(
                                div()
                                    .id("code-proof-copy-snippet-btn")
                                    .px(px(7.0))
                                    .py(px(2.0))
                                    .rounded(px(6.0))
                                    .bg(rgba(theme.control_bg))
                                    .border_1()
                                    .border_color(rgba(theme.border_subtle))
                                    .cursor_pointer()
                                    .font_family(FONT_UI_FAMILY)
                                    .text_size(px(12.5))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(theme.text_secondary))
                                    .hover(|s| s.text_color(rgb(theme.text_primary)))
                                    .active(|s| s.opacity(0.78))
                                    .on_click(move |_: &ClickEvent, window, cx| {
                                        copy_cb(snippet.clone(), window, cx);
                                    })
                                    .child("Copy"),
                            )
                        })
                        .when(can_expand, |row| {
                            row.child(
                                div()
                                    .id("code-proof-toggle-full-btn")
                                    .px(px(7.0))
                                    .py(px(2.0))
                                    .rounded(px(6.0))
                                    .bg(rgba(theme.control_bg))
                                    .border_1()
                                    .border_color(rgba(theme.border_subtle))
                                    .cursor_pointer()
                                    .font_family(FONT_UI_FAMILY)
                                    .text_size(px(12.5))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(theme.text_secondary))
                                    .hover(|s| s.text_color(rgb(theme.text_primary)))
                                    .active(|s| s.opacity(0.78))
                                    .on_click(move |_: &ClickEvent, window, cx| {
                                        on_toggle_full_file(window, cx);
                                    })
                                    .child(if show_full_file {
                                        "Key lines"
                                    } else {
                                        "Full file"
                                    }),
                            )
                        }),
                ),
        )
        .child(
            div()
                .id("code-proof-scroll-x")
                .w_full()
                .rounded(px(12.0))
                .bg(rgb(theme.surface_code))
                .border_1()
                .border_color(rgba(theme.border_subtle))
                .py(px(8.0))
                .overflow_x_scroll()
                .child(div().min_w_full().flex().flex_col().children(code_rows)),
        )
        .into_any_element()
}

/// Selects a clean focused line slice around the map-matching proving lines
/// (or full file up to 240 lines when expanded).
fn select_proof_window(proof: &CachedCodeProof, show_full_file: bool) -> (usize, usize) {
    let total = proof.document.lines.len();
    if total == 0 {
        return (0, 0);
    }
    if show_full_file {
        return (0, total.min(240));
    }
    let window_size = 11usize;
    if total <= window_size {
        return (0, total);
    }

    let anchor_line = proof
        .map_match_lines
        .iter()
        .next()
        .copied()
        .or_else(|| proof.glosses_by_line.keys().next().copied())
        .unwrap_or(1) as usize;
    let start = anchor_line.saturating_sub(2);
    let end = (start + window_size).min(total);
    let start = end.saturating_sub(window_size);
    (start, end)
}

fn summarize_neighbors(index: &GraphIndex, list: &[&Neighbor]) -> String {
    match list {
        [] => "None in project".to_string(),
        [only] => neighbor_display_role(index, only),
        [first, rest @ ..] => {
            let role = neighbor_display_role(index, first);
            let more = rest.len();
            if more == 1 {
                format!("{role} + 1 piece")
            } else {
                format!("{role} + {more} pieces")
            }
        }
    }
}

fn neighbor_display_role(index: &GraphIndex, neighbor: &Neighbor) -> String {
    if let Some(idx) = index.node_index(&neighbor.id) {
        return plain_role_for_file(&index.nodes()[idx]);
    }
    neighbor.name.clone()
}

fn build_plain_clipboard_summary(
    plain_title: &str,
    rel_path: &str,
    summary: &str,
    used_by_count: usize,
    uses_count: usize,
) -> String {
    format!(
        "{plain_title} ({rel_path})\n{summary}\nUsed by: {used_by_count} files\nUses: {uses_count} files"
    )
}

fn format_line_count(loc: u32) -> String {
    if loc == 1 {
        "1 line".to_string()
    } else {
        format!("{loc} lines")
    }
}
