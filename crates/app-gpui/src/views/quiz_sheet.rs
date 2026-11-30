//! Docked 440px right-hand Click-on-Map Quiz sheet matching `M89pYu.png`.
//!
//! Pairs with `TerritoryCanvas` in Quiz mode so beginners can answer by
//! clicking one of the 4 highlighted files directly on the map, clicking
//! choice buttons A through D in the sheet, or pressing keys 1-4 / A-D.
//! Every answered question reveals a real syntax-highlighted `Proof in your
//! code` block with aligned plain-English line glosses.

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
use und_core::rehearse::Question;
use und_core::view::GraphIndex;

use crate::anim::{ease_out_anim, SHEET_TRANSITION_MS};
use crate::assets::{FONT_MONO_FAMILY, FONT_UI_FAMILY};
use crate::canvas::territory::{icon_for_card, icon_tint};
use crate::state::{resolve_node_file_id, QuizQuestionOutcome, QuizSessionSlot};
use crate::syntax::{highlight_source, HighlightedDocument, HighlightedLine};
use crate::theme::{ThemeMode, ThemeTokens};

pub type QuizUnitAction = Rc<dyn Fn(&mut Window, &mut gpui::App)>;
pub type QuizChoiceAction = Rc<dyn Fn(usize, &mut Window, &mut gpui::App)>;
pub type QuizOpenFileAction = Rc<dyn Fn(String, &mut Window, &mut gpui::App)>;

/// Callbacks emitted by the docked Quiz sheet.
pub struct QuizSheetActions {
    pub on_pick_choice: QuizChoiceAction,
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

/// Renders the docked 440px right-hand Quiz sheet.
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
        render_answered_body(
            is_correct.unwrap_or(false),
            &right_role,
            &explanation_clean,
            proof.as_ref(),
            theme,
        )
    } else {
        render_choices_body(
            props.index,
            question,
            theme,
            Rc::clone(&actions.on_pick_choice),
        )
    };

    let on_next = Rc::clone(&actions.on_next);
    let on_skip = Rc::clone(&actions.on_skip);
    let on_restart = Rc::clone(&actions.on_restart);
    let on_open_map = Rc::clone(&actions.on_open_in_map);

    let footer = if answered {
        div()
            .flex_shrink_0()
            .px(px(22.0))
            .py(px(16.0))
            .bg(rgb(theme.surface_sheet))
            .border_t_1()
            .border_color(rgba(theme.border_subtle))
            .flex()
            .flex_col()
            .gap(px(9.0))
            .child(
                div()
                    .id("quiz-next-question-btn")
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
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(theme.primary_cta_text))
                    .on_click(move |_: &ClickEvent, window, cx| on_next(window, cx))
                    .child(if is_last {
                        "See results"
                    } else {
                        "Next question"
                    }),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(
                        div()
                            .id("quiz-open-map-btn")
                            .flex_1()
                            .h(px(34.0))
                            .rounded(px(9.0))
                            .bg(rgb(theme.surface_primary))
                            .border_1()
                            .border_color(rgba(theme.border_subtle))
                            .cursor_pointer()
                            .flex()
                            .items_center()
                            .justify_center()
                            .font_family(FONT_UI_FAMILY)
                            .text_size(px(12.5))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(theme.text_primary))
                            .hover(|s| {
                                s.bg(rgb(theme.surface_elevated))
                                    .border_color(rgba(theme.border_strong))
                            })
                            .on_click(move |_: &ClickEvent, window, cx| {
                                on_open_map(open_target.clone(), window, cx);
                            })
                            .child("Open in Map"),
                    )
                    .child(
                        div()
                            .id("quiz-new-round-btn")
                            .flex_1()
                            .h(px(34.0))
                            .rounded(px(9.0))
                            .bg(rgb(theme.surface_primary))
                            .border_1()
                            .border_color(rgba(theme.border_subtle))
                            .cursor_pointer()
                            .flex()
                            .items_center()
                            .justify_center()
                            .font_family(FONT_UI_FAMILY)
                            .text_size(px(12.5))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(theme.text_primary))
                            .hover(|s| {
                                s.bg(rgb(theme.surface_elevated))
                                    .border_color(rgba(theme.border_strong))
                            })
                            .on_click(move |_: &ClickEvent, window, cx| on_restart(window, cx))
                            .child("New 5 questions"),
                    ),
            )
    } else {
        div()
            .flex_shrink_0()
            .px(px(22.0))
            .py(px(16.0))
            .bg(rgb(theme.surface_sheet))
            .border_t_1()
            .border_color(rgba(theme.border_subtle))
            .flex()
            .items_center()
            .gap(px(8.0))
            .child(
                div()
                    .id("quiz-skip-btn")
                    .flex_1()
                    .h(px(36.0))
                    .rounded(px(9.0))
                    .bg(rgb(theme.surface_primary))
                    .border_1()
                    .border_color(rgba(theme.border_subtle))
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .justify_center()
                    .font_family(FONT_UI_FAMILY)
                    .text_size(px(12.5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(theme.text_primary))
                    .hover(|s| {
                        s.bg(rgb(theme.surface_elevated))
                            .border_color(rgba(theme.border_strong))
                    })
                    .on_click(move |_: &ClickEvent, window, cx| on_skip(window, cx))
                    .child("Skip"),
            )
            .child(
                div()
                    .id("quiz-new-round-btn")
                    .flex_1()
                    .h(px(36.0))
                    .rounded(px(9.0))
                    .bg(rgb(theme.surface_primary))
                    .border_1()
                    .border_color(rgba(theme.border_subtle))
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .justify_center()
                    .font_family(FONT_UI_FAMILY)
                    .text_size(px(12.5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(theme.text_primary))
                    .hover(|s| {
                        s.bg(rgb(theme.surface_elevated))
                            .border_color(rgba(theme.border_strong))
                    })
                    .on_click(move |_: &ClickEvent, window, cx| on_restart(window, cx))
                    .child("New 5 questions"),
            )
    };

    let q_idx = props.quiz.question_index;
    let answered_flag = usize::from(answered);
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
        .w(px(440.0))
        .flex_shrink_0()
        .h_full()
        .bg(rgb(theme.surface_sheet))
        .border_l_1()
        .border_color(rgba(theme.border_subtle))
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

/// Renders the top `Question X of N` counter and 5 machined horizontal progress bars.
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
        .justify_between()
        .gap(px(12.0))
        .child(
            div()
                .font_family(FONT_UI_FAMILY)
                .text_size(px(12.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(theme.text_muted))
                .child(format!(
                    "Question {} of {}",
                    question_index + 1,
                    total_questions
                )),
        )
        .child(div().flex().items_center().gap(px(5.0)).children(bars))
        .into_any_element()
}

/// Renders the 4 clickable choices (A through D) before the user answers.
fn render_choices_body(
    index: &GraphIndex,
    question: &Question,
    theme: &ThemeTokens,
    on_pick: QuizChoiceAction,
) -> AnyElement {
    const LETTERS: [&str; 4] = ["A", "B", "C", "D"];

    let rows = question
        .choices
        .iter()
        .enumerate()
        .map(|(idx, choice)| {
            let letter = LETTERS.get(idx).copied().unwrap_or("?");
            let file_id = choice
                .file
                .clone()
                .or_else(|| resolve_node_file_id(index, &choice.id))
                .unwrap_or_else(|| choice.id.clone());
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
                        .font_weight(FontWeight::SEMIBOLD)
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
                                .font_weight(FontWeight::SEMIBOLD)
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

    div()
        .flex()
        .flex_col()
        .gap(px(10.0))
        .child(
            div()
                .font_family(FONT_UI_FAMILY)
                .text_size(px(12.5))
                .text_color(rgb(theme.text_secondary))
                .child("Click a highlighted file on the map, or choose below."),
        )
        .child(div().flex().flex_col().gap(px(8.0)).children(rows))
        .into_any_element()
}

/// Renders the post-answer confirmation card and inline syntax-highlighted code proof.
fn render_answered_body(
    is_correct: bool,
    right_role: &str,
    explanation: &str,
    proof: Option<&QuizCodeProof>,
    theme: &ThemeTokens,
) -> AnyElement {
    let feedback_headline = if is_correct {
        format!("Correct. {right_role} is the proven match.")
    } else {
        format!("Not quite. The proven answer is {right_role}.")
    };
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
                        .font_weight(FontWeight::SEMIBOLD)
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
                            FontWeight::SEMIBOLD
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
                        .child("Proof in your code"),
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
    let summary_note = if quiz.score == quiz.total_questions {
        "Every link matched the real source code on your first try."
    } else if quiz.score * 2 >= quiz.total_questions {
        "Solid spatial recall. Click any row below to inspect its full connections on the Map."
    } else {
        "Each answer showed the exact line in your code. Try another round to lock in the layout."
    };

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
                                .font_weight(FontWeight::SEMIBOLD)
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
        .w(px(440.0))
        .flex_shrink_0()
        .h_full()
        .bg(rgb(theme.surface_sheet))
        .border_l_1()
        .border_color(rgba(theme.border_subtle))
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
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(rgb(theme.text_muted))
                                .child("Round complete"),
                        )
                        .child(
                            div()
                                .font_family(FONT_UI_FAMILY)
                                .text_size(px(22.0))
                                .font_weight(FontWeight::BOLD)
                                .text_color(rgb(theme.text_primary))
                                .child(format!(
                                    "Score: {} of {}",
                                    quiz.score, quiz.total_questions
                                )),
                        )
                        .child(
                            div()
                                .font_family(FONT_UI_FAMILY)
                                .text_size(px(13.0))
                                .line_height(px(19.0))
                                .text_color(rgb(theme.text_secondary))
                                .child(summary_note),
                        ),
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
            div()
                .flex_shrink_0()
                .px(px(22.0))
                .py(px(16.0))
                .bg(rgb(theme.surface_sheet))
                .border_t_1()
                .border_color(rgba(theme.border_subtle))
                .flex()
                .flex_col()
                .gap(px(8.0))
                .child(
                    div()
                        .id("quiz-play-again-btn")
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
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(theme.primary_cta_text))
                        .on_click(move |_: &ClickEvent, window, cx| on_restart(window, cx))
                        .child("Play again"),
                )
                .child(
                    div()
                        .id("quiz-back-map-btn")
                        .w_full()
                        .h(px(34.0))
                        .rounded(px(9.0))
                        .bg(rgb(theme.surface_primary))
                        .border_1()
                        .border_color(rgba(theme.border_subtle))
                        .cursor_pointer()
                        .flex()
                        .items_center()
                        .justify_center()
                        .font_family(FONT_UI_FAMILY)
                        .text_size(px(12.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(theme.text_primary))
                        .hover(|s| {
                            s.bg(rgb(theme.surface_elevated))
                                .border_color(rgba(theme.border_strong))
                        })
                        .on_click(move |_: &ClickEvent, window, cx| on_back(window, cx))
                        .child("Back to Map"),
                ),
        )
        .into_any_element()
}

/// Renders a clean fallback sheet when a tiny repository has fewer than 4 linked files.
fn render_empty_quiz_sheet(theme: &ThemeTokens, on_back: QuizUnitAction) -> AnyElement {
    div()
        .id("docked-quiz-empty-sheet")
        .w(px(440.0))
        .flex_shrink_0()
        .h_full()
        .bg(rgb(theme.surface_sheet))
        .border_l_1()
        .border_color(rgba(theme.border_subtle))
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
                        .child("Not enough linked files for a quiz yet"),
                )
                .child(
                    div()
                        .font_family(FONT_UI_FAMILY)
                        .text_size(px(13.0))
                        .line_height(px(20.0))
                        .text_color(rgb(theme.text_secondary))
                        .child(
                            "Active recall needs at least 4 distinct connected files so every question has real code proof and fair choices.",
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
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(theme.primary_cta_text))
                .on_click(move |_: &ClickEvent, window, cx| on_back(window, cx))
                .child("Back to Map"),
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

/// Formats the titlebar subtitle while on the Quiz tab (`Quiz: ui/src (3 of 5)`).
pub fn quiz_titlebar_subtitle(quiz: &QuizSessionSlot, folder_display: &str) -> String {
    if quiz.total_questions == 0 {
        format!("Quiz: {folder_display}")
    } else if quiz.finished {
        format!(
            "Quiz: {folder_display} ({} of {} right)",
            quiz.score, quiz.total_questions
        )
    } else {
        format!(
            "Quiz: {folder_display} ({} of {})",
            quiz.question_index + 1,
            quiz.total_questions
        )
    }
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

    #[test]
    fn cleans_backticks_without_banned_glyphs() {
        let cleaned = clean_prompt_text("Which of these files does `ui/src/App.tsx` import?");
        assert_eq!(cleaned, "Which of these files does ui/src/App.tsx import?");
        assert!(!cleaned.contains('`'));
    }

    #[test]
    fn titlebar_subtitle_tracks_progress_and_completion() {
        let mut slot = QuizSessionSlot {
            total_questions: 5,
            question_index: 2,
            score: 2,
            finished: false,
            ..QuizSessionSlot::default()
        };
        assert_eq!(
            quiz_titlebar_subtitle(&slot, "ui/src"),
            "Quiz: ui/src (3 of 5)"
        );
        slot.finished = true;
        slot.score = 4;
        assert_eq!(
            quiz_titlebar_subtitle(&slot, "ui/src"),
            "Quiz: ui/src (4 of 5 right)"
        );
    }
}
