//! 4-part architectural Overview canvas and shared `StoryState` for the
//! 6-stop guided Story tour and zoom-safe Issue #2 stop recovery.
//!
//! Renders real project parts from `und_core::overview` and `und_core::parts`
//! over a micro-dot drafting board with orthogonal corridor links, an anchored
//! plain-English corridor pill, pan/zoom controls, and one-click `Back to Step N`
//! camera recovery whenever the user pans or zooms away from the active stop.

use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;
use std::time::Instant;

use gpui::{
    bounds, canvas, div, fill, point, px, rgb, rgba, size, svg, AnimationExt, AnyElement, Bounds,
    ClickEvent, Context, Entity, FontWeight, InteractiveElement, IntoElement, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, ParentElement, PathBuilder, Pixels, Point,
    Render, Rgba, ScrollDelta, ScrollWheelEvent, SharedString, StatefulInteractiveElement, Styled,
    Subscription, Window,
};
use und_core::model::{EdgeKind, NodeKind};
use und_core::overview::{Overview, OverviewPart};
use und_core::parts::PartKind;
use und_core::plain::{humanize_words, plain_role_for_file};
use und_core::view::{GraphIndex, ROOT_VIEW};

use crate::anim::{ease_out_anim, CameraTween, CAMERA_GLIDE_MS, POPOVER_TRANSITION_MS};
use crate::assets::{
    icon_path_for_file, FONT_MONO_FAMILY, FONT_UI_FAMILY, ICON_CSS, ICON_GNUBASH, ICON_HTML5,
    ICON_PYTHON, ICON_REACT, ICON_RUST, ICON_TYPESCRIPT, ICON_VITE,
};
use crate::theme::{ThemeStore, ThemeTokens};

#[allow(dead_code)]
pub const STORY_STOP_COUNT: usize = 6;
pub const MIN_ZOOM: f32 = 0.5;
pub const MAX_ZOOM: f32 = 1.8;

const WORLD_CARD_W: f32 = 260.0;
const WORLD_CARD_H: f32 = 266.0;
const WORLD_CARD_BOTTOM_H: f32 = 250.0;
const WORLD_GAP_X: f32 = 42.0;
const WORLD_GAP_Y: f32 = 62.0;

const ZOOM_AWAY_EPSILON: f32 = 0.04;
const PAN_AWAY_EPSILON: f32 = 18.0;

/// Callback invoked when the user clicks a part card to open it on the Map.
pub type PartOpenCallback = Rc<dyn Fn(String, String, &mut Window, &mut gpui::App)>;
/// Callback invoked when the user clicks a file inside a part card or Story sheet.
pub type FileOpenCallback = Rc<dyn Fn(String, &mut Window, &mut gpui::App)>;

/// Camera transform for the Overview drafting board.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StoryCamera {
    pub zoom: f32,
    pub pan_x: f32,
    pub pan_y: f32,
}

impl Default for StoryCamera {
    fn default() -> Self {
        Self {
            zoom: 1.0,
            pan_x: 0.0,
            pan_y: 0.0,
        }
    }
}

/// Visual language tint for a part card's official Simple Icon.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PartIconKind {
    Rust,
    React,
    TypeScript,
    Python,
    Html,
    Css,
    Bash,
    Vite,
    Neutral,
}

impl PartIconKind {
    fn tint_hex(self, theme: &ThemeTokens) -> u32 {
        match self {
            Self::Rust => 0xDEA584,
            Self::React | Self::TypeScript => theme.accent_outgoing,
            Self::Python => theme.accent_incoming,
            Self::Html => 0xE07A5F,
            Self::Css => 0x7AA2F7,
            Self::Bash => theme.accent_success,
            Self::Vite => 0xA78BFA,
            Self::Neutral => theme.text_secondary,
        }
    }
}

/// One key file preview row rendered inside an Overview part card.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OverviewPreviewFile {
    pub file_id: String,
    pub plain_role: String,
    pub file_name: String,
    pub icon_path: Option<&'static str>,
    pub is_entry: bool,
}

/// A real project part laid out in deterministic world space on the Overview canvas.
#[derive(Debug, Clone, PartialEq)]
pub struct OverviewPartCard {
    pub id: String,
    pub name: String,
    pub folder: String,
    pub description: String,
    pub files: usize,
    pub code_files: usize,
    pub other_files: usize,
    pub program: bool,
    pub icon_path: Option<&'static str>,
    pub icon_kind: PartIconKind,
    pub preview_files: Vec<OverviewPreviewFile>,
    pub world_cx: f32,
    pub world_cy: f32,
    pub world_w: f32,
    pub world_h: f32,
}

/// Aggregated connection between two displayed Overview part cards.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OverviewLink {
    pub src_part_id: String,
    pub dst_part_id: String,
    pub edge_count: usize,
    pub label: String,
    pub has_request: bool,
}

/// Highlighted corridor drawn with a luminous bus and anchored pill on the active stop.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActiveCorridor {
    pub src_part_id: String,
    pub dst_part_id: String,
    pub label: String,
}

/// A clickable file anchored to a Story stop.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoryKeyFile {
    pub id: String,
    pub plain_role: String,
    pub file_name: String,
    pub part_name: String,
    pub icon_path: Option<&'static str>,
}

/// One stop of the 6-stop guided Story tour.
#[derive(Debug, Clone, PartialEq)]
pub struct StoryStop {
    pub index: usize,
    pub title: String,
    pub short_subtitle: String,
    pub explanation: String,
    pub highlighted_parts: Vec<String>,
    pub highlighted_files: Vec<String>,
    pub active_corridor: Option<ActiveCorridor>,
    pub key_files: Vec<StoryKeyFile>,
    pub anchor_camera: StoryCamera,
}

/// Step 6 ("Explain it in 30 seconds") plain-English summary content.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StorySummary {
    pub bullets: [String; 3],
    pub clipboard_text: String,
}

/// Shared state for the Story tab, driving both `OverviewCanvas` and `StorySheet`.
#[derive(Debug, Clone)]
pub struct StoryState {
    #[allow(dead_code)]
    pub project_name: String,
    #[allow(dead_code)]
    pub elapsed_ms: u128,
    pub parts: Vec<OverviewPartCard>,
    pub links: Vec<OverviewLink>,
    pub stops: Vec<StoryStop>,
    pub summary: StorySummary,
    pub current_step: usize,
    pub camera: StoryCamera,
    pub zoomed_away: bool,
    pub selected_part_id: Option<String>,
    pub copied_feedback: bool,
}

impl StoryState {
    /// Builds the 4-part Overview layout and 6-stop Story narrative from real
    /// `und_core` graph, overview, and tour data.
    pub fn from_project(
        project_name: &str,
        index: &GraphIndex,
        overview: &Overview,
        elapsed_ms: u128,
    ) -> Self {
        let clean_project_name = sanitize_plain_text(project_name);
        let tour = index.tour(None);

        // Map every code file to its owning part id (`layer:<slug>`) and incoming user count.
        let entry_set: BTreeSet<usize> = index.program_entry_files().into_iter().collect();
        let incoming_counts = file_incoming_counts(index);
        let outgoing_counts = file_outgoing_counts(index);

        let mut part_files: BTreeMap<String, Vec<usize>> = BTreeMap::new();
        for (idx, node) in index.nodes().iter().enumerate() {
            if node.kind != NodeKind::File || index.file_of(idx) != Some(idx) {
                continue;
            }
            if let Some(part_id) = part_id_for_node(index, &node.id) {
                part_files.entry(part_id).or_default().push(idx);
            }
        }

        // Gather real inter-part edges from the root view.
        let root_links = collect_root_links(index, elapsed_ms);

        // Pick up to 4 primary parts for the Overview canvas, ensuring the strongest
        // connected pair is included and placed in adjacent hub/target slots.
        let selected_overview_parts = select_overview_parts(&overview.parts, &root_links);
        let ordered_parts = arrange_part_slots(selected_overview_parts, &root_links);
        let part_titles = clean_distinct_part_titles(&ordered_parts);

        let mut part_cards: Vec<OverviewPartCard> = Vec::with_capacity(ordered_parts.len());
        let slot_positions = compute_slot_positions(ordered_parts.len());

        for ((part, clean_name), (cx, cy, w, h)) in ordered_parts
            .iter()
            .zip(part_titles.into_iter())
            .zip(slot_positions.into_iter())
        {
            let file_indices = part_files.get(&part.id).cloned().unwrap_or_default();
            let preview_files = build_preview_files(
                index,
                &file_indices,
                &entry_set,
                &incoming_counts,
                &outgoing_counts,
            );
            let (icon_path, icon_kind) =
                detect_part_icon(index, &part.id, &file_indices, &preview_files);
            let folder = if part.folder.is_empty() {
                "project root".to_string()
            } else {
                part.folder.trim_end_matches('/').to_string()
            };
            let description = sanitize_plain_text(&part.line);

            part_cards.push(OverviewPartCard {
                id: part.id.clone(),
                name: clean_name,
                folder,
                description,
                files: part.files,
                code_files: part.code_files,
                other_files: part.other_files,
                program: part.program,
                icon_path,
                icon_kind,
                preview_files,
                world_cx: cx,
                world_cy: cy,
                world_w: w,
                world_h: h,
            });
        }

        let displayed_ids: BTreeSet<&str> = part_cards.iter().map(|p| p.id.as_str()).collect();
        let links: Vec<OverviewLink> = root_links
            .into_iter()
            .filter(|link| {
                displayed_ids.contains(link.src_part_id.as_str())
                    && displayed_ids.contains(link.dst_part_id.as_str())
            })
            .collect();

        let summary = build_30s_summary(&clean_project_name, overview, &tour.explain, &part_cards);
        let stops = build_six_stops(
            &clean_project_name,
            index,
            overview,
            &tour,
            &part_cards,
            &links,
            &entry_set,
            &incoming_counts,
            elapsed_ms,
        );

        let initial_camera = stops
            .first()
            .map(|stop| stop.anchor_camera)
            .unwrap_or_default();

        Self {
            project_name: clean_project_name,
            elapsed_ms,
            parts: part_cards,
            links,
            stops,
            summary,
            current_step: 0,
            camera: initial_camera,
            zoomed_away: false,
            selected_part_id: None,
            copied_feedback: false,
        }
    }

    /// Returns the currently active Story stop.
    pub fn current_stop(&self) -> &StoryStop {
        &self.stops[self.current_step.min(self.stops.len().saturating_sub(1))]
    }

    /// 1-based step number for display (`Step 1 of 6` .. `Step 6 of 6`).
    pub fn step_number(&self) -> usize {
        self.current_step + 1
    }

    /// Total number of stops in the Story tour (always 6).
    pub fn total_steps(&self) -> usize {
        self.stops.len()
    }

    /// Jumps to a 0-based step index, re-centering the camera cleanly on that stop.
    pub fn go_to_step(&mut self, index: usize) {
        if self.stops.is_empty() {
            return;
        }
        let clamped = index.min(self.stops.len() - 1);
        self.current_step = clamped;
        self.camera = self.stops[clamped].anchor_camera;
        self.zoomed_away = false;
        self.copied_feedback = false;
    }

    /// Advances to the next Story stop. Returns `false` if already on the final stop.
    pub fn next_step(&mut self) -> bool {
        if self.current_step + 1 < self.stops.len() {
            self.go_to_step(self.current_step + 1);
            true
        } else {
            false
        }
    }

    /// Moves back to the previous Story stop. Returns `false` if already on Step 1.
    pub fn prev_step(&mut self) -> bool {
        if self.current_step > 0 {
            self.go_to_step(self.current_step - 1);
            true
        } else {
            false
        }
    }

    /// Adjusts zoom by `delta` while preserving the active Story stop (Issue #2).
    pub fn zoom_by(&mut self, delta: f32) {
        self.set_zoom(self.camera.zoom + delta);
    }

    /// Sets camera zoom clamped to `MIN_ZOOM..=MAX_ZOOM` without clearing the active stop.
    pub fn set_zoom(&mut self, zoom: f32) {
        self.camera.zoom = zoom.clamp(MIN_ZOOM, MAX_ZOOM);
        self.zoomed_away = self.is_camera_away_from_stop();
    }

    /// Pans the Overview canvas in world pixels without clearing the active stop (Issue #2).
    pub fn pan_by(&mut self, dx: f32, dy: f32) {
        self.camera.pan_x = (self.camera.pan_x + dx).clamp(-900.0, 900.0);
        self.camera.pan_y = (self.camera.pan_y + dy).clamp(-700.0, 700.0);
        self.zoomed_away = self.is_camera_away_from_stop();
    }

    /// Fits the whole Overview back to 100% centered view.
    pub fn fit_canvas(&mut self) {
        self.camera = StoryCamera::default();
        self.zoomed_away = self.is_camera_away_from_stop();
    }

    /// Smoothly re-centers the Overview camera onto the active Story stop (Issue #2 recovery).
    pub fn recenter_on_current_stop(&mut self) {
        let anchor = self.current_stop().anchor_camera;
        self.camera = anchor;
        self.zoomed_away = false;
    }

    /// Applies an 85% zoomed-out state while preserving the current stop (used by
    /// `UND_STORY_ZOOMED_AWAY=1` for visual verification).
    pub fn apply_demo_zoom_away(&mut self) {
        self.camera.zoom = 0.85;
        self.camera.pan_x = 0.0;
        self.camera.pan_y = 0.0;
        self.zoomed_away = true;
    }

    /// Marks a part card as focused.
    pub fn select_part(&mut self, part_id: &str) {
        self.selected_part_id = Some(part_id.to_string());
    }

    /// Returns the clean plain-English 30-second pitch formatted for clipboard copy.
    pub fn format_30s_summary(&self) -> String {
        self.summary.clipboard_text.clone()
    }

    /// Sets temporary `Copied` feedback state on Step 6.
    pub fn set_copied_feedback(&mut self, copied: bool) {
        self.copied_feedback = copied;
    }

    /// Returns whether the camera has moved away from the current stop's anchor.
    pub fn is_camera_away_from_stop(&self) -> bool {
        let anchor = self.current_stop().anchor_camera;
        let dz = (self.camera.zoom - anchor.zoom).abs();
        let dpan = (self.camera.pan_x - anchor.pan_x).hypot(self.camera.pan_y - anchor.pan_y);
        dz > ZOOM_AWAY_EPSILON || dpan > PAN_AWAY_EPSILON
    }
}

/// Interactive GPUI 4-part Overview canvas view for the Story tab.
pub struct OverviewCanvas {
    story: Entity<StoryState>,
    on_open_part: Option<PartOpenCallback>,
    on_open_file: Option<FileOpenCallback>,
    viewport_size: Rc<Cell<(f32, f32)>>,
    dragging_from: Option<Point<Pixels>>,
    visual_camera: StoryCamera,
    last_target_camera: StoryCamera,
    camera_tween: Option<CameraTween>,
    _story_sub: Subscription,
}

impl OverviewCanvas {
    pub fn new(
        story: Entity<StoryState>,
        on_open_part: Option<PartOpenCallback>,
        on_open_file: Option<FileOpenCallback>,
        cx: &mut Context<Self>,
    ) -> Self {
        let initial_camera = story.read(cx).camera;
        let story_sub = cx.observe(&story, |_, _, cx| cx.notify());
        Self {
            story,
            on_open_part,
            on_open_file,
            viewport_size: Rc::new(Cell::new((920.0, 786.0))),
            dragging_from: None,
            visual_camera: initial_camera,
            last_target_camera: initial_camera,
            camera_tween: None,
            _story_sub: story_sub,
        }
    }

    fn step_camera(
        &mut self,
        target: StoryCamera,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> StoryCamera {
        if self.dragging_from.is_some() {
            self.visual_camera = target;
            self.last_target_camera = target;
            self.camera_tween = None;
            return target;
        }
        let now = Instant::now();
        if target != self.last_target_camera {
            self.last_target_camera = target;
            self.camera_tween = Some(CameraTween::start(
                (
                    self.visual_camera.zoom,
                    self.visual_camera.pan_x,
                    self.visual_camera.pan_y,
                ),
                (target.zoom, target.pan_x, target.pan_y),
                CAMERA_GLIDE_MS,
                now,
            ));
        }
        if let Some(tween) = self.camera_tween {
            let ((zoom, pan_x, pan_y), active) = tween.sample(now);
            self.visual_camera = StoryCamera { zoom, pan_x, pan_y };
            if active {
                let handle = cx.entity().downgrade();
                window.on_next_frame(move |_, cx| {
                    let _ = handle.update(cx, |_, cx| cx.notify());
                });
            } else {
                self.camera_tween = None;
            }
        }
        self.visual_camera
    }

    fn handle_scroll(&mut self, event: &ScrollWheelEvent, cx: &mut Context<Self>) {
        let dy = match event.delta {
            ScrollDelta::Pixels(delta) => f32::from(delta.y),
            ScrollDelta::Lines(delta) => delta.y * 24.0,
        };
        if dy.abs() < 0.01 {
            return;
        }
        let step = (dy * 0.0025).clamp(-0.18, 0.18);
        self.story.update(cx, |state, cx| {
            state.zoom_by(step);
            cx.notify();
        });
    }

    #[allow(clippy::too_many_arguments)]
    fn render_part_card(
        &self,
        card: &OverviewPartCard,
        rect: ScreenRect,
        is_highlighted: bool,
        is_selected: bool,
        highlighted_files: &BTreeSet<&str>,
        zoom: f32,
        theme: &ThemeTokens,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let part_id = card.id.clone();
        let part_name = card.name.clone();
        let card_el_id = SharedString::from(format!("overview-part-{}", card.id));
        let on_open_part = self.on_open_part.clone();

        let border_color = if is_highlighted || is_selected {
            rgba(with_alpha(theme.accent_outgoing, 0xB8))
        } else {
            rgba(theme.border_subtle)
        };
        let card_bg = if is_highlighted {
            rgb(theme.surface_primary)
        } else {
            rgba(with_alpha(theme.surface_primary, 0xE6))
        };

        let compact = zoom < 0.92;
        let pad_x = if compact { 14.0 } else { 16.0 };
        let pad_y = if compact { 12.0 } else { 14.0 };
        let title_size = if compact { 13.5 } else { 14.5 };
        let meta_size = 11.5;
        let desc_size = 12.0;
        let row_height = if compact { 26.0 } else { 28.0 };

        let count_text = format_code_file_count(card.code_files, card.files);

        let preview_rows: Vec<AnyElement> = card
            .preview_files
            .iter()
            .take(4)
            .enumerate()
            .map(|(idx, file)| {
                let is_file_active = highlighted_files.contains(file.file_id.as_str());
                let file_id = file.file_id.clone();
                let row_id = SharedString::from(format!("overview-file-{}-{idx}", card.id));
                let on_open_file = self.on_open_file.clone();

                let mut row = div()
                    .id(row_id)
                    .w_full()
                    .h(px(row_height))
                    .px(px(9.0))
                    .rounded(px(7.0))
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .gap(px(7.0))
                    .hover(|s| s.bg(rgb(theme.surface_elevated)))
                    .on_click(cx.listener(move |_, _: &ClickEvent, window, cx| {
                        if let Some(cb) = &on_open_file {
                            cb(file_id.clone(), window, cx);
                        }
                    }));

                if is_file_active {
                    row = row
                        .bg(rgb(theme.surface_elevated))
                        .border_1()
                        .border_color(rgba(theme.border_strong));
                }

                row.child(
                    div()
                        .min_w_0()
                        .flex_1()
                        .truncate()
                        .font_family(FONT_UI_FAMILY)
                        .text_size(px(12.5))
                        .font_weight(if is_file_active {
                            FontWeight::SEMIBOLD
                        } else {
                            FontWeight::NORMAL
                        })
                        .text_color(if is_file_active {
                            rgb(theme.text_primary)
                        } else {
                            rgb(theme.text_secondary)
                        })
                        .child(file.plain_role.clone()),
                )
                .into_any_element()
            })
            .collect();

        let mut container = div()
            .id(card_el_id)
            .absolute()
            .left(px(rect.x))
            .top(px(rect.y))
            .w(px(rect.w))
            .h(px(rect.h))
            .rounded(px(16.0))
            .bg(card_bg)
            .border_1()
            .border_color(border_color)
            .px(px(pad_x))
            .py(px(pad_y))
            .overflow_hidden()
            .cursor_pointer()
            .flex()
            .flex_col()
            .gap(px(if compact { 5.0 } else { 7.0 }))
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                this.story.update(cx, |state, cx| {
                    state.select_part(&part_id);
                    cx.notify();
                });
                if let Some(cb) = &on_open_part {
                    cb(part_id.clone(), part_name.clone(), window, cx);
                }
            }));

        // Title header with official Simple Icon.
        container = container.child(
            div()
                .w_full()
                .flex()
                .items_center()
                .gap(px(8.0))
                .children(card.icon_path.map(|icon| {
                    svg()
                        .path(icon)
                        .w(px(15.0))
                        .h(px(15.0))
                        .flex_shrink_0()
                        .text_color(rgb(card.icon_kind.tint_hex(theme)))
                }))
                .child(
                    div()
                        .min_w_0()
                        .flex_1()
                        .truncate()
                        .font_family(FONT_UI_FAMILY)
                        .text_size(px(title_size))
                        .font_weight(FontWeight::BOLD)
                        .text_color(rgb(theme.text_primary))
                        .child(card.name.clone()),
                ),
        );

        // Folder path and explicit code_files count (Issue #13 bug #13).
        container = container.child(
            div()
                .w_full()
                .flex()
                .items_baseline()
                .justify_between()
                .gap(px(8.0))
                .child(
                    div()
                        .min_w_0()
                        .flex_1()
                        .truncate()
                        .font_family(FONT_MONO_FAMILY)
                        .text_size(px(meta_size))
                        .text_color(rgb(theme.text_muted))
                        .child(card.folder.clone()),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .font_family(FONT_UI_FAMILY)
                        .text_size(px(meta_size))
                        .text_color(rgb(theme.text_muted))
                        .child(count_text),
                ),
        );

        // Plain-English 2-line part description so sentences never cut off mid-word.
        if !card.description.is_empty() {
            container = container.child(
                div()
                    .w_full()
                    .line_clamp(2)
                    .line_height(px(16.0))
                    .font_family(FONT_UI_FAMILY)
                    .text_size(px(desc_size))
                    .text_color(rgb(theme.text_secondary))
                    .child(card.description.clone()),
            );
        }

        // Key file preview rows inside the part card.
        container = container.child(
            div()
                .mt(px(2.0))
                .w_full()
                .flex_1()
                .min_h_0()
                .flex()
                .flex_col()
                .gap(px(3.0))
                .children(preview_rows),
        );

        container.into_any_element()
    }
}

impl Render for OverviewCanvas {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.global::<ThemeStore>().active.clone();
        let state = self.story.read(cx).clone();
        let stop = state.current_stop();

        let (vw, vh) = self.viewport_size.get();
        let camera = self.step_camera(state.camera, window, cx);

        let highlighted_parts: BTreeSet<&str> =
            stop.highlighted_parts.iter().map(String::as_str).collect();
        let highlighted_files: BTreeSet<&str> =
            stop.highlighted_files.iter().map(String::as_str).collect();

        let card_rects: Vec<ScreenRect> = state
            .parts
            .iter()
            .map(|card| card_screen_rect(card, vw, vh, camera))
            .collect();

        let corridor_geom = stop
            .active_corridor
            .as_ref()
            .and_then(|corridor| compute_corridor_geometry(&state.parts, &card_rects, corridor));

        // Clone data needed by the GPUI canvas() paint closure.
        let paint_parts = state.parts.clone();
        let paint_links = state.links.clone();
        let paint_active = stop.active_corridor.clone();
        let paint_theme = theme.clone();
        let viewport_cell = Rc::clone(&self.viewport_size);
        let entity_handle = cx.entity().downgrade();

        let vector_layer = canvas(
            move |bounds: Bounds<Pixels>, window, _cx| {
                let new_w = f32::from(bounds.size.width).max(320.0);
                let new_h = f32::from(bounds.size.height).max(240.0);
                let (old_w, old_h) = viewport_cell.get();
                if (new_w - old_w).abs() > 1.0 || (new_h - old_h).abs() > 1.0 {
                    viewport_cell.set((new_w, new_h));
                    let handle = entity_handle.clone();
                    window.on_next_frame(move |_, cx| {
                        let _ = handle.update(cx, |_, cx| cx.notify());
                    });
                }
                bounds
            },
            move |bounds: Bounds<Pixels>, _, window, _| {
                paint_micro_dot_grid(bounds, camera, rgba(paint_theme.canvas_dot), window);

                let rects: Vec<ScreenRect> = paint_parts
                    .iter()
                    .map(|card| {
                        card_screen_rect(
                            card,
                            f32::from(bounds.size.width),
                            f32::from(bounds.size.height),
                            camera,
                        )
                    })
                    .collect();

                // Secondary inter-part links in muted dashed or hairline strokes.
                let muted_line = rgba(with_alpha(paint_theme.text_muted, 0x48));
                for link in &paint_links {
                    let is_active = paint_active.as_ref().is_some_and(|a| {
                        (a.src_part_id == link.src_part_id && a.dst_part_id == link.dst_part_id)
                            || (a.src_part_id == link.dst_part_id
                                && a.dst_part_id == link.src_part_id)
                    });
                    if is_active {
                        continue;
                    }
                    if let (Some(a), Some(b)) = (
                        paint_parts.iter().position(|p| p.id == link.src_part_id),
                        paint_parts.iter().position(|p| p.id == link.dst_part_id),
                    ) {
                        paint_secondary_connector(
                            bounds.origin,
                            rects[a],
                            rects[b],
                            muted_line,
                            window,
                        );
                    }
                }

                // Luminous active corridor bus + dashed stem to the anchored pill.
                if let Some(active) = &paint_active {
                    if let Some(geom) = compute_corridor_geometry(&paint_parts, &rects, active) {
                        paint_active_corridor(bounds.origin, &geom, &paint_theme, window);
                    }
                }
            },
        )
        .absolute()
        .inset_0()
        .size_full();

        // Render part cards aligned mathematically to `card_rects`.
        let cards_layer: Vec<AnyElement> = state
            .parts
            .iter()
            .zip(card_rects.iter())
            .map(|(card, &rect)| {
                let is_hi = highlighted_parts.contains(card.id.as_str());
                let is_sel = state.selected_part_id.as_deref() == Some(card.id.as_str());
                self.render_part_card(
                    card,
                    rect,
                    is_hi,
                    is_sel,
                    &highlighted_files,
                    camera.zoom,
                    &theme,
                    cx,
                )
            })
            .collect();

        // Anchored plain-English corridor pill perched directly on the active link's stem.
        let step_num_for_pill = state.step_number();
        let anchored_pill = corridor_geom.map(|geom| {
            let pill_w = estimate_pill_width(&geom.label);
            let pill_h = 30.0_f32;
            let pill_left =
                (geom.pill_anchor_x - pill_w / 2.0).clamp(16.0, (vw - pill_w - 16.0).max(16.0));
            let pill_top = (geom.pill_anchor_y - pill_h).max(14.0);

            div()
                .id("story-corridor-pill")
                .absolute()
                .left(px(pill_left))
                .top(px(pill_top))
                .w(px(pill_w))
                .h(px(pill_h))
                .px(px(14.0))
                .rounded(px(10.0))
                .bg(rgb(theme.surface_elevated))
                .border_1()
                .border_color(rgba(theme.border_strong))
                .flex()
                .items_center()
                .justify_center()
                .font_family(FONT_UI_FAMILY)
                .text_size(px(12.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(theme.text_primary))
                .child(geom.label)
                .with_animation(
                    SharedString::from(format!("story-corridor-pill-step-{step_num_for_pill}")),
                    ease_out_anim(POPOVER_TRANSITION_MS),
                    |el, t| el.opacity(t).mt(px((1.0 - t) * 4.0)),
                )
        });

        // Issue #2 recovery capsule on bottom-left locked to the exact 16px/34px
        // bottom coordinate system shared with Territory Map and Quiz.
        let back_to_step_capsule = state.zoomed_away.then(|| {
            let step_num = state.step_number();
            div()
                .id("overview-back-to-step-btn")
                .absolute()
                .left(px(16.0))
                .bottom(px(16.0))
                .h(px(34.0))
                .px(px(14.0))
                .rounded_full()
                .bg(rgb(theme.surface_primary))
                .border_1()
                .border_color(rgba(theme.border_strong))
                .cursor_pointer()
                .flex()
                .items_center()
                .justify_center()
                .font_family(FONT_UI_FAMILY)
                .text_size(px(12.5))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(theme.text_primary))
                .hover(|s| s.bg(rgba(theme.control_hover_bg)))
                .active(|s| s.opacity(0.78))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.story.update(cx, |s, cx| {
                        s.recenter_on_current_stop();
                        cx.notify();
                    });
                }))
                .child(format!("Back to Step {step_num}"))
                .with_animation(
                    SharedString::from(format!("overview-back-to-step-anim-{step_num}")),
                    ease_out_anim(POPOVER_TRANSITION_MS),
                    |el, t| el.opacity(t).mb(px((1.0 - t) * -6.0)),
                )
        });

        // Bottom-right zoom capsule locked to exact 16px/34px geometry matching
        // Territory Map and Quiz so switching tabs never shifts the zoom bar.
        let zoom_pct = format!("{}%", (camera.zoom * 100.0).round() as i32);
        let zoom_capsule = div()
            .id("overview-zoom-capsule")
            .absolute()
            .right(px(16.0))
            .bottom(px(16.0))
            .h(px(34.0))
            .px(px(6.0))
            .rounded_full()
            .bg(rgb(theme.surface_primary))
            .border_1()
            .border_color(rgba(theme.border_subtle))
            .flex()
            .items_center()
            .gap(px(2.0))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .id("overview-zoom-out")
                    .w(px(26.0))
                    .h(px(26.0))
                    .rounded_full()
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .justify_center()
                    .font_family(FONT_UI_FAMILY)
                    .text_size(px(13.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(theme.text_secondary))
                    .hover(|s| {
                        s.bg(rgba(theme.control_hover_bg))
                            .text_color(rgb(theme.text_primary))
                    })
                    .active(|s| s.opacity(0.78))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.story.update(cx, |s, cx| {
                            s.zoom_by(-0.15);
                            cx.notify();
                        });
                    }))
                    .child("-"),
            )
            .child(
                div()
                    .w(px(46.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .font_family(FONT_MONO_FAMILY)
                    .text_size(px(12.5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(theme.text_primary))
                    .child(zoom_pct),
            )
            .child(
                div()
                    .id("overview-zoom-in")
                    .w(px(26.0))
                    .h(px(26.0))
                    .rounded_full()
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .justify_center()
                    .font_family(FONT_UI_FAMILY)
                    .text_size(px(13.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(theme.text_secondary))
                    .hover(|s| {
                        s.bg(rgba(theme.control_hover_bg))
                            .text_color(rgb(theme.text_primary))
                    })
                    .active(|s| s.opacity(0.78))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.story.update(cx, |s, cx| {
                            s.zoom_by(0.15);
                            cx.notify();
                        });
                    }))
                    .child("+"),
            )
            .child(
                div()
                    .id("overview-zoom-fit")
                    .h(px(26.0))
                    .px(px(10.0))
                    .rounded_full()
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
                    .active(|s| s.opacity(0.78))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.story.update(cx, |s, cx| {
                            s.fit_canvas();
                            cx.notify();
                        });
                    }))
                    .child("Fit"),
            );

        div()
            .id("story-overview-canvas")
            .relative()
            .flex_1()
            .min_w_0()
            .h_full()
            .overflow_hidden()
            .bg(rgb(theme.canvas_bg))
            .on_scroll_wheel(cx.listener(|this, event: &ScrollWheelEvent, _, cx| {
                this.handle_scroll(event, cx);
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &MouseDownEvent, _, _| {
                    this.dragging_from = Some(event.position);
                }),
            )
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, _, cx| {
                let Some(prev) = this.dragging_from else {
                    return;
                };
                if !event.dragging() {
                    this.dragging_from = None;
                    return;
                }
                let zoom = this.story.read(cx).camera.zoom.max(0.25);
                let dx = (f32::from(event.position.x) - f32::from(prev.x)) / zoom;
                let dy = (f32::from(event.position.y) - f32::from(prev.y)) / zoom;
                this.dragging_from = Some(event.position);
                this.story.update(cx, |s, cx| {
                    s.pan_by(dx, dy);
                    cx.notify();
                });
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _: &MouseUpEvent, _, _| {
                    this.dragging_from = None;
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _: &MouseUpEvent, _, _| {
                    this.dragging_from = None;
                }),
            )
            .child(vector_layer)
            .children(cards_layer)
            .children(anchored_pill)
            .children(back_to_step_capsule)
            .child(zoom_capsule)
    }
}

// ---------------------------------------------------------------------------
// Geometry & Vector Painting
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy)]
struct ScreenRect {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
}

impl ScreenRect {
    fn right(self) -> f32 {
        self.x + self.w
    }

    fn bottom(self) -> f32 {
        self.y + self.h
    }

    fn cx(self) -> f32 {
        self.x + self.w * 0.5
    }

    fn cy(self) -> f32 {
        self.y + self.h * 0.5
    }
}

struct CorridorGeometry {
    label: String,
    rails: Vec<((f32, f32), (f32, f32))>,
    bus: Vec<((f32, f32), (f32, f32))>,
    stem: ((f32, f32), (f32, f32)),
    pill_anchor_x: f32,
    pill_anchor_y: f32,
}

fn card_screen_rect(
    card: &OverviewPartCard,
    viewport_w: f32,
    viewport_h: f32,
    camera: StoryCamera,
) -> ScreenRect {
    let w = (card.world_w * camera.zoom).clamp(214.0, 360.0);
    let h = (card.world_h * camera.zoom).clamp(224.0, 360.0);
    let cx = viewport_w * 0.5 + (card.world_cx + camera.pan_x) * camera.zoom;
    let cy = viewport_h * 0.5 + (card.world_cy + camera.pan_y) * camera.zoom;
    ScreenRect {
        x: cx - w * 0.5,
        y: cy - h * 0.5,
        w,
        h,
    }
}

fn compute_corridor_geometry(
    parts: &[OverviewPartCard],
    rects: &[ScreenRect],
    active: &ActiveCorridor,
) -> Option<CorridorGeometry> {
    let a_idx = parts.iter().position(|p| p.id == active.src_part_id)?;
    let b_idx = parts.iter().position(|p| p.id == active.dst_part_id)?;
    if a_idx == b_idx {
        return None;
    }
    let ra = rects[a_idx];
    let rb = rects[b_idx];

    let same_row = (ra.cy() - rb.cy()).abs() < 60.0;
    if same_row {
        let (left, right) = if ra.cx() <= rb.cx() {
            (ra, rb)
        } else {
            (rb, ra)
        };
        let gap = right.x - left.right();
        if (14.0..=120.0).contains(&gap) {
            // Adjacent cards on the same row: luminous vertical collector rails hugging
            // the facing card edges in the gutter, joined by a horizontal bus and a
            // dashed stem rising cleanly to the anchored corridor pill.
            let left_rail_x = left.right() + 1.5;
            let right_rail_x = right.x - 1.5;
            let rail_top = left.y + 72.0;
            let rail_bottom = (left.bottom() - 28.0).max(rail_top + 40.0);
            let bus_y = (rail_top + rail_bottom) * 0.5;
            let mid_x = (left.right() + right.x) * 0.5;
            let pill_y = (left.y.min(right.y) - 34.0).max(46.0);

            return Some(CorridorGeometry {
                label: active.label.clone(),
                rails: vec![
                    ((left_rail_x, rail_top), (left_rail_x, rail_bottom)),
                    ((right_rail_x, rail_top), (right_rail_x, rail_bottom)),
                ],
                bus: vec![((left_rail_x, bus_y), (right_rail_x, bus_y))],
                stem: ((mid_x, bus_y), (mid_x, pill_y)),
                pill_anchor_x: mid_x,
                pill_anchor_y: pill_y,
            });
        }

        // Non-adjacent cards on the same row: route cleanly above the row.
        let top_bus_y = (left.y.min(right.y) - 32.0).max(52.0);
        let mid_x = (left.cx() + right.cx()) * 0.5;
        let pill_y = (top_bus_y - 26.0).max(44.0);
        return Some(CorridorGeometry {
            label: active.label.clone(),
            rails: Vec::new(),
            bus: vec![
                ((left.cx(), left.y), (left.cx(), top_bus_y)),
                ((left.cx(), top_bus_y), (right.cx(), top_bus_y)),
                ((right.cx(), top_bus_y), (right.cx(), right.y)),
            ],
            stem: ((mid_x, top_bus_y), (mid_x, pill_y)),
            pill_anchor_x: mid_x,
            pill_anchor_y: pill_y,
        });
    }

    // Different rows: route vertically through the open gutter between rows.
    let (top, bottom) = if ra.cy() <= rb.cy() {
        (ra, rb)
    } else {
        (rb, ra)
    };
    let mid_y = (top.bottom() + bottom.y) * 0.5;
    let stem_x = bottom.cx();
    let pill_x = bottom.right() + 92.0;
    let pill_y = mid_y + 14.0;

    Some(CorridorGeometry {
        label: active.label.clone(),
        rails: vec![
            (
                (top.cx() - 28.0, top.bottom()),
                (top.cx() + 28.0, top.bottom()),
            ),
            (
                (bottom.cx() - 28.0, bottom.y),
                (bottom.cx() + 28.0, bottom.y),
            ),
        ],
        bus: vec![
            ((top.cx(), top.bottom()), (top.cx(), mid_y)),
            ((top.cx(), mid_y), (bottom.cx(), mid_y)),
            ((bottom.cx(), mid_y), (bottom.cx(), bottom.y)),
        ],
        stem: ((stem_x, mid_y), (pill_x - 60.0, mid_y)),
        pill_anchor_x: pill_x,
        pill_anchor_y: pill_y,
    })
}

fn paint_micro_dot_grid(
    canvas_bounds: Bounds<Pixels>,
    camera: StoryCamera,
    dot_color: Rgba,
    window: &mut Window,
) {
    let spacing = (24.0 * camera.zoom).clamp(16.0, 40.0);
    let ox = (camera.pan_x * camera.zoom).rem_euclid(spacing);
    let oy = (camera.pan_y * camera.zoom).rem_euclid(spacing);
    let width = f32::from(canvas_bounds.size.width);
    let height = f32::from(canvas_bounds.size.height);

    let mut y = oy;
    while y < height {
        let mut x = ox;
        while x < width {
            window.paint_quad(fill(
                bounds(
                    point(
                        canvas_bounds.origin.x + px(x),
                        canvas_bounds.origin.y + px(y),
                    ),
                    size(px(1.5), px(1.5)),
                ),
                dot_color,
            ));
            x += spacing;
        }
        y += spacing;
    }
}

fn paint_secondary_connector(
    origin: Point<Pixels>,
    a: ScreenRect,
    b: ScreenRect,
    color: Rgba,
    window: &mut Window,
) {
    let same_row = (a.cy() - b.cy()).abs() < 60.0;
    let mut builder = PathBuilder::stroke(px(1.25));
    if same_row {
        let (left, right) = if a.cx() <= b.cx() { (a, b) } else { (b, a) };
        let gap = right.x - left.right();
        if gap > 8.0 && gap <= 120.0 {
            let y = left.y + 88.0;
            builder.move_to(point(origin.x + px(left.right()), origin.y + px(y)));
            builder.line_to(point(origin.x + px(right.x), origin.y + px(y)));
        } else {
            return;
        }
    } else {
        let (top, bottom) = if a.cy() <= b.cy() { (a, b) } else { (b, a) };
        builder = builder.dash_array(&[px(4.0), px(4.0)]);
        let mid_y = (top.bottom() + bottom.y) * 0.5;
        builder.move_to(point(origin.x + px(top.cx()), origin.y + px(top.bottom())));
        builder.line_to(point(origin.x + px(top.cx()), origin.y + px(mid_y)));
        builder.line_to(point(origin.x + px(bottom.cx()), origin.y + px(mid_y)));
        builder.line_to(point(origin.x + px(bottom.cx()), origin.y + px(bottom.y)));
    }
    if let Ok(path) = builder.build() {
        window.paint_path(path, color);
    }
}

fn paint_active_corridor(
    origin: Point<Pixels>,
    geom: &CorridorGeometry,
    theme: &ThemeTokens,
    window: &mut Window,
) {
    let glow_color = rgba(with_alpha(theme.accent_outgoing, 0x38));
    let core_color = rgb(theme.accent_outgoing);
    let stem_color = rgba(with_alpha(theme.accent_outgoing, 0x99));

    // Soft halo behind the active luminous bus.
    let mut halo = PathBuilder::stroke(px(5.0));
    for &((x0, y0), (x1, y1)) in geom.rails.iter().chain(geom.bus.iter()) {
        halo.move_to(point(origin.x + px(x0), origin.y + px(y0)));
        halo.line_to(point(origin.x + px(x1), origin.y + px(y1)));
    }
    if let Ok(path) = halo.build() {
        window.paint_path(path, glow_color);
    }

    // Crisp luminous core stroke.
    let mut core = PathBuilder::stroke(px(2.0));
    for &((x0, y0), (x1, y1)) in geom.rails.iter().chain(geom.bus.iter()) {
        core.move_to(point(origin.x + px(x0), origin.y + px(y0)));
        core.line_to(point(origin.x + px(x1), origin.y + px(y1)));
    }
    if let Ok(path) = core.build() {
        window.paint_path(path, core_color);
    }

    // Dashed anchor stem connecting the corridor pill directly to the bus.
    let ((sx0, sy0), (sx1, sy1)) = geom.stem;
    let mut stem = PathBuilder::stroke(px(1.5)).dash_array(&[px(4.0), px(4.0)]);
    stem.move_to(point(origin.x + px(sx0), origin.y + px(sy0)));
    stem.line_to(point(origin.x + px(sx1), origin.y + px(sy1)));
    if let Ok(path) = stem.build() {
        window.paint_path(path, stem_color);
    }
}

fn estimate_pill_width(label: &str) -> f32 {
    let chars = label.chars().count() as f32;
    (chars * 7.2 + 32.0).clamp(132.0, 290.0)
}

fn with_alpha(rgb_hex: u32, alpha: u8) -> u32 {
    ((rgb_hex & 0x00FF_FFFF) << 8) | u32::from(alpha)
}

// ---------------------------------------------------------------------------
// Story Builder Helpers (Deterministic, Zero-Token, Anti-Slop Sanitized)
// ---------------------------------------------------------------------------

fn part_id_for_node(index: &GraphIndex, node_id: &str) -> Option<String> {
    let home = index.home_view(node_id)?;
    if let Some(rest) = home.strip_prefix("layer:") {
        let slug = rest.split('|').next().unwrap_or(rest);
        return Some(format!("layer:{slug}"));
    }
    if let Some(rest) = home.strip_prefix("group:") {
        let slug = rest.split('|').next().unwrap_or(rest);
        return Some(format!("layer:{slug}"));
    }
    None
}

fn file_incoming_counts(index: &GraphIndex) -> Vec<usize> {
    let mut incoming: Vec<BTreeSet<usize>> = vec![BTreeSet::new(); index.nodes().len()];
    for (edge, &(src, dst)) in index.edges().iter().zip(index.edge_ends()) {
        if edge.kind == EdgeKind::TestedBy {
            continue;
        }
        let (Some(from), Some(to)) = (index.file_of(src), index.file_of(dst)) else {
            continue;
        };
        if from != to {
            incoming[to].insert(from);
        }
    }
    incoming.into_iter().map(|s| s.len()).collect()
}

fn file_outgoing_counts(index: &GraphIndex) -> Vec<usize> {
    let mut outgoing: Vec<BTreeSet<usize>> = vec![BTreeSet::new(); index.nodes().len()];
    for (edge, &(src, dst)) in index.edges().iter().zip(index.edge_ends()) {
        if edge.kind == EdgeKind::TestedBy {
            continue;
        }
        let (Some(from), Some(to)) = (index.file_of(src), index.file_of(dst)) else {
            continue;
        };
        if from != to {
            outgoing[from].insert(to);
        }
    }
    outgoing.into_iter().map(|s| s.len()).collect()
}

fn collect_root_links(index: &GraphIndex, elapsed_ms: u128) -> Vec<OverviewLink> {
    let Some(root) = index.view(ROOT_VIEW) else {
        return Vec::new();
    };
    let mut links: Vec<OverviewLink> = root
        .edges
        .into_iter()
        .filter(|e| e.src != e.dst && e.src.starts_with("layer:") && e.dst.starts_with("layer:"))
        .map(|edge| {
            let total = edge.count + edge.back_count;
            let has_request =
                edge.kinds.contains(&"requests") || edge.back_kinds.contains(&"requests");
            let label = if has_request {
                if elapsed_ms > 0 {
                    format!("reads live map in {:.2}s", elapsed_ms as f64 / 1000.0)
                } else {
                    "sends live requests".to_string()
                }
            } else if total == 1 {
                "shares 1 code link".to_string()
            } else {
                format!("shares {total} code links")
            };
            OverviewLink {
                src_part_id: edge.src,
                dst_part_id: edge.dst,
                edge_count: total,
                label,
                has_request,
            }
        })
        .collect();
    links.sort_by(|a, b| {
        b.has_request
            .cmp(&a.has_request)
            .then_with(|| b.edge_count.cmp(&a.edge_count))
            .then_with(|| a.src_part_id.cmp(&b.src_part_id))
    });
    links
}

fn select_overview_parts<'a>(
    all_parts: &'a [OverviewPart],
    links: &[OverviewLink],
) -> Vec<&'a OverviewPart> {
    let programs: Vec<&OverviewPart> = all_parts.iter().filter(|p| p.program).collect();
    let pool: Vec<&OverviewPart> = if programs.len() >= 2 {
        programs
    } else {
        all_parts.iter().collect()
    };

    if pool.len() <= 4 {
        return pool;
    }

    // Score by participation in strongest inter-part links and code_files volume.
    let mut selected: Vec<&OverviewPart> = Vec::new();
    let mut push_unique = |part: &'a OverviewPart| {
        if selected.len() < 4 && !selected.iter().any(|p| p.id == part.id) {
            selected.push(part);
        }
    };

    // Always include endpoints of the top connection first.
    if let Some(top) = links.first() {
        if let Some(p) = pool.iter().find(|p| p.id == top.src_part_id) {
            push_unique(p);
        }
        if let Some(p) = pool.iter().find(|p| p.id == top.dst_part_id) {
            push_unique(p);
        }
    }

    let mut ranked = pool;
    ranked.sort_by(|a, b| {
        b.code_files
            .cmp(&a.code_files)
            .then_with(|| b.files.cmp(&a.files))
            .then_with(|| a.id.cmp(&b.id))
    });
    for part in ranked {
        push_unique(part);
    }
    selected
}

/// Orders selected parts so the most-connected hub sits in slot 1 (top-center)
/// and its primary partner sits in slot 2 (top-right), matching the visual
/// rhythm of the approved 4-part Overview canvas.
fn arrange_part_slots<'a>(
    mut selected: Vec<&'a OverviewPart>,
    links: &[OverviewLink],
) -> Vec<&'a OverviewPart> {
    if selected.len() < 3 {
        return selected;
    }
    let Some(primary) = links.iter().find(|link| {
        selected.iter().any(|p| p.id == link.src_part_id)
            && selected.iter().any(|p| p.id == link.dst_part_id)
    }) else {
        return selected;
    };

    // Count how many displayed links touch each selected part to pick the central hub.
    let degree = |id: &str| -> usize {
        links
            .iter()
            .filter(|l| {
                (l.src_part_id == id || l.dst_part_id == id)
                    && selected.iter().any(|p| p.id == l.src_part_id)
                    && selected.iter().any(|p| p.id == l.dst_part_id)
            })
            .count()
    };

    let (hub_id, partner_id) = if degree(&primary.dst_part_id) >= degree(&primary.src_part_id) {
        (primary.dst_part_id.as_str(), primary.src_part_id.as_str())
    } else {
        (primary.src_part_id.as_str(), primary.dst_part_id.as_str())
    };

    let hub_pos = selected.iter().position(|p| p.id == hub_id);
    let hub = hub_pos.map(|i| selected.remove(i));
    let partner_pos = selected.iter().position(|p| p.id == partner_id);
    let partner = partner_pos.map(|i| selected.remove(i));

    let mut ordered: Vec<&OverviewPart> = Vec::with_capacity(4);
    if !selected.is_empty() {
        ordered.push(selected.remove(0)); // Slot 0: top-left
    }
    if let Some(h) = hub {
        ordered.push(h); // Slot 1: top-center hub
    }
    if let Some(p) = partner {
        ordered.push(p); // Slot 2: top-right partner
    }
    ordered.extend(selected); // Slot 3: bottom-center
    ordered
}

fn compute_slot_positions(count: usize) -> Vec<(f32, f32, f32, f32)> {
    let dx = WORLD_CARD_W + WORLD_GAP_X;
    let top_y = -(WORLD_CARD_H * 0.5 + WORLD_GAP_Y * 0.5) + 18.0;
    let bottom_y = WORLD_CARD_BOTTOM_H * 0.5 + WORLD_GAP_Y * 0.5 + 18.0;
    match count {
        0 => Vec::new(),
        1 => vec![(0.0, 0.0, WORLD_CARD_W + 48.0, WORLD_CARD_H + 16.0)],
        2 => vec![
            (-dx * 0.55, 0.0, WORLD_CARD_W + 20.0, WORLD_CARD_H),
            (dx * 0.55, 0.0, WORLD_CARD_W + 20.0, WORLD_CARD_H),
        ],
        3 => vec![
            (-dx * 0.55, top_y, WORLD_CARD_W + 12.0, WORLD_CARD_H),
            (dx * 0.55, top_y, WORLD_CARD_W + 12.0, WORLD_CARD_H),
            (0.0, bottom_y, WORLD_CARD_W + 12.0, WORLD_CARD_BOTTOM_H),
        ],
        _ => vec![
            (-dx, top_y, WORLD_CARD_W, WORLD_CARD_H),
            (0.0, top_y, WORLD_CARD_W, WORLD_CARD_H),
            (dx, top_y, WORLD_CARD_W, WORLD_CARD_H),
            (0.0, bottom_y, WORLD_CARD_W, WORLD_CARD_BOTTOM_H),
        ],
    }
}

/// Removes parenthetical disambiguators from part names (since the real folder is
/// rendered directly underneath) and differentiates collisions with plain words.
fn clean_distinct_part_titles(parts: &[&OverviewPart]) -> Vec<String> {
    let base_names: Vec<String> = parts
        .iter()
        .map(|part| {
            let stripped = strip_trailing_parens(&part.name);
            sanitize_plain_text(&stripped)
        })
        .collect();

    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
    for name in &base_names {
        *counts.entry(name.as_str()).or_insert(0) += 1;
    }

    parts
        .iter()
        .zip(base_names.iter())
        .map(|(part, base)| {
            if counts.get(base.as_str()).copied().unwrap_or(0) > 1 {
                let leaf = part
                    .folder
                    .trim_end_matches('/')
                    .rsplit('/')
                    .next()
                    .unwrap_or("");
                let base_words: BTreeSet<String> = base
                    .split_whitespace()
                    .map(|w| w.to_ascii_lowercase())
                    .collect();
                let qualifier_words: Vec<String> = humanize_words(leaf)
                    .split_whitespace()
                    .filter(|w| !base_words.contains(&w.to_ascii_lowercase()))
                    .map(ToOwned::to_owned)
                    .collect();
                let qualifier = qualifier_words.join(" ");
                if !qualifier.is_empty() {
                    return format!("{qualifier} {base}");
                }
            }
            base.clone()
        })
        .collect()
}

fn strip_trailing_parens(text: &str) -> String {
    let trimmed = text.trim();
    if let Some(open) = trimmed.rfind(" (") {
        if trimmed.ends_with(')') && open > 0 {
            return trimmed[..open].trim().to_string();
        }
    }
    trimmed.to_string()
}

/// Removes inline parenthetical path disambiguators like ` (crates/app-gpui)` from
/// generated tour sentences so copy stays free of parenthetical tags.
fn strip_inline_path_parens(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(open) = rest.find(" (") {
        out.push_str(&rest[..open]);
        let after_open = &rest[open + 2..];
        if let Some(close) = after_open.find(')') {
            let inside = &after_open[..close];
            if inside.contains('/') || inside.contains('_') || inside.contains('-') {
                rest = &after_open[close + 1..];
                continue;
            }
            out.push_str(" (");
            out.push_str(inside);
            out.push(')');
            rest = &after_open[close + 1..];
        } else {
            out.push_str(&rest[open..]);
            rest = "";
            break;
        }
    }
    out.push_str(rest);
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn build_preview_files(
    index: &GraphIndex,
    file_indices: &[usize],
    entry_set: &BTreeSet<usize>,
    incoming: &[usize],
    outgoing: &[usize],
) -> Vec<OverviewPreviewFile> {
    let mut ranked: Vec<usize> = file_indices.to_vec();
    ranked.sort_by(|&a, &b| {
        let a_entry = entry_set.contains(&a);
        let b_entry = entry_set.contains(&b);
        b_entry
            .cmp(&a_entry)
            .then_with(|| incoming[b].cmp(&incoming[a]))
            .then_with(|| outgoing[b].cmp(&outgoing[a]))
            .then_with(|| index.nodes()[a].id.cmp(&index.nodes()[b].id))
    });

    let mut seen_roles: BTreeSet<String> = BTreeSet::new();
    let mut out = Vec::new();
    for idx in ranked {
        if out.len() >= 4 {
            break;
        }
        let node = &index.nodes()[idx];
        let mut role = sanitize_plain_text(&plain_role_for_file(node));
        if seen_roles.contains(&role) {
            role = sanitize_plain_text(&node.name);
        }
        seen_roles.insert(role.clone());
        let path = node.path.as_deref().unwrap_or(&node.id);
        out.push(OverviewPreviewFile {
            file_id: node.id.clone(),
            plain_role: role,
            file_name: node.name.clone(),
            icon_path: icon_path_for_file(path),
            is_entry: entry_set.contains(&idx),
        });
    }
    out
}

fn detect_part_icon(
    index: &GraphIndex,
    part_id: &str,
    file_indices: &[usize],
    preview_files: &[OverviewPreviewFile],
) -> (Option<&'static str>, PartIconKind) {
    let slug = part_id.strip_prefix("layer:").unwrap_or(part_id);
    if let Some(part) = index.parts().iter().find(|p| p.id == slug) {
        if let Some(made) = part.made_with {
            let lower = made.to_ascii_lowercase();
            if lower.contains("react") {
                return (Some(ICON_REACT), PartIconKind::React);
            }
            if lower.contains("vite") {
                return (Some(ICON_VITE), PartIconKind::Vite);
            }
            if lower.contains("fastapi") || lower.contains("flask") || lower.contains("django") {
                return (Some(ICON_PYTHON), PartIconKind::Python);
            }
            if lower.contains("gpui") || lower.contains("tauri") || lower.contains("clap") {
                return (Some(ICON_RUST), PartIconKind::Rust);
            }
        }
        if matches!(part.kind, PartKind::Scripts) {
            return (Some(ICON_GNUBASH), PartIconKind::Bash);
        }
    }

    let mut icon_counts: BTreeMap<&'static str, usize> = BTreeMap::new();
    for &idx in file_indices {
        let node = &index.nodes()[idx];
        let path = node.path.as_deref().unwrap_or(&node.id);
        if let Some(icon) = icon_path_for_file(path) {
            *icon_counts.entry(icon).or_insert(0) += 1;
        }
    }
    let dominant = icon_counts
        .into_iter()
        .max_by_key(|&(_, count)| count)
        .map(|(icon, _)| icon)
        .or_else(|| preview_files.iter().find_map(|f| f.icon_path));

    let kind = match dominant {
        Some(ICON_RUST) => PartIconKind::Rust,
        Some(ICON_REACT) => PartIconKind::React,
        Some(ICON_TYPESCRIPT) => PartIconKind::TypeScript,
        Some(ICON_PYTHON) => PartIconKind::Python,
        Some(ICON_HTML5) => PartIconKind::Html,
        Some(ICON_CSS) => PartIconKind::Css,
        Some(ICON_GNUBASH) => PartIconKind::Bash,
        Some(ICON_VITE) => PartIconKind::Vite,
        _ => PartIconKind::Neutral,
    };
    (dominant, kind)
}

#[allow(clippy::too_many_arguments)]
fn build_six_stops(
    project_name: &str,
    index: &GraphIndex,
    overview: &Overview,
    tour: &und_core::tour::Tour,
    parts: &[OverviewPartCard],
    links: &[OverviewLink],
    entry_set: &BTreeSet<usize>,
    incoming: &[usize],
    elapsed_ms: u128,
) -> Vec<StoryStop> {
    let all_part_ids: Vec<String> = parts.iter().map(|p| p.id.clone()).collect();
    let part_names_list: String = parts
        .iter()
        .map(|p| p.name.as_str())
        .collect::<Vec<_>>()
        .join(", ");

    // Helper to look up a generated tour step by its page marker or position.
    let find_page = |page: &str| tour.steps.iter().find(|s| s.page.as_deref() == Some(page));

    // Stop 1: What this project is.
    let step1_text = find_page("about")
        .map(|s| sanitize_plain_text(&s.text))
        .unwrap_or_else(|| sanitize_plain_text(&overview.summary));
    let step1_files = collect_entry_key_files(index, overview, 2);
    let stop1 = StoryStop {
        index: 0,
        title: "What this project is".to_string(),
        short_subtitle: "Plain overview before any map".to_string(),
        explanation: concise_two_sentences(&step1_text),
        highlighted_parts: all_part_ids.clone(),
        highlighted_files: Vec::new(),
        active_corridor: None,
        key_files: step1_files,
        anchor_camera: StoryCamera::default(),
    };

    // Stop 2: Its N parts.
    let parts_heading = if parts.len() == 1 {
        "Its main part".to_string()
    } else {
        format!("Its {} parts", parts.len())
    };
    let step2_text = find_page("parts")
        .map(|s| sanitize_plain_text(&s.text))
        .unwrap_or_else(|| {
            format!(
                "{project_name} is organized into {part_names_list}, keeping {} code files cleanly separated.",
                overview.code_files
            )
        });
    let stop2 = StoryStop {
        index: 1,
        title: parts_heading,
        short_subtitle: if part_names_list.is_empty() {
            "How the project is organized".to_string()
        } else {
            part_names_list.clone()
        },
        explanation: concise_two_sentences(&step2_text),
        highlighted_parts: all_part_ids.clone(),
        highlighted_files: Vec::new(),
        active_corridor: None,
        key_files: collect_part_lead_files(parts, 3),
        anchor_camera: StoryCamera::default(),
    };

    // Stop 3: Where each part starts.
    let step3_text = find_page("starts")
        .map(|s| sanitize_plain_text(&s.text))
        .unwrap_or_else(|| {
            "A starting file is the first place code runs when you launch a part of the project."
                .to_string()
        });
    let start_files = collect_entry_key_files(index, overview, 3);
    let start_file_ids: Vec<String> = parts
        .iter()
        .flat_map(|p| {
            p.preview_files
                .iter()
                .filter(|f| f.is_entry)
                .map(|f| f.file_id.clone())
        })
        .collect();
    let start_part_ids: Vec<String> = parts
        .iter()
        .filter(|p| p.preview_files.iter().any(|f| f.is_entry))
        .map(|p| p.id.clone())
        .collect();
    let stop3_parts = if start_part_ids.is_empty() {
        all_part_ids.clone()
    } else {
        start_part_ids
    };
    let stop3_cam = focus_camera_for_parts(parts, &stop3_parts);
    let stop3 = StoryStop {
        index: 2,
        title: "Where each part starts".to_string(),
        short_subtitle: "First files that run when it starts".to_string(),
        explanation: concise_two_sentences(&step3_text),
        highlighted_parts: stop3_parts,
        highlighted_files: start_file_ids,
        active_corridor: None,
        key_files: start_files,
        anchor_camera: stop3_cam,
    };

    // Stop 4: How the main parts talk to each other (with anchored corridor pill!).
    let primary_link = links.first();
    let (step4_title, step4_sub, step4_text, step4_corridor, step4_parts, step4_files, step4_keys) =
        if let Some(link) = primary_link {
            let src_card = parts.iter().find(|p| p.id == link.src_part_id);
            let dst_card = parts.iter().find(|p| p.id == link.dst_part_id);
            let src_name = src_card.map(|p| p.name.as_str()).unwrap_or("App");
            let dst_name = dst_card.map(|p| p.name.as_str()).unwrap_or("Core");

            let title = format!("How {src_name} talks to {dst_name}");
            let sub = format!("{src_name} {}", link.label);
            let flow_step = tour
                .steps
                .iter()
                .find(|s| s.page.is_none() && s.title.starts_with("From the "));
            let explanation = flow_step
                .map(|s| concise_two_sentences(&sanitize_plain_text(&s.text)))
                .unwrap_or_else(|| {
                    if elapsed_ms > 0 {
                        format!(
                            "When you open {project_name}, {src_name} reads from {dst_name} across {} real code links so every screen stays grounded in source files.",
                            link.edge_count
                        )
                    } else {
                        format!(
                            "{src_name} reads directly from {dst_name} across {} real code links so every interaction traces back to proven files.",
                            link.edge_count
                        )
                    }
                });

            let mut hi_files = Vec::new();
            let mut key_files = Vec::new();
            for card in [src_card, dst_card].into_iter().flatten() {
                for f in card.preview_files.iter().take(2) {
                    hi_files.push(f.file_id.clone());
                    if key_files.len() < 3 {
                        key_files.push(StoryKeyFile {
                            id: f.file_id.clone(),
                            plain_role: f.plain_role.clone(),
                            file_name: f.file_name.clone(),
                            part_name: card.name.clone(),
                            icon_path: f.icon_path,
                        });
                    }
                }
            }

            (
                title,
                sub,
                explanation,
                Some(ActiveCorridor {
                    src_part_id: link.src_part_id.clone(),
                    dst_part_id: link.dst_part_id.clone(),
                    label: link.label.clone(),
                }),
                vec![link.src_part_id.clone(), link.dst_part_id.clone()],
                hi_files,
                key_files,
            )
        } else {
            let first_part = parts.first().map(|p| p.id.clone()).into_iter().collect();
            let title = "What happens when it runs".to_string();
            let sub = "How files work together at runtime".to_string();
            let text = tour
                .steps
                .iter()
                .find(|s| s.page.is_none())
                .map(|s| concise_two_sentences(&sanitize_plain_text(&s.text)))
                .unwrap_or_else(|| {
                    format!(
                        "{project_name} runs from its starting files and calls into shared helpers as you use it."
                    )
                });
            (
                title,
                sub,
                text,
                None,
                first_part,
                Vec::new(),
                collect_entry_key_files(index, overview, 3),
            )
        };

    let stop4_cam = focus_camera_for_parts(parts, &step4_parts);
    let stop4 = StoryStop {
        index: 3,
        title: step4_title,
        short_subtitle: step4_sub,
        explanation: step4_text,
        highlighted_parts: step4_parts,
        highlighted_files: step4_files,
        active_corridor: step4_corridor,
        key_files: step4_keys,
        anchor_camera: stop4_cam,
    };

    // Stop 5: What most code relies on.
    let hub_files = collect_most_relied_files(index, entry_set, incoming, parts, 3);
    let hub_file_ids: Vec<String> = hub_files.iter().map(|f| f.id.clone()).collect();
    let mut hub_part_ids: Vec<String> = hub_files
        .iter()
        .filter_map(|f| part_id_for_node(index, &f.id))
        .collect();
    hub_part_ids.sort();
    hub_part_ids.dedup();
    if hub_part_ids.is_empty() {
        hub_part_ids = all_part_ids.clone();
    }
    let relied_tour_step = tour
        .steps
        .iter()
        .find(|s| s.title.starts_with("What most of the code relies on"));
    let step5_text = relied_tour_step
        .map(|s| concise_two_sentences(&sanitize_plain_text(&s.text)))
        .unwrap_or_else(|| {
            if let Some(first) = hub_files.first() {
                format!(
                    "{} is one of the shared pieces used most widely across {project_name}. Changing a shared hub reaches every screen that depends on it.",
                    first.plain_role
                )
            } else {
                format!(
                    "Shared modules hold data shapes and helpers reused across {project_name}."
                )
            }
        });
    let stop5_cam = focus_camera_for_parts(parts, &hub_part_ids);
    let stop5 = StoryStop {
        index: 4,
        title: "What most code relies on".to_string(),
        short_subtitle: "Shared pieces used across the project".to_string(),
        explanation: step5_text,
        highlighted_parts: hub_part_ids,
        highlighted_files: hub_file_ids,
        active_corridor: None,
        key_files: hub_files,
        anchor_camera: stop5_cam,
    };

    // Stop 6: Explain it in 30 seconds.
    let stop6 = StoryStop {
        index: 5,
        title: "Explain it in 30 seconds".to_string(),
        short_subtitle: "One short summary you can say out loud".to_string(),
        explanation: format!(
            "Here is {project_name} in plain English. Copy this summary anytime you need to explain how the project fits together."
        ),
        highlighted_parts: all_part_ids,
        highlighted_files: Vec::new(),
        active_corridor: None,
        key_files: Vec::new(),
        anchor_camera: StoryCamera::default(),
    };

    vec![stop1, stop2, stop3, stop4, stop5, stop6]
}

/// Computes a subtle, guided focus camera framing a subset of parts during a
/// Story step so stepping `1 -> 2 -> ... -> 6` visibly glides across the canvas
/// while keeping the overall architecture comfortably in view.
fn focus_camera_for_parts(parts: &[OverviewPartCard], target_ids: &[String]) -> StoryCamera {
    if parts.len() <= 1 || target_ids.is_empty() || target_ids.len() >= parts.len() {
        return StoryCamera::default();
    }
    let matched: Vec<&OverviewPartCard> = parts
        .iter()
        .filter(|p| target_ids.iter().any(|id| id == &p.id))
        .collect();
    if matched.is_empty() {
        return StoryCamera::default();
    }
    let count = matched.len() as f32;
    let cx = matched.iter().map(|p| p.world_cx).sum::<f32>() / count;
    let cy = matched.iter().map(|p| p.world_cy).sum::<f32>() / count;
    StoryCamera {
        zoom: 1.07,
        pan_x: (-cx * 0.32).clamp(-140.0, 140.0),
        pan_y: (-cy * 0.28).clamp(-90.0, 90.0),
    }
}

fn build_30s_summary(
    project_name: &str,
    overview: &Overview,
    tour_explain: &str,
    parts: &[OverviewPartCard],
) -> StorySummary {
    let clean_explain = strip_inline_path_parens(&sanitize_plain_text(tour_explain));
    let sentences: Vec<String> = split_clean_sentences(&clean_explain);

    let bullet1 = sentences.first().cloned().unwrap_or_else(|| {
        format!(
            "{project_name} contains {} code files across {} parts.",
            overview.code_files,
            parts.len().max(1)
        )
    });

    let bullet2 = sentences.get(1).cloned().unwrap_or_else(|| {
        let names = parts
            .iter()
            .map(|p| p.name.as_str())
            .collect::<Vec<_>>()
            .join(", ");
        if names.is_empty() {
            sanitize_plain_text(&overview.summary)
        } else {
            format!("Its main parts are {names}.")
        }
    });

    let bullet3 = sentences.get(2).cloned().unwrap_or_else(|| {
        if let Some(first_start) = overview.starts.first() {
            format!(
                "Execution starts in {} inside {}.",
                sanitize_plain_text(&first_start.id),
                sanitize_plain_text(&strip_trailing_parens(&first_start.part))
            )
        } else {
            format!(
                "Every file and connection in {project_name} is mapped directly from local source code."
            )
        }
    });

    let bullets = [bullet1, bullet2, bullet3];
    let clipboard_text = format!(
        "{project_name} in 30 seconds:\n- {}\n- {}\n- {}",
        bullets[0], bullets[1], bullets[2]
    );
    StorySummary {
        bullets,
        clipboard_text,
    }
}

fn collect_entry_key_files(
    index: &GraphIndex,
    overview: &Overview,
    limit: usize,
) -> Vec<StoryKeyFile> {
    overview
        .starts
        .iter()
        .take(limit)
        .map(|start| {
            let plain_role = index
                .node_index(&start.id)
                .map(|idx| sanitize_plain_text(&plain_role_for_file(&index.nodes()[idx])))
                .unwrap_or_else(|| sanitize_plain_text(&start.name));
            StoryKeyFile {
                id: start.id.clone(),
                plain_role,
                file_name: start.name.clone(),
                part_name: sanitize_plain_text(&strip_trailing_parens(&start.part)),
                icon_path: icon_path_for_file(&start.id),
            }
        })
        .collect()
}

fn collect_part_lead_files(parts: &[OverviewPartCard], limit: usize) -> Vec<StoryKeyFile> {
    parts
        .iter()
        .filter_map(|card| {
            let lead = card.preview_files.first()?;
            Some(StoryKeyFile {
                id: lead.file_id.clone(),
                plain_role: lead.plain_role.clone(),
                file_name: lead.file_name.clone(),
                part_name: card.name.clone(),
                icon_path: lead.icon_path,
            })
        })
        .take(limit)
        .collect()
}

fn collect_most_relied_files(
    index: &GraphIndex,
    entry_set: &BTreeSet<usize>,
    incoming: &[usize],
    parts: &[OverviewPartCard],
    limit: usize,
) -> Vec<StoryKeyFile> {
    let part_names: BTreeMap<&str, &str> = parts
        .iter()
        .map(|p| (p.id.as_str(), p.name.as_str()))
        .collect();

    let mut ranked: Vec<usize> = (0..index.nodes().len())
        .filter(|&idx| {
            index.nodes()[idx].kind == NodeKind::File
                && index.file_of(idx) == Some(idx)
                && !entry_set.contains(&idx)
                && incoming[idx] > 0
        })
        .collect();
    ranked.sort_by(|&a, &b| {
        incoming[b]
            .cmp(&incoming[a])
            .then_with(|| index.nodes()[a].id.cmp(&index.nodes()[b].id))
    });

    ranked
        .into_iter()
        .take(limit)
        .map(|idx| {
            let node = &index.nodes()[idx];
            let pid = part_id_for_node(index, &node.id).unwrap_or_default();
            let part_name = part_names
                .get(pid.as_str())
                .copied()
                .unwrap_or("Project")
                .to_string();
            let path = node.path.as_deref().unwrap_or(&node.id);
            StoryKeyFile {
                id: node.id.clone(),
                plain_role: sanitize_plain_text(&plain_role_for_file(node)),
                file_name: node.name.clone(),
                part_name,
                icon_path: icon_path_for_file(path),
            }
        })
        .collect()
}

fn split_clean_sentences(text: &str) -> Vec<String> {
    let chars: Vec<char> = text.chars().collect();
    let mut out = Vec::new();
    let mut current = String::new();
    for (idx, &ch) in chars.iter().enumerate() {
        current.push(ch);
        let next = chars.get(idx + 1).copied();
        let is_sentence_end =
            matches!(ch, '!' | '?') || (ch == '.' && next.is_none_or(char::is_whitespace));
        if is_sentence_end {
            let trimmed = current.trim();
            if trimmed.len() >= 12 {
                out.push(trimmed.to_string());
                current.clear();
            }
        }
    }
    let tail = current.trim();
    if !tail.is_empty() {
        if tail.ends_with(['.', '!', '?']) {
            out.push(tail.to_string());
        } else {
            out.push(format!("{tail}."));
        }
    }
    out
}

fn concise_two_sentences(text: &str) -> String {
    let sentences = split_clean_sentences(text);
    if sentences.is_empty() {
        return text.trim().to_string();
    }
    let joined = sentences.into_iter().take(2).collect::<Vec<_>>().join(" ");
    if joined.chars().count() <= 240 {
        joined
    } else {
        let mut clipped: String = joined.chars().take(236).collect();
        if let Some(space) = clipped.rfind(' ') {
            clipped.truncate(space);
        }
        clipped.push('.');
        clipped
    }
}

/// Removes backticks and any banned UI glyphs (em-dash, middot, dots, squares, arrows).
pub fn sanitize_plain_text(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        match ch {
            '`' => {}
            '\u{2014}' | '\u{2013}' => out.push_str(", "),
            '\u{00B7}' | '\u{25CF}' | '\u{25A1}' | '\u{2190}' | '\u{2192}' | '\u{21B5}' => {
                out.push(' ');
            }
            _ => out.push(ch),
        }
    }
    let collapsed = out.split_whitespace().collect::<Vec<_>>().join(" ");
    collapsed
        .replace(" ,", ",")
        .replace("<-", " ")
        .replace("->", " ")
}

fn format_code_file_count(code_files: usize, total_files: usize) -> String {
    if code_files > 0 {
        if code_files == 1 {
            "1 code file".to_string()
        } else {
            format!("{code_files} code files")
        }
    } else if total_files == 1 {
        "1 file".to_string()
    } else {
        format!("{total_files} files")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use und_core::extract::extract;
    use und_core::lang::{classify, FileClass};
    use und_core::resolve::{build_graph, ProjectFile};

    fn sample_story_state() -> StoryState {
        let sources = [
            (
                "ui/package.json",
                r#"{"name":"web-ui","dependencies":{"react":"19.0.0","vite":"6.0.0"}}"#,
            ),
            (
                "ui/src/main.tsx",
                "import { App } from './App';\nexport function start() { return <App />; }\n",
            ),
            (
                "ui/src/App.tsx",
                "import { loadMap } from './api';\nexport function App() { return loadMap(); }\n",
            ),
            (
                "ui/src/api.ts",
                "export async function loadMap() { return fetch('/api/map'); }\n",
            ),
            (
                "backend/pyproject.toml",
                "[project]\nname = \"scanner\"\ndependencies = [\"fastapi\"]\n",
            ),
            (
                "backend/app/main.py",
                "from fastapi import FastAPI\nfrom .scanner import scan_repo\napp = FastAPI()\n@app.get('/api/map')\ndef get_map():\n    return scan_repo()\n",
            ),
            (
                "backend/app/scanner.py",
                "def scan_repo():\n    return {'files': 6}\n",
            ),
            (
                "README.md",
                "UnderstandAnything maps real code connections so newcomers can explore any folder.\n",
            ),
        ];

        let files: Vec<ProjectFile> = sources
            .iter()
            .map(|(path, src)| {
                let class = classify(path).unwrap_or(FileClass::Document);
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

        let graph = build_graph(std::path::Path::new("/sample"), &files).graph;
        let index = GraphIndex::new(graph);
        let overview = index.overview();
        StoryState::from_project("UnderstandAnything", &index, &overview, 70)
    }

    #[test]
    fn builds_six_stops_with_explicit_code_files_and_clean_copy() {
        let state = sample_story_state();
        assert_eq!(state.total_steps(), STORY_STOP_COUNT);
        assert_eq!(state.step_number(), 1);
        assert!(!state.parts.is_empty());
        assert!(state.parts.iter().any(|p| p.code_files > 0));

        // Ensure zero banned glyphs exist across all titles, subtitles, explanations, and summary.
        let banned = [
            '\u{2014}', '\u{00B7}', '\u{25CF}', '\u{25A1}', '\u{2190}', '\u{2192}', '\u{21B5}',
        ];
        for stop in &state.stops {
            for ch in banned {
                assert!(
                    !stop.title.contains(ch),
                    "banned char in title: {}",
                    stop.title
                );
                assert!(
                    !stop.short_subtitle.contains(ch),
                    "banned char in subtitle: {}",
                    stop.short_subtitle
                );
                assert!(
                    !stop.explanation.contains(ch),
                    "banned char in explanation: {}",
                    stop.explanation
                );
            }
            assert!(!stop.title.contains("01"));
            assert!(!stop.title.contains("->"));
            assert!(!stop.title.contains("<-"));
        }
    }

    #[test]
    fn story_step_navigation_clamps_cleanly() {
        let mut state = sample_story_state();
        assert!(!state.prev_step());
        assert_eq!(state.step_number(), 1);

        assert!(state.next_step());
        assert_eq!(state.step_number(), 2);

        state.go_to_step(5);
        assert_eq!(state.step_number(), 6);
        assert!(!state.next_step());
        assert_eq!(state.step_number(), 6);

        state.go_to_step(99);
        assert_eq!(state.step_number(), 6);

        assert!(state.prev_step());
        assert_eq!(state.step_number(), 5);
    }

    #[test]
    fn issue_2_zoom_and_pan_preserve_active_stop_and_enable_recovery() {
        let mut state = sample_story_state();
        state.go_to_step(3); // Step 4 of 6
        assert_eq!(state.step_number(), 4);
        assert!(!state.zoomed_away);

        // Zooming out sets zoomed_away WITHOUT changing the active Story step.
        state.zoom_by(-0.15);
        assert_eq!(state.step_number(), 4);
        assert!(state.zoomed_away);
        assert!((state.camera.zoom - 0.85).abs() < 0.001);

        // Panning also keeps the user on Step 4.
        state.pan_by(120.0, -45.0);
        assert_eq!(state.step_number(), 4);
        assert!(state.zoomed_away);

        // Clicking "Back to Step 4" restores the stop's anchor camera cleanly.
        state.recenter_on_current_stop();
        assert_eq!(state.step_number(), 4);
        assert!(!state.zoomed_away);
        assert_eq!(state.camera, state.current_stop().anchor_camera);
    }

    #[test]
    fn step_6_thirty_second_summary_formats_three_clean_bullets() {
        let state = sample_story_state();
        assert_eq!(state.summary.bullets.len(), 3);
        for bullet in &state.summary.bullets {
            assert!(!bullet.trim().is_empty());
            assert!(!bullet.contains('`'));
            assert!(!bullet.contains('\u{2014}'));
            assert!(!bullet.contains('\u{00B7}'));
        }
        let formatted = state.format_30s_summary();
        assert!(formatted.starts_with("UnderstandAnything in 30 seconds:\n- "));
        assert_eq!(formatted.matches("\n- ").count(), 3);
    }

    #[test]
    fn strips_parenthetical_tags_and_formats_code_file_counts() {
        assert_eq!(
            strip_trailing_parens("Desktop app (crates/app-gpui)"),
            "Desktop app"
        );
        assert_eq!(strip_trailing_parens("Code Scanner"), "Code Scanner");
        assert_eq!(format_code_file_count(1, 2), "1 code file");
        assert_eq!(format_code_file_count(22, 24), "22 code files");
        assert_eq!(format_code_file_count(0, 3), "3 files");
    }

    #[test]
    fn sentence_splitter_preserves_filenames_and_decimals() {
        let sentences = split_clean_sentences(
            "When it runs, main.rs reads the graph in 0.07s. Then App.tsx renders the screen.",
        );
        assert_eq!(sentences.len(), 2);
        assert_eq!(
            sentences[0],
            "When it runs, main.rs reads the graph in 0.07s."
        );
        assert_eq!(sentences[1], "Then App.tsx renders the screen.");
    }
}
