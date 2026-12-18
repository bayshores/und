//! Layer 1: Always-on fast CI headless user-flow, layout geometry, and 3D
//! scene-mode regression tests.
//!
//! Runs 100% in memory via GPUI's `TestAppContext` / `VisualTestContext` with
//! zero visible windows, zero Dock icon, and zero desktop input control.

mod archetype_matrix;
mod contracts;
mod geometry;
mod journey;
mod story_and_ask;
mod toolbar_and_motion;
