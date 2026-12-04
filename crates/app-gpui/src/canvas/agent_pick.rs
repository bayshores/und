//! The screen that chooses the coding agent that explains the projects,
//! or none, and when und may spend its tokens. Worked out as drawing
//! commands with no window, as the first screen of a project is
//! (`ways_in.rs`), with the same glass buttons, sizes and motion, so the
//! painter (`parts_paint::paint_ops`) and the SVG check draw the same
//! thing. Each button can be clicked; its key shows above it on point.
//!
//! Two questions side by side at the top, each over its list of buttons:
//! on the left one for each agent found on this computer (keys `1` to
//! `9`), "Other command" (`O`) and "No agent" (`N`); on the right the
//! spend rules (`Q`, `W` and `G`). Under them the picture of what happens
//! when und runs the chosen agent (`agent_runs`), and at the bottom
//! "Done" (`Esc`).

use gpui::{point, size, Bounds, FontWeight};
use und_core::layout_parts::PartsScene;

use crate::anim::button::ButtonBeat;
use crate::anim::motion::{key_drop, span, word_arrival};
use crate::canvas::agent_runs::{build_runs, Runs, RunsInput};
use crate::canvas::draw::button::{
    hit_box, ButtonLight, HEIGHT as BUTTON_HEIGHT, WORDS_PAD, WORDS_SIZE as BUTTON_WORDS,
};
use crate::canvas::parts_buttons::{button_commands, key_press_beat, ButtonLook};
use crate::canvas::parts_frame::{
    lay_out, text_ops, DrawOp, Measure, PartsColors, PartsWords, Piece, Thing,
};
use crate::canvas::ways_in::{
    caret_on, typing_ops, KEYS_START, KEY_STEP, LEFT, LINE_HEIGHT, LINE_SIZE, PRESET_KEYS_START,
    QUESTION_WORDS, ROW_FROM_BOTTOM, TITLE_HEIGHT, TITLE_SIZE, TITLE_TOP,
};
use crate::theme::{SpendRule, ThemeMode};

pub const HEADLINE: &str = "which agent should explain your code?";
pub const SPEND_QUESTION: &str = "when may it spend tokens?";
pub const LOOKING: &str = "looking for agents";
pub const NONE_FOUND: &str = "und found no coding agent on this computer";
pub const OTHER: &str = "Another program";
pub const KEEP_COMMAND: &str = "Use command";
pub const NO_AGENT: &str = "No agent";
/// Under the spend rules, explaining what "tokens" means once in plain words.
pub const TOKEN_GLOSS: &str = "tokens are word-chunks your agent bills by";
/// Under the typed line of "other command".
pub const HOW_IT_RUNS: &str =
    "und sends the task to this program and reads its answer back as JSON";
pub const DONE: &str = "Done";
/// Under a typed program that is neither a full path nor found here.
pub const REFUSED_RELATIVE: &str =
    "und can't find this program. type its full path, like /usr/local/bin/my-agent";

/// The most agents with a number key.
pub const MOST_AGENTS: usize = 9;
const NUMBERS: [&str; MOST_AGENTS] = ["1", "2", "3", "4", "5", "6", "7", "8", "9"];

/// The status line in the place of the agents.
const NAME_SIZE: f32 = 22.0;
const NAME_HEIGHT: f32 = 30.0;
/// The gap between a button and the version after it.
const VERSION_GAP: f32 = 12.0;
/// From the middle of a row's button to the middle of the fact under it.
const FACT_BELOW: f32 = 36.0;
/// From the middle of one row to the next, in both columns.
const ROW_PITCH: f32 = 74.0;
/// From the questions to the middle of the first rows.
const FIRST_ROW_BELOW: f32 = 56.0;
/// The second column starts at this share of the width, and at least
/// this far right of the widest thing of the first.
const SPEND_SHARE: f32 = 0.5;
const COLUMN_GAP: f32 = 64.0;
/// The typed line of "other command" and the sentence under it, down
/// from the middle of its row.
const LINE_BELOW: f32 = 40.0;
const SENTENCE_BELOW: f32 = 66.0;
/// The room the typed line and its sentence take beyond a row's fact.
const LINE_ROOM: f32 = 34.0;
/// The widest the typed line gets.
const LINE_WIDTH: f32 = 620.0;
/// Between the lists and the picture, and the picture and the key row.
const PICTURE_GAP: f32 = 28.0;

/// A key of the screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AgentKey {
    /// The agent of this row of the list, from 0.
    Agent(usize),
    /// `O`: "other command".
    Other,
    /// `Enter`: keep the typed "other command".
    KeepCommand,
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
            AgentKey::KeepCommand => "Enter",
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
    (SpendRule::AskOncePerProject, "Ask once per project"),
    (SpendRule::AskEveryTime, "Ask me every time"),
    (SpendRule::GoAhead, "Go ahead without asking"),
];

/// An agent found on this computer, as the list shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AgentRow {
    pub name: String,
    /// Short, like `2.0.14`.
    pub version: Option<String>,
    /// The agent's own tokens on each call (`KnownAgent::overhead_tokens`).
    pub overhead: usize,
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

/// What explaining the open project costs, from `explain::estimate` with
/// no agent's own tokens: those are added for each agent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cost<'a> {
    pub project: &'a str,
    /// The tokens of the tasks and the answers.
    pub tokens: usize,
    /// How many times the agent is called.
    pub calls: usize,
}

impl Cost<'_> {
    /// All of it for an agent with `overhead` tokens on each call,
    /// rounded to the nearest 100 as the estimate is.
    pub fn with(&self, overhead: usize) -> usize {
        (self.tokens + overhead * self.calls + 50) / 100 * 100
    }
}

/// The open project, for its picture and its cost.
#[derive(Clone, Copy)]
pub struct Project<'a> {
    pub scene: &'a PartsScene,
    pub words: &'a PartsWords,
}

/// Everything the screen depends on.
pub struct AgentInput<'a> {
    pub listed: &'a Listed,
    pub current: Current,
    /// The kept command, as one line, and its program's file name.
    pub command: Option<(&'a str, &'a str)>,
    pub spend: SpendRule,
    pub line: Option<TypedLine<'a>>,
    /// The open project's picture; `None` with no project, or a project
    /// with no picture of a web app and a server.
    pub project: Option<Project<'a>>,
    /// `None` with no open project, or while it is worked out.
    pub cost: Option<Cost<'a>>,
    pub colors: &'a PartsColors,
    pub mode: ThemeMode,
    pub size: (f32, f32),
    /// Seconds since the screen appeared.
    pub t: f32,
    pub reduce_motion: bool,
    /// A key going down: which, and seconds since it was pressed.
    pub press: Option<(AgentKey, f32)>,
    /// What the pointer is doing to each button it touched lately.
    pub buttons: &'a [(AgentKey, ButtonBeat)],
}

/// What a drawing command is part of, for the tests.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    Headline,
    SpendQuestion,
    /// A button: its glass and shape.
    Key(AgentKey),
    /// The words on a button (an agent's name, "Other command", a rule).
    Words(AgentKey),
    /// The quiet version after an agent's name.
    After(AgentKey),
    /// The line under a row: the cost, or the kept command.
    Fact(AgentKey),
    /// The plain-English explanation of "tokens" under the spend rules.
    SpendGloss,
    /// "looking for agents" or "und found no coding agent on this computer".
    Status,
    Typed,
    Caret,
    /// The sentence under the typed line.
    Sentence,
    /// The picture of what happens.
    Picture(crate::canvas::agent_runs::Piece),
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

/// `11400` as `11,400`.
pub fn with_commas(n: usize) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (k, ch) in digits.chars().enumerate() {
        if k > 0 && (digits.len() - k).is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch);
    }
    out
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
/// the status line, when there is one), the spend column's left edge and
/// rows, the room of the picture, and the bottom row.
struct Layout {
    status_y: Option<f32>,
    rows: Vec<(AgentKey, f32)>,
    spend_x: f32,
    spend: [f32; 3],
    picture: Bounds<f32>,
    bottom_y: f32,
}

impl Layout {
    fn of(input: &AgentInput, measure: &dyn Measure) -> Self {
        let (width, height) = input.size;
        let keys = list_keys(input.listed);
        let status = match input.listed {
            Listed::Looking => true,
            Listed::Found(rows) => rows.is_empty(),
        };
        let line_room = if input.line.is_some() { LINE_ROOM } else { 0.0 };
        let bottom_y = height - ROW_FROM_BOTTOM;
        let first = TITLE_TOP + TITLE_HEIGHT + FIRST_ROW_BELOW;
        let mut y = first;
        let status_y = status.then(|| {
            let at = y;
            y += ROW_PITCH;
            at
        });
        let mut rows = Vec::new();
        for key in keys {
            rows.push((key, y));
            y += ROW_PITCH;
            if key == AgentKey::Other {
                y += line_room;
            }
        }
        // The second column: half way, or right of the first column's
        // widest words.
        let widest = [HEADLINE]
            .iter()
            .map(|words| measure.width(words, TITLE_SIZE, FontWeight::BOLD, false))
            .chain([button_width(NO_AGENT, measure)])
            .chain([measure.width(NONE_FOUND, NAME_SIZE, FontWeight::NORMAL, false)])
            .fold(0.0, f32::max);
        let spend_x = (width * SPEND_SHARE).max(LEFT + widest + COLUMN_GAP);
        let last = rows
            .last()
            .map_or(first, |(_, y)| *y)
            .max(first + 2.0 * ROW_PITCH);
        let picture_top = last + FACT_BELOW + LINE_HEIGHT / 2.0 + PICTURE_GAP;
        let picture_bottom = bottom_y - BUTTON_HEIGHT / 2.0 - PICTURE_GAP;
        Layout {
            status_y,
            rows,
            spend_x,
            spend: [first, first + ROW_PITCH, first + 2.0 * ROW_PITCH],
            picture: Bounds {
                origin: point(LEFT, picture_top),
                size: size(width - 2.0 * LEFT, (picture_bottom - picture_top).max(0.0)),
            },
            bottom_y,
        }
    }
}

/// Builds the whole screen.
pub fn build_agent_pick(input: &AgentInput, measure: &dyn Measure) -> AgentFrame {
    let colors = input.colors;
    let rm = input.reduce_motion;
    let t = input.t;
    let layout = Layout::of(input, measure);
    let mut ops: Vec<DrawOp> = Vec::new();
    let mut parts: Vec<Part> = Vec::new();
    let mut hits: Vec<AgentHit> = Vec::new();
    let tag = |ops: &Vec<DrawOp>, parts: &mut Vec<Part>, part: Part| {
        parts.resize(ops.len(), part);
    };

    let spend_active = input.current != Current::Off;
    // The two questions, word by word, on one baseline.
    let count = HEADLINE.split_whitespace().count() + SPEND_QUESTION.split_whitespace().count();
    let word = std::cell::Cell::new(0);
    for (question, x, part, question_color) in [
        (HEADLINE, LEFT, Part::Headline, colors.text),
        (
            SPEND_QUESTION,
            layout.spend_x,
            Part::SpendQuestion,
            if spend_active {
                colors.text
            } else {
                colors.text_quiet
            },
        ),
    ] {
        let pieces = [Piece::plain(question, question_color, TITLE_SIZE).bold()];
        let laid = lay_out(&pieces, input.size.0 - x - LEFT, TITLE_HEIGHT, measure);
        text_ops(
            &mut ops,
            &laid,
            &pieces,
            point(x, TITLE_TOP),
            |_| {
                let arrival = word_arrival(QUESTION_WORDS, word.get(), count, t, rm);
                word.set(word.get() + 1);
                (arrival.opacity, arrival.rise_px)
            },
            Thing::TopLine,
        );
        tag(&ops, &mut parts, part);
    }

    // Keys drop one after the other; their words come right after.
    let arrival = |index: usize| {
        let arrival = key_drop(t - KEYS_START + PRESET_KEYS_START, index, rm);
        (arrival.opacity, arrival.drop_px)
    };
    let words_in = |index: usize| {
        if rm {
            1.0
        } else {
            crate::anim::ease_out_cubic(span(
                t,
                KEYS_START + KEY_STEP * index as f32 + crate::anim::POINT_IN_MS / 1000.0,
                crate::anim::SINK_OUT_MS / 1000.0,
            ))
        }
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
            colors.text_quiet.opacity(words_in(0)),
            false,
        ));
        tag(&ops, &mut parts, Part::Status);
    }

    // Both columns: each row a button, quiet words after it and a fact
    // under it. The current choice is the main button.
    let lit = |key: AgentKey| match (key, input.current) {
        (AgentKey::Agent(n), Current::Agent(at)) => n == at,
        (AgentKey::Other, Current::Command) | (AgentKey::Off, Current::Off) => true,
        (AgentKey::Spend(rule), _) => spend_active && rule == input.spend,
        _ => false,
    };
    let mut words_x_of_other = LEFT;
    let mut other_end = LEFT;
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
    let left_room = layout.spend_x - COLUMN_GAP;
    for (index, &(key, x, y)) in rows.iter().enumerate() {
        let main = lit(key);
        let can = !matches!(key, AgentKey::Spend(_)) || spend_active;
        let alpha = words_in(index);
        let (words, after) = match key {
            AgentKey::Agent(n) => match input.listed {
                Listed::Found(rows) => (rows[n].name.as_str(), rows[n].version.as_deref()),
                Listed::Looking => continue,
            },
            AgentKey::Other => (OTHER, None),
            AgentKey::Spend(rule) => (
                SPEND_RULES
                    .iter()
                    .find(|(each, _)| *each == rule)
                    .map_or("", |(_, words)| words),
                None,
            ),
            _ => (NO_AGENT, None),
        };
        let width = agent_button(
            &mut ops,
            &mut parts,
            key,
            words,
            (x, y),
            main,
            can,
            input,
            arrival(index),
            measure,
        );
        let words_x = x;
        if key == AgentKey::Other {
            words_x_of_other = words_x;
            other_end = x + width;
        }
        let mut end = x + width;
        if let Some(after) = after {
            // Quiet, after the button.
            let x = end + VERSION_GAP;
            ops.push(text(
                after,
                x,
                y,
                LINE_SIZE,
                LINE_HEIGHT,
                colors.text_quiet.opacity(alpha),
                false,
            ));
            tag(&ops, &mut parts, Part::After(key));
            end = x + measure.width(after, LINE_SIZE, FontWeight::NORMAL, false);
        }
        let _ = end;
        // The fact under the row: what the agent costs for the open
        // project, or the kept command.
        let fact: Vec<Piece> = match (key, input.listed) {
            (AgentKey::Agent(n), Listed::Found(found)) => match input.cost {
                Some(cost) => vec![
                    Piece::plain("about", colors.text, LINE_SIZE),
                    Piece::plain(
                        &with_commas(cost.with(found[n].overhead)),
                        colors.text,
                        LINE_SIZE,
                    )
                    .bold(),
                    Piece::plain("tokens for", colors.text, LINE_SIZE),
                    Piece::plain(cost.project, colors.accent, LINE_SIZE),
                ],
                None => Vec::new(),
            },
            (AgentKey::Other, _) if input.line.is_none() => match input.command {
                Some((line, _)) => {
                    let room = left_room - words_x;
                    vec![Piece::plain(
                        &fit_line(line, room, measure),
                        colors.text_quiet,
                        LINE_SIZE,
                    )]
                }
                None => Vec::new(),
            },
            _ => Vec::new(),
        };
        if !fact.is_empty() {
            let laid = lay_out(&fact, input.size.0, LINE_HEIGHT, measure);
            let fact_alpha = alpha;
            text_ops(
                &mut ops,
                &laid,
                &fact,
                point(words_x, y + FACT_BELOW - LINE_HEIGHT / 2.0),
                |_| (fact_alpha, 0.0),
                Thing::TopLine,
            );
            tag(&ops, &mut parts, Part::Fact(key));
        }
        if can && arrival(index).0 > 0.0 {
            hits.push(AgentHit {
                key,
                area: hit_box(x, y, width),
            });
        }
    }

    // Explain "tokens" once in plain words under the three spend rules.
    ops.push(text(
        TOKEN_GLOSS,
        layout.spend_x,
        layout.spend[2] + FACT_BELOW,
        LINE_SIZE,
        LINE_HEIGHT,
        colors
            .text_quiet
            .opacity(words_in(rows.len().saturating_sub(1))),
        false,
    ));
    tag(&ops, &mut parts, Part::SpendGloss);

    // The typed line of "Another program", an inline confirm button beside
    // it, and its sentence.
    if let (Some(line), Some(&(_, y))) = (
        input.line,
        layout.rows.iter().find(|(key, _)| *key == AgentKey::Other),
    ) {
        let keep_x = other_end + VERSION_GAP;
        let can_keep = !line.text.trim().is_empty();
        let keep_w = agent_button(
            &mut ops,
            &mut parts,
            AgentKey::KeepCommand,
            KEEP_COMMAND,
            (keep_x, y),
            can_keep,
            can_keep,
            input,
            (1.0, 0.0),
            measure,
        );
        if can_keep {
            hits.push(AgentHit {
                key: AgentKey::KeepCommand,
                area: hit_box(keep_x, y, keep_w),
            });
        }
        let at = point(words_x_of_other, y + LINE_BELOW);
        let room = LINE_WIDTH.min(left_room - words_x_of_other);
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

    // The picture of what happens with this choice.
    let runs = match (input.current, input.listed) {
        (Current::Agent(n), Listed::Found(found)) => Runs::Agent(found[n].name.clone()),
        (Current::Command, _) => Runs::Command(
            input
                .command
                .map_or_else(String::new, |(_, program)| program.to_string()),
        ),
        (Current::Nothing, Listed::Looking) | (Current::Agent(_), Listed::Looking) => Runs::Looking,
        _ => Runs::Nobody,
    };
    let picture = build_runs(
        &RunsInput {
            project: input.project.map(|p| (p.scene, p.words)),
            runs: &runs,
            colors,
            mode: input.mode,
            room: layout.picture,
            t,
            reduce_motion: rm,
        },
        measure,
    );
    ops.extend(picture.ops);
    parts.extend(picture.pieces.into_iter().map(Part::Picture));

    // The bottom row: Esc "done".
    let first_row_key = rows.len();
    let done = AgentKey::Done;
    let width = agent_button(
        &mut ops,
        &mut parts,
        done,
        DONE,
        (LEFT, layout.bottom_y),
        false,
        true,
        input,
        arrival(first_row_key),
        measure,
    );
    if arrival(first_row_key).0 > 0.0 {
        hits.push(AgentHit {
            key: done,
            area: hit_box(LEFT, layout.bottom_y, width),
        });
    }

    AgentFrame { ops, parts, hits }
}

/// `line` cut to `room` pixels, with `…` where it was cut.
fn fit_line(line: &str, room: f32, measure: &dyn Measure) -> String {
    if measure.width(line, LINE_SIZE, FontWeight::NORMAL, false) <= room {
        return line.to_string();
    }
    let mut cut: String = line.to_string();
    while !cut.is_empty() {
        cut.pop();
        let tried = format!("{cut}…");
        if measure.width(&tried, LINE_SIZE, FontWeight::NORMAL, false) <= room {
            return tried;
        }
    }
    String::new()
}

/// The width of the button with `words`: as wide as its words.
fn button_width(words: &str, measure: &dyn Measure) -> f32 {
    let words_width = measure.width(words, BUTTON_WORDS, FontWeight::NORMAL, false);
    (words_width + 2.0 * WORDS_PAD).max(BUTTON_HEIGHT)
}

/// The button of `key` with `words`, its left end and middle at `at`, as
/// the buttons of the first screen: the main look for the current choice,
/// sunk while its key is down. Returns its width.
#[allow(clippy::too_many_arguments, reason = "what one button needs")]
fn agent_button(
    ops: &mut Vec<DrawOp>,
    parts: &mut Vec<Part>,
    key: AgentKey,
    words: &str,
    at: (f32, f32),
    main: bool,
    can: bool,
    input: &AgentInput,
    arrival: (f32, f32),
    measure: &dyn Measure,
) -> f32 {
    let words_width = measure.width(words, BUTTON_WORDS, FontWeight::NORMAL, false);
    let width = button_width(words, measure);
    let mut beat = input
        .buttons
        .iter()
        .find(|(of, _)| *of == key)
        .map(|(_, beat)| *beat)
        .unwrap_or_default();
    if let Some((down, since)) = input.press {
        if down == key {
            let pressed = key_press_beat(since, input.reduce_motion);
            beat.sink = beat.sink.max(pressed.sink);
            beat.lit = beat.lit.max(pressed.lit);
        }
    }
    // The current choice is a lit button, clearly lighter than the others:
    // it says which one is on, as on "make it yours".
    let mut button_colors = input.colors.buttons;
    if main {
        button_colors.tint_main = button_colors
            .tint_main
            .max(crate::canvas::draw::button::CHOSEN_TINT);
    }
    let look = ButtonLook {
        label: key.label(),
        words,
        words_width,
        mark: None,
        width,
        main,
        can,
        beat,
        reduce_motion: input.reduce_motion,
        colors: &button_colors,
        what: Thing::TopLine,
        words_what: Thing::TopLine,
        hint_what: Thing::TopLine,
        lens_what: Thing::TopLine,
        light: ButtonLight::REST,
        stretch: 0.0,
    };
    let mut button = Vec::new();
    button_commands(&mut button, Some(ops), &look, at.0, at.1, arrival, measure);
    // The glass and shapes, then the words on it.
    let split = button
        .iter()
        .position(|op| matches!(op, DrawOp::Button { .. }))
        .map_or(0, |at| at + 1);
    let words_ops = button.split_off(split);
    ops.extend(button);
    parts.resize(ops.len(), Part::Key(key));
    ops.extend(words_ops);
    parts.resize(ops.len(), Part::Words(key));
    width
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::canvas::agent_runs::{self, Piece as Pic};
    use crate::canvas::parts::{sample, PartsPicture};
    use crate::canvas::parts_svg::{fonts_folder, FontMeasure};
    use crate::theme::ThemeTokens;

    pub(crate) const ROOM: (f32, f32) = (1424.0, 838.0);
    const SIZES: [(f32, f32); 3] = [(1100.0, 720.0), (1424.0, 838.0), (1920.0, 1080.0)];

    pub(crate) fn two() -> Listed {
        Listed::Found(vec![
            AgentRow {
                name: "Claude Code".into(),
                version: Some("2.0.14".into()),
                overhead: 8_000,
            },
            AgentRow {
                name: "Codex".into(),
                version: Some("0.46.0".into()),
                overhead: 6_000,
            },
        ])
    }

    fn picture() -> PartsPicture {
        sample::picture("agent-pick").1
    }

    const COST: Cost<'static> = Cost {
        project: "scan-videos",
        tokens: 3_412,
        calls: 6,
    };

    fn input<'a>(
        listed: &'a Listed,
        colors: &'a PartsColors,
        picture: Option<&'a PartsPicture>,
    ) -> AgentInput<'a> {
        AgentInput {
            listed,
            current: Current::Agent(0),
            command: None,
            spend: SpendRule::AskOncePerProject,
            line: None,
            project: picture.map(|picture| Project {
                scene: &picture.scene,
                words: &picture.words,
            }),
            cost: picture.map(|_| COST),
            colors,
            mode: ThemeMode::Dark,
            size: ROOM,
            t: 30.0,
            reduce_motion: true,
            press: None,
            buttons: &[],
        }
    }

    type Said = (String, f32, f32, FontWeight, f32, gpui::Hsla);

    fn texts(frame: &AgentFrame, part: Part) -> Vec<Said> {
        frame
            .ops
            .iter()
            .zip(&frame.parts)
            .filter(|(_, p)| **p == part)
            .filter_map(|(op, _)| match op {
                DrawOp::Text {
                    text,
                    at,
                    weight,
                    size,
                    color,
                    ..
                } => Some((text.clone(), at.x, at.y, *weight, *size, *color)),
                _ => None,
            })
            .collect()
    }

    /// The button of `key`: its left end and middle, and whether it is
    /// the main one.
    struct Shown {
        main: bool,
    }

    fn key(frame: &AgentFrame, key: AgentKey) -> (gpui::Point<f32>, Shown) {
        frame
            .ops
            .iter()
            .zip(&frame.parts)
            .find_map(|(op, part)| match op {
                DrawOp::Button { drawing, .. } if *part == Part::Key(key) => {
                    let ring = drawing.ring.bounds;
                    Some((
                        gpui::point(ring.origin.x, ring.origin.y + ring.size.height / 2.0),
                        Shown { main: drawing.main },
                    ))
                }
                _ => None,
            })
            .unwrap_or_else(|| panic!("no button {key:?}"))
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

    /// The boxes of every text on screen.
    fn text_boxes(frame: &AgentFrame, measure: &FontMeasure) -> Vec<(String, Bounds<f32>)> {
        frame
            .ops
            .iter()
            .filter_map(|op| match op {
                DrawOp::Text {
                    text,
                    at,
                    size: font,
                    line_height,
                    weight,
                    mono,
                    ..
                } => {
                    let w = measure.width(text, *font, *weight, *mono);
                    // The letters, not the whole line box.
                    let pad = (line_height - font) / 2.0;
                    Some((
                        text.clone(),
                        Bounds {
                            origin: point(at.x, at.y + pad),
                            size: size(w, *font),
                        },
                    ))
                }
                _ => None,
            })
            .collect()
    }

    /// No text over another, every text inside the screen, and none
    /// smaller than the quiet size.
    fn assert_clean(frame: &AgentFrame, measure: &FontMeasure, room: (f32, f32)) {
        let boxes = text_boxes(frame, measure);
        for (k, (a, ra)) in boxes.iter().enumerate() {
            assert!(
                ra.origin.x >= 0.0 && ra.origin.x + ra.size.width <= room.0 + 0.5,
                "{a} leaves the screen at {room:?}"
            );
            assert!(ra.origin.y >= 0.0 && ra.origin.y + ra.size.height <= room.1);
            for (b, rb) in &boxes[..k] {
                let apart = ra.origin.x >= rb.origin.x + rb.size.width
                    || rb.origin.x >= ra.origin.x + ra.size.width
                    || ra.origin.y >= rb.origin.y + rb.size.height
                    || rb.origin.y >= ra.origin.y + ra.size.height;
                assert!(apart, "{a:?} is over {b:?} at {room:?}");
            }
        }
        for op in &frame.ops {
            if let DrawOp::Text { size, text, .. } = op {
                // The words on a button are the buttons' size everywhere.
                assert!(*size >= LINE_SIZE.min(BUTTON_WORDS), "{text} is {size} px");
            }
        }
    }

    #[test]
    fn the_chosen_agent_and_rule_are_clearly_lighter_than_the_others() {
        let colors = PartsColors::of(&ThemeTokens::static_noir());
        let listed = two();
        let picture = picture();
        let measure = FontMeasure::new(&fonts_folder());
        for room in SIZES {
            let mut inp = input(&listed, &colors, Some(&picture));
            inp.size = room;
            let frame = build_agent_pick(&inp, &measure);
            let faces: Vec<(bool, f32)> = frame
                .ops
                .iter()
                .zip(&frame.parts)
                .filter_map(|(op, part)| match (op, part) {
                    (DrawOp::Button { drawing, .. }, Part::Key(_)) => {
                        Some((drawing.main, drawing.face.top.l * drawing.face.top.a))
                    }
                    _ => None,
                })
                .collect();
            let chosen: Vec<f32> = faces.iter().filter(|f| f.0).map(|f| f.1).collect();
            let others: Vec<f32> = faces.iter().filter(|f| !f.0).map(|f| f.1).collect();
            assert!(!chosen.is_empty() && !others.is_empty());
            let darkest_chosen = chosen.iter().copied().fold(f32::MAX, f32::min);
            let lightest_other = others.iter().copied().fold(0.0, f32::max);
            assert!(
                darkest_chosen > lightest_other + 0.3,
                "{room:?}: chosen {darkest_chosen:.3}, others {lightest_other:.3}"
            );
        }
    }

    #[test]
    fn two_columns_each_under_its_question_with_shared_edges_and_baselines() {
        let colors = PartsColors::of(&ThemeTokens::static_noir());
        let listed = two();
        let picture = picture();
        let measure = FontMeasure::new(&fonts_folder());
        let frame = build_agent_pick(&input(&listed, &colors, Some(&picture)), &measure);
        // The two questions on one baseline, the same size.
        let left_q = &texts(&frame, Part::Headline)[0];
        let right_q = &texts(&frame, Part::SpendQuestion)[0];
        assert!((left_q.2 - right_q.2).abs() < 0.01);
        assert_eq!(left_q.4, right_q.4);
        let list = [
            AgentKey::Agent(0),
            AgentKey::Agent(1),
            AgentKey::Other,
            AgentKey::Off,
        ];
        let keys: Vec<_> = list.iter().map(|k| key(&frame, *k).0).collect();
        let words: Vec<_> = list
            .iter()
            .map(|k| texts(&frame, Part::Words(*k))[0].clone())
            .collect();
        for k in &keys {
            assert!((k.x - keys[0].x).abs() < 0.01);
        }
        let gaps: Vec<f32> = words.windows(2).map(|w| w[1].2 - w[0].2).collect();
        for gap in &gaps {
            assert!((gap - gaps[0]).abs() < 0.01, "{gaps:?}");
        }
        // The lists start close under their questions.
        assert!(words[0].2 - left_q.2 < 80.0);
        // The spend rules: their own left edge, on the baselines of the
        // first three rows of the list, under their question.
        let rules: Vec<_> = SPEND_RULES
            .iter()
            .map(|(rule, _)| texts(&frame, Part::Words(AgentKey::Spend(*rule)))[0].clone())
            .collect();
        let rule_keys: Vec<_> = SPEND_RULES
            .iter()
            .map(|(rule, _)| key(&frame, AgentKey::Spend(*rule)).0)
            .collect();
        for (k, rule) in rules.iter().enumerate() {
            assert!((rule_keys[k].x - rule_keys[0].x).abs() < 0.01);
            assert!((rule.2 - words[k].2).abs() < 0.01, "{rules:?} {words:?}");
        }
        let right_key = rule_keys[0];
        assert!((right_key.x - (right_q.1 + keys[0].x - left_q.1)).abs() < 0.01);
        // Only the current choice is the main button.
        assert!(key(&frame, list[0]).1.main);
        assert!(list[1..].iter().all(|k| !key(&frame, *k).1.main));
        assert!(
            key(&frame, AgentKey::Spend(SpendRule::AskOncePerProject))
                .1
                .main
        );
        assert!(!key(&frame, AgentKey::Spend(SpendRule::GoAhead)).1.main);
        // The version: after the name, quiet, not small.
        let version = &texts(&frame, Part::After(AgentKey::Agent(0)))[0];
        assert_eq!(version.0, "2.0.14");
        assert!(version.4 >= LINE_SIZE);
        assert_eq!(version.5, colors.text_quiet);
        // The cost under each agent, on the button's edge: the number bold,
        // the project in the accent color.
        let fact = texts(&frame, Part::Fact(AgentKey::Agent(0)));
        let said: Vec<&str> = fact.iter().map(|f| f.0.as_str()).collect();
        assert_eq!(said, ["about", "51,400", "tokens", "for", "scan-videos"]);
        assert!((fact[0].1 - keys[0].x).abs() < 0.5, "{fact:?} {keys:?}");
        assert_eq!(fact[1].3, FontWeight::BOLD);
        assert_eq!(fact[4].5, colors.accent);
        let codex = texts(&frame, Part::Fact(AgentKey::Agent(1)));
        assert_eq!(codex[1].0, "39,400");
        // Plain-English explanation of "tokens" sits under the spend rules.
        let gloss = texts(&frame, Part::SpendGloss);
        assert_eq!(gloss.len(), 1);
        assert_eq!(gloss[0].0, TOKEN_GLOSS);
        // The picture is under the lists and above the key row.
        let picture_top = frame
            .ops
            .iter()
            .zip(&frame.parts)
            .filter(|(_, part)| matches!(part, Part::Picture(_)))
            .filter_map(|(op, _)| match op {
                DrawOp::Polygon { points, .. } => points.iter().map(|p| p.y).reduce(f32::min),
                _ => None,
            })
            .reduce(f32::min)
            .unwrap();
        assert!(picture_top > codex[0].2 + LINE_HEIGHT);
        let block_name = texts(&frame, Part::Picture(Pic::BlockName));
        assert_eq!(block_name[0].0, "Claude Code");
        // Nothing is said twice, but the chosen agent's name on its block
        // in the picture; no text over another.
        let said: Vec<String> = frame
            .ops
            .iter()
            .zip(&frame.parts)
            .filter(|(_, part)| **part != Part::Picture(Pic::BlockName))
            .filter_map(|(op, _)| match op {
                DrawOp::Text { text, .. } => Some(text.clone()),
                _ => None,
            })
            .collect();
        for (k, word) in said.iter().enumerate() {
            if !["about", "tokens", "for", "scan-videos"].contains(&word.as_str()) {
                assert!(!said[..k].contains(word), "{word} twice");
            }
        }
        assert_clean(&frame, &measure, ROOM);
    }

    #[test]
    fn the_screen_is_composed_at_three_widths() {
        let colors = PartsColors::of(&ThemeTokens::static_noir());
        let listed = two();
        let picture = picture();
        let measure = FontMeasure::new(&fonts_folder());
        for room in SIZES {
            for project in [Some(&picture), None] {
                for current in [Current::Agent(1), Current::Command, Current::Off] {
                    let mut now = input(&listed, &colors, project);
                    now.size = room;
                    now.current = current;
                    now.command = Some(("/opt/tools/my-agent --json", "my-agent"));
                    let frame = build_agent_pick(&now, &measure);
                    assert_clean(&frame, &measure, room);
                    // The picture is there, and not taller than the room
                    // left for it.
                    assert!(frame.parts.iter().any(|p| matches!(p, Part::Picture(_))));
                    let lowest = frame
                        .ops
                        .iter()
                        .zip(&frame.parts)
                        .filter(|(_, part)| matches!(part, Part::Picture(_)))
                        .filter_map(|(op, _)| match op {
                            DrawOp::Polygon { points, .. } => {
                                points.iter().map(|p| p.y).reduce(f32::max)
                            }
                            _ => None,
                        })
                        .reduce(f32::max)
                        .unwrap();
                    let esc = key(&frame, AgentKey::Done).0;
                    assert!(lowest < esc.y - 10.0, "{room:?} {current:?}");
                }
            }
        }
    }

    #[test]
    fn the_picture_follows_the_choice() {
        let colors = PartsColors::of(&ThemeTokens::static_noir());
        let listed = two();
        let picture = picture();
        let measure = FontMeasure::new(&fonts_folder());
        let mut now = input(&listed, &colors, Some(&picture));
        let said = |frame: &AgentFrame, piece: Pic| -> Vec<String> {
            texts(frame, Part::Picture(piece))
                .into_iter()
                .map(|t| t.0)
                .collect()
        };
        now.current = Current::Agent(1);
        let frame = build_agent_pick(&now, &measure);
        assert_eq!(said(&frame, Pic::BlockName), ["Codex"]);
        assert_eq!(said(&frame, Pic::GroundName), [agent_runs::EMPTY_FOLDER]);
        assert_eq!(said(&frame, Pic::Tag(0)), [agent_runs::TO_AGENT]);
        assert_eq!(said(&frame, Pic::Tag(1)), [agent_runs::FROM_AGENT]);
        assert_eq!(said(&frame, Pic::Note), [agent_runs::CHECKS]);
        // Another command: its program on the block, and the gold note.
        now.current = Current::Command;
        now.command = Some(("/opt/tools/my-agent --json", "my-agent"));
        let frame = build_agent_pick(&now, &measure);
        assert_eq!(said(&frame, Pic::BlockName), ["my-agent"]);
        let notes = texts(&frame, Part::Picture(Pic::Note));
        let gold = notes
            .iter()
            .find(|n| n.0 == agent_runs::NOT_READ_ONLY)
            .unwrap();
        assert_eq!(gold.5, colors.warning);
        // No agent: no block, no bridge, one note on the project.
        now.current = Current::Off;
        let frame = build_agent_pick(&now, &measure);
        for piece in [Pic::Block, Pic::Bridge(0), Pic::Bridge(1), Pic::Tag(0)] {
            assert!(!frame.parts.contains(&Part::Picture(piece)), "{piece:?}");
        }
        assert_eq!(said(&frame, Pic::Note), [agent_runs::SPENDS_NOTHING]);
        // While looking: the block is an outline, with no name.
        let looking = Listed::Looking;
        let mut now = input(&looking, &colors, Some(&picture));
        now.current = Current::Nothing;
        let frame = build_agent_pick(&now, &measure);
        assert!(said(&frame, Pic::BlockName).is_empty());
        let outline = frame
            .ops
            .iter()
            .zip(&frame.parts)
            .filter(|(_, part)| **part == Part::Picture(Pic::Block))
            .all(|(op, _)| matches!(op, DrawOp::Ring { .. } | DrawOp::Line { .. }));
        assert!(outline);
        // With no project: three plain blocks stand for it.
        let frame = build_agent_pick(&input(&listed, &colors, None), &measure);
        let project = frame
            .parts
            .iter()
            .filter(|p| **p == Part::Picture(Pic::Project))
            .count();
        assert_eq!(
            project,
            4 * 3,
            "a ground and three blocks, three faces each"
        );
        assert!(texts(&frame, Part::Fact(AgentKey::Agent(0))).is_empty());
    }

    #[test]
    fn the_light_goes_out_and_back_and_stays_still_with_less_motion() {
        assert_eq!(agent_runs::light_at(10.0, true), None);
        let out = agent_runs::light_at(2.4 + 0.7, false).unwrap();
        assert_eq!(out.0, 0);
        assert!((out.1 - 0.5).abs() < 0.01);
        let back = agent_runs::light_at(2.4 + 1.7 + 0.35, false).unwrap();
        assert_eq!(back.0, 1);
        assert!(back.1 > 0.6, "it starts at the agent's end");
        let colors = PartsColors::of(&ThemeTokens::static_noir());
        let listed = two();
        let measure = FontMeasure::new(&fonts_folder());
        let mut now = input(&listed, &colors, None);
        now.t = 3.1;
        let frame = build_agent_pick(&now, &measure);
        assert!(!frame.parts.contains(&Part::Picture(Pic::Light)));
        now.reduce_motion = false;
        let frame = build_agent_pick(&now, &measure);
        assert!(frame.parts.contains(&Part::Picture(Pic::Light)));
    }

    #[test]
    fn the_current_agent_and_spend_rule_are_lit() {
        let colors = PartsColors::of(&ThemeTokens::static_noir());
        let listed = two();
        let measure = FontMeasure::new(&fonts_folder());
        let mut now = input(&listed, &colors, None);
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
        now.current = Current::Off;
        let frame = build_agent_pick(&now, &measure);
        assert!(key(&frame, AgentKey::Off).1.main);
        // With "No agent", the right-column spend rules are dimmed and disabled.
        assert_eq!(texts(&frame, Part::SpendQuestion)[0].5, colors.text_quiet);
        for (rule, _) in SPEND_RULES {
            let spend = AgentKey::Spend(rule);
            assert!(
                !key(&frame, spend).1.main,
                "spend rule {rule:?} is not lit when No agent is chosen"
            );
            assert!(
                !frame.hits.iter().any(|hit| hit.key == spend),
                "spend rule {rule:?} is not clickable when No agent is chosen"
            );
        }
        now.current = Current::Command;
        now.command = Some(("/opt/agent --json", "agent"));
        let frame = build_agent_pick(&now, &measure);
        assert!(key(&frame, AgentKey::Other).1.main);
        let kept: Vec<String> = texts(&frame, Part::Fact(AgentKey::Other))
            .into_iter()
            .map(|t| t.0)
            .collect();
        assert_eq!(kept.join(" "), "/opt/agent --json");
    }

    #[test]
    fn with_one_found_agent_and_with_none() {
        let colors = PartsColors::of(&ThemeTokens::static_noir());
        let measure = FontMeasure::new(&fonts_folder());
        let one = Listed::Found(vec![AgentRow {
            name: "Codex".into(),
            version: None,
            overhead: 6_000,
        }]);
        let frame = build_agent_pick(&input(&one, &colors, None), &measure);
        assert_eq!(texts(&frame, Part::Words(AgentKey::Agent(0)))[0].0, "Codex");
        assert!(texts(&frame, Part::After(AgentKey::Agent(0))).is_empty());
        assert!(texts(&frame, Part::Status).is_empty());

        let none = Listed::Found(Vec::new());
        let mut now = input(&none, &colors, None);
        now.current = Current::Nothing;
        let frame = build_agent_pick(&now, &measure);
        assert_eq!(texts(&frame, Part::Status)[0].0, NONE_FOUND);
        let mut keys: Vec<AgentKey> = frame
            .parts
            .iter()
            .filter_map(|part| match part {
                Part::Key(key) => Some(*key),
                _ => None,
            })
            .collect();
        keys.dedup();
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
        // The status line stands as one more row, on the buttons' edge.
        let status = &texts(&frame, Part::Status)[0];
        assert!((status.1 - key(&frame, AgentKey::Other).0.x).abs() < 0.5);
        let status_middle = status.2 + NAME_HEIGHT / 2.0;
        let other_middle = key(&frame, AgentKey::Other).0.y;
        let off_middle = key(&frame, AgentKey::Off).0.y;
        assert!(((other_middle - status_middle) - (off_middle - other_middle)).abs() < 0.5);
        // While looking, the same place says so.
        let frame = build_agent_pick(&input(&Listed::Looking, &colors, None), &measure);
        assert_eq!(texts(&frame, Part::Status)[0].0, LOOKING);
    }

    #[test]
    fn the_typed_line_opens_under_other_command() {
        let colors = PartsColors::of(&ThemeTokens::static_noir());
        let listed = two();
        let measure = FontMeasure::new(&fonts_folder());
        let mut now = input(&listed, &colors, None);
        now.line = Some(TypedLine {
            text: "my-agent --json",
            refused: None,
            since: 0.0,
        });
        let frame = build_agent_pick(&now, &measure);
        let other = &texts(&frame, Part::Words(AgentKey::Other))[0];
        let typed = &texts(&frame, Part::Typed)[0];
        assert_eq!(typed.0, "my-agent --json");
        let other_left = key(&frame, AgentKey::Other).0.x;
        assert!((typed.1 - other_left).abs() < 0.5, "under the button");
        assert!(typed.2 > other.2);
        assert!(frame.parts.contains(&Part::Caret));
        let sentence = &texts(&frame, Part::Sentence)[0];
        assert_eq!(sentence.0, HOW_IT_RUNS);
        assert!(sentence.2 > typed.2);
        let off = &texts(&frame, Part::Words(AgentKey::Off))[0];
        assert!(off.2 > sentence.2 + LINE_HEIGHT);
        assert_clean(&frame, &measure, ROOM);
        now.line = Some(TypedLine {
            text: "bin/agent",
            refused: Some(REFUSED_RELATIVE),
            since: 0.0,
        });
        let frame = build_agent_pick(&now, &measure);
        let refused = &texts(&frame, Part::Sentence)[0];
        assert_eq!(refused.5, colors.warning);
        assert!(!all_words(&frame).contains(&HOW_IT_RUNS.to_string()));
    }

    #[test]
    fn versions_costs_and_numbers_are_short() {
        assert_eq!(
            short_version("2.0.14 (Claude Code)").as_deref(),
            Some("2.0.14")
        );
        assert_eq!(short_version("codex-cli 0.46.0").as_deref(), Some("0.46.0"));
        assert_eq!(short_version("version unknown"), None);
        assert_eq!(with_commas(11_400), "11,400");
        assert_eq!(with_commas(900), "900");
        assert_eq!(with_commas(1_234_567), "1,234,567");
        assert_eq!(COST.with(8_000), 51_400);
    }

    /// The check pictures, as SVG in `UND_AGENT_OUT`.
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
        let picture = picture();
        let listed = two();
        let one = Listed::Found(vec![AgentRow {
            name: "Codex".into(),
            version: Some("0.46.0".into()),
            overhead: 6_000,
        }]);
        let none = Listed::Found(Vec::new());
        let write = |name: &str, input: &AgentInput| {
            let frame = build_agent_pick(input, &measure);
            let svg = to_svg(
                &frame.ops,
                input.size.0,
                input.size.1,
                colors.canvas,
                &fonts,
            );
            std::fs::write(out.join(format!("{name}.svg")), svg).unwrap();
        };
        let mut now = input(&listed, &colors, Some(&picture));
        now.t = 3.5;
        now.reduce_motion = false;
        write("two-found", &now);
        for (w, h) in [(1100.0, 720.0), (1920.0, 1080.0)] {
            now.size = (w, h);
            write(&format!("two-found-{w}"), &now);
        }
        let mut now = input(&one, &colors, Some(&picture));
        now.spend = SpendRule::GoAhead;
        write("one-found", &now);
        let mut now = input(&none, &colors, None);
        now.current = Current::Off;
        write("none-found", &now);
        write("no-project", &input(&listed, &colors, None));
        let mut now = input(&Listed::Looking, &colors, Some(&picture));
        now.current = Current::Nothing;
        write("looking", &now);
        let mut now = input(&listed, &colors, Some(&picture));
        now.current = Current::Command;
        now.command = Some(("/opt/tools/my-agent --json", "my-agent"));
        write("command-kept", &now);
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
    /// the screen arrives, `2` chooses Codex (its name goes on the block),
    /// `N` takes the block away and `1` brings it back, `O` opens the
    /// typed line, a command is typed and kept with Enter, `W` changes the
    /// spend rule, and `Esc` closes the screen.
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
        let picture = picture();
        let listed = two();
        const COMMAND: &str = "/opt/tools/my-agent --json";
        const TWO: f32 = 4.4;
        const OFF: f32 = 6.6;
        const ONE: f32 = 8.4;
        const OPEN: f32 = 10.4;
        const TYPE: f32 = 11.0;
        const LETTER: f32 = 0.065;
        const ENTER: f32 = TYPE + LETTER * COMMAND.len() as f32 + 0.6;
        const SPEND: f32 = ENTER + 2.4;
        const ESC: f32 = SPEND + 1.6;
        const END: f32 = ESC + 1.0;
        let frames = (END * 30.0) as usize;
        for frame in 0..frames {
            let t = frame as f32 / 30.0;
            let path = out.join(format!("f{frame:04}.svg"));
            if t > ESC + 0.35 {
                std::fs::write(&path, to_svg(&[], ROOM.0, ROOM.1, colors.canvas, &fonts)).unwrap();
                continue;
            }
            let pressed = |key: AgentKey, at: f32| (t >= at).then_some((key, t - at));
            let press = pressed(AgentKey::Done, ESC)
                .or_else(|| pressed(AgentKey::Spend(SpendRule::AskEveryTime), SPEND))
                .or_else(|| pressed(AgentKey::Other, OPEN).filter(|_| t < ENTER))
                .or_else(|| pressed(AgentKey::Agent(0), ONE))
                .or_else(|| pressed(AgentKey::Off, OFF))
                .or_else(|| pressed(AgentKey::Agent(1), TWO));
            let letters = (((t - TYPE) / LETTER).floor().max(-1.0) + 1.0) as usize;
            let typed = &COMMAND[..letters.min(COMMAND.len())];
            let mut now = input(&listed, &colors, Some(&picture));
            now.current = if t >= ENTER {
                Current::Command
            } else if t >= ONE {
                Current::Agent(0)
            } else if t >= OFF {
                Current::Off
            } else if t >= TWO {
                Current::Agent(1)
            } else {
                Current::Agent(0)
            };
            now.command = (t >= ENTER).then_some((COMMAND, "my-agent"));
            now.spend = if t >= SPEND {
                SpendRule::AskEveryTime
            } else {
                SpendRule::AskOncePerProject
            };
            now.line = (OPEN..ENTER).contains(&t).then_some(TypedLine {
                text: if t >= TYPE { typed } else { "" },
                refused: None,
                since: t - OPEN,
            });
            now.t = t;
            now.reduce_motion = false;
            now.press = press;
            let built = build_agent_pick(&now, &measure);
            std::fs::write(
                &path,
                to_svg(&built.ops, ROOM.0, ROOM.1, colors.canvas, &fonts),
            )
            .unwrap();
        }
    }
}
