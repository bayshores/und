//! Drawing parts for the new picture of a project: filled shapes of any
//! form, sentences in mixed colors and fonts, angled keycaps and notes.
//!
//! Every function takes its colors, fonts and progress values as
//! arguments and keeps no state. The geometry is worked out in plain
//! functions that need no window, so the tests below each part check it;
//! the painting functions only hand the result to GPUI.

// Nothing calls these parts yet: the new picture (issue #172) will.
#![allow(dead_code)]

pub mod key;
mod key_glyphs;
pub mod note;
pub mod shape;
pub mod text;

/// The outline of one character for key labels, in font units, y up.
pub struct Glyph {
    pub ch: char,
    /// How far the pen moves after this character.
    pub advance: f32,
    pub shapes: &'static [GlyphShape],
}

/// One filled piece of a character: an outer ring and its holes.
pub struct GlyphShape {
    pub outer: &'static [[i16; 2]],
    pub holes: &'static [&'static [[i16; 2]]],
}
