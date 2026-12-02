//! Writes a frame of the new picture into an SVG file, for tests: the
//! same drawing commands the painter hands to GPUI, so the picture can be
//! looked at without a window.
//!
//! `UND_PARTS_PROJECT=<project folder> UND_PARTS_OUT=<folder> cargo test
//! -p und-app-gpui parts_svg -- --ignored` scans the project and writes
//! one SVG for each moment of the test below. Without `UND_PARTS_PROJECT`
//! it writes the small sample of the tests. The SVG names the app's own
//! font files, so a browser shows the letters the app shows.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use gpui::{FontWeight, Hsla, Rgba};

use crate::canvas::draw::key::key_drawing;
use crate::canvas::draw::shape::Pt;
use crate::canvas::parts_frame::{DrawOp, Measure};
use crate::canvas::parts_paint::ellipse_points;

fn css(color: Hsla) -> String {
    let c = Rgba::from(color);
    let byte = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    format!(
        "rgba({},{},{},{:.3})",
        byte(c.r),
        byte(c.g),
        byte(c.b),
        c.a.clamp(0.0, 1.0)
    )
}

fn points(list: &[Pt]) -> String {
    list.iter()
        .map(|p| format!("{:.2},{:.2}", p.x, p.y))
        .collect::<Vec<_>>()
        .join(" ")
}

fn path_of(rings: &[&[Pt]]) -> String {
    let mut d = String::new();
    for ring in rings {
        for (index, p) in ring.iter().enumerate() {
            let _ = write!(
                d,
                "{}{:.2},{:.2} ",
                if index == 0 { "M" } else { "L" },
                p.x,
                p.y
            );
        }
        d.push_str("Z ");
    }
    d
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

/// The frame as an SVG document of `width` by `height` on `background`.
/// `fonts` is the folder of the app's font files.
pub fn to_svg(ops: &[DrawOp], width: f32, height: f32, background: Hsla, fonts: &Path) -> String {
    let mut svg = String::new();
    let font = |file: &str| format!("file://{}", fonts.join(file).display());
    let _ = writeln!(
        svg,
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{width}\" height=\"{height}\" viewBox=\"0 0 {width} {height}\">\n<style>\n\
         @font-face {{ font-family: B612; font-weight: 400; src: url(\"{}\"); }}\n\
         @font-face {{ font-family: B612; font-weight: 700; src: url(\"{}\"); }}\n\
         @font-face {{ font-family: 'JetBrains Mono'; font-weight: 400; src: url(\"{}\"); }}\n\
         @font-face {{ font-family: 'JetBrains Mono'; font-weight: 700; src: url(\"{}\"); }}\n\
         </style>\n<rect width=\"100%\" height=\"100%\" fill=\"{}\"/>",
        font("B612-Regular.ttf"),
        font("B612-Bold.ttf"),
        font("JetBrainsMono-Regular.ttf"),
        font("JetBrainsMono-Bold.ttf"),
        css(background),
    );
    for op in ops {
        write_op(&mut svg, op);
    }
    svg.push_str("</svg>\n");
    svg
}

fn write_op(svg: &mut String, op: &DrawOp) {
    match op {
        DrawOp::Polygon {
            points: list,
            fill,
            edge,
            ..
        } => {
            let stroke = edge.map_or(String::new(), |edge| {
                format!(
                    " stroke=\"{}\" stroke-width=\"1\" stroke-linejoin=\"round\"",
                    css(edge)
                )
            });
            let _ = writeln!(
                svg,
                "<polygon points=\"{}\" fill=\"{}\"{stroke}/>",
                points(list),
                css(*fill)
            );
        }
        DrawOp::Line {
            from,
            to,
            width,
            color,
            ..
        } => {
            let _ = writeln!(
                svg,
                "<line x1=\"{:.2}\" y1=\"{:.2}\" x2=\"{:.2}\" y2=\"{:.2}\" stroke=\"{}\" stroke-width=\"{width}\"/>",
                from.x,
                from.y,
                to.x,
                to.y,
                css(*color)
            );
        }
        DrawOp::Ring {
            points: list,
            width,
            color,
            ..
        } => {
            let _ = writeln!(
                svg,
                "<polygon points=\"{}\" fill=\"none\" stroke=\"{}\" stroke-width=\"{width}\" stroke-linejoin=\"round\"/>",
                points(list),
                css(*color)
            );
        }
        DrawOp::Ellipse {
            center,
            rx,
            ry,
            color,
            ..
        } => {
            let _ = writeln!(
                svg,
                "<polygon points=\"{}\" fill=\"{}\"/>",
                points(&ellipse_points(*center, *rx, *ry)),
                css(*color)
            );
        }
        DrawOp::Rect {
            bounds,
            radius,
            fill,
            border,
            ..
        } => {
            let stroke = border.map_or(String::new(), |border| {
                format!(" stroke=\"{}\" stroke-width=\"1\"", css(border))
            });
            let _ = writeln!(
                svg,
                "<rect x=\"{:.2}\" y=\"{:.2}\" width=\"{:.2}\" height=\"{:.2}\" rx=\"{radius}\" fill=\"{}\"{stroke}/>",
                bounds.origin.x,
                bounds.origin.y,
                bounds.size.width,
                bounds.size.height,
                css(*fill)
            );
        }
        DrawOp::Text {
            text,
            at,
            size,
            line_height,
            color,
            weight,
            mono,
            halo,
            ..
        } => {
            let family = if *mono { "'JetBrains Mono'" } else { "B612" };
            let bold = if *weight == FontWeight::BOLD {
                700
            } else {
                400
            };
            let rim = halo.map_or(String::new(), |halo| {
                format!(
                    " stroke=\"{}\" stroke-width=\"3.5\" stroke-linejoin=\"round\" paint-order=\"stroke\"",
                    css(halo)
                )
            });
            let _ = writeln!(
                svg,
                "<text x=\"{:.2}\" y=\"{:.2}\" font-family=\"{family}\" font-size=\"{size}\" font-weight=\"{bold}\" fill=\"{}\" dominant-baseline=\"central\" xml:space=\"preserve\"{rim}>{}</text>",
                at.x,
                at.y + line_height / 2.0,
                css(*color),
                escape(text)
            );
        }
        DrawOp::Key {
            axes,
            origin,
            label,
            state,
            palette,
            ..
        } => {
            let drawing = key_drawing(axes, *origin, label, *state, palette.as_ref());
            for ((quad, color), (_, edge)) in drawing.faces.iter().zip(&drawing.edges) {
                let _ = writeln!(
                    svg,
                    "<polygon points=\"{}\" fill=\"{}\" stroke=\"{}\" stroke-width=\"1\"/>",
                    points(quad),
                    css(*color),
                    css(*edge)
                );
            }
            for shape in &drawing.label {
                let mut rings: Vec<&[Pt]> = vec![shape.outer.as_slice()];
                rings.extend(shape.holes.iter().map(Vec::as_slice));
                let _ = writeln!(
                    svg,
                    "<path d=\"{}\" fill=\"{}\" fill-rule=\"evenodd\"/>",
                    path_of(&rings),
                    css(drawing.label_color)
                );
            }
        }
    }
}

/// Measures text from the advance widths in the app's font files, as
/// the text system does, without kerning.
pub struct FontMeasure {
    fonts: HashMap<(bool, bool), Advances>,
}

struct Advances {
    units_per_em: f32,
    widths: HashMap<char, f32>,
    fallback: f32,
}

fn be16(data: &[u8], at: usize) -> u16 {
    u16::from_be_bytes([data[at], data[at + 1]])
}

fn be32(data: &[u8], at: usize) -> u32 {
    u32::from_be_bytes([data[at], data[at + 1], data[at + 2], data[at + 3]])
}

impl Advances {
    /// Reads `head`, `hhea`, `hmtx` and the format 4 `cmap` of a TrueType
    /// file: enough to know how wide each character is.
    fn read(data: &[u8]) -> Self {
        let tables = be16(data, 4) as usize;
        let mut find = HashMap::new();
        for k in 0..tables {
            let at = 12 + 16 * k;
            let tag = String::from_utf8_lossy(&data[at..at + 4]).to_string();
            find.insert(tag, be32(data, at + 8) as usize);
        }
        let head = find["head"];
        let units_per_em = f32::from(be16(data, head + 18));
        let hhea = find["hhea"];
        let metrics = be16(data, hhea + 34) as usize;
        let hmtx = find["hmtx"];
        let advance = |glyph: usize| f32::from(be16(data, hmtx + 4 * glyph.min(metrics - 1)));
        let cmap = find["cmap"];
        let subtables = be16(data, cmap + 2) as usize;
        let mut widths = HashMap::new();
        for k in 0..subtables {
            let at = cmap + 4 + 8 * k;
            let (platform, encoding) = (be16(data, at), be16(data, at + 2));
            let table = cmap + be32(data, at + 4) as usize;
            let unicode = platform == 0 || platform == 3 && encoding == 1;
            if be16(data, table) != 4 || !unicode {
                continue;
            }
            let segments = be16(data, table + 6) as usize / 2;
            let ends = table + 14;
            let starts = ends + 2 * segments + 2;
            let deltas = starts + 2 * segments;
            let offsets = deltas + 2 * segments;
            for s in 0..segments {
                let (start, end) = (be16(data, starts + 2 * s), be16(data, ends + 2 * s));
                let delta = be16(data, deltas + 2 * s);
                let offset = be16(data, offsets + 2 * s) as usize;
                for code in start..=end.min(0x2FFF) {
                    let glyph = if offset == 0 {
                        code.wrapping_add(delta) as usize
                    } else {
                        let at = offsets + 2 * s + offset + 2 * (code - start) as usize;
                        match be16(data, at) {
                            0 => 0,
                            raw => raw.wrapping_add(delta) as usize,
                        }
                    };
                    if let Some(ch) = char::from_u32(u32::from(code)) {
                        widths.insert(ch, advance(glyph));
                    }
                }
            }
            break;
        }
        Self {
            units_per_em,
            fallback: advance(0),
            widths,
        }
    }
}

impl FontMeasure {
    pub fn new(fonts: &Path) -> Self {
        let mut map = HashMap::new();
        for (mono, bold, file) in [
            (false, false, "B612-Regular.ttf"),
            (false, true, "B612-Bold.ttf"),
            (true, false, "JetBrainsMono-Regular.ttf"),
            (true, true, "JetBrainsMono-Bold.ttf"),
        ] {
            let data = std::fs::read(fonts.join(file)).expect("the app's fonts are there");
            map.insert((mono, bold), Advances::read(&data));
        }
        Self { fonts: map }
    }
}

impl Measure for FontMeasure {
    fn width(&self, text: &str, size: f32, weight: FontWeight, mono: bool) -> f32 {
        let font = &self.fonts[&(mono, weight == FontWeight::BOLD)];
        let units: f32 = text
            .chars()
            .map(|ch| font.widths.get(&ch).copied().unwrap_or(font.fallback))
            .sum();
        units / font.units_per_em * size
    }
}

/// The folder of the app's font files.
pub fn fonts_folder() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/fonts")
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use und_core::store::Store;
    use und_core::view::GraphIndex;
    use und_core::{scan, ScanOptions};

    use super::*;
    use crate::canvas::parts::PartsPicture;
    use crate::canvas::parts_follow::{build_panel, Following, PanelInput};
    use crate::canvas::parts_frame::{
        build_frame, ActionKey, FrameInput, Names, PartsColors, PartsMode, Target, FIRST_CAMERA,
    };
    use crate::canvas::stack::StackCamera;
    use crate::theme::ThemeTokens;

    #[test]
    fn the_font_files_give_the_widths_of_their_letters() {
        let measure = FontMeasure::new(&fonts_folder());
        // JetBrains Mono: every letter is 600 units of 1000 wide.
        let mono = measure.width("deleteScan", 10.0, FontWeight::NORMAL, true);
        assert!((mono - 60.0).abs() < 0.5, "{mono}");
        let wide = measure.width("web app", 16.0, FontWeight::BOLD, false);
        assert!(wide > 50.0 && wide < 90.0, "{wide}");
    }

    /// One moment of the check pictures.
    struct Moment {
        name: &'static str,
        t: f32,
        turn: f32,
        pointer: Option<Pt>,
        press: Option<(ActionKey, f32)>,
        /// Following the first request: the stop, the stop before and
        /// seconds since the step.
        follow: Option<(usize, Option<usize>, f32)>,
    }

    /// The width of the picture beside the reading panel, and where the
    /// panel starts (`views::frame`: the panel is 440 wide, 6 from the
    /// picture).
    const PANEL_WIDTH: f32 = 440.0;
    const PANEL_GAP: f32 = 6.0;

    /// `svg` with the reading panel's commands drawn on its panel at `x`.
    fn with_panel(svg: String, ops: &[DrawOp], x: f32, height: f32, background: Hsla) -> String {
        let mut group = String::new();
        let _ = writeln!(
            group,
            "<rect x=\"{x}\" y=\"0\" width=\"{PANEL_WIDTH}\" height=\"{height}\" rx=\"12\" fill=\"{}\"/>\n<g transform=\"translate({x} 0)\">",
            css(background)
        );
        for op in ops {
            write_op(&mut group, op);
        }
        group.push_str("</g>\n");
        svg.replace("</svg>\n", &format!("{group}</svg>\n"))
    }

    /// Writes the check pictures. Run with `--ignored` and the two
    /// environment variables of the module's comment.
    #[test]
    #[ignore]
    fn parts_svg_writes_the_check_pictures() {
        let Ok(out) = std::env::var("UND_PARTS_OUT") else {
            eprintln!("UND_PARTS_OUT is not set: nothing to write");
            return;
        };
        let out = PathBuf::from(out);
        std::fs::create_dir_all(&out).unwrap();
        // Without a project: the sample of the tests, with its warning.
        let root = match std::env::var("UND_PARTS_PROJECT") {
            Ok(project) => PathBuf::from(project),
            Err(_) => {
                let root = out.join("sample");
                crate::canvas::parts::sample::write(&root);
                root
            }
        };
        let report = scan(&ScanOptions {
            root: root.clone(),
            db_path: Some(out.join("graph.db")),
            force: true,
        })
        .expect("the project scans");
        let store = Store::open(&report.db_path).unwrap();
        let index = GraphIndex::new(store.load_graph().unwrap());
        let name = std::env::var("UND_PARTS_NAME").unwrap_or_else(|_| {
            root.file_name().map_or("project".to_string(), |name| {
                name.to_string_lossy().to_string()
            })
        });
        let picture =
            PartsPicture::from_store(&index, &store, &name, &root).expect("the project fits");
        let bridge = picture.first_way().expect("a request can be followed");
        let way = picture.ways[bridge].as_ref().unwrap();
        let sends = way
            .stops
            .iter()
            .position(|stop| stop.leads == und_core::request_chain::Leads::Sends)
            .unwrap();
        let last = way.stops.len() - 1;
        let theme = ThemeTokens::static_noir();
        let colors = PartsColors::of(&theme);
        let fonts = fonts_folder();
        let measure = FontMeasure::new(&fonts);
        let window = (1424.0, 838.0);
        let following = |moment: &Moment| {
            moment.follow.map(|(stop, came_from, since)| Following {
                way,
                stop,
                since,
                came_from,
            })
        };
        let room_of = |moment: &Moment| match moment.follow {
            Some(_) => (window.0 - PANEL_WIDTH - PANEL_GAP, window.1),
            None => window,
        };
        let input = |moment: &Moment| FrameInput {
            scene: &picture.scene,
            words: &picture.words,
            camera: StackCamera {
                turn: moment.turn,
                ..FIRST_CAMERA
            },
            colors: &colors,
            size: room_of(moment),
            t: moment.t,
            reduce_motion: false,
            pointer: moment.pointer,
            press: moment.press,
            follow: [None; 3],
            mode: PartsMode {
                can_follow: true,
                selected: None,
                following: following(moment),
                fit_width: None,
            },
        };
        let at_rest = |name, t| Moment {
            name,
            t,
            turn: FIRST_CAMERA.turn,
            pointer: None,
            press: None,
            follow: None,
        };
        let idle = build_frame(&input(&at_rest("idle", 5.0)), &measure);
        let word = idle
            .hits
            .iter()
            .find(|hit| hit.target == Target::Word(Names::Ground(0)))
            .map(|hit| {
                gpui::point(
                    hit.area.origin.x + hit.area.size.width / 2.0,
                    hit.area.origin.y + hit.area.size.height / 2.0,
                )
            });
        let moments = [
            at_rest("building", 1.0),
            at_rest("notes-arrive", 3.2),
            at_rest("idle", 5.0),
            Moment {
                turn: FIRST_CAMERA.turn - 10.0,
                ..at_rest("turned", 7.0)
            },
            Moment {
                pointer: word,
                ..at_rest("word-pointed", 9.8)
            },
            Moment {
                press: Some((ActionKey::Main, 0.09)),
                ..at_rest("key-pressed", 10.87)
            },
            Moment {
                follow: Some((0, None, 5.0)),
                ..at_rest("follow-first", 30.0)
            },
            Moment {
                follow: Some((sends, Some(sends - 1), 5.0)),
                ..at_rest("follow-sends", 30.0)
            },
            Moment {
                follow: Some((last, Some(sends), 0.6)),
                ..at_rest("follow-last", 30.0)
            },
        ];
        for moment in &moments {
            let started = Instant::now();
            let frame = build_frame(&input(moment), &measure);
            eprintln!(
                "{}: {} drawing commands in {:.2} ms",
                moment.name,
                frame.ops.len(),
                started.elapsed().as_secs_f64() * 1000.0
            );
            let room = room_of(moment);
            let mut svg = to_svg(&frame.ops, window.0, window.1, colors.canvas, &fonts);
            if let Some(following) = following(moment) {
                let (panel, _) = build_panel(
                    &PanelInput {
                        following,
                        colors: &colors,
                        size: (PANEL_WIDTH, window.1),
                        reduce_motion: false,
                    },
                    &measure,
                );
                svg = with_panel(
                    svg,
                    &panel,
                    room.0 + PANEL_GAP,
                    window.1,
                    crate::canvas::parts_frame::color(theme.surface_sheet),
                );
            }
            std::fs::write(out.join(format!("{}.svg", moment.name)), svg).unwrap();
        }
    }
}
