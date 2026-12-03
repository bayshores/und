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
mod round3;

#[cfg(test)]
mod round4;
#[cfg(test)]
mod round5;
#[cfg(test)]
mod round5_marks;
#[cfg(test)]
mod round6;
#[cfg(test)]
mod round7;
#[cfg(test)]
mod round8;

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

    /// The folder `UND_PARTS_OUT` names, and the picture of the project
    /// `UND_PARTS_PROJECT` names (else of the sample of the tests), with
    /// the project's folder. `None` when no folder is named.
    fn project_picture() -> Option<(PathBuf, PathBuf, PartsPicture)> {
        let Ok(out) = std::env::var("UND_PARTS_OUT") else {
            eprintln!("UND_PARTS_OUT is not set: nothing to write");
            return None;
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
        Some((out, root, picture))
    }

    /// Writes the check pictures. Run with `--ignored` and the two
    /// environment variables of the module's comment.
    #[test]
    #[ignore]
    fn parts_svg_writes_the_check_pictures() {
        let Some((out, _, picture)) = project_picture() else {
            return;
        };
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
                bare: false,
                next_request: false,
                found: None,
                explained: None,
                walk: None,
                exact_back: false,
                walk_view: None,
                edit: None,
                hiding: None,
                closing: None,
                held_fit: None,
                commands: None,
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

    /// Writes the pictures by feature of `fixtures/webapp` with the canned
    /// answer of the core tests into `UND_PARTS_OUT/features` (boards B3
    /// and B2): shown, with a warning, while the agent looks for the
    /// features, while it reads one with another done, and eight features.
    #[test]
    #[ignore]
    fn parts_svg_writes_the_feature_pictures() {
        use crate::canvas::parts_features::{sample, ExplainedMode, Progress};

        let Ok(out) = std::env::var("UND_PARTS_OUT") else {
            eprintln!("UND_PARTS_OUT is not set: nothing to write");
            return;
        };
        let out = PathBuf::from(out).join("features");
        std::fs::create_dir_all(&out).unwrap();
        let theme = ThemeTokens::static_noir();
        let colors = PartsColors::of(&theme);
        let fonts = fonts_folder();
        let measure = FontMeasure::new(&fonts);
        let window = (1424.0, 838.0);
        let plain = sample::webapp("svg-plain", false, &measure);
        let warned = sample::webapp("svg-warned", true, &measure);
        let eight = sample::many(8, &measure);
        let done = vec!["uploading-a-video".to_string()];
        let both = vec![
            "uploading-a-video".to_string(),
            "looking-at-past-scans".to_string(),
        ];
        let cases: Vec<(&str, &sample::FeaturePicture, bool, Progress, f32)> = vec![
            ("shown", &plain, false, Progress::Shown, 5.0),
            ("warning", &warned, false, Progress::Shown, 5.0),
            ("waiting", &plain, true, Progress::Waiting, 5.0),
            (
                "reading-exact",
                &plain,
                true,
                Progress::Reading {
                    key: "looking-at-past-scans",
                    done: &done,
                },
                5.0,
            ),
            (
                "reading",
                &plain,
                false,
                Progress::Reading {
                    key: "looking-at-past-scans",
                    done: &done,
                },
                5.0,
            ),
            ("done", &plain, false, Progress::Done(&both), 5.0),
            ("eight", &eight, false, Progress::Shown, 5.0),
            ("building", &warned, false, Progress::Shown, 1.0),
        ];
        for (name, picture, exact, progress, t) in cases {
            let (scene, words) = if exact {
                (&picture.exact, &picture.exact_words)
            } else {
                (&picture.scene, &picture.words)
            };
            let mode = ExplainedMode {
                agent: "Claude Code",
                words: match (exact, progress) {
                    (true, Progress::Waiting) => None,
                    (true, _) => Some(&picture.exact_said),
                    (false, _) => Some(&picture.said),
                },
                progress,
            };
            let frame = build_frame(
                &FrameInput {
                    scene,
                    words,
                    camera: FIRST_CAMERA,
                    colors: &colors,
                    size: window,
                    t,
                    reduce_motion: false,
                    pointer: None,
                    press: None,
                    follow: [None; 3],
                    mode: PartsMode {
                        explained: Some(mode),
                        ..PartsMode::default()
                    },
                },
                &measure,
            );
            let svg = to_svg(&frame.ops, window.0, window.1, colors.canvas, &fonts);
            std::fs::write(out.join(format!("{name}.svg")), svg).unwrap();
        }
    }

    /// Board B6 on `fixtures/webapp`, into `UND_PARTS_OUT/changed`: one
    /// changed file, two, three, a feature whose code is gone, a renamed
    /// feature, on strips and islands, and a narrow window;
    /// then the frames of the gold edge and the notes arriving, 30 a
    /// second, into `UND_PARTS_OUT/changed-frames`.
    #[test]
    #[ignore]
    fn parts_svg_writes_the_changed_pictures() {
        use crate::canvas::parts_features::sample::{changed, gone, webapp_with, Arrange};
        use crate::canvas::parts_features::{ExplainedMode, OutOfDate, Progress};

        let Ok(out) = std::env::var("UND_PARTS_OUT") else {
            eprintln!("UND_PARTS_OUT is not set: nothing to write");
            return;
        };
        let stills = PathBuf::from(&out).join("changed");
        let frames = PathBuf::from(&out).join("changed-frames");
        for dir in [&stills, &frames] {
            let _ = std::fs::remove_dir_all(dir);
            std::fs::create_dir_all(dir).unwrap();
        }
        let theme = ThemeTokens::static_noir();
        let colors = PartsColors::of(&theme);
        let fonts = fonts_folder();
        let measure = FontMeasure::new(&fonts);
        let upload = "uploading-a-video";
        let past = "looking-at-past-scans";
        let one = |e: &mut und_core::explain::Explained| changed(e, upload, &["src/main.tsx"]);
        let pictures = [
            (
                "1-one-file",
                webapp_with("b6-one", Arrange::Strips, &measure, one),
                1424.0,
            ),
            (
                "2-two-files",
                webapp_with("b6-two", Arrange::Strips, &measure, |e| {
                    changed(e, upload, &["src/main.tsx", "src/client.ts"])
                }),
                1424.0,
            ),
            (
                "3-three-files",
                webapp_with("b6-three", Arrange::Strips, &measure, |e| {
                    changed(e, upload, &["src/main.tsx", "src/client.ts", "src/api.ts"]);
                    changed(e, past, &["src/api.ts"]);
                }),
                1424.0,
            ),
            (
                "4-gone",
                webapp_with("b6-gone", Arrange::Strips, &measure, |e| {
                    changed(e, upload, &["src/main.tsx"]);
                    gone(e, "keeping-scans-on-the-server");
                }),
                1424.0,
            ),
            (
                "5-renamed",
                webapp_with("b6-renamed", Arrange::Strips, &measure, |e| {
                    changed(e, upload, &["src/main.tsx"]);
                    let renamed = e.features.iter_mut().find(|f| f.key == past).unwrap();
                    renamed.name = "browsing old scans".into();
                    renamed.edited.push("name".into());
                }),
                1424.0,
            ),
            (
                "6-islands",
                webapp_with("b6-islands", Arrange::Islands, &measure, one),
                1424.0,
            ),
            (
                "7-narrow",
                webapp_with("b6-narrow", Arrange::Strips, &measure, one),
                1100.0,
            ),
        ];
        let draw = |picture: &crate::canvas::parts_features::sample::FeaturePicture,
                    out: &OutOfDate,
                    width: f32,
                    t: f32,
                    rm: bool| {
            let window = (width, 838.0);
            let frame = build_frame(
                &FrameInput {
                    scene: &picture.scene,
                    words: &picture.words,
                    camera: FIRST_CAMERA,
                    colors: &colors,
                    size: window,
                    t,
                    reduce_motion: rm,
                    pointer: None,
                    press: None,
                    follow: [None; 3],
                    mode: PartsMode {
                        explained: Some(ExplainedMode {
                            agent: "Claude Code",
                            words: Some(&picture.said),
                            progress: Progress::OutOfDate(out),
                        }),
                        ..PartsMode::default()
                    },
                },
                &measure,
            );
            to_svg(&frame.ops, window.0, window.1, colors.canvas, &fonts)
        };
        for (name, picture, width) in &pictures {
            let out = OutOfDate::of(&picture.said.explained, 600).expect("something changed");
            let svg = draw(picture, &out, *width, 30.0, true);
            std::fs::write(stills.join(format!("{name}.svg")), svg).unwrap();
        }
        // The clip: the picture arrives, then the gold edge and the notes.
        let (_, picture, _) = &pictures[0];
        let out = OutOfDate::of(&picture.said.explained, 600).unwrap();
        for i in 0..(7.0 * 30.0) as usize {
            let svg = draw(picture, &out, 1424.0, i as f32 / 30.0, false);
            std::fs::write(frames.join(format!("f{i:04}.svg")), svg).unwrap();
        }
    }

    /// Writes the screens of the picture by feature of `fixtures/webapp`,
    /// with the canned answer and way of the tests, into
    /// `UND_PARTS_OUT/screens`: board B3, and board B4 at the server's
    /// stop.
    #[test]
    #[ignore]
    fn parts_svg_writes_the_feature_screens() {
        use crate::canvas::parts::{sample, PartsState};

        let Ok(out) = std::env::var("UND_PARTS_OUT") else {
            eprintln!("UND_PARTS_OUT is not set: nothing to write");
            return;
        };
        let out = PathBuf::from(out).join("screens");
        std::fs::create_dir_all(&out).unwrap();
        let theme = ThemeTokens::static_noir();
        let colors = PartsColors::of(&theme);
        let fonts = fonts_folder();
        let measure = FontMeasure::new(&fonts);
        let window = (1424.0_f32, 838.0_f32);
        let (root, picture) = sample::explained("svg-screens", |_| {});
        let mut state = PartsState::new();
        state.open(&root, Some(picture.clone()));
        assert!(state.show_by_feature());
        let write = |name: &str, state: &PartsState, window: (f32, f32)| {
            let mode = state.mode_now();
            let room = if state.follow.is_some() {
                (window.0 - PANEL_WIDTH - PANEL_GAP, window.1)
            } else {
                window
            };
            let (scene, words) = mode.scene(&picture);
            let input = FrameInput {
                scene,
                words,
                camera: FIRST_CAMERA,
                colors: &colors,
                size: room,
                t: 30.0,
                reduce_motion: true,
                pointer: None,
                press: None,
                follow: [None; 3],
                mode: mode.with(&picture, room.0, true),
            };
            let frame = build_frame(&input, &measure);
            let mut svg = to_svg(&frame.ops, window.0, window.1, colors.canvas, &fonts);
            if let Some(following) = input.mode.following {
                let (panel, _) = build_panel(
                    &PanelInput {
                        following,
                        colors: &colors,
                        size: (PANEL_WIDTH, window.1),
                        reduce_motion: true,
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
            std::fs::write(out.join(format!("{name}.svg")), svg).unwrap();
        };
        write("b3", &state, window);
        write("b3-1100", &state, (1100.0, window.1));
        assert!(state.run_feature_action(ActionKey::Walk));
        write("b4-first", &state, window);
        write("b4-first-1100", &state, (1100.0, window.1));
        for _ in 0..3 {
            assert!(state.step(1));
        }
        write("b4", &state, window);
        write("b4-1100", &state, (1100.0, window.1));
        write("b4-1920", &state, (1920.0, 1080.0));
        assert!(state.run_feature_action(ActionKey::GotIt));
        assert!(state.run_feature_action(ActionKey::Exact));
        write("exact", &state, window);
    }

    /// The screens of the projects with no server, as SVG into
    /// `UND_PARTS_OUT/areas`: boards B3 and B4 for `fixtures/typescript`
    /// and `fixtures/rust`, and B3 for a program of eight features.
    #[test]
    #[ignore]
    fn parts_svg_writes_the_areas_screens() {
        use crate::canvas::parts::{sample, PartsState};

        let Ok(out) = std::env::var("UND_PARTS_OUT") else {
            eprintln!("UND_PARTS_OUT is not set: nothing to write");
            return;
        };
        let out = PathBuf::from(out).join("areas");
        std::fs::create_dir_all(&out).unwrap();
        let theme = ThemeTokens::static_noir();
        let colors = PartsColors::of(&theme);
        let fonts = fonts_folder();
        let measure = FontMeasure::new(&fonts);
        let window = (1424.0_f32, 838.0_f32);
        for project in ["typescript", "rust", "eight"] {
            let (root, picture) = sample::areas(project);
            let mut state = PartsState::new();
            state.open(&root, Some(picture.clone()));
            assert!(state.show_by_feature());
            let write = |name: &str, state: &PartsState, window: (f32, f32)| {
                let mode = state.mode_now();
                let room = if state.follow.is_some() {
                    (window.0 - PANEL_WIDTH - PANEL_GAP, window.1)
                } else {
                    window
                };
                let (scene, words) = mode.scene(&picture);
                let input = FrameInput {
                    scene,
                    words,
                    camera: FIRST_CAMERA,
                    colors: &colors,
                    size: room,
                    t: 30.0,
                    reduce_motion: true,
                    pointer: None,
                    press: None,
                    follow: [None; 3],
                    mode: mode.with(&picture, room.0, true),
                };
                let frame = build_frame(&input, &measure);
                let mut svg = to_svg(&frame.ops, window.0, window.1, colors.canvas, &fonts);
                if let Some(following) = input.mode.following {
                    let (panel, _) = build_panel(
                        &PanelInput {
                            following,
                            colors: &colors,
                            size: (PANEL_WIDTH, window.1),
                            reduce_motion: true,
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
                std::fs::write(out.join(format!("{name}.svg")), svg).unwrap();
            };
            let name = |screen: &str| format!("{project}-{screen}");
            write(&name("b3"), &state, window);
            write(&name("b3-1100"), &state, (1100.0, window.1));
            if !state.run_feature_action(ActionKey::Walk) {
                continue;
            }
            write(&name("b4-first"), &state, window);
            // Three stops on, or the last one of a shorter way.
            for _ in 0..3 {
                state.step(1);
            }
            write(&name("b4"), &state, window);
            write(&name("b4-1100"), &state, (1100.0, window.1));
            write(&name("b4-1920"), &state, (1920.0, 1080.0));
        }
    }

    /// Plays the screens of the picture by feature through the app's own
    /// state and frame code at 30 frames a second, one SVG a frame into
    /// `UND_PARTS_OUT/features-frames`: the picture by feature arrives,
    /// the pointer rests on a feature's name, Enter walks the lead
    /// feature's stops, Esc comes back, and E shows the exact picture and
    /// back.
    #[test]
    #[ignore]
    fn parts_svg_writes_the_features_clip() {
        use crate::anim::{ease_out_cubic, CAMERA_GLIDE_MS};
        use crate::canvas::parts::WayAt;
        use crate::canvas::parts::{sample, ModeNow, PartsState};
        use gpui::{point, px};

        let Ok(out) = std::env::var("UND_PARTS_OUT") else {
            eprintln!("UND_PARTS_OUT is not set: nothing to write");
            return;
        };
        let frames_dir = PathBuf::from(out).join("features-frames");
        let _ = std::fs::remove_dir_all(&frames_dir);
        std::fs::create_dir_all(&frames_dir).unwrap();
        let theme = ThemeTokens::static_noir();
        let colors = PartsColors::of(&theme);
        let fonts = fonts_folder();
        let measure = FontMeasure::new(&fonts);
        let window = (1424.0_f32, 838.0_f32);
        let narrow = (window.0 - PANEL_WIDTH - PANEL_GAP, window.1);
        let (root, picture) = sample::explained("svg-clip", |_| {});
        let mut state = PartsState::new();
        state.open(&root, Some(picture.clone()));
        assert!(state.show_by_feature());

        const FPS: f32 = 30.0;
        let glide = CAMERA_GLIDE_MS as f32 / 1000.0;
        let point_at = 4.6_f32;
        let enter_at = 6.6_f32;
        let steps_at = [7.9_f32, 9.1, 10.3];
        let esc_at = 11.6_f32;
        let exact_at = 12.9_f32;
        let back_at = 14.8_f32;
        let total = (16.6 * FPS) as usize;
        let ease = |a: f32| {
            let a = a.clamp(0.0, 1.0);
            a * a * (3.0 - 2.0 * a)
        };
        let once = |t: f32, at: f32| t >= at && t < at + 0.5 / FPS;
        let rest: Pt = point(window.0 * 0.62, window.1 * 0.8);
        let mut name_at: Option<Pt> = None;
        let mut press: Option<(ActionKey, f32)> = None;
        let mut step: Option<(f32, Option<usize>)> = None;
        let mut reframe: Option<(f32, f32)> = None;
        // The walked feature's view: when it began to glide in, and when
        // back out.
        let mut walked: Option<(WayAt, f32)> = None;
        let mut left: Option<(WayAt, usize, f32)> = None;

        for i in 0..total {
            let t = i as f32 / FPS;
            // The hand: from the side to the lead feature's name, rests,
            // and goes away before Enter.
            if (point_at..enter_at).contains(&t) {
                let name = *name_at.get_or_insert_with(|| {
                    let memo = state.memo.borrow();
                    let lead = picture.features.as_ref().unwrap().lead().unwrap();
                    memo.hits
                        .iter()
                        .find(|hit| {
                            matches!(hit.target, Target::Feature(g)
                                if picture.features.as_ref().unwrap().feature_of(g) == Some(lead))
                        })
                        .map(|hit| {
                            point(
                                hit.area.origin.x + hit.area.size.width * 0.4,
                                hit.area.origin.y + hit.area.size.height * 0.6,
                            )
                        })
                        .expect("the lead feature's name")
                });
                let k = ease((t - point_at) / 0.6);
                let at = point(
                    rest.x + (name.x - rest.x) * k,
                    rest.y + (name.y - rest.y) * k,
                );
                state.pointer_moved(point(px(at.x), px(at.y)), false);
            } else if once(t, enter_at) {
                state.pointer_left();
            }
            let mut key = |at: f32, action: ActionKey, state: &mut PartsState| {
                if once(t, at) {
                    state.key_down(action);
                    press = Some((action, at));
                }
            };
            key(enter_at, ActionKey::Walk, &mut state);
            key(exact_at, ActionKey::Exact, &mut state);
            key(back_at, ActionKey::ByFeature, &mut state);
            if once(t, enter_at + 0.09) {
                assert!(state.run_feature_action(ActionKey::Walk));
                step = Some((t, None));
                reframe = Some((window.0, t));
                walked = state.follow.map(|follow| (follow.way, t));
            }
            for &at in &steps_at {
                if once(t, at) {
                    let before = state.follow.map(|follow| follow.stop);
                    assert!(state.step(1), "a stop at {at}");
                    press = Some((ActionKey::Next, at));
                    step = Some((t, before));
                }
            }
            if once(t, esc_at) {
                let last_stop = state.follow.map(|f| f.stop);
                state.leave(false);
                step = None;
                reframe = Some((narrow.0, t));
                left = walked
                    .take()
                    .zip(last_stop)
                    .map(|((at, _), stop)| (at, stop, t));
            }
            if once(t, exact_at + 0.09) || once(t, back_at + 0.09) {
                assert!(state.switch_exact());
            }
            let following = state.follow.is_some();
            let room = if following { narrow } else { window };
            let mode = ModeNow {
                selected: None,
                by_feature: state.by_feature,
                follow: state.follow.zip(step).map(|(follow, (since, came_from))| {
                    (follow.way, follow.stop, t - since, came_from)
                }),
                reframe: reframe
                    .map(|(from, since)| (from, (t - since) / glide))
                    .filter(|(_, share)| *share < 1.0),
                next_request: false,
                found: None,
                walk_view: match (walked, left) {
                    (Some((at, since)), _) => Some((
                        at,
                        state.follow.map_or(0, |follow| follow.stop),
                        ease_out_cubic((t - since) / glide),
                    )),
                    (None, Some((at, stop, since))) => {
                        Some((at, stop, ease_out_cubic(1.0 - (t - since) / glide)))
                    }
                    _ => None,
                },
                edit: None,
                hiding: None,
                closing: None,
                lift_times: (None, None),
                held: None,
                carrying: false,
            };
            let key_press = press
                .map(|(key, since)| (key, t - since))
                .filter(|(_, since)| *since < 1.0);
            let (scene, words) = mode.scene(&picture);
            let follow = state.memo.borrow().follow();
            let input = FrameInput {
                scene,
                words,
                camera: state.camera_now(),
                colors: &colors,
                size: room,
                t,
                reduce_motion: false,
                pointer: state
                    .pointer_for_frame()
                    .map(|p| point(f32::from(p.x), f32::from(p.y))),
                press: key_press,
                follow,
                mode: mode.with(&picture, room.0, false),
            };
            let frame = build_frame(&input, &measure);
            let dt = if i == 0 { 0.0 } else { 1.0 / FPS };
            state.memo.borrow_mut().take_dt(
                frame.view,
                frame.hits.clone(),
                frame.notes.clone(),
                point(0.0, 0.0),
                false,
                room,
                dt,
            );
            let mut svg = to_svg(&frame.ops, window.0, window.1, colors.canvas, &fonts);
            if let Some(following) = input.mode.following {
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
            if let Some(p) = state.pointer {
                let (x, y) = (f32::from(p.x), f32::from(p.y));
                let arrow = format!(
                    "<g transform=\"translate({x} {y}) scale(1.1)\"><path d=\"M0 0 L0 17 L4.5 13 L8 20.5 L10.6 19.4 L7.2 12 L12.5 12 Z\" fill=\"#ffffff\" stroke=\"#000000\" stroke-width=\"1.2\" stroke-linejoin=\"round\"/></g>\n"
                );
                let end = svg.rfind("</svg>").unwrap();
                svg.insert_str(end, &arrow);
            }
            std::fs::write(frames_dir.join(format!("f{i:04}.svg")), svg).unwrap();
        }
    }

    /// The clip of a project with no server (`fixtures/typescript`), one
    /// SVG a frame into `UND_PARTS_OUT/areas-frames`: the picture by
    /// feature arrives as areas, Enter walks the lead feature with the
    /// call lines drawing stop by stop, and Esc comes back.
    #[test]
    #[ignore]
    fn parts_svg_writes_the_areas_clip() {
        use crate::anim::{ease_out_cubic, CAMERA_GLIDE_MS};
        use crate::canvas::parts::WayAt;
        use crate::canvas::parts::{sample, ModeNow, PartsState};
        use gpui::point;

        let Ok(out) = std::env::var("UND_PARTS_OUT") else {
            eprintln!("UND_PARTS_OUT is not set: nothing to write");
            return;
        };
        let frames_dir = PathBuf::from(out).join("areas-frames");
        let _ = std::fs::remove_dir_all(&frames_dir);
        std::fs::create_dir_all(&frames_dir).unwrap();
        let theme = ThemeTokens::static_noir();
        let colors = PartsColors::of(&theme);
        let fonts = fonts_folder();
        let measure = FontMeasure::new(&fonts);
        let window = (1424.0_f32, 838.0_f32);
        let narrow = (window.0 - PANEL_WIDTH - PANEL_GAP, window.1);
        let (root, picture) = sample::areas("typescript");
        let mut state = PartsState::new();
        state.open(&root, Some(picture.clone()));
        assert!(state.show_by_feature());

        const FPS: f32 = 30.0;
        let glide = CAMERA_GLIDE_MS as f32 / 1000.0;
        let enter_at = 4.2_f32;
        let steps_at = [5.6_f32, 7.0, 8.4, 9.8, 11.2];
        let esc_at = 13.0_f32;
        let total = (15.0 * FPS) as usize;
        let once = |t: f32, at: f32| t >= at && t < at + 0.5 / FPS;
        let mut press: Option<(ActionKey, f32)> = None;
        let mut step: Option<(f32, Option<usize>)> = None;
        let mut reframe: Option<(f32, f32)> = None;
        // The walked feature's view: when it began to glide in, and when
        // back out.
        let mut walked: Option<(WayAt, f32)> = None;
        let mut left: Option<(WayAt, usize, f32)> = None;

        for i in 0..total {
            let t = i as f32 / FPS;
            let mut key = |at: f32, action: ActionKey, state: &mut PartsState| {
                if once(t, at) {
                    state.key_down(action);
                    press = Some((action, at));
                }
            };
            key(enter_at, ActionKey::Walk, &mut state);
            if once(t, enter_at + 0.09) {
                assert!(state.run_feature_action(ActionKey::Walk));
                step = Some((t, None));
                reframe = Some((window.0, t));
                walked = state.follow.map(|follow| (follow.way, t));
            }
            for &at in &steps_at {
                if once(t, at) {
                    let before = state.follow.map(|follow| follow.stop);
                    assert!(state.step(1), "a stop at {at}");
                    press = Some((ActionKey::Next, at));
                    step = Some((t, before));
                }
            }
            if once(t, esc_at) {
                let last_stop = state.follow.map(|f| f.stop);
                state.leave(false);
                step = None;
                reframe = Some((narrow.0, t));
                left = walked
                    .take()
                    .zip(last_stop)
                    .map(|((at, _), stop)| (at, stop, t));
            }
            let following = state.follow.is_some();
            let room = if following { narrow } else { window };
            let mode = ModeNow {
                selected: None,
                by_feature: state.by_feature,
                follow: state.follow.zip(step).map(|(follow, (since, came_from))| {
                    (follow.way, follow.stop, t - since, came_from)
                }),
                reframe: reframe
                    .map(|(from, since)| (from, (t - since) / glide))
                    .filter(|(_, share)| *share < 1.0),
                next_request: false,
                found: None,
                walk_view: match (walked, left) {
                    (Some((at, since)), _) => Some((
                        at,
                        state.follow.map_or(0, |follow| follow.stop),
                        ease_out_cubic((t - since) / glide),
                    )),
                    (None, Some((at, stop, since))) => {
                        Some((at, stop, ease_out_cubic(1.0 - (t - since) / glide)))
                    }
                    _ => None,
                },
                edit: None,
                hiding: None,
                closing: None,
                lift_times: (None, None),
                held: None,
                carrying: false,
            };
            let key_press = press
                .map(|(key, since)| (key, t - since))
                .filter(|(_, since)| *since < 1.0);
            let (scene, words) = mode.scene(&picture);
            let follow = state.memo.borrow().follow();
            let input = FrameInput {
                scene,
                words,
                camera: state.camera_now(),
                colors: &colors,
                size: room,
                t,
                reduce_motion: false,
                pointer: state
                    .pointer_for_frame()
                    .map(|p| point(f32::from(p.x), f32::from(p.y))),
                press: key_press,
                follow,
                mode: mode.with(&picture, room.0, false),
            };
            let frame = build_frame(&input, &measure);
            let dt = if i == 0 { 0.0 } else { 1.0 / FPS };
            state.memo.borrow_mut().take_dt(
                frame.view,
                frame.hits.clone(),
                frame.notes.clone(),
                point(0.0, 0.0),
                false,
                room,
                dt,
            );
            let mut svg = to_svg(&frame.ops, window.0, window.1, colors.canvas, &fonts);
            if let Some(following) = input.mode.following {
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
            std::fs::write(frames_dir.join(format!("f{i:04}.svg")), svg).unwrap();
        }
    }

    /// Plays a scripted scene through the app's own state and frame code
    /// at 30 frames a second and writes one SVG per frame into
    /// `UND_PARTS_OUT/frames`, for a clip: the picture builds, idles, is
    /// dragged, words and a block are pointed at, then Enter follows the
    /// first request, the right arrow walks three stops, and Esc leaves.
    #[test]
    #[ignore]
    fn parts_svg_writes_the_clip() {
        use crate::anim::CAMERA_GLIDE_MS;
        use crate::canvas::parts::{ModeNow, PartsState};
        use crate::canvas::parts_frame::NoteOut;
        use gpui::{point, px};

        let Some((out, root, picture)) = project_picture() else {
            return;
        };
        let frames_dir = out.join("frames");
        let _ = std::fs::remove_dir_all(&frames_dir);
        std::fs::create_dir_all(&frames_dir).unwrap();
        let theme = ThemeTokens::static_noir();
        let colors = PartsColors::of(&theme);
        let fonts = fonts_folder();
        let measure = FontMeasure::new(&fonts);
        let window = (1424.0_f32, 838.0_f32);
        let narrow = (window.0 - PANEL_WIDTH - PANEL_GAP, window.1);

        let mut state = PartsState::new();
        state.open(&root, Some(picture.clone()));
        // The sounds, as the app asks for them, into a track made by the
        // app's sound thread code: the build from the first frame, then
        // each key.
        let mut track = crate::sound::Track::new();
        {
            use crate::canvas::parts_frame::rising_count;
            use crate::sound::{build_due, Request};
            let blocks = rising_count(&picture.scene);
            track.ask(0.0, Request::Later(build_due(track.instant(0.0), blocks)));
        }

        const FPS: f32 = 30.0;
        let glide = CAMERA_GLIDE_MS as f32 / 1000.0;
        // The keys of the end of the scene, in seconds.
        let enter_at = 9.9_f32;
        let follow_at = enter_at + 0.09;
        let steps_at = [11.1_f32, 12.3, 13.5];
        let esc_at = 14.7_f32;
        let total = (16.0 * FPS) as usize;

        let ease = |a: f32| {
            let a = a.clamp(0.0, 1.0);
            a * a * (3.0 - 2.0 * a)
        };
        let mix = |a: Pt, b: Pt, k: f32| point(a.x + (b.x - a.x) * k, a.y + (b.y - a.y) * k);
        // Where the drag starts: the middle of the picture, low.
        let drag_at: Pt = point(window.0 * 0.5, window.1 * 0.62);
        let drag_px = 25.0 / 0.4; // 0.4 degrees a pixel, as in `pointer_moved`.
        let mut targets: Option<(Pt, Pt, Pt)> = None;
        let mut last_notes: Vec<NoteOut> = Vec::new();
        let mut last_pointed = None;
        // The key down now and when; the step of the way and when.
        let mut press: Option<(ActionKey, f32)> = None;
        let mut step: Option<(f32, Option<usize>)> = None;
        let mut reframe: Option<(f32, f32)> = None;
        let once = |t: f32, at: f32| t >= at && t < at + 0.5 / FPS;

        for i in 0..total {
            let t = i as f32 / FPS;
            // 1. What the hand does in this frame.
            if (5.3..5.5).contains(&t) {
                state.pointer_moved(point(px(drag_at.x), px(drag_at.y)), false);
            } else if (5.5..7.3).contains(&t) {
                if once(t, 5.5) {
                    state.press_at(point(px(drag_at.x), px(drag_at.y)));
                }
                let dx = if t < 6.3 {
                    drag_px * ease((t - 5.5) / 0.8)
                } else if t < 6.6 {
                    drag_px
                } else {
                    drag_px - drag_px * 0.5 * ease((t - 6.6) / 0.6)
                };
                state.pointer_moved(point(px(drag_at.x + dx), px(drag_at.y)), true);
            } else if (7.3..7.5).contains(&t) {
                if once(t, 7.3) {
                    let at = state.pointer.unwrap();
                    let click = state.release(at);
                    eprintln!("{t:.2}s release: {click:?}");
                }
            } else if (7.5..enter_at).contains(&t) {
                let (bridge, web, block) = *targets.get_or_insert_with(|| {
                    let memo = state.memo.borrow();
                    let centre = |target: Target| {
                        memo.hits
                            .iter()
                            .find(|hit| hit.target == target)
                            .map(|hit| {
                                point(
                                    hit.area.origin.x + hit.area.size.width / 2.0,
                                    hit.area.origin.y + hit.area.size.height / 2.0,
                                )
                            })
                    };
                    let bridge = centre(Target::Word(Names::Bridges)).expect("a word for bridges");
                    let web =
                        centre(Target::Word(Names::Ground(0))).expect("a word for the web app");
                    drop(memo);
                    // A block: the nearest point to the middle that is one.
                    let mut block = None;
                    'search: for r in 0..60 {
                        for k in 0..36 {
                            let a = k as f32 * std::f32::consts::TAU / 36.0;
                            let p: Pt = point(
                                window.0 * 0.5 + a.cos() * r as f32 * 8.0,
                                window.1 * 0.5 + a.sin() * r as f32 * 8.0,
                            );
                            if let Some(Target::Block(_)) = state.target_at(point(px(p.x), px(p.y)))
                            {
                                block = Some(p);
                                break 'search;
                            }
                        }
                    }
                    let block = block.expect("a block on screen");
                    (bridge, web, block)
                });
                let from = point(drag_at.x + drag_px * 0.5, drag_at.y);
                let at = if t < 7.9 {
                    mix(from, bridge, ease((t - 7.5) / 0.4))
                } else if t < 8.4 {
                    bridge
                } else if t < 8.8 {
                    mix(bridge, web, ease((t - 8.4) / 0.4))
                } else if t < 9.0 {
                    web
                } else {
                    mix(web, block, ease((t - 9.0) / 0.4))
                };
                state.pointer_moved(point(px(at.x), px(at.y)), false);
            }

            // 2. The keys: Enter follows the first request when its cap
            // is down, the right arrow walks on, Esc leaves.
            if once(t, enter_at) {
                state.key_down(ActionKey::Main);
                press = Some((ActionKey::Main, enter_at));
                track.ask(t, crate::sound::Request::Play(ActionKey::Main.sound()));
            }
            if once(t, follow_at) {
                let first = picture.first_way().expect("a way");
                assert!(state.start_following(first));
                step = Some((t, None));
                reframe = Some((window.0, t));
            }
            for &at in &steps_at {
                if once(t, at) {
                    let before = state.follow.map(|follow| follow.stop);
                    assert!(state.step(1), "a stop at {at}");
                    press = Some((ActionKey::Next, at));
                    track.ask(
                        t,
                        crate::sound::Request::Play(crate::sound::Moment::WalkStep),
                    );
                    step = Some((t, before));
                }
            }
            if once(t, esc_at) {
                state.leave(false);
                track.ask(t, crate::sound::Request::Play(crate::sound::Moment::View));
                step = None;
                reframe = Some((narrow.0, t));
            }
            let following = state.follow.is_some();
            let room = if following { narrow } else { window };
            let mode = ModeNow {
                selected: None,
                by_feature: None,
                follow: state.follow.zip(step).map(|(follow, (since, came_from))| {
                    (follow.way, follow.stop, t - since, came_from)
                }),
                reframe: reframe
                    .map(|(from, since)| (from, (t - since) / glide))
                    .filter(|(_, share)| *share < 1.0),
                next_request: false,
                found: None,
                walk_view: None,
                edit: None,
                hiding: None,
                closing: None,
                lift_times: (None, None),
                held: None,
                carrying: false,
            };
            let key_press = press
                .map(|(key, since)| (key, t - since))
                .filter(|(_, since)| *since < 1.0);

            // 3. The frame, as `parts_paint` builds it.
            let follow = state.memo.borrow().follow();
            let input = FrameInput {
                scene: &picture.scene,
                words: &picture.words,
                camera: state.camera_now(),
                colors: &colors,
                size: room,
                t,
                reduce_motion: false,
                pointer: state
                    .pointer_for_frame()
                    .map(|p| point(f32::from(p.x), f32::from(p.y))),
                press: key_press,
                follow,
                mode: mode.with(&picture, room.0, false),
            };
            let frame = build_frame(&input, &measure);
            if frame.pointed != last_pointed {
                eprintln!("{t:.2}s pointed: {:?}", frame.pointed);
                last_pointed = frame.pointed;
            }
            // A note's text that moves far in one frame is a jump.
            for note in &frame.notes {
                if let Some(before) = last_notes.iter().find(|n| n.kind == note.kind) {
                    let d = ((note.text_at.x - before.text_at.x).powi(2)
                        + (note.text_at.y - before.text_at.y).powi(2))
                    .sqrt();
                    if d > 12.0 {
                        eprintln!("{t:.2}s note {:?} moved {d:.1} px in one frame", note.kind);
                    }
                }
            }
            last_notes = frame.notes.clone();
            let dt = if i == 0 { 0.0 } else { 1.0 / FPS };
            state.memo.borrow_mut().take_dt(
                frame.view,
                frame.hits.clone(),
                frame.notes.clone(),
                point(0.0, 0.0),
                false,
                room,
                dt,
            );

            // 4. The SVG: the reading panel beside the picture while
            // following, and the pointer on top.
            let mut svg = to_svg(&frame.ops, window.0, window.1, colors.canvas, &fonts);
            if let Some(following) = input.mode.following {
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
            if let Some(p) = state.pointer {
                let (x, y) = (f32::from(p.x), f32::from(p.y));
                let pressed = (5.5..7.3).contains(&t);
                let arrow = format!(
                    "<g transform=\"translate({x} {y}) scale({s})\"><path d=\"M0 0 L0 17 L4.5 13 L8 20.5 L10.6 19.4 L7.2 12 L12.5 12 Z\" fill=\"#ffffff\" stroke=\"#000000\" stroke-width=\"1.2\" stroke-linejoin=\"round\"/></g>\n",
                    s = if pressed { 1.0 } else { 1.1 }
                );
                let end = svg.rfind("</svg>").unwrap();
                svg.insert_str(end, &arrow);
            }
            std::fs::write(frames_dir.join(format!("f{i:04}.svg")), svg).unwrap();
        }
        track.write(&frames_dir.join("sound.wav"), total as f32 / FPS);
        eprintln!("wrote {total} frames");
    }

    /// One action of a row, as the frame draws it today.
    pub(super) struct RowAction {
        pub(super) key: ActionKey,
        pub(super) words: String,
        pub(super) main: bool,
        /// Where the old keycap began, and the middle of the row.
        pub(super) left: f32,
        pub(super) middle: f32,
    }

    /// The actions of the frame, with the keycap and words ops taken out
    /// of `ops`.
    pub(super) fn take_actions(ops: &mut Vec<DrawOp>) -> Vec<RowAction> {
        use crate::canvas::parts_frame::Thing;
        let mut found: Vec<RowAction> = Vec::new();
        let mut lefts: HashMap<ActionKey, f32> = HashMap::new();
        for op in ops.iter() {
            if let (DrawOp::Key { origin, .. }, Thing::Key(key)) = (op, op.what()) {
                lefts.insert(key, origin.x - 46.0 * 0.866);
            }
        }
        for op in ops.iter() {
            if let (
                DrawOp::Text {
                    text,
                    at,
                    line_height,
                    weight,
                    ..
                },
                Thing::KeyWords(key),
            ) = (op, op.what())
            {
                found.push(RowAction {
                    key,
                    words: text.clone(),
                    main: *weight == FontWeight::BOLD,
                    left: lefts.get(&key).copied().unwrap_or(at.x),
                    middle: at.y + line_height / 2.0,
                });
            }
        }
        ops.retain(|op| !matches!(op.what(), Thing::Key(_) | Thing::KeyWords(_)));
        found
    }

    /// Where an action stands in a variant: its left edge and right edge
    /// (the key and the words, with the outline of variant C), and the
    /// middle of its row.
    #[derive(Clone, Copy, Debug)]
    struct Placed {
        key: ActionKey,
        left: f32,
        right: f32,
        middle: f32,
    }

    impl Placed {
        /// Where a click counts: the words and the key, with room around.
        fn hit(&self) -> (f32, f32, f32, f32) {
            use crate::anim::button::{HIT_MIN_HEIGHT_PX, HIT_PAD_X_PX};
            (
                self.left - HIT_PAD_X_PX,
                self.middle - HIT_MIN_HEIGHT_PX / 2.0,
                self.right + HIT_PAD_X_PX,
                self.middle + HIT_MIN_HEIGHT_PX / 2.0,
            )
        }
    }

    /// The action under `at`, if any.
    fn action_at(placed: &[Placed], at: Pt) -> Option<ActionKey> {
        placed
            .iter()
            .find(|p| {
                let (x0, y0, x1, y1) = p.hit();
                at.x >= x0 && at.x < x1 && at.y >= y0 && at.y < y1
            })
            .map(|p| p.key)
    }

    /// The rows of `actions` in a variant, as SVG, and where each action
    /// stands. `look` gives how each action looks now.
    fn variant_svg(
        variant: char,
        actions: &[RowAction],
        look: &dyn Fn(ActionKey) -> crate::anim::button::ButtonLook,
        colors: &PartsColors,
        measure: &dyn Measure,
        pointer: Option<Pt>,
    ) -> (String, Vec<Placed>) {
        use crate::canvas::parts_frame::mix;
        if matches!(variant, 'D' | 'E' | 'F') {
            return button_svg(variant, actions, look, colors, measure, pointer);
        }
        const KEY_SIZE: f32 = 16.0;
        const WORDS_SIZE: f32 = 18.0;
        let mut svg = String::new();
        let mut placed = Vec::new();
        let text = |svg: &mut String,
                    x: f32,
                    base: f32,
                    mono: bool,
                    size: f32,
                    bold: bool,
                    color: Hsla,
                    text: &str| {
            let family = if mono { "'JetBrains Mono'" } else { "B612" };
            let _ = writeln!(
                svg,
                "<text x=\"{x:.2}\" y=\"{base:.2}\" font-family=\"{family}\" font-size=\"{size}\" font-weight=\"{}\" fill=\"{}\" xml:space=\"preserve\">{}</text>",
                if bold { 700 } else { 400 },
                css(color),
                escape(text)
            );
        };
        let mut rows: Vec<f32> = Vec::new();
        for action in actions {
            if !rows.iter().any(|m| (m - action.middle).abs() < 1.0) {
                rows.push(action.middle);
            }
        }
        for middle in rows {
            let row: Vec<&RowAction> = actions
                .iter()
                .filter(|a| (a.middle - middle).abs() < 1.0)
                .collect();
            let gap = if row.len() == 3 { 32.0 } else { 44.0 };
            let mut x = row[0].left;
            let base = middle + 6.0;
            for action in row {
                let look = look(action.key);
                let key = action.key.label();
                let key_w = measure.width(key, KEY_SIZE, FontWeight::NORMAL, true);
                let words_w = measure.width(
                    &action.words,
                    WORDS_SIZE,
                    if action.main {
                        FontWeight::BOLD
                    } else {
                        FontWeight::NORMAL
                    },
                    false,
                );
                // The main action is the one to see at a glance: bold
                // words and an accent key. The others are quieter.
                let words_rest = if action.main {
                    colors.text
                } else {
                    mix(colors.text, colors.canvas, 0.15)
                };
                let words_color = mix(
                    mix(words_rest, colors.accent, look.lit),
                    colors.white,
                    look.flash,
                );
                let key_rest = if action.main {
                    colors.accent
                } else {
                    colors.text_quiet
                };
                let key_color = mix(key_rest, colors.white, (look.lit * 0.5).max(look.flash));
                let box_pad = if variant == 'C' { 8.0 } else { 0.0 };
                let (key_x, words_x, end) = match variant {
                    'A' => (x, x + key_w + 10.0, x + key_w + 10.0 + words_w),
                    'B' => (x + words_w + 12.0, x, x + words_w + 12.0 + key_w),
                    _ => {
                        let words_x = x + key_w + 2.0 * box_pad + 10.0;
                        (x + box_pad, words_x, words_x + words_w)
                    }
                };
                placed.push(Placed {
                    key: action.key,
                    left: x,
                    right: end,
                    middle,
                });
                let _ = writeln!(svg, "<g transform=\"translate(0 {:.2})\">", look.dy_px);
                if variant == 'C' {
                    let rest = if action.main {
                        colors.accent
                    } else {
                        mix(colors.text_quiet, colors.canvas, 0.35)
                    };
                    let edge = mix(mix(rest, colors.accent, look.lit), colors.white, look.flash);
                    let _ = writeln!(
                        svg,
                        "<rect x=\"{:.2}\" y=\"{:.2}\" width=\"{:.2}\" height=\"26\" rx=\"3\" fill=\"none\" stroke=\"{}\" stroke-width=\"{:.2}\"/>",
                        x + 0.5,
                        middle - 13.0,
                        key_w + 2.0 * box_pad - 1.0,
                        css(edge),
                        1.0 + 0.5 * look.edge
                    );
                }
                text(&mut svg, key_x, base, true, KEY_SIZE, false, key_color, key);
                text(
                    &mut svg,
                    words_x,
                    base,
                    false,
                    WORDS_SIZE,
                    action.main,
                    words_color,
                    &action.words,
                );
                if look.reveal > 0.0 {
                    let _ = writeln!(
                        svg,
                        "<line x1=\"{:.2}\" y1=\"{:.2}\" x2=\"{:.2}\" y2=\"{:.2}\" stroke=\"{}\" stroke-width=\"{:.2}\"/>",
                        words_x,
                        base + 5.0,
                        words_x + words_w * look.reveal,
                        base + 5.0,
                        css(mix(colors.accent, colors.white, look.flash)),
                        look.edge_px()
                    );
                }
                svg.push_str("</g>\n");
                x = end + gap + box_pad;
            }
        }
        (svg, placed)
    }

    /// The bodies of round 2 of #311: `D` a slab, `E` a wipe, `F` a tile
    /// on the ground. Words at 20, keys at 16, buttons 40 high.
    fn button_svg(
        variant: char,
        actions: &[RowAction],
        look: &dyn Fn(ActionKey) -> crate::anim::button::ButtonLook,
        colors: &PartsColors,
        measure: &dyn Measure,
        pointer: Option<Pt>,
    ) -> (String, Vec<Placed>) {
        use crate::anim::button::FLOURISH_MS;
        use crate::canvas::parts_frame::mix;
        const KEY_SIZE: f32 = 16.0;
        const WORDS_SIZE: f32 = 20.0;
        const HEIGHT: f32 = 40.0;
        let black: Hsla = gpui::black();
        let mut svg = String::new();
        let mut placed = Vec::new();
        let mut clips = 0;
        let text = |svg: &mut String,
                    x: f32,
                    base: f32,
                    mono: bool,
                    bold: bool,
                    color: Hsla,
                    text: &str,
                    clip: Option<&str>| {
            let (family, size) = if mono {
                ("'JetBrains Mono'", KEY_SIZE)
            } else {
                ("B612", WORDS_SIZE)
            };
            let clip = clip.map_or(String::new(), |id| format!(" clip-path=\"url(#{id})\""));
            let _ = writeln!(
                svg,
                "<text x=\"{x:.2}\" y=\"{base:.2}\" font-family=\"{family}\" font-size=\"{size}\" font-weight=\"{}\" fill=\"{}\" xml:space=\"preserve\"{clip}>{}</text>",
                if bold { 700 } else { 400 },
                css(color),
                escape(text)
            );
        };
        let mut rows: Vec<f32> = Vec::new();
        for action in actions {
            if !rows.iter().any(|m| (m - action.middle).abs() < 1.0) {
                rows.push(action.middle);
            }
        }
        for middle in rows {
            let row: Vec<&RowAction> = actions
                .iter()
                .filter(|a| (a.middle - middle).abs() < 1.0)
                .collect();
            let mut x = match variant {
                'E' => row[0].left - 14.0,
                _ => row[0].left,
            };
            for action in row {
                let look = look(action.key);
                let key = action.key.label();
                let main = action.main;
                let key_w = measure.width(key, KEY_SIZE, FontWeight::NORMAL, true);
                let words_w = measure.width(
                    &action.words,
                    WORDS_SIZE,
                    if main {
                        FontWeight::BOLD
                    } else {
                        FontWeight::NORMAL
                    },
                    false,
                );
                let top = middle - HEIGHT / 2.0;
                let ink = colors.canvas;
                match variant {
                    'D' => {
                        let width = 16.0 + words_w + 14.0 + key_w + 16.0;
                        let (rest, hot, edge_rest, edge_hot) = if main {
                            (
                                colors.accent,
                                mix(colors.accent, colors.white, 0.15),
                                mix(colors.accent, colors.white, 0.3),
                                mix(colors.accent, colors.white, 0.6),
                            )
                        } else {
                            (
                                mix(colors.canvas, colors.white, 0.09),
                                mix(colors.canvas, colors.white, 0.15),
                                mix(colors.canvas, colors.white, 0.2),
                                mix(colors.canvas, colors.white, 0.5),
                            )
                        };
                        let fill = mix(mix(rest, hot, look.lit), black, 0.35 * look.flash);
                        let edge = mix(edge_rest, edge_hot, look.lit);
                        let base_color = mix(rest, black, 0.6);
                        // The dark edge below: the base, which the face
                        // covers when it is pressed down.
                        let _ = writeln!(
                            svg,
                            "<rect x=\"{x:.2}\" y=\"{top:.2}\" width=\"{width:.2}\" height=\"{HEIGHT}\" rx=\"3\" fill=\"{}\"/>",
                            css(base_color)
                        );
                        let face_y = top + look.dy_px;
                        let _ = writeln!(
                            svg,
                            "<rect x=\"{x:.2}\" y=\"{face_y:.2}\" width=\"{width:.2}\" height=\"{}\" rx=\"3\" fill=\"{}\"/>",
                            HEIGHT - 2.0,
                            css(fill)
                        );
                        let _ = writeln!(
                            svg,
                            "<line x1=\"{:.2}\" y1=\"{:.2}\" x2=\"{:.2}\" y2=\"{:.2}\" stroke=\"{}\" stroke-width=\"1\"/>",
                            x + 3.0,
                            face_y + 0.5,
                            x + width - 3.0,
                            face_y + 0.5,
                            css(edge)
                        );
                        if let Some(p) = look.flourish {
                            clips += 1;
                            let id = format!("sweep{clips}");
                            let _ = writeln!(
                                svg,
                                "<clipPath id=\"{id}\"><rect x=\"{x:.2}\" y=\"{face_y:.2}\" width=\"{width:.2}\" height=\"{}\" rx=\"3\"/></clipPath>\n<rect x=\"{:.2}\" y=\"{face_y:.2}\" width=\"46\" height=\"{}\" fill=\"#ffffff\" fill-opacity=\"{:.3}\" clip-path=\"url(#{id})\"/>",
                                HEIGHT - 2.0,
                                x - 46.0 + p * (width + 46.0),
                                HEIGHT - 2.0,
                                0.22 * (1.0 - (2.0 * p - 1.0).abs())
                            );
                        }
                        let _ = FLOURISH_MS;
                        let base = face_y + (HEIGHT - 2.0) / 2.0 + 7.0;
                        let (words_color, key_color) = if main {
                            (ink, mix(ink, colors.accent, 0.4))
                        } else {
                            (mix(colors.text, colors.white, look.lit), colors.text_quiet)
                        };
                        text(
                            &mut svg,
                            x + 16.0,
                            base,
                            false,
                            main,
                            words_color,
                            &action.words,
                            None,
                        );
                        text(
                            &mut svg,
                            x + 16.0 + words_w + 14.0,
                            base,
                            true,
                            false,
                            key_color,
                            key,
                            None,
                        );
                        placed.push(Placed {
                            key: action.key,
                            left: x,
                            right: x + width,
                            middle,
                        });
                        x += width + 16.0;
                    }
                    'E' => {
                        let width = 14.0 + words_w + 12.0 + key_w + 14.0;
                        let base = middle + 7.0;
                        let words_x = x + 14.0;
                        let key_x = words_x + words_w + 12.0;
                        let quiet = colors.text_quiet;
                        let words_color = colors.text;
                        // The block: the bar of the main action at rest, the
                        // grown block when pointed at, drained to the right
                        // after a release.
                        let grown = if main {
                            3.0 + (width - 3.0) * look.reveal
                        } else {
                            width * look.reveal
                        };
                        let (block_x, block_w) = match look.flourish {
                            Some(p) => (x + width * p, width * (1.0 - p)),
                            None => (x, grown),
                        };
                        let squeeze = look.dy_px;
                        let fill = mix(colors.accent, colors.white, 0.25 * look.flash);
                        if block_w > 0.5 {
                            let _ = writeln!(
                                svg,
                                "<rect x=\"{block_x:.2}\" y=\"{:.2}\" width=\"{block_w:.2}\" height=\"{:.2}\" fill=\"{}\"/>",
                                top + squeeze / 2.0,
                                HEIGHT - squeeze,
                                css(fill)
                            );
                        } else if main && look.flourish.is_none() {
                            let _ = writeln!(
                                svg,
                                "<rect x=\"{x:.2}\" y=\"{top:.2}\" width=\"3\" height=\"{HEIGHT}\" fill=\"{}\"/>",
                                css(colors.accent)
                            );
                        }
                        let dy = squeeze / 2.0;
                        text(
                            &mut svg,
                            words_x,
                            base + dy,
                            false,
                            main,
                            words_color,
                            &action.words,
                            None,
                        );
                        text(&mut svg, key_x, base + dy, true, false, quiet, key, None);
                        if block_w > 0.5 {
                            clips += 1;
                            let id = format!("block{clips}");
                            let _ = writeln!(
                                svg,
                                "<clipPath id=\"{id}\"><rect x=\"{block_x:.2}\" y=\"{top:.2}\" width=\"{block_w:.2}\" height=\"{HEIGHT}\"/></clipPath>"
                            );
                            text(
                                &mut svg,
                                words_x,
                                base + dy,
                                false,
                                main,
                                ink,
                                &action.words,
                                Some(&id),
                            );
                            text(
                                &mut svg,
                                key_x,
                                base + dy,
                                true,
                                false,
                                mix(ink, colors.accent, 0.4),
                                key,
                                Some(&id),
                            );
                        }
                        placed.push(Placed {
                            key: action.key,
                            left: x,
                            right: x + width,
                            middle,
                        });
                        x += width + 16.0;
                    }
                    _ => {
                        // F: a flat tile on the ground angle of the picture.
                        // A square lying on the ground: its side is as long
                        // as the key's print needs, so the print fits
                        // inside the slanted tile.
                        let side = ((key_w + 6.0) / 1.732 + 11.0).max(26.0);
                        let (depth, along) = (side, side);
                        let tile_w = 0.866 * (along + depth);
                        let tile_h = 0.5 * (along + depth);
                        let words_x = x;
                        let tile_x = words_x + words_w + 14.0;
                        let origin = Pt {
                            x: tile_x + 0.866 * depth,
                            y: middle - tile_h / 2.0 + look.dy_px * 0.0,
                        };
                        let corners = [
                            origin,
                            Pt {
                                x: origin.x + 0.866 * along,
                                y: origin.y + 0.5 * along,
                            },
                            Pt {
                                x: origin.x + 0.866 * (along - depth),
                                y: origin.y + 0.5 * (along + depth),
                            },
                            Pt {
                                x: origin.x - 0.866 * depth,
                                y: origin.y + 0.5 * depth,
                            },
                        ];
                        let (rest, edge_rest) = if main {
                            (colors.accent, mix(colors.accent, colors.white, 0.3))
                        } else {
                            (
                                mix(colors.canvas, colors.white, 0.08),
                                mix(colors.canvas, colors.white, 0.22),
                            )
                        };
                        let fill = mix(
                            mix(rest, colors.white, 0.08 * look.lit),
                            black,
                            0.4 * look.flash,
                        );
                        let edge = mix(edge_rest, mix(colors.white, colors.accent, 0.35), look.lit);
                        let _ = writeln!(
                            svg,
                            "<polygon points=\"{}\" fill=\"{}\" stroke=\"{}\" stroke-width=\"{:.2}\" stroke-linejoin=\"round\"/>",
                            points(&corners),
                            css(fill),
                            css(edge),
                            1.0 + 0.8 * look.lit
                        );
                        if let Some(p) = look.ring {
                            let centre = pointer.unwrap_or(Pt {
                                x: tile_x + tile_w / 2.0,
                                y: middle,
                            });
                            let r = 6.0 + 52.0 * crate::anim::ease_out_cubic(p);
                            let _ = writeln!(
                                svg,
                                "<ellipse cx=\"{:.2}\" cy=\"{:.2}\" rx=\"{r:.2}\" ry=\"{:.2}\" fill=\"none\" stroke=\"{}\" stroke-width=\"2\" stroke-opacity=\"{:.3}\"/>",
                                centre.x,
                                centre.y,
                                r * 0.577,
                                css(colors.accent),
                                1.0 - p
                            );
                        }
                        let base = middle + 7.0;
                        let words_color = mix(colors.text, colors.white, look.lit);
                        text(
                            &mut svg,
                            words_x,
                            base,
                            false,
                            main,
                            words_color,
                            &action.words,
                            None,
                        );
                        let key_color = if main { ink } else { colors.text_quiet };
                        text(
                            &mut svg,
                            tile_x + (tile_w - key_w) / 2.0,
                            middle + 5.5,
                            true,
                            false,
                            key_color,
                            key,
                            None,
                        );
                        placed.push(Placed {
                            key: action.key,
                            left: x,
                            right: tile_x + tile_w,
                            middle,
                        });
                        x = tile_x + tile_w + 40.0;
                    }
                }
            }
        }
        (svg, placed)
    }

    /// The picture by feature in the three ways to draw an action, into
    /// `UND_PARTS_OUT/variants`: screen `b3` (nothing selected) and
    /// `sel` (the first feature selected), each idle, pointed at and
    /// pressed, for the look now (`N`, idle only) and the variants `A`,
    /// `B` and `C`.
    #[test]
    #[ignore]
    fn parts_svg_writes_the_action_variants() {
        use crate::anim::button::{ButtonLook, PRESS_DEPTH_PX};
        use crate::canvas::parts::{sample, PartsState};
        use crate::canvas::parts_edit::EditKey;

        let Ok(out) = std::env::var("UND_PARTS_OUT") else {
            eprintln!("UND_PARTS_OUT is not set: nothing to write");
            return;
        };
        let out = PathBuf::from(out).join("variants");
        std::fs::create_dir_all(&out).unwrap();
        let theme = ThemeTokens::static_noir();
        let colors = PartsColors::of(&theme);
        let fonts = fonts_folder();
        let measure = FontMeasure::new(&fonts);
        let window = (1424.0_f32, 838.0_f32);
        let (root, picture) = sample::explained("svg-variants", |_| {});
        let mut state = PartsState::new();
        state.open(&root, Some(picture.clone()));
        assert!(state.show_by_feature());
        let ratio = crate::theme_import::contrast_ratio(theme.text_secondary, theme.canvas_bg);
        eprintln!("quiet text on the canvas: {ratio:.2}");
        for screen in ["b3", "sel"] {
            if screen == "sel" {
                use crate::canvas::parts_edit::Answer;
                assert!(matches!(state.edit_key(EditKey::Tab), Answer::Took));
            }
            let mode = state.mode_now();
            let (scene, words) = mode.scene(&picture);
            let input = FrameInput {
                scene,
                words,
                camera: FIRST_CAMERA,
                colors: &colors,
                size: window,
                t: 30.0,
                reduce_motion: true,
                pointer: None,
                press: None,
                follow: [None; 3],
                mode: mode.with(&picture, window.0, true),
            };
            let frame = build_frame(&input, &measure);
            let aim = if screen == "b3" {
                ActionKey::Walk
            } else {
                ActionKey::Rename
            };
            let wanted = std::env::var("UND_PARTS_VARIANTS").unwrap_or("NABC".to_string());
            for variant in wanted.chars() {
                for status in ["idle", "pointed", "pressed"] {
                    if variant == 'N' && status != "idle" {
                        continue;
                    }
                    let mut ops = frame.ops.clone();
                    let actions = take_actions(&mut ops);
                    let look = |key: ActionKey| {
                        if key != aim {
                            return ButtonLook::default();
                        }
                        match status {
                            "pointed" => ButtonLook {
                                lit: 1.0,
                                reveal: 1.0,
                                ..ButtonLook::default()
                            },
                            "pressed" => ButtonLook {
                                lit: 1.0,
                                reveal: 1.0,
                                flash: 1.0,
                                edge: 1.0,
                                dy_px: PRESS_DEPTH_PX,
                                flourish: None,
                                ring: Some(0.4),
                            },
                            _ => ButtonLook::default(),
                        }
                    };
                    let extra = if variant == 'N' {
                        ops = frame.ops.clone();
                        String::new()
                    } else {
                        variant_svg(variant, &actions, &look, &colors, &measure, None).0
                    };
                    let svg = to_svg(&ops, window.0, window.1, colors.canvas, &fonts)
                        .replace("</svg>\n", &format!("{extra}</svg>\n"));
                    std::fs::write(out.join(format!("{screen}-{variant}-{status}.svg")), svg)
                        .unwrap();
                }
            }
        }
    }

    /// One press of a button, played through the app's own state, frame
    /// code and `ButtonTracker`, 30 frames a second, one SVG a frame into
    /// `UND_PARTS_OUT/press-<variant>`. The pointer arrives at "walk me
    /// through it", presses and lets go; the walk starts in the frame of
    /// the release. Then the pointer goes to "next", presses and lets go;
    /// the stop changes in the frame of the release, and the button comes
    /// back with its settle in view (the button that starts the walk is
    /// replaced by the walk's own row).
    #[test]
    #[ignore]
    fn parts_svg_writes_the_press_clips() {
        use crate::anim::button::{ButtonEvent, ButtonFeel, ButtonTracker, WIPE_IN_MS};
        use crate::anim::{ease_out_cubic, CAMERA_GLIDE_MS};
        use crate::canvas::parts::WayAt;
        use crate::canvas::parts::{sample, ModeNow, PartsState};
        use gpui::{point, px};

        let Ok(out) = std::env::var("UND_PARTS_OUT") else {
            eprintln!("UND_PARTS_OUT is not set: nothing to write");
            return;
        };
        let theme = ThemeTokens::static_noir();
        let colors = PartsColors::of(&theme);
        let fonts = fonts_folder();
        let measure = FontMeasure::new(&fonts);
        let window = (1424.0_f32, 838.0_f32);
        let narrow = (window.0 - PANEL_WIDTH - PANEL_GAP, window.1);
        let (root, picture) = sample::explained("svg-press", |_| {});
        const FPS: f32 = 30.0;
        let glide = CAMERA_GLIDE_MS as f32 / 1000.0;
        // Seconds: the pointer goes to the first button, presses, lets
        // go; then goes to the second, presses, lets go.
        let (move1, down1, up1) = (0.15_f32, 0.95_f32, 1.07_f32);
        let (move2, down2, up2) = (1.85_f32, 2.55_f32, 2.67_f32);
        let total = (4.0 * FPS) as usize;
        let ease = |a: f32| {
            let a = a.clamp(0.0, 1.0);
            a * a * (3.0 - 2.0 * a)
        };
        let once = |t: f32, at: f32| (t * FPS).round() == (at * FPS).round();

        let wanted = std::env::var("UND_PARTS_VARIANTS").unwrap_or("ABC".to_string());
        for variant in wanted.chars() {
            let frames_dir = PathBuf::from(&out).join(format!("press-{variant}"));
            let _ = std::fs::remove_dir_all(&frames_dir);
            std::fs::create_dir_all(&frames_dir).unwrap();
            let mut state = PartsState::new();
            state.open(&root, Some(picture.clone()));
            assert!(state.show_by_feature());
            let mut tracker: ButtonTracker<ActionKey> =
                ButtonTracker::with_feel(if variant == 'E' {
                    ButtonFeel {
                        point_in_ms: WIPE_IN_MS,
                        spent_by_release: true,
                    }
                } else {
                    ButtonFeel::default()
                });
            let mut placed: Vec<Placed> = Vec::new();
            let mut pointer: Pt = point(window.0 * 0.66, window.1 * 0.52);
            let mut from = pointer;
            let mut aim: Option<Pt> = None;
            let mut step: Option<(f32, Option<usize>)> = None;
            let mut reframe: Option<(f32, f32)> = None;
            let mut walked: Option<(WayAt, f32)> = None;
            let mut events: Vec<String> = Vec::new();
            let center_of = |placed: &[Placed], key: ActionKey| {
                placed.iter().find(|p| p.key == key).map(|p| {
                    let (x0, y0, x1, y1) = p.hit();
                    point((x0 + x1) / 2.0, (y0 + y1) / 2.0)
                })
            };

            for i in 0..total {
                let t = i as f32 / FPS;
                let now_ms = t * 1000.0;
                // The hand.
                for (begin, key) in [(move1, ActionKey::Walk), (move2, ActionKey::Next)] {
                    if once(t, begin) {
                        from = pointer;
                        aim = center_of(&placed, key);
                        assert!(aim.is_some(), "the button {key:?} is on the screen");
                    }
                    if t >= begin && t < begin + 0.6 {
                        if let Some(to) = aim {
                            let k = ease((t - begin) / 0.55);
                            pointer =
                                point(from.x + (to.x - from.x) * k, from.y + (to.y - from.y) * k);
                        }
                    }
                }
                let over = action_at(&placed, pointer);
                let mut fired = tracker.pointer_moved(over, now_ms, false);
                if once(t, down1) || once(t, down2) {
                    fired.extend(tracker.mouse_down(over, now_ms, |_| true));
                }
                if once(t, up1) || once(t, up2) {
                    fired.extend(tracker.mouse_up(over, now_ms));
                }
                for event in fired {
                    events.push(format!("{t:.2}s {event:?}"));
                    match event {
                        ButtonEvent::Released(ActionKey::Walk) => {
                            assert!(state.run_feature_action(ActionKey::Walk));
                            step = Some((t, None));
                            reframe = Some((window.0, t));
                            walked = state.follow.map(|follow| (follow.way, t));
                        }
                        ButtonEvent::Released(ActionKey::Next) => {
                            let before = state.follow.map(|follow| follow.stop);
                            assert!(state.step(1));
                            step = Some((t, before));
                        }
                        _ => {}
                    }
                }
                let following = state.follow.is_some();
                let room = if following { narrow } else { window };
                let mode = ModeNow {
                    selected: None,
                    by_feature: state.by_feature,
                    follow: state.follow.zip(step).map(|(follow, (since, came_from))| {
                        (follow.way, follow.stop, t - since, came_from)
                    }),
                    reframe: reframe
                        .map(|(from, since)| (from, (t - since) / glide))
                        .filter(|(_, share)| *share < 1.0),
                    next_request: false,
                    found: None,
                    walk_view: walked.map(|(at, since)| {
                        (
                            at,
                            state.follow.map_or(0, |follow| follow.stop),
                            ease_out_cubic((t - since) / glide),
                        )
                    }),
                    edit: None,
                    hiding: None,
                    closing: None,
                };
                let (scene, words) = mode.scene(&picture);
                let follow = state.memo.borrow().follow();
                let input = FrameInput {
                    scene,
                    words,
                    camera: state.camera_now(),
                    colors: &colors,
                    size: room,
                    t: 30.0 + t,
                    reduce_motion: false,
                    pointer: None,
                    press: None,
                    follow,
                    mode: mode.with(&picture, room.0, false),
                };
                let frame = build_frame(&input, &measure);
                let dt = if i == 0 { 0.0 } else { 1.0 / FPS };
                state.memo.borrow_mut().take_dt(
                    frame.view,
                    frame.hits.clone(),
                    frame.notes.clone(),
                    point(0.0, 0.0),
                    false,
                    room,
                    dt,
                );
                let mut ops = frame.ops.clone();
                let actions = take_actions(&mut ops);
                let (extra, now_placed) = variant_svg(
                    variant,
                    &actions,
                    &|key| tracker.look(key, now_ms, false),
                    &colors,
                    &measure,
                    Some(pointer),
                );
                placed = now_placed;
                let mut svg = to_svg(&ops, window.0, window.1, colors.canvas, &fonts);
                if let Some(following) = input.mode.following {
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
                // The pointer is a hand over a button and only there.
                let cursor = if over.is_some() {
                    "M-1 -1 C-1 -3 1 -3 1 -1 L1 6 L1 4 C1 2.5 3.5 2.5 3.5 4 L3.5 5 C3.5 3.5 6 3.5 6 5 L6 6 C6 4.6 8.5 4.6 8.5 6 L8.5 14 C8.5 17.5 6.5 19.5 3.5 19.5 L1 19.5 C-1.5 19.5 -2.6 18 -3.6 16 L-6.5 10.5 C-7.2 9 -5.6 8.2 -4.6 9.2 L-1 12.5 Z"
                } else {
                    "M0 0 L0 17 L4.5 13 L8 20.5 L10.6 19.4 L7.2 12 L12.5 12 Z"
                };
                let arrow = format!(
                    "<g transform=\"translate({:.1} {:.1}) scale(1.1)\"><path d=\"{cursor}\" fill=\"#ffffff\" stroke=\"#000000\" stroke-width=\"1.2\" stroke-linejoin=\"round\"/></g>\n",
                    pointer.x, pointer.y
                );
                let end = svg.rfind("</svg>").unwrap();
                svg.insert_str(end, &format!("{extra}{arrow}"));
                std::fs::write(frames_dir.join(format!("f{i:04}.svg")), svg).unwrap();
                let _ = px(0.0);
            }
            std::fs::write(frames_dir.join("events.txt"), events.join("\n")).unwrap();
        }
    }
}
