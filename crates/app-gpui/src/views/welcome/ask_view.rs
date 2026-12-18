//! Floating code-verified Ask bar controller for `ShellWindow`: open/close
//! transitions, keyboard input, async agent submission, anchor focusing, and
//! overlay rendering over the Map and Story workspaces.

use super::*;
use crate::views::ask_bar::{render_ask_bar, render_ask_trigger, AskBarActions, AskBarProps};

impl ShellWindow {
    /// Opens the floating code-verified Ask bar, optionally pre-seeding a question.
    pub(super) fn open_ask_bar(
        &mut self,
        seed: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.overlays.themes.close_now();
        self.overlays.projects.close_now();
        self.overlays.search.close_now();
        self.reset_search_caret();
        self.story_picked_block = None;
        if self.parts.selected_screen_id().is_some() {
            self.parts.selected = None;
        }
        self.overlays.ask.open_if_needed();
        self.ask_bar.open_with_seed(seed);
        window.focus(&self.ask_focus);
        sound::play(Moment::Select);
        cx.notify();
    }

    /// Closes the floating Ask bar with a smooth exit transition (instant under
    /// Motion: Less) and restores window focus.
    pub(super) fn close_ask_bar(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.overlays.ask.begin_close() {
            overlays::CloseTransition::AlreadyClosed => {}
            overlays::CloseTransition::ClosedImmediately => {
                self.ask_bar.open = false;
                self.ask_bar.clear_error();
                window.focus(&self.root_focus);
                sound::play(Moment::View);
                cx.notify();
            }
            overlays::CloseTransition::Animate(gen) => {
                window.focus(&self.root_focus);
                sound::play(Moment::View);
                cx.notify();
                self.spawn_slot_close(gen, cx, |view, g| {
                    if view.overlays.ask.finish_close(g) {
                        view.ask_bar.open = false;
                        view.ask_bar.clear_error();
                        true
                    } else {
                        false
                    }
                });
            }
        }
    }

    /// Handles typing, Backspace, Enter (submit), and Escape (close) inside the Ask input.
    fn handle_ask_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.overlays.ask.is_visible() {
            return;
        }
        if event.keystroke.modifiers.platform || event.keystroke.modifiers.control {
            return;
        }
        let key = event.keystroke.key.as_str();
        match key {
            "escape" => {
                cx.stop_propagation();
                self.close_ask_bar(window, cx);
            }
            "enter" => {
                cx.stop_propagation();
                self.submit_ask_question(cx);
            }
            "backspace" => {
                cx.stop_propagation();
                if self.ask_bar.pop_char() {
                    cx.notify();
                }
            }
            "space" => {
                cx.stop_propagation();
                self.ask_bar.push_char(' ');
                cx.notify();
            }
            _ => {
                if let Some(text) = &event.keystroke.key_char {
                    let mut pushed = false;
                    for ch in text.chars() {
                        if !ch.is_control() {
                            self.ask_bar.push_char(ch);
                            pushed = true;
                        }
                    }
                    if pushed {
                        cx.stop_propagation();
                        cx.notify();
                    }
                }
            }
        }
    }

    /// Focuses the 3D scene onto the first verified anchor of an `AskAnswer`.
    pub(super) fn focus_ask_answer(
        &mut self,
        answer: &und_core::explain::AskAnswer,
        cx: &mut Context<Self>,
    ) {
        let Some(proj) = self.project.as_ref() else {
            return;
        };
        let Some(picture) = self.parts.picture(&proj.root) else {
            return;
        };
        let (scene, words) = self.parts.active_scene_and_words(&picture);
        for anchor in &answer.anchors {
            if let Some(node_id) = anchor.node.as_deref() {
                let file_id = node_id.split('#').next().unwrap_or(node_id);
                if let Some(target) = focus_target_for_file(scene, words, &proj.index, file_id) {
                    match target {
                        FocusTarget::Block(b) => {
                            self.parts.selected =
                                Some(crate::canvas::parts_frame::Target::Block(b));
                            cx.notify();
                            return;
                        }
                        FocusTarget::Slab(s) => {
                            if let Some(first_block) = scene
                                .grounds
                                .get(s.ground)
                                .and_then(|g| g.slabs.get(s.slab))
                                .and_then(|slab| (!slab.blocks.is_empty()).then_some(0))
                            {
                                self.parts.selected =
                                    Some(crate::canvas::parts_frame::Target::Block(
                                        und_core::layout_parts::BlockRef {
                                            ground: s.ground,
                                            slab: s.slab,
                                            block: first_block,
                                        },
                                    ));
                                cx.notify();
                                return;
                            }
                        }
                        FocusTarget::Ground(g) => {
                            self.parts.selected =
                                Some(crate::canvas::parts_frame::Target::Feature(g));
                            cx.notify();
                            return;
                        }
                    }
                }
            }
        }
    }

    /// Navigates to a clicked verified `AskAnchor` (walks its feature or opens its code).
    fn activate_ask_anchor(
        &mut self,
        anchor: und_core::explain::AskAnchor,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(node_id) = anchor.node.as_deref() {
            let file_id = node_id.split('#').next().unwrap_or(node_id).to_string();
            self.jump_to_file(file_id, window, cx);
            return;
        }
        if let Some(feature_key) = anchor.feature.as_deref() {
            self.walk_feature_by_key(feature_key, window, cx);
        }
    }

    /// Runs the current Ask bar question asynchronously through the configured
    /// coding agent, verifies every referenced anchor against the exact map,
    /// saves it to `.und`, and focuses the 3D scene onto the verified anchors.
    pub(super) fn submit_ask_question(&mut self, cx: &mut Context<Self>) {
        let question = self.ask_bar.query.trim().to_string();
        if question.is_empty() {
            self.ask_bar
                .set_error("type a question about this codebase first".to_string());
            sound::play(Moment::Cannot);
            cx.notify();
            return;
        }
        let Some(proj) = self.project.as_ref() else {
            return;
        };
        let found = agent_view::found_agents(cx).unwrap_or(&[]).to_vec();
        let chosen = crate::theme::chosen_agent(&cx.global::<ThemeStore>().settings, &found);
        let Some(agent) = chosen else {
            self.ask_bar.set_no_agent();
            sound::play(Moment::Cannot);
            cx.notify();
            return;
        };

        let root = proj.root.clone();
        let index = Arc::clone(&proj.index);
        let explained = self
            .current_picture()
            .as_deref()
            .and_then(explained_of)
            .cloned();

        self.ask_bar.cancel_running();
        let gen = self.ask_bar.generation;
        let cancel = Arc::clone(&self.ask_bar.cancel);
        self.ask_bar.set_loading(agent.name());
        sound::play(Moment::Press);
        cx.notify();

        let weak = cx.weak_entity();
        cx.spawn(async move |_, cx| {
            let outcome = cx
                .background_executor()
                .spawn(async move {
                    let store = Store::open_for_project(&root).ok();
                    let task = und_core::explain::ask_task_with_root(
                        &index,
                        explained.as_ref(),
                        Some(&root),
                        store.as_ref(),
                        &question,
                    )
                    .map_err(|e| e.to_string())?;
                    let output = und_core::agents::run(
                        &agent,
                        &task.text,
                        und_core::agents::Limits::with_timeout(Duration::from_secs(90)),
                        &cancel,
                        |_| {},
                    )
                    .map_err(|e| e.to_string())?;
                    let answer = und_core::explain::parse_and_check_ask(
                        &index,
                        explained.as_ref(),
                        &question,
                        &output.text,
                    )
                    .map_err(|e| e.to_string())?;
                    if let Some(rw_store) = store.as_ref() {
                        let _ = und_core::explain::save_ask_answer(rw_store, answer.clone());
                    }
                    Ok::<und_core::explain::AskAnswer, String>(answer)
                })
                .await;

            let _ = weak.update(cx, |this, cx| {
                if this.ask_bar.generation != gen {
                    return;
                }
                match outcome {
                    Ok(answer) => {
                        this.ask_bar.set_answer(answer.clone());
                        this.focus_ask_answer(&answer, cx);
                        sound::play(Moment::AgentDone);
                    }
                    Err(err) => {
                        this.ask_bar.set_error(err.to_lowercase());
                        sound::play(Moment::Error);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Renders the top-right floating Ask trigger pill or expanded Ask bar.
    pub(super) fn render_ask_overlay(
        &self,
        theme: &ThemeTokens,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let proj = self.project.as_ref()?;
        if !self.overlays.ask.is_visible() {
            let weak_open = cx.weak_entity();
            return Some(render_ask_trigger(
                theme,
                Rc::new(move |window, cx| {
                    let _ = weak_open.update(cx, |this, cx| {
                        this.open_ask_bar(None, window, cx);
                    });
                }),
            ));
        }
        let pic = self.current_picture();
        let explained = pic.as_deref().and_then(explained_of);

        let (
            weak_close,
            weak_submit,
            weak_stop,
            weak_key,
            weak_anchor,
            weak_walk,
            weak_code,
            weak_hist,
            weak_suggest,
            weak_settings,
        ) = (
            cx.weak_entity(),
            cx.weak_entity(),
            cx.weak_entity(),
            cx.weak_entity(),
            cx.weak_entity(),
            cx.weak_entity(),
            cx.weak_entity(),
            cx.weak_entity(),
            cx.weak_entity(),
            cx.weak_entity(),
        );

        Some(render_ask_bar(
            AskBarProps {
                state: &self.ask_bar,
                focus_handle: &self.ask_focus,
                index: &proj.index,
                explained,
                project_name: &proj.name,
                open_gen: self.overlays.ask.open_gen(),
                closing: self.overlays.ask.is_closing(),
                theme,
            },
            AskBarActions {
                on_close: Rc::new(move |window, cx| {
                    let _ = weak_close.update(cx, |this, cx| this.close_ask_bar(window, cx));
                }),
                on_submit: Rc::new(move |_window, cx| {
                    let _ = weak_submit.update(cx, |this, cx| this.submit_ask_question(cx));
                }),
                on_stop: Rc::new(move |_window, cx| {
                    let _ = weak_stop.update(cx, |this, cx| {
                        this.ask_bar.cancel_running();
                        cx.notify();
                    });
                }),
                on_key_down: Rc::new(move |event, window, cx| {
                    let _ = weak_key.update(cx, |this, cx| {
                        this.handle_ask_key_down(event, window, cx);
                    });
                }),
                on_click_anchor: Rc::new(move |anchor, window, cx| {
                    let _ = weak_anchor.update(cx, |this, cx| {
                        this.activate_ask_anchor(anchor.clone(), window, cx);
                    });
                }),
                on_walk_answer: Rc::new(move |window, cx| {
                    let _ = weak_walk.update(cx, |this, cx| {
                        let feat_key = this
                            .ask_bar
                            .active_answer
                            .as_ref()
                            .and_then(|a| a.anchors.iter().find_map(|an| an.feature.clone()));
                        if let Some(key) = feat_key {
                            this.walk_feature_by_key(&key, window, cx);
                        }
                    });
                }),
                on_show_code: Rc::new(move |window, cx| {
                    let _ = weak_code.update(cx, |this, cx| {
                        let anchor =
                            this.ask_bar.active_answer.as_ref().and_then(|a| {
                                a.anchors.iter().find(|an| an.node.is_some()).cloned()
                            });
                        if let Some(anchor) = anchor {
                            this.activate_ask_anchor(anchor, window, cx);
                        }
                    });
                }),
                on_select_history: Rc::new(move |idx, _window, cx| {
                    let _ = weak_hist.update(cx, |this, cx| {
                        this.ask_bar.select_history(idx);
                        if let Some(ans) = this.ask_bar.active_answer.clone() {
                            this.focus_ask_answer(&ans, cx);
                        }
                        cx.notify();
                    });
                }),
                on_pick_suggestion: Rc::new(move |prompt, window, cx| {
                    let _ = weak_suggest.update(cx, |this, cx| {
                        this.ask_bar.query = prompt;
                        window.focus(&this.ask_focus);
                        this.submit_ask_question(cx);
                    });
                }),
                on_open_agent_settings: Rc::new(move |window, cx| {
                    let _ = weak_settings.update(cx, |this, cx| {
                        this.close_ask_bar(window, cx);
                        this.open_settings(SettingsSection::Agents, cx);
                    });
                }),
            },
        ))
    }
}
