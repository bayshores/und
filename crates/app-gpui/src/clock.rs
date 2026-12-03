//! The clock the picture's motion is timed by: glides, the tray, buttons,
//! lights and the building. In the app it is the real clock. In tests it
//! is the real clock plus a time that the test itself moves forward
//! (`advance`), kept per test thread, so a window test lets an animation
//! end at once instead of waiting for it.
//!
//! Timings of real work (how long a paint or a layout took) and the sound
//! player keep reading `Instant::now()`.

use std::time::{Duration, Instant};

/// Now, on the clock of the picture's motion.
pub fn now() -> Instant {
    #[cfg(test)]
    {
        Instant::now() + AHEAD.get()
    }
    #[cfg(not(test))]
    {
        Instant::now()
    }
}

/// The time from `at` until now, on the same clock; zero for a time that
/// has not come yet.
pub fn since(at: Instant) -> Duration {
    now().saturating_duration_since(at)
}

#[cfg(test)]
thread_local! {
    /// How far a test moved its clock ahead of the real one.
    static AHEAD: std::cell::Cell<Duration> = const { std::cell::Cell::new(Duration::ZERO) };
}

/// Moves this test thread's clock forward by `by`.
#[cfg(test)]
pub fn advance(by: Duration) {
    AHEAD.set(AHEAD.get() + by);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_moved_clock_is_ahead_on_its_own_thread_only() {
        let at = now();
        advance(Duration::from_secs(5));
        assert!(since(at) >= Duration::from_secs(5));
        let other = std::thread::spawn(move || since(at)).join().unwrap();
        assert!(other < Duration::from_secs(5));
    }

    #[test]
    fn a_time_still_to_come_is_zero_away() {
        assert_eq!(since(now() + Duration::from_secs(60)), Duration::ZERO);
    }
}

#[cfg(test)]
mod no_real_clock {
    /// The picture's motion reads `crate::clock` only. An `Instant` made by
    /// one clock and read by the other never ends in a test (or ends at
    /// once), so a window test would wait forever. A line that must time
    /// real work says so with `// real clock:`.
    #[test]
    fn the_picture_reads_only_its_own_clock() {
        let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        for file in [
            "canvas/parts.rs",
            "canvas/stack.rs",
            "views/welcome.rs",
            "views/welcome/agent_view.rs",
            "views/welcome/parts_view.rs",
            "views/welcome/ways_view.rs",
        ] {
            let text = std::fs::read_to_string(src.join(file)).unwrap();
            // Only the app's code: the tests at the end may use either.
            let code = text.split("\n#[cfg(test)]").next().unwrap();
            for (n, line) in code.lines().enumerate() {
                let reads = line.contains("Instant::now()") || line.contains(".elapsed()");
                assert!(
                    !reads || line.contains("// real clock:"),
                    "{file}:{}: use crate::clock::now() or crate::clock::since()",
                    n + 1
                );
            }
        }
    }
}
