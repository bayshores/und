//! Screenshots, notebook plots, and native DataFrame tables standing framed on
//! thin posts in the 3D picture (board B7 & multi-mode visual anchors).
//!
//! Each visual (`und_core::screens::Screen`) points at one node on the map.
//! Like `parts_frame.rs`, everything here is computed without a window as pure
//! drawing commands. Images are decoded once into a cached BGRA
//! `gpui::RenderImage` alongside their clean PNG bytes for SVG embedding.

mod layout;
mod model;
mod obstacles;
mod picker;
mod render;
mod table_card;
#[cfg(test)]
mod tests;

use gpui::{point, size, Bounds};
use und_core::screens::Shelf;

pub use model::{active_screens, is_numeric_cell, load_screens, LoadedScreen, ScreenImage};
pub(crate) use picker::{
    candidate_picture_shift, emit_candidate_picker, emit_pending_screen, CandidatePickerEmit,
    PendingEmit,
};
pub use picker::{
    pending_candidates, CandidatePicker, CandidatePickerView, PendingScreen, PendingScreenView,
    PendingSource,
};
pub(crate) use render::{emit_screens, ScreenEmit};

/// Board B7 headline when screenshots stand in the picture.
pub const HEADLINE: &str = "this is what you see in the app, and the code behind each screen";
/// Board B7 headline while pointing at the code behind a new screenshot (#285).
pub const PENDING_HEADLINE: &str = "point at the code behind this screen";
/// Board B7 headline when offering images already in the project (#286).
pub const CANDIDATES_HEADLINE: &str = "found in your project";
/// Plain lowercase helper line beside the suggested block while adding a screenshot.
pub const PENDING_HINT: &str = "pick another block if it comes from somewhere else";
/// Gold note on an out-of-date screenshot (code changed after it was added).
pub const OUT_OF_DATE_NOTE: &str = "this screenshot is older than the code, it may be out of date";
/// Local-only privacy line at the bottom right of the picture.
pub const LOCAL_NOTE: &str = "screenshots stay on your computer";
pub const VISUALS_LOCAL_NOTE: &str = "visuals stay on your computer";

/// When screenshots begin rising onto their posts, in seconds.
pub const SCREEN_RISE_START: f32 = 1.6;
/// Delay between consecutive screenshots rising, in seconds.
pub const SCREEN_RISE_STEP: f32 = 0.22;
/// How long one screenshot takes to rise onto its post, in seconds.
pub const SCREEN_RISE_LEN: f32 = 0.45;
/// How many pixels a screenshot rises during its arrival animation.
pub const SCREEN_RISE_PX: f32 = 36.0;

/// Extra sky headroom reserved above the 3D scene when visuals stand in the
/// picture, so even the highest block has clean air above it below the headline.
pub const SKY_HEADROOM: f32 = 138.0;

/// Maximum number of full expanded 3D preview cards shown simultaneously when
/// a project has more than 2 visual stacks. All remaining stacks render as
/// compact 3D visual pins above their blocks and expand smoothly on hover.
pub const MAX_EXPANDED_CARDS: usize = 2;

/// Centered bottom exclusion zone reserved for the floating Story bar when
/// `TabFocus::Story` is active so no 3D visual card or pin ever draws behind
/// or on top of it.
pub const STORY_EXCLUSION_W: f32 = 780.0;
pub const STORY_EXCLUSION_H: f32 = 230.0;

/// Maximum inner image size inside a 3D visual card (`154 x 99` inside a
/// `160 x 105` frame with a `3 px` bezel) so website screenshots, notebook
/// plots, and native DataFrame tables stay crisp and readable right in 3D.
pub(super) const MAX_IMAGE_W: f32 = 154.0;
pub(super) const MAX_IMAGE_H: f32 = 99.0;
pub(super) const MIN_IMAGE_W: f32 = 44.0;
pub(super) const MIN_IMAGE_H: f32 = 30.0;
/// Outer dimensions for native DataFrame table cards standing in 3D.
pub(super) const TABLE_CARD_W: f32 = 160.0;
pub(super) const TABLE_CARD_H: f32 = 105.0;
pub(super) const FRAME_BEZEL: f32 = 3.0;
pub(super) const FRAME_RADIUS: f32 = 6.0;
pub(super) const IMAGE_RADIUS: f32 = 3.5;
/// Height of the thin vertical post below the frame.
pub(super) const POST_HEIGHT: f32 = 16.0;
pub(super) const POST_WIDTH: f32 = 2.0;
/// Half-width, half-depth and thickness of the tiny isometric foot.
pub(super) const FOOT_RX: f32 = 11.0;
pub(super) const FOOT_RY: f32 = 5.5;
pub(super) const FOOT_H: f32 = 3.5;

/// Screen-edge margin and clearances kept during placement.
pub(super) const SCREEN_EDGE: f32 = 16.0;
pub(super) const BLOCK_PAD: f32 = 6.0;
pub(super) const NAME_PAD: f32 = 6.0;
pub(super) const SCREEN_GAP: f32 = 14.0;
pub(super) const CALLOUT_MAX_W: f32 = 300.0;
pub(super) const NOTE_SIZE: f32 = 16.0;
pub(super) const NOTE_HEIGHT: f32 = 22.4;
pub(super) const PLACE_SIZE: f32 = 15.0;
pub(super) const LOCAL_MARGIN: f32 = 36.0;

/// Compact 3D visual pin dimensions (perched directly above each non-expanded
/// visual block in dense multi-visual scenes).
pub(super) const PIN_HEIGHT: f32 = 22.0;
pub(super) const PIN_MIN_W: f32 = 54.0;
pub(super) const PIN_MAX_W: f32 = 98.0;
pub(super) const PIN_POST_H: f32 = 12.0;
pub(super) const PIN_RADIUS: f32 = 7.0;
pub(super) const PIN_GAP: f32 = 6.0;
pub(super) const PIN_FONT_SIZE: f32 = 9.5;
pub(super) const PIN_LINE_HEIGHT: f32 = 13.0;

/// The screenshot shelf for the running app.
///
/// In tests this always resolves to the per-thread `TestConfigFolder` (never
/// the real computer's settings folder). In the app it uses `Shelf::person()`,
/// falling back to `config::folder()`.
pub fn app_shelf() -> Option<Shelf> {
    #[cfg(test)]
    {
        crate::config::folder().map(|dir| Shelf::at(&dir))
    }
    #[cfg(not(test))]
    {
        if std::env::var_os("UND_SETTINGS_DIR").is_some() {
            if let Some(dir) = crate::config::folder() {
                return Some(Shelf::at(&dir));
            }
        }
        Shelf::person()
            .ok()
            .or_else(|| crate::config::folder().map(|dir| Shelf::at(&dir)))
    }
}

/// Returns the hard bottom-centered Story bar exclusion rectangle for `room`.
pub fn story_exclusion_bounds(room: (f32, f32)) -> Bounds<f32> {
    let w = STORY_EXCLUSION_W.min(room.0);
    let h = STORY_EXCLUSION_H.min(room.1);
    Bounds {
        origin: point(((room.0 - w) * 0.5).max(0.0), (room.1 - h).max(0.0)),
        size: size(w, h),
    }
}
