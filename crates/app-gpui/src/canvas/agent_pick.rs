//! The screen that chooses the coding agent that explains the projects,
//! or none, and when und may spend its tokens. Worked out as drawing
//! commands with no window, as the first screen of a project is
//! (`ways_in.rs`), with the same angled keys, sizes and motion, so the
//! painter (`parts_paint::paint_ops`) and the SVG check draw the same
//! thing.
//!
//! One list of rows, each a key and its words: a numbered key for each
//! agent found on this computer (`1` to `9`), `O` "other command" and `N`
//! "no agent". Under them one row for the spend rule, `Q`, `W` and `G`,
//! and at the bottom `Esc` "done". The list sits in the middle of the
//! room, so a short list still fills the screen.

use gpui::{point, size, Bounds, FontWeight};

use crate::anim::motion::{key_drop, keycap_press, span, word_arrival};
use crate::canvas::parts_frame::{lay_out, text_ops, DrawOp, Measure, PartsColors, Piece, Thing};
use crate::canvas::ways_in::{
    angled_key, caret_on, key_at, typing_ops, KEYS_START, KEY_STEP, LEFT, LINE_HEIGHT, LINE_SIZE,
    PRESET_KEYS_START, QUESTION_WORDS, ROW_FROM_BOTTOM, ROW_GAP, ROW_WORDS_HEIGHT, ROW_WORDS_SIZE,
    TITLE_HEIGHT, TITLE_SIZE, TITLE_TOP, WORDS_AFTER_KEY,
};
use crate::theme::SpendRule;

pub const HEADLINE: &str = "which agent should explain your code?";
pub const LOOKING: &str = "looking for agents";
pub const NONE_FOUND: &str = "und found no coding agent on this computer";
pub const OTHER: &str = "other command";
pub const NO_AGENT: &str = "no agent, show me the exact picture";
/// Under the typed line of "other command".
pub const HOW_IT_RUNS: &str = "und sends the task on standard input and reads JSON back";
pub const DONE: &str = "done";
/// Under a typed program that is neither a full path nor found here.
pub const REFUSED_RELATIVE: &str = "und can't find this program, type its full path";

/// The most agents with a number key.
pub const MOST_AGENTS: usize = 9;
const NUMBERS: [&str; MOST_AGENTS] = ["1", "2", "3", "4", "5", "6", "7", "8", "9"];

/// The words of a row: a step larger than on the first screen, since
/// this screen has fewer of them.
const NAME_SIZE: f32 = 24.0;
const NAME_HEIGHT: f32 = 32.0;
/// The gap between a name and its version.
const VERSION_GAP: f32 = 10.0;
/// The distance between the middles of two rows of the list: as much of
/// the room as fits, within these limits.
const ROW_PITCH_LOW: f32 = 60.0;
const ROW_PITCH_HIGH: f32 = 84.0;
/// The spend rules stand in a second column, at this share of the width,
/// with their rows on the baselines of the first rows of the list.
const SPEND_SHARE: f32 = 0.52;
/// The second column starts at least this far right of the first.
const SPEND_LEAST: f32 = 600.0;
/// The typed line of "other command" and the sentence under it, down
/// from the middle of its row.
const LINE_BELOW: f32 = 40.0;
const SENTENCE_BELOW: f32 = 68.0;
/// The room the typed line and its sentence take in the list.
const LINE_ROOM: f32 = 76.0;
/// The widest the typed line gets.
const LINE_WIDTH: f32 = 620.0;
/// The list keeps this far below the headline.
const BELOW_HEADLINE: f32 = 56.0;

/// A key of the screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AgentKey {
    /// The agent of this row of the list, from 0.
    Agent(usize),
    /// `O`: "other command".
    Other,
    /// `N`: no agent.
    Off,
    Spend(SpendRule),
    /// `Esc`: done.
    Done,
}

impl AgentKey {
    pub fn label(self) -> &'static str {
        match self {
            AgentKey::Agent(n) => NUMBERS[n.min(MOST_AGENTS - 1)],
            AgentKey::Other => "O",
            AgentKey::Off => "N",
            AgentKey::Spend(SpendRule::AskOncePerProject) => "Q",
            AgentKey::Spend(SpendRule::AskEveryTime) => "W",
            AgentKey::Spend(SpendRule::GoAhead) => "G",
            AgentKey::Done => "Esc",
        }
    }
}

/// The spend rules, in the order of their keys.
pub const SPEND_RULES: [(SpendRule, &str); 3] = [
    (SpendRule::AskOncePerProject, "ask me once for each project"),
    (SpendRule::AskEveryTime, "ask me every time"),
    (SpendRule::GoAhead, "go ahead without asking"),
];

/// An agent found on this computer, as the list shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AgentRow {
    pub name: String,
    /// Short, like `2.0.14`.
    pub version: Option<String>,
}

/// What the screen knows of the agents on this computer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Listed {
    /// Still looking.
    Looking,
    /// The agents found, maybe none.
    Found(Vec<AgentRow>),
}

/// The choice the settings hold now, lit on the screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Current {
    /// The agent of this row: chosen, or the one `Auto` runs.
    Agent(usize),
    Command,
    Off,
    /// `Auto` with no agent found: nothing is lit.
    Nothing,
}

/// The typed line of "other command", while it is open.
#[derive(Clone, Copy, Debug)]
pub struct TypedLine<'a> {
    pub text: &'a str,
    /// Why the typed command cannot be kept, once Enter was pressed:
    /// one plain sentence in the warning color instead of `HOW_IT_RUNS`.
    pub refused: Option<&'a str>,
    /// Seconds since the line opened, for the caret.
    pub since: f32,
}

/// Everything the screen depends on.
pub struct AgentInput<'a> {
    pub listed: &'a Listed,
    pub current: Current,
    /// The kept command, shown quiet after "other command".
    pub command: Option<&'a str>,
    pub spend: SpendRule,
    pub line: Option<TypedLine<'a>>,
    pub colors: &'a PartsColors,
    pub size: (f32, f32),
    /// Seconds since the screen appeared.
    pub t: f32,
    pub reduce_motion: bool,
    /// A key going down: which, and seconds since it was pressed.
    pub press: Option<(AgentKey, f32)>,
}

/// What a drawing command is part of, for the tests.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    Headline,
    Key(AgentKey),
    /// The words of a key (an agent's name, "other command", a rule).
    Words(AgentKey),
    /// The quiet words after them: a version, the kept command.
    After(AgentKey),
    /// "looking for agents" or "und found no coding agent on this computer".
    Status,
    Typed,
    Caret,
    /// The sentence under the typed line.
    Sentence,
}

/// The area a click on `key` presses.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AgentHit {
    pub key: AgentKey,
    pub area: Bounds<f32>,
}

pub struct AgentFrame {
    pub ops: Vec<DrawOp>,
    #[cfg_attr(not(test), allow(dead_code, reason = "read by the tests"))]
    pub parts: Vec<Part>,
    pub hits: Vec<AgentHit>,
}

/// The short form of what `--version` printed: its first word that
/// starts with a digit (`2.0.14 (Claude Code)` is `2.0.14`, `codex-cli
/// 0.46.0` is `0.46.0`), else nothing.
pub fn short_version(line: &str) -> Option<String> {
    line.split_whitespace()
        .find(|word| word.starts_with(|ch: char| ch.is_ascii_digit()))
        .map(|word| {
            word.trim_end_matches(|ch: char| !ch.is_ascii_alphanumeric())
                .to_string()
        })
}

/// The rows of the list, top to bottom.
fn list_keys(listed: &Listed) -> Vec<AgentKey> {
    let mut keys: Vec<AgentKey> = match listed {
        Listed::Found(rows) => (0..rows.len().min(MOST_AGENTS))
            .map(AgentKey::Agent)
            .collect(),
        Listed::Looking => Vec::new(),
    };
    keys.extend([AgentKey::Other, AgentKey::Off]);
    keys
}

/// Where everything stands: the middles of the rows of the list (and of
/// the status line, when there is one), of the spend column, whose left
/// edge is `spend_x`, and of the bottom row.
struct Layout {
    pitch: f32,
    status_y: Option<f32>,
    rows: Vec<(AgentKey, f32)>,
    spend_x: f32,
    spend: [f32; 3],
    bottom_y: f32,
}

impl Layout {
    fn of(input: &AgentInput) -> Self {
        let (width, height) = input.size;
        let keys = list_keys(input.listed);
        let status = match input.listed {
            Listed::Looking => true,
            Listed::Found(rows) => rows.is_empty(),
        };
        let line_room = if input.line.is_some() { LINE_ROOM } else { 0.0 };
        let bottom_y = height - ROW_FROM_BOTTOM;
        let top = TITLE_TOP + TITLE_HEIGHT + BELOW_HEADLINE;
        let floor = bottom_y - ROW_WORDS_HEIGHT * 2.5;
        // The taller column: the list (the status line counted as a row)
        // or the three spend rules.
        let count = (keys.len() + usize::from(status)).max(SPEND_RULES.len());
        let pitch = ((floor - top) / (count as f32 + 1.0)).clamp(ROW_PITCH_LOW, ROW_PITCH_HIGH);
        let content = (count - 1) as f32 * pitch;
        // Both columns in the middle of the room between the headline and
        // the bottom row. The typed line opens downward from there, so
        // nothing above it moves.
        let first = (top + (floor - top - content) / 2.0).max(top + pitch / 2.0);
        let mut y = first;
        let status_y = status.then(|| {
            let at = y;
            y += pitch;
            at
        });
        let mut rows = Vec::new();
        for key in keys {
            rows.push((key, y));
            y += pitch;
            if key == AgentKey::Other {
                y += line_room;
            }
        }
        Layout {
            pitch,
            status_y,
            rows,
            spend_x: (width * SPEND_SHARE).max(LEFT + SPEND_LEAST),
            spend: [first, first + pitch, first + 2.0 * pitch],
            bottom_y,
        }
    }
}

/// Builds the whole screen.
pub fn build_agent_pick(input: &AgentInput, measure: &dyn Measure) -> AgentFrame {
    let colors = input.colors;
    let rm = input.reduce_motion;
    let t = input.t;
    let layout = Layout::of(input);
    let mut ops: Vec<DrawOp> = Vec::new();
    let mut parts: Vec<Part> = Vec::new();
    let mut hits: Vec<AgentHit> = Vec::new();
    let tag = |ops: &Vec<DrawOp>, parts: &mut Vec<Part>, part: Part| {
        parts.resize(ops.len(), part);
    };

    // The headline, word by word.
    let headline = [Piece::plain(HEADLINE, colors.text, TITLE_SIZE).bold()];
    let laid = lay_out(&headline, input.size.0 - 2.0 * LEFT, TITLE_HEIGHT, measure);
    let count = HEADLINE.split_whitespace().count();
    let word = std::cell::Cell::new(0);
    text_ops(
        &mut ops,
        &laid,
        &headline,
        point(LEFT, TITLE_TOP),
        |_| {
            let arrival = word_arrival(QUESTION_WORDS, word.get(), count, t, rm);
            word.set(word.get() + 1);
            (arrival.opacity, arrival.rise_px)
        },
        Thing::TopLine,
    );
    tag(&ops, &mut parts, Part::Headline);

    // Keys drop one after the other; their words come right after.
    let arrival = |index: usize| {
        let arrival = key_drop(t - KEYS_START + PRESET_KEYS_START, index, rm);
        (arrival.opacity, arrival.drop_px)
    };
    let words_in = |index: usize| {
        if rm {
            1.0
        } else {
            crate::anim::ease_out_cubic(span(t, KEYS_START + KEY_STEP * index as f32 + 0.08, 0.26))
        }
    };
    let pressed = |key: AgentKey| match input.press {
        Some((down, since)) if down == key => keycap_press(since, 0.0, rm),
        _ => 0.0,
    };
    let text =
        |text: &str, x: f32, middle: f32, size: f32, height: f32, color, bold: bool| DrawOp::Text {
            text: text.to_string(),
            at: point(x, middle - height / 2.0),
            size,
            line_height: height,
            color,
            weight: if bold {
                FontWeight::BOLD
            } else {
                FontWeight::NORMAL
            },
            mono: false,
            halo: None,
            what: Thing::TopLine,
        };

    // The status line, in the place of the agents.
    if let Some(y) = layout.status_y {
        let said = match input.listed {
            Listed::Looking => LOOKING,
            Listed::Found(_) => NONE_FOUND,
        };
        ops.push(text(
            said,
            LEFT,
            y,
            NAME_SIZE,
            NAME_HEIGHT,
            colors.text.opacity(words_in(0)),
            false,
        ));
        tag(&ops, &mut parts, Part::Status);
    }

    // The list: a key, its words, and quiet words after them.
    let lit = |key: AgentKey| match (key, input.current) {
        (AgentKey::Agent(n), Current::Agent(at)) => n == at,
        (AgentKey::Other, Current::Command) | (AgentKey::Off, Current::Off) => true,
        _ => false,
    };
    // Both columns: each row a key, its words, and quiet words after them.
    let mut words_x_of_other = LEFT;
    let spend_rows = SPEND_RULES
        .iter()
        .zip(layout.spend)
        .map(|((rule, _), y)| (AgentKey::Spend(*rule), layout.spend_x, y));
    let rows: Vec<(AgentKey, f32, f32)> = layout
        .rows
        .iter()
        .map(|&(key, y)| (key, LEFT, y))
        .chain(spend_rows)
        .collect();
    for (index, &(key, x, y)) in rows.iter().enumerate() {
        let main = match key {
            AgentKey::Spend(rule) => rule == input.spend,
            _ => lit(key),
        };
        let (origin, right) = key_at(key.label(), x, y);
        ops.push(angled_key(
            key.label(),
            origin,
            main,
            pressed(key),
            colors,
            arrival(index),
            (0.0, 0.0),
        ));
        tag(&ops, &mut parts, Part::Key(key));
        let words_x = right + WORDS_AFTER_KEY;
        let alpha = words_in(index);
        // Names of agents and of the two other choices are bold, as the
        // ways of the first screen are; a rule is bold while it holds.
        let (words, after, bold) = match key {
            AgentKey::Agent(n) => match input.listed {
                Listed::Found(rows) => (rows[n].name.as_str(), rows[n].version.as_deref(), true),
                Listed::Looking => continue,
            },
            AgentKey::Other => {
                words_x_of_other = words_x;
                (OTHER, input.command.filter(|_| input.line.is_none()), true)
            }
            AgentKey::Spend(rule) => (
                SPEND_RULES
                    .iter()
                    .find(|(each, _)| *each == rule)
                    .map_or("", |(_, words)| words),
                None,
                main,
            ),
            _ => (NO_AGENT, None, true),
        };
        ops.push(text(
            words,
            words_x,
            y,
            NAME_SIZE,
            NAME_HEIGHT,
            colors.text.opacity(alpha),
            bold,
        ));
        tag(&ops, &mut parts, Part::Words(key));
        let weight = if bold {
            FontWeight::BOLD
        } else {
            FontWeight::NORMAL
        };
        let mut end = words_x + measure.width(words, NAME_SIZE, weight, false);
        if let Some(after) = after {
            // On the same baseline as the words, a step smaller.
            let x = end + VERSION_GAP;
            let baseline_shift = (NAME_SIZE - LINE_SIZE) * 0.36;
            ops.push(text(
                after,
                x,
                y + baseline_shift,
                LINE_SIZE,
                LINE_HEIGHT,
                colors.text_quiet.opacity(alpha),
                false,
            ));
            tag(&ops, &mut parts, Part::After(key));
            end = x + measure.width(after, LINE_SIZE, FontWeight::NORMAL, false);
        }
        hits.push(AgentHit {
            key,
            area: Bounds {
                origin: point(x, y - layout.pitch / 2.0),
                size: size(end - x, layout.pitch),
            },
        });
    }

    // The typed line of "other command", and its sentence.
    if let (Some(line), Some(&(_, y))) = (
        input.line,
        layout.rows.iter().find(|(key, _)| *key == AgentKey::Other),
    ) {
        let at = point(words_x_of_other, y + LINE_BELOW);
        let room = LINE_WIDTH.min(input.size.0 - words_x_of_other - LEFT);
        let (typed, caret) = typing_ops(
            &mut ops,
            line.text,
            caret_on(line.since, rm),
            at,
            room,
            colors.text,
            colors.accent,
            measure,
        );
        if typed {
            parts.resize(ops.len() - usize::from(caret), Part::Typed);
        }
        tag(&ops, &mut parts, Part::Caret);
        let (sentence, color) = match line.refused {
            Some(why) => (why, colors.warning),
            None => (HOW_IT_RUNS, colors.text_quiet),
        };
        ops.push(text(
            sentence,
            words_x_of_other,
            y + SENTENCE_BELOW,
            LINE_SIZE,
            LINE_HEIGHT,
            color,
            false,
        ));
        tag(&ops, &mut parts, Part::Sentence);
    }

    // The bottom row: Esc "done".
    let first_row_key = rows.len();
    let done = AgentKey::Done;
    side_by_side(
        &mut ops,
        &mut parts,
        &mut hits,
        (done, DONE, false),
        (LEFT, layout.bottom_y),
        (
            pressed(done),
            arrival(first_row_key),
            words_in(first_row_key),
        ),
        colors,
        measure,
    );

    AgentFrame { ops, parts, hits }
}

/// One key of a row of keys side by side, at `x`: the key, its words, its
/// hit area. Returns where the next key starts.
#[allow(clippy::too_many_arguments)]
fn side_by_side(
    ops: &mut Vec<DrawOp>,
    parts: &mut Vec<Part>,
    hits: &mut Vec<AgentHit>,
    (key, words, main): (AgentKey, &str, bool),
    (x, y): (f32, f32),
    (pressed, arrival, alpha): (f32, (f32, f32), f32),
    colors: &PartsColors,
    measure: &dyn Measure,
) -> f32 {
    let (origin, right) = key_at(key.label(), x, y);
    ops.push(angled_key(
        key.label(),
        origin,
        main,
        pressed,
        colors,
        arrival,
        (0.0, 0.0),
    ));
    parts.resize(ops.len(), Part::Key(key));
    let weight = if main {
        FontWeight::BOLD
    } else {
        FontWeight::NORMAL
    };
    let words_x = right + WORDS_AFTER_KEY;
    let width = measure.width(words, ROW_WORDS_SIZE, weight, false);
    ops.push(DrawOp::Text {
        text: words.to_string(),
        at: point(words_x, y - ROW_WORDS_HEIGHT / 2.0),
        size: ROW_WORDS_SIZE,
        line_height: ROW_WORDS_HEIGHT,
        color: colors.text.opacity(alpha),
        weight,
        mono: false,
        halo: None,
        what: Thing::TopLine,
    });
    parts.resize(ops.len(), Part::Words(key));
    hits.push(AgentHit {
        key,
        area: Bounds {
            origin: point(x, y - 30.0),
            size: size(words_x + width - x, 60.0),
        },
    });
    words_x + width + ROW_GAP
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::canvas::draw::key::KeyState;
    use crate::canvas::parts_svg::{fonts_folder, FontMeasure};
    use crate::theme::ThemeTokens;

    pub(crate) const ROOM: (f32, f32) = (1424.0, 838.0);

    pub(crate) fn two() -> Listed {
        Listed::Found(vec![
            AgentRow {
                name: "Claude Code".into(),
                version: Some("2.0.14".into()),
            },
            AgentRow {
                name: "Codex".into(),
                version: Some("0.46.0".into()),
            },
        ])
    }

    fn input<'a>(listed: &'a Listed, colors: &'a PartsColors) -> AgentInput<'a> {
        AgentInput {
            listed,
            current: Current::Agent(0),
            command: None,
            spend: SpendRule::AskOncePerProject,
            line: None,
            colors,
            size: ROOM,
            t: 30.0,
            reduce_motion: true,
            press: None,
        }
    }

    fn texts(frame: &AgentFrame, part: Part) -> Vec<(String, f32, f32, FontWeight)> {
        frame
            .ops
            .iter()
            .zip(&frame.parts)
            .filter(|(_, p)| **p == part)
            .filter_map(|(op, _)| match op {
                DrawOp::Text {
                    text, at, weight, ..
                } => Some((text.clone(), at.x, at.y, *weight)),
                _ => None,
            })
            .collect()
    }

    fn key(frame: &AgentFrame, key: AgentKey) -> (gpui::Point<f32>, KeyState) {
        frame
            .ops
            .iter()
            .zip(&frame.parts)
            .find_map(|(op, part)| match op {
                DrawOp::Key { origin, state, .. } if *part == Part::Key(key) => {
                    Some((*origin, *state))
                }
                _ => None,
            })
            .unwrap_or_else(|| panic!("no key {key:?}"))
    }

    fn all_words(frame: &AgentFrame) -> Vec<String> {
        frame
            .ops
            .iter()
            .filter_map(|op| match op {
                DrawOp::Text { text, .. } => Some(text.clone()),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn with_two_found_agents_the_rows_share_one_edge_and_equal_gaps() {
        let colors = PartsColors::of(&ThemeTokens::static_noir());
        let listed = two();
        let measure = FontMeasure::new(&fonts_folder());
        let frame = build_agent_pick(&input(&listed, &colors), &measure);
        let list = [
            AgentKey::Agent(0),
            AgentKey::Agent(1),
            AgentKey::Other,
            AgentKey::Off,
        ];
        // The keys of the list share one left edge, the words another,
        // and the rows are evenly spaced.
        let keys: Vec<_> = list.iter().map(|k| key(&frame, *k).0).collect();
        let words: Vec<_> = list
            .iter()
            .map(|k| texts(&frame, Part::Words(*k))[0].clone())
            .collect();
        for k in &keys {
            assert!((k.x - keys[0].x).abs() < 0.01);
        }
        for w in &words {
            assert!((w.1 - words[0].1).abs() < 0.01, "{words:?}");
        }
        let gaps: Vec<f32> = words.windows(2).map(|w| w[1].2 - w[0].2).collect();
        for gap in &gaps {
            assert!((gap - gaps[0]).abs() < 0.01, "{gaps:?}");
            assert!(*gap >= ROW_PITCH_LOW);
        }
        assert_eq!(words[0].0, "Claude Code");
        assert_eq!(words[1].0, "Codex");
        // The versions sit after the names, quiet, and not small.
        let version = &texts(&frame, Part::After(AgentKey::Agent(0)))[0];
        assert_eq!(version.0, "2.0.14");
        assert!(version.1 > words[0].1 + 100.0);
        let size = frame
            .ops
            .iter()
            .zip(&frame.parts)
            .find_map(|(op, part)| match op {
                DrawOp::Text { size, color, .. } if *part == Part::After(AgentKey::Agent(0)) => {
                    Some((*size, *color))
                }
                _ => None,
            })
            .unwrap();
        assert!(size.0 >= LINE_SIZE);
        assert_eq!(size.1, colors.text_quiet);
        // The spend rules: a second column with one left edge, on the
        // baselines of the first three rows of the list.
        let rules: Vec<_> = SPEND_RULES
            .iter()
            .map(|(rule, _)| texts(&frame, Part::Words(AgentKey::Spend(*rule)))[0].clone())
            .collect();
        for (k, rule) in rules.iter().enumerate() {
            assert!((rule.1 - rules[0].1).abs() < 0.01);
            assert!((rule.2 - words[k].2).abs() < 0.01, "{rules:?} {words:?}");
        }
        assert!(rules[0].1 > ROOM.0 * 0.45);
        // The list stands in the middle of the room, not under the
        // headline.
        let middle = (words[0].2 + words[3].2) / 2.0;
        assert!(middle > ROOM.1 * 0.35 && middle < ROOM.1 * 0.6, "{words:?}");
        // Nothing is said twice.
        let said = all_words(&frame);
        for (k, word) in said.iter().enumerate() {
            assert!(!said[..k].contains(word), "{word} twice");
        }
    }

    #[test]
    fn the_current_agent_and_spend_rule_are_lit() {
        let colors = PartsColors::of(&ThemeTokens::static_noir());
        let listed = two();
        let measure = FontMeasure::new(&fonts_folder());
        let mut now = input(&listed, &colors);
        now.current = Current::Agent(1);
        now.spend = SpendRule::AskEveryTime;
        let frame = build_agent_pick(&now, &measure);
        let lit: Vec<AgentKey> = [
            AgentKey::Agent(0),
            AgentKey::Agent(1),
            AgentKey::Other,
            AgentKey::Off,
            AgentKey::Spend(SpendRule::AskOncePerProject),
            AgentKey::Spend(SpendRule::AskEveryTime),
            AgentKey::Spend(SpendRule::GoAhead),
            AgentKey::Done,
        ]
        .into_iter()
        .filter(|k| key(&frame, *k).1.main)
        .collect();
        assert_eq!(
            lit,
            [AgentKey::Agent(1), AgentKey::Spend(SpendRule::AskEveryTime)]
        );
        let rule = &texts(
            &frame,
            Part::Words(AgentKey::Spend(SpendRule::AskEveryTime)),
        )[0];
        assert_eq!(rule.3, FontWeight::BOLD);
        now.current = Current::Off;
        let frame = build_agent_pick(&now, &measure);
        assert!(key(&frame, AgentKey::Off).1.main);
        now.current = Current::Command;
        now.command = Some("/opt/agent --json");
        let frame = build_agent_pick(&now, &measure);
        assert!(key(&frame, AgentKey::Other).1.main);
        assert_eq!(
            texts(&frame, Part::After(AgentKey::Other))[0].0,
            "/opt/agent --json"
        );
    }

    #[test]
    fn with_one_found_agent_and_with_none() {
        let colors = PartsColors::of(&ThemeTokens::static_noir());
        let measure = FontMeasure::new(&fonts_folder());
        let one = Listed::Found(vec![AgentRow {
            name: "Codex".into(),
            version: None,
        }]);
        let frame = build_agent_pick(&input(&one, &colors), &measure);
        assert_eq!(texts(&frame, Part::Words(AgentKey::Agent(0)))[0].0, "Codex");
        assert!(texts(&frame, Part::After(AgentKey::Agent(0))).is_empty());
        assert!(texts(&frame, Part::Status).is_empty());

        let none = Listed::Found(Vec::new());
        let mut now = input(&none, &colors);
        now.current = Current::Nothing;
        let frame = build_agent_pick(&now, &measure);
        assert_eq!(texts(&frame, Part::Status)[0].0, NONE_FOUND);
        let keys: Vec<AgentKey> = frame
            .parts
            .iter()
            .filter_map(|part| match part {
                Part::Key(key) => Some(*key),
                _ => None,
            })
            .collect();
        assert_eq!(
            keys,
            [
                AgentKey::Other,
                AgentKey::Off,
                AgentKey::Spend(SpendRule::AskOncePerProject),
                AgentKey::Spend(SpendRule::AskEveryTime),
                AgentKey::Spend(SpendRule::GoAhead),
                AgentKey::Done,
            ]
        );
        // The status line stands where the first agent would, on the
        // keys' left edge, as one more row.
        let status = &texts(&frame, Part::Status)[0];
        let other = &texts(&frame, Part::Words(AgentKey::Other))[0];
        let off = &texts(&frame, Part::Words(AgentKey::Off))[0];
        assert!((status.1 - LEFT).abs() < 0.01);
        assert!(((other.2 - status.2) - (off.2 - other.2)).abs() < 0.01);
        // While looking, the same place says so.
        let frame = build_agent_pick(&input(&Listed::Looking, &colors), &measure);
        assert_eq!(texts(&frame, Part::Status)[0].0, LOOKING);
    }

    #[test]
    fn the_typed_line_opens_under_other_command() {
        let colors = PartsColors::of(&ThemeTokens::static_noir());
        let listed = two();
        let measure = FontMeasure::new(&fonts_folder());
        let mut now = input(&listed, &colors);
        now.line = Some(TypedLine {
            text: "my-agent --json",
            refused: None,
            since: 0.0,
        });
        let frame = build_agent_pick(&now, &measure);
        let other = &texts(&frame, Part::Words(AgentKey::Other))[0];
        let typed = &texts(&frame, Part::Typed)[0];
        assert_eq!(typed.0, "my-agent --json");
        assert!((typed.1 - other.1).abs() < 0.01, "under the words");
        assert!(typed.2 > other.2);
        assert!(frame.parts.contains(&Part::Caret));
        let sentence = &texts(&frame, Part::Sentence)[0];
        assert_eq!(sentence.0, HOW_IT_RUNS);
        assert!(sentence.2 > typed.2);
        // "no agent" moves down to make room, and keeps clear of it.
        let off = &texts(&frame, Part::Words(AgentKey::Off))[0];
        assert!(off.2 > sentence.2 + LINE_HEIGHT);
        // A refused command says why, in the warning color.
        now.line = Some(TypedLine {
            text: "bin/agent",
            refused: Some(REFUSED_RELATIVE),
            since: 0.0,
        });
        let frame = build_agent_pick(&now, &measure);
        let refused = frame
            .ops
            .iter()
            .zip(&frame.parts)
            .find_map(|(op, part)| match op {
                DrawOp::Text { text, color, .. } if *part == Part::Sentence => {
                    Some((text.clone(), *color))
                }
                _ => None,
            })
            .unwrap();
        assert_eq!(refused.1, colors.warning);
        assert!(!all_words(&frame).contains(&HOW_IT_RUNS.to_string()));
    }

    /// The check pictures, as SVG in `UND_AGENT_OUT`: two found agents,
    /// one, none, the typed line open, and a refused command.
    #[test]
    #[ignore]
    fn agent_pick_svg_writes_the_check_pictures() {
        use crate::canvas::parts_svg::to_svg;
        let Ok(out) = std::env::var("UND_AGENT_OUT") else {
            eprintln!("UND_AGENT_OUT is not set: nothing to write");
            return;
        };
        let out = std::path::PathBuf::from(out);
        std::fs::create_dir_all(&out).unwrap();
        let colors = PartsColors::of(&ThemeTokens::static_noir());
        let fonts = fonts_folder();
        let measure = FontMeasure::new(&fonts);
        let listed = two();
        let one = Listed::Found(vec![AgentRow {
            name: "Codex".into(),
            version: Some("0.46.0".into()),
        }]);
        let none = Listed::Found(Vec::new());
        let write = |name: &str, input: &AgentInput| {
            let frame = build_agent_pick(input, &measure);
            let svg = to_svg(&frame.ops, ROOM.0, ROOM.1, colors.canvas, &fonts);
            std::fs::write(out.join(format!("{name}.svg")), svg).unwrap();
        };
        write("two-found", &input(&listed, &colors));
        let mut now = input(&one, &colors);
        now.spend = SpendRule::GoAhead;
        write("one-found", &now);
        let mut now = input(&none, &colors);
        now.current = Current::Off;
        write("none-found", &now);
        let mut now = input(&listed, &colors);
        now.current = Current::Command;
        now.line = Some(TypedLine {
            text: "/opt/tools/my-agent --json",
            refused: None,
            since: 0.0,
        });
        write("typed-line", &now);
        now.line = Some(TypedLine {
            text: "tools/my-agent --json",
            refused: Some(REFUSED_RELATIVE),
            since: 0.0,
        });
        write("typed-refused", &now);
    }

    /// The clip, as SVG frames at 30 a second in `UND_AGENT_OUT/frames`:
    /// the screen arrives, `2` chooses Codex, `O` opens the typed line, a
    /// command is typed and kept with Enter, `W` changes the spend rule,
    /// and `Esc` closes the screen.
    #[test]
    #[ignore]
    fn agent_pick_svg_writes_the_clip() {
        use crate::canvas::parts_svg::to_svg;
        let Ok(out) = std::env::var("UND_AGENT_OUT") else {
            eprintln!("UND_AGENT_OUT is not set: nothing to write");
            return;
        };
        let out = std::path::PathBuf::from(out).join("frames");
        let _ = std::fs::remove_dir_all(&out);
        std::fs::create_dir_all(&out).unwrap();
        let colors = PartsColors::of(&ThemeTokens::static_noir());
        let fonts = fonts_folder();
        let measure = FontMeasure::new(&fonts);
        let listed = two();
        const COMMAND: &str = "/opt/tools/my-agent --json";
        const TWO: f32 = 3.4;
        const OPEN: f32 = 4.8;
        const TYPE: f32 = 5.4;
        const LETTER: f32 = 0.065;
        const ENTER: f32 = TYPE + LETTER * COMMAND.len() as f32 + 0.6;
        const SPEND: f32 = ENTER + 1.4;
        const ESC: f32 = SPEND + 1.4;
        const END: f32 = ESC + 1.0;
        let frames = (END * 30.0) as usize;
        for frame in 0..frames {
            let t = frame as f32 / 30.0;
            let path = out.join(format!("f{frame:04}.svg"));
            if t > ESC + 0.35 {
                // The screen has closed.
                std::fs::write(&path, to_svg(&[], ROOM.0, ROOM.1, colors.canvas, &fonts)).unwrap();
                continue;
            }
            let pressed = |key: AgentKey, at: f32| (t >= at).then_some((key, t - at));
            let press = pressed(AgentKey::Done, ESC)
                .or_else(|| pressed(AgentKey::Spend(SpendRule::AskEveryTime), SPEND))
                .or_else(|| pressed(AgentKey::Other, OPEN).filter(|_| t < ENTER))
                .or_else(|| pressed(AgentKey::Agent(1), TWO));
            let letters = (((t - TYPE) / LETTER).floor().max(-1.0) + 1.0) as usize;
            let typed = &COMMAND[..letters.min(COMMAND.len())];
            let input = AgentInput {
                listed: &listed,
                current: if t >= ENTER {
                    Current::Command
                } else if t >= TWO {
                    Current::Agent(1)
                } else {
                    Current::Agent(0)
                },
                command: (t >= ENTER).then_some(COMMAND),
                spend: if t >= SPEND {
                    SpendRule::AskEveryTime
                } else {
                    SpendRule::AskOncePerProject
                },
                line: (OPEN..ENTER).contains(&t).then_some(TypedLine {
                    text: if t >= TYPE { typed } else { "" },
                    refused: None,
                    since: t - OPEN,
                }),
                colors: &colors,
                size: ROOM,
                t,
                reduce_motion: false,
                press,
            };
            let built = build_agent_pick(&input, &measure);
            std::fs::write(
                &path,
                to_svg(&built.ops, ROOM.0, ROOM.1, colors.canvas, &fonts),
            )
            .unwrap();
        }
    }

    #[test]
    fn versions_are_short() {
        assert_eq!(
            short_version("2.0.14 (Claude Code)").as_deref(),
            Some("2.0.14")
        );
        assert_eq!(short_version("codex-cli 0.46.0").as_deref(), Some("0.46.0"));
        assert_eq!(short_version("version unknown"), None);
    }
}
