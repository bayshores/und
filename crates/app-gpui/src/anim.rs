//! Shared timing constants, easing curves, and smooth camera interpolation
//! helpers for native 60/120fps GPUI transitions.

use std::time::{Duration, Instant};

use gpui::{ease_out_quint, Animation};

use crate::state::ActiveTab;

// The motion of the picture: springs, a timeline and presets, all as plain
// functions of time. Nothing calls them yet; the picture view of issue #172
// is their user, so dead code is allowed here until it lands.
#[allow(dead_code)]
pub mod motion;

// How a button feels: pointing, pressing, letting go, and its events.
// Only the tests and the clips use it until the buttons take it (#311).
#[allow(dead_code)]
pub mod button;

/// Fixed width of each tab button inside the centered toolbar capsule so
/// switching active tabs never shifts surrounding chrome by even 1 pixel.
pub const TOOLBAR_TAB_WIDTH: f32 = 76.0;
/// Horizontal gap between adjacent tab buttons inside the toolbar capsule.
pub const TOOLBAR_TAB_GAP: f32 = 2.0;
/// Inner horizontal padding inside the toolbar capsule before the first tab.
pub const TOOLBAR_CAPSULE_PAD_X: f32 = 4.0;

pub const TAB_PILL_MS: u64 = 210;
pub const PAGE_TRANSITION_MS: u64 = 180;
pub const SHEET_TRANSITION_MS: u64 = 180;
pub const POPOVER_TRANSITION_MS: u64 = 160;
pub const CAMERA_GLIDE_MS: u64 = 220;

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
        let _switch = crate::platform::motion_switch_lock();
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
}
