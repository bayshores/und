//! Way 1 for a project no agent explained yet (boards B1 and B2 of
//! `docs/und-guide.pen`): the offer on the exact picture, the run of the
//! person's agent on a thread of its own, and the picture filling in as
//! the job tells how far it has come (`canvas::parts_explain`).

use super::*;
use crate::canvas::parts_explain::{agent_id, start_for, Ended, ExplainRun, Start, Step};
use crate::canvas::parts_frame::ActionKey;
use crate::sound::{self, Moment};
use crate::theme::SpendRule;

/// How often the view reads the job's news.
const POLL_EVERY: Duration = Duration::from_millis(100);

impl ShellWindow {
    /// Way 1 on a project with the exact picture and no stored features:
    /// the offer, or the run at once, as the person's settings say.
    /// `false` when there is no agent to run, so way 1 does what it did
    /// before.
    pub(super) fn begin_explain(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(root) = self.project.as_ref().map(|proj| proj.root.clone()) else {
            return false;
        };
        // No agent writes into a map someone else made: the picture offers
        // to start fresh instead.
        if self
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
        let found = agent_view::found_agents(cx).unwrap_or(&[]).to_vec();
        let start = start_for(&cx.global::<ThemeStore>().settings, &found, &root);
        let (agent, at_once) = match start {
            Start::Nothing => return false,
            Start::Offer(agent) => (agent, false),
            Start::Run(agent) => (agent, true),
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
        let found = agent_view::found_agents(cx).unwrap_or(&[]).to_vec();
        let start = start_for(&cx.global::<ThemeStore>().settings, &found, &root);
        let (agent, at_once) = match start {
            Start::Nothing => return false,
            Start::Offer(agent) => (agent, false),
            Start::Run(agent) => (agent, true),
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
        let allow = cx.global::<ThemeStore>().settings.spend == SpendRule::AskOncePerProject;
        if let Some(run) = self.change_run.as_ref().filter(|_| allow) {
            let (root, agent) = (run.root.clone(), run.agent.clone());
            cx.global_mut::<ThemeStore>().allow_explain(&root, &agent);
        }
        self.start_change_explain(cx);
    }

    /// Retries a failed change-explanation run ("Try again").
    pub(super) fn retry_change_explain(&mut self, cx: &mut Context<Self>) {
        self.start_change_explain(cx);
    }

    /// Dismisses a change-explanation offer or failed row ("Not now").
    pub(super) fn dismiss_change_explain(&mut self, cx: &mut Context<Self>) {
        if let Some(run) = self.change_run.as_mut() {
            run.stop();
        }
        self.change_run = None;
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
            .filter(|run| run.step != Step::Running)
        {
            match chosen.clone() {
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
    fn start_explain(&mut self, cx: &mut Context<Self>) {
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

    /// Runs the file-lesson agent, and reads its news until the run ends.
    fn start_lesson_explain(&mut self, cx: &mut Context<Self>) {
        let Some(run) = self.parts.lesson_run.as_mut() else {
            return;
        };
        if !run.start() {
            cx.notify();
            return;
        }
        cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(POLL_EVERY).await;
            let going = this
                .update(cx, |view, cx| view.poll_lesson_explain(cx))
                .unwrap_or(false);
            if !going {
                break;
            }
        })
        .detach();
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
        cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(POLL_EVERY).await;
            let going = this
                .update(cx, |view, cx| view.poll_change_explain(cx))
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
        let polled = self.parts.poll_explain(&index, &name);
        // The token count moves between the events that store too.
        cx.notify();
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
                cx.global_mut::<ThemeStore>().set_last_agent(&agent);
            }
            return false;
        }
        true
    }

    /// Reads the file-lesson run's news. `false` once there is nothing more
    /// to read.
    fn poll_lesson_explain(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(proj) = self.project.as_ref() else {
            return false;
        };
        let index = Arc::clone(&proj.index);
        let Some(agent) = self
            .parts
            .lesson_run
            .as_ref()
            .filter(|run| run.step == Step::Running)
            .map(|run| agent_id(&run.agent))
        else {
            return false;
        };
        let polled = self.parts.poll_lesson(&index);
        cx.notify();
        match &polled.ended {
            Some(Ended::Lesson(_)) => sound::play(Moment::AgentDone),
            Some(Ended::Failed) => sound::play(Moment::Error),
            Some(Ended::Stopped) | Some(Ended::Features) | Some(Ended::Change(_)) => {}
            None if polled.stored => sound::play(Moment::Answer),
            None => {}
        }
        if let Some(ended) = &polled.ended {
            if !matches!(ended, Ended::Stopped) {
                cx.global_mut::<ThemeStore>().set_last_agent(&agent);
            }
            return false;
        }
        true
    }

    /// Reads the change-explanation run's news. `false` once there is nothing
    /// more to read.
    fn poll_change_explain(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(agent) = self
            .change_run
            .as_ref()
            .filter(|run| run.step == Step::Running)
            .map(|run| agent_id(&run.agent))
        else {
            return false;
        };
        let Some(polled) = self.change_run.as_mut().map(ExplainRun::poll) else {
            return false;
        };
        cx.notify();
        match polled.ended {
            Some(Ended::Change(explanation)) => {
                sound::play(Moment::AgentDone);
                cx.global_mut::<ThemeStore>().set_last_agent(&agent);
                if let Some(proj) = self.project.as_mut() {
                    if proj.changes.diff_hash == self.change_run_hash {
                        proj.changes.explanation = Some(explanation);
                    }
                }
                self.change_run = None;
                self.change_run_hash = None;
                return false;
            }
            Some(Ended::Stopped) => {
                self.change_run = None;
                self.change_run_hash = None;
                return false;
            }
            Some(Ended::Failed) => {
                sound::play(Moment::Error);
                cx.global_mut::<ThemeStore>().set_last_agent(&agent);
                return false;
            }
            Some(Ended::Features) | Some(Ended::Lesson(_)) => {
                self.change_run = None;
                self.change_run_hash = None;
                return false;
            }
            None if polled.stored => sound::play(Moment::Answer),
            None => {}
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
        if let Some(run) = self.parts.lesson_run.as_mut() {
            run.stop();
        }
        self.parts.lesson_run = None;
        if let Some(run) = self.change_run.as_mut() {
            run.stop();
        }
        self.change_run = None;
        self.change_run_hash = None;
    }

    /// A key of the run's row.
    pub(super) fn run_explain_action(&mut self, key: ActionKey, cx: &mut Context<Self>) {
        let is_lesson = self.parts.explain.is_none() && self.parts.lesson_run.is_some();
        match key {
            ActionKey::Explain => {
                let allow =
                    cx.global::<ThemeStore>().settings.spend == SpendRule::AskOncePerProject;
                let active = if is_lesson {
                    self.parts.lesson_run.as_ref()
                } else {
                    self.parts.explain.as_ref()
                };
                if let Some(run) = active.filter(|_| allow) {
                    let (root, agent) = (run.root.clone(), run.agent.clone());
                    cx.global_mut::<ThemeStore>().allow_explain(&root, &agent);
                }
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
}
