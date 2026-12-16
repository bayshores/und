//! Tree-sitter syntax highlighting shared from `und-scene`, plus GPUI
//! `StyledText` conversion helpers.

use std::ops::Range;

use gpui::{rgb, HighlightStyle, StyledText};

use crate::theme::ThemeTokens;

pub use und_scene::syntax::{
    highlight_source, truncate_line_text, HighlightedDocument, HighlightedLine, SyntaxToken,
};

/// GPUI rendering helpers for `und_scene::syntax::HighlightedLine`.
pub trait HighlightedLineGpui {
    /// Builds a GPUI `StyledText` element colored strictly from `theme`.
    fn styled_text(&self, theme: &ThemeTokens) -> StyledText;

    /// Builds a GPUI `StyledText` element cleanly truncated at `max_chars` with
    /// an ASCII `...` ellipsis so monospaced lines never clip mid-glyph.
    fn styled_text_truncated(&self, max_chars: usize, theme: &ThemeTokens) -> StyledText;
}

impl HighlightedLineGpui for HighlightedLine {
    fn styled_text(&self, theme: &ThemeTokens) -> StyledText {
        self.styled_text_truncated(usize::MAX, theme)
    }

    fn styled_text_truncated(&self, max_chars: usize, theme: &ThemeTokens) -> StyledText {
        let (display_text, max_byte) = truncate_line_text(&self.text, max_chars);
        let highlights: Vec<(Range<usize>, HighlightStyle)> = self
            .spans
            .iter()
            .filter_map(|(range, token)| {
                if *token == SyntaxToken::Plain || range.start >= max_byte {
                    return None;
                }
                let end = range.end.min(max_byte);
                if range.start < end
                    && display_text.is_char_boundary(range.start)
                    && display_text.is_char_boundary(end)
                {
                    Some((
                        range.start..end,
                        HighlightStyle {
                            color: Some(rgb(token.color(theme)).into()),
                            ..HighlightStyle::default()
                        },
                    ))
                } else {
                    None
                }
            })
            .collect();
        StyledText::new(display_text).with_highlights(highlights)
    }
}

/// Convenience helper for highlighting a single snippet into `StyledText`.
#[allow(dead_code)]
pub fn highlight_line_styled(path: &str, line: &str, theme: &ThemeTokens) -> StyledText {
    let doc = highlight_source(path, line);
    match doc.lines.first() {
        Some(first) => first.styled_text(theme),
        None => StyledText::new(line.to_string()),
    }
}
