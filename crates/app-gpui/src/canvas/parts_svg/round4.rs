//! Round 4 of issue #311: three looks for an action that follow what the
//! owner said about round 3 (too wide, too wordy, cheap; the cursor was the
//! best start) and the picture's own labels.
//!
//! - `K` liquid cursor: plain short words; the cursor light flows to the
//!   pointed word and stretches into a glass capsule around it.
//! - `L` glass bubbles: compact capsules that are always there; the main
//!   one has an aura that breathes.
//! - `M` aura only: no capsule, a soft pool of light under each word.
//!
//! The picture's route labels ("POST /scans") are capsules 19 high with a
//! corner radius of 9.5 (all the way round), a 1 px white edge at 18
//! percent, a near black fill, and text of 11.5 in the mono face. The
//! lights on its bridges are `colors.light` (pale blue-white). The buttons
//! use the same shape family, the same edge, and that light.
//!
//! `UND_PARTS_OUT=<folder> UND_PARTS_VARIANTS=KLM cargo test -p
//! und-app-gpui parts_svg_writes_the_round4_clips -- --ignored` plays the
//! scene of round 3 (240 steps a second) and writes the SVG frames.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::path::PathBuf;

use gpui::{point, FontWeight, Hsla, Rgba};

use super::round3::{rgba, smooth, ARROW, FPS, HAND, SLOW, TOTAL_S};
use super::tests::{take_actions, RowAction};
use super::{escape, fonts_folder, to_svg, FontMeasure};
use crate::anim::button::{
    bloom, breath, cannot_dip, cannot_shake_dx, cursor_spring, ripple, squash, ButtonEvent,
    ButtonLook, ButtonTracker, LIQUID_LAG_MS,
};
use crate::anim::lerp;
use crate::canvas::draw::shape::Pt;
use crate::canvas::parts_frame::{
    build_frame, mix, ActionKey, DrawOp, FrameInput, Measure, PartsColors, Thing, FIRST_CAMERA,
};
use crate::theme::ThemeTokens;

const WORDS: f32 = 18.0;
const KEY: f32 = 12.0;
/// The height of a capsule: a little more than the picture's 19 high
/// labels, still all the way round.
const CAP_H: f32 = 34.0;
const PAD: f32 = 12.0;
const KEY_GAP: f32 = 8.0;

/// The words as short as the owner asked for.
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
    x0: f32,
    x1: f32,
    word_x: f32,
    word_w: f32,
    key_x: f32,
}

impl Slot {
    /// Where a click counts: the capsule, or the word and some room.
    fn hit(&self, variant: char) -> (f32, f32, f32, f32) {
        let pad = if variant == 'M' { 14.0 } else { 0.0 };
        (
            self.x0 - pad,
            self.middle - 20.0,
            self.x1 + pad,
            self.middle + 20.0,
        )
    }

    /// Where the hand aims: low and to the right, so it does not cover the
    /// word.
    fn center(&self, variant: char) -> Pt {
        let (_, _, x1, _) = self.hit(variant);
        let x = if variant == 'M' {
            self.word_x + self.word_w + 6.0
        } else {
            x1 - 2.0
        };
        point(x, self.middle + 10.0)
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
        let mut x = match (variant, has_main) {
            // Room before the first word for the resting light of look K.
            ('K', true) => row[0].left + 14.0,
            ('M', _) => row[0].left + 2.0,
            _ => row[0].left,
        };
        for action in row {
            let weight = if action.main {
                FontWeight::BOLD
            } else {
                FontWeight::NORMAL
            };
            let words = short(action.key, &action.words);
            let word_w = measure.width(&words, WORDS, weight, false);
            let key_w = measure.width(action.key.label(), KEY, FontWeight::NORMAL, true);
            let (word_x, key_x, x1, gap) = if variant == 'M' {
                (x, x, x + word_w, 32.0)
            } else {
                let word_x = x + PAD;
                let key_x = word_x + word_w + KEY_GAP;
                (
                    word_x,
                    key_x,
                    key_x + key_w + PAD,
                    if variant == 'K' { 14.0 } else { 8.0 },
                )
            };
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
}

impl Beat {
    fn squash(&self, reduce: bool) -> f32 {
        squash(self.held, self.since_press, self.since_release, reduce)
    }

    fn bloom(&self, reduce: bool) -> f32 {
        bloom(self.held, self.since_press, self.since_release, reduce)
    }
}

fn shake(slot: &Slot, beat: &Beat, reduce: bool) -> f32 {
    if slot.can {
        return 0.0;
    }
    beat.since_cannot
        .map_or(0.0, |since| cannot_shake_dx(since, reduce))
}

/// The color of the words of one action.
fn word_color(slot: &Slot, beat: &Beat, colors: &PartsColors, lit: f32) -> Hsla {
    if !slot.can {
        let dip = beat.since_cannot.map_or(0.0, cannot_dip);
        return mix(colors.text_quiet, colors.canvas, 0.52 + 0.28 * dip);
    }
    let rest = if slot.main {
        colors.text
    } else {
        mix(colors.text, colors.canvas, 0.15)
    };
    mix(rest, colors.white, lit.max(beat.look.flash))
}

#[allow(
    clippy::too_many_arguments,
    reason = "a line of SVG text in a check picture"
)]
fn text(
    svg: &mut String,
    x: f32,
    base: f32,
    size: f32,
    mono: bool,
    bold: bool,
    fill: &str,
    body: &str,
) {
    let family = if mono { "'JetBrains Mono'" } else { "B612" };
    let _ = writeln!(
        svg,
        "<text x=\"{x:.2}\" y=\"{base:.2}\" font-family=\"{family}\" font-size=\"{size}\" font-weight=\"{}\" fill=\"{fill}\" xml:space=\"preserve\">{}</text>",
        if bold { 700 } else { 400 },
        escape(body)
    );
}

const DEFS: &str = "<defs>\n\
<filter id=\"b2\" x=\"-60%\" y=\"-150%\" width=\"220%\" height=\"400%\"><feGaussianBlur stdDeviation=\"2\"/></filter>\n\
<filter id=\"b3\" x=\"-60%\" y=\"-150%\" width=\"220%\" height=\"400%\"><feGaussianBlur stdDeviation=\"3\"/></filter>\n\
<filter id=\"b5\" x=\"-60%\" y=\"-150%\" width=\"220%\" height=\"400%\"><feGaussianBlur stdDeviation=\"5\"/></filter>\n\
<filter id=\"b7\" x=\"-60%\" y=\"-150%\" width=\"220%\" height=\"400%\"><feGaussianBlur stdDeviation=\"7\"/></filter>\n\
<filter id=\"b14\" x=\"-60%\" y=\"-150%\" width=\"220%\" height=\"400%\"><feGaussianBlur stdDeviation=\"14\"/></filter>\n\
<filter id=\"b26\" x=\"-60%\" y=\"-150%\" width=\"220%\" height=\"400%\"><feGaussianBlur stdDeviation=\"26\"/></filter>\n\
<linearGradient id=\"gl\" x1=\"0\" y1=\"0\" x2=\"0\" y2=\"1\"><stop offset=\"0\" stop-color=\"rgb(214,228,250)\" stop-opacity=\".18\"/><stop offset=\"1\" stop-color=\"rgb(150,170,205)\" stop-opacity=\".06\"/></linearGradient>\n\
<linearGradient id=\"glm\" x1=\"0\" y1=\"0\" x2=\"0\" y2=\"1\"><stop offset=\"0\" stop-color=\"rgb(160,204,250)\" stop-opacity=\".36\"/><stop offset=\"1\" stop-color=\"rgb(90,140,215)\" stop-opacity=\".15\"/></linearGradient>\n\
<linearGradient id=\"rim\" x1=\"0\" y1=\"0\" x2=\"0\" y2=\"1\"><stop offset=\"0\" stop-color=\"#ffffff\" stop-opacity=\".78\"/><stop offset=\".4\" stop-color=\"#ffffff\" stop-opacity=\".2\"/><stop offset=\"1\" stop-color=\"#ffffff\" stop-opacity=\".08\"/></linearGradient>\n\
<linearGradient id=\"under\" x1=\"0\" y1=\"0\" x2=\"0\" y2=\"1\"><stop offset=\".45\" stop-color=\"rgb(150,196,250)\" stop-opacity=\"0\"/><stop offset=\"1\" stop-color=\"rgb(150,196,250)\" stop-opacity=\".30\"/></linearGradient>\n\
<linearGradient id=\"blk\" x1=\"0\" y1=\"0\" x2=\"0\" y2=\"1\"><stop offset=\"0\" stop-color=\"rgb(226,240,255)\"/><stop offset=\".55\" stop-color=\"rgb(150,196,250)\"/><stop offset=\"1\" stop-color=\"rgb(98,150,226)\"/></linearGradient>\n</defs>\n";

/// A blurred rounded rectangle. The filter box is made large enough by an
/// invisible rectangle around it, so no glow is cut off.
#[allow(
    clippy::too_many_arguments,
    reason = "one blurred rectangle in a check picture"
)]
fn blurred(svg: &mut String, x: f32, y: f32, w: f32, h: f32, r: f32, fill: &str, sigma: u32) {
    let pad = sigma as f32 * 4.0;
    let _ = writeln!(
        svg,
        "<g filter=\"url(#b{sigma})\"><rect x=\"{x:.2}\" y=\"{y:.2}\" width=\"{w:.2}\" height=\"{h:.2}\" rx=\"{r:.2}\" fill=\"{fill}\"/><rect x=\"{:.2}\" y=\"{:.2}\" width=\"{:.2}\" height=\"{:.2}\" fill=\"rgba(0,0,0,0)\"/></g>",
        x - pad,
        y - pad,
        w + 2.0 * pad,
        h + 2.0 * pad
    );
}

/// The glow of the lights of the picture around a capsule: four soft
/// layers, a wide faint one to a tight bright one. `level` is 0 to about 2.
#[allow(
    clippy::too_many_arguments,
    reason = "one stack of glows in a check picture"
)]
fn glow_stack(
    svg: &mut String,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    r: f32,
    colors: &PartsColors,
    level: f32,
) {
    if level < 0.004 {
        return;
    }
    let core = mix(colors.light, colors.accent, 0.35);
    for (sigma, pad, alpha, color) in [
        (26_u32, 16.0_f32, 0.14_f32, colors.accent),
        (14, 8.0, 0.26, colors.accent),
        (7, 3.0, 0.40, core),
        (3, 0.0, 0.50, colors.light),
    ] {
        blurred(
            svg,
            x - pad,
            y - pad,
            w + 2.0 * pad,
            h + 2.0 * pad,
            r + pad,
            &rgba(color, (alpha * level).min(1.0)),
            sigma,
        );
    }
}

/// The shape of the liquid cursor of look `K` (`morph` 0 is the block that
/// rests before the main action, 1 is a capsule).
#[derive(Clone, Copy, Debug)]
struct Liquid {
    l: f32,
    r: f32,
    h: f32,
    cy: f32,
    morph: f32,
}

/// A flight of the liquid from one shape to another: the side it moves
/// toward leads, the other side follows a moment later, so it stretches.
#[derive(Clone, Copy, Debug)]
struct Flight {
    from: Liquid,
    to: Liquid,
    since_ms: f32,
}

impl Flight {
    fn at(&self, now_ms: f32, reduce: bool) -> Liquid {
        let since = now_ms - self.since_ms;
        let lead = cursor_spring(since, reduce);
        let trail = cursor_spring(since - LIQUID_LAG_MS, reduce);
        let right_leads = (self.to.l + self.to.r) >= (self.from.l + self.from.r);
        let (spring_l, spring_r) = if right_leads {
            (trail, lead)
        } else {
            (lead, trail)
        };
        Liquid {
            l: lerp(self.from.l, self.to.l, spring_l),
            r: lerp(self.from.r, self.to.r, spring_r),
            h: lerp(self.from.h, self.to.h, lead),
            cy: lerp(self.from.cy, self.to.cy, lead),
            morph: lerp(self.from.morph, self.to.morph, lead.clamp(0.0, 1.0)),
        }
    }
}

fn capsule_of(slot: &Slot) -> Liquid {
    Liquid {
        l: slot.x0,
        r: slot.x1,
        h: CAP_H,
        cy: slot.middle,
        morph: 1.0,
    }
}

/// The resting light: a block before the main action.
fn rest_of(slots: &[Slot]) -> Option<Liquid> {
    slots.iter().find(|s| s.main).map(|s| Liquid {
        l: s.x0 - 12.0,
        r: s.x0 - 3.0,
        h: 26.0,
        cy: s.middle,
        morph: 0.0,
    })
}

/// Look `K`: the liquid cursor.
fn draw_k(
    slots: &[Slot],
    beats: &dyn Fn(ActionKey) -> Beat,
    cap: Option<Liquid>,
    colors: &PartsColors,
    now_ms: f32,
    reduce: bool,
) -> String {
    let mut svg = String::from(DEFS);
    let owner = slots
        .iter()
        .filter(|s| s.can)
        .map(|s| (s.key, beats(s.key).look.lit))
        .filter(|(_, lit)| *lit > 0.02)
        .max_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(key, _)| key);
    // The ripples of light along the row, under everything.
    for slot in slots {
        let beat = beats(slot.key);
        if !slot.can {
            continue;
        }
        if let Some(since) = beat.since_release {
            for (lag, strength) in [(0.0_f32, 1.0_f32), (120.0, 0.55)] {
                if let Some(p) = ripple(since - lag, reduce) {
                    let cx = (slot.x0 + slot.x1) / 2.0;
                    let rx = 26.0 + 240.0 * p;
                    let ry = 15.0 + 9.0 * p;
                    let fade = (1.0 - p).powf(1.4) * strength;
                    let _ = writeln!(
                        svg,
                        "<ellipse cx=\"{cx:.2}\" cy=\"{:.2}\" rx=\"{rx:.2}\" ry=\"{ry:.2}\" fill=\"none\" stroke=\"{}\" stroke-width=\"12\" filter=\"url(#b7)\"/>\n<ellipse cx=\"{cx:.2}\" cy=\"{:.2}\" rx=\"{rx:.2}\" ry=\"{ry:.2}\" fill=\"none\" stroke=\"{}\" stroke-width=\"3\" filter=\"url(#b2)\"/>",
                        slot.middle,
                        rgba(colors.accent, 0.34 * fade),
                        slot.middle,
                        rgba(colors.light, 0.55 * fade),
                    );
                }
            }
        }
    }
    // The capsule, squashed and glowing.
    if let Some(cap) = cap {
        let owner_beat = owner.map(beats).unwrap_or_default();
        let sq = 0.04 * owner_beat.squash(reduce);
        let bl = owner_beat.bloom(reduce);
        let (sx, sy) = (1.0 + 0.5 * sq, 1.0 - sq);
        let cx = (cap.l + cap.r) / 2.0;
        let (w, h) = (cap.r - cap.l, cap.h);
        let (x, y) = (cap.l, cap.cy - h / 2.0);
        let morph = cap.morph.clamp(0.0, 1.0);
        let radius = lerp(2.0, h / 2.0, morph);
        let level = lerp(breath(now_ms, reduce), 0.75, morph) + 0.9 * bl;
        let _ = writeln!(
            svg,
            "<g transform=\"translate({cx:.2} {:.2}) scale({sx:.4} {sy:.4}) translate({:.2} {:.2})\">",
            cap.cy, -cx, -cap.cy
        );
        glow_stack(&mut svg, x, y, w, h, radius, colors, level);
        // The block that is the cursor: bright at rest, gone as it
        // becomes glass, so the words over it stay readable.
        let _ = writeln!(
            svg,
            "<rect x=\"{x:.2}\" y=\"{y:.2}\" width=\"{w:.2}\" height=\"{h:.2}\" rx=\"{radius:.2}\" fill=\"url(#blk)\" opacity=\"{:.3}\"/>",
            (1.0 - morph * 1.2).clamp(0.0, 1.0)
        );
        if morph > 0.01 {
            let _ = writeln!(
                svg,
                "<clipPath id=\"kcap\"><rect x=\"{x:.2}\" y=\"{y:.2}\" width=\"{w:.2}\" height=\"{h:.2}\" rx=\"{radius:.2}\"/></clipPath>\n<g opacity=\"{morph:.3}\"><rect x=\"{x:.2}\" y=\"{y:.2}\" width=\"{w:.2}\" height=\"{h:.2}\" rx=\"{radius:.2}\" fill=\"rgba(11,11,16,.55)\"/><rect x=\"{x:.2}\" y=\"{y:.2}\" width=\"{w:.2}\" height=\"{h:.2}\" rx=\"{radius:.2}\" fill=\"url(#glm)\"/><rect x=\"{x:.2}\" y=\"{y:.2}\" width=\"{w:.2}\" height=\"{h:.2}\" rx=\"{radius:.2}\" fill=\"url(#under)\"/>",
            );
            // The light inside the glass, along its edge.
            let _ = writeln!(
                svg,
                "<g clip-path=\"url(#kcap)\"><rect x=\"{:.2}\" y=\"{:.2}\" width=\"{:.2}\" height=\"{:.2}\" rx=\"{radius:.2}\" fill=\"none\" stroke=\"{}\" stroke-width=\"10\" filter=\"url(#b5)\"/></g>",
                x - 1.0,
                y - 1.0,
                w + 2.0,
                h + 2.0,
                rgba(mix(colors.accent, colors.light, 0.3), (0.34 + 0.4 * bl).min(1.0))
            );
            let _ = writeln!(
                svg,
                "<rect x=\"{:.2}\" y=\"{:.2}\" width=\"{:.2}\" height=\"{:.2}\" rx=\"{:.2}\" fill=\"none\" stroke=\"rgba(255,255,255,.2)\" stroke-width=\"1\"/><rect x=\"{:.2}\" y=\"{:.2}\" width=\"{:.2}\" height=\"{:.2}\" rx=\"{:.2}\" fill=\"none\" stroke=\"url(#rim)\" stroke-width=\"1.1\"/></g>",
                x + 0.5,
                y + 0.5,
                w - 1.0,
                h - 1.0,
                (radius - 0.5).max(0.0),
                x + 1.4,
                y + 1.4,
                w - 2.8,
                h - 2.8,
                (radius - 1.4).max(0.0)
            );
        }
        svg.push_str("</g>\n");
    }
    // The words, and the key that fades in at the right end.
    let morph = cap.map_or(0.0, |c| c.morph);
    for slot in slots {
        let beat = beats(slot.key);
        let owned = owner == Some(slot.key);
        let lit = if owned { beat.look.lit } else { 0.0 };
        let dx = shake(slot, &beat, reduce);
        text(
            &mut svg,
            slot.word_x + dx,
            slot.middle + 6.2,
            WORDS,
            false,
            slot.main,
            &rgba(word_color(slot, &beat, colors, lit), 1.0),
            &slot.words,
        );
        let shown = if owned && slot.can {
            lit * smooth((morph - 0.3) / 0.6)
        } else {
            0.0
        };
        if shown > 0.01 {
            text(
                &mut svg,
                slot.key_x - (1.0 - shown) * 7.0,
                slot.middle + 4.4,
                KEY,
                true,
                false,
                &rgba(mix(colors.light, colors.white, 0.4), shown * 0.9),
                slot.key.label(),
            );
        }
    }
    svg
}

/// Look `L`: glass bubbles, always there.
fn draw_l(
    slots: &[Slot],
    beats: &dyn Fn(ActionKey) -> Beat,
    colors: &PartsColors,
    now_ms: f32,
    reduce: bool,
) -> String {
    let mut svg = String::from(DEFS);
    let mut over = String::new();
    for slot in slots {
        let beat = beats(slot.key);
        let look = beat.look;
        let can = slot.can;
        let lit = if can { look.lit } else { 0.0 };
        let sq = 0.06 * beat.squash(reduce);
        let bl = if can { beat.bloom(reduce) } else { 0.0 };
        let (w, h) = (slot.x1 - slot.x0, CAP_H);
        let dx = shake(slot, &beat, reduce);
        let (x, y) = (slot.x0 + dx, slot.middle - h / 2.0);
        let cx = x + w / 2.0;
        let lift = if reduce || !can || beat.held {
            0.0
        } else {
            1.5 * lit
        };
        let radius = h / 2.0;
        let live = if can { 1.0 } else { 0.38 };
        let (sx, sy) = (1.0 + 0.5 * sq, 1.0 - sq);
        let _ = writeln!(
            svg,
            "<g transform=\"translate({cx:.2} {:.2}) scale({sx:.4} {sy:.4}) translate({:.2} {:.2})\">",
            slot.middle - lift,
            -cx,
            -slot.middle
        );
        if can {
            // Soft shadow under the bubble: two layers.
            blurred(
                &mut svg,
                x + 4.0,
                y + h - 6.0 + 7.0,
                w - 8.0,
                8.0,
                4.0,
                "rgba(0,0,0,.55)",
                7,
            );
            blurred(
                &mut svg,
                x + 8.0,
                y + h - 2.0,
                w - 16.0,
                4.0,
                2.0,
                "rgba(0,0,0,.5)",
                3,
            );
            // The aura: breathing behind the main bubble, and a smaller
            // one that comes with the pointer on the others.
            let aura = if slot.main {
                0.40 * breath(now_ms, reduce) + 0.25 * lit
            } else {
                0.40 * lit
            } + 0.9 * bl;
            glow_stack(&mut svg, x, y, w, h, radius, colors, aura);
        }
        let main_tint = slot.main && can;
        let _ = writeln!(
            svg,
            "<rect x=\"{x:.2}\" y=\"{y:.2}\" width=\"{w:.2}\" height=\"{h:.2}\" rx=\"{radius}\" fill=\"rgba(11,11,16,.62)\" opacity=\"{live:.3}\"/>\n<rect x=\"{x:.2}\" y=\"{y:.2}\" width=\"{w:.2}\" height=\"{h:.2}\" rx=\"{radius}\" fill=\"url(#{})\" opacity=\"{live:.3}\"/>",
            if main_tint { "glm" } else { "gl" }
        );
        if can {
            let _ = writeln!(
                svg,
                "<rect x=\"{x:.2}\" y=\"{y:.2}\" width=\"{w:.2}\" height=\"{h:.2}\" rx=\"{radius}\" fill=\"url(#under)\" opacity=\"{:.3}\"/>\n<rect x=\"{x:.2}\" y=\"{y:.2}\" width=\"{w:.2}\" height=\"{h:.2}\" rx=\"{radius}\" fill=\"rgba(230,240,255,{:.3})\"/>",
                0.35 + 0.65 * lit.max(bl),
                0.07 * lit + 0.12 * bl
            );
        }
        // The edge is the picture's: 1 px, white at 18 percent, brighter
        // at the top.
        let edge = (0.18 + 0.30 * lit + 0.25 * bl).min(1.0);
        let _ = writeln!(
            svg,
            "<rect x=\"{x:.2}\" y=\"{y:.2}\" width=\"{w:.2}\" height=\"{h:.2}\" rx=\"{radius}\" fill=\"none\" stroke=\"rgba(255,255,255,{:.3})\" stroke-width=\"1\"/>\n<rect x=\"{:.2}\" y=\"{:.2}\" width=\"{:.2}\" height=\"{:.2}\" rx=\"{:.2}\" fill=\"none\" stroke=\"url(#rim)\" stroke-width=\"1.1\" opacity=\"{:.3}\"/>",
            edge * live,
            x + 1.2,
            y + 1.2,
            w - 2.4,
            h - 2.4,
            radius - 1.2,
            (0.55 + 0.45 * lit) * live
        );
        // The pop: a ring of light that leaves the edge after a release.
        if let (Some(since), false, true) = (beat.since_release, beat.held, can) {
            if let Some(p) = ripple(since, reduce) {
                let grow = 4.0 + 16.0 * p;
                let fade = (1.0 - p).powf(1.6);
                let _ = writeln!(
                    over,
                    "<rect x=\"{:.2}\" y=\"{:.2}\" width=\"{:.2}\" height=\"{:.2}\" rx=\"{:.2}\" fill=\"none\" stroke=\"{}\" stroke-width=\"3\" filter=\"url(#b2)\"/>",
                    slot.x0 - grow,
                    y - grow,
                    w + 2.0 * grow,
                    h + 2.0 * grow,
                    radius + grow,
                    rgba(colors.light, 0.55 * fade)
                );
            }
        }
        // Words and key.
        text(
            &mut svg,
            slot.word_x + dx,
            slot.middle + 6.2,
            WORDS,
            false,
            slot.main,
            &rgba(word_color(slot, &beat, colors, lit), live),
            &slot.words,
        );
        let key_alpha = if can { 0.40 + 0.50 * lit.max(bl) } else { 0.22 };
        text(
            &mut svg,
            slot.key_x + dx,
            slot.middle + 4.4,
            KEY,
            true,
            false,
            &rgba(mix(colors.light, colors.white, 0.3), key_alpha),
            slot.key.label(),
        );
        svg.push_str("</g>\n");
    }
    svg.push_str(&over);
    svg
}

/// Look `M`: a pool of light under each word.
fn draw_m(
    slots: &[Slot],
    beats: &dyn Fn(ActionKey) -> Beat,
    colors: &PartsColors,
    now_ms: f32,
    reduce: bool,
) -> String {
    let mut svg = String::from(DEFS);
    for slot in slots {
        let beat = beats(slot.key);
        let can = slot.can;
        let lit = if can { beat.look.lit } else { 0.0 };
        let bl = if can { beat.bloom(reduce) } else { 0.0 };
        let dx = shake(slot, &beat, reduce);
        let cx = slot.word_x + slot.word_w / 2.0 + dx;
        // The pool grows with the pointer; the main one breathes at rest.
        let main_rest = slot.main && can;
        let rest = if main_rest {
            0.55 * breath(now_ms, reduce)
        } else {
            0.0
        };
        let level = rest.max(lit) + 0.9 * bl;
        let grow = if reduce {
            1.0
        } else {
            0.35 + 0.65 * lit.max(if main_rest { 0.35 } else { 0.0 })
        };
        let rx = (slot.word_w * 0.62 + 12.0) * grow * (1.0 + 0.25 * bl);
        let ry = 5.0 * (0.5 + 0.5 * grow) * (1.0 + 0.7 * bl);
        let cy = slot.middle + 17.0;
        if level > 0.004 {
            let tint = mix(colors.accent, colors.light, 0.5 * bl);
            for (sigma, pad, alpha, color) in [
                (26_u32, 14.0_f32, 0.16_f32, colors.accent),
                (14, 8.0, 0.24, colors.accent),
                (7, 3.0, 0.30, tint),
            ] {
                blurred(
                    &mut svg,
                    cx - rx - pad,
                    cy - ry - pad,
                    2.0 * (rx + pad),
                    2.0 * (ry + pad),
                    ry + pad,
                    &rgba(color, (alpha * level).min(1.0)),
                    sigma,
                );
            }
        }
        text(
            &mut svg,
            slot.word_x + dx,
            slot.middle + 6.2,
            WORDS,
            false,
            slot.main,
            &rgba(word_color(slot, &beat, colors, lit), 1.0),
            &slot.words,
        );
        // The key appears in the pool, small, as the pool grows.
        if lit > 0.02 && can {
            // The key's width in mono 12: 0.6 em a letter.
            let key_w = slot.key.label().chars().count() as f32 * KEY * 0.6;
            text(
                &mut svg,
                cx - key_w / 2.0,
                slot.middle + 21.0 + (1.0 - lit) * 4.0,
                KEY,
                true,
                false,
                &rgba(mix(colors.light, colors.white, 0.5), lit * 0.95),
                slot.key.label(),
            );
        }
    }
    svg
}

/// The scene of round 3 for look `K`, `L` or `M`.
#[test]
#[ignore]
fn parts_svg_writes_the_round4_clips() {
    use crate::canvas::parts::{sample, PartsState};
    use crate::canvas::parts_edit::{Answer as EditAnswer, EditKey};

    let Ok(out) = std::env::var("UND_PARTS_OUT") else {
        eprintln!("UND_PARTS_OUT is not set: nothing to write");
        return;
    };
    let out = PathBuf::from(out).join("round4");
    let theme = ThemeTokens::static_noir();
    let colors = PartsColors::of(&theme);
    let fonts = fonts_folder();
    let measure = FontMeasure::new(&fonts);
    let window = (1424.0_f32, 838.0_f32);
    let (root, picture) = sample::explained("svg-round4", |_| {});
    let mut state = PartsState::new();
    state.open(&root, Some(picture.clone()));
    assert!(state.show_by_feature());
    assert!(matches!(state.edit_key(EditKey::Tab), EditAnswer::Took));
    let mode = state.mode_now();
    let (scene, words) = mode.scene(&picture);

    let wanted = std::env::var("UND_PARTS_VARIANTS").unwrap_or("KLM".to_string());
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
            let mut tracker: ButtonTracker<ActionKey> = ButtonTracker::new();
            let mut slots: Vec<Slot> = Vec::new();
            let mut pointer: Pt = point(1040.0, 470.0);
            let mut events: Vec<String> = Vec::new();
            let mut press_at: HashMap<ActionKey, f32> = HashMap::new();
            let mut release_at: HashMap<ActionKey, f32> = HashMap::new();
            let mut cannot_at: HashMap<ActionKey, f32> = HashMap::new();
            let mut held: Option<ActionKey> = None;
            let mut legs: Vec<(f32, f32, Pt)> = Vec::new();
            let mut real: Vec<String> = Vec::new();
            let mut slow: Vec<String> = Vec::new();
            let mut flight: Option<Flight> = None;
            let mut wanted_key: Option<ActionKey> = None;
            let mut lost_at: Option<f32> = None;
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
                    let row: Vec<&Slot> = slots
                        .iter()
                        .filter(|s| (s.middle - main_middle).abs() < 1.0)
                        .collect();
                    let first = row.iter().map(|s| s.x0).fold(f32::MAX, f32::min);
                    let last = row.iter().map(|s| s.x1).fold(0.0_f32, f32::max);
                    eprintln!(
                        "{variant}: the row of the main action is {:.0} wide",
                        last - first
                    );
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
                    if let Some(rest) = rest_of(&slots) {
                        flight = Some(Flight {
                            from: rest,
                            to: rest,
                            since_ms: -1000.0,
                        });
                    }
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
                // Where the liquid wants to go: to the pointed action,
                // and back to rest when the pointer has been away for a
                // moment (not while it crosses a gap).
                if variant == 'K' {
                    let target = over.filter(|k| can(*k));
                    let next = if target.is_some() {
                        lost_at = None;
                        target
                    } else {
                        let since = *lost_at.get_or_insert(now_ms);
                        if now_ms - since < 70.0 {
                            wanted_key
                        } else {
                            None
                        }
                    };
                    if next != wanted_key {
                        wanted_key = next;
                        let to = next
                            .and_then(|k| slots.iter().find(|s| s.key == k))
                            .map(capsule_of)
                            .or_else(|| rest_of(&slots));
                        if let (Some(to), Some(old)) = (to, flight) {
                            flight = Some(Flight {
                                from: old.at(now_ms, reduce),
                                to,
                                since_ms: now_ms,
                            });
                        }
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
                let layer = match variant {
                    'K' => draw_k(
                        &slots,
                        &beats,
                        flight.map(|f| f.at(now_ms, reduce)),
                        &colors,
                        now_ms,
                        reduce,
                    ),
                    'L' => draw_l(&slots, &beats, &colors, now_ms, reduce),
                    _ => draw_m(&slots, &beats, &colors, now_ms, reduce),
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

/// Prints the sizes the picture's own labels and lights use.
#[test]
#[ignore]
fn parts_svg_measures_the_picture() {
    use crate::canvas::parts::{sample, PartsState};
    use crate::canvas::parts_edit::{Answer as EditAnswer, EditKey};
    let theme = ThemeTokens::static_noir();
    let colors = PartsColors::of(&theme);
    let measure = FontMeasure::new(&fonts_folder());
    let window = (1424.0_f32, 838.0_f32);
    let (root, picture) = sample::explained("svg-round4-measure", |_| {});
    let mut state = PartsState::new();
    state.open(&root, Some(picture.clone()));
    assert!(state.show_by_feature());
    assert!(matches!(state.edit_key(EditKey::Tab), EditAnswer::Took));
    let mode = state.mode_now();
    let (scene, words) = mode.scene(&picture);
    let input = FrameInput {
        scene,
        words,
        camera: FIRST_CAMERA,
        colors: &colors,
        size: window,
        t: 30.0,
        reduce_motion: true,
        pointer: None,
        press: None,
        follow: [None; 3],
        mode: mode.with(&picture, window.0, true),
    };
    let frame = build_frame(&input, &measure);
    let mut ops = frame.ops.clone();
    let _ = take_actions(&mut ops);
    let rgb = |c: Hsla| {
        let c = Rgba::from(c);
        format!(
            "#{:02x}{:02x}{:02x} a{:.2}",
            (c.r * 255.0) as u8,
            (c.g * 255.0) as u8,
            (c.b * 255.0) as u8,
            c.a
        )
    };
    let mut seen = std::collections::HashSet::new();
    for op in &ops {
        match op {
            DrawOp::Rect {
                bounds,
                radius,
                fill,
                border,
                what: what @ Thing::Tag(_),
            } if seen.insert(("tag", format!("{what:?}"))) => eprintln!(
                "TAG rect {:?}: {}x{} radius {radius} fill {} border {:?}",
                what,
                bounds.size.width,
                bounds.size.height,
                rgb(*fill),
                border.map(rgb)
            ),
            DrawOp::Text {
                text,
                size,
                line_height,
                color,
                weight,
                mono,
                what,
                ..
            } if matches!(
                what,
                Thing::Tag(_) | Thing::BlockName(_) | Thing::FeatureName(_) | Thing::GroundName(_)
            ) && seen.insert(("text", format!("{what:?}"))) =>
            {
                eprintln!(
                    "TEXT {what:?} '{text}' size {size} lh {line_height} {} bold {} mono {mono} w {:.0}",
                    rgb(*color),
                    *weight == FontWeight::BOLD,
                    Measure::width(&measure, text, *size, *weight, *mono)
                );
            }
            _ => {}
        }
    }
    eprintln!(
        "accent {} light {} white {} tag_fill {} tag_edge {}",
        rgb(colors.accent),
        rgb(colors.light),
        rgb(colors.white),
        rgb(colors.tag_fill),
        rgb(colors.tag_edge)
    );
}
