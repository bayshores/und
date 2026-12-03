//! Marks for the actions of the screen, drawn by und and not taken from an
//! icon set. Every mark is built from solid rectangles and straight slanted
//! edges (the slant of the picture's blocks) on one 8 by 8 grid. No thin
//! strokes, no round caps. At the label's size one unit is 2 px, so a mark
//! is 16 by 16 px.
//!
//! The ideas come from und's own world: the cursor block of the logo, and
//! the blocks of the map.
//!
//! `UND_PARTS_OUT=<folder> cargo test -p und-app-gpui
//! parts_svg_writes_the_round5_marks -- --ignored` writes the specimen sheet
//! as `marks.svg`.

use std::fmt::Write as _;
use std::path::PathBuf;

use gpui::Hsla;

use super::round3::rgba;
use super::{fonts_folder, to_svg};
use crate::canvas::parts_frame::{mix, PartsColors};
use crate::theme::ThemeTokens;

/// One solid piece of a mark, in grid units.
#[derive(Debug)]
pub(super) enum Shape {
    Rect(i32, i32, i32, i32),
    Poly(&'static [(i32, i32)]),
}

#[derive(Debug)]
pub(super) struct Mark {
    pub(super) id: &'static str,
    pub(super) action: &'static str,
    pub(super) idea: &'static str,
    /// Would a new person get it without the word? An honest read.
    pub(super) read: &'static str,
    pub(super) shapes: &'static [Shape],
}

use Shape::{Poly, Rect};

/// The ones I pick, one for each action whose mark reads at once. Walk it
/// and follow have none that does, so they stay words.
pub(super) const PICKED: [&str; 6] = ["R2", "H3", "N1", "B1", "C2", "P1"];

pub(super) const MARKS: [Mark; 24] = [
    Mark {
        id: "W1",
        action: "walk it",
        idea: "the cursor block standing over a row of three stones",
        read: "no: at 1x it reads as an exclamation mark",
        shapes: &[
            Rect(0, 6, 2, 2),
            Rect(3, 6, 2, 2),
            Rect(6, 6, 2, 2),
            Rect(3, 0, 2, 5),
        ],
    },
    Mark {
        id: "W2",
        action: "walk it",
        idea: "a slanted route that ends in the cursor block",
        read: "no: reads as a stair or a step up",
        shapes: &[Poly(&[(0, 8), (0, 6), (4, 4), (4, 6)]), Rect(5, 1, 2, 5)],
    },
    Mark {
        id: "W3",
        action: "walk it",
        idea: "a forward chevron cut from two slanted blocks",
        read: "partly: reads as next or go on, not as walk through it",
        shapes: &[
            Poly(&[(1, 0), (3, 0), (7, 4), (5, 4)]),
            Poly(&[(5, 4), (7, 4), (3, 8), (1, 8)]),
        ],
    },
    Mark {
        id: "R1",
        action: "rename",
        idea: "two bars of text and the cursor block after them, as in the logo",
        read: "partly: text edit for some, a sidebar layout for others",
        shapes: &[Rect(0, 1, 4, 2), Rect(0, 5, 4, 2), Rect(5, 0, 2, 8)],
    },
    Mark {
        id: "R2",
        action: "rename",
        idea: "a chunky pencil cut from one slanted block and a point",
        read: "yes: a pencil, read at once (a familiar idea in solid blocks)",
        shapes: &[
            Poly(&[(2, 6), (6, 2), (8, 4), (4, 8)]),
            Poly(&[(2, 6), (4, 8), (0, 8)]),
        ],
    },
    Mark {
        id: "R3",
        action: "rename",
        idea: "the cursor block inside a hollow block",
        read: "no: reads as an input box or a stop sign",
        shapes: &[
            Rect(0, 0, 8, 1),
            Rect(0, 7, 8, 1),
            Rect(0, 1, 1, 6),
            Rect(7, 1, 1, 6),
            Rect(3, 2, 2, 4),
        ],
    },
    Mark {
        id: "H1",
        action: "hide",
        idea: "a block reduced to its four bare corners",
        read: "no: reads as fullscreen, the opposite",
        shapes: &[
            Rect(0, 0, 3, 1),
            Rect(0, 1, 1, 2),
            Rect(5, 0, 3, 1),
            Rect(7, 1, 1, 2),
            Rect(0, 7, 3, 1),
            Rect(0, 5, 1, 2),
            Rect(5, 7, 3, 1),
            Rect(7, 5, 1, 2),
        ],
    },
    Mark {
        id: "H2",
        action: "hide",
        idea: "a solid block beside a hollow one",
        read: "no: reads as a panel layout",
        shapes: &[
            Rect(0, 1, 3, 6),
            Rect(4, 1, 4, 1),
            Rect(4, 6, 4, 1),
            Rect(4, 2, 1, 4),
            Rect(7, 2, 1, 4),
        ],
    },
    Mark {
        id: "H3",
        action: "hide",
        idea: "an eye cut from slanted blocks, with a slash through it",
        read: "yes: eye with a slash, read at once (the nearest to a stock eye-off)",
        shapes: &[
            Poly(&[
                (0, 4),
                (3, 1),
                (5, 1),
                (8, 4),
                (7, 4),
                (5, 2),
                (3, 2),
                (1, 4),
            ]),
            Poly(&[
                (0, 4),
                (1, 4),
                (3, 6),
                (5, 6),
                (7, 4),
                (8, 4),
                (5, 7),
                (3, 7),
            ]),
            Rect(3, 3, 2, 2),
            Poly(&[(0, 1), (1, 0), (8, 7), (7, 8)]),
        ],
    },
    Mark {
        id: "N1",
        action: "next",
        idea: "a chevron cut from two slanted blocks, pointing right",
        read: "yes: next, forward (a plain chevron, close to a stock one)",
        shapes: &[
            Poly(&[(1, 0), (3, 0), (7, 4), (5, 4)]),
            Poly(&[(5, 4), (7, 4), (3, 8), (1, 8)]),
        ],
    },
    Mark {
        id: "N2",
        action: "next",
        idea: "a smaller chevron and a bar after it: on to the next one",
        read: "yes: skip to next, but a media-player look",
        shapes: &[
            Poly(&[(0, 1), (2, 1), (5, 4), (3, 4)]),
            Poly(&[(3, 4), (5, 4), (2, 7), (0, 7)]),
            Rect(6, 1, 2, 6),
        ],
    },
    Mark {
        id: "N3",
        action: "next",
        idea: "a solid block, then a hollow one: this stop done, the next to come",
        read: "no: reads as two boxes, no direction",
        shapes: &[
            Rect(0, 2, 3, 4),
            Rect(5, 2, 3, 1),
            Rect(5, 5, 3, 1),
            Rect(5, 3, 1, 2),
            Rect(7, 3, 1, 2),
        ],
    },
    Mark {
        id: "B1",
        action: "back",
        idea: "a chevron cut from two slanted blocks, pointing left",
        read: "yes: back (a plain chevron, close to a stock one)",
        shapes: &[
            Poly(&[(7, 0), (5, 0), (1, 4), (3, 4)]),
            Poly(&[(3, 4), (1, 4), (5, 8), (7, 8)]),
        ],
    },
    Mark {
        id: "B2",
        action: "back",
        idea: "a bar and a smaller chevron pointing left",
        read: "yes: back to the start, but a media-player look",
        shapes: &[
            Poly(&[(8, 1), (6, 1), (3, 4), (5, 4)]),
            Poly(&[(5, 4), (3, 4), (6, 7), (8, 7)]),
            Rect(0, 1, 2, 6),
        ],
    },
    Mark {
        id: "B3",
        action: "back",
        idea: "a hollow block, then a solid one: the stop before",
        read: "no: reads as two boxes, no direction",
        shapes: &[
            Rect(0, 2, 3, 1),
            Rect(0, 5, 3, 1),
            Rect(0, 3, 1, 2),
            Rect(2, 3, 1, 2),
            Rect(5, 2, 3, 4),
        ],
    },
    Mark {
        id: "F1",
        action: "follow",
        idea: "a slanted route that ends in the cursor block",
        read: "partly: a route or a stair, not an action",
        shapes: &[Poly(&[(0, 8), (0, 6), (4, 4), (4, 6)]), Rect(5, 1, 2, 5)],
    },
    Mark {
        id: "F2",
        action: "follow",
        idea: "a route that turns a corner and ends in the cursor block",
        read: "no: reads as a corner or a bracket",
        shapes: &[Rect(0, 0, 2, 6), Rect(0, 4, 6, 2), Rect(6, 2, 2, 6)],
    },
    Mark {
        id: "F3",
        action: "follow",
        idea: "a long slanted route with a block ahead of it",
        read: "no: reads as a slash or a ramp",
        shapes: &[Poly(&[(0, 8), (0, 6), (8, 2), (8, 4)]), Rect(6, 0, 2, 2)],
    },
    Mark {
        id: "C1",
        action: "carry",
        idea: "a block carrying a smaller block",
        read: "no: reads as a layout or a stack",
        shapes: &[Rect(0, 3, 8, 5), Rect(2, 0, 4, 2)],
    },
    Mark {
        id: "C2",
        action: "carry",
        idea: "a push pin cut from three solid pieces",
        read: "yes: a pin, pinned to the agent (a familiar idea in solid blocks)",
        shapes: &[
            Rect(1, 0, 6, 2),
            Rect(2, 2, 4, 3),
            Poly(&[(3, 5), (5, 5), (4, 8)]),
        ],
    },
    Mark {
        id: "C3",
        action: "carry",
        idea: "a block dropping into an open box",
        read: "partly: put into a tray or an inbox, not clearly pin",
        shapes: &[
            Rect(0, 4, 1, 4),
            Rect(7, 4, 1, 4),
            Rect(0, 7, 8, 1),
            Rect(2, 1, 4, 4),
        ],
    },
    Mark {
        id: "P1",
        action: "put back",
        idea: "the eye, without the slash",
        read: "yes: show it again, if hide is the slashed eye (the two go as a pair)",
        shapes: &[
            Poly(&[
                (0, 4),
                (3, 1),
                (5, 1),
                (8, 4),
                (7, 4),
                (5, 2),
                (3, 2),
                (1, 4),
            ]),
            Poly(&[
                (0, 4),
                (1, 4),
                (3, 6),
                (5, 6),
                (7, 4),
                (8, 4),
                (5, 7),
                (3, 7),
            ]),
            Rect(3, 3, 2, 2),
        ],
    },
    Mark {
        id: "P2",
        action: "put back",
        idea: "the four bare corners with the block filled in again",
        read: "no: reads as select or focus",
        shapes: &[
            Rect(0, 0, 3, 1),
            Rect(0, 1, 1, 2),
            Rect(5, 0, 3, 1),
            Rect(7, 1, 1, 2),
            Rect(0, 7, 3, 1),
            Rect(0, 5, 1, 2),
            Rect(5, 7, 3, 1),
            Rect(7, 5, 1, 2),
            Rect(2, 2, 4, 4),
        ],
    },
    Mark {
        id: "P3",
        action: "put back",
        idea: "a bar that turns and comes back, with a head",
        read: "partly: undo or turn around, a stock idea",
        shapes: &[
            Rect(0, 1, 6, 2),
            Rect(6, 1, 2, 4),
            Poly(&[(4, 4), (8, 4), (6, 7)]),
        ],
    },
];

/// The mark drawn at `(x, y)` with `unit` pixels to a grid unit.
pub(super) fn draw(mark: &Mark, x: f32, y: f32, unit: f32, fill: Hsla) -> String {
    let color = rgba(fill, 1.0);
    let mut svg = String::new();
    for shape in mark.shapes {
        match shape {
            Rect(rx, ry, w, h) => {
                let _ = writeln!(
                    svg,
                    "<rect x=\"{:.2}\" y=\"{:.2}\" width=\"{:.2}\" height=\"{:.2}\" fill=\"{color}\"/>",
                    x + *rx as f32 * unit,
                    y + *ry as f32 * unit,
                    *w as f32 * unit,
                    *h as f32 * unit
                );
            }
            Poly(points) => {
                let list: Vec<String> = points
                    .iter()
                    .map(|(px, py)| {
                        format!("{:.2},{:.2}", x + *px as f32 * unit, y + *py as f32 * unit)
                    })
                    .collect();
                let _ = writeln!(
                    svg,
                    "<polygon points=\"{}\" fill=\"{color}\"/>",
                    list.join(" ")
                );
            }
        }
    }
    svg
}

pub(super) fn by_id(id: &str) -> &'static Mark {
    MARKS.iter().find(|m| m.id == id).expect("a known mark")
}

/// A picked mark at rest, pointed at and pressed: no box, only the mark.
/// Rest is quiet, pointed is brighter, pressed is white, 6 percent smaller
/// and a pixel down.
fn states(svg: &mut String, mark: &Mark, x: f32, y: f32, scale: f32, colors: &PartsColors) {
    let unit = 2.0 * scale;
    let step = 36.0 * scale;
    for (n, (ink, shrink, down)) in [
        (mix(colors.text, colors.canvas, 0.45), 1.0_f32, 0.0_f32),
        (colors.white, 1.0, 0.0),
        (colors.white, 0.94, scale),
    ]
    .iter()
    .enumerate()
    {
        let size = 16.0 * scale * shrink;
        let at = x + n as f32 * step + (16.0 * scale - size) / 2.0;
        let top = y + (16.0 * scale - size) / 2.0 + down;
        svg.push_str(&draw(mark, at, top, unit * shrink, *ink));
    }
}

/// The specimen sheet: the picked marks in three states, then every
/// candidate beside its word at 1x and at 2x, with the read on each.
#[test]
#[ignore]
fn parts_svg_writes_the_round5_marks() {
    let Ok(out) = std::env::var("UND_PARTS_OUT") else {
        eprintln!("UND_PARTS_OUT is not set: nothing to write");
        return;
    };
    let out = PathBuf::from(out).join("round5");
    std::fs::create_dir_all(&out).unwrap();
    let theme = ThemeTokens::static_noir();
    let colors = PartsColors::of(&theme);
    let (width, row) = (1900.0_f32, 64.0_f32);
    let top = 300.0;
    let height = top + 40.0 + row * MARKS.len() as f32;
    let mut body = String::new();
    let text = |svg: &mut String, x: f32, y: f32, size: f32, mono: bool, fill: Hsla, s: &str| {
        let _ = writeln!(
            svg,
            "<text x=\"{x}\" y=\"{y}\" font-family=\"{}\" font-size=\"{size}\" fill=\"{}\" xml:space=\"preserve\">{}</text>",
            if mono { "'JetBrains Mono'" } else { "B612" },
            rgba(fill, 1.0),
            super::escape(s)
        );
    };
    text(
        &mut body,
        20.0,
        28.0,
        13.0,
        true,
        colors.text_quiet,
        "the picked marks: at rest, pointed at, pressed. 1x screen (top), 2x scale (below). no box.",
    );
    for (n, id) in PICKED.iter().enumerate() {
        let mark = by_id(id);
        let x = 20.0 + n as f32 * 300.0;
        states(&mut body, mark, x, 60.0, 1.0, &colors);
        states(&mut body, mark, x, 110.0, 2.0, &colors);
        text(
            &mut body,
            x,
            205.0,
            12.0,
            true,
            colors.text,
            &format!("{}  {}", mark.id, mark.action),
        );
    }
    text(
        &mut body,
        20.0,
        260.0,
        13.0,
        true,
        colors.text_quiet,
        "every candidate beside its word (never both in the app): 1x screen, 2x scale, what it is, and would a new person get it without the word",
    );
    for (n, mark) in MARKS.iter().enumerate() {
        let y = top + 30.0 + n as f32 * row;
        let picked = PICKED.contains(&mark.id);
        text(
            &mut body,
            20.0,
            y + 22.0,
            12.0,
            true,
            if picked { colors.white } else { colors.text },
            &format!(
                "{}{}  {}",
                mark.id,
                if picked { " *" } else { "" },
                mark.action
            ),
        );
        for (scale, x0) in [(1.0_f32, 230.0_f32), (2.0, 420.0)] {
            let at = y + if scale > 1.0 { 0.0 } else { 8.0 };
            body.push_str(&draw(mark, x0, at, 2.0 * scale, colors.text));
            text(
                &mut body,
                x0 + 16.0 * scale + 8.0 * scale,
                at + 12.5 * scale,
                18.0 * scale,
                false,
                colors.text,
                mark.action,
            );
        }
        text(
            &mut body,
            800.0,
            y + 14.0,
            11.0,
            true,
            colors.text_quiet,
            mark.idea,
        );
        text(
            &mut body,
            800.0,
            y + 32.0,
            11.0,
            true,
            colors.text,
            mark.read,
        );
    }
    let svg = to_svg(&[], width, height, colors.canvas, &fonts_folder());
    let end = svg.rfind("</svg>").unwrap();
    let mut svg = svg;
    svg.insert_str(end, &body);
    std::fs::write(out.join("marks.svg"), svg).unwrap();
}
