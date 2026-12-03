//! How a button feels: the timings and curves of pointing at it, pressing
//! it and letting go, and the small events its code gives out.
//!
//! One place for the whole app, so every button moves the same way. No
//! GPUI types: everything is a plain function of time in milliseconds, so
//! a test or a clip can play a press frame by frame.
//!
//! - Pointed at: the words light up and a thin line under them draws
//!   itself, in `POINT_IN_MS`. When the pointer leaves, it fades in
//!   `POINT_OUT_MS`.
//! - Pressed: down at once, in the same frame as the mouse button. Not
//!   eased in.
//! - Let go: the button comes back in `SETTLE_MS`, past its place by a
//!   little and back, and the action starts in the same frame.
//! - With Motion: Less: nothing moves. The colors and the line change at
//!   once, and a press is only a change of color.
//!
//! The events (`ButtonEvent`) are for whatever wants to react to a button:
//! the sound of issue #312 listens to them. This module plays no sound.

use crate::anim::ease_out_cubic;

/// The words light up and the line under them draws, this long.
pub const POINT_IN_MS: f32 = 80.0;
/// A wiping fill (the wipe look) grows this long on pointing.
pub const WIPE_IN_MS: f32 = 120.0;
/// What happens after a release (a light sweeping over the face, a fill
/// draining away) takes this long.
pub const FLOURISH_MS: f32 = 180.0;
/// A ring spreading from the pointer after a press takes this long.
pub const RING_MS: f32 = 320.0;
/// The light fades, this long, when the pointer leaves.
pub const POINT_OUT_MS: f32 = 120.0;
/// How far a pressed button goes down.
pub const PRESS_DEPTH_PX: f32 = 2.0;
/// How long a button takes to come back after it was let go.
pub const SETTLE_MS: f32 = 160.0;
/// The line under pointed words is this thick, and this much thicker
/// while pressed.
pub const EDGE_PX: f32 = 1.5;
pub const EDGE_PRESSED_EXTRA_PX: f32 = 1.0;
/// A button can be clicked at least this high, whatever its text height.
pub const HIT_MIN_HEIGHT_PX: f32 = 40.0;
/// And this much wider than its words, on each side.
pub const HIT_PAD_X_PX: f32 = 8.0;

/// Damping and speed of the settle: `exp(-DAMPING x) cos(TURNS 2 pi x)`
/// over `x` from 0 to 1. The first crossing of zero is at about 60 ms and
/// the button goes past its place by about a fifth of its depth.
const SETTLE_DAMPING: f32 = 2.0;
const SETTLE_TURNS: f32 = 0.65;

/// How a button looks now, all of it from 0 (at rest) to 1 (full) except
/// `dy_px`.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct ButtonLook {
    /// How lit its words are: they take the color of the thing they act
    /// on (the accent).
    pub lit: f32,
    /// How much of the line under the words is drawn.
    pub reveal: f32,
    /// How far down it is, in pixels. Negative while it comes back past
    /// its place.
    pub dy_px: f32,
    /// Pressed: the words and the key flash to white.
    pub flash: f32,
    /// Pressed: the line is thicker by `EDGE_PRESSED_EXTRA_PX` times this.
    pub edge: f32,
    /// After a release, how far its flourish has come, 0 to 1 over
    /// `FLOURISH_MS`: `None` when there is none.
    pub flourish: Option<f32>,
    /// After a press, how far the ring has spread, 0 to 1 over `RING_MS`.
    pub ring: Option<f32>,
}

impl ButtonLook {
    /// The thickness of the line under the words.
    pub fn edge_px(&self) -> f32 {
        EDGE_PX + EDGE_PRESSED_EXTRA_PX * self.edge
    }
}

/// The pointer is on the button since `since_ms`: how lit it is, 0 to 1.
pub fn pointed_in(since_ms: f32, reduce_motion: bool) -> f32 {
    pointed_in_over(since_ms, POINT_IN_MS, reduce_motion)
}

/// `pointed_in` for a look that takes `len_ms` to arrive.
pub fn pointed_in_over(since_ms: f32, len_ms: f32, reduce_motion: bool) -> f32 {
    if reduce_motion {
        return 1.0;
    }
    ease_out_cubic(since_ms / len_ms)
}

/// What differs between looks of buttons in how they are tracked.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ButtonFeel {
    /// How long the pointed-at look takes to arrive.
    pub point_in_ms: f32,
    /// After a release the pointed-at look is gone until the pointer has
    /// left the button and come back: the release spent it (a fill that
    /// drained away does not grow back under a pointer that stays).
    pub spent_by_release: bool,
}

impl Default for ButtonFeel {
    fn default() -> Self {
        ButtonFeel {
            point_in_ms: POINT_IN_MS,
            spent_by_release: false,
        }
    }
}

/// The pointer left `since_ms` ago while the button was `from` lit.
pub fn pointed_out(from: f32, since_ms: f32, reduce_motion: bool) -> f32 {
    if reduce_motion {
        return 0.0;
    }
    from * (1.0 - ease_out_cubic(since_ms / POINT_OUT_MS))
}

/// How far down a button is, in pixels, `since_ms` after it was let go
/// (`PRESS_DEPTH_PX` at 0, a little less than 0 once, 0 at the end).
pub fn settle_dy(since_ms: f32, reduce_motion: bool) -> f32 {
    if reduce_motion || since_ms >= SETTLE_MS {
        return 0.0;
    }
    let x = (since_ms / SETTLE_MS).max(0.0);
    PRESS_DEPTH_PX * (-SETTLE_DAMPING * x).exp() * (SETTLE_TURNS * std::f32::consts::TAU * x).cos()
}

// Round 3 of issue #311: what the four new looks need besides the tracker.
// Still only numbers and functions of time; the tracker is not changed.

/// The light block (the cursor look) flies from one action to the next in
/// this long, with a small overshoot.
pub const CURSOR_SPRING_MS: f32 = 220.0;
/// The block shoots across the words of a pressed action in this long.
pub const SELECT_MS: f32 = 90.0;
/// A glass button goes down this far, in pixels, when pressed. Settling
/// uses the same curve as `settle_dy`, scaled to this travel.
pub const GLASS_TRAVEL_PX: f32 = 5.0;
/// A ring of light crosses the floor of the picture in this long.
pub const FLOOR_RING_MS: f32 = 520.0;
/// A block the ring passes goes up this far, once, and comes back in
/// `BOB_MS`.
pub const BOB_PX: f32 = 2.5;
pub const BOB_MS: f32 = 170.0;
/// An action that cannot be done shakes, and dims, this long.
pub const CANNOT_MS: f32 = 240.0;
/// How far its words shake sideways, at most.
pub const CANNOT_SHAKE_PX: f32 = 2.0;

/// How far a flight of the light block has come, `since_ms` after it
/// started: 0 at the start, 1 at the end, and a little over 1 once (about
/// 3 percent). With Motion: Less it is there at once.
pub fn cursor_spring(since_ms: f32, reduce_motion: bool) -> f32 {
    if reduce_motion || since_ms >= CURSOR_SPRING_MS {
        return 1.0;
    }
    let u = (since_ms / CURSOR_SPRING_MS).max(0.0);
    1.0 - (-6.0 * u).exp() * (0.75 * std::f32::consts::TAU * u).cos()
}

// Round 4 of issue #311: bubbles that squash, glow that breathes.

/// The resting light breathes in and out this often.
pub const BREATH_MS: f32 = 2800.0;
/// A capsule squashes in this long when pressed, and pops back (past its
/// size once, then still) in `POP_MS` after the release.
pub const SQUASH_MS: f32 = 70.0;
pub const POP_MS: f32 = 280.0;
/// The glow blooms in this long when pressed and fades in `BLOOM_MS`
/// after the release.
pub const BLOOM_IN_MS: f32 = 90.0;
pub const BLOOM_MS: f32 = 420.0;
/// A ripple of light runs outward along the row, this long, after a release.
pub const RIPPLE_MS: f32 = 560.0;
/// One edge of a liquid capsule follows the other this late.
pub const LIQUID_LAG_MS: f32 = 32.0;

/// How strong the resting light is, 0.55 to 1, breathing. Steady with
/// Motion: Less.
pub fn breath(now_ms: f32, reduce_motion: bool) -> f32 {
    if reduce_motion {
        return 0.8;
    }
    0.775 + 0.225 * (std::f32::consts::TAU * now_ms / BREATH_MS).sin()
}

/// How squashed a capsule is, 0 to 1: it goes down at once while pressed
/// (`SQUASH_MS`), and after the release comes back past its size by
/// almost half of the squash, once, and rests. A color-only look has none.
pub fn squash(
    held: bool,
    since_press_ms: f32,
    since_release_ms: Option<f32>,
    reduce_motion: bool,
) -> f32 {
    if reduce_motion {
        return 0.0;
    }
    if held {
        return ease_out_cubic(since_press_ms / SQUASH_MS);
    }
    match since_release_ms {
        Some(since) if (0.0..POP_MS).contains(&since) => {
            let u = since / POP_MS;
            (-1.4 * u).exp() * (std::f32::consts::TAU * 0.72 * u).cos() * (1.0 - u * u * u)
        }
        _ => 0.0,
    }
}

/// How far the glow has bloomed, 0 to 1: up at once while pressed, then
/// fading after the release. With Motion: Less it is on while pressed and
/// off at once after.
pub fn bloom(
    held: bool,
    since_press_ms: f32,
    since_release_ms: Option<f32>,
    reduce_motion: bool,
) -> f32 {
    if held {
        return if reduce_motion {
            1.0
        } else {
            ease_out_cubic(since_press_ms / BLOOM_IN_MS)
        };
    }
    match since_release_ms {
        Some(since) if !reduce_motion && (0.0..BLOOM_MS).contains(&since) => {
            1.0 - ease_out_cubic(since / BLOOM_MS)
        }
        _ => 0.0,
    }
}

/// How far a ripple has run, 0 to 1, `since_ms` after a release. `None`
/// after, and always with Motion: Less.
pub fn ripple(since_ms: f32, reduce_motion: bool) -> Option<f32> {
    if reduce_motion || !(0.0..RIPPLE_MS).contains(&since_ms) {
        return None;
    }
    Some(ease_out_cubic(since_ms / RIPPLE_MS))
}

// Round 5 of issue #311: only hard edges, fast and exact.

/// A pressed block goes down `PRESS_DEPTH_PX`, at once, and comes back up
/// in this long (no bounce).
pub const SINK_RETURN_MS: f32 = 60.0;
/// The white flash of a press lasts two frames at 60 fps.
pub const FLASH_MS: f32 = 34.0;

/// How far down a pressed block is, in pixels: all of `PRESS_DEPTH_PX`
/// while the mouse button is down, then back up in `SINK_RETURN_MS` with
/// no overshoot. A color-only look does not move.
pub fn sink_px(held: bool, since_release_ms: Option<f32>, reduce_motion: bool) -> f32 {
    if reduce_motion {
        return 0.0;
    }
    if held {
        return PRESS_DEPTH_PX;
    }
    match since_release_ms {
        Some(since) if (0.0..SINK_RETURN_MS).contains(&since) => {
            PRESS_DEPTH_PX * (1.0 - ease_out_cubic(since / SINK_RETURN_MS))
        }
        _ => 0.0,
    }
}

/// How far the white of a press has shot across the block, 0 to 1: over
/// `SELECT_MS` while the mouse button is down, and it runs back the same
/// way after the release. With Motion: Less it is all or nothing.
pub fn press_sweep(
    held: bool,
    since_press_ms: f32,
    since_release_ms: Option<f32>,
    reduce_motion: bool,
) -> f32 {
    if held {
        return select_sweep(since_press_ms, reduce_motion);
    }
    match since_release_ms {
        Some(since) if !reduce_motion && (0.0..SELECT_MS).contains(&since) => {
            1.0 - ease_out_cubic(since / SELECT_MS)
        }
        _ => 0.0,
    }
}

/// Is the block flashing white? Two frames after the press; with Motion:
/// Less it stays white while the mouse button is down.
pub fn white_flash(held: bool, since_press_ms: f32, reduce_motion: bool) -> bool {
    held && (reduce_motion || since_press_ms < FLASH_MS)
}

// Round 6 of issue #311: round buttons that shrink a little when pressed.

/// A pressed round button is this much of its size.
pub const PRESS_SCALE: f32 = 0.94;
/// It shrinks in this long, and comes back in `SCALE_OUT_MS`, with no bounce.
pub const SCALE_IN_MS: f32 = 70.0;
pub const SCALE_OUT_MS: f32 = 120.0;

/// The size of a round button, 1 at rest and `PRESS_SCALE` while the mouse
/// button is down; it comes back in `SCALE_OUT_MS` and never gets bigger
/// than 1. A color-only look keeps its size.
pub fn press_scale(
    held: bool,
    since_press_ms: f32,
    since_release_ms: Option<f32>,
    reduce_motion: bool,
) -> f32 {
    if reduce_motion {
        return 1.0;
    }
    let drop = 1.0 - PRESS_SCALE;
    if held {
        return 1.0 - drop * ease_out_cubic(since_press_ms / SCALE_IN_MS);
    }
    match since_release_ms {
        Some(since) if (0.0..SCALE_OUT_MS).contains(&since) => {
            1.0 - drop * (1.0 - ease_out_cubic(since / SCALE_OUT_MS))
        }
        _ => 1.0,
    }
}

/// How far a pressed slab has sunk into its floor, 0 (up) to 1 (flush).
/// It follows `press_scale` exactly: the same two times, no bounce.
pub fn slab_sink(
    held: bool,
    since_press_ms: f32,
    since_release_ms: Option<f32>,
    reduce_motion: bool,
) -> f32 {
    ((1.0 - press_scale(held, since_press_ms, since_release_ms, reduce_motion))
        / (1.0 - PRESS_SCALE))
        .clamp(0.0, 1.0)
}

/// How far the block has shot across the words, 0 to 1 over `SELECT_MS`.
/// Fast at the start (ease-out), and all of it at once with Motion: Less.
pub fn select_sweep(since_ms: f32, reduce_motion: bool) -> f32 {
    if reduce_motion {
        return 1.0;
    }
    ease_out_cubic(since_ms / SELECT_MS)
}

/// How far down a glass button is, in pixels, from the look of the
/// tracker (whose travel is `PRESS_DEPTH_PX`).
pub fn glass_dy(look: &ButtonLook) -> f32 {
    look.dy_px * GLASS_TRAVEL_PX / PRESS_DEPTH_PX
}

/// How far the ring has spread over the floor, 0 to 1, `since_ms` after
/// a press. `None` after it is gone, and always with Motion: Less.
pub fn floor_ring(since_ms: f32, reduce_motion: bool) -> Option<f32> {
    if reduce_motion || !(0.0..FLOOR_RING_MS).contains(&since_ms) {
        return None;
    }
    Some(ease_out_cubic(since_ms / FLOOR_RING_MS))
}

/// How far up a block is, in pixels, `since_ms` after the ring passed it.
pub fn bob_dy(since_ms: f32, reduce_motion: bool) -> f32 {
    if reduce_motion || !(0.0..BOB_MS).contains(&since_ms) {
        return 0.0;
    }
    -BOB_PX * (std::f32::consts::PI * since_ms / BOB_MS).sin()
}

/// How far to the side the words of an action that cannot be done are,
/// `since_ms` after the press: a short shake that dies down. Nothing with
/// Motion: Less.
pub fn cannot_shake_dx(since_ms: f32, reduce_motion: bool) -> f32 {
    if reduce_motion || !(0.0..CANNOT_MS).contains(&since_ms) {
        return 0.0;
    }
    let x = since_ms / CANNOT_MS;
    CANNOT_SHAKE_PX * (2.5 * std::f32::consts::TAU * x).sin() * (1.0 - x) * (1.0 - x)
}

/// How much the words of an action that cannot be done blink darker,
/// 0 to 1 to 0 over `CANNOT_MS`. This stays with Motion: Less: it is a
/// change of color, not of place.
pub fn cannot_dip(since_ms: f32) -> f32 {
    if !(0.0..CANNOT_MS).contains(&since_ms) {
        return 0.0;
    }
    (std::f32::consts::PI * since_ms / CANNOT_MS).sin()
}

/// Something that happened to a button. `K` names the button.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ButtonEvent<K> {
    /// The pointer came onto the button.
    PointedAt(K),
    /// The mouse button went down on it.
    Pressed(K),
    /// The mouse button went up on it after it went down on it: the
    /// action starts now.
    Released(K),
    /// It was pressed or let go, and it cannot do anything now.
    CannotDo(K),
}

/// What the buttons of one screen are doing: which one the pointer is on,
/// which one is down, and when it started. It gives out the events and
/// the look of each button for any moment.
#[derive(Debug, Clone)]
pub struct ButtonTracker<K> {
    feel: ButtonFeel,
    over: Option<(K, f32)>,
    /// The button the pointer left last, when, and how lit it was.
    left: Option<(K, f32, f32)>,
    down: Option<(K, f32)>,
    /// The button that was let go last, and when.
    up: Option<(K, f32)>,
    /// The button that was pressed last, and when (for the ring).
    pressed_at: Option<(K, f32)>,
    /// The button whose pointed-at look a release spent.
    spent: Option<K>,
}

impl<K> Default for ButtonTracker<K> {
    fn default() -> Self {
        ButtonTracker {
            feel: ButtonFeel::default(),
            over: None,
            left: None,
            down: None,
            up: None,
            pressed_at: None,
            spent: None,
        }
    }
}

impl<K: Copy + PartialEq> ButtonTracker<K> {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_feel(feel: ButtonFeel) -> Self {
        ButtonTracker {
            feel,
            ..Self::default()
        }
    }

    /// The pointer is now on `over` (`None`: on no button) at `now_ms`.
    pub fn pointer_moved(
        &mut self,
        over: Option<K>,
        now_ms: f32,
        reduce_motion: bool,
    ) -> Vec<ButtonEvent<K>> {
        let before = self.over.map(|(key, _)| key);
        if before == over {
            return Vec::new();
        }
        if let Some((key, since)) = self.over.take() {
            let lit = self.lit_of(key, now_ms - since, reduce_motion);
            self.left = Some((key, now_ms, lit));
            if self.spent == Some(key) {
                self.spent = None;
            }
        }
        let mut events = Vec::new();
        if let Some(key) = over {
            self.over = Some((key, now_ms));
            events.push(ButtonEvent::PointedAt(key));
        }
        events
    }

    /// The mouse button went down with the pointer on `over`. `can` says
    /// whether that button can do anything now.
    pub fn mouse_down(
        &mut self,
        over: Option<K>,
        now_ms: f32,
        can: impl Fn(K) -> bool,
    ) -> Vec<ButtonEvent<K>> {
        let Some(key) = over else {
            self.down = None;
            return Vec::new();
        };
        self.up = None;
        if !can(key) {
            self.down = None;
            return vec![ButtonEvent::CannotDo(key)];
        }
        self.down = Some((key, now_ms));
        self.pressed_at = Some((key, now_ms));
        vec![ButtonEvent::Pressed(key)]
    }

    /// The mouse button went up with the pointer on `over`. The action
    /// starts (`Released`) only when it went down on the same button.
    pub fn mouse_up(&mut self, over: Option<K>, now_ms: f32) -> Vec<ButtonEvent<K>> {
        let down = self.down.take();
        match (down, over) {
            (Some((pressed, _)), Some(key)) if pressed == key => {
                self.up = Some((key, now_ms));
                if self.feel.spent_by_release {
                    self.spent = Some(key);
                }
                vec![ButtonEvent::Released(key)]
            }
            (Some((pressed, _)), _) => {
                // Let go somewhere else: it comes back, and nothing starts.
                self.up = Some((pressed, now_ms));
                Vec::new()
            }
            _ => Vec::new(),
        }
    }

    fn lit_of(&self, _key: K, since_ms: f32, reduce_motion: bool) -> f32 {
        pointed_in_over(since_ms, self.feel.point_in_ms, reduce_motion)
    }

    /// How `key` looks at `now_ms`.
    pub fn look(&self, key: K, now_ms: f32, reduce_motion: bool) -> ButtonLook {
        let mut look = ButtonLook::default();
        if let Some((over, since)) = self.over {
            if over == key && self.spent != Some(key) {
                let lit = self.lit_of(key, now_ms - since, reduce_motion);
                look.lit = lit;
                look.reveal = lit;
            }
        }
        if let Some((gone, at, from)) = self.left {
            if gone == key && self.over.is_none_or(|(over, _)| over != key) {
                let lit = pointed_out(from, now_ms - at, reduce_motion);
                look.lit = lit;
                look.reveal = lit;
            }
        }
        if let Some((down, _)) = self.down {
            if down == key {
                // Down at once: the first frame of the press is all the
                // way down.
                look.lit = 1.0;
                look.reveal = 1.0;
                look.flash = 1.0;
                look.edge = 1.0;
                look.dy_px = if reduce_motion { 0.0 } else { PRESS_DEPTH_PX };
            }
        } else if let Some((up, at)) = self.up {
            if up == key && now_ms - at < SETTLE_MS {
                let since = now_ms - at;
                let share = 1.0 - ease_out_cubic(since / SETTLE_MS);
                look.flash = share;
                look.edge = share;
                look.dy_px = settle_dy(since, reduce_motion);
            }
            if up == key && now_ms - at < FLOURISH_MS && !reduce_motion {
                look.flourish = Some((now_ms - at) / FLOURISH_MS);
            }
        }
        if let Some((pressed, at)) = self.pressed_at {
            if pressed == key && now_ms - at < RING_MS && !reduce_motion {
                look.ring = Some((now_ms - at).max(0.0) / RING_MS);
            }
        }
        look
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum Id {
        Walk,
        Exact,
    }

    #[test]
    fn pointing_arrives_in_eighty_milliseconds_and_leaves_in_a_hundred_and_twenty() {
        assert_eq!(pointed_in(0.0, false), 0.0);
        assert!(pointed_in(40.0, false) > 0.5, "ease-out: fast at first");
        assert_eq!(pointed_in(POINT_IN_MS, false), 1.0);
        assert_eq!(pointed_in(500.0, false), 1.0);
        assert_eq!(pointed_out(1.0, 0.0, false), 1.0);
        assert_eq!(pointed_out(1.0, POINT_OUT_MS, false), 0.0);
        assert!((pointed_out(0.5, 60.0, false) - 0.5 * (1.0 - ease_out_cubic(0.5))).abs() < 1e-6);
        // Motion: Less is a change of color at once.
        assert_eq!(pointed_in(0.0, true), 1.0);
        assert_eq!(pointed_out(1.0, 0.0, true), 0.0);
    }

    #[test]
    fn the_settle_starts_down_goes_past_its_place_once_and_ends_at_rest() {
        assert!((settle_dy(0.0, false) - PRESS_DEPTH_PX).abs() < 1e-6);
        let samples: Vec<f32> = (0..=16)
            .map(|n| settle_dy(n as f32 * 10.0, false))
            .collect();
        let lowest = samples.iter().copied().fold(f32::MAX, f32::min);
        assert!(lowest < -0.2, "a small overshoot: {lowest}");
        assert!(
            lowest > -PRESS_DEPTH_PX * 0.4,
            "and only a small one: {lowest}"
        );
        // One crossing of zero going up, one coming back: no ringing.
        let crossings = samples
            .windows(2)
            .filter(|pair| (pair[0] > 0.0) != (pair[1] > 0.0))
            .count();
        assert!(crossings <= 2, "{samples:?}");
        assert_eq!(settle_dy(SETTLE_MS, false), 0.0);
        assert_eq!(settle_dy(0.0, true), 0.0);
    }

    #[test]
    fn a_press_goes_down_in_its_first_frame_and_the_action_starts_on_release() {
        let mut tracker = ButtonTracker::new();
        let can = |_| true;
        assert_eq!(
            tracker.pointer_moved(Some(Id::Walk), 100.0, false),
            [ButtonEvent::PointedAt(Id::Walk)]
        );
        assert!(tracker
            .pointer_moved(Some(Id::Walk), 110.0, false)
            .is_empty());
        let rest = tracker.look(Id::Walk, 400.0, false);
        assert_eq!((rest.lit, rest.reveal, rest.dy_px), (1.0, 1.0, 0.0));

        assert_eq!(
            tracker.mouse_down(Some(Id::Walk), 500.0, can),
            [ButtonEvent::Pressed(Id::Walk)]
        );
        let down = tracker.look(Id::Walk, 500.0, false);
        assert_eq!(down.dy_px, PRESS_DEPTH_PX, "all the way down at once");
        assert_eq!(down.flash, 1.0);
        // Another button is not touched.
        assert_eq!(tracker.look(Id::Exact, 500.0, false), ButtonLook::default());

        assert_eq!(
            tracker.mouse_up(Some(Id::Walk), 620.0),
            [ButtonEvent::Released(Id::Walk)]
        );
        let up = tracker.look(Id::Walk, 620.0, false);
        assert_eq!(up.dy_px, PRESS_DEPTH_PX, "it starts coming back from down");
        let later = tracker.look(Id::Walk, 620.0 + SETTLE_MS, false);
        assert_eq!((later.dy_px, later.flash, later.edge), (0.0, 0.0, 0.0));
        let past = tracker.look(Id::Walk, 620.0 + 100.0, false);
        assert!(past.dy_px < 0.0, "a little past its place");
    }

    #[test]
    fn letting_go_somewhere_else_starts_nothing_and_a_button_that_cannot_says_so() {
        let mut tracker = ButtonTracker::new();
        tracker.mouse_down(Some(Id::Walk), 0.0, |_| true);
        assert!(tracker.mouse_up(Some(Id::Exact), 50.0).is_empty());
        assert!(
            tracker.mouse_up(Some(Id::Walk), 60.0).is_empty(),
            "already up"
        );
        assert_eq!(
            tracker.mouse_down(Some(Id::Exact), 100.0, |id| id != Id::Exact),
            [ButtonEvent::CannotDo(Id::Exact)]
        );
        assert_eq!(tracker.look(Id::Exact, 100.0, false).dy_px, 0.0);
        assert!(tracker.mouse_up(Some(Id::Exact), 150.0).is_empty());
    }

    #[test]
    fn with_motion_less_a_press_is_only_a_change_of_color() {
        let mut tracker = ButtonTracker::new();
        tracker.pointer_moved(Some(Id::Walk), 0.0, true);
        tracker.mouse_down(Some(Id::Walk), 10.0, |_| true);
        let down = tracker.look(Id::Walk, 10.0, true);
        assert_eq!((down.dy_px, down.flash), (0.0, 1.0));
        tracker.mouse_up(Some(Id::Walk), 20.0);
        assert_eq!(tracker.look(Id::Walk, 30.0, true).dy_px, 0.0);
        tracker.pointer_moved(None, 40.0, true);
        assert_eq!(tracker.look(Id::Walk, 40.0, true).lit, 0.0);
    }

    #[test]
    fn a_release_has_a_flourish_and_a_press_a_ring_and_a_spent_look_stays_gone() {
        let feel = ButtonFeel {
            point_in_ms: WIPE_IN_MS,
            spent_by_release: true,
        };
        let mut tracker = ButtonTracker::with_feel(feel);
        tracker.pointer_moved(Some(Id::Walk), 0.0, false);
        assert!(
            tracker.look(Id::Walk, 60.0, false).lit < 1.0,
            "slower to arrive"
        );
        assert_eq!(tracker.look(Id::Walk, WIPE_IN_MS, false).lit, 1.0);
        tracker.mouse_down(Some(Id::Walk), 200.0, |_| true);
        assert_eq!(tracker.look(Id::Walk, 200.0, false).ring, Some(0.0));
        assert_eq!(tracker.look(Id::Walk, 200.0, false).flourish, None);
        tracker.mouse_up(Some(Id::Walk), 300.0);
        let drain = tracker.look(Id::Walk, 300.0 + FLOURISH_MS / 2.0, false);
        assert_eq!(drain.flourish, Some(0.5));
        assert!(drain.ring.is_some_and(|ring| ring > 0.0 && ring < 1.0));
        // Spent: not lit under a pointer that stays, lit again after it
        // left and came back.
        assert_eq!(tracker.look(Id::Walk, 600.0, false).lit, 0.0);
        assert_eq!(tracker.look(Id::Walk, 600.0, false).flourish, None);
        tracker.pointer_moved(None, 700.0, false);
        tracker.pointer_moved(Some(Id::Walk), 800.0, false);
        assert_eq!(tracker.look(Id::Walk, 800.0 + WIPE_IN_MS, false).lit, 1.0);
        // Motion: Less has neither.
        let mut tracker = ButtonTracker::new();
        tracker.mouse_down(Some(Id::Walk), 0.0, |_| true);
        tracker.mouse_up(Some(Id::Walk), 10.0);
        let look = tracker.look(Id::Walk, 20.0, true);
        assert_eq!((look.flourish, look.ring), (None, None));
    }

    #[test]
    fn the_round_three_timings_start_and_end_where_they_should() {
        // The flight of the light block ends at 1 and goes a little past.
        assert!(cursor_spring(0.0, false).abs() < 0.01);
        let peak = (0..=22)
            .map(|n| cursor_spring(n as f32 * 10.0, false))
            .fold(0.0_f32, f32::max);
        assert!(peak > 1.01 && peak < 1.08, "a small overshoot: {peak}");
        assert_eq!(cursor_spring(CURSOR_SPRING_MS, false), 1.0);
        assert_eq!(cursor_spring(0.0, true), 1.0);
        // The block is across the words in a quarter of a second at most.
        assert_eq!(select_sweep(SELECT_MS, false), 1.0);
        assert!(select_sweep(30.0, false) > 0.6, "fast at first");
        // The glass goes down 5 px and comes back past its place by a little.
        let down = ButtonLook {
            dy_px: PRESS_DEPTH_PX,
            ..ButtonLook::default()
        };
        assert_eq!(glass_dy(&down), GLASS_TRAVEL_PX);
        // A ring and a bob are over in time and are not there with Motion: Less.
        assert!(floor_ring(0.0, false).is_some());
        assert!(floor_ring(FLOOR_RING_MS, false).is_none());
        assert!(floor_ring(100.0, true).is_none());
        assert!(bob_dy(BOB_MS / 2.0, false) <= -BOB_PX + 1e-4);
        assert_eq!(bob_dy(BOB_MS, false), 0.0);
        assert_eq!(bob_dy(BOB_MS / 2.0, true), 0.0);
        // The shake dies down; Motion: Less keeps the dip and drops the shake.
        let late = cannot_shake_dx(CANNOT_MS * 0.95, false).abs();
        assert!(late < 0.2, "{late}");
        assert_eq!(cannot_shake_dx(40.0, true), 0.0);
        assert!(cannot_dip(CANNOT_MS / 2.0) > 0.99);
        assert_eq!(cannot_dip(CANNOT_MS), 0.0);
    }

    #[test]
    fn the_round_four_timings_squash_pop_bloom_and_breathe() {
        // The breath stays between 0.55 and 1 and is steady with Motion: Less.
        let samples: Vec<f32> = (0..28).map(|n| breath(n as f32 * 100.0, false)).collect();
        assert!(samples.iter().all(|b| (0.549..=1.001).contains(b)));
        assert!(samples.iter().copied().fold(0.0, f32::max) > 0.95);
        assert_eq!(breath(0.0, true), breath(900.0, true));
        // Down in the first frames of a press, past its size once after the
        // release, still at the end.
        assert!(squash(true, 20.0, None, false) > 0.5);
        assert_eq!(squash(true, SQUASH_MS, None, false), 1.0);
        assert!((squash(false, 0.0, Some(0.0), false) - 1.0).abs() < 1e-6);
        let after: Vec<f32> = (0..=28)
            .map(|n| squash(false, 0.0, Some(n as f32 * 10.0), false))
            .collect();
        let past = after.iter().copied().fold(f32::MAX, f32::min);
        assert!(past < -0.2 && past > -0.6, "past its size by a bit: {past}");
        assert_eq!(squash(false, 0.0, Some(POP_MS), false), 0.0);
        assert_eq!(squash(true, 50.0, None, true), 0.0);
        // The bloom comes in and fades; the ripple runs and ends.
        assert_eq!(bloom(true, BLOOM_IN_MS, None, false), 1.0);
        assert_eq!(bloom(false, 0.0, Some(BLOOM_MS), false), 0.0);
        assert_eq!(bloom(true, 0.0, None, true), 1.0);
        assert_eq!(bloom(false, 0.0, Some(10.0), true), 0.0);
        assert!(ripple(100.0, false).is_some());
        assert!(ripple(RIPPLE_MS, false).is_none());
        assert!(ripple(100.0, true).is_none());
    }

    #[test]
    fn the_round_five_press_is_hard_fast_and_has_no_bounce() {
        // Down at once, all of it; back in 60 ms and never above its place.
        assert_eq!(sink_px(true, None, false), PRESS_DEPTH_PX);
        assert_eq!(sink_px(false, Some(SINK_RETURN_MS), false), 0.0);
        let back: Vec<f32> = (0..=6)
            .map(|n| sink_px(false, Some(n as f32 * 10.0), false))
            .collect();
        assert!(back.iter().all(|d| (0.0..=PRESS_DEPTH_PX).contains(d)));
        assert!(back.windows(2).all(|w| w[1] <= w[0]));
        assert_eq!(sink_px(true, None, true), 0.0);
        // The white goes across in `SELECT_MS` and back the same way.
        assert_eq!(press_sweep(true, SELECT_MS, None, false), 1.0);
        assert_eq!(press_sweep(false, 0.0, Some(SELECT_MS), false), 0.0);
        assert_eq!(press_sweep(true, 0.0, None, true), 1.0);
        assert_eq!(press_sweep(false, 0.0, Some(10.0), true), 0.0);
        // Two frames of flash, and no more.
        assert!(white_flash(true, 10.0, false));
        assert!(!white_flash(true, FLASH_MS, false));
        assert!(!white_flash(false, 0.0, false));
        assert!(white_flash(true, 500.0, true));
    }

    #[test]
    fn a_pressed_round_button_shrinks_six_percent_and_comes_back_without_a_bounce() {
        assert_eq!(press_scale(false, 0.0, None, false), 1.0);
        assert!((press_scale(true, SCALE_IN_MS, None, false) - PRESS_SCALE).abs() < 1e-6);
        assert_eq!(press_scale(false, 0.0, Some(SCALE_OUT_MS), false), 1.0);
        let back: Vec<f32> = (0..=12)
            .map(|n| press_scale(false, 0.0, Some(n as f32 * 10.0), false))
            .collect();
        assert!(back.iter().all(|s| (PRESS_SCALE..=1.0).contains(s)));
        assert!(back.windows(2).all(|w| w[1] >= w[0]));
        assert_eq!(press_scale(true, 500.0, None, true), 1.0);
    }

    #[test]
    fn a_pressed_slab_sinks_all_the_way_and_comes_back() {
        assert_eq!(slab_sink(false, 0.0, None, false), 0.0);
        assert!((slab_sink(true, SCALE_IN_MS, None, false) - 1.0).abs() < 1e-5);
        assert_eq!(slab_sink(false, 0.0, Some(SCALE_OUT_MS), false), 0.0);
        assert_eq!(slab_sink(true, 500.0, None, true), 0.0);
    }

    #[test]
    fn leaving_fades_the_light_from_where_it_was() {
        let mut tracker = ButtonTracker::new();
        tracker.pointer_moved(Some(Id::Walk), 0.0, false);
        // Leaves while half lit.
        let half = pointed_in(20.0, false);
        tracker.pointer_moved(None, 20.0, false);
        let start = tracker.look(Id::Walk, 20.0, false).lit;
        assert!((start - half).abs() < 1e-6);
        assert_eq!(tracker.look(Id::Walk, 20.0 + POINT_OUT_MS, false).lit, 0.0);
    }
}
