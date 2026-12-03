//! Round 7 of issue #311: buttons made of the picture's own material.
//! Each action is a low slab seen at the picture's own angle, with the same
//! faces, the same shades, the same 1 px edge as the picture's blocks. The
//! mark or the word is printed on the top face, sheared with it (the glyph
//! outlines of `draw/key.rs`; marks are polygons on the same grid).
//!
//! - `R1` slabs in the picture: one low slab for each action, next to the
//!   feature's name. The main one is lit like a chosen block.
//! - `R2` a ledge: the actions are raised tiles on one low shared slab.
//!
//! Point: the slab rises 2.5 px and its top brightens. Press: it sinks flush
//! and comes back (`slab_sink`). Cannot do: an empty outline on the floor.
//! No glow, no blur, no rings.
//!
//! `UND_PARTS_OUT=<folder> UND_PARTS_VARIANTS=12 cargo test -p
//! und-app-gpui parts_svg_writes_the_round7_clips -- --ignored`

use std::collections::HashMap;
use std::fmt::Write as _;
use std::path::PathBuf;

use gpui::{point, Hsla};

use super::round3::{rgba, smooth, ARROW, FPS, HAND, SLOW, TOTAL_S};
use super::round5_marks::{self, Mark, Shape};
use super::tests::{take_actions, RowAction};
use super::{fonts_folder, to_svg, FontMeasure};
use crate::anim::button::{
    cannot_dip, cannot_shake_dx, slab_sink, ButtonEvent, ButtonLook, ButtonTracker,
};
use crate::canvas::draw::key::{glyph, label_outline, Face};
use crate::canvas::draw::shape::Pt;
use crate::canvas::parts_frame::{
    brighten, build_frame, mix, ActionKey, FrameInput, FrameView, PartsColors, FIRST_CAMERA,
};
use crate::theme::ThemeTokens;

/// The picture's scale on the screen of the feature row (measured). The
/// slabs keep this size in every scene, as buttons should.
const UI_SCALE: f32 = 0.85;
/// A chosen block mixes this far toward white (`LIT_BRIGHTEN` of the frame).
const LIT_BRIGHTEN: f32 = 0.22;
/// Letter size in picture units, the depth of every top face, and the room
/// around a printed word along the baseline.
const PRINT: f32 = 13.5;
const DEPTH: f32 = 30.0;
const PAD_X: f32 = 6.0;
/// One grid unit of a mark, in picture units (the mark is 8 units square).
const MARK_UNIT: f32 = 3.3;
/// How high the slab rises on point, in px.
const RISE: f32 = 2.5;
/// The slab's height is this share of the lowest block's height.
const SLAB_SHARE: f32 = 1.0 / 3.0;
/// Space between two slabs of look `R1` on screen, and room around the
/// tiles of the ledge of look `R2`, in picture units.
const GAP_PX: f32 = 12.0;
const TILE_GAP: f32 = 5.0;
const LEDGE_PAD: f32 = 5.0;
const KEY: f32 = 11.0;
const KEY_RISE: f32 = 7.0;
/// What a flush slab still shows of itself, in px.
const FLUSH: f32 = 0.4;

fn mark_of(key: ActionKey) -> Option<&'static Mark> {
    match key {
        ActionKey::Rename => Some(round5_marks::by_id("R2")),
        ActionKey::Hide => Some(round5_marks::by_id("H3")),
        ActionKey::Next | ActionKey::NextRequest => Some(round5_marks::by_id("N1")),
        ActionKey::Back => Some(round5_marks::by_id("B1")),
        _ => None,
    }
}

fn words_of(key: ActionKey, long: &str) -> String {
    match key {
        ActionKey::WalkThis | ActionKey::Walk => "how it works".to_string(),
        ActionKey::Main | ActionKey::FollowThis => "follow".to_string(),
        ActionKey::Exact => "exact picture".to_string(),
        ActionKey::GotIt => "got it".to_string(),
        _ => long.to_string(),
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Scene {
    Feature,
    Follow,
}

impl Scene {
    fn can(self, key: ActionKey) -> bool {
        match self {
            Scene::Feature => key != ActionKey::Hide,
            Scene::Follow => key != ActionKey::Back,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Scene::Feature => "F",
            Scene::Follow => "W",
        }
    }
}

/// How the picture's ground axes and its up axis land on screen, for one
/// picture unit (as `FrameView::at` with the scale taken out).
#[derive(Clone, Copy, Debug)]
struct Geo {
    ax: Pt,
    az: Pt,
    up: Pt,
    low_x: bool,
    low_z: bool,
    scale: f32,
}

impl Geo {
    fn of(view: &FrameView) -> Self {
        let zero = view.at(0.0, 0.0, 0.0);
        let unit = |x: f32, y: f32, z: f32| {
            let p = view.at(x, y, z);
            point((p.x - zero.x) / view.scale, (p.y - zero.y) / view.scale)
        };
        Geo {
            ax: unit(1.0, 0.0, 0.0),
            az: unit(0.0, 0.0, 1.0),
            up: unit(0.0, 1.0, 0.0),
            low_x: view.projection.sees_low_x(),
            low_z: view.projection.sees_low_z(),
            scale: UI_SCALE,
        }
    }

    /// The screen point of picture point (`x`, `y` up, `z`) from `o`.
    fn p(&self, o: Pt, x: f32, y: f32, z: f32) -> Pt {
        point(
            o.x + self.ax.x * x + self.az.x * z + self.up.x * y,
            o.y + self.ax.y * x + self.az.y * z + self.up.y * y,
        )
    }

    /// The faces of the box with its corner at (`x0`, `y0`, `z0`), sized
    /// (`w`, `h`, `d`), in the picture's own order: the side across x, the
    /// side across z, the top.
    fn boxed(&self, o: Pt, at: [f32; 3], size: [f32; 3]) -> [(Face, Vec<Pt>); 3] {
        let [x0, y0, z0] = at;
        let (x1, y1, z1) = (x0 + size[0], y0 + size[1], z0 + size[2]);
        let p = |x, y, z| self.p(o, x, y, z);
        let side_x = if self.low_x { x0 } else { x1 };
        let side_z = if self.low_z { z0 } else { z1 };
        [
            (
                Face::XSide,
                vec![
                    p(side_x, y1, z0),
                    p(side_x, y1, z1),
                    p(side_x, y0, z1),
                    p(side_x, y0, z0),
                ],
            ),
            (
                Face::YSide,
                vec![
                    p(x0, y1, side_z),
                    p(x1, y1, side_z),
                    p(x1, y0, side_z),
                    p(x0, y0, side_z),
                ],
            ),
            (
                Face::Top,
                vec![p(x0, y1, z0), p(x1, y1, z0), p(x1, y1, z1), p(x0, y1, z1)],
            ),
        ]
    }

    /// The height of the lowest block of the picture, in picture units
    /// that `Geo::p` takes (26 scene units at the picture's scale).
    fn slab_h(&self) -> f32 {
        26.0 * self.scale * SLAB_SHARE
    }
}

fn path_of(shapes: &[Vec<Pt>]) -> String {
    let mut d = String::new();
    for ring in shapes {
        for (i, p) in ring.iter().enumerate() {
            let _ = write!(
                d,
                "{}{:.2} {:.2} ",
                if i == 0 { "M" } else { "L" },
                p.x,
                p.y
            );
        }
        d.push('Z');
        d.push(' ');
    }
    d
}

/// One printed thing on a top face: a word or a mark, as rings in picture
/// units (x along the baseline, z toward the near edge).
fn print_rings(item: &Item) -> Vec<(Vec<Pt>, Vec<Vec<Pt>>)> {
    match item.mark {
        Some(mark) => {
            // Marks keep their grid orientation on the face: the pencil
            // stands upright on screen, point down (a quarter turn lays it
            // flat along the row and reads worse).
            let turn = false;
            let at = |u: i32, v: i32| {
                let (u, v) = if turn { (8 - v, u) } else { (u, v) };
                point(
                    item.w / 2.0 + (u as f32 - 4.0) * MARK_UNIT,
                    item.d / 2.0 - (v as f32 - 4.0) * MARK_UNIT,
                )
            };
            mark.shapes
                .iter()
                .map(|shape| match shape {
                    Shape::Rect(x, y, w, h) => (
                        vec![at(*x, *y), at(x + w, *y), at(x + w, y + h), at(*x, y + h)],
                        Vec::new(),
                    ),
                    Shape::Poly(points) => {
                        (points.iter().map(|(u, v)| at(*u, *v)).collect(), Vec::new())
                    }
                })
                .collect()
        }
        None => {
            // The letters stand toward larger z at this angle (the glyph
            // outlines put their tops toward smaller y), so flip z.
            let flip = |ring: Vec<Pt>| -> Vec<Pt> {
                ring.into_iter().map(|p| point(p.x, item.d - p.y)).collect()
            };
            label_outline(&item.words, PRINT, item.w / 2.0, item.d / 2.0)
                .into_iter()
                .map(|s| (flip(s.outer), s.holes.into_iter().map(flip).collect()))
                .collect()
        }
    }
}

/// How long a word is along the baseline, in picture units.
fn word_len(words: &str) -> f32 {
    let fallback = 600.0;
    words
        .chars()
        .map(|ch| glyph(ch).map_or(fallback, |g| g.advance))
        .sum::<f32>()
        * PRINT
        / 1000.0
}

#[derive(Clone, Debug)]
struct Item {
    key: ActionKey,
    words: String,
    mark: Option<&'static Mark>,
    main: bool,
    can: bool,
    /// The footprint, in picture units.
    w: f32,
    d: f32,
    /// Where the footprint's corner (x 0, z 0) lands on screen, and where
    /// the row lands vertically.
    o: Pt,
    /// On look `R2`, where along x the tile starts on the ledge.
    at_x: f32,
}

#[derive(Clone, Debug)]
struct Ledge {
    o: Pt,
    w: f32,
    d: f32,
}

/// The screen box of a footprint seen from `o`, with room for its height.
fn bounds_of(geo: &Geo, o: Pt, at: [f32; 2], size: [f32; 2], high: f32) -> (f32, f32, f32, f32) {
    let corners = [
        geo.p(o, at[0], 0.0, at[1]),
        geo.p(o, at[0] + size[0], 0.0, at[1]),
        geo.p(o, at[0] + size[0], 0.0, at[1] + size[1]),
        geo.p(o, at[0], 0.0, at[1] + size[1]),
    ];
    let lo_x = corners.iter().map(|c| c.x).fold(f32::MAX, f32::min);
    let hi_x = corners.iter().map(|c| c.x).fold(f32::MIN, f32::max);
    let lo_y = corners.iter().map(|c| c.y).fold(f32::MAX, f32::min);
    let hi_y = corners.iter().map(|c| c.y).fold(f32::MIN, f32::max);
    (lo_x, lo_y + geo.up.y * high, hi_x, hi_y)
}

impl Item {
    fn footprint(&self, geo: &Geo, high: f32) -> (f32, f32, f32, f32) {
        bounds_of(geo, self.o, [self.at_x, 0.0], [self.w, self.d], high)
    }

    /// Where a click counts: the whole slab, a little wider.
    fn hit(&self, geo: &Geo) -> (f32, f32, f32, f32) {
        let (x0, y0, x1, y1) = self.footprint(geo, geo.slab_h() * 2.0);
        (x0 - 3.0, y0 - 3.0, x1 + 3.0, y1 + 3.0)
    }

    /// Where the pointer aims: the middle of the top face, a little off.
    fn aim(&self, geo: &Geo) -> Pt {
        let c = geo.p(self.o, self.at_x + self.w / 2.0, geo.slab_h(), self.d / 2.0);
        point(c.x + 8.0, c.y + 6.0)
    }
}

fn layout(look: char, actions: &[RowAction], geo: &Geo) -> (Vec<Item>, Vec<Ledge>) {
    let mut rows: Vec<f32> = Vec::new();
    for action in actions {
        if !rows.iter().any(|m| (m - action.middle).abs() < 1.0) {
            rows.push(action.middle);
        }
    }
    let (mut items, mut ledges) = (Vec::new(), Vec::new());
    for middle in rows {
        let mut row: Vec<&RowAction> = actions
            .iter()
            .filter(|a| (a.middle - middle).abs() < 1.0)
            .collect();
        row.sort_by_key(|a| a.key != ActionKey::Back);
        let left = row.iter().map(|a| a.left).fold(f32::MAX, f32::min).round();
        let mut row_items: Vec<Item> = row
            .iter()
            .map(|action| {
                let mark = mark_of(action.key);
                let words = words_of(action.key, &action.words);
                let (w, d) = match mark {
                    Some(_) => (DEPTH, DEPTH),
                    None => (word_len(&words) + 2.0 * PAD_X, DEPTH),
                };
                Item {
                    key: action.key,
                    words,
                    mark,
                    main: action.main,
                    can: true,
                    w,
                    d,
                    o: point(0.0, 0.0),
                    at_x: 0.0,
                }
            })
            .collect();
        if look == '1' {
            let mut cursor = left;
            for item in &mut row_items {
                let (lo_x, lo_y, hi_x, hi_y) =
                    bounds_of(geo, point(0.0, 0.0), [0.0, 0.0], [item.w, item.d], 0.0);
                let _ = lo_y;
                // The footprint's middle sits a few px under the row's middle.
                let mid_y = (lo_y + hi_y) / 2.0;
                item.o = point(cursor - lo_x, middle + 4.0 - mid_y);
                cursor += hi_x - lo_x + GAP_PX;
            }
        } else {
            let total: f32 = row_items.iter().map(|i| i.w).sum::<f32>()
                + TILE_GAP * (row_items.len() as f32 - 1.0)
                + 2.0 * LEDGE_PAD;
            let d = DEPTH + 2.0 * LEDGE_PAD;
            let (lo_x, lo_y, _, hi_y) =
                bounds_of(geo, point(0.0, 0.0), [0.0, 0.0], [total, d], 0.0);
            let o = point(
                left - lo_x,
                middle + 4.0 - (lo_y + hi_y) / 2.0 + geo.up.y.abs() * 0.0,
            );
            let mut x = LEDGE_PAD;
            for item in &mut row_items {
                item.o = o;
                item.at_x = x;
                x += item.w + TILE_GAP;
            }
            ledges.push(Ledge { o, w: total, d });
        }
        items.extend(row_items);
    }
    (items, ledges)
}

#[derive(Clone, Copy, Debug, Default)]
struct Beat {
    look: ButtonLook,
    held: bool,
    since_press: f32,
    since_release: Option<f32>,
    since_cannot: Option<f32>,
}

struct Svg(String);

impl Svg {
    fn quad(&mut self, points: &[Pt], fill: Hsla, edge: Hsla) {
        let pts: Vec<String> = points
            .iter()
            .map(|p| format!("{:.2},{:.2}", p.x, p.y))
            .collect();
        let _ = writeln!(
            self.0,
            "<polygon points=\"{}\" fill=\"{}\" stroke=\"{}\" stroke-width=\"1\" stroke-linejoin=\"round\"/>",
            pts.join(" "),
            rgba(fill, 1.0),
            rgba(edge, edge.a)
        );
    }

    fn outline(&mut self, points: &[Pt], color: Hsla, alpha: f32) {
        let pts: Vec<String> = points
            .iter()
            .map(|p| format!("{:.2},{:.2}", p.x, p.y))
            .collect();
        let _ = writeln!(
            self.0,
            "<polygon points=\"{}\" fill=\"none\" stroke=\"{}\" stroke-width=\"1\" stroke-linejoin=\"round\"/>",
            pts.join(" "),
            rgba(color, alpha)
        );
    }

    fn solid(&mut self, rings: &[Vec<Pt>], fill: Hsla) {
        let _ = writeln!(
            self.0,
            "<path d=\"{}\" fill=\"{}\" fill-rule=\"evenodd\"/>",
            path_of(rings),
            rgba(fill, 1.0)
        );
    }

    fn text(&mut self, x: f32, base: f32, fill: Hsla, alpha: f32, body: &str) {
        let _ = writeln!(
            self.0,
            "<text x=\"{x:.2}\" y=\"{base:.2}\" font-family=\"'JetBrains Mono'\" font-size=\"{KEY}\" fill=\"{}\" text-anchor=\"middle\" xml:space=\"preserve\">{body}</text>",
            rgba(fill, alpha)
        );
    }
}

/// The faces of a box: its three sides and top with the picture's edge.
fn paint_box(
    svg: &mut Svg,
    geo: &Geo,
    o: Pt,
    at: [f32; 3],
    size: [f32; 3],
    faces: &crate::canvas::draw::key::Faces,
) {
    if size[1] <= 0.0 {
        return;
    }
    for (face, quad) in geo.boxed(o, at, size) {
        let fill = match face {
            Face::XSide => faces.left,
            Face::YSide => faces.right,
            Face::Top => faces.top,
        };
        svg.quad(&quad, fill, faces.edge);
    }
}

/// Prints an item's word or mark on a top face at height `y`.
fn paint_print(svg: &mut Svg, geo: &Geo, item: &Item, x_shift: f32, y: f32, color: Hsla) {
    let rings: Vec<Vec<Pt>> = print_rings(item)
        .into_iter()
        .flat_map(|(outer, holes)| std::iter::once(outer).chain(holes))
        .map(|ring| {
            ring.iter()
                .map(|p| geo.p(item.o, item.at_x + x_shift + p.x, y, p.y))
                .collect()
        })
        .collect();
    svg.solid(&rings, color);
}

fn draw(
    look: char,
    items: &[Item],
    ledges: &[Ledge],
    geo: &Geo,
    beats: &dyn Fn(ActionKey) -> Beat,
    colors: &PartsColors,
    reduce: bool,
) -> String {
    let mut svg = Svg(String::new());
    let h0 = geo.slab_h();
    let block = colors.sends;
    let lit_block = brighten(block, LIT_BRIGHTEN);
    let ledge_faces = colors.slab;
    let mut keys = String::new();
    // Back to front along the picture's axes: items go in row order, which
    // is x ascending; the ledge first.
    for ledge in ledges {
        paint_box(
            &mut svg,
            geo,
            ledge.o,
            [0.0, 0.0, 0.0],
            [ledge.w, h0 * 0.8, ledge.d],
            &ledge_faces,
        );
    }
    // The far end (larger x) is behind the near end at this angle: paint it first.
    for item in items.iter().rev() {
        let beat = beats(item.key);
        let lit = if item.can { beat.look.lit } else { 0.0 };
        let held = item.can && beat.held;
        let sink = if item.can {
            slab_sink(held, beat.since_press, beat.since_release, reduce)
        } else {
            0.0
        };
        let dx = if item.can {
            0.0
        } else {
            beat.since_cannot
                .map_or(0.0, |since| cannot_shake_dx(since, reduce))
        };
        let base_y = if look == '2' { h0 * 0.8 } else { 0.0 };
        let tile_h = if look == '2' { h0 * 0.7 } else { h0 };
        let rise = if reduce { 0.0 } else { RISE * lit };
        let height = (tile_h + rise) * (1.0 - sink) + FLUSH * sink;
        let o = point(item.o.x + dx, item.o.y);
        let moved = Item { o, ..item.clone() };
        if !item.can {
            // An empty outline on the floor (or on the ledge's top).
            let flat = geo.boxed(o, [item.at_x, base_y, 0.0], [item.w, 0.0, item.d]);
            let top = &flat[2].1;
            svg.outline(top, colors.text, 0.30);
            paint_print(
                &mut svg,
                geo,
                &moved,
                0.0,
                base_y,
                mix(
                    colors.canvas,
                    colors.text,
                    0.30 + 0.2 * beat.since_cannot.map_or(0.0, cannot_dip),
                ),
            );
            continue;
        }
        let mut faces = if item.main { lit_block } else { block };
        faces = brighten(faces, 0.09 * lit + 0.06 * if held { 1.0 } else { 0.0 });
        paint_box(
            &mut svg,
            geo,
            o,
            [item.at_x, base_y, 0.0],
            [item.w, height, item.d],
            &faces,
        );
        let print = if item.main {
            mix(colors.white, colors.canvas, 0.08)
        } else {
            colors.text
        };
        paint_print(&mut svg, geo, &moved, 0.0, base_y + height, print);
        if lit > 0.02 {
            // Above the whole slab (its screen box), over the middle of the
            // top face: nothing of the slab is covered.
            let top = geo.p(o, item.at_x + item.w / 2.0, base_y + height, item.d / 2.0);
            let (_, y0, _, _) =
                bounds_of(geo, o, [item.at_x, 0.0], [item.w, item.d], base_y + height);
            let mut k = Svg(String::new());
            k.text(
                top.x,
                y0 - KEY_RISE,
                mix(colors.text, colors.white, 0.4),
                lit,
                item.key.label(),
            );
            keys.push_str(&k.0);
        }
    }
    svg.0.push_str(&keys);
    svg.0
}

/// The scenes played at 240 steps a second, for look `1` or `2`.
#[test]
#[ignore]
fn parts_svg_writes_the_round7_clips() {
    use crate::canvas::parts::{sample, PartsState, WayAt};
    use crate::canvas::parts_edit::{Answer as EditAnswer, EditKey};

    let Ok(out) = std::env::var("UND_PARTS_OUT") else {
        eprintln!("UND_PARTS_OUT is not set: nothing to write");
        return;
    };
    let out = PathBuf::from(out).join("round7");
    let theme = ThemeTokens::static_noir();
    let colors = PartsColors::of(&theme);
    let fonts = fonts_folder();
    let measure = FontMeasure::new(&fonts);
    let window = (1424.0_f32, 838.0_f32);
    let (root, picture) = sample::explained("svg-round6", |_| {});
    let mut state = PartsState::new();
    state.open(&root, Some(picture.clone()));
    assert!(state.show_by_feature());
    assert!(matches!(state.edit_key(EditKey::Tab), EditAnswer::Took));
    let mode = state.mode_now();
    let first_way = picture.first_way().expect("a request can be followed");

    let wanted = std::env::var("UND_PARTS_VARIANTS").unwrap_or("12".to_string());
    for look in wanted.chars() {
        for kind in [Scene::Feature, Scene::Follow] {
            for reduce in [false, true] {
                let dir = out.join(format!(
                    "R{look}-{}{}",
                    kind.name(),
                    if reduce { "-less" } else { "" }
                ));
                let frames = dir.join("frames");
                let _ = std::fs::remove_dir_all(&dir);
                std::fs::create_dir_all(&frames).unwrap();
                let mut base_mode = mode.clone();
                if kind == Scene::Follow {
                    base_mode.by_feature = None;
                    base_mode.edit = None;
                    base_mode.selected = None;
                    base_mode.follow = Some((WayAt::Request(first_way), 0, 5.0, None));
                }
                let (scene, words) = base_mode.scene(&picture);
                let mut tracker: ButtonTracker<ActionKey> = ButtonTracker::new();
                let mut items: Vec<Item> = Vec::new();
                let mut ledges: Vec<Ledge> = Vec::new();
                let mut geo: Option<Geo> = None;
                let mut pointer: Pt = point(1040.0, 470.0);
                let mut events: Vec<String> = Vec::new();
                let mut press_at: HashMap<ActionKey, f32> = HashMap::new();
                let mut release_at: HashMap<ActionKey, f32> = HashMap::new();
                let mut cannot_at: HashMap<ActionKey, f32> = HashMap::new();
                let mut held: Option<ActionKey> = None;
                let mut legs: Vec<(f32, f32, Pt)> = Vec::new();
                let mut real: Vec<String> = Vec::new();
                let mut slow: Vec<String> = Vec::new();
                let steps = (TOTAL_S * FPS) as usize;
                let (press1, release1) = (1.30_f32, 1.44_f32);
                let (press2, release2) = (2.80_f32, 2.94_f32);
                let (press3, release3) = (4.30_f32, 4.42_f32);
                let at_step = |t: f32, at: f32| (t * FPS).round() == (at * FPS).round();

                for j in 0..steps {
                    let t = j as f32 / FPS;
                    let now_ms = t * 1000.0;
                    let in_slow = SLOW.iter().any(|(a, b)| t >= *a && t < *b);
                    let on_grid = j % 4 == 0;
                    let needed = on_grid || (in_slow && !reduce);
                    let frame_mode = base_mode.with(&picture, window.0, reduce);
                    let input = FrameInput {
                        scene,
                        words,
                        camera: FIRST_CAMERA,
                        colors: &colors,
                        size: window,
                        t: 30.0 + t,
                        reduce_motion: reduce,
                        pointer: None,
                        press: None,
                        follow: [None; 3],
                        mode: frame_mode,
                    };
                    let frame = build_frame(&input, &measure);
                    let mut ops = frame.ops.clone();
                    let actions = take_actions(&mut ops);
                    if items.is_empty() {
                        let g = Geo::of(frame.view.as_ref().expect("a view"));
                        eprintln!(
                            "picture: scale {:.3}, ax {:?}, az {:?}, up {:?}, low_x {}, low_z {}, block heights {:.1} / {:.1} / {:.1} px, slab {:.1} px",
                            g.scale, g.ax, g.az, g.up, g.low_x, g.low_z,
                            26.0 * g.scale * g.up.y.abs(), 38.0 * g.scale * g.up.y.abs(), 50.0 * g.scale * g.up.y.abs(),
                            g.slab_h() * g.up.y.abs()
                        );
                        let (list, ledge_list) = layout(look, &actions, &g);
                        items = list;
                        ledges = ledge_list;
                        geo = Some(g);
                        let all_can = std::env::var("UND_ALL_CAN").is_ok();
                        for item in &mut items {
                            item.can = all_can || kind.can(item.key);
                        }
                        for item in &items {
                            let (x0, y0, x1, y1) = item.footprint(&g, g.slab_h());
                            eprintln!(
                                "R{look} {}: {:?} '{}' box {x0:.0},{y0:.0} to {x1:.0},{y1:.0} ({:.0} wide) main {}",
                                kind.name(), item.key, item.words, x1 - x0, item.main
                            );
                        }
                        let order: Vec<ActionKey> = match kind {
                            Scene::Feature => {
                                vec![ActionKey::WalkThis, ActionKey::Rename, ActionKey::Hide]
                            }
                            Scene::Follow => {
                                vec![ActionKey::Next, ActionKey::Next, ActionKey::Back]
                            }
                        };
                        let aim = |key: ActionKey| {
                            items
                                .iter()
                                .find(|i| i.key == key)
                                .expect("the action is on the screen")
                                .aim(geo.as_ref().unwrap())
                        };
                        legs = vec![
                            (0.30, 0.50, aim(order[0])),
                            (1.90, 0.40, aim(order[1])),
                            (3.40, 0.40, aim(order[2])),
                            (4.90, 0.50, point(1040.0, 470.0)),
                        ];
                    }
                    // The hand.
                    let mut from = point(1040.0, 470.0);
                    for (begin, length, to) in &legs {
                        if t < *begin {
                            break;
                        }
                        let k = smooth((t - begin) / length);
                        pointer = point(from.x + (to.x - from.x) * k, from.y + (to.y - from.y) * k);
                        from = *to;
                    }
                    let over = items
                        .iter()
                        .find(|s| {
                            let (x0, y0, x1, y1) = s.hit(geo.as_ref().unwrap());
                            pointer.x >= x0 && pointer.x < x1 && pointer.y >= y0 && pointer.y < y1
                        })
                        .map(|s| s.key);
                    let can =
                        |key: ActionKey| kind.can(key) || std::env::var("UND_ALL_CAN").is_ok();
                    let mut fired = tracker.pointer_moved(over, now_ms, reduce);
                    for (down, up) in [(press1, release1), (press2, release2), (press3, release3)] {
                        if at_step(t, down) {
                            fired.extend(tracker.mouse_down(over, now_ms, can));
                        }
                        if at_step(t, up) {
                            fired.extend(tracker.mouse_up(over, now_ms));
                        }
                    }
                    for event in fired {
                        events.push(format!("{t:.3}s {event:?}"));
                        match event {
                            ButtonEvent::Pressed(key) => {
                                press_at.insert(key, now_ms);
                                release_at.remove(&key);
                                held = Some(key);
                            }
                            ButtonEvent::Released(key) => {
                                release_at.insert(key, now_ms);
                                held = None;
                            }
                            ButtonEvent::CannotDo(key) => {
                                cannot_at.insert(key, now_ms);
                            }
                            _ => {}
                        }
                    }
                    if !needed {
                        continue;
                    }
                    let beats = |key: ActionKey| Beat {
                        look: tracker.look(key, now_ms, reduce),
                        held: held == Some(key),
                        since_press: press_at.get(&key).map_or(0.0, |at| now_ms - at),
                        since_release: release_at.get(&key).map(|at| now_ms - at),
                        since_cannot: cannot_at.get(&key).map(|at| now_ms - at),
                    };
                    let layer = draw(
                        look,
                        &items,
                        &ledges,
                        geo.as_ref().unwrap(),
                        &beats,
                        &colors,
                        reduce,
                    );
                    let mut svg = to_svg(&ops, window.0, window.1, colors.canvas, &fonts);
                    let glyph = if over.is_some_and(can) { HAND } else { ARROW };
                    let hand = format!(
                        "<g transform=\"translate({:.1} {:.1}) scale(1.1)\"><path d=\"{glyph}\" fill=\"#ffffff\" stroke=\"#000000\" stroke-width=\"1.2\" stroke-linejoin=\"round\"/></g>\n",
                        pointer.x, pointer.y
                    );
                    let end = svg.rfind("</svg>").unwrap();
                    svg.insert_str(end, &format!("{layer}{hand}"));
                    let name = format!("j{j:04}.svg");
                    std::fs::write(frames.join(&name), svg).unwrap();
                    if on_grid {
                        real.push(name.clone());
                    }
                    if in_slow && !reduce {
                        slow.push(name);
                    }
                }
                std::fs::write(dir.join("events.txt"), events.join("\n")).unwrap();
                std::fs::write(dir.join("real.txt"), real.join("\n")).unwrap();
                std::fs::write(dir.join("slow.txt"), slow.join("\n")).unwrap();
            }
        }
    }
}
