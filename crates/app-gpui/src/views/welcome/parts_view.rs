//! The Map tab with the new picture of a project with a web app and a
//! server (`canvas::parts`): what its keys and clicks do. A project that
//! does not fit the picture keeps the building, and `B` switches between
//! the two when both exist.

use super::*;
use crate::canvas::parts::{PartsClick, PRESS_DOWN};
use crate::canvas::parts_frame::{ActionKey, PartsColors, Target};
use crate::canvas::parts_paint::{render_parts_canvas, PartsActions, PartsCanvasProps};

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
            pointer: self.parts.pointer,
            press: self.parts.press_now(),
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

    /// A release of the mouse button over the picture: a click on a block
    /// opens its code as a click on the building does, a click on a key
    /// presses it.
    fn parts_released(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
        let PartsClick::Target(target) = self.parts.release(position) else {
            return;
        };
        match target {
            Some(Target::Block(block)) => {
                let file = self.project.as_ref().and_then(|proj| {
                    let picture = self.parts.picture(&proj.root)?;
                    Some(picture.words.file_ids[block.ground][block.slab].clone())
                });
                if let Some(file) = file {
                    self.select_on_map(&file, cx);
                }
            }
            Some(Target::Key(key)) => self.press_action(key, cx),
            _ => {}
        }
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
        match key {
            "enter" => self.press_action(ActionKey::Main, cx),
            "q" => self.press_action(ActionKey::Quiz, cx),
            "b" => self.press_action(ActionKey::Building, cx),
            // A quarter turn, as on the building.
            "r" => {
                self.parts.turn_by(if back { -90.0 } else { 90.0 }, glides);
                cx.notify();
            }
            // The keys that walk the blocks of the building have nothing
            // to walk here.
            "left" | "right" | "up" | "down" | "tab" | "o" | "f" | "p" => {}
            _ => return false,
        }
        true
    }

    /// A key of the action row goes down: its cap goes down at once, and
    /// its action runs when the cap is down.
    fn press_action(&mut self, key: ActionKey, cx: &mut Context<Self>) {
        if !self.parts.key_down(key) {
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
                let start = self
                    .parts
                    .picture(&root)
                    .and_then(|picture| picture.words.start.clone());
                if let Some(start) = start {
                    self.open_project_file(&start.path, start.line, cx);
                }
            }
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
