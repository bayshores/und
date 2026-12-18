//! Shared one-shot wake timer for discrete animations (blinking carets,
//! bridge-light quiet pauses) that sleep without polling 60fps frames.

use std::time::{Duration, Instant};

use gpui::{Context, Task};

/// Dedupe tolerance so repeated renders do not cancel and re-arm a timer
/// targeting essentially the same wakeup instant.
const WAKE_TOLERANCE: Duration = Duration::from_millis(20);

/// Holds at most one scheduled background wake `Task<()>` paired with its
/// target `Instant`. Dropping or clearing cancels the underlying GPUI task.
#[derive(Default)]
pub struct WakeTimer {
    pending: Option<(Instant, Task<()>)>,
}

impl WakeTimer {
    /// Creates an unarmed wake timer.
    pub fn new() -> Self {
        Self { pending: None }
    }

    /// Cancels any pending wake timer.
    pub fn clear(&mut self) {
        self.pending = None;
    }

    /// Returns `true` when a wake timer is already armed within 20 ms of `target`.
    pub fn has_near(&self, target: Instant) -> bool {
        self.pending.as_ref().is_some_and(|(at, _)| {
            let diff = if *at >= target {
                at.saturating_duration_since(target)
            } else {
                target.saturating_duration_since(*at)
            };
            diff < WAKE_TOLERANCE
        })
    }

    /// Stores a pre-spawned `(target, task)` pair (for callers that manage
    /// their own `cx.spawn` closure).
    #[allow(dead_code)]
    pub fn set(&mut self, target: Instant, task: Task<()>) {
        self.pending = Some((target, task));
    }

    /// Arms a one-shot wake timer for `delay` if none is already armed near
    /// `now + delay`, calling `clear_on_fire` and `cx.notify()` when it fires.
    pub fn arm_after<V: 'static>(
        &mut self,
        delay: Duration,
        cx: &mut Context<V>,
        clear_on_fire: impl FnOnce(&mut V) + 'static,
    ) {
        let target = crate::clock::now() + delay;
        if self.has_near(target) {
            return;
        }
        let handle = cx.entity().downgrade();
        let task = cx.spawn(async move |_, cx| {
            cx.background_executor().timer(delay).await;
            let _ = handle.update(cx, |this, cx| {
                clear_on_fire(this);
                cx.notify();
            });
        });
        self.pending = Some((target, task));
    }
}
