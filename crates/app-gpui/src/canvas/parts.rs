//! The new picture of a project with a web app and a server: its state
//! between frames and what the mouse and the keys do to it.
//!
//! The frame itself is worked out in `parts_frame.rs` and painted by
//! `parts_paint.rs`. A project gets this picture when `build_parts` lays
//! it out; any other project keeps the building (`stack.rs`).

use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::{point, Bounds, Pixels, Point, Subscription};
use und_core::layout_parts::{build_parts, PartsScene};
use und_core::requests::{requests_in_store, Requests};
use und_core::store::Store;
use und_core::view::GraphIndex;

use crate::anim::motion::{Spring, SPRING_NOTE_FOLLOW};
use crate::anim::{ease_out_cubic, lerp, CAMERA_GLIDE_MS};
use crate::canvas::draw::shape::Pt;
use crate::canvas::parts_frame::{
    frame_moves, ActionKey, FrameView, Hit, NoteOut, PartsWords, Target, FIRST_CAMERA,
};
use crate::canvas::stack::StackCamera;

/// The mouse may move this far between press and release and still click.
const CLICK_SLACK: f32 = 3.0;
/// A key's action runs when its cap has gone down: the down stroke of
/// `motion::keycap_press`.
pub const PRESS_DOWN: Duration = Duration::from_millis(90);

/// The picture of one project: its layout and its words.
#[derive(Debug, Clone)]
pub struct PartsPicture {
    pub scene: PartsScene,
    pub words: PartsWords,
}

impl PartsPicture {
    /// The picture of a project, from its requests. `None` when the
    /// project does not fit it.
    pub fn of(index: &GraphIndex, requests: &Requests, project: &str) -> Option<Self> {
        let scene = build_parts(index, requests).ok()?;
        let words = PartsWords::of(index, &scene, project);
        Some(Self { scene, words })
    }

    /// The picture of a scanned project, from the requests its store
    /// keeps.
    pub fn from_store(index: &GraphIndex, store: &Store, project: &str) -> Option<Self> {
        let requests = requests_in_store(index, store).ok()?;
        Self::of(index, &requests, project)
    }
}

/// A note's text following its dot.
#[derive(Clone, Copy, Debug)]
struct Follow {
    x: Spring,
    y: Spring,
}

/// What the last painted frame left for the next one and for the mouse.
#[derive(Default)]
pub struct PartsMemo {
    pub view: Option<FrameView>,
    pub hits: Vec<Hit>,
    pub notes: Vec<NoteOut>,
    /// Where in the window the picture was painted.
    pub origin: Option<Pt>,
    follow: [Option<Follow>; 3],
    last_paint: Option<Instant>,
    /// The notes still move toward their dots.
    pub following: bool,
}

impl PartsMemo {
    /// Where each note's line ends in the next frame, on its way.
    pub fn follow(&self) -> [Option<Pt>; 3] {
        self.follow
            .map(|follow| follow.map(|f| point(f.x.value, f.y.value)))
    }

    /// Takes in the new frame and moves each note's spring toward the
    /// place of its sentence.
    pub fn take(
        &mut self,
        view: Option<FrameView>,
        hits: Vec<Hit>,
        notes: Vec<NoteOut>,
        origin: Pt,
        reduce_motion: bool,
    ) {
        let now = Instant::now();
        let dt = self
            .last_paint
            .map_or(0.0, |last| now.duration_since(last).as_secs_f32().min(0.1));
        self.last_paint = Some(now);
        let mut following = false;
        let mut follow = [None; 3];
        for note in &notes {
            let slot = note.kind.index();
            let goal = note.goal;
            let mut spring = self.follow[slot].unwrap_or(Follow {
                x: Spring::new(goal.x),
                y: Spring::new(goal.y),
            });
            spring.x.step(goal.x, dt, SPRING_NOTE_FOLLOW, reduce_motion);
            spring.y.step(goal.y, dt, SPRING_NOTE_FOLLOW, reduce_motion);
            following |= !spring.x.is_settled(goal.x, 0.05) || !spring.y.is_settled(goal.y, 0.05);
            follow[slot] = Some(spring);
        }
        self.follow = follow;
        self.following = following;
        self.view = view;
        self.hits = hits;
        self.notes = notes;
        self.origin = Some(origin);
    }

    fn reset(&mut self) {
        *self = Self::default();
    }
}

/// What a release of the mouse button was.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PartsClick {
    Drag,
    Target(Option<Target>),
}

/// The state of the picture between frames.
pub struct PartsState {
    picture: Option<(PathBuf, Rc<PartsPicture>)>,
    /// Projects where the person chose the building with `B`, while the
    /// app runs.
    building: HashSet<PathBuf>,
    /// When the picture first appeared for the open project.
    shown_since: Cell<Option<Instant>>,
    /// Where the camera is going; `camera_now` is where it is.
    pub camera: StackCamera,
    glide: Option<(StackCamera, Instant)>,
    drag: Option<(Point<Pixels>, Point<Pixels>, bool)>,
    /// The pointer over the picture, in window coordinates.
    pub pointer: Option<Point<Pixels>>,
    /// What the pointer was on at the last move.
    pub pointed: Option<Target>,
    /// A key that went down, and when.
    pub press: Option<(ActionKey, Instant)>,
    pub memo: Rc<RefCell<PartsMemo>>,
    pub painted_at: Rc<Cell<Option<Bounds<Pixels>>>>,
    /// Hears when the window becomes active or not, for the idle motion.
    activation: Option<Subscription>,
}

impl Default for PartsState {
    fn default() -> Self {
        Self::new()
    }
}

impl PartsState {
    pub fn new() -> Self {
        Self {
            picture: None,
            building: HashSet::new(),
            shown_since: Cell::new(None),
            camera: FIRST_CAMERA,
            glide: None,
            drag: None,
            pointer: None,
            pointed: None,
            press: None,
            memo: Rc::new(RefCell::new(PartsMemo::default())),
            painted_at: Rc::new(Cell::new(None)),
            activation: None,
        }
    }

    /// Keeps the subscription that redraws when the window becomes active
    /// or not, for as long as the picture lives.
    pub fn keep(&mut self, activation: Subscription) {
        self.activation = Some(activation);
    }

    /// A project was opened: its picture, or `None` when it keeps the
    /// building. The picture builds again the next time it shows.
    pub fn open(&mut self, root: &Path, picture: Option<PartsPicture>) {
        self.picture = picture.map(|picture| (root.to_path_buf(), Rc::new(picture)));
        self.shown_since.set(None);
        self.camera = FIRST_CAMERA;
        self.glide = None;
        self.drag = None;
        self.pointer = None;
        self.pointed = None;
        self.press = None;
        self.memo.borrow_mut().reset();
    }

    /// The open project was read again: the new picture shows at once,
    /// seen from where the camera is.
    pub fn read_again(&mut self, root: &Path, picture: Option<PartsPicture>) {
        let had = self.picture.is_some();
        self.picture = picture.map(|picture| (root.to_path_buf(), Rc::new(picture)));
        if !had {
            self.shown_since.set(None);
        }
        self.pointed = None;
    }

    /// The picture of `root`, when it has one.
    pub fn picture(&self, root: &Path) -> Option<Rc<PartsPicture>> {
        self.picture
            .as_ref()
            .filter(|(built_for, _)| built_for == root)
            .map(|(_, picture)| picture.clone())
    }

    /// `true` when the map of `root` shows this picture, not the building.
    pub fn shows(&self, root: &Path) -> bool {
        self.picture(root).is_some() && !self.building.contains(root)
    }

    /// `B`: from the picture to the building and back. `false` when the
    /// project has no picture.
    pub fn switch(&mut self, root: &Path) -> bool {
        if self.picture(root).is_none() {
            return false;
        }
        if !self.building.remove(root) {
            self.building.insert(root.to_path_buf());
        }
        self.drag = None;
        self.pointed = None;
        self.press = None;
        true
    }

    /// Seconds since the picture first showed for this project. The first
    /// call starts the clock, so the build plays when it is first seen.
    pub fn seconds(&self) -> f32 {
        let since = self.shown_since.get().unwrap_or_else(|| {
            let now = Instant::now();
            self.shown_since.set(Some(now));
            now
        });
        since.elapsed().as_secs_f32()
    }

    /// The pressed key and seconds since it went down, while its cap
    /// still moves.
    pub fn press_now(&self) -> Option<(ActionKey, f32)> {
        self.press
            .map(|(key, at)| (key, at.elapsed().as_secs_f32()))
            .filter(|(_, since)| *since < 1.0)
    }

    /// `true` while the picture must be drawn again right away.
    pub fn keeps_moving(&self, reduce_motion: bool, window_active: bool) -> bool {
        let t = self
            .shown_since
            .get()
            .map_or(0.0, |since| since.elapsed().as_secs_f32());
        let build = crate::anim::motion::build_still_moving(t, reduce_motion);
        let idle = window_active && frame_moves(t, reduce_motion, None);
        let press = self
            .press_now()
            .is_some_and(|(_, since)| !reduce_motion && since < 0.3);
        build || idle || press || self.glide_running() || self.memo.borrow().following
    }

    fn glide_running(&self) -> bool {
        self.glide
            .is_some_and(|(_, began)| began.elapsed() < Duration::from_millis(CAMERA_GLIDE_MS))
    }

    /// The camera as it is now, during a glide too.
    pub fn camera_now(&self) -> StackCamera {
        let to = self.camera;
        let Some((from, began)) = self.glide.filter(|_| self.glide_running()) else {
            return to;
        };
        let part = began.elapsed().as_secs_f32() * 1000.0 / CAMERA_GLIDE_MS as f32;
        let t = ease_out_cubic(part.clamp(0.0, 1.0));
        StackCamera {
            turn: lerp(from.turn, to.turn, t),
            tilt: lerp(from.tilt, to.tilt, t),
            zoom: lerp(from.zoom, to.zoom, t),
            pan_x: lerp(from.pan_x, to.pan_x, t),
            pan_y: lerp(from.pan_y, to.pan_y, t),
        }
    }

    fn move_camera(&mut self, target: StackCamera, glides: bool) {
        let mut from = self.camera_now();
        // Turn the short way round, also after many turns by hand.
        from.turn = target.turn + (from.turn - target.turn + 180.0).rem_euclid(360.0) - 180.0;
        self.camera = target;
        self.glide = glides.then(|| (from, Instant::now()));
    }

    /// The turn key: a quarter turn.
    pub fn turn_by(&mut self, degrees: f32, glides: bool) {
        let mut camera = self.camera_now();
        camera.turn += degrees;
        self.move_camera(camera, glides);
    }

    /// The scroll wheel moves the picture. It follows the hand: no glide.
    pub fn pan_by(&mut self, dx: f32, dy: f32) {
        let mut camera = self.camera_now();
        camera.pan_x = (camera.pan_x + dx).clamp(-2400.0, 2400.0);
        camera.pan_y = (camera.pan_y + dy).clamp(-2400.0, 2400.0);
        self.move_camera(camera, false);
    }

    /// Zooms by a share: 0.15 is 15% nearer.
    pub fn zoom_by(&mut self, step: f32, glides: bool) {
        let mut camera = self.camera;
        camera.zoom = (camera.zoom * (1.0 + step)).clamp(0.5, 6.0);
        self.move_camera(camera, glides);
    }

    /// Back to the first view.
    pub fn fit(&mut self, glides: bool) {
        self.move_camera(FIRST_CAMERA, glides);
    }

    /// What is at this place of the window in the last painted frame.
    pub fn target_at(&self, position: Point<Pixels>) -> Option<Target> {
        let memo = self.memo.borrow();
        let origin = memo.origin?;
        let at = point(
            f32::from(position.x) - origin.x,
            f32::from(position.y) - origin.y,
        );
        let contains = |hit: &&Hit| {
            at.x >= hit.area.origin.x
                && at.x < hit.area.origin.x + hit.area.size.width
                && at.y >= hit.area.origin.y
                && at.y < hit.area.origin.y + hit.area.size.height
        };
        if let Some(hit) = memo.hits.iter().find(contains) {
            return Some(hit.target);
        }
        let (_, picture) = self.picture.as_ref()?;
        match memo.view?.item_at(&picture.scene, at)? {
            und_core::layout_parts::PartsItem::Block(block) => Some(Target::Block(block)),
            und_core::layout_parts::PartsItem::Bridge(bridge) => Some(Target::Bridge(bridge)),
            _ => None,
        }
    }

    pub fn press_at(&mut self, position: Point<Pixels>) {
        self.drag = Some((position, position, false));
    }

    /// The mouse moved. With the button down it turns and tilts the
    /// picture, without it the thing under the pointer lights up.
    /// `true` when the picture changed.
    pub fn pointer_moved(&mut self, position: Point<Pixels>, pressed: bool) -> bool {
        self.pointer = Some(position);
        if !pressed {
            self.drag = None;
            let under = self.target_at(position);
            let changed = under != self.pointed;
            self.pointed = under;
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
        self.camera = self.camera_now();
        self.glide = None;
        self.camera.turn += f32::from(position.x - last.x) * 0.4;
        self.camera.tilt =
            (self.camera.tilt + f32::from(position.y - last.y) * 0.25).clamp(8.0, 88.0);
        self.drag = Some((from, position, true));
        self.pointed = None;
        true
    }

    /// The pointer left the picture.
    pub fn pointer_left(&mut self) -> bool {
        self.pointer = None;
        self.pointed.take().is_some()
    }

    pub fn release(&mut self, position: Point<Pixels>) -> PartsClick {
        match self.drag.take() {
            Some((_, _, false)) => PartsClick::Target(self.target_at(position)),
            _ => PartsClick::Drag,
        }
    }

    /// A key of the action row goes down now. `false` while the same key
    /// is still going down, so a held key does not repeat its action.
    pub fn key_down(&mut self, key: ActionKey) -> bool {
        // A key held down repeats; its action runs once per stroke.
        if self
            .press
            .is_some_and(|(down, at)| down == key && at.elapsed() < PRESS_DOWN)
        {
            return false;
        }
        self.press = Some((key, Instant::now()));
        true
    }
}

/// A small project with a web app and a FastAPI server, like board A1,
/// for tests: five functions of `src/api.ts` send requests, four routes
/// answer them, and `deleteScan` sends one that no route answers.
#[cfg(test)]
pub(crate) mod sample {
    use std::path::{Path, PathBuf};

    use und_core::store::Store;
    use und_core::view::GraphIndex;
    use und_core::{scan, ScanOptions};

    use super::PartsPicture;

    pub const FILES: &[(&str, &str)] = &[
        (
            "package.json",
            "{ \"name\": \"scan-web\", \"dependencies\": { \"react\": \"^19.0.0\" } }\n",
        ),
        (
            "src/main.tsx",
            "import { createScan, uploadVideo } from './api';\n\n\
             export async function start(video: Blob) {\n  const id = await createScan();\n  await uploadVideo(id, video);\n}\n\n\
             start(new Blob());\n",
        ),
        (
            "src/client.ts",
            "export async function getJson(path: string) {\n  const answer = await fetch(path);\n  return answer.json();\n}\n\n\
             export async function postJson(path: string, body?: unknown) {\n  const answer = await fetch(path, { method: 'POST', body: JSON.stringify(body) });\n  return answer.json();\n}\n",
        ),
        (
            "src/api.ts",
            "import { getJson, postJson } from './client';\n\n\
             export function createScan() {\n  return postJson('/scans');\n}\n\n\
             export function uploadVideo(id: string, video: Blob) {\n  return postJson(`/scans/${id}/video`, video);\n}\n\n\
             export function getScan(id: string) {\n  return getJson(`/scans/${id}`);\n}\n\n\
             export function listScans() {\n  return getJson('/scans');\n}\n\n\
             export function deleteScan(id: string) {\n  return fetch(`/scans/${id}`, { method: 'DELETE' });\n}\n",
        ),
        (
            "backend/pyproject.toml",
            "[project]\nname = \"scan-server\"\nversion = \"0.1.0\"\ndependencies = [\"fastapi>=0.115\"]\n",
        ),
        ("backend/app/__init__.py", ""),
        (
            "backend/app/main.py",
            "from fastapi import FastAPI\n\nfrom .scans import router\n\napp = FastAPI()\napp.include_router(router)\n",
        ),
        (
            "backend/app/scans.py",
            "from fastapi import APIRouter\n\nrouter = APIRouter(prefix=\"/scans\")\n\n\
             @router.post(\"\")\ndef create_scan():\n    return {}\n\n\
             @router.post(\"/{scan_id}/video\")\ndef upload_video(scan_id: str):\n    return {}\n\n\
             @router.get(\"/{scan_id}\")\ndef get_scan(scan_id: str):\n    return {}\n\n\
             @router.get(\"\")\ndef list_scans():\n    return []\n",
        ),
    ];

    /// Writes the project into `root`.
    pub fn write(root: &Path) {
        let _ = std::fs::remove_dir_all(root);
        for (path, text) in FILES {
            let file = root.join(path);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, text).unwrap();
        }
    }

    /// The project written to a folder of its own and scanned, and its
    /// picture.
    pub fn picture(name: &str) -> (PathBuf, PartsPicture) {
        static COUNT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let number = COUNT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let root =
            std::env::temp_dir().join(format!("und-parts-{name}-{}-{number}", std::process::id()));
        write(&root);
        let report = scan(&ScanOptions {
            root: root.clone(),
            db_path: None,
            force: true,
        })
        .expect("the sample scans");
        let store = Store::open(&report.db_path).unwrap();
        let index = GraphIndex::new(store.load_graph().unwrap());
        let picture =
            PartsPicture::from_store(&index, &store, "scan-videos").expect("the sample fits");
        let _ = std::fs::remove_dir_all(&root);
        (root, picture)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_sample_has_a_picture_with_four_bridges_and_a_warning() {
        let (_, picture) = sample::picture("state");
        assert_eq!(picture.scene.bridges.len(), 4);
        assert_eq!(picture.words.kinds.len(), 2);
        let start = picture
            .words
            .start
            .as_ref()
            .expect("the web app starts somewhere");
        assert_eq!(start.said(), "src/main.tsx:3");
        let warning = picture.words.warning.as_ref().expect("DELETE has no route");
        assert_eq!(warning.request, "DELETE /scans/*");
    }

    #[test]
    fn b_switches_only_a_project_with_a_picture() {
        let mut state = PartsState::new();
        let root = Path::new("/project");
        state.open(root, None);
        assert!(!state.shows(root));
        assert!(!state.switch(root));
    }

    #[test]
    fn the_camera_starts_at_the_angle_of_the_board() {
        let state = PartsState::new();
        assert_eq!(state.camera_now(), FIRST_CAMERA);
    }

    #[test]
    fn a_key_held_down_does_not_repeat() {
        let mut state = PartsState::new();
        assert!(state.key_down(ActionKey::Main));
        assert!(!state.key_down(ActionKey::Main));
    }
}
