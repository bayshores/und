//! Test-only thread-local performance counters compiled completely out of
//! release builds (`#[cfg(test)]`).
//!
//! Headless GPUI budget tests (Gate 3) reset these counters after entrance
//! animations settle and assert exact upper bounds on frame requests, root
//! window renders, vector draw calls, text shaping, list rows, and layout
//! rebuilds.

#![allow(dead_code)]

use std::cell::Cell;

/// Snapshot of every performance counter on the current test thread.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct PerfSnapshot {
    pub next_frame_requests: usize,
    pub root_renders: usize,
    pub quads: usize,
    pub paths: usize,
    pub shape_lines: usize,
    pub list_rows_built: usize,
    pub build_territory_calls: usize,
    pub build_frame_calls: usize,
    pub quiz_proof_builds: usize,
}

thread_local! {
    static NEXT_FRAME_REQUESTS: Cell<usize> = const { Cell::new(0) };
    static ROOT_RENDERS: Cell<usize> = const { Cell::new(0) };
    static QUADS: Cell<usize> = const { Cell::new(0) };
    static PATHS: Cell<usize> = const { Cell::new(0) };
    static SHAPE_LINES: Cell<usize> = const { Cell::new(0) };
    static LIST_ROWS_BUILT: Cell<usize> = const { Cell::new(0) };
    static BUILD_TERRITORY_CALLS: Cell<usize> = const { Cell::new(0) };
    static BUILD_FRAME_CALLS: Cell<usize> = const { Cell::new(0) };
    static QUIZ_PROOF_BUILDS: Cell<usize> = const { Cell::new(0) };
}

/// Resets all counters on the current thread to zero.
pub fn reset() {
    NEXT_FRAME_REQUESTS.set(0);
    ROOT_RENDERS.set(0);
    QUADS.set(0);
    PATHS.set(0);
    SHAPE_LINES.set(0);
    LIST_ROWS_BUILT.set(0);
    BUILD_TERRITORY_CALLS.set(0);
    BUILD_FRAME_CALLS.set(0);
    QUIZ_PROOF_BUILDS.set(0);
}

/// Reads a snapshot of all counters on the current thread.
pub fn snapshot() -> PerfSnapshot {
    PerfSnapshot {
        next_frame_requests: NEXT_FRAME_REQUESTS.get(),
        root_renders: ROOT_RENDERS.get(),
        quads: QUADS.get(),
        paths: PATHS.get(),
        shape_lines: SHAPE_LINES.get(),
        list_rows_built: LIST_ROWS_BUILT.get(),
        build_territory_calls: BUILD_TERRITORY_CALLS.get(),
        build_frame_calls: BUILD_FRAME_CALLS.get(),
        quiz_proof_builds: QUIZ_PROOF_BUILDS.get(),
    }
}

#[inline]
pub fn record_next_frame() {
    NEXT_FRAME_REQUESTS.set(NEXT_FRAME_REQUESTS.get() + 1);
}

#[inline]
pub fn record_root_render() {
    ROOT_RENDERS.set(ROOT_RENDERS.get() + 1);
}

#[inline]
pub fn record_quad() {
    record_quads(1);
}

#[inline]
pub fn record_quads(count: usize) {
    QUADS.set(QUADS.get() + count);
}

#[inline]
pub fn record_path() {
    record_paths(1);
}

#[inline]
pub fn record_paths(count: usize) {
    PATHS.set(PATHS.get() + count);
}

#[inline]
pub fn record_shape_line() {
    SHAPE_LINES.set(SHAPE_LINES.get() + 1);
}

#[inline]
pub fn record_list_row() {
    record_list_rows(1);
}

#[inline]
pub fn record_list_rows(count: usize) {
    LIST_ROWS_BUILT.set(LIST_ROWS_BUILT.get() + count);
}

#[inline]
pub fn record_build_territory() {
    BUILD_TERRITORY_CALLS.set(BUILD_TERRITORY_CALLS.get() + 1);
}

#[inline]
pub fn record_build_frame() {
    BUILD_FRAME_CALLS.set(BUILD_FRAME_CALLS.get() + 1);
}

#[inline]
pub fn record_quiz_proof_build() {
    QUIZ_PROOF_BUILDS.set(QUIZ_PROOF_BUILDS.get() + 1);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counters_record_reset_and_stay_thread_local() {
        reset();
        assert_eq!(snapshot(), PerfSnapshot::default());

        record_next_frame();
        record_root_render();
        record_quads(5);
        record_paths(3);
        record_shape_line();
        record_list_rows(12);
        record_build_territory();
        record_build_frame();
        record_quiz_proof_build();

        assert_eq!(
            snapshot(),
            PerfSnapshot {
                next_frame_requests: 1,
                root_renders: 1,
                quads: 5,
                paths: 3,
                shape_lines: 1,
                list_rows_built: 12,
                build_territory_calls: 1,
                build_frame_calls: 1,
                quiz_proof_builds: 1,
            }
        );

        let other = std::thread::spawn(snapshot).join().unwrap();
        assert_eq!(other, PerfSnapshot::default());

        reset();
        assert_eq!(snapshot(), PerfSnapshot::default());
    }
}
