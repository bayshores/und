//! Round 8 of issue #311: the buttons of A1 (round 6) exactly, with modest
//! physical depth and nothing else changed.
//!
//! - a fill with a slight vertical gradient (the top a little lighter),
//! - a 1 px border, brighter along the top than along the bottom,
//! - a thin hard darker edge under the button (no blur),
//! - pressed: the button moves down by that edge, the edge disappears, the
//!   gradient flips; on release it comes back (`slab_sink`'s curve).
//!
//! `D1` is subtle, `D2` clearly raised. The colors come from the app's own
//! screen-space controls (the tag pills: `tag_fill`, `tag_edge`).
//!
//! `UND_PARTS_OUT=<folder> UND_PARTS_VARIANTS=12 cargo test -p
//! und-app-gpui parts_svg_writes_the_round8_clips -- --ignored`

use std::collections::HashMap;
use std::fmt::Write as _;
use std::path::PathBuf;

use gpui::{point, FontWeight, Hsla};

use super::round3::{rgba, smooth, ARROW, FPS, HAND, SLOW, TOTAL_S};
use super::round5_marks::{self, Mark};
use super::tests::{take_actions, RowAction};
use super::{escape, fonts_folder, to_svg, FontMeasure};
use crate::anim::button::{
    cannot_dip, cannot_shake_dx, slab_sink, ButtonEvent, ButtonLook, ButtonTracker,
};
use crate::canvas::draw::shape::Pt;
use crate::canvas::parts_frame::{
    build_frame, mix, ActionKey, FrameInput, Measure, PartsColors, FIRST_CAMERA,
};
use crate::theme::ThemeTokens;

/// Diameter of a round button, and so the height of every button.
const D: f32 = 32.0;
/// A mark is 8 units of 2 px.
const UNIT: f32 = 1.8;
const WORDS: f32 = 15.0;
const KEY: f32 = 11.0;
/// Room left and right of a short word in its capsule.
const CAP_PAD: f32 = 14.0;
/// Gap between round buttons.
const GAP: f32 = 10.0;
/// The dark capsule of look `A2`: its height, the room around the buttons
/// and between them.
const BAR_H: f32 = 44.0;
const BAR_PAD: f32 = 6.0;
const BAR_GAP: f32 = 4.0;
/// The key sits this far over the button.
const KEY_RISE: f32 = 6.0;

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
    /// The picture by feature: how it works, rename, hide.
    Feature,
    /// Following a request: next, back.
    Follow,
}

impl Scene {
    fn can(self, key: ActionKey) -> bool {
        match self {
            Scene::Feature => key != ActionKey::Hide,
            // The first stop has no stop before it.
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

#[derive(Clone, Debug)]
struct Item {
    key: ActionKey,
    words: String,
    mark: Option<&'static Mark>,
    main: bool,
    can: bool,
    middle: f32,
    x0: f32,
    w: f32,
}

impl Item {
    fn cx(&self) -> f32 {
        self.x0 + self.w / 2.0
    }

    /// Where a click counts: the button, and the room of the dark capsule
    /// above and below it.
    fn hit(&self, bar: bool) -> (f32, f32, f32, f32) {
        let half = if bar { BAR_H / 2.0 } else { D / 2.0 + 4.0 };
        (
            self.x0,
            self.middle - half,
            self.x0 + self.w,
            self.middle + half,
        )
    }

    fn aim(&self) -> Pt {
        point(self.cx() + 6.0, self.middle + 8.0)
    }
}

/// One dark capsule of look `A2`.
#[derive(Clone, Copy, Debug)]
#[allow(dead_code)]
struct Bar {
    x0: f32,
    x1: f32,
    middle: f32,
}

fn layout(look: char, actions: &[RowAction], measure: &dyn Measure) -> (Vec<Item>, Vec<Bar>) {
    let mut rows: Vec<f32> = Vec::new();
    for action in actions {
        if !rows.iter().any(|m| (m - action.middle).abs() < 1.0) {
            rows.push(action.middle);
        }
    }
    let (mut items, mut bars) = (Vec::new(), Vec::new());
    for middle in rows {
        let mut row: Vec<&RowAction> = actions
            .iter()
            .filter(|a| (a.middle - middle).abs() < 1.0)
            .collect();
        // Back comes before the stop it goes back from, as an arrow pair reads.
        row.sort_by_key(|a| a.key != ActionKey::Back);
        let mut x = row.iter().map(|a| a.left).fold(f32::MAX, f32::min).round();
        let bar_x0 = x;
        if look == '2' {
            x += BAR_PAD;
        }
        for action in &row {
            let mark = mark_of(action.key);
            let words = words_of(action.key, &action.words);
            let weight = FontWeight::NORMAL;
            let word_w = measure.width(&words, WORDS, weight, false);
            let w = if mark.is_some() {
                D
            } else {
                (word_w + 2.0 * CAP_PAD).round()
            };
            eprintln!("A{look} width of '{words}' is {word_w:.1}, button {w}");
            items.push(Item {
                key: action.key,
                words,
                mark,
                main: action.main,
                can: true,
                middle,
                x0: x,
                w,
            });

            x += w + if look == '2' { BAR_GAP } else { GAP };
        }
        if look == '2' {
            bars.push(Bar {
                x0: bar_x0,
                x1: x - BAR_GAP + BAR_PAD,
                middle,
            });
        }
    }
    (items, bars)
}

#[derive(Clone, Copy, Debug, Default)]
struct Beat {
    look: ButtonLook,
    held: bool,
    since_press: f32,
    since_release: Option<f32>,
    since_cannot: Option<f32>,
}

#[allow(dead_code)]
struct Palette {
    fill: Hsla,
    bar: Hsla,
    light: Hsla,
    white: Hsla,
    dark: Hsla,
    ink: Hsla,
    quiet: Hsla,
}

impl Palette {
    fn of(colors: &PartsColors) -> Self {
        Palette {
            fill: mix(colors.canvas, colors.white, 0.11),
            bar: mix(colors.canvas, colors.white, 0.08),
            light: mix(colors.white, colors.canvas, 0.18),
            white: colors.white,
            dark: colors.canvas,
            ink: mix(colors.text, colors.canvas, 0.08),
            quiet: mix(colors.text_quiet, colors.canvas, 0.5),
        }
    }
}

struct Out {
    svg: String,
    n: usize,
}

/// How one button looks: the fill, the border and the edge under it.
struct Look {
    fill: Hsla,
    grad: f32,
    ring: Hsla,
    ring_top: f32,
    ring_bottom: f32,
    under: Hsla,
    edge: f32,
}

impl Out {
    /// A round or capsule shape with depth: the edge under it, a vertical
    /// gradient fill and a border brighter on top. `sink` is how far down
    /// it is pressed, 0 to 1.
    fn button(&mut self, x: f32, cy: f32, w: f32, look: &Look, sink: f32) {
        let k = 1.0 - 2.0 * sink;
        let shade = |c: Hsla, t: f32, up: bool| -> Hsla {
            let lighter = (t >= 0.0) == up;
            let target = if lighter {
                Hsla {
                    h: 0.0,
                    s: 0.0,
                    l: 1.0,
                    a: c.a,
                }
            } else {
                Hsla {
                    h: 0.0,
                    s: 0.0,
                    l: 0.0,
                    a: c.a,
                }
            };
            mix(c, target, look.grad * t.abs())
        };
        let top = shade(look.fill, k, true);
        let bottom = shade(look.fill, k, false);
        let y = cy - D / 2.0;
        let dy = look.edge * sink;
        self.n += 1;
        let (fid, rid) = (format!("f{}", self.n), format!("r{}", self.n));
        let r = D / 2.0;
        let _ = writeln!(
            self.svg,
            "<defs><linearGradient id=\"{fid}\" x1=\"0\" y1=\"0\" x2=\"0\" y2=\"1\"><stop offset=\"0\" stop-color=\"{}\"/><stop offset=\"1\" stop-color=\"{}\"/></linearGradient><linearGradient id=\"{rid}\" x1=\"0\" y1=\"0\" x2=\"0\" y2=\"1\"><stop offset=\"0\" stop-color=\"{}\"/><stop offset=\"1\" stop-color=\"{}\"/></linearGradient></defs>",
            rgba(top, 1.0),
            rgba(bottom, 1.0),
            rgba(look.ring, look.ring_top),
            rgba(look.ring, look.ring_bottom),
        );
        // The hard edge under it, drawn first and fully behind the face.
        let _ = writeln!(
            self.svg,
            "<rect x=\"{x:.2}\" y=\"{:.2}\" width=\"{w:.2}\" height=\"{D}\" rx=\"{r}\" fill=\"{}\"/>",
            y + look.edge,
            rgba(look.under, 1.0)
        );
        let _ = writeln!(
            self.svg,
            "<rect x=\"{x:.2}\" y=\"{:.2}\" width=\"{w:.2}\" height=\"{D}\" rx=\"{r}\" fill=\"url(#{fid})\"/>",
            y + dy
        );
        if look.ring_top > 0.0 {
            let _ = writeln!(
                self.svg,
                "<rect x=\"{:.2}\" y=\"{:.2}\" width=\"{:.2}\" height=\"{:.2}\" rx=\"{}\" fill=\"none\" stroke=\"url(#{rid})\" stroke-width=\"1\"/>",
                x + 0.5,
                y + dy + 0.5,
                w - 1.0,
                D - 1.0,
                r - 0.5
            );
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn text(
        &mut self,
        x: f32,
        base: f32,
        size: f32,
        mono: bool,
        bold: bool,
        fill: Hsla,
        alpha: f32,
        body: &str,
        anchor: &str,
    ) {
        let family = if mono { "'JetBrains Mono'" } else { "B612" };
        let _ = writeln!(
            self.svg,
            "<text x=\"{x:.2}\" y=\"{base:.2}\" font-family=\"{family}\" font-size=\"{size}\" font-weight=\"{}\" fill=\"{}\" text-anchor=\"{anchor}\" xml:space=\"preserve\">{}</text>",
            if bold { 700 } else { 400 },
            rgba(fill, alpha),
            escape(body)
        );
    }
}

/// Draws the buttons of one frame.
fn draw(
    look: char,
    items: &[Item],
    _bars: &[Bar],
    beats: &dyn Fn(ActionKey) -> Beat,
    colors: &PartsColors,
    reduce: bool,
) -> String {
    let p = Palette::of(colors);
    let mut out = Out {
        svg: String::new(),
        n: 0,
    };
    // D1 subtle, D2 clearly raised: the only things that differ.
    let (grad, ring_top, ring_bottom, edge) = if look == '1' {
        (0.045, 0.28, 0.12, 1.5)
    } else {
        (0.11, 0.42, 0.10, 2.0)
    };
    let black = Hsla {
        h: 0.0,
        s: 0.0,
        l: 0.0,
        a: 1.0,
    };
    let mut keys = String::new();
    for item in items {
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
        let cy = item.middle;
        let x = item.x0 + dx;
        let dy = edge * sink;
        if !item.can {
            let dim = mix(
                p.quiet,
                p.dark,
                0.25 + 0.3 * beat.since_cannot.map_or(0.0, cannot_dip),
            );
            let flat = Look {
                fill: p.fill,
                grad: 0.0,
                ring: colors.white,
                ring_top: 0.14,
                ring_bottom: 0.14,
                under: p.fill,
                edge: 0.0,
            };
            out.button(x, cy, item.w, &flat, 0.0);
            ink(&mut out, item, x, dim, 1.0);
        } else if item.main {
            let fill = mix(p.light, p.white, 0.7 * lit);
            let l = Look {
                fill,
                grad,
                ring: colors.white,
                ring_top: 0.0,
                ring_bottom: 0.0,
                under: mix(fill, black, 0.55),
                edge,
            };
            out.button(x, cy, item.w, &l, sink);
            out.svg
                .push_str(&format!("<g transform=\"translate(0 {dy:.2})\">\n"));
            ink(&mut out, item, x, p.dark, 1.0);
            out.svg.push_str("</g>\n");
        } else {
            // The app's own screen controls (the tag pills) are canvas fill
            // with a white edge at 18 percent; these are that, with depth.
            let fill = mix(p.fill, colors.white, 0.07 * lit + 0.05 * sink);
            let l = Look {
                fill,
                grad,
                ring: colors.white,
                ring_top: ring_top + 0.12 * lit,
                ring_bottom: ring_bottom + 0.06 * lit,
                under: mix(colors.canvas, black, 0.6),
                edge,
            };
            out.button(x, cy, item.w, &l, sink);
            out.svg
                .push_str(&format!("<g transform=\"translate(0 {dy:.2})\">\n"));
            ink(&mut out, item, x, mix(p.ink, p.white, lit.max(sink)), 1.0);
            out.svg.push_str("</g>\n");
        }
        if item.can && lit > 0.02 {
            let mut keys_out = Out {
                svg: String::new(),
                n: 0,
            };
            keys_out.text(
                item.cx(),
                cy - D / 2.0 - KEY_RISE,
                KEY,
                true,
                false,
                mix(colors.text, p.white, 0.4),
                lit,
                item.key.label(),
                "middle",
            );
            keys.push_str(&keys_out.svg);
        }
    }
    out.svg.push_str(&keys);
    out.svg
}

/// The mark or the short word of a button, in `color`.
fn ink(out: &mut Out, item: &Item, x: f32, color: Hsla, alpha: f32) {
    match item.mark {
        Some(mark) => {
            let size = 8.0 * UNIT;
            let svg = round5_marks::draw(
                mark,
                x + (item.w - size) / 2.0,
                item.middle - size / 2.0,
                UNIT,
                color,
            );
            if alpha < 1.0 {
                let _ = writeln!(out.svg, "<g opacity=\"{alpha:.3}\">{svg}</g>");
            } else {
                out.svg.push_str(&svg);
            }
        }
        None => {
            out.text(
                x + item.w / 2.0,
                (item.middle + 5.2).round(),
                WORDS,
                false,
                false,
                color,
                alpha,
                &item.words,
                "middle",
            );
        }
    }
}

/// The scenes played at 240 steps a second, for look `1` or `2`.
#[test]
#[ignore]
fn parts_svg_writes_the_round8_clips() {
    use crate::canvas::parts::{sample, PartsState, WayAt};
    use crate::canvas::parts_edit::{Answer as EditAnswer, EditKey};

    let Ok(out) = std::env::var("UND_PARTS_OUT") else {
        eprintln!("UND_PARTS_OUT is not set: nothing to write");
        return;
    };
    let out = PathBuf::from(out).join("round8");
    let theme = ThemeTokens::static_noir();
    let colors = PartsColors::of(&theme);
    let fonts = fonts_folder();
    let measure = FontMeasure::new(&fonts);
    let window = (1424.0_f32, 838.0_f32);
    let (root, picture) = sample::explained("svg-round8", |_| {});
    let mut state = PartsState::new();
    state.open(&root, Some(picture.clone()));
    assert!(state.show_by_feature());
    assert!(matches!(state.edit_key(EditKey::Tab), EditAnswer::Took));
    let mode = state.mode_now();
    for words in [
        "follow",
        "where it goes",
        "how it works",
        "put back",
        "move",
    ] {
        eprintln!(
            "A word '{words}' is {:.1} wide, capsule {:.0}",
            measure.width(words, WORDS, FontWeight::NORMAL, false),
            measure
                .width(words, WORDS, FontWeight::NORMAL, false)
                .round()
                + 2.0 * CAP_PAD
        );
    }
    let first_way = picture.first_way().expect("a request can be followed");

    let wanted = std::env::var("UND_PARTS_VARIANTS").unwrap_or("12".to_string());
    for look in wanted.chars() {
        for kind in [Scene::Feature, Scene::Follow] {
            for reduce in [false, true] {
                let dir = out.join(format!(
                    "D{look}-{}{}",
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
                let mut bars: Vec<Bar> = Vec::new();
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
                        let (list, bar_list) = layout('1', &actions, &measure);
                        items = list;
                        bars = bar_list;
                        let all_can = std::env::var("UND_ALL_CAN").is_ok();
                        for item in &mut items {
                            item.can = all_can || kind.can(item.key);
                        }
                        for item in &items {
                            eprintln!(
                                "A{look} {}: {:?} '{}' x0 {:.0} w {:.0} middle {:.0} main {}",
                                kind.name(),
                                item.key,
                                item.words,
                                item.x0,
                                item.w,
                                item.middle,
                                item.main
                            );
                        }
                        let row: Vec<&Item> = items
                            .iter()
                            .filter(|i| {
                                (i.middle - items.iter().find(|m| m.main).map_or(0.0, |m| m.middle))
                                    .abs()
                                    < 1.0
                            })
                            .collect();
                        let first = row.iter().map(|i| i.x0).fold(f32::MAX, f32::min);
                        let last = row.iter().map(|i| i.x0 + i.w).fold(0.0_f32, f32::max);
                        eprintln!(
                            "A{look} {}: the row of the main action is {:.0} wide",
                            kind.name(),
                            last - first + if look == '2' { 2.0 * BAR_PAD } else { 0.0 }
                        );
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
                                .aim()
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
                            let (x0, y0, x1, y1) = s.hit(false);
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
                    let layer = draw(look, &items, &bars, &beats, &colors, reduce);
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
