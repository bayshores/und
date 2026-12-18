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
    ExplainRun, Polled, Start, Step,
};
use crate::canvas::parts_frame::{with_commas, ActionKey};
use crate::sound::{self, Moment};
use crate::theme::SpendRule;

/// How often the view reads the job's news.
const POLL_EVERY: Duration = Duration::from_millis(100);

/// Snapshot of every observable field on `ExplainRun` so poll loops can skip
/// empty 10 Hz `cx.notify()` redraws when no job events arrived.
#[derive(PartialEq, Eq)]
struct ExplainRunSnapshot {
    step: Step,
    features: Option<Vec<String>>,
    reading: Vec<String>,
    done: Vec<String>,
    used: usize,
}

fn explain_run_snapshot(run: &ExplainRun) -> ExplainRunSnapshot {
    ExplainRunSnapshot {
        step: run.step.clone(),
        features: run.features.clone(),
        reading: run.reading.clone(),
        done: run.done.clone(),
        used: run.used,
    }
}

fn running_agent_id(run: Option<&ExplainRun>) -> Option<String> {
    run.filter(|run| run.step == Step::Running)
        .map(|run| agent_id(&run.agent))
}

fn poll_has_changes(
    before: &Option<ExplainRunSnapshot>,
    after: &Option<ExplainRunSnapshot>,
    polled: &Polled,
) -> bool {
    polled.stored
        || polled.ended.is_some()
        || !polled.gone.is_empty()
        || polled.said.is_some()
        || before != after
}

fn stop_and_clear(slot: &mut Option<ExplainRun>) {
    if let Some(run) = slot.as_mut() {
        run.stop();
    }
    *slot = None;
}

fn finish_poll_feedback(polled: &Polled, agent: &str, cx: &mut Context<ShellWindow>) -> bool {
    match &polled.ended {
        Some(Ended::Features) | Some(Ended::Lesson(_)) | Some(Ended::Change(_)) => {
            sound::play(Moment::AgentDone)
        }
        Some(Ended::Failed) => sound::play(Moment::Error),
        Some(Ended::Stopped) => {}
        None if polled.stored => sound::play(Moment::Answer),
        None => {}
    }
    if let Some(ended) = &polled.ended {
        if !matches!(ended, Ended::Stopped) {
            cx.global_mut::<ThemeStore>().set_last_agent(agent);
        }
        return false;
    }
    true
}

fn allow_explain_if_ask_once(run: Option<&ExplainRun>, cx: &mut Context<ShellWindow>) {
    if cx.global::<ThemeStore>().settings.spend == SpendRule::AskOncePerProject {
        if let Some(run) = run {
            let (root, agent) = (run.root.clone(), run.agent.clone());
            cx.global_mut::<ThemeStore>().allow_explain(&root, &agent);
        }
    }
}

impl ShellWindow {
    /// Returns the open project's root only when its map belongs to this user
    /// (agents never write into a foreign map someone else made).
    fn writable_project_root(&self) -> Option<PathBuf> {
        let proj = self.project.as_ref()?;
        if proj.foreign
            || self
                .parts
                .picture(&proj.root)
                .is_some_and(|picture| picture.foreign)
        {
            return None;
        }
        Some(proj.root.clone())
    }

    /// Resolves the configured agent and whether to start immediately (vs offer)
    /// for an Explain run on `root`.
    fn resolve_explain_start(
        &self,
        root: &Path,
        cx: &Context<Self>,
    ) -> Option<(und_core::agents::AgentCommand, bool)> {
        let found = agent_view::found_agents(cx).unwrap_or(&[]).to_vec();
        match start_for(&cx.global::<ThemeStore>().settings, &found, root) {
            Start::Nothing => None,
            Start::Offer(agent) => Some((agent, false)),
            Start::Run(agent) => Some((agent, true)),
        }
    }

    /// Spawns the shared 100 ms background poll loop for an active `ExplainRun`.
    fn spawn_explain_poll(
        &self,
        cx: &mut Context<Self>,
        poll: fn(&mut Self, &mut Context<Self>) -> bool,
    ) {
        cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(POLL_EVERY).await;
            let going = this.update(cx, poll).unwrap_or(false);
            if !going {
                break;
            }
        })
        .detach();
    }

    /// Way 1 on a project with no stored features: the offer, or the run
    /// at once, as the person's settings say. `false` when there is no
    /// agent to run, so way 1 does what it did before.
    pub(super) fn begin_explain(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(root) = self.writable_project_root() else {
            return false;
        };
        let Some((agent, at_once)) = self.resolve_explain_start(&root, cx) else {
            return false;
        };
        self.parts
            .begin_explain(ExplainRun::offer(&root, None, agent));
        if at_once {
            self.start_explain(cx);
        }
        cx.notify();
        true
    }

    /// "Explain this file" from a block's code tray: offers the agent (or
    /// starts it right away, as the person's settings say) for the open
    /// file's lesson. `false` when there is no agent to run or no eligible
    /// open file.
    pub(super) fn begin_lesson_explain(&mut self, cx: &mut Context<Self>) -> bool {
        if self.parts.file_key() != Some(ActionKey::ExplainFile) {
            return false;
        }
        let Some(root) = self.project.as_ref().map(|proj| proj.root.clone()) else {
            return false;
        };
        let Some(path) = self.parts.open_block_path().map(str::to_string) else {
            return false;
        };
        let Some((agent, at_once)) = self.resolve_explain_start(&root, cx) else {
            return false;
        };
        if !self
            .parts
            .begin_lesson_explain(ExplainRun::offer_lesson(&root, None, path, agent))
        {
            return false;
        }
        if at_once {
            self.start_lesson_explain(cx);
        }
        cx.notify();
        true
    }

    /// "Explain this change" from the Changes tab: offers the agent (or starts
    /// it right away, as the person's settings say) to summarize the current
    /// diff and explain each hunk. `false` when the map is foreign, no agent
    /// is configured, there are no changed hunks, an explanation is already
    /// stored, or a change run is already active.
    pub(super) fn begin_change_explain(&mut self, cx: &mut Context<Self>) -> bool {
        if self.change_run.is_some() {
            return false;
        }
        let Some(proj) = self.project.as_ref() else {
            return false;
        };
        if proj.foreign || proj.changes.explanation.is_some() {
            return false;
        }
        let Some(impact) = proj.changes.impact.as_ref() else {
            return false;
        };
        let parts = und_core::impact::changed_parts(impact, &proj.index);
        if parts.is_empty() {
            return false;
        }
        let root = proj.root.clone();
        let since = proj.changes.since.clone();
        let diff_hash = proj
            .changes
            .diff_hash
            .clone()
            .unwrap_or_else(|| und_core::explain::change_hash(&parts));
        let Some((agent, at_once)) = self.resolve_explain_start(&root, cx) else {
            return false;
        };
        self.change_run = Some(ExplainRun::offer_change(&root, None, Some(since), agent));
        self.change_run_hash = Some(diff_hash);
        if at_once {
            self.start_change_explain(cx);
        }
        cx.notify();
        true
    }

    /// Accepts the change-explanation offer on the Changes tab ("Explain it").
    pub(super) fn confirm_change_explain(&mut self, cx: &mut Context<Self>) {
        allow_explain_if_ask_once(self.change_run.as_ref(), cx);
        self.start_change_explain(cx);
    }

    /// Retries a failed change-explanation run ("Try again").
    pub(super) fn retry_change_explain(&mut self, cx: &mut Context<Self>) {
        self.start_change_explain(cx);
    }

    /// Dismisses a change-explanation offer or failed row ("Not now").
    pub(super) fn dismiss_change_explain(&mut self, cx: &mut Context<Self>) {
        stop_and_clear(&mut self.change_run);
        self.change_run_hash = None;
        cx.notify();
    }

    /// Stops a running change-explanation agent ("Stop").
    pub(super) fn stop_change_explain_run(&mut self, cx: &mut Context<Self>) {
        if let Some(run) = self.change_run.as_mut() {
            run.stop();
        }
        cx.notify();
    }

    /// Starts updating the out-of-date features shown on board B6
    /// (`Job::update`). `false` when nothing is out of date, a run is
    /// already going, or the map is foreign.
    pub(super) fn start_update(&mut self, cx: &mut Context<Self>) -> bool {
        if self.parts.explain.is_some() {
            return false;
        }
        let Some(root) = self.writable_project_root() else {
            return false;
        };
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
        if self.parts.explain.is_some() {
            return false;
        }
        let Some(root) = self.writable_project_root() else {
            return false;
        };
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
        let found = agent_view::found_agents(cx).unwrap_or(&[]);
        let chosen = crate::theme::chosen_agent(&cx.global::<ThemeStore>().settings, found);
        if let Some(run) = self
            .parts
            .explain
            .as_mut()
            .filter(|run| run.step != Step::Running && !run.is_recipe())
        {
            let is_update = run.is_update();
            match chosen.clone() {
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
        if let Some(run) = self
            .parts
            .lesson_run
            .as_mut()
            .filter(|run| run.step != Step::Running)
        {
            match chosen.clone() {
                Some(agent) => run.change_agent(agent),
                None => {
                    self.parts.end_lesson_explain();
                }
            }
        }
        if let Some(run) = self
            .change_run
            .as_mut()
            .filter(|run| run.step != Step::Running)
        {
            match chosen {
                Some(agent) => run.change_agent(agent),
                None => {
                    self.change_run = None;
                    self.change_run_hash = None;
                }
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
        self.spawn_explain_poll(cx, Self::poll_explain);
        cx.notify();
    }

    /// Runs the file-lesson agent, and reads its news until the run ends.
    fn start_lesson_explain(&mut self, cx: &mut Context<Self>) {
        let Some(run) = self.parts.lesson_run.as_mut() else {
            return;
        };
        if !run.start() {
            cx.notify();
            return;
        }
        self.spawn_explain_poll(cx, Self::poll_lesson_explain);
        cx.notify();
    }

    /// Runs the change-explanation agent, and reads its news until the run ends.
    fn start_change_explain(&mut self, cx: &mut Context<Self>) {
        let Some(run) = self.change_run.as_mut() else {
            return;
        };
        if !run.start() {
            cx.notify();
            return;
        }
        self.spawn_explain_poll(cx, Self::poll_change_explain);
        cx.notify();
    }

    /// Reads the run's news into the picture. `false` once there is
    /// nothing more to read.
    fn poll_explain(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(proj) = self.project.as_ref() else {
            return false;
        };
        let (index, name) = (Arc::clone(&proj.index), proj.name.clone());
        let Some(agent) = running_agent_id(self.parts.explain.as_ref()) else {
            return false;
        };
        let was_recipe = self
            .parts
            .explain
            .as_ref()
            .is_some_and(ExplainRun::is_recipe);
        let before = self.parts.explain.as_ref().map(explain_run_snapshot);
        let polled = self.parts.poll_explain(&index, &name);
        let after = self.parts.explain.as_ref().map(explain_run_snapshot);
        let changed = poll_has_changes(&before, &after, &polled);
        if polled.stored || polled.ended.is_some() {
            self.sync_recent_explain_progress(cx);
            let on_story = self
                .project
                .as_ref()
                .is_some_and(|p| p.active_tab == ActiveTab::Story);
            if polled.ended.is_some() || on_story {
                self.refresh_story_from_store(cx);
            } else {
                self.story_dirty = true;
            }
            // If Quiz hasn't had any user answers yet, mark it uninitialized so
            // opening Quiz picks up concept-aware explained questions.
            if let Some(proj) = self.project.as_mut() {
                if proj.quiz.outcomes.iter().all(Option::is_none) {
                    proj.quiz.initialized = false;
                }
            }
        }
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
        if changed {
            self.sync_make_yours_run(&polled, was_recipe, recipe_error, cx);
            cx.notify();
        }
        finish_poll_feedback(&polled, &agent, cx)
    }

    /// Reads the file-lesson run's news. `false` once there is nothing more
    /// to read.
    fn poll_lesson_explain(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(proj) = self.project.as_ref() else {
            return false;
        };
        let index = Arc::clone(&proj.index);
        let Some(agent) = running_agent_id(self.parts.lesson_run.as_ref()) else {
            return false;
        };
        let before = self.parts.lesson_run.as_ref().map(explain_run_snapshot);
        let polled = self.parts.poll_lesson(&index);
        let after = self.parts.lesson_run.as_ref().map(explain_run_snapshot);
        if poll_has_changes(&before, &after, &polled) {
            cx.notify();
        }
        finish_poll_feedback(&polled, &agent, cx)
    }

    /// Reads the change-explanation run's news. `false` once there is nothing
    /// more to read.
    fn poll_change_explain(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(agent) = running_agent_id(self.change_run.as_ref()) else {
            return false;
        };
        let before = self.change_run.as_ref().map(explain_run_snapshot);
        let Some(polled) = self.change_run.as_mut().map(ExplainRun::poll) else {
            return false;
        };
        let after = self.change_run.as_ref().map(explain_run_snapshot);
        if poll_has_changes(&before, &after, &polled) {
            cx.notify();
        }
        let going = finish_poll_feedback(&polled, &agent, cx);
        match polled.ended {
            Some(Ended::Change(explanation)) => {
                if let Some(proj) = self.project.as_mut() {
                    if proj.changes.diff_hash == self.change_run_hash {
                        proj.changes.explanation = Some(explanation);
                    }
                }
                self.change_run = None;
                self.change_run_hash = None;
            }
            Some(Ended::Stopped | Ended::Features | Ended::Lesson(_)) => {
                self.change_run = None;
                self.change_run_hash = None;
            }
            Some(Ended::Failed) | None => {}
        }
        going
    }

    /// The window closes: its agent stops, with everything it started,
    /// and the run's task folder goes as the run ends. Dropping the run
    /// sets its stop flag (`RunThread`), which `und_core::agents::run`
    /// reads.
    pub(super) fn stop_explain(&mut self) {
        stop_and_clear(&mut self.parts.explain);
        stop_and_clear(&mut self.parts.lesson_run);
        stop_and_clear(&mut self.change_run);
        self.change_run_hash = None;
    }

    /// A key of the run's row.
    pub(super) fn run_explain_action(&mut self, key: ActionKey, cx: &mut Context<Self>) {
        let is_lesson = self.parts.explain.is_none() && self.parts.lesson_run.is_some();
        match key {
            ActionKey::Explain => {
                let active = if is_lesson {
                    self.parts.lesson_run.as_ref()
                } else {
                    self.parts.explain.as_ref()
                };
                allow_explain_if_ask_once(active, cx);
                if is_lesson {
                    self.start_lesson_explain(cx);
                } else {
                    self.start_explain(cx);
                }
            }
            ActionKey::TryAgain => {
                if is_lesson {
                    self.start_lesson_explain(cx);
                } else {
                    self.start_explain(cx);
                }
            }
            ActionKey::NotNow | ActionKey::ShowExact => {
                if is_lesson {
                    self.parts.end_lesson_explain();
                } else {
                    self.parts.end_explain();
                }
            }
            ActionKey::OtherAgent => self.open_agent_screen(cx),
            ActionKey::Stop => {
                if is_lesson {
                    if let Some(run) = self.parts.lesson_run.as_mut() {
                        run.stop();
                    }
                } else if let Some(run) = self.parts.explain.as_mut() {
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

        let subline_text: Option<&'static str> = match &run.step {
            Step::Offer => {
                Some("finds features, writes the story, and describes key files in one pass")
            }
            Step::Running if run.saves_progress() => {
                Some(crate::canvas::parts_features::RUNNING_SAVED_NOTE)
            }
            Step::Running | Step::Failed(_) => None,
        };
        let top = div()
            .id("building-explain-headline")
            .debug_selector(|| "building-explain-headline".to_string())
            .absolute()
            .top(px(28.0))
            .left(px(36.0))
            .right(px(36.0))
            .max_w(px(720.0))
            .flex()
            .flex_col()
            .gap(px(4.0))
            .child(
                div()
                    .font_family(FONT_UI_FAMILY)
                    .text_size(px(26.0))
                    .line_height(px(32.5))
                    .font_weight(FontWeight::BOLD)
                    .text_color(rgb(headline_color))
                    .child(headline),
            )
            .children(subline_text.map(|note| {
                div()
                    .id("building-explain-subline")
                    .debug_selector(|| "building-explain-subline".to_string())
                    .font_family(FONT_UI_FAMILY)
                    .text_size(px(16.0))
                    .line_height(px(22.0))
                    .font_weight(FontWeight::NORMAL)
                    .text_color(rgb(theme.text_muted))
                    .child(note)
            }))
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
                let note = if run.estimate > 0 {
                    let estimate = with_commas(run.estimate);
                    let prefix = format!("{} reads it, about ", run.agent_name);
                    let num_start = prefix.len();
                    let num_end = num_start + estimate.len();
                    let text = format!("{prefix}{estimate} tokens");
                    StyledText::new(text).with_highlights(vec![(num_start..num_end, bold_number)])
                } else {
                    StyledText::new(format!("{} reads it in one pass", run.agent_name))
                };
                row = row
                    .child(action_button(
                        "explain-run-btn",
                        "Explain this project",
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
