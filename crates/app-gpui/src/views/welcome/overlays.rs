//! Unified animated overlay lifecycle (`AnimatedSlot` + `ShellOverlayController`)
//! for the shell's top-bar overlays (Settings/Themes, Projects, Find/Search) and
//! floating Ask bar, eliminating scattered open/closing/gen booleans, duplicated
//! close timers, and non-atomic cross-overlay transitions.

use crate::anim::{POPOVER_CLOSE_MS, POPOVER_TRANSITION_MS};
use crate::views::glass::{
    glass_card, glass_panel, PILL_HEIGHT_ACTION, PILL_HEIGHT_SWITCH, POPOVER_RADIUS,
};
use crate::views::search_modal::{render_search_modal, SearchModalActions, SearchModalProps};

use super::*;

/// Result of requesting an animated close on an [`AnimatedSlot`].
pub(super) enum CloseTransition {
    /// Already closed or already playing its exit animation.
    AlreadyClosed,
    /// Closed synchronously (e.g. under Motion: Less).
    ClosedImmediately,
    /// Entered the closing animation with this generation token.
    Animate(u64),
}

/// Lifecycle state for one animated overlay/popover with generation-guarded
/// enter/exit transitions. Every instant close bumps `close_gen`, making stale
/// timer races impossible by construction.
#[derive(Debug, Default)]
pub(super) struct AnimatedSlot {
    open: bool,
    closing: bool,
    open_gen: u64,
    close_gen: u64,
}

impl AnimatedSlot {
    pub(super) fn new(initially_open: bool) -> Self {
        Self {
            open: initially_open,
            closing: false,
            open_gen: 0,
            close_gen: 0,
        }
    }

    /// True while the overlay is rendered (either open or playing its close animation).
    pub(super) fn is_visible(&self) -> bool {
        self.open
    }

    /// True only while the overlay is open and NOT playing its close animation.
    pub(super) fn is_active(&self) -> bool {
        self.open && !self.closing
    }

    /// True while the overlay is playing its exit animation.
    pub(super) fn is_closing(&self) -> bool {
        self.closing
    }

    pub(super) fn open_gen(&self) -> u64 {
        self.open_gen
    }

    pub(super) fn close_gen(&self) -> u64 {
        self.close_gen
    }

    /// Opens the slot unconditionally, bumping both open and close generations.
    pub(super) fn open(&mut self) {
        self.open = true;
        self.closing = false;
        self.close_gen = self.close_gen.wrapping_add(1);
        self.open_gen = self.open_gen.wrapping_add(1);
    }

    /// Opens the slot, bumping `open_gen` only if it was not already active.
    pub(super) fn open_if_needed(&mut self) {
        let was_active = self.is_active();
        self.open = true;
        self.closing = false;
        self.close_gen = self.close_gen.wrapping_add(1);
        if !was_active {
            self.open_gen = self.open_gen.wrapping_add(1);
        }
    }

    /// Immediately closes the slot and invalidates any in-flight close timer.
    pub(super) fn close_now(&mut self) {
        self.open = false;
        self.closing = false;
        self.close_gen = self.close_gen.wrapping_add(1);
    }

    /// Begins closing the slot, returning immediately under Motion: Less or
    /// returning a generation token for the exit animation timer.
    pub(super) fn begin_close(&mut self) -> CloseTransition {
        if !self.open || self.closing {
            return CloseTransition::AlreadyClosed;
        }
        if platform::reduce_motion_enabled() {
            self.close_now();
            return CloseTransition::ClosedImmediately;
        }
        self.closing = true;
        self.close_gen = self.close_gen.wrapping_add(1);
        CloseTransition::Animate(self.close_gen)
    }

    /// Completes a timed close if `gen` still matches the active close animation.
    pub(super) fn finish_close(&mut self, gen: u64) -> bool {
        if self.closing && self.close_gen == gen {
            self.open = false;
            self.closing = false;
            true
        } else {
            false
        }
    }
}

/// Coordinates all animated shell overlays (`themes`, `projects`, `search`, `ask`).
#[derive(Debug)]
pub(super) struct ShellOverlayController {
    pub(super) themes: AnimatedSlot,
    pub(super) projects: AnimatedSlot,
    pub(super) search: AnimatedSlot,
    pub(super) ask: AnimatedSlot,
}

impl ShellOverlayController {
    pub(super) fn new(open_themes_on_start: bool) -> Self {
        Self {
            themes: AnimatedSlot::new(open_themes_on_start),
            projects: AnimatedSlot::new(false),
            search: AnimatedSlot::new(false),
            ask: AnimatedSlot::new(false),
        }
    }

    /// True if any top-bar overlay (`themes`, `projects`, or `search`) is visible.
    pub(super) fn any_top_bar_visible(&self) -> bool {
        self.themes.is_visible() || self.projects.is_visible() || self.search.is_visible()
    }

    /// True if any animated shell overlay (`themes`, `projects`, `search`, or `ask`) is visible.
    pub(super) fn any_visible(&self) -> bool {
        self.any_top_bar_visible() || self.ask.is_visible()
    }
}

impl ShellWindow {
    /// Schedules the shared `POPOVER_CLOSE_MS` exit-animation timer for an
    /// animated overlay slot.
    pub(super) fn spawn_slot_close(
        &mut self,
        gen: u64,
        cx: &mut Context<Self>,
        finish: fn(&mut Self, u64) -> bool,
    ) {
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(POPOVER_CLOSE_MS))
                .await;
            let _ = this.update(cx, |view, cx| {
                if finish(view, gen) {
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Immediately closes the floating Ask bar and keeps `ask_bar.open` synced.
    pub(super) fn close_ask_bar_now(&mut self) {
        self.overlays.ask.close_now();
        self.ask_bar.open = false;
        self.ask_bar.clear_error();
    }

    /// Atomically closes all animated shell overlays and Story's inline block
    /// popover (cancelling any in-flight close timers).
    pub(super) fn close_all_overlays_now(&mut self) {
        self.overlays.themes.close_now();
        self.overlays.projects.close_now();
        self.overlays.search.close_now();
        self.reset_search_caret();
        self.close_ask_bar_now();
        self.story_picked_block = None;
    }

    /// True when a shell overlay or full-window modal screen is covering the
    /// active canvas (suppressing Lightbox and image drop/paste capture).
    pub(super) fn has_blocking_overlay(&self) -> bool {
        self.overlays.any_visible()
            || self.agent_screen.is_some()
            || self.make_yours.is_some()
            || self.ways_in.is_some()
    }

    /// Canonical Escape (`CloseOverlay`) priority chain across all shell overlays.
    pub(super) fn handle_close_overlay_action(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.overlays.themes.is_active() {
            self.close_themes(cx);
        } else if self.overlays.projects.is_active() {
            self.close_projects(cx);
        } else if self.overlays.search.is_active() {
            self.close_search(window, cx);
        } else if self.parts.selected_screen_id().is_some() {
            self.parts.selected = None;
            sound::play(Moment::Select);
            cx.notify();
        } else if self.overlays.ask.is_active() {
            self.close_ask_bar(window, cx);
        } else if self.story_picked_block.take().is_some() {
            sound::play(Moment::View);
            cx.notify();
        } else {
            self.go_back_one_level(cx);
        }
    }

    pub fn open_settings(&mut self, section: SettingsSection, cx: &mut Context<Self>) {
        let already_in_section = self.overlays.themes.is_active()
            && self.themes_popover.read(cx).active_section() == section;
        if already_in_section {
            self.close_themes(cx);
            return;
        }
        sound::play(Moment::Press);
        let snapshot = self.agent_snapshot(cx);
        self.themes_popover.update(cx, |panel, cx| {
            panel.forget_cursor();
            panel.sync_agent_snapshot(snapshot);
            panel.set_section(section, cx);
        });
        crate::cli_tool::refresh(cx);
        let project_root = self.project.as_ref().map(|proj| proj.root.clone());
        agent_view::refresh_agents_for_project(project_root, cx);
        self.overlays.projects.close_now();
        self.overlays.search.close_now();
        self.reset_search_caret();
        self.close_ask_bar_now();
        self.story_picked_block = None;
        self.overlays.themes.open();
        cx.notify();
    }

    pub fn toggle_themes(&mut self, cx: &mut Context<Self>) {
        if self.overlays.themes.is_active() {
            self.close_themes(cx);
            return;
        }
        self.open_settings(SettingsSection::Themes, cx);
    }

    pub fn close_themes(&mut self, cx: &mut Context<Self>) {
        match self.overlays.themes.begin_close() {
            CloseTransition::AlreadyClosed => {}
            CloseTransition::ClosedImmediately => cx.notify(),
            CloseTransition::Animate(gen) => {
                cx.notify();
                self.spawn_slot_close(gen, cx, |view, g| view.overlays.themes.finish_close(g));
            }
        }
    }

    pub fn toggle_projects(&mut self, cx: &mut Context<Self>) {
        if self.project.is_none() {
            return;
        }
        if self.overlays.projects.is_active() {
            self.close_projects(cx);
            return;
        }
        sound::play(Moment::Press);
        self.overlays.themes.close_now();
        self.overlays.search.close_now();
        self.reset_search_caret();
        self.close_ask_bar_now();
        self.story_picked_block = None;
        self.overlays.projects.open();
        cx.notify();
    }

    pub fn close_projects(&mut self, cx: &mut Context<Self>) {
        match self.overlays.projects.begin_close() {
            CloseTransition::AlreadyClosed => {}
            CloseTransition::ClosedImmediately => cx.notify(),
            CloseTransition::Animate(gen) => {
                cx.notify();
                self.spawn_slot_close(gen, cx, |view, g| view.overlays.projects.finish_close(g));
            }
        }
    }

    pub(super) fn reset_search_caret(&mut self) {
        self.search_caret_visible = true;
        self.search_caret_gen = self.search_caret_gen.wrapping_add(1);
        self.search_caret_pending = false;
    }

    pub fn toggle_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.project.is_some() && self.overlays.search.is_active() {
            self.close_search(window, cx);
            return;
        }
        self.open_search(window, cx);
    }

    pub fn open_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.project.is_none() {
            return;
        }
        self.overlays.themes.close_now();
        self.overlays.projects.close_now();
        self.close_ask_bar_now();
        self.story_picked_block = None;
        self.overlays.search.open();
        sound::play(Moment::View);
        if let Some(proj) = self.project.as_mut() {
            proj.search_query.clear();
            proj.search_selected_idx = 0;
        }
        self.reset_search_caret();
        window.focus(&self.search_focus);
        cx.notify();
    }

    pub fn close_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.project.is_none() {
            return;
        }
        match self.overlays.search.begin_close() {
            CloseTransition::AlreadyClosed => {}
            CloseTransition::ClosedImmediately => {
                self.reset_search_caret();
                window.focus(&self.root_focus);
                cx.notify();
            }
            CloseTransition::Animate(gen) => {
                self.reset_search_caret();
                window.focus(&self.root_focus);
                cx.notify();
                self.spawn_slot_close(gen, cx, |view, g| view.overlays.search.finish_close(g));
            }
        }
    }

    pub(super) fn handle_search_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = event.keystroke.key.as_str();
        match key {
            "escape" => {
                self.close_search(window, cx);
                return;
            }
            "up" => {
                if let Some(proj) = self.project.as_mut() {
                    proj.search_selected_idx = proj.search_selected_idx.saturating_sub(1);
                    cx.notify();
                }
                return;
            }
            "down" => {
                if let Some(proj) = self.project.as_mut() {
                    let count = proj
                        .search_results
                        .get(&proj.index, &proj.search_query)
                        .len();
                    if count > 0 {
                        proj.search_selected_idx = (proj.search_selected_idx + 1).min(count - 1);
                        cx.notify();
                    }
                }
                return;
            }
            "enter" => {
                let target = self.project.as_mut().and_then(|proj| {
                    let hits = proj.search_results.get(&proj.index, &proj.search_query);
                    hits.get(proj.search_selected_idx)
                        .or_else(|| hits.first())
                        .map(|h| h.file_id.clone())
                });
                if let Some(file_id) = target {
                    self.jump_to_file(file_id, window, cx);
                }
                return;
            }
            "backspace" => {
                if let Some(proj) = self.project.as_mut() {
                    proj.search_query.pop();
                    proj.search_selected_idx = 0;
                    self.reset_search_caret();
                    cx.notify();
                }
                return;
            }
            _ => {}
        }

        if event.keystroke.modifiers.platform || event.keystroke.modifiers.control {
            return;
        }
        if let Some(ref ch) = event.keystroke.key_char {
            if !ch.is_empty() && ch.chars().all(|c| !c.is_control()) {
                if let Some(proj) = self.project.as_mut() {
                    proj.search_query.push_str(ch);
                    proj.search_selected_idx = 0;
                    self.reset_search_caret();
                    cx.notify();
                }
            }
        }
    }

    /// Renders the live Find search modal overlay when visible.
    pub(super) fn render_search_overlay(
        &mut self,
        theme: &ThemeTokens,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if self.project.is_none() || !self.overlays.search.is_visible() {
            return None;
        }
        let reduce_motion = platform::reduce_motion_enabled();
        let caret_visible =
            if reduce_motion || !window.is_window_active() || self.overlays.search.is_closing() {
                true
            } else {
                if !self.search_caret_pending {
                    self.search_caret_pending = true;
                    let gen = self.search_caret_gen;
                    cx.spawn(async move |this, cx| {
                        cx.background_executor()
                            .timer(Duration::from_millis(550))
                            .await;
                        let _ = this.update(cx, |view, cx| {
                            if view.search_caret_gen != gen {
                                return;
                            }
                            view.search_caret_pending = false;
                            if view.project.is_some()
                                && view.overlays.search.is_active()
                                && !platform::reduce_motion_enabled()
                            {
                                view.search_caret_visible = !view.search_caret_visible;
                                cx.notify();
                            }
                        });
                    })
                    .detach();
                }
                self.search_caret_visible
            };

        let proj = self.project.as_mut()?;
        let ProjectState {
            index,
            search_query,
            search_results,
            search_selected_idx,
            ..
        } = proj;
        // Searched once per typed word, not at each drawing.
        let matches = search_results.get(index, search_query);
        let clamped_idx = (*search_selected_idx).min(matches.len().saturating_sub(1));
        let weak_close = cx.weak_entity();
        let weak_select = cx.weak_entity();
        let weak_key = cx.weak_entity();

        Some(render_search_modal(
            SearchModalProps {
                query: search_query,
                matches,
                selected_idx: clamped_idx,
                caret_visible,
                open_gen: self.overlays.search.open_gen(),
                closing: self.overlays.search.is_closing(),
                close_gen: self.overlays.search.close_gen(),
                focus_handle: &self.search_focus,
                theme,
            },
            SearchModalActions {
                on_close: Rc::new(move |window, cx| {
                    let _ = weak_close.update(cx, |this, cx| {
                        this.close_search(window, cx);
                    });
                }),
                on_select_file: Rc::new(move |file_id, window, cx| {
                    let _ = weak_select.update(cx, |this, cx| {
                        this.jump_to_file(file_id.clone(), window, cx);
                    });
                }),
                on_key_down: Rc::new(move |event, window, cx| {
                    let _ = weak_key.update(cx, |this, cx| {
                        this.handle_search_key_down(event, window, cx);
                    });
                }),
            },
        ))
    }

    /// Renders the frosted Projects switcher popover anchored below the toolbar.
    pub(super) fn render_projects_popover(
        &self,
        theme: &ThemeTokens,
        recent_projects: &[RecentProject],
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.overlays.projects.is_visible() {
            return None;
        }
        let closing = self.overlays.projects.is_closing();
        let anim_id = if closing {
            SharedString::from(format!(
                "projects-popover-close-{}",
                self.overlays.projects.close_gen()
            ))
        } else {
            SharedString::from(format!(
                "projects-popover-open-{}",
                self.overlays.projects.open_gen()
            ))
        };
        let current_root = self.project.as_ref().map(|p| p.root.clone());
        let recent_rows: Vec<AnyElement> = recent_projects
            .iter()
            .take(6)
            .enumerate()
            .map(|(idx, item)| {
                let is_current = current_root.as_ref() == Some(&item.path);
                let path_for_click = item.path.clone();
                let short_path = abbreviate_path(&item.path);
                let bg_hex = if is_current {
                    theme.surface_elevated
                } else {
                    theme.surface_primary
                };
                let mut row = glass_card(theme, bg_hex, 10.0)
                    .id(SharedString::from(format!("projects-popover-item-{idx}")))
                    .w_full()
                    .px(px(11.0))
                    .py(px(9.0))
                    .flex()
                    .flex_col()
                    .gap(px(2.0));
                if is_current {
                    row = row.cursor_pointer().on_click(cx.listener(
                        |this, _: &ClickEvent, _, cx| {
                            this.close_projects(cx);
                        },
                    ));
                } else {
                    row = row
                        .cursor_pointer()
                        .hover(|s| s.bg(rgb(theme.surface_elevated)))
                        .active(|s| s.opacity(0.8))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.overlays.projects.close_now();
                            this.start_scan(path_for_click.clone(), cx);
                        }));
                }
                row.child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(8.0))
                        .child(
                            div()
                                .min_w_0()
                                .flex_1()
                                .truncate()
                                .font_family(FONT_UI_FAMILY)
                                .text_size(px(13.0))
                                .font_weight(FontWeight::BOLD)
                                .text_color(rgb(theme.text_primary))
                                .child(item.name.clone()),
                        )
                        .children(if is_current {
                            Some(
                                div()
                                    .flex_shrink_0()
                                    .font_family(FONT_UI_FAMILY)
                                    .text_size(px(11.5))
                                    .font_weight(FontWeight::NORMAL)
                                    .text_color(rgb(theme.accent_outgoing))
                                    .child("you're here")
                                    .into_any_element(),
                            )
                        } else {
                            recent_explain_cue(item.explain_progress).map(|cue| {
                                let color = match item.explain_progress {
                                    ExplainProgress::Paused => theme.accent_warning,
                                    ExplainProgress::Saved | ExplainProgress::None => {
                                        theme.text_secondary
                                    }
                                };
                                div()
                                    .flex_shrink_0()
                                    .font_family(FONT_UI_FAMILY)
                                    .text_size(px(11.5))
                                    .font_weight(FontWeight::NORMAL)
                                    .text_color(rgb(color))
                                    .child(cue)
                                    .into_any_element()
                            })
                        }),
                )
                .child(
                    div()
                        .truncate()
                        .font_family(FONT_MONO_FAMILY)
                        .text_size(px(11.0))
                        .text_color(rgb(theme.text_muted))
                        .child(short_path),
                )
                .into_any_element()
            })
            .collect();

        Some(
            div()
                .id("projects-popover-backdrop")
                .absolute()
                .top(px(52.0))
                .left_0()
                .right_0()
                .bottom_0()
                .when(!closing, |el| {
                    el.on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, _, cx| {
                            this.close_projects(cx);
                        }),
                    )
                    .on_scroll_wheel(|_, _, cx| cx.stop_propagation())
                })
                .child(
                    glass_panel(
                        theme,
                        theme.popover_bg,
                        POPOVER_RADIUS,
                        GlassSurfaceTone::Popover,
                    )
                    .id("projects-popover-card")
                    .debug_selector(|| "projects-popover-card".to_string())
                    .absolute()
                    .top(px(0.0))
                    .right(px(96.0))
                    .w(px(330.0))
                    .p(px(14.0))
                    .flex()
                    .flex_col()
                    .gap(px(10.0))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_scroll_wheel(|_, _, cx| cx.stop_propagation())
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .font_family(FONT_UI_FAMILY)
                                    .text_size(px(14.0))
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(rgb(theme.text_primary))
                                    .child("projects"),
                            )
                            .child(
                                glass_pill(
                                    "projects-welcome-btn",
                                    "Start screen",
                                    GlassPillStyle::Quiet,
                                    PILL_HEIGHT_SWITCH,
                                    theme.popover_bg,
                                    theme,
                                )
                                .on_click(cx.listener(
                                    |this, _: &ClickEvent, _, cx| {
                                        this.overlays.projects.close_now();
                                        this.return_to_welcome(cx);
                                    },
                                )),
                            ),
                    )
                    .child(
                        glass_pill(
                            "projects-open-folder-btn",
                            "Open another folder",
                            GlassPillStyle::Main,
                            PILL_HEIGHT_ACTION,
                            theme.popover_bg,
                            theme,
                        )
                        .w_full()
                        .on_click(cx.listener(
                            |this, _: &ClickEvent, _, cx| {
                                this.overlays.projects.close_now();
                                this.prompt_open_folder(cx);
                            },
                        )),
                    )
                    .child(div().flex().flex_col().gap(px(6.0)).children(recent_rows))
                    .with_animation(
                        anim_id,
                        ease_out_anim(if closing {
                            POPOVER_CLOSE_MS
                        } else {
                            POPOVER_TRANSITION_MS
                        }),
                        move |el, t| {
                            let p = if closing { 1.0 - t } else { t };
                            el.opacity(p).top(px(-8.0 + 8.0 * p))
                        },
                    ),
                )
                .into_any_element(),
        )
    }

    /// Renders the multi-section Settings overlay anchored below the 52px toolbar.
    pub(super) fn render_themes_overlay(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.overlays.themes.is_visible() {
            return None;
        }
        let closing = self.overlays.themes.is_closing();
        let anim_id = if closing {
            SharedString::from(format!(
                "themes-popover-close-{}",
                self.overlays.themes.close_gen()
            ))
        } else {
            SharedString::from(format!(
                "themes-popover-open-{}",
                self.overlays.themes.open_gen()
            ))
        };
        Some(
            div()
                .id("themes-popover-backdrop")
                .absolute()
                .top(px(52.0))
                .left_0()
                .right_0()
                .bottom_0()
                .when(!closing, |el| {
                    el.on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, _, cx| {
                            this.close_themes(cx);
                        }),
                    )
                    .on_scroll_wheel(|_, _, cx| cx.stop_propagation())
                })
                .child(
                    div()
                        .absolute()
                        .top(px(0.0))
                        .right(px(16.0))
                        .child(self.themes_popover.clone())
                        .with_animation(
                            anim_id,
                            ease_out_anim(if closing {
                                POPOVER_CLOSE_MS
                            } else {
                                POPOVER_TRANSITION_MS
                            }),
                            move |el, t| {
                                let p = if closing { 1.0 - t } else { t };
                                el.opacity(p).top(px(-8.0 + 8.0 * p))
                            },
                        ),
                )
                .into_any_element(),
        )
    }
}
