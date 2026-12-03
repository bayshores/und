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
        let found = agent_view::found_agents(cx).unwrap_or(&[]);
        match crate::theme::chosen_agent(&cx.global::<ThemeStore>().settings, found) {
            Some(agent) => run.change_agent(agent),
            // "no agent" now: no offer, no failed run, nothing spent.
            None => {
                self.parts.end_explain();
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
}
