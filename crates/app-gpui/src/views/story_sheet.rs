//! Right-docked 440px 6-stop guided Story sheet matching the approved
//! Dark Static Noir board (`A3Yph.png`).
//!
//! Displays the active step counter (`Step N of 6`), clickable step pills `1`..`6`,
//! a prominent Step 1 `Jump to Map` skip button, plain-English step explanation,
//! Issue #2 zoom-away `Back to Step N` recovery banner, unified 6-stop chapter
//! navigator, clickable anchored key files, Step 6 3-bullet "Explain it in 30
//! seconds" pitch with clipboard `Copy summary` feedback, and clean `Previous` /
//! `Next` footer controls.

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

/// Callback invoked when the user clicks `Jump to Map`, `Exit story`, or `Explore the Map`.
pub type JumpToMapCallback = Rc<dyn Fn(&mut Window, &mut gpui::App)>;

/// Right-docked 440px 6-stop Story guide panel.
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

        // Clean clickable step pills 1..6 (no leading zeroes).
        let step_pills: Vec<AnyElement> = (0..total)
            .map(|idx| {
                let active = idx == state.current_step;
                let pill_id = SharedString::from(format!("story-step-pill-{}", idx + 1));
                let mut pill = div()
                    .id(pill_id)
                    .flex_1()
                    .h(px(26.0))
                    .rounded(px(8.0))
                    .border_1()
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .justify_center()
                    .font_family(FONT_UI_FAMILY)
                    .text_size(px(12.5))
                    .font_weight(if active {
                        FontWeight::BOLD
                    } else {
                        FontWeight::MEDIUM
                    })
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.story.update(cx, |s, cx| {
                            s.go_to_step(idx);
                            cx.notify();
                        });
                    }))
                    .child(format!("{}", idx + 1));

                if active {
                    pill = pill
                        .bg(rgba(theme.control_active_bg))
                        .border_color(rgba(theme.border_strong))
                        .text_color(rgb(theme.text_primary));
                } else {
                    pill = pill
                        .bg(rgba(theme.control_bg))
                        .border_color(rgba(theme.border_subtle))
                        .text_color(rgb(theme.text_secondary))
                        .hover(|s| {
                            s.bg(rgba(theme.control_hover_bg))
                                .text_color(rgb(theme.text_primary))
                        });
                }
                pill.into_any_element()
            })
            .collect();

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
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .children(step_pills),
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
                    .items_center()
                    .gap(px(10.0))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.story.update(cx, |s, cx| {
                            s.go_to_step(idx);
                            cx.notify();
                        });
                    }));

                if is_active {
                    row = row
                        .bg(rgb(theme.surface_elevated))
                        .border_1()
                        .border_color(rgba(theme.border_strong));
                } else {
                    row = row
                        .border_1()
                        .border_color(rgba(0x0000_0000))
                        .hover(|s| s.bg(rgba(theme.control_hover_bg)));
                }

                row.child(
                    // Crisp left glacier-blue rail on the active stop only.
                    div()
                        .w(px(3.0))
                        .h(px(26.0))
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
                        .child(
                            div()
                                .w_full()
                                .truncate()
                                .font_family(FONT_UI_FAMILY)
                                .text_size(px(11.5))
                                .text_color(rgb(theme.text_muted))
                                .child(stop.short_subtitle.clone()),
                        ),
                )
                .into_any_element()
            })
            .collect();

        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .child(
                div()
                    .font_family(FONT_UI_FAMILY)
                    .text_size(px(12.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(theme.text_primary))
                    .child("Story stops"),
            )
            .child(
                div()
                    .w_full()
                    .rounded(px(14.0))
                    .bg(rgb(theme.surface_primary))
                    .border_1()
                    .border_color(rgba(theme.border_subtle))
                    .p(px(5.0))
                    .flex()
                    .flex_col()
                    .gap(px(1.0))
                    .children(rows),
            )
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
        let on_jump_primary = self.on_jump_to_map.clone();
        let on_jump_exit = self.on_jump_to_map.clone();

        let primary_label = if is_last {
            "Explore the Map"
        } else {
            "Next stop"
        };

        let primary_btn = div()
            .id("story-next-btn")
            .w_full()
            .h(px(40.0))
            .rounded(px(11.0))
            .bg(rgb(theme.primary_cta_bg))
            .border_1()
            .border_color(rgba(theme.border_strong))
            .cursor_pointer()
            .flex()
            .items_center()
            .justify_center()
            .font_family(FONT_UI_FAMILY)
            .text_size(px(13.5))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(rgb(theme.primary_cta_text))
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                if is_last {
                    if let Some(cb) = &on_jump_primary {
                        cb(window, cx);
                    }
                } else {
                    this.story.update(cx, |s, cx| {
                        s.next_step();
                        cx.notify();
                    });
                }
            }))
            .child(primary_label);

        let mut prev_btn = div()
            .id("story-prev-btn")
            .flex_1()
            .h(px(38.0))
            .rounded(px(11.0))
            .bg(rgba(theme.control_bg))
            .border_1()
            .border_color(rgba(theme.border_subtle))
            .flex()
            .items_center()
            .justify_center()
            .font_family(FONT_UI_FAMILY)
            .text_size(px(13.0))
            .font_weight(FontWeight::SEMIBOLD)
            .child("Previous");

        if is_first {
            prev_btn = prev_btn.text_color(rgb(theme.text_muted));
        } else {
            prev_btn = prev_btn
                .cursor_pointer()
                .text_color(rgb(theme.text_primary))
                .hover(|s| s.bg(rgba(theme.control_hover_bg)))
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.story.update(cx, |s, cx| {
                        s.prev_step();
                        cx.notify();
                    });
                }));
        }

        let exit_btn = div()
            .id("story-exit-btn")
            .flex_1()
            .h(px(38.0))
            .rounded(px(11.0))
            .bg(rgba(theme.control_bg))
            .border_1()
            .border_color(rgba(theme.border_subtle))
            .cursor_pointer()
            .flex()
            .items_center()
            .justify_center()
            .font_family(FONT_UI_FAMILY)
            .text_size(px(13.0))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(rgb(theme.text_primary))
            .hover(|s| s.bg(rgba(theme.control_hover_bg)))
            .on_click(cx.listener(move |_, _: &ClickEvent, window, cx| {
                if let Some(cb) = &on_jump_exit {
                    cb(window, cx);
                }
            }))
            .child("Exit story");

        div()
            .flex_shrink_0()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .child(primary_btn)
            .child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(prev_btn)
                    .child(exit_btn),
            )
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
            .child(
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
                    ),
            )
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
            .w(px(440.0))
            .flex_shrink_0()
            .h_full()
            .bg(rgb(theme.surface_sheet))
            .border_l_1()
            .border_color(rgba(theme.border_subtle))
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
