//! The code of a walk's step in a tray at the bottom of the picture
//! (issue #338, board C2c): the step's line with at most two lines before
//! and after it, in a well with the active line's number and a highlight
//! bar, a thin edge in the color of the step's side and the file's place
//! in the well's top right corner. Back and next stand at the tray's left
//! end. The tray is centered and only as wide as its content.
//!
//! Also the tray's motion: a drop that flows from the clicked bridge or
//! sign into the tray, the tray's size springing between steps, and the
//! drop's own way back at the end.
//!
//! Everything here is worked out without a window, as boxes and drawing
//! commands, like `parts_frame.rs`.

use gpui::{point, size, Bounds, FontWeight, Hsla};

use crate::canvas::draw::shape::Pt;
use crate::canvas::parts_follow::Way;
use crate::canvas::parts_frame::{DrawOp, Measure, PartsColors, Thing};
use crate::syntax::{highlight_source, SyntaxToken};
use crate::theme::ThemeTokens;

/// How far the tray stands in from the window's bottom and sides.
pub const INSET: f32 = 16.0;
/// Its corners, as the app's panels.
pub const RADIUS: f32 = 12.0;
/// Room inside the tray, between the well and the buttons, and inside the
/// well.
const PAD: f32 = 20.0;
const COLUMN_GAP: f32 = 28.0;
const WELL_PAD: f32 = 12.0;
/// The room the back and next buttons take at the tray's left end: two
/// 40 px circles and their gap.
pub const BUTTONS_WIDTH: f32 = 2.0 * 40.0 + 12.0;
/// The code.
pub const CODE_SIZE: f32 = 15.0;
pub const CODE_ROW: f32 = 24.0;
/// The file's place, on its own row at the well's top.
const PLACE_SIZE: f32 = 14.0;
const PLACE_ROW: f32 = 22.0;
/// The well's left edge in the step's side color.
const EDGE_WIDTH: f32 = 3.0;
/// Lines before and after the step's line.
const AROUND: u32 = 2;
/// A line longer than this is cut with an ellipsis.
const MOST_CHARS: usize = 80;
/// The lines other than the step's are drawn at this share.
const OTHER_LINES: f32 = 0.55;
/// The tray is never less than this many rows tall, so it does not jump
/// between a short and a long step.
const LEAST_ROWS: usize = 3;

/// The colors of code in the tray.
#[derive(Clone, Copy, Debug)]
pub struct CodeColors {
    pub keyword: Hsla,
    pub string: Hsla,
    pub function: Hsla,
    pub kind: Hsla,
    pub comment: Hsla,
    pub plain: Hsla,
}

impl CodeColors {
    pub fn of(theme: &ThemeTokens) -> Self {
        let c = crate::canvas::parts_frame::color;
        Self {
            keyword: c(theme.syntax_keyword),
            string: c(theme.syntax_string),
            function: c(theme.syntax_function),
            kind: c(theme.syntax_type),
            comment: c(theme.syntax_comment),
            plain: c(theme.syntax_code),
        }
    }

    fn of_token(&self, token: SyntaxToken) -> Hsla {
        match token {
            SyntaxToken::Keyword => self.keyword,
            SyntaxToken::String => self.string,
            SyntaxToken::Function => self.function,
            SyntaxToken::Type => self.kind,
            SyntaxToken::Comment => self.comment,
            SyntaxToken::Plain => self.plain,
        }
    }
}

/// One line of the code in the tray: its colored runs, and whether it is
/// the step's line.
#[derive(Clone, Debug, PartialEq)]
pub struct CodeLine {
    pub number: u32,
    pub runs: Vec<(String, SyntaxToken)>,
    pub lit: bool,
}

impl CodeLine {
    pub fn text(&self) -> String {
        self.runs.iter().map(|(text, _)| text.as_str()).collect()
    }
}

/// What the tray shows for one step, and the size it needs.
#[derive(Clone, Debug)]
pub struct TrayContent {
    pub lines: Vec<CodeLine>,
    pub line: u32,
    pub place: String,
    pub side: Hsla,
    pub width: f32,
    pub height: f32,
}

/// The step's line and at most `AROUND` lines on either side of it, from
/// the lines the way read (`code`): empty lines at either end left out,
/// the common indent taken off, long lines cut with an ellipsis, colored
/// as the file's language.
pub fn code_lines(path: &str, code: &[(u32, String)], line: u32) -> Vec<CodeLine> {
    let chosen: Vec<&(u32, String)> = code
        .iter()
        .filter(|(number, _)| *number + AROUND >= line && *number <= line + AROUND)
        .collect();
    let source: String = chosen
        .iter()
        .map(|(_, text)| text.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    let doc = highlight_source(path, &source);
    let indent = chosen
        .iter()
        .filter(|(_, text)| !text.trim().is_empty())
        .map(|(_, text)| text.len() - text.trim_start().len())
        .min()
        .unwrap_or(0);
    let mut lines: Vec<CodeLine> = chosen
        .iter()
        .enumerate()
        .map(|(k, (number, text))| {
            let spans = doc
                .lines
                .get(k)
                .map(|l| l.spans.clone())
                .unwrap_or_default();
            let mut runs: Vec<(String, SyntaxToken)> = Vec::new();
            let mut at = 0;
            let mut push = |from: usize, to: usize, kind: SyntaxToken| {
                if to > from && to <= text.len() {
                    runs.push((text[from..to].to_string(), kind));
                }
            };
            for (range, kind) in &spans {
                push(at, range.start, SyntaxToken::Plain);
                push(range.start, range.end, *kind);
                at = range.end;
            }
            push(at, text.len(), SyntaxToken::Plain);
            CodeLine {
                number: *number,
                runs: cut(dedent(runs, indent), MOST_CHARS),
                lit: *number == line,
            }
        })
        .collect();
    let empty = |l: &CodeLine| !l.lit && l.text().trim().is_empty();
    while lines.first().is_some_and(empty) {
        lines.remove(0);
    }
    while lines.last().is_some_and(empty) {
        lines.pop();
    }
    lines
}

/// `runs` without their first `indent` characters.
fn dedent(runs: Vec<(String, SyntaxToken)>, indent: usize) -> Vec<(String, SyntaxToken)> {
    let mut skip = indent;
    runs.into_iter()
        .filter_map(|(text, kind)| {
            let count = text.chars().count();
            if skip >= count {
                skip -= count;
                return None;
            }
            let rest: String = text.chars().skip(skip).collect();
            skip = 0;
            Some((rest, kind))
        })
        .collect()
}

/// `runs` cut to `most` characters, the last one an ellipsis.
fn cut(runs: Vec<(String, SyntaxToken)>, most: usize) -> Vec<(String, SyntaxToken)> {
    let total: usize = runs.iter().map(|(text, _)| text.chars().count()).sum();
    if total <= most {
        return runs;
    }
    let mut left = most - 1;
    let mut out = Vec::new();
    for (text, kind) in runs {
        if left == 0 {
            break;
        }
        let count = text.chars().count();
        if count <= left {
            left -= count;
            out.push((text, kind));
        } else {
            out.push((text.chars().take(left).collect(), kind));
            left = 0;
        }
    }
    out.push(("…".to_string(), SyntaxToken::Plain));
    out
}

/// The width of the line numbers' column.
fn number_width(measure: &dyn Measure) -> f32 {
    measure.width("0000", CODE_SIZE, FontWeight::NORMAL, true)
}

/// What the tray shows for stop `stop` of `way`, and its size.
pub fn content(way: &Way, stop: usize, colors: &PartsColors, measure: &dyn Measure) -> TrayContent {
    let s = &way.stops[stop];
    let lines = code_lines(&s.path, &s.code, s.line);
    let place = format!("{}:{}", s.path, s.line);
    let place_w = measure.width(&place, PLACE_SIZE, FontWeight::NORMAL, true);
    let code_w = lines
        .iter()
        .map(|l| measure.width(&l.text(), CODE_SIZE, FontWeight::BOLD, true))
        .fold(0.0, f32::max);
    let well_w = (2.0 * WELL_PAD + number_width(measure) + 14.0 + code_w)
        .max(2.0 * WELL_PAD + place_w)
        + 8.0;
    TrayContent {
        line: s.line,
        side: s.side.map_or(colors.accent, |side| colors.part_color(side)),
        width: 2.0 * PAD + BUTTONS_WIDTH + COLUMN_GAP + well_w,
        height: 2.0 * PAD
            + 2.0 * WELL_PAD
            + PLACE_ROW
            + lines.len().max(LEAST_ROWS) as f32 * CODE_ROW,
        lines,
        place,
    }
}

/// The tray's box for `width` by `height` in a window of `room`: centered,
/// `INSET` above its bottom, and never wider than the window allows.
pub fn tray_box(width: f32, height: f32, room: (f32, f32)) -> Bounds<f32> {
    let width = width.min(room.0 - 2.0 * INSET);
    Bounds {
        origin: point((room.0 - width) / 2.0, room.1 - INSET - height),
        size: size(width, height),
    }
}

/// The tallest tray of a way: the picture keeps the room above it for the
/// whole walk, so it does not move between steps.
pub fn tallest(way: &Way, colors: &PartsColors, measure: &dyn Measure) -> f32 {
    (0..way.stops.len())
        .map(|n| content(way, n, colors, measure).height)
        .fold(0.0, f32::max)
}

/// Where the parts of the tray go in `r`: the buttons' middles (back,
/// then next), the well, and the middle line of the first code row that
/// the buttons share.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TrayPlaces {
    pub back: Pt,
    pub next: Pt,
    pub well: Bounds<f32>,
}

pub fn places(r: Bounds<f32>) -> TrayPlaces {
    let top = r.origin.y + PAD;
    let first_row = top + WELL_PAD + PLACE_ROW + CODE_ROW / 2.0;
    let left = r.origin.x + PAD;
    let well_x = left + BUTTONS_WIDTH + COLUMN_GAP;
    TrayPlaces {
        back: point(left + 20.0, first_row),
        next: point(left + 40.0 + 12.0 + 20.0, first_row),
        well: Bounds {
            origin: point(well_x, top),
            size: size(
                (r.origin.x + r.size.width - PAD - well_x).max(0.0),
                (r.size.height - 2.0 * PAD).max(0.0),
            ),
        },
    }
}

/// The well and its contents in `r` at `alpha`: the dark well, the edge in
/// the step's side color, the place, the active line's number, the bar
/// behind it, and the code. The buttons are drawn by the caller at
/// `places(r)`.
pub fn inside_ops(
    r: Bounds<f32>,
    content: &TrayContent,
    alpha: f32,
    colors: &PartsColors,
    code: &CodeColors,
    measure: &dyn Measure,
) -> Vec<DrawOp> {
    let mut ops = Vec::new();
    if alpha <= 0.0 {
        return ops;
    }
    let a = |c: Hsla| c.opacity(alpha);
    let well = places(r).well;
    ops.push(DrawOp::Rect {
        bounds: well,
        radius: 8.0,
        fill: a(colors.canvas.opacity(0.55)),
        border: None,
        what: Thing::PanelBand,
    });
    ops.push(DrawOp::Rect {
        bounds: Bounds {
            origin: point(well.origin.x, well.origin.y + 6.0),
            size: size(EDGE_WIDTH, (well.size.height - 12.0).max(0.0)),
        },
        radius: EDGE_WIDTH / 2.0,
        fill: a(content.side),
        border: None,
        what: Thing::PanelBand,
    });
    let place_w = measure.width(&content.place, PLACE_SIZE, FontWeight::NORMAL, true);
    ops.push(DrawOp::Text {
        text: content.place.clone(),
        at: point(
            well.origin.x + well.size.width - WELL_PAD - place_w,
            well.origin.y + WELL_PAD - 4.0,
        ),
        size: PLACE_SIZE,
        line_height: PLACE_ROW,
        color: a(colors.accent),
        weight: FontWeight::NORMAL,
        mono: true,
        halo: None,
        what: Thing::PanelPlace,
    });
    let numbers = number_width(measure);
    let x0 = well.origin.x + WELL_PAD + numbers + 14.0;
    let top = well.origin.y + WELL_PAD + PLACE_ROW;
    for (n, line) in content.lines.iter().enumerate() {
        let y = top + n as f32 * CODE_ROW;
        if line.lit {
            ops.push(DrawOp::Rect {
                bounds: Bounds {
                    origin: point(well.origin.x + 4.0, y),
                    size: size((well.size.width - 8.0).max(0.0), CODE_ROW),
                },
                radius: 4.0,
                fill: a(colors.accent.opacity(0.12)),
                border: None,
                what: Thing::PanelBand,
            });
            let number = line.number.to_string();
            let w = measure.width(&number, CODE_SIZE, FontWeight::NORMAL, true);
            ops.push(DrawOp::Text {
                text: number,
                at: point(well.origin.x + WELL_PAD + numbers - w, y),
                size: CODE_SIZE,
                line_height: CODE_ROW,
                color: a(colors.accent),
                weight: FontWeight::NORMAL,
                mono: true,
                halo: None,
                what: Thing::PanelCode,
            });
        }
        let weight = if line.lit {
            FontWeight::BOLD
        } else {
            FontWeight::NORMAL
        };
        let mut x = x0;
        for (text, token) in &line.runs {
            let base = match token {
                SyntaxToken::Plain if line.lit => colors.white,
                _ => code.of_token(*token),
            };
            let color = if line.lit {
                base
            } else {
                base.opacity(OTHER_LINES)
            };
            ops.push(DrawOp::Text {
                text: text.clone(),
                at: point(x, y),
                size: CODE_SIZE,
                line_height: CODE_ROW,
                color: a(color),
                weight,
                mono: true,
                halo: None,
                what: Thing::PanelCode,
            });
            x += measure.width(text, CODE_SIZE, weight, true);
        }
    }
    ops
}

// ---------------------------------------------------------------------------
// Motion
// ---------------------------------------------------------------------------

/// How long the drop takes to flow into the tray, and back.
pub const MORPH_IN: f32 = 0.42;
pub const MORPH_OUT: f32 = 0.36;
/// How long the tray takes to change its size between steps.
pub const RESIZE: f32 = 0.42;
/// The code's crossfade between steps, and its fade in after landing.
pub const CODE_FADE: f32 = 0.25;
pub const CODE_IN: f32 = 0.18;
/// "Motion: Less": every change is a crossfade this long.
pub const LESS_FADE: f32 = 0.15;
/// The drop's size where it starts and ends.
const DROP: f32 = 18.0;

/// A spring from 0 to 1 over `len` seconds that passes 1 a little once and
/// settles exactly at 1.
pub fn spring(t: f32, len: f32) -> f32 {
    if t <= 0.0 {
        return 0.0;
    }
    if t >= len {
        return 1.0;
    }
    let x = t / len;
    1.0 - (-5.5 * x).exp() * (8.0 * x).cos() * (1.0 - x)
}

fn smooth(k: f32) -> f32 {
    let k = k.clamp(0.0, 1.0);
    k * k * (3.0 - 2.0 * k)
}

fn ease_in(k: f32) -> f32 {
    let k = k.clamp(0.0, 1.0);
    k * k * k
}

fn middle(r: Bounds<f32>) -> Pt {
    point(
        r.origin.x + r.size.width / 2.0,
        r.origin.y + r.size.height / 2.0,
    )
}

fn round_box(at: Pt, w: f32, h: f32) -> Bounds<f32> {
    Bounds {
        origin: point(at.x - w / 2.0, at.y - h / 2.0),
        size: size(w, h),
    }
}

/// The drop flowing from `from` (the clicked bridge's tag or sign) into
/// the tray `to`, `t` seconds after the click: a narrow stream first, then
/// it opens out into the tray with a small overshoot. Its box and corner
/// radius.
pub fn drop_in(from: Pt, to: Bounds<f32>, t: f32) -> (Bounds<f32>, f32) {
    let u = (t / MORPH_IN).clamp(0.0, 1.0);
    if u >= 1.0 {
        return (to, RADIUS);
    }
    let flow = smooth(u / 0.5);
    let open = spring(((u - 0.4) / 0.6).max(0.0), 1.0);
    let target = middle(to);
    let at = point(
        from.x + (target.x - from.x) * flow,
        from.y + (target.y - from.y) * flow,
    );
    let stretch = (flow * std::f32::consts::PI).sin() * (1.0 - open.min(1.0));
    let w = (DROP - 6.0 * stretch + (to.size.width - DROP) * open).max(6.0);
    let h = (DROP + 40.0 * stretch + (to.size.height - DROP) * open).max(6.0);
    let round = w.min(h) / 2.0;
    (
        round_box(at, w, h),
        round + (RADIUS - round) * open.clamp(0.0, 1.0),
    )
}

/// The tray going back to `to` (the tag or sign it came from), `t` seconds
/// after "done": it first draws in to a drop where it stands, then the
/// drop flows to the tag and is gone there. No overshoot on the way back.
pub fn drop_out(from: Bounds<f32>, to: Pt, t: f32) -> Option<(Bounds<f32>, f32)> {
    let u = (t / MORPH_OUT).clamp(0.0, 1.0);
    if u >= 1.0 {
        return None;
    }
    let shrink = smooth(u / 0.45);
    let flow = ease_in(((u - 0.35) / 0.65).max(0.0));
    let start = middle(from);
    let at = point(
        start.x + (to.x - start.x) * flow,
        start.y + (to.y - start.y) * flow,
    );
    let w = from.size.width + (DROP - from.size.width) * shrink;
    let h = from.size.height + (DROP - from.size.height) * shrink;
    // Long while it flows, as on the way in.
    let stretch = (flow * std::f32::consts::PI).sin();
    let (w, h) = ((w - 6.0 * stretch).max(6.0), h + 30.0 * stretch);
    let round = w.min(h) / 2.0;
    Some((round_box(at, w, h), RADIUS + (round - RADIUS) * shrink))
}

/// The tray's box `t` seconds after a step, from the step before's box to
/// this step's.
pub fn resize(from: Bounds<f32>, to: Bounds<f32>, t: f32) -> Bounds<f32> {
    let k = spring(t, RESIZE);
    let m = |p: f32, q: f32| p + (q - p) * k;
    Bounds {
        origin: point(m(from.origin.x, to.origin.x), m(from.origin.y, to.origin.y)),
        size: size(
            m(from.size.width, to.size.width).max(1.0),
            m(from.size.height, to.size.height).max(1.0),
        ),
    }
}

/// The title to show during a "Motion: Less" crossfade: the old one until
/// half way, then the new one; never both.
pub fn less_title_is_new(t_since_change: f32) -> bool {
    t_since_change >= LESS_FADE / 2.0
}

/// The opacity of the title shown during that crossfade: out to 0 at half
/// way, then in.
pub fn less_title_alpha(t_since_change: f32) -> f32 {
    let half = LESS_FADE / 2.0;
    if t_since_change >= LESS_FADE {
        1.0
    } else if t_since_change < half {
        1.0 - t_since_change / half
    } else {
        (t_since_change - half) / half
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::canvas::parts_svg::{fonts_folder, FontMeasure};

    fn colors() -> PartsColors {
        PartsColors::of(&ThemeTokens::static_noir())
    }

    /// The ways to check: the sample's requests and cli-rust's and und's
    /// commands.
    fn ways() -> Vec<(String, Way)> {
        let mut out = Vec::new();
        let (_, sample) = crate::canvas::parts::sample::picture("tray");
        for (b, way) in sample.ways.iter().enumerate() {
            if let Some(way) = way {
                out.push((format!("sample bridge {b}"), way.clone()));
            }
        }
        for name in ["cli-rust", "und"] {
            let root = crate::canvas::parts_commands::tests::folder(name);
            let picture = crate::canvas::parts_commands::tests::picture_of(&root, name);
            for (b, way) in picture.ways.iter().enumerate().take(4) {
                if let Some(way) = way {
                    out.push((format!("{name} bridge {b}"), way.clone()));
                }
            }
        }
        out
    }

    fn inside(inner: &Bounds<f32>, outer: &Bounds<f32>) -> bool {
        inner.origin.x >= outer.origin.x - 0.5
            && inner.origin.y >= outer.origin.y - 0.5
            && inner.origin.x + inner.size.width <= outer.origin.x + outer.size.width + 0.5
            && inner.origin.y + inner.size.height <= outer.origin.y + outer.size.height + 0.5
    }

    fn meet(a: &Bounds<f32>, b: &Bounds<f32>) -> bool {
        a.origin.x < b.origin.x + b.size.width
            && b.origin.x < a.origin.x + a.size.width
            && a.origin.y < b.origin.y + b.size.height
            && b.origin.y < a.origin.y + a.size.height
    }

    fn text_box(op: &DrawOp, measure: &dyn Measure) -> Option<Bounds<f32>> {
        match op {
            DrawOp::Text {
                text,
                at,
                size: font,
                line_height,
                weight,
                mono,
                ..
            } => Some(Bounds {
                origin: *at,
                size: size(measure.width(text, *font, *weight, *mono), *line_height),
            }),
            _ => None,
        }
    }

    #[test]
    fn the_tray_holds_its_code_centered_and_inside_the_window() {
        let colors = colors();
        let code = CodeColors::of(&ThemeTokens::static_noir());
        let measure = FontMeasure::new(&fonts_folder());
        for (name, way) in ways() {
            for stop in 0..way.stops.len() {
                let c = content(&way, stop, &colors, &measure);
                let place = format!("{name} stop {stop}");
                assert!(c.lines.iter().filter(|l| l.lit).count() == 1, "{place}");
                assert!(c.lines.len() <= 2 * AROUND as usize + 1, "{place}");
                assert!(
                    c.lines
                        .iter()
                        .all(|l| l.text().chars().count() <= MOST_CHARS),
                    "{place}"
                );
                for room in [(1280.0_f32, 800.0_f32), (1424.0, 838.0)] {
                    let r = tray_box(c.width, c.height, room);
                    let window = Bounds {
                        origin: point(INSET, 0.0),
                        size: size(room.0 - 2.0 * INSET, room.1 - INSET),
                    };
                    assert!(inside(&r, &window), "{place} {room:?}: {r:?}");
                    let left = r.origin.x;
                    let right = room.0 - (r.origin.x + r.size.width);
                    assert!((left - right).abs() < 0.5, "{place}: centered");
                    let ops = inside_ops(r, &c, 1.0, &colors, &code, &measure);
                    let well = places(r).well;
                    let texts: Vec<(Thing, Bounds<f32>)> = ops
                        .iter()
                        .filter_map(|op| text_box(op, &measure).map(|b| (op.what(), b)))
                        .collect();
                    for (what, b) in &texts {
                        assert!(
                            inside(b, &well),
                            "{place} {room:?}: {what:?} {b:?} out of {well:?}"
                        );
                    }
                    // The place stays off the code.
                    let place_box = texts
                        .iter()
                        .find(|(what, _)| *what == Thing::PanelPlace)
                        .unwrap()
                        .1;
                    for (what, b) in &texts {
                        if *what == Thing::PanelCode {
                            assert!(
                                !meet(&place_box, b),
                                "{place} {room:?}: the place on the code"
                            );
                        }
                    }
                    // The buttons stand left of the well, inside the tray.
                    let p = places(r);
                    assert!(p.back.x < p.next.x && p.next.x + 20.0 < well.origin.x);
                    assert!(p.back.x - 20.0 >= r.origin.x);
                }
            }
        }
    }

    #[test]
    fn the_drop_lands_on_the_tray_and_goes_back_without_overshoot() {
        let tag = point(640.0, 300.0);
        let tray = tray_box(520.0, 160.0, (1424.0, 838.0));
        assert_eq!(drop_in(tag, tray, 0.0).0.size.width, DROP);
        assert_eq!(drop_in(tag, tray, MORPH_IN), (tray, RADIUS));
        // On the way out the drop is never larger than the tray, comes
        // nearer to the tag every frame, and is gone at the end.
        let mut last = f32::MAX;
        let mut t = 0.0;
        while let Some((b, _)) = drop_out(tray, tag, t) {
            assert!(b.size.width <= tray.size.width + 0.5, "{t}: {b:?}");
            let m = middle(b);
            let d = (m.x - tag.x).hypot(m.y - tag.y);
            assert!(d <= last + 0.5, "{t}: away from the tag");
            last = d;
            t += 1.0 / 60.0;
        }
        assert!(t <= MORPH_OUT + 0.02);
        // Between steps the size springs, and lands exactly.
        let next = tray_box(700.0, 184.0, (1424.0, 838.0));
        assert_eq!(resize(tray, next, RESIZE), next);
        assert_eq!(resize(tray, next, 0.0), tray);
    }

    #[test]
    fn with_motion_less_the_two_titles_never_show_together() {
        let mut t = 0.0;
        while t <= LESS_FADE + 0.02 {
            let alpha = less_title_alpha(t);
            assert!((0.0..=1.0).contains(&alpha));
            if less_title_is_new(t) {
                assert!(t >= LESS_FADE / 2.0);
            }
            t += 1.0 / 120.0;
        }
        assert_eq!(less_title_alpha(LESS_FADE / 2.0), 0.0);
        assert_eq!(less_title_alpha(LESS_FADE), 1.0);
    }
}
