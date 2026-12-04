//! A note on the picture: a dot on a point of it, a thin line from the
//! dot, and a sentence at the line's end. When the point moves (the
//! picture turns, a block lifts), the caller passes the dot's new place
//! and the line follows it.

use gpui::{point, px, quad, size, transparent_black, App, BorderStyle, Bounds, Hsla, Window};

use super::shape::{stroke_line, Pt};
use super::text::{paint_sentence, SentenceLayout};

/// The dot's radius, in pixels.
pub const DOT_RADIUS: f32 = 4.0;
/// The width of the line from the dot.
const LINE_WIDTH: f32 = 1.0;
/// The gap between the line's end and the sentence.
pub const TEXT_GAP: f32 = 10.0;
/// Subtle padding and corner radius for a warning note's translucent backing.
pub const NOTE_BACKING_PAD_X: f32 = 10.0;
pub const NOTE_BACKING_PAD_Y: f32 = 6.0;
pub const NOTE_BACKING_RADIUS: f32 = 8.0;

/// Where a note sits and how far it has appeared.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Note {
    /// The point of the picture the note is about.
    pub anchor: Pt,
    /// Where the line ends; the sentence's first row starts just right of
    /// it, centered on it.
    pub text_at: Pt,
    /// How much of the line is drawn, from the dot: 0 none, 1 all of it.
    pub progress: f32,
}

#[derive(Clone, Copy, Debug)]
pub struct NoteColors {
    pub dot: Hsla,
    pub line: Hsla,
    /// Optional translucent rounded backing `(fill, border)` behind the text
    /// (crisp 1px border, no outer blur halo) so warning text stays legible
    /// over busy map geometry.
    pub backing: Option<(Hsla, Hsla)>,
}

/// The padded rounded backing rectangle around a note's laid-out text bounds.
pub fn note_backing_bounds(text_bounds: Bounds<f32>) -> Bounds<f32> {
    Bounds {
        origin: point(
            text_bounds.origin.x - NOTE_BACKING_PAD_X,
            text_bounds.origin.y - NOTE_BACKING_PAD_Y,
        ),
        size: size(
            text_bounds.size.width + 2.0 * NOTE_BACKING_PAD_X,
            text_bounds.size.height + 2.0 * NOTE_BACKING_PAD_Y,
        ),
    }
}

/// The top left corner of the sentence.
pub fn note_text_origin(note: &Note, line_height: f32) -> Pt {
    point(
        note.text_at.x + TEXT_GAP,
        note.text_at.y - line_height / 2.0,
    )
}

/// The rectangle the note's sentence covers, for hit tests.
pub fn note_text_bounds(note: &Note, text: &SentenceLayout) -> Bounds<f32> {
    text.bounds(note_text_origin(note, text.line_height))
}

/// Where the line stops at the note's progress.
pub fn line_end(note: &Note) -> Pt {
    let progress = note.progress.clamp(0.0, 1.0);
    point(
        note.anchor.x + (note.text_at.x - note.anchor.x) * progress,
        note.anchor.y + (note.text_at.y - note.anchor.y) * progress,
    )
}

/// Paints the line, the dot over its start, and the sentence.
pub fn paint_note(
    window: &mut Window,
    cx: &mut App,
    note: &Note,
    text: &SentenceLayout,
    colors: NoteColors,
) {
    stroke_line(window, note.anchor, line_end(note), LINE_WIDTH, colors.line);
    let corner = point(
        px(note.anchor.x - DOT_RADIUS),
        px(note.anchor.y - DOT_RADIUS),
    );
    window.paint_quad(quad(
        Bounds {
            origin: corner,
            size: size(px(2.0 * DOT_RADIUS), px(2.0 * DOT_RADIUS)),
        },
        px(DOT_RADIUS),
        colors.dot,
        px(0.0),
        transparent_black(),
        BorderStyle::default(),
    ));
    if let Some((fill, border)) = colors.backing {
        let backing = note_backing_bounds(note_text_bounds(note, text));
        window.paint_quad(quad(
            Bounds {
                origin: point(px(backing.origin.x), px(backing.origin.y)),
                size: size(px(backing.size.width), px(backing.size.height)),
            },
            px(NOTE_BACKING_RADIUS),
            fill,
            px(1.0),
            border,
            BorderStyle::default(),
        ));
    }
    paint_sentence(text, note_text_origin(note, text.line_height), window, cx);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn note(progress: f32) -> Note {
        Note {
            anchor: point(100.0, 200.0),
            text_at: point(300.0, 100.0),
            progress,
        }
    }

    #[test]
    fn the_line_grows_from_the_dot() {
        assert_eq!(line_end(&note(0.0)), point(100.0, 200.0));
        assert_eq!(line_end(&note(0.5)), point(200.0, 150.0));
        assert_eq!(line_end(&note(1.0)), point(300.0, 100.0));
        assert_eq!(line_end(&note(2.0)), point(300.0, 100.0));
    }

    #[test]
    fn the_line_follows_a_moved_dot() {
        let mut moved = note(1.0);
        moved.anchor = point(120.0, 180.0);
        assert_eq!(line_end(&moved), moved.text_at);
        moved.progress = 0.0;
        assert_eq!(line_end(&moved), point(120.0, 180.0));
    }

    #[test]
    fn the_sentence_starts_right_of_the_line_end() {
        let origin = note_text_origin(&note(1.0), 24.0);
        assert_eq!(origin, point(310.0, 88.0));
    }

    #[test]
    fn backing_pads_text_bounds_cleanly() {
        let text = Bounds {
            origin: point(100.0, 50.0),
            size: size(200.0, 40.0),
        };
        let backing = note_backing_bounds(text);
        assert_eq!(backing.origin, point(90.0, 44.0));
        assert_eq!(backing.size, size(220.0, 52.0));
    }
}
