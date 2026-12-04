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
    FileOpenCallback, StoryKeyFile, StoryState, StoryStop, StorySummary,
};
use crate::theme::{ThemeStore, ThemeTokens};
use crate::views::frame::{actions_row, idle_pill, main_pill, quiet_pill};

/// Callback invoked when the user clicks `Jump to Map`, `Exit story`, or `Explore the Map`.
pub type JumpToMapCallback = Rc<dyn Fn(&mut Window, &mut gpui::App)>;

/// The Story panel. `frame::workspace` gives it its width and frame.
pub struct StorySheet {
    story: Entity<StoryState>,
    on_jump_to_map: Option<JumpToMapCallback>,
    /// "quiz me", the main button of the last stop.
    on_take_quiz: Option<JumpToMapCallback>,
    on_open_file: Option<FileOpenCallback>,
    _story_sub: Subscription,
}

impl StorySheet {
    pub fn new(
        story: Entity<StoryState>,
        on_jump_to_map: Option<JumpToMapCallback>,
        on_take_quiz: Option<JumpToMapCallback>,
        on_open_file: Option<FileOpenCallback>,
        cx: &mut Context<Self>,
    ) -> Self {
        let story_sub = cx.observe(&story, |_, _, cx| cx.notify());
        Self {
            story,
            on_jump_to_map,
            on_take_quiz,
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
            .font_weight(FontWeight::BOLD)
            .on_click(cx.listener(move |_, _: &ClickEvent, window, cx| {
                if let Some(cb) = &on_jump {
                    cb(window, cx);
                }
            }))
            .child("Just show me the map");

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

        // No "Step 1 of 6" here: the list under this row marks the step
        // you are on, and its length is the number of steps.
        div()
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_end()
            .child(jump_btn)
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
            "Copy this"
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
                        .font_weight(FontWeight::BOLD)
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
                    // For a test: where this row is drawn.
                    .debug_selector(|| format!("story-stop-row-{idx}"))
                    .w_full()
                    .rounded(px(9.0))
                    .px(px(10.0))
                    .py(px(6.0))
                    .cursor_pointer()
                    .flex()
                    .gap(px(10.0))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.story.update(cx, |s, cx| {
                            if s.step_number() != idx + 1 {
                                crate::sound::play(crate::sound::Moment::WalkStep);
                            }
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
                                .font_weight(FontWeight::BOLD)
                                .text_color(if is_active {
                                    rgb(theme.text_primary)
                                } else {
                                    rgb(theme.text_secondary)
                                })
                                .child(stop.title.clone()),
                        )
                        // Every row says in a few words what its stop is
                        // about, also the stop you are at. So a row never
                        // changes its height, and no row moves when you
                        // go on. The full text of the stop you are at has
                        // its own place under the list.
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

        // No heading and no box: the panel is the frame. No width is set
        // here: the list is stretched to the width of what holds it. With
        // a width of 100% it came out 48 pixels narrower on every stop but
        // the first.
        div()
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
                    // Room for a name with its part behind it
                    // ("App Entry · Web app"); the row wraps.
                    .max_w(px(210.0))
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
                            .font_weight(FontWeight::NORMAL)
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
                        .font_weight(FontWeight::BOLD)
                        .text_color(rgb(theme.text_muted))
                        .child("files to look at"),
                )
                .child(
                    div()
                        .min_w_0()
                        .flex_1()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .justify_end()
                        .gap(px(6.0))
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
        let on_quiz = self.on_take_quiz.clone();

        let buttons =
            story_footer_buttons(is_first, is_last)
                .into_iter()
                .map(|button| match button {
                    StoryFooterButton::BackIdle => idle_pill("story-prev-btn", "Back", theme)
                        .debug_selector(|| "story-prev-btn".to_string())
                        .into_any_element(),
                    StoryFooterButton::Back => quiet_pill("story-prev-btn", "Back", theme)
                        .debug_selector(|| "story-prev-btn".to_string())
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.story.update(cx, |s, cx| {
                                s.prev_step();
                                cx.notify();
                            });
                        }))
                        .into_any_element(),
                    StoryFooterButton::Next | StoryFooterButton::QuizMe => {
                        let on_quiz = on_quiz.clone();
                        let label = if matches!(button, StoryFooterButton::QuizMe) {
                            "Quiz me"
                        } else {
                            "Next"
                        };
                        main_pill("story-next-btn", label, theme)
                            .debug_selector(|| "story-next-btn".to_string())
                            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                if is_last {
                                    if let Some(cb) = &on_quiz {
                                        cb(window, cx);
                                    }
                                } else {
                                    this.story.update(cx, |s, cx| {
                                        s.next_step();
                                        cx.notify();
                                    });
                                }
                            }))
                            .into_any_element()
                    }
                    StoryFooterButton::GoToMap => {
                        let on_jump = on_jump.clone();
                        quiet_pill("story-explore-map-btn", "Go to the map", theme)
                            .debug_selector(|| "story-explore-map-btn".to_string())
                            .on_click(move |_: &ClickEvent, window, cx| {
                                if let Some(cb) = &on_jump {
                                    cb(window, cx);
                                }
                            })
                            .into_any_element()
                    }
                });

        actions_row()
            .flex_shrink_0()
            .children(buttons)
            .into_any_element()
    }
}

impl Render for StorySheet {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.global::<ThemeStore>().active.clone();
        let state = self.story.read(cx).clone();
        let stop = state.current_stop().clone();
        let is_step_six = state.current_step + 1 == state.total_steps();

        let summary_card = is_step_six.then(|| self.render_step_six_summary(&state, &theme, cx));
        let chapter_list = self.render_chapter_list(&state, &theme, cx);
        let key_files_section = self.render_key_files(&stop.key_files, &theme, cx);

        // The one part of the panel that changes with a step: the full
        // text of the stop you are at, with what belongs to it. It fades
        // in where it stands. The list over it stays as it is.
        let step_num = state.step_number();
        let stop_in_full = div()
            .debug_selector(|| "story-stop-in-full".to_string())
            .w_full()
            .pt(px(14.0))
            .border_t_1()
            .border_color(rgba(theme.border_subtle))
            .flex()
            .flex_col()
            .gap(px(12.0))
            .child(
                div()
                    .font_family(FONT_UI_FAMILY)
                    .text_size(px(13.0))
                    .line_height(px(19.5))
                    .text_color(rgb(theme.text_primary))
                    .child(stop.explanation),
            )
            .children(summary_card)
            .children(key_files_section)
            .with_animation(
                SharedString::from(format!("story-stop-in-full-{step_num}")),
                ease_out_anim(SHEET_TRANSITION_MS),
                |el, t| el.opacity(0.25 + 0.75 * t),
            );
        // As wide as the panel, whatever the text of a stop: without this
        // the list is only as wide as its longest line, and that changes
        // with the stop.
        let body = div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(14.0))
            .child(chapter_list)
            .child(stop_in_full);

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
                    .child(body),
            )
            .child(self.render_footer(&state, &theme, cx))
    }
}

/// Buttons shown in the Story footer, in left-to-right slot order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum StoryFooterButton {
    BackIdle,
    Back,
    Next,
    QuizMe,
    GoToMap,
}

/// Returns the Story footer buttons in steady left-to-right order:
/// "Back" always holds slot 0 to the left of the forward action ("Next" / "Quiz me")
/// in slot 1, and "Go to the map" appends in slot 2 on the last stop.
pub(crate) fn story_footer_buttons(is_first: bool, is_last: bool) -> Vec<StoryFooterButton> {
    let mut buttons = vec![if is_first {
        StoryFooterButton::BackIdle
    } else {
        StoryFooterButton::Back
    }];
    if is_last {
        buttons.push(StoryFooterButton::QuizMe);
        buttons.push(StoryFooterButton::GoToMap);
    } else {
        buttons.push(StoryFooterButton::Next);
    }
    buttons
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn story_footer_keeps_back_in_slot_zero_left_of_forward_action() {
        let first = story_footer_buttons(true, false);
        let middle = story_footer_buttons(false, false);
        let last = story_footer_buttons(false, true);

        assert_eq!(
            first,
            vec![StoryFooterButton::BackIdle, StoryFooterButton::Next]
        );
        assert_eq!(
            middle,
            vec![StoryFooterButton::Back, StoryFooterButton::Next]
        );
        assert_eq!(
            last,
            vec![
                StoryFooterButton::Back,
                StoryFooterButton::QuizMe,
                StoryFooterButton::GoToMap,
            ]
        );
    }
}
