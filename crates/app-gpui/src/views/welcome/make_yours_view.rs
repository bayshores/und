//! The "make it yours" screen (board B5, `canvas::make_yours`): opens from
//! `M` or its button on the picture by feature (board B3), stores every
//! choice immediately (`Store::set_recipe_edits`, `set_shown_by`, `set_words`,
//! `hide_feature`, `ThemeStore::set_spend`), and runs `Job::update_all` or
//! `Job::recipe` through the project's shared `ExplainRun` slot.

use std::cell::{Cell, RefCell};

use gpui::canvas;
use und_core::explain::{Arrangement, ShownBy};
use und_core::requests::requests_in_store;
use und_core::store::Store;

use super::*;
use crate::anim::button::{ButtonTracker, Ms};
use crate::canvas::draw::shape::Pt;
use crate::canvas::make_yours::{
    build_make_yours, click, key as handle_key, Change, HiddenFeature, Key, MakeYours,
    MakeYoursButton, MakeYoursHit, MakeYoursInput, MakeYoursTarget, Scenes, LOOKS,
};
use crate::canvas::parts_explain::{
    agent_overhead, recipe_estimate_for, shown_name, update_estimate_for, Ended, ExplainRun,
    Polled, Step,
};
use crate::canvas::parts_frame::PartsColors;
use crate::canvas::parts_paint::{paint_ops, WindowMeasure};
use crate::sound::{self, Moment};
use crate::theme::{chosen_agent, SpendRule};

/// What the last painted screen left for the mouse.
#[derive(Default)]
pub(in crate::views) struct MakeYoursMemo {
    pub(in crate::views) hits: Vec<MakeYoursHit>,
    pub(in crate::views) origin: Option<Pt>,
}

/// The target at `position` of the window.
fn target_at(
    memo: &Rc<RefCell<MakeYoursMemo>>,
    position: Point<Pixels>,
) -> Option<MakeYoursTarget> {
    let memo = memo.borrow();
    let origin = memo.origin?;
    let at = (
        f32::from(position.x) - origin.x,
        f32::from(position.y) - origin.y,
    );
    // Check buttons and words first (later hits win when nested).
    memo.hits
        .iter()
        .rev()
        .find(|hit| {
            let a = hit.area;
            at.0 >= a.origin.x
                && at.0 < a.origin.x + a.size.width
                && at.1 >= a.origin.y
                && at.1 < a.origin.y + a.size.height
        })
        .map(|hit| hit.target)
}

/// The state of board B5 while it shows.
pub(in crate::views) struct MakeYoursScreen {
    pub(in crate::views) screen: MakeYours,
    scenes: Scenes,
    shown_since: Cell<Option<Instant>>,
    was: Option<(Arrangement, Instant)>,
    press: Option<(&'static str, Instant)>,
    tracker: ButtonTracker<MakeYoursButton>,
    hovered: Option<MakeYoursTarget>,
    clock: Instant,
    pub(in crate::views) memo: Rc<RefCell<MakeYoursMemo>>,
    /// Base token count of `recipe_task` for this project (without the
    /// person's typed sentence or the agent's overhead).
    base_recipe_tokens: u64,
    /// One-shot timer waking the blinking caret on the typed line.
    caret_wake: Option<(Instant, gpui::Task<()>)>,
    /// Last observed window activation state.
    was_window_active: Cell<bool>,
}

impl MakeYoursScreen {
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

    fn sync_window_active(&mut self, active: bool) {
        let was = self.was_window_active.replace(active);
        if active && !was {
            crate::platform::refresh_system_reduce_motion();
        } else if !active && was {
            let now = self.now_ms();
            self.tracker.cancel_press(now);
            self.caret_wake = None;
        }
    }

    fn has_caret_wake_near(&self, target: Instant) -> bool {
        self.caret_wake.as_ref().is_some_and(|(at, _)| {
            let diff = if *at >= target {
                at.saturating_duration_since(target)
            } else {
                target.saturating_duration_since(*at)
            };
            diff < Duration::from_millis(20)
        })
    }
}

impl ShellWindow {
    /// Opens board B5 ("make it yours") for the open explained project.
    pub(in crate::views) fn open_make_yours(&mut self, cx: &mut Context<Self>) {
        let Some(proj) = self.project.as_ref() else {
            return;
        };
        if proj.foreign {
            return;
        }
        let root = proj.root.clone();
        let Ok(store) = Store::open(&Store::default_path(&root)) else {
            return;
        };
        let Ok(Some(explained)) = store.explained() else {
            return;
        };
        let Ok(requests) = requests_in_store(&proj.index, &store) else {
            return;
        };
        let shown_by = store.shown_by().unwrap_or(ShownBy::WhatItDoes);
        let words = store.words().unwrap_or_default();
        let used = store.explain_tokens_used().unwrap_or(0);
        let hidden: Vec<HiddenFeature> = store
            .features()
            .unwrap_or_default()
            .into_iter()
            .filter(|f| f.hidden)
            .map(|f| HiddenFeature {
                key: f.key,
                name: f.name,
            })
            .collect();
        let has_parts = self
            .parts
            .picture(&root)
            .is_some_and(|picture| picture.has_exact());
        let base_recipe_tokens = und_core::explain::recipe_task(&store, "x")
            .ok()
            .map_or(0, |task| (task.input_tokens + task.answer_tokens) as u64);
        let scenes = Scenes::of(&proj.index, &requests, &explained, &proj.name);

        let settings = cx.global::<ThemeStore>().settings.clone();
        let found = agent_view::found_agents(cx).unwrap_or(&[]);
        let chosen = chosen_agent(&settings, found);
        let no_agent = chosen.is_none();
        let agent_name = chosen
            .as_ref()
            .map(shown_name)
            .unwrap_or_else(|| "no agent".to_string());

        let mut screen = MakeYours::new(
            explained.recipe.arrangement,
            shown_by,
            words,
            settings.spend,
            &agent_name,
            hidden,
            used,
            has_parts,
        );
        screen.no_agent = no_agent;
        if let Some(run) = self
            .parts
            .explain
            .as_ref()
            .filter(|run| run.step == Step::Running)
        {
            if run.is_recipe() {
                screen.running_recipe = true;
            } else {
                screen.already_running = Some(run.agent_name.clone());
            }
        }

        self.themes_open = false;
        self.themes_closing = false;
        self.make_yours = Some(MakeYoursScreen {
            screen,
            scenes,
            shown_since: Cell::new(None),
            was: None,
            press: None,
            tracker: ButtonTracker::new(),
            hovered: None,
            clock: crate::clock::now(),
            memo: Rc::new(RefCell::new(MakeYoursMemo::default())),
            base_recipe_tokens,
            caret_wake: None,
            was_window_active: Cell::new(false),
        });
        cx.notify();
    }

    /// Updates B5's agent name, spend rule, and token estimates after
    /// settings changed (such as returning from the agent screen).
    pub(in crate::views) fn sync_make_yours_agent(&mut self, cx: &mut Context<Self>) {
        if self.make_yours.is_none() {
            return;
        }
        let settings = cx.global::<ThemeStore>().settings.clone();
        let found = agent_view::found_agents(cx).unwrap_or(&[]);
        let chosen = chosen_agent(&settings, found);
        let no_agent = chosen.is_none();
        let agent_name = chosen
            .as_ref()
            .map(shown_name)
            .unwrap_or_else(|| "no agent".to_string());
        let overhead = agent_overhead(chosen.as_ref());
        let root = self.project.as_ref().map(|proj| proj.root.clone());

        let ask_again_estimate = if self
            .make_yours
            .as_ref()
            .is_some_and(|my| my.screen.ask_again.is_some())
        {
            if no_agent {
                Some(0)
            } else {
                root.as_deref()
                    .map(|root| self.shown_features_update_estimate(root, chosen.as_ref()))
            }
        } else {
            None
        };

        if let Some(my) = self.make_yours.as_mut() {
            my.screen.agent = agent_name;
            my.screen.no_agent = no_agent;
            my.screen.set_spend(settings.spend);
            if let Some(estimate) = ask_again_estimate {
                my.screen.ask_again = Some(estimate);
            }
            Self::update_typed_estimate(my, overhead);
        }
        cx.notify();
    }

    /// Syncs B5 with the shared `ExplainRun` after `poll_explain`.
    pub(in crate::views) fn sync_make_yours_run(
        &mut self,
        polled: &Polled,
        was_recipe: bool,
        recipe_error: Option<String>,
        cx: &mut Context<Self>,
    ) {
        if self.make_yours.is_none() {
            return;
        }
        let root = self.project.as_ref().map(|proj| proj.root.clone());
        let running_other = self
            .parts
            .explain
            .as_ref()
            .filter(|run| run.step == Step::Running && !run.is_recipe())
            .map(|run| run.agent_name.clone());

        let refreshed = root.as_deref().and_then(|root| {
            let proj = self.project.as_ref()?;
            let store = Store::open(&Store::default_path(root)).ok()?;
            let used = store.explain_tokens_used().unwrap_or(0);
            let explained = store.explained().ok().flatten();
            let scenes = if was_recipe && polled.said.is_some() {
                let requests = requests_in_store(&proj.index, &store).ok()?;
                explained
                    .as_ref()
                    .map(|ex| Scenes::of(&proj.index, &requests, ex, &proj.name))
            } else {
                None
            };
            Some((used, explained.map(|ex| ex.recipe.arrangement), scenes))
        });

        if let Some(my) = self.make_yours.as_mut() {
            if let Some((used, arrangement, scenes)) = refreshed {
                my.screen.used = used;
                if let Some(scenes) = scenes {
                    my.scenes = scenes;
                }
                if was_recipe && polled.said.is_some() {
                    if let Some(look) = arrangement {
                        if look != my.screen.look {
                            my.was = Some((my.screen.look, crate::clock::now()));
                            my.screen.look = look;
                        }
                    }
                }
            }
            if was_recipe {
                if let Some(said) = &polled.said {
                    my.screen.running_recipe = false;
                    my.screen.recipe_error = None;
                    my.screen.typed.clear();
                    my.screen.estimate = None;
                    my.screen.said_recipe = Some(said.sentence.clone());
                } else if let Some(error) = recipe_error {
                    my.screen.running_recipe = false;
                    my.screen.recipe_error = Some(error);
                } else if polled.ended == Some(Ended::Stopped) {
                    my.screen.running_recipe = false;
                }
            } else if polled.ended == Some(Ended::Features) {
                my.screen.ask_again = None;
            }
            my.screen.already_running = running_other;
        }
        cx.notify();
    }

    /// The running agent's name if any run is currently active on this project.
    fn active_run_agent(&self) -> Option<String> {
        self.parts
            .explain
            .as_ref()
            .filter(|run| run.step == Step::Running)
            .map(|run| run.agent_name.clone())
    }

    /// Updates `my.screen.estimate` from the typed sentence and agent overhead.
    fn update_typed_estimate(my: &mut MakeYoursScreen, overhead: usize) {
        if my.screen.no_agent || my.screen.typed.trim().is_empty() {
            my.screen.estimate = None;
        } else {
            let typed_tokens = (my.screen.typed.chars().count() / 4) as u64;
            my.screen.estimate = Some(my.base_recipe_tokens + typed_tokens + overhead as u64);
        }
    }

    /// Shown (non-hidden, non-gone) feature keys in the store.
    fn shown_feature_keys(&self, root: &Path) -> Vec<String> {
        let Ok(store) = Store::open(&Store::default_path(root)) else {
            return Vec::new();
        };
        store
            .features()
            .unwrap_or_default()
            .into_iter()
            .filter(|f| !f.hidden && !f.gone)
            .map(|f| f.key)
            .collect()
    }

    /// Token estimate for `Job::update_all` across every shown feature.
    fn shown_features_update_estimate(
        &self,
        root: &Path,
        agent: Option<&und_core::agents::AgentCommand>,
    ) -> u64 {
        let keys = self.shown_feature_keys(root);
        update_estimate_for(root, None, agent, &keys)
    }

    /// Rebuilds the 3 look previews on B5 from the current store.
    fn rebuild_make_yours_scenes(&mut self) {
        let Some(proj) = self.project.as_ref() else {
            return;
        };
        let Ok(store) = Store::open(&Store::default_path(&proj.root)) else {
            return;
        };
        let (Ok(Some(explained)), Ok(requests)) =
            (store.explained(), requests_in_store(&proj.index, &store))
        else {
            return;
        };
        let scenes = Scenes::of(&proj.index, &requests, &explained, &proj.name);
        if let Some(my) = self.make_yours.as_mut() {
            my.scenes = scenes;
        }
    }

    /// The screen element while board B5 shows.
    pub(super) fn make_yours_element(
        &mut self,
        theme: &ThemeTokens,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let running_other = self
            .parts
            .explain
            .as_ref()
            .filter(|run| run.step == Step::Running && !run.is_recipe())
            .map(|run| run.agent_name.clone());
        let window_active = window.is_window_active();
        if let Some(my) = self.make_yours.as_mut() {
            my.screen.already_running = running_other;
            my.sync_window_active(window_active);
        }
        let my = self.make_yours.as_ref()?;
        let reduce_motion = platform::reduce_motion_enabled();
        let t = my.seconds();
        let was = my
            .was
            .map(|(look, at)| (look, crate::clock::since(at).as_secs_f32()))
            .filter(|(_, since)| *since < 1.0);
        let press = my
            .press
            .map(|(label, at)| (label, crate::clock::since(at).as_secs_f32()))
            .filter(|(_, since)| *since < 1.0);
        let buttons = my.tracker.beats(my.now_ms(), reduce_motion);
        let over_target = my.hovered.is_some() || my.tracker.over().is_some();
        let buttons_move = my.tracker.moving_for(my.now_ms(), reduce_motion);
        let hovered = my.hovered;
        let memo = my.memo.clone();
        let screen_snapshot = my.screen.clone();
        let typing = my.screen.typing();
        // Rebuild scenes snapshot via Rc/clone? `Scenes` holds `FeaturePicture`
        // (which is not Clone); read directly via entity inside canvas? No,
        // canvas paint closure takes `'static`, so read `make_yours` through a
        // weak entity handle on paint or store `Rc<Scenes>`!
        // Let's keep `scenes: Rc<Scenes>`? Even better, read via `cx` entity!
        let entity = cx.entity().downgrade();
        let entrance_moving = !reduce_motion && t < 3.2;
        let was_moving =
            !reduce_motion && was.is_some_and(|(_, since)| since < crate::anim::CHOOSE_LEN + 0.05);
        let press_moving = !reduce_motion && press.is_some_and(|(_, since)| since < 0.40);
        let needs_frame =
            window_active && (buttons_move || entrance_moving || was_moving || press_moving);
        if needs_frame {
            if let Some(my) = self.make_yours.as_mut() {
                my.caret_wake = None;
            }
            crate::anim::request_next_frame(window, cx, "make_yours");
        } else if window_active && !reduce_motion && typing {
            let delay = crate::anim::motion::next_caret_flip_delay(t);
            let target = crate::clock::now() + delay;
            if self
                .make_yours
                .as_ref()
                .is_some_and(|my| !my.has_caret_wake_near(target))
            {
                let handle = cx.entity().downgrade();
                let task = cx.spawn(async move |_, cx| {
                    cx.background_executor().timer(delay).await;
                    let _ = handle.update(cx, |this, cx| {
                        if let Some(my) = this.make_yours.as_mut() {
                            my.caret_wake = None;
                        }
                        cx.notify();
                    });
                });
                if let Some(my) = self.make_yours.as_mut() {
                    my.caret_wake = Some((target, task));
                }
            }
        } else if let Some(my) = self.make_yours.as_mut() {
            my.caret_wake = None;
        }
        let colors = PartsColors::of(theme);
        let paint_memo = memo.clone();
        let view = canvas(
            |_, _, _| (),
            move |bounds, _, window, cx| {
                let origin = point(f32::from(bounds.origin.x), f32::from(bounds.origin.y));
                let room = (f32::from(bounds.size.width), f32::from(bounds.size.height));
                let Some(entity) = entity.upgrade() else {
                    return;
                };
                let frame = entity.read_with(cx, |this, _| {
                    let my = this.make_yours.as_ref()?;
                    let input = MakeYoursInput {
                        screen: &screen_snapshot,
                        scenes: &my.scenes,
                        colors: &colors,
                        size: room,
                        t,
                        reduce_motion,
                        was,
                        press,
                        buttons: &buttons,
                        hovered,
                    };
                    Some(build_make_yours(&input, &WindowMeasure { window }))
                });
                let Some(frame) = frame else {
                    return;
                };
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
                .id("make-yours")
                .relative()
                .flex_1()
                .min_w_0()
                .h_full()
                .overflow_hidden()
                .bg(rgb(theme.canvas_bg))
                .when(over_target, |el| el.cursor_pointer())
                .on_mouse_down(MouseButton::Left, move |event, _window, cx| {
                    let target = target_at(&down_memo, event.position);
                    let _ = on_down.update(cx, |this, cx| {
                        if let Some(my) = this.make_yours.as_mut() {
                            let now = my.now_ms();
                            my.tracker.mouse_down(
                                target.and_then(MakeYoursTarget::button),
                                now,
                                |_| true,
                            );
                            cx.notify();
                        }
                    });
                })
                .on_mouse_move(move |event, _window, cx| {
                    let target = target_at(&move_memo, event.position);
                    let _ = on_move.update(cx, |this, cx| {
                        if let Some(my) = this.make_yours.as_mut() {
                            let prev = my.hovered;
                            my.hovered = target;
                            let now = my.now_ms();
                            let rm = platform::reduce_motion_enabled();
                            let moved = !my
                                .tracker
                                .pointer_moved(target.and_then(MakeYoursTarget::button), now, rm)
                                .is_empty()
                                || my.tracker.moving_for(now, rm);
                            if moved || prev != target {
                                cx.notify();
                            }
                        }
                    });
                })
                .on_hover(move |hovered: &bool, _window, cx| {
                    if !*hovered {
                        let _ = on_leave.update(cx, |this, cx| {
                            if let Some(my) = this.make_yours.as_mut() {
                                my.hovered = None;
                                let now = my.now_ms();
                                let rm = platform::reduce_motion_enabled();
                                my.tracker.pointer_left(now, rm);
                                cx.notify();
                            }
                        });
                    }
                })
                .on_mouse_up(MouseButton::Left, move |event, _window, cx| {
                    let target = target_at(&memo, event.position);
                    let _ = on_release.update(cx, |this, cx| {
                        if let Some(my) = this.make_yours.as_mut() {
                            let now = my.now_ms();
                            my.tracker
                                .mouse_up(target.and_then(MakeYoursTarget::button), now);
                        }
                        if let Some(target) = target {
                            this.click_make_yours(target, cx);
                        }
                    });
                })
                .child(view)
                .into_any_element(),
        )
    }

    /// Typing while `Tab` is on the typed line of B5.
    pub(super) fn make_yours_typing(
        &mut self,
        event: &KeyDownEvent,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(my) = self.make_yours.as_ref() else {
            return false;
        };
        if !my.screen.typing() {
            return false;
        }
        match event.keystroke.key.as_str() {
            // Esc is routed through `CloseOverlay` -> `make_yours_escape`.
            "escape" => false,
            "tab" => {
                let k = if event.keystroke.modifiers.shift {
                    Key::ShiftTab
                } else {
                    Key::Tab
                };
                self.press_make_yours_key(k, cx);
                true
            }
            "enter" => {
                self.press_make_yours_key(Key::Enter, cx);
                true
            }
            "backspace" => {
                self.press_make_yours_key(Key::Backspace, cx);
                true
            }
            "space" => {
                self.press_make_yours_key(Key::Space, cx);
                true
            }
            _ => {
                if let Some(text) = event.keystroke.key_char.as_deref() {
                    if !text.is_empty() && !text.chars().any(char::is_control) {
                        for ch in text.chars() {
                            self.press_make_yours_key(Key::Char(ch), cx);
                        }
                    }
                }
                true
            }
        }
    }

    /// Non-typing keys while B5 shows. Consumes every key so nothing behind
    /// B5 reacts.
    pub(super) fn make_yours_key(&mut self, key: &str, back: bool, cx: &mut Context<Self>) -> bool {
        if self.make_yours.is_none() {
            return false;
        }
        let mapped = match key {
            "tab" if back => Some(Key::ShiftTab),
            "tab" => Some(Key::Tab),
            "space" => Some(Key::Space),
            "enter" => Some(Key::Enter),
            "backspace" => Some(Key::Backspace),
            "1" => Some(Key::Char('1')),
            "2" => Some(Key::Char('2')),
            "3" => Some(Key::Char('3')),
            _ => None,
        };
        if let Some(k) = mapped {
            self.press_make_yours_key(k, cx);
        }
        true
    }

    /// Escape while B5 shows: stops a running recipe, else closes B5.
    pub(super) fn make_yours_escape(&mut self, cx: &mut Context<Self>) -> bool {
        if self.make_yours.is_none() {
            return false;
        }
        self.press_make_yours_key(Key::Esc, cx);
        true
    }

    /// Runs one key on B5 and applies any resulting `Change`.
    fn press_make_yours_key(&mut self, k: Key, cx: &mut Context<Self>) {
        let press_label = match k {
            Key::Tab | Key::ShiftTab => Some("Tab"),
            Key::Space => Some("Space"),
            Key::Enter => Some("Enter"),
            Key::Esc => Some("Esc"),
            Key::Char('1') => Some("1"),
            Key::Char('2') => Some("2"),
            Key::Char('3') => Some("3"),
            _ => None,
        };
        let overhead = self.agent_overhead(cx);
        let (old_look, change) = {
            let Some(my) = self.make_yours.as_mut() else {
                return;
            };
            let old_look = my.screen.look;
            if let Some(label) = press_label {
                if !my.screen.typing()
                    || matches!(k, Key::Tab | Key::ShiftTab | Key::Enter | Key::Esc)
                {
                    my.press = Some((label, crate::clock::now()));
                }
            }
            let change = handle_key(&mut my.screen, k);
            Self::update_typed_estimate(my, overhead);
            (old_look, change)
        };
        if let Some(change) = change {
            self.apply_make_yours_change(change, old_look, cx);
        } else {
            cx.notify();
        }
    }

    /// Runs one click on B5 and applies any resulting `Change`.
    pub(in crate::views) fn click_make_yours(
        &mut self,
        target: MakeYoursTarget,
        cx: &mut Context<Self>,
    ) {
        let press_label = match target {
            MakeYoursTarget::Look(0) | MakeYoursTarget::Picture(0) => Some("1"),
            MakeYoursTarget::Look(1) | MakeYoursTarget::Picture(1) => Some("2"),
            MakeYoursTarget::Look(2) | MakeYoursTarget::Picture(2) => Some("3"),
            MakeYoursTarget::Row(label) => Some(label),
            _ => None,
        };
        let overhead = self.agent_overhead(cx);
        let (old_look, change) = {
            let Some(my) = self.make_yours.as_mut() else {
                return;
            };
            let old_look = my.screen.look;
            if let Some(label) = press_label {
                my.press = Some((label, crate::clock::now()));
            }
            let change = click(&mut my.screen, target);
            Self::update_typed_estimate(my, overhead);
            (old_look, change)
        };
        if let Some(change) = change {
            self.apply_make_yours_change(change, old_look, cx);
        } else {
            sound::play(Moment::Select);
            cx.notify();
        }
    }

    /// Persists and acts on a `Change` emitted by board B5.
    fn apply_make_yours_change(
        &mut self,
        change: Change,
        old_look: Arrangement,
        cx: &mut Context<Self>,
    ) {
        let Some(root) = self.project.as_ref().map(|proj| proj.root.clone()) else {
            return;
        };
        match change {
            Change::Look(arrangement) => {
                if let Ok(store) = Store::open(&Store::default_path(&root)) {
                    let mut edits = store.recipe_edits().unwrap_or_default();
                    edits.arrangement = Some(arrangement);
                    let _ = store.set_recipe_edits(&edits);
                    let _ = store.set_shown_by(ShownBy::WhatItDoes);
                }
                if let Some(my) = self.make_yours.as_mut() {
                    if old_look != arrangement {
                        my.was = Some((old_look, crate::clock::now()));
                    }
                    let index = LOOKS.iter().position(|l| *l == arrangement);
                    if let Some(i) = index {
                        my.press = Some((["1", "2", "3"][i], crate::clock::now()));
                    }
                }
                sound::play(Moment::Select);
                self.show_features_again(false, cx);
                cx.notify();
            }
            Change::ShownBy(shown_by) => {
                if let Ok(store) = Store::open(&Store::default_path(&root)) {
                    let _ = store.set_shown_by(shown_by);
                }
                sound::play(Moment::Select);
                cx.notify();
            }
            Change::Words(words) => {
                if let Ok(store) = Store::open(&Store::default_path(&root)) {
                    let _ = store.set_words(words);
                }
                let found = agent_view::found_agents(cx).unwrap_or(&[]);
                let chosen = chosen_agent(&cx.global::<ThemeStore>().settings, found);
                let estimate = if chosen.is_some() {
                    self.shown_features_update_estimate(&root, chosen.as_ref())
                } else {
                    0
                };
                if let Some(my) = self.make_yours.as_mut() {
                    my.screen.ask_again = Some(estimate);
                }
                sound::play(Moment::Select);
                cx.notify();
            }
            Change::OpenAgentScreen => {
                sound::play(Moment::View);
                // Keep `self.make_yours` open underneath so closing the agent
                // screen returns straight to B5 with the updated agent name.
                self.open_agent_screen(cx);
            }
            Change::Spend(rule) => {
                cx.update_global::<ThemeStore, _>(|store, _| store.set_spend(rule));
                sound::play(Moment::Select);
                cx.notify();
            }
            Change::Show(key) => {
                if let Ok(store) = Store::open(&Store::default_path(&root)) {
                    let _ = store.hide_feature(&key, false);
                }
                sound::play(Moment::Press);
                self.show_features_again(false, cx);
                self.rebuild_make_yours_scenes();
                cx.notify();
            }
            Change::AskAgain => {
                if let Some(running) = self.active_run_agent() {
                    if let Some(my) = self.make_yours.as_mut() {
                        my.screen.already_running = Some(running);
                    }
                    sound::play(Moment::Cannot);
                    cx.notify();
                    return;
                }
                let found = agent_view::found_agents(cx).unwrap_or(&[]).to_vec();
                let settings = cx.global::<ThemeStore>().settings.clone();
                let Some(agent) = chosen_agent(&settings, &found) else {
                    if let Some(my) = self.make_yours.as_mut() {
                        my.screen.no_agent = true;
                    }
                    sound::play(Moment::Cannot);
                    cx.notify();
                    return;
                };
                let keys = self.shown_feature_keys(&root);
                if keys.is_empty() {
                    cx.notify();
                    return;
                }
                let estimate = update_estimate_for(&root, None, Some(&agent), &keys) as usize;
                if settings.spend == SpendRule::AskOncePerProject {
                    cx.global_mut::<ThemeStore>().allow_explain(&root, &agent);
                }
                if !self.parts.shows(&root) {
                    self.parts.switch(&root);
                }
                self.parts.show_by_feature();
                self.parts
                    .begin_explain(ExplainRun::update_all(&root, None, agent, keys, estimate));
                self.make_yours = None;
                sound::play(Moment::AgentStart);
                self.start_explain(cx);
            }
            Change::Ask(wish) => {
                if let Some(running) = self.active_run_agent() {
                    if let Some(my) = self.make_yours.as_mut() {
                        my.screen.already_running = Some(running);
                    }
                    sound::play(Moment::Cannot);
                    cx.notify();
                    return;
                }
                let found = agent_view::found_agents(cx).unwrap_or(&[]).to_vec();
                let settings = cx.global::<ThemeStore>().settings.clone();
                let Some(agent) = chosen_agent(&settings, &found) else {
                    if let Some(my) = self.make_yours.as_mut() {
                        my.screen.no_agent = true;
                    }
                    sound::play(Moment::Cannot);
                    cx.notify();
                    return;
                };
                let estimate = recipe_estimate_for(&root, None, Some(&agent), &wish) as usize;
                if let Some(my) = self.make_yours.as_mut() {
                    my.screen.running_recipe = true;
                    my.screen.recipe_error = None;
                    my.screen.said_recipe = None;
                }
                self.parts
                    .begin_explain(ExplainRun::recipe(&root, None, agent, wish, estimate));
                sound::play(Moment::AgentStart);
                self.start_explain(cx);
            }
            Change::Stop => {
                if let Some(run) = self.parts.explain.as_mut() {
                    run.stop();
                }
                sound::play(Moment::Press);
                cx.notify();
            }
            Change::Done => {
                let shown_by = self
                    .make_yours
                    .take()
                    .map_or(ShownBy::WhatItDoes, |my| my.screen.shown_by());
                match shown_by {
                    ShownBy::WhatItDoes => {
                        if !self.parts.shows(&root) {
                            self.parts.switch(&root);
                        }
                        if !self.parts.shows_by_feature() {
                            self.parts.show_by_feature();
                        }
                    }
                    ShownBy::WhereItRuns => {
                        if !self.parts.shows(&root) {
                            self.parts.switch(&root);
                        }
                        if self.parts.shows_by_feature() {
                            self.parts.switch_exact();
                        }
                    }
                    ShownBy::Folder => {
                        if self.parts.shows(&root) {
                            self.parts.switch(&root);
                        }
                    }
                }
                sound::play(Moment::View);
                cx.notify();
            }
        }
    }
}
