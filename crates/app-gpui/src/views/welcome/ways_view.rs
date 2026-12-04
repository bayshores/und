//! The first screen of a project on the Map tab, "what did you come
//! for?" (`canvas::ways_in`): what its keys and clicks do, and where
//! each way leads.

use std::cell::{Cell, RefCell};

use gpui::{canvas, Bounds};

use super::*;
use crate::anim::button::{ButtonTracker, Ms};
use crate::canvas::draw::shape::Pt;
use crate::canvas::parts::PRESS_DOWN;
use crate::canvas::parts_found::places_of;
use crate::canvas::parts_frame::PartsColors;
use crate::canvas::parts_paint::{paint_ops, WindowMeasure};
use crate::canvas::ways_in::{
    build_ways_in, lit_of, minutes_for, Changed, Layout, Lit, Small, WayHit, WayKey, WayOne,
    WayTwo, WaysInput,
};
use crate::views::changes::{classify_changes_state, ChangesViewKind};
use und_core::find_words::{find, words_to_match, Found};

/// What the last painted screen left for the mouse and the next render.
#[derive(Default)]
pub(in crate::views) struct WaysMemo {
    pub(in crate::views) hits: Vec<WayHit>,
    /// The columns as a whole, for a click on a picture.
    pub(in crate::views) zones: Vec<WayHit>,
    /// Way 3's clickable typing line.
    pub(in crate::views) typing_area: Option<Bounds<f32>>,
    pub(in crate::views) origin: Option<Pt>,
    room: Option<(f32, f32)>,
}

/// The state of the screen while it shows.
pub(in crate::views) struct WaysIn {
    /// The chosen way: 0, 1 or 2.
    pub(in crate::views) chosen: usize,
    /// The way chosen before, and when the choice changed.
    was: Option<(usize, Instant)>,
    shown_since: Cell<Option<Instant>>,
    /// A key that went down, and when.
    press: Option<(WayKey, Instant)>,
    /// What the pointer does to the buttons, and its clock.
    tracker: ButtonTracker<WayKey>,
    clock: Instant,
    pub(in crate::views) memo: Rc<RefCell<WaysMemo>>,
    /// What was typed into the line of way 3, and what in the code
    /// matches it, the best first.
    pub(in crate::views) typed: String,
    /// Whether way 3's typing line currently takes keyboard input.
    pub(in crate::views) typing: bool,
    /// Whether the pointer is currently over way 3's typing line.
    typing_hovered: bool,
    pub(in crate::views) found: Vec<Found>,
    /// One-shot timer waking the blinking caret on way 3's typing line.
    caret_wake: Option<(Instant, gpui::Task<()>)>,
    /// Last observed window activation state.
    was_window_active: Cell<bool>,
}

impl WaysIn {
    pub(in crate::views) fn new() -> Self {
        Self {
            chosen: 0,
            was: None,
            shown_since: Cell::new(None),
            press: None,
            tracker: ButtonTracker::new(),
            clock: crate::clock::now(),
            memo: Rc::new(RefCell::new(WaysMemo::default())),
            typed: String::new(),
            typing: false,
            typing_hovered: false,
            found: Vec::new(),
            caret_wake: None,
            was_window_active: Cell::new(false),
        }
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

    /// Something was typed and nothing in the code matches it.
    pub(in crate::views) fn nothing_found(&self) -> bool {
        self.found.is_empty() && !words_to_match(&self.typed).is_empty()
    }

    /// Seconds since the screen first showed. The first call starts the
    /// clock, so the screen arrives when it is first seen.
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

    /// Enter on words that match nothing cannot go on.
    fn can(&self, key: WayKey) -> bool {
        !(key == WayKey::Go && self.chosen == 2 && self.nothing_found())
    }

    fn choose(&mut self, way: usize) {
        if way != self.chosen {
            self.was = Some((self.chosen, crate::clock::now()));
            self.chosen = way;
        }
    }
}

/// Where a way leads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::views) enum Lead {
    /// The picture, following the requests one after the other.
    Follow,
    /// The picture by what the project does, when an agent explained it.
    Features,
    /// The building with the agent offer (board B1), for a project with no
    /// server and no stored features yet when an agent is chosen.
    Explain,
    /// The Story tab, for a project with only the building and no agent.
    Story,
    Changes,
    /// The normal picture.
    Map,
    /// The picture with the places that match the typed words (way 3
    /// with words typed).
    Found,
}

impl ShellWindow {
    /// Where way `way` leads in the open project.
    pub(in crate::views) fn lead_of(&self, way: usize, cx: &Context<Self>) -> Lead {
        let follows = self.project.as_ref().is_some_and(|proj| {
            self.parts.shows(&proj.root)
                && self
                    .parts
                    .picture(&proj.root)
                    .is_some_and(|picture| picture.first_way().is_some())
        });
        let explained = self.project.as_ref().is_some_and(|proj| {
            self.parts.shows(&proj.root)
                && self
                    .parts
                    .picture(&proj.root)
                    .is_some_and(|picture| picture.features.is_some())
        });
        let can_explain = self.project.as_ref().is_some_and(|proj| !proj.foreign)
            && crate::theme::chosen_agent(
                &cx.global::<ThemeStore>().settings,
                agent_view::found_agents(cx).unwrap_or(&[]),
            )
            .is_some();
        match way {
            0 if explained => Lead::Features,
            0 if follows => Lead::Follow,
            0 if can_explain => Lead::Explain,
            0 => Lead::Story,
            1 => Lead::Changes,
            _ => Lead::Map,
        }
    }

    /// What way 2 opens, the Changes tab, will show, and the files it
    /// lists, from the very reading that tab shows (issue #405). `None`
    /// while that is not read yet.
    pub(in crate::views) fn ways_changed(&self) -> Option<(WayTwo, Vec<String>)> {
        let changes = &self.project.as_ref()?.changes;
        let way = match classify_changes_state(changes) {
            ChangesViewKind::Loading => return None,
            ChangesViewKind::NotGitRepo => WayTwo::NoGit,
            ChangesViewKind::NoCommitsYet => WayTwo::NoCommits,
            // A folder moved or deleted has no changes to read; the
            // strip above the project says why.
            ChangesViewKind::Error | ChangesViewKind::FolderGone => WayTwo::Unreadable,
            ChangesViewKind::EmptyCleanTree | ChangesViewKind::HasChanges => {
                let impact = changes.impact.as_ref()?;
                let files = impact
                    .changed
                    .iter()
                    .map(|file| file.path.clone())
                    .collect();
                return Some((
                    WayTwo::Changed {
                        files: impact.changed.len(),
                        since_last_commit: changes.since == "HEAD",
                    },
                    files,
                ));
            }
        };
        Some((way, Vec::new()))
    }

    /// What way 1 shows for the open project: an unexplained time estimate, or
    /// saved / stopped-early / out-of-date status (issue #598).
    pub(in crate::views) fn way_one_now(&self, cx: &App) -> WayOne {
        let Some(proj) = self.project.as_ref() else {
            return WayOne::Unexplained { minutes: None };
        };
        let root = &proj.root;
        let picture = self.parts.picture(root).filter(|_| self.parts.shows(root));
        let minutes = picture.as_ref().map(|picture| {
            let stops: usize = if !picture.has_exact() {
                picture
                    .features
                    .as_ref()
                    .map_or(0, |f| f.walks.iter().map(|way| way.stops.len()).sum())
            } else {
                picture
                    .ways
                    .iter()
                    .flatten()
                    .map(|way| way.stops.len())
                    .sum()
            };
            minutes_for(stops)
        });
        let can_continue = !proj.foreign
            && crate::theme::chosen_agent(
                &cx.global::<ThemeStore>().settings,
                agent_view::found_agents(cx).unwrap_or(&[]),
            )
            .is_some();
        match picture.as_ref() {
            Some(picture) if picture.features.is_some() => {
                let features = picture.features.as_ref().expect("checked");
                let shown_features = features
                    .said
                    .explained
                    .features
                    .iter()
                    .filter(|f| !f.hidden && !f.gone)
                    .count();
                if !picture.foreign {
                    if let Some(out) = self.parts.pending_out_of_date() {
                        let count = out.features.len() + out.gone.len();
                        return WayOne::OutOfDate { count };
                    }
                    if !picture.stopped_missing.is_empty() {
                        let missing = picture.stopped_missing.len();
                        let done = shown_features.saturating_sub(missing);
                        return WayOne::StoppedEarly {
                            done,
                            missing,
                            can_continue,
                        };
                    }
                }
                WayOne::Saved {
                    features: shown_features,
                }
            }
            _ => WayOne::Unexplained { minutes },
        }
    }

    /// The screen, while it shows on the Map tab.
    pub(super) fn ways_in_element(
        &mut self,
        theme: &ThemeTokens,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        // The line under way 2 says what the Changes tab will show, so
        // that tab's reading starts with this screen.
        if self
            .project
            .as_ref()
            .is_some_and(|proj| !proj.changes.loaded && !proj.changes.loading)
            && self.ways_in.is_some()
        {
            self.refresh_changes(None, cx);
        }
        let window_active = window.is_window_active();
        if let Some(ways) = self.ways_in.as_mut() {
            ways.sync_window_active(window_active);
        }
        let ways = self.ways_in.as_ref()?;
        let proj = self.project.as_ref()?;
        let root = proj.root.clone();
        let index = Arc::clone(&proj.index);
        let reduce_motion = platform::reduce_motion_enabled();
        let t = ways.seconds();
        let chosen = ways.chosen;
        let was = ways
            .was
            .map(|(way, at)| (way, crate::clock::since(at).as_secs_f32()));
        let press = ways
            .press
            .map(|(key, at)| (key, crate::clock::since(at).as_secs_f32()))
            .filter(|(_, since)| *since < 1.0);
        let memo = ways.memo.clone();
        let buttons = ways.tracker.beats(ways.now_ms(), reduce_motion);
        let over_button = ways.tracker.over().is_some();
        let buttons_move = ways.tracker.moving_for(ways.now_ms(), reduce_motion);
        let (changed, changed_files) = match self.ways_changed() {
            Some((count, files)) => (Some(count), files),
            None => (None, Vec::new()),
        };
        // The picture of the project, when the Map shows it; else the
        // building is drawn small in the three places.
        let picture = self
            .parts
            .picture(&root)
            .filter(|_| self.parts.shows(&root));
        let way_one = self.way_one_now(cx);
        let outlined: Vec<Changed> = picture
            .as_ref()
            .map(|picture| changed_on_picture(picture, &index, &changed_files))
            .unwrap_or_default();
        // Way 3 lights what matches the typed words, else the start.
        let typed = ways.typed.clone();
        let typing = ways.typing;
        let typing_hovered = ways.typing_hovered;
        let nothing_found = ways.nothing_found();
        let lit: Vec<Lit> = match &picture {
            Some(picture) if !typed.trim().is_empty() => lit_of(picture, &index, &ways.found),
            Some(picture) => picture
                .words
                .start
                .iter()
                .map(|spot| Lit::Block(spot.block))
                .collect(),
            None => Vec::new(),
        };
        let entrance_moving = !reduce_motion && t < 3.2;
        let was_moving =
            !reduce_motion && was.is_some_and(|(_, since)| since < crate::anim::CHOOSE_LEN + 0.05);
        let press_moving = !reduce_motion && press.is_some_and(|(_, since)| since < 0.40);
        let needs_frame =
            window_active && (buttons_move || entrance_moving || was_moving || press_moving);
        if needs_frame {
            if let Some(ways) = self.ways_in.as_mut() {
                ways.caret_wake = None;
            }
            crate::anim::request_next_frame(window, cx, "ways_in");
        } else if window_active && !reduce_motion && typing {
            let delay = crate::anim::motion::next_caret_flip_delay(t);
            let target = crate::clock::now() + delay;
            if self
                .ways_in
                .as_ref()
                .is_some_and(|ways| !ways.has_caret_wake_near(target))
            {
                let handle = cx.entity().downgrade();
                let task = cx.spawn(async move |_, cx| {
                    cx.background_executor().timer(delay).await;
                    let _ = handle.update(cx, |this, cx| {
                        if let Some(ways) = this.ways_in.as_mut() {
                            ways.caret_wake = None;
                        }
                        cx.notify();
                    });
                });
                if let Some(ways) = self.ways_in.as_mut() {
                    ways.caret_wake = Some((target, task));
                }
            }
        } else if let Some(ways) = self.ways_in.as_mut() {
            ways.caret_wake = None;
        }

        let colors = PartsColors::of(theme);
        let mode = theme.mode;
        let paint_memo = memo.clone();
        let screen = canvas(
            |_, _, _| (),
            move |bounds, _, window, cx| {
                let origin = point(f32::from(bounds.origin.x), f32::from(bounds.origin.y));
                let room = (f32::from(bounds.size.width), f32::from(bounds.size.height));
                let small = picture.as_ref().map(|picture| Small {
                    picture,
                    changed: &outlined,
                    lit: &lit,
                });
                let input = WaysInput {
                    small,
                    way_one,
                    changed,
                    colors: &colors,
                    mode,
                    size: room,
                    t,
                    reduce_motion,
                    chosen,
                    was,
                    press,
                    buttons: &buttons,
                    typed: &typed,
                    typing,
                    typing_hovered,
                    nothing_found,
                };
                let frame = build_ways_in(&input, &WindowMeasure { window });
                paint_ops(&frame.ops, origin, window, cx);
                let mut memo = paint_memo.borrow_mut();
                memo.hits = frame.hits;
                memo.zones = frame.zones;
                memo.typing_area = frame.typing_area;
                memo.origin = Some(origin);
                memo.room = Some(room);
            },
        )
        .absolute()
        .inset_0();

        // A project with only the building: the building, small, in the
        // place of each picture, from the size of the last painting.
        let buildings = if self.parts.shows(&root) {
            Vec::new()
        } else {
            self.small_buildings(theme, chosen, &changed_files, &memo, window, cx)
        };

        let (on_down, on_move, on_release, on_leave) = (
            cx.weak_entity(),
            cx.weak_entity(),
            cx.weak_entity(),
            cx.weak_entity(),
        );
        let (down_memo, move_memo, click_memo) = (memo.clone(), memo.clone(), memo);
        Some(
            div()
                .id("ways-in")
                .relative()
                .flex_1()
                .min_w_0()
                .h_full()
                .overflow_hidden()
                .bg(rgb(theme.canvas_bg))
                .when(typing_hovered, |screen| screen.cursor_text())
                .when(!typing_hovered && over_button, |screen| {
                    screen.cursor_pointer()
                })
                .on_mouse_down(MouseButton::Left, move |event, _window, cx| {
                    let key = match way_target_at(&down_memo, event.position) {
                        Some(WayTarget::Key(key)) => Some(key),
                        _ => None,
                    };
                    let _ = on_down.update(cx, |this, cx| {
                        if let Some(ways) = this.ways_in.as_mut() {
                            let now = ways.now_ms();
                            let can = key.is_none_or(|key| ways.can(key));
                            ways.tracker.mouse_down(key, now, |_| can);
                            cx.notify();
                        }
                    });
                })
                .on_mouse_move(move |event, _window, cx| {
                    let target = way_target_at(&move_memo, event.position);
                    let key = match target {
                        Some(WayTarget::Key(key)) => Some(key),
                        _ => None,
                    };
                    let over_typing = matches!(target, Some(WayTarget::TypingLine));
                    let _ = on_move.update(cx, |this, cx| {
                        if let Some(ways) = this.ways_in.as_mut() {
                            let now = ways.now_ms();
                            let rm = platform::reduce_motion_enabled();
                            let hover_changed = ways.typing_hovered != over_typing;
                            ways.typing_hovered = over_typing;
                            if hover_changed
                                || !ways.tracker.pointer_moved(key, now, rm).is_empty()
                                || ways.tracker.moving_for(now, rm)
                            {
                                cx.notify();
                            }
                        }
                    });
                })
                .on_hover(move |hovered: &bool, _window, cx| {
                    if !*hovered {
                        let _ = on_leave.update(cx, |this, cx| {
                            if let Some(ways) = this.ways_in.as_mut() {
                                let now = ways.now_ms();
                                let rm = platform::reduce_motion_enabled();
                                ways.typing_hovered = false;
                                ways.tracker.pointer_left(now, rm);
                                cx.notify();
                            }
                        });
                    }
                })
                .on_mouse_up(MouseButton::Left, move |event, _window, cx| {
                    let target = way_target_at(&click_memo, event.position);
                    let key = match target {
                        Some(WayTarget::Key(key)) => Some(key),
                        _ => None,
                    };
                    let _ = on_release.update(cx, |this, cx| {
                        if let Some(ways) = this.ways_in.as_mut() {
                            let now = ways.now_ms();
                            ways.tracker.mouse_up(key, now);
                        }
                        match target {
                            Some(WayTarget::TypingLine) => this.focus_way_three_typing(cx),
                            Some(WayTarget::Key(key)) => this.press_way_key(key, cx),
                            None => {}
                        }
                    });
                })
                .child(screen)
                .children(buildings)
                .into_any_element(),
        )
    }

    /// The building of a project without a picture of a web app and a
    /// server, small, in each column: as it is, with the changed files
    /// marked, and with one block chosen.
    fn small_buildings(
        &mut self,
        theme: &ThemeTokens,
        chosen: usize,
        changed_files: &[String],
        memo: &Rc<RefCell<WaysMemo>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let Some(room) = memo.borrow().room else {
            // Not painted yet: the places are known after the first frame.
            crate::anim::request_next_frame(window, cx, "ways_in_small_buildings");
            return Vec::new();
        };
        let Some(proj) = self.project.as_ref() else {
            return Vec::new();
        };
        let scene = self.stack.scene_for(&proj.root, &proj.index);
        let layout = Layout::of(room);
        // Way 3 chooses the block of the best match, else the first one.
        let best_file = self
            .ways_in
            .as_ref()
            .and_then(|ways| ways.found.first())
            .map(|found| found.path.clone());
        let first = best_file
            .and_then(|path| scene.block_id_of(&path))
            .or_else(|| scene.outline().next().map(|(_, block)| block.id.clone()));
        (0..3)
            .map(|way| {
                let marks = match way {
                    1 => StackMarks {
                        flags: changed_files
                            .iter()
                            .filter_map(|path| scene.block_id_of(path))
                            .map(|block| StackFlag {
                                block,
                                sign: FlagSign::Edited,
                            })
                            .collect(),
                        ..StackMarks::default()
                    },
                    2 => StackMarks {
                        selected: first.clone(),
                        ..StackMarks::default()
                    },
                    _ => StackMarks::default(),
                };
                let place = layout.picture(way);
                let canvas = render_stack_canvas(StackCanvasProps {
                    scene: scene.clone(),
                    camera: StackCamera::default(),
                    theme,
                    marks,
                    folder: None,
                    frame: Rc::new(Cell::new(None)),
                    painted_at: Rc::new(Cell::new(None)),
                    log: None,
                    actions: StackActions {
                        on_press: Rc::new(|_, _, _| {}),
                        on_move: Rc::new(|_, _, _, _| {}),
                        on_release: Rc::new(|_, _, _| {}),
                        on_scroll: Rc::new(|_, _, _, _, _| {}),
                        on_back: Rc::new(|_, _| {}),
                        on_look_back: Rc::new(|_, _| {}),
                        on_legend: Rc::new(|_, _| {}),
                    },
                    labels: false,
                    click_hint: "",
                    look_back: None,
                    legend_open: false,
                });
                div()
                    .absolute()
                    .left(px(place.origin.x))
                    .top(px(place.origin.y))
                    .w(px(place.size.width))
                    .h(px(place.size.height))
                    .flex()
                    .opacity(if way == chosen { 1.0 } else { 0.7 })
                    .child(canvas)
                    .into_any_element()
            })
            .collect()
    }

    /// The keys of the screen while it shows. `true` when the key was for
    /// it: every key but `/`, which still finds a file.
    pub(super) fn ways_in_key(&mut self, key: &str, cx: &mut Context<Self>) -> bool {
        let Some(ways) = self.ways_in.as_mut() else {
            return false;
        };
        match key {
            // Way 3 waits for typing; the others go at once.
            "3" => {
                sound::play(if ways.chosen == 2 {
                    Moment::Cannot
                } else {
                    Moment::Select
                });
                ways.choose(2);
                cx.notify();
            }
            "1" | "2" => {
                let way = key.parse::<usize>().unwrap_or(1) - 1;
                self.press_way_key(WayKey::Choice(way), cx);
            }
            "left" | "right" => {
                let way = if key == "left" {
                    ways.chosen.saturating_sub(1)
                } else {
                    (ways.chosen + 1).min(2)
                };
                sound::play(if way == ways.chosen {
                    Moment::Cannot
                } else {
                    Moment::Select
                });
                ways.choose(way);
                cx.notify();
            }
            "enter" => self.press_way_key(WayKey::Go, cx),
            "/" => return false,
            _ => {}
        }
        true
    }

    /// Esc while the screen shows: exits and clears way 3's typing line
    /// first, then leaves for the normal picture.
    pub(super) fn ways_in_escape(&mut self, cx: &mut Context<Self>) -> bool {
        let on_map = self
            .project
            .as_ref()
            .is_some_and(|proj| proj.active_tab == ActiveTab::Map);
        if !on_map {
            return false;
        }
        let Some(ways) = self.ways_in.as_mut() else {
            return false;
        };
        if ways.typing {
            ways.typing = false;
            ways.typed.clear();
            ways.found.clear();
            sound::play(Moment::Press);
            cx.notify();
            return true;
        }
        self.press_way_key(WayKey::Map, cx);
        true
    }

    /// Selects way 3 and focuses its typing line (e.g. from a click on it).
    fn focus_way_three_typing(&mut self, cx: &mut Context<Self>) {
        let Some(ways) = self.ways_in.as_mut() else {
            return;
        };
        let changed = ways.chosen != 2 || !ways.typing;
        ways.choose(2);
        ways.typing = true;
        if changed {
            sound::play(Moment::Select);
            cx.notify();
        }
    }

    /// A key of the screen goes down: its button goes down at once, and the
    /// way is gone when the button is down. A number key chooses its way
    /// first.
    fn press_way_key(&mut self, key: WayKey, cx: &mut Context<Self>) {
        let Some(ways) = self.ways_in.as_mut() else {
            return;
        };
        if key == WayKey::Go && ways.chosen == 2 && !ways.typing {
            ways.typing = true;
            sound::play(Moment::Select);
            cx.notify();
            return;
        }
        if let WayKey::Choice(way) = key {
            ways.choose(way);
            // Way 3 focuses its typing line until something was typed.
            if way == 2 && ways.typed.trim().is_empty() {
                ways.typing = true;
                sound::play(Moment::Select);
                cx.notify();
                return;
            }
            if way != 2 {
                ways.typing = false;
            }
        }
        if key == WayKey::Map {
            ways.typing = false;
        }
        // Enter on words that match nothing stays: the screen says so.
        if key != WayKey::Map && ways.chosen == 2 && ways.nothing_found() {
            let now = ways.now_ms();
            ways.tracker.cannot_do(key, now);
            sound::play(Moment::Cannot);
            cx.notify();
            return;
        }
        // A key held down repeats; it goes once.
        if ways
            .press
            .is_some_and(|(down, at)| down == key && crate::clock::since(at) < PRESS_DOWN)
        {
            return;
        }
        ways.press = Some((key, crate::clock::now()));
        // The way in plays as its key goes down; the screen is gone a
        // moment later.
        sound::play(Moment::View);
        cx.notify();
        if platform::reduce_motion_enabled() {
            sound::already_heard(|| self.go_way(key, cx));
            return;
        }
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(PRESS_DOWN).await;
            let _ = this.update(cx, |view, cx| {
                sound::already_heard(|| view.go_way(key, cx));
            });
        })
        .detach();
    }

    /// Leaves the screen the way the key says.
    fn go_way(&mut self, key: WayKey, cx: &mut Context<Self>) {
        let Some(ways) = self.ways_in.take() else {
            return;
        };
        let lead = match key {
            WayKey::Map => Lead::Map,
            _ if ways.chosen == 2 && !ways.found.is_empty() => Lead::Found,
            _ => self.lead_of(ways.chosen, cx),
        };
        match lead {
            Lead::Follow => {
                // No features stored yet: the person's agent is offered
                // first, or runs at once (boards B1 and B2).
                if !self.begin_explain(cx) {
                    self.parts.start_tour();
                }
            }
            Lead::Features => {
                self.parts.show_by_feature();
            }
            Lead::Explain => {
                // No server and no stored features yet: the offer (or run)
                // sits over the building, falling back to Story if no agent
                // can run.
                if !self.begin_explain(cx) {
                    self.select_tab(ActiveTab::Story, cx);
                }
            }
            Lead::Story => self.select_tab(ActiveTab::Story, cx),
            Lead::Changes => self.select_tab(ActiveTab::Changes, cx),
            Lead::Found => self.show_found(&ways.typed, &ways.found, cx),
            Lead::Map => {}
        }
        cx.notify();
    }
}

impl ShellWindow {
    /// Typing on the screen while way 3's typing line is focused: letters,
    /// digits and signs go into its line, Backspace takes the last one away,
    /// and Enter submits. `true` when the key was handled by the line.
    pub(super) fn ways_in_typing(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) -> bool {
        let on_map = self
            .project
            .as_ref()
            .is_some_and(|proj| proj.active_tab == ActiveTab::Map && !proj.search_open);
        let Some(ways) = self.ways_in.as_mut().filter(|ways| on_map && ways.typing) else {
            return false;
        };
        match event.keystroke.key.as_str() {
            "backspace" => {
                ways.typed.pop();
            }
            "enter" => {
                self.press_way_key(WayKey::Go, cx);
                return true;
            }
            // Esc leaves and clears the line (`ways_in_escape`).
            "escape" => return false,
            _ => {
                let Some(ch) = event.keystroke.key_char.as_deref() else {
                    return true;
                };
                if ch.is_empty() || ch.chars().any(char::is_control) {
                    return true;
                }
                ways.typed.push_str(ch);
            }
        }
        self.find_typed();
        cx.notify();
        true
    }

    /// Matches the typed words with the project's names again.
    fn find_typed(&mut self) {
        let Some(proj) = self.project.as_ref() else {
            return;
        };
        let requests = self
            .parts
            .picture(&proj.root)
            .map(|picture| picture.requests.clone())
            .unwrap_or_default();
        if let Some(ways) = self.ways_in.as_mut() {
            ways.found = find(&proj.index, &requests, &ways.typed);
        }
    }

    /// Enter on typed words that match: the picture with the places lit
    /// and numbered. A project with only the building selects the best
    /// match's file there; a match off the picture opens its code.
    fn show_found(&mut self, typed: &str, found: &[Found], cx: &mut Context<Self>) {
        let Some(proj) = self.project.as_ref() else {
            return;
        };
        let root = proj.root.clone();
        let places = match self
            .parts
            .picture(&root)
            .filter(|_| self.parts.shows(&root))
        {
            Some(picture) => places_of(&picture.scene, &proj.index, found),
            None => Vec::new(),
        };
        if self.parts.show_found(typed.trim(), places) {
            self.sync_found_pin();
            return;
        }
        let Some(best) = found.first() else {
            return;
        };
        if self.parts.shows(&root) {
            let (path, line) = (best.path.clone(), best.line);
            self.open_project_file(&path, line, cx);
        } else {
            let path = best.path.clone();
            self.select_on_map(&path, cx);
        }
    }

    /// Tells the found places whether the chosen one's file is pinned.
    pub(super) fn sync_found_pin(&mut self) {
        let pinned = self
            .parts
            .found
            .as_ref()
            .and_then(|found| found.chosen_place())
            .is_some_and(|place| self.pins.contains(&place.path));
        self.parts.set_found_pinned(pinned);
    }
}

/// Where the changed files are on the picture: a file's own slab, or the
/// ground of its part when the file has none.
fn changed_on_picture(
    picture: &PartsPicture,
    index: &GraphIndex,
    files: &[String],
) -> Vec<Changed> {
    let scene = &picture.scene;
    let mut out: Vec<Changed> = Vec::new();
    for path in files {
        let slab = picture
            .words
            .file_ids
            .iter()
            .enumerate()
            .find_map(|(ground, ids)| {
                let slab = ids.iter().position(|id| id == path)?;
                Some(und_core::layout_parts::SlabRef { ground, slab })
            });
        let found = match slab {
            Some(slab) => Some(Changed::Slab(slab)),
            None => index
                .node_index(path)
                .and_then(|file| index.part_number_of(file))
                .and_then(|part| scene.grounds.iter().position(|ground| ground.part == part))
                .map(Changed::Ground),
        };
        if let Some(found) = found.filter(|found| !out.contains(found)) {
            out.push(found);
        }
    }
    out
}

/// What the pointer is over on the first screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum WayTarget {
    Key(WayKey),
    TypingLine,
}

/// The button, typing line, or column at `position` of the window.
/// Buttons come first, then way 3's typing line, then the columns as a whole.
fn way_target_at(memo: &Rc<RefCell<WaysMemo>>, position: Point<Pixels>) -> Option<WayTarget> {
    let memo = memo.borrow();
    let origin = memo.origin?;
    let at = (
        f32::from(position.x) - origin.x,
        f32::from(position.y) - origin.y,
    );
    let contains = |a: Bounds<f32>| {
        at.0 >= a.origin.x
            && at.0 < a.origin.x + a.size.width
            && at.1 >= a.origin.y
            && at.1 < a.origin.y + a.size.height
    };
    if let Some(hit) = memo.hits.iter().find(|hit| contains(hit.area)) {
        return Some(WayTarget::Key(hit.key));
    }
    if memo.typing_area.is_some_and(contains) {
        return Some(WayTarget::TypingLine);
    }
    memo.zones
        .iter()
        .find(|hit| contains(hit.area))
        .map(|hit| WayTarget::Key(hit.key))
}
