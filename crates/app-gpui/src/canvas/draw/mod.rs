//! Drawing parts for the new picture of a project: filled shapes of any
//! form, sentences in mixed colors and fonts, round and capsule buttons
//! and notes.
//!
//! Every function takes its colors, fonts and progress values as
//! arguments and keeps no state. The geometry is worked out in plain
//! functions that need no window, so the tests below each part check it;
//! the painting functions only hand the result to GPUI.

// Some parts here have no user yet, or only the tests and the SVG check.
#![allow(dead_code)]

use gpui::Hsla;

pub mod button;
pub mod lens;
pub mod marks;
pub mod note;
pub mod shape;
pub mod text;

/// The colors of a box's three visible faces and of its edge lines.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Faces {
    pub top: Hsla,
    /// The side across the second ground axis (y = depth): on the left at
    /// the reference angle.
    pub left: Hsla,
    /// The end across the first ground axis (x = width): on the right at
    /// the reference angle.
    pub right: Hsla,
    pub edge: Hsla,
}
