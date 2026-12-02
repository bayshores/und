//! One sentence made of runs with their own color, weight and font,
//! wrapped at a width, with the place of every run known for hit tests.
//!
//! The layout works in three steps. Each word is measured with the text
//! system. `wrap_words` then decides the rows from those widths alone (a
//! pure function, tested below). Last, each row is shaped as one line
//! with one text run per word and space, so all fonts on a row share one
//! baseline, and the run boxes are read back from that shaped line.

use gpui::{
    font, point, px, size, App, Bounds, Font, FontWeight, Hsla, ShapedLine, SharedString, Size,
    TextRun, Window,
};

use super::shape::Pt;

/// A piece of the sentence with one look.
#[derive(Clone, Debug, PartialEq)]
pub struct Run {
    pub text: SharedString,
    pub color: Hsla,
    pub weight: FontWeight,
    /// Set in the code font instead of the text font.
    pub mono: bool,
}

/// The fonts and sizes a sentence is set in.
#[derive(Clone, Debug, PartialEq)]
pub struct TextStyle {
    pub text_family: SharedString,
    pub code_family: SharedString,
    pub size: f32,
    pub line_height: f32,
}

/// Characters that stick to the word before them, with no space.
const NO_SPACE_BEFORE: &[char] = &[',', '.', ';', ':', '!', '?', ')'];

/// One word to place: its width, and whether a space goes before it when
/// it does not start a row. A word with no space before it sticks to the
/// word before and moves to a new row with it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Word {
    pub width: f32,
    pub space_before: bool,
}

/// Where a word landed: its row, and its left edge in that row.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placed {
    pub row: usize,
    pub x: f32,
}

/// Places words in rows no wider than `max_width`, breaking only at
/// spaces. A word (with what sticks to it) wider than a whole row gets a
/// row of its own and sticks out.
pub fn wrap_words(words: &[Word], space: f32, max_width: f32) -> Vec<Placed> {
    let mut placed = Vec::with_capacity(words.len());
    let mut row = 0;
    let mut x = 0.0;
    let mut start = 0;
    while start < words.len() {
        // A group: this word and the ones that stick to it.
        let mut end = start + 1;
        while end < words.len() && !words[end].space_before {
            end += 1;
        }
        let group: f32 = words[start..end].iter().map(|w| w.width).sum();
        let row_has_words = placed.last().is_some_and(|p: &Placed| p.row == row);
        let mut left = if row_has_words { x + space } else { 0.0 };
        if row_has_words && left + group > max_width + 0.5 {
            row += 1;
            left = 0.0;
        }
        x = left;
        for word in &words[start..end] {
            placed.push(Placed { row, x });
            x += word.width;
        }
        start = end;
    }
    placed
}

/// The words of a sentence: (run index, word text, space before).
fn split_words(runs: &[Run]) -> Vec<(usize, &str, bool)> {
    let mut words = Vec::new();
    for (index, run) in runs.iter().enumerate() {
        for (number, word) in run.text.split_whitespace().enumerate() {
            let space_before = if number > 0 {
                true
            } else {
                !words.is_empty() && !word.starts_with(NO_SPACE_BEFORE)
            };
            words.push((index, word, space_before));
        }
    }
    words
}

/// A run's place on one row, relative to the sentence's top left corner.
/// A run that wraps has one box per row.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RunBox {
    pub run: usize,
    pub bounds: Bounds<f32>,
}

/// The run whose box holds `at`, both relative to the same corner.
pub fn run_at_in(boxes: &[RunBox], at: Pt) -> Option<usize> {
    boxes
        .iter()
        .find(|b| {
            at.x >= b.bounds.origin.x
                && at.x < b.bounds.origin.x + b.bounds.size.width
                && at.y >= b.bounds.origin.y
                && at.y < b.bounds.origin.y + b.bounds.size.height
        })
        .map(|b| b.run)
}

/// A sentence shaped and wrapped, ready to paint and to hit-test.
pub struct SentenceLayout {
    rows: Vec<ShapedLine>,
    pub boxes: Vec<RunBox>,
    pub line_height: f32,
    /// The width of the widest row and the height of all rows.
    pub size: Size<f32>,
}

impl SentenceLayout {
    /// The index of the run under `at`, with the sentence's top left at
    /// `origin`.
    pub fn run_at(&self, origin: Pt, at: Pt) -> Option<usize> {
        run_at_in(&self.boxes, point(at.x - origin.x, at.y - origin.y))
    }

    /// The rectangle the sentence covers, with its top left at `origin`.
    pub fn bounds(&self, origin: Pt) -> Bounds<f32> {
        Bounds {
            origin,
            size: self.size,
        }
    }
}

fn text_run(len: usize, run: &Run, style: &TextStyle) -> TextRun {
    let family = if run.mono {
        style.code_family.clone()
    } else {
        style.text_family.clone()
    };
    TextRun {
        len,
        font: Font {
            weight: run.weight,
            ..font(family)
        },
        color: run.color,
        background_color: None,
        underline: None,
        strikethrough: None,
    }
}

/// Shapes and wraps a sentence at `max_width` pixels.
pub fn layout_sentence(
    runs: &[Run],
    style: &TextStyle,
    max_width: f32,
    window: &Window,
) -> SentenceLayout {
    let text_system = window.text_system();
    let font_size = px(style.size);
    let words = split_words(runs);
    let measure = |text: &str, run: &Run| -> f32 {
        let text: SharedString = text.to_string().into();
        let len = text.len();
        f32::from(
            text_system
                .shape_line(text, font_size, &[text_run(len, run, style)], None)
                .width,
        )
    };
    // A space is always the text font's normal space, also next to code.
    let space_run = Run {
        text: " ".into(),
        color: runs.first().map_or(Hsla::default(), |run| run.color),
        weight: FontWeight::NORMAL,
        mono: false,
    };
    let space = measure(" ", &space_run);
    let measured: Vec<Word> = words
        .iter()
        .map(|&(run, text, space_before)| Word {
            width: measure(text, &runs[run]),
            space_before,
        })
        .collect();
    let placed = wrap_words(&measured, space, max_width);

    let row_count = placed.last().map_or(0, |p| p.row + 1);
    let mut rows = Vec::with_capacity(row_count);
    let mut boxes: Vec<RunBox> = Vec::new();
    let mut width: f32 = 0.0;
    let mut index = 0;
    for row in 0..row_count {
        let mut text = String::new();
        let mut text_runs: Vec<TextRun> = Vec::new();
        // (run, first byte, end byte) of each word on this row.
        let mut spans: Vec<(usize, usize, usize)> = Vec::new();
        while index < words.len() && placed[index].row == row {
            let (run, word, space_before) = words[index];
            if space_before && !spans.is_empty() {
                text.push(' ');
                text_runs.push(text_run(1, &space_run, style));
            }
            let start = text.len();
            text.push_str(word);
            text_runs.push(text_run(word.len(), &runs[run], style));
            spans.push((run, start, text.len()));
            index += 1;
        }
        let line = text_system.shape_line(text.into(), font_size, &text_runs, None);
        let top = row as f32 * style.line_height;
        for (run, start, end) in spans {
            let left = f32::from(line.x_for_index(start));
            let right = f32::from(line.x_for_index(end));
            // Words of one run next to each other on a row make one box.
            match boxes.last_mut() {
                Some(last) if last.run == run && last.bounds.origin.y == top => {
                    last.bounds.size.width = right - last.bounds.origin.x;
                }
                _ => boxes.push(RunBox {
                    run,
                    bounds: Bounds {
                        origin: point(left, top),
                        size: size(right - left, style.line_height),
                    },
                }),
            }
        }
        width = width.max(f32::from(line.width));
        rows.push(line);
    }
    SentenceLayout {
        rows,
        boxes,
        line_height: style.line_height,
        size: size(width, row_count as f32 * style.line_height),
    }
}

/// Paints a laid out sentence with its top left at `origin`.
pub fn paint_sentence(layout: &SentenceLayout, origin: Pt, window: &mut Window, cx: &mut App) {
    for (row, line) in layout.rows.iter().enumerate() {
        let top = origin.y + row as f32 * layout.line_height;
        let _ = line.paint(
            point(px(origin.x), px(top)),
            px(layout.line_height),
            window,
            cx,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::hsla;

    fn words(widths: &[f32]) -> Vec<Word> {
        widths
            .iter()
            .map(|&width| Word {
                width,
                space_before: true,
            })
            .collect()
    }

    #[test]
    fn wrapping_breaks_at_the_given_width() {
        let placed = wrap_words(&words(&[30.0, 40.0, 50.0, 10.0]), 5.0, 80.0);
        assert_eq!(
            placed,
            vec![
                Placed { row: 0, x: 0.0 },
                Placed { row: 0, x: 35.0 },
                Placed { row: 1, x: 0.0 },
                Placed { row: 1, x: 55.0 },
            ]
        );
    }

    #[test]
    fn no_row_is_wider_than_the_width() {
        let widths = [12.0, 33.0, 8.0, 41.0, 27.0, 19.0, 36.0, 5.0, 22.0];
        for max_width in [40.0, 60.0, 90.0, 200.0] {
            let all = words(&widths);
            let placed = wrap_words(&all, 4.0, max_width);
            // Only a word wider than a whole row may stick out.
            for (word, place) in all
                .iter()
                .zip(&placed)
                .filter(|(w, _)| w.width <= max_width)
            {
                assert!(
                    place.x + word.width <= max_width + 0.5,
                    "{place:?} at {max_width}"
                );
            }
        }
    }

    #[test]
    fn a_too_long_word_gets_its_own_row() {
        let placed = wrap_words(&words(&[10.0, 100.0, 10.0]), 5.0, 50.0);
        assert_eq!(
            placed.iter().map(|p| p.row).collect::<Vec<_>>(),
            vec![0, 1, 2]
        );
        assert_eq!(placed[1].x, 0.0);
    }

    #[test]
    fn a_comma_moves_with_its_word() {
        let mut all = words(&[30.0, 40.0, 6.0]);
        all[2].space_before = false;
        let placed = wrap_words(&all, 5.0, 76.0);
        // 30 + 5 + 40 fits, but not with the comma, so both move down.
        assert_eq!(placed[1], Placed { row: 1, x: 0.0 });
        assert_eq!(placed[2], Placed { row: 1, x: 40.0 });
    }

    #[test]
    fn spaces_go_between_runs_but_not_before_punctuation() {
        let run = |text: &'static str| Run {
            text: text.into(),
            color: hsla(0.0, 0.0, 1.0, 1.0),
            weight: FontWeight::NORMAL,
            mono: false,
        };
        let runs = [run("each"), run("web app"), run(", there"), run("4")];
        let words = split_words(&runs);
        assert_eq!(
            words,
            vec![
                (0, "each", false),
                (1, "web", true),
                (1, "app", true),
                (2, ",", false),
                (2, "there", true),
                (3, "4", true),
            ]
        );
    }

    #[test]
    fn a_point_finds_the_run_under_it() {
        let boxes = [
            RunBox {
                run: 0,
                bounds: Bounds {
                    origin: point(0.0, 0.0),
                    size: size(40.0, 20.0),
                },
            },
            RunBox {
                run: 2,
                bounds: Bounds {
                    origin: point(45.0, 0.0),
                    size: size(30.0, 20.0),
                },
            },
            RunBox {
                run: 2,
                bounds: Bounds {
                    origin: point(0.0, 20.0),
                    size: size(25.0, 20.0),
                },
            },
        ];
        assert_eq!(run_at_in(&boxes, point(10.0, 10.0)), Some(0));
        assert_eq!(run_at_in(&boxes, point(60.0, 19.0)), Some(2));
        assert_eq!(run_at_in(&boxes, point(5.0, 30.0)), Some(2));
        // The gap between two words and the space after a row hold no run.
        assert_eq!(run_at_in(&boxes, point(42.0, 10.0)), None);
        assert_eq!(run_at_in(&boxes, point(60.0, 30.0)), None);
    }
}
