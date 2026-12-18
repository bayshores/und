//! Code-verified freeform Ask bar: floating Liquid Glass Q&A over the bespoke
//! 3D scene on Map and Story.
//!
//! Questions run asynchronously through the user's configured coding agent via
//! `und_core::explain::ask_task_with_root` and are validated against the exact
//! code map with `parse_and_check_ask` before rendering or saving.

use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use gpui::prelude::FluentBuilder;
use gpui::{
    div, px, rgb, rgba, AnimationExt, AnyElement, ClickEvent, FocusHandle, FontWeight,
    InteractiveElement, IntoElement, KeyDownEvent, MouseButton, ParentElement, SharedString,
    StatefulInteractiveElement, Styled, Window,
};
use und_core::explain::{AskAnchor, AskAnswer, Explained};
use und_core::plain::truncate_ellipsis;
use und_core::view::GraphIndex;

use crate::anim::{ease_out_anim, lerp, POPOVER_CLOSE_MS, POPOVER_TRANSITION_MS};
use crate::assets::{FONT_MONO_FAMILY, FONT_UI_FAMILY};
use crate::canvas::overview::{StoryBeatKind, StoryStop};
use crate::platform;
use crate::theme::ThemeTokens;
use crate::views::glass::{
    glass_chip, glass_floating_sheet, glass_pill, GlassPillStyle, PILL_HEIGHT_ACTION,
    PILL_HEIGHT_SWITCH, PILL_HEIGHT_TOOLBAR,
};

pub type AskSimpleAction = Rc<dyn Fn(&mut Window, &mut gpui::App)>;
pub type AskKeyAction = Rc<dyn Fn(&KeyDownEvent, &mut Window, &mut gpui::App)>;
pub type AskAnchorAction = Rc<dyn Fn(AskAnchor, &mut Window, &mut gpui::App)>;
pub type AskIndexAction = Rc<dyn Fn(usize, &mut Window, &mut gpui::App)>;
pub type AskStringAction = Rc<dyn Fn(String, &mut Window, &mut gpui::App)>;

/// Clickable starter questions shown when Ask opens with an empty input.
pub const ASK_QUICK_SUGGESTIONS: [&str; 2] = [
    "what does this project do?",
    "walk me through the main flow",
];

/// Returns a sensible pre-filled Ask question ONLY for real explained feature
/// chapters; returns `None` (empty input + contextual placeholder & quick chips)
/// on structural, overview, or summary beats so Ask never asks nonsense like
/// `"how does explain it in 30 seconds work?"`.
pub fn smart_story_ask_seed(stop: &StoryStop, is_last_step: bool) -> Option<String> {
    if is_last_step
        || stop.beat_kind != StoryBeatKind::FeatureChapter
        || !stop.is_explained
        || stop.feature_keys.is_empty()
    {
        return None;
    }
    let clean = stop.title.trim();
    if clean.is_empty() {
        return None;
    }
    Some(format!("how does {} work?", clean.to_ascii_lowercase()))
}

/// Mutually exclusive status of the floating Ask bar.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum AskStatus {
    #[default]
    Idle,
    Loading {
        agent_name: String,
    },
    NoAgent,
    Error(String),
}

/// Per-window state for the floating code-verified Ask bar.
#[derive(Clone, Debug)]
pub struct AskBarState {
    pub open: bool,
    pub query: String,
    pub status: AskStatus,
    pub active_answer: Option<AskAnswer>,
    pub history: Vec<AskAnswer>,
    pub active_stage: Option<usize>,
    pub generation: u64,
    pub cancel: Arc<AtomicBool>,
}

impl Default for AskBarState {
    fn default() -> Self {
        Self {
            open: false,
            query: String::new(),
            status: AskStatus::Idle,
            active_answer: None,
            history: Vec::new(),
            active_stage: None,
            generation: 0,
            cancel: Arc::new(AtomicBool::new(false)),
        }
    }
}

impl AskBarState {
    /// Marks an agent question as in-flight, clearing any previous error or notice.
    pub fn set_loading(&mut self, agent_name: impl Into<String>) {
        self.status = AskStatus::Loading {
            agent_name: agent_name.into(),
        };
    }

    /// Shows the inline "turn on a coding agent in settings" notice.
    pub fn set_no_agent(&mut self) {
        self.status = AskStatus::NoAgent;
    }

    /// Shows an inline error message and clears any loading or notice state.
    pub fn set_error(&mut self, msg: String) {
        self.status = AskStatus::Error(msg);
    }

    /// Clears an active error message without disturbing an in-flight request.
    pub fn clear_error(&mut self) {
        if matches!(self.status, AskStatus::Error(_)) {
            self.status = AskStatus::Idle;
        }
    }

    /// Returns true while a question is actively running through an agent.
    pub fn is_loading(&self) -> bool {
        matches!(self.status, AskStatus::Loading { .. })
    }

    /// Returns true when the inline no-agent notice should be shown.
    pub fn is_no_agent(&self) -> bool {
        matches!(self.status, AskStatus::NoAgent)
    }

    /// Returns the active error message, if any.
    pub fn error(&self) -> Option<&str> {
        match &self.status {
            AskStatus::Error(msg) => Some(msg.as_str()),
            _ => None,
        }
    }

    fn loading_agent_name(&self) -> Option<&str> {
        match &self.status {
            AskStatus::Loading { agent_name } if !agent_name.is_empty() => {
                Some(agent_name.as_str())
            }
            _ => None,
        }
    }

    /// Cancels any in-flight agent question and bumps the generation counter.
    pub fn cancel_running(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
        self.cancel = Arc::new(AtomicBool::new(false));
        if matches!(self.status, AskStatus::Loading { .. }) {
            self.status = AskStatus::Idle;
        }
        self.generation = self.generation.wrapping_add(1);
    }

    /// Resets per-project Ask state when switching projects or returning to Welcome.
    pub fn reset_for_project(&mut self, history: Vec<AskAnswer>) {
        self.cancel_running();
        self.open = false;
        self.query.clear();
        self.status = AskStatus::Idle;
        self.active_answer = None;
        self.active_stage = None;
        self.history = history;
    }

    /// Opens the Ask bar, optionally pre-seeding a question prompt.
    /// Passing `None` or an empty seed clears any stale query so structural
    /// overview beats open cleanly with contextual placeholder + quick chips.
    pub fn open_with_seed(&mut self, seed: Option<&str>) {
        self.open = true;
        if !self.is_loading() {
            self.status = AskStatus::Idle;
        }
        match seed.map(str::trim).filter(|s| !s.is_empty()) {
            Some(prompt) => self.query = prompt.to_string(),
            None => self.query.clear(),
        }
    }

    /// Records a newly validated answer as active and prepends it to history.
    pub fn set_answer(&mut self, answer: AskAnswer) {
        self.status = AskStatus::Idle;
        self.active_stage = (!answer.stages.is_empty()).then_some(0);
        let q_lower = answer.question.to_ascii_lowercase();
        self.history
            .retain(|existing| existing.question.to_ascii_lowercase() != q_lower);
        self.history.insert(0, answer.clone());
        self.history.truncate(20);
        self.active_answer = Some(answer);
    }

    /// Selects a previously saved answer from `history`.
    pub fn select_history(&mut self, idx: usize) {
        if let Some(answer) = self.history.get(idx).cloned() {
            self.query = answer.question.clone();
            if !self.is_loading() {
                self.status = AskStatus::Idle;
            }
            self.active_stage = (!answer.stages.is_empty()).then_some(0);
            self.active_answer = Some(answer);
        }
    }

    /// Pushes one character into the Ask input.
    pub fn push_char(&mut self, ch: char) {
        if self.query.chars().count() < 260 {
            self.query.push(ch);
            if !self.is_loading() {
                self.status = AskStatus::Idle;
            }
        }
    }

    /// Deletes the last character from the Ask input.
    pub fn pop_char(&mut self) -> bool {
        self.clear_error();
        self.query.pop().is_some()
    }
}

pub struct AskBarProps<'a> {
    pub state: &'a AskBarState,
    pub focus_handle: &'a FocusHandle,
    pub index: &'a GraphIndex,
    pub explained: Option<&'a Explained>,
    pub project_name: &'a str,
    pub open_gen: u64,
    pub closing: bool,
    pub theme: &'a ThemeTokens,
}

pub struct AskBarActions {
    pub on_close: AskSimpleAction,
    pub on_submit: AskSimpleAction,
    pub on_stop: AskSimpleAction,
    pub on_key_down: AskKeyAction,
    pub on_click_anchor: AskAnchorAction,
    pub on_walk_answer: AskSimpleAction,
    pub on_show_code: AskSimpleAction,
    pub on_select_history: AskIndexAction,
    pub on_pick_suggestion: AskStringAction,
    pub on_open_agent_settings: AskSimpleAction,
}

/// Compact Liquid Glass `"Ask"` pill rendered on Map & Story when the bar is closed.
pub fn render_ask_trigger(theme: &ThemeTokens, on_open: AskSimpleAction) -> AnyElement {
    glass_pill(
        "ask-bar-trigger-btn",
        "Ask",
        GlassPillStyle::Quiet,
        PILL_HEIGHT_TOOLBAR,
        theme.canvas_bg,
        theme,
    )
    .debug_selector(|| "ask-bar-trigger-btn".to_string())
    .px(px(14.0))
    .font_weight(FontWeight::MEDIUM)
    .on_click(move |_: &ClickEvent, window, cx| {
        on_open(window, cx);
    })
    .into_any_element()
}

/// Formats a verified `AskAnchor` into a concise human-readable chip label.
pub fn format_anchor_label(
    anchor: &AskAnchor,
    index: &GraphIndex,
    explained: Option<&Explained>,
) -> String {
    if let Some(node_id) = anchor.node.as_deref() {
        let short = if let Some(idx) = index.node_index(node_id) {
            let node = &index.nodes()[idx];
            if !node.name.is_empty() {
                node.name.clone()
            } else {
                node_id.rsplit('/').next().unwrap_or(node_id).to_string()
            }
        } else {
            node_id
                .rsplit('#')
                .next()
                .unwrap_or(node_id)
                .rsplit('/')
                .next()
                .unwrap_or(node_id)
                .to_string()
        };
        return match anchor.line {
            Some(line) if line > 0 => format!("{short}:{line}"),
            _ => short,
        };
    }
    if let Some(key) = anchor.feature.as_deref() {
        if let Some(feat) = explained.and_then(|e| e.features.iter().find(|f| f.key == key)) {
            return feat.name.to_lowercase();
        }
        return key.replace('-', " ");
    }
    "code".to_string()
}

/// Renders the floating Liquid Glass Ask bar and verified answer card.
pub fn render_ask_bar(props: AskBarProps<'_>, actions: AskBarActions) -> AnyElement {
    let theme = props.theme;
    let state = props.state;

    let input_row = render_input_row(&props, &actions);
    let quick_chips_row = render_quick_chips_row(state, &actions.on_pick_suggestion, theme);
    let thinking_row = render_thinking_row(state, theme);
    let no_agent_row = render_no_agent_row(state, &actions.on_open_agent_settings, theme);
    let error_row = render_error_row(state, theme);
    let answer_section = state
        .active_answer
        .as_ref()
        .map(|answer| render_answer_section(answer, &props, &actions));
    let history_strip = render_history_strip(state, &actions.on_select_history, theme);

    let card = glass_floating_sheet("ask-bar-card", "ask-bar-card", 460.0, 14.0, theme)
        .on_mouse_down(MouseButton::Left, |_, _, cx| {
            cx.stop_propagation();
        })
        .child(
            div()
                .relative()
                .w_full()
                .p(px(12.0))
                .flex()
                .flex_col()
                .gap(px(8.0))
                .child(input_row)
                .children(quick_chips_row)
                .children(thinking_row)
                .children(no_agent_row)
                .children(error_row)
                .children(answer_section)
                .children(history_strip),
        );

    if platform::reduce_motion_enabled() {
        return card.into_any_element();
    }

    if props.closing {
        let anim_id = SharedString::from(format!("ask-bar-close-{}", props.open_gen));
        card.with_animation(anim_id, ease_out_anim(POPOVER_CLOSE_MS), |el, t| {
            el.left(px(lerp(0.0, 14.0, t)))
                .top(px(lerp(0.0, -6.0, t)))
                .opacity((1.0 - t).max(0.0))
        })
        .into_any_element()
    } else {
        let anim_id = SharedString::from(format!("ask-bar-open-{}", props.open_gen));
        card.with_animation(anim_id, ease_out_anim(POPOVER_TRANSITION_MS), |el, t| {
            el.left(px(lerp(14.0, 0.0, t)))
                .top(px(lerp(-6.0, 0.0, t)))
                .opacity(t)
        })
        .into_any_element()
    }
}

fn render_input_row(props: &AskBarProps<'_>, actions: &AskBarActions) -> gpui::Div {
    let theme = props.theme;
    let state = props.state;
    let on_close = actions.on_close.clone();
    let on_submit = actions.on_submit.clone();
    let on_stop = actions.on_stop.clone();
    let on_key_down = actions.on_key_down.clone();

    let placeholder = {
        let proj = props.project_name.trim();
        if proj.is_empty() {
            "ask anything about this project…".to_string()
        } else {
            format!("ask anything about {proj}…")
        }
    };

    let input_box = div()
        .id("ask-bar-input")
        .debug_selector(|| "ask-bar-input".to_string())
        .track_focus(props.focus_handle)
        .on_key_down(move |event: &KeyDownEvent, window, cx| {
            on_key_down(event, window, cx);
        })
        .on_mouse_down(MouseButton::Left, {
            let focus = props.focus_handle.clone();
            move |_, window, cx| {
                cx.stop_propagation();
                window.focus(&focus);
            }
        })
        .relative()
        .flex_1()
        .min_w_0()
        .h(px(PILL_HEIGHT_ACTION))
        .px(px(11.0))
        .rounded(px(10.0))
        .bg(rgb(theme.surface_primary))
        .border_1()
        .border_color(rgba(theme.border_subtle))
        .flex()
        .items_center()
        .overflow_hidden()
        .child(if state.query.is_empty() {
            div()
                .min_w_0()
                .truncate()
                .font_family(FONT_UI_FAMILY)
                .text_size(px(12.5))
                .text_color(rgb(theme.text_muted))
                .child(placeholder)
        } else {
            div()
                .min_w_0()
                .truncate()
                .font_family(FONT_UI_FAMILY)
                .text_size(px(12.5))
                .text_color(rgb(theme.text_primary))
                .child(state.query.clone())
        });

    let primary_btn = if state.is_loading() {
        glass_pill(
            "ask-bar-stop-btn",
            "Stop",
            GlassPillStyle::Quiet,
            PILL_HEIGHT_ACTION,
            theme.surface_sheet,
            theme,
        )
        .debug_selector(|| "ask-bar-stop-btn".to_string())
        .px(px(12.0))
        .font_weight(FontWeight::MEDIUM)
        .on_click(move |_: &ClickEvent, window, cx| {
            on_stop(window, cx);
        })
    } else {
        glass_pill(
            "ask-bar-submit-btn",
            "Ask",
            GlassPillStyle::Main,
            PILL_HEIGHT_ACTION,
            theme.surface_sheet,
            theme,
        )
        .debug_selector(|| "ask-bar-submit-btn".to_string())
        .px(px(13.0))
        .font_weight(FontWeight::MEDIUM)
        .on_click(move |_: &ClickEvent, window, cx| {
            on_submit(window, cx);
        })
    };

    let close_btn = glass_pill(
        "ask-bar-close-btn",
        "Close",
        GlassPillStyle::Quiet,
        PILL_HEIGHT_ACTION,
        theme.surface_sheet,
        theme,
    )
    .debug_selector(|| "ask-bar-close-btn".to_string())
    .px(px(10.0))
    .on_click(move |_: &ClickEvent, window, cx| {
        on_close(window, cx);
    });

    div()
        .w_full()
        .flex()
        .items_center()
        .gap(px(6.0))
        .child(input_box)
        .child(primary_btn)
        .child(close_btn)
}

fn render_thinking_row(state: &AskBarState, theme: &ThemeTokens) -> Option<gpui::Div> {
    state.is_loading().then(|| {
        let label = match state.loading_agent_name() {
            Some(name) => format!("checking the code with {name}…"),
            None => "checking the code…".to_string(),
        };
        div()
            .debug_selector(|| "ask-bar-thinking".to_string())
            .w_full()
            .px(px(4.0))
            .font_family(FONT_UI_FAMILY)
            .text_size(px(12.5))
            .text_color(rgb(theme.accent_outgoing))
            .child(label)
    })
}

fn render_no_agent_row(
    state: &AskBarState,
    on_open_agent_settings: &AskSimpleAction,
    theme: &ThemeTokens,
) -> Option<gpui::Div> {
    state.is_no_agent().then(|| {
        let on_settings = on_open_agent_settings.clone();
        div()
            .debug_selector(|| "ask-bar-no-agent".to_string())
            .w_full()
            .p(px(10.0))
            .rounded(px(10.0))
            .bg(rgb(theme.surface_primary))
            .flex()
            .flex_col()
            .gap(px(8.0))
            .child(
                div()
                    .font_family(FONT_UI_FAMILY)
                    .text_size(px(12.5))
                    .line_height(px(18.0))
                    .text_color(rgb(theme.text_secondary))
                    .child("turn on a coding agent in settings to ask questions about the code"),
            )
            .child(
                div().flex().items_center().justify_start().child(
                    glass_pill(
                        "ask-bar-open-settings-btn",
                        "Open AI settings",
                        GlassPillStyle::Chosen,
                        28.0,
                        theme.surface_primary,
                        theme,
                    )
                    .debug_selector(|| "ask-bar-open-settings-btn".to_string())
                    .px(px(11.0))
                    .font_weight(FontWeight::MEDIUM)
                    .on_click(move |_: &ClickEvent, window, cx| {
                        on_settings(window, cx);
                    }),
                ),
            )
    })
}

fn render_error_row(state: &AskBarState, theme: &ThemeTokens) -> Option<gpui::Div> {
    state.error().map(|err| {
        div()
            .debug_selector(|| "ask-bar-error".to_string())
            .w_full()
            .px(px(4.0))
            .font_family(FONT_UI_FAMILY)
            .text_size(px(12.0))
            .line_height(px(17.0))
            .text_color(rgb(theme.accent_claim))
            .child(err.to_string())
    })
}

fn render_answer_section(
    answer: &AskAnswer,
    props: &AskBarProps<'_>,
    actions: &AskBarActions,
) -> gpui::Div {
    let theme = props.theme;
    let anchor_chips: Vec<AnyElement> = answer
        .anchors
        .iter()
        .take(5)
        .enumerate()
        .map(|(idx, anchor)| {
            let label = format_anchor_label(anchor, props.index, props.explained);
            let anchor_clone = anchor.clone();
            let on_click = actions.on_click_anchor.clone();
            glass_chip(
                SharedString::from(format!("ask-anchor-chip-{idx}")),
                24.0,
                8.0,
                rgb(theme.surface_primary).into(),
                rgb(theme.surface_elevated).into(),
                None,
                theme,
            )
            .debug_selector(move || format!("ask-anchor-chip-{idx}"))
            .child(
                div()
                    .relative()
                    .font_family(FONT_MONO_FAMILY)
                    .text_size(px(11.0))
                    .text_color(rgb(theme.accent_outgoing))
                    .child(label),
            )
            .on_click(move |_: &ClickEvent, window, cx| {
                on_click(anchor_clone.clone(), window, cx);
            })
            .into_any_element()
        })
        .collect();

    let has_walkable =
        !answer.stages.is_empty() || answer.anchors.iter().any(|a| a.feature.is_some());
    let has_code_anchor = answer.anchors.iter().any(|a| a.node.is_some());

    let mut footer_btns: Vec<AnyElement> = Vec::new();
    if has_walkable {
        let on_walk = actions.on_walk_answer.clone();
        footer_btns.push(
            glass_pill(
                "ask-walk-btn",
                "Walk this",
                GlassPillStyle::Chosen,
                28.0,
                theme.surface_sheet,
                theme,
            )
            .debug_selector(|| "ask-walk-btn".to_string())
            .px(px(11.0))
            .font_weight(FontWeight::MEDIUM)
            .on_click(move |_: &ClickEvent, window, cx| {
                on_walk(window, cx);
            })
            .into_any_element(),
        );
    }
    if has_code_anchor {
        let on_code = actions.on_show_code.clone();
        footer_btns.push(
            glass_pill(
                "ask-show-code-btn",
                "Show code",
                GlassPillStyle::Quiet,
                28.0,
                theme.surface_sheet,
                theme,
            )
            .debug_selector(|| "ask-show-code-btn".to_string())
            .px(px(11.0))
            .on_click(move |_: &ClickEvent, window, cx| {
                on_code(window, cx);
            })
            .into_any_element(),
        );
    }

    let stages_preview = (!answer.stages.is_empty()).then(|| {
        let rows: Vec<AnyElement> = answer
            .stages
            .iter()
            .take(4)
            .enumerate()
            .map(|(i, stage)| {
                div()
                    .w_full()
                    .flex()
                    .items_start()
                    .gap(px(6.0))
                    .child(
                        div()
                            .font_family(FONT_MONO_FAMILY)
                            .text_size(px(11.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(theme.accent_outgoing))
                            .child(format!("{}.", i + 1)),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .font_family(FONT_UI_FAMILY)
                            .text_size(px(12.0))
                            .line_height(px(17.0))
                            .text_color(rgb(theme.text_secondary))
                            .child(format!("{}: {}", stage.title, stage.summary)),
                    )
                    .into_any_element()
            })
            .collect();
        div()
            .w_full()
            .pt(px(4.0))
            .flex()
            .flex_col()
            .gap(px(4.0))
            .children(rows)
    });

    div()
        .debug_selector(|| "ask-bar-answer".to_string())
        .w_full()
        .pt(px(8.0))
        .border_t_1()
        .border_color(rgba(theme.border_subtle))
        .flex()
        .flex_col()
        .gap(px(8.0))
        .child(
            div()
                .font_family(FONT_UI_FAMILY)
                .text_size(px(13.0))
                .line_height(px(19.0))
                .text_color(rgb(theme.text_primary))
                .child(answer.answer.clone()),
        )
        .children(stages_preview)
        .when(!anchor_chips.is_empty(), |el| {
            el.child(
                div()
                    .w_full()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(5.0))
                    .children(anchor_chips),
            )
        })
        .when(!footer_btns.is_empty(), |el| {
            el.child(
                div()
                    .w_full()
                    .pt(px(2.0))
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .children(footer_btns),
            )
        })
}

fn render_history_strip(
    state: &AskBarState,
    on_select_history: &AskIndexAction,
    theme: &ThemeTokens,
) -> Option<gpui::Div> {
    (!state.history.is_empty()).then(|| {
        let chips: Vec<AnyElement> = state
            .history
            .iter()
            .take(4)
            .enumerate()
            .map(|(idx, item)| {
                let on_pick = on_select_history.clone();
                let label = truncate_ellipsis(&item.question, 30);
                div()
                    .id(SharedString::from(format!("ask-history-{idx}")))
                    .debug_selector(move || format!("ask-history-{idx}"))
                    .h(px(22.0))
                    .px(px(8.0))
                    .rounded_full()
                    .bg(rgb(theme.surface_primary))
                    .hover(|s| s.bg(rgb(theme.surface_elevated)))
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .font_family(FONT_UI_FAMILY)
                    .text_size(px(11.0))
                    .text_color(rgb(theme.text_secondary))
                    .child(label)
                    .on_click(move |_: &ClickEvent, window, cx| {
                        on_pick(idx, window, cx);
                    })
                    .into_any_element()
            })
            .collect();
        div()
            .w_full()
            .pt(px(6.0))
            .border_t_1()
            .border_color(rgba(theme.border_subtle))
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(5.0))
            .children(chips)
    })
}

fn render_quick_chips_row(
    state: &AskBarState,
    on_pick_suggestion: &AskStringAction,
    theme: &ThemeTokens,
) -> Option<gpui::Div> {
    (state.query.is_empty()
        && state.active_answer.is_none()
        && !state.is_loading()
        && !state.is_no_agent())
    .then(|| {
        let chips: Vec<AnyElement> = ASK_QUICK_SUGGESTIONS
            .iter()
            .enumerate()
            .map(|(idx, &prompt)| {
                let on_pick = on_pick_suggestion.clone();
                glass_chip(
                    SharedString::from(format!("ask-quick-chip-{idx}")),
                    PILL_HEIGHT_SWITCH,
                    10.0,
                    rgba(theme.control_bg).into(),
                    rgba(theme.control_hover_bg).into(),
                    Some(theme.text_primary),
                    theme,
                )
                .debug_selector(move || format!("ask-quick-chip-{idx}"))
                .font_family(FONT_UI_FAMILY)
                .text_size(px(11.5))
                .text_color(rgb(theme.text_secondary))
                .child(div().relative().whitespace_nowrap().child(prompt))
                .on_click(move |_: &ClickEvent, window, cx| {
                    on_pick(prompt.to_string(), window, cx);
                })
                .into_any_element()
            })
            .collect();
        div()
            .debug_selector(|| "ask-quick-chips".to_string())
            .w_full()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(6.0))
            .children(chips)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ask_bar_state_tracks_query_and_pins_history_without_duplicates() {
        let mut state = AskBarState::default();
        state.open_with_seed(Some("how does auth work?"));
        assert!(state.open);
        assert_eq!(state.query, "how does auth work?");

        let answer1 = AskAnswer {
            question: "how does auth work?".to_string(),
            answer: "requests check the session cookie first".to_string(),
            anchors: vec![AskAnchor {
                feature: Some("auth".to_string()),
                node: Some("src/auth.ts#verify".to_string()),
                line: Some(12),
            }],
            stages: Vec::new(),
            created_at: 100,
        };
        state.set_answer(answer1.clone());
        assert_eq!(state.history.len(), 1);
        assert_eq!(state.active_answer, Some(answer1));

        // Re-asking the same question replaces instead of duplicating.
        let answer2 = AskAnswer {
            question: "How Does Auth Work?".to_string(),
            answer: "updated verified answer".to_string(),
            anchors: Vec::new(),
            stages: Vec::new(),
            created_at: 200,
        };
        state.set_answer(answer2);
        assert_eq!(state.history.len(), 1);
        assert_eq!(
            state.active_answer.as_ref().unwrap().answer,
            "updated verified answer"
        );

        // Opening with None clears any previous seed cleanly.
        state.open_with_seed(None);
        assert!(state.open);
        assert!(state.query.is_empty());
    }

    #[test]
    fn ask_status_transitions_stay_mutually_exclusive() {
        let mut state = AskBarState::default();
        assert_eq!(state.status, AskStatus::Idle);
        assert!(!state.is_loading());
        assert!(!state.is_no_agent());
        assert_eq!(state.error(), None);

        state.set_no_agent();
        assert!(state.is_no_agent());
        assert!(!state.is_loading());
        assert_eq!(state.error(), None);

        state.set_error("bad query".to_string());
        assert_eq!(state.error(), Some("bad query"));
        assert!(!state.is_no_agent());

        state.clear_error();
        assert_eq!(state.status, AskStatus::Idle);

        state.set_loading("Claude Code");
        assert!(state.is_loading());
        assert_eq!(state.loading_agent_name(), Some("Claude Code"));

        // clear_error must not clobber an in-flight request.
        state.clear_error();
        assert!(state.is_loading());

        state.cancel_running();
        assert_eq!(state.status, AskStatus::Idle);
        assert_eq!(state.generation, 1);
    }

    #[test]
    fn smart_story_ask_seed_skips_structural_beats_and_seeds_real_feature_chapters() {
        let make_stop = |index: usize,
                         beat_kind: StoryBeatKind,
                         title: &str,
                         explained: bool,
                         feats: &[&str]| StoryStop {
            index,
            title: title.to_string(),
            short_subtitle: String::new(),
            explanation: String::new(),
            highlighted_files: Vec::new(),
            key_files: Vec::new(),
            feature_keys: feats.iter().map(|s| (*s).to_string()).collect(),
            is_explained: explained,
            beat_kind,
        };

        // Beat 0 overview beat must open empty even when explained has a lead feature key.
        assert_eq!(
            smart_story_ask_seed(
                &make_stop(
                    0,
                    StoryBeatKind::Overview,
                    "what this project is",
                    true,
                    &["upload"],
                ),
                false,
            ),
            None
        );
        // Final summary beat must NEVER pre-fill "how does explain it in 30 seconds work?".
        assert_eq!(
            smart_story_ask_seed(
                &make_stop(
                    5,
                    StoryBeatKind::Summary,
                    "explain it in 30 seconds",
                    true,
                    &["upload"],
                ),
                true,
            ),
            None
        );
        assert_eq!(
            smart_story_ask_seed(
                &make_stop(
                    5,
                    StoryBeatKind::Summary,
                    "explain it in 30 seconds",
                    false,
                    &[],
                ),
                true,
            ),
            None
        );
        // Unexplained structural beats open empty.
        assert_eq!(
            smart_story_ask_seed(
                &make_stop(
                    1,
                    StoryBeatKind::Structural,
                    "what it's made of",
                    false,
                    &[]
                ),
                false,
            ),
            None
        );
        // Real explained feature chapter gets a crisp contextual seed.
        assert_eq!(
            smart_story_ask_seed(
                &make_stop(
                    2,
                    StoryBeatKind::FeatureChapter,
                    "uploading a video",
                    true,
                    &["upload-video"],
                ),
                false,
            ),
            Some("how does uploading a video work?".to_string())
        );
    }
}
