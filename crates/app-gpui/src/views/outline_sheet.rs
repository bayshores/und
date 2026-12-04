//! The outline list: every floor of the building and every file on it,
//! as a list. It is the Map's panel while no file is selected. It is the
//! second way to every file: for the keyboard, and for people who do not
//! want to aim at a block.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::rc::{Rc, Weak};

use gpui::prelude::FluentBuilder;
use gpui::{
    div, list, px, rgb, rgba, AnyElement, ClickEvent, FontWeight, InteractiveElement, IntoElement,
    ListAlignment, ListOffset, ListState, ParentElement, StatefulInteractiveElement, Styled,
    Window,
};
use und_core::catchup::Knows;
use und_core::layout_stack::StackScene;

use crate::agent::AgentRow;
use crate::assets::{FONT_MONO_FAMILY, FONT_UI_FAMILY};
use crate::theme::ThemeTokens;
use crate::views::catchup_sheet::{changed_files_text, CATCH_UP_TITLE};
use crate::views::frame::{actions_row, main_pill, quiet_pill};
use crate::views::glass::{glass_card, CARD_RADIUS};

/// One flattened item in the virtualized Outline list.
#[derive(Debug, Clone)]
pub enum OutlineEntry {
    FloorHeader {
        title: &'static str,
        means: &'static str,
    },
    Block {
        row_number: usize,
        id: String,
        plain_label: String,
        file_label: String,
    },
}

/// Cached flattened outline model and GPUI `ListState`, keyed by `Rc<StackScene>`.
pub struct OutlineCache {
    scene: Option<Weak<StackScene>>,
    entries: Rc<Vec<OutlineEntry>>,
    file_labels: Rc<HashMap<String, String>>,
    index_by_id: HashMap<String, usize>,
    list_state: ListState,
}

impl Default for OutlineCache {
    fn default() -> Self {
        Self::new()
    }
}

impl OutlineCache {
    pub fn new() -> Self {
        Self {
            scene: None,
            entries: Rc::new(Vec::new()),
            file_labels: Rc::new(HashMap::new()),
            index_by_id: HashMap::new(),
            list_state: ListState::new(0, ListAlignment::Top, px(160.0)),
        }
    }

    /// Rebuilds the cached flattened outline only when `scene` identity changes.
    pub fn ensure(&mut self, scene: &Rc<StackScene>) {
        let same = self
            .scene
            .as_ref()
            .is_some_and(|w| w.strong_count() > 0 && std::ptr::eq(w.as_ptr(), Rc::as_ptr(scene)));
        if same {
            return;
        }
        let labels_btree = outline_file_labels(scene);
        let mut file_labels = HashMap::with_capacity(labels_btree.len());
        for (id, label) in labels_btree {
            file_labels.insert(id.to_string(), label);
        }

        let mut entries = Vec::new();
        let mut index_by_id = HashMap::with_capacity(scene.block_count());
        let mut row_number = 0usize;
        for floor in scene.floors.iter().filter(|floor| !floor.blocks.is_empty()) {
            entries.push(OutlineEntry::FloorHeader {
                title: floor.title,
                means: floor.means,
            });
            for block in &floor.blocks {
                let entry_idx = entries.len();
                index_by_id.insert(block.id.clone(), entry_idx);
                let file_label = file_labels
                    .get(&block.id)
                    .cloned()
                    .unwrap_or_else(|| block.file_label.clone());
                entries.push(OutlineEntry::Block {
                    row_number,
                    id: block.id.clone(),
                    plain_label: block.plain_label.clone(),
                    file_label,
                });
                row_number += 1;
            }
        }

        self.list_state.reset(entries.len());
        self.scene = Some(Rc::downgrade(scene));
        self.entries = Rc::new(entries);
        self.file_labels = Rc::new(file_labels);
        self.index_by_id = index_by_id;
    }

    /// Returns the index in the flattened virtualized list for block `id` in `O(1)`.
    pub fn child_index(&self, id: &str) -> Option<usize> {
        self.index_by_id.get(id).copied()
    }

    /// Scrolls the virtualized outline list to reveal item `ix`.
    pub fn reveal_item(&self, ix: usize) {
        let top = self.list_state.logical_scroll_top();
        if ix <= top.item_ix || self.list_state.bounds_for_item(ix).is_some() {
            self.list_state.scroll_to_reveal_item(ix);
        } else {
            self.list_state.scroll_to(ListOffset {
                item_ix: ix.saturating_sub(2),
                offset_in_item: px(0.0),
            });
        }
    }

    pub fn list_state(&self) -> ListState {
        self.list_state.clone()
    }

    pub fn entries(&self) -> Rc<Vec<OutlineEntry>> {
        Rc::clone(&self.entries)
    }

    pub fn file_labels(&self) -> &HashMap<String, String> {
        &self.file_labels
    }
}

pub type OutlineUnitAction = Rc<dyn Fn(&mut Window, &mut gpui::App)>;

/// The offer of a catch-up, shown over the list while an agent changed
/// files since the person last caught up.
pub struct OutlineOffer {
    /// How many files on the map changed.
    pub changed_files: usize,
    /// How many questions the catch-up ends with.
    pub questions: usize,
    /// The person said "not now": the offer is one row that opens it.
    pub put_off: bool,
    pub on_start: OutlineUnitAction,
    pub on_put_off: OutlineUnitAction,
}

/// A click on a row, or Enter on it: the id of its block.
pub type OutlinePickAction = Rc<dyn Fn(String, &mut Window, &mut gpui::App)>;

pub struct OutlineSheetProps<'a> {
    pub scene: &'a StackScene,
    /// The block the keyboard is at, while the list is used with keys.
    pub cursor: Option<&'a str>,
    pub cache: &'a OutlineCache,
    /// The last steps of a coding agent that works in the project now,
    /// newest first. Empty when no agent does.
    pub agent: &'a [AgentRow],
    /// The blocks the person pinned as starting points for their agent.
    pub pinned: &'a [String],
    /// The blocks with a mark of the understood map.
    pub known: &'a [(String, Knows)],
    pub offer: Option<OutlineOffer>,
    pub theme: &'a ThemeTokens,
}

/// Which child of the scrolling list shows this block. The name of a
/// floor is a child too.
#[cfg(test)]
pub fn outline_child_index(scene: &StackScene, id: &str) -> Option<usize> {
    let mut child = 0;
    for floor in scene.floors.iter().filter(|floor| !floor.blocks.is_empty()) {
        child += 1;
        if let Some(place) = floor.blocks.iter().position(|block| block.id == id) {
            return Some(child + place);
        }
        child += floor.blocks.len();
    }
    None
}

/// The file name to show for each block, by block id. Two files with
/// the same name (`main.rs` in two folders) get as many folder names in
/// front as it takes to tell them apart: `cli/src/main.rs`.
pub fn outline_file_labels(scene: &StackScene) -> BTreeMap<&str, String> {
    let mut same_name: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for (_, block) in scene.outline() {
        same_name
            .entry(block.file_label.as_str())
            .or_default()
            .push(block.id.as_str());
    }
    let mut labels = BTreeMap::new();
    for (name, ids) in same_name {
        if ids.len() == 1 || ids.iter().any(|id| !id.ends_with(name)) {
            for id in ids {
                labels.insert(id, name.to_string());
            }
            continue;
        }
        let end_of = |id: &str, parts: usize| -> String {
            let names: Vec<&str> = id.split('/').collect();
            names[names.len().saturating_sub(parts)..].join("/")
        };
        let longest = ids
            .iter()
            .map(|id| id.split('/').count())
            .max()
            .unwrap_or(1);
        let parts = (2..=longest)
            .find(|&parts| {
                let mut ends: Vec<String> = ids.iter().map(|id| end_of(id, parts)).collect();
                ends.sort();
                ends.dedup();
                ends.len() == ids.len()
            })
            .unwrap_or(longest);
        for id in ids {
            labels.insert(id, end_of(id, parts));
        }
    }
    labels
}

pub fn render_outline_sheet(
    props: OutlineSheetProps<'_>,
    on_pick: OutlinePickAction,
) -> AnyElement {
    let OutlineSheetProps {
        scene,
        cursor,
        cache,
        agent,
        pinned,
        known,
        offer,
        theme,
    } = props;

    let file_labels = cache.file_labels();
    let entries = cache.entries();
    let pinned_set: Rc<HashSet<String>> = Rc::new(pinned.iter().cloned().collect());
    let known_map: Rc<HashMap<String, Knows>> = Rc::new(known.iter().cloned().collect());
    let cursor_owned = cursor.map(str::to_string);
    let theme_owned = theme.clone();
    let on_pick_row = Rc::clone(&on_pick);

    let virtual_list = list(cache.list_state(), move |ix, _window, _cx| {
        #[cfg(test)]
        crate::perf_counters::record_list_row();
        let Some(entry) = entries.get(ix) else {
            return div().into_any_element();
        };
        let theme = &theme_owned;
        match entry {
            OutlineEntry::FloorHeader { title, means } => div()
                .flex_shrink_0()
                .w_full()
                .h(px(34.0))
                .px(px(22.0))
                .pb(px(7.0))
                .flex()
                .items_end()
                .justify_between()
                .gap(px(12.0))
                .font_family(FONT_UI_FAMILY)
                .text_size(px(12.0))
                .text_color(rgb(theme.text_muted))
                .child(
                    div()
                        .flex_shrink_0()
                        .font_weight(FontWeight::NORMAL)
                        .child(*title),
                )
                // What puts a file on this floor: a fact read from the
                // code, never a guess from the file's name.
                .child(div().min_w_0().truncate().child(*means))
                .into_any_element(),
            OutlineEntry::Block {
                row_number,
                id,
                plain_label,
                file_label,
            } => {
                let at_cursor = cursor_owned.as_deref() == Some(id.as_str());
                let on_pick = Rc::clone(&on_pick_row);
                let pick_id = id.clone();
                let is_pinned = pinned_set.contains(id);
                let known_mark = known_map.get(id).copied();
                let hover_bg = rgba(theme.control_hover_bg);
                div()
                    .id(("outline-row", *row_number))
                    .flex_shrink_0()
                    .w_full()
                    .h(px(32.0))
                    .px(px(22.0))
                    .border_t_1()
                    .border_color(rgba(theme.border_subtle))
                    .cursor_pointer()
                    .bg(if at_cursor {
                        rgba(theme.control_active_bg)
                    } else {
                        rgba(0x0000_0000)
                    })
                    .hover(move |s| s.bg(hover_bg))
                    .on_click(move |_: &ClickEvent, window, cx| {
                        on_pick(pick_id.clone(), window, cx)
                    })
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(12.0))
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .truncate()
                            .font_family(FONT_UI_FAMILY)
                            .text_size(px(13.0))
                            .font_weight(FontWeight::NORMAL)
                            .text_color(rgb(theme.text_primary))
                            .child(plain_label.clone()),
                    )
                    // A pinned block says so here too: the list is the
                    // second way to everything the map shows.
                    .children(is_pinned.then(|| {
                        div()
                            .flex_shrink_0()
                            .font_family(FONT_UI_FAMILY)
                            .text_size(px(11.5))
                            .font_weight(FontWeight::NORMAL)
                            .text_color(rgb(theme.text_secondary))
                            .child("pinned for your agent")
                    }))
                    .children(known_mark.map(|knows| {
                        div()
                            .flex_shrink_0()
                            .font_family(FONT_UI_FAMILY)
                            .text_size(px(11.5))
                            .font_weight(FontWeight::NORMAL)
                            .text_color(rgb(theme.text_secondary))
                            .child(knows.words())
                    }))
                    .child(
                        div()
                            .flex_shrink_0()
                            .max_w(px(230.0))
                            .truncate()
                            .font_family(FONT_MONO_FAMILY)
                            .text_size(px(11.5))
                            .text_color(rgb(theme.text_muted))
                            .child(file_label.clone()),
                    )
                    .into_any_element()
            }
        }
    })
    .size_full()
    .pb(px(14.0));

    // The agent's last steps stand above the floors, outside the list
    // that scrolls, so a step is seen the moment it happens.
    let agent_rows: Vec<AnyElement> = agent
        .iter()
        .enumerate()
        .map(|(number, row)| {
            let block = row.path.as_deref().and_then(|path| scene.block_id_of(path));
            let place = match (&block, row.path.as_deref()) {
                (Some(id), _) => file_labels.get(id.as_str()).cloned(),
                (None, Some(path)) => Some(path.to_string()),
                (None, None) => None,
            };
            let on_pick = Rc::clone(&on_pick);
            div()
                .id(("agent-row", number))
                .flex_shrink_0()
                .h(px(30.0))
                .px(px(22.0))
                .when_some(block, |row, id| {
                    row.cursor_pointer()
                        .hover(|s| s.bg(rgba(theme.control_hover_bg)))
                        .on_click(move |_: &ClickEvent, window, cx| on_pick(id.clone(), window, cx))
                })
                .flex()
                .items_center()
                .justify_between()
                .gap(px(12.0))
                .child(
                    div()
                        .min_w_0()
                        .flex_1()
                        .truncate()
                        .font_family(FONT_UI_FAMILY)
                        .text_size(px(13.0))
                        // The newest step stands out.
                        .font_weight(if number == 0 {
                            FontWeight::BOLD
                        } else {
                            FontWeight::NORMAL
                        })
                        .text_color(rgb(if number == 0 {
                            theme.text_primary
                        } else {
                            theme.text_muted
                        }))
                        .child(row.words.clone()),
                )
                .children(place.map(|place| {
                    div()
                        .flex_shrink_0()
                        .max_w(px(230.0))
                        .truncate()
                        .font_family(FONT_MONO_FAMILY)
                        .text_size(px(11.5))
                        .text_color(rgb(theme.text_muted))
                        .child(place)
                }))
                .into_any_element()
        })
        .collect();
    let agent_part = (!agent_rows.is_empty()).then(|| {
        div()
            .flex_shrink_0()
            .pb(px(8.0))
            .border_b_1()
            .border_color(rgba(theme.border_subtle))
            .flex()
            .flex_col()
            .child(
                div()
                    .h(px(34.0))
                    .px(px(22.0))
                    .pb(px(7.0))
                    .flex()
                    .items_end()
                    .font_family(FONT_UI_FAMILY)
                    .text_size(px(12.0))
                    .font_weight(FontWeight::NORMAL)
                    .text_color(rgb(theme.text_muted))
                    .child("what the agent just did"),
            )
            .children(agent_rows)
    });

    // The offer stands at the very top. Put off, it is one row.
    let offer_part = offer.map(|offer| {
        let OutlineOffer {
            changed_files,
            questions,
            put_off,
            on_start,
            on_put_off,
        } = offer;
        let mut words = changed_files_text(changed_files);
        if !put_off {
            words.push_str(". see what it did in about a minute");
            words.push_str(&match questions {
                0 => String::new(),
                1 => ", then answer 1 question".to_string(),
                count => format!(", then answer {count} questions"),
            });
        }
        let what = div()
            .min_w_0()
            .flex_1()
            .font_family(FONT_UI_FAMILY)
            .text_size(px(13.0))
            .line_height(px(19.0))
            .text_color(rgb(theme.text_secondary))
            .child(words);
        let part = div()
            .flex_shrink_0()
            .px(px(22.0))
            .border_b_1()
            .border_color(rgba(theme.border_subtle));
        if put_off {
            return part
                .py(px(10.0))
                .flex()
                .items_center()
                .justify_between()
                .gap(px(12.0))
                .child(what)
                .child(
                    quiet_pill("catch-up-open-btn", "Catch me up", theme)
                        .on_click(move |_: &ClickEvent, window, cx| on_start(window, cx)),
                );
        }
        part.py(px(14.0)).child(
            glass_card(theme, theme.surface_primary, CARD_RADIUS)
                .w_full()
                .px(px(14.0))
                .py(px(12.0))
                .flex()
                .flex_col()
                .gap(px(6.0))
                .child(
                    div()
                        .font_family(FONT_UI_FAMILY)
                        .text_size(px(15.0))
                        .font_weight(FontWeight::BOLD)
                        .text_color(rgb(theme.text_primary))
                        .child(CATCH_UP_TITLE),
                )
                .child(what)
                .child(
                    actions_row()
                        .pt(px(6.0))
                        .child(
                            main_pill("catch-up-start-btn", "Catch me up", theme)
                                .on_click(move |_: &ClickEvent, window, cx| on_start(window, cx)),
                        )
                        .child(
                            quiet_pill("catch-up-not-now-btn", "Not now", theme)
                                .on_click(move |_: &ClickEvent, window, cx| on_put_off(window, cx)),
                        ),
                ),
        )
    });

    div()
        .id("outline-sheet")
        .size_full()
        .flex()
        .flex_col()
        .children(offer_part)
        .child(
            div()
                .flex_shrink_0()
                .px(px(22.0))
                .py(px(16.0))
                .border_b_1()
                .border_color(rgba(theme.border_subtle))
                .flex()
                .flex_col()
                .gap(px(6.0))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(12.0))
                        .child(
                            div()
                                .font_family(FONT_UI_FAMILY)
                                .text_size(px(15.0))
                                .font_weight(FontWeight::BOLD)
                                .text_color(rgb(theme.text_primary))
                                .child(scene.files_title()),
                        )
                        .child(
                            div()
                                .flex_shrink_0()
                                .font_family(FONT_UI_FAMILY)
                                .text_size(px(12.0))
                                .text_color(rgb(theme.text_muted))
                                // What the keys do here, said where they work.
                                .child(if cursor.is_some() {
                                    "use the arrows to move, Enter to open and Esc to leave"
                                } else {
                                    "press O to use the arrow keys here"
                                }),
                        ),
                )
                // The Story counts every file that was read. This line
                // says why the Map shows fewer.
                .children(scene.left_out_note().map(|note| {
                    div()
                        .font_family(FONT_UI_FAMILY)
                        .text_size(px(12.0))
                        .text_color(rgb(theme.text_muted))
                        .child(note)
                })),
        )
        .children(agent_part)
        .child(
            div()
                .id("outline-scroll")
                .flex_1()
                .min_h_0()
                .w_full()
                .child(virtual_list),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use und_core::layout_stack::stress_scene;

    #[test]
    fn a_row_is_found_below_the_names_of_the_floors_before_it() {
        let scene = stress_scene(240);
        let floors: Vec<_> = scene
            .floors
            .iter()
            .filter(|floor| !floor.blocks.is_empty())
            .collect();
        // The first child is the name of the first floor.
        assert_eq!(
            outline_child_index(&scene, &floors[0].blocks[0].id),
            Some(1)
        );
        // The second floor begins after the first one's rows and its own name.
        assert_eq!(
            outline_child_index(&scene, &floors[1].blocks[2].id),
            Some(1 + floors[0].blocks.len() + 1 + 2)
        );
        assert_eq!(outline_child_index(&scene, "no such block"), None);
    }

    #[test]
    fn files_with_the_same_name_show_the_folders_that_tell_them_apart() {
        let mut scene = stress_scene(240);
        let floor = scene
            .floors
            .iter_mut()
            .find(|floor| floor.blocks.len() >= 3)
            .expect("a floor with three blocks");
        for (block, id) in floor.blocks.iter_mut().zip([
            "crates/cli/src/main.rs",
            "crates/app/src/main.rs",
            "ui/src/api.ts",
        ]) {
            block.id = id.to_string();
            block.file_label = id.rsplit('/').next().unwrap().to_string();
        }
        let labels = outline_file_labels(&scene);
        assert_eq!(labels["crates/cli/src/main.rs"], "cli/src/main.rs");
        assert_eq!(labels["crates/app/src/main.rs"], "app/src/main.rs");
        assert_eq!(labels["ui/src/api.ts"], "api.ts");
    }

    #[test]
    fn outline_cache_matches_child_index_and_reuses_entries_for_same_scene() {
        let scene = Rc::new(stress_scene(240));
        let mut cache = OutlineCache::new();
        cache.ensure(&scene);
        let first_ptr = Rc::as_ptr(&cache.entries());
        for (_, block) in scene.outline() {
            assert_eq!(
                cache.child_index(&block.id),
                outline_child_index(&scene, &block.id)
            );
        }
        assert_eq!(cache.child_index("no such block"), None);
        // Repeated ensure on the same Rc<StackScene> reuses cached entries.
        cache.ensure(&scene);
        assert_eq!(Rc::as_ptr(&cache.entries()), first_ptr);
    }
}
