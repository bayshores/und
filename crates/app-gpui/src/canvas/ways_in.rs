//! The first screen of a project: "what did you come for?" and three
//! ways in, each with a small picture of the project, an angled key and
//! one line under its words (board C1). Worked out as drawing commands
//! with no window, as the picture of `parts_frame.rs` is, so the painter
//! (`parts_paint::paint_ops`) and the SVG check draw the same thing.
//!
//! The small pictures are the project's own picture with no words
//! (`PartsMode::bare`), at the first camera: way 1 with all its colors,
//! way 2 dim with what changed outlined in the warning color, way 3 dim
//! with one block lit. A project with no such picture shows its building
//! in the three places instead; the view draws it there.

use crate::canvas::parts_follow::StopOn;
use crate::canvas::parts_found::place_on;
use gpui::{point, size, Bounds, FontWeight, Hsla};
use und_core::find_words::Found;
use und_core::layout_parts::{BlockRef, Box3, SlabRef};
use und_core::view::GraphIndex;

use crate::anim::motion::{
    breathing, key_drop, keycap_press, span, word_arrival, WordTiming, IDLE_START,
};
use crate::canvas::draw::key::{
    key_width, Faces, KeyState, BASE_HEIGHT, CAP_BOX_HEIGHT, KEY_DEPTH,
};
use crate::canvas::draw::shape::Pt;
use crate::canvas::parts::PartsPicture;
use crate::canvas::parts_frame::{
    brighten, build_frame, faded, lay_out, mix, text_ops, DrawOp, FrameInput, Measure, PartsColors,
    PartsMode, Piece, Thing, FIRST_CAMERA, KEY_AXES,
};
use crate::theme::ThemeMode;

/// The words of the three ways in.
pub const CHOICES: [&str; 3] = [
    "tell me what this project does",
    "what changed while i was away?",
    "i want to change something",
];
pub const QUESTION: &str = "what did you come for?";
/// Said under the typed words when no name in the code matches them.
pub const NOTHING_FOUND: &str = "nothing in the code is named like that";

/// Where the question and the bottom row start from the left edge, and
/// the margin on the right: as on the picture (`parts_frame`).
pub(crate) const LEFT: f32 = 36.0;
pub(crate) const TITLE_TOP: f32 = 32.0;
pub(crate) const TITLE_SIZE: f32 = 26.0;
pub(crate) const TITLE_HEIGHT: f32 = 32.5;
/// The gap between two columns.
const COLUMN_GAP: f32 = 44.0;
pub(crate) const WORDS_SIZE: f32 = 20.0;
pub(crate) const WORDS_HEIGHT: f32 = 28.0;
pub(crate) const LINE_SIZE: f32 = 16.0;
pub(crate) const LINE_HEIGHT: f32 = 23.0;
/// From the bottom of a small picture to the middle of its key, and from
/// there to the middle of the line under the words.
const PICTURE_TO_KEY: f32 = 94.0;
const KEY_TO_LINE: f32 = 58.0;
/// The words start this far right of their key.
pub(crate) const WORDS_AFTER_KEY: f32 = 14.0;
/// The middle of the bottom row, up from the bottom edge, and its words.
pub(crate) const ROW_FROM_BOTTOM: f32 = 48.0;
pub(crate) const ROW_WORDS_SIZE: f32 = 18.0;
pub(crate) const ROW_WORDS_HEIGHT: f32 = 26.0;
/// The gap after the words of a key of the bottom row.
pub(crate) const ROW_GAP: f32 = 44.0;
/// How much of the window's height a small picture takes, and its limits.
const PICTURE_SHARE: f32 = 0.26;
const PICTURE_LOW: f32 = 90.0;
const PICTURE_HIGH: f32 = 260.0;
/// A picture that is not the chosen one mixes this far toward the canvas.
const NOT_CHOSEN_DIM: f32 = 0.3;
/// The caret of the line of way 3: its height, its gap after the last
/// letter, and how often it blinks a second.
const CARET_HEIGHT: f32 = 18.0;
const CARET_GAP: f32 = 2.0;
const CARET_BLINKS: f32 = 1.1;
/// The time a picture takes to light when its way is chosen.
const CHOOSE_LEN: f32 = 0.2;

/// The question arrives first, word by word.
pub(crate) const QUESTION_WORDS: WordTiming = WordTiming {
    start: 0.05,
    end: 0.6,
    span: 0.32,
    rise_px: 6.0,
};
/// The small pictures build this much faster than the big one, each
/// column a little after the one before.
const PICTURE_SPEED: f32 = 1.6;
const PICTURE_STAGGER: f32 = 0.12;
/// The keys drop from this time on (the third key of the columns, then
/// the bottom row), and their words come right after each key.
pub(crate) const KEYS_START: f32 = 1.1;
/// When `motion::key_drop` drops its first key: the keys here are moved
/// to `KEYS_START`.
pub(crate) const PRESET_KEYS_START: f32 = 4.1;
pub(crate) const KEY_STEP: f32 = 0.12;
/// The outlines of what changed come when the blocks stand.
const OUTLINE_START: f32 = 1.6;
/// The main key breathes from this time on.
const BREATH_START: f32 = 2.2;

/// A key of the screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum WayKey {
    /// `1`, `2`, `3`: chooses a way and goes.
    Choice(usize),
    /// Enter: goes the chosen way.
    Go,
    /// Esc: the normal picture.
    Map,
}

impl WayKey {
    pub fn label(self) -> &'static str {
        match self {
            WayKey::Choice(0) => "1",
            WayKey::Choice(1) => "2",
            WayKey::Choice(_) => "3",
            WayKey::Go => "Enter",
            WayKey::Map => "Esc",
        }
    }
}

/// What a drawing command is part of, for the tests.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    Question,
    Picture(usize),
    /// The caret of the line of way 3.
    Caret,
    /// "nothing in the code is named like that"
    NothingFound,
    Key(WayKey),
    /// The words of a way, beside its key.
    Words(usize),
    /// The line under the words of a way.
    Line(usize),
    /// The words of a key of the bottom row.
    RowWords(WayKey),
}

/// A place the pointer can click.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WayHit {
    pub key: WayKey,
    pub area: Bounds<f32>,
}

/// What changed, on the project's picture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Changed {
    /// A file with its own slab.
    Slab(SlabRef),
    /// A file of a part whose files are not drawn one by one.
    Ground(usize),
}

/// What is lit on the picture of way 3: the start, or what matches the
/// typed words.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lit {
    Block(BlockRef),
    /// A file whose functions have no blocks of their own, or a file
    /// found by its name.
    Slab(SlabRef),
}

/// Where each found place stands on the picture: its function's block,
/// else its file's slab. Places that are not on the picture are left out.
pub fn lit_of(picture: &PartsPicture, index: &GraphIndex, found: &[Found]) -> Vec<Lit> {
    let mut lit: Vec<Lit> = Vec::new();
    for place in found {
        let at = match place_on(&picture.scene, index, place.node) {
            StopOn::Block(at) => Lit::Block(at),
            StopOn::Slab(at) => Lit::Slab(at),
            StopOn::Nowhere => continue,
        };
        if !lit.contains(&at) {
            lit.push(at);
        }
    }
    lit
}

/// The project's own picture, for the small pictures.
#[derive(Clone, Copy)]
pub struct Small<'a> {
    pub picture: &'a PartsPicture,
    /// Outlined on the picture of way 2.
    pub changed: &'a [Changed],
    /// Lit on the picture of way 3.
    pub lit: &'a [Lit],
}

/// Everything the screen depends on.
pub struct WaysInput<'a> {
    /// `None`: the project has no picture of a web app and a server; the
    /// building is drawn in the three places instead.
    pub small: Option<Small<'a>>,
    /// About how long way 1 takes. `None` leaves its line out.
    pub minutes: Option<u32>,
    /// How many files changed since the person last looked. `None`
    /// while that is not read yet.
    pub changed: Option<usize>,
    pub colors: &'a PartsColors,
    pub mode: ThemeMode,
    /// Width and height of the screen, in pixels.
    pub size: (f32, f32),
    /// Seconds since the screen appeared.
    pub t: f32,
    pub reduce_motion: bool,
    /// The chosen way, and the one chosen before with seconds since the
    /// change.
    pub chosen: usize,
    pub was: Option<(usize, f32)>,
    /// A key going down: which, and seconds since it was pressed.
    pub press: Option<(WayKey, f32)>,
    /// What was typed into the line of way 3.
    pub typed: &'a str,
    /// Something was typed and nothing in the code matches it.
    pub nothing_found: bool,
}

/// A worked out screen.
pub struct WaysFrame {
    pub ops: Vec<DrawOp>,
    /// What each command of `ops` is part of.
    #[cfg_attr(not(test), allow(dead_code, reason = "read by the tests"))]
    pub parts: Vec<Part>,
    pub hits: Vec<WayHit>,
}

/// The places of the screen, from its size alone.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Layout {
    /// The left edge of each column, and their width.
    pub columns: [f32; 3],
    pub column_width: f32,
    pub picture_top: f32,
    pub picture_height: f32,
    /// The middle of the row of keys and words, and of the line under it.
    pub key_y: f32,
    pub line_y: f32,
    /// The middle of the bottom row.
    pub row_y: f32,
}

impl Layout {
    pub fn of(room: (f32, f32)) -> Self {
        let (width, height) = room;
        let column_width = ((width - 2.0 * LEFT - 2.0 * COLUMN_GAP) / 3.0).max(1.0);
        let columns = [0.0, 1.0, 2.0].map(|k| LEFT + k * (column_width + COLUMN_GAP));
        let picture_height = (height * PICTURE_SHARE).clamp(PICTURE_LOW, PICTURE_HIGH);
        // The columns stand in the middle of the room between the
        // question and the bottom row.
        let row_y = height - ROW_FROM_BOTTOM;
        let free_top = TITLE_TOP + TITLE_HEIGHT;
        let free_bottom = row_y - KEY_DEPTH * 0.75;
        let tall = picture_height + PICTURE_TO_KEY + KEY_TO_LINE + LINE_HEIGHT / 2.0;
        let picture_top = (free_top + (free_bottom - free_top - tall) / 2.0).max(free_top);
        let key_y = picture_top + picture_height + PICTURE_TO_KEY;
        Self {
            columns,
            column_width,
            picture_top,
            picture_height,
            key_y,
            line_y: key_y + KEY_TO_LINE,
            row_y,
        }
    }

    pub fn picture(&self, column: usize) -> Bounds<f32> {
        Bounds {
            origin: point(self.columns[column], self.picture_top),
            size: size(self.column_width, self.picture_height),
        }
    }
}

/// "about **5** minutes" for way 1.
fn minutes_pieces(minutes: u32, colors: &PartsColors) -> Vec<Piece> {
    let unit = if minutes == 1 { "minute" } else { "minutes" };
    vec![
        Piece::plain("about", colors.text, LINE_SIZE),
        Piece::plain(&minutes.to_string(), colors.text, LINE_SIZE).bold(),
        Piece::plain(unit, colors.text, LINE_SIZE),
    ]
}

/// "**2** files changed since you last looked" in the warning color, or
/// "nothing changed since you last looked" in the normal one.
fn changed_pieces(files: usize, colors: &PartsColors) -> Vec<Piece> {
    if files == 0 {
        return vec![Piece::plain(
            "nothing changed since you last looked",
            colors.text,
            LINE_SIZE,
        )];
    }
    let unit = if files == 1 { "file" } else { "files" };
    vec![
        Piece::plain(&files.to_string(), colors.warning, LINE_SIZE).bold(),
        Piece::plain(
            &format!("{unit} changed since you last looked"),
            colors.warning,
            LINE_SIZE,
        ),
    ]
}

/// How long way 1 takes: 20 seconds for each stop of every request,
/// rounded up to whole minutes, at least one.
pub fn minutes_for(stops: usize) -> u32 {
    (stops as u32 * 20).div_ceil(60).max(1)
}

/// A dim picture: every box in one dark tone with the cool tint of the
/// grounds (`tint`), a little lighter for what stands higher, so the
/// shapes still read (board C1).
pub(crate) fn dim(color: Hsla, tint: Hsla, mode: ThemeMode) -> Hsla {
    let l = match mode {
        ThemeMode::Dark => 0.05 + color.l * 0.28,
        ThemeMode::Light => 0.75 + color.l * 0.2,
    };
    Hsla {
        h: tint.h,
        s: 0.17,
        l,
        a: color.a,
    }
}

/// Moves a command by `by`.
pub(crate) fn moved(op: DrawOp, by: Pt) -> DrawOp {
    let at = |p: Pt| point(p.x + by.x, p.y + by.y);
    match op {
        DrawOp::Polygon {
            points,
            fill,
            edge,
            what,
        } => DrawOp::Polygon {
            points: points.into_iter().map(at).collect(),
            fill,
            edge,
            what,
        },
        DrawOp::Line {
            from,
            to,
            width,
            color,
            what,
        } => DrawOp::Line {
            from: at(from),
            to: at(to),
            width,
            color,
            what,
        },
        DrawOp::Ring {
            points,
            width,
            color,
            what,
        } => DrawOp::Ring {
            points: points.into_iter().map(at).collect(),
            width,
            color,
            what,
        },
        DrawOp::Ellipse {
            center,
            rx,
            ry,
            color,
            what,
        } => DrawOp::Ellipse {
            center: at(center),
            rx,
            ry,
            color,
            what,
        },
        DrawOp::Rect {
            bounds,
            radius,
            fill,
            border,
            what,
        } => DrawOp::Rect {
            bounds: Bounds {
                origin: at(bounds.origin),
                size: bounds.size,
            },
            radius,
            fill,
            border,
            what,
        },
        DrawOp::Text {
            text,
            at: corner,
            size,
            line_height,
            color,
            weight,
            mono,
            halo,
            what,
        } => DrawOp::Text {
            text,
            at: at(corner),
            size,
            line_height,
            color,
            weight,
            mono,
            halo,
            what,
        },
        DrawOp::Key {
            axes,
            origin,
            label,
            state,
            palette,
            what,
        } => DrawOp::Key {
            axes,
            origin: at(origin),
            label,
            state,
            palette,
            what,
        },
    }
}

/// The corners of a box on screen, around its silhouette.
fn hull(mut points: Vec<Pt>) -> Vec<Pt> {
    points.sort_by(|a, b| a.x.total_cmp(&b.x).then(a.y.total_cmp(&b.y)));
    let cross = |o: Pt, a: Pt, b: Pt| (a.x - o.x) * (b.y - o.y) - (a.y - o.y) * (b.x - o.x);
    let mut lower: Vec<Pt> = Vec::new();
    for &p in &points {
        while lower.len() >= 2 && cross(lower[lower.len() - 2], lower[lower.len() - 1], p) <= 0.0 {
            lower.pop();
        }
        lower.push(p);
    }
    let mut upper: Vec<Pt> = Vec::new();
    for &p in points.iter().rev() {
        while upper.len() >= 2 && cross(upper[upper.len() - 2], upper[upper.len() - 1], p) <= 0.0 {
            upper.pop();
        }
        upper.push(p);
    }
    lower.pop();
    upper.pop();
    lower.extend(upper);
    lower
}

/// The small picture of one way, in its own coordinates.
fn small_picture(
    small: &Small,
    column: usize,
    input: &WaysInput,
    room: (f32, f32),
    measure: &dyn Measure,
) -> Vec<DrawOp> {
    let WaysInput {
        colors,
        mode,
        reduce_motion: rm,
        ..
    } = *input;
    let t = ((input.t - PICTURE_STAGGER * column as f32) * PICTURE_SPEED).max(0.0);
    let frame = build_frame(
        &FrameInput {
            scene: &small.picture.scene,
            words: &small.picture.words,
            camera: FIRST_CAMERA,
            colors,
            size: room,
            t,
            reduce_motion: rm,
            pointer: None,
            press: None,
            follow: [None; 3],
            mode: PartsMode {
                bare: true,
                ..PartsMode::default()
            },
        },
        measure,
    );
    let Some(view) = frame.view else {
        return Vec::new();
    };
    // The lit block in the accent color, its sides in its shade.
    let lit_faces = Faces {
        top: mix(colors.accent, colors.white, 0.4),
        left: mix(colors.accent, colors.canvas, 0.25),
        right: mix(colors.accent, colors.canvas, 0.45),
        edge: colors.white.opacity(0.3),
    };
    let mut ops = Vec::with_capacity(frame.ops.len());
    // A box is three faces, in the order left, right, top.
    let mut face_of_lit = 0;
    for op in frame.ops {
        let DrawOp::Polygon {
            points,
            fill,
            edge,
            what,
        } = op
        else {
            ops.push(op);
            continue;
        };
        let (fill, edge) = match (column, what) {
            (0, _) => (fill, edge),
            (2, Thing::Block(at)) if small.lit.contains(&Lit::Block(at)) => {
                let face = [lit_faces.left, lit_faces.right, lit_faces.top][face_of_lit % 3];
                face_of_lit += 1;
                (face.opacity(fill.a), edge)
            }
            (2, Thing::Slab(at)) if small.lit.contains(&Lit::Slab(at)) => {
                let face = [lit_faces.left, lit_faces.right, lit_faces.top][face_of_lit % 3];
                face_of_lit += 1;
                (face.opacity(fill.a), edge)
            }
            // A dim box keeps a clear edge, so its shape still reads.
            _ => (
                dim(fill, colors.web_app, mode),
                edge.map(|_| colors.tag_edge.opacity(fill.a)),
            ),
        };
        ops.push(DrawOp::Polygon {
            points,
            fill,
            edge,
            what,
        });
    }
    // What changed: an outline around its box and its top, once the
    // blocks stand.
    if column == 1 {
        let show = if rm {
            1.0
        } else {
            span(input.t, OUTLINE_START, 0.3)
        };
        if show > 0.0 {
            let scene = &small.picture.scene;
            for changed in small.changed {
                let area: Box3 = match *changed {
                    Changed::Slab(at) => scene.slab(at).area,
                    Changed::Ground(g) => scene.grounds[g].area,
                };
                let (x0, x1) = (area.x, area.x + area.width);
                let (y0, y1) = (area.y, area.y + area.height);
                let (z0, z1) = (area.z, area.z + area.depth);
                let corners: Vec<Pt> = [
                    (x0, y0, z0),
                    (x1, y0, z0),
                    (x1, y0, z1),
                    (x0, y0, z1),
                    (x0, y1, z0),
                    (x1, y1, z0),
                    (x1, y1, z1),
                    (x0, y1, z1),
                ]
                .iter()
                .map(|&(x, y, z)| view.at(x, y, z))
                .collect();
                let color = colors.warning.opacity(show);
                ops.push(DrawOp::Ring {
                    points: hull(corners.clone()),
                    width: 1.5,
                    color,
                    what: Thing::TopLine,
                });
                ops.push(DrawOp::Ring {
                    points: corners[4..].to_vec(),
                    width: 1.0,
                    color,
                    what: Thing::TopLine,
                });
            }
        }
    }
    ops
}

/// How lit the picture of `column` is: 1 for the chosen way, 0 for the
/// others, in between for a moment after the choice changed.
fn lit_share(input: &WaysInput, column: usize) -> f32 {
    let k = match input.was {
        Some((_, since)) if !input.reduce_motion => span(since, 0.0, CHOOSE_LEN),
        _ => 1.0,
    };
    if column == input.chosen {
        match input.was {
            Some((was, _)) if was == column => 1.0,
            _ => k,
        }
    } else if input.was.is_some_and(|(was, _)| was == column) {
        1.0 - k
    } else {
        0.0
    }
}

/// The colors of the keys as they drop in, the main one brighter by
/// `lift` while it breathes or goes down.
fn key_op(
    key: WayKey,
    origin: Pt,
    main: bool,
    input: &WaysInput,
    arrival: (f32, f32),
    breath: (f32, f32),
) -> DrawOp {
    let pressed = match input.press {
        Some((down, since)) if down == key => keycap_press(since, 0.0, input.reduce_motion),
        _ => 0.0,
    };
    angled_key(
        key.label(),
        origin,
        main,
        pressed,
        input.colors,
        arrival,
        breath,
    )
}

/// An angled key of a first screen (this one and the agent screen): the
/// main palette when `main`, `pressed` down (0 to 1), faded in and
/// dropped by `arrival` (opacity, pixels), and lifted and brightened by
/// `breath` while it is the main key and up.
pub(crate) fn angled_key(
    label: &'static str,
    origin: Pt,
    main: bool,
    pressed: f32,
    colors: &PartsColors,
    arrival: (f32, f32),
    breath: (f32, f32),
) -> DrawOp {
    let (opacity, drop_px) = arrival;
    let mut palette = colors.keys;
    if main {
        palette.main.cap = brighten(palette.main.cap, breath.1 + 0.06 * pressed);
    }
    let fade = |faces: Faces| faded(faces, opacity);
    palette.main.base = fade(palette.main.base);
    palette.main.cap = fade(palette.main.cap);
    palette.main.label = palette.main.label.opacity(opacity);
    palette.plain.base = fade(palette.plain.base);
    palette.plain.cap = fade(palette.plain.cap);
    palette.plain.label = palette.plain.label.opacity(opacity);
    DrawOp::Key {
        axes: KEY_AXES,
        origin: point(origin.x, origin.y - drop_px),
        label,
        state: KeyState {
            main,
            pressed,
            lift: if main && pressed <= 0.0 {
                breath.0
            } else {
                0.0
            },
        },
        palette: Box::new(palette),
        what: Thing::TopLine,
    }
}

/// A key's origin (`canvas::draw::key`) when its left corner is at `x`
/// and its middle at `y`, and the right end of the key.
fn key_place(key: WayKey, x: f32, y: f32) -> (Pt, f32) {
    key_at(key.label(), x, y)
}

/// The origin of the key labeled `label` whose left corner is at `x` and
/// middle at `y`, and the right end of the key.
pub(crate) fn key_at(label: &str, x: f32, y: f32) -> (Pt, f32) {
    let width = key_width(label);
    let origin_x = x + KEY_DEPTH * 0.866;
    let origin_y = y - ((width + KEY_DEPTH) / 2.0 - BASE_HEIGHT - CAP_BOX_HEIGHT) / 2.0;
    (point(origin_x, origin_y), origin_x + width * 0.866)
}

/// The line of way 3: what was typed, with the caret after it, and the
/// sentence when nothing matches. Only its end shows when it is longer
/// than the column, as in a field that scrolls.
fn typed_line(
    ops: &mut Vec<DrawOp>,
    parts: &mut Vec<Part>,
    input: &WaysInput,
    at: Pt,
    room: f32,
    alpha: f32,
    measure: &dyn Measure,
) {
    let colors = input.colors;
    let typing = input.chosen == 2;
    if input.typed.is_empty() && !typing {
        return;
    }
    let on = caret_on(input.t, input.reduce_motion);
    let (text, caret) = typing_ops(
        ops,
        input.typed,
        typing && on,
        at,
        room,
        colors.text.opacity(alpha),
        colors.accent.opacity(alpha),
        measure,
    );
    if text {
        let last = ops.len() - usize::from(caret);
        parts.resize(last, Part::Line(2));
    }
    if caret {
        parts.resize(ops.len(), Part::Caret);
    }
    let top = at.y - LINE_HEIGHT / 2.0;
    if input.nothing_found {
        ops.push(DrawOp::Text {
            text: NOTHING_FOUND.to_string(),
            at: point(at.x, top + LINE_HEIGHT + 6.0),
            size: LINE_SIZE,
            line_height: LINE_HEIGHT,
            color: colors.text.opacity(alpha),
            weight: FontWeight::NORMAL,
            mono: false,
            halo: None,
            what: Thing::TopLine,
        });
        parts.resize(ops.len(), Part::NothingFound);
    }
}

/// A line that takes typing, at `at` (its left end and middle): the
/// typed text, only its end when it is longer than `room`, as in a field
/// that scrolls, and the caret after it when `caret`. No box around it.
/// Returns whether the text and the caret were drawn.
#[allow(clippy::too_many_arguments)]
pub(crate) fn typing_ops(
    ops: &mut Vec<DrawOp>,
    typed: &str,
    caret: bool,
    at: Pt,
    room: f32,
    color: Hsla,
    caret_color: Hsla,
    measure: &dyn Measure,
) -> (bool, bool) {
    let mut shown = typed;
    let width = |text: &str| measure.width(text, LINE_SIZE, FontWeight::NORMAL, false);
    while !shown.is_empty() && width(shown) > room - CARET_GAP * 2.0 {
        let mut chars = shown.chars();
        chars.next();
        shown = chars.as_str();
    }
    let top = at.y - LINE_HEIGHT / 2.0;
    if !shown.is_empty() {
        ops.push(DrawOp::Text {
            text: shown.to_string(),
            at: point(at.x, top),
            size: LINE_SIZE,
            line_height: LINE_HEIGHT,
            color,
            weight: FontWeight::NORMAL,
            mono: false,
            halo: None,
            what: Thing::TopLine,
        });
    }
    if caret {
        let x = if shown.is_empty() {
            at.x
        } else {
            at.x + width(shown) + CARET_GAP
        };
        ops.push(DrawOp::Rect {
            bounds: Bounds {
                origin: point(x, at.y - CARET_HEIGHT / 2.0),
                size: size(2.0, CARET_HEIGHT),
            },
            radius: 0.0,
            fill: caret_color,
            border: None,
            what: Thing::TopLine,
        });
    }
    (!shown.is_empty(), caret)
}

/// Whether a caret that blinks is showing `t` seconds in.
pub(crate) fn caret_on(t: f32, reduce_motion: bool) -> bool {
    reduce_motion || (t * CARET_BLINKS).fract() < 0.6
}

/// Builds the whole screen.
pub fn build_ways_in(input: &WaysInput, measure: &dyn Measure) -> WaysFrame {
    let colors = input.colors;
    let rm = input.reduce_motion;
    let t = input.t;
    let layout = Layout::of(input.size);
    let mut ops: Vec<DrawOp> = Vec::new();
    let mut parts: Vec<Part> = Vec::new();
    let mut hits: Vec<WayHit> = Vec::new();
    let tag = |ops: &Vec<DrawOp>, parts: &mut Vec<Part>, part: Part| {
        parts.resize(ops.len(), part);
    };

    // The question, word by word.
    let question = [Piece::plain(QUESTION, colors.text, TITLE_SIZE).bold()];
    let laid = lay_out(&question, input.size.0 - 2.0 * LEFT, TITLE_HEIGHT, measure);
    let count = QUESTION.split_whitespace().count();
    let word = std::cell::Cell::new(0);
    text_ops(
        &mut ops,
        &laid,
        &question,
        point(LEFT, TITLE_TOP),
        |_| {
            let arrival = word_arrival(QUESTION_WORDS, word.get(), count, t, rm);
            word.set(word.get() + 1);
            (arrival.opacity, arrival.rise_px)
        },
        Thing::TopLine,
    );
    tag(&ops, &mut parts, Part::Question);

    // The small pictures: the chosen one lit, the others a little dim.
    if let Some(small) = &input.small {
        for column in 0..3 {
            let place = layout.picture(column);
            let share = NOT_CHOSEN_DIM * (1.0 - lit_share(input, column));
            let room = (place.size.width, place.size.height);
            for op in small_picture(small, column, input, room, measure) {
                let op = match op {
                    DrawOp::Polygon {
                        points,
                        fill,
                        edge,
                        what,
                    } => DrawOp::Polygon {
                        points,
                        fill: mix(fill, colors.canvas.opacity(fill.a), share),
                        edge: edge.map(|edge| edge.opacity(edge.a * (1.0 - share))),
                        what,
                    },
                    DrawOp::Ring {
                        points,
                        width,
                        color,
                        what,
                    } => DrawOp::Ring {
                        points,
                        width,
                        color: mix(color, colors.canvas.opacity(color.a), share),
                        what,
                    },
                    other => other,
                };
                ops.push(moved(op, place.origin));
            }
            tag(&ops, &mut parts, Part::Picture(column));
        }
    }

    // Each way: its key, its words beside it, the line under them.
    let breath = breathing(t - BREATH_START + IDLE_START, rm);
    let key_arrival = |index: usize| {
        let arrival = key_drop(t - KEYS_START + PRESET_KEYS_START, index, rm);
        (arrival.opacity, arrival.drop_px)
    };
    let words_in = |index: usize| {
        if rm {
            1.0
        } else {
            crate::anim::ease_out_cubic(span(t, KEYS_START + KEY_STEP * index as f32 + 0.08, 0.26))
        }
    };
    for (column, &left) in layout.columns.iter().enumerate() {
        let key = WayKey::Choice(column);
        let (origin, right) = key_place(key, left, layout.key_y);
        ops.push(key_op(
            key,
            origin,
            column == input.chosen,
            input,
            key_arrival(column),
            (0.0, 0.0),
        ));
        tag(&ops, &mut parts, Part::Key(key));
        let words_x = right + WORDS_AFTER_KEY;
        let alpha = words_in(column);
        let words = [Piece::plain(CHOICES[column], colors.text, WORDS_SIZE).bold()];
        let laid = lay_out(&words, f32::MAX, WORDS_HEIGHT, measure);
        text_ops(
            &mut ops,
            &laid,
            &words,
            point(words_x, layout.key_y - WORDS_HEIGHT / 2.0),
            |_| (alpha, 0.0),
            Thing::TopLine,
        );
        tag(&ops, &mut parts, Part::Words(column));
        let line = match column {
            0 => input.minutes.map(|minutes| minutes_pieces(minutes, colors)),
            1 => input.changed.map(|files| changed_pieces(files, colors)),
            _ => None,
        };
        if column == 2 {
            let room = layout.columns[2] + layout.column_width - words_x;
            typed_line(
                &mut ops,
                &mut parts,
                input,
                point(words_x, layout.line_y),
                room,
                alpha,
                measure,
            );
        }
        if let Some(line) = line {
            let laid = lay_out(&line, f32::MAX, LINE_HEIGHT, measure);
            text_ops(
                &mut ops,
                &laid,
                &line,
                point(words_x, layout.line_y - LINE_HEIGHT / 2.0),
                |_| (alpha, 0.0),
                Thing::TopLine,
            );
            tag(&ops, &mut parts, Part::Line(column));
        }
        hits.push(WayHit {
            key,
            area: Bounds {
                origin: point(left, layout.picture_top),
                size: size(
                    layout.column_width,
                    layout.line_y + LINE_HEIGHT / 2.0 - layout.picture_top,
                ),
            },
        });
    }

    // The bottom row: Enter "go", Esc "just show me the map".
    let mut x = LEFT;
    for (number, (key, words)) in [(WayKey::Go, "go"), (WayKey::Map, "just show me the map")]
        .into_iter()
        .enumerate()
    {
        let main = key == WayKey::Go;
        let (origin, right) = key_place(key, x, layout.row_y);
        ops.push(key_op(
            key,
            origin,
            main,
            input,
            key_arrival(3 + number),
            (breath.lift_px, breath.brighten),
        ));
        tag(&ops, &mut parts, Part::Key(key));
        let weight = if main {
            FontWeight::BOLD
        } else {
            FontWeight::NORMAL
        };
        let words_x = right + WORDS_AFTER_KEY;
        let width = measure.width(words, ROW_WORDS_SIZE, weight, false);
        let alpha = words_in(3 + number);
        if alpha > 0.0 {
            ops.push(DrawOp::Text {
                text: words.to_string(),
                at: point(words_x, layout.row_y - ROW_WORDS_HEIGHT / 2.0),
                size: ROW_WORDS_SIZE,
                line_height: ROW_WORDS_HEIGHT,
                color: colors.text.opacity(alpha),
                weight,
                mono: false,
                halo: None,
                what: Thing::TopLine,
            });
        }
        tag(&ops, &mut parts, Part::RowWords(key));
        hits.push(WayHit {
            key,
            area: Bounds {
                origin: point(x, layout.row_y - 30.0),
                size: size(words_x + width - x, 60.0),
            },
        });
        x = words_x + width + ROW_GAP;
    }

    WaysFrame { ops, parts, hits }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use und_core::store::Store;
    use und_core::view::GraphIndex;
    use und_core::{scan, ScanOptions};

    use super::*;
    use crate::canvas::parts::sample;
    use crate::canvas::parts_svg::{fonts_folder, to_svg, FontMeasure};
    use crate::theme::ThemeTokens;

    /// The window of board C1 without its title bar.
    const ROOM: (f32, f32) = (1424.0, 838.0);

    struct Setup {
        picture: PartsPicture,
        colors: PartsColors,
        changed: Vec<Changed>,
        lit: Vec<Lit>,
    }

    fn setup() -> Setup {
        let (_, picture) = sample::picture("ways");
        let warning = picture.words.warning.as_ref().unwrap().spot.block;
        Setup {
            changed: vec![Changed::Slab(SlabRef {
                ground: warning.ground,
                slab: warning.slab,
            })],
            colors: PartsColors::of(&ThemeTokens::static_noir()),
            lit: picture
                .words
                .start
                .iter()
                .map(|spot| Lit::Block(spot.block))
                .collect(),
            picture,
        }
    }

    fn input<'a>(setup: &'a Setup, t: f32) -> WaysInput<'a> {
        WaysInput {
            small: Some(Small {
                picture: &setup.picture,
                changed: &setup.changed,
                lit: &setup.lit,
            }),
            minutes: Some(5),
            changed: Some(1),
            colors: &setup.colors,
            mode: ThemeMode::Dark,
            size: ROOM,
            t,
            reduce_motion: false,
            chosen: 0,
            was: None,
            press: None,
            typed: "",
            nothing_found: false,
        }
    }

    fn measure() -> FontMeasure {
        FontMeasure::new(&fonts_folder())
    }

    /// The texts of a part, in order, with where each run starts.
    fn texts(frame: &WaysFrame, part: Part) -> Vec<(String, Pt, f32, FontWeight, Hsla)> {
        frame
            .ops
            .iter()
            .zip(&frame.parts)
            .filter(|(_, p)| **p == part)
            .filter_map(|(op, _)| match op {
                DrawOp::Text {
                    text,
                    at,
                    size,
                    weight,
                    color,
                    ..
                } => Some((text.clone(), *at, *size, *weight, *color)),
                _ => None,
            })
            .collect()
    }

    fn said(frame: &WaysFrame, part: Part) -> String {
        texts(frame, part)
            .into_iter()
            .map(|(text, ..)| text)
            .collect::<Vec<_>>()
            .join(" ")
    }

    fn key_of(frame: &WaysFrame, key: WayKey) -> (Pt, &'static str, KeyState) {
        frame
            .ops
            .iter()
            .zip(&frame.parts)
            .find_map(|(op, part)| match (op, part) {
                (
                    DrawOp::Key {
                        origin,
                        label,
                        state,
                        ..
                    },
                    Part::Key(k),
                ) if *k == key => Some((*origin, *label, *state)),
                _ => None,
            })
            .expect("the key is drawn")
    }

    #[test]
    fn the_columns_share_one_grid_with_equal_gaps_and_shared_baselines() {
        let setup = setup();
        let frame = build_ways_in(&input(&setup, 6.0), &measure());
        let layout = Layout::of(ROOM);
        // Equal widths and equal gaps, and the same room at both sides.
        let gaps: Vec<f32> = layout
            .columns
            .windows(2)
            .map(|pair| pair[1] - pair[0] - layout.column_width)
            .collect();
        assert!((gaps[0] - gaps[1]).abs() < 0.01, "{gaps:?}");
        let right = ROOM.0 - (layout.columns[2] + layout.column_width);
        assert!((right - layout.columns[0]).abs() < 0.01);

        let keys: Vec<(Pt, &str, KeyState)> = (0..3)
            .map(|way| key_of(&frame, WayKey::Choice(way)))
            .collect();
        let words: Vec<_> = (0..3).map(|way| texts(&frame, Part::Words(way))).collect();
        for way in 0..3 {
            // The key's left corner is the column's left edge.
            let left = keys[way].0.x - KEY_DEPTH * 0.866;
            assert!((left - layout.columns[way]).abs() < 0.01, "way {way}");
            // The words start the same distance right of their key.
            let words_from_key = words[way][0].1.x - keys[way].0.x;
            let first = words[0][0].1.x - keys[0].0.x;
            assert!((words_from_key - first).abs() < 0.01, "way {way}");
        }
        // One baseline for the keys, one for the words, one for the lines.
        for way in 1..3 {
            assert_eq!(keys[way].0.y, keys[0].0.y, "key {way}");
            assert_eq!(words[way][0].1.y, words[0][0].1.y, "words {way}");
            assert_eq!(words[way][0].2, WORDS_SIZE);
        }
        let lines = [texts(&frame, Part::Line(0)), texts(&frame, Part::Line(1))];
        assert_eq!(lines[0][0].1.y, lines[1][0].1.y, "the lines");
        assert_eq!(
            lines[0][0].1.x, words[0][0].1.x,
            "a line starts under its words"
        );
        assert_eq!(lines[1][0].1.x, words[1][0].1.x);
        // The bottom row: Enter and Esc on one baseline, at the left edge.
        let (go, map) = (key_of(&frame, WayKey::Go), key_of(&frame, WayKey::Map));
        let middle = |(origin, label, _): (Pt, &str, KeyState)| {
            origin.y + ((key_width(label) + KEY_DEPTH) / 2.0 - BASE_HEIGHT - CAP_BOX_HEIGHT) / 2.0
        };
        assert_eq!(middle(go), middle(map));
        assert_eq!(middle(go), layout.row_y);
        assert_eq!(middle(keys[0]), layout.key_y);
        assert!((go.0.x - KEY_DEPTH * 0.866 - LEFT).abs() < 0.01);
        let question = texts(&frame, Part::Question);
        assert_eq!(question[0].1.x, LEFT);
        // The columns stand between the question and the bottom row.
        assert!(layout.picture_top > TITLE_TOP + TITLE_HEIGHT);
        assert!(layout.line_y + LINE_HEIGHT < layout.row_y - KEY_DEPTH * 0.5);
    }

    #[test]
    fn the_screen_says_the_question_the_three_ways_and_their_lines() {
        let setup = setup();
        let frame = build_ways_in(&input(&setup, 6.0), &measure());
        assert_eq!(said(&frame, Part::Question), "what did you come for?");
        for (way, words) in CHOICES.iter().enumerate() {
            assert_eq!(&said(&frame, Part::Words(way)), words);
            assert!(texts(&frame, Part::Words(way))
                .iter()
                .all(|(_, _, _, weight, _)| *weight == FontWeight::BOLD));
        }
        assert_eq!(said(&frame, Part::Line(0)), "about 5 minutes");
        // The number is bold, the rest is not.
        let minutes = texts(&frame, Part::Line(0));
        assert_eq!(minutes[1].0, "5");
        assert_eq!(minutes[1].3, FontWeight::BOLD);
        assert_eq!(minutes[0].3, FontWeight::NORMAL);
        assert_eq!(
            said(&frame, Part::Line(1)),
            "1 file changed since you last looked"
        );
        let changed = texts(&frame, Part::Line(1));
        assert_eq!(changed[0].3, FontWeight::BOLD);
        assert!(changed
            .iter()
            .all(|(.., color)| *color == setup.colors.warning));
        assert!(
            texts(&frame, Part::Line(2)).is_empty(),
            "way 3 has no line yet"
        );
        assert_eq!(said(&frame, Part::RowWords(WayKey::Go)), "go");
        assert_eq!(
            said(&frame, Part::RowWords(WayKey::Map)),
            "just show me the map"
        );

        // Nothing changed: the normal color. More than one: "files".
        let mut quiet = input(&setup, 6.0);
        quiet.changed = Some(0);
        quiet.minutes = None;
        let frame = build_ways_in(&quiet, &measure());
        assert_eq!(
            said(&frame, Part::Line(1)),
            "nothing changed since you last looked"
        );
        assert!(texts(&frame, Part::Line(1))
            .iter()
            .all(|(.., color)| *color == setup.colors.text));
        assert!(texts(&frame, Part::Line(0)).is_empty(), "no honest number");
        quiet.changed = Some(3);
        let frame = build_ways_in(&quiet, &measure());
        assert_eq!(
            said(&frame, Part::Line(1)),
            "3 files changed since you last looked"
        );
    }

    #[test]
    fn each_key_shows_once_and_the_chosen_way_has_the_main_key() {
        let setup = setup();
        let mut now = input(&setup, 6.0);
        now.chosen = 1;
        let frame = build_ways_in(&now, &measure());
        let labels: Vec<&str> = frame
            .ops
            .iter()
            .filter_map(|op| match op {
                DrawOp::Key { label, .. } => Some(*label),
                _ => None,
            })
            .collect();
        assert_eq!(labels, ["1", "2", "3", "Enter", "Esc"]);
        assert!(!key_of(&frame, WayKey::Choice(0)).2.main);
        assert!(key_of(&frame, WayKey::Choice(1)).2.main);
        assert!(key_of(&frame, WayKey::Go).2.main);
        assert!(!key_of(&frame, WayKey::Map).2.main);
        // No words on the small pictures.
        assert!(frame
            .ops
            .iter()
            .zip(&frame.parts)
            .all(|(op, part)| !matches!((op, part), (DrawOp::Text { .. }, Part::Picture(_)))));
        // Each column, the Enter row and the Esc row can be clicked.
        let keys: Vec<WayKey> = frame.hits.iter().map(|hit| hit.key).collect();
        assert_eq!(
            keys,
            [
                WayKey::Choice(0),
                WayKey::Choice(1),
                WayKey::Choice(2),
                WayKey::Go,
                WayKey::Map
            ]
        );
    }

    fn polygons(frame: &WaysFrame, column: usize) -> Vec<(Thing, Hsla)> {
        frame
            .ops
            .iter()
            .zip(&frame.parts)
            .filter(|(_, part)| **part == Part::Picture(column))
            .filter_map(|(op, _)| match op {
                DrawOp::Polygon { what, fill, .. } => Some((*what, *fill)),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn the_small_pictures_are_lit_dim_outlined_and_lit_in_one_block() {
        let setup = setup();
        let frame = build_ways_in(&input(&setup, 6.0), &measure());
        let lit = setup.picture.words.start.as_ref().unwrap().block;
        let (first, second, third) = (
            polygons(&frame, 0),
            polygons(&frame, 1),
            polygons(&frame, 2),
        );
        assert!(!first.is_empty());
        assert_eq!(first.len(), second.len());
        assert_eq!(first.len(), third.len());
        // Way 1 has the colors of the picture: its blocks are blue.
        let block_color = |list: &[(Thing, Hsla)], at: BlockRef| {
            list.iter()
                .find(|(what, _)| *what == Thing::Block(at))
                .map(|(_, fill)| *fill)
                .unwrap()
        };
        assert!(block_color(&first, lit).s > 0.2);
        // Way 2: dim, with the changed file outlined in the warning color.
        assert!(block_color(&second, lit).l < block_color(&first, lit).l);
        let rings = frame
            .ops
            .iter()
            .zip(&frame.parts)
            .filter(|(op, part)| **part == Part::Picture(1) && matches!(op, DrawOp::Ring { .. }))
            .count();
        assert_eq!(rings, 2, "one changed file: its outline and its top");
        // Way 3: dim but for the start block, in the accent's hue.
        let accent = setup.colors.accent;
        let lit_fill = block_color(&third, lit);
        assert!(
            (lit_fill.h - accent.h).abs() < 0.05,
            "{lit_fill:?} {accent:?}"
        );
        let other = third
            .iter()
            .find(|(what, _)| matches!(what, Thing::Block(at) if *at != lit))
            .unwrap()
            .1;
        assert!(other.l < lit_fill.l * 0.5, "the other blocks are dim");
    }

    #[test]
    fn the_chosen_picture_is_lit_and_the_others_a_little_dim() {
        let setup = setup();
        let mut now = input(&setup, 6.0);
        let first = build_ways_in(&now, &measure());
        now.chosen = 1;
        now.was = Some((0, 5.0));
        let second = build_ways_in(&now, &measure());
        let ground = |frame: &WaysFrame, column: usize| polygons(frame, column)[0].1;
        assert!(ground(&first, 0).l > ground(&second, 0).l, "way 1 dims");
        assert!(ground(&second, 1).l > ground(&first, 1).l, "way 2 lights");
    }

    #[test]
    fn with_less_motion_all_is_there_at_once_and_the_key_stays_still() {
        let setup = setup();
        let mut now = input(&setup, 0.0);
        let arriving = build_ways_in(&now, &measure());
        assert!(
            texts(&arriving, Part::Words(0)).is_empty(),
            "words arrive later"
        );
        now.reduce_motion = true;
        let still = build_ways_in(&now, &measure());
        assert_eq!(said(&still, Part::Words(0)), CHOICES[0]);
        assert!(texts(&still, Part::Question)
            .iter()
            .all(|(.., color)| color.a == 1.0));
        now.t = 9.0;
        let later = build_ways_in(&now, &measure());
        assert_eq!(key_of(&later, WayKey::Go).2.lift, 0.0, "no breath");
        // With motion the main key breathes.
        now.reduce_motion = false;
        let lifts: Vec<f32> = [9.0, 9.6, 10.2]
            .iter()
            .map(|&t| {
                now.t = t;
                key_of(&build_ways_in(&now, &measure()), WayKey::Go).2.lift
            })
            .collect();
        assert!(lifts.iter().any(|lift| *lift > 0.0), "{lifts:?}");
    }

    #[test]
    fn a_pressed_key_goes_down() {
        let setup = setup();
        let mut now = input(&setup, 6.0);
        now.press = Some((WayKey::Choice(2), 0.09));
        let frame = build_ways_in(&now, &measure());
        assert!(key_of(&frame, WayKey::Choice(2)).2.pressed > 0.9);
        assert_eq!(key_of(&frame, WayKey::Choice(0)).2.pressed, 0.0);
    }

    #[test]
    fn way_one_takes_twenty_seconds_a_stop_in_whole_minutes() {
        assert_eq!(minutes_for(0), 1);
        assert_eq!(minutes_for(3), 1);
        assert_eq!(minutes_for(4), 2);
        assert_eq!(minutes_for(15), 5);
        assert_eq!(minutes_for(16), 6);
    }

    /// Writes the check pictures of the screen.
    /// `UND_WAYS_PROJECT=<project folder> UND_WAYS_OUT=<folder> cargo test
    /// -p und-app-gpui ways_in_svg -- --ignored`; without
    /// `UND_WAYS_PROJECT` it draws the sample of the tests.
    #[test]
    #[ignore]
    fn ways_in_svg_writes_the_check_pictures() {
        let Ok(out) = std::env::var("UND_WAYS_OUT") else {
            eprintln!("UND_WAYS_OUT is not set: nothing to write");
            return;
        };
        let out = PathBuf::from(out);
        std::fs::create_dir_all(&out).unwrap();
        let root = match std::env::var("UND_WAYS_PROJECT") {
            Ok(project) => PathBuf::from(project),
            Err(_) => {
                let root = out.join("sample");
                sample::write(&root);
                root
            }
        };
        let report = scan(&ScanOptions {
            root: root.clone(),
            db_path: Some(out.join("graph.db")),
            force: true,
        })
        .expect("the project scans");
        let store = Store::open(&report.db_path).unwrap();
        let index = GraphIndex::new(store.load_graph().unwrap());
        let picture =
            PartsPicture::from_store(&index, &store, "project", &root).expect("the project fits");
        let warning = picture.words.warning.as_ref().map(|w| w.spot.block);
        let start = picture.words.start.as_ref().map(|spot| spot.block);
        // One changed file: the one whose request has no route, else the
        // first slab of the web app.
        let changed_slab = warning.or(start).map(|at| SlabRef {
            ground: at.ground,
            slab: at.slab,
        });
        let typed = "make delete really delete";
        let found = und_core::find_words::find(&index, &picture.requests, typed);
        let found_lit = lit_of(&picture, &index, &found);
        let mut setup = Setup {
            changed: changed_slab.into_iter().map(Changed::Slab).collect(),
            colors: PartsColors::of(&ThemeTokens::static_noir()),
            lit: picture
                .words
                .start
                .iter()
                .map(|spot| Lit::Block(spot.block))
                .collect(),
            picture,
        };
        let stops: usize = setup
            .picture
            .ways
            .iter()
            .flatten()
            .map(|way| way.stops.len())
            .sum();
        let fonts = fonts_folder();
        let measure = FontMeasure::new(&fonts);
        // Name, time, the chosen way, the one before, a key going down.
        type Moment = (
            &'static str,
            f32,
            usize,
            Option<(usize, f32)>,
            Option<(WayKey, f32)>,
        );
        let moments: [Moment; 5] = [
            ("arriving", 0.7, 0, None, None),
            ("keys-arrive", 1.3, 0, None, None),
            ("idle", 6.0, 0, None, None),
            ("second-chosen", 6.0, 1, Some((0, 0.1)), None),
            (
                "third-pressed",
                6.0,
                2,
                Some((0, 5.0)),
                Some((WayKey::Choice(2), 0.09)),
            ),
        ];
        for (name, t, chosen, was, press) in moments {
            let mut now = input(&setup, t);
            now.minutes = Some(minutes_for(stops));
            now.chosen = chosen;
            now.was = was;
            now.press = press;
            let frame = build_ways_in(&now, &measure);
            let svg = to_svg(&frame.ops, ROOM.0, ROOM.1, setup.colors.canvas, &fonts);
            std::fs::write(out.join(format!("{name}.svg")), svg).unwrap();
        }
        // Way 3 while words are typed: what matches is lit. Then words
        // that match nothing.
        setup.lit = found_lit;
        for (name, typed, nothing) in [
            ("typing", typed, false),
            ("nothing-found", "make the colors brighter", true),
        ] {
            if nothing {
                setup.lit.clear();
            }
            let mut now = input(&setup, 5.5);
            now.minutes = Some(minutes_for(stops));
            now.chosen = 2;
            now.was = Some((0, 5.0));
            now.typed = typed;
            now.nothing_found = nothing;
            let frame = build_ways_in(&now, &measure);
            let svg = to_svg(&frame.ops, ROOM.0, ROOM.1, setup.colors.canvas, &fonts);
            std::fs::write(out.join(format!("{name}.svg")), svg).unwrap();
        }
        // After Enter: the picture with the places lit and numbered.
        let places = crate::canvas::parts_found::places_of(&setup.picture.scene, &index, &found);
        let state = crate::canvas::parts_found::FoundState {
            typed: typed.to_string(),
            places,
            chosen: 0,
            pinned: false,
        };
        let now = crate::canvas::parts::ModeNow {
            found: Some(std::rc::Rc::new(state)),
            ..Default::default()
        };
        let frame = crate::canvas::parts_frame::build_frame(
            &crate::canvas::parts_frame::FrameInput {
                scene: &setup.picture.scene,
                words: &setup.picture.words,
                camera: crate::canvas::parts_frame::FIRST_CAMERA,
                colors: &setup.colors,
                size: ROOM,
                t: 30.0,
                reduce_motion: true,
                pointer: None,
                press: None,
                follow: [None; 3],
                mode: now.with(&setup.picture, ROOM.0, true),
            },
            &measure,
        );
        let svg = to_svg(&frame.ops, ROOM.0, ROOM.1, setup.colors.canvas, &fonts);
        std::fs::write(out.join("found.svg"), svg).unwrap();
    }

    /// A clip of the first screen, as SVG frames at 30 a second in
    /// `UND_WAYS_OUT/frames`: the question arrives, the right arrow goes
    /// from way 1 to way 3, "make delete really delete" is typed letter by
    /// letter while the small picture lights what matches, Enter goes
    /// down, and the picture with the found places builds and holds.
    #[test]
    #[ignore]
    fn ways_svg_writes_the_clip() {
        use crate::canvas::parts::{ModeNow, PRESS_DOWN};
        use crate::canvas::parts_found::{places_of, FoundState};
        use crate::canvas::parts_frame::{build_frame, FrameInput, FIRST_CAMERA};
        use und_core::find_words::{find, words_to_match};

        let Ok(out) = std::env::var("UND_WAYS_OUT") else {
            eprintln!("UND_WAYS_OUT is not set: nothing to write");
            return;
        };
        let out = PathBuf::from(out);
        let frames = out.join("frames");
        let _ = std::fs::remove_dir_all(&frames);
        std::fs::create_dir_all(&frames).unwrap();
        let root = match std::env::var("UND_WAYS_PROJECT") {
            Ok(project) => PathBuf::from(project),
            Err(_) => {
                let root = out.join("sample");
                sample::write(&root);
                root
            }
        };
        let report = scan(&ScanOptions {
            root: root.clone(),
            db_path: Some(out.join("graph.db")),
            force: true,
        })
        .expect("the project scans");
        let store = Store::open(&report.db_path).unwrap();
        let index = GraphIndex::new(store.load_graph().unwrap());
        let picture =
            PartsPicture::from_store(&index, &store, "project", &root).expect("the project fits");
        let colors = PartsColors::of(&ThemeTokens::static_noir());
        let fonts = fonts_folder();
        let measure = FontMeasure::new(&fonts);
        let stops: usize = picture
            .ways
            .iter()
            .flatten()
            .map(|way| way.stops.len())
            .sum();
        let start: Vec<Lit> = picture
            .words
            .start
            .iter()
            .map(|spot| Lit::Block(spot.block))
            .collect();
        let warning = picture.words.warning.as_ref().map(|w| w.spot.block);
        let changed: Vec<Changed> = warning
            .map(|at| {
                Changed::Slab(SlabRef {
                    ground: at.ground,
                    slab: at.slab,
                })
            })
            .into_iter()
            .collect();

        const FPS: f32 = 30.0;
        const TYPED: &str = "make delete really delete";
        let rights = [2.7_f32, 3.3];
        let typing_from = 3.9_f32;
        let letter = 0.06_f32;
        let enter_at = typing_from + letter * TYPED.len() as f32 + 0.7;
        let found_at = enter_at + PRESS_DOWN.as_secs_f32();
        // The found picture builds in about 3.5 s, then holds 2 s.
        let total = ((found_at + 5.5) * FPS) as usize;

        for i in 0..total {
            let t = i as f32 / FPS;
            let svg = if t < found_at {
                let chosen = rights.iter().filter(|&&at| t >= at).count();
                let was = rights
                    .iter()
                    .rposition(|&at| t >= at)
                    .map(|k| (k, t - rights[k]));
                let letters = if t < typing_from {
                    0
                } else {
                    (((t - typing_from) / letter) as usize + 1).min(TYPED.len())
                };
                let typed = &TYPED[..letters];
                let found = find(&index, &picture.requests, typed);
                let nothing_found = found.is_empty() && !words_to_match(typed).is_empty();
                let lit = if typed.trim().is_empty() {
                    start.clone()
                } else {
                    lit_of(&picture, &index, &found)
                };
                let input = WaysInput {
                    small: Some(Small {
                        picture: &picture,
                        changed: &changed,
                        lit: &lit,
                    }),
                    minutes: Some(minutes_for(stops)),
                    changed: Some(changed.len()),
                    colors: &colors,
                    mode: ThemeMode::Dark,
                    size: ROOM,
                    t,
                    reduce_motion: false,
                    chosen,
                    was,
                    press: (t >= enter_at).then_some((WayKey::Go, t - enter_at)),
                    typed,
                    nothing_found,
                };
                let frame = build_ways_in(&input, &measure);
                to_svg(&frame.ops, ROOM.0, ROOM.1, colors.canvas, &fonts)
            } else {
                let found = find(&index, &picture.requests, TYPED);
                let state = FoundState {
                    typed: TYPED.to_string(),
                    places: places_of(&picture.scene, &index, &found),
                    chosen: 0,
                    pinned: false,
                };
                let now = ModeNow {
                    found: Some(std::rc::Rc::new(state)),
                    ..ModeNow::default()
                };
                let frame = build_frame(
                    &FrameInput {
                        scene: &picture.scene,
                        words: &picture.words,
                        camera: FIRST_CAMERA,
                        colors: &colors,
                        size: ROOM,
                        t: t - found_at,
                        reduce_motion: false,
                        pointer: None,
                        press: None,
                        follow: [None; 3],
                        mode: now.with(&picture, ROOM.0, false),
                    },
                    &measure,
                );
                to_svg(&frame.ops, ROOM.0, ROOM.1, colors.canvas, &fonts)
            };
            std::fs::write(frames.join(format!("f{i:04}.svg")), svg).unwrap();
        }
    }

    #[test]
    fn the_line_of_way_3_shows_the_typing_and_says_when_nothing_matches() {
        let setup = setup();
        let measure = FontMeasure::new(&fonts_folder());
        let line = |input: &WaysInput| {
            let frame = build_ways_in(input, &measure);
            let parts: Vec<Part> = frame.parts.clone();
            (frame, parts)
        };
        // Way 1 chosen and nothing typed: no line, no caret.
        let mut now = input(&setup, 30.0);
        now.reduce_motion = true;
        let (_, parts) = line(&now);
        assert!(!parts.contains(&Part::Caret));
        assert!(!parts.contains(&Part::Line(2)));
        // Way 3 chosen: the caret waits at the start of the line.
        now.chosen = 2;
        let (frame, parts) = line(&now);
        let caret = parts.iter().position(|part| *part == Part::Caret).unwrap();
        let DrawOp::Rect { bounds, .. } = &frame.ops[caret] else {
            panic!("the caret is a bar");
        };
        let words = parts
            .iter()
            .position(|part| *part == Part::Words(2))
            .unwrap();
        let DrawOp::Text { at, .. } = &frame.ops[words] else {
            panic!("words are text");
        };
        assert_eq!(bounds.origin.x, at.x, "the line starts under the words");
        // Typed words, the caret after them.
        now.typed = "make delete really delete";
        let (frame, parts) = line(&now);
        let typed = parts
            .iter()
            .position(|part| *part == Part::Line(2))
            .unwrap();
        let DrawOp::Text { text, .. } = &frame.ops[typed] else {
            panic!("the typed words are text");
        };
        assert_eq!(text, "make delete really delete");
        let caret = parts.iter().position(|part| *part == Part::Caret).unwrap();
        let DrawOp::Rect { bounds: after, .. } = &frame.ops[caret] else {
            panic!("the caret is a bar");
        };
        assert!(after.origin.x > bounds.origin.x + 100.0);
        assert!(!parts.contains(&Part::NothingFound));
        // A long line shows its end, inside its column.
        let long = "make the button that deletes a scan really delete it from the disk";
        now.typed = long;
        let (frame, parts) = line(&now);
        let typed = parts
            .iter()
            .position(|part| *part == Part::Line(2))
            .unwrap();
        let DrawOp::Text { text, .. } = &frame.ops[typed] else {
            panic!("the typed words are text");
        };
        assert!(long.ends_with(text.as_str()) && text.len() < long.len());
        let layout = Layout::of(ROOM);
        let caret = parts.iter().position(|part| *part == Part::Caret).unwrap();
        let DrawOp::Rect { bounds: end, .. } = &frame.ops[caret] else {
            panic!("the caret is a bar");
        };
        assert!(end.origin.x <= layout.columns[2] + layout.column_width);
        // Words that match nothing: one plain sentence under the line.
        now.typed = "make the colors brighter";
        now.nothing_found = true;
        let (frame, parts) = line(&now);
        let said = parts
            .iter()
            .position(|part| *part == Part::NothingFound)
            .unwrap();
        let DrawOp::Text { text, color, .. } = &frame.ops[said] else {
            panic!("the sentence is text");
        };
        assert_eq!(text, NOTHING_FOUND);
        assert_eq!(*color, setup.colors.text);
    }
}
