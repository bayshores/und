//! Way 1 for a project no agent explained yet (boards B1 and B2 of
//! `docs/und-guide.pen`): the offer on the exact picture or on the
//! building, the run of the person's agent on a thread of its own, and
//! the picture filling in as the job tells how far it has come
//! (`canvas::parts_explain`).

use gpui::{HighlightStyle, StyledText};

use super::*;
use crate::canvas::parts::FeatureKey;
use crate::canvas::parts_explain::{
    agent_id, continue_estimate_for, should_auto_update, start_for, update_estimate_for, Ended,
    ExplainRun, Start, Step,
};
use crate::canvas::parts_frame::{with_commas, ActionKey};
use crate::sound::{self, Moment};
use crate::theme::SpendRule;

/// How often the view reads the job's news.
const POLL_EVERY: Duration = Duration::from_millis(100);

impl ShellWindow {
    /// Way 1 on a project with no stored features: the offer, or the run
    /// at once, as the person's settings say. `false` when there is no
    /// agent to run, so way 1 does what it did before.
    pub(super) fn begin_explain(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(proj) = self.project.as_ref() else {
            return false;
        };
        let root = proj.root.clone();
        // No agent writes into a map someone else made: the picture offers
        // to start fresh instead.
        if proj.foreign
            || self
                .parts
                .picture(&root)
                .is_some_and(|picture| picture.foreign)
        {
            return false;
        }
        let found = agent_view::found_agents(cx).unwrap_or(&[]).to_vec();
        let start = start_for(&cx.global::<ThemeStore>().settings, &found, &root);
        let (agent, at_once) = match start {
            Start::Nothing => return false,
            Start::Offer(agent) => (agent, false),
            Start::Run(agent) => (agent, true),
        };
        self.parts
            .begin_explain(ExplainRun::offer(&root, None, agent));
        if at_once {
            self.start_explain(cx);
        }
        cx.notify();
        true
    }

    /// Starts updating the out-of-date features shown on board B6
    /// (`Job::update`). `false` when nothing is out of date, a run is
    /// already going, or the map is foreign.
    pub(super) fn start_update(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(proj) = self.project.as_ref() else {
            return false;
        };
        if self.parts.explain.is_some() {
            return false;
        }
        let root = proj.root.clone();
        if proj.foreign
            || self
                .parts
                .picture(&root)
                .is_some_and(|picture| picture.foreign)
        {
            return false;
        }
        let Some(out) = self.parts.active_out_of_date().cloned() else {
            return false;
        };
        let keys: Vec<String> = out.features.iter().map(|(key, _)| key.clone()).collect();
        let found = agent_view::found_agents(cx).unwrap_or(&[]).to_vec();
        let agent = crate::theme::chosen_agent(&cx.global::<ThemeStore>().settings, &found);
        let Some(agent) = agent else {
            // Only gone features (no stale feature to ask about): remove
            // them from B6 directly with zero agent calls.
            if keys.is_empty() && !out.gone.is_empty() {
                self.parts.acknowledge_gone(out.gone);
                self.show_features_again(false, cx);
                cx.notify();
                return true;
            }
            self.open_agent_screen(cx);
            return false;
        };
        let estimate = if keys.is_empty() {
            0
        } else {
            update_estimate_for(&root, None, Some(&agent), &keys) as usize
        };
        self.parts
            .begin_explain(ExplainRun::update(&root, None, agent, keys, estimate));
        self.start_explain(cx);
        true
    }

    /// Finishes only the missing task B ways after an earlier explain run
    /// stopped early (`Job::continue_ways`, issue #427). `false` when nothing
    /// is missing, a run is already going, no agent is chosen, or the map is
    /// foreign.
    pub(super) fn start_continue(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(proj) = self.project.as_ref() else {
            return false;
        };
        if self.parts.explain.is_some() {
            return false;
        }
        let root = proj.root.clone();
        if proj.foreign
            || self
                .parts
                .picture(&root)
                .is_some_and(|picture| picture.foreign)
        {
            return false;
        }
        let keys = self.parts.stopped_missing_ways().to_vec();
        if keys.is_empty() {
            return false;
        }
        let found = agent_view::found_agents(cx).unwrap_or(&[]).to_vec();
        let Some(agent) = crate::theme::chosen_agent(&cx.global::<ThemeStore>().settings, &found)
        else {
            return false;
        };
        let estimate = continue_estimate_for(&root, None, Some(&agent));
        self.parts.begin_explain(ExplainRun::continue_ways(
            &root, None, agent, keys, estimate,
        ));
        self.start_explain(cx);
        true
    }

    /// Under `SpendRule::GoAhead`, starts an update automatically when the
    /// person opens the picture by feature and no file was saved in the
    /// last 60 seconds.
    pub(super) fn maybe_auto_update(&mut self, cx: &mut Context<Self>) {
        let Some(out) = self.parts.active_out_of_date() else {
            return;
        };
        if self.parts.explain.is_some() {
            return;
        }
        let spend = cx.global::<ThemeStore>().settings.spend;
        let now_ms = self.auto_update_now_ms();
        if !should_auto_update(spend, now_ms, self.last_save_ms) {
            return;
        }
        let has_stale = !out.features.is_empty();
        let found = agent_view::found_agents(cx).unwrap_or(&[]);
        let has_agent =
            crate::theme::chosen_agent(&cx.global::<ThemeStore>().settings, found).is_some();
        if !has_stale || has_agent {
            self.start_update(cx);
        }
    }

    /// While the offer or a failed run shows, the agent chosen on the
    /// agent screen: the offer names the new one when the person comes
    /// back, and "try again" does not run the agent that failed.
    pub(super) fn refresh_offer(&mut self, cx: &mut Context<Self>) {
        let Some(run) = self
            .parts
            .explain
            .as_mut()
            .filter(|run| run.step != Step::Running)
        else {
            return;
        };
        let is_update = run.is_update();
        if run.is_recipe() {
            return;
        }
        let found = agent_view::found_agents(cx).unwrap_or(&[]);
        match crate::theme::chosen_agent(&cx.global::<ThemeStore>().settings, found) {
            Some(agent) if is_update => {
                if !run.same_agent(&agent) {
                    self.parts.end_explain();
                }
            }
            Some(agent) => run.change_agent(agent),
            // "no agent" now: no offer, no failed run, nothing spent.
            None => {
                self.parts.end_explain();
            }
        }
    }

    /// Runs the agent, and reads its news until the run ends.
    pub(super) fn start_explain(&mut self, cx: &mut Context<Self>) {
        let Some(run) = self.parts.explain.as_mut() else {
            return;
        };
        if !run.start() {
            cx.notify();
            return;
        }
        cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(POLL_EVERY).await;
            let going = this
                .update(cx, |view, cx| view.poll_explain(cx))
                .unwrap_or(false);
            if !going {
                break;
            }
        })
        .detach();
        cx.notify();
    }

    /// Reads the run's news into the picture. `false` once there is
    /// nothing more to read.
    fn poll_explain(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(proj) = self.project.as_ref() else {
            return false;
        };
        let (index, name) = (Arc::clone(&proj.index), proj.name.clone());
        let Some(agent) = self
            .parts
            .explain
            .as_ref()
            .filter(|run| run.step == Step::Running)
            .map(|run| agent_id(&run.agent))
        else {
            return false;
        };
        let was_recipe = self
            .parts
            .explain
            .as_ref()
            .is_some_and(ExplainRun::is_recipe);
        let polled = self.parts.poll_explain(&index, &name);
        let mut recipe_error = None;
        if was_recipe {
            if polled.ended == Some(Ended::Stopped) {
                self.parts.by_feature = Some(true);
            } else if polled.ended == Some(Ended::Failed) {
                recipe_error = self.parts.explain.take().and_then(|run| match run.step {
                    Step::Failed(error) => Some(error),
                    _ => None,
                });
            }
        }
        self.sync_make_yours_run(&polled, was_recipe, recipe_error, cx);
        // The token count moves between the events that store too.
        cx.notify();
        match polled.ended {
            Some(Ended::Features) => sound::play(Moment::AgentDone),
            Some(Ended::Failed) => sound::play(Moment::Error),
            Some(Ended::Stopped) => {}
            None if polled.stored => sound::play(Moment::Answer),
            None => {}
        }
        if let Some(ended) = polled.ended {
            if ended != Ended::Stopped {
                cx.global_mut::<ThemeStore>().set_last_agent(&agent);
            }
            return false;
        }
        true
    }

    /// The window closes: its agent stops, with everything it started,
    /// and the run's task folder goes as the run ends. Dropping the run
    /// sets its stop flag (`RunThread`), which `und_core::agents::run`
    /// reads.
    pub(super) fn stop_explain(&mut self) {
        if let Some(run) = self.parts.explain.as_mut() {
            run.stop();
        }
        self.parts.explain = None;
    }

    /// A key of the run's row.
    pub(super) fn run_explain_action(&mut self, key: ActionKey, cx: &mut Context<Self>) {
        match key {
            ActionKey::Explain => {
                let allow =
                    cx.global::<ThemeStore>().settings.spend == SpendRule::AskOncePerProject;
                if let Some(run) = self.parts.explain.as_ref().filter(|_| allow) {
                    let (root, agent) = (run.root.clone(), run.agent.clone());
                    cx.global_mut::<ThemeStore>().allow_explain(&root, &agent);
                }
                self.start_explain(cx);
            }
            ActionKey::TryAgain => self.start_explain(cx),
            ActionKey::NotNow | ActionKey::ShowExact => {
                self.parts.end_explain();
            }
            ActionKey::OtherAgent => self.open_agent_screen(cx),
            ActionKey::Stop => {
                if let Some(run) = self.parts.explain.as_mut() {
                    run.stop();
                }
            }
            _ => {}
        }
        cx.notify();
    }

    /// Keys while the agent is offered, at work, or failed on the building
    /// (before a parts picture exists). `true` when the key was handled.
    pub(super) fn building_explain_key(&mut self, key: &str, cx: &mut Context<Self>) -> bool {
        if self.catch_up.is_some() || self.shows_parts() {
            return false;
        }
        let Some(action) = self.parts.explain_key(key) else {
            return false;
        };
        if let FeatureKey::Press(action) = action {
            sound::play(action.sound());
            self.run_explain_action(action, cx);
        }
        true
    }

    /// Escape while the agent is offered, at work, or failed on the
    /// building. `true` when it was handled.
    pub(super) fn building_explain_escape(&mut self, cx: &mut Context<Self>) -> bool {
        let on_map = self
            .project
            .as_ref()
            .is_some_and(|proj| proj.active_tab == ActiveTab::Map);
        if !on_map || self.catch_up.is_some() || self.shows_parts() {
            return false;
        }
        if let Some(FeatureKey::Press(action)) = self.parts.explain_key("escape") {
            sound::play(action.sound());
            self.run_explain_action(action, cx);
            return true;
        }
        false
    }

    /// The B1 offer, B2 waiting-progress, or failure overlay over the
    /// building view until `JobEvent::FeaturesStored` loads the feature
    /// areas picture.
    pub(super) fn building_explain_overlay(
        &self,
        theme: &ThemeTokens,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let (Some(proj), Some(run)) = (self.project.as_ref(), self.parts.explain.as_ref()) else {
            return Vec::new();
        };
        let accent = HighlightStyle {
            color: Some(rgb(theme.accent_primary).into()),
            ..HighlightStyle::default()
        };
        let bold_number = HighlightStyle {
            color: Some(rgb(theme.text_primary).into()),
            font_weight: Some(FontWeight::BOLD),
            ..HighlightStyle::default()
        };

        let (headline, headline_color) = match &run.step {
            Step::Offer => {
                let files = und_core::overview::files_line(
                    proj.overview.code_files,
                    proj.overview.other_files,
                );
                let text = format!("{} has {files}", proj.name);
                let styled =
                    StyledText::new(text).with_highlights(vec![(0..proj.name.len(), accent)]);
                (styled, theme.text_primary)
            }
            Step::Running => {
                let text = format!(
                    "{} is reading your code to see what this project does",
                    run.agent_name
                );
                let styled =
                    StyledText::new(text).with_highlights(vec![(0..run.agent_name.len(), accent)]);
                (styled, theme.text_primary)
            }
            Step::Failed(error) => (StyledText::new(error.clone()), theme.accent_danger),
        };

        let top = div()
            .id("building-explain-headline")
            .debug_selector(|| "building-explain-headline".to_string())
            .absolute()
            .top(px(28.0))
            .left(px(36.0))
            .right(px(36.0))
            .max_w(px(720.0))
            .font_family(FONT_UI_FAMILY)
            .text_size(px(26.0))
            .line_height(px(32.5))
            .font_weight(FontWeight::BOLD)
            .text_color(rgb(headline_color))
            .child(headline)
            .into_any_element();

        let action_button = |id: &'static str,
                             words: &'static str,
                             key: &'static str,
                             main: bool,
                             action: ActionKey| {
            glass_button(
                id,
                words,
                key,
                main,
                theme,
                window,
                cx.listener(move |this, _: &ClickEvent, _, cx| {
                    sound::play(action.sound());
                    this.run_explain_action(action, cx);
                }),
            )
        };

        let tail = |styled: StyledText| {
            div()
                .font_family(FONT_UI_FAMILY)
                .text_size(px(16.0))
                .text_color(rgb(theme.text_muted))
                .mr(px(10.0))
                .child(styled)
        };

        let mut row = div()
            .id("building-explain-row")
            .debug_selector(|| "building-explain-row".to_string())
            .absolute()
            .bottom_0()
            .left_0()
            .right_0()
            .px(px(36.0))
            .pt(px(14.0))
            .pb(px(26.0))
            .bg(rgb(theme.canvas_bg))
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(12.0))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());

        match &run.step {
            Step::Offer => {
                let estimate = with_commas(run.estimate);
                let prefix = format!("{} reads it, about ", run.agent_name);
                let num_start = prefix.len();
                let num_end = num_start + estimate.len();
                let text = format!("{prefix}{estimate} tokens");
                let note =
                    StyledText::new(text).with_highlights(vec![(num_start..num_end, bold_number)]);
                row = row
                    .child(action_button(
                        "explain-run-btn",
                        "Explain it",
                        "Enter",
                        true,
                        ActionKey::Explain,
                    ))
                    .child(tail(note))
                    .child(action_button(
                        "explain-not-now-btn",
                        "Not now",
                        "Esc",
                        false,
                        ActionKey::NotNow,
                    ))
                    .child(action_button(
                        "explain-other-agent-btn",
                        "Other agent",
                        "A",
                        false,
                        ActionKey::OtherAgent,
                    ));
            }
            Step::Running => {
                let used = with_commas(run.used);
                let estimate = with_commas(run.estimate);
                let mid = " of about ";
                let est_start = used.len() + mid.len();
                let est_end = est_start + estimate.len();
                let text = format!("{used}{mid}{estimate} tokens used");
                let note = StyledText::new(text).with_highlights(vec![
                    (0..used.len(), bold_number),
                    (est_start..est_end, bold_number),
                ]);
                row = row
                    .child(action_button(
                        "explain-stop-btn",
                        "Stop",
                        "Esc",
                        false,
                        ActionKey::Stop,
                    ))
                    .child(tail(note));
            }
            Step::Failed(_) => {
                row = row
                    .child(action_button(
                        "explain-try-again-btn",
                        "Try again",
                        "Enter",
                        true,
                        ActionKey::TryAgain,
                    ))
                    .child(action_button(
                        "explain-show-map-btn",
                        "Not now",
                        "Esc",
                        false,
                        ActionKey::ShowExact,
                    ));
            }
        }

        vec![top, row.into_any_element()]
    }
}
