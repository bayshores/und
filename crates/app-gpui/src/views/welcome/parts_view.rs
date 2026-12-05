//! The Map tab with the new picture of a project with a web app and a
//! server (`canvas::parts`): what its keys and clicks do. A project that
//! does not fit the picture keeps the building, and `B` switches between
//! the two when both exist.

use super::*;
use crate::canvas::parts::{
    CatchUpFocus, FeatureKey, FocusTarget, PartsClick, PartsPicture, TabFocus, HIDE_LEN, PRESS_DOWN,
};
use crate::canvas::parts_edit::{Answer, EditChange, EditKey, FeatureEdit};
use crate::canvas::parts_follow::StopOn;
use crate::canvas::parts_frame::{ActionKey, PartsColors, Target};
use crate::canvas::parts_paint::{render_parts_canvas, PartsActions, PartsCanvasProps};
use crate::sound::{self, Moment};
use und_core::layout_parts::BlockRef;

impl ShellWindow {
    /// `true` when the open project has its bespoke 3D picture (`Parts`).
    pub(super) fn shows_parts(&self) -> bool {
        self.project
            .as_ref()
            .is_some_and(|proj| self.parts.shows(&proj.root))
    }

    /// The bespoke 3D picture, for the Map tab (no tab-focus overlay).
    pub(super) fn parts_element(
        &mut self,
        theme: &ThemeTokens,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        self.parts.set_tab_focus(None, None, false);
        self.render_parts_element(theme, window, cx)
    }

    /// The bespoke 3D picture with a tab-specific focus overlay (Story, Quiz,
    /// Changes, or Catch-Up).
    pub(super) fn parts_focus_element(
        &mut self,
        theme: &ThemeTokens,
        focus_key: u64,
        focus: TabFocus,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let glides = !platform::reduce_motion_enabled();
        self.parts
            .set_tab_focus(Some(focus_key), Some(focus), glides);
        self.render_parts_element(theme, window, cx)
    }

    fn render_parts_element(
        &mut self,
        theme: &ThemeTokens,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.shows_parts() {
            return None;
        }
        if self.parts.tab_focus.is_none() {
            self.refresh_offer(cx);
        }
        // "What it does" on the exact picture brings the offer back when
        // an agent is chosen and found (issue #427).
        let found = agent_view::found_agents(cx).unwrap_or(&[]);
        self.parts.can_offer =
            crate::theme::chosen_agent(&cx.global::<ThemeStore>().settings, found).is_some();
        if self.parts.take_entered_by_feature() {
            self.maybe_auto_update(cx);
        }
        if self.parts.lights.is_none() && self.parts.features().is_some() {
            self.refresh_lights();
        }
        let picture = self.parts.picture(&self.project.as_ref()?.root)?;
        self.parts.sync_pointer_hover();
        let window_active = window.is_window_active();
        self.parts.sync_window_active(window_active);
        let reduce_motion = platform::reduce_motion_enabled();
        let begins = !self.parts.has_begun();
        let t = self.parts.seconds();
        // Compute `mode` before `keeps_moving` so `glass_moves` reflects this
        // frame rather than being 1 frame stale.
        let mode = self.parts.mode_now();
        if begins {
            // The picture builds itself from this frame on: a soft tap as
            // its blocks land, and "ready" with the last one.
            let (scene, _) = mode.scene(&picture);
            let blocks = crate::canvas::parts_frame::rising_count(scene);
            sound::picture_builds(Instant::now(), blocks, reduce_motion); // real clock: the sound player plays in real time
        }
        // Ask for the next frame only while something actively moves; sleep on
        // a one-shot timer across quiet bridge-light pauses and caret edges,
        // and stop completely while the window is inactive.
        let scene_moving = self.parts.keeps_moving(reduce_motion, true);
        let keeps_moving = window_active && scene_moving;
        if keeps_moving {
            self.parts.clear_wake();
            crate::anim::request_next_frame(window, cx, "parts");
        } else if let Some(delay) = self.parts.next_wake_delay(reduce_motion, window_active) {
            let target = crate::clock::now() + delay;
            if !self.parts.has_wake_near(target) {
                let handle = cx.entity().downgrade();
                let task = cx.spawn(async move |_, cx| {
                    cx.background_executor().timer(delay).await;
                    let _ = handle.update(cx, |this, cx| {
                        this.parts.clear_wake();
                        cx.notify();
                    });
                });
                self.parts.set_wake(target, task);
            }
        } else {
            self.parts.clear_wake();
        }
        let (on_press, on_move, on_release, on_scroll, on_leave) = (
            cx.weak_entity(),
            cx.weak_entity(),
            cx.weak_entity(),
            cx.weak_entity(),
            cx.weak_entity(),
        );
        Some(render_parts_canvas(PartsCanvasProps {
            picture,
            camera: self.parts.camera_now(),
            colors: PartsColors::of(theme),
            background: theme.canvas_bg,
            t,
            reduce_motion,
            pointer: self.parts.pointer_for_frame(),
            press: self.parts.press_now(),
            over_button: self.parts.over_button(),
            mode,
            fading: self.parts.fading(),
            cache_settled: !scene_moving,
            memo: self.parts.memo.clone(),
            painted_at: self.parts.painted_at.clone(),
            actions: PartsActions {
                on_press: Rc::new(move |position, _window, cx| {
                    let _ = on_press.update(cx, |this, cx| {
                        this.parts.press_at(position);
                        cx.notify();
                    });
                }),
                on_move: Rc::new(move |position, pressed, _window, cx| {
                    let _ = on_move.update(cx, |this, cx| {
                        let mut changed = this.parts.pointer_moved(position, pressed);
                        if !pressed && this.parts.edit.carrying() {
                            if let Some(g) = this.parts.carry_ground_at(position) {
                                if let Answer::Change(change) = this.parts.carry_to_ground(g) {
                                    this.edit_change(change, cx);
                                    changed = false;
                                }
                            }
                        }
                        if changed {
                            cx.notify();
                        }
                    });
                }),
                on_release: Rc::new(move |position, window, cx| {
                    let _ = on_release.update(cx, |this, cx| {
                        this.parts_released(position, window, cx);
                    });
                }),
                on_scroll: Rc::new(move |dx, dy, zooms, _window, cx| {
                    let _ = on_scroll.update(cx, |this, cx| {
                        // Over the tray of a block's code, the wheel
                        // scrolls its code. As in GPUI's own lists, a
                        // negative delta goes on toward the end.
                        let over = this
                            .parts
                            .pointer
                            .is_some_and(|at| this.parts.over_tray(at));
                        if over && !zooms && dy.abs() > 0.5 {
                            let delta = if dy < 0.0 { 1 } else { -1 };
                            if this.parts.scroll_block_code(delta)
                                || this.parts.scroll_follow(delta)
                            {
                                cx.notify();
                            }
                            return;
                        }
                        if zooms {
                            this.parts.zoom_by((dy * 0.0035).clamp(-0.18, 0.18), false);
                        } else {
                            this.parts.pan_by(dx, dy);
                        }
                        cx.notify();
                    });
                }),
                on_leave: Rc::new(move |_window, cx| {
                    let _ = on_leave.update(cx, |this, cx| {
                        if this.parts.pointer_left() {
                            cx.notify();
                        }
                    });
                }),
            },
        }))
    }

    /// A release of the mouse button over the picture: a click does the
    /// main thing of what it is on at once. On a block it opens its code
    /// as a click on the building does, on a bridge or its tag it shows
    /// what happens (follows its request), on a feature's name it shows
    /// how it works, on a button it presses it.
    fn parts_released(
        &mut self,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let PartsClick::Target(target) = self.parts.release(position) else {
            return;
        };
        if let Some(focus) = self.parts.tab_focus.clone() {
            match focus.as_ref() {
                TabFocus::Quiz(quiz) => {
                    if !quiz.answered {
                        let picked = match target {
                            Some(Target::QuizChoice(idx)) => Some(idx),
                            Some(Target::Block(block)) => quiz
                                .choices
                                .iter()
                                .find(|c| match c.target {
                                    FocusTarget::Block(b) => b == block,
                                    FocusTarget::Slab(s) => {
                                        s.ground == block.ground && s.slab == block.slab
                                    }
                                    FocusTarget::Ground(_) => false,
                                })
                                .map(|c| c.index),
                            _ => None,
                        };
                        if let Some(choice_idx) = picked {
                            if let Some(proj) = self.project.as_mut() {
                                if proj.quiz.pick_choice(&proj.index, choice_idx) {
                                    cx.notify();
                                }
                            }
                        }
                    }
                }
                TabFocus::CatchUp(CatchUpFocus::Question(quiz)) => {
                    if !quiz.answered {
                        let picked = match target {
                            Some(Target::QuizChoice(idx)) => Some(idx),
                            Some(Target::Block(block)) => quiz
                                .choices
                                .iter()
                                .find(|c| match c.target {
                                    FocusTarget::Block(b) => b == block,
                                    FocusTarget::Slab(s) => {
                                        s.ground == block.ground && s.slab == block.slab
                                    }
                                    FocusTarget::Ground(_) => false,
                                })
                                .map(|c| c.index),
                            _ => None,
                        };
                        if let Some(choice_idx) = picked {
                            self.answer_catch_up(choice_idx, cx);
                        }
                    }
                }
                TabFocus::Changes(_) => {
                    if let Some(path) = self.parts.changed_file_at(position) {
                        if let Some(proj) = self.project.as_mut() {
                            if proj.changes.selected_file.as_deref() != Some(path.as_str()) {
                                sound::play(Moment::Select);
                                self.sheet_anim_gen = self.sheet_anim_gen.wrapping_add(1);
                            }
                            proj.changes.selected_file = Some(path);
                            proj.changes.copied_notice = None;
                            cx.notify();
                        }
                    }
                }
                TabFocus::Story(_) => {
                    self.inspect_story_target(target, cx);
                }
                TabFocus::CatchUp(_) => {}
            }
            return;
        }
        if self.parts.explain.is_some() {
            if let Some(Target::Key(key)) = target {
                self.click_action(key, cx);
            }
            return;
        }
        if self.parts.candidate_picker.is_some() {
            match target {
                Some(Target::Key(key)) => self.press_action(key, cx),
                Some(Target::ScreenCandidate(idx)) => self.pick_project_candidate_at(idx, cx),
                _ => {}
            }
            return;
        }
        if self.parts.pending_screen.is_some() {
            match target {
                Some(Target::Key(key)) => self.press_action(key, cx),
                Some(Target::Block(block)) if self.parts.select_pending_block(block) => {
                    sound::play(Moment::Select);
                    cx.notify();
                }
                _ => {}
            }
            return;
        }
        if self.parts.shows_lights() {
            match target {
                Some(Target::Key(key)) => self.press_action(key, cx),
                Some(Target::Feature(g)) => {
                    let feature = self
                        .parts
                        .features()
                        .and_then(|f| f.scene.grounds.get(g)?.feature);
                    if let Some(feature) = feature {
                        if self.parts.start_walk(feature) {
                            sound::play(Moment::View);
                            cx.notify();
                        } else {
                            self.parts.item_cannot(Target::Feature(g));
                            sound::play(Moment::Cannot);
                            cx.notify();
                        }
                    } else {
                        self.parts.item_cannot(Target::Feature(g));
                        sound::play(Moment::Cannot);
                        cx.notify();
                    }
                }
                _ => {}
            }
            return;
        }
        if self.parts.edit.carrying() {
            match target {
                Some(Target::Key(key)) => self.click_action(key, cx),
                Some(Target::WalkExplainInput) => {
                    window.focus(&self.root_focus);
                    sound::play(Moment::Select);
                    cx.notify();
                }
                Some(Target::WalkWarningPill) => {
                    self.parts.walk_warning_expanded = !self.parts.walk_warning_expanded;
                    sound::play(Moment::Select);
                    cx.notify();
                }
                Some(Target::TrayOpenFile) => {
                    if let Some((rel_path, line)) = self.parts.active_tray_file() {
                        self.open_project_file(&rel_path, line, cx);
                    }
                }
                Some(Target::Feature(g)) => {
                    if let Answer::Change(change) = self.parts.carry_to_ground(g) {
                        self.edit_change(change, cx);
                    }
                }
                Some(Target::Block(block)) => {
                    if let Answer::Change(change) = self.parts.carry_to_ground(block.ground) {
                        self.edit_change(change, cx);
                    }
                }
                _ => {
                    if let Some(g) = self.parts.carry_ground_at(position) {
                        if let Answer::Change(change) = self.parts.carry_to_ground(g) {
                            self.edit_change(change, cx);
                        }
                    }
                }
            }
            return;
        }
        if self.parts.click_feature(target) {
            // A click on a feature's name does the main thing at once:
            // "how it works", as Enter would on the chosen name. A feature
            // with no walk answers with a shake/dim and the "cannot" sound
            // instead of a silent dead click. A click on a block of it
            // chooses the block, and its buttons show.
            if let Some(Target::Feature(g)) = target {
                if self.parts.ground_has_walk(g) {
                    self.press_action(ActionKey::WalkThis, cx);
                } else {
                    self.parts.item_cannot(Target::Feature(g));
                    self.parts.button_cannot(ActionKey::WalkThis);
                    sound::play(Moment::Cannot);
                    cx.notify();
                }
            } else {
                sound::play(Moment::Select);
                cx.notify();
            }
            return;
        }
        match target {
            Some(Target::Block(block)) if self.parts.found.is_some() => {
                // On the found places, a click on a numbered one chooses it.
                if self.parts.choose_found_on(StopOn::Block(block)) {
                    sound::play(Moment::Select);
                    self.sync_found_pin();
                    cx.notify();
                }
            }
            Some(Target::Block(block)) => {
                self.parts.leave(false);
                sound::play(Moment::Select);
                self.open_parts_block(block, cx);
            }
            Some(Target::Bridge(bridge)) => {
                if self.parts.start_following(bridge) {
                    sound::play(Moment::View);
                    cx.notify();
                } else {
                    self.parts.item_cannot(Target::Bridge(bridge));
                    sound::play(Moment::Cannot);
                    cx.notify();
                }
            }
            Some(Target::Screen(id)) => {
                self.parts.screen_warning = None;
                self.parts.edit = Default::default();
                self.parts.selected = Some(Target::Screen(id));
                sound::play(Moment::Select);
                cx.notify();
            }
            Some(Target::Key(key)) => self.click_action(key, cx),
            Some(Target::WalkExplainInput) => {
                window.focus(&self.root_focus);
                sound::play(Moment::Select);
                cx.notify();
            }
            Some(Target::WalkWarningPill) => {
                self.parts.walk_warning_expanded = !self.parts.walk_warning_expanded;
                sound::play(Moment::Select);
                cx.notify();
            }
            Some(Target::TrayOpenFile) => {
                if let Some((rel_path, line)) = self.parts.active_tray_file() {
                    self.open_project_file(&rel_path, line, cx);
                }
            }
            // A click on empty canvas while renaming cancels typing cleanly.
            None if self.parts.edit.typing() => {
                if self.parts.edit_key(EditKey::Esc) != Answer::Pass {
                    sound::play(Moment::Select);
                    cx.notify();
                }
            }
            // A click on empty canvas: deselects a selected screenshot, or
            // flows a block's code back into it.
            // A click on the tray itself is on the code being read.
            None if self.parts.selected_screen_id().is_some() => {
                self.parts.selected = None;
                sound::play(Moment::Select);
                cx.notify();
            }
            None if !self.parts.over_tray(position) && self.parts.close_block_code() => {
                sound::play(Moment::Select);
                cx.notify();
            }
            _ => {}
        }
    }

    /// Shows the code of a block in the tray at the bottom: its own
    /// lines, read from its file. A second click on the same block leaves
    /// it as it is. Also looks up any stored file lesson off the UI thread.
    pub(super) fn open_parts_block(&mut self, block: BlockRef, cx: &mut Context<Self>) {
        if self.parts.block_code_at() == Some(block) {
            return;
        }
        let opened = self.project.as_ref().and_then(|proj| {
            let picture = self.parts.picture(&proj.root)?;
            let code =
                self.parts
                    .mode_now()
                    .block_code(&picture, &proj.index, &proj.root, block)?;
            Some((proj.root.clone(), picture.foreign, code))
        });
        let Some((root, foreign, code)) = opened else {
            if self.folder_gone {
                let path = self.project.as_ref().and_then(|proj| {
                    let picture = self.parts.picture(&proj.root)?;
                    let (_, words) = self.parts.active_scene_and_words(&picture);
                    words
                        .file_ids
                        .get(block.ground)
                        .and_then(|slabs| slabs.get(block.slab))
                        .cloned()
                });
                if let Some(path) = path {
                    self.open_project_file(&path, 1, cx);
                }
            }
            return;
        };
        let path = code.path.clone();
        self.parts.open_block_code(code);
        if !foreign {
            let lookup = self.parts.begin_file_lesson_lookup(path.clone());
            let task = cx.background_executor().spawn({
                let root = root.clone();
                let path = path.clone();
                async move {
                    und_core::store::Store::open(&und_core::store::Store::default_path(&root))
                        .and_then(|store| und_core::enrich::lesson_of(&store, &root, &path))
                        .ok()
                        .flatten()
                }
            });
            cx.spawn(async move |this, cx| {
                let found = task.await;
                let _ = this.update(cx, |view, cx| {
                    let same_project = view.project.as_ref().is_some_and(|proj| proj.root == root);
                    if same_project && view.parts.finish_file_lesson_lookup(lookup, &path, found) {
                        cx.notify();
                    }
                });
            })
            .detach();
        }
        cx.notify();
    }

    /// Escape on the picture: out of following, else out of the chosen
    /// block or bridge. `false` when there was nothing to leave.
    pub(super) fn parts_escape(&mut self, cx: &mut Context<Self>) -> bool {
        let on_map = self.catch_up.is_none()
            && self
                .project
                .as_ref()
                .is_some_and(|proj| proj.active_tab == ActiveTab::Map);
        if !on_map || !self.shows_parts() {
            return false;
        }
        // While picking a project image or pointing at the code behind a new
        // screenshot, Esc cancels cleanly without adding anything.
        if self.parts.candidate_picker.is_some() || self.parts.pending_screen.is_some() {
            self.press_action(ActionKey::CancelScreen, cx);
            return true;
        }
        // The offer, the run and a failed run have an Esc of their own.
        if let Some(FeatureKey::Press(action)) = self.parts.explain_key("escape") {
            self.press_action(action, cx);
            return true;
        }
        // After "Start fresh", Esc keeps the map.
        if self.parts.fresh_asked {
            self.press_action(ActionKey::KeepMap, cx);
            return true;
        }
        if self
            .parts
            .end_change_walk(!platform::reduce_motion_enabled())
        {
            self.select_tab(ActiveTab::Changes, cx);
            return true;
        }
        if self
            .parts
            .end_lesson_walk(!platform::reduce_motion_enabled())
        {
            sound::play(Moment::View);
            cx.notify();
            return true;
        }
        if self.parts.leave(!platform::reduce_motion_enabled()) {
            sound::play(Moment::View);
            cx.notify();
            return true;
        }
        if self.parts.close_block_code() {
            // The block's code flows back into it, and the block is let go.
            self.parts.selected = None;
            sound::play(Moment::Select);
            cx.notify();
            return true;
        }
        // Out of a typed name or a carry, else out of the selected
        // block, else out of the selected feature.
        match self.parts.edit_key(EditKey::Esc) {
            Answer::Pass => {}
            Answer::Took => {
                cx.notify();
                return true;
            }
            Answer::Change(change) => {
                self.edit_change(change, cx);
                return true;
            }
        }
        if self.parts.active_out_of_date().is_some() {
            self.press_action(ActionKey::Later, cx);
            return true;
        }
        if self.parts.set_lights_on(false) {
            sound::play(Moment::View);
            cx.notify();
            return true;
        }
        if self.parts.selected.take().is_some() {
            sound::play(Moment::Select);
            cx.notify();
            return true;
        }
        if self.parts.screen_warning.take().is_some() {
            sound::play(Moment::View);
            cx.notify();
            return true;
        }
        false
    }

    /// The keys of the Map while the picture shows, and `B` while the
    /// building shows instead. `true` when the key was for the picture.
    pub(super) fn parts_key(&mut self, key: &str, back: bool, cx: &mut Context<Self>) -> bool {
        let Some(root) = self.project.as_ref().map(|proj| proj.root.clone()) else {
            return false;
        };
        if self.catch_up.is_some() || !self.parts.shows(&root) {
            return false;
        }
        let glides = !platform::reduce_motion_enabled();
        // While offering project images in "found in your project", arrows/Tab
        // move the selection, Enter picks the highlighted image, F opens the
        // file chooser, and Esc cancels cleanly (#286).
        if self.parts.candidate_picker.is_some() {
            match key {
                "enter" => self.press_action(ActionKey::PickScreenCandidate, cx),
                "f" => self.press_action(ActionKey::ChooseScreenFile, cx),
                "escape" => self.press_action(ActionKey::CancelScreen, cx),
                "left" | "up" => {
                    if self.parts.step_candidate_picker(-1) {
                        sound::play(Moment::Select);
                        cx.notify();
                    } else {
                        sound::play(Moment::Cannot);
                    }
                }
                "right" | "down" => {
                    if self.parts.step_candidate_picker(1) {
                        sound::play(Moment::Select);
                        cx.notify();
                    } else {
                        sound::play(Moment::Cannot);
                    }
                }
                "tab" => {
                    if self.parts.step_candidate_picker(if back { -1 } else { 1 }) {
                        sound::play(Moment::Select);
                        cx.notify();
                    } else {
                        sound::play(Moment::Cannot);
                    }
                }
                _ => {}
            }
            return true;
        }
        // While pointing at the code behind a new screenshot, arrows/Tab move
        // the suggested block, Enter keeps it, and Esc cancels it (#285).
        if self.parts.pending_screen.is_some() {
            match key {
                "enter" => self.press_action(ActionKey::KeepScreen, cx),
                "escape" => self.press_action(ActionKey::CancelScreen, cx),
                "left" | "up" => {
                    if self.parts.step_pending_screen(-1) {
                        sound::play(Moment::Select);
                        cx.notify();
                    } else {
                        sound::play(Moment::Cannot);
                    }
                }
                "right" | "down" => {
                    if self.parts.step_pending_screen(1) {
                        sound::play(Moment::Select);
                        cx.notify();
                    } else {
                        sound::play(Moment::Cannot);
                    }
                }
                "tab" => {
                    if self.parts.step_pending_screen(if back { -1 } else { 1 }) {
                        sound::play(Moment::Select);
                        cx.notify();
                    } else {
                        sound::play(Moment::Cannot);
                    }
                }
                _ => {}
            }
            return true;
        }
        if self.parts.lights.is_none() && self.parts.features().is_some() {
            self.refresh_lights();
        }
        // While the agent is offered, works or failed, its row has the keys.
        if let Some(action) = self.parts.explain_key(key) {
            if let FeatureKey::Press(action) = action {
                self.press_action(action, cx);
            }
            return true;
        }
        // While a block's code shows in the tray, the keys read it: the
        // chosen block stays the one whose code shows. Esc closes the tray
        // and gives the arrow keys back to the picture.
        if self.parts.block_code_at().is_some() {
            if key == "w" {
                if let Some(action) = self.parts.file_key() {
                    self.press_action(action, cx);
                    return true;
                }
            }
            let moved = match key {
                "down" => Some(self.parts.scroll_block_code(1)),
                "up" => Some(self.parts.scroll_block_code(-1)),
                "pagedown" => Some(self.parts.scroll_block_code_by_page(true)),
                "pageup" => Some(self.parts.scroll_block_code_by_page(false)),
                // Space is a page down, and with Shift a page up.
                "space" => Some(self.parts.scroll_block_code_by_page(!back)),
                "home" => Some(self.parts.scroll_block_code_to_end(false)),
                "end" => Some(self.parts.scroll_block_code_to_end(true)),
                // The choice does not leave the block whose code shows.
                "left" | "right" | "tab" => Some(false),
                _ => None,
            };
            if let Some(moved) = moved {
                // Quietly: the code only moves.
                if moved {
                    cx.notify();
                }
                return true;
            }
        }
        // On the picture by feature, `Tab` selects a feature; its keys
        // stand next to its name.
        let edit_key = match key {
            "tab" if back => Some(EditKey::ShiftTab),
            "tab" => Some(EditKey::Tab),
            "enter" => Some(EditKey::Enter),
            "r" => Some(EditKey::Char('r')),
            "h" => Some(EditKey::Char('h')),
            "space" => Some(EditKey::Space),
            "up" => Some(EditKey::Up),
            "down" => Some(EditKey::Down),
            "left" => Some(EditKey::Left),
            "right" => Some(EditKey::Right),
            _ => None,
        };
        if let Some(edit_key) = edit_key {
            match self.parts.edit_key(edit_key) {
                Answer::Pass => {}
                Answer::Took => {
                    match edit_key {
                        EditKey::Char('r') => {
                            self.parts.key_down(ActionKey::Rename);
                        }
                        EditKey::Space if self.parts.edit.carrying() => {
                            self.parts.key_down(ActionKey::Move);
                            self.prepare_carry();
                        }
                        EditKey::Enter => {
                            self.parts.key_down(ActionKey::PutHere);
                        }
                        _ => {}
                    }
                    cx.notify();
                    return true;
                }
                Answer::Change(change) => {
                    self.edit_change(change, cx);
                    return true;
                }
            }
        }
        // On board B3 (picture by feature), M opens "make it yours" (board B5).
        if key == "m"
            && self.parts.shows_by_feature()
            && !self.parts.lights_on
            && self.parts.follow.is_none()
            && self.parts.found.is_none()
            && self.parts.edit.selected.is_none()
            && self.parts.active_out_of_date().is_none()
            && self.parts.explain.is_none()
            && !self.project.as_ref().is_some_and(|proj| proj.foreign)
        {
            self.press_action(ActionKey::MakeYours, cx);
            return true;
        }
        // With a screenshot selected, Delete/Backspace removes it, and arrows
        // cycle among screenshots (#285).
        if self.parts.selected_screen_id().is_some() {
            match key {
                "delete" | "backspace" => {
                    self.press_action(ActionKey::RemoveScreen, cx);
                    return true;
                }
                "left" | "up" => {
                    if self.parts.select_screen_step(-1) {
                        sound::play(Moment::Select);
                        cx.notify();
                    } else {
                        sound::play(Moment::Cannot);
                    }
                    return true;
                }
                "right" | "down" => {
                    if self.parts.select_screen_step(1) {
                        sound::play(Moment::Select);
                        cx.notify();
                    } else {
                        sound::play(Moment::Cannot);
                    }
                    return true;
                }
                _ => {}
            }
        }
        // The picture by feature, a feature walked, and the exact picture
        // shown in its place have keys of their own.
        if let Some(action) = self.parts.feature_key(key) {
            match action {
                FeatureKey::Press(action) => self.press_action(action, cx),
                FeatureKey::Walk(feature) => {
                    if self.parts.start_walk(feature) {
                        sound::play(Moment::View);
                        cx.notify();
                    } else {
                        if let Some(g) = self.parts.feature_ground(feature) {
                            self.parts.item_cannot(Target::Feature(g));
                        }
                        sound::play(Moment::Cannot);
                        cx.notify();
                    }
                }
                FeatureKey::Nothing => {}
            }
            return true;
        }
        // On the picture by feature with no feature selected, arrow keys can
        // select existing screenshots for keyboard-only removal (#285).
        if self.parts.shows_by_feature()
            && self.parts.follow.is_none()
            && self.parts.found.is_none()
            && !self.parts.lights_on
            && self.parts.edit.selected.is_none()
            && matches!(key, "left" | "right" | "up" | "down")
        {
            let by = if matches!(key, "left" | "up") { -1 } else { 1 };
            if self.parts.select_screen_step(by) {
                sound::play(Moment::Select);
                cx.notify();
            } else {
                sound::play(Moment::Cannot);
            }
            return true;
        }
        if key == "r" {
            // A quarter turn, as on the building.
            self.parts.turn_by(if back { -90.0 } else { 90.0 }, glides);
            sound::play(Moment::View);
            cx.notify();
            return true;
        }
        // On the found places: the arrow keys and Tab go from place to
        // place, Enter opens the code, P pins the file.
        if self.parts.found.is_some() {
            let pinned = self.parts.found.as_ref().is_some_and(|found| found.pinned);
            match key {
                "enter" => self.press_action(ActionKey::OpenFound, cx),
                "p" => self.press_action(
                    if pinned {
                        ActionKey::Unpin
                    } else {
                        ActionKey::Pin
                    },
                    cx,
                ),
                "left" | "right" | "up" | "down" | "tab" => {
                    let by = if key == "left" || key == "up" || (key == "tab" && back) {
                        -1
                    } else {
                        1
                    };
                    if self.parts.choose_found(by) {
                        sound::play(Moment::Select);
                        self.sync_found_pin();
                        cx.notify();
                    } else {
                        sound::play(Moment::Cannot);
                    }
                }
                "q" | "b" | "o" | "f" => {}
                _ => return false,
            }
            return true;
        }
        if let Some(at_last) = self
            .parts
            .way()
            .zip(self.parts.follow)
            .map(|(way, follow)| follow.stop + 1 >= way.stops.len())
        {
            match key {
                "enter" if at_last => {
                    let enter = if self.parts.next_request().is_some() {
                        ActionKey::Next
                    } else {
                        ActionKey::Done
                    };
                    self.press_action(enter, cx);
                }
                "enter" => self.press_action(ActionKey::Next, cx),
                "right" if !at_last || self.parts.next_request().is_some() => {
                    self.press_action(ActionKey::Next, cx);
                }
                "left" => self.press_action(ActionKey::Back, cx),
                "down" => {
                    if self.parts.scroll_follow(1) {
                        cx.notify();
                    }
                }
                "up" => {
                    if self.parts.scroll_follow(-1) {
                        cx.notify();
                    }
                }
                "pagedown" => {
                    if self.parts.scroll_follow_by_page(true) {
                        cx.notify();
                    }
                }
                "pageup" => {
                    if self.parts.scroll_follow_by_page(false) {
                        cx.notify();
                    }
                }
                "space" => {
                    if self.parts.scroll_follow_by_page(!back) {
                        cx.notify();
                    }
                }
                "home" => {
                    if self.parts.scroll_follow_to_end(false) {
                        cx.notify();
                    }
                }
                "end" => {
                    if self.parts.scroll_follow_to_end(true) {
                        cx.notify();
                    }
                }
                "q" => {
                    self.parts.leave(false);
                    self.press_action(ActionKey::Quiz, cx);
                }
                // Nothing else walks the picture while following.
                "right" | "tab" | "o" | "f" | "p" => {}
                _ => return false,
            }
            return true;
        }
        match key {
            "enter" => {
                let action = match self.parts.selected {
                    // Its code shows already: nothing to do.
                    Some(Target::Block(block)) if self.parts.block_code_at() == Some(block) => {
                        sound::play(Moment::Cannot);
                        return true;
                    }
                    Some(Target::Block(_)) => ActionKey::Open,
                    Some(Target::Bridge(_)) => ActionKey::FollowThis,
                    _ => ActionKey::Main,
                };
                self.press_action(action, cx);
            }
            "s" if !self
                .parts
                .picture(&root)
                .is_some_and(|picture| picture.commands.is_some()) =>
            {
                self.press_action(ActionKey::AddScreen, cx);
            }
            "q" => self.press_action(ActionKey::Quiz, cx),
            "left" | "right" | "up" | "down" => {
                let (dx, dy) = match key {
                    "left" => (-1, 0),
                    "right" => (1, 0),
                    "up" => (0, -1),
                    _ => (0, 1),
                };
                if self.parts.select_step(dx, dy)
                    || (key == "up" && self.parts.select_screen_step(1))
                {
                    sound::play(Moment::Select);
                    cx.notify();
                } else {
                    sound::play(Moment::Cannot);
                }
            }
            "tab" => {
                if self.parts.select_bridge(back) {
                    sound::play(Moment::Select);
                    cx.notify();
                } else {
                    sound::play(Moment::Cannot);
                }
            }
            // On a map someone else made, F starts fresh (its button
            // stands in the row).
            "f" if self
                .parts
                .picture(&root)
                .is_some_and(|picture| picture.foreign) =>
            {
                let action = if self.parts.fresh_asked {
                    ActionKey::SureFresh
                } else {
                    ActionKey::StartFresh
                };
                self.press_action(action, cx);
            }
            // The building's outline and folder keys have nothing to do
            // here.
            "o" | "f" | "p" => {}
            _ => return false,
        }
        true
    }

    /// A key while a feature's name or end-of-walk explanation is typed:
    /// the letters go to the typed line. `false` when nothing is typed.
    pub(super) fn parts_typing(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) -> bool {
        if !self.shows_parts() {
            return false;
        }
        if self.parts.at_feature_last_stop() {
            match event.keystroke.key.as_str() {
                "backspace" => {
                    self.parts.walk_explain_backspace();
                    cx.notify();
                    return true;
                }
                "enter" => {
                    self.press_action(ActionKey::KeepSaid, cx);
                    return true;
                }
                // Escape leaves the walk (`parts_escape`) and Left steps back (`parts_key`).
                "escape" | "left" => return false,
                "space" => {
                    self.parts.walk_explain_push(' ');
                    cx.notify();
                    return true;
                }
                _ => {
                    let Some(ch) = event
                        .keystroke
                        .key_char
                        .as_deref()
                        .and_then(|text| text.chars().next())
                        .filter(|ch| !ch.is_control())
                    else {
                        return false;
                    };
                    self.parts.walk_explain_push(ch);
                    cx.notify();
                    return true;
                }
            }
        }
        if !self.parts.edit.typing() {
            return false;
        }
        let key = match event.keystroke.key.as_str() {
            "backspace" => EditKey::Backspace,
            "enter" => EditKey::Enter,
            // Escape is the app's "close" action: `parts_escape` takes it.
            "escape" => return false,
            "space" => EditKey::Space,
            "tab" => EditKey::Tab,
            _ => {
                let Some(ch) = event
                    .keystroke
                    .key_char
                    .as_deref()
                    .and_then(|text| text.chars().next())
                    .filter(|ch| !ch.is_control())
                else {
                    return false;
                };
                EditKey::Char(ch)
            }
        };
        if let Answer::Change(change) = self.parts.edit_key(key) {
            self.edit_change(change, cx);
        }
        cx.notify();
        true
    }

    /// Does what the person asked for on a selected feature: walks it,
    /// or renames or hides it in the store and shows the picture again.
    fn edit_change(&mut self, change: EditChange, cx: &mut Context<Self>) {
        let rm = platform::reduce_motion_enabled();
        match change {
            EditChange::Walk(key) => {
                if let Some(feature) = self.parts.feature_place(&key) {
                    if self.parts.start_walk(feature) {
                        self.parts.key_down(ActionKey::WalkThis);
                        sound::play(Moment::View);
                    } else {
                        self.parts.button_cannot(ActionKey::WalkThis);
                        if let Some(g) = self.parts.feature_ground(feature) {
                            self.parts.item_cannot(Target::Feature(g));
                        }
                        sound::play(Moment::Cannot);
                    }
                } else {
                    self.parts.button_cannot(ActionKey::WalkThis);
                    sound::play(Moment::Cannot);
                }
            }
            EditChange::Rename { key, name } => {
                self.parts.key_down(ActionKey::KeepName);
                match self.write_feature(|store| store.rename_feature(&key, name.as_deref())) {
                    Ok(()) => {
                        sound::play(Moment::Press);
                        self.parts.edit.renamed();
                        self.show_features_again(false, cx);
                    }
                    Err(sentence) => {
                        sound::play(Moment::Error);
                        self.parts.edit.refuse(&sentence);
                    }
                }
            }
            EditChange::KeepLast => {
                self.parts.key_down(ActionKey::Hide);
                sound::play(Moment::Error);
            }
            EditChange::Hide(key) => {
                self.parts.key_down(ActionKey::Hide);
                let name = self.parts.shown_name(&key).unwrap_or_else(|| key.clone());
                if rm {
                    match self.write_feature(|store| store.hide_feature(&key, true)) {
                        Ok(()) => {
                            sound::play(Moment::Press);
                            self.parts.hid = Some((key, name));
                            self.show_features_again(false, cx);
                        }
                        Err(sentence) => {
                            sound::play(Moment::Error);
                            self.parts.hide_refused(&key, &sentence);
                        }
                    }
                } else {
                    // It sinks first; once it is down the others close up.
                    let Some(origin_root) = self.project.as_ref().map(|proj| proj.root.clone())
                    else {
                        return;
                    };
                    let generation = self.parts.generation();
                    sound::play(Moment::Press);
                    self.parts.begin_hiding(&key);
                    cx.spawn(async move |this, cx| {
                        cx.background_executor().timer(HIDE_LEN).await;
                        let _ = this.update(cx, |view, cx| {
                            let same_project = view
                                .project
                                .as_ref()
                                .is_some_and(|proj| proj.root == origin_root)
                                && view.parts.generation() == generation
                                && view.parts.is_hiding();
                            if !same_project {
                                return;
                            }
                            match view.write_feature(|store| store.hide_feature(&key, true)) {
                                Ok(()) => {
                                    view.parts.hid = Some((key, name));
                                    view.show_features_again(true, cx);
                                }
                                // The store said no: it rises back, and
                                // says why.
                                Err(sentence) => {
                                    sound::play(Moment::Error);
                                    view.parts.hide_refused(&key, &sentence);
                                }
                            }
                            cx.notify();
                        });
                    })
                    .detach();
                }
            }
            EditChange::Carry { function, to } => {
                if let Some(picture) = self.carry_preview(&function, &to) {
                    self.parts.carry_shows(picture, !rm);
                }
            }
            EditChange::PutBack => {
                self.parts.key_down(ActionKey::PutBack);
                sound::play(Moment::Land);
                self.parts.put_back(!rm);
            }
            EditChange::Move { function, to } => {
                self.parts.key_down(ActionKey::PutHere);
                match self.write_feature(|store| store.move_function(&function, &to)) {
                    Ok(()) => {
                        sound::play(Moment::Land);
                        let (picture, out) = self.features_from_store(cx);
                        if let Some(root) = self.project.as_ref().map(|proj| proj.root.clone()) {
                            self.parts.moved(&root, picture);
                            self.parts.set_out_of_date(out, false);
                            self.refresh_lights();
                        }
                    }
                    Err(sentence) => {
                        sound::play(Moment::Error);
                        self.parts.put_back(!rm);
                        self.parts.move_refused(&function, &sentence);
                    }
                }
            }
        }
        cx.notify();
    }

    /// The picture with the carried block over feature `to`, made when
    /// the block was lifted (`prepare_carry`).
    fn carry_preview(&mut self, _id: &str, to: &str) -> Option<std::rc::Rc<PartsPicture>> {
        self.prepare_carry();
        self.parts.carry_picture(to)
    }

    /// Once a block is lifted: the picture before it was lifted, with its
    /// function moved to each feature it can hover over. The view is
    /// fitted to all of them at once, so it holds still during the carry.
    fn prepare_carry(&mut self) {
        if self.parts.has_carry_pictures() {
            return;
        }
        let keys = self.parts.carry_keys();
        let (Some(proj), Some(base), Some(id), Some(from)) = (
            self.project.as_ref(),
            self.parts.carry_base(),
            self.parts.edit.block.clone(),
            self.parts.edit.selected.clone(),
        ) else {
            return;
        };
        let Some(features) = base.features.as_ref() else {
            return;
        };
        let name = folder_display_name(&proj.root);
        let pictures = keys
            .into_iter()
            .filter_map(|key| {
                if key == from {
                    return Some((key, base.clone()));
                }
                let explained =
                    crate::canvas::parts_edit::moved(&features.said.explained, &id, &key);
                let picture = base.with_features(&proj.index, &explained, &name, &proj.root)?;
                Some((key, std::rc::Rc::new(picture)))
            })
            .collect();
        self.parts.set_carry_pictures(pictures);
    }

    /// Writes a change of the person to the open project's map. The
    /// store's sentence when it refused.
    fn write_feature(
        &self,
        write: impl FnOnce(&und_core::store::Store) -> anyhow::Result<()>,
    ) -> Result<(), String> {
        let proj = self.project.as_ref().ok_or_else(String::new)?;
        let store = und_core::store::Store::open(&und_core::store::Store::default_path(&proj.root))
            .map_err(|error| error.to_string())?;
        write(&store).map_err(|error| error.to_string())
    }

    /// `U` or its button, right after a feature was hidden: the feature
    /// shows again, selected.
    fn show_hidden_again(&mut self, cx: &mut Context<Self>) {
        let Some((key, _)) = self.parts.hid.clone() else {
            return;
        };
        match self.write_feature(|store| store.hide_feature(&key, false)) {
            Ok(()) => {
                self.parts.hid = None;
                self.parts.edit = FeatureEdit {
                    selected: Some(key),
                    ..FeatureEdit::default()
                };
                self.show_features_again(false, cx);
            }
            Err(sentence) => {
                sound::play(Moment::Error);
                self.parts.edit.refuse(&sentence);
            }
        }
        cx.notify();
    }

    /// The picture by feature as the map now says, at once.
    pub(super) fn show_features_again(&mut self, closes: bool, cx: &Context<Self>) {
        let Some(root) = self.project.as_ref().map(|proj| proj.root.clone()) else {
            return;
        };
        let (picture, out) = self.features_from_store(cx);
        self.parts.features_changed(&root, picture, closes);
        self.parts.set_out_of_date(out, false);
        self.refresh_lights();
    }

    /// Rebuilds the cached "lights on" view (board C2) from `understood`
    /// and the open project's features.
    pub(super) fn refresh_lights(&mut self) {
        let cache = self.project.as_ref().and_then(|proj| {
            let picture = self.parts.picture(&proj.root)?;
            crate::canvas::parts::LightsCache::of(
                &proj.root,
                &proj.index,
                &picture,
                &self.understood,
            )
        });
        self.parts.set_lights(cache);
    }

    /// Plays the "light up" and "go dim" sounds when board C2 appears.
    pub(super) fn play_lights_sound(&self) {
        let Some(cache) = self.parts.lights.as_ref() else {
            return;
        };
        let reduce_motion = platform::reduce_motion_enabled();
        let times = sound::LightTimes {
            start: 0.0,
            step: crate::canvas::lights::LIGHT_STEP,
            len: crate::canvas::lights::LIGHT_LEN,
        };
        sound::lights_come_on(
            Instant::now(), // real clock: the sound player plays in real time
            cache.view.lit.len(),
            cache.view.dim.len(),
            times,
            reduce_motion,
        );
    }

    /// Keeps the person's own sentence at the end of a feature's walk,
    /// lighting the feature and returning to board C2.
    fn keep_walk_explanation(&mut self, cx: &mut Context<Self>) {
        let Some(key) = self.parts.walked_feature_key() else {
            return;
        };
        let Some(proj) = self.project.as_ref() else {
            return;
        };
        let Some(feature) = self
            .parts
            .features()
            .and_then(|f| f.said.explained.features.iter().find(|f| f.key == key))
        else {
            return;
        };
        let hashes = und_core::lights::hashes_of(&proj.index, feature);
        let sentence = self.parts.walk_explain.typing.clone();
        let mut next = self.understood.clone();
        if let Err(err) = next.explain(&key, &sentence, hashes) {
            self.parts.walk_explain.refused = Some(err.to_string());
            self.parts.button_cannot(ActionKey::KeepSaid);
            sound::play(Moment::Error);
            cx.notify();
            return;
        }
        if let Err(err) = next.save(&proj.root) {
            self.parts.walk_explain.refused = Some(err.to_string());
            self.parts.button_cannot(ActionKey::KeepSaid);
            sound::play(Moment::Error);
            cx.notify();
            return;
        }
        self.understood = next;
        self.refresh_lights();
        self.parts.leave(!platform::reduce_motion_enabled());
        if self.parts.set_lights_on(true) {
            self.play_lights_sound();
        }
        cx.notify();
    }

    /// The picture of the open project as its map says now, with its
    /// out-of-date summary (board B6).
    fn features_from_store(
        &self,
        cx: &Context<Self>,
    ) -> (
        Option<PartsPicture>,
        Option<crate::canvas::parts_features::OutOfDate>,
    ) {
        let Some(proj) = self.project.as_ref() else {
            return (None, None);
        };
        let root = &proj.root;
        let Ok(store) = und_core::store::Store::open(&und_core::store::Store::default_path(root))
        else {
            return (None, None);
        };
        let picture =
            PartsPicture::from_store(&proj.index, &store, &folder_display_name(root), root);
        let overhead = self.agent_overhead(cx);
        let out = picture
            .as_ref()
            .and_then(|p| p.features.as_ref())
            .and_then(|f| {
                crate::canvas::parts_explain::out_of_date_from_store(
                    &proj.index,
                    &store,
                    root,
                    &f.said.explained,
                    overhead,
                )
            });
        (picture, out)
    }

    /// A button was clicked with the mouse: `mouse_down` and `mouse_up`
    /// already animated the glass press and spring, so run its action right
    /// away without re-playing a key-press sink or waiting for `PRESS_DOWN`.
    fn click_action(&mut self, key: ActionKey, cx: &mut Context<Self>) {
        if !self.parts.can_press(key) {
            self.parts.button_cannot(key);
            sound::play(Moment::Cannot);
            cx.notify();
            return;
        }
        let hover_feature = matches!(key, ActionKey::Rename | ActionKey::Hide)
            .then_some(self.parts.hover_feature)
            .flatten();
        self.parts.clear_press();
        if matches!(key, ActionKey::Next | ActionKey::Back) {
            self.run_action(key, hover_feature, cx);
            return;
        }
        sound::play(key.sound());
        sound::already_heard(|| self.run_action(key, hover_feature, cx));
        cx.notify();
    }

    /// A button is pressed by its key: it goes down at once, and its action
    /// runs when it is down. Its sound plays as the button goes down, not
    /// when the action runs a moment later. An action that cannot be done
    /// shakes its button and plays the "cannot" sound.
    fn press_action(&mut self, key: ActionKey, cx: &mut Context<Self>) {
        if !self.parts.can_press(key) {
            self.parts.button_cannot(key);
            sound::play(Moment::Cannot);
            cx.notify();
            return;
        }
        let fresh = self.parts.key_down(key);
        let hover_feature = matches!(key, ActionKey::Rename | ActionKey::Hide)
            .then_some(self.parts.hover_feature)
            .flatten();
        // A step along the way runs at once, also while the key is held:
        // the step has motion of its own.
        if matches!(key, ActionKey::Next | ActionKey::Back) {
            self.run_action(key, hover_feature, cx);
            return;
        }
        if !fresh {
            return;
        }
        sound::play(key.sound());
        cx.notify();
        if platform::reduce_motion_enabled() {
            sound::already_heard(|| self.run_action(key, hover_feature, cx));
            return;
        }
        let origin_root = self.project.as_ref().map(|proj| proj.root.clone());
        let generation = self.parts.generation();
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(PRESS_DOWN).await;
            let _ = this.update(cx, |view, cx| {
                let same_project = origin_root.as_ref().is_some_and(|root| {
                    view.project.as_ref().is_some_and(|proj| &proj.root == root)
                }) && view.parts.generation() == generation;
                if !same_project {
                    return;
                }
                sound::already_heard(|| view.run_action(key, hover_feature, cx));
            });
        })
        .detach();
    }

    fn run_action(&mut self, key: ActionKey, hover_feature: Option<usize>, cx: &mut Context<Self>) {
        let Some(root) = self.project.as_ref().map(|proj| proj.root.clone()) else {
            return;
        };
        match key {
            // Board B6: update out-of-date features, or hide B6 until
            // another file changes (#242).
            ActionKey::Update => {
                self.start_update(cx);
            }
            ActionKey::Continue => {
                self.start_continue(cx);
            }
            ActionKey::Later => {
                if self.parts.dismiss_out_of_date() {
                    cx.notify();
                }
            }
            // Board C2 ("lights on"): toggle view, walk next unlit feature,
            // copy spoken paragraph, or keep typed explanation (#282).
            ActionKey::Lights => {
                self.refresh_lights();
                if self.parts.set_lights_on(true) {
                    self.play_lights_sound();
                    cx.notify();
                }
            }
            ActionKey::HideLights => {
                if self.parts.set_lights_on(false) {
                    cx.notify();
                }
            }
            ActionKey::LightUp => {
                if let Some(feature) = self
                    .parts
                    .lights_next_key()
                    .and_then(|key| self.parts.feature_place(&key))
                {
                    if self.parts.start_walk(feature) {
                        cx.notify();
                    }
                }
            }
            ActionKey::CopySaid => {
                if let Some(text) = self.parts.lights_said_text() {
                    cx.write_to_clipboard(ClipboardItem::new_string(text));
                    cx.notify();
                }
            }
            ActionKey::KeepSaid => self.keep_walk_explanation(cx),
            // The keys next to a selected feature's name.
            ActionKey::WalkThis
            | ActionKey::Rename
            | ActionKey::Hide
            | ActionKey::KeepName
            | ActionKey::Move
            | ActionKey::PutHere
            | ActionKey::PutBack => {
                if matches!(key, ActionKey::Rename | ActionKey::Hide)
                    && self.parts.edit.selected.is_none()
                {
                    if let Some(g) = hover_feature.or(self.parts.hover_feature) {
                        self.parts.select_feature_ground(g);
                    }
                }
                let key = match key {
                    ActionKey::Rename => EditKey::Char('r'),
                    ActionKey::Hide => EditKey::Char('h'),
                    ActionKey::Move => EditKey::Space,
                    ActionKey::PutBack => EditKey::Esc,
                    _ => EditKey::Enter,
                };
                match self.parts.edit_key(key) {
                    Answer::Change(change) => self.edit_change(change, cx),
                    _ => {
                        self.prepare_carry();
                        cx.notify();
                    }
                }
            }
            ActionKey::ShowAgain => self.show_hidden_again(cx),
            ActionKey::OtherCommands => {
                if self.parts.next_commands(&root) {
                    cx.notify();
                }
            }
            ActionKey::Main | ActionKey::FollowCommand => {
                let first = self
                    .parts
                    .picture(&root)
                    .and_then(|picture| picture.first_way());
                if let Some(bridge) = first {
                    self.parts.start_following(bridge);
                    cx.notify();
                }
            }
            ActionKey::FollowThis => {
                if let Some(Target::Bridge(bridge)) = self.parts.selected {
                    self.parts.start_following(bridge);
                    cx.notify();
                }
            }
            ActionKey::Open => {
                // The chosen block's code, in the tray at the bottom.
                if let Some(Target::Block(block)) = self.parts.selected {
                    self.open_parts_block(block, cx);
                }
            }
            ActionKey::Next | ActionKey::Back => {
                if self
                    .parts
                    .step_walk(if key == ActionKey::Next { 1 } else { -1 })
                {
                    sound::play(Moment::WalkStep);
                    cx.notify();
                } else {
                    sound::play(Moment::Cannot);
                }
            }
            // With no features stored yet, "What it does" brings the offer
            // of the person's agent back (issue #427).
            ActionKey::ByFeature if self.parts.offers_again() => {
                if self.begin_explain(cx) {
                    cx.notify();
                }
            }
            ActionKey::Walk | ActionKey::Exact | ActionKey::ByFeature | ActionKey::GotIt => {
                if self.parts.run_feature_action(key) {
                    if self.parts.take_entered_by_feature() {
                        self.maybe_auto_update(cx);
                    }
                    cx.notify();
                }
            }
            ActionKey::MakeYours => self.open_make_yours(cx),
            ActionKey::OpenFound => {
                let place = self.parts.found.as_ref().and_then(|found| {
                    let place = found.chosen_place()?;
                    Some((place.path.clone(), place.line))
                });
                if let Some((path, line)) = place {
                    self.open_project_file(&path, line, cx);
                }
            }
            ActionKey::Pin | ActionKey::Unpin => {
                let path = self
                    .parts
                    .found
                    .as_ref()
                    .and_then(|found| Some(found.chosen_place()?.path.clone()));
                if let Some(path) = path {
                    self.toggle_pin(&path, cx);
                    self.sync_found_pin();
                }
            }
            ActionKey::Done => {
                let glides = !platform::reduce_motion_enabled();
                if self.parts.end_change_walk(glides) {
                    self.select_tab(ActiveTab::Changes, cx);
                } else {
                    if !self.parts.end_lesson_walk(glides) {
                        self.parts.leave(glides);
                    }
                    cx.notify();
                }
            }
            ActionKey::WalkFile => {
                let started = self
                    .project
                    .as_ref()
                    .is_some_and(|proj| self.parts.start_lesson(&proj.index));
                if started {
                    cx.notify();
                }
            }
            ActionKey::ExplainFile => {
                self.begin_lesson_explain(cx);
            }
            ActionKey::Explain
            | ActionKey::NotNow
            | ActionKey::OtherAgent
            | ActionKey::Stop
            | ActionKey::TryAgain
            | ActionKey::ShowExact => self.run_explain_action(key, cx),
            ActionKey::Quiz => self.select_tab(ActiveTab::Quiz, cx),
            ActionKey::Building => {}
            // Asks first: only the yes moves the map aside.
            ActionKey::StartFresh => {
                self.parts.fresh_asked = true;
                cx.notify();
            }
            ActionKey::KeepMap => {
                self.parts.fresh_asked = false;
                cx.notify();
            }
            ActionKey::SureFresh => {
                if std::mem::take(&mut self.parts.fresh_asked) {
                    self.start_fresh(&root, cx);
                }
            }
            ActionKey::AddScreen => self.prompt_add_screenshot(cx),
            ActionKey::PickScreenCandidate => self.pick_chosen_candidate(cx),
            ActionKey::ChooseScreenFile => self.open_screenshot_file_chooser(cx),
            ActionKey::KeepScreen => self.keep_pending_screen(cx),
            ActionKey::CancelScreen => self.cancel_pending_screen(cx),
            ActionKey::RemoveScreen => self.remove_selected_screen(cx),
        }
    }

    /// Moves the map someone else made aside and scans the project into a new
    /// one of the person's own (`Store::start_fresh`); the picture is then
    /// read again from it.
    fn start_fresh(&mut self, root: &std::path::Path, cx: &mut Context<Self>) {
        let db = und_core::store::Store::default_path(root);
        match und_core::store::Store::start_fresh(&db) {
            Ok(store) => {
                drop(store);
                cx.update_global::<ThemeStore, _>(|store, _| {
                    store.update_recent_explain_progress(root, crate::theme::ExplainProgress::None);
                });
                // The files are the same, so the map would read as
                // unchanged: it is read again in any case.
                self.map_print.clear();
                self.reload_map(true, cx);
            }
            Err(_) => sound::play(Moment::Error),
        }
        cx.notify();
    }

    /// The zoom keys and "Fit" on the picture. `false` when it does not
    /// show.
    pub(super) fn zoom_parts(&mut self, by: Option<f32>, cx: &mut Context<Self>) -> bool {
        let flat_map = self
            .project
            .as_ref()
            .is_some_and(|proj| proj.active_tab == ActiveTab::Map && self.map_flat);
        if !self.shows_parts() || flat_map {
            return false;
        }
        let glides = !platform::reduce_motion_enabled();
        match by {
            Some(by) => self.parts.zoom_by(by, glides),
            None => self.parts.fit(glides),
        }
        cx.notify();
        true
    }
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};
    use std::time::Duration;

    use gpui::{Entity, Modifiers, TestAppContext, VisualTestContext};

    use super::*;
    use crate::config::TestConfigFolder;
    use crate::theme::AppSettings;

    struct ExplainedFixture {
        root: PathBuf,
    }

    impl ExplainedFixture {
        fn new(name: &str) -> Self {
            let root = std::env::temp_dir()
                .join(format!("und-parts-view-test-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&root);
            let repository = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
            crate::canvas::parts::sample::copy_folder(&repository.join("fixtures/webapp"), &root);
            let report = und_core::scan(&und_core::ScanOptions {
                root: root.clone(),
                db_path: None,
                force: true,
            })
            .expect("the fixture scans");
            let mut store = und_core::store::Store::open(&report.db_path).unwrap();
            let answer =
                std::fs::read_to_string(repository.join("crates/core/tests/explain/good.json"))
                    .unwrap();
            und_core::explain::apply_features(&mut store, &answer, "Claude Code")
                .expect("the answer is stored");
            Self { root }
        }

        fn path(&self) -> &Path {
            &self.root
        }
    }

    impl Drop for ExplainedFixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }

    fn step(cx: &mut VisualTestContext) {
        cx.update(|window, _| window.refresh());
        cx.executor().advance_clock(Duration::from_millis(40));
        crate::clock::advance(Duration::from_millis(40));
        cx.run_until_parked();
    }

    fn wait_for(
        window: &Entity<ShellWindow>,
        cx: &mut VisualTestContext,
        what: &str,
        done: impl Fn(&ShellWindow) -> bool,
    ) {
        for _ in 0..400 {
            if window.read_with(cx, |window, _| done(window)) {
                return;
            }
            step(cx);
            std::thread::sleep(Duration::from_millis(5));
        }
        panic!("never happened: {what}");
    }

    fn open_by_feature<'a>(
        project: &ExplainedFixture,
        less_motion: bool,
        cx: &'a mut TestAppContext,
    ) -> (Entity<ShellWindow>, &'a mut VisualTestContext) {
        cx.update(|cx| {
            let _ = crate::assets::load_bundled_fonts(cx);
            let settings = AppSettings {
                less_motion,
                ..AppSettings::default()
            };
            cx.set_global(ThemeStore::new(settings, ThemeMode::Dark, false));
            crate::register_menus(cx);
        });
        let path = project.path().to_path_buf();
        let (window, cx) = cx.add_window_view(|window, cx| {
            ShellWindow::new(Some(path), false, LaunchOverrides::default(), window, cx)
        });
        wait_for(&window, cx, "the project opens", |window| {
            window.project.is_some()
        });
        step(cx);
        cx.simulate_keystrokes("1");
        wait_for(&window, cx, "the picture by feature shows", |window| {
            window.parts.shows_by_feature()
                && window
                    .parts
                    .memo
                    .borrow()
                    .hits
                    .iter()
                    .any(|hit| matches!(hit.target, Target::Feature(_)))
        });
        (window, cx)
    }

    fn hit_center(
        window: &Entity<ShellWindow>,
        cx: &mut VisualTestContext,
        what: &str,
        matches_target: impl Fn(Target) -> bool,
    ) -> Point<Pixels> {
        wait_for(window, cx, what, |window| {
            window
                .parts
                .memo
                .borrow()
                .hits
                .iter()
                .any(|hit| matches_target(hit.target))
        });
        window.read_with(cx, |window, _| {
            let memo = window.parts.memo.borrow();
            let origin = memo.origin.expect("the picture was painted");
            let hit = memo
                .hits
                .iter()
                .find(|hit| matches_target(hit.target))
                .unwrap_or_else(|| panic!("target not found: {what}"));
            gpui::point(
                gpui::px(origin.x + hit.area.origin.x + hit.area.size.width / 2.0),
                gpui::px(origin.y + hit.area.origin.y + hit.area.size.height / 2.0),
            )
        })
    }

    fn block_point(
        window: &Entity<ShellWindow>,
        cx: &mut VisualTestContext,
        ground: usize,
    ) -> Point<Pixels> {
        window.read_with(cx, |window, _| {
            let memo = window.parts.memo.borrow();
            let origin = memo.origin.expect("the picture was painted");
            let room = memo.room.expect("the picture has a size");
            drop(memo);
            for y in (40..room.1 as i32 - 40).step_by(8) {
                for x in (40..room.0 as i32 - 40).step_by(8) {
                    let pt =
                        gpui::point(gpui::px(origin.x + x as f32), gpui::px(origin.y + y as f32));
                    if let Some(Target::Block(block)) = window.parts.target_at(pt) {
                        if block.ground == ground {
                            return pt;
                        }
                    }
                }
            }
            panic!("no block found on ground {ground}");
        })
    }

    fn empty_canvas_point(
        window: &Entity<ShellWindow>,
        cx: &mut VisualTestContext,
    ) -> Point<Pixels> {
        window.read_with(cx, |window, _| {
            let memo = window.parts.memo.borrow();
            let origin = memo.origin.expect("the picture was painted");
            let room = memo.room.expect("the picture has a size");
            drop(memo);
            for y in (20..room.1 as i32 - 20).step_by(12) {
                for x in (20..room.0 as i32 - 20).step_by(12) {
                    let pt =
                        gpui::point(gpui::px(origin.x + x as f32), gpui::px(origin.y + y as f32));
                    if window.parts.target_at(pt).is_none() && !window.parts.over_tray(pt) {
                        return pt;
                    }
                }
            }
            panic!("no empty canvas point found");
        })
    }

    #[gpui::test]
    fn hovering_feature_and_clicking_rename_starts_renaming(cx: &mut TestAppContext) {
        let _config = TestConfigFolder::new();
        let project = ExplainedFixture::new("hover-rename");
        let (window, cx) = open_by_feature(&project, true, cx);

        assert_eq!(
            window.read_with(cx, |w, _| w.parts.edit.selected.clone()),
            None
        );
        let feature_pt = hit_center(&window, cx, "feature 0 name", |t| t == Target::Feature(0));
        cx.simulate_mouse_move(feature_pt, None, Modifiers::none());
        step(cx);

        let rename_pt = hit_center(&window, cx, "hover Rename button", |t| {
            t == Target::Key(ActionKey::Rename)
        });
        cx.simulate_mouse_move(rename_pt, None, Modifiers::none());
        step(cx);
        cx.simulate_click(rename_pt, Modifiers::none());
        step(cx);

        let edit = window.read_with(cx, |w, _| w.parts.edit.clone());
        assert!(
            edit.typing(),
            "clicking hovered Rename should enter rename typing mode, got {edit:?}"
        );
        assert!(edit.selected.is_some());
    }

    #[gpui::test]
    fn hovering_feature_and_clicking_hide_hides_it(cx: &mut TestAppContext) {
        let _config = TestConfigFolder::new();
        let project = ExplainedFixture::new("hover-hide");
        let (window, cx) = open_by_feature(&project, true, cx);

        let feature_pt = hit_center(&window, cx, "feature 0 name", |t| t == Target::Feature(0));
        cx.simulate_mouse_move(feature_pt, None, Modifiers::none());
        step(cx);

        let hide_pt = hit_center(&window, cx, "hover Hide button", |t| {
            t == Target::Key(ActionKey::Hide)
        });
        cx.simulate_mouse_move(hide_pt, None, Modifiers::none());
        step(cx);
        cx.simulate_click(hide_pt, Modifiers::none());
        step(cx);

        let hid = window.read_with(cx, |w, _| w.parts.hid.clone());
        assert!(
            hid.is_some(),
            "clicking hovered Hide should hide the hovered feature"
        );
    }

    #[gpui::test]
    fn clicking_another_feature_while_carrying_moves_the_lifted_block_there(
        cx: &mut TestAppContext,
    ) {
        let _config = TestConfigFolder::new();
        let project = ExplainedFixture::new("mouse-carry");
        let (window, cx) = open_by_feature(&project, true, cx);

        // Select a block on ground 0 with a mouse click.
        let blk_pt = block_point(&window, cx, 0);
        cx.simulate_click(blk_pt, Modifiers::none());
        step(cx);
        let picked = window.read_with(cx, |w, _| w.parts.edit.clone());
        let from = picked.selected.clone().expect("feature 0 selected");
        let block_id = picked.block.clone().expect("block selected");

        // Click Move to lift the block.
        let move_pt = hit_center(&window, cx, "Move button", |t| {
            t == Target::Key(ActionKey::Move)
        });
        cx.simulate_click(move_pt, Modifiers::none());
        step(cx);
        assert!(window.read_with(cx, |w, _| w.parts.edit.carrying()));

        // While carrying over the original feature:
        // - PutHere is marked `cannot` (dim/inactive) until carried elsewhere.
        // - Another feature's name AND another feature's block answer clicks/hovers.
        // - The current feature and blocks on the current feature are inert.
        let (
            put_here_allowed,
            other_answers,
            other_block_answers,
            same_answers,
            same_block_answers,
        ) = window.read_with(cx, |w, _| {
            let same_block = BlockRef {
                ground: 0,
                slab: 0,
                block: 0,
            };
            let other_block = BlockRef {
                ground: 1,
                slab: 0,
                block: 0,
            };
            (
                w.parts.can_press(ActionKey::PutHere),
                w.parts.click_answers(Target::Feature(1)),
                w.parts.click_answers(Target::Block(other_block)),
                w.parts.click_answers(Target::Feature(0)),
                w.parts.click_answers(Target::Block(same_block)),
            )
        });
        assert!(
            !put_here_allowed,
            "Put it here should be dimmed/cannot while still over the original feature"
        );
        assert!(
            other_answers,
            "another feature should answer clicks while carrying"
        );
        assert!(
            other_block_answers,
            "a block on another feature should answer clicks while carrying"
        );
        assert!(
            !same_answers,
            "the feature already hovered over should be inert"
        );
        assert!(
            !same_block_answers,
            "blocks on the already-hovered feature should be inert while carrying"
        );

        // Hovering a block on feature 1 previews carrying the lifted block to feature 1!
        let target_key = window.read_with(cx, |w, _| {
            let f = w.parts.features().unwrap();
            let feat = f.scene.grounds[1].feature.unwrap();
            f.said.explained.features[feat].key.clone()
        });
        assert_ne!(target_key, from);
        let other_block_pt = block_point(&window, cx, 1);
        cx.simulate_mouse_move(other_block_pt, None, Modifiers::none());
        step(cx);

        let carrying_now = window.read_with(cx, |w, _| w.parts.edit.clone());
        assert!(
            carrying_now.carrying(),
            "hovering another feature's block should preview carrying over it"
        );
        assert_eq!(
            carrying_now.carry.as_deref(),
            Some(target_key.as_str()),
            "carried block should hover over the feature under the pointer"
        );
        assert!(
            window.read_with(cx, |w, _| w.parts.can_press(ActionKey::PutHere)),
            "Put it here should become enabled once carried over a different feature"
        );

        // Now click Put it here (even with tiny 4px pointer jitter) to commit the move cleanly.
        let put_pt = hit_center(&window, cx, "Put it here button", |t| {
            t == Target::Key(ActionKey::PutHere)
        });
        let jittered = gpui::point(put_pt.x + gpui::px(4.0), put_pt.y + gpui::px(3.0));
        cx.simulate_mouse_down(put_pt, gpui::MouseButton::Left, Modifiers::none());
        cx.simulate_mouse_move(jittered, gpui::MouseButton::Left, Modifiers::none());
        cx.simulate_mouse_up(jittered, gpui::MouseButton::Left, Modifiers::none());
        wait_for(&window, cx, "block landed on target feature", |w| {
            !w.parts.edit.carrying()
        });
        let moved = window.read_with(cx, |w, _| {
            let f = w.parts.features().unwrap();
            let shown = crate::canvas::parts_edit::shown(&f.scene, &f.said);
            shown
                .iter()
                .find(|s| s.key == target_key)
                .is_some_and(|s| s.blocks.contains(&block_id))
        });
        assert!(moved, "block should now belong to the clicked feature");
    }

    #[gpui::test]
    fn clicking_empty_canvas_while_renaming_cancels_typing(cx: &mut TestAppContext) {
        let _config = TestConfigFolder::new();
        let project = ExplainedFixture::new("canvas-cancel-rename");
        let (window, cx) = open_by_feature(&project, true, cx);

        cx.simulate_keystrokes("tab r");
        step(cx);
        let before = window.read_with(cx, |w, _| w.parts.edit.clone());
        assert!(before.typing());
        let selected_key = before.selected.clone();

        let empty = empty_canvas_point(&window, cx);
        cx.simulate_click(empty, Modifiers::none());
        step(cx);

        let after = window.read_with(cx, |w, _| w.parts.edit.clone());
        assert!(
            !after.typing(),
            "clicking empty canvas should cancel rename typing"
        );
        assert_eq!(after.selected, selected_key);
    }
}

#[cfg(test)]
mod isolation_tests {
    use std::path::{Path, PathBuf};
    use std::time::Duration;

    use gpui::{Entity, Modifiers, TestAppContext, VisualTestContext};

    use super::*;
    use crate::config::TestConfigFolder;
    use crate::theme::{AgentChoice, AppSettings, SpendRule};

    struct ExplainedFixture {
        root: PathBuf,
    }

    impl ExplainedFixture {
        fn explained(name: &str) -> Self {
            let root = std::env::temp_dir().join(format!(
                "und-parts-state-test-{name}-{}",
                std::process::id()
            ));
            let _ = std::fs::remove_dir_all(&root);
            let repository = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
            crate::canvas::parts::sample::copy_folder(&repository.join("fixtures/webapp"), &root);
            let report = und_core::scan(&und_core::ScanOptions {
                root: root.clone(),
                db_path: None,
                force: true,
            })
            .expect("the fixture scans");
            let mut store = und_core::store::Store::open(&report.db_path).unwrap();
            let answer =
                std::fs::read_to_string(repository.join("crates/core/tests/explain/good.json"))
                    .unwrap();
            und_core::explain::apply_features(&mut store, &answer, "Claude Code")
                .expect("the answer is stored");
            Self { root }
        }

        fn unexplained(name: &str) -> Self {
            let root = std::env::temp_dir().join(format!(
                "und-parts-state-test-{name}-{}",
                std::process::id()
            ));
            let _ = std::fs::remove_dir_all(&root);
            crate::canvas::parts::sample::write(&root);
            Self { root }
        }

        fn path(&self) -> &Path {
            &self.root
        }
    }

    impl Drop for ExplainedFixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }

    fn step(cx: &mut VisualTestContext) {
        cx.update(|window, _| window.refresh());
        cx.executor().advance_clock(Duration::from_millis(40));
        crate::clock::advance(Duration::from_millis(40));
        cx.run_until_parked();
    }

    fn wait_for(
        window: &Entity<ShellWindow>,
        cx: &mut VisualTestContext,
        what: &str,
        done: impl Fn(&ShellWindow) -> bool,
    ) {
        for _ in 0..400 {
            if window.read_with(cx, |window, _| done(window)) {
                return;
            }
            step(cx);
            std::thread::sleep(Duration::from_millis(5));
        }
        panic!("never happened: {what}");
    }

    fn open_window<'a>(
        project: &ExplainedFixture,
        less_motion: bool,
        cx: &'a mut TestAppContext,
    ) -> (Entity<ShellWindow>, &'a mut VisualTestContext) {
        cx.update(|cx| {
            let _ = crate::assets::load_bundled_fonts(cx);
            let settings = AppSettings {
                less_motion,
                ..AppSettings::default()
            };
            cx.set_global(ThemeStore::new(settings, ThemeMode::Dark, false));
            crate::register_menus(cx);
        });
        let path = project.path().to_path_buf();
        let (window, cx) = cx.add_window_view(|window, cx| {
            ShellWindow::new(Some(path), false, LaunchOverrides::default(), window, cx)
        });
        wait_for(&window, cx, "the project opens", |window| {
            window.project.is_some()
        });
        (window, cx)
    }

    fn find_target_point(
        window: &Entity<ShellWindow>,
        cx: &mut VisualTestContext,
        what: &str,
        matches_target: impl Fn(Target) -> bool,
    ) -> Point<Pixels> {
        window.read_with(cx, |window, _| {
            let memo = window.parts.memo.borrow();
            let origin = memo.origin.expect("the picture was painted");
            let room = memo.room.expect("the picture has a size");
            drop(memo);
            for y in (20..room.1 as i32 - 20).step_by(6) {
                for x in (20..room.0 as i32 - 20).step_by(6) {
                    let pt =
                        gpui::point(gpui::px(origin.x + x as f32), gpui::px(origin.y + y as f32));
                    if window.parts.target_at(pt).is_some_and(&matches_target) {
                        return pt;
                    }
                }
            }
            panic!("target not found: {what}");
        })
    }

    #[gpui::test]
    fn switching_projects_before_hide_timer_cancels_hide_without_mutating_new_project(
        cx: &mut TestAppContext,
    ) {
        let _config = TestConfigFolder::new();
        let project_a = ExplainedFixture::explained("hide-timer-a");
        let project_b = ExplainedFixture::explained("hide-timer-b");
        let (window, cx) = open_window(&project_a, false, cx);

        // If the host has OS-level Reduce Motion enabled, Hide runs synchronously
        // without spawning the 450 ms timer; guard only if normal motion is active.
        if crate::platform::reduce_motion_enabled() {
            return;
        }

        step(cx);
        cx.simulate_keystrokes("1");
        wait_for(&window, cx, "project A shows by_feature", |w| {
            w.parts.shows_by_feature()
        });

        // Select the first feature and press H to start the 450 ms hide timer.
        cx.simulate_keystrokes("tab h");
        cx.update(|window, _| window.refresh());
        cx.run_until_parked();

        // Immediately switch to project B BEFORE HIDE_LEN (450 ms) elapses on
        // the fake executor clock.
        let path_b = project_b.path().to_path_buf();
        let canon_b = path_b.canonicalize().unwrap();
        window.update(cx, |view, cx| view.start_scan(path_b, cx));
        for _ in 0..400 {
            if window.read_with(cx, |w, _| {
                w.project.as_ref().is_some_and(|p| p.root == canon_b)
            }) {
                break;
            }
            cx.update(|window, _| window.refresh());
            cx.run_until_parked();
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(
            window.read_with(cx, |w, _| {
                w.project.as_ref().is_some_and(|p| p.root == canon_b)
            }),
            "project B opened before HIDE_LEN elapsed"
        );

        // Now advance past HIDE_LEN so the old timer fires.
        cx.executor()
            .advance_clock(HIDE_LEN + Duration::from_millis(200));
        crate::clock::advance(HIDE_LEN + Duration::from_millis(200));
        cx.run_until_parked();
        cx.update(|window, _| window.refresh());

        let store_b =
            und_core::store::Store::open(&und_core::store::Store::default_path(project_b.path()))
                .unwrap();
        let explained_b = store_b.explained().unwrap().unwrap();
        assert!(
            explained_b.hidden.is_empty(),
            "Project B must not have any feature hidden by Project A's pending hide timer, got {:?}",
            explained_b.hidden
        );
        assert_eq!(
            window.read_with(cx, |w, _| w.parts.hid.clone()),
            None,
            "Project B must not receive Project A's hid state"
        );
    }

    #[gpui::test]
    fn clicking_blocks_or_bridges_while_explain_is_active_is_ignored(cx: &mut TestAppContext) {
        let _config = TestConfigFolder::new();
        let project = ExplainedFixture::unexplained("explain-blocks-clicks");
        let (window, cx) = open_window(&project, true, cx);
        cx.update(|_, cx| {
            cx.set_global(agent_view::FoundAgents(Some(Vec::new())));
            let store = cx.global_mut::<ThemeStore>();
            store.set_agent(AgentChoice::Command(vec!["/bin/echo".to_string()]));
            store.set_spend(SpendRule::AskEveryTime);
        });
        step(cx);
        cx.simulate_keystrokes("1");
        wait_for(&window, cx, "Explain offer shows", |w| {
            w.parts.explain.is_some()
                && w.parts.memo.borrow().view.is_some()
                && w.parts.memo.borrow().origin.is_some()
        });

        let (block_answers, bridge_answers, key_answers) = window.read_with(cx, |w, _| {
            let block = BlockRef {
                ground: 0,
                slab: 0,
                block: 0,
            };
            (
                w.parts.click_answers(Target::Block(block)),
                w.parts.click_answers(Target::Bridge(0)),
                w.parts.click_answers(Target::Key(ActionKey::Explain)),
            )
        });
        assert!(
            !block_answers,
            "blocks should not answer clicks while explain is active"
        );
        assert!(
            !bridge_answers,
            "bridges should not answer clicks while explain is active"
        );
        assert!(
            key_answers,
            "explain bar buttons should still answer clicks"
        );

        let blk_pt = find_target_point(&window, cx, "any block", |t| matches!(t, Target::Block(_)));
        cx.simulate_click(blk_pt, Modifiers::none());
        step(cx);
        assert_eq!(
            window.read_with(cx, |w, _| w.parts.block_code_at()),
            None,
            "clicking a block while explain is active must not open block_code"
        );

        let bridge_pt = find_target_point(&window, cx, "any bridge", |t| {
            matches!(t, Target::Bridge(_))
        });
        cx.simulate_click(bridge_pt, Modifiers::none());
        step(cx);
        assert!(
            window.read_with(cx, |w, _| w.parts.follow.is_none()),
            "clicking a bridge while explain is active must not start following"
        );
        assert!(window.read_with(cx, |w, _| w.parts.explain.is_some()));
    }
}
