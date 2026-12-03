//! The "make it yours" screen (board B5): the person changes how the
//! project is shown, and the change stays when the agent updates.
//!
//! Top to bottom: the headline; the project drawn small three times, one
//! picture per look (strips, islands, building), the current one lit and
//! a little larger, each with its key and its word under it on one
//! baseline; one sentence whose changeable words are in the accent color
//! with a thin underline; the features the person hid; a line to type a
//! wish on; how many tokens the project used; the key row.
//!
//! Worked out as drawing commands with no window (`build_make_yours`), as
//! the other screens are, so the painter and the SVG check draw the same
//! thing. The keys are a pure function too (`key`): a key gives a
//! `Change` and nothing else. Storing a change and asking the agent is
//! the app's part (#238).

// The app shows this screen from #238 on; until then only the tests use it.
#![allow(dead_code, reason = "the app wires it in #238")]

use gpui::{point, size, Bounds, FontWeight, Hsla};
use und_core::explain::{Arrangement, Explained, ShownBy, Words};
use und_core::requests::Requests;
use und_core::view::GraphIndex;

use crate::anim::ease_out_cubic;
use crate::anim::motion::{key_drop, span, word_arrival, WordTiming};
use crate::canvas::draw::button::{HEIGHT as BUTTON_HEIGHT, WORDS_PAD, WORDS_SIZE as BUTTON_WORDS};
use crate::canvas::draw::shape::Pt;
use crate::canvas::parts::FeaturePicture;
use crate::canvas::parts_buttons::{button_commands, key_press_beat, ButtonLook};
use crate::canvas::parts_frame::{
    build_frame, lay_out, mix, piece_boxes, text_ops, DrawOp, FrameInput, Measure, PartsColors,
    PartsMode, Piece, Thing, FIRST_CAMERA,
};
use crate::theme::ThemeMode;

pub const HEADLINE: &str = "make it yours, it stays when the AI updates";
/// The words of the three looks, under their keys.
pub const LOOK_WORDS: [&str; 3] = ["Strips", "Islands", "Building"];
pub const LOOKS: [Arrangement; 3] = [
    Arrangement::Strips,
    Arrangement::Islands,
    Arrangement::Building,
];
pub const TYPED_PROMPT: &str = "or say it in your own words";

/// The margins and the headline, as on the other screens.
const LEFT: f32 = 36.0;
const TITLE_TOP: f32 = 32.0;
const TITLE_SIZE: f32 = 26.0;
const TITLE_HEIGHT: f32 = 32.5;
/// The gap between two pictures.
const COLUMN_GAP: f32 = 44.0;
/// Room between the headline and the pictures.
const TITLE_TO_PICTURES: f32 = 28.0;
/// A picture that is not the current look is drawn this much smaller.
const OTHER_SCALE: f32 = 0.84;
/// A picture that is not the current look keeps this share of its
/// lightness over the canvas (`quiet`).
const QUIET_STRENGTH: f32 = 0.55;
/// From the bottom of the pictures to the middle of their keys.
const PICTURE_TO_KEY: f32 = 52.0;
/// The words of a look start this far right of its key.
const WORDS_AFTER_KEY: f32 = 14.0;
const LOOK_SIZE: f32 = 20.0;
const LOOK_HEIGHT: f32 = 28.0;
/// From the middle of the look keys to the top of the sentence.
const KEY_TO_SENTENCE: f32 = 50.0;
const SENTENCE_SIZE: f32 = 18.0;
const SENTENCE_HEIGHT: f32 = 30.0;
/// The gap between the lines of text under the pictures.
const LINE_GAP: f32 = 10.0;
const TOKENS_SIZE: f32 = 16.0;
const TOKENS_HEIGHT: f32 = 24.0;
/// The thin line under a changeable word, below the top of its line box.
const UNDERLINE_FROM_TOP: f32 = 25.0;
const UNDERLINE: f32 = 1.5;
/// The lit box behind the word `Tab` is on reaches this far around it.
const LIT_PAD_X: f32 = 5.0;
const LIT_PAD_Y: f32 = 2.0;
/// The typed line's caret.
const CARET_HEIGHT: f32 = 20.0;
const CARET_GAP: f32 = 3.0;
const CARET_BLINKS: f32 = 1.1;
/// The gap between the typed words and "Enter asks ..." after them.
/// The key row at the bottom, as on the other screens.
const ROW_FROM_BOTTOM: f32 = 48.0;
const ROW_WORDS_SIZE: f32 = 18.0;
const ROW_WORDS_HEIGHT: f32 = 26.0;
const ROW_GAP: f32 = 44.0;
const MIN_ROW_GAP: f32 = 30.0;

/// The headline arrives word by word, then the pictures build (each a
/// little after the one before, faster than the big picture), the keys
/// drop, and the lines come in one after another.
const HEADLINE_WORDS: WordTiming = WordTiming {
    start: 0.05,
    end: 0.6,
    span: 0.32,
    rise_px: 6.0,
};
const PICTURE_SPEED: f32 = 1.6;
const PICTURE_STAGGER: f32 = 0.12;
const KEYS_START: f32 = 1.1;
/// When `motion::key_drop` drops its first key.
const PRESET_KEYS_START: f32 = 4.1;
const KEY_STEP: f32 = 0.12;
const LINES_START: f32 = 1.4;
const LINE_STEP: f32 = 0.14;
const LINE_LEN: f32 = 0.3;
/// How much of its tint the button of the chosen look shows.
use crate::canvas::draw::button::CHOSEN_TINT;
/// The time a picture takes to light when its look is chosen.
const CHOOSE_LEN: f32 = 0.25;

/// When und may spend the agent's tokens. The same choices as the agent
/// screen's setting (#203); the app maps one to the other.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SpendRule {
    #[default]
    AskOncePerProject,
    AskEveryTime,
    GoAhead,
}

impl SpendRule {
    fn next(self) -> Self {
        match self {
            SpendRule::AskOncePerProject => SpendRule::AskEveryTime,
            SpendRule::AskEveryTime => SpendRule::GoAhead,
            SpendRule::GoAhead => SpendRule::AskOncePerProject,
        }
    }
}

/// A changeable word of the screen, a stop of `Tab`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Word {
    ShownBy(ShownBy),
    Words(Words),
    /// The agent's name; `Space` opens the agent screen.
    Agent,
    Spend(SpendRule),
    /// A feature the person hid, by its place in `MakeYours::hidden`.
    Hidden(usize),
}

/// A feature the person hid.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HiddenFeature {
    pub key: String,
    pub name: String,
}

/// What a key asks for. Nothing is stored here.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Change {
    Look(Arrangement),
    ShownBy(ShownBy),
    Words(Words),
    OpenAgentScreen,
    Spend(SpendRule),
    /// Show the hidden feature with this key again.
    Show(String),
    /// Ask the agent to draw it as the typed words say.
    Ask(String),
    /// Ask the agent again now, after the words changed.
    AskAgain,
    Done,
}

/// A key of this screen, as the app hands it over.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Char(char),
    Tab,
    ShiftTab,
    Space,
    Enter,
    Backspace,
    Esc,
}

/// What the screen shows and where `Tab` is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MakeYours {
    pub look: Arrangement,
    /// The changeable words, in the order `Tab` visits them. The typed
    /// line is the stop after the last word.
    pub words: Vec<Word>,
    /// The current stop: an index into `words`, or `words.len()` for the
    /// typed line.
    pub at: usize,
    pub typed: String,
    pub hidden: Vec<HiddenFeature>,
    /// Tokens the project used so far (`Store::explain_tokens_used`).
    pub used: u64,
    /// What asking with the typed words would cost, about.
    pub estimate: Option<u64>,
    /// The agent's name, like "Claude Code".
    pub agent: String,
    /// The project has a web app and a server: "where it runs" is
    /// offered.
    pub has_parts: bool,
    /// The words changed and the agent has not read the project again:
    /// what asking now would cost, about.
    pub ask_again: Option<u64>,
}

impl MakeYours {
    /// The screen with these choices, `Tab` on the first word.
    #[allow(clippy::too_many_arguments, reason = "one value per choice")]
    pub fn new(
        look: Arrangement,
        shown_by: ShownBy,
        words: Words,
        spend: SpendRule,
        agent: &str,
        hidden: Vec<HiddenFeature>,
        used: u64,
        has_parts: bool,
    ) -> Self {
        let mut screen = MakeYours {
            look,
            words: vec![
                Word::ShownBy(shown_by),
                Word::Words(words),
                Word::Agent,
                Word::Spend(spend),
            ],
            at: 0,
            typed: String::new(),
            hidden,
            used,
            estimate: None,
            agent: agent.to_string(),
            has_parts,
            ask_again: None,
        };
        screen.list_hidden();
        screen
    }

    /// The hidden features as words after the others.
    fn list_hidden(&mut self) {
        self.words.retain(|word| !matches!(word, Word::Hidden(_)));
        for at in 0..self.hidden.len() {
            self.words.push(Word::Hidden(at));
        }
        self.at = self.at.min(self.words.len());
    }

    /// The stop of the typed line.
    pub fn typed_stop(&self) -> usize {
        self.words.len()
    }

    pub fn typing(&self) -> bool {
        self.at == self.typed_stop()
    }

    /// The current word, when `Tab` is on a word.
    pub fn current(&self) -> Option<&Word> {
        self.words.get(self.at)
    }
}

/// Handles one key. Returns what the person asked for, if anything: the
/// screen itself only moves `Tab`, edits the typed line and keeps the
/// values it shows in step.
pub fn key(screen: &mut MakeYours, key: Key) -> Option<Change> {
    let stops = screen.words.len() + 1;
    match key {
        Key::Esc => Some(Change::Done),
        Key::Tab => {
            screen.at = (screen.at + 1) % stops;
            None
        }
        Key::ShiftTab => {
            screen.at = (screen.at + stops - 1) % stops;
            None
        }
        Key::Enter => {
            let wish = screen.typed.trim();
            if !wish.is_empty() {
                Some(Change::Ask(wish.to_string()))
            } else if screen.ask_again.is_some() {
                Some(Change::AskAgain)
            } else {
                None
            }
        }
        Key::Backspace if screen.typing() => {
            screen.typed.pop();
            None
        }
        Key::Backspace => None,
        Key::Space if screen.typing() => {
            screen.typed.push(' ');
            None
        }
        Key::Char(ch) if screen.typing() => {
            if !ch.is_control() {
                screen.typed.push(ch);
            }
            None
        }
        Key::Char(ch @ '1'..='3') => {
            let look = LOOKS[ch as usize - '1' as usize];
            screen.look = look;
            Some(Change::Look(look))
        }
        Key::Char(_) => None,
        Key::Space => step_word(screen),
    }
}

/// `Space` on the current word: its next value.
fn step_word(screen: &mut MakeYours) -> Option<Change> {
    let at = screen.at;
    let word = screen.words.get(at)?.clone();
    match word {
        Word::ShownBy(shown_by) => {
            let offered = ShownBy::offered(screen.has_parts);
            let here = offered.iter().position(|o| *o == shown_by).unwrap_or(0);
            let next = offered[(here + 1) % offered.len()];
            screen.words[at] = Word::ShownBy(next);
            Some(Change::ShownBy(next))
        }
        Word::Words(words) => {
            let next = match words {
                Words::Plain => Words::Programmer,
                Words::Programmer => Words::Plain,
            };
            screen.words[at] = Word::Words(next);
            Some(Change::Words(next))
        }
        Word::Agent => Some(Change::OpenAgentScreen),
        Word::Spend(rule) => {
            let next = rule.next();
            screen.words[at] = Word::Spend(next);
            Some(Change::Spend(next))
        }
        Word::Hidden(index) => {
            let feature = screen.hidden.remove(index);
            screen.list_hidden();
            Some(Change::Show(feature.key))
        }
    }
}

/// The words a changeable word shows.
pub fn word_text(screen: &MakeYours, word: &Word) -> String {
    match word {
        Word::ShownBy(ShownBy::WhatItDoes) => "what it does".to_string(),
        Word::ShownBy(ShownBy::WhereItRuns) => "where it runs".to_string(),
        Word::ShownBy(ShownBy::Folder) => "folder".to_string(),
        Word::Words(Words::Plain) => "plain words".to_string(),
        Word::Words(Words::Programmer) => "words for a programmer".to_string(),
        Word::Agent => screen.agent.clone(),
        Word::Spend(SpendRule::AskOncePerProject) => "once per project".to_string(),
        Word::Spend(SpendRule::AskEveryTime) => "every time".to_string(),
        Word::Spend(SpendRule::GoAhead) => "without asking".to_string(),
        Word::Hidden(at) => screen
            .hidden
            .get(*at)
            .map(|feature| feature.name.clone())
            .unwrap_or_default(),
    }
}

/// The project in each look, for the three small pictures.
pub struct Scenes {
    /// By `LOOKS`. A look that does not fit the project is drawn in the
    /// look und falls back to (`parts_looks::feature_scene`).
    pub looks: [Option<FeaturePicture>; 3],
}

impl Scenes {
    pub fn of(
        index: &GraphIndex,
        requests: &Requests,
        explained: &Explained,
        project: &str,
    ) -> Self {
        let looks = LOOKS.map(|look| {
            let mut in_look = explained.clone();
            in_look.recipe.arrangement = look;
            FeaturePicture::of(index, requests, &in_look, project, None)
        });
        Scenes { looks }
    }
}

/// Everything the screen depends on.
pub struct MakeYoursInput<'a> {
    pub screen: &'a MakeYours,
    pub scenes: &'a Scenes,
    pub colors: &'a PartsColors,
    pub mode: ThemeMode,
    /// Width and height of the screen, in pixels.
    pub size: (f32, f32),
    /// Seconds since the screen appeared.
    pub t: f32,
    /// "Motion: Less": nothing arrives or moves.
    pub reduce_motion: bool,
    /// The look before the current one, and seconds since the change.
    pub was: Option<(Arrangement, f32)>,
    /// A key going down: its label, and seconds since it was pressed.
    pub press: Option<(&'static str, f32)>,
}

/// What a drawing command is part of, for the tests.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    Headline,
    Picture(usize),
    LookKey(usize),
    LookWords(usize),
    /// The sentence of the changeable words; `Word(n)` marks the text,
    /// underline and lit box of word `n`.
    Sentence,
    Word(usize),
    Hidden,
    Typed,
    Caret,
    Tokens,
    RowKey(&'static str),
    RowWords(&'static str),
    /// The quiet words after a button: what asking costs.
    RowTail(&'static str),
}

/// A worked out screen.
pub struct MakeYoursFrame {
    pub ops: Vec<DrawOp>,
    /// What each command of `ops` is part of.
    pub parts: Vec<Part>,
    /// Where the three pictures were drawn, by `LOOKS`.
    pub pictures: [Option<Bounds<f32>>; 3],
}

/// "3,140".
fn with_commas(number: u64) -> String {
    let digits = number.to_string();
    let mut out = String::new();
    for (at, ch) in digits.chars().enumerate() {
        if at > 0 && (digits.len() - at).is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

/// One piece of a sentence and the word it is, when it is changeable.
struct Said {
    pieces: Vec<Piece>,
    words: Vec<Option<usize>>,
}

impl Said {
    fn new() -> Self {
        Said {
            pieces: Vec::new(),
            words: Vec::new(),
        }
    }

    fn plain(&mut self, text: &str, colors: &PartsColors, size: f32) {
        self.pieces.push(Piece::plain(text, colors.text, size));
        self.words.push(None);
    }

    /// The same, starting a new row.
    fn row(&mut self, text: &str, colors: &PartsColors, size: f32) {
        self.pieces
            .push(Piece::plain(text, colors.text, size).on_new_row());
        self.words.push(None);
    }

    fn word(&mut self, screen: &MakeYours, at: usize, colors: &PartsColors, size: f32) {
        let text = word_text(screen, &screen.words[at]);
        self.pieces
            .push(Piece::plain(&text, colors.accent, size).whole());
        self.words.push(Some(at));
    }
}

/// The sentence of the choices: "grouped by **what it does**, explained
/// in **plain words** by **Claude Code**, und asks **once per project**
/// before spending tokens".
fn choices_sentence(screen: &MakeYours, colors: &PartsColors) -> Said {
    let mut said = Said::new();
    let at = |wanted: fn(&Word) -> bool| screen.words.iter().position(wanted);
    let size = SENTENCE_SIZE;
    if let Some(shown) = at(|w| matches!(w, Word::ShownBy(_))) {
        said.plain("grouped by", colors, size);
        said.word(screen, shown, colors, size);
    }
    if let Some(words) = at(|w| matches!(w, Word::Words(_))) {
        said.plain(", explained in", colors, size);
        said.word(screen, words, colors, size);
    }
    if let Some(agent) = at(|w| matches!(w, Word::Agent)) {
        said.plain("by", colors, size);
        said.word(screen, agent, colors, size);
    }
    // The rule for tokens starts its own row, where the comma would be,
    // so no word is left alone on a row.
    if let Some(spend) = at(|w| matches!(w, Word::Spend(_))) {
        match screen.words[spend] {
            Word::Spend(SpendRule::GoAhead) => {
                said.row("und spends tokens", colors, size);
                said.word(screen, spend, colors, size);
            }
            _ => {
                said.row("und asks", colors, size);
                said.word(screen, spend, colors, size);
                said.plain("before spending tokens", colors, size);
            }
        }
    }
    if screen.ask_again.is_some() {
        said.row(
            &format!("the words change when {} reads it again", screen.agent),
            colors,
            size,
        );
    }
    said
}

/// "you hid **deleting a scan** and **sharing a scan**", or `None`.
fn hidden_sentence(screen: &MakeYours, colors: &PartsColors) -> Option<Said> {
    let stops: Vec<usize> = (0..screen.words.len())
        .filter(|&at| matches!(screen.words[at], Word::Hidden(_)))
        .collect();
    if stops.is_empty() {
        return None;
    }
    let mut said = Said::new();
    let size = SENTENCE_SIZE;
    said.plain("you hid", colors, size);
    let last = stops.len() - 1;
    for (number, &at) in stops.iter().enumerate() {
        if number > 0 {
            said.plain(if number == last { "and" } else { "," }, colors, size);
        }
        said.word(screen, at, colors, size);
    }
    Some(said)
}

/// "**3,140** tokens used on this project so far".
fn tokens_pieces(used: u64, colors: &PartsColors) -> Vec<Piece> {
    if used == 0 {
        return vec![Piece::plain(
            "no tokens used on this project yet",
            colors.text,
            TOKENS_SIZE,
        )];
    }
    let unit = if used == 1 { "token" } else { "tokens" };
    vec![
        Piece::plain(&with_commas(used), colors.text, TOKENS_SIZE).bold(),
        Piece::plain(
            &format!("{unit} used on this project so far"),
            colors.text,
            TOKENS_SIZE,
        ),
    ]
}

/// The keys of the bottom row with their words. `Enter` is the main key
/// when it is there, else `Tab`.
fn row_keys(screen: &MakeYours) -> Vec<(&'static str, String, Option<String>)> {
    let about = |cost: Option<u64>| cost.map(|cost| format!("about {} tokens", with_commas(cost)));
    let mut row = vec![("Tab", "Next choice".to_string(), None)];
    if !screen.typed.trim().is_empty() {
        row.push((
            "Enter",
            format!("Ask {}", screen.agent),
            about(screen.estimate),
        ));
    } else {
        row.push(("Space", "Change it".to_string(), None));
        if let Some(cost) = screen.ask_again {
            row.push((
                "Enter",
                format!("Ask {} again", screen.agent),
                about(Some(cost)),
            ));
        }
    }
    row.push(("Esc", "Done".to_string(), None));
    row
}

/// The places of the screen.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Layout {
    /// The left edge of each column, and their width.
    pub columns: [f32; 3],
    pub column_width: f32,
    pub picture_top: f32,
    /// The bottom of every picture: one baseline.
    pub picture_bottom: f32,
    /// The middle of the look keys.
    pub key_y: f32,
    /// The top of the first line under the keys.
    pub lines_top: f32,
    /// The middle of the bottom row.
    pub row_y: f32,
}

impl Layout {
    /// The places for a screen of `room` whose lines under the keys take
    /// `lines` pixels.
    fn of(room: (f32, f32), lines: f32) -> Self {
        let (width, height) = room;
        let column_width = ((width - 2.0 * LEFT - 2.0 * COLUMN_GAP) / 3.0).max(1.0);
        let columns = [0.0, 1.0, 2.0].map(|k| LEFT + k * (column_width + COLUMN_GAP));
        let row_y = height - ROW_FROM_BOTTOM;
        // The lines end a key's depth above the row; the keys and the
        // pictures stand above them.
        let lines_bottom = row_y - BUTTON_HEIGHT * 0.85 - LINE_GAP * 2.0;
        let lines_top = lines_bottom - lines;
        let key_y = lines_top - KEY_TO_SENTENCE;
        let picture_bottom = key_y - PICTURE_TO_KEY;
        let picture_top = TITLE_TOP + TITLE_HEIGHT + TITLE_TO_PICTURES;
        Self {
            columns,
            column_width,
            picture_top,
            picture_bottom,
            key_y,
            lines_top,
            row_y,
        }
    }
}

/// How lit the picture of look `column` is: 1 for the current look, 0
/// for the others, in between for a moment after a change.
fn lit_share(input: &MakeYoursInput, column: usize) -> f32 {
    let current = LOOKS[column] == input.screen.look;
    let k = match input.was {
        Some((_, since)) if !input.reduce_motion => ease_out_cubic(span(since, 0.0, CHOOSE_LEN)),
        _ => 1.0,
    };
    let was = input.was.is_some_and(|(was, _)| was == LOOKS[column]);
    match (current, was) {
        (true, true) => 1.0,
        (true, false) => k,
        (false, true) => 1.0 - k,
        (false, false) => 0.0,
    }
}

/// The small picture of one look, fitted into `room` by the same rule
/// for every look (as large as fits, keeping its shape), with its lowest
/// point on `bottom` and its middle on `middle_x`. Returns its commands
/// and where it landed.
fn small_picture(
    picture: &FeaturePicture,
    column: usize,
    input: &MakeYoursInput,
    room: (f32, f32),
    bottom: f32,
    middle_x: f32,
    measure: &dyn Measure,
) -> (Vec<DrawOp>, Option<Bounds<f32>>) {
    let colors = input.colors;
    let rm = input.reduce_motion;
    let frame_at = |t: f32, reduce_motion: bool| {
        build_frame(
            &FrameInput {
                scene: &picture.scene,
                words: &picture.words,
                camera: FIRST_CAMERA,
                colors,
                size: room,
                t,
                reduce_motion,
                pointer: None,
                press: None,
                follow: [None; 3],
                mode: PartsMode {
                    bare: true,
                    ..PartsMode::default()
                },
            },
            measure,
        )
    };
    let t = if rm {
        10.0
    } else {
        ((input.t - PICTURE_STAGGER * column as f32) * PICTURE_SPEED).max(0.0)
    };
    let frame = frame_at(t, rm);
    // Where the finished picture lands and how large: worked out from its
    // last frame, so it does not move while it builds.
    let Some(bounds) = polygon_bounds(&frame_at(10.0, true).ops) else {
        return (Vec::new(), None);
    };
    let k = (room.0 / bounds.size.width.max(1.0)).min(room.1 / bounds.size.height.max(1.0));
    let anchor = point(
        bounds.origin.x + bounds.size.width / 2.0,
        bounds.origin.y + bounds.size.height,
    );
    let place = |p: Pt| {
        point(
            middle_x + (p.x - anchor.x) * k,
            bottom + (p.y - anchor.y) * k,
        )
    };
    let lit = lit_share(input, column);
    let tone = |color: Hsla| mix(quiet(color, colors), color, lit);
    let ops = frame
        .ops
        .into_iter()
        .map(|op| match op {
            DrawOp::Polygon {
                points,
                fill,
                edge,
                what,
            } => DrawOp::Polygon {
                points: points.into_iter().map(place).collect(),
                fill: tone(fill),
                edge: edge.map(tone),
                what,
            },
            DrawOp::Line {
                from,
                to,
                width,
                color,
                what,
            } => DrawOp::Line {
                from: place(from),
                to: place(to),
                width: width * k,
                color: tone(color),
                what,
            },
            DrawOp::Ring {
                points,
                width,
                color,
                what,
            } => DrawOp::Ring {
                points: points.into_iter().map(place).collect(),
                width: width * k,
                color: tone(color),
                what,
            },
            DrawOp::Ellipse {
                center,
                rx,
                ry,
                color,
                what,
            } => DrawOp::Ellipse {
                center: place(center),
                rx: rx * k,
                ry: ry * k,
                color: tone(color),
                what,
            },
            other => other,
        })
        .collect();
    let landed = Bounds {
        origin: place(bounds.origin),
        size: size(bounds.size.width * k, bounds.size.height * k),
    };
    (ops, Some(landed))
}

/// A color of a look that is not chosen: the same lightness steps at
/// about half their strength over the canvas, with no color of its own,
/// so its shapes read clearly but quieter than the chosen look's.
fn quiet(color: Hsla, colors: &PartsColors) -> Hsla {
    let canvas = colors.canvas;
    Hsla {
        h: colors.web_app.h,
        s: color.s.min(0.1),
        l: canvas.l + (color.l - canvas.l) * QUIET_STRENGTH,
        a: color.a,
    }
}

/// The box around every shape of `ops`.
fn polygon_bounds(ops: &[DrawOp]) -> Option<Bounds<f32>> {
    let mut low = point(f32::MAX, f32::MAX);
    let mut high = point(f32::MIN, f32::MIN);
    for op in ops {
        if let DrawOp::Polygon { points, .. } = op {
            for p in points {
                low = point(low.x.min(p.x), low.y.min(p.y));
                high = point(high.x.max(p.x), high.y.max(p.y));
            }
        }
    }
    (low.x <= high.x).then(|| Bounds {
        origin: low,
        size: size(high.x - low.x, high.y - low.y),
    })
}

/// A button of the screen as it arrives: its glass, its words and, on
/// point, its key. The commands come with the glass first and the button
/// next, then the words (`ways_in::split_at_button`). Returns them and the
/// button's width.
#[allow(clippy::too_many_arguments, reason = "what one button needs")]
fn word_button(
    under: &[DrawOp],
    label: &'static str,
    words: &str,
    at: (f32, f32),
    main: bool,
    input: &MakeYoursInput,
    arrival: (f32, f32),
    measure: &dyn Measure,
) -> (Vec<DrawOp>, f32) {
    let words_width = measure.width(words, BUTTON_WORDS, FontWeight::NORMAL, false);
    let width = (words_width + 2.0 * WORDS_PAD).max(BUTTON_HEIGHT);
    let beat = match input.press {
        Some((down, since)) if down == label => key_press_beat(since, input.reduce_motion),
        _ => Default::default(),
    };
    // The look that is chosen is a lit button, clearly lighter than the
    // two others (it says which one is on, as well as being the main one).
    let mut button_colors = input.colors.buttons;
    if matches!(label, "1" | "2" | "3") {
        button_colors.tint_main = CHOSEN_TINT;
    }
    let look = ButtonLook {
        label,
        words,
        words_width,
        mark: None,
        width,
        main,
        can: true,
        beat,
        reduce_motion: input.reduce_motion,
        colors: &button_colors,
        what: Thing::TopLine,
        words_what: Thing::TopLine,
        hint_what: Thing::TopLine,
        lens_what: Thing::TopLine,
        light: crate::canvas::draw::button::ButtonLight::REST,
        stretch: 0.0,
    };
    let mut ops = Vec::new();
    button_commands(&mut ops, Some(under), &look, at.0, at.1, arrival, measure);
    (ops, width)
}

/// The width of the quiet words after a button, with the gap before them.
fn tail_width_of(words: &str, measure: &dyn Measure) -> f32 {
    WORDS_AFTER_KEY + measure.width(words, ROW_WORDS_SIZE, FontWeight::NORMAL, false)
}

/// A text run of one line.
fn text_op(text: &str, at: Pt, size: f32, height: f32, color: Hsla, bold: bool) -> DrawOp {
    DrawOp::Text {
        text: text.to_string(),
        at,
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
    }
}

/// Draws a sentence with changeable words at `origin`: the lit box behind
/// the current word, then the words, then the underlines.
#[allow(clippy::too_many_arguments, reason = "the sentence and where it goes")]
fn sentence_ops(
    ops: &mut Vec<DrawOp>,
    parts: &mut Vec<Part>,
    said: &Said,
    part: Part,
    origin: Pt,
    width: f32,
    current: Option<usize>,
    alpha: f32,
    colors: &PartsColors,
    measure: &dyn Measure,
) -> f32 {
    let laid = lay_out(&said.pieces, width, SENTENCE_HEIGHT, measure);
    let boxes = piece_boxes(&laid);
    for (piece, bounds) in &boxes {
        if let Some(word) = said.words[*piece].filter(|w| Some(*w) == current) {
            ops.push(DrawOp::Rect {
                bounds: Bounds {
                    origin: point(
                        origin.x + bounds.origin.x - LIT_PAD_X,
                        origin.y + bounds.origin.y + LIT_PAD_Y,
                    ),
                    size: size(
                        bounds.size.width + 2.0 * LIT_PAD_X,
                        bounds.size.height - 2.0 * LIT_PAD_Y,
                    ),
                },
                radius: 4.0,
                fill: colors.accent.opacity(0.2 * alpha),
                border: None,
                what: Thing::TopLine,
            });
            parts.resize(ops.len(), Part::Word(word));
        }
    }
    // Each text run belongs to the word of its piece.
    let pieces = std::cell::RefCell::new(Vec::new());
    text_ops(
        ops,
        &laid,
        &said.pieces,
        origin,
        |placed| {
            pieces.borrow_mut().push(placed.piece());
            (alpha, 0.0)
        },
        Thing::TopLine,
    );
    if alpha > 0.0 {
        for piece in pieces.into_inner() {
            parts.push(said.words[piece].map_or(part, Part::Word));
        }
    }
    for (piece, bounds) in &boxes {
        if let Some(word) = said.words[*piece] {
            ops.push(DrawOp::Rect {
                bounds: Bounds {
                    origin: point(
                        origin.x + bounds.origin.x,
                        origin.y + bounds.origin.y + UNDERLINE_FROM_TOP,
                    ),
                    size: size(bounds.size.width, UNDERLINE),
                },
                radius: 0.0,
                fill: colors.accent.opacity(0.7 * alpha),
                border: None,
                what: Thing::TopLine,
            });
            parts.push(Part::Word(word));
        }
    }
    laid.size().1
}

/// Builds the whole screen.
pub fn build_make_yours(input: &MakeYoursInput, measure: &dyn Measure) -> MakeYoursFrame {
    let screen = input.screen;
    let colors = input.colors;
    let rm = input.reduce_motion;
    let t = if rm { 10.0 } else { input.t };
    let (width, _) = input.size;
    let text_width = width - 2.0 * LEFT;
    let mut ops: Vec<DrawOp> = Vec::new();
    let mut parts: Vec<Part> = Vec::new();
    let tag = |ops: &Vec<DrawOp>, parts: &mut Vec<Part>, part: Part| {
        parts.resize(ops.len(), part);
    };

    // The lines under the keys, measured first: the pictures take what
    // is left.
    let choices = choices_sentence(screen, colors);
    let hidden = hidden_sentence(screen, colors);
    let rows = |said: &Said| {
        lay_out(&said.pieces, text_width, SENTENCE_HEIGHT, measure)
            .size()
            .1
    };
    let mut lines = rows(&choices) + LINE_GAP + SENTENCE_HEIGHT + LINE_GAP + TOKENS_HEIGHT;
    if let Some(hidden) = &hidden {
        lines += rows(hidden) + LINE_GAP;
    }
    let layout = Layout::of(input.size, lines);

    // The headline, word by word.
    let headline = [Piece::plain(HEADLINE, colors.text, TITLE_SIZE).bold()];
    let laid = lay_out(&headline, text_width, TITLE_HEIGHT, measure);
    let count = HEADLINE.split_whitespace().count();
    let word = std::cell::Cell::new(0);
    text_ops(
        &mut ops,
        &laid,
        &headline,
        point(LEFT, TITLE_TOP),
        |_| {
            let arrival = word_arrival(HEADLINE_WORDS, word.get(), count, t, rm);
            word.set(word.get() + 1);
            (arrival.opacity, arrival.rise_px)
        },
        Thing::TopLine,
    );
    tag(&ops, &mut parts, Part::Headline);

    // The three pictures, on one baseline, the current one larger.
    let full = (
        layout.column_width,
        (layout.picture_bottom - layout.picture_top).max(1.0),
    );
    let mut pictures = [None; 3];
    for (column, picture) in input.scenes.looks.iter().enumerate() {
        let Some(picture) = picture else {
            continue;
        };
        let lit = lit_share(input, column);
        let scale = OTHER_SCALE + (1.0 - OTHER_SCALE) * lit;
        let room = (full.0 * scale, full.1 * scale);
        let middle_x = layout.columns[column] + layout.column_width / 2.0;
        let (picture_ops, landed) = small_picture(
            picture,
            column,
            input,
            room,
            layout.picture_bottom,
            middle_x,
            measure,
        );
        ops.extend(picture_ops);
        tag(&ops, &mut parts, Part::Picture(column));
        pictures[column] = landed;
    }

    // The buttons of the looks, on one baseline: the key of each shows on
    // point.
    let key_arrival = |index: usize| {
        let arrival = key_drop(t - KEYS_START + PRESET_KEYS_START, index, rm);
        (arrival.opacity, arrival.drop_px)
    };
    let fade_in = |start: f32| {
        if rm {
            1.0
        } else {
            ease_out_cubic(span(t, start, LINE_LEN))
        }
    };
    const KEY_LABELS: [&str; 3] = ["1", "2", "3"];
    for column in 0..3 {
        let label = KEY_LABELS[column];
        let current = LOOKS[column] == screen.look;
        let (button, _) = word_button(
            &ops,
            label,
            LOOK_WORDS[column],
            (layout.columns[column], layout.key_y),
            current,
            input,
            key_arrival(column),
            measure,
        );
        let (shapes, words) = crate::canvas::ways_in::split_at_button(button);
        ops.extend(shapes);
        tag(&ops, &mut parts, Part::LookKey(column));
        ops.extend(words);
        tag(&ops, &mut parts, Part::LookWords(column));
    }

    // The lines: the choices, the hidden features, the typed line, the
    // tokens.
    let mut y = layout.lines_top;
    let mut line = 0;
    let current = screen.current().map(|_| screen.at);
    let alpha = fade_in(LINES_START);
    y += sentence_ops(
        &mut ops,
        &mut parts,
        &choices,
        Part::Sentence,
        point(LEFT, y),
        text_width,
        current,
        alpha,
        colors,
        measure,
    ) + LINE_GAP;
    line += 1;
    if let Some(hidden) = &hidden {
        let alpha = fade_in(LINES_START + LINE_STEP * line as f32);
        y += sentence_ops(
            &mut ops,
            &mut parts,
            hidden,
            Part::Hidden,
            point(LEFT, y),
            text_width,
            current,
            alpha,
            colors,
            measure,
        ) + LINE_GAP;
        line += 1;
    }
    let alpha = fade_in(LINES_START + LINE_STEP * line as f32);
    typed_line(&mut ops, &mut parts, input, point(LEFT, y), alpha, measure);
    y += SENTENCE_HEIGHT + LINE_GAP;
    line += 1;
    let alpha = fade_in(LINES_START + LINE_STEP * line as f32);
    let tokens = tokens_pieces(screen.used, colors);
    let laid = lay_out(&tokens, text_width, TOKENS_HEIGHT, measure);
    text_ops(
        &mut ops,
        &laid,
        &tokens,
        point(LEFT, y),
        |_| (alpha, 0.0),
        Thing::TopLine,
    );
    tag(&ops, &mut parts, Part::Tokens);

    // The row of buttons. On a narrow window the gaps close up a little,
    // and if that is not enough "Change it" leaves while "Ask" is there.
    // What asking costs stands after its button, in quiet words.
    let mut row = row_keys(screen);
    let has_enter = row.iter().any(|(label, ..)| *label == "Enter");
    let tail_width = |tail: &Option<String>| {
        tail.as_ref().map_or(0.0, |words| {
            WORDS_AFTER_KEY + measure.width(words, ROW_WORDS_SIZE, FontWeight::NORMAL, false)
        })
    };
    let row_width = |row: &[(&'static str, String, Option<String>)], gap: f32| {
        row.iter()
            .map(|(_, words, tail)| {
                let width =
                    measure.width(words, BUTTON_WORDS, FontWeight::NORMAL, false) + 2.0 * WORDS_PAD;
                width.max(BUTTON_HEIGHT) + tail_width(tail)
            })
            .sum::<f32>()
            + gap * (row.len() - 1) as f32
    };
    let mut gap = ROW_GAP;
    if row_width(&row, gap) > text_width {
        gap = MIN_ROW_GAP;
        if row_width(&row, gap) > text_width && has_enter {
            row.retain(|(label, ..)| *label != "Space");
        }
    }
    let mut x = LEFT;
    for (number, (label, words, tail)) in row.into_iter().enumerate() {
        let main = if has_enter {
            label == "Enter"
        } else {
            number == 0
        };
        let index = 3 + number;
        let (button, width) = word_button(
            &ops,
            label,
            &words,
            (x, layout.row_y),
            main,
            input,
            key_arrival(index),
            measure,
        );
        let (shapes, inside) = crate::canvas::ways_in::split_at_button(button);
        ops.extend(shapes);
        tag(&ops, &mut parts, Part::RowKey(label));
        ops.extend(inside);
        tag(&ops, &mut parts, Part::RowWords(label));
        x += width;
        if let Some(tail) = tail {
            let alpha = fade_in(KEYS_START + KEY_STEP * index as f32 + 0.08);
            if alpha > 0.0 {
                ops.push(text_op(
                    &tail,
                    point(x + WORDS_AFTER_KEY, layout.row_y - ROW_WORDS_HEIGHT / 2.0),
                    ROW_WORDS_SIZE,
                    ROW_WORDS_HEIGHT,
                    colors.text_quiet.opacity(alpha),
                    false,
                ));
            }
            tag(&ops, &mut parts, Part::RowTail(label));
            x += tail_width_of(&tail, measure);
        }
        x += gap;
    }

    MakeYoursFrame {
        ops,
        parts,
        pictures,
    }
}

/// "or say it in your own words", what was typed and the caret. What
/// asking costs stands in the key row only. Only the end of a long text
/// shows, as in a field that scrolls.
fn typed_line(
    ops: &mut Vec<DrawOp>,
    parts: &mut Vec<Part>,
    input: &MakeYoursInput,
    at: Pt,
    alpha: f32,
    measure: &dyn Measure,
) {
    if alpha <= 0.0 {
        return;
    }
    let screen = input.screen;
    let colors = input.colors;
    let width = |text: &str, bold: bool| {
        let weight = if bold {
            FontWeight::BOLD
        } else {
            FontWeight::NORMAL
        };
        measure.width(text, SENTENCE_SIZE, weight, false)
    };
    let room = input.size.0 - 2.0 * LEFT;
    ops.push(text_op(
        TYPED_PROMPT,
        at,
        SENTENCE_SIZE,
        SENTENCE_HEIGHT,
        colors.text.opacity(alpha),
        false,
    ));
    parts.resize(ops.len(), Part::Typed);
    let mut x = at.x + width(TYPED_PROMPT, false) + width(" ", false) * 2.0;
    let mut shown = screen.typed.as_str();
    let free = (at.x + room - x - CARET_GAP * 2.0).max(0.0);
    while !shown.is_empty() && width(shown, true) > free {
        let mut chars = shown.chars();
        chars.next();
        shown = chars.as_str();
    }
    if !shown.is_empty() {
        ops.push(text_op(
            shown,
            point(x, at.y),
            SENTENCE_SIZE,
            SENTENCE_HEIGHT,
            colors.text.opacity(alpha),
            true,
        ));
        parts.resize(ops.len(), Part::Typed);
        x += width(shown, true);
    }
    // The caret blinks while the line takes the typing.
    let on = input.reduce_motion || (input.t * CARET_BLINKS).fract() < 0.6;
    if screen.typing() && on {
        ops.push(DrawOp::Rect {
            bounds: Bounds {
                origin: point(x + CARET_GAP, at.y + (SENTENCE_HEIGHT - CARET_HEIGHT) / 2.0),
                size: size(2.0, CARET_HEIGHT),
            },
            radius: 0.0,
            fill: colors.accent.opacity(alpha),
            border: None,
            what: Thing::TopLine,
        });
        parts.resize(ops.len(), Part::Caret);
    }
}

#[cfg(test)]
mod tests {
    use std::sync::OnceLock;

    use super::*;
    use crate::canvas::parts_looks::sample::{in_look, Project};
    use crate::canvas::parts_svg::{fonts_folder, to_svg, FontMeasure};
    use crate::theme::ThemeTokens;

    /// The window of the boards without its title bar, and the two
    /// smaller windows the layout must fit.
    const ROOM: (f32, f32) = (1424.0, 838.0);
    const SIZES: [(f32, f32); 3] = [ROOM, (1280.0, 800.0), (1024.0, 700.0)];

    fn scenes(project: Project) -> &'static Scenes {
        static WEBAPP: OnceLock<Scenes> = OnceLock::new();
        static TYPESCRIPT: OnceLock<Scenes> = OnceLock::new();
        let cell = match project {
            Project::Typescript => &TYPESCRIPT,
            _ => &WEBAPP,
        };
        // The names of the looks as the sample writes them (not the words
        // on the buttons, which start with a capital).
        cell.get_or_init(|| Scenes {
            looks: ["strips", "islands", "building"]
                .map(|look| Some(in_look(project, look).features)),
        })
    }

    fn colors() -> &'static PartsColors {
        static COLORS: OnceLock<PartsColors> = OnceLock::new();
        COLORS.get_or_init(|| PartsColors::of(&ThemeTokens::static_noir()))
    }

    fn measure() -> &'static FontMeasure {
        static MEASURE: OnceLock<FontMeasure> = OnceLock::new();
        MEASURE.get_or_init(|| FontMeasure::new(&fonts_folder()))
    }

    fn hid(key: &str, name: &str) -> HiddenFeature {
        HiddenFeature {
            key: key.to_string(),
            name: name.to_string(),
        }
    }

    /// The screen of the web app sample as it first opens.
    fn webapp() -> MakeYours {
        MakeYours::new(
            Arrangement::Strips,
            ShownBy::WhatItDoes,
            Words::Plain,
            SpendRule::AskOncePerProject,
            "Claude Code",
            Vec::new(),
            3140,
            true,
        )
    }

    fn two_hidden() -> MakeYours {
        let mut screen = webapp();
        screen.hidden = vec![
            hid("deleting-a-scan", "deleting a scan"),
            hid("sharing-a-scan", "sharing a scan"),
        ];
        screen.list_hidden();
        screen
    }

    fn with_typed() -> MakeYours {
        let mut screen = webapp();
        screen.at = screen.typed_stop();
        screen.typed = "draw it like a subway map".to_string();
        screen.estimate = Some(800);
        screen
    }

    fn no_tokens() -> MakeYours {
        MakeYours {
            used: 0,
            ..webapp()
        }
    }

    fn typescript() -> MakeYours {
        MakeYours {
            has_parts: false,
            ..webapp()
        }
    }

    fn after_words() -> MakeYours {
        let mut screen = webapp();
        screen.at = 1;
        key(&mut screen, Key::Space);
        screen.ask_again = Some(2400);
        screen
    }

    /// Every frame of the tests, by name, with its project.
    fn cases() -> Vec<(&'static str, MakeYours, Project)> {
        vec![
            ("default", webapp(), Project::Webapp),
            ("hidden", two_hidden(), Project::Webapp),
            ("typed", with_typed(), Project::Webapp),
            ("no-tokens", no_tokens(), Project::Webapp),
            ("typescript", typescript(), Project::Typescript),
            ("words-changed", after_words(), Project::Webapp),
        ]
    }

    fn frame_of(
        screen: &MakeYours,
        project: Project,
        size: (f32, f32),
        t: f32,
        reduce_motion: bool,
    ) -> MakeYoursFrame {
        build_make_yours(
            &MakeYoursInput {
                screen,
                scenes: scenes(project),
                colors: colors(),
                mode: ThemeMode::Dark,
                size,
                t,
                reduce_motion,
                was: None,
                press: None,
            },
            measure(),
        )
    }

    fn settled(screen: &MakeYours, project: Project) -> MakeYoursFrame {
        frame_of(screen, project, ROOM, 8.0, false)
    }

    /// The text runs of the parts `wanted` picks, in order.
    fn runs(
        frame: &MakeYoursFrame,
        wanted: impl Fn(Part) -> bool,
    ) -> Vec<(String, Pt, f32, Hsla, FontWeight)> {
        frame
            .ops
            .iter()
            .zip(&frame.parts)
            .filter(|(_, part)| wanted(**part))
            .filter_map(|(op, _)| match op {
                DrawOp::Text {
                    text,
                    at,
                    size,
                    color,
                    weight,
                    ..
                } => Some((text.clone(), *at, *size, *color, *weight)),
                _ => None,
            })
            .collect()
    }

    /// The words of the parts `wanted` picks, as one line per row.
    fn said(frame: &MakeYoursFrame, wanted: impl Fn(Part) -> bool) -> String {
        said_rows(frame, wanted).join(" ")
    }

    /// The words of the parts `wanted` picks, one string per row.
    fn said_rows(frame: &MakeYoursFrame, wanted: impl Fn(Part) -> bool) -> Vec<String> {
        let mut rows: Vec<(f32, String)> = Vec::new();
        for (text, at, ..) in runs(frame, wanted) {
            match rows.last_mut() {
                Some((y, row)) if (*y - at.y).abs() < 0.5 => {
                    if !text.starts_with([',', '.']) {
                        row.push(' ');
                    }
                    row.push_str(&text);
                }
                _ => rows.push((at.y, text)),
            }
        }
        rows.into_iter().map(|(_, row)| row).collect()
    }

    fn is_sentence(part: Part) -> bool {
        matches!(part, Part::Sentence | Part::Word(0..=3))
    }

    fn sentence(frame: &MakeYoursFrame) -> String {
        said(frame, is_sentence)
    }

    fn all_text(frame: &MakeYoursFrame) -> String {
        said(frame, |_| true)
    }

    /// The keys drawn, with label, origin and whether each is the main one.
    fn keys(frame: &MakeYoursFrame) -> Vec<(&'static str, Pt, bool, Part)> {
        frame
            .ops
            .iter()
            .zip(&frame.parts)
            .filter_map(|(op, part)| match (op, part) {
                (DrawOp::Button { drawing, .. }, Part::LookKey(column)) => Some((
                    ["1", "2", "3"][*column],
                    drawing.ring.bounds.origin,
                    drawing.main,
                    *part,
                )),
                (DrawOp::Button { drawing, .. }, Part::RowKey(label)) => {
                    Some((*label, drawing.ring.bounds.origin, drawing.main, *part))
                }
                _ => None,
            })
            .collect()
    }

    fn row(frame: &MakeYoursFrame) -> Vec<(&'static str, String)> {
        keys(frame)
            .into_iter()
            .filter_map(|(label, _, _, part)| match part {
                Part::RowKey(_) => {
                    let words = said(frame, |p| p == Part::RowWords(label));
                    let tail = said(frame, |p| p == Part::RowTail(label));
                    let words = if tail.is_empty() {
                        words
                    } else {
                        format!("{words}, {tail}")
                    };
                    Some((label, words))
                }
                _ => None,
            })
            .collect()
    }

    /// The colored words of the sentences, with whether each is underlined.
    fn accent_words(frame: &MakeYoursFrame) -> Vec<(usize, String, bool)> {
        let mut words: Vec<(usize, String, bool)> = Vec::new();
        for (op, part) in frame.ops.iter().zip(&frame.parts) {
            let Part::Word(n) = part else { continue };
            match op {
                DrawOp::Text { text, color, .. } => {
                    assert_eq!(color.h, colors().accent.h, "{text} is in the accent color");
                    match words.iter_mut().find(|(w, ..)| w == n) {
                        Some((_, all, _)) => {
                            all.push(' ');
                            all.push_str(text);
                        }
                        None => words.push((*n, text.clone(), false)),
                    }
                }
                DrawOp::Rect { bounds, .. } if bounds.size.height <= UNDERLINE => {
                    if let Some(word) = words.iter_mut().find(|(w, ..)| w == n) {
                        word.2 = true;
                    }
                }
                _ => {}
            }
        }
        words
    }

    /// The lit box behind a word: the rect of a word taller than a line.
    fn lit_word(frame: &MakeYoursFrame) -> Vec<usize> {
        frame
            .ops
            .iter()
            .zip(&frame.parts)
            .filter_map(|(op, part)| match (op, part) {
                (DrawOp::Rect { bounds, .. }, Part::Word(n)) if bounds.size.height > UNDERLINE => {
                    Some(*n)
                }
                _ => None,
            })
            .collect()
    }

    #[test]
    fn each_preview_shows_its_own_look_and_exactly_one_button_is_the_main_one() {
        for (name, screen, project) in cases() {
            let frame = settled(&screen, project);
            // The three pictures are three shapes of the same project: they
            // differ in their outline and in what they are made of.
            let shapes: Vec<(f32, usize)> = (0..3)
                .map(|column| {
                    let bounds = frame.pictures[column].expect("a preview");
                    let polygons = frame
                        .ops
                        .iter()
                        .zip(&frame.parts)
                        .filter(|(op, part)| {
                            **part == Part::Picture(column) && matches!(op, DrawOp::Polygon { .. })
                        })
                        .count();
                    (bounds.size.width / bounds.size.height, polygons)
                })
                .collect();
            for (a, b) in [(0, 1), (0, 2), (1, 2)] {
                let aspect = (shapes[a].0 - shapes[b].0).abs() / shapes[a].0.max(shapes[b].0);
                assert!(
                    aspect > 0.05 || shapes[a].1 != shapes[b].1,
                    "{name}: previews {a} and {b} are the same picture: {shapes:?}"
                );
            }
            // The words of the pictures' polygons (their points) differ too.
            let outline = |column: usize| -> Vec<(i32, i32)> {
                frame
                    .ops
                    .iter()
                    .zip(&frame.parts)
                    .filter(|(_, part)| **part == Part::Picture(column))
                    .filter_map(|(op, _)| match op {
                        DrawOp::Polygon { points, .. } => Some(points[0]),
                        _ => None,
                    })
                    .map(|p| (p.x.round() as i32, p.y.round() as i32))
                    .collect()
            };
            // (Each is drawn at its own place, so compare shapes by the
            // offsets of the polygons from the first.)
            let offsets = |column: usize| -> Vec<(i32, i32)> {
                let points = outline(column);
                let first = points[0];
                points
                    .iter()
                    .map(|p| (p.0 - first.0, p.1 - first.1))
                    .collect()
            };
            assert_ne!(offsets(0), offsets(1), "{name}: strips and islands differ");
            assert_ne!(
                offsets(1),
                offsets(2),
                "{name}: islands and building differ"
            );
            assert_ne!(offsets(0), offsets(2), "{name}: strips and building differ");
            // Exactly one look button is the light main one: the current.
            let mains: Vec<usize> = keys(&frame)
                .into_iter()
                .filter_map(|(_, _, main, part)| match part {
                    Part::LookKey(column) if main => Some(column),
                    _ => None,
                })
                .collect();
            let current = LOOKS.iter().position(|look| *look == screen.look).unwrap();
            assert_eq!(mains, [current], "{name}");
            // And it is clearly lighter than the other two.
            let tints: Vec<f32> = frame
                .ops
                .iter()
                .zip(&frame.parts)
                .filter_map(|(op, part)| match (op, part) {
                    (DrawOp::Button { drawing, .. }, Part::LookKey(_)) => Some(drawing.face.top.a),
                    _ => None,
                })
                .collect();
            for (column, tint) in tints.iter().enumerate() {
                if column != current {
                    assert!(tints[current] > tint * 2.5, "{name}: {tints:?}");
                }
            }
        }
    }

    #[test]
    fn the_buttons_are_visible_inside_the_window_overlap_nothing_and_start_with_a_capital() {
        let mut buttons = 0;
        let mut faults = Vec::new();
        for (name, screen, project) in cases() {
            for size in [(1280.0, 800.0), (1424.0, 838.0)] {
                let frame = frame_of(&screen, project, size, 8.0, true);
                let shown: Vec<(Part, Bounds<f32>, f32)> = frame
                    .ops
                    .iter()
                    .zip(&frame.parts)
                    .filter_map(|(op, part)| match op {
                        DrawOp::Button { drawing, .. } => Some((
                            *part,
                            drawing.ring.bounds,
                            crate::canvas::parts_buttons::stands_out(drawing, colors().canvas),
                        )),
                        _ => None,
                    })
                    .collect();
                buttons += shown.len();
                for (n, (part, a, seen)) in shown.iter().enumerate() {
                    let what = format!("{name} at {size:?}: {part:?}");
                    if *seen < 0.05 {
                        faults.push(format!("{what} cannot be told from the canvas"));
                    }
                    if a.origin.x < 0.0
                        || a.origin.y < 0.0
                        || a.origin.x + a.size.width > size.0
                        || a.origin.y + a.size.height > size.1
                    {
                        faults.push(format!("{what} is outside the window"));
                    }
                    for (other, b, _) in &shown[n + 1..] {
                        let apart = a.origin.x + a.size.width <= b.origin.x
                            || b.origin.x + b.size.width <= a.origin.x
                            || a.origin.y + a.size.height <= b.origin.y
                            || b.origin.y + b.size.height <= a.origin.y;
                        if !apart {
                            faults.push(format!("{what} overlaps {other:?}"));
                        }
                    }
                }
                for (words, _, _, _, _) in runs(&frame, |p| {
                    matches!(p, Part::LookWords(_) | Part::RowWords(_))
                }) {
                    if !words.chars().next().is_some_and(char::is_uppercase) {
                        faults.push(format!(
                            "{name}: the label {words:?} starts with a small letter"
                        ));
                    }
                }
            }
        }
        assert!(buttons >= 20, "{buttons} buttons were checked");
        assert!(faults.is_empty(), "{} faults: {faults:#?}", faults.len());
    }

    #[test]
    fn the_default_screen_shows_three_looks_the_sentence_the_tokens_and_the_keys() {
        let screen = webapp();
        let frame = settled(&screen, Project::Webapp);
        assert_eq!(said(&frame, |p| p == Part::Headline), HEADLINE);

        // Three pictures on one bottom line; the current one larger.
        let pictures: Vec<Bounds<f32>> = frame.pictures.iter().map(|p| p.unwrap()).collect();
        for picture in &pictures[1..] {
            let bottom = |b: &Bounds<f32>| b.origin.y + b.size.height;
            assert!((bottom(picture) - bottom(&pictures[0])).abs() < 0.5);
        }
        let area = |b: &Bounds<f32>| b.size.width * b.size.height;
        // The same project in another look is another shape, so compare
        // each look with itself, current and not.
        let mut islands = screen.clone();
        islands.look = Arrangement::Islands;
        let other = settled(&islands, Project::Webapp);
        assert!(area(&pictures[0]) > area(&other.pictures[0].unwrap()) * 1.1);
        assert!(area(&other.pictures[1].unwrap()) > area(&pictures[1]) * 1.1);

        // The look buttons (keys 1 2 3) on one baseline with equal gaps, their
        // words on one baseline, the current one the light (main) button.
        let look_keys: Vec<_> = keys(&frame)
            .into_iter()
            .filter(|k| matches!(k.3, Part::LookKey(_)))
            .collect();
        assert_eq!(
            look_keys.iter().map(|k| k.0).collect::<Vec<_>>(),
            ["1", "2", "3"]
        );
        assert_eq!(
            look_keys.iter().map(|k| k.2).collect::<Vec<_>>(),
            [true, false, false]
        );
        let gaps: Vec<f32> = look_keys.windows(2).map(|w| w[1].1.x - w[0].1.x).collect();
        assert!((gaps[0] - gaps[1]).abs() < 0.01, "{gaps:?}");
        let words: Vec<_> = (0..3)
            .map(|c| runs(&frame, |p| p == Part::LookWords(c))[0].clone())
            .collect();
        for c in 0..3 {
            assert_eq!(look_keys[c].1.y, look_keys[0].1.y);
            assert_eq!(words[c].0, LOOK_WORDS[c]);
            assert_eq!(words[c].1.y, words[0].1.y);
            // The words are on their button, in its middle.
            assert!(words[c].1.x > look_keys[c].1.x);
        }
        // Each key and its words sit under their own picture.
        let columns = Layout::of(ROOM, 0.0).columns;
        for (key, column) in look_keys.iter().zip(columns) {
            assert!(key.1.x >= column && key.1.x < column + 60.0);
        }

        assert_eq!(
            said_rows(&frame, is_sentence),
            [
                "grouped by what it does, explained in plain words by Claude Code",
                "und asks once per project before spending tokens"
            ]
        );
        let accents = accent_words(&frame);
        assert_eq!(
            accents
                .iter()
                .map(|(_, w, under)| (w.as_str(), *under))
                .collect::<Vec<_>>(),
            [
                ("what it does", true),
                ("plain words", true),
                ("Claude Code", true),
                ("once per project", true)
            ]
        );
        // `Tab` starts on the first word: it alone has the lit box.
        assert_eq!(lit_word(&frame), [0]);
        assert!(said(&frame, |p| p == Part::Hidden).is_empty());
        assert_eq!(said(&frame, |p| p == Part::Typed), TYPED_PROMPT);
        assert_eq!(
            said(&frame, |p| p == Part::Tokens),
            "3,140 tokens used on this project so far"
        );
        let tokens = runs(&frame, |p| p == Part::Tokens);
        assert_eq!(tokens[0].4, FontWeight::BOLD);
        assert_eq!(tokens[1].4, FontWeight::NORMAL);
        assert_eq!(
            row(&frame),
            [
                ("Tab", "Next choice".to_string()),
                ("Space", "Change it".to_string()),
                ("Esc", "Done".to_string())
            ]
        );
    }

    #[test]
    fn hidden_features_are_named_as_changeable_words() {
        let frame = settled(&two_hidden(), Project::Webapp);
        assert_eq!(
            said(&frame, |p| p == Part::Hidden
                || matches!(p, Part::Word(4..))),
            "you hid deleting a scan and sharing a scan"
        );
        let words: Vec<String> = accent_words(&frame).into_iter().map(|w| w.1).collect();
        assert_eq!(words.len(), 6);
        assert_eq!(words[4..], ["deleting a scan", "sharing a scan"]);

        let mut one = webapp();
        one.hidden = vec![hid("deleting-a-scan", "deleting a scan")];
        one.list_hidden();
        let frame = settled(&one, Project::Webapp);
        assert_eq!(
            said(&frame, |p| p == Part::Hidden
                || matches!(p, Part::Word(4..))),
            "you hid deleting a scan"
        );
    }

    #[test]
    fn typed_text_shows_with_its_cost_and_enter_replaces_space() {
        let screen = with_typed();
        let frame = frame_of(&screen, Project::Webapp, ROOM, 8.0, true);
        assert_eq!(
            said(&frame, |p| p == Part::Typed),
            "or say it in your own words draw it like a subway map"
        );
        let typed = runs(&frame, |p| p == Part::Typed);
        assert_eq!(typed[1].4, FontWeight::BOLD, "the person's words stand out");
        // Nothing after the typed words but the caret.
        let caret = frame
            .ops
            .iter()
            .zip(&frame.parts)
            .find_map(|(op, part)| match (op, part) {
                (DrawOp::Rect { bounds, .. }, Part::Caret) => Some(*bounds),
                _ => None,
            })
            .expect("the caret shows on the typed line");
        let last = typed.last().unwrap();
        let end = last.1.x + measure().width(&last.0, last.2, last.4, false);
        assert!(caret.origin.x >= end && caret.origin.x < end + 2.0 * CARET_GAP);
        let caret_row = |x: f32, y: f32| (y - typed[0].1.y).abs() < 0.5 && x > caret.origin.x;
        assert!(!frame.ops.iter().any(|op| match op {
            DrawOp::Text { at, .. } => caret_row(at.x, at.y),
            _ => false,
        }));
        // No lit word while the typed line is the stop.
        assert!(lit_word(&frame).is_empty());
        assert_eq!(
            row(&frame),
            [
                ("Tab", "Next choice".to_string()),
                ("Enter", "Ask Claude Code, about 800 tokens".to_string()),
                ("Esc", "Done".to_string())
            ]
        );
    }

    #[test]
    fn a_project_with_no_tokens_used_says_so() {
        let frame = settled(&no_tokens(), Project::Webapp);
        assert_eq!(
            said(&frame, |p| p == Part::Tokens),
            "no tokens used on this project yet"
        );
        let mut one = webapp();
        one.used = 1;
        let frame = settled(&one, Project::Webapp);
        assert_eq!(
            said(&frame, |p| p == Part::Tokens),
            "1 token used on this project so far"
        );
    }

    #[test]
    fn a_project_with_no_server_never_offers_where_it_runs() {
        let mut screen = typescript();
        let frame = settled(&screen, Project::Typescript);
        assert!(frame.pictures.iter().all(Option::is_some));
        assert!(!all_text(&frame).contains("where it runs"));
        let mut seen = Vec::new();
        for _ in 0..4 {
            seen.push(key(&mut screen, Key::Space));
            let frame = settled(&screen, Project::Typescript);
            assert!(!all_text(&frame).contains("where it runs"));
        }
        assert_eq!(
            seen,
            [
                Some(Change::ShownBy(ShownBy::Folder)),
                Some(Change::ShownBy(ShownBy::WhatItDoes)),
                Some(Change::ShownBy(ShownBy::Folder)),
                Some(Change::ShownBy(ShownBy::WhatItDoes)),
            ]
        );
    }

    #[test]
    fn after_a_words_change_the_sentence_and_the_row_offer_to_ask_now() {
        let frame = settled(&after_words(), Project::Webapp);
        assert_eq!(
            said_rows(&frame, is_sentence)[1..],
            [
                "und asks once per project before spending tokens",
                "the words change when Claude Code reads it again"
            ]
        );
        assert!(sentence(&frame).contains("explained in words for a programmer by"));
        assert_eq!(
            row(&frame),
            [
                ("Tab", "Next choice".to_string()),
                ("Space", "Change it".to_string()),
                (
                    "Enter",
                    "Ask Claude Code again, about 2,400 tokens".to_string()
                ),
                ("Esc", "Done".to_string())
            ]
        );
    }

    #[test]
    fn keys_1_2_3_choose_a_look() {
        let mut screen = webapp();
        for (ch, look) in ['1', '2', '3'].into_iter().zip(LOOKS) {
            assert_eq!(key(&mut screen, Key::Char(ch)), Some(Change::Look(look)));
            assert_eq!(screen.look, look);
        }
        assert_eq!(key(&mut screen, Key::Char('4')), None);
        assert_eq!(screen.look, Arrangement::Building);
    }

    #[test]
    fn tab_visits_each_word_then_the_typed_line_and_shift_tab_goes_back() {
        let mut screen = two_hidden();
        let mut visited = vec![screen.at];
        for _ in 0..7 {
            assert_eq!(key(&mut screen, Key::Tab), None);
            visited.push(screen.at);
        }
        // Four words, two hidden features, the typed line, then round.
        assert_eq!(visited, [0, 1, 2, 3, 4, 5, 6, 0]);
        assert!(!screen.typing());
        assert_eq!(key(&mut screen, Key::ShiftTab), None);
        assert!(screen.typing());
        key(&mut screen, Key::ShiftTab);
        assert_eq!(screen.at, 5);
        // The lit box follows `Tab`.
        let frame = settled(&screen, Project::Webapp);
        assert_eq!(lit_word(&frame), [5]);
    }

    #[test]
    fn space_steps_the_value_of_each_word() {
        let mut screen = two_hidden();
        let space = |screen: &mut MakeYours, at: usize| {
            screen.at = at;
            key(screen, Key::Space)
        };
        assert_eq!(
            space(&mut screen, 0),
            Some(Change::ShownBy(ShownBy::WhereItRuns))
        );
        assert_eq!(
            space(&mut screen, 0),
            Some(Change::ShownBy(ShownBy::Folder))
        );
        assert_eq!(
            space(&mut screen, 0),
            Some(Change::ShownBy(ShownBy::WhatItDoes))
        );
        assert_eq!(
            space(&mut screen, 1),
            Some(Change::Words(Words::Programmer))
        );
        assert_eq!(space(&mut screen, 1), Some(Change::Words(Words::Plain)));
        assert_eq!(space(&mut screen, 2), Some(Change::OpenAgentScreen));
        assert_eq!(
            space(&mut screen, 3),
            Some(Change::Spend(SpendRule::AskEveryTime))
        );
        assert_eq!(
            space(&mut screen, 3),
            Some(Change::Spend(SpendRule::GoAhead))
        );
        let frame = settled(&screen, Project::Webapp);
        assert!(
            sentence(&frame).ends_with("und spends tokens without asking"),
            "{}",
            sentence(&frame)
        );
        assert_eq!(
            space(&mut screen, 3),
            Some(Change::Spend(SpendRule::AskOncePerProject))
        );
        // A hidden feature shows again and leaves the list; `Tab` stays
        // in place, on the next hidden feature.
        assert_eq!(
            space(&mut screen, 4),
            Some(Change::Show("deleting-a-scan".to_string()))
        );
        assert_eq!(screen.hidden, [hid("sharing-a-scan", "sharing a scan")]);
        assert_eq!(screen.words.len(), 5);
        assert_eq!(screen.at, 4);
        assert_eq!(
            space(&mut screen, 4),
            Some(Change::Show("sharing-a-scan".to_string()))
        );
        // The last one gone: `Tab` is on the typed line.
        assert!(screen.typing());
    }

    #[test]
    fn typing_goes_to_the_typed_line_only_when_it_is_the_stop() {
        let mut screen = webapp();
        // On a word, letters do nothing and digits choose a look.
        assert_eq!(key(&mut screen, Key::Char('x')), None);
        assert!(screen.typed.is_empty());
        screen.at = screen.typed_stop();
        for ch in "a 2d map".chars() {
            let k = if ch == ' ' { Key::Space } else { Key::Char(ch) };
            assert_eq!(key(&mut screen, k), None);
        }
        assert_eq!(screen.typed, "a 2d map");
        assert_eq!(screen.look, Arrangement::Strips, "2 was typed, not chosen");
        key(&mut screen, Key::Backspace);
        assert_eq!(screen.typed, "a 2d ma");
        key(&mut screen, Key::Char('\u{7}'));
        assert_eq!(screen.typed, "a 2d ma");
    }

    #[test]
    fn enter_asks_with_the_typed_words_or_asks_again_or_does_nothing() {
        let mut screen = webapp();
        assert_eq!(key(&mut screen, Key::Enter), None);
        screen.typed = "   ".to_string();
        assert_eq!(key(&mut screen, Key::Enter), None);
        screen.typed = " like a subway map ".to_string();
        assert_eq!(
            key(&mut screen, Key::Enter),
            Some(Change::Ask("like a subway map".to_string()))
        );
        let mut changed = after_words();
        assert_eq!(key(&mut changed, Key::Enter), Some(Change::AskAgain));
    }

    #[test]
    fn esc_is_done_from_every_stop() {
        let mut screen = with_typed();
        for at in 0..=screen.typed_stop() {
            screen.at = at;
            assert_eq!(key(&mut screen, Key::Esc), Some(Change::Done));
        }
    }

    /// The box of a text run, measured with the app's fonts.
    fn text_box(op: &DrawOp) -> Option<Bounds<f32>> {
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
                size: size(measure().width(text, *font, *weight, *mono), *line_height),
            }),
            _ => None,
        }
    }

    fn overlap(a: &Bounds<f32>, b: &Bounds<f32>) -> bool {
        a.origin.x < b.origin.x + b.size.width
            && b.origin.x < a.origin.x + a.size.width
            && a.origin.y < b.origin.y + b.size.height
            && b.origin.y < a.origin.y + a.size.height
    }

    #[test]
    fn nothing_overlaps_and_every_word_is_inside_the_window() {
        for size in SIZES {
            for (name, screen, project) in cases() {
                let frame = frame_of(&screen, project, size, 8.0, true);
                let pictures: Vec<Bounds<f32>> = frame.pictures.iter().flatten().copied().collect();
                assert_eq!(pictures.len(), 3, "{name} at {size:?}");
                for (k, a) in pictures.iter().enumerate() {
                    for b in &pictures[k + 1..] {
                        assert!(!overlap(a, b), "{name} at {size:?}: pictures overlap");
                    }
                    assert!(a.origin.x >= 0.0 && a.origin.x + a.size.width <= size.0);
                }
                let texts: Vec<Bounds<f32>> = frame.ops.iter().filter_map(text_box).collect();
                for text in &texts {
                    assert!(
                        text.origin.x >= 0.0
                            && text.origin.y >= 0.0
                            && text.origin.x + text.size.width <= size.0
                            && text.origin.y + text.size.height <= size.1,
                        "{name} at {size:?}: {text:?} leaves the window"
                    );
                    for picture in &pictures {
                        assert!(
                            !overlap(text, picture),
                            "{name} at {size:?}: text {text:?} on a picture {picture:?}"
                        );
                    }
                }
                // Keys stay inside too, under the pictures.
                for (label, origin, ..) in keys(&frame) {
                    assert!(
                        origin.x > 0.0 && origin.x < size.0 && origin.y < size.1,
                        "{label}"
                    );
                    for picture in &pictures {
                        assert!(origin.y > picture.origin.y + picture.size.height, "{label}");
                    }
                }
            }
        }
    }

    #[test]
    fn no_sentence_leaves_one_word_alone_on_a_row() {
        let lines = |part: Part| {
            matches!(
                part,
                Part::Sentence | Part::Word(_) | Part::Hidden | Part::Typed | Part::Tokens
            )
        };
        for size in SIZES {
            for (name, screen, project) in cases() {
                let frame = frame_of(&screen, project, size, 8.0, true);
                for row in said_rows(&frame, lines) {
                    assert!(
                        row.split_whitespace().count() > 1,
                        "{name} at {size:?}: {row:?} stands alone"
                    );
                }
            }
        }
    }

    #[test]
    fn the_three_pictures_are_fitted_by_one_rule() {
        // Each picture fills its box in width or in height; only the
        // chosen one's box is larger.
        let frame = settled(&webapp(), Project::Webapp);
        let layout_box = |frame: &MakeYoursFrame, c: usize| {
            let b = frame.pictures[c].unwrap();
            (b.size.width, b.size.height)
        };
        let full = layout_box(&frame, 0);
        let others: Vec<(f32, f32)> = (1..3).map(|c| layout_box(&frame, c)).collect();
        let tallest = others.iter().map(|b| b.1).fold(0.0, f32::max);
        let widest = others.iter().map(|b| b.0).fold(0.0, f32::max);
        for (w, h) in others {
            assert!(
                (h - tallest).abs() < 0.5 || (w - widest).abs() < 0.5,
                "{w} x {h} fills neither"
            );
        }
        assert!(full.0 > 0.0 && full.1 > 0.0);
    }

    #[test]
    fn less_motion_shows_everything_at_once_and_holds_still() {
        let screen = webapp();
        let first = frame_of(&screen, Project::Webapp, ROOM, 0.0, true);
        let later = frame_of(&screen, Project::Webapp, ROOM, 3.3, true);
        let shapes = |frame: &MakeYoursFrame| -> Vec<String> {
            frame
                .ops
                .iter()
                .filter(|op| !matches!(op, DrawOp::Rect { bounds, .. } if bounds.size.width == 2.0))
                .map(|op| format!("{op:?}"))
                .collect()
        };
        assert_eq!(shapes(&first), shapes(&later));
        // With motion, nothing of the lines shows at the first moment.
        let moving = frame_of(&screen, Project::Webapp, ROOM, 0.0, false);
        assert!(runs(&moving, |p| p == Part::Tokens).is_empty());
        assert!(!runs(&first, |p| p == Part::Tokens).is_empty());
    }

    #[test]
    fn a_chosen_look_lights_its_picture_over_a_moment() {
        let mut screen = webapp();
        key(&mut screen, Key::Char('2'));
        let at = |since: f32| {
            build_make_yours(
                &MakeYoursInput {
                    screen: &screen,
                    scenes: scenes(Project::Webapp),
                    colors: colors(),
                    mode: ThemeMode::Dark,
                    size: ROOM,
                    t: 8.0,
                    reduce_motion: false,
                    was: Some((Arrangement::Strips, since)),
                    press: None,
                },
                measure(),
            )
        };
        let area = |frame: &MakeYoursFrame, c: usize| {
            let b = frame.pictures[c].unwrap();
            b.size.width * b.size.height
        };
        let (start, middle, end) = (at(0.0), at(CHOOSE_LEN / 2.0), at(1.0));
        assert!(area(&start, 1) < area(&middle, 1) && area(&middle, 1) < area(&end, 1));
        assert!(area(&start, 0) > area(&middle, 0) && area(&middle, 0) > area(&end, 0));
    }

    /// `UND_PARTS_OUT=<folder> cargo test -p und-app-gpui
    /// make_yours_writes_the_stills -- --ignored` writes one SVG for each
    /// frame of the tests, at each window size, into
    /// `UND_PARTS_OUT/make-yours`.
    #[test]
    #[ignore]
    fn make_yours_writes_the_stills() {
        let Ok(out) = std::env::var("UND_PARTS_OUT") else {
            eprintln!("UND_PARTS_OUT is not set: nothing to write");
            return;
        };
        let folder = std::path::PathBuf::from(out).join("make-yours");
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        for size in SIZES {
            for (name, screen, project) in cases() {
                if size != ROOM && name != "default" && name != "hidden" {
                    continue;
                }
                let frame = frame_of(&screen, project, size, 8.0, true);
                let svg = to_svg(&frame.ops, size.0, size.1, colors().canvas, &fonts_folder());
                std::fs::write(folder.join(format!("{name}-{}.svg", size.0)), svg).unwrap();
            }
        }
    }

    /// `UND_PARTS_OUT=<folder> cargo test -p und-app-gpui
    /// make_yours_writes_the_clip -- --ignored` writes one SVG a frame, at
    /// 30 frames a second, into `UND_PARTS_OUT/make-yours-frames`: the
    /// screen arriving, `Tab` through the words to the typed line and
    /// round to the first word, then `2` choosing islands.
    #[test]
    #[ignore]
    fn make_yours_writes_the_clip() {
        let Ok(out) = std::env::var("UND_PARTS_OUT") else {
            eprintln!("UND_PARTS_OUT is not set: nothing to write");
            return;
        };
        let folder = std::path::PathBuf::from(out).join("make-yours-frames");
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        const FPS: f32 = 30.0;
        // The keys pressed, at these seconds.
        let presses: Vec<(f32, Key, &'static str)> = vec![
            (3.4, Key::Tab, "Tab"),
            (4.2, Key::Tab, "Tab"),
            (5.0, Key::Tab, "Tab"),
            (5.8, Key::Tab, "Tab"),
            (6.8, Key::Tab, "Tab"),
            (7.8, Key::Char('2'), "2"),
        ];
        let total = 10.5;
        let mut screen = webapp();
        let mut done = 0;
        let mut was: Option<(Arrangement, f32)> = None;
        let mut press: Option<(&'static str, f32)> = None;
        for i in 0..(total * FPS) as usize {
            let t = i as f32 / FPS;
            while done < presses.len() && presses[done].0 <= t {
                let (at, k, label) = presses[done];
                let before = screen.look;
                if let Some(Change::Look(_)) = key(&mut screen, k) {
                    was = Some((before, at));
                }
                press = Some((label, at));
                done += 1;
            }
            let frame = build_make_yours(
                &MakeYoursInput {
                    screen: &screen,
                    scenes: scenes(Project::Webapp),
                    colors: colors(),
                    mode: ThemeMode::Dark,
                    size: ROOM,
                    t,
                    reduce_motion: false,
                    was: was.map(|(look, at)| (look, t - at)),
                    press: press.map(|(label, at)| (label, t - at)),
                },
                measure(),
            );
            let svg = to_svg(&frame.ops, ROOM.0, ROOM.1, colors().canvas, &fonts_folder());
            std::fs::write(folder.join(format!("f{i:04}.svg")), svg).unwrap();
        }
    }
}
