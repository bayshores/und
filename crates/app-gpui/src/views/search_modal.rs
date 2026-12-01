//! Live Find search modal triggered by `secondary-k` (`Cmd+K` / `Ctrl+K`) or
//! the toolbar `Find file or screen` pill.
//!
//! Filters files live by both filename/path and plain-English role, supports
//! full keyboard navigation (`Up`, `Down`, `Enter`, `Escape`, `Backspace`),
//! and jumps straight to the matched file on the Territory Map with Code Proof.

use std::rc::Rc;

use gpui::prelude::FluentBuilder;
use gpui::{
    div, hsla, point, px, rgb, rgba, svg, AnimationExt, AnyElement, BoxShadow, ClickEvent,
    FocusHandle, FontWeight, InteractiveElement, IntoElement, KeyDownEvent, MouseButton,
    ParentElement, SharedString, StatefulInteractiveElement, Styled, Window,
};
use und_core::model::NodeKind;
use und_core::plain::plain_role_for_file;
use und_core::view::GraphIndex;

use crate::anim::{ease_out_anim, POPOVER_TRANSITION_MS};
use crate::assets::{icon_path_for_file, FONT_MONO_FAMILY, FONT_UI_FAMILY};
use crate::canvas::territory::icon_tint;
use crate::theme::{ThemeMode, ThemeTokens};

/// One ranked search match returned by `search_project_files`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FindMatch {
    pub file_id: String,
    pub plain_role: String,
    pub relative_path: String,
    pub part_name: String,
    pub subtitle: Option<String>,
}

/// Live-filters project files by filename, path, plain-English role, and symbol names.
pub fn search_project_files(index: &GraphIndex, query: &str, limit: usize) -> Vec<FindMatch> {
    let trimmed = query.trim().to_ascii_lowercase();
    let overview = index.overview();
    let part_for_path = |path: &str| -> String {
        overview
            .parts
            .iter()
            .find(|p| !p.folder.is_empty() && path.starts_with(&p.folder))
            .map(|p| p.name.clone())
            .unwrap_or_else(|| "Project".to_string())
    };

    if trimmed.is_empty() {
        // Show entry files first, then top code files so beginners can click right away.
        let mut results: Vec<FindMatch> = Vec::new();
        let mut seen = std::collections::BTreeSet::new();
        for start in &overview.starts {
            if let Some(idx) = index.node_index(&start.id) {
                let node = &index.nodes()[idx];
                if seen.insert(node.id.clone()) {
                    results.push(FindMatch {
                        file_id: node.id.clone(),
                        plain_role: plain_role_for_file(node),
                        relative_path: node.path.clone().unwrap_or_else(|| node.id.clone()),
                        part_name: start.part.clone(),
                        subtitle: Some("Starting file".to_string()),
                    });
                }
            }
        }
        for node in index.nodes() {
            if results.len() >= limit {
                break;
            }
            if node.kind != NodeKind::File || !seen.insert(node.id.clone()) {
                continue;
            }
            let rel = node.path.clone().unwrap_or_else(|| node.id.clone());
            results.push(FindMatch {
                file_id: node.id.clone(),
                plain_role: plain_role_for_file(node),
                part_name: part_for_path(&rel),
                relative_path: rel,
                subtitle: None,
            });
        }
        results.truncate(limit);
        return results;
    }

    let mut scored: Vec<(u8, usize, FindMatch)> = Vec::new();
    let mut seen_files = std::collections::BTreeSet::new();

    for node in index.nodes() {
        if !matches!(
            node.kind,
            NodeKind::File | NodeKind::Document | NodeKind::Config
        ) {
            continue;
        }
        let plain = plain_role_for_file(node);
        let plain_lower = plain.to_ascii_lowercase();
        let name_lower = node.name.to_ascii_lowercase();
        let rel = node.path.clone().unwrap_or_else(|| node.id.clone());
        let rel_lower = rel.to_ascii_lowercase();

        let score = if plain_lower == trimmed || name_lower == trimmed {
            0
        } else if plain_lower.starts_with(&trimmed) || name_lower.starts_with(&trimmed) {
            1
        } else if plain_lower.contains(&trimmed) || name_lower.contains(&trimmed) {
            2
        } else if rel_lower.contains(&trimmed) {
            3
        } else {
            continue;
        };

        seen_files.insert(node.id.clone());
        scored.push((
            score,
            plain.len(),
            FindMatch {
                file_id: node.id.clone(),
                plain_role: plain,
                part_name: part_for_path(&rel),
                relative_path: rel,
                subtitle: None,
            },
        ));
    }

    // Supplement with symbol matches from `GraphIndex::search` pointing to their owning file.
    for hit in index.search(&trimmed, limit) {
        let Some(idx) = index.node_index(&hit.id) else {
            continue;
        };
        let Some(file_idx) = index.file_of(idx) else {
            continue;
        };
        let file_node = &index.nodes()[file_idx];
        if !seen_files.insert(file_node.id.clone()) {
            continue;
        }
        let rel = file_node
            .path
            .clone()
            .unwrap_or_else(|| file_node.id.clone());
        scored.push((
            4,
            hit.name.len(),
            FindMatch {
                file_id: file_node.id.clone(),
                plain_role: plain_role_for_file(file_node),
                part_name: part_for_path(&rel),
                relative_path: rel,
                subtitle: Some(format!("Defines {}", hit.name)),
            },
        ));
    }

    scored.sort_by(|a, b| {
        a.0.cmp(&b.0)
            .then_with(|| a.1.cmp(&b.1))
            .then_with(|| a.2.relative_path.cmp(&b.2.relative_path))
    });

    scored
        .into_iter()
        .take(limit)
        .map(|(_, _, item)| item)
        .collect()
}

pub type ModalAction = Rc<dyn Fn(&mut Window, &mut gpui::App)>;
pub type FilePickAction = Rc<dyn Fn(String, &mut Window, &mut gpui::App)>;
pub type KeyDownAction = Rc<dyn Fn(&KeyDownEvent, &mut Window, &mut gpui::App)>;

/// Callbacks wired from `ShellWindow` into the Find modal.
pub struct SearchModalActions {
    pub on_close: ModalAction,
    pub on_select_file: FilePickAction,
    pub on_key_down: KeyDownAction,
}

/// Props required to render the Find overlay modal.
pub struct SearchModalProps<'a> {
    pub query: &'a str,
    pub matches: &'a [FindMatch],
    pub selected_idx: usize,
    pub open_gen: u64,
    pub closing: bool,
    pub close_gen: u64,
    pub focus_handle: &'a FocusHandle,
    pub theme: &'a ThemeTokens,
}

/// Renders the centered `Find file or screen` overlay modal.
pub fn render_search_modal(props: SearchModalProps<'_>, actions: SearchModalActions) -> AnyElement {
    let theme = props.theme;
    let backdrop = match theme.mode {
        ThemeMode::Dark => rgba(0x0000_0088),
        ThemeMode::Light => rgba(0x1417_1F3A),
    };
    let shadow_color = match theme.mode {
        ThemeMode::Dark => hsla(0.0, 0.0, 0.0, 0.56),
        ThemeMode::Light => hsla(0.6, 0.18, 0.08, 0.18),
    };

    let on_close_backdrop = Rc::clone(&actions.on_close);
    let on_close_btn = Rc::clone(&actions.on_close);
    let on_key = Rc::clone(&actions.on_key_down);

    let rows: Vec<AnyElement> = if props.matches.is_empty() {
        vec![div()
            .px(px(16.0))
            .py(px(24.0))
            .flex()
            .items_center()
            .justify_center()
            .font_family(FONT_UI_FAMILY)
            .text_size(px(13.0))
            .text_color(rgb(theme.text_muted))
            .child("No matching files found.")
            .into_any_element()]
    } else {
        props
            .matches
            .iter()
            .enumerate()
            .map(|(idx, item)| {
                let selected = idx == props.selected_idx;
                let file_id = item.file_id.clone();
                let on_select = Rc::clone(&actions.on_select_file);
                let icon = icon_path_for_file(&item.relative_path);

                div()
                    .id(SharedString::from(format!("search-result-{idx}")))
                    .w_full()
                    .rounded(px(10.0))
                    .px(px(12.0))
                    .py(px(9.0))
                    .cursor_pointer()
                    .when(selected, |el| {
                        el.bg(rgb(theme.surface_elevated))
                            .border_1()
                            .border_color(rgba(theme.border_strong))
                    })
                    .when(!selected, |el| {
                        el.border_1()
                            .border_color(rgba(0x0000_0000))
                            .hover(|s| s.bg(rgb(theme.surface_elevated)))
                    })
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(move |_: &ClickEvent, window, cx| {
                        on_select(file_id.clone(), window, cx);
                    })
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
                            .gap(px(10.0))
                            .children(icon.map(|p| {
                                svg()
                                    .path(p)
                                    .w(px(15.0))
                                    .h(px(15.0))
                                    .flex_shrink_0()
                                    .text_color(rgb(icon_tint(p, theme)))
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
                                            .text_size(px(13.0))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(rgb(theme.text_primary))
                                            .child(item.plain_role.clone()),
                                    )
                                    .child(
                                        div()
                                            .truncate()
                                            .font_family(FONT_MONO_FAMILY)
                                            .text_size(px(11.0))
                                            .text_color(rgb(theme.text_muted))
                                            .child(item.relative_path.clone()),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .flex()
                            .flex_col()
                            .items_end()
                            .gap(px(2.0))
                            .child(
                                div()
                                    .font_family(FONT_UI_FAMILY)
                                    .text_size(px(11.5))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(theme.text_secondary))
                                    .child(item.part_name.clone()),
                            )
                            .children(item.subtitle.as_ref().map(|sub| {
                                div()
                                    .font_family(FONT_UI_FAMILY)
                                    .text_size(px(11.0))
                                    .text_color(rgb(theme.text_muted))
                                    .child(sub.clone())
                            })),
                    )
                    .into_any_element()
            })
            .collect()
    };

    let query_display = if props.query.is_empty() {
        div()
            .font_family(FONT_UI_FAMILY)
            .text_size(px(14.5))
            .text_color(rgb(theme.text_muted))
            .child("Type a file name or plain-English role...")
    } else {
        div()
            .flex()
            .items_center()
            .child(
                div()
                    .font_family(FONT_UI_FAMILY)
                    .text_size(px(14.5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(theme.text_primary))
                    .child(props.query.to_string()),
            )
            .child(
                div()
                    .w(px(1.5))
                    .h(px(16.0))
                    .ml(px(1.0))
                    .bg(rgb(theme.accent_outgoing)),
            )
    };

    let open_gen = props.open_gen;
    let closing = props.closing;
    let close_gen = props.close_gen;
    let card_anim_id = if closing {
        SharedString::from(format!("search-modal-card-close-{close_gen}"))
    } else {
        SharedString::from(format!("search-modal-card-open-{open_gen}"))
    };
    let backdrop_anim_id = if closing {
        SharedString::from(format!("search-modal-backdrop-close-{close_gen}"))
    } else {
        SharedString::from(format!("search-modal-backdrop-open-{open_gen}"))
    };
    div()
        .id("search-modal-backdrop")
        .absolute()
        .inset_0()
        .bg(backdrop)
        .flex()
        .items_start()
        .justify_center()
        .pt(px(84.0))
        .on_mouse_down(MouseButton::Left, move |_, window, cx| {
            on_close_backdrop(window, cx);
        })
        .child(
            div()
                .id("search-modal-card")
                .track_focus(props.focus_handle)
                .w(px(560.0))
                .max_h(px(460.0))
                .rounded(px(16.0))
                .bg(rgb(theme.popover_bg))
                .border_1()
                .border_color(rgba(theme.border_strong))
                .shadow(vec![BoxShadow {
                    color: shadow_color,
                    offset: point(px(0.0), px(18.0)),
                    blur_radius: px(40.0),
                    spread_radius: px(0.0),
                }])
                .overflow_hidden()
                .flex()
                .flex_col()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_key_down(move |event, window, cx| {
                    on_key(event, window, cx);
                })
                // Search input bar
                .child(
                    div()
                        .w_full()
                        .px(px(16.0))
                        .py(px(13.0))
                        .border_b_1()
                        .border_color(rgba(theme.border_subtle))
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(12.0))
                        .child(div().min_w_0().flex_1().child(query_display))
                        .child(
                            div()
                                .id("search-modal-close-btn")
                                .h(px(28.0))
                                .px(px(10.0))
                                .rounded(px(8.0))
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
                                .hover(|s| s.text_color(rgb(theme.text_primary)))
                                .active(|s| s.opacity(0.78))
                                .on_click(move |_: &ClickEvent, window, cx| {
                                    on_close_btn(window, cx);
                                })
                                .child("Esc"),
                        ),
                )
                // Filtered results list
                .child(
                    div()
                        .id("search-modal-results-scroll")
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .p(px(8.0))
                        .flex()
                        .flex_col()
                        .gap(px(2.0))
                        .children(rows),
                )
                // Calm keyboard hint footer
                .child(
                    div()
                        .px(px(16.0))
                        .py(px(9.0))
                        .bg(rgb(theme.surface_tray))
                        .border_t_1()
                        .border_color(rgba(theme.border_subtle))
                        .flex()
                        .items_center()
                        .justify_between()
                        .font_family(FONT_UI_FAMILY)
                        .text_size(px(11.5))
                        .text_color(rgb(theme.text_muted))
                        .child("Up and Down to move, Enter to open on Map")
                        .child(format!("{} shown", props.matches.len())),
                )
                .with_animation(
                    card_anim_id,
                    ease_out_anim(if closing { 140 } else { POPOVER_TRANSITION_MS }),
                    move |el, t| {
                        let p = if closing { 1.0 - t } else { t };
                        el.opacity(p).mt(px((1.0 - p) * -12.0))
                    },
                ),
        )
        .with_animation(
            backdrop_anim_id,
            ease_out_anim(if closing { 140 } else { POPOVER_TRANSITION_MS }),
            move |el, t| {
                let p = if closing { 1.0 - t } else { t };
                el.opacity(p)
            },
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;
    use und_core::extract::extract;
    use und_core::lang::{classify, FileClass};
    use und_core::resolve::{build_graph, ProjectFile};

    #[test]
    fn filters_by_plain_english_role_and_filename() {
        let sources = [
            ("ui/src/main.tsx", "import { App } from './App';\nApp();\n"),
            ("ui/src/App.tsx", "export function App() { return null; }\n"),
            (
                "ui/src/RehearsePanel.tsx",
                "export function RehearsePanel() { return null; }\n",
            ),
            (
                "ui/src/api.ts",
                "export function fetchQuiz() { return []; }\n",
            ),
        ];
        let files: Vec<ProjectFile> = sources
            .iter()
            .map(|(path, src)| {
                let class = classify(path).unwrap();
                let facts = match class {
                    FileClass::Code(_, g) => Some(extract(g, src).unwrap()),
                    _ => None,
                };
                ProjectFile {
                    path: path.to_string(),
                    class,
                    facts,
                    loc: Some(src.lines().count() as u32),
                }
            })
            .collect();
        let graph = build_graph(Path::new("/tmp/find-test"), &files).graph;
        let index = GraphIndex::new(graph);

        // Search by plain-English role ("Data Loader" matches ui/src/api.ts).
        let by_role = search_project_files(&index, "Data Loader", 8);
        assert_eq!(
            by_role.first().map(|m| m.file_id.as_str()),
            Some("ui/src/api.ts")
        );

        // Search by filename ("RehearsePanel").
        let by_name = search_project_files(&index, "rehearse", 8);
        assert_eq!(
            by_name.first().map(|m| m.file_id.as_str()),
            Some("ui/src/RehearsePanel.tsx")
        );

        // Empty query returns starting files first.
        let empty = search_project_files(&index, "", 8);
        assert!(!empty.is_empty());
    }
}
