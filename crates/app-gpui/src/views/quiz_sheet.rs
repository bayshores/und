//! The Quiz panel: one question, its four choices, and the proof in the code.
//!
//! Pairs with `TerritoryCanvas` in Quiz mode so beginners can answer by
//! clicking one of the 4 highlighted files directly on the map, clicking
//! choice buttons A through D in the sheet, or pressing keys 1-4 / A-D.
//! Every answered question reveals a real syntax-highlighted `Proof in your
//! code` block with aligned plain-English line glosses.
//!
//! A wrong first pick does not show the answer at once: the person chooses
//! between "Try again" (the wrong choice is left out) and "Show the answer".

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::rc::Rc;

use gpui::prelude::FluentBuilder;
use gpui::{
    canvas, div, point, px, rgb, rgba, svg, AnimationExt, AnyElement, ClickEvent, FontWeight,
    InteractiveElement, IntoElement, ParentElement, PathBuilder, SharedString,
    StatefulInteractiveElement, Styled, Window,
};
use und_core::plain::{line_glosses, plain_role_for_file, LineGloss};
use und_core::rehearse::{Choice, Question};
use und_core::view::GraphIndex;

use crate::anim::{ease_out_anim, SHEET_TRANSITION_MS};
use crate::assets::{FONT_MONO_FAMILY, FONT_UI_FAMILY};
use crate::canvas::stack::mix;
use crate::canvas::territory::{icon_for_card, icon_tint};
use crate::state::{resolve_node_file_id, QuizQuestionOutcome, QuizSecondTry, QuizSessionSlot};
use crate::syntax::{highlight_source, HighlightedDocument, HighlightedLine};
use crate::theme::{ThemeMode, ThemeTokens};
use crate::views::frame::{actions_row, main_pill, quiet_pill};

pub type QuizUnitAction = Rc<dyn Fn(&mut Window, &mut gpui::App)>;
pub type QuizChoiceAction = Rc<dyn Fn(usize, &mut Window, &mut gpui::App)>;
pub type QuizOpenFileAction = Rc<dyn Fn(String, &mut Window, &mut gpui::App)>;

/// Callbacks emitted by the docked Quiz sheet.
pub struct QuizSheetActions {
    pub on_pick_choice: QuizChoiceAction,
    /// "Try again" after a wrong first pick.
    pub on_try_again: QuizUnitAction,
    /// "Show the answer" after a wrong first pick.
    pub on_show_answer: QuizUnitAction,
    pub on_next: QuizUnitAction,
    pub on_skip: QuizUnitAction,
    pub on_restart: QuizUnitAction,
    pub on_open_in_map: QuizOpenFileAction,
    pub on_back_to_map: QuizUnitAction,
}

/// All inputs required to render one frame of the docked Quiz sheet.
pub struct QuizSheetProps<'a> {
    pub project_root: &'a Path,
    pub index: &'a GraphIndex,
    pub quiz: &'a QuizSessionSlot,
    pub theme: &'a ThemeTokens,
}

/// Prepared syntax-highlighted code proof snippet for an answered Quiz question.
#[derive(Debug, Clone)]
pub struct QuizCodeProof {
    pub file_path: String,
    pub proof_line: u32,
    pub document: HighlightedDocument,
    pub glosses_by_line: BTreeMap<u32, LineGloss>,
}

/// Renders the Quiz panel. `frame::workspace` gives it its width and frame.
pub fn render_quiz_sheet(props: QuizSheetProps<'_>, actions: QuizSheetActions) -> AnyElement {
    let theme = props.theme;

    if props.quiz.questions.is_empty() {
        return render_empty_quiz_sheet(theme, actions.on_back_to_map);
    }

    if props.quiz.finished {
        return render_summary_quiz_sheet(props.index, props.quiz, theme, actions);
    }

    let Some(question) = props.quiz.current_question() else {
        return render_empty_quiz_sheet(theme, actions.on_back_to_map);
    };

    let answered = props.quiz.is_current_answered();
    let is_correct = props.quiz.is_current_correct();
    // A wrong first pick that is not settled yet, and what that pick was.
    let second_try = props.quiz.second_try.filter(|_| !answered);
    let wrong_role = second_try
        .and_then(|second_try| question.choices.get(second_try.wrong_choice()))
        .map(|choice| display_role_for_file(props.index, &choice_file_id(props.index, choice)))
        .unwrap_or_default();
    let is_last = props.quiz.question_index + 1 >= props.quiz.total_questions;

    let right_choice = question.choices.get(question.answer);
    let right_file_id = right_choice
        .and_then(|c| {
            c.file
                .clone()
                .or_else(|| resolve_node_file_id(props.index, &c.id))
        })
        .unwrap_or_default();
    let right_role = display_role_for_file(props.index, &right_file_id);

    let open_target = if answered && !right_file_id.is_empty() {
        right_file_id.clone()
    } else {
        props
            .quiz
            .subject_id
            .clone()
            .unwrap_or_else(|| right_file_id.clone())
    };

    let prompt_clean = clean_prompt_text(&question.prompt);
    let explanation_clean = clean_prompt_text(&question.explanation);

    let proof = if answered {
        build_quiz_code_proof(props.project_root, props.index, question)
    } else {
        None
    };

    let progress_row = render_progress_header(
        props.quiz.question_index,
        props.quiz.total_questions,
        &props.quiz.outcomes,
        theme,
    );

    let body_section: AnyElement = if answered {
        render_feedback_body(
            answer_headline(props.quiz.current_outcome(), &right_role),
            is_correct.unwrap_or(false),
            &explanation_clean,
            proof.as_ref(),
            theme,
        )
    } else {
        match second_try {
            Some(QuizSecondTry::Offered(_)) => render_feedback_body(
                format!("not quite, it isn't {wrong_role}"),
                false,
                "you get one more try",
                None,
                theme,
            ),
            Some(QuizSecondTry::Trying(wrong)) => div()
                .flex()
                .flex_col()
                .gap(px(10.0))
                .child(
                    div()
                        .font_family(FONT_UI_FAMILY)
                        .text_size(px(12.5))
                        .line_height(px(18.5))
                        .text_color(rgb(theme.text_secondary))
                        .child(format!("try again, without {wrong_role}")),
                )
                .child(render_choices_body_without(
                    props.index,
                    question,
                    Some(wrong),
                    theme,
                    Rc::clone(&actions.on_pick_choice),
                ))
                .into_any_element(),
            None => render_choices_body(
                props.index,
                question,
                theme,
                Rc::clone(&actions.on_pick_choice),
            ),
        }
    };

    let on_try_again = Rc::clone(&actions.on_try_again);
    let on_show_answer = Rc::clone(&actions.on_show_answer);
    let on_next = Rc::clone(&actions.on_next);
    let on_skip = Rc::clone(&actions.on_skip);
    let on_restart = Rc::clone(&actions.on_restart);
    let on_open_map = Rc::clone(&actions.on_open_in_map);

    let (question_buttons, round_buttons) = quiz_footer_rows(answered, is_last, second_try);
    let render_footer_button = |button: QuizFooterButton| match button {
        QuizFooterButton::Skip => {
            let on_skip = Rc::clone(&on_skip);
            quiet_pill("quiz-skip-btn", "Skip", theme)
                .debug_selector(|| "quiz-skip-btn".to_string())
                .on_click(move |_: &ClickEvent, window, cx| on_skip(window, cx))
                .into_any_element()
        }
        QuizFooterButton::ShowAnswer => {
            let on_show_answer = Rc::clone(&on_show_answer);
            quiet_pill("quiz-show-answer-btn", "Show me the answer", theme)
                .debug_selector(|| "quiz-show-answer-btn".to_string())
                .on_click(move |_: &ClickEvent, window, cx| on_show_answer(window, cx))
                .into_any_element()
        }
        QuizFooterButton::TryAgain => {
            let on_try_again = Rc::clone(&on_try_again);
            main_pill("quiz-try-again-btn", "Try again", theme)
                .debug_selector(|| "quiz-try-again-btn".to_string())
                .on_click(move |_: &ClickEvent, window, cx| on_try_again(window, cx))
                .into_any_element()
        }
        QuizFooterButton::NextQuestion | QuizFooterButton::SeeHowIDid => {
            let on_next = Rc::clone(&on_next);
            let label = if matches!(button, QuizFooterButton::SeeHowIDid) {
                "See how I did"
            } else {
                "Next question"
            };
            main_pill("quiz-next-question-btn", label, theme)
                .debug_selector(|| "quiz-next-question-btn".to_string())
                .on_click(move |_: &ClickEvent, window, cx| on_next(window, cx))
                .into_any_element()
        }
        QuizFooterButton::ShowOnMap => {
            let on_open_map = Rc::clone(&on_open_map);
            let open_target = open_target.clone();
            quiet_pill("quiz-open-map-btn", "Show it on the map", theme)
                .debug_selector(|| "quiz-open-map-btn".to_string())
                .on_click(move |_: &ClickEvent, window, cx| {
                    on_open_map(open_target.clone(), window, cx);
                })
                .into_any_element()
        }
        QuizFooterButton::NewRound => {
            let on_restart = Rc::clone(&on_restart);
            quiet_pill("quiz-new-round-btn", "5 new questions", theme)
                .debug_selector(|| "quiz-new-round-btn".to_string())
                .on_click(move |_: &ClickEvent, window, cx| on_restart(window, cx))
                .into_any_element()
        }
    };

    let footer_row = |buttons: Vec<QuizFooterButton>| {
        div()
            .w_full()
            .h(px(34.0))
            .flex()
            .items_center()
            .gap(px(6.0))
            .children(buttons.into_iter().map(&render_footer_button))
    };

    let footer = div()
        .id("quiz-footer-actions")
        .w_full()
        .flex_shrink_0()
        .flex()
        .flex_col()
        .gap(px(6.0))
        .px(px(22.0))
        .pt(px(10.0))
        .pb(px(16.0))
        .child(footer_row(question_buttons))
        .child(footer_row(round_buttons));

    let q_idx = props.quiz.question_index;
    // The body comes in again at each step of a question: asked, wrong
    // first pick, second try, answered.
    let answered_flag = match second_try {
        _ if answered => 3,
        Some(QuizSecondTry::Trying(_)) => 2,
        Some(QuizSecondTry::Offered(_)) => 1,
        None => 0,
    };
    let animated_body = div()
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
                .child(prompt_clean),
        )
        .child(body_section)
        .with_animation(
            SharedString::from(format!("quiz-sheet-body-{q_idx}-{answered_flag}")),
            ease_out_anim(SHEET_TRANSITION_MS),
            |el, t| el.opacity(0.25 + 0.75 * t).mt(px((1.0 - t) * 7.0)),
        );

    div()
        .id("docked-quiz-sheet")
        .size_full()
        .flex()
        .flex_col()
        .child(
            div()
                .id("quiz-sheet-scroll")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .px(px(22.0))
                .pt(px(22.0))
                .pb(px(18.0))
                .flex()
                .flex_col()
                .gap(px(16.0))
                .child(progress_row)
                .child(animated_body),
        )
        .child(footer)
        .into_any_element()
}

/// The bar over a question: one part for each question. The part of the
/// question you are on is lit, and an answered one has the color of its
/// result. No "Question 1 of 5" beside it: the bar already shows that.
fn render_progress_header(
    question_index: usize,
    total_questions: usize,
    outcomes: &[Option<QuizQuestionOutcome>],
    theme: &ThemeTokens,
) -> AnyElement {
    let bars = (0..total_questions)
        .map(|idx| {
            let outcome = outcomes.get(idx).copied().flatten();
            let color = match outcome {
                Some(QuizQuestionOutcome::Correct(_)) => rgb(theme.accent_success),
                Some(QuizQuestionOutcome::SecondTry(_)) => rgb(second_try_color(theme)),
                Some(QuizQuestionOutcome::Wrong(_)) => rgb(theme.accent_danger),
                Some(QuizQuestionOutcome::Skipped) => rgb(theme.text_muted),
                None if idx == question_index => rgb(theme.accent_outgoing),
                None => rgba(theme.border_subtle),
            };
            div().w(px(24.0)).h(px(4.5)).rounded_full().bg(color)
        })
        .collect::<Vec<_>>();

    div()
        .flex()
        .items_center()
        .gap(px(5.0))
        .children(bars)
        .into_any_element()
}

/// The file a choice stands for: its own file, or else the file that holds
/// the function or class it names.
fn choice_file_id(index: &GraphIndex, choice: &Choice) -> String {
    choice
        .file
        .clone()
        .or_else(|| resolve_node_file_id(index, &choice.id))
        .unwrap_or_else(|| choice.id.clone())
}

/// The numbers of the choices that can be picked, in their order. A choice
/// that was wrong at the first try is left out. The others keep their
/// number, and so their letter: B stays B when A is gone.
fn choices_shown(choice_count: usize, left_out: Option<usize>) -> Vec<usize> {
    (0..choice_count)
        .filter(|choice| Some(*choice) != left_out)
        .collect()
}

/// The line over the explanation once a question is answered.
fn answer_headline(outcome: Option<QuizQuestionOutcome>, right_role: &str) -> String {
    match outcome {
        Some(QuizQuestionOutcome::Correct(_)) => format!("right, it's {right_role}"),
        Some(QuizQuestionOutcome::SecondTry(_)) => {
            format!("right on the second try, it's {right_role}")
        }
        _ => format!("not quite, it's {right_role}"),
    }
}

/// The sentence on the end screen about answers that needed a second try.
/// `None` when there were none.
fn second_try_note(second_try_count: usize) -> Option<String> {
    match second_try_count {
        0 => None,
        1 => Some("you got 1 more right on the second try".to_string()),
        more => Some(format!("you got {more} more right on the second try")),
    }
}

/// The big line of the end screen: how many answers were right the first
/// time. The note under it says how many more were right the second time.
fn summary_headline(first_try_right: usize, questions: usize) -> String {
    format!("you got {first_try_right} of {questions} right the first time")
}

/// The sentence under the big line of the end screen, in plain words.
fn summary_note(first_try_right: usize, questions: usize) -> &'static str {
    if first_try_right == questions {
        "you picked the right file every time"
    } else if first_try_right * 2 >= questions {
        "most were right. click a row to see that file on the map"
    } else {
        "each answer showed you the line that proves it. another round teaches you more"
    }
}

/// The color of an answer that was right on the second try: the green of a
/// right answer, half faded into the panel behind it.
fn second_try_color(theme: &ThemeTokens) -> u32 {
    mix(theme.accent_success, theme.surface_primary, 0.5)
}

/// Renders the 4 clickable choices (A through D) before the user answers.
pub(crate) fn render_choices_body(
    index: &GraphIndex,
    question: &Question,
    theme: &ThemeTokens,
    on_pick: QuizChoiceAction,
) -> AnyElement {
    render_choices_body_without(index, question, None, theme, on_pick)
}

/// Renders the clickable choices without the choice `left_out`: the one
/// that was wrong at the first try.
fn render_choices_body_without(
    index: &GraphIndex,
    question: &Question,
    left_out: Option<usize>,
    theme: &ThemeTokens,
    on_pick: QuizChoiceAction,
) -> AnyElement {
    const LETTERS: [&str; 4] = ["A", "B", "C", "D"];

    let rows = choices_shown(question.choices.len(), left_out)
        .into_iter()
        .map(|idx| {
            let choice = &question.choices[idx];
            let letter = LETTERS.get(idx).copied().unwrap_or("?");
            let file_id = choice_file_id(index, choice);
            let role = display_role_for_file(index, &file_id);
            let icon = icon_for_card("file", &file_id);
            let subtitle = if choice.label != file_id && choice.label != role {
                format!("{} in {}", choice.label, file_id)
            } else {
                file_id.clone()
            };
            let cb = Rc::clone(&on_pick);

            div()
                .id(SharedString::from(format!("quiz-choice-btn-{idx}")))
                .w_full()
                .rounded(px(12.0))
                .bg(rgb(theme.surface_primary))
                .border_1()
                .border_color(rgba(theme.border_subtle))
                .px(px(13.0))
                .py(px(11.0))
                .cursor_pointer()
                .hover(|s| {
                    s.bg(rgb(theme.surface_elevated))
                        .border_color(rgba(theme.border_strong))
                })
                .active(|s| s.opacity(0.8))
                .on_click(move |_: &ClickEvent, window, cx| cb(idx, window, cx))
                .flex()
                .items_center()
                .gap(px(11.0))
                .child(
                    div()
                        .w(px(26.0))
                        .h(px(26.0))
                        .flex_shrink_0()
                        .rounded(px(7.0))
                        .bg(rgb(theme.surface_elevated))
                        .border_1()
                        .border_color(rgba(theme.border_subtle))
                        .flex()
                        .items_center()
                        .justify_center()
                        .font_family(FONT_MONO_FAMILY)
                        .text_size(px(12.5))
                        .font_weight(FontWeight::BOLD)
                        .text_color(rgb(theme.text_primary))
                        .child(letter),
                )
                .children(icon.map(|path| {
                    svg()
                        .path(path)
                        .w(px(15.0))
                        .h(px(15.0))
                        .flex_shrink_0()
                        .text_color(rgb(icon_tint(path, theme)))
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
                                .text_size(px(13.5))
                                .font_weight(FontWeight::BOLD)
                                .text_color(rgb(theme.text_primary))
                                .child(role),
                        )
                        .child(
                            div()
                                .truncate()
                                .font_family(FONT_MONO_FAMILY)
                                .text_size(px(11.0))
                                .text_color(rgb(theme.text_muted))
                                .child(subtitle),
                        ),
                )
        })
        .collect::<Vec<_>>();

    // What to do is said once, over the picture.
    div()
        .flex()
        .flex_col()
        .gap(px(8.0))
        .children(rows)
        .into_any_element()
}

/// Renders the post-answer confirmation card and inline syntax-highlighted code proof.
pub(crate) fn render_answered_body(
    is_correct: bool,
    right_role: &str,
    explanation: &str,
    proof: Option<&QuizCodeProof>,
    theme: &ThemeTokens,
) -> AnyElement {
    let outcome = if is_correct {
        QuizQuestionOutcome::Correct(0)
    } else {
        QuizQuestionOutcome::Wrong(0)
    };
    render_feedback_body(
        answer_headline(Some(outcome), right_role),
        is_correct,
        explanation,
        proof,
        theme,
    )
}

/// Renders a card with a check mark or a cross, a headline and a line of
/// text under it, and the code proof when there is one.
fn render_feedback_body(
    feedback_headline: String,
    is_correct: bool,
    explanation: &str,
    proof: Option<&QuizCodeProof>,
    theme: &ThemeTokens,
) -> AnyElement {
    let mark_color = if is_correct {
        theme.accent_success
    } else {
        theme.accent_danger
    };

    let feedback_card = div()
        .w_full()
        .rounded(px(12.0))
        .bg(rgb(theme.surface_elevated))
        .border_1()
        .border_color(rgba(theme.border_subtle))
        .px(px(14.0))
        .py(px(12.0))
        .flex()
        .flex_col()
        .gap(px(6.0))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .child(render_inline_mark(is_correct, mark_color))
                .child(
                    div()
                        .min_w_0()
                        .flex_1()
                        .font_family(FONT_UI_FAMILY)
                        .text_size(px(13.5))
                        .font_weight(FontWeight::BOLD)
                        .text_color(rgb(theme.text_primary))
                        .child(feedback_headline),
                ),
        )
        .child(
            div()
                .font_family(FONT_UI_FAMILY)
                .text_size(px(12.5))
                .line_height(px(18.5))
                .text_color(rgb(theme.text_secondary))
                .child(explanation.to_string()),
        );

    let proof_block = proof.map(|snippet| render_quiz_code_proof(snippet, theme));

    div()
        .flex()
        .flex_col()
        .gap(px(14.0))
        .child(feedback_card)
        .children(proof_block)
        .into_any_element()
}

/// Renders the syntax-highlighted `Proof in your code` snippet block.
fn render_quiz_code_proof(proof: &QuizCodeProof, theme: &ThemeTokens) -> AnyElement {
    let total = proof.document.lines.len();
    let window_size = 9usize;
    let anchor = (proof.proof_line as usize).saturating_sub(1);
    let start = anchor
        .saturating_sub(2)
        .min(total.saturating_sub(window_size));
    let end = (start + window_size).min(total);
    let window_lines = &proof.document.lines[start..end];

    let min_indent = window_lines
        .iter()
        .filter(|l| !l.text.trim().is_empty())
        .map(|l| l.text.bytes().take_while(|&b| b == b' ').count())
        .min()
        .unwrap_or(0);

    let proof_band_bg = match theme.mode {
        ThemeMode::Light => rgba((theme.accent_success << 8) | 0x1E),
        ThemeMode::Dark => rgba((theme.accent_success << 8) | 0x26),
    };

    let code_rows = window_lines
        .iter()
        .map(|line| {
            let is_proof = line.line_number == proof.proof_line;
            let gloss = proof
                .glosses_by_line
                .get(&line.line_number)
                .map(|g| truncate_gloss(&g.text, 22));
            let max_chars = if gloss.is_some() { 26 } else { 46 };
            let dedented = dedent_highlighted_line(line, min_indent);
            let styled = dedented.styled_text_truncated(max_chars, theme);

            div()
                .w_full()
                .px(px(10.0))
                .py(px(3.0))
                .flex()
                .items_baseline()
                .gap(px(9.0))
                .when(is_proof, |row| row.bg(proof_band_bg))
                .child(
                    div()
                        .w(px(26.0))
                        .flex_shrink_0()
                        .font_family(FONT_MONO_FAMILY)
                        .text_size(px(11.0))
                        .text_color(if is_proof {
                            rgb(theme.accent_success)
                        } else {
                            rgb(theme.text_muted)
                        })
                        .child(format!("{:>3}", line.line_number)),
                )
                .child(
                    div()
                        .min_w_0()
                        .flex_1()
                        .truncate()
                        .font_family(FONT_MONO_FAMILY)
                        .text_size(px(11.5))
                        .line_height(px(18.0))
                        .text_color(rgb(theme.syntax_code))
                        .child(styled),
                )
                .children(gloss.map(|g_text| {
                    div()
                        .flex_shrink_0()
                        .font_family(FONT_UI_FAMILY)
                        .text_size(px(11.0))
                        .font_weight(if is_proof {
                            FontWeight::BOLD
                        } else {
                            FontWeight::NORMAL
                        })
                        .text_color(if is_proof {
                            rgb(theme.accent_success)
                        } else {
                            rgb(theme.text_muted)
                        })
                        .child(g_text)
                }))
        })
        .collect::<Vec<_>>();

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
                        .child("the line that proves it"),
                )
                .child(
                    div()
                        .max_w(px(220.0))
                        .truncate()
                        .font_family(FONT_MONO_FAMILY)
                        .text_size(px(11.0))
                        .text_color(rgb(theme.text_muted))
                        .child(proof.file_path.clone()),
                ),
        )
        .child(
            div()
                .w_full()
                .rounded(px(12.0))
                .bg(rgb(theme.surface_code))
                .border_1()
                .border_color(rgba(theme.border_subtle))
                .py(px(8.0))
                .overflow_hidden()
                .flex()
                .flex_col()
                .children(code_rows),
        )
        .into_any_element()
}

/// Renders the calm end-of-round Quiz summary card.
fn render_summary_quiz_sheet(
    index: &GraphIndex,
    quiz: &QuizSessionSlot,
    theme: &ThemeTokens,
    actions: QuizSheetActions,
) -> AnyElement {
    let summary_note = summary_note(quiz.score, quiz.total_questions);

    let review_rows = quiz
        .questions
        .iter()
        .enumerate()
        .map(|(idx, q)| {
            let outcome = quiz.outcomes.get(idx).copied().flatten();
            let right_file = q
                .choices
                .get(q.answer)
                .and_then(|c| {
                    c.file
                        .clone()
                        .or_else(|| resolve_node_file_id(index, &c.id))
                })
                .unwrap_or_default();
            let role = display_role_for_file(index, &right_file);
            let on_open = Rc::clone(&actions.on_open_in_map);
            let target = right_file.clone();

            let status_mark: AnyElement = match outcome {
                Some(QuizQuestionOutcome::Correct(_)) => {
                    render_inline_mark(true, theme.accent_success)
                }
                Some(QuizQuestionOutcome::SecondTry(_)) => {
                    render_inline_mark(true, second_try_color(theme))
                }
                Some(QuizQuestionOutcome::Wrong(_)) => {
                    render_inline_mark(false, theme.accent_danger)
                }
                _ => div()
                    .w(px(14.0))
                    .h(px(14.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .font_family(FONT_MONO_FAMILY)
                    .text_size(px(12.0))
                    .text_color(rgb(theme.text_muted))
                    .child("-")
                    .into_any_element(),
            };

            div()
                .id(SharedString::from(format!("quiz-summary-row-{idx}")))
                .w_full()
                .rounded(px(10.0))
                .px(px(11.0))
                .py(px(9.0))
                .cursor_pointer()
                .hover(|s| s.bg(rgb(theme.surface_elevated)))
                .on_click(move |_: &ClickEvent, window, cx| on_open(target.clone(), window, cx))
                .flex()
                .items_center()
                .gap(px(10.0))
                .child(status_mark)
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
                                .font_weight(FontWeight::BOLD)
                                .text_color(rgb(theme.text_primary))
                                .child(role),
                        )
                        .child(
                            div()
                                .truncate()
                                .font_family(FONT_MONO_FAMILY)
                                .text_size(px(11.0))
                                .text_color(rgb(theme.text_muted))
                                .child(right_file),
                        ),
                )
        })
        .collect::<Vec<_>>();

    let on_restart = actions.on_restart;
    let on_back = actions.on_back_to_map;

    div()
        .id("docked-quiz-summary-sheet")
        .size_full()
        .flex()
        .flex_col()
        .child(
            div()
                .id("quiz-summary-scroll")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .px(px(22.0))
                .pt(px(24.0))
                .pb(px(18.0))
                .flex()
                .flex_col()
                .gap(px(16.0))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(6.0))
                        .child(
                            div()
                                .font_family(FONT_UI_FAMILY)
                                .text_size(px(12.5))
                                .font_weight(FontWeight::NORMAL)
                                .text_color(rgb(theme.text_muted))
                                .child("that was the last question"),
                        )
                        .child(
                            div()
                                .font_family(FONT_UI_FAMILY)
                                .text_size(px(22.0))
                                .font_weight(FontWeight::BOLD)
                                .text_color(rgb(theme.text_primary))
                                .child(summary_headline(quiz.score, quiz.total_questions)),
                        )
                        .child(
                            div()
                                .font_family(FONT_UI_FAMILY)
                                .text_size(px(13.0))
                                .line_height(px(19.0))
                                .text_color(rgb(theme.text_secondary))
                                .child(summary_note),
                        )
                        .children(second_try_note(quiz.second_try_count()).map(|note| {
                            div()
                                .font_family(FONT_UI_FAMILY)
                                .text_size(px(13.0))
                                .line_height(px(19.0))
                                .text_color(rgb(theme.text_secondary))
                                .child(note)
                        })),
                )
                .child(
                    div()
                        .w_full()
                        .rounded(px(12.0))
                        .bg(rgb(theme.surface_primary))
                        .border_1()
                        .border_color(rgba(theme.border_subtle))
                        .p(px(6.0))
                        .flex()
                        .flex_col()
                        .gap(px(2.0))
                        .children(review_rows),
                ),
        )
        .child(
            actions_row()
                .flex_shrink_0()
                .px(px(22.0))
                .py(px(16.0))
                .border_t_1()
                .border_color(rgba(theme.border_subtle))
                .child(
                    main_pill("quiz-play-again-btn", "Start again", theme)
                        .on_click(move |_: &ClickEvent, window, cx| on_restart(window, cx)),
                )
                .child(
                    quiet_pill("quiz-back-map-btn", "Go to the map", theme)
                        .on_click(move |_: &ClickEvent, window, cx| on_back(window, cx)),
                ),
        )
        .into_any_element()
}

/// Renders a clean fallback sheet when a tiny repository has fewer than 4 linked files.
fn render_empty_quiz_sheet(theme: &ThemeTokens, on_back: QuizUnitAction) -> AnyElement {
    div()
        .id("docked-quiz-empty-sheet")
        .size_full()
        .px(px(24.0))
        .py(px(28.0))
        .flex()
        .flex_col()
        .justify_between()
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(10.0))
                .child(
                    div()
                        .font_family(FONT_UI_FAMILY)
                        .text_size(px(18.0))
                        .font_weight(FontWeight::BOLD)
                        .text_color(rgb(theme.text_primary))
                        .child("there aren't enough linked files for a quiz yet"),
                )
                .child(
                    div()
                        .font_family(FONT_UI_FAMILY)
                        .text_size(px(13.0))
                        .line_height(px(20.0))
                        .text_color(rgb(theme.text_secondary))
                        .child(
                            "a quiz needs at least 4 files that use each other, so every question has a real line of code behind it",
                        ),
                ),
        )
        .child(
            div()
                .id("quiz-empty-back-map-btn")
                .w_full()
                .h(px(40.0))
                .rounded(px(10.0))
                .bg(rgb(theme.primary_cta_bg))
                .border_1()
                .border_color(rgba(theme.border_strong))
                .cursor_pointer()
                .flex()
                .items_center()
                .justify_center()
                .font_family(FONT_UI_FAMILY)
                .text_size(px(13.0))
                .font_weight(FontWeight::BOLD)
                .text_color(rgb(theme.primary_cta_text))
                .on_click(move |_: &ClickEvent, window, cx| on_back(window, cx))
                .child("back to the map"),
        )
        .into_any_element()
}

/// Paints a crisp vector checkmark or cross mark for Quiz feedback.
fn render_inline_mark(is_correct: bool, color: u32) -> AnyElement {
    canvas(
        |_, _, _| (),
        move |b, _, window, _| {
            let x = b.origin.x;
            let y = b.origin.y;
            let w = b.size.width;
            let h = b.size.height;
            if is_correct {
                let mut builder = PathBuilder::stroke(px(1.8));
                builder.move_to(point(x + w * 0.16, y + h * 0.54));
                builder.line_to(point(x + w * 0.42, y + h * 0.78));
                builder.line_to(point(x + w * 0.86, y + h * 0.22));
                if let Ok(path) = builder.build() {
                    window.paint_path(path, rgb(color));
                }
            } else {
                let mut b1 = PathBuilder::stroke(px(1.8));
                b1.move_to(point(x + w * 0.22, y + h * 0.22));
                b1.line_to(point(x + w * 0.78, y + h * 0.78));
                if let Ok(path) = b1.build() {
                    window.paint_path(path, rgb(color));
                }
                let mut b2 = PathBuilder::stroke(px(1.8));
                b2.move_to(point(x + w * 0.78, y + h * 0.22));
                b2.line_to(point(x + w * 0.22, y + h * 0.78));
                if let Ok(path) = b2.build() {
                    window.paint_path(path, rgb(color));
                }
            }
        },
    )
    .w(px(14.0))
    .h(px(14.0))
    .flex_shrink_0()
    .into_any_element()
}

/// Loads and highlights the proving source file and line for a `Question`.
pub fn build_quiz_code_proof(
    project_root: &Path,
    index: &GraphIndex,
    question: &Question,
) -> Option<QuizCodeProof> {
    let right_choice = question.choices.get(question.answer)?;
    let subject_file = resolve_node_file_id(index, &question.node);
    let right_file = right_choice
        .file
        .clone()
        .or_else(|| resolve_node_file_id(index, &right_choice.id));

    // For `calls` and `imports`, the proving line lives in the subject file;
    // for `called_by`, `affected`, and `defined_in`, it lives in the answer file.
    let target_file = match question.kind {
        "calls" | "imports" => subject_file.or(right_file)?,
        _ => right_file.or(subject_file)?,
    };

    let source = fs::read_to_string(project_root.join(&target_file)).ok()?;
    let document = highlight_source(&target_file, &source);
    if document.lines.is_empty() {
        return None;
    }

    let mut glosses_by_line = BTreeMap::new();
    if let Some(file_idx) = index.node_index(&target_file) {
        for gloss in line_glosses(index, file_idx, &source) {
            glosses_by_line.insert(gloss.line, gloss);
        }
    }

    let total = document.lines.len() as u32;
    let proof_line = extract_line_number(&question.explanation)
        .or_else(|| {
            index
                .node_index(&right_choice.id)
                .and_then(|idx| index.nodes()[idx].start_line)
        })
        .or_else(|| {
            index
                .node_index(&question.node)
                .and_then(|idx| index.nodes()[idx].start_line)
        })
        .or_else(|| glosses_by_line.keys().next().copied())
        .unwrap_or(1)
        .clamp(1, total);

    Some(QuizCodeProof {
        file_path: target_file,
        proof_line,
        document,
        glosses_by_line,
    })
}

/// Parses a 1-based line number from a rehearse explanation such as
/// `"on line 14"` or `"lines 16 to 22"` or `"(line 14)"`.
pub fn extract_line_number(explanation: &str) -> Option<u32> {
    for needle in ["line ", "lines "] {
        if let Some(pos) = explanation.find(needle) {
            let after = &explanation[pos + needle.len()..];
            let digits: String = after.chars().take_while(|c| c.is_ascii_digit()).collect();
            if let Ok(line) = digits.parse::<u32>() {
                if line > 0 {
                    return Some(line);
                }
            }
        }
    }
    None
}

/// Strips `strip` leading ASCII space bytes from a highlighted line while shifting spans cleanly.
pub(crate) fn dedent_highlighted_line(line: &HighlightedLine, strip: usize) -> HighlightedLine {
    if strip == 0 || line.text.is_empty() {
        return line.clone();
    }
    let cut = line
        .text
        .bytes()
        .take_while(|&b| b == b' ')
        .count()
        .min(strip);
    if cut == 0 {
        return line.clone();
    }
    let text = line.text[cut..].to_string();
    let spans = line
        .spans
        .iter()
        .filter_map(|(range, token)| {
            if range.end <= cut {
                return None;
            }
            let start = range.start.saturating_sub(cut);
            let end = range.end.saturating_sub(cut).min(text.len());
            (start < end).then_some((start..end, *token))
        })
        .collect();
    HighlightedLine {
        line_number: line.line_number,
        text,
        spans,
    }
}

/// Truncates a short inline gloss on char boundaries with an ASCII `...` suffix
/// so gloss labels never clip mid-glyph.
pub(crate) fn truncate_gloss(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        return text.to_string();
    }
    let keep = max_chars.saturating_sub(3);
    let cut = text
        .char_indices()
        .nth(keep)
        .map(|(i, _)| i)
        .unwrap_or(text.len());
    format!("{}...", &text[..cut])
}

/// Removes raw markdown backticks so prompts read smoothly in the desktop UI.
pub fn clean_prompt_text(raw: &str) -> String {
    raw.replace('`', "")
}

/// Resolves a readable plain-English file role for a file ID.
pub fn display_role_for_file(index: &GraphIndex, file_id: &str) -> String {
    if let Some(idx) = index.node_index(file_id) {
        return plain_role_for_file(&index.nodes()[idx]);
    }
    file_id.rsplit('/').next().unwrap_or(file_id).to_string()
}

/// Buttons shown in the Quiz footer across question states.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum QuizFooterButton {
    Skip,
    ShowAnswer,
    TryAgain,
    NextQuestion,
    SeeHowIDid,
    ShowOnMap,
    NewRound,
}

/// Returns `(question_row, round_row)` button slots for the current question state.
///
/// "Show me the answer" stays in the left slot where "Skip" sits, and "Try again"
/// sits to its right when offered so clicking "Try again" never slides "Show me
/// the answer" under the pointer. "5 new questions" keeps its own steady row below.
pub(crate) fn quiz_footer_rows(
    answered: bool,
    is_last: bool,
    second_try: Option<QuizSecondTry>,
) -> (Vec<QuizFooterButton>, Vec<QuizFooterButton>) {
    let question_row = if answered {
        vec![
            if is_last {
                QuizFooterButton::SeeHowIDid
            } else {
                QuizFooterButton::NextQuestion
            },
            QuizFooterButton::ShowOnMap,
        ]
    } else if let Some(second_try) = second_try {
        let mut row = vec![QuizFooterButton::ShowAnswer];
        if matches!(second_try, QuizSecondTry::Offered(_)) {
            row.push(QuizFooterButton::TryAgain);
        }
        row
    } else {
        vec![QuizFooterButton::Skip]
    };
    (question_row, vec![QuizFooterButton::NewRound])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_line_numbers_from_rehearse_explanations() {
        assert_eq!(
            extract_line_number(
                "`TourPanel` calls `fetchTour` on line 14 of ui/src/TourPanel.tsx."
            ),
            Some(14)
        );
        assert_eq!(
            extract_line_number("`Store.save` is written in src/store.rs, lines 28 to 41."),
            Some(28)
        );
        assert_eq!(
            extract_line_number("`run` in src/app.ts calls `load` (line 9)."),
            Some(9)
        );
        assert_eq!(extract_line_number("No line mentioned here."), None);
    }

    /// The quiz finds the line that proves an answer by reading it out of
    /// the explanation core writes. This fails if core words it so that
    /// the line can no longer be found.
    #[test]
    fn finds_the_line_in_every_explanation_core_writes_for_the_app() {
        use std::path::PathBuf;
        use und_core::store::Store;
        use und_core::{scan, ScanOptions};
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/typescript");
        let db_path = std::env::temp_dir().join(format!("und-quiz-line-{}.db", std::process::id()));
        scan(&ScanOptions {
            root: root.clone(),
            db_path: Some(db_path.clone()),
            force: true,
        })
        .unwrap();
        let graph = Store::open(&db_path).unwrap().load_graph().unwrap();
        let _ = std::fs::remove_file(&db_path);
        let index = GraphIndex::new(graph);
        let read = |file: &str| std::fs::read_to_string(root.join(file)).ok();
        let questions = index.rehearse_distinct_files(12, 3, &read);
        assert!(!questions.is_empty());
        let mut found = 0;
        for question in &questions {
            let says_a_line =
                question.explanation.contains(" line ") || question.explanation.contains(" lines ");
            if says_a_line {
                assert!(
                    extract_line_number(&question.explanation).is_some(),
                    "{}",
                    question.explanation
                );
                found += 1;
            }
        }
        assert!(found > 0, "no explanation names a line");
    }

    #[test]
    fn try_again_leaves_out_the_wrong_choice_and_keeps_the_letters() {
        // Before a pick: all four, A to D.
        assert_eq!(choices_shown(4, None), vec![0, 1, 2, 3]);
        // B was wrong: A, C and D are left, with their own letters.
        assert_eq!(choices_shown(4, Some(1)), vec![0, 2, 3]);
        assert_eq!(choices_shown(4, Some(0)), vec![1, 2, 3]);
        assert_eq!(choices_shown(4, Some(3)), vec![0, 1, 2]);
    }

    #[test]
    fn the_headline_says_when_an_answer_needed_a_second_try() {
        assert_eq!(
            answer_headline(Some(QuizQuestionOutcome::Correct(1)), "data loader"),
            "right, it's data loader"
        );
        assert_eq!(
            answer_headline(Some(QuizQuestionOutcome::SecondTry(1)), "data loader"),
            "right on the second try, it's data loader"
        );
        assert_eq!(
            answer_headline(Some(QuizQuestionOutcome::Wrong(2)), "data loader"),
            "not quite, it's data loader"
        );
    }

    #[test]
    fn the_end_screen_says_how_many_answers_needed_a_second_try() {
        assert_eq!(second_try_note(0), None);
        assert_eq!(
            second_try_note(1).as_deref(),
            Some("you got 1 more right on the second try")
        );
        assert_eq!(
            second_try_note(3).as_deref(),
            Some("you got 3 more right on the second try")
        );
    }

    #[test]
    fn the_end_screen_uses_plain_words() {
        assert_eq!(
            summary_headline(3, 5),
            "you got 3 of 5 right the first time"
        );
        let notes = [summary_note(5, 5), summary_note(3, 5), summary_note(1, 5)];
        assert_ne!(notes[0], notes[1]);
        assert_ne!(notes[1], notes[2]);
        // Words a beginner does not know, and points or streaks.
        let jargon = [
            "recall", "spatial", "lock in", "inspect", "score", "points", "streak",
        ];
        for note in notes {
            let lower = note.to_lowercase();
            for word in jargon {
                assert!(!lower.contains(word), "{note:?} has {word:?}");
            }
        }
    }

    #[test]
    fn cleans_backticks_without_banned_glyphs() {
        let cleaned = clean_prompt_text(
            "Which of these files does `ui/src/App.tsx` load with an `import` line?",
        );
        assert_eq!(
            cleaned,
            "Which of these files does ui/src/App.tsx load with an import line?"
        );
        assert!(!cleaned.contains('`'));
    }

    #[test]
    fn quiz_footer_slots_stay_steady_across_second_try_and_states() {
        let asking = quiz_footer_rows(false, false, None);
        let offered = quiz_footer_rows(false, false, Some(QuizSecondTry::Offered(0)));
        let trying = quiz_footer_rows(false, false, Some(QuizSecondTry::Trying(0)));
        let answered = quiz_footer_rows(true, false, None);
        let answered_last = quiz_footer_rows(true, true, None);

        assert_eq!(
            asking,
            (
                vec![QuizFooterButton::Skip],
                vec![QuizFooterButton::NewRound]
            )
        );
        assert_eq!(
            offered,
            (
                vec![QuizFooterButton::ShowAnswer, QuizFooterButton::TryAgain],
                vec![QuizFooterButton::NewRound],
            )
        );
        assert_eq!(
            trying,
            (
                vec![QuizFooterButton::ShowAnswer],
                vec![QuizFooterButton::NewRound],
            )
        );
        // After clicking "Try again", "Show me the answer" keeps slot 0 and
        // never slides into the slot where "Try again" (slot 1) just stood.
        assert_eq!(offered.0[0], trying.0[0]);
        assert_eq!(offered.0[1], QuizFooterButton::TryAgain);
        assert_eq!(trying.0.get(1), None);

        assert_eq!(
            answered,
            (
                vec![QuizFooterButton::NextQuestion, QuizFooterButton::ShowOnMap],
                vec![QuizFooterButton::NewRound],
            )
        );
        assert_eq!(
            answered_last,
            (
                vec![QuizFooterButton::SeeHowIDid, QuizFooterButton::ShowOnMap],
                vec![QuizFooterButton::NewRound],
            )
        );
    }
}
