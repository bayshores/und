//! The Stack: the project drawn as a building of four floors.
//!
//! GPUI has no 3D engine. So this file works out where every corner of
//! every block lands on screen (`StackProjection`) and fills each face as
//! a flat shape, the farthest first, so that nearer faces cover the ones
//! behind them. All of it is painted in one `canvas()`.
//!
//! This is the test build of issue #43: it draws the building and measures
//! how long a frame takes. Clicks, name tags and beams come later.

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::prelude::FluentBuilder;
use gpui::{
    canvas, div, linear_color_stop, linear_gradient, point, px, rgb, rgba, AnyElement, App,
    Background, Bounds, FontWeight, InteractiveElement, IntoElement, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, ParentElement, Path, Pixels, Point, Styled, Window,
};
use und_core::layout_stack::{
    build_stack, stress_scene, StackProjection, StackScene, MAX_BLOCKS, SLAB,
};
use und_core::view::GraphIndex;

use crate::assets::{FONT_MONO_FAMILY, FONT_UI_FAMILY};
use crate::theme::{ThemeMode, ThemeTokens};

/// A frame must take no longer than this to show 60 pictures a second.
const FRAME_BUDGET: Duration = Duration::from_micros(16_667);
/// The first frames are not counted: the window is still opening.
const WARM_UP_FRAMES: usize = 30;
/// How fast the building turns by itself, in degrees a second.
const SPIN_SPEED: f32 = 30.0;

/// What the environment asks of the test build. `None` unless
/// `UND_SCENE=stack` is set.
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
}

impl StackSettings {
    pub fn from_env() -> Option<Self> {
        let set = |name: &str| std::env::var(name).ok().filter(|value| !value.is_empty());
        let number = |name: &str| set(name).and_then(|value| value.parse::<usize>().ok());
        let on = |name: &str| set(name).is_some_and(|value| value != "0");
        if set("UND_SCENE").as_deref() != Some("stack") {
            return None;
        }
        Some(Self {
            stress_faces: number("UND_STACK_STRESS"),
            max_blocks: number("UND_STACK_MAX_BLOCKS").unwrap_or(MAX_BLOCKS),
            spin: on("UND_STACK_SPIN"),
            frame_log: on("UND_FRAME_LOG"),
            quit_after: number("UND_FRAME_LOG_FRAMES"),
        })
    }
}

/// The state of the test build between frames.
pub struct StackSpike {
    pub settings: StackSettings,
    scene: Option<(PathBuf, Rc<StackScene>)>,
    /// How far the user turned and tilted the building by dragging.
    pub turn: f32,
    pub tilt: f32,
    pub drag_from: Option<Point<Pixels>>,
    started: Instant,
    pub log: Option<Rc<RefCell<FrameLog>>>,
}

impl StackSpike {
    pub fn new(settings: StackSettings) -> Self {
        let log = settings
            .frame_log
            .then(|| Rc::new(RefCell::new(FrameLog::new(settings.quit_after))));
        Self {
            settings,
            scene: None,
            turn: 32.0,
            tilt: 27.0,
            drag_from: None,
            started: Instant::now(),
            log,
        }
    }

    /// The building of the open project. Built once per project.
    pub fn scene_for(&mut self, root: &std::path::Path, index: &GraphIndex) -> Rc<StackScene> {
        if let Some((built_for, scene)) = &self.scene {
            if built_for == root {
                return scene.clone();
            }
        }
        let started = Instant::now();
        let scene = Rc::new(match self.settings.stress_faces {
            Some(faces) => stress_scene(faces),
            None => build_stack(index, None, self.settings.max_blocks),
        });
        if self.settings.frame_log {
            let bands: Vec<String> = scene
                .bands
                .iter()
                .map(|band| {
                    let blocks: usize = scene
                        .floors
                        .iter()
                        .flat_map(|floor| &floor.blocks)
                        .filter(|block| scene.bands[block.band].label == band.label)
                        .count();
                    format!("{} {}", band.label, blocks)
                })
                .collect();
            eprintln!(
                "stack scene: {} files as {} blocks{}, built in {:.1} ms. Blocks per band: {}",
                scene.files,
                scene.block_count(),
                if scene.grouped {
                    " (one per folder)"
                } else {
                    ""
                },
                started.elapsed().as_secs_f64() * 1000.0,
                bands.join(", "),
            );
        }
        self.scene = Some((root.to_path_buf(), scene.clone()));
        scene
    }

    /// `true` when the picture must be drawn again right away.
    pub fn keeps_moving(&self, reduce_motion: bool) -> bool {
        self.settings.frame_log || (self.settings.spin && !reduce_motion)
    }

    /// How far the building is turned now, in degrees.
    pub fn turn_now(&self, reduce_motion: bool) -> f32 {
        // A measurement always turns, so that every run draws the same frames.
        let spins = self.settings.spin && (self.settings.frame_log || !reduce_motion);
        if spins {
            self.turn + self.started.elapsed().as_secs_f32() * SPIN_SPEED
        } else {
            self.turn
        }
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
        let paint = began.elapsed();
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

/// The colors of the building, from the design boards.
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
    /// The top of a block, one tint per floor.
    tops: [u32; 4],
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
        if light {
            Self {
                plate: 0xFFFFFFA6,
                plate_side_x: 0x14171F14,
                plate_side_z: 0x14171F1F,
                plate_edge: 0x14171F2E,
                band: 0x14171F0B,
                band_line: 0x14171F33,
                side_x: (0xDAD5CA, 0xC8C2B5),
                side_z: (0xE9E5DC, 0xD9D4C8),
                edge: 0x14171F3D,
                tops,
            }
        } else {
            Self {
                plate: 0xFFFFFF0B,
                plate_side_x: 0xFFFFFF0D,
                plate_side_z: 0xFFFFFF17,
                plate_edge: 0xFFFFFF2B,
                band: 0xFFFFFF0B,
                band_line: 0xFFFFFF2E,
                side_x: (0x21222D, 0x15161D),
                side_z: (0x2C2E3C, 0x1C1D27),
                edge: 0xFFFFFF42,
                tops,
            }
        }
    }
}

/// `share` of the way from color `a` to color `b`.
fn mix(a: u32, b: u32, share: f32) -> u32 {
    let channel = |shift: u32| {
        let (from, to) = (((a >> shift) & 0xFF) as f32, ((b >> shift) & 0xFF) as f32);
        ((from * (1.0 - share) + to * share).round() as u32) << shift
    };
    channel(16) | channel(8) | channel(0)
}

/// Called with where the mouse is, when a drag starts and while it goes on.
pub type DragAt = Rc<dyn Fn(Point<Pixels>, &mut Window, &mut App)>;
/// Called when a drag ends.
pub type DragEnd = Rc<dyn Fn(&mut Window, &mut App)>;

pub struct StackCanvasProps<'a> {
    pub scene: Rc<StackScene>,
    pub turn: f32,
    pub tilt: f32,
    pub theme: &'a ThemeTokens,
    pub log: Option<Rc<RefCell<FrameLog>>>,
    pub on_drag_start: DragAt,
    pub on_drag_move: DragAt,
    pub on_drag_end: DragEnd,
    /// Show the file count and band names under the building. The Welcome
    /// screen turns this off: there the building is a picture, not a tool.
    pub show_caption: bool,
}

pub fn render_stack_canvas(props: StackCanvasProps) -> AnyElement {
    let StackCanvasProps {
        scene,
        turn,
        tilt,
        theme,
        log,
        on_drag_start,
        on_drag_move,
        on_drag_end,
        show_caption,
    } = props;
    let colors = StackColors::of(theme);
    let projection = StackProjection::new(turn, tilt);
    let caption = format!(
        "{} files  ·  {} blocks{}  ·  drag to turn",
        scene.files,
        scene.block_count(),
        if scene.grouped {
            " (one per folder)"
        } else {
            ""
        }
    );
    let band_names: Vec<String> = scene.bands.iter().map(|band| band.label.clone()).collect();
    let paint_scene = scene.clone();

    div()
        .relative()
        .flex_1()
        .min_w_0()
        .h_full()
        .overflow_hidden()
        .bg(rgb(theme.canvas_bg))
        .on_mouse_down(
            MouseButton::Left,
            move |event: &MouseDownEvent, window, cx| {
                on_drag_start(event.position, window, cx);
            },
        )
        .on_mouse_move(move |event: &MouseMoveEvent, window, cx| {
            if event.pressed_button == Some(MouseButton::Left) {
                on_drag_move(event.position, window, cx);
            }
        })
        .on_mouse_up(MouseButton::Left, move |_: &MouseUpEvent, window, cx| {
            on_drag_end(window, cx);
        })
        .child(
            canvas(
                |_, _, _| (),
                move |bounds, _, window, cx| {
                    let began = Instant::now();
                    let (shapes, faces) =
                        paint_stack(&paint_scene, &projection, bounds, &colors, window);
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
        .when(show_caption, |el| {
            el.child(
                div()
                    .absolute()
                    .left(px(20.0))
                    .bottom(px(16.0))
                    .flex()
                    .flex_col()
                    .gap(px(4.0))
                    .child(
                        div()
                            .font_family(FONT_UI_FAMILY)
                            .text_size(px(12.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(theme.text_secondary))
                            .child(caption),
                    )
                    .child(
                        div()
                            .font_family(FONT_MONO_FAMILY)
                            .text_size(px(11.0))
                            .text_color(rgb(theme.text_muted))
                            .child(format!("Bands: {}", band_names.join("  |  "))),
                    ),
            )
        })
        .into_any_element()
}

/// Paints the whole building. Returns how many shapes it painted, and how
/// many of them are faces of blocks.
fn paint_stack(
    scene: &StackScene,
    projection: &StackProjection,
    bounds: Bounds<Pixels>,
    colors: &StackColors,
    window: &mut Window,
) -> (usize, usize) {
    const MARGIN: f32 = 44.0;
    let width = f32::from(bounds.size.width) - 2.0 * MARGIN;
    let height = f32::from(bounds.size.height) - 2.0 * MARGIN;
    if width < 40.0 || height < 40.0 {
        return (0, 0);
    }
    let (scale, (offset_x, offset_y)) = projection.fit(scene, width, height);
    let left = f32::from(bounds.origin.x) + MARGIN + offset_x;
    let top = f32::from(bounds.origin.y) + MARGIN + offset_y;
    let (middle_x, middle_z) = (scene.width / 2.0, scene.depth / 2.0);
    let at = |x: f32, y: f32, z: f32| -> Point<Pixels> {
        let (flat_x, flat_y) = projection.project(x - middle_x, y, z - middle_z);
        point(px(left + flat_x * scale), px(top + flat_y * scale))
    };

    let mut shapes = 0;
    let mut faces = 0;
    let depth = scene.depth;
    // The bottom floor first: an upper floor covers what is under it.
    for (number, floor) in scene.floors.iter().enumerate().rev() {
        if floor.blocks.is_empty() {
            continue;
        }
        let y = floor.base_y;
        let (x0, x1) = (floor.x0, floor.x1);

        // The plate: the side faces that look at the viewer, then its top.
        let side_x = if projection.sees_low_x() { x0 } else { x1 };
        let side_z = if projection.sees_low_z() { 0.0 } else { depth };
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

        let top_color = rgb(colors.tops[number]);
        let side_x_color = gradient(colors.side_x);
        let side_z_color = gradient(colors.side_z);
        for block_number in floor.paint_order(projection) {
            let block = &floor.blocks[block_number];
            let (bx0, bx1) = (block.x, block.x + block.width);
            let (bz0, bz1) = (block.z, block.z + block.depth);
            let (y0, y1) = (y, y + block.height);
            let bx = if projection.sees_low_x() { bx0 } else { bx1 };
            let bz = if projection.sees_low_z() { bz0 } else { bz1 };
            fill_quad(
                window,
                [
                    at(bx, y0, bz0),
                    at(bx, y0, bz1),
                    at(bx, y1, bz1),
                    at(bx, y1, bz0),
                ],
                side_x_color,
            );
            fill_quad(
                window,
                [
                    at(bx0, y0, bz),
                    at(bx1, y0, bz),
                    at(bx1, y1, bz),
                    at(bx0, y1, bz),
                ],
                side_z_color,
            );
            let roof = [
                at(bx0, y1, bz0),
                at(bx1, y1, bz0),
                at(bx1, y1, bz1),
                at(bx0, y1, bz1),
            ];
            fill_quad(window, roof, top_color);
            let mut outline = Outline::new(1.0);
            outline.ring(&roof);
            shapes += 3 + outline.paint(window, rgba(colors.edge));
            faces += 3;
        }
    }
    (shapes, faces)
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
