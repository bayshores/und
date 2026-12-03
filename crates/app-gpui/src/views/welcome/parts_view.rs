//! The Map tab with the new picture of a project with a web app and a
//! server (`canvas::parts`): what its keys and clicks do. A project that
//! does not fit the picture keeps the building, and `B` switches between
//! the two when both exist.

use super::*;
use crate::canvas::parts::{FeatureKey, PartsClick, PartsPicture, HIDE_LEN, PRESS_DOWN};
use crate::canvas::parts_edit::{Answer, EditChange, EditKey, FeatureEdit};
use crate::canvas::parts_follow::StopOn;
use crate::canvas::parts_frame::{ActionKey, PartsColors, Target};
use crate::canvas::parts_paint::{render_parts_canvas, PartsActions, PartsCanvasProps};
use crate::sound::{self, Moment};
use und_core::layout_parts::BlockRef;

impl ShellWindow {
    /// `true` when the Map tab shows the new picture of the open project.
    pub(super) fn shows_parts(&self) -> bool {
        self.catch_up.is_none()
            && self
                .project
                .as_ref()
                .is_some_and(|proj| self.parts.shows(&proj.root))
    }

    /// The new picture, for the Map tab, when it shows.
    pub(super) fn parts_element(
        &mut self,
        theme: &ThemeTokens,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.shows_parts() {
            return None;
        }
        self.refresh_offer(cx);
        // "What it does" on the exact picture brings the offer back when
        // an agent is chosen and found (issue #427).
        let found = agent_view::found_agents(cx).unwrap_or(&[]);
        self.parts.can_offer =
            crate::theme::chosen_agent(&cx.global::<ThemeStore>().settings, found).is_some();
        let picture = self.parts.picture(&self.project.as_ref()?.root)?;
        let reduce_motion = platform::reduce_motion_enabled();
        let begins = !self.parts.has_begun();
        let t = self.parts.seconds();
        if begins {
            // The picture builds itself from this frame on: a soft tap as
            // its blocks land, and "ready" with the last one.
            let (scene, _) = self.parts.mode_now().scene(&picture);
            let blocks = crate::canvas::parts_frame::rising_count(scene);
            sound::picture_builds(Instant::now(), blocks, reduce_motion); // real clock: the sound player plays in real time
        }
        // Ask for the next frame only while something moves; the idle
        // motion stops while the window is not the active one.
        if self
            .parts
            .keeps_moving(reduce_motion, window.is_window_active())
        {
            let handle = cx.entity().downgrade();
            window.on_next_frame(move |_, cx| {
                let _ = handle.update(cx, |_, cx| cx.notify());
            });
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
            mode: self.parts.mode_now(),
            fading: self.parts.fading(),
            memo: self.parts.memo.clone(),
            painted_at: self.parts.painted_at.clone(),
            actions: PartsActions {
                on_press: Rc::new(move |position, _window, cx| {
                    let _ = on_press.update(cx, |this, _| this.parts.press_at(position));
                }),
                on_move: Rc::new(move |position, pressed, _window, cx| {
                    let _ = on_move.update(cx, |this, cx| {
                        if this.parts.pointer_moved(position, pressed) {
                            cx.notify();
                        }
                    });
                }),
                on_release: Rc::new(move |position, _window, cx| {
                    let _ = on_release.update(cx, |this, cx| this.parts_released(position, cx));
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
                            if this.parts.scroll_block_code(if dy < 0.0 { 1 } else { -1 }) {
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
    fn parts_released(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
        let PartsClick::Target(target) = self.parts.release(position) else {
            return;
        };
        if self.parts.edit.carrying() {
            match target {
                Some(Target::Key(key)) => self.press_action(key, cx),
                Some(Target::Feature(g)) => {
                    if let Answer::Change(change) = self.parts.carry_to_ground(g) {
                        self.edit_change(change, cx);
                    }
                }
                _ => {}
            }
            return;
        }
        if self.parts.click_feature(target) {
            // A click on a feature's name does the main thing at once:
            // "how it works", as Enter would on the chosen name. A click
            // on a block of it chooses the block, and its buttons show.
            if matches!(target, Some(Target::Feature(_))) {
                self.press_action(ActionKey::WalkThis, cx);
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
                }
            }
            Some(Target::Key(key)) => self.press_action(key, cx),
            // A click on empty canvas while renaming cancels typing cleanly.
            None if self.parts.edit.typing() => {
                if self.parts.edit_key(EditKey::Esc) != Answer::Pass {
                    sound::play(Moment::Select);
                    cx.notify();
                }
            }
            // A click on empty canvas: a block's code flows back into it.
            // A click on the tray itself is on the code being read.
            None if !self.parts.over_tray(position) && self.parts.close_block_code() => {
                sound::play(Moment::Select);
                cx.notify();
            }
            _ => {}
        }
    }

    /// Shows the code of a block in the tray at the bottom: its own
    /// lines, read from its file. A second click on the same block leaves
    /// it as it is.
    pub(super) fn open_parts_block(&mut self, block: BlockRef, cx: &mut Context<Self>) {
        if self.parts.block_code_at() == Some(block) {
            return;
        }
        let code = self.project.as_ref().and_then(|proj| {
            let picture = self.parts.picture(&proj.root)?;
            let (scene, _) = self.parts.mode_now().scene(&picture);
            let at = scene
                .grounds
                .get(block.ground)?
                .slabs
                .get(block.slab)?
                .blocks
                .get(block.block)?;
            let node = proj.index.nodes().get(at.node)?;
            let path = node.path.clone()?;
            let text = std::fs::read_to_string(proj.root.join(&path)).ok()?;
            Some(crate::canvas::parts_tray::BlockCode::of(
                block,
                &path,
                &text,
                node.start_line,
                node.end_line,
            ))
        });
        if let Some(code) = code {
            self.parts.open_block_code(code);
            cx.notify();
        }
    }

    /// Escape on the picture: out of following, else out of the chosen
    /// block or bridge. `false` when there was nothing to leave.
    pub(super) fn parts_escape(&mut self, cx: &mut Context<Self>) -> bool {
        let on_map = self
            .project
            .as_ref()
            .is_some_and(|proj| proj.active_tab == ActiveTab::Map);
        if !on_map || !self.shows_parts() {
            return false;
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
        if self.parts.selected.take().is_some() {
            sound::play(Moment::Select);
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
        if self.catch_up.is_some() || self.parts.picture(&root).is_none() {
            return false;
        }
        if !self.parts.shows(&root) {
            // On the building, B goes back to the picture.
            if key == "b" {
                self.parts.switch(&root);
                sound::play(Moment::View);
                cx.notify();
                return true;
            }
            return false;
        }
        let glides = !platform::reduce_motion_enabled();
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
        // The picture by feature, a feature walked, and the exact picture
        // shown in its place have keys of their own.
        if let Some(action) = self.parts.feature_key(key) {
            match action {
                FeatureKey::Press(action) => self.press_action(action, cx),
                FeatureKey::Walk(feature) => {
                    if self.parts.start_walk(feature) {
                        sound::play(Moment::View);
                        cx.notify();
                    }
                }
                FeatureKey::Nothing => {}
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
                    let next = self.parts.way().map(|way| way.next_key());
                    let enter = if self.parts.next_request().is_some() {
                        next.unwrap_or(ActionKey::NextRequest)
                    } else {
                        ActionKey::Done
                    };
                    self.press_action(enter, cx);
                }
                "enter" => self.press_action(ActionKey::Next, cx),
                "right" if !at_last => self.press_action(ActionKey::Next, cx),
                "left" => self.press_action(ActionKey::Back, cx),
                "q" | "b" => {
                    self.parts.leave(false);
                    let action = if key == "q" {
                        ActionKey::Quiz
                    } else {
                        ActionKey::Building
                    };
                    self.press_action(action, cx);
                }
                // Nothing else walks the picture while following.
                "right" | "up" | "down" | "tab" | "o" | "f" | "p" => {}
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
            "q" => self.press_action(ActionKey::Quiz, cx),
            "b" => self.press_action(ActionKey::Building, cx),
            "left" | "right" | "up" | "down" => {
                let (dx, dy) = match key {
                    "left" => (-1, 0),
                    "right" => (1, 0),
                    "up" => (0, -1),
                    _ => (0, 1),
                };
                if self.parts.select_step(dx, dy) {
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

    /// A key while a feature's name is typed: the letters go to the
    /// name. `false` when no name is typed.
    pub(super) fn parts_typing(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) -> bool {
        if !self.parts.edit.typing() || !self.shows_parts() {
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
                self.parts.key_down(ActionKey::WalkThis);
                if let Some(feature) = self.parts.feature_place(&key) {
                    if self.parts.start_walk(feature) {
                        sound::play(Moment::View);
                    }
                }
            }
            EditChange::Rename { key, name } => {
                self.parts.key_down(ActionKey::KeepName);
                match self.write_feature(|store| store.rename_feature(&key, name.as_deref())) {
                    Ok(()) => {
                        sound::play(Moment::Press);
                        self.parts.edit.renamed();
                        self.show_features_again(false);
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
                            self.show_features_again(false);
                        }
                        Err(sentence) => {
                            sound::play(Moment::Error);
                            self.parts.hide_refused(&key, &sentence);
                        }
                    }
                } else {
                    // It sinks first; once it is down the others close up.
                    sound::play(Moment::Press);
                    self.parts.begin_hiding(&key);
                    cx.spawn(async move |this, cx| {
                        cx.background_executor().timer(HIDE_LEN).await;
                        let _ = this.update(cx, |view, cx| {
                            match view.write_feature(|store| store.hide_feature(&key, true)) {
                                Ok(()) => {
                                    view.parts.hid = Some((key, name));
                                    view.show_features_again(true);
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
                        let picture = self.features_from_store();
                        if let Some(root) = self.project.as_ref().map(|proj| proj.root.clone()) {
                            self.parts.moved(&root, picture);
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
                self.show_features_again(false);
            }
            Err(sentence) => {
                sound::play(Moment::Error);
                self.parts.edit.refuse(&sentence);
            }
        }
        cx.notify();
    }

    /// The picture by feature as the map now says, at once.
    fn show_features_again(&mut self, closes: bool) {
        let Some(root) = self.project.as_ref().map(|proj| proj.root.clone()) else {
            return;
        };
        let picture = self.features_from_store();
        self.parts.features_changed(&root, picture, closes);
    }

    /// The picture of the open project as its map says now.
    fn features_from_store(&self) -> Option<PartsPicture> {
        let proj = self.project.as_ref()?;
        let root = &proj.root;
        let store =
            und_core::store::Store::open(&und_core::store::Store::default_path(root)).ok()?;
        PartsPicture::from_store(&proj.index, &store, &folder_display_name(root), root)
    }

    /// A button is pressed, by its key or by a click: it goes down at once,
    /// and its action runs when it is down. One code path for both, so a
    /// click does what the key does. Its sound plays as the button goes
    /// down, not when the action runs a moment later. An action that
    /// cannot be done shakes its button and plays the "cannot" sound.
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
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(PRESS_DOWN).await;
            let _ = this.update(cx, |view, cx| {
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
            // Board B6 is drawn, but not shown yet: its keys come with the
            // update itself (#242).
            ActionKey::Update | ActionKey::Later => {}
            // Board C2 is drawn, but not shown yet: its keys come with #282.
            ActionKey::LightUp | ActionKey::CopySaid => {}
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
                if self.parts.step(if key == ActionKey::Next { 1 } else { -1 }) {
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
                    cx.notify();
                }
            }
            ActionKey::NextRequest | ActionKey::NextCommand => {
                if self.parts.go_to_next_request() {
                    cx.notify();
                }
            }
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
                self.parts.leave(!platform::reduce_motion_enabled());
                cx.notify();
            }
            ActionKey::Explain
            | ActionKey::NotNow
            | ActionKey::OtherAgent
            | ActionKey::Stop
            | ActionKey::TryAgain
            | ActionKey::ShowExact => self.run_explain_action(key, cx),
            ActionKey::Quiz => self.select_tab(ActiveTab::Quiz, cx),
            ActionKey::Building => {
                self.parts.switch(&root);
                cx.notify();
            }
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
        if !self.shows_parts() {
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

        // While carrying, another feature answers clicks, while the current
        // feature and blocks do not.
        let (other_answers, same_answers, block_answers) = window.read_with(cx, |w, _| {
            let any_block = BlockRef {
                ground: 0,
                slab: 0,
                block: 0,
            };
            (
                w.parts.click_answers(Target::Feature(1)),
                w.parts.click_answers(Target::Feature(0)),
                w.parts.click_answers(Target::Block(any_block)),
            )
        });
        assert!(
            other_answers,
            "another feature should answer clicks while carrying"
        );
        assert!(
            !same_answers,
            "the feature already hovered over should be inert"
        );
        assert!(
            !block_answers,
            "blocks should not answer clicks while carrying"
        );

        // Click feature 1's name: the carried block should move to hover over feature 1.
        let target_key = window.read_with(cx, |w, _| {
            let f = w.parts.features().unwrap();
            let feat = f.scene.grounds[1].feature.unwrap();
            f.said.explained.features[feat].key.clone()
        });
        assert_ne!(target_key, from);
        let other_feature_pt =
            hit_center(&window, cx, "feature 1 name", |t| t == Target::Feature(1));
        cx.simulate_click(other_feature_pt, Modifiers::none());
        step(cx);

        let carrying_now = window.read_with(cx, |w, _| w.parts.edit.clone());
        assert!(
            carrying_now.carrying(),
            "clicking another feature should keep carrying over it, not drop back"
        );
        assert_eq!(
            carrying_now.carry.as_deref(),
            Some(target_key.as_str()),
            "carried block should hover over the clicked feature"
        );

        // Now click Put it here to commit the move cleanly with mouse only.
        let put_pt = hit_center(&window, cx, "Put it here button", |t| {
            t == Target::Key(ActionKey::PutHere)
        });
        cx.simulate_click(put_pt, Modifiers::none());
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
