//! Static source-scan regression guards (`<50ms` in CI):
//!
//! - `scan`: shared `OnceLock`-cached file walker, UTF-8-safe string literal
//!   extractor, comment/delimiter sanitizers, and declarative `LineRule` engine.
//! - `perf`: Gate 1 UI-thread performance guards (single frame choke point,
//!   no infinite `.repeat()`, no sync I/O or parsing in render/paint, no
//!   `cx.notify()`/`window.refresh()` in paint, bounded `.overflow_y_scroll()`).
//! - `style`: Gate 3 & Gate 4 UI/copy guards (shared `animated_glass_switch`,
//!   American English spelling in `app-gpui`, sleek non-bold display headlines).

mod perf;
mod scan;
mod style;
