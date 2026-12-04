//! The panel of "While you were away": one stop at a time, then the
//! questions, then which files now have a mark. It shows no score: the
//! marks say what the person knows now, and nothing is counted.

use std::ops::Range;
use std::path::Path;
use std::rc::Rc;

use gpui::{
    div, px, rgb, rgba, AnyElement, ClickEvent, FontWeight, HighlightStyle, InteractiveElement,
    IntoElement, ParentElement, StatefulInteractiveElement, Styled, StyledText, Window,
};
use und_core::catchup::Knows;
use und_core::view::GraphIndex;

use crate::assets::{FONT_MONO_FAMILY, FONT_UI_FAMILY};
use crate::catchup::{CatchUpRun, Page};
use crate::state::resolve_node_file_id;
use crate::theme::ThemeTokens;
use crate::views::frame::{actions_row, idle_pill, main_pill, quiet_pill};
use crate::views::quiz_sheet::{
    build_quiz_code_proof, clean_prompt_text, display_role_for_file, render_answered_body,
    render_choices_body,
};

pub type CatchUpAction = Rc<dyn Fn(&mut Window, &mut gpui::App)>;
pub type CatchUpChoiceAction = Rc<dyn Fn(usize, &mut Window, &mut gpui::App)>;

pub struct CatchUpSheetActions {
    pub on_next: CatchUpAction,
    pub on_back: CatchUpAction,
    pub on_skip: CatchUpAction,
    /// Leaves the catch-up. It is offered again until it was finished.
    pub on_leave: CatchUpAction,
    pub on_pick_choice: CatchUpChoiceAction,
}

pub struct CatchUpSheetProps<'a> {
    pub project_root: &'a Path,
    pub index: &'a GraphIndex,
    pub run: &'a CatchUpRun,
    /// Every file with a mark, as the files are now.
    pub marks: &'a [(String, Knows)],
    pub theme: &'a ThemeTokens,
}

/// The title of the catch-up, on its offer and on its panel.
pub const CATCH_UP_TITLE: &str = "while you were away";

/// "The agent changed 3 files."
pub fn changed_files_text(files: usize) -> String {
    match files {
        1 => "the agent changed 1 file".to_string(),
        count => format!("the agent changed {count} files"),
    }
}

/// A line of `und_core::catchup` for the screen: the names it writes
/// between backticks stand out, and the backticks are gone.
fn names_marked(text: &str) -> (String, Vec<Range<usize>>) {
    let mut plain = String::new();
    let mut names = Vec::new();
    for (number, part) in text.split('`').enumerate() {
        if number % 2 == 1 && !part.is_empty() {
            names.push(plain.len()..plain.len() + part.len());
        }
        plain.push_str(part);
    }
    (plain, names)
}

fn line_with_names(text: &str, theme: &ThemeTokens) -> StyledText {
    let (plain, names) = names_marked(text);
    let highlights: Vec<(Range<usize>, HighlightStyle)> = names
        .into_iter()
        .map(|range| {
            (
                range,
                HighlightStyle {
                    color: Some(rgb(theme.text_primary).into()),
                    font_weight: Some(FontWeight::BOLD),
                    ..HighlightStyle::default()
                },
            )
        })
        .collect();
    StyledText::new(plain).with_highlights(highlights)
}

/// "2 of 4 changes", "1 of 3 questions"
fn place_text(run: &CatchUpRun) -> String {
    match run.page() {
        Page::Stop(number, _) => {
            let total = run.tour.stops.len();
            let noun = if total == 1 { "change" } else { "changes" };
            format!("{} of {total} {noun}", number + 1)
        }
        Page::Question(number) => {
            let total = run.tour.questions.len();
            let noun = if total == 1 { "question" } else { "questions" };
            format!("{} of {total} {noun}", number + 1)
        }
        Page::End => String::new(),
    }
}

fn small_line(text: impl Into<String>, theme: &ThemeTokens) -> gpui::Div {
    div()
        .font_family(FONT_UI_FAMILY)
        .text_size(px(12.5))
        .line_height(px(18.5))
        .text_color(rgb(theme.text_secondary))
        .child(text.into())
}

pub fn render_catch_up_sheet(
    props: CatchUpSheetProps<'_>,
    actions: CatchUpSheetActions,
) -> AnyElement {
    let CatchUpSheetProps {
        project_root,
        index,
        run,
        marks,
        theme,
    } = props;
    let CatchUpSheetActions {
        on_next,
        on_back,
        on_skip,
        on_leave,
        on_pick_choice,
    } = actions;
    // At the end, leaving is the one thing left to do.
    let leave = |label: &'static str, main: bool| {
        if main {
            main_pill("catch-up-leave-btn", label, theme)
        } else {
            quiet_pill("catch-up-leave-btn", label, theme)
        }
        .on_click(move |_: &ClickEvent, window, cx| on_leave(window, cx))
    };
    let next = |label: &'static str| {
        main_pill("catch-up-next-btn", label, theme)
            .on_click(move |_: &ClickEvent, window, cx| on_next(window, cx))
    };

    let (body, footer): (AnyElement, gpui::Div) = match run.page() {
        Page::Stop(number, stop) => {
            let last = number + 1 == run.tour.stops.len();
            let next_label = match (last, run.tour.questions.is_empty()) {
                (false, _) => "Next",
                (true, false) => "On to the questions",
                (true, true) => "Done",
            };
            let back = if number == 0 {
                idle_pill("catch-up-back-btn", "Back", theme)
            } else {
                quiet_pill("catch-up-back-btn", "Back", theme)
                    .on_click(move |_: &ClickEvent, window, cx| on_back(window, cx))
            };
            let body = div()
                .flex()
                .flex_col()
                .gap(px(10.0))
                .child(
                    div()
                        .truncate()
                        .font_family(FONT_MONO_FAMILY)
                        .text_size(px(11.5))
                        .text_color(rgb(theme.text_muted))
                        .child(stop.file.clone()),
                )
                .child(
                    div()
                        .font_family(FONT_UI_FAMILY)
                        .text_size(px(17.0))
                        .line_height(px(25.0))
                        .text_color(rgb(theme.text_secondary))
                        .child(line_with_names(&stop.text, theme)),
                )
                .into_any_element();
            (
                body,
                actions_row()
                    .child(next(next_label))
                    .child(back)
                    .child(leave("Leave", false)),
            )
        }
        Page::Question(number) => {
            let question = &run.tour.questions[number].question;
            let answered = run.quiz.is_current_answered();
            let right = run.quiz.is_current_correct() == Some(true);
            let about = display_name(&run.tour.questions[number].about);
            let under = if !answered {
                render_choices_body(index, question, theme, on_pick_choice)
            } else {
                let right_file = question
                    .choices
                    .get(question.answer)
                    .and_then(|choice| {
                        choice
                            .file
                            .clone()
                            .or_else(|| resolve_node_file_id(index, &choice.id))
                    })
                    .unwrap_or_default();
                let proof = build_quiz_code_proof(project_root, index, question);
                div()
                    .flex()
                    .flex_col()
                    .gap(px(14.0))
                    .child(render_answered_body(
                        right,
                        &display_role_for_file(index, &right_file),
                        &clean_prompt_text(&question.explanation),
                        proof.as_ref(),
                        theme,
                    ))
                    // What the answer did to the map, said where it happened.
                    .child(small_line(
                        if right {
                            format!("the map now shows you know {about}")
                        } else {
                            format!("{about} stays as it was")
                        },
                        theme,
                    ))
                    .into_any_element()
            };
            let body = div()
                .flex()
                .flex_col()
                .gap(px(16.0))
                .child(
                    div()
                        .font_family(FONT_UI_FAMILY)
                        .text_size(px(18.0))
                        .font_weight(FontWeight::BOLD)
                        .line_height(px(25.0))
                        .text_color(rgb(theme.text_primary))
                        .child(clean_prompt_text(&question.prompt)),
                )
                .child(under)
                .into_any_element();
            let footer = if answered {
                let last = number + 1 == run.tour.questions.len();
                actions_row().child(next(if last { "Done" } else { "Next question" }))
            } else {
                actions_row()
                    .child(
                        quiet_pill("catch-up-skip-btn", "Skip", theme)
                            .on_click(move |_: &ClickEvent, window, cx| on_skip(window, cx)),
                    )
                    .child(leave("Leave", false))
            };
            (body, footer)
        }
        Page::End => {
            let rows: Vec<AnyElement> = run
                .tour
                .stops
                .iter()
                .map(|stop| {
                    let mark = marks
                        .iter()
                        .find(|(file, _)| *file == stop.file)
                        .map(|(_, knows)| knows.words());
                    div()
                        .h(px(32.0))
                        .border_t_1()
                        .border_color(rgba(theme.border_subtle))
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(12.0))
                        .child(
                            div()
                                .min_w_0()
                                .flex_1()
                                .truncate()
                                .font_family(FONT_MONO_FAMILY)
                                .text_size(px(12.0))
                                .text_color(rgb(theme.text_primary))
                                .child(stop.title.clone()),
                        )
                        .children(mark.map(|words| {
                            div()
                                .flex_shrink_0()
                                .font_family(FONT_UI_FAMILY)
                                .text_size(px(11.5))
                                .font_weight(FontWeight::NORMAL)
                                .text_color(rgb(theme.text_secondary))
                                .child(words)
                        }))
                        .into_any_element()
                })
                .collect();
            let more = run.tour.changed_files.saturating_sub(run.tour.stops.len());
            let body = div()
                .flex()
                .flex_col()
                .gap(px(12.0))
                .child(
                    div()
                        .font_family(FONT_UI_FAMILY)
                        .text_size(px(18.0))
                        .font_weight(FontWeight::BOLD)
                        .text_color(rgb(theme.text_primary))
                        .child("you're all caught up"),
                )
                .child(small_line(
                    "the map remembers what you know until a file changes",
                    theme,
                ))
                .child(div().flex().flex_col().children(rows))
                .children((more > 0).then(|| {
                    small_line(
                        match more {
                            1 => "1 more file changed, the changes tab has it".into(),
                            count => format!(
                                "{count} more files changed, the changes tab has all of them"
                            ),
                        },
                        theme,
                    )
                }))
                .into_any_element();
            (body, actions_row().child(leave("back to the map", true)))
        }
    };

    div()
        .id("catch-up-sheet")
        .size_full()
        .flex()
        .flex_col()
        .child(
            div()
                .flex_shrink_0()
                .px(px(22.0))
                .py(px(16.0))
                .border_b_1()
                .border_color(rgba(theme.border_subtle))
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
                        .child(CATCH_UP_TITLE),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .font_family(FONT_UI_FAMILY)
                        .text_size(px(12.5))
                        .font_weight(FontWeight::NORMAL)
                        .text_color(rgb(theme.text_muted))
                        .child(place_text(run)),
                ),
        )
        .child(
            div()
                .id("catch-up-scroll")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .px(px(22.0))
                .pt(px(20.0))
                .pb(px(18.0))
                .child(body),
        )
        .child(
            footer
                .flex_shrink_0()
                .px(px(22.0))
                .pt(px(10.0))
                .pb(px(16.0)),
        )
        .into_any_element()
}

/// `routes.rs` for `src/web/routes.rs`.
fn display_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_names_of_a_line_are_found_and_its_backticks_removed() {
        let (plain, names) =
            names_marked("The agent read `auth.rs`, then changed `redirect()` in `routes.rs`.");
        assert_eq!(
            plain,
            "The agent read auth.rs, then changed redirect() in routes.rs."
        );
        let found: Vec<&str> = names.iter().map(|range| &plain[range.clone()]).collect();
        assert_eq!(found, ["auth.rs", "redirect()", "routes.rs"]);
        assert_eq!(
            names_marked("No names here."),
            ("No names here.".into(), vec![])
        );
    }

    #[test]
    fn the_offer_counts_the_files_in_plain_words() {
        assert_eq!(changed_files_text(1), "the agent changed 1 file");
        assert_eq!(changed_files_text(4), "the agent changed 4 files");
    }
}
