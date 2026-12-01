//! The Story panel: the six stops of the guided story, with the stop you
//! are at told in full.
//!
//! Shows `Step N of 6`, the `Jump to Map` button that leaves the story, the
//! list of stops (a click goes to that stop), the `Back to Step N` banner
//! after the picture was moved away, the key files of the stop, the three
//! lines of "Explain it in 30 seconds" with `Copy summary` at the last stop,
//! and `Next stop` / `Back` at the bottom.

use std::rc::Rc;
use std::time::Duration;

use gpui::{
    div, px, rgb, rgba, svg, AnimationExt, AnyElement, ClickEvent, ClipboardItem, Context, Entity,
    FontWeight, InteractiveElement, IntoElement, ParentElement, Render, SharedString,
    StatefulInteractiveElement, Styled, Subscription, Window,
};

use crate::anim::{ease_out_anim, SHEET_TRANSITION_MS};
use crate::assets::FONT_UI_FAMILY;
#[allow(unused_imports)]
pub use crate::canvas::overview::{
    FileOpenCallback, StoryCamera, StoryKeyFile, StoryState, StoryStop, StorySummary,
};
use crate::theme::{ThemeStore, ThemeTokens};
use crate::views::frame::{actions_row, idle_pill, main_pill, quiet_pill};

/// Callback invoked when the user clicks `Jump to Map`, `Exit story`, or `Explore the Map`.
pub type JumpToMapCallback = Rc<dyn Fn(&mut Window, &mut gpui::App)>;

/// The Story panel. `frame::workspace` gives it its width and frame.
pub struct StorySheet {
    story: Entity<StoryState>,
    on_jump_to_map: Option<JumpToMapCallback>,
    on_open_file: Option<FileOpenCallback>,
    _story_sub: Subscription,
}

impl StorySheet {
    pub fn new(
        story: Entity<StoryState>,
        on_jump_to_map: Option<JumpToMapCallback>,
        on_open_file: Option<FileOpenCallback>,
        cx: &mut Context<Self>,
    ) -> Self {
        let story_sub = cx.observe(&story, |_, _, cx| cx.notify());
        Self {
            story,
            on_jump_to_map,
            on_open_file,
            _story_sub: story_sub,
        }
    }

    fn copy_summary(&mut self, cx: &mut Context<Self>) {
        let text = self.story.read(cx).format_30s_summary();
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        self.story.update(cx, |state, cx| {
            state.set_copied_feedback(true);
            cx.notify();
        });

        let story_handle = self.story.downgrade();
        cx.spawn(async move |_, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(2000))
                .await;
            let _ = story_handle.update(cx, |state, cx| {
                state.set_copied_feedback(false);
                cx.notify();
            });
        })
        .detach();
    }

    fn render_header(
        &self,
        state: &StoryState,
        theme: &ThemeTokens,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let step_num = state.step_number();
        let total = state.total_steps();
        let is_first_step = state.current_step == 0;
        let on_jump = self.on_jump_to_map.clone();

        // Prominent satin-white skip button on Step 1; calm smoked glass on Steps 2..6.
        let mut jump_btn = div()
            .id("story-jump-to-map-btn")
            .h(px(30.0))
            .px(px(13.0))
            .rounded_full()
            .border_1()
            .cursor_pointer()
            .flex()
            .items_center()
            .justify_center()
            .font_family(FONT_UI_FAMILY)
            .text_size(px(12.5))
            .font_weight(FontWeight::SEMIBOLD)
            .on_click(cx.listener(move |_, _: &ClickEvent, window, cx| {
                if let Some(cb) = &on_jump {
                    cb(window, cx);
                }
            }))
            .child("Jump to Map");

        if is_first_step {
            jump_btn = jump_btn
                .bg(rgb(theme.primary_cta_bg))
                .border_color(rgba(theme.border_strong))
                .text_color(rgb(theme.primary_cta_text));
        } else {
            jump_btn = jump_btn
                .bg(rgba(theme.control_bg))
                .border_color(rgba(theme.border_subtle))
                .text_color(rgb(theme.text_primary))
                .hover(|s| s.bg(rgba(theme.control_hover_bg)));
        }

        div()
            .flex_shrink_0()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(10.0))
                    .child(
                        div()
                            .font_family(FONT_UI_FAMILY)
                            .text_size(px(12.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(theme.accent_outgoing))
                            .child(format!("Step {step_num} of {total}")),
                    )
                    .child(jump_btn),
            )
            .into_any_element()
    }

    fn render_recovery_banner(
        &self,
        step_num: usize,
        theme: &ThemeTokens,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        div()
            .id("story-sheet-recovery-banner")
            .w_full()
            .rounded(px(12.0))
            .bg(rgb(theme.surface_elevated))
            .border_1()
            .border_color(rgba(theme.border_strong))
            .px(px(12.0))
            .py(px(7.0))
            .flex()
            .items_center()
            .justify_between()
            .gap(px(10.0))
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .font_family(FONT_UI_FAMILY)
                    .text_size(px(12.5))
                    .text_color(rgb(theme.text_secondary))
                    .child("Map moved from this stop"),
            )
            .child(
                div()
                    .id("story-sheet-back-to-step-btn")
                    .flex_shrink_0()
                    .h(px(28.0))
                    .px(px(12.0))
                    .rounded(px(8.0))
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
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.story.update(cx, |s, cx| {
                            s.recenter_on_current_stop();
                            cx.notify();
                        });
                    }))
                    .child(format!("Back to Step {step_num}")),
            )
            .into_any_element()
    }

    fn render_step_six_summary(
        &self,
        state: &StoryState,
        theme: &ThemeTokens,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let bullet_rows: Vec<AnyElement> = state
            .summary
            .bullets
            .iter()
            .map(|line| {
                div()
                    .w_full()
                    .flex()
                    .items_start()
                    .gap(px(10.0))
                    .child(
                        div()
                            .mt(px(4.0))
                            .w(px(3.0))
                            .h(px(14.0))
                            .flex_shrink_0()
                            .rounded_full()
                            .bg(rgb(theme.accent_outgoing)),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .font_family(FONT_UI_FAMILY)
                            .text_size(px(13.0))
                            .line_height(px(19.5))
                            .text_color(rgb(theme.text_primary))
                            .child(line.clone()),
                    )
                    .into_any_element()
            })
            .collect();

        let copy_label = if state.copied_feedback {
            "Copied"
        } else {
            "Copy summary"
        };

        div()
            .w_full()
            .rounded(px(14.0))
            .bg(rgb(theme.surface_primary))
            .border_1()
            .border_color(rgba(theme.border_subtle))
            .p(px(14.0))
            .flex()
            .flex_col()
            .gap(px(12.0))
            .children(bullet_rows)
            .child(
                div().pt(px(2.0)).flex().items_center().justify_end().child(
                    div()
                        .id("story-copy-summary-btn")
                        .h(px(34.0))
                        .px(px(14.0))
                        .rounded(px(9.0))
                        .bg(rgb(theme.surface_elevated))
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
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.copy_summary(cx);
                        }))
                        .child(copy_label),
                ),
            )
            .into_any_element()
    }

    fn render_chapter_list(
        &self,
        state: &StoryState,
        theme: &ThemeTokens,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let rows: Vec<AnyElement> = state
            .stops
            .iter()
            .enumerate()
            .map(|(idx, stop)| {
                let is_active = idx == state.current_step;
                let row_id = SharedString::from(format!("story-stop-row-{idx}"));

                let mut row = div()
                    .id(row_id)
                    .w_full()
                    .rounded(px(9.0))
                    .px(px(10.0))
                    .py(px(6.0))
                    .cursor_pointer()
                    .flex()
                    .gap(px(10.0))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.story.update(cx, |s, cx| {
                            s.go_to_step(idx);
                            cx.notify();
                        });
                    }));

                if is_active {
                    row = row.bg(rgba(theme.control_active_bg));
                } else {
                    row = row.hover(|s| s.bg(rgba(theme.control_hover_bg)));
                }

                row.child(
                    // Crisp left glacier-blue rail on the active stop only.
                    div()
                        .w(px(3.0))
                        .min_h(px(26.0))
                        .flex_shrink_0()
                        .rounded_full()
                        .bg(if is_active {
                            rgb(theme.accent_outgoing)
                        } else {
                            rgba(0x0000_0000)
                        }),
                )
                .child(
                    div()
                        .min_w_0()
                        .flex_1()
                        .flex()
                        .flex_col()
                        .gap(px(2.0))
                        .child(
                            div()
                                .w_full()
                                .truncate()
                                .font_family(FONT_UI_FAMILY)
                                .text_size(px(13.0))
                                .font_weight(if is_active {
                                    FontWeight::BOLD
                                } else {
                                    FontWeight::SEMIBOLD
                                })
                                .text_color(if is_active {
                                    rgb(theme.text_primary)
                                } else {
                                    rgb(theme.text_secondary)
                                })
                                .child(stop.title.clone()),
                        )
                        // The stop you are at is told in full. The others
                        // say in a few words what they are about.
                        .child(if is_active {
                            div()
                                .w_full()
                                .pb(px(2.0))
                                .font_family(FONT_UI_FAMILY)
                                .text_size(px(13.0))
                                .line_height(px(19.5))
                                .text_color(rgb(theme.text_secondary))
                                .child(stop.explanation.clone())
                        } else {
                            div()
                                .w_full()
                                .truncate()
                                .font_family(FONT_UI_FAMILY)
                                .text_size(px(11.5))
                                .text_color(rgb(theme.text_muted))
                                .child(stop.short_subtitle.clone())
                        }),
                )
                .into_any_element()
            })
            .collect();

        // No heading and no box: the panel is the frame.
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(2.0))
            .children(rows)
            .into_any_element()
    }

    fn render_key_files(
        &self,
        files: &[StoryKeyFile],
        theme: &ThemeTokens,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if files.is_empty() {
            return None;
        }
        let chips: Vec<AnyElement> = files
            .iter()
            .take(3)
            .enumerate()
            .map(|(idx, file)| {
                let file_id = file.id.clone();
                let on_open_file = self.on_open_file.clone();
                let chip_id = SharedString::from(format!("story-key-file-{idx}"));

                div()
                    .id(chip_id)
                    .h(px(28.0))
                    .max_w(px(124.0))
                    .px(px(9.0))
                    .rounded(px(8.0))
                    .bg(rgb(theme.surface_primary))
                    .border_1()
                    .border_color(rgba(theme.border_subtle))
                    .cursor_pointer()
                    .hover(|s| s.bg(rgb(theme.surface_elevated)))
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .on_click(cx.listener(move |_, _: &ClickEvent, window, cx| {
                        if let Some(cb) = &on_open_file {
                            cb(file_id.clone(), window, cx);
                        }
                    }))
                    .children(file.icon_path.map(|icon| {
                        svg()
                            .path(icon)
                            .w(px(13.0))
                            .h(px(13.0))
                            .flex_shrink_0()
                            .text_color(rgb(theme.accent_outgoing))
                    }))
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .font_family(FONT_UI_FAMILY)
                            .text_size(px(12.5))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(theme.text_primary))
                            .child(file.plain_role.clone()),
                    )
                    .into_any_element()
            })
            .collect();

        Some(
            div()
                .w_full()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(8.0))
                .child(
                    div()
                        .flex_shrink_0()
                        .font_family(FONT_UI_FAMILY)
                        .text_size(px(12.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(theme.text_muted))
                        .child("Key files"),
                )
                .child(
                    div()
                        .min_w_0()
                        .flex_1()
                        .flex()
                        .items_center()
                        .justify_end()
                        .gap(px(6.0))
                        .overflow_hidden()
                        .children(chips),
                )
                .into_any_element(),
        )
    }

    fn render_footer(
        &self,
        state: &StoryState,
        theme: &ThemeTokens,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let is_first = state.current_step == 0;
        let is_last = state.current_step + 1 >= state.total_steps();
        let on_jump = self.on_jump_to_map.clone();

        let next = main_pill(
            "story-next-btn",
            if is_last {
                "Explore the Map"
            } else {
                "Next stop"
            },
            theme,
        )
        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
            if is_last {
                if let Some(cb) = &on_jump {
                    cb(window, cx);
                }
            } else {
                this.story.update(cx, |s, cx| {
                    s.next_step();
                    cx.notify();
                });
            }
        }));

        // Leaving the story is "Jump to Map", at the top of the panel.
        let back = if is_first {
            idle_pill("story-prev-btn", "Back", theme)
        } else {
            quiet_pill("story-prev-btn", "Back", theme).on_click(cx.listener(
                |this, _: &ClickEvent, _, cx| {
                    this.story.update(cx, |s, cx| {
                        s.prev_step();
                        cx.notify();
                    });
                },
            ))
        };

        actions_row()
            .flex_shrink_0()
            .child(next)
            .child(back)
            .into_any_element()
    }
}

impl Render for StorySheet {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.global::<ThemeStore>().active.clone();
        let state = self.story.read(cx).clone();
        let stop = state.current_stop().clone();
        let is_step_six = state.current_step + 1 == state.total_steps();

        let recovery_banner = state
            .zoomed_away
            .then(|| self.render_recovery_banner(state.step_number(), &theme, cx));
        let summary_card = is_step_six.then(|| self.render_step_six_summary(&state, &theme, cx));
        let chapter_list = (!is_step_six).then(|| self.render_chapter_list(&state, &theme, cx));
        let key_files_section = self.render_key_files(&stop.key_files, &theme, cx);

        let step_num = state.step_number();
        let animated_body = div()
            .flex()
            .flex_col()
            .gap(px(10.0))
            // The list tells the stop you are at. Only the last stop has
            // no list, so it gets its title and text here.
            .children(is_step_six.then(|| {
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.0))
                    .child(
                        div()
                            .font_family(FONT_UI_FAMILY)
                            .text_size(px(19.5))
                            .line_height(px(24.0))
                            .font_weight(FontWeight::BOLD)
                            .text_color(rgb(theme.text_primary))
                            .child(stop.title),
                    )
                    .child(
                        div()
                            .font_family(FONT_UI_FAMILY)
                            .text_size(px(13.0))
                            .line_height(px(19.5))
                            .text_color(rgb(theme.text_secondary))
                            .child(stop.explanation),
                    )
            }))
            .children(recovery_banner)
            .children(summary_card)
            .children(chapter_list)
            .children(key_files_section)
            .with_animation(
                SharedString::from(format!("story-step-body-anim-{step_num}")),
                ease_out_anim(SHEET_TRANSITION_MS),
                |el, t| el.opacity(0.25 + 0.75 * t).ml(px((1.0 - t) * 10.0)),
            );

        div()
            .id("story-sheet-panel")
            .size_full()
            .px(px(22.0))
            .py(px(18.0))
            .flex()
            .flex_col()
            .justify_between()
            .gap(px(10.0))
            .child(self.render_header(&state, &theme, cx))
            .child(
                div()
                    .id("story-sheet-scroll-body")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .pr(px(2.0))
                    .pb(px(4.0))
                    .child(animated_body),
            )
            .child(self.render_footer(&state, &theme, cx))
    }
}
