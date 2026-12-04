//! Headless QA & visual regression harness for `und-app-gpui`:
//!
//! - Layer 1 (`window_flows`, `#[cfg(test)]`): fast always-on CI user-flow,
//!   layout geometry, and 3D scene-mode checks using `TestAppContext`.
//! - Layer 2 (`capture`): opt-in offscreen full-window PNG capture with zero
//!   visible windows, zero Dock icon, and zero desktop input control.

pub mod capture;
#[cfg(test)]
mod window_flows;
