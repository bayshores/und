//! Headless QA & visual regression harness for `und-app-gpui`:
//!
//! - Layer 1 (`window_flows`, `#[cfg(test)]`): fast always-on CI user-flow,
//!   layout geometry, and 3D scene-mode checks using `TestAppContext`.
//! - Layer 2 (`capture`, `feature = "qa-capture"`): opt-in offscreen
//!   full-window PNG capture with zero visible windows, zero Dock icon, and
//!   zero desktop input control.
//! - Shared test foundations (`harness`, `perf_fixtures`, `#[cfg(test)]`):
//!   reusable RAII temp dirs, fixture builders, headless window helpers, and
//!   synthetic 3D scene/visual fixtures.

#[cfg(feature = "qa-capture")]
pub mod capture;
#[cfg(test)]
pub(crate) mod harness;
#[cfg(test)]
pub(crate) mod perf_fixtures;
#[cfg(test)]
mod window_flows;
