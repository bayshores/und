//! Shared timing constants, easing curves, and smooth camera interpolation
//! helpers for native 60/120fps GPUI transitions.
//!
//! One source of truth for the whole app: buttons, canvas items (blocks,
//! bridges, feature names, words), toolbar, stack, territory, ways in,
//! make it yours, and agent pick all share these timings and curves. With
//! Motion: Less, everything snaps to its end state with color-only feedback.

use std::time::{Duration, Instant};

use gpui::{ease_out_quint, Animation, Context, WeakEntity, Window};

use crate::state::ActiveTab;

/// Schedules a single next-frame redraw of `cx`'s entity through one central
/// choke-point so headless performance tests can count every frame request
/// and static guards can enforce active-window / reduce-motion discipline.
pub fn request_next_frame<V: 'static>(
    window: &mut Window,
    cx: &mut Context<V>,
    reason: &'static str,
) {
    request_next_frame_weak(window, cx.entity().downgrade(), reason);
}

/// Same central frame-request choke-point for callers that only hold a
/// `WeakEntity<V>` and `&mut Window`.
pub fn request_next_frame_weak<V: 'static>(
    window: &mut Window,
    handle: WeakEntity<V>,
    _reason: &'static str,
) {
    #[cfg(test)]
    crate::perf_counters::record_next_frame();

    window.on_next_frame(move |_, cx| {
        let _ = handle.update(cx, |_, cx| cx.notify());
    });
}

// The motion of the picture: springs, a timeline and presets, all as plain
// functions of time.
#[allow(dead_code)]
pub mod motion;

// How a button or interactive item feels: pointing, pressing, letting go,
// and its events.
pub mod button;

// Shared one-shot wake timer for discrete animations (carets, quiet pauses).
pub mod wake;

/// Fixed width of each tab button inside the centered toolbar capsule so
/// switching active tabs never shifts surrounding chrome by even 1 pixel.
pub const TOOLBAR_TAB_WIDTH: f32 = 76.0;
/// Horizontal gap between adjacent tab buttons inside the toolbar capsule.
pub const TOOLBAR_TAB_GAP: f32 = 2.0;
/// Inner horizontal padding inside the toolbar capsule before the first tab.
pub const TOOLBAR_CAPSULE_PAD_X: f32 = 4.0;

// ---------------------------------------------------------------------------
// Interactive response timings (shared by buttons and canvas items)
// ---------------------------------------------------------------------------

/// How fast a pointed-at state arrives after the pointer enters an item.
pub const POINT_IN_MS: f32 = 80.0;
/// How fast the pointed-at light fades after the pointer leaves an item.
pub const POINT_OUT_MS: f32 = 120.0;
/// How fast a pressed item squashes / sinks down under the mouse button.
pub const SINK_IN_MS: f32 = 70.0;
/// How fast a released item springs back (and feature hover buttons morph).
pub const SINK_OUT_MS: f32 = 260.0;
/// Down-stroke duration before a button's action fires, in milliseconds.
pub const PRESS_DOWN_MS: u64 = 90;
/// Down-stroke duration before a button's action fires.
pub const PRESS_DOWN: Duration = Duration::from_millis(PRESS_DOWN_MS);
/// How long an action that cannot be done dims and shakes sideways.
pub const CANNOT_MS: f32 = 240.0;
/// Maximum horizontal shake displacement for a cannot-do response, in pixels.
pub const CANNOT_SHAKE_PX: f32 = 2.0;
/// Grace window keeping a hovered feature's buttons open while the pointer
/// travels from the name to the buttons, in milliseconds.
pub const HOVER_GRACE_MS: f64 = 300.0;
/// Time constant (seconds) for cursor-reactive glass light trailing.
pub const LIGHT_TRAIL_SECS: f32 = POINT_OUT_MS / 1000.0;
/// Time constant (seconds) for subtle foreground parallax trailing.
pub const PARALLAX_TRAIL_SECS: f32 = 0.20;

// ---------------------------------------------------------------------------
// View, screen, and look transition timings
// ---------------------------------------------------------------------------

pub const TAB_PILL_MS: u64 = 210;
pub const PAGE_TRANSITION_MS: u64 = 180;
pub const SHEET_TRANSITION_MS: u64 = 180;
pub const POPOVER_TRANSITION_MS: u64 = 160;
pub const POPOVER_CLOSE_MS: u64 = 140;
pub const CAMERA_GLIDE_MS: u64 = 220;
/// How long a choice highlight glides on `ways_in` and `make_yours`.
pub const CHOOSE_TRANSITION_MS: u64 = 220;
pub const CHOOSE_LEN: f32 = CHOOSE_TRANSITION_MS as f32 / 1000.0;
/// How long matching blocks/nodes glide between looks or views
/// (`exact <-> by-feature`, `strips <-> islands <-> building`).
pub const VIEW_TRANSITION_MS: u64 = 380;
pub const VIEW_TRANSITION_SECS: f32 = VIEW_TRANSITION_MS as f32 / 1000.0;
/// How long a sentence line arrives on guided setup screens.
pub const LINE_ARRIVE_SECS: f32 = 0.30;
/// How long a carried block takes to rise when lifted, and to land.
pub const LIFT_LEN: Duration = Duration::from_millis(220);
pub const LAND_LEN: Duration = Duration::from_millis(480);
/// How long a hidden feature takes to sink, and the remaining features to
/// close up into their new places.
pub const HIDE_LEN: Duration = Duration::from_millis(450);
pub const CLOSE_LEN: Duration = Duration::from_millis(500);

/// Linear interpolation between two floating-point values.
#[inline]
pub fn lerp(from: f32, to: f32, t: f32) -> f32 {
    from + (to - from) * t.clamp(0.0, 1.0)
}

/// Smooth cubic ease-out curve in `[0.0, 1.0]`.
#[inline]
pub fn ease_out_cubic(t: f32) -> f32 {
    let clamped = t.clamp(0.0, 1.0);
    1.0 - (1.0 - clamped).powi(3)
}

/// Cubic ease-in-out curve in `[0.0, 1.0]`: slow, fast, slow.
#[inline]
pub fn ease_in_out_cubic(t: f32) -> f32 {
    let x = t.clamp(0.0, 1.0);
    if x < 0.5 {
        4.0 * x * x * x
    } else {
        1.0 - (-2.0 * x + 2.0).powi(3) / 2.0
    }
}

/// Damped spring settle from `1.0` at `x = 0.0` to `0.0` at `x = 1.0`,
/// going slightly past `0.0` once before resting. Used for button release,
/// canvas item release, and feature hover button morph.
#[inline]
pub fn spring_settle(x: f32) -> f32 {
    if x <= 0.0 {
        return 1.0;
    }
    if x >= 1.0 {
        return 0.0;
    }
    (-4.5 * x).exp() * (7.0 * x).cos() * (1.0 - x * x * x)
}

/// Eased transition progress in `[0.0, 1.0]` for `elapsed_secs` over
/// `duration_secs`. Under Motion: Less, snaps immediately to `1.0`.
#[inline]
pub fn transition_share(elapsed_secs: f32, duration_secs: f32, reduce_motion: bool) -> f32 {
    if reduce_motion || duration_secs <= 0.0 {
        return 1.0;
    }
    ease_out_cubic((elapsed_secs / duration_secs).clamp(0.0, 1.0))
}

/// Standard crisp ease-out GPUI `Animation` for UI transitions. With
/// less motion asked for, the change is there at once.
pub fn ease_out_anim(ms: u64) -> Animation {
    let ms = if crate::platform::reduce_motion_enabled() {
        1
    } else {
        ms
    };
    Animation::new(Duration::from_millis(ms)).with_easing(ease_out_quint())
}

/// Zero-based index of a tab in the centered top toolbar capsule.
pub fn tab_index(tab: ActiveTab) -> usize {
    match tab {
        ActiveTab::Map => 0,
        ActiveTab::Story => 1,
        ActiveTab::Quiz => 2,
        ActiveTab::Changes => 3,
    }
}

/// Exact horizontal offset (in pixels from the capsule's inner left edge)
/// for the gliding active tab pill indicator.
pub fn tab_pill_left(tab: ActiveTab) -> f32 {
    let idx = tab_index(tab) as f32;
    TOOLBAR_CAPSULE_PAD_X + idx * (TOOLBAR_TAB_WIDTH + TOOLBAR_TAB_GAP)
}

/// Smooth frame-driven camera interpolation for zoom, Fit, and Story step jumps.
/// Manual drag panning bypasses this tween so dragging stays instant 1:1.
#[derive(Debug, Clone, Copy)]
pub struct CameraTween {
    pub from_zoom: f32,
    pub from_pan_x: f32,
    pub from_pan_y: f32,
    pub to_zoom: f32,
    pub to_pan_x: f32,
    pub to_pan_y: f32,
    pub started_at: Instant,
    pub duration: Duration,
}

impl CameraTween {
    pub fn start(
        from: (f32, f32, f32),
        to: (f32, f32, f32),
        duration_ms: u64,
        now: Instant,
    ) -> Self {
        Self {
            from_zoom: from.0,
            from_pan_x: from.1,
            from_pan_y: from.2,
            to_zoom: to.0,
            to_pan_x: to.1,
            to_pan_y: to.2,
            started_at: now,
            duration: Duration::from_millis(duration_ms.max(1)),
        }
    }

    /// Samples the interpolated `(zoom, pan_x, pan_y)` at `now`, returning
    /// `still_running = true` while more frames should be requested.
    pub fn sample(&self, now: Instant) -> ((f32, f32, f32), bool) {
        let elapsed = now.saturating_duration_since(self.started_at);
        let raw = elapsed.as_secs_f32() / self.duration.as_secs_f32();
        if raw >= 1.0 {
            return ((self.to_zoom, self.to_pan_x, self.to_pan_y), false);
        }
        let eased = ease_out_cubic(raw);
        (
            (
                lerp(self.from_zoom, self.to_zoom, eased),
                lerp(self.from_pan_x, self.to_pan_x, eased),
                lerp(self.from_pan_y, self.to_pan_y, eased),
            ),
            true,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn with_less_motion_a_change_is_there_at_once() {
        crate::platform::set_less_motion(true);
        assert!(crate::platform::reduce_motion_enabled());
        assert_eq!(ease_out_anim(380).duration, Duration::from_millis(1));
        crate::platform::set_less_motion(false);
        if !crate::platform::system_reduce_motion() {
            assert_eq!(ease_out_anim(380).duration, Duration::from_millis(380));
        }
    }

    #[test]
    fn tab_pill_positions_are_monotonic_and_evenly_spaced() {
        let positions: Vec<f32> = ActiveTab::ALL.into_iter().map(tab_pill_left).collect();
        assert_eq!(positions.len(), 4);
        let expected_step = TOOLBAR_TAB_WIDTH + TOOLBAR_TAB_GAP;
        for pair in positions.windows(2) {
            assert!((pair[1] - pair[0] - expected_step).abs() < 1e-4);
        }
    }

    #[test]
    fn camera_tween_eases_smoothly_and_finishes_on_target() {
        let t0 = Instant::now();
        let tween = CameraTween::start((1.0, 0.0, 0.0), (1.3, 120.0, -40.0), 200, t0);

        let ((z0, x0, y0), active0) = tween.sample(t0);
        assert!(active0);
        assert!((z0 - 1.0).abs() < 1e-4);
        assert!(x0.abs() < 1e-4 && y0.abs() < 1e-4);

        let ((zm, xm, ym), activem) = tween.sample(t0 + Duration::from_millis(100));
        assert!(activem);
        // Cubic ease-out at t=0.5 is 0.875 (fast start, smooth settle).
        assert!(zm > 1.2 && zm < 1.3);
        assert!(xm > 90.0 && xm < 120.0);
        assert!(ym < -30.0 && ym > -40.0);

        let ((z1, x1, y1), active1) = tween.sample(t0 + Duration::from_millis(250));
        assert!(!active1);
        assert!((z1 - 1.3).abs() < 1e-4);
        assert!((x1 - 120.0).abs() < 1e-4);
        assert!((y1 - (-40.0)).abs() < 1e-4);
    }

    #[test]
    fn unified_timings_and_curves_share_one_source_and_snap_under_less_motion() {
        // Button module re-exports the exact constants from `anim`.
        assert_eq!(button::POINT_IN_MS, POINT_IN_MS);
        assert_eq!(button::POINT_OUT_MS, POINT_OUT_MS);
        assert_eq!(button::SINK_IN_MS, SINK_IN_MS);
        assert_eq!(button::SINK_OUT_MS, SINK_OUT_MS);
        assert_eq!(button::CANNOT_MS, CANNOT_MS);
        assert_eq!(button::CANNOT_SHAKE_PX, CANNOT_SHAKE_PX);
        assert_eq!(PRESS_DOWN, Duration::from_millis(PRESS_DOWN_MS));
        assert!((CHOOSE_LEN - CHOOSE_TRANSITION_MS as f32 / 1000.0).abs() < 1e-6);
        assert!((VIEW_TRANSITION_SECS - VIEW_TRANSITION_MS as f32 / 1000.0).abs() < 1e-6);

        // Shared spring settle starts at 1, dips slightly below 0, and rests at 0.
        assert_eq!(spring_settle(0.0), 1.0);
        assert_eq!(spring_settle(1.0), 0.0);
        let min_val = (0..=40)
            .map(|i| spring_settle(i as f32 / 40.0))
            .fold(f32::MAX, f32::min);
        assert!(min_val < -0.03 && min_val > -0.2, "overshoot {min_val}");

        // Shared transition_share eases smoothly and snaps to 1.0 under Motion: Less.
        assert_eq!(transition_share(0.0, VIEW_TRANSITION_SECS, false), 0.0);
        let mid = transition_share(VIEW_TRANSITION_SECS * 0.5, VIEW_TRANSITION_SECS, false);
        assert!(mid > 0.7 && mid < 1.0, "cubic ease-out mid {mid}");
        assert_eq!(
            transition_share(VIEW_TRANSITION_SECS, VIEW_TRANSITION_SECS, false),
            1.0
        );
        assert_eq!(transition_share(0.0, VIEW_TRANSITION_SECS, true), 1.0);
    }
}
