//! The Map tab with the new picture of a project with a web app and a
//! server (`canvas::parts`): what its keys and clicks do. A project that
//! does not fit the picture keeps the building, and `B` switches between
//! the two when both exist.

use super::*;
use crate::canvas::parts::{FeatureKey, PartsClick, PRESS_DOWN};
use crate::canvas::parts_follow::StopOn;
use crate::canvas::parts_frame::{ActionKey, PartsColors, Target};
use crate::canvas::parts_paint::{
    render_parts_canvas, render_parts_panel, PartsActions, PartsCanvasProps,
};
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
        let picture = self.parts.picture(&self.project.as_ref()?.root)?;
        let reduce_motion = platform::reduce_motion_enabled();
        let t = self.parts.seconds();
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
            mode: self.parts.mode_now(),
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

    /// The reading panel, while a request is followed on the picture.
    pub(super) fn parts_panel_element(&self, theme: &ThemeTokens) -> Option<AnyElement> {
        if !self.shows_parts() || self.parts.follow.is_none() {
            return None;
        }
        let picture = self.parts.picture(&self.project.as_ref()?.root)?;
        Some(render_parts_panel(
            picture,
            self.parts.mode_now(),
            PartsColors::of(theme),
            platform::reduce_motion_enabled(),
        ))
    }

    /// A release of the mouse button over the picture: a click on a block
    /// opens its code as a click on the building does, a click on a
    /// bridge or its tag follows its request, a click on a key presses it.
    fn parts_released(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
        let PartsClick::Target(target) = self.parts.release(position) else {
            return;
        };
        if self.parts.click_feature(target) {
            cx.notify();
            return;
        }
        match target {
            Some(Target::Block(block)) if self.parts.found.is_some() => {
                // On the found places, a click on a numbered one chooses it.
                if self.parts.choose_found_on(StopOn::Block(block)) {
                    self.sync_found_pin();
                    cx.notify();
                }
            }
            Some(Target::Block(block)) => {
                self.parts.leave(false);
                self.open_parts_block(block, cx);
            }
            Some(Target::Bridge(bridge)) => {
                if self.parts.start_following(bridge) {
                    cx.notify();
                }
            }
            Some(Target::Key(key)) => self.press_action(key, cx),
            _ => {}
        }
    }

    /// Opens the code of a block, as a click on the building does.
    fn open_parts_block(&mut self, block: BlockRef, cx: &mut Context<Self>) {
        let file = self.project.as_ref().and_then(|proj| {
            let picture = self.parts.picture(&proj.root)?;
            let (_, words) = self.parts.mode_now().scene(&picture);
            Some(words.file_ids[block.ground][block.slab].clone())
        });
        if let Some(file) = file {
            self.select_on_map(&file, cx);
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
        if self.parts.leave(!platform::reduce_motion_enabled()) {
            cx.notify();
            return true;
        }
        if self.parts.selected.take().is_some() {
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
        // The picture by feature, a feature walked, and the exact picture
        // shown in its place have keys of their own.
        if let Some(action) = self.parts.feature_key(key) {
            match action {
                FeatureKey::Press(action) => self.press_action(action, cx),
                FeatureKey::Walk(feature) => {
                    if self.parts.start_walk(feature) {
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
                        self.sync_found_pin();
                        cx.notify();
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
                        ActionKey::NextRequest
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
                    cx.notify();
                }
            }
            "tab" => {
                if self.parts.select_bridge(back) {
                    cx.notify();
                }
            }
            // The building's outline and folder keys have nothing to do
            // here.
            "o" | "f" | "p" => {}
            _ => return false,
        }
        true
    }

    /// A key of the action row goes down: its cap goes down at once, and
    /// its action runs when the cap is down.
    fn press_action(&mut self, key: ActionKey, cx: &mut Context<Self>) {
        let fresh = self.parts.key_down(key);
        // A step along the way runs at once, also while the key is held:
        // the step has motion of its own.
        if matches!(key, ActionKey::Next | ActionKey::Back) {
            self.run_action(key, cx);
            return;
        }
        if !fresh {
            return;
        }
        cx.notify();
        if platform::reduce_motion_enabled() {
            self.run_action(key, cx);
            return;
        }
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(PRESS_DOWN).await;
            let _ = this.update(cx, |view, cx| view.run_action(key, cx));
        })
        .detach();
    }

    fn run_action(&mut self, key: ActionKey, cx: &mut Context<Self>) {
        let Some(root) = self.project.as_ref().map(|proj| proj.root.clone()) else {
            return;
        };
        match key {
            ActionKey::Main => {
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
                // The chosen block's code, in the editor, where it begins.
                let place = match (self.parts.selected, self.parts.picture(&root)) {
                    (Some(Target::Block(block)), Some(picture)) => {
                        let node = picture.scene.block(block).node;
                        self.project.as_ref().and_then(|proj| {
                            let node = proj.index.nodes().get(node)?;
                            Some((node.path.clone()?, node.start_line.unwrap_or(1)))
                        })
                    }
                    _ => None,
                };
                if let Some((path, line)) = place {
                    self.open_project_file(&path, line, cx);
                }
            }
            ActionKey::Next | ActionKey::Back => {
                if self.parts.step(if key == ActionKey::Next { 1 } else { -1 }) {
                    cx.notify();
                }
            }
            ActionKey::Walk | ActionKey::Exact | ActionKey::ByFeature | ActionKey::GotIt => {
                if self.parts.run_feature_action(key) {
                    cx.notify();
                }
            }
            ActionKey::NextRequest => {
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
        }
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
