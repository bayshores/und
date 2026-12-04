//! The Map panel: what the selected file is, which files use it, which
//! files it uses, and the lines of its code that prove it.
//!
//! Shows the selected file's official Simple Icon, plain-English role, real
//! relative path, line count, 1-sentence summary, reconciled clickable `Used by`
//! and `Uses` lists (jumping straight to target files even across parts),
//! clickable `From the start` breadcrumb trace, real tree-sitter syntax-colored
//! `Code proof` with inline `line_glosses`, and direct `Open in editor`,
//! `Practice with Quiz`, and `Copy summary` actions.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::ops::Range;
use std::path::Path;
use std::rc::Rc;

use gpui::prelude::FluentBuilder;
use gpui::{
    div, px, rgb, rgba, svg, AnyElement, ClickEvent, FontWeight, HighlightStyle,
    InteractiveElement, IntoElement, MouseButton, ParentElement, SharedString,
    StatefulInteractiveElement, Styled, StyledText, Window,
};
use und_core::plain::{
    line_glosses, plain_role_for_file, plain_summary_for_file, GlossKind, LineGloss,
};
use und_core::view::{GraphIndex, Neighbor, NodeDetail};

use crate::views::frame::{actions_row, idle_pill, main_pill, quiet_pill};

use crate::assets::{FONT_MONO_FAMILY, FONT_UI_FAMILY};
use crate::canvas::territory::{icon_for_card, icon_tint};
use crate::syntax::{highlight_source, HighlightedDocument, HighlightedLine, SyntaxToken};
use crate::theme::{ThemeId, ThemeMode, ThemeTokens};

const CODE_LINE_MAX_CHARS: usize = 160;

#[derive(Debug, Clone, PartialEq, Eq)]
struct ThemeSyntaxKey {
    id: ThemeId,
    keyword: u32,
    string: u32,
    function: u32,
    ty: u32,
    comment: u32,
    code: u32,
}

impl ThemeSyntaxKey {
    fn from_theme(theme: &ThemeTokens) -> Self {
        Self {
            id: theme.id.clone(),
            keyword: theme.syntax_keyword,
            string: theme.syntax_string,
            function: theme.syntax_function,
            ty: theme.syntax_type,
            comment: theme.syntax_comment,
            code: theme.syntax_code,
        }
    }
}

#[derive(Debug, Clone)]
struct CachedStyledLine {
    text: SharedString,
    highlights: Vec<(Range<usize>, HighlightStyle)>,
}

#[derive(Debug, Clone)]
struct CachedStyledRuns {
    key: ThemeSyntaxKey,
    lines: Vec<Option<CachedStyledLine>>,
}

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
    pub document: Rc<HighlightedDocument>,
    pub glosses_by_line: BTreeMap<u32, LineGloss>,
    pub map_match_lines: BTreeSet<u32>,
    pub map_match_targets: BTreeMap<u32, String>,
    pub first_proof_line: Option<u32>,
    pub read_error: Option<String>,
    styled_runs: RefCell<Option<CachedStyledRuns>>,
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
                    document: Rc::new(HighlightedDocument { lines: Vec::new() }),
                    glosses_by_line: BTreeMap::new(),
                    map_match_lines: BTreeSet::new(),
                    map_match_targets: BTreeMap::new(),
                    first_proof_line: None,
                    read_error: Some(format!("couldn't read this file. {err}")),
                    styled_runs: RefCell::new(None),
                };
            }
        };

        let document = Rc::new(highlight_source(file_id, &source));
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
            styled_runs: RefCell::new(None),
        }
    }

    /// Returns cached `StyledText` for `line_idx`, lazily building per-line runs
    /// once per theme palette.
    fn styled_line(&self, line_idx: usize, theme: &ThemeTokens) -> StyledText {
        let key = ThemeSyntaxKey::from_theme(theme);
        let mut cache = self.styled_runs.borrow_mut();
        let needs_reset = cache.as_ref().is_none_or(|entry| entry.key != key);
        if needs_reset {
            *cache = Some(CachedStyledRuns {
                key,
                lines: vec![None; self.document.lines.len()],
            });
        }
        let slot = &mut cache.as_mut().unwrap().lines[line_idx];
        let cached = slot.get_or_insert_with(|| {
            build_cached_styled_line(&self.document.lines[line_idx], CODE_LINE_MAX_CHARS, theme)
        });
        StyledText::new(cached.text.clone()).with_highlights(cached.highlights.clone())
    }
}

fn build_cached_styled_line(
    line: &HighlightedLine,
    max_chars: usize,
    theme: &ThemeTokens,
) -> CachedStyledLine {
    let (display_text, max_byte) = truncate_code_text(&line.text, max_chars);
    let highlights: Vec<(Range<usize>, HighlightStyle)> = line
        .spans
        .iter()
        .filter_map(|(range, token)| {
            if *token == SyntaxToken::Plain || range.start >= max_byte {
                return None;
            }
            let end = range.end.min(max_byte);
            if range.start < end
                && display_text.is_char_boundary(range.start)
                && display_text.is_char_boundary(end)
            {
                Some((
                    range.start..end,
                    HighlightStyle {
                        color: Some(rgb(token.color(theme)).into()),
                        ..HighlightStyle::default()
                    },
                ))
            } else {
                None
            }
        })
        .collect();
    CachedStyledLine {
        text: SharedString::from(display_text),
        highlights,
    }
}

fn truncate_code_text(text: &str, max_chars: usize) -> (String, usize) {
    if max_chars == usize::MAX || text.chars().count() <= max_chars {
        return (text.to_string(), text.len());
    }
    let keep = max_chars.saturating_sub(3);
    let cut_byte = text
        .char_indices()
        .nth(keep)
        .map(|(idx, _)| idx)
        .unwrap_or(text.len());
    let mut out = String::with_capacity(cut_byte + 3);
    out.push_str(&text[..cut_byte]);
    out.push_str("...");
    (out, cut_byte)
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
    /// Pins the file as a starting point for the agent, or unpins it.
    pub on_toggle_pin: SheetUnitAction,
}

/// All data needed to render the Map panel.
pub struct CodeSheetProps<'a> {
    pub index: &'a GraphIndex,
    pub active_view_id: &'a str,
    pub detail: &'a NodeDetail,
    pub proof: &'a CachedCodeProof,
    pub expanded_neighbors: Option<NeighborListTab>,
    pub show_full_file: bool,
    pub copied_notice: Option<&'a str>,
    /// `true` when the person pinned this file ("Start here").
    pub pinned: bool,
    /// `true` when pins are turned off because the project's `.und` folder
    /// is read-only and its map lives in und's private cache folder.
    pub pins_disabled: bool,
    /// The mark of the understood map, when the file has one.
    pub knows: Option<und_core::catchup::Knows>,
    pub theme: &'a ThemeTokens,
}

/// Renders the Map panel. `frame::workspace` gives it its width and frame.
pub fn render_code_sheet(props: CodeSheetProps<'_>, actions: CodeSheetActions) -> AnyElement {
    let theme = props.theme;
    let node = &props.detail.node;
    let rel_path = node.path.as_deref().unwrap_or(&node.id);
    let plain_title = plain_role_for_file(node);
    // Core writes the line under the title without the title in it.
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
    let on_pin = Rc::clone(&actions.on_toggle_pin);
    // What the button does, not what a pin promises: see `PIN_NOTICE`.
    let pin_label = if props.pinned {
        "Unpin"
    } else {
        "Pin for my agent"
    };

    div()
        .id("docked-code-proof-sheet")
        .size_full()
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
                                                .font_weight(FontWeight::NORMAL)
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
                        )
                        // The same words as on its block of the map.
                        .children(props.knows.map(|knows| {
                            div()
                                .pt(px(2.0))
                                .font_family(FONT_UI_FAMILY)
                                .text_size(px(12.0))
                                .font_weight(FontWeight::NORMAL)
                                .text_color(rgb(theme.text_secondary))
                                .child(knows.words())
                        })),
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
                // 3. The files that use it, and the files it uses
                .child(render_neighbor_lists(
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
                    if r.reason != "ok" || r.steps.is_empty() {
                        None
                    } else if is_a_start_itself(&r.steps, &node.id) {
                        Some(render_starts_here(theme))
                    } else {
                        Some(render_from_start_trace(
                            props.index,
                            &r.steps,
                            &node.id,
                            theme,
                            Rc::clone(&actions.on_jump_to_file),
                        ))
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
                .children(props.copied_notice.map(|msg| {
                    div()
                        .font_family(FONT_UI_FAMILY)
                        .text_size(px(12.0))
                        .text_color(rgb(theme.text_muted))
                        .child(msg.to_string())
                }))
                .child(
                    actions_row()
                        .child(
                            main_pill("code-sheet-open-editor-btn", "Open in editor", theme)
                                .on_click(move |_: &ClickEvent, window, cx| {
                                    on_open(open_path.clone(), open_line, window, cx);
                                }),
                        )
                        .child(
                            quiet_pill("code-sheet-practice-quiz-btn", "Quiz me on this", theme)
                                .on_click(move |_: &ClickEvent, window, cx| {
                                    on_quiz(window, cx);
                                }),
                        )
                        .child(
                            quiet_pill("code-sheet-copy-summary-btn", "Copy what it does", theme)
                                .on_click(move |_: &ClickEvent, window, cx| {
                                    on_copy(clipboard_summary.clone(), window, cx);
                                }),
                        ),
                )
                .child(actions_row().child({
                    let button = if props.pins_disabled {
                        idle_pill("code-sheet-pin-btn", pin_label, theme)
                    } else {
                        quiet_pill("code-sheet-pin-btn", pin_label, theme)
                    };
                    button
                        .debug_selector(|| "code-sheet-pin-btn".to_string())
                        .on_click(move |_: &ClickEvent, window, cx| {
                            on_pin(window, cx);
                        })
                })),
        )
        .into_any_element()
}

/// How many files a list shows before its "Show all" row.
const NEIGHBORS_SHOWN: usize = 5;

/// The two lists of the panel: the files that use this one (gold, the
/// color they have on the map) and the files it uses (blue). A row goes
/// to that file.
fn render_neighbor_lists(
    index: &GraphIndex,
    used_by: &[&Neighbor],
    uses: &[&Neighbor],
    expanded: Option<NeighborListTab>,
    theme: &ThemeTokens,
    on_toggle: SheetNeighborTabAction,
    on_jump: SheetStringAction,
) -> AnyElement {
    div()
        .flex()
        .flex_col()
        .gap(px(14.0))
        .child(neighbor_list(
            index,
            NeighborListTab::UsedBy,
            used_by,
            expanded,
            theme,
            Rc::clone(&on_toggle),
            Rc::clone(&on_jump),
        ))
        .child(neighbor_list(
            index,
            NeighborListTab::Uses,
            uses,
            expanded,
            theme,
            on_toggle,
            on_jump,
        ))
        .into_any_element()
}

fn neighbor_list(
    index: &GraphIndex,
    tab: NeighborListTab,
    items: &[&Neighbor],
    expanded: Option<NeighborListTab>,
    theme: &ThemeTokens,
    on_toggle: SheetNeighborTabAction,
    on_jump: SheetStringAction,
) -> AnyElement {
    let (label, nothing, color, key) = match tab {
        NeighborListTab::UsedBy => (
            "these use it",
            "no other file uses it",
            theme.accent_incoming,
            "used-by",
        ),
        NeighborListTab::Uses => (
            "it uses these",
            "it doesn't use any other file",
            theme.accent_outgoing,
            "uses",
        ),
    };
    if items.is_empty() {
        return div()
            .font_family(FONT_UI_FAMILY)
            .text_size(px(12.5))
            .text_color(rgb(theme.text_muted))
            .child(nothing)
            .into_any_element();
    }

    let open = expanded == Some(tab);
    let shown = neighbors_shown(items.len(), open);
    let rows = items.iter().take(shown).enumerate().map(|(idx, neighbor)| {
        let target_id = neighbor.id.clone();
        let cb = Rc::clone(&on_jump);
        div()
            .id(SharedString::from(format!("neighbor-{key}-{idx}")))
            .mx(px(-8.0))
            .px(px(8.0))
            .py(px(7.0))
            .border_t_1()
            .border_color(rgba(theme.border_subtle))
            .cursor_pointer()
            .hover(|s| s.bg(rgba(theme.control_hover_bg)))
            .on_click(move |_: &ClickEvent, window, cx| {
                cb(target_id.clone(), window, cx);
            })
            .flex()
            .items_center()
            .justify_between()
            .gap(px(10.0))
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .truncate()
                    .font_family(FONT_UI_FAMILY)
                    .text_size(px(13.0))
                    .font_weight(FontWeight::NORMAL)
                    .text_color(rgb(theme.text_primary))
                    .child(neighbor_display_role(index, neighbor)),
            )
            .child(
                div()
                    .max_w(px(170.0))
                    .truncate()
                    .font_family(FONT_MONO_FAMILY)
                    .text_size(px(11.0))
                    .text_color(rgb(theme.text_muted))
                    .child(neighbor.name.clone()),
            )
    });

    let more = (items.len() > NEIGHBORS_SHOWN).then(|| {
        div()
            .id(SharedString::from(format!("neighbor-{key}-more")))
            .mx(px(-8.0))
            .px(px(8.0))
            .py(px(7.0))
            .border_t_1()
            .border_color(rgba(theme.border_subtle))
            .cursor_pointer()
            .font_family(FONT_UI_FAMILY)
            .text_size(px(12.5))
            .text_color(rgb(theme.text_secondary))
            .hover(|s| s.text_color(rgb(theme.text_primary)))
            .on_click(move |_: &ClickEvent, window, cx| {
                on_toggle(tab, window, cx);
            })
            .child(if open {
                "Show fewer".to_string()
            } else {
                format!("Show all {}", items.len())
            })
    });

    div()
        .flex()
        .flex_col()
        .child(
            div()
                .pb(px(6.0))
                .flex()
                .items_center()
                .gap(px(8.0))
                .child(div().w(px(10.0)).h(px(2.0)).rounded_full().bg(rgb(color)))
                .child(
                    div()
                        .font_family(FONT_UI_FAMILY)
                        .text_size(px(12.0))
                        .text_color(rgb(theme.text_muted))
                        .child(label),
                ),
        )
        .children(rows)
        .children(more)
        .into_any_element()
}

/// How many rows of a list of `total` files are on screen.
fn neighbors_shown(total: usize, open: bool) -> usize {
    if open {
        total
    } else {
        total.min(NEIGHBORS_SHOWN)
    }
}

/// `true` when the way from the start to the open file is that file alone:
/// it is a start. A list of one name, the name in the panel's title, would
/// say nothing new.
fn is_a_start_itself(steps: &[und_core::route::RouteStep], open_id: &str) -> bool {
    matches!(steps, [only] if only.id == open_id)
}

/// The line in place of the `From the start` list for a file that is a
/// start.
fn render_starts_here(theme: &ThemeTokens) -> AnyElement {
    div()
        .font_family(FONT_UI_FAMILY)
        .text_size(px(12.0))
        .text_color(rgb(theme.text_muted))
        .child(STARTS_HERE_WORDS)
        .into_any_element()
}

const STARTS_HERE_WORDS: &str = "it starts here";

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
                FontWeight::NORMAL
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

    // One line, no box and no heading over it: the words lead into the way.
    div()
        .w_full()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(px(5.0))
        .child(
            div()
                .mr(px(4.0))
                .font_family(FONT_UI_FAMILY)
                .text_size(px(12.0))
                .text_color(rgb(theme.text_muted))
                .child("how the program gets here from its start"),
        )
        .children(items)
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
    let has_visible_snippet = end_idx > start_idx
        && (end_idx - start_idx > 1 || !proof.document.lines[start_idx].text.is_empty());

    let match_caption = if match_count == 1 {
        "the highlighted line is on the map".to_string()
    } else if match_count > 1 {
        format!("{match_count} highlighted lines are on the map")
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
            .child("this file is empty")
            .into_any_element()]
    } else {
        proof.document.lines[start_idx..end_idx]
            .iter()
            .enumerate()
            .map(|(offset, line)| {
                let is_match = proof.map_match_lines.contains(&line.line_number);
                let gloss = proof.glosses_by_line.get(&line.line_number);
                let target_file = proof.map_match_targets.get(&line.line_number).cloned();
                let styled = proof.styled_line(start_idx + offset, theme);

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
                        .child("its code"),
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
                        .when(has_visible_snippet, |row| {
                            let doc = Rc::clone(&proof.document);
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
                                    .font_weight(FontWeight::NORMAL)
                                    .text_color(rgb(theme.text_secondary))
                                    .hover(|s| s.text_color(rgb(theme.text_primary)))
                                    .active(|s| s.opacity(0.78))
                                    .on_click(move |_: &ClickEvent, window, cx| {
                                        let snippet = doc.lines[start_idx..end_idx]
                                            .iter()
                                            .map(|l| l.text.as_str())
                                            .collect::<Vec<_>>()
                                            .join("\n");
                                        copy_cb(snippet, window, cx);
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
                                    .font_weight(FontWeight::NORMAL)
                                    .text_color(rgb(theme.text_secondary))
                                    .hover(|s| s.text_color(rgb(theme.text_primary)))
                                    .active(|s| s.opacity(0.78))
                                    .on_click(move |_: &ClickEvent, window, cx| {
                                        on_toggle_full_file(window, cx);
                                    })
                                    .child(if show_full_file {
                                        "Key lines"
                                    } else {
                                        "Whole file"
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
    let files = |n: usize| {
        if n == 1 {
            "1 file".to_string()
        } else {
            format!("{n} files")
        }
    };
    format!(
        "{plain_title} ({rel_path})\n{summary}\nused by {}\nuses {}",
        files(used_by_count),
        files(uses_count)
    )
}

fn format_line_count(loc: u32) -> String {
    if loc == 1 {
        "1 line".to_string()
    } else {
        format!("{loc} lines")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_start_file_is_not_listed_as_its_own_way_from_the_start() {
        let step = |id: &str| und_core::route::RouteStep {
            id: id.to_string(),
            name: id.to_string(),
            kind: "file",
            box_id: None,
        };
        assert!(is_a_start_itself(&[step("src/main.tsx")], "src/main.tsx"));
        assert!(!is_a_start_itself(
            &[step("src/main.tsx"), step("src/api.ts")],
            "src/api.ts"
        ));
        assert!(!is_a_start_itself(&[step("src/main.tsx")], "src/api.ts"));
        assert!(!is_a_start_itself(&[], "src/main.tsx"));
    }

    #[test]
    fn a_long_list_shows_five_files_until_it_is_opened() {
        assert_eq!(neighbors_shown(3, false), 3);
        assert_eq!(neighbors_shown(9, false), NEIGHBORS_SHOWN);
        assert_eq!(neighbors_shown(9, true), 9);
    }

    #[test]
    fn styled_line_cache_populates_lazily_and_invalidates_on_theme_change() {
        let doc = highlight_source(
            "src/example.rs",
            "pub fn alpha() -> u32 { 1 }\npub fn beta() -> u32 { 2 }\n",
        );
        let proof = CachedCodeProof {
            file_id: "src/example.rs".to_string(),
            document: Rc::new(doc),
            glosses_by_line: BTreeMap::new(),
            map_match_lines: BTreeSet::new(),
            map_match_targets: BTreeMap::new(),
            first_proof_line: Some(1),
            read_error: None,
            styled_runs: RefCell::new(None),
        };
        let dark = ThemeTokens::builtin(&ThemeId::StaticNoir).expect("builtin dark");
        let light = ThemeTokens::builtin(&ThemeId::AlpineMilk).expect("builtin light");

        let _ = proof.styled_line(0, &dark);
        {
            let cache = proof.styled_runs.borrow();
            let entry = cache.as_ref().expect("cache populated");
            assert_eq!(entry.key.id, ThemeId::StaticNoir);
            assert!(entry.lines[0].is_some());
            assert!(entry.lines[1].is_none(), "unrendered line stays lazy");
        }

        let _ = proof.styled_line(1, &light);
        {
            let cache = proof.styled_runs.borrow();
            let entry = cache.as_ref().expect("cache rebuilt on theme change");
            assert_eq!(entry.key.id, ThemeId::AlpineMilk);
            assert!(entry.lines[0].is_none());
            assert!(entry.lines[1].is_some());
        }
    }
}
