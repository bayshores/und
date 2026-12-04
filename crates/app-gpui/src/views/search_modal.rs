//! Live Find search modal triggered by `secondary-k` (`Cmd+K` / `Ctrl+K`) or
//! the toolbar `Find a file` field.
//!
//! Filters files live by both filename/path and plain-English role, supports
//! full keyboard navigation (`Up`, `Down`, `Enter`, `Escape`, `Backspace`),
//! and jumps straight to the matched file on the Territory Map with Code Proof.

use std::collections::HashSet;
use std::rc::Rc;
use std::sync::{Arc, Weak};

use gpui::prelude::FluentBuilder;
use gpui::{
    div, hsla, point, px, rgb, rgba, svg, AnimationExt, AnyElement, BoxShadow, ClickEvent,
    FocusHandle, FontWeight, InteractiveElement, IntoElement, KeyDownEvent, MouseButton,
    ParentElement, SharedString, StatefulInteractiveElement, Styled, Window,
};
use und_core::model::NodeKind;
use und_core::name_match::{NameMatch, TypedWord};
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

/// Sort keys of a match. A smaller one is listed first. The keys for a full
/// match in a file's name, role or path are 0 to 3.
const SCORE_SYMBOL: u8 = 4;
/// A file whose name is only close to the typed word (a typing mistake).
/// How far away it is, is added to this, so it must stay below the next one.
const SCORE_CLOSE_FILE: u8 = 10;
/// A file with a function or class whose name is only close to the typed word.
const SCORE_CLOSE_SYMBOL: u8 = 100;

/// Live-filters project files by filename, path, plain-English role, and symbol names.
///
/// A typing mistake in a name is forgiven (see `und_core::name_match`). Full
/// matches are listed first, the forgiven ones after them.
pub fn search_project_files(index: &GraphIndex, query: &str, limit: usize) -> Vec<FindMatch> {
    let mut typed = TypedWord::new(query);
    let trimmed = typed.as_str().to_string();
    let overview = index.overview();
    let part_for_path = |path: &str| -> String {
        overview
            .parts
            .iter()
            .find(|p| !p.folder.is_empty() && path.starts_with(&p.folder))
            .map(|p| p.name.clone())
            .unwrap_or_else(|| "top folder".to_string())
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
                        subtitle: Some("the program starts here".to_string()),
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
    let mut seen_files: HashSet<&str> = HashSet::new();
    let mut exact_hits = 0usize;
    let mut fuzzy_candidates: Vec<(usize, String, String, String)> = Vec::new();

    for (node_idx, node) in index.nodes().iter().enumerate() {
        if !matches!(
            node.kind,
            NodeKind::File | NodeKind::Document | NodeKind::Config
        ) {
            continue;
        }
        let plain = plain_role_for_file(node);
        let plain_lower = plain.to_ascii_lowercase();
        let name_lower = node.name.to_ascii_lowercase();
        let rel = node.path.as_deref().unwrap_or(node.id.as_str());
        let rel_lower = rel.to_ascii_lowercase();

        let score = if plain_lower == trimmed || name_lower == trimmed {
            Some(0)
        } else if plain_lower.starts_with(&trimmed) || name_lower.starts_with(&trimmed) {
            Some(1)
        } else if plain_lower.contains(&trimmed) || name_lower.contains(&trimmed) {
            Some(2)
        } else if rel_lower.contains(&trimmed) {
            Some(3)
        } else {
            None
        };

        if let Some(score) = score {
            exact_hits += 1;
            seen_files.insert(node.id.as_str());
            scored.push((
                score,
                plain.len(),
                FindMatch {
                    file_id: node.id.clone(),
                    plain_role: plain,
                    part_name: part_for_path(rel),
                    relative_path: rel.to_string(),
                    subtitle: None,
                },
            ));
        } else if exact_hits < limit {
            fuzzy_candidates.push((node_idx, plain, name_lower, rel.to_string()));
        }
    }

    if exact_hits < limit {
        for (node_idx, plain, name_lower, rel) in fuzzy_candidates {
            if let Some(far) = typed.close(&name_lower) {
                let node = &index.nodes()[node_idx];
                seen_files.insert(node.id.as_str());
                scored.push((
                    SCORE_CLOSE_FILE + far.min(SCORE_CLOSE_SYMBOL - SCORE_CLOSE_FILE - 1),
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
            if !seen_files.insert(file_node.id.as_str()) {
                continue;
            }
            let rel = file_node
                .path
                .clone()
                .unwrap_or_else(|| file_node.id.clone());
            // `GraphIndex::search` also returns names that are only close to the
            // typed word. They go after everything that matched in full.
            let score = match typed.rank(&hit.name.to_lowercase()) {
                Some(NameMatch::Close(far)) => SCORE_CLOSE_SYMBOL.saturating_add(far),
                _ => SCORE_SYMBOL,
            };
            scored.push((
                score,
                hit.name.len(),
                FindMatch {
                    file_id: file_node.id.clone(),
                    plain_role: plain_role_for_file(file_node),
                    part_name: part_for_path(&rel),
                    relative_path: rel,
                    subtitle: Some(format!("{} is in this file", hit.name)),
                },
            ));
        }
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

/// Precomputed lowercased metadata for one searchable file, cached per `GraphIndex`.
#[derive(Debug, Clone)]
struct SearchFileEntry {
    file_id: String,
    plain_role: String,
    plain_lower: String,
    name_lower: String,
    relative_path: String,
    rel_lower: String,
    part_name: String,
}

#[derive(Debug, Default)]
struct CachedSearchIndex {
    graph: Weak<GraphIndex>,
    entries: Vec<SearchFileEntry>,
    empty_matches: Vec<FindMatch>,
}

impl CachedSearchIndex {
    fn ensure(&mut self, index: &Arc<GraphIndex>) {
        let same =
            self.graph.strong_count() > 0 && std::ptr::eq(self.graph.as_ptr(), Arc::as_ptr(index));
        if same {
            return;
        }
        let overview = index.overview();
        let part_for_path = |path: &str| -> String {
            overview
                .parts
                .iter()
                .find(|p| !p.folder.is_empty() && path.starts_with(&p.folder))
                .map(|p| p.name.clone())
                .unwrap_or_else(|| "top folder".to_string())
        };

        let mut entries = Vec::new();
        for node in index.nodes() {
            if !matches!(
                node.kind,
                NodeKind::File | NodeKind::Document | NodeKind::Config
            ) {
                continue;
            }
            let plain_role = plain_role_for_file(node);
            let plain_lower = plain_role.to_ascii_lowercase();
            let name_lower = node.name.to_ascii_lowercase();
            let relative_path = node.path.clone().unwrap_or_else(|| node.id.clone());
            let rel_lower = relative_path.to_ascii_lowercase();
            let part_name = part_for_path(&relative_path);
            entries.push(SearchFileEntry {
                file_id: node.id.clone(),
                plain_role,
                plain_lower,
                name_lower,
                relative_path,
                rel_lower,
                part_name,
            });
        }

        let empty_matches = search_project_files(index, "", FIND_LIMIT);
        self.graph = Arc::downgrade(index);
        self.entries = entries;
        self.empty_matches = empty_matches;
    }

    fn search(&self, index: &GraphIndex, query: &str, limit: usize) -> Vec<FindMatch> {
        let mut typed = TypedWord::new(query);
        let trimmed = typed.as_str().to_string();
        if trimmed.is_empty() {
            return self.empty_matches.iter().take(limit).cloned().collect();
        }

        let mut scored: Vec<(u8, usize, FindMatch)> = Vec::new();
        let mut seen_files: HashSet<&str> = HashSet::new();
        let mut exact_hits = 0usize;

        for entry in &self.entries {
            let score = if entry.plain_lower == trimmed || entry.name_lower == trimmed {
                Some(0)
            } else if entry.plain_lower.starts_with(&trimmed)
                || entry.name_lower.starts_with(&trimmed)
            {
                Some(1)
            } else if entry.plain_lower.contains(&trimmed) || entry.name_lower.contains(&trimmed) {
                Some(2)
            } else if entry.rel_lower.contains(&trimmed) {
                Some(3)
            } else {
                None
            };

            if let Some(score) = score {
                exact_hits += 1;
                seen_files.insert(entry.file_id.as_str());
                scored.push((
                    score,
                    entry.plain_role.len(),
                    FindMatch {
                        file_id: entry.file_id.clone(),
                        plain_role: entry.plain_role.clone(),
                        part_name: entry.part_name.clone(),
                        relative_path: entry.relative_path.clone(),
                        subtitle: None,
                    },
                ));
            }
        }

        if exact_hits < limit {
            for entry in &self.entries {
                if seen_files.contains(entry.file_id.as_str()) {
                    continue;
                }
                if let Some(far) = typed.close(&entry.name_lower) {
                    seen_files.insert(entry.file_id.as_str());
                    scored.push((
                        SCORE_CLOSE_FILE + far.min(SCORE_CLOSE_SYMBOL - SCORE_CLOSE_FILE - 1),
                        entry.plain_role.len(),
                        FindMatch {
                            file_id: entry.file_id.clone(),
                            plain_role: entry.plain_role.clone(),
                            part_name: entry.part_name.clone(),
                            relative_path: entry.relative_path.clone(),
                            subtitle: None,
                        },
                    ));
                }
            }

            let overview = index.overview();
            let part_for_path = |path: &str| -> String {
                overview
                    .parts
                    .iter()
                    .find(|p| !p.folder.is_empty() && path.starts_with(&p.folder))
                    .map(|p| p.name.clone())
                    .unwrap_or_else(|| "top folder".to_string())
            };

            for hit in index.search(&trimmed, limit) {
                let Some(idx) = index.node_index(&hit.id) else {
                    continue;
                };
                let Some(file_idx) = index.file_of(idx) else {
                    continue;
                };
                let file_node = &index.nodes()[file_idx];
                if !seen_files.insert(file_node.id.as_str()) {
                    continue;
                }
                let rel = file_node
                    .path
                    .clone()
                    .unwrap_or_else(|| file_node.id.clone());
                let score = match typed.rank(&hit.name.to_lowercase()) {
                    Some(NameMatch::Close(far)) => SCORE_CLOSE_SYMBOL.saturating_add(far),
                    _ => SCORE_SYMBOL,
                };
                scored.push((
                    score,
                    hit.name.len(),
                    FindMatch {
                        file_id: file_node.id.clone(),
                        plain_role: plain_role_for_file(file_node),
                        part_name: part_for_path(&rel),
                        relative_path: rel,
                        subtitle: Some(format!("{} is in this file", hit.name)),
                    },
                ));
            }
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
}

/// How many files the Find list shows.
pub const FIND_LIMIT: usize = 12;

/// The files found for the typed word, kept until the word changes.
///
/// The window is drawn many times while "Find a file" is open, and the
/// arrow keys and Enter need the list too. One search of a big project
/// takes several milliseconds, so it runs once per typed word (and again
/// when the map is read again), not at each of these.
#[derive(Debug, Default)]
pub struct FindResults {
    /// The typed word and the map the kept list was found for. The map is
    /// held weakly: it is told apart by where it is, and a weak hold
    /// keeps that place from being given to a new map.
    found_for: Option<(String, Weak<GraphIndex>)>,
    cached_index: CachedSearchIndex,
    matches: Vec<FindMatch>,
    /// How many times a search ran. Read by the tests.
    #[cfg(test)]
    searches: u64,
}

impl FindResults {
    /// The files found for `query` in `index`. Searches only when the word
    /// or the map differs from the last call.
    pub fn get(&mut self, index: &Arc<GraphIndex>, query: &str) -> &[FindMatch] {
        let same = self.found_for.as_ref().is_some_and(|(word, map)| {
            word == query
                && map.strong_count() > 0
                && std::ptr::eq(map.as_ptr(), Arc::as_ptr(index))
        });
        if !same {
            self.cached_index.ensure(index);
            self.matches = self.cached_index.search(index, query, FIND_LIMIT);
            self.found_for = Some((query.to_string(), Arc::downgrade(index)));
            #[cfg(test)]
            {
                self.searches += 1;
            }
        }
        &self.matches
    }

    /// How many times a search ran since this list was made.
    #[cfg(test)]
    pub fn searches(&self) -> u64 {
        self.searches
    }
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
    pub caret_visible: bool,
    pub open_gen: u64,
    pub closing: bool,
    pub close_gen: u64,
    pub focus_handle: &'a FocusHandle,
    pub theme: &'a ThemeTokens,
}

/// Renders the centered `Find a file` overlay.
pub fn render_search_modal(props: SearchModalProps<'_>, actions: SearchModalActions) -> AnyElement {
    let theme = props.theme;
    let backdrop = match theme.mode {
        ThemeMode::Dark => rgba(0x0000_0099),
        ThemeMode::Light => rgba(0x1417_1F40),
    };
    let shadow_color = match theme.mode {
        ThemeMode::Dark => hsla(0.0, 0.0, 0.0, 0.6),
        ThemeMode::Light => hsla(0.6, 0.18, 0.08, 0.2),
    };

    let on_close_backdrop = Rc::clone(&actions.on_close);
    let on_close_btn = Rc::clone(&actions.on_close);
    let on_key = Rc::clone(&actions.on_key_down);

    let rows: Vec<AnyElement> = if props.matches.is_empty() {
        let message = if props.query.is_empty() {
            "there are no files here to find".to_string()
        } else {
            format!("nothing matches \u{201c}{}\u{201d}", props.query)
        };
        vec![div()
            .h(px(96.0))
            .flex()
            .items_center()
            .justify_center()
            .font_family(FONT_UI_FAMILY)
            .text_size(px(13.5))
            .text_color(rgb(theme.text_muted))
            .child(message)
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
                // Why this file matched when its name did not, or else the
                // part of the project it is in.
                let aside = item
                    .subtitle
                    .clone()
                    .unwrap_or_else(|| item.part_name.clone());

                div()
                    .id(SharedString::from(format!("search-result-{idx}")))
                    .w_full()
                    .h(px(40.0))
                    .rounded(px(9.0))
                    .px(px(12.0))
                    .cursor_pointer()
                    .when(selected, |el| el.bg(rgba(theme.control_hover_bg)))
                    .when(!selected, |el| el.hover(|s| s.bg(rgba(theme.control_bg))))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(move |_: &ClickEvent, window, cx| {
                        on_select(file_id.clone(), window, cx);
                    })
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .child(
                        div()
                            .w(px(16.0))
                            .flex_shrink_0()
                            .flex()
                            .justify_center()
                            .children(icon.map(|p| {
                                svg()
                                    .path(p)
                                    .w(px(15.0))
                                    .h(px(15.0))
                                    .text_color(rgb(icon_tint(p, theme)))
                            })),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .max_w(px(240.0))
                            .truncate()
                            .font_family(FONT_UI_FAMILY)
                            .text_size(px(13.5))
                            .font_weight(FontWeight::NORMAL)
                            .text_color(rgb(theme.text_primary))
                            .child(item.plain_role.clone()),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .font_family(FONT_MONO_FAMILY)
                            .text_size(px(11.5))
                            .text_color(rgb(theme.text_muted))
                            .child(item.relative_path.clone()),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .max_w(px(150.0))
                            .truncate()
                            .font_family(FONT_UI_FAMILY)
                            .text_size(px(12.0))
                            .text_color(rgb(theme.text_muted))
                            .child(aside),
                    )
                    .into_any_element()
            })
            .collect()
    };

    let caret = div()
        .w(px(2.0))
        .h(px(20.0))
        .ml(px(1.0))
        .rounded(px(1.0))
        .bg(rgb(theme.accent_primary))
        .opacity(if props.caret_visible { 1.0 } else { 0.0 });
    let query_display = if props.query.is_empty() {
        div()
            .flex()
            .items_center()
            .min_w_0()
            .font_family(FONT_UI_FAMILY)
            .text_size(px(17.0))
            .child(caret)
            .child(
                div()
                    .ml(px(2.0))
                    .text_color(rgb(theme.text_muted))
                    .child("find a file by its name or what it does"),
            )
    } else {
        div()
            .flex()
            .items_center()
            .min_w_0()
            .font_family(FONT_UI_FAMILY)
            .text_size(px(17.0))
            .child(
                div()
                    .truncate()
                    .font_weight(FontWeight::NORMAL)
                    .text_color(rgb(theme.text_primary))
                    .child(props.query.to_string()),
            )
            .child(caret)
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
        .pt(px(96.0))
        .on_mouse_down(MouseButton::Left, move |_, window, cx| {
            on_close_backdrop(window, cx);
        })
        .child(
            div()
                .id("search-modal-card")
                .track_focus(props.focus_handle)
                .w(px(600.0))
                .max_h(px(480.0))
                .rounded(px(16.0))
                .bg(rgb(theme.popover_bg))
                .border_1()
                .border_color(rgba(theme.border_subtle))
                .shadow(vec![BoxShadow {
                    color: shadow_color,
                    offset: point(px(0.0), px(24.0)),
                    blur_radius: px(56.0),
                    spread_radius: px(-6.0),
                }])
                .overflow_hidden()
                .flex()
                .flex_col()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_key_down(move |event, window, cx| {
                    cx.stop_propagation();
                    on_key(event, window, cx);
                })
                .child(
                    div()
                        .w_full()
                        .h(px(56.0))
                        .px(px(20.0))
                        .border_b_1()
                        .border_color(rgba(theme.border_subtle))
                        .flex()
                        .items_center()
                        .gap(px(12.0))
                        .child(div().min_w_0().flex_1().child(query_display))
                        .child(
                            div()
                                .id("search-modal-close-btn")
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
                                    on_close_btn(window, cx);
                                })
                                .child("Close"),
                        ),
                )
                .child(
                    div()
                        .id("search-modal-results-scroll")
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .p(px(8.0))
                        .flex()
                        .flex_col()
                        .gap(px(1.0))
                        .children(rows),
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

    /// Builds the index of a project from pairs of (path, text of the file).
    fn index_of(sources: &[(&str, &str)]) -> GraphIndex {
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
        GraphIndex::new(graph)
    }

    /// The paths of the files found for `query`, best match first.
    fn found(index: &GraphIndex, query: &str) -> Vec<String> {
        search_project_files(index, query, 12)
            .into_iter()
            .map(|m| m.file_id)
            .collect()
    }

    #[test]
    fn filters_by_plain_english_role_and_filename() {
        let index = index_of(&[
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
        ]);

        // Search by plain-English role ("Data Loader" matches ui/src/api.ts).
        let by_role = search_project_files(&index, "data loader", 8);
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

    const SHOP: &[(&str, &str)] = &[
        ("shop/src/cart.ts", "export const total = 1;\n"),
        ("shop/src/carts.ts", "export const all = 1;\n"),
        ("shop/src/smart_cart.ts", "export const smart = 1;\n"),
        ("shop/src/chart.ts", "export const bars = 1;\n"),
        ("shop/src/router.ts", "export const routes = 1;\n"),
        ("shop/src/footer.ts", "export const links = 1;\n"),
    ];

    #[test]
    fn letters_in_order_find_a_file() {
        let index = index_of(SHOP);
        // "crt" is in no name, but c, r, t are in "cart.ts" in this order.
        assert_eq!(
            found(&index, "crt").first().map(String::as_str),
            Some("shop/src/cart.ts")
        );
    }

    #[test]
    fn one_wrong_missing_or_swapped_letter_still_finds_a_file() {
        let index = index_of(SHOP);
        for typed in ["ruter", "roiter", "rotuer"] {
            assert_eq!(
                found(&index, typed),
                vec!["shop/src/router.ts".to_string()],
                "typed: {typed}"
            );
        }
        // Too far from every name: nothing is found.
        assert!(found(&index, "zzzzz").is_empty());
    }

    #[test]
    fn exact_and_start_matches_stay_before_forgiven_ones() {
        let index = index_of(SHOP);
        assert_eq!(
            found(&index, "cart"),
            vec![
                // Starts with "cart", shortest name first.
                "shop/src/cart.ts".to_string(),
                "shop/src/carts.ts".to_string(),
                // Contains "cart".
                "shop/src/smart_cart.ts".to_string(),
                // Only close to "cart": c, a, r, t in order with an "h" between.
                "shop/src/chart.ts".to_string(),
            ]
        );
        assert_eq!(
            found(&index, "cart.ts").first().map(String::as_str),
            Some("shop/src/cart.ts")
        );
    }

    #[test]
    fn a_forgiven_name_of_a_function_comes_after_a_forgiven_file_name() {
        let index = index_of(&[
            ("app/src/router.ts", "export const routes = 1;\n"),
            (
                "app/src/links.ts",
                "export function rooter() { return 1; }\n",
            ),
        ]);
        let hits = search_project_files(&index, "roiter", 12);
        let listed: Vec<(&str, Option<&str>)> = hits
            .iter()
            .map(|m| (m.file_id.as_str(), m.subtitle.as_deref()))
            .collect();
        assert_eq!(
            listed,
            vec![
                ("app/src/router.ts", None),
                ("app/src/links.ts", Some("rooter is in this file")),
            ]
        );
    }

    #[test]
    fn the_search_runs_once_per_typed_word() {
        let index = Arc::new(index_of(SHOP));
        let mut results = FindResults::default();

        // Many drawings of the window, arrow keys and Enter: one search.
        let first = results.get(&index, "cart").to_vec();
        for _ in 0..20 {
            assert_eq!(results.get(&index, "cart"), first.as_slice());
        }
        assert_eq!(results.searches(), 1);
        assert_eq!(first, search_project_files(&index, "cart", FIND_LIMIT));

        // A new letter is a new word: one more search, then kept again.
        results.get(&index, "carts");
        results.get(&index, "carts");
        assert_eq!(results.searches(), 2);

        // Back to an earlier word: it is searched again, it is not stale.
        assert_eq!(results.get(&index, "cart"), first.as_slice());
        assert_eq!(results.searches(), 3);

        // The map was read again: the same word is searched in the new map.
        let read_again = Arc::new(index_of(&SHOP[..2]));
        let in_new_map = results.get(&read_again, "cart").to_vec();
        assert_eq!(results.searches(), 4);
        assert!(in_new_map
            .iter()
            .all(|m| m.file_id != "shop/src/smart_cart.ts"));
    }

    /// The Find list is filled again on every key press, so one search of a
    /// big project has to stay well below the time of one drawn frame or two.
    #[test]
    fn searching_10_000_files_is_fast() {
        const WORDS: [&str; 20] = [
            "cart", "router", "user", "profile", "order", "invoice", "button", "panel", "store",
            "index", "login", "session", "report", "chart", "table", "form", "search", "theme",
            "config", "helper",
        ];
        let paths: Vec<String> = (0..10_000)
            .map(|n| {
                format!(
                    "app/src/area{}/{}_{}_{}.ts",
                    n % 50,
                    WORDS[n % 20],
                    WORDS[(n / 20) % 20],
                    n
                )
            })
            .collect();
        let sources: Vec<(&str, &str)> = paths
            .iter()
            .map(|path| (path.as_str(), "export const value = 1;\n"))
            .collect();
        let index = index_of(&sources);

        // Words with a mistake are the slowest: no name matches in full, so
        // every name is compared letter by letter.
        let queries = ["crt", "roiter", "invoise_buton", "profile"];
        let mut slowest = std::time::Duration::ZERO;
        for query in queries {
            // The best of three runs, so that one pause of the computer
            // does not fail the test.
            let best = (0..3)
                .map(|_| {
                    let start = std::time::Instant::now();
                    let hits = search_project_files(&index, query, 12);
                    std::hint::black_box(hits);
                    start.elapsed()
                })
                .min()
                .unwrap();
            println!("find {query:?} in 10,000 files: {best:?}");
            slowest = slowest.max(best);
        }
        assert!(!search_project_files(&index, "ruter", 12).is_empty());
        // The limit is for the app as people get it (a release build):
        // `cargo test --release -p und-app-gpui searching_10_000 -- --nocapture`
        // prints the times. A test build is not optimized and runs about
        // ten times slower, so it gets a wide limit that only catches a
        // search that became much slower.
        let limit_ms = if cfg!(debug_assertions) { 1000 } else { 50 };
        assert!(
            slowest.as_millis() < limit_ms,
            "the slowest search took {slowest:?}, the limit is {limit_ms} ms"
        );
    }
}
