//! Round 3 of issue #311: four looks for an action, drawn as SVG for the
//! clips the owner picks from.
//!
//! - `G` cursor: the light block of und's logo is the button's light.
//! - `H` light door: a slit of light opens into a lit panel.
//! - `I` glass button: a real button with travel, a shadow and a glow.
//! - `J` the picture answers: the button is quiet, the picture reacts.
//!
//! Only what GPUI draws: rectangles with corner radii, paths, linear
//! gradients, box shadows (a blurred rectangle) and opacity. The timings
//! are in `anim::button`.
//!
//! `UND_PARTS_OUT=<folder> UND_PARTS_VARIANTS=GHIJ cargo test -p
//! und-app-gpui parts_svg_writes_the_round3_clips -- --ignored` plays one
//! scene at 240 frames a second (60 fps, and a quarter of that speed) and
//! writes an SVG for each frame that a clip needs.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::path::PathBuf;

use gpui::{point, FontWeight, Hsla, Rgba};

use super::tests::{take_actions, RowAction};
use super::{escape, fonts_folder, to_svg, FontMeasure};
use crate::anim::button::{
    bob_dy, cannot_dip, cannot_shake_dx, cursor_spring, floor_ring, glass_dy, select_sweep,
    ButtonEvent, ButtonFeel, ButtonLook, ButtonTracker, FLOOR_RING_MS, GLASS_TRAVEL_PX, WIPE_IN_MS,
};
use crate::anim::{ease_out_cubic, lerp};
use crate::canvas::draw::shape::Pt;
use crate::canvas::parts_frame::{
    build_frame, mix, ActionKey, DrawOp, FrameInput, Measure, PartsColors, Thing, FIRST_CAMERA,
};
use crate::theme::ThemeTokens;

const WORDS_SIZE: f32 = 20.0;
const KEY_SIZE: f32 = 16.0;
/// The letters sit this far under the middle of the row.
const BASELINE: f32 = 7.0;
/// The width of the light block that is the cursor, and its height.
const BLOCK_W: f32 = 9.0;
const BLOCK_H: f32 = 26.0;
/// The room in front of the words for the light block.
const CURSOR_ROOM: f32 = 22.0;

pub(super) fn rgba(color: Hsla, alpha: f32) -> String {
    let c = Rgba::from(color);
    let byte = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    format!(
        "rgba({},{},{},{:.3})",
        byte(c.r),
        byte(c.g),
        byte(c.b),
        (c.a * alpha).clamp(0.0, 1.0)
    )
}

pub(super) fn smooth(x: f32) -> f32 {
    let x = x.clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

pub(super) fn with_alpha(color: Hsla, alpha: f32) -> Hsla {
    Hsla { a: alpha, ..color }
}

/// Where one action stands in a look, and what it is.
#[derive(Clone, Debug)]
struct Slot {
    key: ActionKey,
    words: String,
    x0: f32,
    x1: f32,
    words_x: f32,
    words_w: f32,
    key_x: f32,
    middle: f32,
    main: bool,
    /// Can it be done now? (In the clips, "hide it" cannot.)
    can: bool,
}

impl Slot {
    /// Where a click counts.
    fn hit(&self, variant: char) -> (f32, f32, f32, f32) {
        let (left, right, half) = match variant {
            'G' => (0.0, 8.0, 20.0),
            'J' => (8.0, 8.0, 20.0),
            'H' => (0.0, 0.0, 20.0),
            _ => (0.0, 0.0, 21.0),
        };
        (
            self.x0 - left,
            self.middle - half,
            self.x1 + right,
            self.middle + half,
        )
    }

    fn center(&self, variant: char) -> Pt {
        let (x0, y0, x1, y1) = self.hit(variant);
        point((x0 + x1) / 2.0, (y0 + y1) / 2.0)
    }
}

/// The slots of every action of the frame, row by row.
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
        let (pad, gap, inner) = match variant {
            'G' => (0.0, 30.0, 12.0),
            'H' => (16.0, 10.0, 14.0),
            'I' => (18.0, 12.0, 14.0),
            _ => (0.0, 34.0, 12.0),
        };
        let mut x = match variant {
            // Beside a name the block keeps clear of the name's last letter.
            'G' if row[0].left > 200.0 => row[0].left - 8.0,
            'G' => row[0].left - CURSOR_ROOM,
            _ => row[0].left,
        };
        for action in row {
            let weight = if action.main {
                FontWeight::BOLD
            } else {
                FontWeight::NORMAL
            };
            let words_w = measure.width(&action.words, WORDS_SIZE, weight, false);
            let key_w = measure.width(action.key.label(), KEY_SIZE, FontWeight::NORMAL, true);
            let room = if variant == 'G' { CURSOR_ROOM } else { pad };
            let words_x = x + room;
            let key_x = words_x + words_w + inner;
            let x1 = key_x + key_w + if variant == 'G' { 0.0 } else { pad };
            slots.push(Slot {
                key: action.key,
                words: action.words.clone(),
                x0: x,
                x1,
                words_x,
                words_w,
                key_x,
                middle,
                main: action.main,
                can: action.key != ActionKey::Hide,
            });
            x = x1 + gap;
        }
    }
    slots
}

/// Everything a look needs to know about one action at one moment.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Beat {
    pub(super) look: ButtonLook,
    /// The mouse button is down on it.
    pub(super) held: bool,
    pub(super) since_press: f32,
    pub(super) since_cannot: Option<f32>,
}

/// The light block of look `G`.
#[derive(Clone, Copy, Debug)]
struct Cursor {
    /// Left edge of the block.
    x: f32,
    /// How lit it is, 0 to 1.
    alpha: f32,
    /// Pixels a second it moves at.
    speed: f32,
}

#[allow(
    clippy::too_many_arguments,
    reason = "a line of SVG text in a check picture"
)]
pub(super) fn put(
    svg: &mut String,
    x: f32,
    base: f32,
    mono: bool,
    bold: bool,
    fill: &str,
    text: &str,
    clip: Option<&str>,
) {
    let (family, size) = if mono {
        ("'JetBrains Mono'", KEY_SIZE)
    } else {
        ("B612", WORDS_SIZE)
    };
    let clip = clip.map_or(String::new(), |id| format!(" clip-path=\"url(#{id})\""));
    let _ = writeln!(
        svg,
        "<text x=\"{x:.2}\" y=\"{base:.2}\" font-family=\"{family}\" font-size=\"{size}\" font-weight=\"{}\" fill=\"{fill}\" xml:space=\"preserve\"{clip}>{}</text>",
        if bold { 700 } else { 400 },
        escape(text)
    );
}

pub(super) const DEFS: &str = "<defs>\n\
<filter id=\"bl3\" x=\"-50%\" y=\"-50%\" width=\"200%\" height=\"200%\"><feGaussianBlur stdDeviation=\"3\"/></filter>\n\
<filter id=\"bl5\" x=\"-50%\" y=\"-50%\" width=\"200%\" height=\"200%\"><feGaussianBlur stdDeviation=\"5\"/></filter>\n\
<filter id=\"bl8\" x=\"-50%\" y=\"-50%\" width=\"200%\" height=\"200%\"><feGaussianBlur stdDeviation=\"8\"/></filter>\n\
<linearGradient id=\"capN\" x1=\"0\" y1=\"0\" x2=\"0\" y2=\"1\"><stop offset=\"0\" stop-color=\"rgb(214,228,250)\" stop-opacity=\".25\"/><stop offset=\"1\" stop-color=\"rgb(150,170,205)\" stop-opacity=\".09\"/></linearGradient>\n\
<linearGradient id=\"capM\" x1=\"0\" y1=\"0\" x2=\"0\" y2=\"1\"><stop offset=\"0\" stop-color=\"rgb(128,182,250)\" stop-opacity=\".52\"/><stop offset=\"1\" stop-color=\"rgb(60,110,190)\" stop-opacity=\".30\"/></linearGradient>\n\
<linearGradient id=\"baseG\" x1=\"0\" y1=\"0\" x2=\"0\" y2=\"1\"><stop offset=\"0\" stop-color=\"#0b0e15\"/><stop offset=\"1\" stop-color=\"#1d2533\"/></linearGradient>\n\
<linearGradient id=\"edgeG\" x1=\"0\" y1=\"0\" x2=\"0\" y2=\"1\"><stop offset=\"0\" stop-color=\"#ffffff\" stop-opacity=\".8\"/><stop offset=\".35\" stop-color=\"#ffffff\" stop-opacity=\".16\"/><stop offset=\"1\" stop-color=\"#ffffff\" stop-opacity=\".05\"/></linearGradient>\n\
<linearGradient id=\"doorG\" x1=\"0\" y1=\"0\" x2=\"0\" y2=\"1\"><stop offset=\"0\" stop-color=\"rgb(150,196,250)\" stop-opacity=\".16\"/><stop offset=\"1\" stop-color=\"rgb(150,196,250)\" stop-opacity=\".46\"/></linearGradient>\n\
<linearGradient id=\"sheen\" x1=\"0\" y1=\"0\" x2=\"0\" y2=\"1\"><stop offset=\"0\" stop-color=\"#ffffff\" stop-opacity=\".18\"/><stop offset=\"1\" stop-color=\"#ffffff\" stop-opacity=\"0\"/></linearGradient>\n\
</defs>\n";

/// The colors of the words and the key of one action at rest, lit, and
/// when it cannot be done.
struct Tones {
    words: Hsla,
    key: Hsla,
}

fn tones(slot: &Slot, beat: &Beat, colors: &PartsColors) -> Tones {
    let words_rest = if slot.main {
        colors.text
    } else {
        mix(colors.text, colors.canvas, 0.15)
    };
    let key_rest = if slot.main {
        colors.accent
    } else {
        colors.text_quiet
    };
    if !slot.can {
        let dip = beat.since_cannot.map_or(0.0, cannot_dip);
        return Tones {
            words: mix(colors.text_quiet, colors.canvas, 0.52 + 0.28 * dip),
            key: mix(colors.text_quiet, colors.canvas, 0.62 + 0.25 * dip),
        };
    }
    let lit = beat.look.lit;
    let flash = beat.look.flash;
    Tones {
        words: mix(words_rest, colors.white, lit.max(flash)),
        key: mix(key_rest, colors.white, (lit * 0.5).max(flash)),
    }
}

/// How far the block has shot across the words of a pressed action.
fn selection(beat: &Beat, reduce: bool) -> f32 {
    if beat.held {
        return select_sweep(beat.since_press, reduce);
    }
    match (beat.look.flourish, reduce) {
        (Some(p), false) => 1.0 - ease_out_cubic(p),
        _ => 0.0,
    }
}

fn shake(slot: &Slot, beat: &Beat, reduce: bool) -> f32 {
    if slot.can {
        return 0.0;
    }
    beat.since_cannot
        .map_or(0.0, |since| cannot_shake_dx(since, reduce))
}

/// Look `G`: the light block of the logo.
fn draw_g(
    slots: &[Slot],
    beats: &dyn Fn(ActionKey) -> Beat,
    cursor: &Cursor,
    colors: &PartsColors,
    reduce: bool,
) -> String {
    let mut svg = String::from(DEFS);
    let mut dark_texts = String::new();
    let mut block: Option<(f32, f32, f32, f32, f32)> = None; // x0, x1, height, selection, after
    for slot in slots {
        let beat = beats(slot.key);
        let tone = tones(slot, &beat, colors);
        let dx = shake(slot, &beat, reduce);
        let base = slot.middle + BASELINE;
        put(
            &mut svg,
            slot.words_x + dx,
            base,
            false,
            slot.main,
            &rgba(tone.words, 1.0),
            &slot.words,
            None,
        );
        put(
            &mut svg,
            slot.key_x + dx,
            base,
            true,
            false,
            &rgba(tone.key, 1.0),
            slot.key.label(),
            None,
        );
        let sel = selection(&beat, reduce);
        if sel > 0.0 && slot.can {
            let after = beat.look.flourish.map_or(0.0, |p| (1.0 - p) * (1.0 - p));
            let rest_x0 = slot.x0 + 6.0;
            let left = lerp(rest_x0, slot.words_x - 7.0, smooth(sel));
            let right = lerp(rest_x0 + BLOCK_W, slot.words_x + slot.words_w + 7.0, sel);
            let height = lerp(BLOCK_H, 31.0, sel);
            block = Some((left, right, height, sel, after));
            let id = format!("dark{}", slot.key.label());
            let _ = writeln!(
                dark_texts,
                "<clipPath id=\"{id}\"><rect x=\"{left:.2}\" y=\"{:.2}\" width=\"{:.2}\" height=\"{height:.2}\"/></clipPath>",
                slot.middle - height / 2.0,
                right - left
            );
            put(
                &mut dark_texts,
                slot.words_x,
                base,
                false,
                slot.main,
                &rgba(colors.canvas, 1.0),
                &slot.words,
                Some(&id),
            );
        }
    }
    // The block: the cursor at rest, stretched while it selects.
    if cursor.alpha > 0.01 {
        let slot_y = slots
            .iter()
            .min_by(|a, b| {
                (a.x0 - cursor.x)
                    .abs()
                    .partial_cmp(&(b.x0 - cursor.x).abs())
                    .unwrap()
            })
            .map(|s| s.middle)
            .unwrap_or(0.0);
        let smear = if reduce {
            0.0
        } else {
            (cursor.speed.abs() * 0.012).min(9.0)
        };
        let (x0, x1, height, sel, after) = block.unwrap_or((
            cursor.x - smear / 2.0,
            cursor.x + BLOCK_W + smear / 2.0,
            BLOCK_H * (0.45 + 0.55 * cursor.alpha),
            0.0,
            0.0,
        ));
        let bright = (0.15 + 0.4 * sel + 0.3 * after).min(1.0);
        let fill = mix(colors.accent, colors.white, bright);
        let glow = cursor.alpha * (0.62 + 0.3 * sel + 0.55 * after);
        let y0 = slot_y - height / 2.0;
        let _ = writeln!(
            svg,
            "<rect x=\"{:.2}\" y=\"{:.2}\" width=\"{:.2}\" height=\"{:.2}\" rx=\"3\" fill=\"{}\" filter=\"url(#bl8)\"/>",
            x0 - 5.0,
            y0 - 4.0,
            x1 - x0 + 10.0,
            height + 8.0,
            rgba(colors.accent, glow.min(1.0))
        );
        let _ = writeln!(
            svg,
            "<rect x=\"{x0:.2}\" y=\"{y0:.2}\" width=\"{:.2}\" height=\"{height:.2}\" rx=\"2\" fill=\"{}\"/>",
            x1 - x0,
            rgba(fill, cursor.alpha.min(1.0))
        );
    }
    svg.push_str(&dark_texts);
    svg
}

/// Look `J`: plain words, bright on point. The picture does the rest.
fn draw_j(
    slots: &[Slot],
    beats: &dyn Fn(ActionKey) -> Beat,
    colors: &PartsColors,
    reduce: bool,
) -> String {
    let mut svg = String::new();
    for slot in slots {
        let beat = beats(slot.key);
        let tone = tones(slot, &beat, colors);
        let dx = shake(slot, &beat, reduce);
        let dy = if slot.can { beat.look.dy_px } else { 0.0 };
        let base = slot.middle + BASELINE + dy;
        put(
            &mut svg,
            slot.words_x + dx,
            base,
            false,
            slot.main,
            &rgba(tone.words, 1.0),
            &slot.words,
            None,
        );
        put(
            &mut svg,
            slot.key_x + dx,
            base,
            true,
            false,
            &rgba(tone.key, 1.0),
            slot.key.label(),
            None,
        );
    }
    svg
}

/// Look `H`: a door of light opens behind the words.
fn draw_h(
    slots: &[Slot],
    beats: &dyn Fn(ActionKey) -> Beat,
    colors: &PartsColors,
    reduce: bool,
) -> String {
    let mut svg = String::from(DEFS);
    let mut text = String::new();
    let flood_color = mix(colors.accent, colors.white, 0.82);
    for slot in slots {
        let beat = beats(slot.key);
        let look = beat.look;
        let w_full = slot.x1 - slot.x0;
        let (top, bottom) = (slot.middle - 20.0, slot.middle + 20.0);
        let cx = (slot.x0 + slot.x1) / 2.0;
        let k = if slot.can { look.lit } else { 0.0 };
        let (w, flood, alpha) = if !slot.can {
            (0.0, 0.0, 0.0)
        } else if beat.held {
            (w_full + 8.0, 1.0, 1.0)
        } else if let Some(p) = look.flourish {
            let close = smooth((p / 0.75).min(1.0));
            (
                lerp(w_full + 8.0, 2.0, close),
                1.0 - p,
                1.0 - smooth((p - 0.5) / 0.5),
            )
        } else {
            (2.0_f32.max(w_full * k), 0.0, (k * 8.0).min(1.0))
        };
        let mut panel: Option<(f32, f32, f32, f32)> = None;
        if alpha > 0.003 {
            let x = cx - w / 2.0;
            let (y0, y1) = if beat.held {
                (top - 4.0, bottom + 4.0)
            } else {
                (top, bottom)
            };
            // The light on the floor under the button.
            let floor = (0.62 * k.max(flood) + 0.25 * flood) * alpha;
            let _ = writeln!(
                svg,
                "<ellipse cx=\"{cx:.2}\" cy=\"{:.2}\" rx=\"{:.2}\" ry=\"{:.2}\" fill=\"{}\" filter=\"url(#bl8)\"/>",
                bottom + 9.0,
                w * 0.58 + 22.0,
                10.0 + 4.0 * flood,
                rgba(colors.accent, floor.min(1.0))
            );
            // The glow around the door.
            let _ = writeln!(
                svg,
                "<rect x=\"{:.2}\" y=\"{:.2}\" width=\"{:.2}\" height=\"{:.2}\" rx=\"6\" fill=\"{}\" filter=\"url(#bl8)\"/>",
                x - 10.0,
                y0 - 8.0,
                w + 20.0,
                y1 - y0 + 16.0,
                rgba(colors.accent, ((0.20 + 0.34 * flood) * alpha).min(1.0))
            );
            // The panel: light pooling toward the floor, and the flood
            // over it.
            let _ = writeln!(
                svg,
                "<rect x=\"{x:.2}\" y=\"{y0:.2}\" width=\"{w:.2}\" height=\"{:.2}\" fill=\"url(#doorG)\" opacity=\"{alpha:.3}\"/>",
                y1 - y0
            );
            let _ = writeln!(
                svg,
                "<rect x=\"{x:.2}\" y=\"{y0:.2}\" width=\"{w:.2}\" height=\"{:.2}\" fill=\"{}\"/>",
                y1 - y0,
                rgba(flood_color, flood * alpha)
            );
            panel = Some((x, y0, w, y1 - y0));
            // The jambs: the two edges of the door.
            let jamb = rgba(mix(colors.accent, colors.white, 0.65), 0.85 * alpha);
            for edge in [x, x + w] {
                let _ = writeln!(
                    svg,
                    "<line x1=\"{edge:.2}\" y1=\"{y0:.2}\" x2=\"{edge:.2}\" y2=\"{y1:.2}\" stroke=\"{jamb}\" stroke-width=\"1.6\"/>",
                );
            }
            for edge in [y0, y1] {
                let _ = writeln!(
                    svg,
                    "<line x1=\"{x:.2}\" y1=\"{edge:.2}\" x2=\"{:.2}\" y2=\"{edge:.2}\" stroke=\"{}\" stroke-width=\"1\"/>",
                    x + w,
                    rgba(mix(colors.accent, colors.white, 0.65), 0.22 * alpha)
                );
            }
        }
        // The words: light, and dark where the flooded door is behind them.
        let invert = smooth((flood - 0.35) / 0.3);
        let tone = tones(slot, &beat, colors);
        let dark_words = colors.canvas;
        let dark_key = mix(colors.canvas, colors.accent, 0.3);
        let dx = shake(slot, &beat, reduce);
        let base = slot.middle + BASELINE;
        put(
            &mut text,
            slot.words_x + dx,
            base,
            false,
            slot.main,
            &rgba(tone.words, 1.0),
            &slot.words,
            None,
        );
        put(
            &mut text,
            slot.key_x + dx,
            base,
            true,
            false,
            &rgba(tone.key, 1.0),
            slot.key.label(),
            None,
        );
        if let (Some((x, y, w, h)), true) = (panel, invert > 0.01) {
            let id = format!("door{}", slot.key.label());
            let _ = writeln!(
                text,
                "<clipPath id=\"{id}\"><rect x=\"{x:.2}\" y=\"{y:.2}\" width=\"{w:.2}\" height=\"{h:.2}\"/></clipPath>\n<g opacity=\"{invert:.3}\">"
            );
            put(
                &mut text,
                slot.words_x + dx,
                base,
                false,
                slot.main,
                &rgba(dark_words, 1.0),
                &slot.words,
                Some(&id),
            );
            put(
                &mut text,
                slot.key_x + dx,
                base,
                true,
                false,
                &rgba(dark_key, 1.0),
                slot.key.label(),
                Some(&id),
            );
            text.push_str("</g>\n");
        }
    }
    svg.push_str(&text);
    svg
}

/// Look `I`: a glass button with travel.
fn draw_i(
    slots: &[Slot],
    beats: &dyn Fn(ActionKey) -> Beat,
    colors: &PartsColors,
    reduce: bool,
) -> String {
    let mut svg = String::from(DEFS);
    for slot in slots {
        let beat = beats(slot.key);
        let look = beat.look;
        let w = slot.x1 - slot.x0;
        let top = slot.middle - 21.0;
        let rx = 9.0;
        let cap_h = 37.0;
        let can = slot.can;
        let lit = if can { look.lit } else { 0.0 };
        let dx = shake(slot, &beat, reduce);
        let (x0, _x1) = (slot.x0 + dx, slot.x1 + dx);
        let lift = if reduce || !can {
            0.0
        } else {
            lit * (1.0 - look.edge)
        };
        let dy = if can { glass_dy(&look) - lift } else { 0.0 };
        let press = (dy / GLASS_TRAVEL_PX).clamp(0.0, 1.0);
        let live = if can { 1.0 } else { 0.38 };
        // The shadow under it shrinks as it goes down.
        let _ = writeln!(
            svg,
            "<rect x=\"{:.2}\" y=\"{:.2}\" width=\"{:.2}\" height=\"{:.2}\" rx=\"8\" fill=\"rgba(0,0,0,{:.3})\" filter=\"url(#bl5)\"/>",
            x0 + 5.0,
            top + 36.0 + 9.0 - 6.0 * press,
            w - 10.0,
            10.0,
            (0.62 - 0.27 * press) * live
        );
        // The base: the dark lip under the cap.
        let _ = writeln!(
            svg,
            "<rect x=\"{x0:.2}\" y=\"{:.2}\" width=\"{w:.2}\" height=\"38\" rx=\"{rx}\" fill=\"url(#baseG)\" opacity=\"{live:.3}\"/>",
            top + 4.0
        );
        let _ = writeln!(
            svg,
            "<rect x=\"{:.2}\" y=\"{:.2}\" width=\"{:.2}\" height=\"37\" rx=\"{:.1}\" fill=\"none\" stroke=\"rgba(255,255,255,{:.3})\"/>",
            x0 + 0.5,
            top + 4.5,
            w - 1.0,
            rx - 0.5,
            0.07 * live
        );
        // The cap.
        let cap_top = top + dy;
        let fill = if slot.main && can {
            "url(#capM)"
        } else {
            "url(#capN)"
        };
        let _ = writeln!(
            svg,
            "<rect x=\"{x0:.2}\" y=\"{cap_top:.2}\" width=\"{w:.2}\" height=\"{cap_h}\" rx=\"{rx}\" fill=\"{fill}\" opacity=\"{live:.3}\"/>"
        );
        if can {
            // A step lighter under the pointer.
            let _ = writeln!(
                svg,
                "<rect x=\"{x0:.2}\" y=\"{cap_top:.2}\" width=\"{w:.2}\" height=\"{cap_h}\" rx=\"{rx}\" fill=\"rgba(230,240,255,{:.3})\"/>",
                0.07 * lit
            );
        }
        // The inner glow while it is held.
        let glow = if can { look.flash } else { 0.0 };
        if glow > 0.003 {
            let id = format!("cap{}", slot.key.label());
            let _ = writeln!(
                svg,
                "<clipPath id=\"{id}\"><rect x=\"{x0:.2}\" y=\"{cap_top:.2}\" width=\"{w:.2}\" height=\"{cap_h}\" rx=\"{rx}\"/></clipPath>\n<g clip-path=\"url(#{id})\"><rect x=\"{:.2}\" y=\"{:.2}\" width=\"{:.2}\" height=\"{:.2}\" rx=\"{rx}\" fill=\"none\" stroke=\"{}\" stroke-width=\"14\" filter=\"url(#bl5)\"/><rect x=\"{x0:.2}\" y=\"{cap_top:.2}\" width=\"{w:.2}\" height=\"{cap_h}\" fill=\"{}\"/></g>",
                x0 - 1.0,
                cap_top - 1.0,
                w + 2.0,
                cap_h + 2.0,
                rgba(mix(colors.accent, colors.white, 0.35), glow),
                rgba(colors.accent, 0.30 * glow)
            );
        }
        // The bright top edge and the dark lower edge.
        let top_edge = (0.75 + 0.25 * lit) * live;
        let _ = writeln!(
            svg,
            "<rect x=\"{:.2}\" y=\"{:.2}\" width=\"{:.2}\" height=\"{:.2}\" rx=\"{:.1}\" fill=\"none\" stroke=\"url(#edgeG)\" stroke-width=\"1.3\" opacity=\"{top_edge:.3}\"/>",
            x0 + 0.65,
            cap_top + 0.65,
            w - 1.3,
            cap_h - 1.3,
            rx - 0.65
        );
        let _ = writeln!(
            svg,
            "<line x1=\"{:.2}\" y1=\"{:.2}\" x2=\"{:.2}\" y2=\"{:.2}\" stroke=\"rgba(0,0,0,{:.3})\" stroke-width=\"2\"/>",
            x0 + rx,
            cap_top + cap_h - 1.0,
            x0 + w - rx,
            cap_top + cap_h - 1.0,
            0.55 * live
        );
        if can && lit > 0.003 {
            let _ = writeln!(
                svg,
                "<rect x=\"{:.2}\" y=\"{:.2}\" width=\"{:.2}\" height=\"{:.2}\" rx=\"{:.1}\" fill=\"none\" stroke=\"{}\" stroke-width=\"1\"/>",
                x0 - 0.5,
                cap_top - 0.5,
                w + 1.0,
                cap_h + 1.0,
                rx + 0.5,
                rgba(colors.accent, 0.45 * lit)
            );
        }
        // The words ride on the cap.
        let tone = tones(slot, &beat, colors);
        let base = cap_top + cap_h / 2.0 + BASELINE;
        put(
            &mut svg,
            slot.words_x + dx,
            base,
            false,
            slot.main,
            &rgba(tone.words, 1.0),
            &slot.words,
            None,
        );
        put(
            &mut svg,
            slot.key_x + dx,
            base,
            true,
            false,
            &rgba(tone.key, 1.0),
            slot.key.label(),
            None,
        );
    }
    svg
}

pub(super) fn shift(op: &mut DrawOp, dy: f32) {
    match op {
        DrawOp::Polygon { points, .. } | DrawOp::Ring { points, .. } => {
            for p in points.iter_mut() {
                p.y += dy;
            }
        }
        DrawOp::Line { from, to, .. } => {
            from.y += dy;
            to.y += dy;
        }
        DrawOp::Ellipse { center, .. } => center.y += dy,
        DrawOp::Rect { bounds, .. } => bounds.origin.y += dy,
        DrawOp::Text { at, .. } => at.y += dy,
        DrawOp::Key { origin, .. } => origin.y += dy,
    }
}

/// How the picture answers (look `J`): what the pointed action acts on
/// lights, and a pressed action sends a ring of light over the floor
/// that makes the blocks it passes go up and down once.
struct Answer {
    walk_lit: f32,
    rename_lit: f32,
    /// Where the pressed button is, and milliseconds since the press.
    ring: Option<(Pt, f32)>,
}

const FEATURE: &str = "uploading a video";
/// The floor is a plane seen from the side: a circle on it is an ellipse
/// this much flatter.
const FLATTEN: f32 = 0.577;
/// How far the ring spreads on the floor, in pixels.
const RING_REACH: f32 = 760.0;
/// Blocks farther than this from the button do not move.
const BOB_REACH: f32 = 900.0;

pub(super) fn inside(point: Pt, ring: &[Pt]) -> bool {
    let mut inside = false;
    let mut j = ring.len() - 1;
    for i in 0..ring.len() {
        let (a, b) = (ring[i], ring[j]);
        if (a.y > point.y) != (b.y > point.y)
            && point.x < (b.x - a.x) * (point.y - a.y) / (b.y - a.y) + a.x
        {
            inside = !inside;
        }
        j = i;
    }
    inside
}

pub(super) fn area(ring: &[Pt]) -> f32 {
    let mut sum = 0.0;
    let mut j = ring.len() - 1;
    for i in 0..ring.len() {
        sum += (ring[j].x + ring[i].x) * (ring[j].y - ring[i].y);
        j = i;
    }
    (sum / 2.0).abs()
}

fn answer_picture(
    ops: &mut Vec<DrawOp>,
    colors: &PartsColors,
    measure: &dyn Measure,
    answer: &Answer,
    reduce: bool,
) {
    let found = ops.iter().find_map(|op| match op {
        DrawOp::Text {
            what: Thing::FeatureName(g),
            text,
            ..
        } if text == FEATURE => Some(*g),
        _ => None,
    });
    let ground = found.expect("the feature is on the picture");
    // The middle of every block of the picture.
    let mut sums: Vec<(Thing, f32, f32, f32)> = Vec::new();
    for op in ops.iter() {
        let (Thing::Block(b), DrawOp::Polygon { points, .. }) = (op.what(), op) else {
            continue;
        };
        let key = Thing::Block(b);
        let n = points.len() as f32;
        let (x, y) = points
            .iter()
            .fold((0.0, 0.0), |(x, y), p| (x + p.x, y + p.y));
        match sums.iter_mut().find(|(t, ..)| *t == key) {
            Some(entry) => {
                entry.1 += x;
                entry.2 += y;
                entry.3 += n;
            }
            None => sums.push((key, x, y, n)),
        }
    }
    let middles: Vec<(Thing, Pt)> = sums
        .iter()
        .map(|(thing, x, y, n)| (*thing, point(x / n, y / n + 12.0)))
        .collect();
    // The strip of the feature, and the blocks standing on it.
    let strip: Vec<Pt> = ops
        .iter()
        .filter_map(|op| match op {
            DrawOp::Polygon {
                points,
                what: Thing::Ground(g),
                ..
            } if *g == ground => Some(points.clone()),
            _ => None,
        })
        .max_by(|a, b| area(a).partial_cmp(&area(b)).unwrap())
        .unwrap_or_default();
    // The feature's name and strip light up.
    let name_lit = answer.rename_lit.max(answer.walk_lit * 0.55);
    let mut underline: Option<(usize, Pt, f32)> = None;
    for (index, op) in ops.iter_mut().enumerate() {
        if let DrawOp::Text {
            what: Thing::FeatureName(g),
            color,
            at,
            size,
            weight,
            mono,
            text,
            ..
        } = op
        {
            if *g == ground {
                *color = mix(*color, colors.white, name_lit);
                if answer.rename_lit > 0.01 {
                    let width = measure.width(text, *size, *weight, *mono);
                    underline = Some((index, *at, width));
                }
            }
        }
    }
    if let Some((index, at, width)) = underline {
        ops.insert(
            index + 1,
            DrawOp::Rect {
                bounds: gpui::Bounds::new(
                    point(at.x, at.y + 26.0),
                    gpui::size(width * answer.rename_lit, 3.0),
                ),
                radius: 1.5,
                fill: with_alpha(mix(colors.accent, colors.white, 0.3), 1.0),
                border: None,
                what: Thing::FeatureName(ground),
            },
        );
    }
    if answer.walk_lit > 0.003 {
        for op in ops.iter_mut() {
            let (Thing::Block(b), DrawOp::Polygon { fill, .. }) = (op.what(), &mut *op) else {
                continue;
            };
            let on_strip = middles
                .iter()
                .find(|(t, _)| *t == Thing::Block(b))
                .is_some_and(|(_, m)| inside(*m, &strip));
            if on_strip {
                *fill = mix(*fill, colors.white, 0.22 * answer.walk_lit);
            }
        }
        let mut at = ops.len();
        while at > 0 {
            at -= 1;
            let lit = match &ops[at] {
                DrawOp::Polygon {
                    points,
                    what: Thing::Ground(g),
                    ..
                } if *g == ground => Some(points.clone()),
                _ => None,
            };
            if let Some(points) = lit {
                ops.insert(
                    at + 1,
                    DrawOp::Polygon {
                        points,
                        fill: with_alpha(colors.accent, 0.20 * answer.walk_lit),
                        edge: Some(with_alpha(
                            mix(colors.accent, colors.white, 0.3),
                            0.95 * answer.walk_lit,
                        )),
                        what: Thing::Ground(ground),
                    },
                );
            }
        }
    }
    // The ring and the blocks it passes.
    let Some((origin, since)) = answer.ring else {
        return;
    };
    if floor_ring(since, reduce).is_none() {
        return;
    }
    let bobs: Vec<(Thing, f32)> = middles
        .iter()
        .map(|(thing, m)| {
            let d = ((m.x - origin.x).powi(2) + ((m.y - origin.y) / FLATTEN).powi(2)).sqrt();
            // When the ring is at that distance: the ease inverted.
            let share = (d / RING_REACH).min(1.0);
            let passed_ms = (1.0 - (1.0 - share).cbrt()) * FLOOR_RING_MS;
            let fall = (1.0 - d / BOB_REACH).clamp(0.0, 1.0);
            (*thing, bob_dy(since - passed_ms, reduce) * fall)
        })
        .collect();
    for op in ops.iter_mut() {
        let wanted = match op.what() {
            Thing::Block(b) => Some(Thing::Block(b)),
            Thing::BlockName(b) => Some(Thing::Block(b)),
            _ => None,
        };
        if let Some(thing) = wanted {
            if let Some((_, dy)) = bobs.iter().find(|(t, _)| *t == thing) {
                if dy.abs() > 0.001 {
                    shift(op, *dy);
                }
            }
        }
    }
}

/// The ring itself, as SVG over the picture.
fn ring_svg(origin: Pt, since_ms: f32, colors: &PartsColors, reduce: bool) -> String {
    let Some(progress) = floor_ring(since_ms, reduce) else {
        return String::new();
    };
    let r = 18.0 + (RING_REACH - 18.0) * progress;
    let fade = (1.0 - progress).powf(1.3);
    let mut svg = String::new();
    let _ = writeln!(
        svg,
        "<ellipse cx=\"{:.2}\" cy=\"{:.2}\" rx=\"{r:.2}\" ry=\"{:.2}\" fill=\"none\" stroke=\"{}\" stroke-width=\"7\" filter=\"url(#bl5)\"/>",
        origin.x,
        origin.y,
        r * FLATTEN,
        rgba(colors.accent, 0.8 * fade)
    );
    let _ = writeln!(
        svg,
        "<ellipse cx=\"{:.2}\" cy=\"{:.2}\" rx=\"{r:.2}\" ry=\"{:.2}\" fill=\"none\" stroke=\"{}\" stroke-width=\"{:.2}\"/>",
        origin.x,
        origin.y,
        r * FLATTEN,
        rgba(mix(colors.accent, colors.white, 0.55), 0.95 * fade),
        1.2 + 1.4 * fade
    );
    svg
}

pub(super) const ARROW: &str = "M0 0 L0 17 L4.5 13 L8 20.5 L10.6 19.4 L7.2 12 L12.5 12 Z";
pub(super) const HAND: &str = "M-1 -1 C-1 -3 1 -3 1 -1 L1 6 L1 4 C1 2.5 3.5 2.5 3.5 4 L3.5 5 C3.5 3.5 6 3.5 6 5 L6 6 C6 4.6 8.5 4.6 8.5 6 L8.5 14 C8.5 17.5 6.5 19.5 3.5 19.5 L1 19.5 C-1.5 19.5 -2.6 18 -3.6 16 L-6.5 10.5 C-7.2 9 -5.6 8.2 -4.6 9.2 L-1 12.5 Z";

pub(super) const FPS: f32 = 240.0;
pub(super) const TOTAL_S: f32 = 6.0;
/// The stretches played again at a quarter of the speed, in seconds.
pub(super) const SLOW: [(f32, f32); 3] = [(0.55, 1.85), (1.85, 3.35), (4.15, 4.85)];

/// The scene of the clips, played at 240 frames a second.
#[test]
#[ignore]
fn parts_svg_writes_the_round3_clips() {
    use crate::canvas::parts::{sample, PartsState};
    use crate::canvas::parts_edit::{Answer as EditAnswer, EditKey};

    let Ok(out) = std::env::var("UND_PARTS_OUT") else {
        eprintln!("UND_PARTS_OUT is not set: nothing to write");
        return;
    };
    let out = PathBuf::from(out).join("round3");
    let theme = ThemeTokens::static_noir();
    let colors = PartsColors::of(&theme);
    let fonts = fonts_folder();
    let measure = FontMeasure::new(&fonts);
    let window = (1424.0_f32, 838.0_f32);
    let (root, picture) = sample::explained("svg-round3", |_| {});
    let mut state = PartsState::new();
    state.open(&root, Some(picture.clone()));
    assert!(state.show_by_feature());
    assert!(matches!(state.edit_key(EditKey::Tab), EditAnswer::Took));
    let mode = state.mode_now();
    let (scene, words) = mode.scene(&picture);

    let wanted = std::env::var("UND_PARTS_VARIANTS").unwrap_or("GHIJ".to_string());
    for variant in wanted.chars() {
        for reduce in [false, true] {
            let dir = out.join(if reduce {
                format!("{variant}-less")
            } else {
                variant.to_string()
            });
            let frames = dir.join("frames");
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&frames).unwrap();
            let mut tracker: ButtonTracker<ActionKey> =
                ButtonTracker::with_feel(if variant == 'H' {
                    ButtonFeel {
                        point_in_ms: WIPE_IN_MS,
                        spent_by_release: true,
                    }
                } else {
                    ButtonFeel::default()
                });
            let mut slots: Vec<Slot> = Vec::new();
            let mut pointer: Pt = point(1040.0, 470.0);
            let mut events: Vec<String> = Vec::new();
            let mut press_at: HashMap<ActionKey, f32> = HashMap::new();
            let mut held: Option<ActionKey> = None;
            let mut cannot_at: HashMap<ActionKey, f32> = HashMap::new();
            let mut cursor_from = 0.0_f32;
            let mut cursor_to = 0.0_f32;
            let mut cursor_since = -1000.0_f32;
            let mut cursor_last = 0.0_f32;
            let mut ring: Option<(Pt, f32)> = None;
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
                    let center = |key: ActionKey| {
                        slots
                            .iter()
                            .find(|s| s.key == key)
                            .expect("the action is on the screen")
                            .center(variant)
                    };
                    let (walk, rename, hide) = (
                        center(ActionKey::WalkThis),
                        center(ActionKey::Rename),
                        center(ActionKey::Hide),
                    );
                    legs = vec![
                        (0.30, 0.50, walk),
                        (1.90, 0.40, rename),
                        (3.40, 0.40, hide),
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
                let over = slots
                    .iter()
                    .find(|s| {
                        let (x0, y0, x1, y1) = s.hit(variant);
                        pointer.x >= x0 && pointer.x < x1 && pointer.y >= y0 && pointer.y < y1
                    })
                    .map(|s| s.key);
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
                        ButtonEvent::PointedAt(key) if can(key) => {
                            let alpha = slots
                                .iter()
                                .filter(|s| s.can)
                                .map(|s| tracker.look(s.key, now_ms, reduce).lit)
                                .fold(0.0_f32, f32::max);
                            let slot = slots.iter().find(|s| s.key == key).unwrap();
                            cursor_to = slot.x0 + 6.0;
                            cursor_from = if alpha > 0.05 { cursor_last } else { cursor_to };
                            cursor_since = now_ms;
                        }
                        ButtonEvent::Pressed(key) => {
                            press_at.insert(key, now_ms);
                            held = Some(key);
                            let slot = slots.iter().find(|s| s.key == key).unwrap();
                            ring =
                                Some((point(slot.center(variant).x, slot.middle + 10.0), now_ms));
                        }
                        ButtonEvent::Released(_) => held = None,
                        ButtonEvent::CannotDo(key) => {
                            cannot_at.insert(key, now_ms);
                        }
                        _ => {}
                    }
                }
                // What is needed from this step on.
                let in_slow = SLOW.iter().any(|(a, b)| t >= *a && t < *b);
                let on_grid = j % 4 == 0;
                if !(on_grid || (in_slow && !reduce)) {
                    // Keep the cursor honest on the steps that are not drawn.
                    let spring = cursor_spring(now_ms - cursor_since, reduce);
                    cursor_last = cursor_from + (cursor_to - cursor_from) * spring;
                    continue;
                }
                let beats = |key: ActionKey| Beat {
                    look: tracker.look(key, now_ms, reduce),
                    held: held == Some(key),
                    since_press: press_at.get(&key).map_or(0.0, |at| now_ms - at),
                    since_cannot: cannot_at.get(&key).map(|at| now_ms - at),
                };
                let spring = cursor_spring(now_ms - cursor_since, reduce);
                let cursor_x = cursor_from + (cursor_to - cursor_from) * spring;
                let speed = (cursor_x - cursor_last) * FPS;
                cursor_last = cursor_x;
                let alpha = slots
                    .iter()
                    .filter(|s| s.can)
                    .map(|s| tracker.look(s.key, now_ms, reduce).lit)
                    .fold(0.0_f32, f32::max);
                let cursor = Cursor {
                    x: cursor_x,
                    alpha,
                    speed,
                };
                let mut under = String::new();
                if variant == 'J' {
                    let lit_of = |key: ActionKey| tracker.look(key, now_ms, reduce).lit;
                    answer_picture(
                        &mut ops,
                        &colors,
                        &measure,
                        &Answer {
                            walk_lit: lit_of(ActionKey::WalkThis),
                            rename_lit: lit_of(ActionKey::Rename),
                            ring: ring.map(|(at, since)| (at, now_ms - since)),
                        },
                        reduce,
                    );
                    if let Some((at, since)) = ring {
                        under.push_str(DEFS);
                        under.push_str(&ring_svg(at, now_ms - since, &colors, reduce));
                    }
                }
                let layer = match variant {
                    'G' => draw_g(&slots, &beats, &cursor, &colors, reduce),
                    'H' => draw_h(&slots, &beats, &colors, reduce),
                    'I' => draw_i(&slots, &beats, &colors, reduce),
                    _ => draw_j(&slots, &beats, &colors, reduce),
                };
                let mut svg = to_svg(&ops, window.0, window.1, colors.canvas, &fonts);
                let glyph = if over.is_some_and(can) { HAND } else { ARROW };
                let hand = format!(
                    "<g transform=\"translate({:.1} {:.1}) scale(1.1)\"><path d=\"{glyph}\" fill=\"#ffffff\" stroke=\"#000000\" stroke-width=\"1.2\" stroke-linejoin=\"round\"/></g>\n",
                    pointer.x, pointer.y
                );
                let end = svg.rfind("</svg>").unwrap();
                svg.insert_str(end, &format!("{under}{layer}{hand}"));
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
