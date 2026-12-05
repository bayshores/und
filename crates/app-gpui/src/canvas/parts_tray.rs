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

use std::cell::RefCell;
use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::rc::Rc;

use gpui::{point, size, Bounds, FontWeight, Hsla};
use und_core::impact::DiffLineKind;

use crate::canvas::draw::shape::Pt;
use crate::canvas::parts_follow::{Way, WaySource, WayStop};
use crate::canvas::parts_frame::{DrawOp, Measure, PartsColors, Thing};
use crate::syntax::{highlight_source, SyntaxToken};
use crate::theme::ThemeTokens;

/// How far the tray stands in from the window's bottom and sides.
pub const INSET: f32 = 16.0;
/// Its corners, as the app's panels.
pub const RADIUS: f32 = 12.0;
/// Room inside the tray, between the well and the buttons, and inside the
/// well.
const PAD: f32 = 14.0;
const COLUMN_GAP: f32 = 28.0;
const WELL_PAD: f32 = 9.0;
/// The room back and next take at the tray's left end when they are two
/// 40 px circles and their gap; the frame passes the real width.
pub const BUTTONS_WIDTH: f32 = 2.0 * 40.0 + 12.0;
/// The code.
pub const CODE_SIZE: f32 = 15.0;
pub const CODE_ROW: f32 = 22.0;
/// The file's place, on its own row at the well's top.
const PLACE_SIZE: f32 = 14.0;
const PLACE_ROW: f32 = 20.0;
/// The well's left edge in the step's side color.
const EDGE_WIDTH: f32 = 3.0;
/// Lines before and after the step's line.
const AROUND: u32 = 2;
/// A line longer than this is cut with an ellipsis.
const MOST_CHARS: usize = 240;
/// Clickable action on the top-left of the code tray header.
const OPEN_FILE_LABEL: &str = "Open file";
const OPEN_FILE_SIZE: f32 = 12.5;
const OPEN_FILE_GAP: f32 = 14.0;
const WRAP_HANG_PX: f32 = 14.0;
/// The lines other than the step's are drawn at this share.
const OTHER_LINES: f32 = 0.55;
/// The tray is never less than this many rows tall, so it does not jump
/// between a short and a long step.
pub const LEAST_ROWS: usize = 3;

/// The colors of code in the tray.
#[derive(Clone, Copy, Debug, PartialEq)]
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

/// One line of the code in the tray: its colored runs, whether it is
/// the step's line, and (for a change walk) its diff line kind.
#[derive(Clone, Debug, PartialEq)]
pub struct CodeLine {
    pub number: u32,
    pub runs: Vec<(String, SyntaxToken)>,
    pub lit: bool,
    pub kind: Option<DiffLineKind>,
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
    pub place: String,
    pub side: Hsla,
    pub width: f32,
    pub height: f32,
    /// Every line shows its number (a block's code or a lesson part), not
    /// only the lit one.
    pub numbers: bool,
    /// Every line is part of the stop's range (a lesson part): all lines
    /// draw at full strength instead of dimming non-lit context lines.
    pub part: bool,
    /// Where the code in view is in all of a block's code, when there is
    /// more of it than shows: the bar on the right edge and the fade at
    /// the edge where code is cut.
    pub scroll: Option<ScrollView>,
}

/// How much of a block's code the tray shows, and where.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ScrollView {
    /// All the rows of code.
    pub total: usize,
    /// The rows that show.
    pub shown: usize,
    /// The first row that shows (0 is the top).
    pub at: usize,
}

/// The width of the scroll bar, and the room it takes at the well's edge.
const BAR_WIDTH: f32 = 4.0;
const BAR_ROOM: f32 = 12.0;
/// How far the fade reaches into the code at a cut edge.
const FADE_HEIGHT: f32 = 22.0;
const FADE_STEPS: usize = 6;

/// The track of the scroll bar inside `well`, for `rows` rows of code.
pub fn bar_track(well: Bounds<f32>, rows: usize) -> Bounds<f32> {
    Bounds {
        origin: point(
            well.origin.x + well.size.width - WELL_PAD / 2.0 - BAR_WIDTH,
            well.origin.y + WELL_PAD + PLACE_ROW,
        ),
        size: size(BAR_WIDTH, rows as f32 * CODE_ROW),
    }
}

/// The thumb inside `track`: how long it is, and where it starts.
pub fn bar_thumb(track: Bounds<f32>, view: ScrollView) -> Bounds<f32> {
    let share = view.shown as f32 / view.total.max(1) as f32;
    let length =
        (track.size.height * share).clamp(20.0_f32.min(track.size.height), track.size.height);
    let most = view.total.saturating_sub(view.shown).max(1);
    let top = track.origin.y + (track.size.height - length) * (view.at as f32 / most as f32);
    Bounds {
        origin: point(track.origin.x, top),
        size: size(BAR_WIDTH, length),
    }
}

/// The first row that shows when the thumb's top is at `top` (the other
/// way round from `bar_thumb`).
pub fn row_at_thumb_top(track: Bounds<f32>, view: ScrollView, top: f32) -> usize {
    let thumb = bar_thumb(track, view);
    let room = (track.size.height - thumb.size.height).max(1.0);
    let share = ((top - track.origin.y) / room).clamp(0.0, 1.0);
    let most = view.total.saturating_sub(view.shown);
    (share * most as f32).round() as usize
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct HighlightCacheKey {
    path: String,
    line_count: usize,
    content_hash: u64,
    lit: Option<u32>,
    kinds_hash: u64,
}

struct CachedHighlighted {
    lines: Vec<CodeLine>,
    /// Lines whose widths determine the exact max code width (the longest ASCII
    /// line plus any non-ASCII line that could exceed it).
    width_probes: Vec<String>,
}

const HIGHLIGHT_CACHE_MAX: usize = 64;

thread_local! {
    static HIGHLIGHT_CACHE: RefCell<HashMap<HighlightCacheKey, Rc<CachedHighlighted>>> =
        RefCell::new(HashMap::new());
}

fn diff_kind_tag(kind: DiffLineKind) -> u8 {
    match kind {
        DiffLineKind::Added => 1,
        DiffLineKind::Deleted => 2,
        DiffLineKind::Context => 3,
    }
}

fn highlight_cache_key(
    path: &str,
    code: &[(u32, String)],
    lit: Option<u32>,
    kinds: Option<&[DiffLineKind]>,
) -> HighlightCacheKey {
    let mut h = DefaultHasher::new();
    code.len().hash(&mut h);
    for (num, text) in code {
        num.hash(&mut h);
        text.hash(&mut h);
    }
    let content_hash = h.finish();

    let mut kh = DefaultHasher::new();
    if let Some(list) = kinds {
        1u8.hash(&mut kh);
        list.len().hash(&mut kh);
        for &k in list {
            diff_kind_tag(k).hash(&mut kh);
        }
    } else {
        0u8.hash(&mut kh);
    }
    HighlightCacheKey {
        path: path.to_string(),
        line_count: code.len(),
        content_hash,
        lit,
        kinds_hash: kh.finish(),
    }
}

fn compute_width_probes(lines: &[CodeLine]) -> Vec<String> {
    let mut longest_mono: Option<(usize, String)> = None;
    let mut longest_non_ascii: Option<(usize, String)> = None;
    let mut widest_weighted: Option<(usize, String)> = None;

    for line in lines {
        let text = line.text();
        if text.is_empty() {
            continue;
        }
        let mut chars = 0usize;
        let mut has_other_non_ascii = false;
        let mut weighted = 0usize;
        for ch in text.chars() {
            chars += 1;
            if ch.is_ascii() || ch == '…' {
                weighted += 1;
            } else {
                has_other_non_ascii = true;
                weighted += if ch > '\u{2FFF}' { 2 } else { 1 };
            }
        }
        if !has_other_non_ascii {
            if longest_mono.as_ref().is_none_or(|(best, _)| chars > *best) {
                longest_mono = Some((chars, text));
            }
        } else {
            if longest_non_ascii
                .as_ref()
                .is_none_or(|(best, _)| chars > *best)
            {
                longest_non_ascii = Some((chars, text.clone()));
            }
            if widest_weighted
                .as_ref()
                .is_none_or(|(best, _)| weighted > *best)
            {
                widest_weighted = Some((weighted, text));
            }
        }
    }

    let mut probes = Vec::with_capacity(3);
    if let Some((_, s)) = longest_mono {
        probes.push(s);
    }
    if let Some((_, s)) = longest_non_ascii {
        if !probes.contains(&s) {
            probes.push(s);
        }
    }
    if let Some((_, s)) = widest_weighted {
        if !probes.contains(&s) {
            probes.push(s);
        }
    }
    probes
}

fn max_code_width(probes: &[String], weight: FontWeight, measure: &dyn Measure) -> f32 {
    probes
        .iter()
        .map(|text| measure.width(text, CODE_SIZE, weight, true))
        .fold(0.0, f32::max)
}

fn colored_cached(
    path: &str,
    code: &[(u32, String)],
    lit: Option<u32>,
    kinds: Option<&[DiffLineKind]>,
) -> Rc<CachedHighlighted> {
    let key = highlight_cache_key(path, code, lit, kinds);
    if let Some(hit) = HIGHLIGHT_CACHE.with(|cache| cache.borrow().get(&key).cloned()) {
        return hit;
    }
    let lines = colored(path, code, lit, kinds);
    let width_probes = compute_width_probes(&lines);
    let entry = Rc::new(CachedHighlighted {
        lines,
        width_probes,
    });
    HIGHLIGHT_CACHE.with(|cache| {
        let mut map = cache.borrow_mut();
        if map.len() >= HIGHLIGHT_CACHE_MAX {
            map.clear();
        }
        map.insert(key, Rc::clone(&entry));
    });
    entry
}

/// The step's line and at most `AROUND` lines on either side of it, from
/// the lines the way read (`code`): empty lines at either end left out,
/// the common indent taken off, long lines cut with an ellipsis, colored
/// as the file's language.
pub fn code_lines(path: &str, code: &[(u32, String)], line: u32) -> Vec<CodeLine> {
    let chosen: Vec<(u32, String)> = code
        .iter()
        .filter(|(number, _)| *number + AROUND >= line && *number <= line + AROUND)
        .cloned()
        .collect();
    let mut lines = colored_cached(path, &chosen, Some(line), None)
        .lines
        .clone();
    let empty = |l: &CodeLine| !l.lit && l.text().trim().is_empty();
    while lines.first().is_some_and(empty) {
        lines.remove(0);
    }
    while lines.last().is_some_and(empty) {
        lines.pop();
    }
    lines
}

/// `code` colored as the file's language, the common indent taken off,
/// long lines cut with an ellipsis; `lit` is the step's line, and `kinds`
/// carries per-line diff kinds for a change walk stop.
fn colored(
    path: &str,
    code: &[(u32, String)],
    lit: Option<u32>,
    kinds: Option<&[DiffLineKind]>,
) -> Vec<CodeLine> {
    let source: String = code
        .iter()
        .map(|(_, text)| text.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    let doc = highlight_source(path, &source); // perf-allow: runs only on bounded highlight cache miss
    let indent = code
        .iter()
        .filter(|(_, text)| !text.trim().is_empty())
        .map(|(_, text)| text.len() - text.trim_start().len())
        .min()
        .unwrap_or(0);
    code.iter()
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
                lit: Some(*number) == lit,
                kind: kinds.and_then(|list| list.get(k).copied()),
            }
        })
        .collect()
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

/// Clips rendered code runs starting at `x0` so they never cross `max_x`,
/// ending trimmed lines with `"…"` (#529).
fn fit_runs(
    runs: &[(String, SyntaxToken)],
    x0: f32,
    max_x: f32,
    weight: FontWeight,
    measure: &dyn Measure,
) -> Vec<(String, SyntaxToken)> {
    let available = max_x - x0;
    if available <= 0.0 || runs.is_empty() {
        return Vec::new();
    }
    // Fast path: measure the full concatenated monospace line once instead of
    // shaping every syntax token individually when the row already fits.
    let full_text: String = runs.iter().map(|(text, _)| text.as_str()).collect();
    if measure.width(&full_text, CODE_SIZE, weight, true) <= available + 0.01 {
        return runs.to_vec();
    }
    let ellipsis = "…";
    let ellipsis_w = measure.width(ellipsis, CODE_SIZE, weight, true);
    if available < ellipsis_w {
        return Vec::new();
    }
    let budget = available - ellipsis_w;
    let mut used = 0.0_f32;
    let mut out: Vec<(String, SyntaxToken)> = Vec::new();
    for (text, token) in runs {
        let w = measure.width(text, CODE_SIZE, weight, true);
        if used + w <= budget + 0.01 {
            used += w;
            out.push((text.clone(), *token));
        } else {
            let mut prefix = String::new();
            for ch in text.chars() {
                let mut next = prefix.clone();
                next.push(ch);
                let nw = measure.width(&next, CODE_SIZE, weight, true);
                if used + nw <= budget + 0.01 {
                    prefix = next;
                } else {
                    break;
                }
            }
            if !prefix.is_empty() {
                out.push((prefix, *token));
            }
            break;
        }
    }
    let ends_ellipsis = out.last().is_some_and(|(text, _)| text.ends_with(ellipsis));
    if !ends_ellipsis {
        out.push((ellipsis.to_string(), SyntaxToken::Plain));
    }
    out
}

/// Soft-wraps syntax-colored code runs across up to `max_rows` visual rows
/// inside `[x0, max_x]`, indenting continuation rows at `wrap_x`. Splits at
/// whitespace or punctuation boundaries when possible, falling back to
/// `fit_runs` only on the last allowed row if text still exceeds the width.
fn wrap_runs(
    runs: &[(String, SyntaxToken)],
    x0: f32,
    wrap_x: f32,
    max_x: f32,
    max_rows: usize,
    weight: FontWeight,
    measure: &dyn Measure,
) -> Vec<(f32, Vec<(String, SyntaxToken)>)> {
    if max_rows <= 1 || runs.is_empty() {
        return vec![(x0, fit_runs(runs, x0, max_x, weight, measure))];
    }
    let first_avail = (max_x - x0).max(0.0);
    if first_avail <= 0.0 {
        return Vec::new();
    }
    let full_text: String = runs.iter().map(|(text, _)| text.as_str()).collect();
    if measure.width(&full_text, CODE_SIZE, weight, true) <= first_avail + 0.01 {
        return vec![(x0, runs.to_vec())];
    }

    // Flatten into (char, token) so we can find clean word/punctuation breaks
    // without losing syntax highlighting spans.
    let chars: Vec<(char, SyntaxToken)> = runs
        .iter()
        .flat_map(|(text, token)| text.chars().map(move |ch| (ch, *token)))
        .collect();
    let mut rows: Vec<(f32, Vec<(String, SyntaxToken)>)> = Vec::new();
    let mut cursor = 0usize;
    let mut row_idx = 0usize;

    while cursor < chars.len() && row_idx < max_rows {
        let start_x = if row_idx == 0 { x0 } else { wrap_x.min(max_x) };
        let avail = (max_x - start_x).max(0.0);
        if avail <= 0.0 {
            break;
        }
        // Trim leading whitespace on wrapped continuation rows.
        if row_idx > 0 {
            while cursor < chars.len() && chars[cursor].0 == ' ' {
                cursor += 1;
            }
            if cursor >= chars.len() {
                break;
            }
        }
        let is_last = row_idx + 1 >= max_rows;
        if is_last {
            let mut rem: Vec<(String, SyntaxToken)> = Vec::new();
            for &(ch, tok) in &chars[cursor..] {
                if let Some((last_text, last_tok)) = rem.last_mut() {
                    if *last_tok == tok {
                        last_text.push(ch);
                        continue;
                    }
                }
                rem.push((ch.to_string(), tok));
            }
            rows.push((start_x, fit_runs(&rem, start_x, max_x, weight, measure)));
            break;
        }

        // Measure how many characters fit on this row.
        let mut line_str = String::new();
        let mut fit_end = cursor;
        let mut last_break: Option<usize> = None;
        for (offset, &(ch, _)) in chars[cursor..].iter().enumerate() {
            line_str.push(ch);
            if measure.width(&line_str, CODE_SIZE, weight, true) > avail + 0.01 {
                break;
            }
            fit_end = cursor + offset + 1;
            if matches!(
                ch,
                ' ' | ',' | '(' | ')' | '[' | ']' | '{' | '}' | '.' | '/' | ':' | ';' | '='
            ) {
                last_break = Some(fit_end);
            }
        }
        if fit_end == cursor {
            // Even one char didn't fit; emit at least one char so we make progress.
            fit_end = (cursor + 1).min(chars.len());
        } else if fit_end < chars.len() {
            // Prefer breaking at a delimiter if it keeps at least half the row filled.
            if let Some(brk) = last_break {
                if brk > cursor && (brk - cursor) * 2 >= (fit_end - cursor) {
                    fit_end = brk;
                }
            }
        }

        let mut row_runs: Vec<(String, SyntaxToken)> = Vec::new();
        for &(ch, tok) in &chars[cursor..fit_end] {
            if let Some((last_text, last_tok)) = row_runs.last_mut() {
                if *last_tok == tok {
                    last_text.push(ch);
                    continue;
                }
            }
            row_runs.push((ch.to_string(), tok));
        }
        rows.push((start_x, row_runs));
        cursor = fit_end;
        row_idx += 1;
    }

    rows
}

/// Clickable bounds of the `"Open file"` action in the top-left of the code
/// tray header, or `None` when the tray has no file path or is too narrow.
pub fn open_file_bounds(
    r: Bounds<f32>,
    buttons: f32,
    content: &TrayContent,
    measure: &dyn Measure,
) -> Option<Bounds<f32>> {
    if content.place.is_empty() {
        return None;
    }
    let well = places(r, buttons).well;
    let open_w = measure.width(OPEN_FILE_LABEL, OPEN_FILE_SIZE, FontWeight::MEDIUM, false);
    if well.size.width < 2.0 * WELL_PAD + open_w + OPEN_FILE_GAP + 80.0 {
        return None;
    }
    Some(Bounds {
        origin: point(
            well.origin.x + WELL_PAD + 4.0,
            well.origin.y + WELL_PAD - 4.0,
        ),
        size: size(open_w, PLACE_ROW),
    })
}

/// Clips a right-aligned header path on the left with `"…"` when it would
/// exceed `max_width`, keeping the filename and line range visible (#529).
fn fit_place(place: &str, max_width: f32, measure: &dyn Measure) -> String {
    if max_width <= 0.0 {
        return String::new();
    }
    if measure.width(place, PLACE_SIZE, FontWeight::NORMAL, true) <= max_width + 0.01 {
        return place.to_string();
    }
    let ellipsis = "…";
    let ellipsis_w = measure.width(ellipsis, PLACE_SIZE, FontWeight::NORMAL, true);
    if max_width < ellipsis_w {
        return String::new();
    }
    let chars: Vec<char> = place.chars().collect();
    for start in 1..chars.len() {
        let candidate: String = std::iter::once('…')
            .chain(chars[start..].iter().copied())
            .collect();
        if measure.width(&candidate, PLACE_SIZE, FontWeight::NORMAL, true) <= max_width + 0.01 {
            return candidate;
        }
    }
    ellipsis.to_string()
}

/// The width of the line numbers' column.
fn number_width(measure: &dyn Measure) -> f32 {
    measure.width("0000", CODE_SIZE, FontWeight::NORMAL, true)
}

/// What the tray shows for stop `stop` of `way`, and its size.
pub fn content(
    way: &Way,
    stop: usize,
    buttons: f32,
    colors: &PartsColors,
    measure: &dyn Measure,
) -> TrayContent {
    let s = &way.stops[stop];
    let lines = code_lines(&s.path, &s.code, s.line);
    let place = format!("{}:{}", s.path, s.line);
    let open_w = measure.width(OPEN_FILE_LABEL, OPEN_FILE_SIZE, FontWeight::MEDIUM, false);
    let place_w = measure.width(&place, PLACE_SIZE, FontWeight::NORMAL, true);
    let code_w = lines
        .iter()
        .map(|l| measure.width(&l.text(), CODE_SIZE, FontWeight::BOLD, true))
        .fold(0.0, f32::max)
        .min(760.0);
    let extra_wrap_rows: usize = lines
        .iter()
        .map(|l| {
            let chars = l.text().chars().count();
            if chars > 150 {
                2
            } else if chars > 86 {
                1
            } else {
                0
            }
        })
        .sum::<usize>()
        .min(3);
    let well_w = (2.0 * WELL_PAD + number_width(measure) + 14.0 + code_w)
        .max(2.0 * WELL_PAD + open_w + 4.0 + OPEN_FILE_GAP + place_w)
        + 8.0;
    TrayContent {
        side: s.side.map_or(colors.accent, |side| colors.part_color(side)),
        width: 2.0 * PAD + buttons + COLUMN_GAP + well_w,
        height: 2.0 * PAD
            + 2.0 * WELL_PAD
            + PLACE_ROW
            + (lines.len() + extra_wrap_rows).max(LEAST_ROWS) as f32 * CODE_ROW,
        lines,
        place,
        numbers: false,
        part: false,
        scroll: None,
    }
}

/// True when `stop` of `way` shows a line range (a file lesson part or a
/// change hunk) at full strength rather than a single lit line with
/// surrounding context.
pub fn is_part_stop(way: &Way, stop: &WayStop) -> bool {
    matches!(way.source, WaySource::Lesson(_) | WaySource::Change) || stop.last > stop.line
}

/// How many code lines a part stop displays before scrolling.
pub fn part_stop_line_count(way: &Way, stop: &WayStop) -> usize {
    if way.source == WaySource::Change {
        stop.code.len()
    } else {
        stop.code
            .iter()
            .filter(|(n, _)| *n >= stop.line && *n <= stop.last)
            .count()
    }
}

/// How far a stop's line range can scroll in the walk tray, in rows.
pub fn stop_scroll_most(way: &Way, stop: usize, room: (f32, f32)) -> usize {
    let Some(s) = way.stops.get(stop) else {
        return 0;
    };
    if !is_part_stop(way, s) {
        return 0;
    }
    let total = part_stop_line_count(way, s);
    total.saturating_sub(block_rows(room))
}

/// What the tray shows for stop `stop` of `way` at `scroll` rows: for a
/// lesson/change/range stop, renders at full strength with a `ScrollView`
/// capped at `block_rows(room)`; for a single-line stop, delegates to
/// `content`.
#[allow(clippy::too_many_arguments, reason = "what a stop's tray needs")]
pub fn stop_content(
    way: &Way,
    stop: usize,
    scroll: usize,
    room: (f32, f32),
    buttons: f32,
    colors: &PartsColors,
    measure: &dyn Measure,
) -> TrayContent {
    let s = &way.stops[stop];
    if !is_part_stop(way, s) {
        return content(way, stop, buttons, colors, measure);
    }
    let cached = if way.source == WaySource::Change {
        colored_cached(&s.path, &s.code, None, Some(&s.diff_kinds))
    } else {
        let chosen: Vec<(u32, String)> = s
            .code
            .iter()
            .filter(|(number, _)| *number >= s.line && *number <= s.last)
            .cloned()
            .collect();
        colored_cached(&s.path, &chosen, None, None)
    };
    let all = &cached.lines;
    let total = all.len();
    let max_rows = block_rows(room);
    let rows = max_rows.min(total.max(1));
    let scroll = scroll.min(total.saturating_sub(rows));
    let place = if s.last > s.line {
        format!("{}:{}-{}", s.path, s.line, s.last)
    } else if s.line > 0 {
        format!("{}:{}", s.path, s.line)
    } else {
        s.path.clone()
    };
    let open_w = measure.width(OPEN_FILE_LABEL, OPEN_FILE_SIZE, FontWeight::MEDIUM, false);
    let place_w = measure.width(&place, PLACE_SIZE, FontWeight::NORMAL, true);
    let code_w = max_code_width(&cached.width_probes, FontWeight::NORMAL, measure);
    let scrolls = total > rows;
    let well_w = (2.0 * WELL_PAD + number_width(measure) + 14.0 + code_w)
        .max(2.0 * WELL_PAD + open_w + 4.0 + OPEN_FILE_GAP + place_w)
        + 8.0
        + if scrolls { BAR_ROOM } else { 0.0 };
    TrayContent {
        side: s.side.map_or(colors.accent, |side| colors.part_color(side)),
        width: 2.0 * PAD + buttons + COLUMN_GAP + well_w,
        height: 2.0 * PAD + 2.0 * WELL_PAD + PLACE_ROW + rows.max(LEAST_ROWS) as f32 * CODE_ROW,
        lines: all.iter().skip(scroll).take(rows).cloned().collect(),
        place,
        numbers: true,
        part: true,
        scroll: scrolls.then_some(ScrollView {
            total,
            shown: rows,
            at: scroll,
        }),
    }
}

/// The tray's box for `width` by `height` in a window of `room`: centered,
/// `INSET` above its bottom, and never wider than the window allows.
pub fn tray_box(width: f32, height: f32, room: (f32, f32)) -> Bounds<f32> {
    tray_box_above(width, height, room, room.1 - INSET)
}

/// The same with its bottom at `bottom`.
pub fn tray_box_above(width: f32, height: f32, room: (f32, f32), bottom: f32) -> Bounds<f32> {
    let width = width.min(room.0 - 2.0 * INSET);
    Bounds {
        origin: point((room.0 - width) / 2.0, bottom - height),
        size: size(width, height),
    }
}

// ---------------------------------------------------------------------------
// A block's code (a click on a block)
// ---------------------------------------------------------------------------

/// The buttons' room to pass for a tray with no buttons (a block's code):
/// the well then starts where the buttons would.
pub const NO_BUTTONS: f32 = -COLUMN_GAP;

/// The most lines of a block's code the tray keeps.
const BLOCK_MOST_LINES: usize = 400;

/// The code of a clicked block: its own lines, read from its file.
#[derive(Clone, Debug, PartialEq)]
pub struct BlockCode {
    pub at: und_core::layout_parts::BlockRef,
    pub path: String,
    pub code: Vec<(u32, String)>,
}

impl BlockCode {
    /// The lines `start` to `end` of `text` (all of it without them), at
    /// most `BLOCK_MOST_LINES`.
    pub fn of(
        at: und_core::layout_parts::BlockRef,
        path: &str,
        text: &str,
        start: Option<u32>,
        end: Option<u32>,
    ) -> Self {
        let first = start.unwrap_or(1).max(1);
        let last = end.unwrap_or(u32::MAX).max(first);
        let code = text
            .lines()
            .enumerate()
            .map(|(n, line)| {
                (
                    n as u32 + 1,
                    line.replace('\t', "    ").trim_end().to_string(),
                )
            })
            .filter(|(n, _)| *n >= first && *n <= last)
            .take(BLOCK_MOST_LINES)
            .collect();
        Self {
            at,
            path: path.to_string(),
            code,
        }
    }
}

/// The rows of code a block's tray shows at most: a third of the window's
/// height.
pub fn block_rows(room: (f32, f32)) -> usize {
    let room_for_code = room.1 / 3.0 - 2.0 * PAD - 2.0 * WELL_PAD - PLACE_ROW;
    ((room_for_code / CODE_ROW).floor() as usize).max(3)
}

/// How far a block's code can scroll, in rows.
pub fn block_scroll_most(code: &BlockCode, room: (f32, f32)) -> usize {
    code.code.len().saturating_sub(block_rows(room))
}

/// What the tray shows of a block's code scrolled by `scroll` rows, and its
/// size: as wide as the widest line, as tall as its rows up to a third of
/// the window.
pub fn block_content(
    code: &BlockCode,
    scroll: usize,
    room: (f32, f32),
    colors: &PartsColors,
    measure: &dyn Measure,
) -> TrayContent {
    let cached = colored_cached(&code.path, &code.code, None, None);
    let all = &cached.lines;
    let rows = block_rows(room).min(all.len().max(1));
    let scroll = scroll.min(all.len().saturating_sub(rows));
    let place = match (code.code.first(), code.code.last()) {
        (Some((first, _)), Some((last, _))) if first != last => {
            format!("{}:{first}-{last}", code.path)
        }
        (Some((first, _)), _) => format!("{}:{first}", code.path),
        _ => code.path.clone(),
    };
    let open_w = measure.width(OPEN_FILE_LABEL, OPEN_FILE_SIZE, FontWeight::MEDIUM, false);
    let place_w = measure.width(&place, PLACE_SIZE, FontWeight::NORMAL, true);
    let code_w = max_code_width(&cached.width_probes, FontWeight::NORMAL, measure);
    let scrolls = all.len() > rows;
    let well_w = (2.0 * WELL_PAD + number_width(measure) + 14.0 + code_w)
        .max(2.0 * WELL_PAD + open_w + 4.0 + OPEN_FILE_GAP + place_w)
        + 8.0
        + if scrolls { BAR_ROOM } else { 0.0 };
    TrayContent {
        scroll: scrolls.then_some(ScrollView {
            total: all.len(),
            shown: rows,
            at: scroll,
        }),
        lines: all.iter().skip(scroll).take(rows).cloned().collect(),
        place,
        side: colors.accent,
        width: 2.0 * PAD + well_w,
        height: 2.0 * PAD + 2.0 * WELL_PAD + PLACE_ROW + rows.max(LEAST_ROWS) as f32 * CODE_ROW,
        numbers: true,
        part: false,
    }
}

/// The trimmed, dedented, cut lines of one stop, without syntax highlighting,
/// so `steady_size` can scan every stop in a walk sequence cheaply.
fn stop_lines_text(code: &[(u32, String)], line: u32) -> Vec<String> {
    let chosen: Vec<(u32, &str)> = code
        .iter()
        .filter(|(number, _)| *number + AROUND >= line && *number <= line + AROUND)
        .map(|(number, text)| (*number, text.as_str()))
        .collect();
    let indent = chosen
        .iter()
        .filter(|(_, text)| !text.trim().is_empty())
        .map(|(_, text)| text.len() - text.trim_start().len())
        .min()
        .unwrap_or(0);
    let mut lines: Vec<(u32, String)> = chosen
        .into_iter()
        .map(|(number, text)| {
            let dedented: String = text.chars().skip(indent).collect();
            let shown = if dedented.chars().count() > MOST_CHARS {
                let mut s: String = dedented.chars().take(MOST_CHARS - 1).collect();
                s.push('…');
                s
            } else {
                dedented
            };
            (number, shown)
        })
        .collect();
    let empty = |(number, text): &(u32, String)| *number != line && text.trim().is_empty();
    while lines.first().is_some_and(empty) {
        lines.remove(0);
    }
    while lines.last().is_some_and(empty) {
        lines.pop();
    }
    lines.into_iter().map(|(_, text)| text).collect()
}

/// The dedented, cut lines of a range stop (`from..=to`), or all lines of a
/// change hunk (`all_lines == true`), without syntax highlighting, so
/// `steady_size` can scan every stop cheaply.
fn part_lines_text(code: &[(u32, String)], from: u32, to: u32, all_lines: bool) -> Vec<String> {
    let chosen: Vec<&str> = code
        .iter()
        .filter(|(number, _)| all_lines || (*number >= from && *number <= to))
        .map(|(_, text)| text.as_str())
        .collect();
    let indent = chosen
        .iter()
        .filter(|text| !text.trim().is_empty())
        .map(|text| text.len() - text.trim_start().len())
        .min()
        .unwrap_or(0);
    chosen
        .into_iter()
        .map(|text| {
            let dedented: String = text.chars().skip(indent).collect();
            if dedented.chars().count() > MOST_CHARS {
                let mut s: String = dedented.chars().take(MOST_CHARS - 1).collect();
                s.push('…');
                s
            } else {
                dedented
            }
        })
        .collect()
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct SteadyScanKey {
    cap: usize,
    ways_hash: u64,
    way_count: usize,
}

#[derive(Clone, Debug)]
struct SteadyScan {
    widest_line: String,
    widest_place: String,
    max_lines: usize,
    any_scrolls: bool,
    any_bold: bool,
}

const STEADY_CACHE_MAX: usize = 32;

thread_local! {
    static STEADY_CACHE: RefCell<HashMap<SteadyScanKey, SteadyScan>> =
        RefCell::new(HashMap::new());
}

fn hash_way_for_steady(w: &Way, h: &mut DefaultHasher) {
    std::mem::discriminant(&w.source).hash(h);
    w.stops.len().hash(h);
    for stop in &w.stops {
        stop.path.hash(h);
        stop.line.hash(h);
        stop.last.hash(h);
        stop.code.len().hash(h);
        for (n, text) in &stop.code {
            n.hash(h);
            text.hash(h);
        }
    }
}

/// One steady `(width, height)` for the whole walk (and across all commands
/// or requests in `sequence` when walking a sequence), so the centered tray
/// and its `<` / `>` buttons do not shift between stops. `max_rows` caps the
/// tray height so long lesson parts scroll inside the well.
pub fn steady_size(
    way: &Way,
    sequence: &[Option<Way>],
    current: &TrayContent,
    buttons: f32,
    max_rows: usize,
    measure: &dyn Measure,
) -> (f32, f32) {
    let cap = max_rows.max(LEAST_ROWS);
    let key = {
        let mut h = DefaultHasher::new();
        let way_count = if sequence.is_empty() {
            hash_way_for_steady(way, &mut h);
            1
        } else {
            let mut count = 0usize;
            for w in sequence.iter().flatten() {
                hash_way_for_steady(w, &mut h);
                count += 1;
            }
            count
        };
        SteadyScanKey {
            cap,
            ways_hash: h.finish(),
            way_count,
        }
    };
    let scan = STEADY_CACHE.with(|cache| cache.borrow().get(&key).cloned());
    let scan = match scan {
        Some(hit) => hit,
        None => {
            let mut widest_line = String::new();
            let mut widest_line_chars = 0usize;
            let mut widest_place = String::new();
            let mut widest_place_chars = 0usize;
            let mut max_lines = LEAST_ROWS;
            let mut any_scrolls = false;
            let mut any_bold = false;
            let mut scan_way = |w: &Way| {
                for stop in &w.stops {
                    let part = is_part_stop(w, stop);
                    let place = if part && stop.last > stop.line {
                        format!("{}:{}-{}", stop.path, stop.line, stop.last)
                    } else {
                        format!("{}:{}", stop.path, stop.line)
                    };
                    let place_chars = place.chars().count();
                    if place_chars > widest_place_chars {
                        widest_place_chars = place_chars;
                        widest_place = place;
                    }
                    let lines = if part {
                        part_lines_text(
                            &stop.code,
                            stop.line,
                            stop.last,
                            w.source == WaySource::Change,
                        )
                    } else {
                        any_bold = true;
                        stop_lines_text(&stop.code, stop.line)
                    };
                    if part && lines.len() > cap {
                        any_scrolls = true;
                    }
                    max_lines = max_lines.max(lines.len().min(cap));
                    for text in lines {
                        let chars = text.chars().count();
                        if chars > widest_line_chars {
                            widest_line_chars = chars;
                            widest_line = text;
                        }
                    }
                }
            };
            if sequence.is_empty() {
                scan_way(way);
            } else {
                for w in sequence.iter().flatten() {
                    scan_way(w);
                }
            }
            let built = SteadyScan {
                widest_line,
                widest_place,
                max_lines,
                any_scrolls,
                any_bold,
            };
            STEADY_CACHE.with(|cache| {
                let mut map = cache.borrow_mut();
                if map.len() >= STEADY_CACHE_MAX {
                    map.clear();
                }
                map.insert(key, built.clone());
            });
            built
        }
    };
    let any_scrolls = scan.any_scrolls || current.scroll.is_some();
    let any_bold = scan.any_bold || !current.part;
    let code_weight = if any_bold {
        FontWeight::BOLD
    } else {
        FontWeight::NORMAL
    };
    let code_w = if scan.widest_line.is_empty() {
        0.0
    } else {
        measure
            .width(&scan.widest_line, CODE_SIZE, code_weight, true)
            .min(760.0)
    };
    let open_w = measure.width(OPEN_FILE_LABEL, OPEN_FILE_SIZE, FontWeight::MEDIUM, false);
    let place_w = if scan.widest_place.is_empty() {
        0.0
    } else {
        measure.width(&scan.widest_place, PLACE_SIZE, FontWeight::NORMAL, true)
    };
    let well_w = (2.0 * WELL_PAD + number_width(measure) + 14.0 + code_w)
        .max(2.0 * WELL_PAD + open_w + 4.0 + OPEN_FILE_GAP + place_w)
        + 8.0
        + if any_scrolls { BAR_ROOM } else { 0.0 };
    let width = (2.0 * PAD + buttons + COLUMN_GAP + well_w).max(current.width);
    let height =
        (2.0 * PAD + 2.0 * WELL_PAD + PLACE_ROW + scan.max_lines.max(LEAST_ROWS) as f32 * CODE_ROW)
            .max(current.height);
    (width, height)
}

/// Where the parts of the tray go in `r` with `buttons` of room for the
/// buttons: the buttons' left end and the middle line they share with the
/// first code row, and the well.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TrayPlaces {
    pub buttons_left: f32,
    pub row: f32,
    pub well: Bounds<f32>,
}

pub fn places(r: Bounds<f32>, buttons: f32) -> TrayPlaces {
    let top = r.origin.y + PAD;
    let first_row = top + WELL_PAD + PLACE_ROW + CODE_ROW / 2.0;
    let left = r.origin.x + PAD;
    let well_x = left + buttons + COLUMN_GAP;
    TrayPlaces {
        buttons_left: left,
        row: first_row,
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
/// `places(r, buttons)`.
pub fn inside_ops(
    r: Bounds<f32>,
    buttons: f32,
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
    let well = places(r, buttons).well;
    ops.push(DrawOp::Rect {
        bounds: well,
        radius: 8.0,
        fill: a(colors.canvas.opacity(0.55)),
        border: None,
        what: Thing::Tray,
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
    let open_box = open_file_bounds(r, buttons, content, measure);
    if let Some(ob) = open_box {
        ops.push(DrawOp::Text {
            text: OPEN_FILE_LABEL.to_string(),
            at: ob.origin,
            size: OPEN_FILE_SIZE,
            line_height: PLACE_ROW,
            color: a(colors.text_quiet),
            weight: FontWeight::MEDIUM,
            mono: false,
            halo: None,
            what: Thing::TrayOpenFile,
        });
    }
    let open_reserved = open_box.map_or(0.0, |ob| ob.size.width + 4.0 + OPEN_FILE_GAP);
    let max_place_w = (well.size.width - 2.0 * WELL_PAD - open_reserved).max(0.0);
    let place = fit_place(&content.place, max_place_w, measure);
    if !place.is_empty() {
        let place_w = measure.width(&place, PLACE_SIZE, FontWeight::NORMAL, true);
        ops.push(DrawOp::Text {
            text: place,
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
    }
    let numbers = number_width(measure);
    let x0 = well.origin.x + WELL_PAD + numbers + 14.0;
    let wrap_x = x0 + WRAP_HANG_PX;
    let right_pad = if content.scroll.is_some() {
        WELL_PAD + BAR_ROOM
    } else {
        WELL_PAD
    };
    let max_x = well.origin.x + well.size.width - right_pad;
    let show_numbers =
        well.origin.x + WELL_PAD + numbers <= well.origin.x + well.size.width - WELL_PAD;
    let top = well.origin.y + WELL_PAD + PLACE_ROW;
    let max_bottom = well.origin.y + well.size.height - WELL_PAD;
    let well_rows = ((max_bottom - top) / CODE_ROW).floor().max(1.0) as usize;
    let band_width = (well.size.width
        - 8.0
        - if content.scroll.is_some() {
            BAR_ROOM
        } else {
            0.0
        })
    .max(0.0);
    let mut cur_row = 0usize;
    for (n, line) in content.lines.iter().enumerate() {
        if cur_row >= well_rows {
            break;
        }
        let y = top + cur_row as f32 * CODE_ROW;
        let remaining_lines = content.lines.len().saturating_sub(n + 1);
        let spare_rows = well_rows.saturating_sub(cur_row + remaining_lines).max(1);
        let max_wrap_rows = if line.lit {
            spare_rows.min(3)
        } else {
            spare_rows.min(2)
        };
        let weight = if line.lit {
            FontWeight::BOLD
        } else {
            FontWeight::NORMAL
        };
        let wrapped = wrap_runs(
            &line.runs,
            x0,
            wrap_x,
            max_x,
            max_wrap_rows,
            weight,
            measure,
        );
        let row_span = wrapped.len().max(1);
        let span_h = row_span as f32 * CODE_ROW;

        if let Some(fill) = match line.kind {
            Some(DiffLineKind::Added) => Some(colors.diff_added),
            Some(DiffLineKind::Deleted) => Some(colors.diff_deleted),
            Some(DiffLineKind::Context) | None => None,
        } {
            ops.push(DrawOp::Rect {
                bounds: Bounds {
                    origin: point(well.origin.x + 4.0, y),
                    size: size(band_width, span_h),
                },
                radius: 4.0,
                fill: a(fill),
                border: None,
                what: Thing::PanelBand,
            });
        }
        if show_numbers && content.numbers && !line.lit && line.number > 0 {
            let number = line.number.to_string();
            let w = measure.width(&number, CODE_SIZE, FontWeight::NORMAL, true);
            ops.push(DrawOp::Text {
                text: number,
                at: point(well.origin.x + WELL_PAD + numbers - w, y),
                size: CODE_SIZE,
                line_height: CODE_ROW,
                color: a(colors.text_quiet.opacity(0.6)),
                weight: FontWeight::NORMAL,
                mono: true,
                halo: None,
                what: Thing::PanelCode,
            });
        }
        if line.lit {
            ops.push(DrawOp::Rect {
                bounds: Bounds {
                    origin: point(well.origin.x + 4.0, y),
                    size: size((well.size.width - 8.0).max(0.0), span_h),
                },
                radius: 4.0,
                fill: a(colors.accent.opacity(0.12)),
                border: None,
                what: Thing::PanelBand,
            });
            if show_numbers {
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
        }
        for (sub_idx, (row_x, runs)) in wrapped.iter().enumerate() {
            let row_y = y + sub_idx as f32 * CODE_ROW;
            let mut row_text = String::new();
            let mut styled_runs: Vec<(usize, Hsla)> = Vec::with_capacity(runs.len());
            for (text, token) in runs {
                if text.is_empty() {
                    continue;
                }
                let base = match token {
                    SyntaxToken::Plain if line.lit => colors.white,
                    _ => code.of_token(*token),
                };
                let color = a(if line.lit || content.part {
                    base
                } else {
                    base.opacity(OTHER_LINES)
                });
                row_text.push_str(text);
                if let Some((last_len, last_color)) = styled_runs.last_mut() {
                    if *last_color == color {
                        *last_len += text.len();
                        continue;
                    }
                }
                styled_runs.push((text.len(), color));
            }
            if !row_text.is_empty() {
                ops.push(DrawOp::StyledLine {
                    text: row_text,
                    runs: styled_runs,
                    at: point(*row_x, row_y),
                    size: CODE_SIZE,
                    line_height: CODE_ROW,
                    weight,
                    mono: true,
                    what: Thing::PanelCode,
                });
            }
        }
        cur_row += row_span;
    }
    if let Some(view) = content.scroll {
        let rows = content.lines.len().max(LEAST_ROWS);
        let track = bar_track(well, rows);
        // Code is cut at the top or the bottom: it fades out there, so it
        // is clear there is more.
        let width = (well.size.width - 8.0 - BAR_ROOM).max(0.0);
        let strip = FADE_HEIGHT / FADE_STEPS as f32;
        let most = view.total.saturating_sub(view.shown);
        for (cut, edge_y, from_top) in [
            (view.at > 0, track.origin.y, true),
            (view.at < most, track.origin.y + track.size.height, false),
        ] {
            if !cut {
                continue;
            }
            for step in 0..FADE_STEPS {
                // The strength is full at the cut and gone inside.
                let strength = 1.0 - (step as f32 + 0.5) / FADE_STEPS as f32;
                let y = if from_top {
                    edge_y + step as f32 * strip
                } else {
                    edge_y - (step as f32 + 1.0) * strip
                };
                ops.push(DrawOp::Rect {
                    bounds: Bounds {
                        origin: point(well.origin.x + 4.0, y),
                        size: size(width, strip),
                    },
                    radius: 0.0,
                    fill: a(colors.canvas.opacity(0.62 * strength)),
                    border: None,
                    what: Thing::PanelBand,
                });
            }
        }
        // The track, and the thumb on it.
        ops.push(DrawOp::Rect {
            bounds: track,
            radius: BAR_WIDTH / 2.0,
            fill: a(colors.text_quiet.opacity(0.14)),
            border: None,
            what: Thing::PanelBand,
        });
        ops.push(DrawOp::Rect {
            bounds: bar_thumb(track, view),
            radius: BAR_WIDTH / 2.0,
            fill: a(colors.text_quiet.opacity(0.7)),
            border: None,
            what: Thing::PanelBand,
        });
    }
    ops
}

/// A rounded rectangle as corners, clockwise on a screen.
pub(crate) fn rounded_outline(r: Bounds<f32>, radius: f32) -> Vec<Pt> {
    let radius = radius
        .min(r.size.width / 2.0)
        .min(r.size.height / 2.0)
        .max(0.0);
    let (x0, y0) = (r.origin.x, r.origin.y);
    let (x1, y1) = (x0 + r.size.width, y0 + r.size.height);
    let corners = [
        (point(x1 - radius, y0 + radius), -90.0_f32),
        (point(x1 - radius, y1 - radius), 0.0),
        (point(x0 + radius, y1 - radius), 90.0),
        (point(x0 + radius, y0 + radius), 180.0),
    ];
    let mut out = Vec::new();
    for (c, from) in corners {
        for i in 0..=8 {
            let a = (from + 90.0 * i as f32 / 8.0).to_radians();
            out.push(point(c.x + radius * a.cos(), c.y + radius * a.sin()));
        }
    }
    out
}

/// Paints the Liquid Glass surface sheen + directional 1px specular rim matching
/// `glass_ops` onto any GPUI panel, card, track, or code well.
///
/// Insets the 1px hairline stroke by 0.5px inside `bounds` so `overflow_hidden()`
/// never clips the bright top-left highlight or bottom-right catchlight.
pub(crate) fn paint_glass_surface_rim(
    window: &mut gpui::Window,
    bounds: Bounds<gpui::Pixels>,
    radius: f32,
    mode: crate::theme::ThemeMode,
    rim_strength: f32,
    top_sheen: f32,
    bottom_shade: f32,
) {
    use gpui::{fill, linear_color_stop, linear_gradient, px};

    let w = f32::from(bounds.size.width);
    let h = f32::from(bounds.size.height);
    if w < 2.0 || h < 2.0 {
        return;
    }
    let clamped_r = radius.min(w / 2.0).min(h / 2.0).max(0.0);
    let white = Hsla {
        h: 0.0,
        s: 0.0,
        l: 1.0,
        a: 1.0,
    };
    let black = Hsla {
        h: 0.0,
        s: 0.0,
        l: 0.0,
        a: 1.0,
    };

    if top_sheen > 0.0 || bottom_shade > 0.0 {
        let top_c = white.opacity(top_sheen.clamp(0.0, 1.0));
        let bot_c = black.opacity(bottom_shade.clamp(0.0, 1.0));
        window.paint_quad(
            fill(
                bounds,
                linear_gradient(
                    180.0,
                    linear_color_stop(top_c, 0.0),
                    linear_color_stop(bot_c, 1.0),
                ),
            )
            .corner_radii(px(clamped_r)),
        );
    }

    let ox = f32::from(bounds.origin.x);
    let oy = f32::from(bounds.origin.y);
    let inset = Bounds {
        origin: point(ox + 0.5, oy + 0.5),
        size: size((w - 1.0).max(1.0), (h - 1.0).max(1.0)),
    };
    let outline = rounded_outline(inset, (clamped_r - 0.5).max(0.0));
    let n = outline.len();
    // Batch consecutive rim segments in the same smooth opacity band into a
    // single GPU path so each glass surface submits ~8-12 paths instead of 36-54.
    let mut primary_tris: Vec<[Pt; 3]> = Vec::with_capacity(16);
    let mut primary_alpha: Option<f32> = None;
    let primary_base = match mode {
        crate::theme::ThemeMode::Dark => white,
        crate::theme::ThemeMode::Light => black,
    };
    let mut glint_tris: Vec<[Pt; 3]> = Vec::new();
    let mut glint_alpha: Option<f32> = None;

    let flush = |window: &mut gpui::Window,
                 tris: &mut Vec<[Pt; 3]>,
                 alpha: &mut Option<f32>,
                 base: Hsla| {
        if let Some(a) = alpha.take() {
            if !tris.is_empty() {
                crate::canvas::draw::shape::paint_triangles(window, tris, base.opacity(a));
                tris.clear();
            }
        }
    };

    for k in 0..n {
        let (a, b) = (outline[k], outline[(k + 1) % n]);
        let Some(pair) = crate::canvas::draw::shape::line_triangles(a, b, 1.0) else {
            continue;
        };
        let (nx, ny) = (b.y - a.y, -(b.x - a.x));
        let len = nx.hypot(ny).max(0.001);
        let toward = (nx / len) * -0.6 + (ny / len) * -0.8;
        match mode {
            crate::theme::ThemeMode::Dark => {
                let light =
                    0.10 + 0.55 * toward.max(0.0).powf(1.6) + 0.18 * (-toward).max(0.0).powf(2.2);
                let alpha = (light * rim_strength).clamp(0.0, 1.0);
                if primary_alpha.is_none_or(|cur| (cur - alpha).abs() >= 0.025) {
                    flush(window, &mut primary_tris, &mut primary_alpha, primary_base);
                    primary_alpha = Some(alpha);
                }
                primary_tris.extend(pair);
            }
            crate::theme::ThemeMode::Light => {
                // Crisp subtle dark hairline around the edge (stronger on bottom-right)
                // plus bright top-left specular catchlight so light-mode glass reads cleanly.
                let shade = 0.08 + 0.14 * (-toward).max(0.0).powf(1.5);
                let alpha = (shade * rim_strength).clamp(0.0, 0.32);
                if primary_alpha.is_none_or(|cur| (cur - alpha).abs() >= 0.02) {
                    flush(window, &mut primary_tris, &mut primary_alpha, primary_base);
                    primary_alpha = Some(alpha);
                }
                primary_tris.extend(pair);

                let glint = toward.max(0.0).powf(1.5);
                if glint > 0.05 {
                    let ga = (0.78 * glint * rim_strength).clamp(0.0, 0.92);
                    if glint_alpha.is_none_or(|cur| (cur - ga).abs() >= 0.03) {
                        flush(window, &mut glint_tris, &mut glint_alpha, white);
                        glint_alpha = Some(ga);
                    }
                    glint_tris.extend(pair);
                }
            }
        }
    }
    flush(window, &mut primary_tris, &mut primary_alpha, primary_base);
    flush(window, &mut glint_tris, &mut glint_alpha, white);
}

/// The tray's glass over what is drawn so far (`ops`), as the buttons'
/// glass (#311): a soft shadow, the picture under it drawn again a little
/// larger and brighter, a faint tint, and a hairline rim brighter toward
/// the light (top left).
pub fn glass_ops(
    ops: &mut Vec<DrawOp>,
    r: Bounds<f32>,
    radius: f32,
    opacity: f32,
    colors: &PartsColors,
) {
    if opacity <= 0.0 || r.size.width < 1.0 || r.size.height < 1.0 {
        return;
    }
    for i in 0..5 {
        let grow = 2.0 * i as f32;
        ops.push(DrawOp::Rect {
            bounds: Bounds {
                origin: point(r.origin.x - grow, r.origin.y + 4.0 - grow),
                size: size(r.size.width + 2.0 * grow, r.size.height + 2.0 * grow),
            },
            radius: radius + grow,
            fill: Hsla {
                a: 0.07 * (1.0 - i as f32 / 5.0) * opacity,
                ..colors.buttons.shadow
            },
            border: None,
            what: Thing::Tray,
        });
    }
    let outline = rounded_outline(r, radius);
    let lens = crate::canvas::draw::lens::lens_ops(
        ops,
        &outline,
        middle(r),
        colors.canvas,
        colors.white,
        opacity,
        Thing::Tray,
    );
    ops.extend(lens);
    ops.push(DrawOp::Polygon {
        points: outline.clone(),
        fill: colors.white.opacity(0.035 * opacity),
        edge: None,
        what: Thing::Tray,
    });
    let n = outline.len();
    for k in 0..n {
        let (a, b) = (outline[k], outline[(k + 1) % n]);
        let (nx, ny) = (b.y - a.y, -(b.x - a.x));
        let len = nx.hypot(ny).max(0.001);
        let toward = (nx / len) * -0.6 + (ny / len) * -0.8;
        let light = 0.10 + 0.55 * toward.max(0.0).powf(1.6) + 0.18 * (-toward).max(0.0).powf(2.2);
        ops.push(DrawOp::Line {
            from: a,
            to: b,
            width: 1.0,
            color: colors.white.opacity(light * opacity),
            what: Thing::Tray,
        });
    }
}

/// What the frame needs to move the tray: how long ago following began,
/// and after "done" the way and stop left and how long ago.
#[derive(Clone, Copy, Debug, Default)]
pub struct TrayMode<'a> {
    pub since_begin: Option<f32>,
    pub leaving: Option<(&'a Way, usize, f32)>,
    /// A clicked block's code: the code, how far it is scrolled in rows,
    /// seconds since it opened (or since it began to close), and whether it
    /// is closing.
    pub block: Option<(&'a BlockCode, usize, f32, bool)>,
    /// All ways in the current walk sequence (for example every command of a
    /// command-line tool, or every request of a tour), so the tray keeps one
    /// steady size across stops and across commands.
    pub sequence: &'a [Option<Way>],
    /// How far the active walk stop's code is scrolled in rows (for long
    /// lesson parts).
    pub scroll: usize,
    /// When `true`, hides the bottom code tray during a conceptual feature walk
    /// until the user toggles `"Show code"`, keeping only the `< > Got it` row.
    pub hide_walk_tray: bool,
}

// ---------------------------------------------------------------------------
// Motion
// ---------------------------------------------------------------------------

/// How long the drop takes to flow into the tray, and back.
pub const MORPH_IN: f32 = 0.42;
pub const MORPH_OUT: f32 = 0.36;
/// How long the tray takes to change its size between steps.
#[cfg(test)]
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
#[cfg(test)]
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
            }
            | DrawOp::StyledLine {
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
                let c = content(&way, stop, BUTTONS_WIDTH, &colors, &measure);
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
                    let ops = inside_ops(r, BUTTONS_WIDTH, &c, 1.0, &colors, &code, &measure);
                    let well = places(r, BUTTONS_WIDTH).well;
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
                    let p = places(r, BUTTONS_WIDTH);
                    assert!(p.buttons_left + BUTTONS_WIDTH < well.origin.x);
                    assert!(p.buttons_left >= r.origin.x);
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

    /// The frame of `picture` while its way at `bridge` is followed at
    /// `stop`, `begun` seconds after following began, or after "done"
    /// when `leaving`.
    #[allow(clippy::too_many_arguments)]
    fn frame_of(
        picture: &crate::canvas::parts::PartsPicture,
        bridge: usize,
        stop: usize,
        room: (f32, f32),
        begun: f32,
        leaving: bool,
        reduce_motion: bool,
        measure: &dyn Measure,
    ) -> crate::canvas::parts_frame::Frame {
        use crate::canvas::parts_follow::Following;
        use crate::canvas::parts_frame::{build_frame, FrameInput, PartsMode, FIRST_CAMERA};
        let colors = colors();
        let way = picture.ways[bridge].as_ref().unwrap();
        let commands = picture
            .commands
            .as_ref()
            .map(|commands| &commands.pages[commands.page].said);
        build_frame(
            &FrameInput {
                scene: &picture.scene,
                words: &picture.words,
                camera: FIRST_CAMERA,
                colors: &colors,
                size: room,
                t: 30.0,
                reduce_motion,
                pointer: None,
                press: None,
                follow: [None; 3],
                mode: PartsMode {
                    can_follow: true,
                    following: (!leaving).then_some(Following {
                        way,
                        stop,
                        since: 30.0,
                        came_from: None,
                    }),
                    commands,
                    tray: TrayMode {
                        since_begin: (!leaving).then_some(begun),
                        leaving: leaving.then_some((way, stop, begun)),
                        block: None,
                        ..Default::default()
                    },
                    ..Default::default()
                },
            },
            measure,
        )
    }

    /// The box of what `what` draws.
    fn drawn_box(
        frame: &crate::canvas::parts_frame::Frame,
        what: impl Fn(Thing) -> bool,
        measure: &dyn Measure,
    ) -> Option<Bounds<f32>> {
        let mut out: Option<Bounds<f32>> = None;
        for op in frame.ops.iter().filter(|op| what(op.what())) {
            let b = match op {
                DrawOp::Polygon { points, .. } => {
                    let (mut lo, mut hi) = (points[0], points[0]);
                    for p in points {
                        lo = point(lo.x.min(p.x), lo.y.min(p.y));
                        hi = point(hi.x.max(p.x), hi.y.max(p.y));
                    }
                    Bounds {
                        origin: lo,
                        size: size(hi.x - lo.x, hi.y - lo.y),
                    }
                }
                _ => match text_box(op, measure) {
                    Some(b) => b,
                    None => continue,
                },
            };
            out = Some(match out {
                None => b,
                Some(a) => {
                    let lo = point(a.origin.x.min(b.origin.x), a.origin.y.min(b.origin.y));
                    let hi = point(
                        (a.origin.x + a.size.width).max(b.origin.x + b.size.width),
                        (a.origin.y + a.size.height).max(b.origin.y + b.size.height),
                    );
                    Bounds {
                        origin: lo,
                        size: size(hi.x - lo.x, hi.y - lo.y),
                    }
                }
            });
        }
        out
    }

    /// The pictures and ways of the whole-frame tests: the sample's first
    /// request, and the first command of `fixtures/cli-rust` and of und.
    fn followed() -> Vec<(String, crate::canvas::parts::PartsPicture, usize)> {
        let (_, sample) = crate::canvas::parts::sample::picture("tray-frames");
        let mut out = vec![(
            "sample".to_string(),
            sample.clone(),
            sample.first_way().unwrap(),
        )];
        for name in ["cli-rust", "und"] {
            let root = crate::canvas::parts_commands::tests::folder(name);
            let picture = crate::canvas::parts_commands::tests::picture_of(&root, name);
            let first = picture.first_way().unwrap();
            out.push((name.to_string(), picture, first));
        }
        out
    }

    #[test]
    fn the_tray_covers_no_block_name_or_flag_and_the_sentence_is_the_title() {
        use crate::canvas::parts_frame::ActionKey;
        let measure = FontMeasure::new(&fonts_folder());
        let colors = colors();
        for (name, picture, bridge) in followed() {
            let way = picture.ways[bridge].as_ref().unwrap();
            for room in [(1280.0_f32, 800.0_f32), (1424.0, 838.0)] {
                for stop in 0..way.stops.len() {
                    let frame =
                        frame_of(&picture, bridge, stop, room, 30.0, false, false, &measure);
                    let place = format!("{name} {room:?} stop {stop}");
                    let tray = drawn_box(&frame, |what| what == Thing::Tray, &measure)
                        .unwrap_or_else(|| panic!("{place}: a tray"));
                    // Centered, inside the window, the picture keeps its width.
                    let right = room.0 - (tray.origin.x + tray.size.width);
                    assert!((tray.origin.x - right).abs() < 1.0, "{place}: centered");
                    assert!(tray.origin.y + tray.size.height <= room.1 - INSET + 1.0);
                    // Nothing of the picture under it.
                    for op in &frame.ops {
                        let covered = matches!(
                            op.what(),
                            Thing::Block(_)
                                | Thing::BlockName(_)
                                | Thing::FileName(_)
                                | Thing::GroundName(_)
                                | Thing::Flag(_)
                                | Thing::Sign(_)
                        );
                        if !covered {
                            continue;
                        }
                        let b = match op {
                            DrawOp::Polygon { points, .. } => {
                                let ys = points.iter().map(|p| p.y);
                                let xs = points.iter().map(|p| p.x);
                                let (x0, x1) = (
                                    xs.clone().fold(f32::MAX, f32::min),
                                    xs.fold(f32::MIN, f32::max),
                                );
                                let (y0, y1) = (
                                    ys.clone().fold(f32::MAX, f32::min),
                                    ys.fold(f32::MIN, f32::max),
                                );
                                Bounds {
                                    origin: point(x0, y0),
                                    size: size(x1 - x0, y1 - y0),
                                }
                            }
                            DrawOp::Ellipse { center, rx, ry, .. } => Bounds {
                                origin: point(center.x - rx, center.y - ry),
                                size: size(2.0 * rx, 2.0 * ry),
                            },
                            DrawOp::Rect { bounds, .. } => *bounds,
                            _ => match text_box(op, &measure) {
                                Some(b) => b,
                                None => continue,
                            },
                        };
                        assert!(!meet(&tray, &b), "{place}: the tray covers {:?}", op.what());
                    }
                    // The sentence is the title.
                    let title: String = frame
                        .ops
                        .iter()
                        .filter_map(|op| match op {
                            DrawOp::Text {
                                text,
                                what: Thing::TopLine,
                                ..
                            } => Some(text.as_str()),
                            _ => None,
                        })
                        .collect::<String>()
                        .split_whitespace()
                        .collect();
                    let said: String = crate::canvas::parts_follow::sentence(way, stop, &colors)
                        .iter()
                        .map(|piece| piece.text().to_string())
                        .collect::<String>()
                        .split_whitespace()
                        .collect();
                    assert_eq!(title, said, "{place}");
                    // Back and the next button stand in the tray, back first.
                    let buttons: Vec<(ActionKey, Bounds<f32>)> = frame
                        .ops
                        .iter()
                        .filter_map(|op| match op {
                            DrawOp::Button {
                                drawing,
                                what: Thing::Key(key),
                            } => Some((*key, drawing.ring.bounds)),
                            _ => None,
                        })
                        .collect();
                    assert_eq!(
                        buttons.first().map(|b| b.0),
                        Some(ActionKey::Back),
                        "{place}"
                    );
                    for (key, b) in &buttons {
                        assert!(inside(b, &tray), "{place}: {key:?} out of the tray");
                    }
                }
            }
        }
    }

    #[test]
    fn the_tray_flows_in_and_back_and_with_motion_less_only_fades() {
        let measure = FontMeasure::new(&fonts_folder());
        let (_, picture) = crate::canvas::parts::sample::picture("tray-motion");
        let bridge = picture.first_way().unwrap();
        let room = (1424.0, 838.0);
        let tray_of = |begun: f32, leaving: bool, rm: bool| {
            let frame = frame_of(&picture, bridge, 0, room, begun, leaving, rm, &measure);
            let tray = drawn_box(&frame, |what| what == Thing::Tray, &measure);
            let code = frame.ops.iter().any(|op| match op {
                DrawOp::Text {
                    what: Thing::PanelCode,
                    color,
                    ..
                } => color.a > 0.0,
                DrawOp::StyledLine {
                    what: Thing::PanelCode,
                    runs,
                    ..
                } => runs.iter().any(|(_, color)| color.a > 0.0),
                _ => false,
            });
            (tray, code)
        };
        let (rest, code) = tray_of(30.0, false, false);
        let rest = rest.unwrap();
        assert!(code);
        // At first a small drop, the code not yet in it.
        let (drop, code) = tray_of(0.05, false, false);
        let drop = drop.unwrap();
        assert!(drop.size.width < rest.size.width / 2.0, "{drop:?}");
        assert!(!code, "the code waits for the tray to land");
        // Landed: the tray's own box.
        let (landed, _) = tray_of(MORPH_IN + CODE_IN + 0.01, false, false);
        let landed = landed.unwrap();
        assert!((landed.size.width - rest.size.width).abs() < 1.0);
        // After "done" it flows back and is gone.
        let (going, _) = tray_of(0.2, true, false);
        assert!(going.unwrap().size.width < rest.size.width);
        assert!(tray_of(MORPH_OUT + 0.01, true, false).0.is_none());
        // Motion: Less: the tray is where it rests from the first frame on,
        // fading in; no drop.
        let (faded, _) = tray_of(0.0, false, true);
        if let Some(faded) = faded {
            assert!((faded.size.width - rest.size.width).abs() < 1.0);
        }
        let (half, _) = tray_of(LESS_FADE / 2.0, false, true);
        assert!((half.unwrap().size.width - rest.size.width).abs() < 1.0);
    }

    /// The sample's picture with the code of each of its blocks read from
    /// its files.
    fn sample_blocks() -> (crate::canvas::parts::PartsPicture, Vec<BlockCode>) {
        use crate::canvas::parts::sample;
        let (root, picture, index) = sample::picture_and_index("tray-block", &[sample::FILES]);
        sample::write(&root);
        let mut codes = Vec::new();
        for (g, ground) in picture.scene.grounds.iter().enumerate() {
            for (s, slab) in ground.slabs.iter().enumerate() {
                for (b, block) in slab.blocks.iter().enumerate() {
                    let node = &index.nodes()[block.node];
                    let Some(path) = node.path.clone() else {
                        continue;
                    };
                    let text = std::fs::read_to_string(root.join(&path)).unwrap();
                    let at = und_core::layout_parts::BlockRef {
                        ground: g,
                        slab: s,
                        block: b,
                    };
                    codes.push(BlockCode::of(
                        at,
                        &path,
                        &text,
                        node.start_line,
                        node.end_line,
                    ));
                }
            }
        }
        let _ = std::fs::remove_dir_all(&root);
        (picture, codes)
    }

    #[allow(clippy::too_many_arguments)]
    fn block_frame(
        picture: &crate::canvas::parts::PartsPicture,
        code: &BlockCode,
        scroll: usize,
        since: f32,
        closing: bool,
        room: (f32, f32),
        reduce_motion: bool,
        measure: &dyn Measure,
    ) -> crate::canvas::parts_frame::Frame {
        use crate::canvas::parts_frame::{build_frame, FrameInput, PartsMode, FIRST_CAMERA};
        let colors = colors();
        build_frame(
            &FrameInput {
                scene: &picture.scene,
                words: &picture.words,
                camera: FIRST_CAMERA,
                colors: &colors,
                size: room,
                t: 30.0,
                reduce_motion,
                pointer: None,
                press: None,
                follow: [None; 3],
                mode: PartsMode {
                    can_follow: true,
                    tray: TrayMode {
                        since_begin: None,
                        leaving: None,
                        block: Some((code, scroll, since, closing)),
                        ..Default::default()
                    },
                    ..Default::default()
                },
            },
            measure,
        )
    }

    #[test]
    fn a_block_s_code_shows_in_the_tray_covering_nothing_at_most_a_third_high() {
        let measure = FontMeasure::new(&fonts_folder());
        let (picture, codes) = sample_blocks();
        assert!(codes.len() >= 6);
        for code in &codes {
            assert!(!code.code.is_empty(), "{}", code.path);
            for room in [(1280.0_f32, 800.0_f32), (1424.0, 838.0)] {
                let frame = block_frame(&picture, code, 0, 30.0, false, room, false, &measure);
                let place = format!("{} {room:?}", code.path);
                let tray = drawn_box(&frame, |what| what == Thing::Tray, &measure)
                    .unwrap_or_else(|| panic!("{place}: a tray"));
                let made = frame.tray.map(|b| b.size).expect("a tray");
                assert!(
                    (made.width - tray.size.width).abs() < 0.01
                        && (made.height - tray.size.height).abs() < 0.01,
                    "{place}: {made:?} against {:?}",
                    tray.size
                );
                assert!(tray.size.height <= room.1 / 3.0 + 0.5, "{place}: {tray:?}");
                let right = room.0 - (tray.origin.x + tray.size.width);
                assert!((tray.origin.x - right).abs() < 1.0, "{place}: centered");
                // It covers no block, name, flag, sign, nor any button.
                for op in &frame.ops {
                    if !matches!(
                        op.what(),
                        Thing::Block(_)
                            | Thing::BlockName(_)
                            | Thing::FileName(_)
                            | Thing::GroundName(_)
                            | Thing::Flag(_)
                            | Thing::Key(_)
                            | Thing::KeyWords(_)
                    ) {
                        continue;
                    }
                    let b = match op {
                        DrawOp::Polygon { points, .. } => {
                            let (mut lo, mut hi) = (points[0], points[0]);
                            for p in points {
                                lo = point(lo.x.min(p.x), lo.y.min(p.y));
                                hi = point(hi.x.max(p.x), hi.y.max(p.y));
                            }
                            Bounds {
                                origin: lo,
                                size: size(hi.x - lo.x, hi.y - lo.y),
                            }
                        }
                        DrawOp::Button { drawing, .. } => drawing.ring.bounds,
                        _ => match text_box(op, &measure) {
                            Some(b) => b,
                            None => continue,
                        },
                    };
                    assert!(!meet(&tray, &b), "{place}: the tray covers {:?}", op.what());
                }
                // The block's own lines, numbered, and its file's place.
                let numbers: Vec<String> = frame
                    .ops
                    .iter()
                    .filter_map(|op| match op {
                        DrawOp::Text {
                            text,
                            what: Thing::PanelCode,
                            ..
                        } if text.chars().all(|c| c.is_ascii_digit()) => Some(text.clone()),
                        _ => None,
                    })
                    .collect();
                assert_eq!(
                    numbers.first(),
                    Some(&code.code[0].0.to_string()),
                    "{place}: from the block's first line"
                );
                let shown_place: String = frame
                    .ops
                    .iter()
                    .filter_map(|op| match op {
                        DrawOp::Text {
                            text,
                            what: Thing::PanelPlace,
                            ..
                        } => Some(text.as_str()),
                        _ => None,
                    })
                    .collect();
                assert!(
                    shown_place.starts_with(&code.path),
                    "{place}: {shown_place}"
                );
            }
        }
    }

    #[test]
    fn long_code_scrolls_inside_the_tray() {
        let measure = FontMeasure::new(&fonts_folder());
        let colors = colors();
        let at = und_core::layout_parts::BlockRef {
            ground: 0,
            slab: 0,
            block: 0,
        };
        let text: String = (1..=80).map(|n| format!("let line{n} = {n};\n")).collect();
        let code = BlockCode::of(at, "src/long.ts", &text, Some(10), Some(70));
        assert_eq!(code.code.len(), 61);
        let room = (1280.0, 800.0);
        let rows = block_rows(room);
        assert!(rows < 61);
        let top = block_content(&code, 0, room, &colors, &measure);
        assert_eq!(top.lines.len(), rows);
        assert_eq!(top.lines[0].number, 10);
        // A bar shows where the code in view is, only when there is more.
        let view = top.scroll.expect("long code has a scroll bar");
        assert_eq!((view.total, view.shown, view.at), (61, rows, 0));
        let short = BlockCode::of(at, "src/short.ts", "let a = 1;\n", None, None);
        let short = block_content(&short, 0, room, &colors, &measure);
        assert_eq!(short.scroll, None);
        assert!(top.height <= room.1 / 3.0 + 0.5);
        let down = block_content(&code, 5, room, &colors, &measure);
        assert_eq!(down.lines[0].number, 15);
        assert_eq!(down.width, top.width, "the tray keeps its width");
        // Never past the end.
        let most = block_scroll_most(&code, room);
        let end = block_content(&code, most + 10, room, &colors, &measure);
        assert_eq!(end.lines.last().unwrap().number, 70);
    }

    #[test]
    fn the_scroll_bar_shows_where_the_code_is_and_the_cut_edges_fade() {
        let measure = FontMeasure::new(&fonts_folder());
        let colors = colors();
        let code_colors = CodeColors::of(&ThemeTokens::static_noir());
        let at = und_core::layout_parts::BlockRef {
            ground: 0,
            slab: 0,
            block: 0,
        };
        let text: String = (1..=200).map(|n| format!("let line{n} = {n};\n")).collect();
        let code = BlockCode::of(at, "src/long.ts", &text, None, None);
        let room = (1280.0, 800.0);
        let most = block_scroll_most(&code, room);
        let bands = |scroll: usize| -> usize {
            let content = block_content(&code, scroll, room, &colors, &measure);
            let r = tray_box(content.width, content.height, room);
            inside_ops(
                r,
                NO_BUTTONS,
                &content,
                1.0,
                &colors,
                &code_colors,
                &measure,
            )
            .iter()
            .filter(|op| {
                matches!(
                    op,
                    DrawOp::Rect {
                        what: Thing::PanelBand,
                        ..
                    }
                )
            })
            .count()
        };
        // The track and the thumb always; a fade at each edge where code
        // is cut: the bottom at the start, both in the middle, the top at
        // the end.
        let (start, middle, end) = (bands(0), bands(most / 2), bands(most));
        assert_eq!(start, end);
        assert_eq!(middle, start + FADE_STEPS);
        let short = BlockCode::of(at, "src/short.ts", "let a = 1;\n", None, None);
        let content = block_content(&short, 0, room, &colors, &measure);
        let r = tray_box(content.width, content.height, room);
        let ops = inside_ops(
            r,
            NO_BUTTONS,
            &content,
            1.0,
            &colors,
            &code_colors,
            &measure,
        );
        assert!(
            ops.iter()
                .filter(|op| matches!(
                    op,
                    DrawOp::Rect {
                        what: Thing::PanelBand,
                        ..
                    }
                ))
                .count()
                <= 1,
            "code that fits has no bar and no fade"
        );
    }

    #[test]
    fn the_thumb_stands_for_the_rows_in_view_and_a_press_maps_back_to_a_row() {
        let track = Bounds {
            origin: point(100.0, 50.0),
            size: size(BAR_WIDTH, 200.0),
        };
        let view = |at| ScrollView {
            total: 100,
            shown: 10,
            at,
        };
        let top = bar_thumb(track, view(0));
        assert_eq!((top.origin.y, top.size.height), (50.0, 20.0));
        let bottom = bar_thumb(track, view(90));
        assert_eq!(bottom.origin.y + bottom.size.height, 250.0);
        let half = bar_thumb(track, view(45));
        assert!((half.origin.y - 140.0).abs() < 0.5);
        for at in [0, 1, 17, 45, 89, 90] {
            let thumb = bar_thumb(track, view(at));
            assert_eq!(row_at_thumb_top(track, view(at), thumb.origin.y), at);
        }
        assert_eq!(row_at_thumb_top(track, view(0), -500.0), 0);
        assert_eq!(row_at_thumb_top(track, view(0), 5000.0), 90);
    }

    #[test]
    fn a_block_s_tray_grows_out_of_it_and_flows_back_or_fades_with_motion_less() {
        let measure = FontMeasure::new(&fonts_folder());
        let (picture, codes) = sample_blocks();
        let code = &codes[0];
        let room = (1424.0, 838.0);
        let tray = |since: f32, closing: bool, rm: bool| {
            let frame = block_frame(&picture, code, 0, since, closing, room, rm, &measure);
            drawn_box(&frame, |what| what == Thing::Tray, &measure)
        };
        let rest = tray(30.0, false, false).unwrap();
        let early = tray(0.05, false, false).unwrap();
        assert!(early.size.width < rest.size.width / 2.0, "a drop first");
        assert!(
            tray(MORPH_OUT + 0.01, true, false).is_none(),
            "gone after closing"
        );
        let half = tray(LESS_FADE / 2.0, false, true).unwrap();
        assert!(
            (half.size.width - rest.size.width).abs() < 1.0,
            "no drop with Motion: Less"
        );
    }

    /// Writes a walk's step and a block's code on the sample, as the app
    /// draws them, into the folder `UND_TRAY_OUT` names, at 1424 by 838.
    #[test]
    #[ignore]
    fn tray_writes_the_stills() {
        use crate::canvas::parts_svg::to_svg;
        let Ok(out) = std::env::var("UND_TRAY_OUT") else {
            eprintln!("UND_TRAY_OUT is not set: nothing to write");
            return;
        };
        let out = std::path::PathBuf::from(out);
        std::fs::create_dir_all(&out).unwrap();
        let measure = FontMeasure::new(&fonts_folder());
        let colors = colors();
        let room = (1424.0, 838.0);
        let (picture, codes) = sample_blocks();
        let bridge = picture.first_way().unwrap();
        let walk = frame_of(&picture, bridge, 1, room, 30.0, false, false, &measure);
        std::fs::write(
            out.join("walk-step.svg"),
            to_svg(&walk.ops, room.0, room.1, colors.canvas, &fonts_folder()),
        )
        .unwrap();
        let code = codes.iter().max_by_key(|code| code.code.len()).unwrap();
        let block = block_frame(&picture, code, 0, 30.0, false, room, false, &measure);
        std::fs::write(
            out.join("block-code.svg"),
            to_svg(&block.ops, room.0, room.1, colors.canvas, &fonts_folder()),
        )
        .unwrap();
    }

    #[test]
    fn the_block_whose_code_shows_is_lit_and_tied_to_the_tray() {
        use crate::canvas::parts_frame::{build_frame, FrameInput, PartsMode, FIRST_CAMERA};
        let measure = FontMeasure::new(&fonts_folder());
        let (picture, codes) = sample_blocks();
        let colors = colors();
        let fills = |frame: &crate::canvas::parts_frame::Frame, thing: Thing| -> Vec<Hsla> {
            frame
                .ops
                .iter()
                .filter_map(|op| match op {
                    DrawOp::Polygon { fill, what, .. } if *what == thing => Some(*fill),
                    _ => None,
                })
                .collect()
        };
        for room in [(1280.0_f32, 800.0_f32), (1424.0, 838.0)] {
            let plain = build_frame(
                &FrameInput {
                    scene: &picture.scene,
                    words: &picture.words,
                    camera: FIRST_CAMERA,
                    colors: &colors,
                    size: room,
                    t: 30.0,
                    reduce_motion: true,
                    pointer: None,
                    press: None,
                    follow: [None; 3],
                    mode: PartsMode {
                        can_follow: true,
                        ..Default::default()
                    },
                },
                &measure,
            );
            for code in &codes {
                let block = Thing::Block(code.at);
                let shown = block_frame(&picture, code, 0, 30.0, false, room, true, &measure);
                assert_ne!(
                    fills(&shown, block),
                    fills(&plain, block),
                    "{} {room:?}: the block is lit",
                    code.path
                );
                let tray = shown.tray.unwrap();
                let leader = shown.ops.iter().find_map(|op| match op {
                    DrawOp::Line {
                        from,
                        to,
                        what: Thing::TrayLeader,
                        ..
                    } => Some((*from, *to)),
                    _ => None,
                });
                let (from, to) =
                    leader.unwrap_or_else(|| panic!("{} {room:?}: a leader", code.path));
                assert!(
                    (to.y - tray.origin.y).abs() < 1.0,
                    "it ends on the tray's top edge"
                );
                assert!(from.y < to.y, "it comes from the block, above");
                // While the drop still flows, no line yet.
                let flowing = block_frame(&picture, code, 0, 0.05, false, room, false, &measure);
                assert!(!flowing.ops.iter().any(|op| op.what() == Thing::TrayLeader));
            }
        }
    }

    #[test]
    fn the_leader_to_the_tray_crosses_no_ground_name() {
        // On a real picture the line from the chosen block ran straight
        // down through the name of the ground below it (#507).
        let measure = FontMeasure::new(&fonts_folder());
        let (picture, codes) = sample_blocks();
        for room in [(1100.0_f32, 720.0_f32), (1424.0, 838.0), (1920.0, 1080.0)] {
            for code in &codes {
                let shown = block_frame(&picture, code, 0, 30.0, false, room, true, &measure);
                let Some((from, to)) = shown.ops.iter().find_map(|op| match op {
                    DrawOp::Line {
                        from,
                        to,
                        what: Thing::TrayLeader,
                        ..
                    } => Some((*from, *to)),
                    _ => None,
                }) else {
                    continue;
                };
                for op in &shown.ops {
                    if !matches!(op.what(), Thing::GroundName(_) | Thing::FileName(_)) {
                        continue;
                    }
                    let b = crate::canvas::parts_frame::op_bounds(op, &measure).unwrap();
                    // Sample the line: no point of it inside the name.
                    for k in 0..=100 {
                        let s = k as f32 / 100.0;
                        let p = (from.x + (to.x - from.x) * s, from.y + (to.y - from.y) * s);
                        assert!(
                            !(p.0 > b.origin.x
                                && p.0 < b.origin.x + b.size.width
                                && p.1 > b.origin.y
                                && p.1 < b.origin.y + b.size.height),
                            "{} {room:?}: the leader runs through {op:?}",
                            code.path
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn the_leader_to_the_tray_crosses_no_file_name_on_a_crowded_app() {
        // #512: When many file names lie between a chosen block and the code
        // tray so no straight ray avoids them all, the leader still crosses
        // no file name or ground name (any crossed file name moves or is left
        // out).
        let measure = FontMeasure::new(&fonts_folder());
        let mut owned: Vec<(String, String)> = Vec::new();
        let mut imports = String::new();
        let mut calls = String::new();
        for name in [
            "UserActionsMenu",
            "AppSidebar",
            "DeleteUser",
            "EditUser",
            "UserSettings",
            "DeleteAccount",
            "Dashboard",
            "Login",
            "SignUp",
            "Admin",
            "Items",
            "Layout",
        ] {
            imports.push_str(&format!("import {{ {name} }} from './{name}';\n"));
            calls.push_str(&format!("  {name}();\n"));
            owned.push((
                format!("src/{name}.tsx"),
                format!(
                    "import {{ fetchUsers }} from './sdk.gen';\n\
                     export function {name}() {{ return fetchUsers(); }}\n\
                     export function {name}Detail() {{ return fetchUsers(); }}\n"
                ),
            ));
        }
        let main = format!("{imports}export function start() {{\n{calls}}}\nstart();\n");
        let mut files: Vec<(&str, &str)> = vec![
            (
                "package.json",
                "{ \"name\": \"many-files-tray\", \"dependencies\": { \"react\": \"^19.0.0\" } }\n",
            ),
            ("src/main.tsx", main.as_str()),
            (
                "src/sdk.gen.ts",
                "export async function fetchUsers() { return fetch('/users'); }\n\
                 export async function updateUser() { return fetch('/users/me', { method: 'PATCH' }); }\n",
            ),
            (
                "backend/pyproject.toml",
                "[project]\nname = \"srv\"\nversion = \"0.1.0\"\ndependencies = [\"fastapi>=0.115\"]\n",
            ),
            ("backend/app/__init__.py", ""),
            (
                "backend/app/main.py",
                "from fastapi import FastAPI\nfrom .users import router\napp = FastAPI()\napp.include_router(router)\n",
            ),
            (
                "backend/app/users.py",
                "from fastapi import APIRouter\nrouter = APIRouter()\n@router.get('/users')\ndef read_users(): return []\n@router.patch('/users/me')\ndef update_user(): return {}\n",
            ),
        ];
        for (path, text) in &owned {
            files.push((path.as_str(), text.as_str()));
        }
        let (_root, picture, index) =
            crate::canvas::parts::sample::picture_and_index("many-files-tray", &[&files]);
        let mut codes = Vec::new();
        for (g, ground) in picture.scene.grounds.iter().enumerate() {
            for (s, slab) in ground.slabs.iter().enumerate() {
                for (b, block) in slab.blocks.iter().enumerate() {
                    let node = &index.nodes()[block.node];
                    let Some(path) = node.path.as_deref() else {
                        continue;
                    };
                    let Some((_, text)) = files.iter().find(|(p, _)| *p == path) else {
                        continue;
                    };
                    codes.push(BlockCode::of(
                        und_core::layout_parts::BlockRef {
                            ground: g,
                            slab: s,
                            block: b,
                        },
                        path,
                        text,
                        node.start_line,
                        node.end_line,
                    ));
                }
            }
        }
        assert!(codes.len() >= 10, "{} codes", codes.len());
        for room in [(1100.0_f32, 720.0_f32), (1424.0, 838.0), (1920.0, 1080.0)] {
            for code in &codes {
                let shown = block_frame(&picture, code, 0, 30.0, false, room, true, &measure);
                let Some((from, to)) = shown.ops.iter().find_map(|op| match op {
                    DrawOp::Line {
                        from,
                        to,
                        what: Thing::TrayLeader,
                        ..
                    } => Some((*from, *to)),
                    _ => None,
                }) else {
                    continue;
                };
                for op in &shown.ops {
                    if !matches!(op.what(), Thing::GroundName(_) | Thing::FileName(_)) {
                        continue;
                    }
                    let b = crate::canvas::parts_frame::op_bounds(op, &measure).unwrap();
                    for k in 0..=100 {
                        let s = k as f32 / 100.0;
                        let p = (from.x + (to.x - from.x) * s, from.y + (to.y - from.y) * s);
                        assert!(
                            !(p.0 > b.origin.x
                                && p.0 < b.origin.x + b.size.width
                                && p.1 > b.origin.y
                                && p.1 < b.origin.y + b.size.height),
                            "{} {room:?}: the leader runs through {op:?}",
                            code.path
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn while_a_walk_s_tray_flows_back_the_buttons_wait_for_it() {
        let measure = FontMeasure::new(&fonts_folder());
        let (_, picture) = crate::canvas::parts::sample::picture("tray-leaving");
        let bridge = picture.first_way().unwrap();
        for rm in [false, true] {
            let gone = if rm { LESS_FADE } else { MORPH_OUT };
            let shown_buttons = |since: f32| -> usize {
                let frame = frame_of(
                    &picture,
                    bridge,
                    0,
                    (1424.0, 838.0),
                    since,
                    true,
                    rm,
                    &measure,
                );
                frame
                    .ops
                    .iter()
                    .filter(
                        |op| matches!(op, DrawOp::Button { drawing, .. } if drawing.opacity > 0.0),
                    )
                    .count()
            };
            assert_eq!(
                shown_buttons(0.02),
                0,
                "Motion: Less {rm}: no button under the tray"
            );
            assert!(
                shown_buttons(gone + 0.2) > 0,
                "Motion: Less {rm}: then the key row"
            );
        }
    }

    #[test]
    fn switching_the_picture_ends_the_tray_s_way_back_at_once() {
        let (root, picture) = crate::canvas::parts::sample::explained("tray-switch", |_| {});
        let mut state = crate::canvas::parts::PartsState::new();
        state.open(&root, Some(picture));
        assert!(state.show_by_feature());
        assert!(state.run_feature_action(crate::canvas::parts_frame::ActionKey::Walk));
        assert!(state.leave(false));
        assert!(state.mode_now().tray.1.is_some(), "the tray flows back");
        assert!(state.switch_exact());
        assert!(state.mode_now().tray.1.is_none(), "gone with the switch");
    }

    #[test]
    fn walk_file_key_is_leftmost_when_lesson_exists_and_omitted_when_absent_or_foreign() {
        use crate::canvas::parts_frame::{
            build_frame, ActionKey, FrameInput, PartsMode, FIRST_CAMERA,
        };
        let measure = FontMeasure::new(&fonts_folder());
        let colors = colors();
        let (picture, codes) = sample_blocks();
        let code = &codes[0];
        let room = (1280.0_f32, 800.0_f32);

        let keys_in =
            |file_key: Option<ActionKey>, foreign: bool| -> Vec<(ActionKey, Bounds<f32>)> {
                let frame = build_frame(
                    &FrameInput {
                        scene: &picture.scene,
                        words: &picture.words,
                        camera: FIRST_CAMERA,
                        colors: &colors,
                        size: room,
                        t: 30.0,
                        reduce_motion: true,
                        pointer: None,
                        press: None,
                        follow: [None; 3],
                        mode: PartsMode {
                            can_follow: true,
                            foreign,
                            file_key,
                            tray: TrayMode {
                                block: Some((code, 0, 30.0, false)),
                                ..Default::default()
                            },
                            ..Default::default()
                        },
                    },
                    &measure,
                );
                let tray = drawn_box(&frame, |what| what == Thing::Tray, &measure).expect("tray");
                let buttons: Vec<(ActionKey, Bounds<f32>)> = frame
                    .ops
                    .iter()
                    .filter_map(|op| match op {
                        DrawOp::Button {
                            drawing,
                            what: Thing::Key(key),
                        } => Some((*key, drawing.ring.bounds)),
                        _ => None,
                    })
                    .collect();
                for (key, b) in &buttons {
                    assert!(!meet(&tray, b), "{key:?} overlaps tray");
                }
                for pair in buttons.windows(2) {
                    assert!(
                        pair[0].1.origin.x + pair[0].1.size.width <= pair[1].1.origin.x + 0.5,
                        "buttons overlap or out of order: {:?} vs {:?}",
                        pair[0],
                        pair[1]
                    );
                }
                buttons
            };

        let with_lesson = keys_in(Some(ActionKey::WalkFile), false);
        assert_eq!(
            with_lesson.first().map(|(k, _)| *k),
            Some(ActionKey::WalkFile),
            "WalkFile must be leftmost in the code tray's key row"
        );
        assert_eq!(ActionKey::WalkFile.words(), "Walk this file");
        assert_eq!(ActionKey::WalkFile.label(), "W");

        let without_lesson = keys_in(None, false);
        assert!(!without_lesson
            .iter()
            .any(|(k, _)| *k == ActionKey::WalkFile));

        let foreign = keys_in(Some(ActionKey::WalkFile), true);
        assert!(!foreign.iter().any(|(k, _)| *k == ActionKey::WalkFile));
    }

    #[test]
    fn lesson_walk_frame_has_one_flag_full_strength_code_scroll_cap_and_smaller_long_title() {
        use crate::canvas::parts::sample;
        use crate::canvas::parts_follow::{lesson_way, Following};
        use crate::canvas::parts_frame::{
            build_frame, ActionKey, FrameInput, PartsMode, FIRST_CAMERA,
        };
        use und_core::enrich::{Lesson, Segment};

        let measure = FontMeasure::new(&fonts_folder());
        let colors = colors();
        let (root, picture, index) = sample::picture_and_index("lesson-frame", &[sample::FILES]);
        sample::write(&root);
        let api_path = "src/api.ts";
        let mut text = std::fs::read_to_string(root.join(api_path)).unwrap();
        for i in 1..=25 {
            text.push_str(&format!("export const extra{i} = {i};\n"));
        }
        let total_lines = text.lines().count() as u32;
        let long_sentence = "This part holds the client endpoints that send scan requests over HTTP, packaging each call's URL path and payload through the shared JSON helper so the rest of the web app can create scans, upload video blobs, inspect individual scans, list past scans, and delete old scans cleanly without duplicating fetch boilerplate.";
        assert!(long_sentence.chars().count() > 240);
        let lesson = Lesson {
            path: api_path.to_string(),
            parts: vec![
                Segment {
                    from: 1,
                    to: 1,
                    text: "Imports the JSON fetch helpers from client.".to_string(),
                },
                Segment {
                    from: 3,
                    to: total_lines,
                    text: long_sentence.to_string(),
                },
                Segment {
                    from: total_lines,
                    to: total_lines,
                    text: "Final exported constant at the bottom of the file.".to_string(),
                },
            ],
            text,
        };
        // Fix non-overlapping ranges: 1..=1, 3..=(total_lines - 1), total_lines..=total_lines.
        let mut lesson = lesson;
        lesson.parts[1].to = total_lines - 1;
        let way = lesson_way(&index, &picture.scene, api_path, &lesson);

        let room = (1280.0_f32, 800.0_f32);
        let build = |stop: usize, scroll: usize| {
            build_frame(
                &FrameInput {
                    scene: &picture.scene,
                    words: &picture.words,
                    camera: FIRST_CAMERA,
                    colors: &colors,
                    size: room,
                    t: 30.0,
                    reduce_motion: true,
                    pointer: None,
                    press: None,
                    follow: [None; 3],
                    mode: PartsMode {
                        can_follow: true,
                        following: Some(Following {
                            way: &way,
                            stop,
                            since: 30.0,
                            came_from: None,
                        }),
                        tray: TrayMode {
                            since_begin: Some(30.0),
                            scroll,
                            ..Default::default()
                        },
                        ..Default::default()
                    },
                },
                &measure,
            )
        };

        let mut title_sizes = Vec::new();
        for stop in 0..way.stops.len() {
            let frame = build(stop, 0);
            let place = format!("lesson stop {stop}");

            // Only 1 flag drawn, and it is for the current stop.
            let flags: std::collections::BTreeSet<usize> = frame
                .ops
                .iter()
                .filter_map(|op| match op.what() {
                    Thing::Flag(n) => Some(n),
                    _ => None,
                })
                .collect();
            assert_eq!(
                flags,
                std::collections::BTreeSet::from([stop]),
                "{place}: only the current part's flag is drawn"
            );

            // No "part X of Y" counter text anywhere.
            let all_text: String = frame
                .ops
                .iter()
                .filter_map(|op| match op {
                    DrawOp::Text { text, .. } => Some(text.as_str()),
                    _ => None,
                })
                .collect::<Vec<_>>()
                .join(" ")
                .to_lowercase();
            assert!(
                !all_text.contains(&format!("part {} of", stop + 1))
                    && !all_text.contains(&format!("of {}", way.stops.len())),
                "{place}: no counter text: {all_text}"
            );

            // Back / Next on earlier stops; Back / Done on last stop; never GotIt.
            let buttons: Vec<(ActionKey, Bounds<f32>)> = frame
                .ops
                .iter()
                .filter_map(|op| match op {
                    DrawOp::Button {
                        drawing,
                        what: Thing::Key(key),
                    } => Some((*key, drawing.ring.bounds)),
                    _ => None,
                })
                .collect();
            let expected_keys = if stop + 1 == way.stops.len() {
                vec![ActionKey::Back, ActionKey::Done]
            } else {
                vec![ActionKey::Back, ActionKey::Next]
            };
            assert_eq!(
                buttons.iter().map(|(k, _)| *k).collect::<Vec<_>>(),
                expected_keys,
                "{place}"
            );

            // Tray stays capped, centered, holds buttons, and covers no picture elements.
            let tray = drawn_box(&frame, |what| what == Thing::Tray, &measure).expect("tray");
            assert!(
                tray.size.height <= room.1 / 3.0 + 0.5,
                "{place}: tray too tall: {tray:?}"
            );
            for (key, b) in &buttons {
                assert!(inside(b, &tray), "{place}: {key:?} out of tray");
            }
            for op in &frame.ops {
                if !matches!(
                    op.what(),
                    Thing::Block(_)
                        | Thing::BlockName(_)
                        | Thing::FileName(_)
                        | Thing::GroundName(_)
                        | Thing::Flag(_)
                        | Thing::TopLine
                ) {
                    continue;
                }
                let b = match op {
                    DrawOp::Polygon { points, .. } => {
                        let (mut lo, mut hi) = (points[0], points[0]);
                        for p in points {
                            lo = point(lo.x.min(p.x), lo.y.min(p.y));
                            hi = point(hi.x.max(p.x), hi.y.max(p.y));
                        }
                        Bounds {
                            origin: lo,
                            size: size(hi.x - lo.x, hi.y - lo.y),
                        }
                    }
                    DrawOp::Ellipse { center, rx, ry, .. } => Bounds {
                        origin: point(center.x - rx, center.y - ry),
                        size: size(2.0 * rx, 2.0 * ry),
                    },
                    _ => match text_box(op, &measure) {
                        Some(b) => b,
                        None => continue,
                    },
                };
                assert!(!meet(&tray, &b), "{place}: tray overlaps {:?}", op.what());
            }

            // Record title font size.
            let title_size = frame
                .ops
                .iter()
                .find_map(|op| match op {
                    DrawOp::Text {
                        size,
                        what: Thing::TopLine,
                        ..
                    } => Some(*size),
                    _ => None,
                })
                .expect("title drawn");
            title_sizes.push(title_size);

            // Lesson code lines draw at full strength (opacity 1.0, not OTHER_LINES).
            let code_alphas: Vec<f32> = frame
                .ops
                .iter()
                .flat_map(|op| match op {
                    DrawOp::Text {
                        text,
                        color,
                        what: Thing::PanelCode,
                        ..
                    } if !text.chars().all(|c| c.is_ascii_digit()) => vec![color.a],
                    DrawOp::StyledLine {
                        runs,
                        what: Thing::PanelCode,
                        ..
                    } => runs.iter().map(|(_, color)| color.a).collect(),
                    _ => Vec::new(),
                })
                .collect();
            assert!(!code_alphas.is_empty(), "{place}: code lines drawn");
            assert!(
                code_alphas.iter().all(|&a| (a - 1.0).abs() < 0.01),
                "{place}: lesson code lines must be full strength, got {code_alphas:?}"
            );
        }

        // Stop 1 (>240 chars) uses a smaller title font size than stop 0 (<=240 chars).
        assert!(
            title_sizes[1] < title_sizes[0],
            "long sentence ({}) must use smaller title size than short sentence ({})",
            title_sizes[1],
            title_sizes[0]
        );

        // Long part (stop 1) scrolls within block_rows(room) without changing tray height.
        let top_content = stop_content(&way, 1, 0, room, BUTTONS_WIDTH, &colors, &measure);
        let rows = block_rows(room);
        assert!(top_content.part);
        assert_eq!(top_content.lines.len(), rows);
        assert_eq!(top_content.lines[0].number, 3);
        let scroll_view = top_content.scroll.expect("long lesson part has ScrollView");
        assert_eq!(scroll_view.shown, rows);
        assert_eq!(scroll_view.at, 0);

        let scrolled_content = stop_content(&way, 1, 4, room, BUTTONS_WIDTH, &colors, &measure);
        assert_eq!(scrolled_content.lines[0].number, 7);
        assert_eq!(scrolled_content.height, top_content.height);

        let frame_top = build(1, 0);
        let frame_scrolled = build(1, 4);
        assert_eq!(
            drawn_box(&frame_top, |w| w == Thing::Tray, &measure),
            drawn_box(&frame_scrolled, |w| w == Thing::Tray, &measure),
            "scrolling keeps tray bounds steady"
        );

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn change_walk_frame_draws_diff_tints_one_flag_zero_on_nowhere_and_scrolls_long_hunk() {
        use crate::canvas::parts::sample;
        use crate::canvas::parts_follow::{change_way, Following, StopOn};
        use crate::canvas::parts_frame::{
            build_frame, ActionKey, FrameInput, PartsColors, PartsMode, FIRST_CAMERA,
        };
        use crate::theme::ThemeTokens;
        use und_core::impact::{ChangeStatus, ChangedPart, DiffLine, Symbol};

        let measure = FontMeasure::new(&fonts_folder());
        let dark_colors = PartsColors::of(&ThemeTokens::static_noir());
        let light_colors = PartsColors::of(&ThemeTokens::alpine_milk());
        let (root, picture, index) = sample::picture_and_index("change-frame", &[sample::FILES]);

        // Stop 0: mapped function with added, deleted (shifted old_line), and context lines.
        let stop0 = ChangedPart {
            path: "src/api.ts".to_string(),
            status: ChangeStatus::Modified,
            from: 3,
            to: 6,
            function: Some(Symbol {
                id: "src/api.ts#createScan".to_string(),
                name: "createScan".to_string(),
            }),
            added_lines: 2,
            deleted_lines: 1,
            lines: vec![
                DiffLine {
                    kind: DiffLineKind::Context,
                    old_line: Some(30),
                    new_line: Some(3),
                    text: "export function createScan(name: string) {".to_string(),
                },
                DiffLine {
                    kind: DiffLineKind::Deleted,
                    old_line: Some(31),
                    new_line: None,
                    text: "  return post('/old', { name });".to_string(),
                },
                DiffLine {
                    kind: DiffLineKind::Added,
                    old_line: None,
                    new_line: Some(4),
                    text: "  const payload = { name };".to_string(),
                },
                DiffLine {
                    kind: DiffLineKind::Added,
                    old_line: None,
                    new_line: Some(5),
                    text: "  return post('/scans', payload);".to_string(),
                },
            ],
        };

        // Stop 1: deleted file (StopOn::Nowhere) with a long hunk (> block_rows)
        // and a >240-char sentence override to exercise smaller title sizing & scrolling.
        let mut long_lines = Vec::new();
        for i in 1..=30_u32 {
            long_lines.push(DiffLine {
                kind: DiffLineKind::Deleted,
                old_line: Some(i),
                new_line: None,
                text: format!("export const removed{i} = {i};"),
            });
        }
        let stop1 = ChangedPart {
            path: "src/gone.ts".to_string(),
            status: ChangeStatus::Deleted,
            from: 1,
            to: 30,
            function: None,
            added_lines: 0,
            deleted_lines: 30,
            lines: long_lines,
        };

        let long_said = "This deleted module previously held thirty legacy configuration constants used by the old ingestion pipeline before the project switched to the unified scan runner, so removing it cleans up dead exports across the repository without affecting any active requests.";
        assert!(long_said.chars().count() > 240);

        let way = change_way(
            &index,
            &picture.scene,
            &[stop0, stop1],
            &[None, Some(long_said.to_string())],
        );
        assert!(matches!(way.stops[0].on, StopOn::Block(_)));
        assert_eq!(way.stops[1].on, StopOn::Nowhere);

        let room = (1280.0_f32, 800.0_f32);
        let build = |stop: usize, scroll: usize, palette: &PartsColors| {
            build_frame(
                &FrameInput {
                    scene: &picture.scene,
                    words: &picture.words,
                    camera: FIRST_CAMERA,
                    colors: palette,
                    size: room,
                    t: 30.0,
                    reduce_motion: true,
                    pointer: None,
                    press: None,
                    follow: [None; 3],
                    mode: PartsMode {
                        can_follow: true,
                        following: Some(Following {
                            way: &way,
                            stop,
                            since: 30.0,
                            came_from: None,
                        }),
                        tray: TrayMode {
                            since_begin: Some(30.0),
                            scroll,
                            ..Default::default()
                        },
                        ..Default::default()
                    },
                },
                &measure,
            )
        };

        // Check dark & light tint bands in stop 0.
        for palette in [&dark_colors, &light_colors] {
            let content0 = stop_content(&way, 0, 0, room, BUTTONS_WIDTH, palette, &measure);
            assert!(content0.part);
            assert_eq!(content0.lines.len(), 4);
            assert_eq!(content0.lines[0].kind, Some(DiffLineKind::Context));
            assert_eq!(content0.lines[1].kind, Some(DiffLineKind::Deleted));
            assert_eq!(content0.lines[1].number, 31);
            assert_eq!(content0.lines[2].kind, Some(DiffLineKind::Added));
            assert_eq!(content0.lines[3].kind, Some(DiffLineKind::Added));

            let frame0 = build(0, 0, palette);
            let added_bands = frame0
                .ops
                .iter()
                .filter(|op| {
                    matches!(
                        op,
                        DrawOp::Rect {
                            fill,
                            what: Thing::PanelBand,
                            ..
                        } if *fill == palette.diff_added
                    )
                })
                .count();
            let deleted_bands = frame0
                .ops
                .iter()
                .filter(|op| {
                    matches!(
                        op,
                        DrawOp::Rect {
                            fill,
                            what: Thing::PanelBand,
                            ..
                        } if *fill == palette.diff_deleted
                    )
                })
                .count();
            assert_eq!(added_bands, 2, "two added lines get green tint bands");
            assert_eq!(deleted_bands, 1, "one deleted line gets red tint band");
        }

        let mut title_sizes = Vec::new();
        for stop in 0..way.stops.len() {
            let frame = build(stop, 0, &dark_colors);
            let place = format!("change stop {stop}");

            // Single flag on mapped block (stop 0); zero flags on StopOn::Nowhere (stop 1).
            let flags: std::collections::BTreeSet<usize> = frame
                .ops
                .iter()
                .filter_map(|op| match op.what() {
                    Thing::Flag(n) => Some(n),
                    _ => None,
                })
                .collect();
            if stop == 0 {
                assert_eq!(flags, std::collections::BTreeSet::from([0]), "{place}");
            } else {
                assert!(flags.is_empty(), "{place}: StopOn::Nowhere draws no flag");
            }

            // No "part X of Y" counter text anywhere.
            let all_text: String = frame
                .ops
                .iter()
                .filter_map(|op| match op {
                    DrawOp::Text { text, .. } => Some(text.as_str()),
                    _ => None,
                })
                .collect::<Vec<_>>()
                .join(" ")
                .to_lowercase();
            assert!(
                !all_text.contains(&format!("part {} of", stop + 1))
                    && !all_text.contains(&format!("of {}", way.stops.len())),
                "{place}: no counter text: {all_text}"
            );

            // Back / Next on stop 0; Back / Done on stop 1.
            let buttons: Vec<(ActionKey, Bounds<f32>)> = frame
                .ops
                .iter()
                .filter_map(|op| match op {
                    DrawOp::Button {
                        drawing,
                        what: Thing::Key(key),
                    } => Some((*key, drawing.ring.bounds)),
                    _ => None,
                })
                .collect();
            let expected = if stop == 0 {
                vec![ActionKey::Back, ActionKey::Next]
            } else {
                vec![ActionKey::Back, ActionKey::Done]
            };
            assert_eq!(
                buttons.iter().map(|(k, _)| *k).collect::<Vec<_>>(),
                expected,
                "{place}"
            );

            // Tray stays capped, holds buttons, and never overlaps picture or title elements.
            let tray = drawn_box(&frame, |what| what == Thing::Tray, &measure).expect("tray");
            assert!(
                tray.size.height <= room.1 / 3.0 + 0.5,
                "{place}: tray too tall: {tray:?}"
            );
            for (key, b) in &buttons {
                assert!(inside(b, &tray), "{place}: {key:?} out of tray");
            }
            for op in &frame.ops {
                if !matches!(
                    op.what(),
                    Thing::Block(_)
                        | Thing::BlockName(_)
                        | Thing::FileName(_)
                        | Thing::GroundName(_)
                        | Thing::Flag(_)
                        | Thing::TopLine
                ) {
                    continue;
                }
                let b = match op {
                    DrawOp::Polygon { points, .. } => {
                        let (mut lo, mut hi) = (points[0], points[0]);
                        for p in points {
                            lo = point(lo.x.min(p.x), lo.y.min(p.y));
                            hi = point(hi.x.max(p.x), hi.y.max(p.y));
                        }
                        Bounds {
                            origin: lo,
                            size: size(hi.x - lo.x, hi.y - lo.y),
                        }
                    }
                    DrawOp::Ellipse { center, rx, ry, .. } => Bounds {
                        origin: point(center.x - rx, center.y - ry),
                        size: size(2.0 * rx, 2.0 * ry),
                    },
                    _ => match text_box(op, &measure) {
                        Some(b) => b,
                        None => continue,
                    },
                };
                assert!(!meet(&tray, &b), "{place}: tray overlaps {:?}", op.what());
            }

            let title_size = frame
                .ops
                .iter()
                .find_map(|op| match op {
                    DrawOp::Text {
                        size,
                        what: Thing::TopLine,
                        ..
                    } => Some(*size),
                    _ => None,
                })
                .expect("title drawn");
            title_sizes.push(title_size);
        }

        // Long sentence (>240 chars) uses smaller title font size than short sentence.
        assert!(title_sizes[1] < title_sizes[0]);

        // Long hunk on stop 1 scrolls via ScrollView capped at block_rows without height shift.
        let rows = block_rows(room);
        let top_content = stop_content(&way, 1, 0, room, BUTTONS_WIDTH, &dark_colors, &measure);
        assert_eq!(top_content.lines.len(), rows);
        assert_eq!(top_content.lines[0].number, 1);
        let sv = top_content.scroll.expect("long hunk scrolls");
        assert_eq!(sv.total, 30);
        assert_eq!(sv.shown, rows);
        assert_eq!(sv.at, 0);

        let scrolled = stop_content(&way, 1, 5, room, BUTTONS_WIDTH, &dark_colors, &measure);
        assert_eq!(scrolled.lines[0].number, 6);
        assert_eq!(scrolled.height, top_content.height);

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn code_lines_and_header_stay_inside_a_narrow_tray_well() {
        // #529: When the tray narrows (1100 px window or a shrink transition),
        // every rendered code run and the header path stay within the well's
        // inner bounds, truncating long lines with `…`.
        let measure = FontMeasure::new(&fonts_folder());
        let colors = colors();
        let long_line = "export async function postJson<T>(path: string, body?: unknown, options?: RequestInit): Promise<T> {";
        let code = BlockCode::of(
            und_core::layout_parts::BlockRef {
                ground: 0,
                slab: 0,
                block: 0,
            },
            "frontend/src/very/deep/nested/directory/structure/client/sdk.gen.ts",
            &format!("{long_line}\n  return fetch(path) as unknown as Promise<T>;\n}}\n"),
            Some(1),
            Some(3),
        );
        let content = block_content(&code, 0, (1100.0, 838.0), &colors, &measure);
        // Test narrow tray widths (both with a 1100 px window and a shrunk
        // tray during a step transition) with and without scroll bars.
        for (tray_w, buttons) in [(540.0_f32, NO_BUTTONS), (460.0, 220.0), (1036.0, 220.0)] {
            let tray = tray_box(tray_w, content.height, (1100.0, 838.0));
            let well = places(tray, buttons).well;
            let ops = inside_ops(
                tray,
                buttons,
                &content,
                1.0,
                &colors,
                &colors.code,
                &measure,
            );
            let right_limit = well.origin.x + well.size.width
                - WELL_PAD
                - if content.scroll.is_some() {
                    BAR_ROOM
                } else {
                    0.0
                };
            let mut saw_ellipsis = false;
            for op in &ops {
                let (text, at, size, weight, mono, what) = match op {
                    DrawOp::Text {
                        text,
                        at,
                        size,
                        weight,
                        mono,
                        what,
                        ..
                    }
                    | DrawOp::StyledLine {
                        text,
                        at,
                        size,
                        weight,
                        mono,
                        what,
                        ..
                    } => (text, at, size, weight, mono, what),
                    _ => continue,
                };
                let w = measure.width(text, *size, *weight, *mono);
                match what {
                    Thing::PanelCode => {
                        if text.contains('…') {
                            saw_ellipsis = true;
                        }
                        assert!(
                            at.x + w <= right_limit + 0.5,
                            "tray_w={tray_w} buttons={buttons}: code run {text:?} ends at {:.1} past well inner right {:.1}",
                            at.x + w,
                            right_limit
                        );
                    }
                    Thing::PanelPlace => {
                        assert!(
                            at.x >= well.origin.x + WELL_PAD - 0.5,
                            "tray_w={tray_w}: place {text:?} starts at {:.1} before well inner left {:.1}",
                            at.x,
                            well.origin.x + WELL_PAD
                        );
                        assert!(
                            at.x + w <= well.origin.x + well.size.width - WELL_PAD + 0.5,
                            "tray_w={tray_w}: place {text:?} ends at {:.1} past well inner right {:.1}",
                            at.x + w,
                            well.origin.x + well.size.width - WELL_PAD
                        );
                    }
                    _ => {}
                }
            }
            if tray_w <= 540.0 {
                assert!(saw_ellipsis, "tray_w={tray_w}: trimmed line ends with …");
            }
        }
        // Also check the real feature-walk transition at 1100 px (board B4),
        // where the outgoing wider step crossfades inside the narrower tray.
        let (root, picture) = crate::canvas::parts::sample::explained("tray-clip-b4", |_| {});
        let mut state = crate::canvas::parts::PartsState::new();
        state.open(&root, Some(picture.clone()));
        assert!(state.show_by_feature());
        assert!(state.run_feature_action(crate::canvas::parts_frame::ActionKey::Walk));
        for _ in 0..3 {
            assert!(state.step(1));
        }
        let room = (1100.0_f32, 838.0_f32);
        let mode = state.mode_now();
        let (scene, words) = mode.scene(&picture);
        let frame = crate::canvas::parts_frame::build_frame(
            &crate::canvas::parts_frame::FrameInput {
                scene,
                words,
                camera: crate::canvas::parts_frame::FIRST_CAMERA,
                colors: &colors,
                size: room,
                t: 30.0,
                reduce_motion: true,
                pointer: None,
                press: None,
                follow: [None; 3],
                mode: mode.with(&picture, room.0, true),
            },
            &measure,
        );
        let well = frame
            .ops
            .iter()
            .find_map(|op| match op {
                DrawOp::Rect {
                    bounds,
                    what: Thing::Tray,
                    ..
                } => Some(*bounds),
                _ => None,
            })
            .expect("the code well");
        for op in &frame.ops {
            if let DrawOp::Text {
                text,
                at,
                size,
                weight,
                mono,
                what: Thing::PanelCode,
                ..
            }
            | DrawOp::StyledLine {
                text,
                at,
                size,
                weight,
                mono,
                what: Thing::PanelCode,
                ..
            } = op
            {
                let end = at.x + measure.width(text, *size, *weight, *mono);
                assert!(
                    end <= well.origin.x + well.size.width - WELL_PAD + 0.5,
                    "b4 1100px: {text:?} ends at {end:.1} past well right {:.1}",
                    well.origin.x + well.size.width - WELL_PAD
                );
            }
        }
    }
}
