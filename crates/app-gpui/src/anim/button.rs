//! How a button feels: the timings and curves of pointing at it, pressing
//! it and letting go, and the small events its code gives out.
//!
//! One place for the whole app, so every button moves the same way. No
//! GPUI types: everything is a plain function of time in milliseconds, so
//! a test or a clip can play a press frame by frame.
//!
//! - Pointed at: the button lights up in `POINT_IN_MS` and its key shows
//!   above it. When the pointer leaves, the light fades in `POINT_OUT_MS`.
//! - Pressed: the glass squashes in `SINK_IN_MS`. Let go: it springs back
//!   in `SINK_OUT_MS` and goes a little past its rest before it settles.
//! - Cannot do: the button dims and shakes sideways by `CANNOT_SHAKE_PX`
//!   for `CANNOT_MS`.
//! - With Motion: Less nothing moves. The light and the dimming change
//!   color only.
//!
//! The events (`ButtonEvent`) are for whatever wants to react to a button.
//! This module plays no sound.

use crate::anim::{ease_out_cubic, spring_settle};
pub use crate::anim::{
    CANNOT_MS, CANNOT_SHAKE_PX, POINT_IN_MS, POINT_OUT_MS, SINK_IN_MS, SINK_OUT_MS,
};

/// Shared beat state for non-button interactive canvas items (blocks,
/// bridges, feature names, words, screenshots), using the exact same
/// curves and timings as glass buttons.
pub type ItemBeat = ButtonBeat;

/// Shared interaction tracker for non-button interactive canvas items.
pub type ItemTracker<K> = ButtonTracker<K>;

/// The pointer is on the button since `since_ms`: how lit it is, 0 to 1.
pub fn pointed_in(since_ms: f32, reduce_motion: bool) -> f32 {
    if reduce_motion {
        return 1.0;
    }
    ease_out_cubic(since_ms / POINT_IN_MS)
}

/// The pointer left `since_ms` ago while the button was `from` lit.
pub fn pointed_out(from: f32, since_ms: f32, reduce_motion: bool) -> f32 {
    if reduce_motion {
        return 0.0;
    }
    from * (1.0 - ease_out_cubic(since_ms / POINT_OUT_MS))
}

/// How far a pressed button is squashed, 0 (rest) to 1 (down):
/// `since_press_ms` after the mouse button went down while it is `held`,
/// else `since_release_ms` after it went up, when it springs back with a
/// small overshoot (a little under 0) before it settles. With Motion: Less
/// it never moves.
pub fn sink(
    held: bool,
    since_press_ms: f32,
    since_release_ms: Option<f32>,
    reduce_motion: bool,
) -> f32 {
    if reduce_motion {
        return 0.0;
    }
    if held {
        return ease_out_cubic(since_press_ms / SINK_IN_MS);
    }
    match since_release_ms {
        Some(since) if (0.0..SINK_OUT_MS).contains(&since) => {
            // A damped spring: 1 at the start, past 0 once, then 0.
            spring_settle(since / SINK_OUT_MS)
        }
        _ => 0.0,
    }
}

/// How far a button that cannot be pressed has shaken sideways, in
/// pixels, `since_ms` after the press: a short shake that dies down.
/// Nothing with Motion: Less.
pub fn cannot_shake_dx(since_ms: f32, reduce_motion: bool) -> f32 {
    if reduce_motion || !(0.0..CANNOT_MS).contains(&since_ms) {
        return 0.0;
    }
    let x = since_ms / CANNOT_MS;
    CANNOT_SHAKE_PX * (2.5 * std::f32::consts::TAU * x).sin() * (1.0 - x) * (1.0 - x)
}

/// How much a button that cannot be pressed blinks darker, 0 to 1 to 0
/// over `CANNOT_MS`. This stays with Motion: Less: it is a change of
/// color, not of place.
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
    /// It was pressed, and it cannot do anything now.
    CannotDo(K),
}

/// What one button is doing at one moment, for the frame.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct ButtonBeat {
    /// How lit it is, 0 to 1.
    pub lit: f32,
    /// How far it has sunk onto its edge, 0 to 1.
    pub sink: f32,
    /// `Some(ms)` for `CANNOT_MS` after a press that could not be done.
    pub cannot_since: Option<f32>,
}

/// A moment, in milliseconds from any fixed start. Whole app sessions run
/// for hours, so it is kept in a `f64`.
pub type Ms = f64;

/// What the buttons of one screen are doing: which one the pointer is on,
/// which one is down, and when it started. It gives out the events and
/// the beat of each button for any moment.
#[derive(Debug, Clone)]
pub struct ButtonTracker<K> {
    over: Option<(K, Ms)>,
    /// The button the pointer left last, when, and how lit it was.
    left: Option<(K, Ms, f32)>,
    down: Option<(K, Ms)>,
    /// The button that was let go last, and when.
    up: Option<(K, Ms)>,
    /// The button that could not be pressed last, and when.
    cannot: Option<(K, Ms)>,
}

impl<K> Default for ButtonTracker<K> {
    fn default() -> Self {
        ButtonTracker {
            over: None,
            left: None,
            down: None,
            up: None,
            cannot: None,
        }
    }
}

fn since(now: Ms, at: Ms) -> f32 {
    (now - at) as f32
}

impl<K: Copy + PartialEq> ButtonTracker<K> {
    pub fn new() -> Self {
        Self::default()
    }

    /// The button the pointer is on.
    pub fn over(&self) -> Option<K> {
        self.over.map(|(key, _)| key)
    }

    /// The pointer is now on `over` (`None`: on no button) at `now`.
    pub fn pointer_moved(
        &mut self,
        over: Option<K>,
        now: Ms,
        reduce_motion: bool,
    ) -> Vec<ButtonEvent<K>> {
        let before = self.over.map(|(key, _)| key);
        if before == over {
            return Vec::new();
        }
        if let Some((key, at)) = self.over.take() {
            let lit = pointed_in(since(now, at), reduce_motion);
            self.left = Some((key, now, lit));
        }
        let mut events = Vec::new();
        if let Some(key) = over {
            self.over = Some((key, now));
            events.push(ButtonEvent::PointedAt(key));
        }
        events
    }

    /// The mouse button went down with the pointer on `over`. `can` says
    /// whether that button can do anything now: a button that cannot does
    /// not sink, it shakes.
    pub fn mouse_down(
        &mut self,
        over: Option<K>,
        now: Ms,
        can: impl Fn(K) -> bool,
    ) -> Vec<ButtonEvent<K>> {
        let Some(key) = over else {
            self.down = None;
            return Vec::new();
        };
        self.up = None;
        if !can(key) {
            self.down = None;
            self.cannot = Some((key, now));
            return vec![ButtonEvent::CannotDo(key)];
        }
        self.down = Some((key, now));
        vec![ButtonEvent::Pressed(key)]
    }

    /// The button could not do what it was asked (its key was pressed, or
    /// it was clicked): it shakes and dims.
    pub fn cannot_do(&mut self, key: K, now: Ms) {
        self.cannot = Some((key, now));
    }

    /// The mouse button went up with the pointer on `over`. The action
    /// starts (`Released`) only when it went down on the same button.
    pub fn mouse_up(&mut self, over: Option<K>, now: Ms) -> Vec<ButtonEvent<K>> {
        let down = self.down.take();
        match (down, over) {
            (Some((pressed, _)), Some(key)) if pressed == key => {
                self.up = Some((key, now));
                vec![ButtonEvent::Released(key)]
            }
            (Some((pressed, _)), _) => {
                // Let go somewhere else: it comes back, and nothing starts.
                self.up = Some((pressed, now));
                Vec::new()
            }
            _ => Vec::new(),
        }
    }

    fn lit_of(&self, key: K, now: Ms, reduce_motion: bool) -> f32 {
        let mut lit = 0.0;
        if let Some((over, at)) = self.over {
            if over == key {
                lit = pointed_in(since(now, at), reduce_motion);
            }
        }
        if let Some((gone, at, from)) = self.left {
            if gone == key && self.over.is_none_or(|(over, _)| over != key) {
                lit = pointed_out(from, since(now, at), reduce_motion);
            }
        }
        lit
    }

    /// How `key` looks and moves at `now`.
    pub fn beat(&self, key: K, now: Ms, reduce_motion: bool) -> ButtonBeat {
        let down = self.down.filter(|(down, _)| *down == key);
        let up = self.up.filter(|(up, _)| *up == key);
        let held = down.is_some();
        let since_press = down.map_or(0.0, |(_, at)| since(now, at));
        let mut lit = self.lit_of(key, now, reduce_motion);
        let sunk = sink(
            held,
            since_press,
            up.map(|(_, at)| since(now, at)),
            reduce_motion,
        );
        if held || sunk > 0.0 {
            lit = lit.max(0.6);
        }
        ButtonBeat {
            lit,
            sink: sunk,
            cannot_since: self
                .cannot
                .filter(|(cannot, at)| {
                    *cannot == key && (0.0..CANNOT_MS).contains(&since(now, *at))
                })
                .map(|(_, at)| since(now, at)),
        }
    }

    /// The beat of every button that is doing anything at `now`.
    pub fn beats(&self, now: Ms, reduce_motion: bool) -> Vec<(K, ButtonBeat)> {
        let mut keys: Vec<K> = Vec::new();
        let named = [
            self.over.map(|(key, _)| key),
            self.left.map(|(key, _, _)| key),
            self.down.map(|(key, _)| key),
            self.up.map(|(key, _)| key),
            self.cannot.map(|(key, _)| key),
        ];
        for key in named.into_iter().flatten() {
            if !keys.contains(&key) {
                keys.push(key);
            }
        }
        keys.into_iter()
            .map(|key| (key, self.beat(key, now, reduce_motion)))
            .filter(|(_, beat)| *beat != ButtonBeat::default())
            .collect()
    }

    /// Cancels an active press without firing `Released` (for example,
    /// when a mouse press on a canvas item turns into a camera drag).
    pub fn cancel_press(&mut self, now: Ms) {
        if let Some((pressed, _)) = self.down.take() {
            self.up = Some((pressed, now));
        }
    }

    /// The pointer left the view or window: clears hover and cancels any
    /// in-progress press so releasing outside the window never leaves a
    /// button stuck down.
    pub fn pointer_left(&mut self, now: Ms, reduce_motion: bool) {
        self.pointer_moved(None, now, reduce_motion);
        self.cancel_press(now);
    }

    /// `true` while any button is lit, sinking or shaking, so the frame is
    /// asked for again.
    pub fn moving(&self, now: Ms) -> bool {
        self.moving_for(now, false)
    }

    /// `true` while any tracked item still needs animation frames at `now`.
    /// Under Motion: Less, hover and press transitions snap immediately, so
    /// only a `cannot` color dip continues animating until `CANNOT_MS`.
    pub fn moving_for(&self, now: Ms, reduce_motion: bool) -> bool {
        let recent = |at: Ms, len: f32| (0.0..f64::from(len)).contains(&(now - at));
        let cannot = self.cannot.is_some_and(|(_, at)| recent(at, CANNOT_MS));
        if reduce_motion {
            return cannot;
        }
        self.down.is_some_and(|(_, at)| recent(at, SINK_IN_MS))
            || self.up.is_some_and(|(_, at)| recent(at, SINK_OUT_MS))
            || cannot
            || self.over.is_some_and(|(_, at)| recent(at, POINT_IN_MS))
            || self.left.is_some_and(|(_, at, _)| recent(at, POINT_OUT_MS))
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

    fn ms(x: f32) -> Ms {
        Ms::from(x)
    }

    #[test]
    fn pointing_arrives_in_eighty_milliseconds_and_leaves_in_a_hundred_and_twenty() {
        assert_eq!(pointed_in(0.0, false), 0.0);
        assert!(pointed_in(40.0, false) > 0.5, "ease-out: fast at first");
        assert_eq!(pointed_in(POINT_IN_MS, false), 1.0);
        assert_eq!(pointed_out(1.0, 0.0, false), 1.0);
        assert_eq!(pointed_out(1.0, POINT_OUT_MS, false), 0.0);
        // Motion: Less is a change of color at once.
        assert_eq!(pointed_in(0.0, true), 1.0);
        assert_eq!(pointed_out(1.0, 0.0, true), 0.0);
    }

    #[test]
    fn a_pressed_button_squashes_all_the_way_and_springs_back_with_a_small_overshoot() {
        assert_eq!(sink(false, 0.0, None, false), 0.0);
        assert!((sink(true, SINK_IN_MS, None, false) - 1.0).abs() < 1e-6);
        assert_eq!(sink(false, 0.0, Some(0.0), false), 1.0);
        assert_eq!(sink(false, 0.0, Some(SINK_OUT_MS), false), 0.0);
        let back: Vec<f32> = (0..=12)
            .map(|n| sink(false, 0.0, Some(n as f32 * SINK_OUT_MS / 12.0), false))
            .collect();
        // It starts at 1, goes a little past rest once, and ends at rest.
        assert!(back.iter().all(|s| (-0.2..=1.0).contains(s)));
        let low = back.iter().copied().fold(f32::MAX, f32::min);
        assert!((-0.2..-0.03).contains(&low), "an overshoot of {low}");
        assert!(back[..4].windows(2).all(|w| w[1] < w[0]));
        // Motion: Less never moves it.
        assert_eq!(sink(true, 500.0, None, true), 0.0);
    }

    #[test]
    fn a_button_that_cannot_shakes_two_pixels_and_dims_and_motion_less_only_dims() {
        let peak = (0..24)
            .map(|n| cannot_shake_dx(n as f32 * 10.0, false).abs())
            .fold(0.0_f32, f32::max);
        assert!(peak > 1.0 && peak <= CANNOT_SHAKE_PX + 1e-4, "{peak}");
        assert!(cannot_shake_dx(CANNOT_MS * 0.95, false).abs() < 0.2);
        assert_eq!(cannot_shake_dx(40.0, true), 0.0);
        assert!(cannot_dip(CANNOT_MS / 2.0) > 0.99);
        assert_eq!(cannot_dip(CANNOT_MS), 0.0);
    }

    #[test]
    fn a_press_goes_down_at_once_and_the_action_starts_on_release() {
        let mut tracker = ButtonTracker::new();
        let can = |_| true;
        assert_eq!(
            tracker.pointer_moved(Some(Id::Walk), 100.0, false),
            [ButtonEvent::PointedAt(Id::Walk)]
        );
        assert!(tracker
            .pointer_moved(Some(Id::Walk), 110.0, false)
            .is_empty());
        assert_eq!(tracker.beat(Id::Walk, 400.0, false).lit, 1.0);

        assert_eq!(
            tracker.mouse_down(Some(Id::Walk), 500.0, can),
            [ButtonEvent::Pressed(Id::Walk)]
        );
        assert!(tracker.beat(Id::Walk, 500.0 + ms(SINK_IN_MS), false).sink > 0.99);
        // Another button is not touched.
        assert_eq!(tracker.beat(Id::Exact, 500.0, false), ButtonBeat::default());

        assert_eq!(
            tracker.mouse_up(Some(Id::Walk), 620.0),
            [ButtonEvent::Released(Id::Walk)]
        );
        assert!(tracker.beat(Id::Walk, 620.0, false).sink > 0.99);
        assert_eq!(
            tracker.beat(Id::Walk, 620.0 + ms(SINK_OUT_MS), false).sink,
            0.0
        );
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
        let beat = tracker.beat(Id::Exact, 150.0, false);
        assert_eq!((beat.sink, beat.cannot_since), (0.0, Some(50.0)));
        assert_eq!(
            tracker
                .beat(Id::Exact, 100.0 + ms(CANNOT_MS), false)
                .cannot_since,
            None
        );
        assert!(tracker.mouse_up(Some(Id::Exact), 150.0).is_empty());
    }

    #[test]
    fn a_button_that_could_not_do_its_key_shakes_too() {
        let mut tracker = ButtonTracker::new();
        tracker.cannot_do(Id::Exact, 10.0);
        assert_eq!(
            tracker.beat(Id::Exact, 50.0, false).cannot_since,
            Some(40.0)
        );
        assert!(tracker.moving(50.0));
        assert!(!tracker.moving(10.0 + ms(CANNOT_MS) + 1.0));
    }

    #[test]
    fn with_motion_less_a_press_is_only_a_change_of_color() {
        let mut tracker = ButtonTracker::new();
        tracker.pointer_moved(Some(Id::Walk), 0.0, true);
        tracker.mouse_down(Some(Id::Walk), 10.0, |_| true);
        let down = tracker.beat(Id::Walk, 10.0, true);
        assert_eq!((down.sink, down.lit), (0.0, 1.0));
        tracker.mouse_up(Some(Id::Walk), 20.0);
        tracker.pointer_moved(None, 40.0, true);
        assert_eq!(tracker.beat(Id::Walk, 40.0, true).lit, 0.0);
    }

    #[test]
    fn the_beats_list_only_buttons_that_are_doing_something() {
        let mut tracker = ButtonTracker::new();
        assert!(tracker.beats(0.0, false).is_empty());
        tracker.pointer_moved(Some(Id::Walk), 0.0, false);
        tracker.cannot_do(Id::Exact, 0.0);
        let beats = tracker.beats(500.0, false);
        assert_eq!(beats.len(), 1, "the shake is over, the light is on");
        assert_eq!(beats[0].0, Id::Walk);
        // A long session keeps its precision: hours in, 80 ms still is 80.
        let hours: Ms = 1.0e8;
        tracker.pointer_moved(Some(Id::Exact), hours, false);
        let lit = tracker.beat(Id::Exact, hours + 40.0, false).lit;
        assert!(lit > 0.5 && lit < 1.0, "{lit}");
    }

    #[test]
    fn item_tracker_cancels_press_on_drag_and_snaps_moving_for_less_motion() {
        let mut tracker = ItemTracker::new();
        tracker.pointer_moved(Some(Id::Walk), 0.0, true);
        // Under Motion: Less, hover snaps immediately so moving_for is false.
        assert!(!tracker.moving_for(10.0, true));
        tracker.mouse_down(Some(Id::Walk), 20.0, |_| true);
        assert!(!tracker.moving_for(30.0, true));
        // A cannot-do color dip still ticks under Motion: Less until CANNOT_MS.
        tracker.cannot_do(Id::Exact, 50.0);
        assert!(tracker.moving_for(100.0, true));
        assert!(!tracker.moving_for(50.0 + ms(CANNOT_MS) + 1.0, true));

        // Under Full Motion, cancelling a press on drag springs back without firing Released.
        let mut full = ItemTracker::new();
        full.mouse_down(Some(Id::Walk), 0.0, |_| true);
        assert!(full.beat(Id::Walk, ms(SINK_IN_MS), false).sink > 0.99);
        full.cancel_press(100.0);
        assert!(full.moving_for(150.0, false));
        assert!(full.mouse_up(Some(Id::Walk), 160.0).is_empty());
        assert_eq!(
            full.beat(Id::Walk, 100.0 + ms(SINK_OUT_MS), false).sink,
            0.0
        );
    }

    #[test]
    fn held_button_settles_after_sink_in_and_clears_on_pointer_left() {
        let mut tracker = ButtonTracker::new();
        tracker.pointer_moved(Some(Id::Walk), 0.0, false);
        tracker.mouse_down(Some(Id::Walk), 200.0, |_| true);
        // Active during sink-in (0..SINK_IN_MS).
        assert!(tracker.moving_for(220.0, false));
        // Once fully squashed, holding the button stops requesting frames.
        assert!(!tracker.moving_for(200.0 + ms(SINK_IN_MS) + 1.0, false));
        // Leaving the view cancels the stale press and springs back cleanly.
        tracker.pointer_left(400.0, false);
        assert!(tracker.moving_for(450.0, false));
        assert!(!tracker.moving_for(400.0 + ms(SINK_OUT_MS) + 1.0, false));
        assert_eq!(
            tracker.beat(Id::Walk, 400.0 + ms(SINK_OUT_MS), false),
            ButtonBeat::default()
        );
    }
}
