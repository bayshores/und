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

use crate::canvas::draw::button::{ButtonDrawing, RoundShape};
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
        DrawOp::StyledLine {
            text,
            runs,
            at,
            size,
            line_height,
            weight,
            mono,
            ..
        } => {
            let family = if *mono { "'JetBrains Mono'" } else { "B612" };
            let bold = if *weight == FontWeight::BOLD {
                700
            } else {
                400
            };
            let _ = write!(
                svg,
                "<text x=\"{:.2}\" y=\"{:.2}\" font-family=\"{family}\" font-size=\"{size}\" font-weight=\"{bold}\" dominant-baseline=\"central\" xml:space=\"preserve\">",
                at.x,
                at.y + line_height / 2.0,
            );
            let mut offset = 0usize;
            for &(len, color) in runs {
                let end = (offset + len).min(text.len());
                if offset < end && text.is_char_boundary(offset) && text.is_char_boundary(end) {
                    let _ = write!(
                        svg,
                        "<tspan fill=\"{}\">{}</tspan>",
                        css(color),
                        escape(&text[offset..end])
                    );
                }
                offset = end;
            }
            svg.push_str("</text>\n");
        }
        DrawOp::Button { drawing, .. } => write_button(svg, drawing),
        DrawOp::Image {
            bounds,
            radius,
            alpha,
            image,
            ..
        } => {
            if *alpha <= 0.0 {
                return;
            }
            let n = svg.len();
            let clip_id = format!("img{n}");
            let b64 = encode_base64(image.png_bytes());
            let _ = writeln!(
                svg,
                "<defs><clipPath id=\"{clip_id}\"><rect x=\"{:.2}\" y=\"{:.2}\" width=\"{:.2}\" height=\"{:.2}\" rx=\"{:.2}\"/></clipPath></defs>\n\
                 <image x=\"{:.2}\" y=\"{:.2}\" width=\"{:.2}\" height=\"{:.2}\" href=\"data:image/png;base64,{b64}\" preserveAspectRatio=\"none\" clip-path=\"url(#{clip_id})\" opacity=\"{:.3}\"/>",
                bounds.origin.x,
                bounds.origin.y,
                bounds.size.width,
                bounds.size.height,
                radius,
                bounds.origin.x,
                bounds.origin.y,
                bounds.size.width,
                bounds.size.height,
                alpha.clamp(0.0, 1.0),
            );
        }
    }
}

/// Standard RFC 4648 base64 encoder for embedding PNGs in SVG check pictures.
fn encode_base64(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b0 = u32::from(chunk[0]);
        let b1 = u32::from(*chunk.get(1).unwrap_or(&0));
        let b2 = u32::from(*chunk.get(2).unwrap_or(&0));
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((n >> 18) & 0x3f) as usize] as char);
        out.push(TABLE[((n >> 12) & 0x3f) as usize] as char);
        out.push(if chunk.len() > 1 {
            TABLE[((n >> 6) & 0x3f) as usize] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            TABLE[(n & 0x3f) as usize] as char
        } else {
            '='
        });
    }
    out
}

/// A rounded shape with a vertical gradient, as SVG: a button's body.
fn write_round(svg: &mut String, shape: &RoundShape, id: &str) {
    if shape.top.a <= 0.0 && shape.bottom.a <= 0.0 {
        return;
    }
    let b = shape.bounds;
    let _ = writeln!(
        svg,
        "<defs><linearGradient id=\"{id}\" x1=\"0\" y1=\"0\" x2=\"0\" y2=\"1\"><stop offset=\"0\" stop-color=\"{}\"/><stop offset=\"1\" stop-color=\"{}\"/></linearGradient></defs>\n<rect x=\"{:.2}\" y=\"{:.2}\" width=\"{:.2}\" height=\"{:.2}\" rx=\"{:.2}\" fill=\"url(#{id})\"/>",
        css(shape.top),
        css(shape.bottom),
        b.origin.x,
        b.origin.y,
        b.size.width,
        b.size.height,
        shape.radius
    );
}

/// A button as SVG: the same shapes the painter hands to GPUI.
fn write_button(svg: &mut String, drawing: &ButtonDrawing) {
    // One gradient name for each button on the page.
    let n = svg.len();
    write_round(svg, &drawing.face, &format!("bf{n}"));
    for (i, shape) in drawing.glow.iter().enumerate() {
        write_round(svg, shape, &format!("bg{n}{i}"));
    }
    for (piece, color) in drawing.rim.iter().chain(&drawing.glints) {
        let _ = writeln!(
            svg,
            "<polygon points=\"{}\" fill=\"{}\"/>",
            points(piece),
            css(*color)
        );
    }
    for piece in &drawing.marks {
        let _ = writeln!(
            svg,
            "<polygon points=\"{}\" fill=\"{}\"/>",
            points(piece),
            css(drawing.ink)
        );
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

/// Locates `rsvg-convert` on `PATH` or standard Homebrew/system locations so
/// SVG QA frames can be auto-rasterized into PNGs without opening a browser.
pub fn find_rsvg_convert() -> Option<PathBuf> {
    if let Ok(path_var) = std::env::var("PATH") {
        for dir in std::env::split_paths(&path_var) {
            let candidate = dir.join("rsvg-convert");
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    for fallback in [
        "/opt/homebrew/bin/rsvg-convert",
        "/usr/local/bin/rsvg-convert",
        "/usr/bin/rsvg-convert",
    ] {
        let path = PathBuf::from(fallback);
        if path.is_file() {
            return Some(path);
        }
    }
    None
}

/// Writes `<dir>/<stem>.svg` and, when `rsvg-convert` is installed, also
/// rasterizes `<dir>/<stem>.png` directly for headless visual inspection.
pub fn write_svg_and_png(dir: &Path, stem: &str, svg: &str) -> (PathBuf, Option<PathBuf>) {
    std::fs::create_dir_all(dir).expect("create QA SVG output directory");
    let svg_path = dir.join(format!("{stem}.svg"));
    std::fs::write(&svg_path, svg).expect("write QA SVG");
    let png_path = find_rsvg_convert().and_then(|tool| {
        let out = dir.join(format!("{stem}.png"));
        let ok = std::process::Command::new(tool)
            .arg("-o")
            .arg(&out)
            .arg(&svg_path)
            .status()
            .is_ok_and(|s| s.success());
        ok.then_some(out)
    });
    (svg_path, png_path)
}

/// Builds standalone Liquid Glass specimen drawing commands for `theme`.
///
/// Renders rest, main, hovered/lit, pressed/sunk, and disabled glass capsules,
/// round icon buttons, and a recessed tray card preview. Integrator can extend
/// this sheet with `views/glass.rs` compact 34px/32px/26px primitives once merged.
pub fn glass_specimen_ops(theme: &crate::theme::ThemeTokens, measure: &dyn Measure) -> Vec<DrawOp> {
    use gpui::{point, size, Bounds};

    use crate::anim::button::ButtonBeat;
    use crate::canvas::draw::button::{
        button_drawing, button_drawing_with_height, pill_ink_for, ButtonColors, ButtonLight,
        ButtonSpec, HEIGHT, WORDS_PAD, WORDS_SIZE,
    };
    use crate::canvas::draw::marks::MarkId;
    use crate::canvas::parts_frame::{color, Thing};

    let colors = ButtonColors::of(
        color(theme.canvas_bg),
        color(theme.text_primary),
        color(theme.text_secondary),
        theme.mode,
    );
    let mut ops = Vec::new();

    // Section title
    ops.push(DrawOp::Text {
        text: format!("Liquid Glass specimen — {}", theme.name),
        at: point(28.0, 22.0),
        size: 16.0,
        line_height: 22.0,
        color: color(theme.text_primary),
        weight: FontWeight::BOLD,
        mono: false,
        halo: None,
        what: Thing::TopLine,
    });

    // Row 1: Glass text capsules across interaction states
    let states: [(&str, bool, bool, ButtonBeat); 5] = [
        ("Plain", false, true, ButtonBeat::default()),
        ("Primary action", true, true, ButtonBeat::default()),
        (
            "Hovered",
            false,
            true,
            ButtonBeat {
                lit: 1.0,
                ..ButtonBeat::default()
            },
        ),
        (
            "Pressed",
            true,
            true,
            ButtonBeat {
                lit: 1.0,
                sink: 1.0,
                ..ButtonBeat::default()
            },
        ),
        ("Disabled", false, false, ButtonBeat::default()),
    ];
    let mut x = 28.0_f32;
    let row1_y = 84.0_f32;
    for (label, main, can, beat) in states {
        let w = (measure.width(label, WORDS_SIZE, FontWeight::NORMAL, false) + 2.0 * WORDS_PAD)
            .max(HEIGHT);
        let drawing = button_drawing(
            &ButtonSpec {
                left: x,
                middle: row1_y,
                width: w,
                mark: None,
                main,
                can,
                beat,
                reduce_motion: true,
                opacity: 1.0,
                drop_px: 0.0,
                light: ButtonLight::REST,
                stretch: 0.0,
            },
            &colors,
        );
        let ink = drawing.ink;
        let center = drawing.center;
        ops.push(DrawOp::Button {
            drawing: Box::new(drawing),
            what: Thing::TopLine,
        });
        let text_w = measure.width(label, WORDS_SIZE, FontWeight::NORMAL, false);
        ops.push(DrawOp::Text {
            text: label.to_string(),
            at: point(center.x - text_w / 2.0, center.y - WORDS_SIZE * 0.65),
            size: WORDS_SIZE,
            line_height: WORDS_SIZE * 1.3,
            color: ink,
            weight: FontWeight::NORMAL,
            mono: false,
            halo: None,
            what: Thing::TopLine,
        });
        x += w + 12.0;
    }

    // Row 2: Round glass icon buttons + compact Liquid Glass UI pills (34px / 32px / 26px)
    let marks = [MarkId::Back, MarkId::Next, MarkId::Rename, MarkId::Hide];
    let mut mx = 28.0_f32;
    let row2_y = 148.0_f32;
    for (idx, mark) in marks.into_iter().enumerate() {
        let drawing = button_drawing(
            &ButtonSpec {
                left: mx,
                middle: row2_y,
                width: HEIGHT,
                mark: Some(mark),
                main: idx == 2,
                can: true,
                beat: ButtonBeat::default(),
                reduce_motion: true,
                opacity: 1.0,
                drop_px: 0.0,
                light: ButtonLight::REST,
                stretch: 0.0,
            },
            &colors,
        );
        ops.push(DrawOp::Button {
            drawing: Box::new(drawing),
            what: Thing::TopLine,
        });
        mx += HEIGHT + 10.0;
    }

    // Compact 34px / 32px / 26px Liquid Glass pills from `views/glass.rs`.
    let compact_pills = [
        ("Action 34px", 34.0_f32, true, 1.0_f32, 12.5_f32, 14.0_f32),
        (
            "Toolbar 32px",
            32.0_f32,
            false,
            0.56_f32,
            12.5_f32,
            12.0_f32,
        ),
        ("Switch 26px", 26.0_f32, true, 0.96_f32, 12.0_f32, 10.0_f32),
    ];
    let mut cx_pill = mx + 14.0;
    for (label, pill_h, main, rim_scale, font_sz, pad_x) in compact_pills {
        let tw = measure.width(label, font_sz, FontWeight::NORMAL, false);
        let w = (tw + pad_x * 2.0).max(pill_h);
        let drawing = button_drawing_with_height(
            &ButtonSpec {
                left: cx_pill,
                middle: row2_y,
                width: w,
                mark: None,
                main,
                can: true,
                beat: ButtonBeat::default(),
                reduce_motion: true,
                opacity: 1.0,
                drop_px: 0.0,
                light: ButtonLight::REST,
                stretch: 0.0,
            },
            pill_h,
            rim_scale,
            &colors,
        );
        ops.push(DrawOp::Button {
            drawing: Box::new(drawing),
            what: Thing::TopLine,
        });
        ops.push(DrawOp::Text {
            text: label.to_string(),
            at: point(cx_pill + (w - tw) * 0.5, row2_y - font_sz * 0.65),
            size: font_sz,
            line_height: font_sz * 1.3,
            color: pill_ink_for(&colors, main, true, 0.0),
            weight: if main {
                FontWeight::BOLD
            } else {
                FontWeight::NORMAL
            },
            mono: false,
            halo: None,
            what: Thing::TopLine,
        });
        cx_pill += w + 10.0;
    }

    // Row 3: Recessed tray card + code well preview
    ops.push(DrawOp::Rect {
        bounds: Bounds::new(point(28.0, 194.0), size(704.0, 96.0)),
        radius: 12.0,
        fill: color(theme.surface_sheet).opacity(0.92),
        border: Some(color(theme.text_primary).opacity(0.14)),
        what: Thing::TopLine,
    });
    ops.push(DrawOp::Rect {
        bounds: Bounds::new(point(42.0, 210.0), size(676.0, 64.0)),
        radius: 8.0,
        fill: color(theme.canvas_bg).opacity(0.65),
        border: Some(color(theme.text_primary).opacity(0.08)),
        what: Thing::TopLine,
    });
    ops.push(DrawOp::Rect {
        bounds: Bounds::new(point(42.0, 210.0), size(3.0, 64.0)),
        radius: 1.5,
        fill: color(theme.accent_primary),
        border: None,
        what: Thing::TopLine,
    });
    ops.push(DrawOp::Text {
        text: "export function createScan(video: File): Promise<Scan>".to_string(),
        at: point(58.0, 232.0),
        size: 13.0,
        line_height: 18.0,
        color: color(theme.text_primary),
        weight: FontWeight::NORMAL,
        mono: true,
        halo: None,
        what: Thing::TopLine,
    });

    ops
}

/// Renders the standalone Liquid Glass specimen sheet as an SVG document.
pub fn render_glass_specimen(
    theme: &crate::theme::ThemeTokens,
    fonts: &Path,
    measure: &FontMeasure,
) -> String {
    let ops = glass_specimen_ops(theme, measure);
    to_svg(
        &ops,
        760.0,
        320.0,
        crate::canvas::parts_frame::color(theme.canvas_bg),
        fonts,
    )
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    #[test]
    fn glass_specimen_renders_for_dark_and_light_themes() {
        let fonts = super::fonts_folder();
        let measure = super::FontMeasure::new(&fonts);
        for theme in [
            crate::theme::ThemeTokens::static_noir(),
            crate::theme::ThemeTokens::coastal_linen(),
        ] {
            let svg = super::render_glass_specimen(&theme, &fonts, &measure);
            assert!(
                svg.starts_with("<svg"),
                "expected valid SVG for {}",
                theme.name
            );
            assert!(
                svg.contains("Primary action") && svg.contains("createScan"),
                "expected specimen labels for {}",
                theme.name
            );
        }
    }

    use und_core::store::Store;
    use und_core::view::GraphIndex;
    use und_core::{scan, ScanOptions};

    use super::*;
    use crate::canvas::parts::PartsPicture;
    use crate::canvas::parts_buttons::Glass;
    use crate::canvas::parts_follow::Following;
    use crate::canvas::parts_frame::{
        build_frame, ActionKey, FrameInput, Names, PartsColors, PartsMode, Target, FIRST_CAMERA,
    };
    use crate::canvas::stack::StackCamera;
    use crate::theme::ThemeTokens;

    /// The agent explains the project (boards B1 and B2), drawn by the
    /// app's own state and frame code at 30 frames a second into
    /// `UND_PARTS_OUT/explain-frames`, with a still of each state in
    /// `UND_PARTS_OUT/explain-stills`: the offer, Enter, the dim picture
    /// with light on the bridges, the features filling in one by one while
    /// the tokens count up, the finished picture; then a second short part
    /// where the agent fails. The run is played from the job's events at
    /// set times, so the clip is the same each time; the error sentence is
    /// the one a failing fake agent really gets.
    #[test]
    #[ignore]
    fn parts_svg_writes_the_explain_clip() {
        use crate::canvas::parts::{sample, PartsState};
        use crate::canvas::parts_explain::{fake, ExplainRun, Step};

        let Ok(out) = std::env::var("UND_PARTS_OUT") else {
            eprintln!("UND_PARTS_OUT is not set: nothing to write");
            return;
        };
        let frames_dir = PathBuf::from(&out).join("explain-frames");
        let stills = PathBuf::from(&out).join("explain-stills");
        for dir in [&frames_dir, &stills] {
            let _ = std::fs::remove_dir_all(dir);
            std::fs::create_dir_all(dir).unwrap();
        }
        let theme = ThemeTokens::static_noir();
        let colors = PartsColors::of(&theme);
        let fonts = fonts_folder();
        let measure = FontMeasure::new(&fonts);
        let window = (1424.0_f32, 838.0_f32);
        const FPS: f32 = 30.0;
        let repository = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
        let answers = repository.join("crates/core/tests/explain");
        let claude = und_core::agents::AgentCommand::Known {
            agent: und_core::agents::known("claude").expect("a known agent"),
            path: PathBuf::from("/opt/claude"),
        };

        let draw = |state: &PartsState,
                    t: f32,
                    press: Option<(ActionKey, f32)>,
                    size: (f32, f32)|
         -> String {
            let picture = state.picture(state.root().unwrap()).unwrap();
            let mode = state.mode_now();
            let (scene, words) = mode.scene(&picture);
            let input = FrameInput {
                scene,
                words,
                camera: FIRST_CAMERA,
                colors: &colors,
                size,
                t,
                reduce_motion: false,
                pointer: None,
                press: press
                    .map(|(key, at)| (key, t - at))
                    .filter(|(_, since)| (0.0..1.0).contains(since)),
                follow: [None; 3],
                mode: mode.with(&picture, size.0, false),
            };
            let frame = build_frame(&input, &measure);
            to_svg(&frame.ops, size.0, size.1, colors.canvas, &fonts)
        };

        // Part one: the offer, the run, the finished picture.
        let (root, index, picture) = sample::webapp_copy("explain-clip");
        let mut state = PartsState::new();
        state.open(&root, Some(picture));
        let mut run = ExplainRun::offer(&root, None, claude.clone());
        run.agent_name = "Claude Code".into();
        let estimate = run.estimate;
        state.begin_explain(run);
        let enter_at = 6.4_f32;
        let features_at = 9.6_f32;
        let done_at = [12.0_f32, 14.0, 15.8];
        let end_at = 16.6_f32;
        let total = (19.6 * FPS) as usize;
        let used_at = |t: f32| -> usize {
            // About as many tokens as und guessed, spent as the run goes.
            let share = ((t - enter_at) / (end_at - enter_at)).clamp(0.0, 1.0);
            ((estimate as f32 * 0.93 * share) as usize / 10) * 10
        };
        let reread = |state: &mut PartsState| {
            let store = Store::open(&Store::default_path(&root)).unwrap();
            let picture = PartsPicture::from_store(&index, &store, "scan-videos", &root).unwrap();
            state.read_again(&root, Some(picture));
            state.by_feature = Some(true);
        };
        let keys = fake::KEYS;
        let mut press = None;
        // The frame at a time: each moment comes once, whatever the rounding.
        let once = |i: usize, at: f32| i == (at * FPS).round() as usize;
        let shot = |name: &str, state: &PartsState, t: f32, press| {
            std::fs::write(
                stills.join(format!("{name}.svg")),
                draw(state, t, press, window),
            )
            .unwrap();
            std::fs::write(
                stills.join(format!("{name}-1100.svg")),
                draw(state, t, press, (1100.0, window.1)),
            )
            .unwrap();
        };
        for i in 0..total {
            let t = i as f32 / FPS;
            if once(i, enter_at) {
                press = Some((ActionKey::Explain, t));
            }
            if once(i, enter_at + 0.12) {
                let run = state.explain.as_mut().unwrap();
                run.step = Step::Running;
            }
            if once(i, features_at) {
                let mut store = Store::open(&Store::default_path(&root)).unwrap();
                let answer = std::fs::read_to_string(answers.join("good.json")).unwrap();
                und_core::explain::apply_features(&mut store, &answer, "Claude Code").unwrap();
                drop(store);
                reread(&mut state);
                let run = state.explain.as_mut().unwrap();
                run.features = Some(keys.iter().map(|k| k.to_string()).collect());
                run.reading = vec![keys[1].to_string(), keys[0].to_string()];
            }
            for (n, at) in done_at.iter().enumerate() {
                if once(i, *at) {
                    let mut store = Store::open(&Store::default_path(&root)).unwrap();
                    let way =
                        std::fs::read_to_string(answers.join(format!("way-{}.json", keys[n])))
                            .unwrap();
                    und_core::explain::apply_way(&mut store, keys[n], &way).unwrap();
                    drop(store);
                    reread(&mut state);
                    let run = state.explain.as_mut().unwrap();
                    run.reading.retain(|k| k != keys[n]);
                    run.done.push(keys[n].to_string());
                    if let Some(next) = keys.get(n + 2) {
                        run.reading.insert(0, next.to_string());
                    }
                }
            }
            if once(i, end_at) {
                state.explain = None;
                state.show_by_feature();
            }
            if let Some(run) = state
                .explain
                .as_mut()
                .filter(|run| run.step == Step::Running)
            {
                run.used = used_at(t);
            }
            let svg = draw(&state, t, press, window);
            std::fs::write(frames_dir.join(format!("f{i:04}.svg")), &svg).unwrap();
            for (name, at) in [
                ("1-offer", enter_at - 0.4),
                ("2-waiting", features_at - 0.4),
                ("3-reading", done_at[0] + 0.8),
                ("4-reading-later", done_at[1] + 0.8),
                ("5-done", end_at + 2.0),
            ] {
                if once(i, at) {
                    shot(name, &state, t, press);
                }
            }
        }
        let _ = std::fs::remove_dir_all(&root);

        // Part two: the agent fails. Its sentence is the one a failing fake
        // agent gets, with the clip's agent named in it.
        let (root, index, picture) = sample::webapp_copy("explain-clip-fails");
        let folder = root.with_extension("agent");
        let failing = fake::agent(&folder, &[fake::Step::Fail], &[]);
        let mut probe = ExplainRun::offer(&root, None, failing);
        assert!(probe.start());
        let why = loop {
            probe.poll();
            if let Step::Failed(why) = &probe.step {
                // The same sentence, about the agent of the clip.
                break why.replacen(&probe.agent_name, "Claude Code", 1);
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        };
        let mut state = PartsState::new();
        state.open(&root, Some(picture));
        let mut run = ExplainRun::offer(&root, None, claude);
        run.agent_name = "Claude Code".into();
        state.begin_explain(run);
        let _ = index;
        let enter_at = 5.6_f32;
        let fail_at = 7.8_f32;
        let total_two = (10.6 * FPS) as usize;
        let mut press = None;
        for i in 0..total_two {
            let t = i as f32 / FPS;
            if once(i, enter_at) {
                press = Some((ActionKey::Explain, t));
            }
            if once(i, enter_at + 0.12) {
                state.explain.as_mut().unwrap().step = Step::Running;
            }
            if let Some(run) = state
                .explain
                .as_mut()
                .filter(|run| run.step == Step::Running)
            {
                run.used = (((t - enter_at) * 160.0).max(0.0) as usize / 10) * 10;
            }
            if once(i, fail_at) {
                state.explain.as_mut().unwrap().step = Step::Failed(why.clone());
            }
            // The clip goes on from part one's last frame, with the
            // picture's arrival seen again.
            let svg = draw(&state, t, press, window);
            std::fs::write(frames_dir.join(format!("f{:04}.svg", total + i)), &svg).unwrap();
            if once(i, fail_at + 1.6) {
                shot("6-failed", &state, t, press);
            }
        }
        let _ = std::fs::remove_dir_all(&root);
        let _ = std::fs::remove_dir_all(&folder);
    }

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
            Some(_) => window,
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
                foreign: false,
                fresh_asked: false,
                from_folder: None,
                selected: None,
                following: following(moment),
                walk_changed: None,
                fit_width: None,
                bare: false,
                next_request: false,
                prev_request: false,
                found: None,
                explained: None,
                walk: None,
                exact_back: false,
                offer_back: false,
                walk_view: None,
                run: None,
                edit: None,
                hiding: None,
                hid: None,
                closing: None,
                held_fit: None,
                commands: None,
                buttons: &[],
                hover_feature: None,
                now_ms: 0,
                hover_morph: None,
                pointed_inert: false,
                glass: Glass::default(),
                file_key: None,
                tray: Default::default(),
                ..Default::default()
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

            let svg = to_svg(&frame.ops, window.0, window.1, colors.canvas, &fonts);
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
            let room = window;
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
            let svg = to_svg(&frame.ops, window.0, window.1, colors.canvas, &fonts);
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
                let room = window;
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
                let svg = to_svg(&frame.ops, window.0, window.1, colors.canvas, &fonts);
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
        let narrow = window;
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
                run: None,
                selected: None,
                by_feature: state.by_feature,
                follow: state.follow.zip(step).map(|(follow, (since, came_from))| {
                    (follow.way, follow.stop, t - since, came_from)
                }),
                follow_scroll: 0,
                lesson_way: None,
                change_way: None,
                file_key: None,
                walk_changed: None,
                reframe: reframe
                    .map(|(from, since)| (from, (t - since) / glide))
                    .filter(|(_, share)| *share < 1.0),
                next_request: false,
                prev_request: false,
                in_sequence: false,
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
                hid: None,
                closing: None,
                lift_times: (None, None),
                held: None,
                carrying: false,
                buttons: Vec::new(),
                hover_feature: None,
                hover_morph: None,
                pointed_inert: false,
                glass: Glass::default(),
                offer_back: false,
                fresh_asked: false,
                tray: (None, None),
                block_code: None,
                ..Default::default()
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
        let narrow = window;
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
                run: None,
                selected: None,
                by_feature: state.by_feature,
                follow: state.follow.zip(step).map(|(follow, (since, came_from))| {
                    (follow.way, follow.stop, t - since, came_from)
                }),
                follow_scroll: 0,
                lesson_way: None,
                change_way: None,
                file_key: None,
                walk_changed: None,
                reframe: reframe
                    .map(|(from, since)| (from, (t - since) / glide))
                    .filter(|(_, share)| *share < 1.0),
                next_request: false,
                prev_request: false,
                in_sequence: false,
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
                hid: None,
                closing: None,
                lift_times: (None, None),
                held: None,
                carrying: false,
                buttons: Vec::new(),
                hover_feature: None,
                hover_morph: None,
                pointed_inert: false,
                glass: Glass::default(),
                offer_back: false,
                fresh_asked: false,
                tray: (None, None),
                block_code: None,
                ..Default::default()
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
            let svg = to_svg(&frame.ops, window.0, window.1, colors.canvas, &fonts);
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
        let narrow = window;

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

        // When following began and when it ended, for the code tray.
        let mut began: Option<f32> = None;
        let mut left: Option<(crate::canvas::parts::WayAt, usize, f32)> = None;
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

            // 2. The keys: Enter follows the first request when its
            // button is down, the right arrow walks on, Esc leaves.
            if once(t, enter_at) {
                state.key_down(ActionKey::Main);
                press = Some((ActionKey::Main, enter_at));
                track.ask(t, crate::sound::Request::Play(ActionKey::Main.sound()));
            }
            if once(t, follow_at) {
                let first = picture.first_way().expect("a way");
                assert!(state.start_following(first));
                began = Some(t);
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
                left = state.follow.map(|follow| (follow.way, follow.stop, t));
                state.leave(false);
                track.ask(t, crate::sound::Request::Play(crate::sound::Moment::View));
                step = None;
                reframe = Some((narrow.0, t));
            }
            let following = state.follow.is_some();
            let room = if following { narrow } else { window };
            let mode = ModeNow {
                run: None,
                selected: None,
                by_feature: None,
                follow: state.follow.zip(step).map(|(follow, (since, came_from))| {
                    (follow.way, follow.stop, t - since, came_from)
                }),
                follow_scroll: 0,
                lesson_way: None,
                change_way: None,
                file_key: None,
                walk_changed: None,
                reframe: reframe
                    .map(|(from, since)| (from, (t - since) / glide))
                    .filter(|(_, share)| *share < 1.0),
                next_request: false,
                prev_request: false,
                in_sequence: false,
                found: None,
                walk_view: None,
                edit: None,
                hiding: None,
                hid: None,
                closing: None,
                lift_times: (None, None),
                held: None,
                carrying: false,
                buttons: Vec::new(),
                hover_feature: None,
                hover_morph: None,
                pointed_inert: false,
                glass: Glass::default(),
                offer_back: false,
                fresh_asked: false,
                tray: (
                    began.filter(|_| following).map(|at| t - at),
                    left.map(|(way, stop, at)| (way, stop, t - at))
                        .filter(|(_, _, since)| *since < 1.0),
                ),
                block_code: None,
                ..Default::default()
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

    /// The buttons of the real app at real speed, for the clip the owner
    /// sees: the picture's state, frame code and button timing run on the
    /// wall clock, with a scripted pointer. Writes one SVG for each frame
    /// into `UND_BUTTONS_OUT/frames` and `times.txt` (the seconds each
    /// frame was made at). The picture of a web app and a server shows the
    /// main button pointed at and pressed, a walk along a request with a
    /// back button that cannot be pressed at the first stop, and the
    /// picture of a command-line tool the same.
    #[test]
    #[ignore]
    fn buttons_svg_writes_the_clip() {
        use crate::canvas::parts::{PartsClick, PartsState, PRESS_DOWN};
        use crate::canvas::parts_commands::tests::{folder, picture_of};
        use crate::canvas::parts_frame::{build_frame, ActionKey, FrameInput, Target};
        use gpui::{point, px};
        use std::time::Duration;
        use und_core::layout_parts::PartsItem;

        let Ok(out) = std::env::var("UND_BUTTONS_OUT") else {
            eprintln!("UND_BUTTONS_OUT is not set: nothing to write");
            return;
        };
        let out = PathBuf::from(out);
        let frames_dir = out.join("frames");
        let _ = std::fs::remove_dir_all(&frames_dir);
        std::fs::create_dir_all(&frames_dir).unwrap();
        let theme = ThemeTokens::static_noir();
        let colors = PartsColors::of(&theme);
        let fonts = fonts_folder();
        let measure = FontMeasure::new(&fonts);
        let window = (1424.0_f32, 838.0_f32);
        let narrow = window;

        const FPS: f32 = 30.0;

        /// The reel: the wall clock, the frames made, and what the pointer
        /// and the buttons are doing.
        struct Reel<'a> {
            frames_dir: PathBuf,
            began: Instant,
            times: Vec<f32>,
            pending: Option<(ActionKey, Instant)>,
            pointer: Option<Pt>,
            reel: (&'a PartsColors, &'a ThemeTokens, &'a Path, &'a FontMeasure),
            windows: ((f32, f32), (f32, f32)),
        }

        impl Reel<'_> {
            /// The frame of `state` now, at its time on the wall clock.
            fn frame(&mut self, state: &mut PartsState, root: &Path) {
                let (colors, _theme, fonts, measure) = self.reel;
                let (window, narrow) = self.windows;
                let picture = state.picture(root).expect("the picture");
                // The wall clock sets the pace: a frame every 1/30 s.
                let due = self.began + Duration::from_secs_f32(self.times.len() as f32 / FPS);
                if let Some(wait) = due.checked_duration_since(Instant::now()) {
                    std::thread::sleep(wait);
                }
                // An action runs when its button has gone down.
                if let Some((key, at)) = self.pending {
                    if at.elapsed() >= PRESS_DOWN {
                        self.pending = None;
                        run(state, root, key);
                    }
                }
                let t = state.seconds();
                let room = if state.follow.is_some() {
                    narrow
                } else {
                    window
                };
                let mode = state.mode_now();
                let (scene, words) = mode.scene(&picture);
                let follow = state.memo.borrow().follow();
                let input = FrameInput {
                    scene,
                    words,
                    camera: state.camera_now(),
                    colors,
                    size: room,
                    t,
                    reduce_motion: false,
                    pointer: state
                        .pointer_for_frame()
                        .map(|p| point(f32::from(p.x), f32::from(p.y))),
                    press: state.press_now(),
                    follow,
                    mode: mode.with(&picture, room.0, false),
                };
                let frame = build_frame(&input, measure);
                {
                    let mut memo = state.memo.borrow_mut();
                    memo.cannot = frame.cannot.clone();
                    memo.hover_hull = frame.hover_hull;
                    memo.take_dt(
                        frame.view,
                        frame.hits.clone(),
                        frame.notes.clone(),
                        point(0.0, 0.0),
                        false,
                        room,
                        1.0 / FPS,
                    );
                }
                let mut svg = to_svg(&frame.ops, window.0, window.1, colors.canvas, fonts);
                if let Some(p) = self.pointer {
                    let hand = state.over_button();
                    let glyph = if hand {
                        "<path d=\"M5 0 C6.2 0 7 .9 7 2 L7 9.2 L7.8 9.2 C8.6 8.7 9.8 9 10 10 L11 10 C11.8 9.7 13 10.1 13.1 11.1 L14 11.1 C14.8 10.8 16 11.2 16 12.2 L16 17 C16 20 14.2 22.6 11.6 22.6 L7.6 22.6 C5.8 22.6 4.6 21.7 3.6 20.3 L.4 14.9 C-.2 13.9 1 12.7 2 13.5 L3.2 14.6 L3.2 2 C3.2 .9 4 0 5 0 Z\" fill=\"#ffffff\" stroke=\"#000000\" stroke-width=\"1.2\" stroke-linejoin=\"round\"/>"
                    } else {
                        "<path d=\"M0 0 L0 17 L4.5 13 L8 20.5 L10.6 19.4 L7.2 12 L12.5 12 Z\" fill=\"#ffffff\" stroke=\"#000000\" stroke-width=\"1.2\" stroke-linejoin=\"round\"/>"
                    };
                    let shift = if hand { -5.0 } else { 0.0 };
                    let end = svg.rfind("</svg>").unwrap();
                    svg.insert_str(
                        end,
                        &format!(
                            "<g transform=\"translate({} {})\">{glyph}</g>\n",
                            p.x + shift,
                            p.y
                        ),
                    );
                }
                let n = self.times.len();
                std::fs::write(self.frames_dir.join(format!("f{n:05}.svg")), svg).unwrap();
                self.times.push(self.began.elapsed().as_secs_f32());
            }

            /// Frames for `secs` seconds.
            fn hold(&mut self, state: &mut PartsState, root: &Path, secs: f32) {
                for _ in 0..(secs * FPS).round() as usize {
                    self.frame(state, root);
                }
            }

            /// The pointer glides to `to` in `secs` seconds, eased.
            fn glide(&mut self, state: &mut PartsState, root: &Path, to: Pt, secs: f32) {
                let from = self.pointer.unwrap_or(point(to.x - 160.0, to.y + 90.0));
                let count = (secs * FPS).round().max(1.0) as usize;
                for i in 1..=count {
                    let a = i as f32 / count as f32;
                    let k = a * a * (3.0 - 2.0 * a);
                    let at = point(from.x + (to.x - from.x) * k, from.y + (to.y - from.y) * k);
                    self.pointer = Some(at);
                    state.pointer_moved(point(px(at.x), px(at.y)), false);
                    self.frame(state, root);
                }
            }

            /// Frames until the button of `key` has arrived (and can be
            /// clicked), then a moment more.
            fn until(&mut self, state: &mut PartsState, root: &Path, key: ActionKey) {
                for _ in 0..600 {
                    if self.centre(state, key).is_some() {
                        break;
                    }
                    self.frame(state, root);
                }
                assert!(self.centre(state, key).is_some(), "{key:?} never arrived");
                self.hold(state, root, 0.7);
            }

            /// The middle of the target in the last frame.
            fn centre_of(&self, state: &PartsState, target: Target) -> Option<Pt> {
                let memo = state.memo.borrow();
                let hit = memo.hits.iter().find(|hit| hit.target == target)?;
                Some(point(
                    hit.area.origin.x + hit.area.size.width / 2.0,
                    hit.area.origin.y + hit.area.size.height / 2.0,
                ))
            }

            /// A block of the picture on screen, near the middle: where
            /// to point at it, and which it is.
            fn block_near_middle(
                &self,
                state: &PartsState,
                scene: &und_core::layout_parts::PartsScene,
                window: (f32, f32),
            ) -> (Pt, Target) {
                for r in 0..60 {
                    for k in 0..36 {
                        let a = k as f32 * std::f32::consts::TAU / 36.0;
                        let p: Pt = point(
                            window.0 * 0.5 + a.cos() * r as f32 * 8.0,
                            window.1 * 0.5 + a.sin() * r as f32 * 8.0,
                        );
                        let view = state.memo.borrow().view;
                        if let Some(PartsItem::Block(at)) =
                            view.and_then(|view| view.item_at(scene, p))
                        {
                            return (p, Target::Block(at));
                        }
                    }
                }
                panic!("a block on screen");
            }

            /// The middle of the button of `key` in the last frame.
            fn centre(&self, state: &PartsState, key: ActionKey) -> Option<Pt> {
                let memo = state.memo.borrow();
                let hit = memo
                    .hits
                    .iter()
                    .find(|hit| hit.target == Target::Key(key))?;
                Some(point(
                    hit.area.origin.x + hit.area.size.width / 2.0,
                    hit.area.origin.y + hit.area.size.height / 2.0,
                ))
            }

            /// The mouse button goes down on the pointer, stays `down`
            /// seconds and comes up: a click, as `parts_released` and
            /// `press_action` handle it.
            fn click(&mut self, state: &mut PartsState, root: &Path, down: f32) {
                let at = self.pointer.expect("a pointer");
                let place = point(px(at.x), px(at.y));
                state.press_at(place);
                self.hold(state, root, down);
                match state.release(place) {
                    PartsClick::Target(Some(Target::Key(key))) => {
                        if !state.can_press(key) {
                            state.button_cannot(key);
                        } else if matches!(key, ActionKey::Next | ActionKey::Back) {
                            state.key_down(key);
                            run(state, root, key);
                        } else if state.key_down(key) {
                            self.pending = Some((key, Instant::now()));
                        }
                    }
                    PartsClick::Target(Some(Target::Bridge(bridge))) => {
                        // One click on a bridge: what happens along it.
                        state.start_following(bridge);
                    }
                    PartsClick::Target(target) => {
                        state.click_feature(target);
                    }
                    PartsClick::Drag => {}
                }
            }
        }

        /// What a button's action does, as `run_action` does it.
        fn run(state: &mut PartsState, root: &Path, key: ActionKey) {
            match key {
                ActionKey::Main | ActionKey::FollowCommand => {
                    let first = state.picture(root).and_then(|p| p.first_way());
                    if let Some(bridge) = first {
                        state.start_following(bridge);
                    }
                }
                ActionKey::FollowThis => {
                    if let Some(Target::Bridge(bridge)) = state.selected {
                        state.start_following(bridge);
                    }
                }
                ActionKey::Next => {
                    state.step(1);
                }
                ActionKey::Back => {
                    state.step(-1);
                }
                _ => {}
            }
        }

        let mut reel = Reel {
            frames_dir: frames_dir.clone(),
            began: Instant::now(),
            times: Vec::new(),
            pending: None,
            pointer: None,
            reel: (&colors, &theme, &fonts, &measure),
            windows: (window, narrow),
        };

        // The picture of a web app and a server (or of a command-line
        // tool): the main button pointed at and pressed, then a walk
        // (back at the first stop cannot be pressed, then next, next,
        // back); on the first, a chosen block with its code button beside
        // it.
        let play = |reel: &mut Reel,
                    root: &Path,
                    picture: PartsPicture,
                    other: Option<ActionKey>,
                    block: bool| {
            let mut state = PartsState::new();
            state.open(root, Some(picture));
            let main = |reel: &Reel, state: &PartsState| {
                reel.centre(state, ActionKey::Main)
                    .or_else(|| reel.centre(state, ActionKey::FollowCommand))
                    .expect("a main button")
            };
            reel.pointer = None;
            // The picture builds, and its buttons arrive after it.
            let first = if other.is_some() {
                ActionKey::FollowCommand
            } else {
                ActionKey::Main
            };
            reel.until(&mut state, root, first);
            if let Some(other) = other {
                let at = reel.centre(&state, other).expect("the other button");
                reel.glide(&mut state, root, at, 0.7);
                reel.hold(&mut state, root, 0.9);
            }
            let at = main(reel, &state);
            reel.glide(&mut state, root, at, 0.7);
            reel.hold(&mut state, root, 1.0);
            // Away from it and back: the light goes and comes.
            reel.glide(&mut state, root, point(at.x - 140.0, at.y - 110.0), 0.5);
            reel.hold(&mut state, root, 0.3);
            let at = main(reel, &state);
            reel.glide(&mut state, root, at, 0.4);
            reel.hold(&mut state, root, 0.4);
            reel.click(&mut state, root, 0.3);
            reel.hold(&mut state, root, 1.8);
            // The walk.
            let at = reel.centre(&state, ActionKey::Back).expect("back");
            reel.glide(&mut state, root, at, 0.6);
            reel.hold(&mut state, root, 0.5);
            reel.click(&mut state, root, 0.2);
            reel.hold(&mut state, root, 0.9);
            for key in [ActionKey::Next, ActionKey::Next, ActionKey::Back] {
                let at = reel.centre(&state, key).expect("a step button");
                reel.glide(&mut state, root, at, 0.5);
                reel.hold(&mut state, root, 0.4);
                reel.click(&mut state, root, 0.2);
                reel.hold(&mut state, root, 1.0);
            }
            reel.hold(&mut state, root, 0.6);
            if block {
                // Out of the walk, a block chosen with an arrow key: its
                // code button stands beside it.
                state.leave(false);
                reel.pointer = None;
                reel.hold(&mut state, root, 1.4);
                let scene = state.picture(root).expect("the picture").clone();
                let (_, target) = reel.block_near_middle(&state, &scene.scene, window);
                state.selected = Some(target);
                reel.until(&mut state, root, ActionKey::Open);
                let at = reel
                    .centre(&state, ActionKey::Open)
                    .expect("its code button");
                reel.glide(&mut state, root, at, 0.7);
                reel.hold(&mut state, root, 1.0);
                reel.click(&mut state, root, 0.25);
                reel.hold(&mut state, root, 1.0);
                // A chosen bridge: its follow button stands beside its
                // label, and a click follows its request.
                state.selected = Some(Target::Bridge(1));
                reel.until(&mut state, root, ActionKey::FollowThis);
                let at = reel
                    .centre(&state, ActionKey::FollowThis)
                    .expect("its follow button");
                reel.glide(&mut state, root, at, 0.7);
                reel.hold(&mut state, root, 1.0);
                reel.click(&mut state, root, 0.25);
                reel.hold(&mut state, root, 2.0);
            }
        };

        // The picture by feature: a chosen feature has its actions beside
        // its name, a chosen block its action beside the block.
        let features = |reel: &mut Reel, root: &Path, picture: PartsPicture| {
            let mut state = PartsState::new();
            state.open(root, Some(picture));
            assert!(state.show_by_feature(), "the picture by feature");
            reel.pointer = None;
            reel.until(&mut state, root, ActionKey::Walk);
            let name = (0..8)
                .find_map(|g| reel.centre_of(&state, Target::Feature(g)))
                .expect("a feature's name");
            reel.glide(&mut state, root, name, 0.8);
            reel.hold(&mut state, root, 0.5);
            reel.click(&mut state, root, 0.15);
            reel.hold(&mut state, root, 1.0);
            for key in [ActionKey::WalkThis, ActionKey::Rename, ActionKey::Hide] {
                let at = reel.centre(&state, key).expect("a button beside the name");
                reel.glide(&mut state, root, at, 0.6);
                reel.hold(&mut state, root, 0.9);
            }
            // A block of the feature chosen with a click: Move beside it.
            let scene = state.picture(root).expect("the picture").clone();
            let scene = &scene.features.as_ref().expect("features").scene;
            let (at, target) = reel.block_near_middle(&state, scene, window);
            reel.glide(&mut state, root, at, 0.8);
            reel.hold(&mut state, root, 0.4);
            state.click_feature(Some(target));
            reel.hold(&mut state, root, 1.2);
            if let Some(at) = reel.centre(&state, ActionKey::Move) {
                reel.glide(&mut state, root, at, 0.6);
                reel.hold(&mut state, root, 1.2);
            }
        };

        // The glass alive, for the owner: one scene on the picture by
        // feature (`UND_BUTTONS_ALIVE` set): the pointer sweeps over the
        // picture (the light on the buttons turns toward it, the glass and
        // the words float against the picture), rests on a feature's name
        // (its buttons grow out of one drop of glass), leaves (they merge
        // back), and presses "How it works" (it stretches before the walk).
        if std::env::var("UND_BUTTONS_ALIVE").is_ok() {
            let (root, picture) = crate::canvas::parts::sample::explained("buttons-alive", |_| {});
            let mut state = PartsState::new();
            state.open(&root, Some(picture));
            assert!(state.show_by_feature());
            reel.pointer = None;
            reel.until(&mut state, &root, ActionKey::Walk);
            reel.hold(&mut state, &root, 0.4);
            for (x, y, secs) in [
                (180.0, 700.0, 0.9),
                (700.0, 640.0, 1.2),
                (1150.0, 420.0, 1.4),
                (820.0, 150.0, 1.2),
                (250.0, 330.0, 1.4),
            ] {
                reel.glide(&mut state, &root, point(x, y), secs);
            }
            let name = (0..8)
                .find_map(|g| reel.centre_of(&state, Target::Feature(g)))
                .expect("a feature's name");
            reel.glide(&mut state, &root, name, 0.9);
            reel.hold(&mut state, &root, 1.5);
            let rename = reel
                .centre(&state, ActionKey::Rename)
                .expect("rename beside the name");
            reel.glide(&mut state, &root, rename, 0.6);
            reel.hold(&mut state, &root, 0.8);
            reel.glide(&mut state, &root, point(160.0, 640.0), 0.8);
            reel.hold(&mut state, &root, 0.9);
            let walk = reel.centre(&state, ActionKey::Walk).expect("how it works");
            reel.glide(&mut state, &root, walk, 0.8);
            reel.hold(&mut state, &root, 0.6);
            reel.click(&mut state, &root, 0.5);
            reel.hold(&mut state, &root, 1.4);
            let times: String = reel.times.iter().map(|t| format!("{t:.4}\n")).collect();
            std::fs::write(out.join("times.txt"), times).unwrap();
            eprintln!(
                "wrote {} frames in {:.1} s",
                reel.times.len(),
                reel.times.last().copied().unwrap_or(0.0)
            );
            return;
        }

        // The whole of it, for the owner to watch before the merge
        // (`UND_BUTTONS_FINAL` set): the picture of a web app and a server
        // (hover and one click on a bridge, hover on a block, the walk with
        // its back and next), then the picture by feature (hover on a
        // name, rename and hide splitting out and being reached), then a
        // command-line tool.
        if std::env::var("UND_BUTTONS_FINAL").is_ok() {
            let find = |reel: &Reel,
                        state: &PartsState,
                        scene: &und_core::layout_parts::PartsScene,
                        pick: &dyn Fn(&PartsItem) -> bool,
                        from_x: f32|
             -> Pt {
                let view = state.memo.borrow().view.expect("a view");
                let _ = reel;
                for y in (0..window.1 as i32).step_by(4) {
                    for x in (from_x as i32..window.0 as i32).step_by(4) {
                        let at = point(x as f32, y as f32);
                        let hit = state.memo.borrow().hits.iter().any(|hit| {
                            at.x >= hit.area.origin.x
                                && at.x < hit.area.origin.x + hit.area.size.width
                                && at.y >= hit.area.origin.y
                                && at.y < hit.area.origin.y + hit.area.size.height
                        });
                        if !hit && view.item_at(scene, at).is_some_and(|item| pick(&item)) {
                            return at;
                        }
                    }
                }
                panic!("nothing to point at");
            };
            // The picture of a web app and a server.
            let (root, picture) = crate::canvas::parts::sample::picture("buttons-final");
            let mut state = PartsState::new();
            state.open(&root, Some(picture));
            reel.pointer = None;
            reel.until(&mut state, &root, ActionKey::Main);
            let scene = state.picture(&root).unwrap().scene.clone();
            for (x, y, secs) in [
                (200.0, 640.0, 1.0),
                (760.0, 560.0, 1.3),
                (1050.0, 300.0, 1.2),
            ] {
                reel.glide(&mut state, &root, point(x, y), secs);
            }
            // A block: what a click does.
            let block = find(
                &reel,
                &state,
                &scene,
                &|i| matches!(i, PartsItem::Block(_)),
                500.0,
            );
            reel.glide(&mut state, &root, block, 1.0);
            reel.hold(&mut state, &root, 1.6);
            // A bridge: what a click does, and one click does it.
            let bridge = find(
                &reel,
                &state,
                &scene,
                &|i| matches!(i, PartsItem::Bridge(1)),
                500.0,
            );
            reel.glide(&mut state, &root, bridge, 1.0);
            reel.hold(&mut state, &root, 1.6);
            reel.click(&mut state, &root, 0.15);
            reel.hold(&mut state, &root, 2.2);
            // The walk: back cannot be pressed at the first stop.
            let at = reel.centre(&state, ActionKey::Back).expect("back");
            reel.glide(&mut state, &root, at, 0.8);
            reel.hold(&mut state, &root, 0.6);
            reel.click(&mut state, &root, 0.2);
            reel.hold(&mut state, &root, 1.0);
            for key in [ActionKey::Next, ActionKey::Next, ActionKey::Back] {
                let at = reel.centre(&state, key).expect("a step button");
                reel.glide(&mut state, &root, at, 0.7);
                reel.hold(&mut state, &root, 0.5);
                reel.click(&mut state, &root, 0.2);
                reel.hold(&mut state, &root, 1.2);
            }
            // The picture by feature.
            let (root, picture) =
                crate::canvas::parts::sample::explained("buttons-final-features", |_| {});
            let mut state = PartsState::new();
            state.open(&root, Some(picture));
            assert!(state.show_by_feature());
            reel.pointer = None;
            reel.until(&mut state, &root, ActionKey::Walk);
            for (x, y, secs) in [
                (180.0, 700.0, 0.9),
                (800.0, 600.0, 1.2),
                (420.0, 330.0, 1.2),
            ] {
                reel.glide(&mut state, &root, point(x, y), secs);
            }
            let name = (0..8)
                .find_map(|g| reel.centre_of(&state, Target::Feature(g)))
                .expect("a feature's name");
            for _ in 0..2 {
                // Onto the name: the drop grows into two buttons; on to
                // rename, then hide; away, and the buttons merge back.
                reel.glide(&mut state, &root, name, 0.9);
                reel.hold(&mut state, &root, 1.4);
                for key in [ActionKey::Rename, ActionKey::Hide] {
                    let at = reel.centre(&state, key).expect("a button beside the name");
                    reel.glide(&mut state, &root, at, 0.7);
                    reel.hold(&mut state, &root, 0.9);
                    reel.glide(&mut state, &root, name, 0.5);
                }
                reel.glide(&mut state, &root, point(200.0, 620.0), 0.9);
                reel.hold(&mut state, &root, 1.2);
            }
            let walk = reel.centre(&state, ActionKey::Walk).expect("how it works");
            reel.glide(&mut state, &root, walk, 0.8);
            reel.hold(&mut state, &root, 0.6);
            reel.click(&mut state, &root, 0.5);
            reel.hold(&mut state, &root, 1.4);
            // A command-line tool.
            let root = folder("und");
            let picture = picture_of(&root, "und");
            play(
                &mut reel,
                &root,
                picture,
                Some(ActionKey::OtherCommands),
                false,
            );
            let times: String = reel.times.iter().map(|t| format!("{t:.4}\n")).collect();
            std::fs::write(out.join("times.txt"), times).unwrap();
            eprintln!(
                "wrote {} frames in {:.1} s",
                reel.times.len(),
                reel.times.last().copied().unwrap_or(0.0)
            );
            return;
        }

        let (root, picture) = crate::canvas::parts::sample::picture("buttons-clip");
        play(&mut reel, &root, picture, None, true);
        let (root, picture) =
            crate::canvas::parts::sample::explained("buttons-clip-features", |_| {});
        features(&mut reel, &root, picture);
        let root = folder("und");
        let picture = picture_of(&root, "und");
        play(
            &mut reel,
            &root,
            picture,
            Some(ActionKey::OtherCommands),
            false,
        );

        let times: String = reel.times.iter().map(|t| format!("{t:.4}\n")).collect();
        std::fs::write(out.join("times.txt"), times).unwrap();
        eprintln!(
            "wrote {} frames in {:.1} s",
            reel.times.len(),
            reel.times.last().copied().unwrap_or(0.0)
        );
    }

    /// Stills of the buttons for the owner's look at the glass, into
    /// `UND_BUTTONS_OUT/stills`: the picture by feature with a chosen
    /// feature (its buttons beside its name, over the picture), and the
    /// walk's back and next, each at rest and with one button pressed, as
    /// SVG, with `crops.json` naming the boxes to look at. Also times what
    /// the lenses cost a frame.
    #[test]
    #[ignore]
    fn buttons_svg_writes_the_glass_stills() {
        use crate::anim::button::ButtonBeat;
        use crate::canvas::parts::PartsState;
        use crate::canvas::parts_frame::{build_frame, ActionKey, FrameInput, Target};

        let Ok(out) = std::env::var("UND_BUTTONS_OUT") else {
            eprintln!("UND_BUTTONS_OUT is not set: nothing to write");
            return;
        };
        let dir = PathBuf::from(out).join("stills");
        std::fs::create_dir_all(&dir).unwrap();
        let theme = ThemeTokens::static_noir();
        let colors = PartsColors::of(&theme);
        let fonts = fonts_folder();
        let measure = FontMeasure::new(&fonts);
        let window = (1424.0_f32, 838.0_f32);
        let narrow = window;
        let beat = |sink: f32| ButtonBeat {
            lit: 1.0,
            sink,
            cannot_since: None,
        };
        let mut crops = Vec::new();

        let write = |name: &str,
                     state: &PartsState,
                     root: &Path,
                     pressed: Option<(ActionKey, f32)>,
                     crops: &mut Vec<String>,
                     watch: &[ActionKey]| {
            let picture = state.picture(root).unwrap();
            let room = if state.follow.is_some() {
                narrow
            } else {
                window
            };
            let mut mode = state.mode_now();
            mode.buttons = pressed
                .map(|(key, sink)| vec![(key, beat(sink))])
                .unwrap_or_default();
            let (scene, words) = mode.scene(&picture);
            let input = FrameInput {
                scene,
                words,
                camera: state.camera_now(),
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
            let svg = to_svg(&frame.ops, window.0, window.1, colors.canvas, &fonts);
            std::fs::write(dir.join(format!("{name}.svg")), svg).unwrap();
            let mut boxes = Vec::new();
            for hit in &frame.hits {
                if let Target::Key(key) = hit.target {
                    if watch.contains(&key) {
                        boxes.push(hit.area);
                    }
                }
            }
            let (mut x0, mut y0, mut x1, mut y1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
            for b in &boxes {
                x0 = x0.min(b.origin.x);
                y0 = y0.min(b.origin.y);
                x1 = x1.max(b.origin.x + b.size.width);
                y1 = y1.max(b.origin.y + b.size.height);
            }
            crops.push(format!(
                "{{\"name\":\"{name}\",\"x\":{:.0},\"y\":{:.0},\"w\":{:.0},\"h\":{:.0}}}",
                x0 - 40.0,
                y0 - 50.0,
                x1 - x0 + 80.0,
                y1 - y0 + 100.0
            ));
            frame
        };

        // The picture by feature, a feature chosen.
        let (root, picture) =
            crate::canvas::parts::sample::explained("buttons-glass-features", |_| {});
        let mut state = PartsState::new();
        state.open(&root, Some(picture));
        assert!(state.show_by_feature());
        let g = 0;
        assert!(state.click_feature(Some(Target::Feature(g))));
        let row = [ActionKey::WalkThis, ActionKey::Rename, ActionKey::Hide];
        let t = Instant::now();
        let frame = write("feature-rest", &state, &root, None, &mut crops, &row);
        eprintln!(
            "frame {} ms, {} ops",
            t.elapsed().as_millis(),
            frame.ops.len()
        );
        write(
            "feature-pressed",
            &state,
            &root,
            Some((ActionKey::Rename, 1.0)),
            &mut crops,
            &row,
        );
        write(
            "feature-pressed-main",
            &state,
            &root,
            Some((ActionKey::WalkThis, 1.0)),
            &mut crops,
            &row,
        );

        // The plain picture, a block chosen: its code button beside it,
        // over the picture.
        let (root, picture) = crate::canvas::parts::sample::picture("buttons-glass-block");
        let mut state = PartsState::new();
        state.open(&root, Some(picture.clone()));
        let blocks: Vec<_> = picture
            .scene
            .items()
            .into_iter()
            .filter_map(|item| match item {
                und_core::layout_parts::PartsItem::Block(at) => Some(at),
                _ => None,
            })
            .collect();
        state.selected = Some(Target::Block(blocks[blocks.len() / 2]));
        write(
            "block-rest",
            &state,
            &root,
            None,
            &mut crops,
            &[ActionKey::Open],
        );
        write(
            "block-pressed",
            &state,
            &root,
            Some((ActionKey::Open, 1.0)),
            &mut crops,
            &[ActionKey::Open],
        );

        // The walk's back and next.
        let (root, picture) = crate::canvas::parts::sample::picture("buttons-glass-walk");
        let mut state = PartsState::new();
        state.open(&root, Some(picture.clone()));
        let way = picture.first_way().expect("a way");
        assert!(state.start_following(way));
        state.step(1);
        let walk = [ActionKey::Back, ActionKey::Next];
        write("walk-rest", &state, &root, None, &mut crops, &walk);
        write(
            "walk-pressed",
            &state,
            &root,
            Some((ActionKey::Next, 1.0)),
            &mut crops,
            &walk,
        );
        std::fs::write(dir.join("crops.json"), format!("[{}]", crops.join(","))).unwrap();

        // What the lenses cost: frames of the picture with its buttons.
        let colors2 = PartsColors::of(&theme);
        let (root, picture) = crate::canvas::parts::sample::explained("buttons-glass-cost", |_| {});
        let mut state = PartsState::new();
        state.open(&root, Some(picture));
        state.show_by_feature();
        state.click_feature(Some(Target::Feature(0)));
        let picture = state.picture(&root).unwrap();
        let mode = state.mode_now();
        let (scene, words) = mode.scene(&picture);
        let time = |lens_on: bool| {
            crate::canvas::draw::lens::OFF.store(!lens_on, std::sync::atomic::Ordering::Relaxed);
            let runs = 200;
            let mut best = f64::MAX;
            for _ in 0..runs {
                let input = FrameInput {
                    scene,
                    words,
                    camera: state.camera_now(),
                    colors: &colors2,
                    size: window,
                    t: 30.0,
                    reduce_motion: true,
                    pointer: None,
                    press: None,
                    follow: [None; 3],
                    mode: mode.with(&picture, window.0, true),
                };
                let at = Instant::now();
                let frame = build_frame(&input, &measure);
                best = best.min(at.elapsed().as_secs_f64() * 1000.0);
                std::hint::black_box(frame);
            }
            crate::canvas::draw::lens::OFF.store(false, std::sync::atomic::Ordering::Relaxed);
            best
        };
        let with = time(true);
        let without = time(false);
        let drawn_lens: usize = {
            let input = FrameInput {
                scene,
                words,
                camera: state.camera_now(),
                colors: &colors2,
                size: window,
                t: 30.0,
                reduce_motion: true,
                pointer: None,
                press: None,
                follow: [None; 3],
                mode: mode.with(&picture, window.0, true),
            };
            build_frame(&input, &measure)
                .ops
                .iter()
                .filter(|op| matches!(op.what(), crate::canvas::parts_frame::Thing::KeyLens(_)))
                .count()
        };
        eprintln!("lens cost: frame {with:.3} ms with the lenses, {without:.3} ms without, {:.3} ms for {drawn_lens} lens commands", with - without);
    }

    /// Stills of the hover state for the owner: the pointer on a bridge, on
    /// a block and on a feature's name, into `UND_BUTTONS_OUT/hover` as SVG
    /// (a plain arrow or hand drawn at the pointer), with `crops.json`.
    #[test]
    #[ignore]
    fn buttons_svg_writes_the_hover_stills() {
        use crate::canvas::parts::PartsState;
        use crate::canvas::parts_frame::{build_frame, FrameInput, Target};
        use gpui::point;
        use und_core::layout_parts::PartsItem;

        let Ok(out) = std::env::var("UND_BUTTONS_OUT") else {
            eprintln!("UND_BUTTONS_OUT is not set: nothing to write");
            return;
        };
        let dir = PathBuf::from(out).join("hover");
        std::fs::create_dir_all(&dir).unwrap();
        let theme = ThemeTokens::static_noir();
        let colors = PartsColors::of(&theme);
        let fonts = fonts_folder();
        let measure = FontMeasure::new(&fonts);
        let window = (1424.0_f32, 838.0_f32);
        let mut crops = Vec::new();
        let hand = "<path d=\"M5 0 C6.2 0 7 .9 7 2 L7 9.2 L7.8 9.2 C8.6 8.7 9.8 9 10 10 L11 10 C11.8 9.7 13 10.1 13.1 11.1 L14 11.1 C14.8 10.8 16 11.2 16 12.2 L16 17 C16 20 14.2 22.6 11.6 22.6 L7.6 22.6 C5.8 22.6 4.6 21.7 3.6 20.3 L.4 14.9 C-.2 13.9 1 12.7 2 13.5 L3.2 14.6 L3.2 2 C3.2 .9 4 0 5 0 Z\" fill=\"#ffffff\" stroke=\"#000000\" stroke-width=\"1.2\" stroke-linejoin=\"round\"/>";

        let mut still =
            |name: &str, state: &PartsState, root: &Path, at: Pt, hover: Option<usize>| {
                let picture = state.picture(root).unwrap();
                let mut mode = state.mode_now();
                mode.hover_feature = hover;
                let (scene, words) = mode.scene(&picture);
                let input = FrameInput {
                    scene,
                    words,
                    camera: state.camera_now(),
                    colors: &colors,
                    size: window,
                    t: 30.0,
                    reduce_motion: true,
                    pointer: Some(at),
                    press: None,
                    follow: [None; 3],
                    mode: mode.with(&picture, window.0, true),
                };
                let frame = build_frame(&input, &measure);
                let mut svg = to_svg(&frame.ops, window.0, window.1, colors.canvas, &fonts);
                let end = svg.rfind("</svg>").unwrap();
                svg.insert_str(
                    end,
                    &format!(
                        "<g transform=\"translate({} {})\">{hand}</g>\n",
                        at.x - 5.0,
                        at.y
                    ),
                );
                std::fs::write(dir.join(format!("{name}.svg")), svg).unwrap();
                crops.push(format!(
                    "{{\"name\":\"{name}\",\"x\":{:.0},\"y\":{:.0},\"w\":560,\"h\":330}}",
                    (at.x - 200.0).max(0.0),
                    (at.y - 150.0).max(0.0)
                ));
                frame
            };

        // The plain picture: a bridge, then a block.
        let (root, picture) = crate::canvas::parts::sample::picture("buttons-hover-plain");
        let mut state = PartsState::new();
        state.open(&root, Some(picture));
        let picture = state.picture(&root).unwrap();
        let base = {
            let mode = state.mode_now();
            let (scene, words) = mode.scene(&picture);
            build_frame(
                &FrameInput {
                    scene,
                    words,
                    camera: state.camera_now(),
                    colors: &colors,
                    size: window,
                    t: 30.0,
                    reduce_motion: true,
                    pointer: None,
                    press: None,
                    follow: [None; 3],
                    mode: mode.with(&picture, window.0, true),
                },
                &measure,
            )
        };
        let view = base.view.unwrap();
        let (mut bridge_at, mut block_at) = (None, None);
        for y in (0..window.1 as i32).step_by(4) {
            for x in (0..window.0 as i32).step_by(4) {
                let at = point(x as f32, y as f32);
                if base.hits.iter().any(|hit| {
                    at.x >= hit.area.origin.x
                        && at.x < hit.area.origin.x + hit.area.size.width
                        && at.y >= hit.area.origin.y
                        && at.y < hit.area.origin.y + hit.area.size.height
                }) {
                    continue;
                }
                match view.item_at(&picture.scene, at) {
                    Some(PartsItem::Bridge(1)) if bridge_at.is_none() && x > 500 => {
                        bridge_at = Some(at)
                    }
                    Some(PartsItem::Block(_)) if block_at.is_none() && x > 500 && y > 250 => {
                        block_at = Some(at)
                    }
                    _ => {}
                }
            }
        }
        still("bridge", &state, &root, bridge_at.expect("a bridge"), None);
        still("block", &state, &root, block_at.expect("a block"), None);

        // The picture by feature: the pointer on a feature's name.
        let (root, picture) =
            crate::canvas::parts::sample::explained("buttons-hover-feature", |_| {});
        let mut state = PartsState::new();
        state.open(&root, Some(picture));
        assert!(state.show_by_feature());
        let g = 0;
        let rest = still("feature-probe", &state, &root, point(5.0, 5.0), None);
        let name = rest
            .hits
            .iter()
            .find(|hit| hit.target == Target::Feature(g))
            .expect("a feature's name")
            .area;
        let at = point(
            name.origin.x + name.size.width / 2.0,
            name.origin.y + name.size.height / 2.0,
        );
        still("feature", &state, &root, at, Some(g));
        crops.retain(|c| !c.contains("feature-probe"));
        let _ = std::fs::remove_file(dir.join("feature-probe.svg"));
        std::fs::write(dir.join("crops.json"), format!("[{}]", crops.join(","))).unwrap();
    }
}
