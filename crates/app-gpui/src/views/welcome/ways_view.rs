//! The first screen of a project on the Map tab, "what did you come
//! for?" (`canvas::ways_in`): what its keys and clicks do, and where
//! each way leads.

use std::cell::{Cell, RefCell};

use gpui::canvas;

use super::*;
use crate::canvas::draw::shape::Pt;
use crate::canvas::parts::PRESS_DOWN;
use crate::canvas::parts_frame::PartsColors;
use crate::canvas::parts_paint::{paint_ops, WindowMeasure};
use crate::canvas::ways_in::{
    build_ways_in, minutes_for, Changed, Layout, Small, WayHit, WayKey, WaysInput,
};

/// What the last painted screen left for the mouse and the next render.
#[derive(Default)]
pub(in crate::views) struct WaysMemo {
    pub(in crate::views) hits: Vec<WayHit>,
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
    pub(in crate::views) memo: Rc<RefCell<WaysMemo>>,
}

impl WaysIn {
    pub(in crate::views) fn new() -> Self {
        Self {
            chosen: 0,
            was: None,
            shown_since: Cell::new(None),
            press: None,
            memo: Rc::new(RefCell::new(WaysMemo::default())),
        }
    }

    /// Seconds since the screen first showed. The first call starts the
    /// clock, so the screen arrives when it is first seen.
    fn seconds(&self) -> f32 {
        let since = self.shown_since.get().unwrap_or_else(|| {
            let now = Instant::now();
            self.shown_since.set(Some(now));
            now
        });
        since.elapsed().as_secs_f32()
    }

    fn choose(&mut self, way: usize) {
        if way != self.chosen {
            self.was = Some((self.chosen, Instant::now()));
            self.chosen = way;
        }
    }
}

/// Where a way leads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::views) enum Lead {
    /// The picture, following the requests one after the other.
    Follow,
    /// The Story tab, for a project with only the building.
    Story,
    Changes,
    /// The normal picture.
    Map,
}

impl ShellWindow {
    /// Where way `way` leads in the open project.
    pub(in crate::views) fn lead_of(&self, way: usize) -> Lead {
        let follows = self.project.as_ref().is_some_and(|proj| {
            self.parts.shows(&proj.root)
                && self
                    .parts
                    .picture(&proj.root)
                    .is_some_and(|picture| picture.first_way().is_some())
        });
        match way {
            0 if follows => Lead::Follow,
            0 => Lead::Story,
            1 => Lead::Changes,
            _ => Lead::Map,
        }
    }

    /// The files that changed since the person last looked, as the
    /// catch-up knows them, and how many there are. `None` while that is
    /// not read yet.
    fn ways_changed(&self) -> Option<(usize, Vec<String>)> {
        match &self.catch_up_offer {
            Some(offer) => Some((
                offer.changed_files,
                offer.stops.iter().map(|stop| stop.file.clone()).collect(),
            )),
            None if self.catch_up_read => Some((0, Vec::new())),
            None => None,
        }
    }

    /// The screen, while it shows on the Map tab.
    pub(super) fn ways_in_element(
        &mut self,
        theme: &ThemeTokens,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let ways = self.ways_in.as_ref()?;
        let proj = self.project.as_ref()?;
        let root = proj.root.clone();
        let index = Arc::clone(&proj.index);
        let reduce_motion = platform::reduce_motion_enabled();
        let t = ways.seconds();
        let chosen = ways.chosen;
        let was = ways.was.map(|(way, at)| (way, at.elapsed().as_secs_f32()));
        let press = ways
            .press
            .map(|(key, at)| (key, at.elapsed().as_secs_f32()))
            .filter(|(_, since)| *since < 1.0);
        let memo = ways.memo.clone();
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
        let minutes = picture.as_ref().map(|picture| {
            let stops = picture.ways.iter().flatten().map(|way| way.stops.len());
            minutes_for(stops.sum())
        });
        let outlined: Vec<Changed> = picture
            .as_ref()
            .map(|picture| changed_on_picture(picture, &index, &changed_files))
            .unwrap_or_default();
        let lit = picture
            .as_ref()
            .and_then(|picture| picture.words.start.as_ref().map(|spot| spot.block));
        if !reduce_motion && (window.is_window_active() || t < 3.0) {
            let handle = cx.entity().downgrade();
            window.on_next_frame(move |_, cx| {
                let _ = handle.update(cx, |_, cx| cx.notify());
            });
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
                    lit,
                });
                let input = WaysInput {
                    small,
                    minutes,
                    changed,
                    colors: &colors,
                    mode,
                    size: room,
                    t,
                    reduce_motion,
                    chosen,
                    was,
                    press,
                };
                let frame = build_ways_in(&input, &WindowMeasure { window });
                paint_ops(&frame.ops, origin, window, cx);
                let mut memo = paint_memo.borrow_mut();
                memo.hits = frame.hits;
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

        let on_release = cx.weak_entity();
        let click_memo = memo;
        Some(
            div()
                .id("ways-in")
                .relative()
                .flex_1()
                .min_w_0()
                .h_full()
                .overflow_hidden()
                .bg(rgb(theme.canvas_bg))
                .cursor_pointer()
                .on_mouse_up(MouseButton::Left, move |event, _window, cx| {
                    let memo = click_memo.borrow();
                    let Some(origin) = memo.origin else {
                        return;
                    };
                    let at = (
                        f32::from(event.position.x) - origin.x,
                        f32::from(event.position.y) - origin.y,
                    );
                    let hit = memo.hits.iter().find(|hit| {
                        let a = hit.area;
                        at.0 >= a.origin.x
                            && at.0 < a.origin.x + a.size.width
                            && at.1 >= a.origin.y
                            && at.1 < a.origin.y + a.size.height
                    });
                    if let Some(hit) = hit.copied() {
                        drop(memo);
                        let _ = on_release.update(cx, |this, cx| this.press_way_key(hit.key, cx));
                    }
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
            let handle = cx.entity().downgrade();
            window.on_next_frame(move |_, cx| {
                let _ = handle.update(cx, |_, cx| cx.notify());
            });
            return Vec::new();
        };
        let Some(proj) = self.project.as_ref() else {
            return Vec::new();
        };
        let scene = self.stack.scene_for(&proj.root, &proj.index);
        let layout = Layout::of(room);
        let first = scene.outline().next().map(|(_, block)| block.id.clone());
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
            "1" | "2" | "3" => {
                let way = key.parse::<usize>().unwrap_or(1) - 1;
                self.press_way_key(WayKey::Choice(way), cx);
            }
            "left" | "right" => {
                let way = if key == "left" {
                    ways.chosen.saturating_sub(1)
                } else {
                    (ways.chosen + 1).min(2)
                };
                ways.choose(way);
                cx.notify();
            }
            "enter" => self.press_way_key(WayKey::Go, cx),
            "/" => return false,
            _ => {}
        }
        true
    }

    /// Esc while the screen shows: the normal picture.
    pub(super) fn ways_in_escape(&mut self, cx: &mut Context<Self>) -> bool {
        let on_map = self
            .project
            .as_ref()
            .is_some_and(|proj| proj.active_tab == ActiveTab::Map);
        if !on_map || self.ways_in.is_none() {
            return false;
        }
        self.press_way_key(WayKey::Map, cx);
        true
    }

    /// A key of the screen goes down: its cap goes down at once, and the
    /// way is gone when the cap is down. A number key chooses its way
    /// first.
    fn press_way_key(&mut self, key: WayKey, cx: &mut Context<Self>) {
        let Some(ways) = self.ways_in.as_mut() else {
            return;
        };
        if let WayKey::Choice(way) = key {
            ways.choose(way);
        }
        // A key held down repeats; it goes once.
        if ways
            .press
            .is_some_and(|(down, at)| down == key && at.elapsed() < PRESS_DOWN)
        {
            return;
        }
        ways.press = Some((key, Instant::now()));
        cx.notify();
        if platform::reduce_motion_enabled() {
            self.go_way(key, cx);
            return;
        }
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(PRESS_DOWN).await;
            let _ = this.update(cx, |view, cx| view.go_way(key, cx));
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
            _ => self.lead_of(ways.chosen),
        };
        let root = self.project.as_ref().map(|proj| proj.root.clone());
        match lead {
            Lead::Follow => {
                let first = root
                    .and_then(|root| self.parts.picture(&root))
                    .and_then(|picture| picture.first_way());
                if let Some(bridge) = first {
                    self.parts.start_following(bridge);
                }
            }
            Lead::Story => self.select_tab(ActiveTab::Story, cx),
            Lead::Changes => self.select_tab(ActiveTab::Changes, cx),
            Lead::Map => {}
        }
        cx.notify();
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
