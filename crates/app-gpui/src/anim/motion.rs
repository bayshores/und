//! The motion of the picture, as plain functions of time.
//!
//! Every function here takes a time in seconds (`f32`) and returns numbers.
//! There are no GPUI types, so a test can call each one with no window.
//! The numbers come from the approved clip `docs/und-guide-motion/b1.html`.
//!
//! Time `t` is seconds since the picture started to build. Each function
//! that moves also takes `reduce_motion`. With "Motion: Less" on:
//! - an arrival (rise, line, words, count, keys, flash) is at its end state
//!   at any time,
//! - the two idle moves (breathing, bridge light) stay still,
//! - nothing counts as still moving.
//!
//! The caller reads the switch (`platform::reduce_motion_enabled()`) and
//! passes it in. This file never reads the platform.

use std::f32::consts::PI;

// ---------------------------------------------------------------------------
// Easings
// ---------------------------------------------------------------------------

/// Overshoot strength `s` of `ease_out_back`. With this value the curve
/// peaks at 1.0572, so at most 5.8 percent above its end value.
pub const BACK_OVERSHOOT: f32 = 1.25;
/// The highest value `ease_out_back` reaches (its one overshoot).
pub const EASE_OUT_BACK_PEAK: f32 = 1.0572;

/// How far along `t` is between `start` and `start + len`, from 0 to 1,
/// with no easing. A `len` of 0 or less is a jump at `start`.
#[inline]
pub fn span(t: f32, start: f32, len: f32) -> f32 {
    if len <= 0.0 {
        return if t >= start { 1.0 } else { 0.0 };
    }
    ((t - start) / len).clamp(0.0, 1.0)
}

/// Ease-out with one small overshoot: runs 0 to a peak of
/// `EASE_OUT_BACK_PEAK` (about 1.057) and settles on exactly 1.
/// Input is clamped to `[0, 1]`.
#[inline]
pub fn ease_out_back(x: f32) -> f32 {
    let u = x.clamp(0.0, 1.0) - 1.0;
    1.0 + (BACK_OVERSHOOT + 1.0) * u * u * u + BACK_OVERSHOOT * u * u
}

/// Cubic ease-in-out in `[0, 1]`: slow, fast, slow.
#[inline]
pub fn ease_in_out_cubic(x: f32) -> f32 {
    let x = x.clamp(0.0, 1.0);
    if x < 0.5 {
        4.0 * x * x * x
    } else {
        1.0 - (-2.0 * x + 2.0).powi(3) / 2.0
    }
}

/// Sine ease-in-out in `[0, 1]`: a softer slow, fast, slow.
#[inline]
pub fn ease_in_out_sine(x: f32) -> f32 {
    -((PI * x.clamp(0.0, 1.0)).cos() - 1.0) / 2.0
}

/// The same cubic ease-out as `super::ease_out_cubic`, local so that this
/// file reads on its own.
#[inline]
fn out(x: f32) -> f32 {
    super::ease_out_cubic(x)
}

// ---------------------------------------------------------------------------
// Spring
// ---------------------------------------------------------------------------

/// How a `Spring` pulls toward its target. `omega` is the speed in radians
/// per second (higher is quicker). `zeta` is the damping: 1.0 settles with
/// no overshoot, below 1.0 swings past the target a little first.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SpringParams {
    pub omega: f32,
    pub zeta: f32,
}

/// Critically damped: reaches the target with no overshoot.
pub const SPRING_CRITICAL: SpringParams = SpringParams {
    omega: 14.0,
    zeta: 1.0,
};
/// The note's follow in the clip: slightly under-damped, so the note lags
/// its block a little and settles with a faint swing.
pub const SPRING_NOTE_FOLLOW: SpringParams = SpringParams {
    omega: 12.5,
    zeta: 0.82,
};

/// A value that follows a target. Call `step` once a frame with the time
/// since the last frame. It uses the exact solution of the spring, not small
/// steps, so a late frame (even half a second) cannot make it explode.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Spring {
    pub value: f32,
    pub velocity: f32,
}

impl Spring {
    /// A spring at rest on `value`.
    pub fn new(value: f32) -> Self {
        Self {
            value,
            velocity: 0.0,
        }
    }

    /// Moves the spring `dt` seconds toward `target` and returns the new
    /// value. A negative or non-finite `dt` changes nothing. With
    /// `reduce_motion` the spring jumps onto the target at once.
    pub fn step(&mut self, target: f32, dt: f32, params: SpringParams, reduce_motion: bool) -> f32 {
        if reduce_motion {
            self.value = target;
            self.velocity = 0.0;
            return self.value;
        }
        if !dt.is_finite() || dt <= 0.0 {
            return self.value;
        }
        // f64 inside: for damping close to 1 the under-damped formula divides
        // by a tiny number, and f32 would lose it.
        let w = f64::from(params.omega.max(0.001));
        let z = f64::from(params.zeta.clamp(0.0, 1.0));
        let dt = f64::from(dt);
        let x0 = f64::from(self.value - target);
        let v0 = f64::from(self.velocity);
        let (x, v) = if z >= 0.999 {
            let b = v0 + w * x0;
            let e = (-w * dt).exp();
            ((x0 + b * dt) * e, (v0 - b * w * dt) * e)
        } else {
            let wd = w * (1.0 - z * z).sqrt();
            let e = (-z * w * dt).exp();
            let (s, c) = (wd * dt).sin_cos();
            let b = (v0 + z * w * x0) / wd;
            (
                e * (x0 * c + b * s),
                e * (v0 * c - (z * w * b + wd * x0) * s),
            )
        };
        self.value = target + x as f32;
        self.velocity = v as f32;
        self.value
    }

    /// True when the spring is on `target` and not moving, within `eps`.
    /// While it is false the view still needs frames.
    pub fn is_settled(&self, target: f32, eps: f32) -> bool {
        (self.value - target).abs() <= eps && self.velocity.abs() <= eps
    }
}

// ---------------------------------------------------------------------------
// Timeline
// ---------------------------------------------------------------------------

/// The easing of one move on a `Timeline`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ease {
    Linear,
    OutCubic,
    OutBack,
    InOutCubic,
    InOutSine,
}

impl Ease {
    /// Applies the easing to a raw progress from 0 to 1.
    pub fn apply(self, x: f32) -> f32 {
        let x = x.clamp(0.0, 1.0);
        match self {
            Ease::Linear => x,
            Ease::OutCubic => out(x),
            Ease::OutBack => ease_out_back(x),
            Ease::InOutCubic => ease_in_out_cubic(x),
            Ease::InOutSine => ease_in_out_sine(x),
        }
    }
}

/// One named move: it starts at `start` seconds and runs for `len` seconds.
#[derive(Debug, Clone, PartialEq)]
pub struct Move {
    pub name: String,
    pub start: f32,
    pub len: f32,
    pub ease: Ease,
}

impl Move {
    /// When the move is done.
    pub fn end(&self) -> f32 {
        self.start + self.len
    }
}

/// A list of named moves on one clock.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Timeline {
    moves: Vec<Move>,
}

impl Timeline {
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds one move.
    pub fn add(mut self, name: &str, start: f32, len: f32, ease: Ease) -> Self {
        self.moves.push(Move {
            name: name.to_owned(),
            start,
            len,
            ease,
        });
        self
    }

    /// Adds one move for each name, the first at `first_start` and each next
    /// one `step` seconds later, in the order given.
    pub fn add_staggered(
        mut self,
        names: &[&str],
        first_start: f32,
        step: f32,
        len: f32,
        ease: Ease,
    ) -> Self {
        for (i, name) in names.iter().enumerate() {
            let start = first_start + step * i as f32;
            self = self.add(name, start, len, ease);
        }
        self
    }

    /// The move with this name, if there is one.
    pub fn get(&self, name: &str) -> Option<&Move> {
        self.moves.iter().find(|m| m.name == name)
    }

    /// Progress of a move at `t`: 0 before it starts, 1 after it ends, eased
    /// in between (an `OutBack` move goes a little past 1 on the way). A name
    /// that is not on the timeline reports 1, the end state. With
    /// `reduce_motion` every move reports 1.
    pub fn progress(&self, name: &str, t: f32, reduce_motion: bool) -> f32 {
        if reduce_motion {
            return 1.0;
        }
        match self.get(name) {
            Some(m) => m.ease.apply(span(t, m.start, m.len)),
            None => 1.0,
        }
    }

    /// When the last move ends, in seconds. An empty timeline is 0.
    pub fn total(&self) -> f32 {
        self.moves.iter().map(Move::end).fold(0.0, f32::max)
    }

    /// Does any move still run at `t`? The view asks for another frame only
    /// while this is true. With `reduce_motion` it is always false.
    pub fn still_moving(&self, t: f32, reduce_motion: bool) -> bool {
        !reduce_motion && t < self.total()
    }
}

// ---------------------------------------------------------------------------
// The clip's timing
// ---------------------------------------------------------------------------

/// When the idle moves (breathing, bridge light) begin.
pub const IDLE_START: f32 = 4.7;
/// When the build is done: the last key has arrived.
pub const BUILD_END: f32 = 4.68;

/// The build of the picture as named moves, for the view to read progress by
/// name. The finer timing inside a move (the 60 ms between blocks, the word
/// steps) is in the presets below.
///
/// Names: `grounds`, `blocks`, `bridge0` to `bridge3`, `top_line`, `note`,
/// `count`, `key0` to `key2`.
pub fn build_timeline() -> Timeline {
    Timeline::new()
        .add("grounds", 0.0, GROUND_STAGGER + GROUND_LEN, Ease::OutCubic)
        .add(
            "blocks",
            BLOCK_FIRST_START,
            BLOCK_COUNT as f32 * BLOCK_STEP - BLOCK_STEP + BLOCK_LEN,
            Ease::OutBack,
        )
        .add_staggered(
            &["bridge0", "bridge1", "bridge2", "bridge3"],
            BRIDGE_FIRST_START,
            BRIDGE_STEP,
            BRIDGE_LEN,
            Ease::OutCubic,
        )
        .add(
            "top_line",
            TOP_LINE_WORDS.start,
            TOP_LINE_WORDS.end - TOP_LINE_WORDS.start + ACCENT_SWEEP_LEN,
            Ease::Linear,
        )
        .add(
            "note",
            NOTE_DOT_START,
            NOTE_WORDS_END - NOTE_DOT_START,
            Ease::Linear,
        )
        .add(
            "count",
            COUNT_START,
            3.0 * COUNT_STEP + FLASH_LEN,
            Ease::Linear,
        )
        .add_staggered(
            &["key0", "key1", "key2"],
            KEY_FIRST_START,
            KEY_STEP,
            KEY_LABEL_END,
            Ease::OutCubic,
        )
}

/// True while the build still runs. Always false with `reduce_motion`.
pub fn build_still_moving(t: f32, reduce_motion: bool) -> bool {
    !reduce_motion && t < BUILD_END
}

/// True while anything in the picture moves. The idle moves run for as long
/// as the picture is open, so with motion on this stays true; with
/// `reduce_motion` it is false and the view can stop asking for frames.
pub fn picture_still_moving(_t: f32, reduce_motion: bool) -> bool {
    !reduce_motion
}

// ---------------------------------------------------------------------------
// Build: grounds, blocks, bridges
// ---------------------------------------------------------------------------

const GROUND_LEN: f32 = 0.55;
const GROUND_STAGGER: f32 = 0.08;
/// How far a ground sits above its place before it settles, in pixels.
pub const GROUND_SETTLE_PX: f32 = 16.0;

/// A ground settling into place. Returns 0 to 1 (ease-out). Ground `index`
/// starts 80 ms after the one before; the caller draws it
/// `(1 - value) * GROUND_SETTLE_PX` pixels too high and fades it in with
/// `(value * 1.5).min(1.0)`.
pub fn ground_settle(t: f32, index: usize, reduce_motion: bool) -> f32 {
    if reduce_motion {
        return 1.0;
    }
    out(span(t, GROUND_STAGGER * index as f32, GROUND_LEN))
}

const BLOCK_LEN: f32 = 0.32;
const BLOCK_STEP: f32 = 0.06;
const BLOCK_FIRST_START: f32 = 0.22;
const BLOCK_COUNT: usize = 14;

/// When block number `index` (in rising order) starts to rise: the first at
/// 0.22 s, each next one 60 ms later.
pub fn block_rise_start(index: usize) -> f32 {
    BLOCK_FIRST_START + BLOCK_STEP * index as f32
}

/// When block number `index` first reaches its full height, the moment
/// it lands: `ease_out_back` first reaches 1 at `1 / (BACK_OVERSHOOT + 1)`
/// of its time (44 percent), before its one overshoot.
pub fn block_lands(index: usize) -> f32 {
    block_rise_start(index) + BLOCK_LEN / (BACK_OVERSHOOT + 1.0)
}

/// A block rising from its ground. `start` is when it begins (see
/// `block_rise_start`). Returns the share of its full height, from 0 to 1,
/// with one overshoot: it peaks at `EASE_OUT_BACK_PEAK` (under 6 percent
/// over, about 1 px on a 20 px block) and settles on exactly 1 after 320 ms.
pub fn block_rise(t: f32, start: f32, reduce_motion: bool) -> f32 {
    if reduce_motion {
        return 1.0;
    }
    ease_out_back(span(t, start, BLOCK_LEN))
}

const BRIDGE_LEN: f32 = 0.3;
const BRIDGE_STEP: f32 = 0.05;
const BRIDGE_FIRST_START: f32 = 1.0;

/// A bridge growing from the web app side to the server side. Returns 0 to 1
/// (ease-out): the share of the bridge's length that is drawn. Bridge
/// `index` starts at 1.0 s plus 50 ms for each bridge before it.
pub fn bridge_grow(t: f32, index: usize, reduce_motion: bool) -> f32 {
    if reduce_motion {
        return 1.0;
    }
    out(span(
        t,
        BRIDGE_FIRST_START + BRIDGE_STEP * index as f32,
        BRIDGE_LEN,
    ))
}

// ---------------------------------------------------------------------------
// Line draw
// ---------------------------------------------------------------------------

/// A line drawing out from one end. Returns the share of the line that is
/// drawn, 0 to 1 (ease-out), over `len` seconds from `start`.
pub fn line_draw(t: f32, start: f32, len: f32, reduce_motion: bool) -> f32 {
    if reduce_motion {
        return 1.0;
    }
    out(span(t, start, len))
}

// ---------------------------------------------------------------------------
// Words
// ---------------------------------------------------------------------------

/// When the words of one line arrive: the first word starts at `start`, the
/// last word is done at `end`, and each word takes `span` seconds. Words in
/// between start at even steps.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WordTiming {
    pub start: f32,
    pub end: f32,
    pub span: f32,
    /// How many pixels below its place a word begins.
    pub rise_px: f32,
}

/// The top line: words from 1.3 s to 2.2 s, each rising 6 px.
pub const TOP_LINE_WORDS: WordTiming = WordTiming {
    start: 1.3,
    end: 2.2,
    span: 0.32,
    rise_px: 6.0,
};

/// One word's look at one moment.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WordArrival {
    /// 0 (not there) to 1 (fully there).
    pub opacity: f32,
    /// Pixels the word still sits below its place; 0 when it has arrived.
    pub rise_px: f32,
}

impl WordArrival {
    const DONE: WordArrival = WordArrival {
        opacity: 1.0,
        rise_px: 0.0,
    };
}

/// Word `index` of `count` arriving: it fades in while it rises into place
/// (ease-out). Words arrive in order, one step apart. `index` is a word
/// (a group that sticks together), not a letter.
pub fn word_arrival(
    timing: WordTiming,
    index: usize,
    count: usize,
    t: f32,
    reduce_motion: bool,
) -> WordArrival {
    if reduce_motion {
        return WordArrival::DONE;
    }
    let step = ((timing.end - timing.start - timing.span) / count.saturating_sub(1).max(1) as f32)
        .max(0.0);
    let p = out(span(t, timing.start + step * index as f32, timing.span));
    WordArrival {
        opacity: p,
        rise_px: (1.0 - p) * timing.rise_px,
    }
}

const ACCENT_SWEEP_LEN: f32 = 0.3;
/// When the accent color sweeps across the accent word: right after the last
/// word of the top line has arrived.
pub const ACCENT_SWEEP_START: f32 = 2.2;

/// The color sweep over one word, from left to right. Returns 0 (all normal
/// color) to 1 (all accent), ease-in-out, over 300 ms from `start`. Use
/// `ACCENT_SWEEP_START` for the top line.
pub fn accent_sweep(t: f32, start: f32, reduce_motion: bool) -> f32 {
    if reduce_motion {
        return 1.0;
    }
    ease_in_out_cubic(span(t, start, ACCENT_SWEEP_LEN))
}

// ---------------------------------------------------------------------------
// The note: dot, line, words
// ---------------------------------------------------------------------------

const NOTE_DOT_START: f32 = 2.5;
const NOTE_DOT_LEN: f32 = 0.22;
const NOTE_LINE_START: f32 = 2.68;
const NOTE_LINE_LEN: f32 = 0.4;
const NOTE_WORDS_START: f32 = 3.04;
const NOTE_WORDS_LEN: f32 = 0.41;
const NOTE_WORDS_END: f32 = NOTE_WORDS_START + NOTE_WORDS_LEN;
const NOTE_RISE_PX: f32 = 4.0;

/// The three parts of the note arriving.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NoteArrival {
    /// The dot on the block, 0 to 1 (use as opacity or size).
    pub dot: f32,
    /// How much of the line from the dot out to the words is drawn, 0 to 1.
    pub line: f32,
    /// The words, all together (not one by one), rising 4 px.
    pub words: WordArrival,
}

/// The note arriving from 2.5 to 3.45 s: the dot first, then the line draws
/// outward from the dot, then the words fade in.
pub fn note_arrival(t: f32, reduce_motion: bool) -> NoteArrival {
    if reduce_motion {
        return NoteArrival {
            dot: 1.0,
            line: 1.0,
            words: WordArrival::DONE,
        };
    }
    let w = out(span(t, NOTE_WORDS_START, NOTE_WORDS_LEN));
    NoteArrival {
        dot: out(span(t, NOTE_DOT_START, NOTE_DOT_LEN)),
        line: out(span(t, NOTE_LINE_START, NOTE_LINE_LEN)),
        words: WordArrival {
            opacity: w,
            rise_px: (1.0 - w) * NOTE_RISE_PX,
        },
    }
}

// ---------------------------------------------------------------------------
// Count
// ---------------------------------------------------------------------------

/// When the count starts: the first bridge flashes and the number shows 1.
pub const COUNT_START: f32 = 3.5;
/// Seconds between one count step (and one bridge flash) and the next.
pub const COUNT_STEP: f32 = 0.14;
const POP_LEN: f32 = 0.16;
const FLASH_LEN: f32 = 0.25;

/// The number in the note at one moment.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Count {
    /// The number to show: 0 before the count starts (show nothing), then 1,
    /// 2, ... up to the total.
    pub shown: u32,
    /// Size of the digit as a factor: 1.2 the moment a number appears, back
    /// to 1 in 160 ms. 1 when nothing is changing.
    pub pop_scale: f32,
}

/// The number counting 1 to `total` in steps of 140 ms from 3.5 s, in step
/// with the bridge flashes. With `reduce_motion` it shows `total` at once.
pub fn count_up(t: f32, total: u32, reduce_motion: bool) -> Count {
    if reduce_motion || total == 0 {
        return Count {
            shown: total,
            pop_scale: 1.0,
        };
    }
    if t < COUNT_START {
        return Count {
            shown: 0,
            pop_scale: 1.0,
        };
    }
    let steps = ((t - COUNT_START) / COUNT_STEP).floor() as u32 + 1;
    let shown = steps.min(total);
    let since = COUNT_START + (shown - 1) as f32 * COUNT_STEP;
    Count {
        shown,
        pop_scale: 1.2 - 0.2 * out(span(t, since, POP_LEN)),
    }
}

/// The flash of bridge `index` while the count passes it. Returns 0 to 1 and
/// back to 0 over 250 ms; bridge `index` flashes 140 ms after the one before.
/// The caller lifts the bridge up to 3 px and brightens it by this much.
/// With `reduce_motion` it is 0 (no flash).
pub fn bridge_flash(t: f32, index: usize, reduce_motion: bool) -> f32 {
    if reduce_motion {
        return 0.0;
    }
    let u = (t - (COUNT_START + index as f32 * COUNT_STEP)) / FLASH_LEN;
    if u <= 0.0 || u >= 1.0 {
        0.0
    } else if u < 0.35 {
        out(u / 0.35)
    } else {
        1.0 - ease_in_out_cubic((u - 0.35) / 0.65)
    }
}

// ---------------------------------------------------------------------------
// Keys
// ---------------------------------------------------------------------------

const KEY_FIRST_START: f32 = 4.1;
const KEY_STEP: f32 = 0.12;
const KEY_DROP_LEN: f32 = 0.3;
const KEY_FADE_LEN: f32 = 0.14;
const KEY_LABEL_END: f32 = 0.34;
/// How high above its place a key begins, in pixels.
pub const KEY_DROP_PX: f32 = 10.0;

/// One key arriving.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct KeyArrival {
    /// 0 to 1.
    pub opacity: f32,
    /// Pixels the key still hangs above its place; 0 when it has landed.
    pub drop_px: f32,
}

/// Key number `index` dropping into place over 300 ms (ease-out) while it
/// fades in. Key 0 starts at 4.1 s, each next key 120 ms later.
pub fn key_drop(t: f32, index: usize, reduce_motion: bool) -> KeyArrival {
    if reduce_motion {
        return KeyArrival {
            opacity: 1.0,
            drop_px: 0.0,
        };
    }
    let start = KEY_FIRST_START + KEY_STEP * index as f32;
    KeyArrival {
        opacity: span(t, start, KEY_FADE_LEN),
        drop_px: KEY_DROP_PX * (1.0 - out(span(t, start, KEY_DROP_LEN))),
    }
}

const PRESS_DOWN_LEN: f32 = 0.09;
const PRESS_UP_LEN: f32 = 0.16;
/// How far a pressed cap goes down, in pixels.
pub const PRESS_DEPTH_PX: f32 = 3.0;

/// A keycap pressed at `start`: goes down in 90 ms, comes back in 160 ms
/// (both ease-out). Returns 0 (up) to 1 (all the way down). Multiply by
/// `PRESS_DEPTH_PX` for the cap's offset. With `reduce_motion` it stays 0:
/// the end state of a press is the key up again.
pub fn keycap_press(t: f32, start: f32, reduce_motion: bool) -> f32 {
    if reduce_motion || t <= start {
        return 0.0;
    }
    let u = t - start;
    if u < PRESS_DOWN_LEN {
        out(u / PRESS_DOWN_LEN)
    } else {
        1.0 - out(span(u, PRESS_DOWN_LEN, PRESS_UP_LEN))
    }
}

// ---------------------------------------------------------------------------
// Idle: breathing and bridge light
// ---------------------------------------------------------------------------

/// Seconds for one breath of the main key.
pub const BREATH_PERIOD: f32 = 2.6;
/// How far the cap lifts at the top of a breath, in pixels.
pub const BREATH_LIFT_PX: f32 = 1.5;
/// How much the cap mixes toward white at the top of a breath.
pub const BREATH_BRIGHTEN: f32 = 0.07;

/// The main key's breath at one moment.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Breath {
    /// Pixels the cap is lifted, 0 to 1.5.
    pub lift_px: f32,
    /// Share to mix the cap color toward white, 0 to 0.07.
    pub brighten: f32,
}

/// The slow breathing of the main key, from `IDLE_START`: a smooth cycle of
/// 2.6 s (cosine, so it starts and ends at rest and has no jump). Before the
/// idle start, and with `reduce_motion`, it is 0 lift and normal brightness.
pub fn breathing(t: f32, reduce_motion: bool) -> Breath {
    if reduce_motion || t < IDLE_START {
        return Breath {
            lift_px: 0.0,
            brighten: 0.0,
        };
    }
    let b = (1.0 - (2.0 * PI * (t - IDLE_START) / BREATH_PERIOD).cos()) / 2.0;
    Breath {
        lift_px: BREATH_LIFT_PX * b,
        brighten: BREATH_BRIGHTEN * b,
    }
}

/// Seconds for one trip of a light along a bridge.
pub const LIGHT_TRIP: f32 = 1.4;
/// Seconds from the start of one trip to the start of the next (trip plus
/// pause).
pub const LIGHT_PERIOD: f32 = 2.4;
/// Seconds between the start of bridge `n` and bridge `n + 1`.
pub const LIGHT_STAGGER: f32 = 0.45;

/// A light on a bridge at one moment.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BridgeLight {
    /// Place along the bridge: 0 at the web app end, 1 at the server end.
    pub position: f32,
    /// How bright, 0 to 1: it fades in at the start and out at the end.
    pub strength: f32,
}

/// The light travelling along bridge `index`. Each bridge starts 450 ms after
/// the one before it. A trip takes 1.4 s (sine ease-in-out) and then the light
/// is gone for 1 s: `None` during the pause and before the idle start. With
/// `reduce_motion` it is always `None`.
pub fn bridge_light(t: f32, index: usize, reduce_motion: bool) -> Option<BridgeLight> {
    if reduce_motion {
        return None;
    }
    let u = t - IDLE_START - LIGHT_STAGGER * index as f32;
    if u < 0.0 {
        return None;
    }
    let u = u.rem_euclid(LIGHT_PERIOD);
    if u >= LIGHT_TRIP {
        return None;
    }
    let q = u / LIGHT_TRIP;
    Some(BridgeLight {
        position: ease_in_out_sine(q),
        strength: (PI * q).sin().powf(0.7),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const EPS: f32 = 1e-4;

    fn near(a: f32, b: f32) -> bool {
        (a - b).abs() < EPS
    }

    #[test]
    fn easings_start_at_zero_and_end_at_one() {
        for f in [
            ease_out_back,
            ease_in_out_cubic,
            ease_in_out_sine,
            super::out,
        ] {
            assert!(near(f(0.0), 0.0));
            assert!(near(f(1.0), 1.0));
            assert!(near(f(-3.0), 0.0));
            assert!(near(f(7.0), 1.0));
        }
        assert!(near(ease_in_out_cubic(0.5), 0.5));
        assert!(near(ease_in_out_sine(0.5), 0.5));
    }

    #[test]
    fn ease_out_back_overshoots_once_by_the_stated_amount() {
        let mut peak = 0.0f32;
        let mut crossings = 0;
        let mut above = false;
        for i in 0..=1000 {
            let v = ease_out_back(i as f32 / 1000.0);
            peak = peak.max(v);
            if (v > 1.0 + 1e-6) != above {
                above = !above;
                crossings += 1;
            }
        }
        assert!((peak - EASE_OUT_BACK_PEAK).abs() < 1e-3);
        assert!(peak > 1.0 && peak <= 1.06);
        // One overshoot: up through 1 once, back down through 1 once.
        assert_eq!(crossings, 2);
    }

    #[test]
    fn ease_in_out_curves_are_monotonic() {
        for f in [ease_in_out_cubic, ease_in_out_sine, super::out] {
            let mut last = 0.0;
            for i in 0..=200 {
                let v = f(i as f32 / 200.0);
                assert!(v >= last - 1e-6);
                last = v;
            }
        }
    }

    #[test]
    fn spring_settles_on_its_target() {
        for params in [SPRING_CRITICAL, SPRING_NOTE_FOLLOW] {
            let mut s = Spring::new(0.0);
            for _ in 0..240 {
                s.step(100.0, 1.0 / 60.0, params, false);
            }
            assert!(s.is_settled(100.0, 0.01), "{params:?} -> {s:?}");
        }
    }

    #[test]
    fn critical_spring_never_goes_past_the_target() {
        let mut s = Spring::new(0.0);
        for _ in 0..600 {
            let v = s.step(10.0, 1.0 / 120.0, SPRING_CRITICAL, false);
            assert!(v <= 10.0 + 1e-3);
        }
    }

    #[test]
    fn note_follow_spring_swings_past_a_little_then_settles() {
        let mut s = Spring::new(0.0);
        let mut peak = 0.0f32;
        for _ in 0..600 {
            peak = peak.max(s.step(10.0, 1.0 / 120.0, SPRING_NOTE_FOLLOW, false));
        }
        assert!(peak > 10.0 && peak < 10.5, "peak {peak}");
        assert!(s.is_settled(10.0, 0.01));
    }

    #[test]
    fn spring_is_stable_with_a_late_frame() {
        for params in [
            SPRING_CRITICAL,
            SPRING_NOTE_FOLLOW,
            SpringParams {
                omega: 40.0,
                zeta: 0.2,
            },
        ] {
            let mut s = Spring::new(0.0);
            for _ in 0..40 {
                let v = s.step(50.0, 0.5, params, false);
                assert!(v.is_finite() && (-1.0..=100.0).contains(&v), "{v}");
            }
            assert!(s.is_settled(50.0, 0.01));
        }
    }

    #[test]
    fn one_big_step_equals_many_small_steps() {
        for params in [SPRING_CRITICAL, SPRING_NOTE_FOLLOW] {
            let mut big = Spring::new(2.0);
            big.velocity = 30.0;
            let mut small = big;
            big.step(-5.0, 0.5, params, false);
            for _ in 0..500 {
                small.step(-5.0, 0.001, params, false);
            }
            assert!((big.value - small.value).abs() < 1e-2);
            assert!((big.velocity - small.velocity).abs() < 5e-2);
        }
    }

    #[test]
    fn spring_ignores_a_bad_time_step_and_jumps_with_less_motion() {
        let mut s = Spring::new(3.0);
        assert_eq!(s.step(9.0, -1.0, SPRING_CRITICAL, false), 3.0);
        assert_eq!(s.step(9.0, f32::NAN, SPRING_CRITICAL, false), 3.0);
        assert_eq!(s.step(9.0, 0.0, SPRING_CRITICAL, false), 3.0);
        assert_eq!(s.step(9.0, 0.016, SPRING_CRITICAL, true), 9.0);
        assert!(s.is_settled(9.0, 1e-6));
    }

    #[test]
    fn timeline_gives_eased_progress_by_name() {
        let tl =
            Timeline::new()
                .add("a", 1.0, 2.0, Ease::Linear)
                .add("b", 0.0, 1.0, Ease::OutCubic);
        assert!(near(tl.progress("a", 0.0, false), 0.0));
        assert!(near(tl.progress("a", 1.0, false), 0.0));
        assert!(near(tl.progress("a", 2.0, false), 0.5));
        assert!(near(tl.progress("a", 3.0, false), 1.0));
        assert!(near(tl.progress("a", 99.0, false), 1.0));
        assert!(near(tl.progress("b", 0.5, false), 0.875));
        assert!(near(tl.progress("nope", 0.5, false), 1.0));
        assert!(near(tl.total(), 3.0));
        assert!(tl.still_moving(2.9, false));
        assert!(!tl.still_moving(3.0, false));
        assert!(near(Timeline::new().total(), 0.0));
    }

    #[test]
    fn timeline_staggers_moves_in_order() {
        let tl = Timeline::new().add_staggered(&["x", "y", "z"], 0.5, 0.1, 0.4, Ease::Linear);
        let starts: Vec<f32> = ["x", "y", "z"]
            .iter()
            .map(|n| tl.get(n).unwrap().start)
            .collect();
        assert!(near(starts[0], 0.5) && near(starts[1], 0.6) && near(starts[2], 0.7));
        // At 0.65 s the first is furthest along and the last has not begun.
        let p: Vec<f32> = ["x", "y", "z"]
            .iter()
            .map(|n| tl.progress(n, 0.65, false))
            .collect();
        assert!(p[0] > p[1] && p[1] > p[2] && near(p[2], 0.0));
        assert!(near(tl.total(), 1.1));
    }

    #[test]
    fn timeline_with_less_motion_is_at_its_end_and_not_moving() {
        let tl = Timeline::new().add("a", 1.0, 2.0, Ease::OutBack);
        assert!(near(tl.progress("a", 0.0, true), 1.0));
        assert!(!tl.still_moving(0.0, true));
    }

    #[test]
    fn build_timeline_matches_the_clip() {
        let tl = build_timeline();
        assert!((tl.total() - BUILD_END).abs() < 0.01, "{}", tl.total());
        const { assert!(BUILD_END <= IDLE_START) };
        for name in [
            "grounds", "blocks", "bridge0", "bridge3", "top_line", "note", "count", "key0", "key2",
        ] {
            assert!(tl.get(name).is_some(), "{name}");
        }
        assert!(near(tl.progress("blocks", 0.0, false), 0.0));
        assert!(near(tl.progress("key2", 10.0, false), 1.0));
        assert!(build_still_moving(0.0, false));
        assert!(build_still_moving(4.0, false));
        assert!(!build_still_moving(BUILD_END, false));
        assert!(!build_still_moving(0.0, true));
    }

    #[test]
    fn picture_keeps_moving_while_idle_unless_less_motion() {
        assert!(picture_still_moving(0.0, false));
        assert!(picture_still_moving(100.0, false));
        assert!(!picture_still_moving(0.0, true));
        assert!(!picture_still_moving(100.0, true));
    }

    #[test]
    fn ground_settles_in_order_and_ends_at_one() {
        assert!(near(ground_settle(0.0, 0, false), 0.0));
        assert!(near(ground_settle(0.0, 1, false), 0.0));
        assert!(ground_settle(0.3, 0, false) > ground_settle(0.3, 1, false));
        assert!(near(ground_settle(0.63, 1, false), 1.0));
        assert!(near(ground_settle(0.0, 1, true), 1.0));
        let mut last = 0.0;
        for i in 0..=100 {
            let v = ground_settle(i as f32 * 0.01, 0, false);
            assert!(v >= last);
            last = v;
        }
    }

    #[test]
    fn blocks_rise_with_one_small_overshoot() {
        let start = block_rise_start(3);
        assert!(near(start, 0.40));
        assert!(near(block_rise(start - 0.1, start, false), 0.0));
        assert!(near(block_rise(start, start, false), 0.0));
        let mid = block_rise(start + 0.16, start, false);
        assert!(mid > 0.5 && mid < 1.0 + 0.06);
        assert!(near(block_rise(start + 0.32, start, false), 1.0));
        assert!(near(block_rise(start + 5.0, start, false), 1.0));
        let mut peak = 0.0f32;
        for i in 0..=320 {
            peak = peak.max(block_rise(start + i as f32 * 0.001, start, false));
        }
        assert!(peak > 1.04 && peak <= 1.06, "{peak}");
        assert!(near(block_rise(0.0, start, true), 1.0));
    }

    #[test]
    fn blocks_rise_one_after_another_60_ms_apart() {
        assert!(near(block_rise_start(0), 0.22));
        assert!(near(block_rise_start(1) - block_rise_start(0), 0.06));
        let t = 0.35;
        let a = block_rise(t, block_rise_start(0), false);
        let b = block_rise(t, block_rise_start(1), false);
        let c = block_rise(t, block_rise_start(2), false);
        assert!(a > b && b > c);
    }

    #[test]
    fn bridges_grow_in_order_and_end_full() {
        assert!(near(bridge_grow(0.9, 0, false), 0.0));
        assert!(bridge_grow(1.1, 0, false) > bridge_grow(1.1, 1, false));
        assert!(near(bridge_grow(1.46, 3, false), 1.0));
        assert!(near(bridge_grow(0.0, 2, true), 1.0));
    }

    #[test]
    fn line_draws_from_zero_to_one() {
        assert!(near(line_draw(2.0, 2.0, 0.4, false), 0.0));
        let mid = line_draw(2.2, 2.0, 0.4, false);
        assert!(mid > 0.5 && mid < 1.0);
        assert!(near(line_draw(2.4, 2.0, 0.4, false), 1.0));
        let mut last = 0.0;
        for i in 0..=100 {
            let v = line_draw(2.0 + i as f32 * 0.005, 2.0, 0.4, false);
            assert!(v >= last);
            last = v;
        }
        assert!(near(line_draw(0.0, 2.0, 0.4, true), 1.0));
    }

    #[test]
    fn words_arrive_one_by_one_in_order() {
        let n = 8;
        let before = word_arrival(TOP_LINE_WORDS, 0, n, 1.0, false);
        assert!(near(before.opacity, 0.0) && near(before.rise_px, 6.0));
        let first = word_arrival(TOP_LINE_WORDS, 0, n, 1.5, false);
        let last = word_arrival(TOP_LINE_WORDS, n - 1, n, 1.5, false);
        assert!(first.opacity > 0.5 && near(last.opacity, 0.0));
        assert!(first.rise_px < 6.0 && first.rise_px >= 0.0);
        // At any moment an earlier word is at least as far along.
        for i in 0..=90 {
            let t = 1.3 + i as f32 * 0.01;
            let mut prev = 1.0;
            for w in 0..n {
                let o = word_arrival(TOP_LINE_WORDS, w, n, t, false).opacity;
                assert!(o <= prev + 1e-6);
                prev = o;
            }
        }
        // The last word is done exactly when the line ends.
        let done = word_arrival(TOP_LINE_WORDS, n - 1, n, TOP_LINE_WORDS.end, false);
        assert!(near(done.opacity, 1.0) && near(done.rise_px, 0.0));
        // One word alone, and an empty line, do not break.
        assert!(near(
            word_arrival(TOP_LINE_WORDS, 0, 1, 2.0, false).opacity,
            1.0
        ));
        assert!(word_arrival(TOP_LINE_WORDS, 0, 0, 5.0, false)
            .opacity
            .is_finite());
    }

    #[test]
    fn words_with_less_motion_are_there_at_once() {
        let w = word_arrival(TOP_LINE_WORDS, 5, 8, 0.0, true);
        assert!(near(w.opacity, 1.0) && near(w.rise_px, 0.0));
    }

    #[test]
    fn accent_sweep_runs_300_ms_after_the_line() {
        assert!(near(accent_sweep(2.2, ACCENT_SWEEP_START, false), 0.0));
        assert!(near(accent_sweep(2.35, ACCENT_SWEEP_START, false), 0.5));
        assert!(near(accent_sweep(2.5, ACCENT_SWEEP_START, false), 1.0));
        assert!(near(accent_sweep(0.0, ACCENT_SWEEP_START, true), 1.0));
    }

    #[test]
    fn note_arrives_dot_then_line_then_words() {
        let n0 = note_arrival(2.4, false);
        assert!(near(n0.dot, 0.0) && near(n0.line, 0.0) && near(n0.words.opacity, 0.0));
        assert!(near(n0.words.rise_px, 4.0));
        let n1 = note_arrival(2.7, false);
        assert!(n1.dot > 0.99 && n1.line < 0.2 && near(n1.words.opacity, 0.0));
        let n2 = note_arrival(2.9, false);
        assert!(n2.line > 0.5 && n2.line < 1.0 && near(n2.words.opacity, 0.0));
        let n3 = note_arrival(3.2, false);
        assert!(near(n3.line, 1.0) && n3.words.opacity > 0.0 && n3.words.opacity < 1.0);
        let n4 = note_arrival(3.45, false);
        assert!(near(n4.dot, 1.0) && near(n4.line, 1.0));
        assert!(near(n4.words.opacity, 1.0) && near(n4.words.rise_px, 0.0));
        let r = note_arrival(0.0, true);
        assert!(near(r.dot, 1.0) && near(r.line, 1.0) && near(r.words.opacity, 1.0));
    }

    #[test]
    fn count_goes_one_to_four_in_140_ms_steps() {
        assert_eq!(count_up(3.0, 4, false).shown, 0);
        assert_eq!(count_up(3.5, 4, false).shown, 1);
        assert_eq!(count_up(3.63, 4, false).shown, 1);
        assert_eq!(count_up(3.65, 4, false).shown, 2);
        assert_eq!(count_up(3.8, 4, false).shown, 3);
        assert_eq!(count_up(3.93, 4, false).shown, 4);
        assert_eq!(count_up(50.0, 4, false).shown, 4);
        let mut last = 0;
        for i in 0..=500 {
            let s = count_up(i as f32 * 0.01, 4, false).shown;
            assert!(s >= last && s <= 4);
            last = s;
        }
    }

    #[test]
    fn count_digit_pops_from_1_2_down_to_1() {
        assert!(near(count_up(3.0, 4, false).pop_scale, 1.0));
        assert!(near(count_up(3.5, 4, false).pop_scale, 1.2));
        let mid = count_up(3.58, 4, false).pop_scale;
        assert!(mid > 1.0 && mid < 1.2);
        assert!(near(count_up(4.1, 4, false).pop_scale, 1.0));
        // A new number pops again.
        assert!(count_up(3.65, 4, false).pop_scale > 1.15);
        assert!(near(count_up(9.0, 4, false).pop_scale, 1.0));
        assert_eq!(count_up(0.0, 0, false).shown, 0);
    }

    #[test]
    fn count_with_less_motion_shows_the_total() {
        let c = count_up(0.0, 4, true);
        assert_eq!(c.shown, 4);
        assert!(near(c.pop_scale, 1.0));
    }

    #[test]
    fn bridge_flash_goes_up_and_back_in_order() {
        assert!(near(bridge_flash(3.4, 0, false), 0.0));
        let peak = (0..=250)
            .map(|i| bridge_flash(3.5 + i as f32 * 0.001, 0, false))
            .fold(0.0f32, f32::max);
        assert!(peak > 0.99 && peak <= 1.0 + EPS);
        assert!(near(bridge_flash(3.76, 0, false), 0.0));
        // Bridge 1 is behind bridge 0 by 140 ms.
        assert!(bridge_flash(3.55, 0, false) > bridge_flash(3.55, 1, false));
        assert!(near(bridge_flash(3.55, 0, true), 0.0));
    }

    #[test]
    fn keys_drop_in_over_300_ms_one_after_another() {
        let k = key_drop(4.0, 0, false);
        assert!(near(k.opacity, 0.0) && near(k.drop_px, 10.0));
        let mid = key_drop(4.25, 0, false);
        assert!(mid.drop_px > 0.0 && mid.drop_px < 10.0 && near(mid.opacity, 1.0));
        let done = key_drop(4.4, 0, false);
        assert!(near(done.drop_px, 0.0) && near(done.opacity, 1.0));
        // Key 1 comes 120 ms after key 0.
        assert!(key_drop(4.2, 0, false).drop_px < key_drop(4.2, 1, false).drop_px);
        assert!(near(key_drop(4.22, 1, false).drop_px, 10.0));
        let r = key_drop(0.0, 2, true);
        assert!(near(r.opacity, 1.0) && near(r.drop_px, 0.0));
    }

    #[test]
    fn keycap_goes_down_in_90_ms_and_back_in_160_ms() {
        let s = 1.0;
        assert!(near(keycap_press(s - 1.0, s, false), 0.0));
        assert!(near(keycap_press(s, s, false), 0.0));
        let half = keycap_press(s + 0.045, s, false);
        assert!(half > 0.5 && half < 1.0);
        assert!(near(keycap_press(s + 0.09, s, false), 1.0));
        let back = keycap_press(s + 0.09 + 0.08, s, false);
        assert!(back > 0.0 && back < 0.5);
        assert!(near(keycap_press(s + 0.25, s, false), 0.0));
        assert!(near(keycap_press(s + 9.0, s, false), 0.0));
        // Down goes up in value, then back goes down in value.
        let mut last = 0.0;
        for i in 0..=90 {
            let v = keycap_press(s + i as f32 * 0.001, s, false);
            assert!(v >= last - 1e-4);
            last = v;
        }
        for i in 90..=250 {
            let v = keycap_press(s + i as f32 * 0.001, s, false);
            assert!(v <= last + 1e-4);
            last = v;
        }
        assert!(near(keycap_press(s + 0.09, s, true), 0.0));
    }

    #[test]
    fn breathing_is_a_2_6_second_cycle_with_the_stated_size() {
        let at = |dt: f32| breathing(IDLE_START + dt, false);
        let rest = at(0.0);
        assert!(near(rest.lift_px, 0.0) && near(rest.brighten, 0.0));
        let top = at(1.3);
        assert!(near(top.lift_px, 1.5) && near(top.brighten, 0.07));
        let back = at(2.6);
        assert!(near(back.lift_px, 0.0));
        let again = at(2.6 + 1.3);
        assert!(near(again.lift_px, 1.5));
        let mut max = 0.0f32;
        for i in 0..=520 {
            let b = at(i as f32 * 0.01);
            assert!(b.lift_px >= -EPS && b.lift_px <= 1.5 + EPS);
            assert!(b.brighten >= -EPS && b.brighten <= 0.07 + EPS);
            max = max.max(b.lift_px);
        }
        assert!(max > 1.49);
        // Before idle it is still.
        assert!(near(breathing(1.0, false).lift_px, 0.0));
    }

    #[test]
    fn breathing_with_less_motion_stays_still_at_normal_brightness() {
        for i in 0..100 {
            let b = breathing(IDLE_START + i as f32 * 0.1, true);
            assert!(near(b.lift_px, 0.0) && near(b.brighten, 0.0));
        }
    }

    #[test]
    fn bridge_light_travels_then_pauses() {
        // Not before idle.
        assert!(bridge_light(IDLE_START - 0.01, 0, false).is_none());
        // Bridge 0: starts at the web end, finishes at the server end.
        let start = bridge_light(IDLE_START, 0, false).unwrap();
        assert!(near(start.position, 0.0) && near(start.strength, 0.0));
        let mid = bridge_light(IDLE_START + 0.7, 0, false).unwrap();
        assert!(near(mid.position, 0.5) && near(mid.strength, 1.0));
        let late = bridge_light(IDLE_START + 1.39, 0, false).unwrap();
        assert!(late.position > 0.99);
        // The pause: 1.4 s to 2.4 s.
        assert!(bridge_light(IDLE_START + 1.4, 0, false).is_none());
        assert!(bridge_light(IDLE_START + 2.0, 0, false).is_none());
        assert!(bridge_light(IDLE_START + 2.39, 0, false).is_none());
        // Then it starts again.
        let again = bridge_light(IDLE_START + 2.4 + 0.7, 0, false).unwrap();
        assert!(near(again.position, 0.5));
    }

    #[test]
    fn bridge_light_position_never_goes_backward_in_a_trip() {
        let mut last = 0.0;
        for i in 0..1400 {
            let l = bridge_light(IDLE_START + i as f32 * 0.001, 0, false).unwrap();
            assert!(l.position >= last - 1e-6);
            assert!((0.0..=1.0 + EPS).contains(&l.position));
            assert!((0.0..=1.0 + EPS).contains(&l.strength));
            last = l.position;
        }
    }

    #[test]
    fn bridge_lights_are_staggered_in_order() {
        // 0.45 s after idle starts: bridge 1 has just begun, bridge 2 not yet.
        let t = IDLE_START + 0.451;
        assert!(bridge_light(t, 2, false).is_none());
        assert!(bridge_light(t, 1, false).unwrap().position < 0.001);
        let p0 = bridge_light(t, 0, false).unwrap().position;
        // A little later the earlier bridge's light is further along.
        let t = IDLE_START + 0.9;
        let a = bridge_light(t, 0, false).unwrap().position;
        let b = bridge_light(t, 1, false).unwrap().position;
        assert!(a > b && b > 0.0 && p0 > 0.0);
        assert!(bridge_light(IDLE_START + 0.89, 2, false).is_none());
        assert!(bridge_light(IDLE_START + 0.91, 2, false).is_some());
    }

    #[test]
    fn bridge_light_is_none_with_less_motion() {
        for i in 0..4 {
            for j in 0..100 {
                assert!(bridge_light(IDLE_START + j as f32 * 0.1, i, true).is_none());
            }
        }
    }

    #[test]
    fn every_arrival_is_at_its_end_state_with_less_motion() {
        for t in [0.0, 0.5, 2.0, 4.0] {
            assert!(near(block_rise(t, 1.0, true), 1.0));
            assert!(near(ground_settle(t, 1, true), 1.0));
            assert!(near(bridge_grow(t, 1, true), 1.0));
            assert!(near(line_draw(t, 1.0, 1.0, true), 1.0));
            assert!(near(accent_sweep(t, 2.2, true), 1.0));
            assert!(near(note_arrival(t, true).words.opacity, 1.0));
            assert!(near(key_drop(t, 0, true).drop_px, 0.0));
            assert!(near(bridge_flash(t, 0, true), 0.0));
            assert!(near(keycap_press(t, 0.0, true), 0.0));
            assert_eq!(count_up(t, 4, true).shown, 4);
            assert!(!build_still_moving(t, true));
            assert!(!picture_still_moving(t, true));
        }
    }
}
