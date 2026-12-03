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
    pub(super) shapes: &'static [Shape],
}

use Shape::{Poly, Rect};

pub(super) const MARKS: [Mark; 9] = [
    Mark {
        id: "W1",
        action: "walk it",
        idea: "the cursor block standing over a row of three stones",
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
        shapes: &[Poly(&[(0, 8), (0, 6), (4, 4), (4, 6)]), Rect(5, 1, 2, 5)],
    },
    Mark {
        id: "W3",
        action: "walk it",
        idea: "a forward chevron cut from two slanted blocks",
        shapes: &[
            Poly(&[(1, 0), (3, 0), (7, 4), (5, 4)]),
            Poly(&[(5, 4), (7, 4), (3, 8), (1, 8)]),
        ],
    },
    Mark {
        id: "R1",
        action: "rename",
        idea: "two bars of text and the cursor block after them, as in the logo",
        shapes: &[Rect(0, 1, 4, 2), Rect(0, 5, 4, 2), Rect(5, 0, 2, 8)],
    },
    Mark {
        id: "R2",
        action: "rename",
        idea: "a chunky pencil cut from one slanted block and a point",
        shapes: &[
            Poly(&[(2, 6), (6, 2), (8, 4), (4, 8)]),
            Poly(&[(2, 6), (4, 8), (0, 8)]),
        ],
    },
    Mark {
        id: "R3",
        action: "rename",
        idea: "the cursor block inside a hollow block",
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

/// A solid block as the buttons draw it: 28 high with a 2 px darker lower
/// edge, drawn `scale` times as large.
fn block(svg: &mut String, x: f32, y: f32, w: f32, scale: f32, fill: Hsla, edge: Hsla) {
    let _ = writeln!(
        svg,
        "<rect x=\"{x:.2}\" y=\"{:.2}\" width=\"{w:.2}\" height=\"{:.2}\" rx=\"{:.2}\" fill=\"{}\"/>\n<rect x=\"{x:.2}\" y=\"{y:.2}\" width=\"{w:.2}\" height=\"{:.2}\" rx=\"{:.2}\" fill=\"{}\"/>",
        y + 2.0 * scale,
        28.0 * scale,
        3.0 * scale,
        rgba(edge, 1.0),
        28.0 * scale,
        3.0 * scale,
        rgba(fill, 1.0)
    );
}

/// The specimen sheet: every mark on a graphite and on a light block, and
/// beside its word, at 1x and at 2x.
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
    let graphite = mix(colors.canvas, colors.white, 0.16);
    let graphite_edge = mix(graphite, gpui::black(), 0.55);
    let light = mix(colors.accent, colors.white, 0.22);
    let light_edge = mix(light, gpui::black(), 0.5);
    let (width, row) = (1760.0_f32, 84.0_f32);
    let height = 60.0 + row * MARKS.len() as f32;
    let mut body = String::new();
    let text = |svg: &mut String, x: f32, y: f32, size: f32, mono: bool, fill: Hsla, s: &str| {
        let _ = writeln!(
            svg,
            "<text x=\"{x}\" y=\"{y}\" font-family=\"{}\" font-size=\"{size}\" fill=\"{}\" xml:space=\"preserve\">{s}</text>",
            if mono { "'JetBrains Mono'" } else { "B612" },
            rgba(fill, 1.0)
        );
    };
    text(
        &mut body,
        20.0,
        30.0,
        12.0,
        true,
        colors.text_quiet,
        "1x screen: real size",
    );
    text(
        &mut body,
        760.0,
        30.0,
        12.0,
        true,
        colors.text_quiet,
        "2x scale: everything doubled",
    );
    for (n, mark) in MARKS.iter().enumerate() {
        let y = 50.0 + n as f32 * row;
        text(
            &mut body,
            20.0,
            y + 20.0,
            12.0,
            true,
            colors.text,
            &format!("{}  {}", mark.id, mark.action),
        );
        text(
            &mut body,
            1160.0,
            y + 40.0,
            11.0,
            true,
            colors.text_quiet,
            mark.idea,
        );
        for (scale, x0) in [(1.0_f32, 250.0_f32), (2.0, 760.0)] {
            let top = y + if scale > 1.0 { 0.0 } else { 14.0 };
            let unit = 2.0 * scale;
            let mut at = x0;
            for (fill, edge, ink) in [
                (graphite, graphite_edge, colors.text),
                (light, light_edge, colors.canvas),
            ] {
                block(&mut body, at, top, 28.0 * scale, scale, fill, edge);
                body.push_str(&draw(mark, at + 6.0 * scale, top + 6.0 * scale, unit, ink));
                at += 28.0 * scale + 12.0 * scale;
            }
            // Beside its word, as a way to judge whether the mark says it.
            at += 10.0 * scale;
            body.push_str(&draw(mark, at, top + 6.0 * scale, unit, colors.text));
            text(
                &mut body,
                at + 16.0 * scale + 8.0 * scale,
                top + 6.0 * scale + 12.5 * scale,
                18.0 * scale,
                false,
                colors.text,
                mark.action,
            );
        }
    }
    let svg = to_svg(&[], width, height, colors.canvas, &fonts_folder());
    let end = svg.rfind("</svg>").unwrap();
    let mut svg = svg;
    svg.insert_str(end, &body);
    std::fs::write(out.join("marks.svg"), svg).unwrap();
}
