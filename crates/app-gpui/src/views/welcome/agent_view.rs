//! The screen that chooses the coding agent and when und may spend its
//! tokens (`canvas::agent_pick`): what its keys and clicks do, and the
//! settings they change. It covers the whole window below the title bar,
//! with or without an open project, until `Esc`.
//!
//! The agents on this computer are looked for once per app session, off
//! the main thread (`agents::detect_in`), and kept in the `FoundAgents`
//! global. Tests put their own list there, so no test looks for or starts
//! a real agent.

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};

use gpui::{canvas, Global};
use und_core::agent_status::{self, LiveMcpSession, McpConfigured};
use und_core::agents::{self, Found};

use super::*;
use crate::anim::button::{ButtonTracker, Ms};
use crate::canvas::agent_pick::{
    build_agent_pick, short_version, AgentHit, AgentInput, AgentKey, AgentRow, Cost, Current,
    Listed, Project, TypedLine, MOST_AGENTS, REFUSED_RELATIVE,
};
use crate::canvas::draw::shape::Pt;
use crate::canvas::parts_frame::PartsColors;
use crate::canvas::parts_paint::{paint_ops, WindowMeasure};
use crate::theme::{chosen_agent, AgentChoice, AppSettings, SpendRule};

/// The agents found on this computer: `None` while und still looks.
#[derive(Default)]
pub(crate) struct FoundAgents(pub(crate) Option<Vec<Found>>);

impl Global for FoundAgents {}

/// Non-blocking snapshot of Antigravity CLI presence, read-only MCP config
/// status, and fallback live MCP sessions (used when no project watch is open).
#[derive(Debug, Clone, Default)]
pub(crate) struct AgentEnvironment {
    pub(crate) antigravity_installed: bool,
    pub(crate) mcp_configured: McpConfigured,
    pub(crate) live_sessions: Vec<LiveMcpSession>,
    pub(crate) project_root: Option<PathBuf>,
}

impl Global for AgentEnvironment {}

/// Re-entrancy guard ensuring only one background agent detection runs at once.
static AGENTS_REFRESHING: AtomicBool = AtomicBool::new(false);

struct RefreshGuard;

impl Drop for RefreshGuard {
    fn drop(&mut self) {
        AGENTS_REFRESHING.store(false, Ordering::Release);
    }
}

/// `true` while a background agent re-check is currently in flight.
pub(crate) fn agents_refreshing() -> bool {
    AGENTS_REFRESHING.load(Ordering::Acquire)
}

/// Starts looking for agents, once per app session.
pub(crate) fn look_for_agents(cx: &mut App) {
    if cx.has_global::<FoundAgents>() {
        return;
    }
    cx.set_global(FoundAgents(None));
    cx.set_global(AgentEnvironment::default());
    refresh_agents(cx);
}

/// Re-checks installed coding agents, Antigravity CLI, read-only MCP configs,
/// and live MCP sessions off the main thread without restart.
pub(crate) fn refresh_agents(cx: &mut App) {
    let project_root = cx
        .try_global::<AgentEnvironment>()
        .and_then(|env| env.project_root.clone());
    refresh_agents_for_project(project_root, cx);
}

/// Like [`refresh_agents`], targeting a specific open project root for
/// project-local `.mcp.json` / `.codex/config.toml` and `project_match` checks.
pub(crate) fn refresh_agents_for_project(project_root: Option<PathBuf>, cx: &mut App) {
    if !cx.has_global::<FoundAgents>() {
        cx.set_global(FoundAgents(None));
    }
    if !cx.has_global::<AgentEnvironment>() {
        cx.set_global(AgentEnvironment {
            project_root: project_root.clone(),
            ..AgentEnvironment::default()
        });
    } else {
        cx.global_mut::<AgentEnvironment>().project_root = project_root.clone();
    }
    // Tests give their own list; they never look on this computer.
    if cfg!(test) {
        return;
    }
    if AGENTS_REFRESHING
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
        .is_err()
    {
        return;
    }
    let looking = cx.background_executor().spawn(async move {
        let _guard = RefreshGuard;
        let found = agents::detect_in(&agents::search_dirs());
        let antigravity_installed = agent_status::detect_antigravity_cli().is_some();
        let mcp_configured = agent_status::detect_mcp_configured(project_root.as_deref());
        let live_sessions =
            agent_status::read_live_sessions(project_root.as_deref(), agent_status::now_epoch_ms());
        (
            found,
            AgentEnvironment {
                antigravity_installed,
                mcp_configured,
                live_sessions,
                project_root,
            },
        )
    });
    cx.spawn(async move |cx| {
        let (found, env) = looking.await;
        let _ = cx.update(|cx| {
            cx.set_global(FoundAgents(Some(found)));
            cx.set_global(env);
            cx.refresh_windows();
        });
    })
    .detach();
}

/// The found agents, when und has looked.
pub(crate) fn found_agents(cx: &App) -> Option<&[Found]> {
    cx.try_global::<FoundAgents>()
        .and_then(|found| found.0.as_deref())
}

/// Last background-detected Antigravity CLI, MCP config, and live MCP sessions.
pub(crate) fn agent_environment(cx: &App) -> AgentEnvironment {
    cx.try_global::<AgentEnvironment>()
        .cloned()
        .unwrap_or_default()
}

/// The current choice in words, for the row of the themes panel.
#[cfg(test)]
pub(crate) fn agent_said(cx: &App) -> String {
    let settings = &cx.global::<ThemeStore>().settings;
    match &settings.agent {
        AgentChoice::Off => "No agent".to_string(),
        AgentChoice::Command(_) => "Another program".to_string(),
        AgentChoice::Known(id) => {
            agents::known(id).map_or(id.clone(), |agent| agent.name.to_string())
        }
        AgentChoice::Auto => match found_agents(cx) {
            None => "Looking for agents".to_string(),
            Some(found) => chosen_agent(settings, found)
                .map_or("No agent found".to_string(), |command| command.name()),
        },
    }
}

/// A command kept as words, written back as one line: a word with a
/// space or a quote in it goes in single quotes, and a single quote of
/// the word is closed, written in double quotes, and opened again
/// (`it's` is `'it'"'"'s'`), so `agents::split_command` gives the same
/// word back.
fn command_line(words: &[String]) -> String {
    words
        .iter()
        .map(|word| {
            if word.is_empty() || word.contains([' ', '\t', '"', '\'', '\\']) {
                format!("'{}'", word.replace('\'', "'\"'\"'"))
            } else {
                word.clone()
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// The line of "other command" while it is open.
pub(in crate::views) struct OpenLine {
    pub(in crate::views) text: String,
    /// Why Enter did not keep it.
    pub(in crate::views) refused: Option<String>,
    since: Instant,
}

/// The key of the button at `position` of the window.
fn agent_key_at(memo: &Rc<RefCell<AgentMemo>>, position: Point<Pixels>) -> Option<AgentKey> {
    let memo = memo.borrow();
    let origin = memo.origin?;
    let at = (
        f32::from(position.x) - origin.x,
        f32::from(position.y) - origin.y,
    );
    memo.hits
        .iter()
        .find(|hit| {
            let a = hit.area;
            at.0 >= a.origin.x
                && at.0 < a.origin.x + a.size.width
                && at.1 >= a.origin.y
                && at.1 < a.origin.y + a.size.height
        })
        .map(|hit| hit.key)
}

/// What the last painted screen left for the mouse.
#[derive(Default)]
pub(in crate::views) struct AgentMemo {
    pub(in crate::views) hits: Vec<AgentHit>,
    pub(in crate::views) origin: Option<Pt>,
}

/// The state of the screen while it shows.
pub(in crate::views) struct AgentScreen {
    shown_since: Cell<Option<Instant>>,
    press: Option<(AgentKey, Instant)>,
    /// What the pointer does to the buttons, and its clock.
    tracker: ButtonTracker<AgentKey>,
    clock: Instant,
    pub(in crate::views) line: Option<OpenLine>,
    pub(in crate::views) memo: Rc<RefCell<AgentMemo>>,
    /// What explaining the open project costs with no agent's own tokens,
    /// and how many calls it makes: worked out off the main thread.
    pub(in crate::views) cost: Option<(usize, usize)>,
    wake_task: Option<(Instant, gpui::Task<()>)>,
}

impl AgentScreen {
    fn new() -> Self {
        Self {
            shown_since: Cell::new(None),
            press: None,
            tracker: ButtonTracker::new(),
            clock: crate::clock::now(),
            line: None,
            memo: Rc::new(RefCell::new(AgentMemo::default())),
            cost: None,
            wake_task: None,
        }
    }

    /// Seconds since the screen first showed.
    fn seconds(&self) -> f32 {
        let since = self.shown_since.get().unwrap_or_else(|| {
            let now = crate::clock::now();
            self.shown_since.set(Some(now));
            now
        });
        crate::clock::since(since).as_secs_f32()
    }

    fn now_ms(&self) -> Ms {
        crate::clock::since(self.clock).as_secs_f64() * 1000.0
    }
}

impl ShellWindow {
    /// Opens the screen.
    pub(in crate::views) fn open_agent_screen(&mut self, cx: &mut Context<Self>) {
        refresh_agents(cx);
        self.themes_open = false;
        self.themes_closing = false;
        self.agent_screen = Some(AgentScreen::new());
        self.work_out_cost(cx);
        cx.notify();
    }

    /// What explaining the open project costs, off the main thread, from
    /// the tasks und would write. Nothing with no open project.
    fn work_out_cost(&mut self, cx: &mut Context<Self>) {
        let Some(proj) = self.project.as_ref() else {
            return;
        };
        let root = proj.root.clone();
        let index = Arc::clone(&proj.index);
        let working = cx.background_executor().spawn(async move {
            let store =
                und_core::store::Store::open(&und_core::store::Store::default_path(&root)).ok()?;
            let estimate = und_core::explain::estimate(&index, &store, &root, 0).ok()?;
            Some((
                estimate.task_a + estimate.tasks_b + estimate.answers,
                estimate.calls,
            ))
        });
        cx.spawn(async move |this, cx| {
            let cost = working.await;
            let _ = this.update(cx, |this, cx| {
                if let Some(screen) = this.agent_screen.as_mut() {
                    screen.cost = cost;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// The screen, while it shows.
    pub(super) fn agent_screen_element(
        &mut self,
        theme: &ThemeTokens,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let screen = self.agent_screen.as_ref()?;
        let reduce_motion = platform::reduce_motion_enabled();
        let t = screen.seconds();
        let press = screen
            .press
            .map(|(key, at)| (key, crate::clock::since(at).as_secs_f32()))
            .filter(|(_, since)| *since < 1.0);
        let line = screen.line.as_ref().map(|line| {
            (
                line.text.clone(),
                line.refused.clone(),
                crate::clock::since(line.since).as_secs_f32(),
            )
        });
        let memo = screen.memo.clone();
        let buttons = screen.tracker.beats(screen.now_ms(), reduce_motion);
        let over_button = screen.tracker.over().is_some();
        let buttons_move = screen.tracker.moving(screen.now_ms());
        let settings = cx.global::<ThemeStore>().settings.clone();
        let found = found_agents(cx).map(<[Found]>::to_vec);
        let listed = match &found {
            None => Listed::Looking,
            Some(found) => Listed::Found(
                found
                    .iter()
                    .take(MOST_AGENTS)
                    .map(|agent| AgentRow {
                        name: agent.agent.name.to_string(),
                        version: agent.version.as_deref().and_then(short_version),
                        overhead: agent.agent.overhead_tokens,
                    })
                    .collect(),
            ),
        };
        let current = current_of(&settings.agent, found.as_deref(), &settings);
        let command = match &settings.agent {
            AgentChoice::Command(words) => Some((
                command_line(words),
                words
                    .first()
                    .map(|program| program_name(program))
                    .unwrap_or_default(),
            )),
            _ => None,
        };
        // The open project's picture and what explaining it costs.
        let project = self.project.as_ref();
        let picture = project.and_then(|proj| self.parts.picture(&proj.root));
        let project_name = project.map(|proj| {
            proj.root.file_name().map_or_else(
                || proj.root.display().to_string(),
                |name| name.to_string_lossy().into_owned(),
            )
        });
        let cost = self.agent_screen.as_ref().and_then(|screen| screen.cost);
        let mode = theme.mode;
        let spend = settings.spend;
        // Request the next frame only while something actively moves; sleep on
        // a one-shot timer across quiet bridge-light pauses and caret edges,
        // and stop completely while the window is inactive or under reduce_motion.
        let window_active = window.is_window_active();
        let bridge_count = picture.as_ref().map_or(0, |p| p.scene.bridges.len());
        let entrance_moving = !reduce_motion && t < 2.2;
        let bridge_moving =
            crate::anim::motion::bridge_lights_moving(t, bridge_count, reduce_motion);
        let needs_frame =
            window_active && (buttons_move || press.is_some() || entrance_moving || bridge_moving);
        if needs_frame {
            if let Some(screen) = self.agent_screen.as_mut() {
                screen.wake_task = None;
            }
            crate::anim::request_next_frame(window, cx, "agent_pick");
        } else if window_active && !reduce_motion {
            let mut next_delay: Option<Duration> =
                crate::anim::motion::next_bridge_light_delay(t, bridge_count, false);
            if let Some((_, _, line_since)) = &line {
                let caret_delay = crate::anim::motion::next_caret_flip_delay(*line_since);
                if caret_delay > Duration::ZERO {
                    next_delay = Some(match next_delay {
                        Some(cur) => cur.min(caret_delay),
                        None => caret_delay,
                    });
                }
            }
            if let Some(delay) = next_delay {
                let target = crate::clock::now() + delay;
                let already_armed = self
                    .agent_screen
                    .as_ref()
                    .and_then(|s| s.wake_task.as_ref())
                    .is_some_and(|(at, _)| {
                        let diff = if *at >= target {
                            at.saturating_duration_since(target)
                        } else {
                            target.saturating_duration_since(*at)
                        };
                        diff < Duration::from_millis(20)
                    });
                if !already_armed {
                    let handle = cx.entity().downgrade();
                    let task = cx.spawn(async move |_, cx| {
                        cx.background_executor().timer(delay).await;
                        let _ = handle.update(cx, |this, cx| {
                            if let Some(screen) = this.agent_screen.as_mut() {
                                screen.wake_task = None;
                            }
                            cx.notify();
                        });
                    });
                    if let Some(screen) = self.agent_screen.as_mut() {
                        screen.wake_task = Some((target, task));
                    }
                }
            } else if let Some(screen) = self.agent_screen.as_mut() {
                screen.wake_task = None;
            }
        } else if let Some(screen) = self.agent_screen.as_mut() {
            screen.wake_task = None;
        }
        let colors = PartsColors::of(theme);
        let paint_memo = memo.clone();
        let screen = canvas(
            |_, _, _| (),
            move |bounds, _, window, cx| {
                let origin = point(f32::from(bounds.origin.x), f32::from(bounds.origin.y));
                let room = (f32::from(bounds.size.width), f32::from(bounds.size.height));
                let input = AgentInput {
                    listed: &listed,
                    current,
                    command: command
                        .as_ref()
                        .map(|(line, program)| (line.as_str(), program.as_str())),
                    project: picture.as_deref().map(|picture| Project {
                        scene: &picture.scene,
                        words: &picture.words,
                    }),
                    cost: cost
                        .zip(project_name.as_deref())
                        .map(|((tokens, calls), project)| Cost {
                            project,
                            tokens,
                            calls,
                        }),
                    mode,
                    spend,
                    line: line.as_ref().map(|(text, refused, since)| TypedLine {
                        text,
                        refused: refused.as_deref(),
                        since: *since,
                    }),
                    colors: &colors,
                    size: room,
                    t,
                    reduce_motion,
                    press,
                    buttons: &buttons,
                };
                let frame = build_agent_pick(&input, &WindowMeasure { window });
                paint_ops(&frame.ops, origin, window, cx);
                let mut memo = paint_memo.borrow_mut();
                memo.hits = frame.hits;
                memo.origin = Some(origin);
            },
        )
        .absolute()
        .inset_0();

        let (on_down, on_move, on_release, on_leave) = (
            cx.weak_entity(),
            cx.weak_entity(),
            cx.weak_entity(),
            cx.weak_entity(),
        );
        let (down_memo, move_memo) = (memo.clone(), memo.clone());
        Some(
            div()
                .id("agent-pick")
                .relative()
                .flex_1()
                .min_w_0()
                .h_full()
                .overflow_hidden()
                .bg(rgb(theme.canvas_bg))
                .when(over_button, |screen| screen.cursor_pointer())
                .on_mouse_down(MouseButton::Left, move |event, _window, cx| {
                    let key = agent_key_at(&down_memo, event.position);
                    let _ = on_down.update(cx, |this, cx| {
                        if let Some(screen) = this.agent_screen.as_mut() {
                            let now = screen.now_ms();
                            screen.tracker.mouse_down(key, now, |_| true);
                            cx.notify();
                        }
                    });
                })
                .on_mouse_move(move |event, _window, cx| {
                    let key = agent_key_at(&move_memo, event.position);
                    let _ = on_move.update(cx, |this, cx| {
                        if let Some(screen) = this.agent_screen.as_mut() {
                            let now = screen.now_ms();
                            let rm = platform::reduce_motion_enabled();
                            if !screen.tracker.pointer_moved(key, now, rm).is_empty()
                                || screen.tracker.moving(now)
                            {
                                cx.notify();
                            }
                        }
                    });
                })
                .on_hover(move |hovered: &bool, _window, cx| {
                    if !*hovered {
                        let _ = on_leave.update(cx, |this, cx| {
                            if let Some(screen) = this.agent_screen.as_mut() {
                                let now = screen.now_ms();
                                let rm = platform::reduce_motion_enabled();
                                screen.tracker.pointer_moved(None, now, rm);
                                cx.notify();
                            }
                        });
                    }
                })
                .on_mouse_up(MouseButton::Left, move |event, _window, cx| {
                    let key = agent_key_at(&memo, event.position);
                    let _ = on_release.update(cx, |this, cx| {
                        if let Some(screen) = this.agent_screen.as_mut() {
                            let now = screen.now_ms();
                            screen.tracker.mouse_up(key, now);
                        }
                        if let Some(key) = key {
                            this.press_agent_key(key, cx);
                        }
                    });
                })
                .child(screen)
                .into_any_element(),
        )
    }

    /// Typing into the line of "other command" while it is open: signs go
    /// into it, Backspace takes the last one away, Enter keeps it. `true`
    /// when the key was for the line.
    pub(super) fn agent_typing(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) -> bool {
        let Some(line) = self
            .agent_screen
            .as_mut()
            .and_then(|screen| screen.line.as_mut())
        else {
            return false;
        };
        match event.keystroke.key.as_str() {
            "backspace" => {
                line.text.pop();
                line.refused = None;
            }
            "enter" => {
                self.keep_command(cx);
                return true;
            }
            // Esc closes the line (`agent_escape`).
            "escape" => return false,
            _ => {
                let Some(ch) = event.keystroke.key_char.as_deref() else {
                    return true;
                };
                if ch.is_empty() || ch.chars().any(char::is_control) {
                    return true;
                }
                line.text.push_str(ch);
                line.refused = None;
            }
        }
        cx.notify();
        true
    }

    /// The keys of the screen while it shows. Every key is for it.
    pub(super) fn agent_key(&mut self, key: &str, cx: &mut Context<Self>) -> bool {
        if self.agent_screen.is_none() {
            return false;
        }
        let pressed = match key {
            "o" => Some(AgentKey::Other),
            "n" => Some(AgentKey::Off),
            "q" => Some(AgentKey::Spend(SpendRule::AskOncePerProject)),
            "w" => Some(AgentKey::Spend(SpendRule::AskEveryTime)),
            "g" => Some(AgentKey::Spend(SpendRule::GoAhead)),
            _ => key
                .parse::<usize>()
                .ok()
                .filter(|n| (1..=MOST_AGENTS).contains(n))
                .map(|n| AgentKey::Agent(n - 1)),
        };
        if let Some(pressed) = pressed {
            self.press_agent_key(pressed, cx);
        }
        true
    }

    /// Esc while the screen shows: the typed line closes, else the screen.
    pub(super) fn agent_escape(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(screen) = self.agent_screen.as_mut() else {
            return false;
        };
        if screen.line.take().is_none() {
            self.agent_screen = None;
            self.sync_make_yours_agent(cx);
            crate::sound::play(crate::sound::Moment::View);
        } else {
            crate::sound::play(crate::sound::Moment::Press);
        }
        cx.notify();
        true
    }

    /// A key of the screen goes down (by its key or a click), and what it
    /// says happens.
    fn press_agent_key(&mut self, key: AgentKey, cx: &mut Context<Self>) {
        let found = found_agents(cx).map(<[Found]>::to_vec);
        let agent_is_off = matches!(cx.global::<ThemeStore>().settings.agent, AgentChoice::Off);
        let Some(screen) = self.agent_screen.as_mut() else {
            return;
        };
        screen.press = Some((key, crate::clock::now()));
        match key {
            AgentKey::Agent(n) => {
                let Some(agent) = found.as_ref().and_then(|found| found.get(n)) else {
                    crate::sound::play(crate::sound::Moment::Cannot);
                    return;
                };
                crate::sound::play(crate::sound::Moment::Select);
                screen.line = None;
                let id = agent.agent.id.to_string();
                cx.update_global::<ThemeStore, _>(|store, _| {
                    store.set_agent(AgentChoice::Known(id));
                });
                self.sync_make_yours_agent(cx);
            }
            AgentKey::Other => {
                crate::sound::play(crate::sound::Moment::Press);
                let text = match &cx.global::<ThemeStore>().settings.agent {
                    AgentChoice::Command(words) => command_line(words),
                    _ => String::new(),
                };
                screen.line = Some(OpenLine {
                    text,
                    refused: None,
                    since: crate::clock::now(),
                });
            }
            AgentKey::KeepCommand => {
                self.keep_command(cx);
                return;
            }
            AgentKey::Off => {
                crate::sound::play(crate::sound::Moment::Select);
                screen.line = None;
                cx.update_global::<ThemeStore, _>(|store, _| store.set_agent(AgentChoice::Off));
                self.sync_make_yours_agent(cx);
            }
            AgentKey::Spend(rule) => {
                if agent_is_off {
                    crate::sound::play(crate::sound::Moment::Cannot);
                    cx.notify();
                    return;
                }
                crate::sound::play(crate::sound::Moment::Select);
                cx.update_global::<ThemeStore, _>(|store, _| store.set_spend(rule));
                self.sync_make_yours_agent(cx);
            }
            AgentKey::Done => {
                let has_typed = screen
                    .line
                    .as_ref()
                    .is_some_and(|line| !line.text.trim().is_empty());
                if has_typed && !self.keep_command(cx) {
                    return;
                }
                crate::sound::play(crate::sound::Moment::View);
                self.agent_screen = None;
                self.sync_make_yours_agent(cx);
            }
        }
        cx.notify();
    }

    /// Enter on the typed line: split into words with no shell; kept as
    /// "other command" when the runner would start its program, else the
    /// line says why. Returns `true` when the command was kept.
    fn keep_command(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(line) = self
            .agent_screen
            .as_mut()
            .and_then(|screen| screen.line.as_mut())
        else {
            return false;
        };
        let words = match agents::split_command(&line.text) {
            Ok(words) => words,
            Err(error) => {
                crate::sound::play(crate::sound::Moment::Error);
                line.refused = Some(error.to_string());
                cx.notify();
                return false;
            }
        };
        if !agents::other_program_found(&words[0]) {
            crate::sound::play(crate::sound::Moment::Error);
            line.refused = Some(REFUSED_RELATIVE.to_string());
            cx.notify();
            return false;
        }
        if let Some(screen) = self.agent_screen.as_mut() {
            screen.line = None;
        }
        crate::sound::play(crate::sound::Moment::Select);
        cx.update_global::<ThemeStore, _>(|store, _| store.set_agent(AgentChoice::Command(words)));
        self.sync_make_yours_agent(cx);
        cx.notify();
        true
    }
}

/// The file name of a program: `/opt/tools/my-agent` is `my-agent`.
fn program_name(program: &str) -> String {
    program
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(program)
        .to_string()
}

/// What is lit for the choice `agent` among the agents `found`.
fn current_of(agent: &AgentChoice, found: Option<&[Found]>, settings: &AppSettings) -> Current {
    let row_of = |id: &str| {
        found
            .and_then(|found| found.iter().position(|agent| agent.agent.id == id))
            .filter(|&n| n < MOST_AGENTS)
            .map_or(Current::Nothing, Current::Agent)
    };
    match agent {
        AgentChoice::Off => Current::Off,
        AgentChoice::Command(_) => Current::Command,
        AgentChoice::Known(id) => row_of(id),
        AgentChoice::Auto => match found.and_then(|found| chosen_agent(settings, found)) {
            Some(agents::AgentCommand::Known { agent, .. }) => row_of(agent.id),
            _ => Current::Nothing,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_kept_command_is_written_back_as_one_line() {
        let words: Vec<String> = ["/opt/my agent", "--json", ""]
            .iter()
            .map(|word| word.to_string())
            .collect();
        let line = command_line(&words);
        assert_eq!(line, "'/opt/my agent' --json ''");
        assert_eq!(agents::split_command(&line).unwrap(), words);
    }

    #[test]
    fn a_word_with_a_single_quote_is_written_back_whole() {
        let words: Vec<String> = ["/opt/Bob's tools/agent", "it's", "'", "a\"b"]
            .iter()
            .map(|word| word.to_string())
            .collect();
        let line = command_line(&words);
        assert_eq!(agents::split_command(&line).unwrap(), words, "{line}");
    }
}
