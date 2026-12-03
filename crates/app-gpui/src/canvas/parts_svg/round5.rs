//! Round 5 of issue #311: three ways to make the cursor look (G) read as a
//! button at rest. Only hard edges: no blur, no glow, no ring, no shadow.
//! Every shape is a solid rectangle with a sharp edge, drawn at whole or
//! half pixels, so GPUI (quads with corner radii, plain fills, clips) draws
//! the same thing.
//!
//! - `1` blocks: every action stands on a solid block with a 2 px darker
//!   lower edge; the main one is the light block with dark words.
//! - `2` corner marks: plain words between four crisp corner marks; the
//!   main one has the solid cursor block before it.
//! - `3` the key is the block: a small solid block with the key in it,
//!   then the words; on point the block runs across the words.
//!
//! `UND_PARTS_OUT=<folder> UND_PARTS_VARIANTS=123 cargo test -p
//! und-app-gpui parts_svg_writes_the_round5_clips -- --ignored` plays the
//! scene of round 3 (240 steps a second) and writes the SVG frames.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::path::PathBuf;

use gpui::{point, FontWeight, Hsla};

use super::round3::{rgba, smooth, ARROW, FPS, HAND, SLOW, TOTAL_S};
use super::round5_marks::{self, Mark};
use super::tests::{take_actions, RowAction};
use super::{escape, fonts_folder, to_svg, FontMeasure};
use crate::anim::button::{
    cannot_dip, cannot_shake_dx, press_sweep, select_sweep, sink_px, white_flash, ButtonEvent,
    ButtonFeel, ButtonLook, ButtonTracker, SELECT_MS,
};
use crate::anim::{ease_out_cubic, lerp};
use crate::canvas::draw::shape::Pt;
use crate::canvas::parts_frame::{
    build_frame, mix, ActionKey, FrameInput, Measure, PartsColors, FIRST_CAMERA,
};
use crate::theme::ThemeTokens;

const WORDS: f32 = 18.0;
const KEY: f32 = 12.0;
/// One baseline for the words and the key: this far under the row's middle.
const BASE: f32 = 6.3;
/// The corner radius of the cursor block of the logo.
const RADIUS: f32 = 3.0;
/// Height of a block with its 2 px lower edge, and of the cursor block.
const BLOCK_H: f32 = 30.0;
const EDGE_H: f32 = 2.0;
const CURSOR_H: f32 = 26.0;
const CURSOR_W: f32 = 9.0;
const PAD: f32 = 10.0;
const KEY_GAP: f32 = 8.0;
/// The width of a block that holds only a mark: the mark is 16 px and sits 6 px from each side.
const ICON_W: f32 = 28.0;
/// The pointer rests this long on a block before the word comes as help.
const HELP_AFTER_MS: f32 = 700.0;
/// The key is revealed in this long on the blocks with a mark.
const ICON_POINT_MS: f32 = 110.0;
/// The same room after every block of looks `5` and `6`, enough for the key to be revealed
/// without pushing the next block (and so without moving a block under the pointer).
const ICON_GAP: f32 = 50.0;

/// Whole or half pixels, so edges are hard.
fn snap(v: f32) -> f32 {
    (v * 2.0).round() / 2.0
}

fn short(key: ActionKey, long: &str) -> String {
    match key {
        ActionKey::WalkThis | ActionKey::Walk => "walk it".to_string(),
        ActionKey::Rename => "rename".to_string(),
        ActionKey::Hide => "hide".to_string(),
        ActionKey::Exact => "exact picture".to_string(),
        _ => long
            .split_whitespace()
            .take(2)
            .collect::<Vec<_>>()
            .join(" "),
    }
}

#[derive(Clone, Debug)]
struct Slot {
    key: ActionKey,
    words: String,
    main: bool,
    can: bool,
    middle: f32,
    /// Left and right of everything that belongs to the action (and of
    /// where a click counts).
    x0: f32,
    x1: f32,
    word_x: f32,
    word_w: f32,
    key_x: f32,
    /// Right end of the small key block of look `3`.
    key_box_x1: f32,
    /// Left of the cursor block before the main action of look `2`.
    cursor_x: f32,
    key_w: f32,
    /// Width at rest of the blocks of looks `5` and `6`.
    rest_w: f32,
    mark: Option<&'static Mark>,
}

impl Slot {
    fn hit(&self) -> (f32, f32, f32, f32) {
        (
            self.x0.min(self.cursor_x),
            self.middle - 20.0,
            self.x1,
            self.middle + 20.0,
        )
    }

    /// Where the hand aims: low and at the right end, so it does not cover
    /// the words.
    fn aim(&self) -> Pt {
        point(self.x1 - 2.0, self.middle + 10.0)
    }
}

fn slots_of(variant: char, actions: &[RowAction], measure: &dyn Measure) -> Vec<Slot> {
    let mut rows: Vec<f32> = Vec::new();
    for action in actions {
        if !rows.iter().any(|m| (m - action.middle).abs() < 1.0) {
            rows.push(action.middle);
        }
    }
    let mut slots = Vec::new();
    for middle in rows {
        let row: Vec<&RowAction> = actions
            .iter()
            .filter(|a| (a.middle - middle).abs() < 1.0)
            .collect();
        let has_main = row.iter().any(|a| a.main);
        let mut x = snap(row[0].left);
        if variant == '2' && has_main {
            x += CURSOR_W + 14.0;
        }
        for action in row {
            let weight = if action.main {
                FontWeight::BOLD
            } else {
                FontWeight::NORMAL
            };
            let words = short(action.key, &action.words);
            let word_w = measure.width(&words, WORDS, weight, false);
            let key_w = measure.width(action.key.label(), KEY, FontWeight::NORMAL, true);
            let mark = icon_mark(action.key, variant);
            let rest_w = match (variant, mark) {
                ('5' | '6', Some(_)) => ICON_W,
                _ => snap(word_w + 20.0),
            };
            let (word_x, key_x, key_box_x1, x1, gap) = if matches!(variant, '5' | '6') {
                (x + 10.0, x, x, x + rest_w, ICON_GAP)
            } else if variant == '3' {
                let box_w = key_w + 14.0;
                let word_x = x + box_w + KEY_GAP;
                (word_x, x + 7.0, x + box_w, word_x + word_w + KEY_GAP, 14.0)
            } else {
                let word_x = x + PAD;
                let key_x = word_x + word_w + KEY_GAP;
                (
                    word_x,
                    key_x,
                    x,
                    key_x + key_w + PAD,
                    if variant == '1' { 6.0 } else { 18.0 },
                )
            };
            let (word_x, key_x, key_box_x1, x1) =
                (snap(word_x), snap(key_x), snap(key_box_x1), snap(x1));
            slots.push(Slot {
                key: action.key,
                words,
                main: action.main,
                can: action.key != ActionKey::Hide,
                middle,
                x0: x,
                x1,
                word_x,
                word_w,
                key_x,
                key_box_x1,
                cursor_x: if variant == '2' && action.main {
                    x - 14.0 - CURSOR_W
                } else {
                    x
                },
                key_w,
                rest_w,
                mark,
            });
            x = x1 + gap;
        }
    }
    slots
}

#[derive(Clone, Copy, Debug, Default)]
struct Beat {
    look: ButtonLook,
    held: bool,
    since_press: f32,
    since_release: Option<f32>,
    since_cannot: Option<f32>,
    /// How far the word has come as help, 0 to 1.
    help: f32,
}

impl Beat {
    /// How far the light has wiped across (0 to 1).
    fn wipe(&self, slot: &Slot) -> f32 {
        if slot.can {
            self.look.lit
        } else {
            0.0
        }
    }

    /// How far the white of a press has shot across.
    fn white(&self, slot: &Slot, reduce: bool) -> f32 {
        if slot.can {
            press_sweep(self.held, self.since_press, self.since_release, reduce)
        } else {
            0.0
        }
    }

    fn sink(&self, slot: &Slot, reduce: bool) -> f32 {
        if slot.can {
            sink_px(self.held, self.since_release, reduce)
        } else {
            0.0
        }
    }

    fn shake(&self, slot: &Slot, reduce: bool) -> f32 {
        if slot.can {
            return 0.0;
        }
        self.since_cannot
            .map_or(0.0, |since| cannot_shake_dx(since, reduce))
    }

    fn dim(&self, colors: &PartsColors) -> Hsla {
        let dip = self.since_cannot.map_or(0.0, cannot_dip);
        mix(colors.text_quiet, colors.canvas, 0.52 + 0.28 * dip)
    }
}

/// The few colors every look uses.
struct Palette {
    graphite: Hsla,
    graphite_edge: Hsla,
    light: Hsla,
    light_edge: Hsla,
    bright: Hsla,
    white: Hsla,
    dark: Hsla,
    text: Hsla,
}

impl Palette {
    fn of(colors: &PartsColors) -> Self {
        let graphite = mix(colors.canvas, colors.white, 0.16);
        let light = mix(colors.accent, colors.white, 0.22);
        Palette {
            graphite,
            graphite_edge: mix(graphite, gpui::black(), 0.55),
            light,
            light_edge: mix(light, gpui::black(), 0.5),
            bright: mix(colors.accent, colors.white, 0.55),
            white: colors.white,
            dark: colors.canvas,
            text: colors.text,
        }
    }
}

struct Svg {
    out: String,
    clips: u32,
}

impl Svg {
    fn rect(&mut self, x: f32, y: f32, w: f32, h: f32, r: f32, fill: Hsla) {
        if w <= 0.0 || h <= 0.0 {
            return;
        }
        let _ = writeln!(
            self.out,
            "<rect x=\"{:.2}\" y=\"{:.2}\" width=\"{:.2}\" height=\"{:.2}\" rx=\"{r}\" fill=\"{}\"/>",
            snap(x),
            snap(y),
            snap(x + w) - snap(x),
            snap(y + h) - snap(y),
            rgba(fill, 1.0)
        );
    }

    /// A rectangle of `fill`, cut at `from` and `to` (a sharp wipe).
    #[allow(
        clippy::too_many_arguments,
        reason = "one wiped block in a check picture"
    )]
    fn wiped(&mut self, x: f32, y: f32, w: f32, h: f32, from: f32, to: f32, fill: Hsla) {
        let (from, to) = (from.max(x), to.min(x + w));
        if to - from < 0.5 {
            return;
        }
        self.clips += 1;
        let id = format!("w{}", self.clips);
        let _ = writeln!(
            self.out,
            "<clipPath id=\"{id}\"><rect x=\"{:.2}\" y=\"{:.2}\" width=\"{:.2}\" height=\"{:.2}\"/></clipPath>\n<g clip-path=\"url(#{id})\"><rect x=\"{:.2}\" y=\"{:.2}\" width=\"{:.2}\" height=\"{:.2}\" rx=\"{RADIUS}\" fill=\"{}\"/></g>",
            snap(from),
            snap(y),
            snap(to) - snap(from),
            snap(y + h) - snap(y),
            snap(x),
            snap(y),
            snap(x + w) - snap(x),
            snap(y + h) - snap(y),
            rgba(fill, 1.0)
        );
    }

    /// A 1 px outline.
    fn outline(&mut self, x: f32, y: f32, w: f32, h: f32, color: Hsla) {
        let _ = writeln!(
            self.out,
            "<rect x=\"{:.2}\" y=\"{:.2}\" width=\"{:.2}\" height=\"{:.2}\" rx=\"{RADIUS}\" fill=\"none\" stroke=\"{}\" stroke-width=\"1\"/>",
            snap(x) + 0.5,
            snap(y) + 0.5,
            snap(x + w) - snap(x) - 1.0,
            snap(y + h) - snap(y) - 1.0,
            rgba(color, 1.0)
        );
    }

    #[allow(
        clippy::too_many_arguments,
        reason = "a line of SVG text in a check picture"
    )]
    fn text(
        &mut self,
        x: f32,
        base: f32,
        mono: bool,
        bold: bool,
        fill: Hsla,
        body: &str,
        clip: Option<(f32, f32, f32)>,
    ) {
        let (family, size) = if mono {
            ("'JetBrains Mono'", KEY)
        } else {
            ("B612", WORDS)
        };
        let (open, close) = match clip {
            Some((from, to, middle)) => {
                self.clips += 1;
                let id = format!("t{}", self.clips);
                let _ = writeln!(
                    self.out,
                    "<clipPath id=\"{id}\"><rect x=\"{:.2}\" y=\"{:.2}\" width=\"{:.2}\" height=\"40\"/></clipPath>",
                    snap(from),
                    middle - 20.0,
                    snap(to) - snap(from)
                );
                (format!("<g clip-path=\"url(#{id})\">"), "</g>")
            }
            None => (String::new(), ""),
        };
        let _ = writeln!(
            self.out,
            "{open}<text x=\"{x:.2}\" y=\"{base:.2}\" font-family=\"{family}\" font-size=\"{size}\" font-weight=\"{}\" fill=\"{}\" xml:space=\"preserve\">{}</text>{close}",
            if bold { 700 } else { 400 },
            rgba(fill, 1.0),
            escape(body)
        );
    }

    /// The words and the key of an action. The light colors are used
    /// right of `edge`, the dark ones left of it (a sharp wipe).
    #[allow(clippy::too_many_arguments, reason = "the two inks of one action")]
    fn inks(
        &mut self,
        slot: &Slot,
        dx: f32,
        dy: f32,
        words: (Hsla, Hsla),
        key: (Hsla, Hsla),
        edge: f32,
        key_edge: f32,
    ) {
        let base = (slot.middle + BASE + dy).round();
        let top = slot.middle + dy;
        let piece = |this: &mut Svg,
                     x: f32,
                     mono: bool,
                     bold: bool,
                     ink: (Hsla, Hsla),
                     body: &str,
                     edge: f32,
                     w: f32| {
            let (x0, x1) = (x - 2.0, x + w + 2.0);
            if ink.0 == ink.1 || edge <= x0 {
                this.text(x + dx, base, mono, bold, ink.0, body, None);
            } else if edge >= x1 {
                this.text(x + dx, base, mono, bold, ink.1, body, None);
            } else {
                this.text(
                    x + dx,
                    base,
                    mono,
                    bold,
                    ink.0,
                    body,
                    Some((edge, x1 + 4.0, top)),
                );
                this.text(
                    x + dx,
                    base,
                    mono,
                    bold,
                    ink.1,
                    body,
                    Some((x0 - 4.0, edge, top)),
                );
            }
        };
        let key_w = slot.key.label().chars().count() as f32 * KEY * 0.6;
        piece(
            self,
            slot.word_x,
            false,
            slot.main,
            words,
            &slot.words,
            edge,
            slot.word_w,
        );
        piece(
            self,
            slot.key_x,
            true,
            false,
            key,
            slot.key.label(),
            key_edge,
            key_w,
        );
    }
}

/// Look `1`: every action stands on a solid block.
fn draw_1(
    slots: &[Slot],
    beats: &dyn Fn(ActionKey) -> Beat,
    colors: &PartsColors,
    reduce: bool,
) -> String {
    let p = Palette::of(colors);
    let mut svg = Svg {
        out: String::new(),
        clips: 0,
    };
    for slot in slots {
        let beat = beats(slot.key);
        let (wipe, white) = (beat.wipe(slot), beat.white(slot, reduce));
        let sink = beat.sink(slot, reduce);
        let dx = beat.shake(slot, reduce);
        let w = slot.x1 - slot.x0;
        let x = slot.x0 + dx;
        let top = slot.middle - BLOCK_H / 2.0;
        let body_h = BLOCK_H - EDGE_H;
        if !slot.can {
            let dim = beat.dim(colors);
            svg.outline(x, top, w, BLOCK_H, mix(dim, p.dark, 0.1));
            svg.inks(slot, dx, 0.0, (dim, dim), (dim, dim), 0.0, 0.0);
            continue;
        }
        let (base, edge_color) = if slot.main {
            (p.light, p.light_edge)
        } else {
            (p.graphite, p.graphite_edge)
        };
        // The lower edge, then the body that sinks onto it.
        svg.rect(x, top + EDGE_H, w, body_h, RADIUS, edge_color);
        let body_y = top + sink;
        svg.rect(x, body_y, w, body_h, RADIUS, base);
        let point_fill = if slot.main { p.bright } else { p.light };
        svg.wiped(x, body_y, w, body_h, x, x + w * wipe, point_fill);
        svg.wiped(x, body_y, w, body_h, x, x + w * white, p.white);
        let sweep = x + w * wipe.max(white);
        let (words, key) = if slot.main {
            let key = mix(p.dark, p.light, 0.4);
            ((p.dark, p.dark), (key, key))
        } else {
            (
                (p.text, p.dark),
                (mix(p.text, p.graphite, 0.5), mix(p.dark, p.light, 0.35)),
            )
        };
        svg.inks(slot, dx, sink - 1.0, words, key, sweep, sweep);
    }
    svg.out
}

/// Four small crisp marks at the corners of a rectangle.
fn marks(svg: &mut Svg, x: f32, y: f32, w: f32, h: f32, color: Hsla) {
    const ARM: f32 = 7.0;
    const THICK: f32 = 1.5;
    let (x1, y1) = (x + w, y + h);
    for (cx, cy, sx, sy) in [
        (x, y, 1.0, 1.0),
        (x1, y, -1.0, 1.0),
        (x, y1, 1.0, -1.0),
        (x1, y1, -1.0, -1.0),
    ] {
        let (hx, hy) = (
            if sx > 0.0 { cx } else { cx - ARM },
            if sy > 0.0 { cy } else { cy - THICK },
        );
        svg.rect(hx, hy, ARM, THICK, 0.0, color);
        let (vx, vy) = (
            if sx > 0.0 { cx } else { cx - THICK },
            if sy > 0.0 { cy } else { cy - ARM },
        );
        svg.rect(vx, vy, THICK, ARM, 0.0, color);
    }
}

/// Look `2`: plain words between four corner marks.
fn draw_2(
    slots: &[Slot],
    beats: &dyn Fn(ActionKey) -> Beat,
    colors: &PartsColors,
    reduce: bool,
) -> String {
    let p = Palette::of(colors);
    let mut svg = Svg {
        out: String::new(),
        clips: 0,
    };
    for slot in slots {
        let beat = beats(slot.key);
        let (wipe, white) = (beat.wipe(slot), beat.white(slot, reduce));
        let sink = beat.sink(slot, reduce);
        let dx = beat.shake(slot, reduce);
        let w = slot.x1 - slot.x0;
        let x = slot.x0 + dx;
        let top = slot.middle - BLOCK_H / 2.0;
        let dy = sink;
        if !slot.can {
            let dim = beat.dim(colors);
            marks(
                &mut svg,
                x - 4.0,
                top - 4.0 + dy,
                w + 8.0,
                BLOCK_H + 8.0,
                mix(dim, p.dark, 0.2),
            );
            svg.inks(slot, dx, 0.0, (dim, dim), (dim, dim), 0.0, 0.0);
            continue;
        }
        // The solid block shoots across: for the main action it starts as
        // the cursor block before the words.
        let (fill_l, fill_r, fill_h) = if slot.main {
            (
                lerp(slot.cursor_x, x, wipe),
                lerp(slot.cursor_x + CURSOR_W, x + w, wipe),
                lerp(CURSOR_H, BLOCK_H, wipe),
            )
        } else {
            (x, x + w * wipe, BLOCK_H)
        };
        let cursor_rest = mix(colors.accent, p.white, 0.15);
        let fill = if slot.main && wipe < 0.01 {
            cursor_rest
        } else if slot.main {
            mix(cursor_rest, p.bright, wipe)
        } else {
            p.light
        };
        let fy = slot.middle - fill_h / 2.0 + dy;
        svg.rect(fill_l, fy, fill_r - fill_l, fill_h, RADIUS, fill);
        if white > 0.0 {
            let wr = lerp(fill_l, x + w, white);
            svg.rect(fill_l, fy, wr - fill_l, fill_h, RADIUS, p.white);
        }
        let sweep = fill_r.max(x + w * white);
        // The marks close in on point and sit on the block's edge.
        let open = 4.0 * (1.0 - wipe.max(white));
        let mark_color = if wipe > 0.5 {
            mix(p.light, p.white, 0.4)
        } else if slot.main {
            mix(p.text, p.dark, 0.25)
        } else {
            mix(p.text, p.dark, 0.55)
        };
        marks(
            &mut svg,
            x - open,
            top - open + dy,
            w + 2.0 * open,
            BLOCK_H + 2.0 * open,
            mark_color,
        );
        let key = mix(p.text, p.dark, 0.5);
        svg.inks(
            slot,
            dx,
            dy,
            (p.text, p.dark),
            (key, mix(p.dark, p.light, 0.35)),
            sweep,
            sweep,
        );
    }
    svg.out
}

/// Look `3`: the key is the block, the block runs across the words.
fn draw_3(
    slots: &[Slot],
    beats: &dyn Fn(ActionKey) -> Beat,
    colors: &PartsColors,
    reduce: bool,
) -> String {
    let p = Palette::of(colors);
    let mut svg = Svg {
        out: String::new(),
        clips: 0,
    };
    for slot in slots {
        let beat = beats(slot.key);
        let wipe = beat.wipe(slot);
        let sink = beat.sink(slot, reduce);
        let flash = slot.can && white_flash(beat.held, beat.since_press, reduce);
        let dx = beat.shake(slot, reduce);
        let w = slot.x1 - slot.x0;
        let x = slot.x0 + dx;
        let top = slot.middle - CURSOR_H / 2.0 + sink;
        let box_w = slot.key_box_x1 - slot.x0;
        if !slot.can {
            let dim = beat.dim(colors);
            svg.outline(x, top, box_w, CURSOR_H, mix(dim, p.dark, 0.1));
            svg.inks(slot, dx, 0.0, (dim, dim), (dim, dim), 0.0, 0.0);
            continue;
        }
        let base = if slot.main { p.light } else { p.graphite };
        svg.rect(x, top, box_w, CURSOR_H, RADIUS, base);
        let point_fill = if slot.main { p.bright } else { p.light };
        svg.wiped(x, top, w, CURSOR_H, x, x + w * wipe, point_fill);
        if flash {
            svg.rect(x, top, w, CURSOR_H, RADIUS, p.white);
        }
        let sweep = if flash { x + w } else { x + w * wipe };
        // The key sits in the block: dark on a light block, light on graphite.
        let key = if slot.main {
            (p.dark, p.dark)
        } else {
            (p.text, p.dark)
        };
        let key_edge = if flash { x + w } else { x + w * wipe };
        svg.inks(slot, dx, sink, (p.text, p.dark), key, sweep, key_edge);
    }
    svg.out
}

/// The mark of an action in look `5` (a mark for all) or `6` (only where a
/// new person reads it without the word: rename and hide).
fn icon_mark(key: ActionKey, variant: char) -> Option<&'static Mark> {
    match (variant, key) {
        ('5', ActionKey::WalkThis | ActionKey::Walk) => Some(round5_marks::by_id("W3")),
        ('5' | '6', ActionKey::Rename) => Some(round5_marks::by_id("R2")),
        ('5' | '6', ActionKey::Hide) => Some(round5_marks::by_id("H3")),
        _ => None,
    }
}

/// Width of a block of look `5` or `6` now: `ext` is how far the key has
/// been revealed, `help` how far the word has come in place of the mark.
fn live_width(slot: &Slot, ext: f32, help: f32) -> f32 {
    let ext_w = slot.rest_w + slot.key_w + 8.0;
    let base = lerp(slot.rest_w, ext_w, ext);
    if slot.mark.is_some() {
        lerp(base, (slot.word_w + slot.key_w + 24.0).max(ext_w), help)
    } else {
        base
    }
}

/// Left and width of every block now. The lefts do not move: the room for
/// the key is kept after every block, and the word as help covers what is
/// next to it for as long as the pointer rests.
fn live_layout(slots: &[Slot], progress: &HashMap<ActionKey, (f32, f32)>) -> Vec<(f32, f32)> {
    slots
        .iter()
        .map(|slot| {
            let (ext, help) = progress.get(&slot.key).copied().unwrap_or((0.0, 0.0));
            (slot.x0, snap(live_width(slot, ext, help)))
        })
        .collect()
}

impl Svg {
    /// A mark in the light ink right of `edge` and the dark ink left of it.
    #[allow(clippy::too_many_arguments, reason = "one mark in two inks")]
    fn mark(
        &mut self,
        mark: &Mark,
        x: f32,
        y: f32,
        middle: f32,
        light: Hsla,
        dark: Hsla,
        edge: f32,
    ) {
        let size = 16.0;
        if light == dark || edge <= x {
            self.out
                .push_str(&round5_marks::draw(mark, x, y, 2.0, light));
        } else if edge >= x + size {
            self.out
                .push_str(&round5_marks::draw(mark, x, y, 2.0, dark));
        } else {
            for (from, to, color) in [(edge, x + size + 4.0, light), (x - 4.0, edge, dark)] {
                self.clips += 1;
                let id = format!("m{}", self.clips);
                let _ = writeln!(
                    self.out,
                    "<clipPath id=\"{id}\"><rect x=\"{:.2}\" y=\"{:.2}\" width=\"{:.2}\" height=\"60\"/></clipPath>\n<g clip-path=\"url(#{id})\">{}</g>",
                    snap(from),
                    middle - 30.0,
                    snap(to) - snap(from),
                    round5_marks::draw(mark, x, y, 2.0, color)
                );
            }
        }
    }
}

/// Looks `5` and `6`: blocks that hold a mark or a short word. The key
/// shows on point, and the word only as help after a rest.
fn draw_icons(
    slots: &[Slot],
    lives: &[(f32, f32)],
    beats: &dyn Fn(ActionKey) -> Beat,
    colors: &PartsColors,
    reduce: bool,
) -> String {
    let p = Palette::of(colors);
    let mut svg = Svg {
        out: String::new(),
        clips: 0,
    };
    let mut order: Vec<usize> = (0..slots.len()).collect();
    order.sort_by(|a, b| {
        let (ha, hb) = (
            beats(slots[*a].key).help > 0.02,
            beats(slots[*b].key).help > 0.02,
        );
        ha.cmp(&hb)
    });
    for n in order {
        let (slot, (lx, lw)) = (&slots[n], &lives[n]);
        let beat = beats(slot.key);
        let wipe = beat.wipe(slot);
        let help = if slot.can { beat.help } else { 0.0 };
        let sink = beat.sink(slot, reduce);
        let dx = beat.shake(slot, reduce);
        let (x, w) = (*lx + dx, *lw);
        let top = slot.middle - BLOCK_H / 2.0;
        let body_h = BLOCK_H - EDGE_H;
        if !slot.can {
            let dim = beat.dim(colors);
            svg.outline(x, top, w, BLOCK_H, mix(dim, p.dark, 0.1));
            match slot.mark {
                Some(mark) => svg.mark(mark, x + 6.0, top + 7.0, slot.middle, dim, dim, 0.0),
                None => svg.inks(slot, dx, 0.0, (dim, dim), (dim, dim), 0.0, 0.0),
            }
            continue;
        }
        let flash = white_flash(beat.held, beat.since_press, reduce);
        let (base, edge_color) = if slot.main {
            (p.light, p.light_edge)
        } else {
            (p.graphite, p.graphite_edge)
        };
        svg.rect(x, top + EDGE_H, w, body_h, RADIUS, edge_color);
        let body_y = top + sink;
        svg.rect(x, body_y, w, body_h, RADIUS, base);
        let point_fill = if slot.main { p.bright } else { p.light };
        // The square part is lit by a wipe from the left; what grew out of
        // it to the right is the cursor light, lit at once.
        svg.wiped(x, body_y, w, body_h, x, x + slot.rest_w * wipe, point_fill);
        if w > slot.rest_w {
            svg.wiped(
                x,
                body_y,
                w,
                body_h,
                x + slot.rest_w - 1.0,
                x + w,
                point_fill,
            );
        }
        if flash {
            svg.rect(x, body_y, w, body_h, RADIUS, p.white);
        }
        let lit_edge = if flash { x + w } else { x + slot.rest_w * wipe };
        let base_y = (slot.middle + BASE + sink - 1.0).round();
        let dark = p.dark;
        let light_ink = if slot.main { p.dark } else { p.text };
        match (slot.mark, help > 0.02) {
            (Some(mark), false) => {
                svg.mark(
                    mark,
                    x + 6.0,
                    body_y + 6.0,
                    slot.middle,
                    light_ink,
                    dark,
                    lit_edge,
                );
            }
            (Some(_), true) => {
                // The word comes in place of the mark, never beside it.
                svg.text(
                    x + 8.0,
                    base_y,
                    false,
                    slot.main,
                    dark,
                    &slot.words,
                    Some((x, x + w, slot.middle)),
                );
            }
            (None, _) => {
                let (wx0, wx1) = (x + 10.0, x + 10.0 + slot.word_w);
                if slot.main || lit_edge >= wx1 {
                    svg.text(wx0, base_y, false, slot.main, dark, &slot.words, None);
                } else if lit_edge <= wx0 {
                    svg.text(wx0, base_y, false, false, light_ink, &slot.words, None);
                } else {
                    svg.text(
                        wx0,
                        base_y,
                        false,
                        false,
                        light_ink,
                        &slot.words,
                        Some((lit_edge, wx1 + 4.0, slot.middle)),
                    );
                    svg.text(
                        wx0,
                        base_y,
                        false,
                        false,
                        dark,
                        &slot.words,
                        Some((x, lit_edge, slot.middle)),
                    );
                }
            }
        }
        // The key, revealed as the block grows (and moved over by the word).
        if wipe > 0.0 || flash {
            let key_x = if slot.mark.is_some() && help > 0.02 {
                x + 8.0 + slot.word_w + 8.0
            } else if slot.mark.is_some() {
                x + ICON_W
            } else {
                x + slot.rest_w
            };
            svg.text(
                key_x,
                base_y,
                true,
                false,
                dark,
                slot.key.label(),
                Some((x, x + w, slot.middle)),
            );
        }
    }
    svg.out
}

/// The scene of round 3 for look `1`, `2` or `3`.
#[test]
#[ignore]
fn parts_svg_writes_the_round5_clips() {
    use crate::canvas::parts::{sample, PartsState};
    use crate::canvas::parts_edit::{Answer as EditAnswer, EditKey};

    let Ok(out) = std::env::var("UND_PARTS_OUT") else {
        eprintln!("UND_PARTS_OUT is not set: nothing to write");
        return;
    };
    let out = PathBuf::from(out).join("round5");
    let theme = ThemeTokens::static_noir();
    let colors = PartsColors::of(&theme);
    let fonts = fonts_folder();
    let measure = FontMeasure::new(&fonts);
    let window = (1424.0_f32, 838.0_f32);
    let (root, picture) = sample::explained("svg-round5", |_| {});
    let mut state = PartsState::new();
    state.open(&root, Some(picture.clone()));
    assert!(state.show_by_feature());
    assert!(matches!(state.edit_key(EditKey::Tab), EditAnswer::Took));
    let mode = state.mode_now();
    let (scene, words) = mode.scene(&picture);

    let wanted = std::env::var("UND_PARTS_VARIANTS").unwrap_or("123".to_string());
    for variant in wanted.chars() {
        for reduce in [false, true] {
            let dir = out.join(if reduce {
                format!("G{variant}-less")
            } else {
                format!("G{variant}")
            });
            let frames = dir.join("frames");
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&frames).unwrap();
            let mut tracker: ButtonTracker<ActionKey> = ButtonTracker::with_feel(ButtonFeel {
                point_in_ms: if matches!(variant, '5' | '6') {
                    ICON_POINT_MS
                } else {
                    SELECT_MS
                },
                spent_by_release: false,
            });
            let mut slots: Vec<Slot> = Vec::new();
            let mut pointer: Pt = point(1040.0, 470.0);
            let mut events: Vec<String> = Vec::new();
            let mut press_at: HashMap<ActionKey, f32> = HashMap::new();
            let mut release_at: HashMap<ActionKey, f32> = HashMap::new();
            let mut cannot_at: HashMap<ActionKey, f32> = HashMap::new();
            let mut held: Option<ActionKey> = None;
            let mut pointed_at: HashMap<ActionKey, f32> = HashMap::new();
            let mut left_help: HashMap<ActionKey, (f32, f32)> = HashMap::new();
            let mut progress: HashMap<ActionKey, (f32, f32)> = HashMap::new();
            let mut last_over: Option<ActionKey> = None;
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
                    mode: mode.with(&picture, window.0, reduce),
                };
                let frame = build_frame(&input, &measure);
                let mut ops = frame.ops.clone();
                let actions = take_actions(&mut ops);
                if slots.is_empty() {
                    slots = slots_of(variant, &actions, &measure);
                    let main_middle = slots.iter().find(|s| s.main).map_or(0.0, |m| m.middle);
                    let rest = live_layout(&slots, &HashMap::new());
                    let row: Vec<(f32, f32)> = slots
                        .iter()
                        .zip(&rest)
                        .filter(|(s, _)| (s.middle - main_middle).abs() < 1.0)
                        .map(|(s, (x, w))| {
                            if matches!(variant, '5' | '6') {
                                (*x, *x + *w)
                            } else {
                                (s.hit().0, s.x1)
                            }
                        })
                        .collect();
                    let first = row.iter().map(|r| r.0).fold(f32::MAX, f32::min);
                    let last = row.iter().map(|r| r.1).fold(0.0_f32, f32::max);
                    eprintln!(
                        "G{variant}: the row of the main action is {:.0} wide",
                        last - first
                    );
                    let aim = |key: ActionKey| {
                        let n = slots
                            .iter()
                            .position(|s| s.key == key)
                            .expect("the action is on the screen");
                        if matches!(variant, '5' | '6') {
                            let (x, w) = rest[n];
                            point(x + (w - 6.0).min(20.0), slots[n].middle + 10.0)
                        } else {
                            slots[n].aim()
                        }
                    };
                    legs = vec![
                        (0.30, 0.50, aim(ActionKey::WalkThis)),
                        (1.90, 0.40, aim(ActionKey::Rename)),
                        (3.40, 0.40, aim(ActionKey::Hide)),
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
                let live = live_layout(&slots, &progress);
                let over = slots
                    .iter()
                    .enumerate()
                    .find(|(n, s)| {
                        let (x0, y0, x1, y1) = if matches!(variant, '5' | '6') {
                            // The help covers the neighbors but does not catch
                            // the pointer: a click goes to the block under it.
                            let ext = progress.get(&s.key).map_or(0.0, |p| p.0);
                            (
                                live[*n].0,
                                s.middle - 20.0,
                                live[*n].0 + snap(live_width(s, ext, 0.0)),
                                s.middle + 20.0,
                            )
                        } else {
                            s.hit()
                        };
                        pointer.x >= x0 && pointer.x < x1 && pointer.y >= y0 && pointer.y < y1
                    })
                    .map(|(_, s)| s.key);
                let can = |key: ActionKey| key != ActionKey::Hide;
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
                // Help: the word comes after a rest on a block, and goes when
                // the pointer leaves.
                let help_of =
                    |key: ActionKey,
                     pointed_at: &HashMap<ActionKey, f32>,
                     left_help: &HashMap<ActionKey, (f32, f32)>| {
                        if reduce || !matches!(variant, '5' | '6') {
                            return 0.0;
                        }
                        if let Some(at) = pointed_at.get(&key) {
                            let since = now_ms - at - HELP_AFTER_MS;
                            if since > 0.0 {
                                return select_sweep(since, false);
                            }
                            0.0
                        } else if let Some((at, value)) = left_help.get(&key) {
                            (value * (1.0 - ease_out_cubic((now_ms - at) / SELECT_MS))).max(0.0)
                        } else {
                            0.0
                        }
                    };
                if over != last_over {
                    if let Some(old) = last_over {
                        let value = help_of(old, &pointed_at, &left_help);
                        pointed_at.remove(&old);
                        left_help.insert(old, (now_ms, value));
                    }
                    if let Some(new) = over {
                        pointed_at.insert(new, now_ms);
                        left_help.remove(&new);
                    }
                    last_over = over;
                }
                for slot in &slots {
                    let ext = if slot.can {
                        tracker.look(slot.key, now_ms, reduce).lit
                    } else {
                        0.0
                    };
                    let help = if slot.can {
                        help_of(slot.key, &pointed_at, &left_help)
                    } else {
                        0.0
                    };
                    progress.insert(slot.key, (ext, help));
                }
                if !needed {
                    continue;
                }
                let beats = |key: ActionKey| Beat {
                    help: progress.get(&key).map_or(0.0, |p| p.1),
                    look: tracker.look(key, now_ms, reduce),
                    held: held == Some(key),
                    since_press: press_at.get(&key).map_or(0.0, |at| now_ms - at),
                    since_release: release_at.get(&key).map(|at| now_ms - at),
                    since_cannot: cannot_at.get(&key).map(|at| now_ms - at),
                };
                let layer = match variant {
                    '1' => draw_1(&slots, &beats, &colors, reduce),
                    '2' => draw_2(&slots, &beats, &colors, reduce),
                    '3' => draw_3(&slots, &beats, &colors, reduce),
                    _ => draw_icons(
                        &slots,
                        &live_layout(&slots, &progress),
                        &beats,
                        &colors,
                        reduce,
                    ),
                };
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
