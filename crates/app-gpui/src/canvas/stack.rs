//! The Stack: the project drawn as a building of four floors.
//!
//! GPUI has no 3D engine. So this file works out where every corner of
//! every block lands on screen (`StackProjection`) and fills each face as
//! a flat shape, the farthest first, so that nearer faces cover the ones
//! behind them. All of it is painted in one `canvas()`: the floors, the
//! blocks, the beams of the selected file and the name tags.
//!
//! Nothing here is a GPUI element with its own click handler. The app asks
//! `StackState::block_under` which block is under the mouse.

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::prelude::FluentBuilder;
use gpui::{
    canvas, div, fill, font, linear_color_stop, linear_gradient, point, px, rgb, rgba, size,
    AnyElement, App, Background, Bounds, Font, FontWeight, Hsla, InteractiveElement, IntoElement,
    MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, ParentElement, Path, Pixels, Point,
    ScrollWheelEvent, SharedString, StatefulInteractiveElement, Styled, TextRun, Window,
};
use und_core::layout_stack::{
    build_stack, build_stack_folder, stress_scene, StackBlock, StackProjection, StackScene,
    MAX_BLOCKS, SLAB,
};
use und_core::view::GraphIndex;

use crate::anim::button::{ItemBeat, ItemTracker, Ms};
use crate::anim::{ease_out_cubic, lerp, CAMERA_GLIDE_MS};
use crate::assets::{FONT_MONO_FAMILY, FONT_UI_FAMILY};
use crate::canvas::territory::{
    legend_bar, legend_capsule, legend_entry, USED_BY_WORDS, USES_WORDS,
};
use crate::theme::{ThemeMode, ThemeTokens};

/// A frame must take no longer than this to show 60 pictures a second.
const FRAME_BUDGET: Duration = Duration::from_micros(16_667);
/// The first frames are not counted: the window is still opening.
const WARM_UP_FRAMES: usize = 30;
/// How fast the building turns by itself, in degrees a second.
const SPIN_SPEED: f32 = 30.0;
/// The mouse may move this far between press and release and still click.
const CLICK_SLACK: f32 = 3.0;
/// Safe 3D camera tilt range (degrees) so the building never pancakes flat.
pub(crate) const MIN_TILT: f32 = 20.0;
pub(crate) const MAX_TILT: f32 = 76.0;
/// At most this many name tags of connected files, so they stay readable.
const MOST_TAGS: usize = 14;
/// In a window at least this wide the legend starts open. In a narrower
/// one it starts as its small button, so that it covers no blocks.
const LEGEND_OPEN_WIDTH: f32 = 1100.0;

/// What the environment asks for when measuring.
#[derive(Debug, Clone)]
pub struct StackSettings {
    /// `UND_STACK_STRESS=2500`: draw a made-up building with this many
    /// faces instead of the project.
    pub stress_faces: Option<usize>,
    /// `UND_STACK_MAX_BLOCKS=800`: more files than this become one block
    /// per folder.
    pub max_blocks: usize,
    /// `UND_STACK_SPIN=1`: the building turns by itself.
    pub spin: bool,
    /// `UND_FRAME_LOG=1`: print how long the frames take.
    pub frame_log: bool,
    /// `UND_FRAME_LOG_FRAMES=600`: quit after this many counted frames.
    pub quit_after: Option<usize>,
    /// `UND_STACK_OPEN=src/ui/`: start inside this folder block, for
    /// window captures. Only when the project is shown as folders.
    pub open_folder: Option<String>,
}

impl StackSettings {
    pub fn from_env() -> Self {
        let set = |name: &str| std::env::var(name).ok().filter(|value| !value.is_empty());
        let number = |name: &str| set(name).and_then(|value| value.parse::<usize>().ok());
        let on = |name: &str| set(name).is_some_and(|value| value != "0");
        Self {
            stress_faces: number("UND_STACK_STRESS"),
            max_blocks: number("UND_STACK_MAX_BLOCKS").unwrap_or(MAX_BLOCKS),
            spin: on("UND_STACK_SPIN"),
            frame_log: on("UND_FRAME_LOG"),
            quit_after: number("UND_FRAME_LOG_FRAMES"),
            open_folder: set("UND_STACK_OPEN"),
        }
    }
}

/// From where the building is seen.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StackCamera {
    /// Degrees around the upright axis.
    pub turn: f32,
    /// Degrees the viewer looks down: 0 from the side, 90 from above.
    pub tilt: f32,
    pub zoom: f32,
    pub pan_x: f32,
    pub pan_y: f32,
}

impl Default for StackCamera {
    fn default() -> Self {
        Self {
            turn: 32.0,
            tilt: 27.0,
            zoom: 1.0,
            pan_x: 0.0,
            pan_y: 0.0,
        }
    }
}

/// Where the last painted picture put the building: enough to turn a
/// place of the window back into a place of the building.
#[derive(Debug, Clone, Copy)]
pub struct StackFrame {
    left: f32,
    top: f32,
    scale: f32,
    projection: StackProjection,
    /// The scale at zoom 1, and how far the building's middle is from the
    /// middle of the picture at zoom 1. `look_at` works from these.
    fit_scale: f32,
    shift: (f32, f32),
    /// Width and height of the room the building is drawn in.
    room: (f32, f32),
}

/// What a release of the mouse button was.
pub enum StackClick {
    /// The end of a drag: nothing to do.
    Drag,
    /// A click on the block with this id.
    Block(String),
    /// A click on a folder block: the Stack now shows that folder.
    Folder,
    /// A click beside every block.
    Empty,
}

/// The state of the Stack between frames.
pub struct StackState {
    pub settings: StackSettings,
    scene: Option<(PathBuf, Rc<StackScene>)>,
    /// The folder blocks that were opened, the outer one first: the id of
    /// each and the `folder_levels` of the scene it was in.
    opened: Vec<(String, usize)>,
    /// Where the camera is going. `camera_now` is where it is.
    pub camera: StackCamera,
    /// A camera move under way: where it began, and when.
    glide: Option<(StackCamera, Instant)>,
    /// Where the mouse was pressed, where it is now, and whether it moved.
    drag: Option<(Point<Pixels>, Point<Pixels>, bool)>,
    /// The id of the block under the mouse.
    pub hovered: Option<String>,
    /// Shared hover/press beat tracker for blocks on the Stack, using the
    /// same timings and curves (`anim::button`) as glass buttons.
    block_tracker: ItemTracker<(usize, usize)>,
    /// The id of the block the keyboard is at, when the keys move a
    /// cursor and not the selection: in the outline list, and in a
    /// building of folders.
    pub cursor: Option<String>,
    pub frame: Rc<Cell<Option<StackFrame>>>,
    /// Where in the window the picture of the open project was last
    /// painted: the Stack, or the Map laid flat. `None` while no such
    /// picture is on screen. A pinch asks it whether the pointer is over
    /// the picture.
    pub painted_at: Rc<Cell<Option<Bounds<Pixels>>>>,
    started: Instant,
    pub log: Option<Rc<RefCell<FrameLog>>>,
    /// The blocks a tab asked the camera to show, and whether the camera
    /// still has to go there.
    looks_at: Option<Vec<String>>,
    look_pending: bool,
    /// The user moved the camera by hand after it went to those blocks.
    strayed: bool,
    /// Whether the person opened or closed the legend. `None` until they
    /// do: then the width of the window decides (`legend_open`).
    pub legend: Option<bool>,
}

impl StackState {
    pub fn new(settings: StackSettings) -> Self {
        let log = settings
            .frame_log
            .then(|| Rc::new(RefCell::new(FrameLog::new(settings.quit_after))));
        Self {
            settings,
            scene: None,
            opened: Vec::new(),
            camera: StackCamera::default(),
            glide: None,
            drag: None,
            hovered: None,
            block_tracker: ItemTracker::new(),
            cursor: None,
            frame: Rc::new(Cell::new(None)),
            painted_at: Rc::new(Cell::new(None)),
            started: crate::clock::now(),
            log,
            looks_at: None,
            look_pending: false,
            strayed: false,
            legend: None,
        }
    }

    /// `true` when the legend shows its list, `false` when it is only its
    /// button. What the person chose stays; before that a wide window
    /// shows the list and a narrow one keeps the room for the blocks.
    pub fn legend_open(&self, window_width: f32) -> bool {
        self.legend.unwrap_or(window_width >= LEGEND_OPEN_WIDTH)
    }

    /// Asks the camera to show these blocks: the files of a Story stop, or
    /// of a Quiz question. `None` asks for the whole building. Asking for
    /// the same blocks again does nothing, so the camera stays where the
    /// user moved it by hand.
    pub fn look_at(&mut self, blocks: Option<Vec<String>>) {
        if self.looks_at != blocks {
            self.looks_at = blocks;
            self.look_pending = true;
        }
    }

    /// `true` once the building was painted and the camera is where
    /// the tab asked it to be. The test keys wait for this.
    pub fn is_settled(&self) -> bool {
        self.frame.get().is_some() && !self.look_pending
    }

    /// `true` when a tab sent the camera to some blocks and the user
    /// moved it by hand since: the picture may no longer show what the
    /// panel talks about. `look_again` goes back.
    pub fn left_its_look(&self) -> bool {
        self.strayed && self.looks_at.is_some() && !self.look_pending
    }

    /// "Fit": back to the blocks `look_at` asked for, or to the whole
    /// building when it asked for none.
    pub fn look_again(&mut self, glides: bool) {
        if self.looks_at.is_some() {
            self.look_pending = true;
        } else {
            self.fit(glides);
        }
    }

    /// Sends the camera where `look_at` asked. It needs one painted picture
    /// to measure with, so the first call after a new project waits.
    pub fn settle_look(&mut self, glides: bool) {
        if !self.look_pending {
            return;
        }
        self.strayed = false;
        let Some(blocks) = self.looks_at.clone() else {
            self.look_pending = false;
            self.fit(glides);
            return;
        };
        let (Some(frame), Some((_, scene))) = (self.frame.get(), self.scene.as_ref()) else {
            return;
        };
        let target = look_target(scene, &frame, &blocks, self.resting_camera());
        self.look_pending = false;
        self.move_camera(target, glides);
    }

    /// The building of the open project, or of the folder that was opened
    /// in it. Built once, and again when a folder is opened or closed.
    pub fn scene_for(&mut self, root: &std::path::Path, index: &GraphIndex) -> Rc<StackScene> {
        match &self.scene {
            Some((built_for, scene)) if built_for == root => return scene.clone(),
            // Another project: its folders are not the opened ones.
            Some(_) => self.opened.clear(),
            None => {}
        }
        let started = Instant::now(); // real clock: how long the layout took
        let most = self.settings.max_blocks;
        let mut scene = match (self.settings.stress_faces, self.opened.last()) {
            (Some(faces), _) => stress_scene(faces),
            (None, Some((folder, levels))) => build_stack_folder(index, folder, *levels, most),
            (None, None) => build_stack(index, None, most),
        };
        if let Some(folder) = self.settings.open_folder.take() {
            if scene.grouped && scene.find(&folder).is_some() {
                let levels = scene.folder_levels;
                scene = build_stack_folder(index, &folder, levels, most);
                self.opened.push((folder, levels));
            }
        }
        let scene = Rc::new(scene);
        if self.settings.frame_log {
            let bands: Vec<String> = scene
                .bands
                .iter()
                .enumerate()
                .map(|(number, band)| {
                    let blocks: usize = scene
                        .floors
                        .iter()
                        .flat_map(|floor| &floor.blocks)
                        .filter(|block| block.band == number)
                        .count();
                    format!("{} {}", band.label, blocks)
                })
                .collect();
            eprintln!(
                "stack scene: {} files as {} blocks{}, built in {:.1} ms. Blocks per band: {}. \
                 No start leads to {} of the files ({:.0}%)",
                scene.files,
                scene.block_count(),
                if scene.grouped {
                    " (one per folder)"
                } else {
                    ""
                },
                started.elapsed().as_secs_f64() * 1000.0, // real clock: how long the layout took
                bands.join(", "),
                scene.no_start,
                100.0 * scene.no_start as f32 / scene.files.max(1) as f32,
            );
        }
        self.scene = Some((root.to_path_buf(), scene.clone()));
        self.hovered = None;
        self.block_tracker = ItemTracker::new();
        self.frame.set(None);
        self.camera = StackCamera::default();
        self.glide = None;
        scene
    }

    /// The name of the opened folder, for the "back" button.
    pub fn opened_folder(&self) -> Option<&str> {
        self.opened.last().map(|(folder, _)| folder.as_str())
    }

    /// The folder blocks that are open, the outer one first. This is what
    /// is saved, so that the project opens in the same folder next time.
    pub fn opened_folders(&self) -> Vec<String> {
        self.opened
            .iter()
            .map(|(folder, _)| folder.clone())
            .collect()
    }

    /// A project was opened: the Stack goes into the folders that were
    /// open when it was closed (`folders`, the outer one first). When one
    /// of them is gone, or the project is no longer shown as folders, it
    /// starts at the top of the project.
    pub fn reopen(&mut self, index: &GraphIndex, folders: &[String]) {
        let mut chain = self.folders_still_there(index, folders);
        // Half of the way down is a place the person never left the
        // project at: the top is easier to find one's way from.
        if chain.len() != folders.len() {
            chain.clear();
        }
        self.opened = chain;
        self.scene = None;
        self.cursor = None;
    }

    /// The project was read again while it stays open (a file was saved,
    /// a folder was deleted): the building is built anew from it at the
    /// next picture. The opened folders stay open as far as they still
    /// exist: a folder that is gone falls back to the nearest outer
    /// folder that is still there, or to the top of the project.
    pub fn map_read_again(&mut self, index: &GraphIndex) {
        let open = self.opened_folders();
        let kept = self.folders_still_there(index, &open);
        if kept.len() != open.len() {
            self.cursor = None;
        }
        self.opened = kept;
        self.scene = None;
    }

    /// The folders of `folders` (the outer one first) that can still be
    /// opened in the building of `index`, up to the first one that is
    /// gone, each with how its building is cut.
    fn folders_still_there(&self, index: &GraphIndex, folders: &[String]) -> Vec<(String, usize)> {
        if self.settings.stress_faces.is_some() {
            return Vec::new();
        }
        folder_chain(index, folders, self.settings.max_blocks)
    }

    /// Leaves the opened folder: back to the building it is a block of.
    pub fn close_folder(&mut self) {
        if self.opened.pop().is_some() {
            self.scene = None;
            self.cursor = None;
        }
    }

    fn glide_running(&self) -> bool {
        self.glide.is_some_and(|(_, began)| {
            crate::clock::since(began) < Duration::from_millis(CAMERA_GLIDE_MS)
        })
    }

    /// `true` when the picture must be drawn again right away.
    pub fn keeps_moving(&self, reduce_motion: bool) -> bool {
        self.settings.frame_log
            || (self.settings.spin && !reduce_motion)
            || self.glide_running()
            || self.look_pending
            || self.block_tracker.moving_for(self.now_ms(), reduce_motion)
    }

    fn now_ms(&self) -> Ms {
        crate::clock::since(self.started).as_secs_f64() * 1000.0
    }

    /// The hover/press beats of blocks currently animating on the Stack.
    pub fn block_beats(&self, reduce_motion: bool) -> Vec<((usize, usize), ItemBeat)> {
        self.block_tracker.beats(self.now_ms(), reduce_motion)
    }

    fn block_slot(&self, id: &str) -> Option<(usize, usize)> {
        self.scene.as_ref()?.1.find(id)
    }

    /// Starts a camera move from where the camera is now to `target`.
    /// With `glides` false it jumps.
    fn move_camera(&mut self, target: StackCamera, glides: bool) {
        let mut from = self.resting_camera();
        // Turn the short way round, also after many turns by hand.
        from.turn = target.turn + (from.turn - target.turn + 180.0).rem_euclid(360.0) - 180.0;
        self.camera = target;
        self.glide = glides.then(|| (from, crate::clock::now()));
    }

    /// The camera without the turn it makes by itself.
    fn resting_camera(&self) -> StackCamera {
        let to = self.camera;
        let Some((from, began)) = self.glide.filter(|_| self.glide_running()) else {
            return to;
        };
        let part = crate::clock::since(began).as_secs_f32() * 1000.0 / CAMERA_GLIDE_MS as f32;
        let t = ease_out_cubic(part.clamp(0.0, 1.0));
        StackCamera {
            turn: lerp(from.turn, to.turn, t),
            tilt: lerp(from.tilt, to.tilt, t),
            zoom: lerp(from.zoom, to.zoom, t),
            pan_x: lerp(from.pan_x, to.pan_x, t),
            pan_y: lerp(from.pan_y, to.pan_y, t),
        }
    }

    /// The camera now: it may be gliding, or turning by itself.
    pub fn camera_now(&self, reduce_motion: bool) -> StackCamera {
        // A measurement always turns, so that every run draws the same frames.
        let spins = self.settings.spin && (self.settings.frame_log || !reduce_motion);
        let mut camera = self.resting_camera();
        if spins {
            camera.turn += crate::clock::since(self.started).as_secs_f32() * SPIN_SPEED;
        }
        camera
    }

    /// The id of the block drawn at this place of the window.
    pub fn block_under(&self, position: Point<Pixels>) -> Option<String> {
        let frame = self.frame.get()?;
        let (_, scene) = self.scene.as_ref()?;
        let x = (f32::from(position.x) - frame.left) / frame.scale;
        let y = (f32::from(position.y) - frame.top) / frame.scale;
        let (floor, block) = scene.block_at(&frame.projection, x, y)?;
        Some(scene.floors[floor].blocks[block].id.clone())
    }

    /// A place of the window where this block was drawn last: the middle
    /// of what can be seen of it. For a test that clicks on a block.
    /// `None` when the block is not drawn, or when others hide it.
    #[cfg(test)]
    pub fn place_of(&self, id: &str) -> Option<Point<Pixels>> {
        let drawn = self.painted_at.get()?;
        let (left, top) = (f32::from(drawn.origin.x), f32::from(drawn.origin.y));
        let (wide, high) = (f32::from(drawn.size.width), f32::from(drawn.size.height));
        let mut places: Vec<(f32, f32)> = Vec::new();
        let mut y = top;
        while y < top + high {
            let mut x = left;
            while x < left + wide {
                if self
                    .block_under(gpui::point(gpui::px(x), gpui::px(y)))
                    .as_deref()
                    == Some(id)
                {
                    places.push((x, y));
                }
                x += 2.0;
            }
            y += 2.0;
        }
        let count = places.len() as f32;
        let middle = (
            places.iter().map(|place| place.0).sum::<f32>() / count,
            places.iter().map(|place| place.1).sum::<f32>() / count,
        );
        let at = |(x, y): (f32, f32)| gpui::point(gpui::px(x), gpui::px(y));
        let first = *places.first()?;
        if self.block_under(at(middle)).as_deref() == Some(id) {
            Some(at(middle))
        } else {
            Some(at(first))
        }
    }

    pub fn press(&mut self, position: Point<Pixels>) {
        self.drag = Some((position, position, false));
        let slot = self
            .block_under(position)
            .and_then(|id| self.block_slot(&id));
        let now = self.now_ms();
        self.block_tracker.mouse_down(slot, now, |_| true);
    }

    /// The mouse moved. With the button down it turns and tilts the
    /// building, without it the block under the mouse lights up.
    /// `true` when the picture changed.
    pub fn pointer_moved(&mut self, position: Point<Pixels>, pressed: bool) -> bool {
        if !pressed {
            self.drag = None;
            let under = self.block_under(position);
            let changed = under != self.hovered;
            let slot = under.as_deref().and_then(|id| self.block_slot(id));
            let now = self.now_ms();
            let rm = crate::platform::reduce_motion_enabled();
            self.block_tracker.pointer_moved(slot, now, rm);
            self.hovered = under;
            return changed;
        }
        let Some((from, last, moved)) = self.drag else {
            return false;
        };
        let far = f32::from(position.x - from.x).abs() + f32::from(position.y - from.y).abs();
        if !moved && far <= CLICK_SLACK {
            return false;
        }
        // The hand takes over from a move under way.
        self.block_tracker.cancel_press(self.now_ms());
        self.camera = self.resting_camera();
        self.glide = None;
        self.strayed = true;
        self.camera.turn += f32::from(position.x - last.x) * 0.4;
        self.camera.tilt =
            (self.camera.tilt + f32::from(position.y - last.y) * 0.25).clamp(MIN_TILT, MAX_TILT);
        self.drag = Some((from, position, true));
        self.hovered = None;
        true
    }

    pub fn release(&mut self, position: Point<Pixels>) -> StackClick {
        let slot = self
            .block_under(position)
            .and_then(|id| self.block_slot(&id));
        let now = self.now_ms();
        self.block_tracker.mouse_up(slot, now);
        match self.drag.take() {
            Some((_, _, false)) => match self.block_under(position) {
                Some(id) => self.pick(id),
                None => StackClick::Empty,
            },
            _ => StackClick::Drag,
        }
    }

    /// A click on a block: a folder block opens, a file is selected.
    /// What a click on a block does, and the Enter key on it: a folder
    /// block opens, a file block is given back to be selected.
    pub fn pick(&mut self, id: String) -> StackClick {
        self.cursor = None;
        let folder_levels = self
            .scene
            .as_ref()
            .filter(|(_, scene)| scene.grouped && self.settings.stress_faces.is_none())
            .map(|(_, scene)| scene.folder_levels);
        match folder_levels {
            Some(levels) => {
                self.opened.push((id, levels));
                self.scene = None;
                StackClick::Folder
            }
            None => StackClick::Block(id),
        }
    }

    /// Turns the building, for the keyboard: by a quarter, the camera
    /// comes to the next of the four corner views.
    pub fn turn_by(&mut self, degrees: f32, glides: bool) {
        let mut camera = self.resting_camera();
        camera.turn += degrees;
        self.strayed = true;
        self.move_camera(camera, glides);
    }

    /// The scroll wheel moves the picture. It follows the hand: no glide.
    pub fn pan_by(&mut self, dx: f32, dy: f32) {
        let mut camera = self.resting_camera();
        camera.pan_x = (camera.pan_x + dx).clamp(-2400.0, 2400.0);
        camera.pan_y = (camera.pan_y + dy).clamp(-2400.0, 2400.0);
        self.strayed = true;
        self.move_camera(camera, false);
    }

    /// Zooms by a share: 0.15 is 15% nearer. `glides` for a key press,
    /// not for the scroll wheel.
    pub fn zoom_by(&mut self, step: f32, glides: bool) {
        let mut camera = self.camera;
        camera.zoom = (camera.zoom * (1.0 + step)).clamp(0.5, 6.0);
        self.strayed = true;
        self.move_camera(camera, glides);
    }

    /// Back to the whole building, seen from where it first was.
    pub fn fit(&mut self, glides: bool) {
        self.move_camera(StackCamera::default(), glides);
    }
}

/// Strips keyboard-shortcut instructions from a caller-provided click hint so
/// on-screen overview hints stay concise and mouse-focused.
fn mouse_only_click_hint(click_hint: &str) -> &str {
    match click_hint {
        "" => "",
        "left and right arrows go back and forth" => "",
        "press A, B, C or D, or click a block" | "click a block or use the arrow keys" => {
            "click a block"
        }
        other => other,
    }
}

/// The hints at the bottom of the picture: concise mouse hints, and
/// whether the bands of steps cover the smaller part of the project (a
/// library, or a framework that loads its code by name). How many files
/// and folders there are is the title of the panel beside the picture
/// (`outline_title`), so it is not said here again.
fn stack_hints(scene: &StackScene, click_hint: &str) -> Vec<String> {
    let mut hints = vec!["drag to turn".to_string(), "scroll to zoom".to_string()];
    if scene.grouped {
        hints.push("click a folder to open it".to_string());
    } else {
        let clean = mouse_only_click_hint(click_hint);
        if !clean.is_empty() {
            hints.push(clean.to_string());
        }
    }
    hints.extend(scene.no_start_of_these_note());
    hints
}

/// Checks saved folders against the project as it is now. Gives each
/// folder with the `folder_levels` of the building it is a block of, as
/// `StackState::opened` keeps them. It stops before the first folder that
/// can no longer be opened: a folder that was deleted or renamed, or a
/// project that got small enough to show every file as its own block.
/// The folders outside that one are kept.
fn folder_chain(index: &GraphIndex, folders: &[String], most: usize) -> Vec<(String, usize)> {
    let mut chain: Vec<(String, usize)> = Vec::new();
    if folders.is_empty() {
        return chain;
    }
    let mut scene = build_stack(index, None, most);
    for folder in folders {
        if let Some((outer, levels)) = chain.last() {
            scene = build_stack_folder(index, outer, *levels, most);
        }
        if !scene.grouped || scene.find(folder).is_none() {
            // This folder is gone: the ones outside it still exist.
            return chain;
        }
        chain.push((folder.clone(), scene.folder_levels));
    }
    chain
}

/// The camera that shows `blocks` in the middle of the picture, as near
/// as they fit, seen from the side `now` looks from. Without any of the
/// blocks in the building: the whole building.
fn look_target(
    scene: &StackScene,
    frame: &StackFrame,
    blocks: &[String],
    now: StackCamera,
) -> StackCamera {
    // Where each block's roof is at zoom 1, counted from the middle of
    // the picture.
    let (middle_x, middle_z) = (scene.width / 2.0, scene.depth / 2.0);
    let places: Vec<(f32, f32)> = blocks
        .iter()
        .filter_map(|id| scene.find(id))
        .map(|(floor, block)| {
            let base_y = scene.floors[floor].base_y;
            let block = &scene.floors[floor].blocks[block];
            let (flat_x, flat_y) = frame.projection.project(
                block.x + block.width / 2.0 - middle_x,
                base_y + block.height,
                block.z + block.depth / 2.0 - middle_z,
            );
            (
                frame.shift.0 + flat_x * frame.fit_scale,
                frame.shift.1 + flat_y * frame.fit_scale,
            )
        })
        .collect();
    let whole = StackCamera {
        zoom: 1.0,
        pan_x: 0.0,
        pan_y: 0.0,
        ..now
    };
    if places.is_empty() {
        return whole;
    }
    let low = |pick: fn(&(f32, f32)) -> f32| places.iter().map(pick).fold(f32::MAX, f32::min);
    let high = |pick: fn(&(f32, f32)) -> f32| places.iter().map(pick).fold(f32::MIN, f32::max);
    let (x0, x1) = (low(|place| place.0), high(|place| place.0));
    let (y0, y1) = (low(|place| place.1), high(|place| place.1));
    // Room around the blocks for their name tags and their neighbors.
    const AROUND: f32 = 420.0;
    // Not nearer than this: the floors around the blocks stay in the
    // picture, so that it is still seen where in the building they are.
    const NEAREST: f32 = 1.5;
    let zoom = (frame.room.0 / (x1 - x0 + AROUND))
        .min(frame.room.1 / (y1 - y0 + AROUND))
        .clamp(1.0, NEAREST);
    StackCamera {
        zoom,
        pan_x: -(x0 + x1) / 2.0 * zoom,
        pan_y: -(y0 + y1) / 2.0 * zoom,
        ..now
    }
}

/// Counts how long the frames take and prints it.
pub struct FrameLog {
    last_paint: Option<Instant>,
    seen: usize,
    paint: Vec<Duration>,
    between: Vec<Duration>,
    quit_after: Option<usize>,
    finished: bool,
}

impl FrameLog {
    fn new(quit_after: Option<usize>) -> Self {
        Self {
            last_paint: None,
            seen: 0,
            paint: Vec::new(),
            between: Vec::new(),
            quit_after,
            finished: false,
        }
    }

    /// Notes one frame. `true` when the wanted number of frames is reached.
    fn record(&mut self, began: Instant, shapes: usize, faces: usize) -> bool {
        let paint = began.elapsed(); // real clock: how long a paint took
        let between = self.last_paint.map(|last| began.duration_since(last));
        self.last_paint = Some(began);
        self.seen += 1;
        if self.seen <= WARM_UP_FRAMES || self.finished {
            return false;
        }
        self.paint.push(paint);
        self.between.extend(between);
        let counted = self.paint.len();
        let last = self.quit_after == Some(counted);
        if counted.is_multiple_of(120) || last {
            eprintln!("{}", self.summary(shapes, faces));
        }
        self.finished = last;
        last
    }

    fn summary(&self, shapes: usize, faces: usize) -> String {
        let (paint_mid, paint_95, paint_max) = spread(&self.paint);
        let (mid, p95, max) = spread(&self.between);
        let slow = self
            .between
            .iter()
            .filter(|&&time| time > FRAME_BUDGET + Duration::from_millis(1))
            .count();
        format!(
            "stack frames: {} counted, {faces} block faces, {shapes} shapes | \
             paint: middle {paint_mid:.2} ms, 95% under {paint_95:.2}, slowest {paint_max:.2} | \
             frame to frame: middle {mid:.2} ms, 95% under {p95:.2}, slowest {max:.2} | \
             slower than 17.7 ms: {slow} of {}",
            self.paint.len(),
            self.between.len(),
        )
    }
}

/// The middle value, the value 95% stay under, and the largest, in ms.
fn spread(times: &[Duration]) -> (f64, f64, f64) {
    if times.is_empty() {
        return (0.0, 0.0, 0.0);
    }
    let mut sorted: Vec<f64> = times
        .iter()
        .map(|time| time.as_secs_f64() * 1000.0)
        .collect();
    sorted.sort_by(f64::total_cmp);
    let at = |share: f64| sorted[((sorted.len() - 1) as f64 * share).round() as usize];
    (at(0.5), at(0.95), at(1.0))
}

/// The colors of the building, from the design boards and the theme.
#[derive(Clone, Copy)]
struct StackColors {
    plate: u32,
    plate_side_x: u32,
    plate_side_z: u32,
    plate_edge: u32,
    band: u32,
    band_line: u32,
    side_x: (u32, u32),
    side_z: (u32, u32),
    edge: u32,
    /// The same three for a block that steps back, because another file
    /// is selected and this one has nothing to do with it.
    quiet_side_x: (u32, u32),
    quiet_side_z: (u32, u32),
    quiet_edge: u32,
    /// What is behind the building.
    ground: u32,
    /// The top of a block, one tint per floor, and the pure tint beside
    /// the floor's name.
    tops: [u32; 4],
    hues: [u32; 4],
    selected_top: u32,
    /// Blue: the selected file, and the files it uses.
    uses: u32,
    /// Gold: the files that use the selected file.
    used_by: u32,
    text: u32,
    text_quiet: u32,
    tag: u32,
    /// Green: a right answer, a new file. Red: a wrong answer.
    right: u32,
    wrong: u32,
}

impl StackColors {
    fn of(theme: &ThemeTokens) -> Self {
        let light = theme.mode == ThemeMode::Light;
        let (top, hues, share) = if light {
            (0xFFFFFF, [0x7C5CD6, 0xC7487A, 0x1F9E8E, 0x5E6C8A], 0.22)
        } else {
            (0x3A3D4E, [0xB5A2F0, 0xE79BB6, 0x6FCFC0, 0x9AA6BF], 0.30)
        };
        let tops = hues.map(|hue| mix(top, hue, share));
        let ground = theme.canvas_bg;
        let back = |(from, to): (u32, u32)| (mix(from, ground, 0.6), mix(to, ground, 0.6));
        let shared = |colors: Self| Self {
            quiet_side_x: back(colors.side_x),
            quiet_side_z: back(colors.side_z),
            ground,
            tops,
            hues,
            selected_top: mix(top, theme.accent_outgoing, 0.55),
            uses: theme.accent_outgoing,
            used_by: theme.accent_incoming,
            text: theme.text_primary,
            text_quiet: theme.text_secondary,
            tag: theme.surface_elevated,
            right: theme.accent_success,
            wrong: theme.accent_danger,
            ..colors
        };
        if light {
            shared(Self {
                // Thin, so that an upper floor does not fog the blocks under it.
                plate: 0xFFFFFF4D,
                plate_side_x: 0x14171F14,
                plate_side_z: 0x14171F1F,
                plate_edge: 0x14171F2E,
                band: 0x14171F0B,
                band_line: 0x14171F33,
                side_x: (0xDAD5CA, 0xC8C2B5),
                side_z: (0xE9E5DC, 0xD9D4C8),
                edge: 0x14171F3D,
                quiet_edge: 0x14171F1F,
                ..Self::blank()
            })
        } else {
            shared(Self {
                plate: 0xFFFFFF0B,
                plate_side_x: 0xFFFFFF0D,
                plate_side_z: 0xFFFFFF17,
                plate_edge: 0xFFFFFF2B,
                band: 0xFFFFFF0B,
                band_line: 0xFFFFFF2E,
                side_x: (0x21222D, 0x15161D),
                side_z: (0x2C2E3C, 0x1C1D27),
                edge: 0xFFFFFF42,
                quiet_edge: 0xFFFFFF1C,
                ..Self::blank()
            })
        }
    }

    fn blank() -> Self {
        Self {
            plate: 0,
            plate_side_x: 0,
            plate_side_z: 0,
            plate_edge: 0,
            band: 0,
            band_line: 0,
            side_x: (0, 0),
            side_z: (0, 0),
            edge: 0,
            quiet_side_x: (0, 0),
            quiet_side_z: (0, 0),
            quiet_edge: 0,
            ground: 0,
            tops: [0; 4],
            hues: [0; 4],
            selected_top: 0,
            uses: 0,
            used_by: 0,
            text: 0,
            text_quiet: 0,
            tag: 0,
            right: 0,
            wrong: 0,
        }
    }
}

/// `share` of the way from color `a` to color `b`.
pub(crate) fn mix(a: u32, b: u32, share: f32) -> u32 {
    let channel = |shift: u32| {
        let (from, to) = (((a >> shift) & 0xFF) as f32, ((b >> shift) & 0xFF) as f32);
        ((from * (1.0 - share) + to * share).round() as u32) << shift
    };
    channel(16) | channel(8) | channel(0)
}

/// Which blocks stand out, by graph id.
#[derive(Debug, Clone, Default)]
pub struct StackMarks {
    pub selected: Option<String>,
    /// The files that use the selected file.
    pub used_by: Vec<String>,
    /// The files the selected file uses.
    pub uses: Vec<String>,
    /// The block of the file that the line of code under the pointer
    /// leads to, in the code panel. Never the selected block.
    pub pointed: Option<String>,
    pub hovered: Option<String>,
    /// Signs a tab puts on blocks: quiz letters, changes, a story stop.
    pub flags: Vec<StackFlag>,
    /// A sign that is going away: its block and how much of the sign is
    /// left, from 1 (all of it) to 0. A block not named here shows its
    /// sign in full.
    pub fading: Vec<(String, f32)>,
    /// Story: the steps the program takes to the files of a stop. A beam
    /// is drawn from the first block of each pair to the second.
    pub way: Vec<(String, String)>,
    /// Active hover/press beats for Stack blocks (`StackState::block_beats`).
    pub block_beats: Vec<((usize, usize), ItemBeat)>,
    /// Respect Motion: Less (instant color-only hover, zero block lift/sink).
    pub reduce_motion: bool,
}

/// A sign on one block.
#[derive(Debug, Clone, PartialEq)]
pub struct StackFlag {
    pub block: String,
    pub sign: FlagSign,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum FlagSign {
    /// Quiz: the file the question is about.
    Asked,
    /// Quiz: a choice, with its letter.
    Choice(char),
    /// Quiz: the right answer, after an answer was given.
    Right(char),
    /// Quiz: the wrong answer that was given.
    Wrong(char),
    /// Changes: a file that was edited.
    Edited,
    /// Changes: a file that is new.
    New,
    /// Changes: a file that was not touched but uses something that changed.
    Affected,
    /// Story: a file of the stop you are at.
    Stop,
    /// A coding agent read this file a moment ago.
    AgentRead,
    /// A coding agent searched in this folder or file a moment ago.
    AgentSearched,
    /// A coding agent changed this file a moment ago.
    AgentEdited,
    /// The file was saved a moment ago, and nothing says by whom: by
    /// the person, or by an agent without hooks.
    EditedNow,
    /// The person pinned this file as a starting point for their agent.
    Pinned,
    /// The person answered a question about this file, and the file is
    /// as it was then.
    Known,
    /// The person answered a question about this file, and it changed
    /// after that.
    KnownChanged,
}

impl FlagSign {
    /// What the name tag of the block says instead of the file's name,
    /// so that the sign is told apart without its color or shape.
    pub fn words(self) -> Option<&'static str> {
        match self {
            Self::AgentRead => Some("the agent read this"),
            Self::AgentSearched => Some("the agent searched here"),
            Self::AgentEdited => Some("the agent changed this"),
            Self::EditedNow => Some("someone is changing this now"),
            Self::Pinned => Some("pinned for your agent"),
            Self::Known => Some("you know this"),
            Self::KnownChanged => Some("changed since you learned it"),
            _ => None,
        }
    }

    /// `true` for a sign whose words stand behind the file's name and
    /// not in its place: the name is what the person looks for.
    fn keeps_name(self) -> bool {
        matches!(self, Self::Known | Self::KnownChanged)
    }

    /// The name tag of a sign that keeps the file's name, as one
    /// sentence: "you know cart store".
    fn words_with_name(self, name: &str) -> Option<String> {
        match self {
            Self::Known => Some(format!("you know {name}")),
            Self::KnownChanged => Some(format!("{name} changed since you learned it")),
            _ => None,
        }
    }

    fn letter(self) -> Option<char> {
        match self {
            Self::Choice(letter) | Self::Right(letter) | Self::Wrong(letter) => Some(letter),
            _ => None,
        }
    }

    /// The name of the sign in the legend, and its place there. `None`
    /// for a sign that the picture names by itself: a quiz choice shows
    /// its letter, and a sign of the agent, a pin and "Changed since you
    /// understood it" say their words on the name tag of the block. The
    /// Changes tab lists its files under the same three names.
    fn legend_words(self) -> Option<(u8, &'static str)> {
        match self {
            Self::Asked => Some((0, "the question is about this")),
            Self::Right(_) => Some((1, "right answer")),
            Self::Wrong(_) => Some((2, "wrong answer")),
            Self::Stop => Some((3, "on this page of the story")),
            Self::Edited => Some((4, "changed")),
            Self::New => Some((5, "new")),
            Self::Affected => Some((6, "might be affected")),
            // A known file gets no name tag: there can be many.
            Self::Known => self.words().map(|words| (7, words)),
            Self::Choice(_)
            | Self::AgentRead
            | Self::AgentSearched
            | Self::AgentEdited
            | Self::EditedNow
            | Self::Pinned
            | Self::KnownChanged => None,
        }
    }
}

/// What a legend entry shows beside its words: a small copy of the mark.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum LegendSample {
    /// A beam from a file that uses the selected one.
    UsedByLine,
    /// A beam to a file the selected one uses, or a step of the way.
    UsesLine,
    /// The roof of the selected block.
    SelectedRoof,
    /// The roof of a block with this sign, with the shape the sign draws.
    SignRoof(FlagSign),
}

/// One row of the legend.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LegendEntry {
    pub sample: LegendSample,
    pub words: &'static str,
}

/// The legend of the picture drawn with these marks: one entry for each
/// color or mark that is on it now and has no words of its own there.
/// Empty when nothing is marked: then there is nothing to explain. (The
/// colors of the floors are named beside the floors.)
pub fn legend_entries(marks: &StackMarks) -> Vec<LegendEntry> {
    let mut entries: Vec<LegendEntry> = Vec::new();
    let mut add = |sample: LegendSample, words: &'static str| {
        if entries.iter().all(|entry| entry.words != words) {
            entries.push(LegendEntry { sample, words });
        }
    };
    if marks.selected.is_some() {
        add(LegendSample::SelectedRoof, "the one you picked");
        if !marks.used_by.is_empty() {
            add(LegendSample::UsedByLine, USED_BY_WORDS);
        }
        if !marks.uses.is_empty() {
            add(LegendSample::UsesLine, USES_WORDS);
        }
    }
    if !marks.way.is_empty() {
        add(
            LegendSample::UsesLine,
            "the path from where the program starts to here",
        );
    }
    // The signs in one fixed order, whatever block comes first.
    let mut signs: Vec<(u8, &'static str, FlagSign)> = marks
        .flags
        .iter()
        // A block shows one mark: the selected one shows no sign.
        .filter(|flag| marks.selected.as_deref() != Some(flag.block.as_str()))
        .filter_map(|flag| {
            let (place, words) = flag.sign.legend_words()?;
            Some((place, words, flag.sign))
        })
        .collect();
    signs.sort_by_key(|(place, _, _)| *place);
    for (_, words, sign) in signs {
        add(LegendSample::SignRoof(sign), words);
    }
    entries
}

/// How a block is drawn.
#[derive(Clone, Copy, PartialEq)]
enum Mark {
    Plain,
    Hovered,
    Selected,
    /// The line of code under the pointer leads to this block.
    Pointed,
    UsedBy,
    Uses,
    Flag(FlagSign),
}

/// What the name tag of the block says before its name, while the pointer
/// is on a line of code that leads to it. With the corners drawn on its
/// roof, this tells the mark apart without its color.
pub const POINTED_WORDS: &str = "this line uses";

impl StackMarks {
    /// How much of the sign of this block is left to see, from 0 to 1.
    fn strength_of(&self, id: &str) -> f32 {
        self.fading
            .iter()
            .find(|(block, _)| block == id)
            .map_or(1.0, |(_, left)| left.clamp(0.0, 1.0))
    }

    fn of(&self, id: &str) -> Mark {
        let has = |ids: &[String]| ids.iter().any(|other| other == id);
        if self.selected.as_deref() == Some(id) {
            Mark::Selected
        } else if self.pointed.as_deref() == Some(id) {
            // What the person points at right now wins over a sign that
            // was already there. It is gone when the pointer leaves.
            Mark::Pointed
        } else if let Some(flag) = self.flags.iter().find(|flag| flag.block == id) {
            Mark::Flag(flag.sign)
        } else if has(&self.used_by) {
            Mark::UsedBy
        } else if has(&self.uses) {
            Mark::Uses
        } else if self.hovered.as_deref() == Some(id) {
            Mark::Hovered
        } else {
            Mark::Plain
        }
    }
}

/// Called with where the mouse is.
pub type PointAction = Rc<dyn Fn(Point<Pixels>, &mut Window, &mut App)>;
/// Called with where the mouse is and whether its left button is down.
pub type MoveAction = Rc<dyn Fn(Point<Pixels>, bool, &mut Window, &mut App)>;
/// Called with how far the wheel scrolled, and `true` when it asks to zoom.
pub type ScrollAction = Rc<dyn Fn(f32, f32, bool, &mut Window, &mut App)>;

/// Called with `true` for "Flat" and `false` for "3D".
pub type PickAction = Rc<dyn Fn(bool, &mut Window, &mut App)>;

/// Called without anything: the "Back" button.
pub type BackAction = Rc<dyn Fn(&mut Window, &mut App)>;

pub struct StackActions {
    pub on_press: PointAction,
    pub on_move: MoveAction,
    pub on_release: PointAction,
    pub on_scroll: ScrollAction,
    /// Leaves the opened folder.
    pub on_back: BackAction,
    /// Sends the camera back to what the tab's panel talks about.
    pub on_look_back: BackAction,
    /// Opens the legend, or closes it to its button.
    pub on_legend: BackAction,
}

pub struct StackCanvasProps<'a> {
    pub scene: Rc<StackScene>,
    pub camera: StackCamera,
    pub theme: &'a ThemeTokens,
    pub marks: StackMarks,
    /// The folder block that was opened, when the Stack shows one.
    pub folder: Option<String>,
    /// The painted picture writes here where it put the building.
    pub frame: Rc<Cell<Option<StackFrame>>>,
    /// The painted picture writes here where in the window it is
    /// (`StackState::painted_at`).
    pub painted_at: Rc<Cell<Option<Bounds<Pixels>>>>,
    pub log: Option<Rc<RefCell<FrameLog>>>,
    pub actions: StackActions,
    /// `false` on the Welcome screen, where the building is a picture and
    /// not a tool: no names of floors and bands, no hints, no "Back".
    pub labels: bool,
    /// What a click on a block does on this tab, said in the hint line.
    pub click_hint: &'static str,
    /// The words of the button that sends the camera back to what the
    /// panel talks about ("Back to this stop"). `None` while the picture
    /// still shows it, and on a tab that sends the camera nowhere.
    pub look_back: Option<&'static str>,
    /// `true` when the legend shows its list (`StackState::legend_open`).
    pub legend_open: bool,
}

pub fn render_stack_canvas(props: StackCanvasProps) -> AnyElement {
    let StackCanvasProps {
        scene,
        camera,
        theme,
        marks,
        folder,
        frame,
        painted_at,
        log,
        actions,
        labels,
        click_hint,
        look_back,
        legend_open,
    } = props;
    let StackActions {
        on_press,
        on_move,
        on_release,
        on_scroll,
        on_back,
        on_look_back,
        on_legend,
    } = actions;
    let colors = StackColors::of(theme);
    let legend = legend_entries(&marks);
    let floor_legend: Vec<(u32, &'static str)> = scene
        .floors
        .iter()
        .enumerate()
        .filter(|(_, floor)| !floor.blocks.is_empty())
        .map(|(number, floor)| (colors.hues[number], floor.title))
        .collect();
    let hints = stack_hints(&scene, click_hint);

    let over_block = labels && marks.hovered.is_some();
    let on_leave_move = Rc::clone(&on_move);

    div()
        .id("stack-canvas")
        .relative()
        .flex_1()
        .min_w_0()
        .h_full()
        .overflow_hidden()
        .bg(rgb(theme.canvas_bg))
        .when(over_block, |el| el.cursor_pointer())
        .on_mouse_down(
            MouseButton::Left,
            move |event: &MouseDownEvent, window, cx| {
                on_press(event.position, window, cx);
            },
        )
        .on_mouse_move(move |event: &MouseMoveEvent, window, cx| {
            let pressed = event.pressed_button == Some(MouseButton::Left);
            on_move(event.position, pressed, window, cx);
        })
        .on_mouse_up(
            MouseButton::Left,
            move |event: &MouseUpEvent, window, cx| {
                on_release(event.position, window, cx);
            },
        )
        .on_hover(move |hovered: &bool, window, cx| {
            if !hovered {
                on_leave_move(point(px(-99_999.0), px(-99_999.0)), false, window, cx);
            }
        })
        .on_scroll_wheel(move |event: &ScrollWheelEvent, window, cx| {
            let delta = event.delta.pixel_delta(px(24.0));
            let zooms = event.modifiers.platform || event.modifiers.control;
            on_scroll(f32::from(delta.x), f32::from(delta.y), zooms, window, cx);
        })
        .child(
            canvas(
                |_, _, _| (),
                move |bounds, _, window, cx| {
                    painted_at.set(Some(bounds));
                    let began = Instant::now(); // real clock: how long a paint took
                    let (shapes, faces) = paint_stack(
                        &scene, camera, bounds, &colors, &marks, &frame, labels, window, cx,
                    );
                    if let Some(log) = &log {
                        if log.borrow_mut().record(began, shapes, faces) {
                            cx.quit();
                        }
                    }
                },
            )
            .absolute()
            .inset_0(),
        )
        .when(labels, |el| {
            el.child(
                div()
                    .absolute()
                    .left(px(20.0))
                    .bottom(px(16.0))
                    .flex()
                    .gap(px(18.0))
                    .font_family(FONT_UI_FAMILY)
                    .text_size(px(12.0))
                    .text_color(rgb(theme.text_muted))
                    .children(hints),
            )
        })
        .when(labels, |el| {
            el.child(render_legend(
                &legend,
                &floor_legend,
                legend_open,
                colors,
                theme,
                on_legend,
            ))
        })
        .when_some(look_back.filter(|_| labels), |el, words| {
            el.child(
                div()
                    .id("stack-look-back")
                    .absolute()
                    .bottom(px(12.0))
                    .right(px(16.0))
                    .px(px(14.0))
                    .h(px(32.0))
                    .flex()
                    .items_center()
                    .rounded_full()
                    .bg(rgb(theme.primary_cta_bg))
                    .font_family(FONT_UI_FAMILY)
                    .text_size(px(12.5))
                    .font_weight(FontWeight::BOLD)
                    .text_color(rgb(theme.primary_cta_text))
                    .cursor_pointer()
                    // A press here is not a press on the building.
                    .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                        cx.stop_propagation();
                        on_look_back(window, cx);
                    })
                    .child(words),
            )
        })
        .when_some(folder.filter(|_| labels), |el, folder| {
            let name = folder.trim_end_matches('/');
            let name = if name.is_empty() { "top folder" } else { name };
            el.child(
                div()
                    .id("stack-back")
                    .absolute()
                    .top(px(14.0))
                    .left(px(16.0))
                    .px(px(12.0))
                    .h(px(30.0))
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .rounded_full()
                    .bg(rgba(theme.control_bg))
                    .border_1()
                    .border_color(rgba(theme.border_subtle))
                    .font_family(FONT_UI_FAMILY)
                    .text_size(px(12.0))
                    .cursor_pointer()
                    .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                        cx.stop_propagation();
                        on_back(window, cx);
                    })
                    .child(
                        div()
                            .font_weight(FontWeight::NORMAL)
                            .text_color(rgb(theme.text_primary))
                            .child("Back"),
                    )
                    .child(
                        div()
                            .font_family(FONT_MONO_FAMILY)
                            .text_color(rgb(theme.text_muted))
                            .child(format!("{name}/")),
                    ),
            )
        })
        .into_any_element()
}

/// The legend of the Stack, at the bottom left above the hints: a button
/// "Colors and marks", and above it, when open, one row for each entry.
/// It lies over the picture and takes no room from it, and a click on
/// the button closes the list. The rows and the button look like the
/// legend of the Flat map (`legend_capsule`, `legend_entry`).
fn render_legend(
    entries: &[LegendEntry],
    floor_entries: &[(u32, &'static str)],
    open: bool,
    colors: StackColors,
    theme: &ThemeTokens,
    on_toggle: BackAction,
) -> AnyElement {
    let has_rows = !entries.is_empty() || !floor_entries.is_empty();
    let rows = (open && has_rows).then(|| {
        let mut container = div()
            .px(px(14.0))
            .py(px(10.0))
            .rounded(px(14.0))
            .bg(rgb(theme.surface_primary))
            .border_1()
            .border_color(rgba(theme.border_subtle))
            .flex()
            .flex_col()
            .gap(px(8.0));
        if !entries.is_empty() {
            container = container.children(entries.iter().map(|entry| {
                legend_entry(theme, legend_sample(entry.sample, colors), entry.words)
            }));
        } else {
            container = container.children(floor_entries.iter().map(|&(hue, title)| {
                let swatch = div()
                    .w(px(10.0))
                    .h(px(10.0))
                    .rounded(px(2.5))
                    .bg(rgb(hue))
                    .flex_shrink_0()
                    .into_any_element();
                legend_entry(theme, swatch, title)
            }));
        }
        container
    });
    div()
        .absolute()
        .left(px(20.0))
        .bottom(px(42.0))
        .flex()
        .flex_col()
        .items_start()
        .gap(px(6.0))
        // A press here is not a press on the building.
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .children(rows)
        .child(
            legend_capsule(theme)
                .id("stack-legend")
                .gap(px(10.0))
                .font_family(FONT_UI_FAMILY)
                .text_size(px(12.5))
                .cursor_pointer()
                .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                    cx.stop_propagation();
                    on_toggle(window, cx);
                })
                .child(
                    div()
                        .font_weight(FontWeight::NORMAL)
                        .text_color(rgb(theme.text_secondary))
                        .child("what the colors mean"),
                )
                .child(div().text_color(rgb(theme.text_muted)).child(if open {
                    "Hide"
                } else {
                    "Show"
                })),
        )
        .into_any_element()
}

/// The small copy of a mark at the front of a legend row.
fn legend_sample(sample: LegendSample, colors: StackColors) -> AnyElement {
    match sample {
        LegendSample::UsedByLine => legend_bar(colors.used_by).into_any_element(),
        LegendSample::UsesLine => legend_bar(colors.uses).into_any_element(),
        LegendSample::SelectedRoof | LegendSample::SignRoof(_) => canvas(
            |_, _, _| (),
            move |bounds, _, window, _| paint_legend_roof(window, bounds, sample, &colors),
        )
        .w(px(16.0))
        .h(px(16.0))
        .flex_shrink_0()
        .into_any_element(),
    }
}

/// Paints a roof seen from straight above, marked as the building marks
/// it: the same colors, the same edge, and the same shape on it.
fn paint_legend_roof(
    window: &mut Window,
    bounds: Bounds<Pixels>,
    sample: LegendSample,
    colors: &StackColors,
) {
    let (fill_color, edge, sign) = match sample {
        LegendSample::SelectedRoof => (colors.selected_top, colors.uses, None),
        LegendSample::SignRoof(sign) => {
            let (tint, share, _) = sign_look(sign, colors);
            (mix(colors.tops[0], tint, share), tint, Some(sign))
        }
        LegendSample::UsedByLine | LegendSample::UsesLine => return,
    };
    let (low, high) = (bounds.origin, bounds.bottom_right());
    let roof = [low, point(high.x, low.y), high, point(low.x, high.y)];
    fill_quad(window, roof, rgb(fill_color));
    let mut outline = Outline::new(1.4);
    outline.ring(&roof);
    outline.paint(window, rgb(edge));
    if let Some(sign) = sign {
        paint_roof_sign(window, sign, &roof, colors, 1.0);
    }
}

/// The 3D / Flat switch at the top right of the map.
pub fn render_view_switch(flat: bool, theme: &ThemeTokens, on_pick: PickAction) -> AnyElement {
    let option = |label: &'static str, is_flat: bool| {
        let on_pick = on_pick.clone();
        let active = flat == is_flat;
        div()
            .id(label)
            .px(px(12.0))
            .h(px(24.0))
            .flex()
            .items_center()
            .rounded_full()
            .font_family(FONT_UI_FAMILY)
            .text_size(px(12.0))
            .font_weight(FontWeight::NORMAL)
            .text_color(rgb(if active {
                theme.text_primary
            } else {
                theme.text_muted
            }))
            .when(active, |el| el.bg(rgba(theme.control_active_bg)))
            .cursor_pointer()
            .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                cx.stop_propagation();
                on_pick(is_flat, window, cx);
            })
            .child(label)
    };
    div()
        .absolute()
        .top(px(14.0))
        .right(px(16.0))
        .p(px(3.0))
        .flex()
        .gap(px(2.0))
        .rounded_full()
        .bg(rgba(theme.control_bg))
        .border_1()
        .border_color(rgba(theme.border_subtle))
        .child(option("3D", false))
        .child(option("Flat", true))
        .into_any_element()
}

/// Paints the whole building. Returns how many shapes it painted, and how
/// many of them are faces of blocks.
#[allow(clippy::too_many_arguments)]
fn paint_stack(
    scene: &StackScene,
    camera: StackCamera,
    bounds: Bounds<Pixels>,
    colors: &StackColors,
    marks: &StackMarks,
    frame: &Cell<Option<StackFrame>>,
    labels: bool,
    window: &mut Window,
    cx: &mut App,
) -> (usize, usize) {
    // Room at the left for the floor names, at the bottom for the band names.
    // Keep framing balanced and slightly closer so the overview building fills
    // its panel cleanly without sitting tiny in empty space.
    const LEFT: f32 = 128.0;
    const MARGIN: f32 = 34.0;
    const OVERVIEW_FIT_BOOST: f32 = 1.14;
    let left_room = if labels { LEFT } else { MARGIN };
    let width = f32::from(bounds.size.width) - left_room - MARGIN;
    let height = f32::from(bounds.size.height) - 2.0 * MARGIN;
    if width < 40.0 || height < 40.0 {
        frame.set(None);
        return (0, 0);
    }
    let projection = StackProjection::new(camera.turn, camera.tilt);
    let (raw_fit_scale, (raw_offset_x, raw_offset_y)) = projection.fit(scene, width, height);
    let boost = if labels { OVERVIEW_FIT_BOOST } else { 1.0 };
    let fit_scale = raw_fit_scale * boost;
    let offset_x = width / 2.0 + (raw_offset_x - width / 2.0) * boost;
    let offset_y = height / 2.0 + (raw_offset_y - height / 2.0) * boost;
    let scale = fit_scale * camera.zoom;
    let left = f32::from(bounds.origin.x)
        + left_room
        + width / 2.0
        + (offset_x - width / 2.0) * camera.zoom
        + camera.pan_x;
    let top = f32::from(bounds.origin.y)
        + MARGIN
        + height / 2.0
        + (offset_y - height / 2.0) * camera.zoom
        + camera.pan_y;
    frame.set(Some(StackFrame {
        left,
        top,
        scale,
        projection,
        fit_scale,
        shift: (offset_x - width / 2.0, offset_y - height / 2.0),
        room: (width, height),
    }));
    let (middle_x, middle_z) = (scene.width / 2.0, scene.depth / 2.0);
    let at = |x: f32, y: f32, z: f32| -> Point<Pixels> {
        let (flat_x, flat_y) = projection.project(x - middle_x, y, z - middle_z);
        point(px(left + flat_x * scale), px(top + flat_y * scale))
    };

    // A sign of the agent does not dim the rest of the building: it
    // says what happens beside the work of the person, it is not what
    // they look at.
    let focused =
        marks.selected.is_some() || marks.flags.iter().any(|flag| flag.sign.words().is_none());
    let asked = marks
        .flags
        .iter()
        .find(|flag| flag.sign == FlagSign::Asked)
        .map(|flag| flag.block.as_str());
    let lit_floor = marks
        .selected
        .as_deref()
        .or(asked)
        .and_then(|id| scene.find(id))
        .map(|(floor, _)| floor);
    let mut shapes = 0;
    let mut faces = 0;
    let depth = scene.depth;
    let side_z = if projection.sees_low_z() { 0.0 } else { depth };
    // The bottom floor first: an upper floor covers what is under it.
    for (number, floor) in scene.floors.iter().enumerate().rev() {
        if floor.blocks.is_empty() {
            continue;
        }
        let y = floor.base_y;
        let (x0, x1) = (floor.x0, floor.x1);

        // The plate: the side faces that look at the viewer, then its top.
        let side_x = if projection.sees_low_x() { x0 } else { x1 };
        fill_quad(
            window,
            [
                at(side_x, y, 0.0),
                at(side_x, y, depth),
                at(side_x, y - SLAB, depth),
                at(side_x, y - SLAB, 0.0),
            ],
            rgba(colors.plate_side_x),
        );
        fill_quad(
            window,
            [
                at(x0, y, side_z),
                at(x1, y, side_z),
                at(x1, y - SLAB, side_z),
                at(x0, y - SLAB, side_z),
            ],
            rgba(colors.plate_side_z),
        );
        let plate = [
            at(x0, y, 0.0),
            at(x1, y, 0.0),
            at(x1, y, depth),
            at(x0, y, depth),
        ];
        fill_quad(window, plate, rgba(colors.plate));
        shapes += 3;
        // Every other band is a little darker, and a line marks each band edge.
        let mut lines = Outline::new(1.0);
        for (band_number, band) in scene.bands.iter().enumerate() {
            if band.x0 < x0 || band.x1 > x1 {
                continue;
            }
            if band_number % 2 == 1 {
                fill_quad(
                    window,
                    [
                        at(band.x0, y, 0.0),
                        at(band.x1, y, 0.0),
                        at(band.x1, y, depth),
                        at(band.x0, y, depth),
                    ],
                    rgba(colors.band),
                );
                shapes += 1;
            }
            if band.x0 > x0 {
                lines.line(at(band.x0, y, 0.0), at(band.x0, y, depth));
            }
        }
        shapes += lines.paint(window, rgba(colors.band_line));
        let mut edge = Outline::new(1.0);
        edge.ring(&plate);
        shapes += edge.paint(window, rgba(colors.plate_edge));
        // A faint outline of the whole floor, so that the same band is
        // seen in the same place on every floor.
        let mut whole = Outline::new(1.0);
        whole.ring(&[
            at(0.0, y, 0.0),
            at(scene.width, y, 0.0),
            at(scene.width, y, depth),
            at(0.0, y, depth),
        ]);
        shapes += whole.paint(window, rgba(colors.band));

        let side_x_color = gradient(colors.side_x);
        let side_z_color = gradient(colors.side_z);
        let quiet_side_x_color = gradient(colors.quiet_side_x);
        let quiet_side_z_color = gradient(colors.quiet_side_z);
        for block_number in floor.paint_order(&projection) {
            let block = &floor.blocks[block_number];
            let mark = marks.of(&block.id);
            let beat = marks
                .block_beats
                .iter()
                .find(|(slot, _)| *slot == (number, block_number))
                .map(|(_, beat)| *beat)
                .unwrap_or_default();
            // Subtle tactile lift on hover and press sink on mouse down;
            // Motion: Less keeps color-only feedback with zero vertical motion.
            let lift_px = if marks.reduce_motion {
                0.0
            } else {
                2.0 * beat.lit - 3.0 * beat.sink
            };
            let bat = |wx: f32, wy: f32, wz: f32| {
                let p = at(wx, wy, wz);
                point(p.x, p.y - px(lift_px))
            };
            // With a file selected, the blocks it has nothing to do with
            // step back, so that the selection is seen through them.
            let quiet = focused && mark == Mark::Plain;
            let (bx0, bx1) = (block.x, block.x + block.width);
            let (bz0, bz1) = (block.z, block.z + block.depth);
            let (y0, y1) = (y, y + block.height);
            let bx = if projection.sees_low_x() { bx0 } else { bx1 };
            let bz = if projection.sees_low_z() { bz0 } else { bz1 };
            fill_quad(
                window,
                [
                    bat(bx, y0, bz0),
                    bat(bx, y0, bz1),
                    bat(bx, y1, bz1),
                    bat(bx, y1, bz0),
                ],
                if quiet {
                    quiet_side_x_color
                } else {
                    side_x_color
                },
            );
            fill_quad(
                window,
                [
                    bat(bx0, y0, bz),
                    bat(bx1, y0, bz),
                    bat(bx1, y1, bz),
                    bat(bx0, y1, bz),
                ],
                if quiet {
                    quiet_side_z_color
                } else {
                    side_z_color
                },
            );
            let roof = [
                bat(bx0, y1, bz0),
                bat(bx1, y1, bz0),
                bat(bx1, y1, bz1),
                bat(bx0, y1, bz1),
            ];
            let hover_lit = if mark == Mark::Hovered {
                beat.lit.max(if marks.block_beats.is_empty() {
                    1.0
                } else {
                    0.0
                })
            } else {
                beat.lit
            };
            let (top_color, edge_color, edge_width) = match mark {
                Mark::Plain if hover_lit > 0.01 => (
                    mix(
                        if quiet {
                            mix(colors.tops[number], colors.ground, 0.62)
                        } else {
                            colors.tops[number]
                        },
                        colors.text,
                        0.18 * hover_lit,
                    ),
                    rgb(mix(colors.tops[number], colors.text, 0.55 * hover_lit)),
                    1.0 + 0.4 * hover_lit,
                ),
                Mark::Plain if quiet => (
                    mix(colors.tops[number], colors.ground, 0.62),
                    rgba(colors.quiet_edge),
                    1.0,
                ),
                Mark::Plain => (colors.tops[number], rgba(colors.edge), 1.0),
                Mark::Hovered => (
                    mix(colors.tops[number], colors.text, 0.18 * hover_lit),
                    rgb(mix(colors.tops[number], colors.text, 0.6 + 0.4 * hover_lit)),
                    1.0 + 0.4 * hover_lit,
                ),
                Mark::Selected => (colors.selected_top, rgb(colors.uses), 1.8),
                Mark::Pointed => (
                    mix(colors.tops[number], colors.uses, 0.45),
                    rgb(colors.uses),
                    2.6,
                ),
                Mark::UsedBy => (colors.tops[number], rgb(colors.used_by), 1.8),
                Mark::Uses => (colors.tops[number], rgb(colors.uses), 1.8),
                Mark::Flag(sign) => {
                    let (tint, share, width) = sign_look(sign, colors);
                    let left = marks.strength_of(&block.id);
                    (
                        mix(colors.tops[number], tint, share * left),
                        rgba((tint << 8) | (255.0 * left) as u32),
                        width,
                    )
                }
            };
            fill_quad(window, roof, rgb(top_color));
            let mut outline = Outline::new(edge_width);
            outline.ring(&roof);
            shapes += 3 + outline.paint(window, edge_color);
            if let Mark::Flag(sign) = mark {
                let left = marks.strength_of(&block.id);
                shapes += paint_roof_sign(window, sign, &roof, colors, left);
            }
            if mark == Mark::Pointed {
                shapes += paint_pointed_sign(window, &roof, colors);
            }
            faces += 3;
        }
    }

    // What is drawn over the building: beams, then names.
    let roof_of = |id: &str| -> Option<(f32, f32, f32)> {
        let (floor, block) = scene.find(id)?;
        let block: &StackBlock = &scene.floors[floor].blocks[block];
        Some((
            block.x + block.width / 2.0,
            scene.floors[floor].base_y + block.height,
            block.z + block.depth / 2.0,
        ))
    };
    // Many beams: thinner, and each crosses at its own height, so that
    // they do not lie on each other.
    let many = marks.used_by.len() + marks.uses.len() + marks.way.len() > 8;
    let mut drawn = 0usize;
    // `lit` is the beam of the line of code under the pointer: it is
    // drawn wide, also among many thin ones.
    let mut beam = |from: (f32, f32, f32), to: (f32, f32, f32), color: u32, lit: bool| {
        // Up from one roof, across above both, down onto the other.
        let lift = from.1.max(to.1) + 22.0 + (drawn % 6) as f32 * 5.0;
        drawn += 1;
        let way = [
            at(from.0, from.1, from.2),
            at(from.0, lift, from.2),
            at(to.0, lift, from.2),
            at(to.0, lift, to.2),
            at(to.0, to.1, to.2),
        ];
        let strokes: &[(f32, u32)] = if lit {
            &[(9.0, 0x44), (3.0, 0xFF)]
        } else if many {
            &[(1.5, 0xD0)]
        } else {
            &[(6.0, 0x30), (2.0, 0xFF)]
        };
        for &(width, alpha) in strokes {
            let mut line = Outline::new(width);
            for pair in way.windows(2) {
                line.line(pair[0], pair[1]);
            }
            shapes += line.paint(window, rgba((color << 8) | alpha));
        }
    };
    if let Some(selected) = marks.selected.as_deref().and_then(roof_of) {
        let pointed = marks.pointed.as_deref();
        for other in marks.used_by.iter().filter_map(|id| roof_of(id)) {
            beam(other, selected, colors.used_by, false);
        }
        let others = marks.uses.iter().filter(|id| Some(id.as_str()) != pointed);
        for other in others.filter_map(|id| roof_of(id)) {
            beam(selected, other, colors.uses, false);
        }
        // Last, so that it lies over the other beams.
        if let Some(other) = pointed.and_then(roof_of) {
            beam(selected, other, colors.uses, true);
        }
    }
    for (from, to) in &marks.way {
        if let (Some(from), Some(to)) = (roof_of(from), roof_of(to)) {
            beam(from, to, colors.uses, false);
        }
    }

    // Thin upright lines down the front mark the band edges on all floors.
    let used: Vec<f32> = scene
        .floors
        .iter()
        .filter(|floor| !floor.blocks.is_empty())
        .map(|floor| floor.base_y)
        .collect();
    if let (Some(&highest), Some(&lowest)) = (used.first(), used.last()) {
        let mut uprights = Outline::new(1.0);
        let edges = scene.bands.iter().map(|band| band.x0).chain([scene.width]);
        for x in edges {
            uprights.line(at(x, highest, side_z), at(x, lowest - SLAB, side_z));
        }
        shapes += uprights.paint(window, rgba(colors.band));
    }

    if labels {
        paint_floor_names(
            scene,
            &at,
            colors,
            lit_floor,
            f32::from(bounds.origin.x),
            f32::from(bounds.origin.y) + 14.0,
            f32::from(bounds.origin.y + bounds.size.height) - 54.0,
            window,
            cx,
        );
        paint_band_names(scene, &at, side_z, colors, window, cx);
    }
    // A building drawn as a picture names nothing, also not a marked
    // block (the small pictures of the first screen of a project).
    if !labels {
        return (shapes, faces);
    }

    // Name tags, the most wanted first: the selected file, the file under
    // the mouse, then the connected files. A tag that would cover another
    // one moves up, and is left out when there is still no room.
    let mut wanted: Vec<(&str, u32, Option<char>)> = Vec::new();
    if let Some(id) = marks.selected.as_deref() {
        wanted.push((id, colors.uses, None));
    }
    // The file the line under the pointer leads to is named for sure.
    if let Some(id) = marks.pointed.as_deref() {
        wanted.push((id, colors.uses, None));
    }
    // A file that might be affected gets no name: there can be many.
    // The same for a file the person knows.
    let flagged = marks
        .flags
        .iter()
        .filter(|flag| !matches!(flag.sign, FlagSign::Affected | FlagSign::Known))
        .map(|flag| {
            let (tint, _, _) = sign_look(flag.sign, colors);
            (flag.block.as_str(), tint, flag.sign.letter())
        });
    wanted.extend(flagged.take(MOST_TAGS));
    if let Some(id) = marks.hovered.as_deref() {
        wanted.push((id, colors.text_quiet, None));
    }
    let connected = marks
        .used_by
        .iter()
        .map(|id| (id.as_str(), colors.used_by, None))
        .chain(marks.uses.iter().map(|id| (id.as_str(), colors.uses, None)));
    wanted.extend(connected.take(MOST_TAGS));
    let mut tags: Vec<Tag> = Vec::new();
    for (number, &(id, edge, letter)) in wanted.iter().enumerate() {
        if wanted[..number].iter().any(|(other, _, _)| *other == id) {
            continue;
        }
        let (Some((floor, block)), Some(roof)) = (scene.find(id), roof_of(id)) else {
            continue;
        };
        let block = &scene.floors[floor].blocks[block];
        // A quiz choice is named with its letter in front.
        // A sign of the agent says in words what the agent did.
        let sign = marks
            .flags
            .iter()
            .find(|flag| flag.block == id)
            .map(|flag| flag.sign);
        let words = sign.and_then(FlagSign::words);
        let name = match (letter, words) {
            _ if marks.pointed.as_deref() == Some(id) => {
                format!("{POINTED_WORDS} {}", block.plain_label)
            }
            (Some(letter), _) => format!("{letter}   {}", block.plain_label),
            (None, Some(_)) if sign.is_some_and(FlagSign::keeps_name) => sign
                .and_then(|sign| sign.words_with_name(&block.plain_label))
                .unwrap_or_else(|| block.plain_label.clone()),
            (None, Some(words)) => words.to_string(),
            (None, None) => block.plain_label.clone(),
        };
        let mut tag = Tag::new(
            &name,
            &block.file_label,
            at(roof.0, roof.1, roof.2),
            edge,
            colors,
            window,
        );
        for _ in 0..4 {
            if !tags.iter().any(|other| other.covers(&tag)) {
                break;
            }
            tag.top -= Tag::HEIGHT + 4.0;
        }
        if !tags.iter().any(|other| other.covers(&tag)) {
            tags.push(tag);
        }
    }
    // All lines first, so that no line crosses a name. The most wanted
    // tag last, so that it lies over the others.
    for tag in tags.iter().rev() {
        tag.paint_stem(window);
    }
    for tag in tags.into_iter().rev() {
        tag.paint(colors, window, cx);
    }
    (shapes, faces)
}

/// A place on a roof: `u` runs along its first edge, `v` away from it,
/// both from 0 to 1.
fn on_roof(roof: &[Point<Pixels>; 4], u: f32, v: f32) -> Point<Pixels> {
    let between = |from: Point<Pixels>, to: Point<Pixels>, t: f32| {
        point(from.x + (to.x - from.x) * t, from.y + (to.y - from.y) * t)
    };
    between(
        between(roof[0], roof[1], u),
        between(roof[3], roof[2], u),
        v,
    )
}

/// The lines of the mark on the roof of the block that the line of code
/// under the pointer leads to: the four corners of a frame, like the
/// frame a camera puts around what it looks at. Each line is given by
/// its two ends as places on the roof (see `on_roof`). No other sign
/// uses open corners, so the mark is told apart without its color.
fn pointed_sign_lines() -> Vec<[(f32, f32); 2]> {
    const NEAR: f32 = 0.16;
    const FAR: f32 = 0.84;
    const ARM: f32 = 0.22;
    let mut lines = Vec::new();
    for (u, v) in [(NEAR, NEAR), (FAR, NEAR), (FAR, FAR), (NEAR, FAR)] {
        // Each arm runs from the corner toward the middle of the roof.
        let toward = |from: f32| if from < 0.5 { from + ARM } else { from - ARM };
        lines.push([(u, v), (toward(u), v)]);
        lines.push([(u, v), (u, toward(v))]);
    }
    lines
}

/// Paints `pointed_sign_lines` on a roof. Returns how many shapes that was.
fn paint_pointed_sign(
    window: &mut Window,
    roof: &[Point<Pixels>; 4],
    colors: &StackColors,
) -> usize {
    let mut lines = Outline::new(1.8);
    for [from, to] in pointed_sign_lines() {
        lines.line(on_roof(roof, from.0, from.1), on_roof(roof, to.0, to.1));
    }
    lines.paint(window, rgb(colors.uses))
}

/// A check mark on a roof, from corner to corner of the roof as 0 to 1.
const CHECK_LINES: [[(f32, f32); 2]; 2] =
    [[(0.24, 0.52), (0.42, 0.74)], [(0.42, 0.74), (0.78, 0.26)]];
/// A cross on a roof.
const CROSS_LINES: [[(f32, f32); 2]; 2] =
    [[(0.26, 0.26), (0.74, 0.74)], [(0.74, 0.26), (0.26, 0.74)]];

/// The lines a quiz answer draws on its roof, so that a right and a wrong
/// answer differ by shape and not only by color: a check mark on the
/// right answer, a cross on the wrong one. Empty for any other sign.
fn answer_sign_lines(sign: FlagSign) -> &'static [[(f32, f32); 2]] {
    match sign {
        FlagSign::Right(_) => &CHECK_LINES,
        FlagSign::Wrong(_) => &CROSS_LINES,
        _ => &[],
    }
}

/// What a sign draws on the roof besides its color, so that signs are
/// told apart without color: slanted lines on an edited file, a plus on a
/// new one, a ring on one that might be affected, a check mark on a right
/// quiz answer and a cross on a wrong one. Returns how many shapes that was.
fn paint_roof_sign(
    window: &mut Window,
    sign: FlagSign,
    roof: &[Point<Pixels>; 4],
    colors: &StackColors,
    left: f32,
) -> usize {
    let on = |u: f32, v: f32| on_roof(roof, u, v);
    let mut lines = Outline::new(1.4);
    match sign {
        FlagSign::Right(_) | FlagSign::Wrong(_) => {
            for [from, to] in answer_sign_lines(sign) {
                lines.line(on(from.0, from.1), on(to.0, to.1));
            }
        }
        FlagSign::Edited => {
            lines.line(on(0.5, 0.0), on(0.0, 0.5));
            lines.line(on(1.0, 0.0), on(0.0, 1.0));
            lines.line(on(1.0, 0.5), on(0.5, 1.0));
        }
        FlagSign::New => {
            lines.line(on(0.5, 0.22), on(0.5, 0.78));
            lines.line(on(0.22, 0.5), on(0.78, 0.5));
        }
        FlagSign::Affected => {
            lines.ring(&[on(0.3, 0.3), on(0.7, 0.3), on(0.7, 0.7), on(0.3, 0.7)]);
        }
        // Two lines, like lines of text being read.
        FlagSign::AgentRead => {
            lines.line(on(0.25, 0.38), on(0.75, 0.38));
            lines.line(on(0.25, 0.62), on(0.75, 0.62));
        }
        // A small ring with a handle: a magnifying glass.
        FlagSign::AgentSearched => {
            lines.ring(&[
                on(0.22, 0.22),
                on(0.58, 0.22),
                on(0.58, 0.58),
                on(0.22, 0.58),
            ]);
            lines.line(on(0.58, 0.58), on(0.82, 0.82));
        }
        // A ring with a dot in it: work is going on here.
        FlagSign::AgentEdited | FlagSign::EditedNow => {
            lines.ring(&[on(0.2, 0.2), on(0.8, 0.2), on(0.8, 0.8), on(0.2, 0.8)]);
            lines.ring(&[
                on(0.44, 0.44),
                on(0.56, 0.44),
                on(0.56, 0.56),
                on(0.44, 0.56),
            ]);
        }
        // A diamond, like the head of a map pin seen from above.
        FlagSign::Pinned => {
            lines.ring(&[on(0.5, 0.18), on(0.82, 0.5), on(0.5, 0.82), on(0.18, 0.5)]);
        }
        // A check mark.
        FlagSign::Known => {
            for [from, to] in CHECK_LINES {
                lines.line(on(from.0, from.1), on(to.0, to.1));
            }
        }
        // The check mark with a line through it: it no longer holds.
        FlagSign::KnownChanged => {
            for [from, to] in CHECK_LINES {
                lines.line(on(from.0, from.1), on(to.0, to.1));
            }
            lines.line(on(0.2, 0.2), on(0.8, 0.8));
        }
        _ => return 0,
    }
    let (tint, _, _) = sign_look(sign, colors);
    lines.paint(window, rgba((tint << 8) | (230.0 * left) as u32))
}

/// How a sign looks on a block: its color, how much of that color the
/// roof takes, and how wide the roof's edge is.
fn sign_look(sign: FlagSign, colors: &StackColors) -> (u32, f32, f32) {
    match sign {
        FlagSign::Asked | FlagSign::Stop => (colors.uses, 0.55, 1.8),
        FlagSign::Choice(_) => (colors.text, 0.2, 1.8),
        FlagSign::Right(_) => (colors.right, 0.5, 2.2),
        FlagSign::Wrong(_) => (colors.wrong, 0.5, 2.2),
        FlagSign::Edited => (colors.used_by, 0.45, 1.8),
        FlagSign::New => (colors.right, 0.45, 1.8),
        FlagSign::Affected => (colors.text_quiet, 0.12, 1.6),
        FlagSign::AgentRead => (colors.uses, 0.4, 2.2),
        FlagSign::AgentSearched => (colors.text, 0.25, 2.2),
        FlagSign::AgentEdited | FlagSign::EditedNow => (colors.used_by, 0.55, 2.4),
        FlagSign::Pinned => (colors.text, 0.12, 1.8),
        FlagSign::Known => (colors.right, 0.1, 1.6),
        FlagSign::KnownChanged => (colors.used_by, 0.3, 1.8),
    }
}

/// Separates projected floor label Y-centers so adjacent floor names never
/// overlap vertically when the building is rotated or tilted.
fn deoverlap_floor_middles(ys: &mut [f32], min_gap: f32, top_limit: f32, bottom_limit: f32) {
    if ys.is_empty() {
        return;
    }
    let mut order: Vec<usize> = (0..ys.len()).collect();
    order.sort_by(|&a, &b| ys[a].total_cmp(&ys[b]).then(a.cmp(&b)));
    let mut placed: Vec<f32> = order.iter().map(|&i| ys[i]).collect();
    for k in 1..placed.len() {
        if placed[k] < placed[k - 1] + min_gap {
            placed[k] = placed[k - 1] + min_gap;
        }
    }
    if let Some(&last) = placed.last() {
        if last > bottom_limit {
            let push_up = last - bottom_limit;
            for y in &mut placed {
                *y -= push_up;
            }
        }
    }
    if let Some(&first) = placed.first() {
        if first < top_limit {
            let push_down = top_limit - first;
            for y in &mut placed {
                *y += push_down;
            }
            for k in 1..placed.len() {
                if placed[k] < placed[k - 1] + min_gap {
                    placed[k] = placed[k - 1] + min_gap;
                }
            }
        }
    }
    for (&idx, y) in order.iter().zip(placed) {
        ys[idx] = y;
    }
}

/// Places projected band labels (`start`, `1 step`, `2 steps`, ...) without
/// horizontal overlaps when the building is turned nearly side-on. Colliding
/// labels step down one staggered row first, and drop if still colliding.
fn place_band_labels(desired: &[(f32, f32, f32)], min_gap: f32) -> Vec<Option<(f32, f32)>> {
    const ROW_HEIGHT: f32 = 16.0;
    let mut out = vec![None; desired.len()];
    let mut placed: Vec<(f32, f32, f32)> = Vec::new();
    let collides = |left: f32, top: f32, width: f32, taken: &[(f32, f32, f32)]| {
        taken.iter().any(|&(ol, ot, ow)| {
            left < ol + ow + min_gap
                && ol < left + width + min_gap
                && (top - ot).abs() < ROW_HEIGHT - 1.0
        })
    };
    // Keep the first band ("start") highest priority, then remaining bands left-to-right.
    let mut order: Vec<usize> = (0..desired.len()).collect();
    order.sort_by(|&a, &b| {
        (a != 0)
            .cmp(&(b != 0))
            .then_with(|| desired[a].0.total_cmp(&desired[b].0))
            .then(a.cmp(&b))
    });
    for idx in order {
        let (left, top, width) = desired[idx];
        let spot = if !collides(left, top, width, &placed) {
            Some((left, top))
        } else if !collides(left, top + ROW_HEIGHT, width, &placed) {
            Some((left, top + ROW_HEIGHT))
        } else {
            None
        };
        if let Some((px_left, px_top)) = spot {
            placed.push((px_left, px_top, width));
            out[idx] = Some((px_left, px_top));
        }
    }
    out
}

/// The name of each floor at its left, with a square of the floor's tint.
#[allow(clippy::too_many_arguments)]
fn paint_floor_names(
    scene: &StackScene,
    at: &impl Fn(f32, f32, f32) -> Point<Pixels>,
    colors: &StackColors,
    lit_floor: Option<usize>,
    canvas_left: f32,
    top_limit: f32,
    bottom_limit: f32,
    window: &mut Window,
    cx: &mut App,
) {
    struct FloorLabel {
        number: usize,
        lit: bool,
        corner: Point<Pixels>,
        name: gpui::ShapedLine,
        right: f32,
    }
    let mut items: Vec<FloorLabel> = Vec::new();
    let mut middles: Vec<f32> = Vec::new();
    for (number, floor) in scene.floors.iter().enumerate() {
        // The floor of the selected file is named in the stronger color.
        let lit = lit_floor == Some(number);
        if floor.blocks.is_empty() {
            continue;
        }
        // The corner of the plate that is farthest left in the picture.
        let corner = [
            (floor.x0, 0.0),
            (floor.x1, 0.0),
            (floor.x1, scene.depth),
            (floor.x0, scene.depth),
        ]
        .into_iter()
        .map(|(x, z)| at(x, floor.base_y, z))
        .min_by(|a, b| f32::from(a.x).total_cmp(&f32::from(b.x)));
        let Some(corner) = corner else {
            continue;
        };
        let name = shape(
            floor.title,
            12.0,
            if lit { colors.text } else { colors.text_quiet },
            FontWeight::NORMAL,
            false,
            window,
        );
        let name_width = f32::from(name.width);
        let right = (f32::from(corner.x) - 30.0).max(canvas_left + name_width + 28.0);
        middles.push(f32::from(corner.y));
        items.push(FloorLabel {
            number,
            lit,
            corner,
            name,
            right,
        });
    }
    deoverlap_floor_middles(&mut middles, 20.0, top_limit, bottom_limit);
    for (item, middle) in items.into_iter().zip(middles) {
        let name_width = f32::from(item.name.width);
        let _ = item.name.paint(
            point(px(item.right - name_width), px(middle - 8.0)),
            px(16.0),
            window,
            cx,
        );
        window.paint_quad(
            fill(
                Bounds {
                    origin: point(px(item.right + 8.0), px(middle - 4.5)),
                    size: size(px(9.0), px(9.0)),
                },
                rgb(colors.hues[item.number]),
            )
            .corner_radii(px(2.0)),
        );
        let mut leader = Outline::new(1.0);
        leader.line(point(px(item.right + 21.0), px(middle)), item.corner);
        if item.lit {
            leader.paint(window, rgb(colors.uses));
        } else {
            leader.paint(window, rgba(colors.band_line));
        }
    }
}

/// The name of each band ("Start", "1 step", ...) under the bottom floor,
/// along the edge that faces the viewer.
fn paint_band_names(
    scene: &StackScene,
    at: &impl Fn(f32, f32, f32) -> Point<Pixels>,
    side_z: f32,
    colors: &StackColors,
    window: &mut Window,
    cx: &mut App,
) {
    let Some(bottom) = scene.floors.iter().rev().find(|f| !f.blocks.is_empty()) else {
        return;
    };
    let y = bottom.base_y - SLAB;
    let shaped: Vec<(f32, gpui::ShapedLine, Point<Pixels>)> = scene
        .bands
        .iter()
        .map(|band| {
            let anchor = at((band.x0 + band.x1) / 2.0, y, side_z);
            let name = shape(
                &band.label,
                11.0,
                colors.text_quiet,
                FontWeight::NORMAL,
                true,
                window,
            );
            (band.x0, name, anchor)
        })
        .collect();
    let desired: Vec<(f32, f32, f32)> = shaped
        .iter()
        .map(|(_, name, anchor)| {
            let w = f32::from(name.width);
            (f32::from(anchor.x) - w / 2.0, f32::from(anchor.y) + 10.0, w)
        })
        .collect();
    let places = place_band_labels(&desired, 6.0);
    for ((band_x0, name, _), spot) in shaped.into_iter().zip(places) {
        let mut tick = Outline::new(1.0);
        tick.line(
            at(band_x0, y, side_z),
            at(band_x0, y, side_z) + point(px(0.0), px(7.0)),
        );
        tick.paint(window, rgba(colors.band_line));
        if let Some((left, top)) = spot {
            let _ = name.paint(point(px(left), px(top)), px(15.0), window, cx);
        }
    }
}

/// A name tag above a block: the plain name, the file name, and a thin
/// line down to the block.
struct Tag {
    name: gpui::ShapedLine,
    detail: gpui::ShapedLine,
    /// The place on the block's roof the tag belongs to.
    anchor: Point<Pixels>,
    left: f32,
    top: f32,
    width: f32,
    edge: u32,
}

impl Tag {
    const HEIGHT: f32 = 24.0;

    fn new(
        plain: &str,
        file: &str,
        anchor: Point<Pixels>,
        edge: u32,
        colors: &StackColors,
        window: &mut Window,
    ) -> Self {
        let name = shape(plain, 12.0, colors.text, FontWeight::NORMAL, false, window);
        let detail = shape(
            file,
            11.0,
            colors.text_quiet,
            FontWeight::NORMAL,
            true,
            window,
        );
        let width = f32::from(name.width) + 8.0 + f32::from(detail.width) + 18.0;
        Self {
            name,
            detail,
            anchor,
            left: f32::from(anchor.x) - width / 2.0,
            top: f32::from(anchor.y) - 20.0 - Self::HEIGHT,
            width,
            edge,
        }
    }

    /// `true` when the two tags would lie over each other.
    fn covers(&self, other: &Tag) -> bool {
        self.left < other.left + other.width + 4.0
            && other.left < self.left + self.width + 4.0
            && self.top < other.top + Self::HEIGHT + 2.0
            && other.top < self.top + Self::HEIGHT + 2.0
    }

    /// The thin line from the block up to the tag, and a dot on the block.
    fn paint_stem(&self, window: &mut Window) {
        let mut stem = Outline::new(1.0);
        stem.line(
            self.anchor,
            point(self.anchor.x, px(self.top + Self::HEIGHT)),
        );
        stem.paint(window, rgb(self.edge));
        window.paint_quad(
            fill(
                Bounds {
                    origin: self.anchor - point(px(2.5), px(2.5)),
                    size: size(px(5.0), px(5.0)),
                },
                rgb(self.edge),
            )
            .corner_radii(px(2.5)),
        );
    }

    fn paint(self, colors: &StackColors, window: &mut Window, cx: &mut App) {
        window.paint_quad(
            fill(
                Bounds {
                    origin: point(px(self.left), px(self.top)),
                    size: size(px(self.width), px(Self::HEIGHT)),
                },
                rgb(colors.tag),
            )
            .corner_radii(px(6.0))
            .border_widths(px(1.0))
            .border_color(Hsla::from(rgb(self.edge))),
        );
        let name_width = f32::from(self.name.width);
        let _ = self.name.paint(
            point(px(self.left + 9.0), px(self.top + 4.0)),
            px(16.0),
            window,
            cx,
        );
        let _ = self.detail.paint(
            point(px(self.left + 9.0 + name_width + 8.0), px(self.top + 5.0)),
            px(15.0),
            window,
            cx,
        );
    }
}

/// One line of text, measured and ready to paint.
fn shape(
    text: &str,
    font_size: f32,
    color: u32,
    weight: FontWeight,
    mono: bool,
    window: &mut Window,
) -> gpui::ShapedLine {
    let text: SharedString = text.to_string().into();
    let run = TextRun {
        len: text.len(),
        font: Font {
            weight,
            ..font(if mono {
                FONT_MONO_FAMILY
            } else {
                FONT_UI_FAMILY
            })
        },
        color: Hsla::from(rgb(color)),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    window
        .text_system()
        .shape_line(text, px(font_size), &[run], None)
}

fn gradient((from, to): (u32, u32)) -> Background {
    linear_gradient(
        180.0,
        linear_color_stop(rgb(from), 0.0),
        linear_color_stop(rgb(to), 1.0),
    )
}

/// Fills a shape with four corners. Two triangles, with no curve math.
fn fill_quad(window: &mut Window, corners: [Point<Pixels>; 4], color: impl Into<Background>) {
    let mut path = Path::new(corners[0]);
    path.line_to(corners[1]);
    path.line_to(corners[2]);
    path.line_to(corners[3]);
    window.paint_path(path, color);
}

/// Thin lines, collected into one shape: each line is a long, narrow box
/// of two triangles.
struct Outline {
    half_width: f32,
    path: Option<Path<Pixels>>,
}

impl Outline {
    fn new(width: f32) -> Self {
        Self {
            half_width: width / 2.0,
            path: None,
        }
    }

    fn line(&mut self, from: Point<Pixels>, to: Point<Pixels>) {
        let (dx, dy) = (f32::from(to.x - from.x), f32::from(to.y - from.y));
        let length = (dx * dx + dy * dy).sqrt();
        if length < 0.01 {
            return;
        }
        let side = point(
            px(-dy / length * self.half_width),
            px(dx / length * self.half_width),
        );
        let inside = (point(0.0, 1.0), point(0.0, 1.0), point(0.0, 1.0));
        let path = self.path.get_or_insert_with(|| Path::new(from - side));
        path.push_triangle((from - side, from + side, to + side), inside);
        path.push_triangle((from - side, to + side, to - side), inside);
    }

    /// The outline of a closed shape.
    fn ring(&mut self, corners: &[Point<Pixels>]) {
        for (number, &corner) in corners.iter().enumerate() {
            self.line(corner, corners[(number + 1) % corners.len()]);
        }
    }

    /// Paints the lines. Returns how many shapes that was: 1 or 0.
    fn paint(self, window: &mut Window, color: impl Into<Background>) -> usize {
        match self.path {
            Some(path) => {
                window.paint_path(path, color);
                1
            }
            None => 0,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state() -> StackState {
        StackState::new(StackSettings {
            stress_faces: None,
            max_blocks: MAX_BLOCKS,
            spin: false,
            frame_log: false,
            quit_after: None,
            open_folder: None,
        })
    }

    fn at(x: f32, y: f32) -> Point<Pixels> {
        point(px(x), px(y))
    }

    /// A state that has painted `scene` once: 2 window pixels for each
    /// unit, the middle of the building at (500, 400).
    fn painted(scene: StackScene) -> StackState {
        let mut stack = state();
        stack.scene = Some((PathBuf::from("/project"), Rc::new(scene)));
        stack.frame.set(Some(StackFrame {
            left: 500.0,
            top: 400.0,
            scale: 2.0,
            projection: StackProjection::new(stack.camera.turn, stack.camera.tilt),
            fit_scale: 2.0,
            shift: (0.0, 0.0),
            room: (1200.0, 900.0),
        }));
        stack
    }

    /// Where the middle of a block's roof is in the window of `painted`.
    fn roof_in_window(stack: &StackState, floor: usize, block: usize) -> Point<Pixels> {
        let scene = &stack.scene.as_ref().unwrap().1;
        let on_floor = &scene.floors[floor];
        let block = &on_floor.blocks[block];
        let projection = StackProjection::new(stack.camera.turn, stack.camera.tilt);
        let (x, y) = projection.project(
            block.x + block.width / 2.0 - scene.width / 2.0,
            on_floor.base_y + block.height,
            block.z + block.depth / 2.0 - scene.depth / 2.0,
        );
        at(500.0 + 2.0 * x, 400.0 + 2.0 * y)
    }

    #[test]
    fn each_sign_of_the_agent_has_its_own_words_and_a_fading_sign_is_weaker() {
        let signs = [
            FlagSign::AgentRead,
            FlagSign::AgentSearched,
            FlagSign::AgentEdited,
        ];
        let words: Vec<&str> = signs.iter().filter_map(|sign| sign.words()).collect();
        assert_eq!(
            words,
            [
                "the agent read this",
                "the agent searched here",
                "the agent changed this"
            ]
        );
        // The signs of the tabs keep the name of the file on their tag.
        assert_eq!(FlagSign::Edited.words(), None);
        // A pin says what it is for, and no more than that.
        assert_eq!(FlagSign::Pinned.words(), Some("pinned for your agent"));
        // The two marks of the understood map are told apart by words.
        assert_eq!(FlagSign::Known.words(), Some("you know this"));
        assert_eq!(
            FlagSign::KnownChanged.words(),
            Some("changed since you learned it")
        );
        assert!(FlagSign::Known.keeps_name() && !FlagSign::Pinned.keeps_name());
        assert_eq!(
            FlagSign::Known.words_with_name("cart store").as_deref(),
            Some("you know cart store")
        );
        assert_eq!(
            FlagSign::KnownChanged
                .words_with_name("cart store")
                .as_deref(),
            Some("cart store changed since you learned it")
        );

        let marks = StackMarks {
            flags: vec![StackFlag {
                block: "a".to_string(),
                sign: FlagSign::AgentRead,
            }],
            fading: vec![("a".to_string(), 0.25)],
            ..StackMarks::default()
        };
        assert!(marks.of("a") == Mark::Flag(FlagSign::AgentRead));
        assert_eq!(marks.strength_of("a"), 0.25);
        assert_eq!(marks.strength_of("b"), 1.0);
    }

    #[test]
    fn a_key_turns_the_building_by_a_quarter_and_back() {
        let mut stack = painted(stress_scene(240));
        let before = stack.camera;
        stack.turn_by(90.0, false);
        assert_eq!(stack.camera.turn, before.turn + 90.0);
        assert_eq!(stack.camera.tilt, before.tilt);
        assert_eq!(stack.camera.zoom, before.zoom);
        stack.turn_by(-90.0, false);
        assert_eq!(stack.camera, before);
    }

    #[test]
    fn the_keyboard_cursor_ends_when_its_block_is_picked() {
        let mut stack = painted(stress_scene(240));
        let id = stack.scene.as_ref().unwrap().1.floors[0].blocks[0]
            .id
            .clone();
        stack.cursor = Some(id.clone());
        assert!(matches!(stack.pick(id.clone()), StackClick::Block(picked) if picked == id));
        assert_eq!(stack.cursor, None);
    }

    #[test]
    fn the_camera_goes_to_the_blocks_a_tab_asks_for() {
        let mut stack = painted(stress_scene(240));
        let id = stack.scene.as_ref().unwrap().1.floors[0].blocks[3]
            .id
            .clone();
        let roof = roof_in_window(&stack, 0, 3);
        let from_middle = (f32::from(roof.x) - 500.0, f32::from(roof.y) - 400.0);

        stack.look_at(Some(vec![id.clone()]));
        stack.settle_look(false);
        let camera = stack.camera;
        assert_eq!(camera.zoom, 1.5, "one block: as near as the camera goes");
        // The block's roof is now in the middle of the picture.
        assert!((from_middle.0 * camera.zoom + camera.pan_x).abs() < 0.01);
        assert!((from_middle.1 * camera.zoom + camera.pan_y).abs() < 0.01);

        // Asked for the same block again: the camera stays where the
        // user moved it.
        stack.pan_by(50.0, 0.0);
        let moved = stack.camera;
        stack.look_at(Some(vec![id]));
        stack.settle_look(false);
        assert_eq!(stack.camera, moved);

        // Nothing asked for: the whole building again.
        stack.look_at(None);
        stack.settle_look(false);
        assert_eq!(stack.camera, StackCamera::default());
    }

    #[test]
    fn after_a_move_by_hand_one_call_brings_the_asked_blocks_back() {
        let mut stack = painted(stress_scene(240));
        let id = stack.scene.as_ref().unwrap().1.floors[0].blocks[3]
            .id
            .clone();
        // The whole building is shown: there is nothing to go back to.
        stack.zoom_by(-0.2, false);
        assert!(!stack.left_its_look());
        stack.fit(false);

        stack.look_at(Some(vec![id]));
        stack.settle_look(false);
        let at_blocks = stack.camera;
        assert!(!stack.left_its_look());

        // Each way of moving the camera by hand leaves the blocks.
        let moves: [fn(&mut StackState); 3] = [
            |stack| stack.zoom_by(-0.3, false),
            |stack| stack.pan_by(120.0, -40.0),
            |stack| stack.turn_by(90.0, false),
        ];
        for by_hand in moves {
            by_hand(&mut stack);
            assert!(stack.left_its_look());
            assert_ne!(stack.camera, at_blocks);

            stack.look_again(false);
            stack.settle_look(false);
            assert!(!stack.left_its_look());
            let back = stack.camera;
            assert_eq!(
                (back.zoom, back.pan_x, back.pan_y),
                (at_blocks.zoom, at_blocks.pan_x, at_blocks.pan_y)
            );
        }
    }

    #[test]
    fn the_block_a_line_of_code_leads_to_gets_its_own_mark() {
        let marks = StackMarks {
            selected: Some("a".to_string()),
            uses: vec!["b".to_string(), "c".to_string()],
            pointed: Some("b".to_string()),
            flags: vec![StackFlag {
                block: "b".to_string(),
                sign: FlagSign::Pinned,
            }],
            ..StackMarks::default()
        };
        assert!(marks.of("a") == Mark::Selected);
        // It wins over the pin and over the plain "uses" mark.
        assert!(marks.of("b") == Mark::Pointed);
        assert!(marks.of("c") == Mark::Uses);

        // The pointer left the line: the block is as it was before.
        let left = StackMarks {
            pointed: None,
            ..marks
        };
        assert!(left.of("b") == Mark::Flag(FlagSign::Pinned));
    }

    #[test]
    fn the_mark_of_a_pointed_block_is_a_shape_and_words_not_only_a_color() {
        assert!(!POINTED_WORDS.is_empty());
        let lines = pointed_sign_lines();
        assert_eq!(lines.len(), 8, "two arms at each of the four corners");
        for [from, to] in lines {
            for place in [from.0, from.1, to.0, to.1] {
                assert!((0.0..=1.0).contains(&place), "on the roof");
            }
            assert!(from != to);
        }
        // No sign of a tab or of the agent says the same words.
        let signs = [
            FlagSign::AgentRead,
            FlagSign::AgentSearched,
            FlagSign::AgentEdited,
            FlagSign::EditedNow,
            FlagSign::Pinned,
            FlagSign::Known,
            FlagSign::KnownChanged,
        ];
        assert!(signs.iter().all(|sign| sign.words() != Some(POINTED_WORDS)));
    }

    fn flag(block: &str, sign: FlagSign) -> StackFlag {
        StackFlag {
            block: block.to_string(),
            sign,
        }
    }

    fn legend_words(marks: &StackMarks) -> Vec<&'static str> {
        legend_entries(marks)
            .iter()
            .map(|entry| entry.words)
            .collect()
    }

    #[test]
    fn the_legend_names_the_marks_that_are_on_the_picture() {
        // Nothing is marked: nothing to explain.
        assert!(legend_entries(&StackMarks::default()).is_empty());

        // Map: a selected file with files on both sides, and a known one.
        let map = StackMarks {
            selected: Some("a".to_string()),
            used_by: vec!["b".to_string()],
            uses: vec!["c".to_string()],
            flags: vec![flag("d", FlagSign::Known)],
            ..StackMarks::default()
        };
        assert_eq!(
            legend_entries(&map),
            [
                LegendEntry {
                    sample: LegendSample::SelectedRoof,
                    words: "the one you picked",
                },
                LegendEntry {
                    sample: LegendSample::UsedByLine,
                    words: "files that use it",
                },
                LegendEntry {
                    sample: LegendSample::UsesLine,
                    words: "files it uses",
                },
                LegendEntry {
                    sample: LegendSample::SignRoof(FlagSign::Known),
                    words: "you know this",
                },
            ]
        );
        // A selected file that nothing uses: no line of that kind is
        // drawn, so the legend does not name one.
        let alone = StackMarks {
            selected: Some("a".to_string()),
            uses: vec!["c".to_string()],
            ..StackMarks::default()
        };
        assert_eq!(
            legend_words(&alone),
            ["the one you picked", "files it uses"]
        );

        // Story: the files of the stop and the way to them.
        let story = StackMarks {
            flags: vec![flag("a", FlagSign::Stop)],
            way: vec![("s".to_string(), "a".to_string())],
            ..StackMarks::default()
        };
        assert_eq!(
            legend_words(&story),
            [
                "the path from where the program starts to here",
                "on this page of the story"
            ]
        );
    }

    #[test]
    fn the_legend_has_each_sign_once_and_in_one_order() {
        // Changes: many files of each kind, in the order of the list.
        let changes = StackMarks {
            flags: vec![
                flag("a", FlagSign::Affected),
                flag("b", FlagSign::New),
                flag("c", FlagSign::Edited),
                flag("d", FlagSign::Edited),
                flag("e", FlagSign::Affected),
            ],
            ..StackMarks::default()
        };
        assert_eq!(
            legend_words(&changes),
            ["changed", "new", "might be affected"]
        );

        // Quiz, after an answer. The choices show their letters.
        let quiz = StackMarks {
            flags: vec![
                flag("a", FlagSign::Asked),
                flag("b", FlagSign::Wrong('A')),
                flag("c", FlagSign::Right('B')),
                flag("d", FlagSign::Choice('C')),
            ],
            ..StackMarks::default()
        };
        assert_eq!(
            legend_words(&quiz),
            ["the question is about this", "right answer", "wrong answer"]
        );
    }

    #[test]
    fn the_legend_does_not_repeat_what_a_name_tag_already_says() {
        // These signs put their words on the name tag of their block.
        let worded = [
            FlagSign::AgentRead,
            FlagSign::AgentSearched,
            FlagSign::AgentEdited,
            FlagSign::EditedNow,
            FlagSign::Pinned,
            FlagSign::KnownChanged,
        ];
        let marks = StackMarks {
            flags: worded.iter().map(|sign| flag("a", *sign)).collect(),
            ..StackMarks::default()
        };
        assert!(legend_entries(&marks).is_empty());
        // The sign of the selected block is not drawn: it is not named.
        let hidden = StackMarks {
            selected: Some("a".to_string()),
            flags: vec![flag("a", FlagSign::Known)],
            ..StackMarks::default()
        };
        assert_eq!(legend_words(&hidden), ["the one you picked"]);
        // Every entry has words: no mark is explained by a color alone.
        let all = [
            FlagSign::Asked,
            FlagSign::Right('A'),
            FlagSign::Wrong('B'),
            FlagSign::Stop,
            FlagSign::Edited,
            FlagSign::New,
            FlagSign::Affected,
            FlagSign::Known,
        ];
        let marks = StackMarks {
            flags: all.iter().map(|sign| flag("a", *sign)).collect(),
            ..StackMarks::default()
        };
        let entries = legend_entries(&marks);
        assert_eq!(entries.len(), all.len());
        assert!(entries.iter().all(|entry| !entry.words.is_empty()));
    }

    #[test]
    fn a_right_and_a_wrong_answer_differ_by_shape_not_only_by_color() {
        let right = answer_sign_lines(FlagSign::Right('A'));
        let wrong = answer_sign_lines(FlagSign::Wrong('B'));
        assert!(!right.is_empty() && !wrong.is_empty());
        assert_ne!(right, wrong);
        // The shape does not hang on the letter of the choice.
        assert_eq!(right, answer_sign_lines(FlagSign::Right('C')));
        assert_eq!(wrong, answer_sign_lines(FlagSign::Wrong('D')));
        // A choice that is not answered yet has no such mark.
        assert!(answer_sign_lines(FlagSign::Choice('A')).is_empty());
    }

    #[test]
    fn the_count_of_files_and_folders_is_not_in_the_hints() {
        let index = index_of_files(&NESTED);
        for most in [3, MAX_BLOCKS] {
            let mut scene = build_stack(&index, None, most);
            assert_eq!(scene.grouped, most == 3);
            // A library: no start leads to most of its files.
            scene.no_start = scene.files;
            let hints = stack_hints(&scene, "click a block to see its code");
            let count = format!("{} files", scene.files);
            assert!(scene.files_title().contains(&count));
            for hint in &hints {
                assert!(!hint.contains(&count), "{hint:?} repeats the panel title");
                assert!(!hint.contains("folders"), "{hint:?}");
            }
            assert!(hints.iter().any(|hint| hint.contains("of these files")));
        }
    }

    #[test]
    fn the_legend_starts_open_in_a_wide_window_and_stays_as_the_person_left_it() {
        let mut stack = state();
        assert!(stack.legend_open(1400.0));
        assert!(!stack.legend_open(900.0), "it would cover blocks");
        stack.legend = Some(true);
        assert!(stack.legend_open(900.0));
        stack.legend = Some(false);
        assert!(!stack.legend_open(1400.0));
    }

    #[test]
    fn a_sign_on_a_block_wins_over_a_connection() {
        let marks = StackMarks {
            selected: Some("a".into()),
            uses: vec!["b".into(), "c".into()],
            flags: vec![StackFlag {
                block: "b".into(),
                sign: FlagSign::Choice('A'),
            }],
            ..StackMarks::default()
        };
        assert!(marks.of("a") == Mark::Selected);
        assert!(marks.of("b") == Mark::Flag(FlagSign::Choice('A')));
        assert!(marks.of("c") == Mark::Uses);
        assert!(marks.of("d") == Mark::Plain);
    }

    #[test]
    fn the_mouse_over_a_roof_finds_that_block() {
        let mut stack = painted(stress_scene(240));
        // The top floor: nothing is drawn over it.
        let id = stack.scene.as_ref().unwrap().1.floors[0].blocks[3]
            .id
            .clone();
        let place = roof_in_window(&stack, 0, 3);
        assert_eq!(stack.block_under(place), Some(id.clone()));

        assert!(stack.pointer_moved(place, false), "the picture changes");
        assert_eq!(stack.hovered, Some(id.clone()));
        assert!(!stack.pointer_moved(place, false), "the same block again");
        // Far outside the building.
        assert!(stack.pointer_moved(at(-9000.0, -9000.0), false));
        assert_eq!(stack.hovered, None);

        stack.press(place);
        assert!(matches!(stack.release(place), StackClick::Block(clicked) if clicked == id));
    }

    #[test]
    fn a_click_on_a_folder_block_opens_it_and_back_closes_it() {
        let mut scene = stress_scene(240);
        scene.grouped = true;
        scene.folder_levels = 2;
        let mut stack = painted(scene);
        let id = stack.scene.as_ref().unwrap().1.floors[0].blocks[0]
            .id
            .clone();
        let place = roof_in_window(&stack, 0, 0);
        stack.press(place);
        assert!(matches!(stack.release(place), StackClick::Folder));
        assert_eq!(stack.opened_folder(), Some(id.as_str()));
        assert!(stack.scene.is_none(), "the next frame builds the folder");
        stack.close_folder();
        assert_eq!(stack.opened_folder(), None);
    }

    /// Five files in three folders. With `max_blocks` 3 the building
    /// shows one block per folder: `src/`, `src/ui/` and `src/data/`.
    fn folders_index() -> GraphIndex {
        use und_core::extract::extract;
        use und_core::lang::{classify, FileClass};
        use und_core::resolve::{build_graph, ProjectFile};
        let sources = [
            ("src/main.ts", "import { a } from './ui/a';\nimport { c } from './data/c';\nexport function start() { a(); c(); }\n"),
            ("src/ui/a.ts", "import { b } from './b';\nexport function a() { b(); }\n"),
            ("src/ui/b.ts", "export function b() { return 1; }\n"),
            ("src/data/c.ts", "import { d } from './d';\nexport function c() { d(); }\n"),
            ("src/data/d.ts", "export function d() { return 1; }\n"),
        ];
        let files: Vec<ProjectFile> = sources
            .iter()
            .map(|(path, src)| {
                let class = classify(path).unwrap();
                let facts = match class {
                    FileClass::Code(_, grammar) => Some(extract(grammar, src).unwrap()),
                    _ => None,
                };
                ProjectFile {
                    path: path.to_string(),
                    class,
                    facts,
                    loc: Some(src.lines().count() as u32),
                }
            })
            .collect();
        let graph = build_graph(std::path::Path::new("/none"), &files).graph;
        GraphIndex::new(graph)
    }

    #[test]
    fn a_project_opens_in_the_folder_that_was_open_before() {
        let index = folders_index();
        let mut stack = state();
        stack.settings.max_blocks = 3;
        let root = PathBuf::from("/project");
        assert!(stack.scene_for(&root, &index).grouped);
        assert!(matches!(
            stack.pick("src/ui/".to_string()),
            StackClick::Folder
        ));
        let saved = stack.opened_folders();
        assert_eq!(saved, ["src/ui/"]);

        // The app is closed and opened: a new Stack gets what was saved.
        let mut next = state();
        next.settings.max_blocks = 3;
        next.reopen(&index, &saved);
        assert_eq!(next.opened_folder(), Some("src/ui/"));
        let scene = next.scene_for(&root, &index);
        assert!(!scene.grouped, "the files of the folder, not folders");
        assert_eq!(scene.files, 2);
        assert!(scene.find("src/ui/a.ts").is_some());
    }

    #[test]
    fn a_saved_folder_that_is_gone_opens_the_top_of_the_project() {
        let index = folders_index();
        let root = PathBuf::from("/project");
        let mut stack = state();
        stack.settings.max_blocks = 3;
        // Deleted or renamed since the last visit.
        stack.reopen(&index, &["src/old/".to_string()]);
        assert_eq!(stack.opened_folder(), None);
        assert!(stack.opened_folders().is_empty());
        assert_eq!(stack.scene_for(&root, &index).files, 5);

        // An inner folder is gone: the top again, not half of the way.
        stack.reopen(&index, &["src/ui/".to_string(), "src/ui/old/".to_string()]);
        assert_eq!(stack.opened_folder(), None);

        // The project is small enough now to show each file as a block.
        let mut small = state();
        small.reopen(&index, &["src/ui/".to_string()]);
        assert_eq!(small.opened_folder(), None);
        assert!(!small.scene_for(&root, &index).grouped);
    }

    /// The index of a project of these files, each a little code file.
    fn index_of_files(paths: &[&str]) -> GraphIndex {
        use und_core::extract::extract;
        use und_core::lang::{classify, FileClass};
        use und_core::resolve::{build_graph, ProjectFile};
        let files: Vec<ProjectFile> = paths
            .iter()
            .map(|path| {
                let src = "export const value = 1;\n";
                let class = classify(path).unwrap();
                let facts = match class {
                    FileClass::Code(_, grammar) => Some(extract(grammar, src).unwrap()),
                    _ => None,
                };
                ProjectFile {
                    path: path.to_string(),
                    class,
                    facts,
                    loc: Some(1),
                }
            })
            .collect();
        GraphIndex::new(build_graph(std::path::Path::new("/none"), &files).graph)
    }

    const NESTED: [&str; 12] = [
        "src/main.ts",
        "src/ui/menus/j.ts",
        "src/ui/menus/k.ts",
        "src/ui/menus/l.ts",
        "src/ui/forms/a.ts",
        "src/ui/forms/b.ts",
        "src/ui/forms/c.ts",
        "src/ui/lists/d.ts",
        "src/ui/lists/e.ts",
        "src/ui/lists/f.ts",
        "src/data/g.ts",
        "src/data/h.ts",
    ];

    #[test]
    fn after_the_map_is_read_again_a_gone_folder_falls_back_to_the_nearest_one() {
        let root = PathBuf::from("/project");
        let before = index_of_files(&NESTED);
        let mut stack = state();
        stack.settings.max_blocks = 3;
        stack.reopen(
            &before,
            &["src/ui/".to_string(), "src/ui/forms/".to_string()],
        );
        assert_eq!(stack.opened_folders(), ["src/ui/", "src/ui/forms/"]);
        stack.scene_for(&root, &before);

        // Nothing was deleted: the same folders stay open.
        stack.map_read_again(&before);
        assert_eq!(stack.opened_folders(), ["src/ui/", "src/ui/forms/"]);

        // "src/ui/forms/" was deleted while the project stays open: the
        // Stack shows "src/ui/", the nearest folder that is still there.
        let without_forms: Vec<&str> = NESTED
            .iter()
            .copied()
            .filter(|path| !path.starts_with("src/ui/forms/"))
            .collect();
        let after = index_of_files(&without_forms);
        stack.cursor = Some("src/ui/forms/a.ts".to_string());
        stack.map_read_again(&after);
        assert_eq!(stack.opened_folders(), ["src/ui/"]);
        assert_eq!(stack.cursor, None, "the cursor was in the gone folder");
        let scene = stack.scene_for(&root, &after);
        assert!(scene.find("src/ui/lists/").is_some());
        assert!(scene.find("src/ui/forms/").is_none());

        // All of "src/ui/" is gone too: the top of the project.
        let only_data = index_of_files(&[
            "src/main.ts",
            "src/data/g.ts",
            "src/data/h.ts",
            "src/data/i.ts",
        ]);
        stack.map_read_again(&only_data);
        assert_eq!(stack.opened_folder(), None);
        assert!(stack.scene_for(&root, &only_data).find("src/ui/").is_none());
    }

    #[test]
    fn opening_another_project_leaves_the_folder_of_the_one_before() {
        let index = folders_index();
        let mut stack = state();
        stack.settings.max_blocks = 3;
        stack.reopen(&index, &["src/ui/".to_string()]);
        stack.scene_for(&PathBuf::from("/project"), &index);
        // The other project was at its top when it was closed.
        stack.reopen(&index, &[]);
        assert_eq!(stack.opened_folder(), None);
        assert!(stack.scene_for(&PathBuf::from("/other"), &index).grouped);
    }

    #[test]
    fn a_press_and_release_in_one_place_is_a_click() {
        let mut stack = state();
        stack.press(at(100.0, 100.0));
        assert!(!stack.pointer_moved(at(101.0, 101.0), true), "a shaky hand");
        assert!(matches!(stack.release(at(101.0, 101.0)), StackClick::Empty));
        assert_eq!(stack.camera, StackCamera::default());
    }

    #[test]
    fn a_drag_turns_the_building_and_is_no_click() {
        let mut stack = state();
        stack.press(at(100.0, 100.0));
        assert!(stack.pointer_moved(at(150.0, 80.0), true));
        assert_eq!(stack.camera.turn, StackCamera::default().turn + 20.0);
        assert_eq!(stack.camera.tilt, StackCamera::default().tilt - 5.0);
        assert!(matches!(stack.release(at(150.0, 80.0)), StackClick::Drag));
    }

    #[test]
    fn the_tilt_stops_before_the_building_is_seen_from_below() {
        let mut stack = state();
        stack.press(at(0.0, 0.0));
        stack.pointer_moved(at(0.0, -900.0), true);
        assert_eq!(stack.camera.tilt, MIN_TILT);
        stack.pointer_moved(at(0.0, 900.0), true);
        assert_eq!(stack.camera.tilt, MAX_TILT);
    }

    #[test]
    fn stack_hints_strip_keyboard_shortcut_sentences() {
        let index = index_of_files(&NESTED);
        let mut scene = build_stack(&index, None, MAX_BLOCKS);
        scene.no_start = 0;
        let story = stack_hints(&scene, "left and right arrows go back and forth");
        assert_eq!(story, ["drag to turn", "scroll to zoom"]);
        let quiz = stack_hints(&scene, "press A, B, C or D, or click a block");
        assert_eq!(quiz, ["drag to turn", "scroll to zoom", "click a block"]);
        let map = stack_hints(&scene, "click a block or use the arrow keys");
        assert_eq!(map, ["drag to turn", "scroll to zoom", "click a block"]);
        let mut grouped = build_stack(&index, None, 3);
        grouped.no_start = 0;
        let folder = stack_hints(&grouped, "click a block");
        assert_eq!(
            folder,
            [
                "drag to turn",
                "scroll to zoom",
                "click a folder to open it"
            ]
        );
    }

    #[test]
    fn floor_and_band_axis_labels_deoverlap_cleanly() {
        let mut ys = [120.0, 124.0, 126.0, 128.0];
        deoverlap_floor_middles(&mut ys, 20.0, 20.0, 600.0);
        for pair in ys.windows(2) {
            assert!(
                pair[1] - pair[0] >= 19.9,
                "floor labels should not collide: {ys:?}"
            );
        }

        // Crowded band labels on steep rotation stagger or cull rather than overlapping.
        let desired = [
            (100.0, 400.0, 40.0),
            (105.0, 400.0, 44.0),
            (110.0, 400.0, 44.0),
        ];
        let placed = place_band_labels(&desired, 6.0);
        assert!(placed[0].is_some(), "start band stays visible");
        let kept: Vec<(f32, f32, f32)> = placed
            .iter()
            .enumerate()
            .filter_map(|(i, p)| p.map(|(l, t)| (l, t, desired[i].2)))
            .collect();
        for (i, &(l1, t1, w1)) in kept.iter().enumerate() {
            for &(l2, t2, w2) in &kept[i + 1..] {
                let overlap_x = l1 < l2 + w2 + 5.9 && l2 < l1 + w1 + 5.9;
                let overlap_y = (t1 - t2).abs() < 15.0;
                assert!(!(overlap_x && overlap_y), "band labels collided: {kept:?}");
            }
        }
    }

    #[test]
    fn fit_glides_the_short_way_round() {
        let mut stack = state();
        stack.camera.turn = 32.0 + 720.0 + 90.0;
        stack.camera.zoom = 3.0;
        stack.fit(true);
        assert!(stack.keeps_moving(false));
        let now = stack.camera_now(false);
        assert!(now.turn > 32.0 && now.turn <= 122.0, "{}", now.turn);
        assert!(now.zoom > 1.0 && now.zoom <= 3.0);
        assert_eq!(stack.camera, StackCamera::default(), "where it is going");
    }

    #[test]
    fn with_less_motion_the_camera_jumps() {
        let mut stack = state();
        stack.zoom_by(0.15, false);
        assert!(!stack.keeps_moving(true));
        assert_eq!(stack.camera_now(true).zoom, 1.15);
    }

    #[test]
    fn stack_block_hover_and_press_use_shared_beats_and_respect_less_motion() {
        let mut stack = painted(stress_scene(240));
        let place = roof_in_window(&stack, 0, 3);

        crate::platform::set_less_motion(false);
        assert!(stack.pointer_moved(place, false));
        assert!(stack.keeps_moving(false));
        stack.press(place);
        assert!(!stack.block_beats(false).is_empty());

        // Under Motion: Less, hover is instant color-only and sink is 0.
        let beats_less = stack.block_beats(true);
        assert_eq!(beats_less.len(), 1);
        assert_eq!(beats_less[0].0, (0, 3));
        assert_eq!(beats_less[0].1.lit, 1.0);
        assert_eq!(beats_less[0].1.sink, 0.0);

        // Moving pointer off canvas clears hover cleanly.
        assert!(stack.pointer_moved(at(-99_999.0, -99_999.0), false));
        assert_eq!(stack.hovered, None);
    }
}
