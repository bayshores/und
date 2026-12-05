//! The new picture of a project with a web app and a server, worked out
//! as a list of drawing commands with no window.
//!
//! `build_frame` takes the scene, the camera, the colors, the size of the
//! picture, the time since the picture appeared and where the pointer is,
//! and gives back every shape, line and word to paint, in painting order,
//! each tagged with what it stands for, and the places the pointer can
//! point at. The painter (`parts_paint.rs`) only hands the commands to
//! GPUI, and a test writes the same commands into an SVG file, so the
//! picture can be checked without a window.
//!
//! The numbers (sizes, places, colors, timings) are those of board A1 and
//! of its clip, `docs/und-guide-motion/b1.html`.

use gpui::{point, size, Bounds, FontWeight, Hsla, Rgba};
use und_core::layout_parts::{
    BlockRef, Box3, GroundSide, MarkKind, PartsItem, PartsScene, SlabRef,
};
use und_core::layout_stack::StackProjection;
use und_core::parts::PartKind;
use und_core::view::GraphIndex;

use crate::anim::button::{cannot_dip, cannot_shake_dx, ButtonBeat, ItemBeat};
use crate::anim::motion::{
    accent_sweep, block_rise, block_rise_start, bridge_grow, bridge_light, ground_settle, key_drop,
    note_arrival, span, word_arrival, GROUND_SETTLE_PX, TOP_LINE_WORDS,
};
use crate::canvas::draw::button::{
    ButtonColors, ButtonDrawing, EDGE as BUTTON_EDGE, HEIGHT as BUTTON_HEIGHT,
};
use crate::canvas::draw::note::{note_backing_bounds, DOT_RADIUS, NOTE_BACKING_RADIUS, TEXT_GAP};
use crate::canvas::draw::shape::{ring_contains, Pt};
use crate::canvas::draw::text::{wrap_words, Word};
use crate::canvas::draw::Faces;
use crate::canvas::lights;
use crate::canvas::parts_buttons::{
    blob_ops, button_ops, ButtonPlan, ButtonsNow, Glass, GAP as BUTTON_GAP, ROW_ABOVE, ROW_BELOW,
};
use crate::canvas::parts_commands::CommandWords;
use crate::canvas::parts_features::{self as features, ExplainedMode, Progress};
use crate::canvas::parts_follow::{
    faces_for, flag_ops, name_color, walk_explain_box_bounds, walk_explain_height,
    walk_explain_ops, Following, Look, StopOn, WalkExplainView, Way, WALK_EXPLAIN_GAP,
};
use crate::canvas::parts_found::FoundState;
use crate::canvas::parts_looks as looks;
use crate::canvas::parts_tray;
use crate::canvas::stack::StackCamera;
use crate::theme::{ThemeMode, ThemeTokens};

/// The camera of board A1: the two ground axes at 30 degrees to the
/// horizontal, one unit up as long as one unit along them.
pub const FIRST_CAMERA: StackCamera = StackCamera {
    turn: 45.0,
    tilt: 35.264,
    zoom: 1.0,
    pan_x: 0.0,
    pan_y: 0.0,
};

/// Where the top line and the key row start from the left edge.
const LEFT: f32 = 36.0;
/// The top of the top line.
const LINE_TOP: f32 = 32.0;
const LINE_SIZE: f32 = 26.0;
const LINE_HEIGHT: f32 = 32.5;
/// Smaller headline size used for long sentences (such as file lesson parts
/// over 240 characters) so they fit cleanly without crowding the picture.
const LONG_LINE_CHARS: usize = 240;
const LONG_LINE_SIZE: f32 = 19.0;
const LONG_LINE_HEIGHT: f32 = 25.0;
const LONG_LINE_WIDTH: f32 = 960.0;
pub(crate) const MARK_HEIGHT: f32 = 22.0;
const LINE_WIDTH: f32 = 700.0;
/// The middle of the key row, up from the bottom edge.
const ROW_FROM_BOTTOM: f32 = 48.0;
const KEY_WORDS_SIZE: f32 = 18.0;
const KEY_WORDS_HEIGHT: f32 = 26.0;
/// Room kept free for the top line, the key row and the sides when the
/// picture is fitted.
const PICTURE_TOP: f32 = 120.0;
pub(crate) const PICTURE_BOTTOM: f32 = 95.0;
const PICTURE_SIDE: f32 = 48.0;
/// The side margin the picture by feature may shrink to, so that the
/// blocks' names fit on a narrow window; a feature's name keeps this
/// far from the window's edges.
const NAME_ROOM_SIDE: f32 = 24.0;
/// The room left at each end of a block's name on its top face.
const NAME_END_ROOM: f32 = 6.0;
/// A note keeps this far from the edges and from other text.
const EDGE: f32 = 16.0;
const NOTE_PAD: f32 = 8.0;
/// The least room between a note and a part's name, in every direction.
pub(crate) const PART_NAME_CLEAR: f32 = 48.0;
const NOTE_SIZE: f32 = 16.0;
const NOTE_HEIGHT: f32 = 23.2;
/// The code place under a note's sentence.
const PLACE_SIZE: f32 = 15.0;
const NOTE_WIDTH: f32 = 380.0;
const WARNING_WIDTH: f32 = 300.0;
/// Names on blocks, beside slabs and on bridges, in the code font.
pub(crate) const BLOCK_NAME_SIZE: f32 = 11.0;
/// How much smaller a block's name may get to fit on its roof.
const MIN_NAME_SHRINK: f32 = 8.0 / BLOCK_NAME_SIZE;
const FILE_NAME_SIZE: f32 = 11.0;
const TAG_SIZE: f32 = 11.5;
const TAG_HEIGHT: f32 = 19.0;
/// How much room two bridge tags keep between them, in pixels.
const TAG_GAP: f32 = 6.0;
/// How far a bridge tag keeps from any block, file, ground or feature name.
const TAG_NAME_GAP: f32 = 4.0;
/// How far a bridge tag keeps from any block's outline.
const TAG_BLOCK_CLEAR: f32 = 2.0;
/// How far above its bridge's middle a tag's middle stands.
const TAG_RISE: f32 = 26.0;
const GROUND_NAME_SIZE: f32 = 18.0;
/// How strong the signs of the commands not followed are drawn.
const SIGN_DIM: f32 = 0.3;
/// The height of a ground's name.
const GROUND_NAME_HEIGHT: f32 = 26.0;
/// The least room between a ground's name and an edge of the window or
/// the panel.
pub(crate) const NAME_EDGE: f32 = 24.0;
/// How far a lit bridge lifts, in pixels.
const BRIDGE_LIFT_PX: f32 = 4.0;
/// How far a pressed bridge sinks, in pixels.
const BRIDGE_PRESS_SINK_PX: f32 = 2.5;
/// How far a hovered block lifts subtly, and how far a pressed block sinks.
const BLOCK_HOVER_LIFT_PX: f32 = 2.5;
const BLOCK_PRESS_SINK_PX: f32 = 3.5;
/// How far a hovered feature name lifts subtly, and how far a pressed one sinks.
const FEATURE_NAME_HOVER_LIFT_PX: f32 = 1.5;
const FEATURE_NAME_PRESS_SINK_PX: f32 = 2.0;
/// How much a lit block or bridge mixes toward white.
const LIT_BRIGHTEN: f32 = 0.22;
/// A block or slab takes this long to rise (as `motion::block_rise`).
const RISE_LEN: f32 = 0.32;
/// The first key drops at this time, each next one this much later, and
/// its words arrive a little after it (as `motion::key_drop`).
const KEY_FIRST_START: f32 = 4.1;
const KEY_STEP: f32 = 0.12;
/// Each note arrives this much after the one before.
const NOTE_STAGGER: f32 = 0.12;
/// A ground's name arrives from this time, each next one 80 ms later.
const GROUND_NAME_START: f32 = 0.25;
/// Tags on the bridges arrive after the bridges.
const TAG_START: f32 = 1.12;
const TAG_STEP: f32 = 0.05;
const TAG_LEN: f32 = 0.3;

/// What a drawing command stands for. Tests find commands by it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Thing {
    Ground(usize),
    Slab(SlabRef),
    Block(BlockRef),
    Bridge(usize),
    /// The lit edge of a ground while its name is pointed at.
    Rim(usize),
    /// The light that travels along a bridge while idle.
    Light(usize),
    BlockName(BlockRef),
    FileName(SlabRef),
    GroundName(usize),
    Tag(usize),
    Note(NoteKind),
    /// Translucent rounded backing behind a warning note.
    NoteBacking(NoteKind),
    TopLine,
    /// Soft theme-bg scrim behind the headline when zoomed/orbited geometry
    /// projects into the top-left headline rect.
    HeadlineScrim,
    /// A button of the action row (`canvas::parts_buttons`).
    Key(ActionKey),
    /// The short words on a button that has no mark.
    KeyWords(ActionKey),
    /// The key shown above a button while it is pointed at.
    KeyHint(ActionKey),
    /// What the glass of a button shows of the picture under it.
    KeyLens(ActionKey),
    /// What a click on the thing under the pointer does, by the pointer.
    PointerHint,
    /// The quiet words after a key's own: the agent and the tokens.
    KeyTail(ActionKey),
    /// The numbered flag on stop number `n` of a followed request.
    Flag(usize),
    /// The code tray of a followed way: the file's place, the code and
    /// the bar behind the lit line.
    PanelPlace,
    TrayOpenFile,
    PanelCode,
    PanelBand,
    /// The glass tray of a walked step's code (`parts_tray`).
    Tray,
    /// The line from a block to the tray that shows its code.
    TrayLeader,
    /// A feature's name lying on its strip, by ground.
    FeatureName(usize),
    /// The stub of the agent's warning number `n`.
    Stub(usize),
    /// The line under the headline: the features whose code is gone, or
    /// what a command-line picture left out.
    Mark,
    /// "3 requests are not shown here", under the mark (`parts_looks`).
    LeftOut,
    /// The check flag on a feature the agent is done with, by ground.
    Check(usize),
    /// While a feature is walked, the call that leads to its stop number
    /// `n`, as a line on the ground.
    Call(usize),
    /// The way of feature `n` drawn as a line, with the rings on its stops
    /// (`ways_lines`).
    WayLine(usize),
    /// The gold edge of a feature that uses a changed file, by ground.
    Edge(usize),
    /// Under the headline of board B6: the features whose code is gone.
    Gone,
    /// The cursor of a typed feature name.
    Caret,
    /// The sentence of a refused feature name or walk explanation.
    Refused,
    /// The inline typed line at the last stop of a feature's walk.
    WalkExplain,
    /// Compact clickable warning/note pill for a walk stop.
    WalkWarningPill,
    /// The paragraph the person can say out loud (board C2).
    Said,
    /// The gold edge of a block whose function went dim (board C2).
    Dimmed(BlockRef),
    /// The shadow a selected or lifted block casts on its ground.
    Shadow,
    /// The white sign of a command-line tool's command, by slab of the
    /// tool's ground.
    Sign(usize),
    /// A screenshot standing on its post in the picture (board B7), by
    /// `und_core::screens::Screen::id`.
    Screen(i64),
    /// "screenshots stay on your computer", at the bottom right (board B7).
    ScreensLocal,
    /// Point-at-code highlight ring and callout while adding a screenshot (#285).
    PendingScreen,
    /// One project image offered in the "found in your project" picker (#286).
    ScreenCandidate(usize),
    /// Warning sentence next to the action row when a screenshot is refused (#285).
    ScreenWarning,
    /// Clickable A/B/C/D choice badge on the Quiz / Catch-Up 3D picture.
    QuizBadge(usize),
    /// Crisp accent outline ring for Story, Quiz, Changes, or Catch-Up focus.
    FocusRing,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum NoteKind {
    /// "it starts here", on the block where the web app starts.
    Start,
    /// What a bridge is, on one bridge.
    Bridge,
    /// A request no route answers, on the block that sends it.
    Warning,
    /// Why one of the best three places matches the typed words.
    Match(u8),
    /// A warning the agent wrote, number `n` of the picture.
    Said(u8),
    /// "reading this now", on the feature the agent reads.
    Reading,
    /// "uploading a video, done. click it to look".
    Finished,
    /// "`src/api.ts` changed, so this may be out of date", on the
    /// changed feature number `n` of board B6.
    Changed(u8),
    /// "these didn't change", with a line to each feature that did not.
    Unchanged,
    /// "changed since you understood it", on the dim function number `n`
    /// of board C2.
    Dimmed(u8),
    /// On a command-line tool's picture: "13 of the commands call
    /// `Store.open`", on that function's file.
    Shared,
    /// On a command-line tool's picture: "`und diff` is the odd one, its
    /// code is in `impact.rs`", on that file.
    Odd,
}

impl NoteKind {
    pub const ALL: [NoteKind; 3] = [NoteKind::Start, NoteKind::Bridge, NoteKind::Warning];

    pub fn index(self) -> usize {
        match self {
            NoteKind::Start => 0,
            NoteKind::Bridge => 1,
            NoteKind::Warning => 2,
            NoteKind::Match(n) => usize::from(n).min(2),
            NoteKind::Reading => 0,
            NoteKind::Finished => 1,
            NoteKind::Said(_) => 2,
            NoteKind::Unchanged => 0,
            NoteKind::Shared => 0,
            NoteKind::Odd => 1,
            NoteKind::Changed(n) | NoteKind::Dimmed(n) => 1 + usize::from(n) % 2,
        }
    }
}

/// The keys of the action row.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ActionKey {
    /// Enter: follows the first request.
    Main,
    /// Enter on a selected block: opens its code.
    Open,
    /// Enter on a selected bridge: follows its request.
    FollowThis,
    /// Q: goes to the quiz.
    Quiz,
    /// B: legacy building action (retired from workspace tabs).
    #[allow(dead_code)]
    Building,
    /// While following, the right arrow (or Enter): the next stop.
    Next,
    /// While following, the left arrow: the stop before.
    Back,
    /// On the last stop, Enter: stops following.
    Done,
    /// On a found place, Enter: opens its code.
    OpenFound,
    /// On a found place, P: pins its file for the agent, or unpins it.
    Pin,
    Unpin,
    /// On board B6, Enter: the features that changed are explained again.
    Update,
    /// On board B6, Esc: the picture by feature as it is.
    Later,
    /// On the picture by feature, Enter: walks the lead feature.
    Walk,
    /// On the picture by feature, E: the exact picture instead.
    Exact,
    /// On the picture by feature, M: opens "make it yours" (board B5).
    MakeYours,
    /// On the exact picture shown from the picture by feature, E: back.
    ByFeature,
    /// While a feature is walked, G: back to the picture by feature.
    GotIt,
    /// On the picture by feature after a stopped run, C: finishes only the
    /// remaining missing ways (`Job::continue_ways`, issue #427).
    Continue,
    /// On the offer, Enter: the agent explains the project.
    Explain,
    /// On the offer, Esc: the exact picture with its usual keys.
    NotNow,
    /// On the offer, A: the screen to choose the agent.
    OtherAgent,
    /// While the agent works, Esc: stops it.
    Stop,
    /// After a failed run, Enter: runs the agent again.
    TryAgain,
    /// After a failed run, Esc: "Not now", the exact picture as it shows.
    ShowExact,
    /// Next to a selected feature's name, Enter: walks that feature.
    WalkThis,
    /// Next to a selected feature's name, R: its name becomes a typed line.
    Rename,
    /// Next to a selected feature's name, H: hides the feature.
    Hide,
    /// On the picture by feature right after a feature was hidden, U:
    /// shows it again.
    ShowAgain,
    /// Next to a typed name, Enter: keeps it.
    KeepName,
    /// With the lights on, Enter: walks the next feature to light.
    LightUp,
    /// With the lights on, C: copies the paragraph to say out loud.
    CopySaid,
    /// On the picture by feature, L: shows "lights on" (board C2).
    Lights,
    /// With the lights on, L: goes back to the picture by feature.
    HideLights,
    /// At the last stop of a feature's walk, Enter: keeps what the person
    /// typed and lights up the feature.
    KeepSaid,
    /// Next to a selected block, Space: lifts it to carry it.
    Move,
    /// Next to a carried block, Enter: puts it on the feature it hovers
    /// over.
    PutHere,
    /// Next to a carried block, Esc: puts it back where it stood.
    PutBack,
    /// On a command-line tool's picture, Enter: follows one command.
    FollowCommand,
    /// On a command-line tool's picture with more commands than fit, the
    /// right arrow: the next page of commands.
    OtherCommands,
    /// On the picture of a map someone else made, F: asks first, with
    /// `SureFresh` and `KeepMap` in its place.
    StartFresh,
    /// After "Start fresh", F: moves the map aside and scans the project
    /// into a new one of the person's own.
    SureFresh,
    /// After "Start fresh", Esc: keeps the map as it is.
    KeepMap,
    /// In a file's code tray when a stored lesson exists, W: walks the file
    /// through its lesson.
    WalkFile,
    /// In a file's code tray when no stored lesson exists and an agent is
    /// set up, W: offers to explain the file with the agent.
    ExplainFile,
    /// On the picture, S: choose a screenshot to attach to its code (board B7).
    AddScreen,
    /// In the "found in your project" picker, Enter: use the selected image (#286).
    PickScreenCandidate,
    /// In the "found in your project" picker, F: open the file chooser instead (#286).
    ChooseScreenFile,
    /// While pointing at a screenshot's code, Enter: keeps and stores it.
    KeepScreen,
    /// While pointing at a screenshot's code or picking a candidate, Esc: cancels.
    CancelScreen,
    /// With a screenshot selected, Delete: removes it.
    RemoveScreen,
}

/// How many slabs and blocks rise when the picture builds itself, one
/// after another in the order of `scene.items()` (`block_rise_start`).
pub fn rising_count(scene: &PartsScene) -> usize {
    scene
        .items()
        .into_iter()
        .filter(|item| matches!(item, PartsItem::Slab(_) | PartsItem::Block(_)))
        .count()
}

impl ActionKey {
    /// Every action, in the order they are declared.
    #[cfg(test)]
    pub const ALL: [ActionKey; 51] = [
        ActionKey::Main,
        ActionKey::Open,
        ActionKey::FollowThis,
        ActionKey::Quiz,
        ActionKey::Building,
        ActionKey::Next,
        ActionKey::Back,
        ActionKey::Done,
        ActionKey::OpenFound,
        ActionKey::Pin,
        ActionKey::Unpin,
        ActionKey::Update,
        ActionKey::Later,
        ActionKey::Walk,
        ActionKey::Exact,
        ActionKey::MakeYours,
        ActionKey::ByFeature,
        ActionKey::GotIt,
        ActionKey::Continue,
        ActionKey::Explain,
        ActionKey::NotNow,
        ActionKey::OtherAgent,
        ActionKey::Stop,
        ActionKey::TryAgain,
        ActionKey::ShowExact,
        ActionKey::WalkThis,
        ActionKey::Rename,
        ActionKey::Hide,
        ActionKey::ShowAgain,
        ActionKey::KeepName,
        ActionKey::LightUp,
        ActionKey::CopySaid,
        ActionKey::Lights,
        ActionKey::HideLights,
        ActionKey::KeepSaid,
        ActionKey::Move,
        ActionKey::PutHere,
        ActionKey::PutBack,
        ActionKey::FollowCommand,
        ActionKey::OtherCommands,
        ActionKey::StartFresh,
        ActionKey::SureFresh,
        ActionKey::KeepMap,
        ActionKey::WalkFile,
        ActionKey::ExplainFile,
        ActionKey::AddScreen,
        ActionKey::PickScreenCandidate,
        ActionKey::ChooseScreenFile,
        ActionKey::KeepScreen,
        ActionKey::CancelScreen,
        ActionKey::RemoveScreen,
    ];

    /// Its sound, played as its button goes down: what the action is
    /// about to do.
    pub fn sound(self) -> crate::sound::Moment {
        use crate::sound::Moment;
        match self {
            ActionKey::Main
            | ActionKey::FollowCommand
            | ActionKey::FollowThis
            | ActionKey::Walk
            | ActionKey::WalkThis
            | ActionKey::WalkFile
            | ActionKey::ExplainFile
            | ActionKey::Exact
            | ActionKey::MakeYours
            | ActionKey::ByFeature
            | ActionKey::GotIt
            | ActionKey::LightUp
            | ActionKey::Lights
            | ActionKey::HideLights
            | ActionKey::Building
            | ActionKey::Quiz
            | ActionKey::OtherCommands
            | ActionKey::CancelScreen => Moment::View,
            ActionKey::Next | ActionKey::Back => Moment::WalkStep,
            ActionKey::Done => Moment::WalkDone,
            ActionKey::Explain | ActionKey::TryAgain | ActionKey::Continue => Moment::AgentStart,
            ActionKey::NotNow | ActionKey::ShowExact => Moment::View,
            ActionKey::Move => Moment::Lift,
            ActionKey::PutHere | ActionKey::PutBack | ActionKey::KeepScreen => Moment::Land,
            _ => Moment::Press,
        }
    }
}

impl ActionKey {
    pub fn label(self) -> &'static str {
        match self {
            ActionKey::Main
            | ActionKey::Open
            | ActionKey::FollowThis
            | ActionKey::Done
            | ActionKey::OpenFound
            | ActionKey::Walk
            | ActionKey::Explain
            | ActionKey::TryAgain
            | ActionKey::PickScreenCandidate
            | ActionKey::KeepScreen => "Enter",
            ActionKey::NotNow
            | ActionKey::Stop
            | ActionKey::ShowExact
            | ActionKey::CancelScreen => "Esc",
            ActionKey::OtherAgent => "A",
            ActionKey::WalkThis
            | ActionKey::KeepName
            | ActionKey::LightUp
            | ActionKey::KeepSaid
            | ActionKey::PutHere
            | ActionKey::FollowCommand => "Enter",
            ActionKey::CopySaid | ActionKey::Continue => "C",
            ActionKey::Lights | ActionKey::HideLights => "L",
            ActionKey::AddScreen => "S",
            ActionKey::ChooseScreenFile => "F",
            ActionKey::RemoveScreen => "Delete",
            ActionKey::Move => "Space",
            ActionKey::PutBack => "Esc",
            ActionKey::Rename => "R",
            ActionKey::Hide => "H",
            ActionKey::ShowAgain => "U",
            ActionKey::Exact | ActionKey::ByFeature => "E",
            ActionKey::MakeYours => "M",
            ActionKey::StartFresh | ActionKey::SureFresh => "F",
            ActionKey::KeepMap => "Esc",
            ActionKey::WalkFile | ActionKey::ExplainFile => "W",
            ActionKey::GotIt => "G",
            ActionKey::Pin | ActionKey::Unpin => "P",
            ActionKey::Quiz => "Q",
            ActionKey::Building => "B",
            ActionKey::Update => "Enter",
            ActionKey::Later => "Esc",
            ActionKey::Next | ActionKey::OtherCommands => "→",
            ActionKey::Back => "←",
        }
    }

    pub fn words(self) -> &'static str {
        match self {
            ActionKey::Main => "See what happens",
            ActionKey::Open => "Show code",
            ActionKey::FollowThis => "See what happens",
            ActionKey::Quiz => "Quiz me",
            ActionKey::Building => "Building",
            ActionKey::Next => "Next",
            ActionKey::Back => "Back",
            ActionKey::Done => "Done",
            ActionKey::OpenFound => "Show code",
            ActionKey::Pin => "Pin for my agent",
            ActionKey::Unpin => "Unpin",
            ActionKey::Update => "Update it",
            ActionKey::Later => "Later",
            ActionKey::Walk => "How it works",
            ActionKey::Exact => "Exact map",
            ActionKey::MakeYours => "Make it yours",
            ActionKey::ByFeature => "What it does",
            ActionKey::GotIt => "Got it",
            ActionKey::WalkThis => "How it works",
            ActionKey::Rename => "Rename it",
            ActionKey::Hide => "Hide it",
            ActionKey::ShowAgain => "Show it again",
            ActionKey::KeepName => "Keep this name",
            ActionKey::Move => "Move",
            ActionKey::PutHere => "Put it here",
            ActionKey::PutBack => "Put it back",
            ActionKey::FollowCommand => "See what happens",
            ActionKey::OtherCommands => "Other commands",
            ActionKey::LightUp => "Light it up",
            ActionKey::CopySaid => "Copy what to say",
            ActionKey::Lights => "Show what I understand",
            ActionKey::HideLights => "Hide lights",
            ActionKey::KeepSaid => "Keep",
            ActionKey::Continue => "Continue",
            ActionKey::Explain => "Explain it",
            ActionKey::NotNow => "Not now",
            ActionKey::OtherAgent => "Other agent",
            ActionKey::Stop => "Stop",
            ActionKey::TryAgain => "Try again",
            ActionKey::ShowExact => "Not now",
            ActionKey::StartFresh => "Start fresh",
            ActionKey::SureFresh => "Yes, start fresh",
            ActionKey::KeepMap => "Keep this map",
            ActionKey::WalkFile => "Walk this file",
            ActionKey::ExplainFile => "Explain this file",
            ActionKey::AddScreen => "Add visual",
            ActionKey::PickScreenCandidate => "Use this image",
            ActionKey::ChooseScreenFile => "Choose another file",
            ActionKey::KeepScreen => "Keep",
            ActionKey::CancelScreen => "Cancel",
            ActionKey::RemoveScreen => "Remove",
        }
    }

    /// The main action of its row: a light button in place of a dark one.
    pub fn is_main(self) -> bool {
        matches!(
            self,
            ActionKey::Main
                | ActionKey::Update
                | ActionKey::Open
                | ActionKey::FollowThis
                | ActionKey::Next
                | ActionKey::Done
                | ActionKey::OpenFound
                | ActionKey::Walk
                | ActionKey::Continue
                | ActionKey::Explain
                | ActionKey::TryAgain
                | ActionKey::WalkThis
                | ActionKey::KeepName
                | ActionKey::LightUp
                | ActionKey::KeepSaid
                | ActionKey::PutHere
                | ActionKey::FollowCommand
                | ActionKey::PickScreenCandidate
                | ActionKey::KeepScreen
        )
    }
}

/// One thing to paint. `what` tells which thing of the picture it is
/// part of, for the tests and the SVG check.
#[derive(Clone, Debug)]
#[cfg_attr(
    not(test),
    allow(dead_code, reason = "`what` is read by the tests and the SVG check")
)]
pub enum DrawOp {
    /// A filled shape, with a 1 px edge around it when `edge` is set.
    Polygon {
        points: Vec<Pt>,
        fill: Hsla,
        edge: Option<Hsla>,
        what: Thing,
    },
    Line {
        from: Pt,
        to: Pt,
        width: f32,
        color: Hsla,
        what: Thing,
    },
    /// A closed ring of lines.
    Ring {
        points: Vec<Pt>,
        width: f32,
        color: Hsla,
        what: Thing,
    },
    Ellipse {
        center: Pt,
        rx: f32,
        ry: f32,
        color: Hsla,
        what: Thing,
    },
    /// A rectangle with round corners, for the tags on the bridges and the
    /// line under a pointed word.
    Rect {
        bounds: Bounds<f32>,
        radius: f32,
        fill: Hsla,
        border: Option<Hsla>,
        what: Thing,
    },
    /// One run of text on one line. `at` is the top left corner of its
    /// line box; the letters sit in the middle of `line_height`. `halo`
    /// is a dark rim that keeps it readable over the picture.
    Text {
        text: String,
        at: Pt,
        size: f32,
        line_height: f32,
        color: Hsla,
        weight: FontWeight,
        mono: bool,
        halo: Option<Hsla>,
        what: Thing,
    },
    /// One line of multi-colored text shaped in a single `shape_line` call
    /// (for example one syntax-highlighted row of code in the tray).
    /// `runs` are `(byte_len, color)` slices partitioning `text` in order.
    StyledLine {
        text: String,
        runs: Vec<(usize, Hsla)>,
        at: Pt,
        size: f32,
        line_height: f32,
        weight: FontWeight,
        mono: bool,
        what: Thing,
    },
    /// A round or capsule button (`canvas::draw::button`): the shapes are
    /// worked out here, the painter only hands them on.
    Button {
        drawing: Box<ButtonDrawing>,
        what: Thing,
    },
    /// A decoded screenshot image standing in the picture (board B7):
    /// window-free in the frame, painted by GPUI with a cached `RenderImage`,
    /// and embedded as a PNG data URI in SVG checks.
    Image {
        bounds: Bounds<f32>,
        radius: f32,
        alpha: f32,
        image: crate::canvas::screens::ScreenImage,
        what: Thing,
    },
}

impl DrawOp {
    pub fn what(&self) -> Thing {
        match self {
            DrawOp::Polygon { what, .. }
            | DrawOp::Line { what, .. }
            | DrawOp::Ring { what, .. }
            | DrawOp::Ellipse { what, .. }
            | DrawOp::Rect { what, .. }
            | DrawOp::Text { what, .. }
            | DrawOp::StyledLine { what, .. }
            | DrawOp::Button { what, .. }
            | DrawOp::Image { what, .. } => *what,
        }
    }
}

/// What a word in a sentence names, and so what lights up while the
/// pointer is on it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Names {
    Ground(usize),
    /// Every ground that answers requests.
    Answering,
    Bridges,
    /// The project: every ground.
    Project,
}

/// What the pointer can be on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    Block(BlockRef),
    Bridge(usize),
    /// A feature's name on its strip, by ground.
    Feature(usize),
    Word(Names),
    Key(ActionKey),
    /// A screenshot standing in the picture (board B7), by screen id.
    Screen(i64),
    /// A project image candidate in the "found in your project" picker (#286).
    ScreenCandidate(usize),
    /// A clickable A/B/C/D choice badge on the Quiz / Catch-Up 3D picture.
    QuizChoice(usize),
    /// The framed Step 11 input box for typing a feature explanation.
    WalkExplainInput,
    /// Clickable warning/note pill in a walkthrough header.
    WalkWarningPill,
    /// Clickable `"Open file"` action in the code tray header.
    TrayOpenFile,
}

/// A place the pointer can point at. Words of one run share a `group`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hit {
    pub target: Target,
    pub area: Bounds<f32>,
    pub group: usize,
}

/// Where a note ended up.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NoteOut {
    pub kind: NoteKind,
    /// The dot, on its thing.
    pub anchor: Pt,
    /// Where the line ends, next to the sentence.
    pub text_at: Pt,
    /// Where the line will end when the sentence has caught up.
    pub goal: Pt,
    /// The rectangle of the sentence.
    pub bounds: Bounds<f32>,
    /// Whether the sentence was placed to the left of its leader line.
    pub on_left: bool,
}

/// How the scene lands on screen in this frame.
#[derive(Clone, Copy, Debug)]
pub struct FrameView {
    pub projection: StackProjection,
    /// The screen point of the scene's middle on the ground.
    pub left: f32,
    pub top: f32,
    pub scale: f32,
    pub middle: (f32, f32),
}

impl FrameView {
    /// The camera's view of `scene` in a picture of `room` (width,
    /// height), fitted as `PartsScene::fit` does, with room kept for the
    /// top line and the key row. `None` when the picture is too small.
    /// `bare` fits it to the whole room, with no room kept for words.
    /// The view that fits `scene` into `room`, with the picture's top at
    /// `top` when it is given instead of the usual place.
    pub fn framed(
        scene: &PartsScene,
        camera: StackCamera,
        room: (f32, f32),
        bare: bool,
        top: Option<f32>,
    ) -> Option<Self> {
        let (side, top, bottom) = if bare {
            (0.0, 0.0, 0.0)
        } else {
            (PICTURE_SIDE, top.unwrap_or(PICTURE_TOP), PICTURE_BOTTOM)
        };
        let width = room.0 - 2.0 * side;
        let height = room.1 - top - bottom;
        if width < 40.0 || height < 40.0 {
            return None;
        }
        // `fit` keeps room for every turn. At the first turn the picture
        // takes less, so it is drawn larger, by as much as fills the room
        // at that turn, and centered on what is seen there. The scale
        // then stays while the picture turns, as on the building.
        let first = StackProjection::new(FIRST_CAMERA.turn, FIRST_CAMERA.tilt);
        let (fit, _) = scene.fit(&first, width, height);
        let middle = scene.middle();
        let (mut low_x, mut low_y) = (f32::MAX, f32::MAX);
        let (mut high_x, mut high_y) = (f32::MIN, f32::MIN);
        for item in scene.items() {
            for (x, y, z) in scene.area(item).corners() {
                let (flat_x, flat_y) = first.project(x - middle.0, y, z - middle.1);
                low_x = low_x.min(flat_x);
                high_x = high_x.max(flat_x);
                low_y = low_y.min(flat_y);
                high_y = high_y.max(flat_y);
            }
        }
        let seen = ((high_x - low_x) * fit, (high_y - low_y) * fit);
        let fill = (width / seen.0.max(1.0))
            .min(height / seen.1.max(1.0))
            .max(1.0);
        let base = fit * fill;
        let (center_x, center_y) = ((low_x + high_x) / 2.0, (low_y + high_y) / 2.0);
        Some(Self {
            projection: StackProjection::new(camera.turn, camera.tilt),
            left: side + width / 2.0 - center_x * base * camera.zoom + camera.pan_x,
            top: top + height / 2.0 - center_y * base * camera.zoom + camera.pan_y,
            scale: base * camera.zoom,
            middle,
        })
    }

    /// The screen point of scene point (`x`, `y`, `z`); `y` is up.
    pub fn at(&self, x: f32, y: f32, z: f32) -> Pt {
        let (flat_x, flat_y) = self
            .projection
            .project(x - self.middle.0, y, z - self.middle.1);
        point(
            self.left + flat_x * self.scale,
            self.top + flat_y * self.scale,
        )
    }

    /// The box of the scene seen at a screen point.
    pub fn item_at(&self, scene: &PartsScene, at: Pt) -> Option<PartsItem> {
        scene.item_at(
            &self.projection,
            (at.x - self.left) / self.scale,
            (at.y - self.top) / self.scale,
        )
    }
}

/// Where the dot of a note sits on a box `a`: on its top face, below the
/// middle where the box's name is written, toward the corner nearest the
/// viewer; on a roof too small for that, at that corner, its near top
/// edge. One rule for every note on a box, in every view.
pub(crate) fn note_dot(view: &FrameView, a: &Box3) -> Pt {
    let top = a.y + a.height;
    let roof = [
        view.at(a.x, top, a.z),
        view.at(a.x + a.width, top, a.z),
        view.at(a.x + a.width, top, a.z + a.depth),
        view.at(a.x, top, a.z + a.depth),
    ];
    let middle = view.at(a.x + a.width / 2.0, top, a.z + a.depth / 2.0);
    let near = roof
        .into_iter()
        .max_by(|p, q| p.y.total_cmp(&q.y))
        .unwrap_or(middle);
    // The name's line reaches `NAME_CLEAR` below the middle.
    let below = (near.y - middle.y).max(0.01);
    let share = (NAME_CLEAR / below).clamp(0.55, 0.9);
    point(
        middle.x + (near.x - middle.x) * share,
        middle.y + (near.y - middle.y) * share,
    )
}

/// For the tests of every view: the names that a note's dot covers, as
/// "dot of Start covers postJson". Empty when every dot is clear.
#[cfg(test)]
pub(crate) fn dots_on_names(frame: &Frame, measure: &dyn Measure) -> Vec<String> {
    let mut found = Vec::new();
    for op in &frame.ops {
        let DrawOp::Ellipse {
            center,
            rx,
            what: Thing::Note(kind),
            ..
        } = op
        else {
            continue;
        };
        for name in &frame.ops {
            let DrawOp::Text {
                text,
                at,
                size,
                weight,
                mono,
                line_height,
                what,
                ..
            } = name
            else {
                continue;
            };
            if !matches!(
                what,
                Thing::BlockName(_)
                    | Thing::FileName(_)
                    | Thing::FeatureName(_)
                    | Thing::GroundName(_)
            ) {
                continue;
            }
            // The letters sit in the middle of the line box, about as tall
            // as the size.
            let width = measure.width(text, *size, *weight, *mono);
            let (left, right) = (at.x, at.x + width);
            let middle = at.y + line_height / 2.0;
            let (top, bottom) = (middle - 0.55 * size, middle + 0.45 * size);
            let clear = center.x + rx < left
                || center.x - rx > right
                || center.y + rx < top
                || center.y - rx > bottom;
            if !clear {
                found.push(format!("dot of {kind:?} covers {text}"));
            }
        }
    }
    found
}

/// Below the middle of a roof, how far its name and a dot's radius reach.
const NAME_CLEAR: f32 = 9.0 + 5.0;

/// Measures text. The app measures with the window's text system; a test
/// estimates from the number of characters.
pub trait Measure {
    fn width(&self, text: &str, size: f32, weight: FontWeight, mono: bool) -> f32;
}

/// A place in the code, said as `line 3 of src/main.tsx`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CodeSpot {
    pub block: BlockRef,
    /// The file's path in the project.
    pub path: String,
    pub line: u32,
}

impl CodeSpot {
    pub fn said(&self) -> String {
        format!("line {} of {}", self.line, self.path)
    }
}

/// A request that no route of the project answers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Warning {
    pub request: String,
    pub spot: CodeSpot,
}

/// The words of the picture, read from the project once.
#[derive(Clone, Debug, PartialEq)]
pub struct PartsWords {
    pub project: String,
    /// Each ground's name: its kind in lowercase ("web app"), or the
    /// part's own name when two grounds are of one kind.
    pub grounds: Vec<String>,
    pub kinds: Vec<PartKind>,
    /// File names beside the slabs, by ground and slab.
    pub files: Vec<Vec<String>>,
    /// The file id (path) of each slab, for a click on one of its blocks.
    pub file_ids: Vec<Vec<String>>,
    /// Names on the blocks, by ground, slab and block.
    pub blocks: Vec<Vec<Vec<String>>>,
    /// "POST /scans" on each bridge.
    pub tags: Vec<String>,
    pub start: Option<CodeSpot>,
    pub warning: Option<Warning>,
}

/// The lowercase name of a kind of part.
pub fn kind_name(kind: PartKind) -> String {
    kind.name().to_lowercase()
}

/// "POST /scans", or the path alone when the method is not known.
pub(crate) fn request_words(method: Option<&str>, path: &str) -> String {
    match method {
        Some(method) => format!("{} {path}", method.to_uppercase()),
        None => path.to_string(),
    }
}

impl PartsWords {
    pub fn of(index: &GraphIndex, scene: &PartsScene, project: &str) -> Self {
        let nodes = index.nodes();
        let parts = index.parts();
        let kinds: Vec<PartKind> = scene.grounds.iter().map(|ground| ground.kind).collect();
        let grounds = scene
            .grounds
            .iter()
            .map(|ground| {
                // Two parts of one kind, or multiple general grounds with
                // distinct names; the strips of one part by feature are still
                // one part.
                let twin = scene
                    .grounds
                    .iter()
                    .filter(|other| other.kind == ground.kind && other.feature.is_none())
                    .map(|other| (other.part, other.name.as_str()))
                    .collect::<std::collections::BTreeSet<_>>()
                    .len()
                    > 1;
                if twin {
                    if !ground.name.is_empty() {
                        ground.name.to_lowercase()
                    } else {
                        parts
                            .get(ground.part)
                            .map_or_else(|| kind_name(ground.kind), |part| part.name.to_lowercase())
                    }
                } else {
                    kind_name(ground.kind)
                }
            })
            .collect();
        let file_name = |file: usize| {
            let node = &nodes[file];
            let path = node.path.as_deref().unwrap_or(&node.id);
            path.rsplit('/').next().unwrap_or(path).to_string()
        };
        let path_of = |node: usize| {
            let node = &nodes[node];
            node.path.clone().unwrap_or_else(|| node.id.clone())
        };
        let files = scene
            .grounds
            .iter()
            .map(|ground| {
                ground
                    .slabs
                    .iter()
                    .map(|slab| file_name(slab.file))
                    .collect()
            })
            .collect();
        let file_ids = scene
            .grounds
            .iter()
            .map(|ground| {
                ground
                    .slabs
                    .iter()
                    .map(|slab| nodes[slab.file].id.clone())
                    .collect()
            })
            .collect();
        let blocks = scene
            .grounds
            .iter()
            .map(|ground| {
                ground
                    .slabs
                    .iter()
                    .map(|slab| {
                        slab.blocks
                            .iter()
                            .map(|block| {
                                if block.node == slab.file {
                                    file_name(slab.file)
                                } else {
                                    nodes[block.node].name.clone()
                                }
                            })
                            .collect()
                    })
                    .collect()
            })
            .collect();
        let tags = scene
            .bridges
            .iter()
            .map(|bridge| request_words(bridge.method.as_deref(), &bridge.path))
            .collect();
        let mut start = None;
        let mut warning = None;
        for (g, ground) in scene.grounds.iter().enumerate() {
            for (s, slab) in ground.slabs.iter().enumerate() {
                for (b, block) in slab.blocks.iter().enumerate() {
                    let at = BlockRef {
                        ground: g,
                        slab: s,
                        block: b,
                    };
                    if block.starts && start.is_none() && ground.side == GroundSide::Sends {
                        let line = if block.node == slab.file {
                            1
                        } else {
                            nodes[block.node].start_line.unwrap_or(1)
                        };
                        start = Some(CodeSpot {
                            block: at,
                            path: path_of(slab.file),
                            line,
                        });
                    }
                    let no_route = block
                        .marks
                        .iter()
                        .find(|mark| mark.kind == MarkKind::NoRoute);
                    if let (Some(mark), None) = (no_route, &warning) {
                        warning = Some(Warning {
                            request: request_words(mark.method.as_deref(), &mark.path),
                            spot: CodeSpot {
                                block: at,
                                path: path_of(mark.place.file),
                                line: mark.place.line,
                            },
                        });
                    }
                }
            }
        }
        Self {
            project: project.to_string(),
            grounds,
            kinds,
            files,
            file_ids,
            blocks,
            tags,
            start,
            warning,
        }
    }
}

/// The colors of the picture, from the theme.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PartsColors {
    pub canvas: Hsla,
    pub text: Hsla,
    pub text_quiet: Hsla,
    pub accent: Hsla,
    pub web_app: Hsla,
    pub server: Hsla,
    pub bridge_word: Hsla,
    pub warning: Hsla,
    /// What an agent claims is wrong: red, apart from the warnings und
    /// reads from the code.
    pub claim: Hsla,
    pub ground: Faces,
    pub slab: Faces,
    pub sends: Faces,
    pub answers: Faces,
    pub bridge: Faces,
    pub tag_fill: Hsla,
    pub tag_edge: Hsla,
    pub note_line: Hsla,
    pub light: Hsla,
    pub white: Hsla,
    /// A stop already passed while following a request.
    pub success: Hsla,
    /// Diff row tint bands in the walk tray, matching `views/diff_sheet.rs`.
    pub diff_added: Hsla,
    pub diff_deleted: Hsla,
    pub buttons: ButtonColors,
    /// The colors of code in the tray of a walked step.
    pub code: crate::canvas::parts_tray::CodeColors,
}

pub(crate) fn color(value: u32) -> Hsla {
    gpui::rgb(value).into()
}

/// `share` of the way from `a` to `b`, mixed as light, alpha included.
pub fn mix(a: Hsla, b: Hsla, share: f32) -> Hsla {
    let (p, q) = (Rgba::from(a), Rgba::from(b));
    let k = share.clamp(0.0, 1.0);
    Rgba {
        r: p.r + (q.r - p.r) * k,
        g: p.g + (q.g - p.g) * k,
        b: p.b + (q.b - p.b) * k,
        a: p.a + (q.a - p.a) * k,
    }
    .into()
}

/// The four tones of a box (top, the two sides, edge) from one color.
/// `lift` says how light the top is against `base`: about a half for a
/// block, more for a bridge, little for a ground. The sides are the top
/// in shade, as on board A1: the side across `x` at 71 percent of the
/// top's lightness, the side across `z` at 57 percent.
pub fn faces_of(base: Hsla, lift: f32, mode: ThemeMode) -> Faces {
    let tone = |share: f32| -> Hsla {
        let lightness = match mode {
            ThemeMode::Dark => base.l * lift * share,
            // On a light ground the boxes are light, and their sides darker.
            ThemeMode::Light => {
                (base.l + (1.0 - base.l) * (1.0 - lift) * 0.8) * (0.7 + 0.3 * share)
            }
        };
        Hsla {
            h: base.h,
            s: base.s * 0.55,
            l: lightness.clamp(0.0, 1.0),
            a: 1.0,
        }
    };
    let edge = match mode {
        ThemeMode::Dark => Hsla {
            h: 0.0,
            s: 0.0,
            l: 1.0,
            a: 0.03 + 0.12 * lift.min(1.0),
        },
        ThemeMode::Light => Hsla {
            h: 0.0,
            s: 0.0,
            l: 0.0,
            a: 0.06 + 0.12 * lift.min(1.0),
        },
    };
    Faces {
        top: tone(1.0),
        left: tone(0.71),
        right: tone(0.57),
        edge,
    }
}

/// Faces mixed toward white by `share`, the edge kept.
pub(crate) fn brighten(faces: Faces, share: f32) -> Faces {
    if share <= 0.0 {
        return faces;
    }
    let white = color(0xFFFFFF);
    Faces {
        top: mix(faces.top, white, share),
        left: mix(faces.left, white, share),
        right: mix(faces.right, white, share),
        edge: faces.edge,
    }
}

pub(crate) fn faded(faces: Faces, alpha: f32) -> Faces {
    Faces {
        top: faces.top.opacity(alpha),
        left: faces.left.opacity(alpha),
        right: faces.right.opacity(alpha),
        edge: faces.edge.opacity(alpha),
    }
}

impl PartsColors {
    pub fn of(theme: &ThemeTokens) -> Self {
        let mode = theme.mode;
        let canvas = color(theme.canvas_bg);
        let text = color(theme.text_primary);
        let web_app = color(theme.accent_web_app);
        let server = color(theme.accent_server);
        let bridge_word = color(theme.accent_bridge);
        let white = color(0xFFFFFF);
        let edge = |alpha: f32| match mode {
            ThemeMode::Dark => white.opacity(alpha),
            ThemeMode::Light => color(0x000000).opacity(alpha * 0.6),
        };
        // The buttons: the main one light, the others the canvas with a
        // white edge, as the tag pills.
        let buttons = ButtonColors::of(canvas, text, color(theme.text_secondary), mode);
        // The grounds and slabs take the cool tint of the board for every
        // part: a server ground in its warm color would compete with its
        // blocks. A bridge carries the web app's blue with the bridge's
        // cyan in it; the bright cyan is kept for words and a lit bridge.
        let bridge_base = mix(bridge_word, web_app, 0.75);
        Self {
            canvas,
            text,
            text_quiet: color(theme.text_secondary),
            accent: color(theme.accent_primary),
            web_app,
            server,
            bridge_word,
            warning: color(theme.accent_warning),
            claim: color(theme.accent_claim),
            ground: faces_of(web_app, 0.135, mode),
            slab: faces_of(web_app, 0.181, mode),
            sends: faces_of(web_app, 0.505, mode),
            answers: faces_of(server, 0.505, mode),
            bridge: faces_of(bridge_base, 0.69, mode),
            tag_fill: canvas.opacity(0.94),
            tag_edge: edge(0.18),
            note_line: text.opacity(0.333),
            light: mix(bridge_word, white, 0.7),
            white,
            success: color(theme.accent_success),
            diff_added: {
                let alpha = match mode {
                    ThemeMode::Dark => 0x22 as f32 / 255.0,
                    ThemeMode::Light => 0x1A as f32 / 255.0,
                };
                color(theme.accent_success).opacity(alpha)
            },
            diff_deleted: {
                let alpha = match mode {
                    ThemeMode::Dark => 0x22 as f32 / 255.0,
                    ThemeMode::Light => 0x1A as f32 / 255.0,
                };
                color(theme.accent_danger).opacity(alpha)
            },
            buttons,
            code: crate::canvas::parts_tray::CodeColors::of(theme),
        }
    }

    pub(crate) fn part_color(&self, side: GroundSide) -> Hsla {
        match side {
            GroundSide::Sends => self.web_app,
            GroundSide::Answers => self.server,
        }
    }
}

/// Everything the frame depends on.
pub struct FrameInput<'a> {
    pub scene: &'a PartsScene,
    pub words: &'a PartsWords,
    pub camera: StackCamera,
    pub colors: &'a PartsColors,
    /// Width and height of the picture, in pixels.
    pub size: (f32, f32),
    /// Seconds since the picture appeared for this project.
    pub t: f32,
    pub reduce_motion: bool,
    /// The pointer, in the picture's own coordinates.
    pub pointer: Option<Pt>,
    /// A key going down: which, and seconds since it was pressed.
    pub press: Option<(ActionKey, f32)>,
    /// Where each note's text follows its dot to (by `NoteKind::index`):
    /// the dot's place eased by a spring. `None` is the dot's place now.
    pub follow: [Option<Pt>; 3],
    pub mode: PartsMode<'a>,
}

/// What the keyboard and the reader have chosen on the picture.
#[derive(Clone, Copy, Debug, Default)]
pub struct PartsMode<'a> {
    /// A request can be followed: the main key is shown.
    pub can_follow: bool,
    /// Someone else made the map: a sentence says so under the headline,
    /// and the row offers to start fresh.
    pub foreign: bool,
    /// "Start fresh" was pressed once: the row asks for a yes.
    pub fresh_asked: bool,
    /// The person's own map, made for the project in this other folder:
    /// the sentence names it, and the button says "Start fresh here".
    pub from_folder: Option<&'a str>,
    /// The block or bridge chosen with the keyboard.
    pub selected: Option<Target>,
    /// The request being followed.
    pub following: Option<Following<'a>>,
    /// The followed request changed with a saved file: the sentence that
    /// says so, over the step's notes.
    pub walk_changed: Option<&'a str>,
    /// While the picture glides to a new width (the reading panel came or
    /// went), the width it is fitted to.
    pub fit_width: Option<f32>,
    /// Only the boxes, fitted to the whole room: no words, keys, notes,
    /// lights or flags. The small pictures of the first screen.
    pub bare: bool,
    /// On the last stop of a request, Next goes on to the next request
    /// instead of being done.
    pub next_request: bool,
    /// On the first stop of a request or command, Back goes back to the
    /// previous request or command in the sequence.
    pub prev_request: bool,
    /// The places that match typed words, lit and numbered.
    pub found: Option<&'a FoundState>,
    /// The picture by feature, with what an agent wrote and how far its
    /// run has come (`parts_features`).
    pub explained: Option<ExplainedMode<'a>>,
    /// The lead feature can be walked: its name for "walk me through".
    pub walk: Option<&'a str>,
    /// The exact picture shows in place of the picture by feature: `E`
    /// goes back to it.
    pub exact_back: bool,
    /// The exact picture of a project no agent explained yet, while the
    /// person's agent can be offered: `E`, "What it does", brings the
    /// offer back (`PartsState::offers_again`).
    pub offer_back: bool,
    /// The walked feature's way, the stop the reader is (or was last) at,
    /// and how far the view has come to frame its stops (0 to 1, eased).
    pub walk_view: Option<(&'a Way, usize, f32)>,
    /// The person's agent is offered, at work or failed: its keys take
    /// the row.
    pub run: Option<RunRow<'a>>,
    /// The feature selected on the picture by feature, with its typed
    /// name (`parts_edit`).
    pub edit: Option<EditView<'a>>,
    /// True while carrying a lifted block that is still hovering over its
    /// original feature (`carry == selected`), so `Put it here` shows as
    /// dimmed/cannot until the user moves over another feature.
    pub carry_at_origin: bool,
    /// A feature being hidden: its ground, and how far it has sunk (0 to
    /// 1). It sinks and fades out.
    pub hiding: Option<(usize, f32)>,
    /// The name of the feature the person just hid: a line says so, and
    /// a button shows it again.
    pub hid: Option<&'a str>,
    /// After a feature was hidden: the picture before, and how far the
    /// other features have come from their old places (0 to 1).
    pub closing: Option<(&'a PartsScene, &'a und_core::explain::Explained, f32)>,
    /// While a block is carried: the pictures it can lead to, which the
    /// view is fitted to all at once, and how far the view has glided
    /// to that fit (0 to 1).
    pub held_fit: Option<(&'a [std::rc::Rc<crate::canvas::parts::PartsPicture>], f32)>,
    /// The picture of a command-line tool, with its words
    /// (`parts_commands`).
    pub commands: Option<&'a CommandWords>,
    /// What the pointer is doing to each button it has touched lately
    /// (`anim::button::ButtonTracker`).
    pub buttons: &'a [(ActionKey, ButtonBeat)],
    /// What the pointer is doing to each non-button canvas item (block,
    /// bridge, feature name, word, screenshot) using the same shared tracker.
    pub items: &'a [(Target, ItemBeat)],
    /// Smooth matching-node transition from an earlier look or view:
    /// `(old_scene, old_words, eased_share)` where `share` goes `0.0 -> 1.0`.
    pub transition: Option<(&'a PartsScene, &'a PartsWords, f32)>,
    /// Grounds on the picture by feature whose feature has no walk yet.
    pub walkless_grounds: &'a [usize],
    /// The feature whose name the pointer is on, or on the buttons beside
    /// it: on the picture by feature its name lights and its buttons
    /// (rename, hide) show, as for a chosen feature.
    pub hover_feature: Option<usize>,
    /// Now, in milliseconds since 1970: how long ago the agent wrote
    /// its words, for the hint over them.
    pub now_ms: i64,
    /// How far the two buttons of the hovered feature have grown out of
    /// their one drop of glass, 0 (the drop) to 1 (two circles), a little
    /// more while they spring. `None`: they stand there.
    pub hover_morph: Option<f32>,
    /// The pointer is on a block, bridge or feature's name that a click
    /// would do nothing to (`PartsState::click_answers`): it stays unlit.
    pub pointed_inert: bool,
    /// The light and the parallax of the glass.
    pub glass: Glass,
    /// Action offered for the currently open block's file (such as
    /// `WalkFile`), inserted leftmost in the key row.
    pub file_key: Option<ActionKey>,
    /// How the tray of a walked step moves (`parts_tray`).
    pub tray: crate::canvas::parts_tray::TrayMode<'a>,
    /// At least one feature is lit: the picture by feature shows `L`
    /// "Show what I understand" as its changing fourth button.
    pub has_lit: bool,
    /// Seconds since the person entered "lights on" (board C2), so lights
    /// come on block by block even when the picture was already standing.
    /// `None` uses the frame's `t` directly.
    pub lights_since: Option<f32>,
    /// At the last stop of a feature's walk: the inline typed explanation.
    pub walk_explain: Option<WalkExplainView<'a>>,
    /// Screenshots standing in the picture (board B7).
    pub screens: &'a [crate::canvas::screens::LoadedScreen],
    /// True when the project has an app part. Kept for compatibility with
    /// callers populating `PartsMode`; `"Add visual"` is now always offered
    /// on non-foreign projects regardless of project kind.
    #[allow(dead_code)]
    pub has_app: bool,
    /// Point-at-code state while adding a screenshot (#285).
    pub pending_screen: Option<crate::canvas::screens::PendingScreenView<'a>>,
    /// Project image picker shown before the file chooser when project
    /// screenshots exist (board B7, #286).
    pub candidate_picker: Option<crate::canvas::screens::CandidatePickerView<'a>>,
    /// Plain sentence shown in warning color next to the action row when a
    /// screenshot could not be added or removed (#275, #285).
    pub screen_warning: Option<&'a str>,
    /// How many shown features still lack a way after an earlier explain
    /// run stopped early (`und_core::explain::stopped_missing_ways`, #427).
    pub stopped_missing: usize,
    /// `Continue` can finish the missing ways (`stopped_missing > 0`, an
    /// agent is chosen, and the map is ours).
    pub can_continue: bool,
    /// `true` right after a project explain/continue/update run finishes
    /// cleanly, until the person walks, edits, reloads, or opens another project.
    pub just_saved: bool,
    /// `true` when this picture was laid out by `layout_general` (structural
    /// grounds and dependency bridges rather than HTTP requests).
    pub general: bool,
    /// Non-Map workspace tab focus state (Story, Quiz, Changes, Catch-Up).
    pub tab_focus: Option<&'a crate::canvas::parts::TabFocus>,
    /// True when the walkthrough step's warning/note pill is expanded.
    pub walk_warning_expanded: bool,
    /// Previous `on_left` side per note slot (`NoteKind::index`) for side hysteresis.
    pub note_sides: [Option<bool>; 3],
    /// True while the user is actively orbiting/dragging the 3D scene.
    pub orbiting: bool,
    /// Spring-damped previous resting origins for expanded 3D visual cards.
    pub screen_anchors: &'a [(i64, Pt)],
}

/// The selected feature as the frame draws it.
#[derive(Clone, Copy, Debug)]
pub struct EditView<'a> {
    /// The feature's ground.
    pub ground: usize,
    /// The name being typed in place of the name.
    pub typing: Option<&'a str>,
    /// The sentence of a refused name.
    pub refused: Option<&'a str>,
    /// The selected block, on `ground`. While it is carried, `ground` is
    /// the feature it hovers over.
    pub block: Option<BlockRef>,
    /// How high the selected block stands, as a share of `LIFT_PX`.
    pub lift: f32,
    pub carrying: bool,
}

/// What an agent's run is explaining, for the top line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RunTarget<'a> {
    Project,
    Recipe,
    Lesson(&'a str),
    Change,
}

/// The key row of an agent's run, in place of the picture's own keys.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RunRow<'a> {
    /// Board B1: the offer, with the agent's name and und's estimate.
    Offer {
        agent: &'a str,
        estimate: usize,
        target: RunTarget<'a>,
    },
    /// Board B2: the agent working, tokens used so far, and the estimate.
    Working {
        agent: &'a str,
        used: usize,
        estimate: usize,
        target: RunTarget<'a>,
    },
    /// The run failed: why, in one sentence, for the top line.
    Failed { error: &'a str },
}

impl RunRow<'_> {
    /// The keys, in the order of the row.
    pub fn keys(self) -> &'static [ActionKey] {
        match self {
            RunRow::Offer { .. } => &[ActionKey::Explain, ActionKey::NotNow, ActionKey::OtherAgent],
            RunRow::Working { .. } => &[ActionKey::Stop],
            RunRow::Failed { .. } => &[ActionKey::TryAgain, ActionKey::ShowExact],
        }
    }

    /// The top line sentence for a run, when it replaces the picture's own
    /// headline: a failed run's error in red, or a file-lesson offer/working
    /// sentence with the file path in monospace.
    fn top_line_pieces(self, colors: &PartsColors, size: f32) -> Option<Vec<Piece>> {
        match self {
            RunRow::Failed { error } => Some(vec![Piece::plain(error, colors.claim, size)]),
            RunRow::Offer {
                agent,
                target: RunTarget::Lesson(path),
                ..
            } => Some(vec![
                Piece::plain(agent, colors.accent, size),
                Piece::plain("can read", colors.text, size),
                Piece::plain(path, colors.text, size).mono().whole(),
                Piece::plain("and explain it part by part", colors.text, size),
            ]),
            RunRow::Working {
                agent,
                target: RunTarget::Lesson(path),
                ..
            } => Some(vec![
                Piece::plain(agent, colors.accent, size),
                Piece::plain("is reading", colors.text, size),
                Piece::plain(path, colors.text, size).mono().whole(),
                Piece::plain("to explain it part by part", colors.text, size),
            ]),
            RunRow::Offer {
                target: RunTarget::Project | RunTarget::Recipe | RunTarget::Change,
                ..
            }
            | RunRow::Working {
                target: RunTarget::Project | RunTarget::Recipe | RunTarget::Change,
                ..
            } => None,
        }
    }

    /// The quiet words after `key`'s own, numbers bold: "Claude Code
    /// reads it, about 3,000 tokens", "1,900 of about 3,000 tokens used".
    fn tail(self, key: ActionKey, colors: &PartsColors) -> Vec<Piece> {
        let quiet = |text: &str| Piece::plain(text, colors.text_quiet, KEY_WORDS_SIZE);
        let number = |n: usize| {
            Piece::plain(&with_commas(n), colors.text, KEY_WORDS_SIZE)
                .bold()
                .whole()
        };
        match (self, key) {
            (
                RunRow::Offer {
                    agent, estimate, ..
                },
                ActionKey::Explain,
            ) => vec![
                quiet(&format!("{agent} reads it, about")),
                number(estimate),
                quiet("tokens"),
            ],
            (RunRow::Working { used, estimate, .. }, ActionKey::Stop) => vec![
                number(used),
                quiet("of about"),
                number(estimate),
                quiet("tokens used"),
            ],
            _ => Vec::new(),
        }
    }
}

/// 3000 as "3,000".
pub fn with_commas(number: usize) -> String {
    let digits = number.to_string();
    let mut out = String::new();
    for (at, digit) in digits.chars().enumerate() {
        if at > 0 && (digits.len() - at).is_multiple_of(3) {
            out.push(',');
        }
        out.push(digit);
    }
    out
}

/// A painted frame.
pub struct Frame {
    pub ops: Vec<DrawOp>,
    pub hits: Vec<Hit>,
    pub notes: Vec<NoteOut>,
    pub view: Option<FrameView>,
    /// What the pointer is on, for the tests.
    #[cfg_attr(not(test), allow(dead_code, reason = "read by the tests"))]
    pub pointed: Option<Target>,
    /// Where a carried block hovers and its keys stand, so that the same
    /// place holds while the picture glides to it.
    pub carry: Option<CarryPlace>,
    /// The actions shown that cannot be done now: their buttons are dim.
    pub cannot: Vec<ActionKey>,
    /// While a feature's name is hovered: the feature and the corridor from
    /// its name over the gap to its two buttons, where the pointer keeps
    /// them shown.
    pub hover_hull: Option<(usize, Bounds<f32>)>,
    /// The tray of code at rest, where the wheel scrolls its code.
    pub tray: Option<Bounds<f32>>,
    /// The code well inside the tray at rest, for scrollbar dragging.
    pub tray_well: Option<Bounds<f32>>,
    /// Resting origins of expanded 3D visual cards, fed back into `PartsMemo`
    /// for smooth spring-damped anchoring across frames.
    pub screen_goals: Vec<(i64, Pt)>,
}

/// Where a carried block hovers: `h` px over its footprint and `dx` px to
/// the side, and where its keys stand, measured from the block's box: the
/// left of each piece, the line's middle and the room they keep.
#[derive(Clone, Debug, PartialEq)]
pub struct CarryPlace {
    pub h: f32,
    pub dx: f32,
    pub spot: Option<(Vec<f32>, f32, [f32; 3])>,
}

// ---------------------------------------------------------------------------
// Text
// ---------------------------------------------------------------------------

/// A run of a sentence with one look.
#[derive(Clone, Debug)]
pub(crate) struct Piece {
    text: String,
    color: Hsla,
    bold: bool,
    mono: bool,
    size: f32,
    names: Option<Names>,
    /// Starts a new row.
    new_row: bool,
    /// Is never broken between rows (a request like `DELETE /scans/*`).
    whole: bool,
}

impl Piece {
    /// Its words.
    #[cfg(test)]
    pub(crate) fn text(&self) -> &str {
        &self.text
    }

    /// The same piece at another size.
    pub(crate) fn sized(mut self, size: f32) -> Self {
        self.size = size;
        self
    }

    pub(crate) fn plain(text: &str, color: Hsla, size: f32) -> Self {
        Self {
            text: text.to_string(),
            color,
            bold: false,
            mono: false,
            size,
            names: None,
            new_row: false,
            whole: false,
        }
    }

    pub(crate) fn bold(mut self) -> Self {
        self.bold = true;
        self
    }

    pub(crate) fn mono(mut self) -> Self {
        self.mono = true;
        self
    }

    pub(crate) fn naming(mut self, names: Names) -> Self {
        self.names = Some(names);
        self
    }

    pub(crate) fn on_new_row(mut self) -> Self {
        self.new_row = true;
        self
    }

    pub(crate) fn whole(mut self) -> Self {
        self.whole = true;
        self
    }

    fn weight(&self) -> FontWeight {
        if self.bold {
            FontWeight::BOLD
        } else {
            FontWeight::NORMAL
        }
    }
}

/// A word where it landed, relative to the sentence's top left.
#[derive(Clone, Debug)]
pub(crate) struct Placed {
    piece: usize,
    text: String,
    x: f32,
    row: usize,
    width: f32,
    /// The group of words that arrive together (a word and what sticks
    /// to it).
    group: usize,
}

pub(crate) struct Laid {
    words: Vec<Placed>,
    rows: usize,
    row_widths: Vec<f32>,
    width: f32,
    line_height: f32,
}

impl Placed {
    /// The piece this word came from.
    pub(crate) fn piece(&self) -> usize {
        self.piece
    }
}

impl Laid {
    pub(crate) fn size(&self) -> (f32, f32) {
        (self.width, self.rows as f32 * self.line_height)
    }

    /// Moves each row right so that all rows end at the widest one.
    pub(crate) fn align_right(&mut self) {
        for word in &mut self.words {
            word.x += self.width - self.row_widths[word.row];
        }
    }
}

/// Characters that stick to the word before them (as in `draw::text`).
const NO_SPACE_BEFORE: &[char] = &[',', '.', ';', ':', '!', '?', ')'];

struct MeasuredRun<'a> {
    items: Vec<(usize, &'a str, bool)>,
    sized: Vec<Word>,
    space: f32,
}

fn measure_runs<'a>(pieces: &'a [Piece], measure: &dyn Measure) -> Vec<MeasuredRun<'a>> {
    let mut runs = Vec::new();
    let mut start = 0;
    while start < pieces.len() {
        let mut end = start + 1;
        while end < pieces.len() && !pieces[end].new_row {
            end += 1;
        }
        let mut items: Vec<(usize, &'a str, bool)> = Vec::new();
        for (index, piece) in pieces.iter().enumerate().take(end).skip(start) {
            let parts: Vec<&'a str> = if piece.whole {
                vec![piece.text.trim()]
            } else {
                piece.text.split_whitespace().collect()
            };
            for (number, word) in parts.into_iter().enumerate() {
                let space_before = if number > 0 {
                    true
                } else {
                    !items.is_empty() && !word.starts_with(NO_SPACE_BEFORE)
                };
                items.push((index, word, space_before));
            }
        }
        let sized: Vec<Word> = items
            .iter()
            .map(|&(index, word, space_before)| {
                let piece = &pieces[index];
                Word {
                    width: measure.width(word, piece.size, piece.weight(), piece.mono),
                    space_before,
                }
            })
            .collect();
        let space = measure.width(" ", pieces[start].size, FontWeight::NORMAL, false);
        runs.push(MeasuredRun {
            items,
            sized,
            space,
        });
        start = end;
    }
    runs
}

fn wrap_runs(runs: &[MeasuredRun<'_>], max_width: f32, line_height: f32) -> Laid {
    let mut words: Vec<Placed> = Vec::new();
    let mut row_widths: Vec<f32> = Vec::new();
    let mut first_row = 0;
    let mut group = 0;
    for run in runs {
        let placed = wrap_words(&run.sized, run.space, max_width);
        let rows = placed.last().map_or(1, |p| p.row + 1);
        row_widths.resize(first_row + rows, 0.0);
        for (k, (&(index, word, space_before), at)) in run.items.iter().zip(&placed).enumerate() {
            if k == 0 || space_before {
                group += 1;
            }
            let row = first_row + at.row;
            row_widths[row] = row_widths[row].max(at.x + run.sized[k].width);
            words.push(Placed {
                piece: index,
                text: word.to_string(),
                x: at.x,
                row,
                width: run.sized[k].width,
                group,
            });
        }
        first_row += rows;
    }
    let width = row_widths.iter().copied().fold(0.0, f32::max);
    Laid {
        words,
        rows: first_row.max(1),
        row_widths,
        width,
        line_height,
    }
}

pub(crate) fn lay_out(
    pieces: &[Piece],
    max_width: f32,
    line_height: f32,
    measure: &dyn Measure,
) -> Laid {
    let runs = measure_runs(pieces, measure);
    wrap_runs(&runs, max_width, line_height)
}

/// A note's sentence, wrapped so that no row it wraps to holds a single
/// word: narrower until the last word has company, as a person would
/// break the line.
fn lay_out_note(pieces: &[Piece], width: f32, measure: &dyn Measure) -> Laid {
    let alone = |laid: &Laid| {
        (1..laid.rows).any(|row| {
            let words: Vec<&Placed> = laid.words.iter().filter(|w| w.row == row).collect();
            let groups: std::collections::BTreeSet<usize> = words.iter().map(|w| w.group).collect();
            // A row a piece begins on its own (the place under a warning)
            // is not a wrapped one.
            groups.len() == 1 && !words.first().is_some_and(|w| pieces[w.piece].new_row)
        })
    };
    let runs = measure_runs(pieces, measure);
    let first = wrap_runs(&runs, width, NOTE_HEIGHT);
    if !alone(&first) {
        return first;
    }
    let mut narrower = first.width;
    for _ in 0..16 {
        narrower -= 16.0;
        if narrower < width * 0.5 {
            break;
        }
        let laid = wrap_runs(&runs, narrower, NOTE_HEIGHT);
        if !alone(&laid) {
            return laid;
        }
    }
    first
}

/// The boxes of each run: words of one piece next to each other on a row
/// make one box. (piece, bounds relative to the sentence's top left).
pub(crate) fn piece_boxes(laid: &Laid) -> Vec<(usize, Bounds<f32>)> {
    let mut boxes: Vec<(usize, Bounds<f32>)> = Vec::new();
    for word in &laid.words {
        let top = word.row as f32 * laid.line_height;
        match boxes.last_mut() {
            Some((piece, bounds)) if *piece == word.piece && bounds.origin.y == top => {
                bounds.size.width = word.x + word.width - bounds.origin.x;
            }
            _ => boxes.push((
                word.piece,
                Bounds {
                    origin: point(word.x, top),
                    size: size(word.width, laid.line_height),
                },
            )),
        }
    }
    boxes
}

pub(crate) fn overlaps(a: &Bounds<f32>, b: &Bounds<f32>, pad: f32) -> bool {
    a.origin.x < b.origin.x + b.size.width + pad
        && b.origin.x < a.origin.x + a.size.width + pad
        && a.origin.y < b.origin.y + b.size.height + pad
        && b.origin.y < a.origin.y + a.size.height + pad
}

fn contains(area: &Bounds<f32>, at: Pt) -> bool {
    at.x >= area.origin.x
        && at.x < area.origin.x + area.size.width
        && at.y >= area.origin.y
        && at.y < area.origin.y + area.size.height
}

fn shifted(bounds: Bounds<f32>, origin: Pt) -> Bounds<f32> {
    Bounds {
        origin: point(bounds.origin.x + origin.x, bounds.origin.y + origin.y),
        size: bounds.size,
    }
}

// ---------------------------------------------------------------------------
// The sentences
// ---------------------------------------------------------------------------

/// "a" or "an" before a word.
fn article(word: &str) -> &'static str {
    if word.starts_with(['a', 'e', 'i', 'o', 'u']) {
        "an"
    } else {
        "a"
    }
}

/// "server", "2 servers", "the library" style counts of the answering
/// kinds, in the order they first appear.
fn answering_kinds(words: &PartsWords, scene: &PartsScene) -> Vec<(String, usize)> {
    let mut kinds: Vec<(String, usize)> = Vec::new();
    for (ground, kind) in scene.grounds.iter().zip(&words.kinds) {
        if ground.side != GroundSide::Answers {
            continue;
        }
        let name = kind_name(*kind);
        match kinds.iter_mut().find(|(known, _)| *known == name) {
            Some((_, count)) => *count += 1,
            None => kinds.push((name, 1)),
        }
    }
    kinds
}

/// The words of the top line, as plain text: "scan-videos is a web app
/// that talks to its own server".
#[cfg(test)]
pub fn top_line_text(words: &PartsWords, scene: &PartsScene) -> String {
    top_line_pieces(words, scene, &PartsColors::plain(), false)
        .iter()
        .map(|piece| piece.text.as_str())
        .collect::<Vec<_>>()
        .join(" ")
}

fn top_line_pieces(
    words: &PartsWords,
    scene: &PartsScene,
    colors: &PartsColors,
    general: bool,
) -> Vec<Piece> {
    let kinds = answering_kinds(words, scene);
    if general || kinds.is_empty() {
        let count = scene.grounds.len();
        let rest = if count <= 1 {
            "is organized around its main files".to_string()
        } else if !scene.bridges.is_empty() {
            format!("has {count} connected parts")
        } else {
            format!("has {count} main parts")
        };
        return vec![
            Piece::plain(&words.project, colors.accent, LINE_SIZE).naming(Names::Project),
            Piece::plain(&rest, colors.text, LINE_SIZE),
        ];
    }
    let sends = scene
        .grounds
        .iter()
        .position(|ground| ground.side == GroundSide::Sends)
        .map_or_else(|| "project".to_string(), |g| kind_name(words.kinds[g]));
    let one = kinds.len() == 1 && kinds[0].1 == 1;
    let said: Vec<String> = kinds
        .iter()
        .map(|(name, count)| {
            if *count == 1 {
                name.clone()
            } else {
                format!("{count} {name}s")
            }
        })
        .collect();
    let to = if one {
        format!("its own {}", said[0])
    } else {
        format!("its {}", said.join(" and its "))
    };
    let rest = format!("is {} {sends} that talks to {to}", article(&sends));
    vec![
        Piece::plain(&words.project, colors.accent, LINE_SIZE).naming(Names::Project),
        Piece::plain(&rest, colors.text, LINE_SIZE),
    ]
}

/// The name of the answering side in a sentence: "the server", "a
/// server" when there are several.
fn answering_said(words: &PartsWords, scene: &PartsScene) -> (String, String) {
    let kinds = answering_kinds(words, scene);
    let name = kinds
        .first()
        .map_or_else(|| "server".to_string(), |(name, _)| name.clone());
    let several = kinds.iter().map(|(_, count)| count).sum::<usize>() > 1;
    (if several { "a" } else { "the" }.to_string(), name)
}

fn note_pieces(
    kind: NoteKind,
    words: &PartsWords,
    scene: &PartsScene,
    colors: &PartsColors,
    general: bool,
) -> Vec<Piece> {
    let sends = scene
        .grounds
        .iter()
        .position(|ground| ground.side == GroundSide::Sends)
        .unwrap_or(0);
    let sends_name = words.grounds.get(sends).cloned().unwrap_or_default();
    let (the, server) = answering_said(words, scene);
    let text = colors.text;
    match kind {
        NoteKind::Start => {
            let place = words.start.as_ref().map(CodeSpot::said).unwrap_or_default();
            vec![
                Piece::plain("it starts here", text, NOTE_SIZE),
                Piece::plain(&place, colors.accent, PLACE_SIZE)
                    .mono()
                    .whole()
                    .on_new_row(),
            ]
        }
        NoteKind::Bridge if general => vec![
            Piece::plain("each", text, NOTE_SIZE),
            Piece::plain("bridge", colors.bridge_word, NOTE_SIZE)
                .bold()
                .naming(Names::Bridges),
            Piece::plain("links code across parts", text, NOTE_SIZE),
        ],
        NoteKind::Bridge => vec![
            Piece::plain("each", text, NOTE_SIZE),
            Piece::plain("bridge", colors.bridge_word, NOTE_SIZE)
                .bold()
                .naming(Names::Bridges),
            Piece::plain("is one request from the", text, NOTE_SIZE),
            Piece::plain(&sends_name, colors.web_app, NOTE_SIZE)
                .bold()
                .naming(Names::Ground(sends)),
            Piece::plain(&format!("to {the}"), text, NOTE_SIZE),
            Piece::plain(&server, colors.server, NOTE_SIZE)
                .bold()
                .naming(Names::Answering),
        ],
        NoteKind::Warning => {
            let Some(warning) = &words.warning else {
                return Vec::new();
            };
            let lead = if the == "the" {
                "nothing on the"
            } else {
                "nothing on any"
            };
            // Every word of a warning keeps the warning color; emphasis
            // inside it is by weight and the code font only.
            vec![
                Piece::plain(lead, colors.warning, NOTE_SIZE),
                Piece::plain(&server, colors.warning, NOTE_SIZE)
                    .bold()
                    .naming(Names::Answering),
                Piece::plain("answers", colors.warning, NOTE_SIZE),
                Piece::plain(&warning.request, colors.warning, NOTE_SIZE)
                    .mono()
                    .bold()
                    .whole(),
                Piece::plain(&warning.spot.said(), colors.warning, PLACE_SIZE)
                    .mono()
                    .whole()
                    .on_new_row(),
            ]
        }
        // The found places and the agent's notes speak for themselves
        // (`parts_found`, `parts_features`).
        NoteKind::Match(_)
        | NoteKind::Said(_)
        | NoteKind::Reading
        | NoteKind::Finished
        | NoteKind::Changed(_)
        | NoteKind::Dimmed(_)
        | NoteKind::Unchanged
        | NoteKind::Shared
        | NoteKind::Odd => Vec::new(),
    }
}

#[cfg(test)]
impl PartsColors {
    /// Plain colors for tests and for words where color does not matter.
    fn plain() -> Self {
        Self::of(&ThemeTokens::static_noir())
    }
}

// ---------------------------------------------------------------------------
// Where a box is on the screen
// ---------------------------------------------------------------------------

/// The outline of box `a` on the screen: the convex hull of its eight
/// corners, in order around it.
pub(crate) fn box_outline(view: &FrameView, a: &Box3) -> Vec<Pt> {
    let mut points = [
        view.at(a.x, a.y, a.z),
        view.at(a.x, a.y, a.z + a.depth),
        view.at(a.x, a.y + a.height, a.z),
        view.at(a.x, a.y + a.height, a.z + a.depth),
        view.at(a.x + a.width, a.y, a.z),
        view.at(a.x + a.width, a.y, a.z + a.depth),
        view.at(a.x + a.width, a.y + a.height, a.z),
        view.at(a.x + a.width, a.y + a.height, a.z + a.depth),
    ];
    points.sort_by(|p, q| p.x.total_cmp(&q.x).then(p.y.total_cmp(&q.y)));
    let cross = |o: Pt, a: Pt, b: Pt| (a.x - o.x) * (b.y - o.y) - (a.y - o.y) * (b.x - o.x);
    let mut hull: Vec<Pt> = Vec::with_capacity(8);
    for &p in &points {
        while hull.len() >= 2 && cross(hull[hull.len() - 2], hull[hull.len() - 1], p) <= 0.0 {
            hull.pop();
        }
        hull.push(p);
    }
    hull.pop();
    let upper_start = hull.len();
    for &p in points.iter().rev() {
        while hull.len() >= upper_start + 2
            && cross(hull[hull.len() - 2], hull[hull.len() - 1], p) <= 0.0
        {
            hull.pop();
        }
        hull.push(p);
    }
    hull.pop();
    hull
}

/// Where a flag stands on box `a`: near the corner of its roof that is
/// highest on the screen, as on board A2, so that its disc floats above
/// the box and clear of the name in the roof's middle.
pub(crate) fn flag_foot(view: &FrameView, a: &Box3) -> Pt {
    let top = a.y + a.height;
    let middle = view.at(a.x + a.width / 2.0, top, a.z + a.depth / 2.0);
    let far = [
        view.at(a.x, top, a.z),
        view.at(a.x + a.width, top, a.z),
        view.at(a.x + a.width, top, a.z + a.depth),
        view.at(a.x, top, a.z + a.depth),
    ]
    .into_iter()
    .min_by(|p, q| p.y.total_cmp(&q.y))
    .unwrap_or(middle);
    // A little inside the corner, so the pole stands on the roof.
    point(
        far.x + (middle.x - far.x) * 0.2,
        far.y + (middle.y - far.y) * 0.2,
    )
}

/// Where a file name of `width` goes beside its slab, whose bottom
/// corners on the screen are `corners`: below the corner farthest left,
/// else below another corner, else nudged outward from one, wherever no
/// block or bridge in `outlines` covers it, and between the window's sides
/// `sides` (the left and right x a name keeps within). A name with no
/// such place gets none: it is left out rather than cut by the window's
/// edge (#506) or drawn over a block it does not belong to (#507), as a
/// name that would cover another name is; its blocks still say what they
/// are.
#[cfg(test)]
fn file_name_place(
    corners: &[Pt; 4],
    width: f32,
    outlines: &[Vec<Pt>],
    sides: (f32, f32),
) -> Option<Pt> {
    file_name_place_if(corners, width, outlines, sides, |_| true)
}

/// Like `file_name_place`, also requiring `extra_free` to hold for the
/// full name box (so a file name moved off a tray's leader stays off the
/// leader and off every other name, #512).
#[cfg(test)]
fn file_name_place_if(
    corners: &[Pt; 4],
    width: f32,
    outlines: &[Vec<Pt>],
    sides: (f32, f32),
    extra_free: impl Fn(&Bounds<f32>) -> bool,
) -> Option<Pt> {
    let place = |corner: Pt| point(corner.x - width / 2.0, corner.y + 14.0 - 9.0);
    let free = |at: Pt| {
        let r = Bounds {
            origin: point(at.x, at.y + 3.0),
            size: size(width, 12.0),
        };
        let full = Bounds {
            origin: at,
            size: size(width, 18.0),
        };
        at.x >= sides.0
            && at.x + width <= sides.1
            && !outlines
                .iter()
                .any(|outline| rect_meets_outline(&r, outline))
            && extra_free(&full)
    };
    let mut order: Vec<Pt> = corners.to_vec();
    // The corner farthest left first, the lower one of two alike.
    order.sort_by(|p, q| {
        p.x.round()
            .total_cmp(&q.x.round())
            .then(q.y.total_cmp(&p.y))
    });
    let center = point(
        corners.iter().map(|p| p.x).sum::<f32>() / 4.0,
        corners.iter().map(|p| p.y).sum::<f32>() / 4.0,
    );
    // Below each corner, then a little farther out from the slab's middle
    // each time, then sideways of that.
    for step in 0..=8 {
        for corner in &order {
            let (dx, dy) = (corner.x - center.x, corner.y - center.y);
            let length = (dx * dx + dy * dy).sqrt().max(1.0);
            let out = 8.0 * step as f32;
            let nudged = point(corner.x + dx / length * out, corner.y + dy / length * out);
            for side in [0.0, -1.0, 1.0] {
                let at = place(point(nudged.x + side * (width / 2.0 + 4.0), nudged.y));
                if free(at) {
                    return Some(at);
                }
            }
        }
    }
    None
}

/// A convex 2D hull paired with its precomputed axis-aligned bounding box and
/// centroid so collision and segment-clipping checks reject non-overlapping
/// pairs in O(1) without heap allocation.
#[derive(Clone, Debug)]
pub(crate) struct BoundedHull {
    pub bounds: Bounds<f32>,
    pub hull: Vec<Pt>,
    pub center: Pt,
}

impl BoundedHull {
    pub(crate) fn of(hull: Vec<Pt>) -> Self {
        let bounds = if hull.is_empty() {
            Bounds {
                origin: point(0.0, 0.0),
                size: size(0.0, 0.0),
            }
        } else {
            bounds_of(&hull)
        };
        let center = hull_center(&hull);
        Self {
            bounds,
            hull,
            center,
        }
    }

    #[inline]
    pub(crate) fn meets_rect(&self, r: &Bounds<f32>) -> bool {
        if self.hull.len() < 3 {
            return false;
        }
        let rx0 = r.origin.x;
        let rx1 = rx0 + r.size.width;
        let ry0 = r.origin.y;
        let ry1 = ry0 + r.size.height;
        let ox0 = self.bounds.origin.x;
        let ox1 = ox0 + self.bounds.size.width;
        let oy0 = self.bounds.origin.y;
        let oy1 = oy0 + self.bounds.size.height;
        if rx1 <= ox0 + 0.01 || ox1 <= rx0 + 0.01 || ry1 <= oy0 + 0.01 || oy1 <= ry0 + 0.01 {
            return false;
        }
        rect_meets_outline_edges(rx0, rx1, ry0, ry1, &self.hull)
    }

    #[inline]
    pub(crate) fn length_inside(&self, from: Pt, to: Pt) -> f32 {
        if self.hull.len() < 3 {
            return 0.0;
        }
        let sx0 = from.x.min(to.x);
        let sx1 = from.x.max(to.x);
        let sy0 = from.y.min(to.y);
        let sy1 = from.y.max(to.y);
        let bx0 = self.bounds.origin.x;
        let bx1 = bx0 + self.bounds.size.width;
        let by0 = self.bounds.origin.y;
        let by1 = by0 + self.bounds.size.height;
        if sx1 < bx0 || sx0 > bx1 || sy1 < by0 || sy0 > by1 {
            return 0.0;
        }
        length_inside_with_center(&self.hull, self.center, from, to)
    }
}

#[inline]
fn hull_center(hull: &[Pt]) -> Pt {
    if hull.is_empty() {
        return point(0.0, 0.0);
    }
    let inv = 1.0 / hull.len() as f32;
    let mut sx = 0.0f32;
    let mut sy = 0.0f32;
    for p in hull {
        sx += p.x;
        sy += p.y;
    }
    point(sx * inv, sy * inv)
}

#[inline]
fn rect_meets_outline_edges(rx0: f32, rx1: f32, ry0: f32, ry1: f32, outline: &[Pt]) -> bool {
    let n = outline.len();
    for k in 0..n {
        let p = outline[k];
        let q = outline[(k + 1) % n];
        let ax = q.y - p.y;
        let ay = p.x - q.x;
        let (ax_lo, ax_hi) = if ax >= 0.0 {
            (rx0 * ax, rx1 * ax)
        } else {
            (rx1 * ax, rx0 * ax)
        };
        let (ay_lo, ay_hi) = if ay >= 0.0 {
            (ry0 * ay, ry1 * ay)
        } else {
            (ry1 * ay, ry0 * ay)
        };
        let a0 = ax_lo + ay_lo;
        let a1 = ax_hi + ay_hi;

        let mut b0 = f32::MAX;
        let mut b1 = f32::MIN;
        for pt in outline {
            let v = pt.x * ax + pt.y * ay;
            if v < b0 {
                b0 = v;
            }
            if v > b1 {
                b1 = v;
            }
        }
        if a1 <= b0 + 0.01 || b1 <= a0 + 0.01 {
            return false;
        }
    }
    true
}

/// Fast zero-allocation Liang-Barsky clip returning the pixel length of the
/// segment `from..to` that lies inside axis-aligned rectangle `r`.
#[inline]
pub(crate) fn rect_length_inside(r: &Bounds<f32>, from: Pt, to: Pt) -> f32 {
    let x0 = r.origin.x;
    let x1 = x0 + r.size.width;
    let y0 = r.origin.y;
    let y1 = y0 + r.size.height;
    let sx0 = from.x.min(to.x);
    let sx1 = from.x.max(to.x);
    let sy0 = from.y.min(to.y);
    let sy1 = from.y.max(to.y);
    if sx1 < x0 || sx0 > x1 || sy1 < y0 || sy0 > y1 {
        return 0.0;
    }
    let dx = to.x - from.x;
    let dy = to.y - from.y;
    let (mut t0, mut t1) = (0.0f32, 1.0f32);
    for (p, q) in [
        (-dx, from.x - x0),
        (dx, x1 - from.x),
        (-dy, from.y - y0),
        (dy, y1 - from.y),
    ] {
        if p == 0.0 {
            if q < 0.0 {
                return 0.0;
            }
        } else {
            let t = q / p;
            if p < 0.0 {
                if t > t1 {
                    return 0.0;
                }
                if t > t0 {
                    t0 = t;
                }
            } else {
                if t < t0 {
                    return 0.0;
                }
                if t < t1 {
                    t1 = t;
                }
            }
        }
    }
    (t1 - t0).max(0.0) * dx.hypot(dy)
}

/// `true` when the rectangle `r` and the convex outline `outline` share
/// more than an edge.
#[cfg(test)]
pub(crate) fn rect_meets_outline(r: &Bounds<f32>, outline: &[Pt]) -> bool {
    if outline.len() < 3 {
        return false;
    }
    let rx0 = r.origin.x;
    let rx1 = rx0 + r.size.width;
    let ry0 = r.origin.y;
    let ry1 = ry0 + r.size.height;
    let (mut ox0, mut ox1) = (f32::MAX, f32::MIN);
    let (mut oy0, mut oy1) = (f32::MAX, f32::MIN);
    for pt in outline {
        if pt.x < ox0 {
            ox0 = pt.x;
        }
        if pt.x > ox1 {
            ox1 = pt.x;
        }
        if pt.y < oy0 {
            oy0 = pt.y;
        }
        if pt.y > oy1 {
            oy1 = pt.y;
        }
    }
    if rx1 <= ox0 + 0.01 || ox1 <= rx0 + 0.01 || ry1 <= oy0 + 0.01 || oy1 <= ry0 + 0.01 {
        return false;
    }
    rect_meets_outline_edges(rx0, rx1, ry0, ry1, outline)
}

/// Bounded outlines of all blocks and all bridges separately, computed once per frame.
fn scene_bounded_hulls(
    scene: &PartsScene,
    view: &FrameView,
) -> (Vec<BoundedHull>, Vec<BoundedHull>) {
    let blocks: Vec<BoundedHull> = scene
        .grounds
        .iter()
        .flat_map(|ground| ground.slabs.iter())
        .flat_map(|slab| slab.blocks.iter())
        .map(|block| BoundedHull::of(box_outline(view, &block.area)))
        .collect();
    let bridges: Vec<BoundedHull> = scene
        .bridges
        .iter()
        .map(|bridge| BoundedHull::of(box_outline(view, &bridge.area)))
        .collect();
    (blocks, bridges)
}

fn file_name_place_bounded(
    corners: &[Pt; 4],
    width: f32,
    blocks: &[BoundedHull],
    bridges: &[BoundedHull],
    sides: (f32, f32),
) -> Option<Pt> {
    file_name_place_if_bounded(corners, width, blocks, bridges, sides, |_| true)
}

fn file_name_place_if_bounded(
    corners: &[Pt; 4],
    width: f32,
    blocks: &[BoundedHull],
    bridges: &[BoundedHull],
    sides: (f32, f32),
    extra_free: impl Fn(&Bounds<f32>) -> bool,
) -> Option<Pt> {
    let place = |corner: Pt| point(corner.x - width / 2.0, corner.y + 14.0 - 9.0);
    let free = |at: Pt| {
        let r = Bounds {
            origin: point(at.x, at.y + 3.0),
            size: size(width, 12.0),
        };
        let full = Bounds {
            origin: at,
            size: size(width, 18.0),
        };
        at.x >= sides.0
            && at.x + width <= sides.1
            && !blocks.iter().any(|h| h.meets_rect(&r))
            && !bridges.iter().any(|h| h.meets_rect(&r))
            && extra_free(&full)
    };
    let mut order = *corners;
    order.sort_by(|p, q| {
        p.x.round()
            .total_cmp(&q.x.round())
            .then(q.y.total_cmp(&p.y))
    });
    let center = point(
        (corners[0].x + corners[1].x + corners[2].x + corners[3].x) * 0.25,
        (corners[0].y + corners[1].y + corners[2].y + corners[3].y) * 0.25,
    );
    for step in 0..=8 {
        for corner in &order {
            let (dx, dy) = (corner.x - center.x, corner.y - center.y);
            let length = (dx * dx + dy * dy).sqrt().max(1.0);
            let out = 8.0 * step as f32;
            let nudged = point(corner.x + dx / length * out, corner.y + dy / length * out);
            for side in [0.0, -1.0, 1.0] {
                let at = place(point(nudged.x + side * (width / 2.0 + 4.0), nudged.y));
                if free(at) {
                    return Some(at);
                }
            }
        }
    }
    None
}

/// The outlines of every block and bridge of `scene` at rest.
#[cfg(test)]
pub(crate) fn box_outlines(scene: &PartsScene, view: &FrameView) -> Vec<Vec<Pt>> {
    let blocks = scene
        .grounds
        .iter()
        .flat_map(|ground| ground.slabs.iter())
        .flat_map(|slab| slab.blocks.iter())
        .map(|block| box_outline(view, &block.area));
    let bridges = scene
        .bridges
        .iter()
        .map(|bridge| box_outline(view, &bridge.area));
    blocks.chain(bridges).collect()
}

// ---------------------------------------------------------------------------
// The frame
// ---------------------------------------------------------------------------

/// Which side of its line a note's sentence is on, and where the line
/// ends at rest, from the dot, in pixels. From board A1.
fn note_offset(kind: NoteKind) -> (bool, Pt, f32) {
    match kind {
        NoteKind::Start => (true, point(-110.0, -31.0), NOTE_WIDTH),
        NoteKind::Bridge => (false, point(105.0, -93.0), NOTE_WIDTH),
        NoteKind::Warning => (true, point(-92.0, 183.0), WARNING_WIDTH),
        NoteKind::Match(n) if n % 2 == 0 => (true, point(-110.0, -60.0), WARNING_WIDTH),
        NoteKind::Match(_) => (false, point(105.0, -60.0), WARNING_WIDTH),
        NoteKind::Said(_) => (true, point(-92.0, 183.0), WARNING_WIDTH),
        NoteKind::Reading => (false, point(170.0, 220.0), NOTE_WIDTH),
        NoteKind::Finished => (false, point(260.0, -170.0), NOTE_WIDTH),
        NoteKind::Changed(n) if n % 2 == 0 => (true, point(-120.0, -70.0), WARNING_WIDTH),
        NoteKind::Changed(_) => (false, point(120.0, 70.0), WARNING_WIDTH),
        NoteKind::Dimmed(n) if n % 2 == 0 => (true, point(-140.0, 150.0), WARNING_WIDTH),
        NoteKind::Dimmed(_) => (false, point(140.0, 150.0), WARNING_WIDTH),
        NoteKind::Unchanged => (false, point(150.0, -90.0), NOTE_WIDTH),
        NoteKind::Shared => (false, point(150.0, 90.0), WARNING_WIDTH),
        NoteKind::Odd => (true, point(-150.0, 90.0), WARNING_WIDTH),
    }
}

/// The corners of `b`, as an outline.
fn rect_hull(b: &Bounds<f32>) -> Vec<Pt> {
    hull_of(vec![
        b.origin,
        point(b.origin.x + b.size.width, b.origin.y),
        point(b.origin.x + b.size.width, b.origin.y + b.size.height),
        point(b.origin.x, b.origin.y + b.size.height),
    ])
}

/// `true` when a note's line from `from` to `to` crosses no block,
/// bridge, tag or name. The thing its dot stands on does not count.
fn line_is_free(from: Pt, to: Pt, busy: &[Busy], names: &[Vec<Pt>]) -> bool {
    let crosses = |hull: &[Pt]| !ring_contains(hull, from) && length_inside(hull, from, to) > 0.5;
    !busy
        .iter()
        .filter(|shape| shape.no_line)
        .any(|shape| crosses(&shape.hull))
        && !names.iter().any(|hull| crosses(hull))
}

/// What a note's place pays when the line from its dot runs across a
/// block, a bridge, a tag or a name: more than any other place costs.
const LINE_BLOCKED: f32 = 1.0e6;

/// Between a building's right side and a gold note of board B6 beside it.
const NOTE_ROOM_GAP: f32 = 60.0;

/// What a note's line pays for crossing the line of another note.
const LINE_CROSSING: f32 = 400.0;

/// `true` when the segments `a`-`b` and `c`-`d` cross, not at an end.
fn segments_cross(a: Pt, b: Pt, c: Pt, d: Pt) -> bool {
    let cross = |o: Pt, p: Pt, q: Pt| (p.x - o.x) * (q.y - o.y) - (p.y - o.y) * (q.x - o.x);
    let (d1, d2) = (cross(c, d, a), cross(c, d, b));
    let (d3, d4) = (cross(a, b, c), cross(a, b, d));
    d1 * d2 < 0.0 && d3 * d4 < 0.0
}

/// How far apart, side to side, the notes of board B6 keep.
const NOTES_APART: f32 = 60.0;

/// At most this many features of board B6 get a gold note; the others
/// keep the gold edge alone, so the notes do not crowd the picture.
const CHANGED_NOTES: usize = 3;

/// Where a note's dot stands on ground `g`: on its top, as near its far
/// end as it can, where it is clear of every block, bridge and feature
/// name, so the dot reads as on the ground itself.
fn ground_dot(scene: &PartsScene, view: &FrameView, g: usize, names: &[Bounds<f32>]) -> Pt {
    let a = scene.grounds[g].area;
    // A floor of the building shows no top but the floor above's: the dot
    // stands on its right corner, half way up, so the note stands beside
    // the building, across from the floor names.
    if looks::is_building(scene) {
        return looks::floor_dot(view, &a);
    }
    let top = a.y + a.height;
    let hulls: Vec<Vec<Pt>> = scene
        .items()
        .into_iter()
        .filter(|item| matches!(item, PartsItem::Block(_) | PartsItem::Bridge(_)))
        .map(|item| {
            hull_of(
                scene
                    .area(item)
                    .corners()
                    .iter()
                    .map(|&(x, y, z)| view.at(x, y, z))
                    .collect(),
            )
        })
        .collect();
    let clear = |p: Pt| {
        let near = [
            p,
            point(p.x - 10.0, p.y),
            point(p.x + 10.0, p.y),
            point(p.x, p.y - 10.0),
            point(p.x, p.y + 10.0),
        ];
        near.iter()
            .all(|q| !hulls.iter().any(|hull| in_hull(hull, *q)))
            && !names.iter().any(|name| {
                overlaps(
                    name,
                    &Bounds {
                        origin: p,
                        size: size(0.0, 0.0),
                    },
                    8.0,
                )
            })
    };
    let steps = 24;
    for k in 1..steps {
        let z = a.z + a.depth * (1.0 - k as f32 / steps as f32);
        for share in [0.5, 0.3, 0.7, 0.15, 0.85] {
            let p = view.at(a.x + a.width * share, top, z);
            if clear(p) {
                return p;
            }
        }
    }
    view.at(a.x + a.width / 2.0, top, a.z + a.depth / 2.0)
}

/// `true` when `p` is inside the counterclockwise outline `hull`.
fn in_hull(hull: &[Pt], p: Pt) -> bool {
    if hull.len() < 3 {
        return false;
    }
    let cross = |o: Pt, a: Pt, b: Pt| (a.x - o.x) * (b.y - o.y) - (a.y - o.y) * (b.x - o.x);
    let signs: Vec<f32> = (0..hull.len())
        .map(|i| cross(hull[i], hull[(i + 1) % hull.len()], p))
        .collect();
    signs.iter().all(|s| *s >= 0.0) || signs.iter().all(|s| *s <= 0.0)
}

/// The top left of a note's sentence of `width` whose line ends at
/// `text_at`.
fn note_origin(text_at: Pt, on_left: bool, width: f32) -> Pt {
    let x = if on_left {
        text_at.x - TEXT_GAP - width
    } else {
        text_at.x + TEXT_GAP
    };
    point(x, text_at.y - NOTE_HEIGHT / 2.0)
}

/// Keeps a note's sentence inside the window: moves the end of its line
/// as little as that takes.
fn keep_inside(text_at: Pt, on_left: bool, laid: (f32, f32), room: (f32, f32)) -> Pt {
    let (width, height) = laid;
    let origin = note_origin(text_at, on_left, width);
    let max_x = (room.0 - EDGE - width).max(EDGE);
    let max_y = (room.1 - EDGE - height).max(EDGE);
    point(
        text_at.x + origin.x.clamp(EDGE, max_x) - origin.x,
        text_at.y + origin.y.clamp(EDGE, max_y) - origin.y,
    )
}

/// A shape of the picture on screen that a note's sentence should not
/// cover: a block or a bridge with its tag (`hard`), or a ground.
struct Busy {
    hull: Vec<Pt>,
    bounds: Bounds<f32>,
    center: Pt,
    hard: bool,
    /// What a note's line pays for each pixel it runs across this shape.
    line_cost: f32,
    /// A note's line never runs across it: a block, a bridge or a tag.
    no_line: bool,
}

/// The outline around points (Andrew's monotone chain), counterclockwise
/// on screen.
fn hull_of(mut points: Vec<Pt>) -> Vec<Pt> {
    points.sort_by(|a, b| a.x.total_cmp(&b.x).then(a.y.total_cmp(&b.y)));
    let cross = |o: Pt, a: Pt, b: Pt| (a.x - o.x) * (b.y - o.y) - (a.y - o.y) * (b.x - o.x);
    let mut hull: Vec<Pt> = Vec::with_capacity(points.len() + 1);
    for &p in &points {
        while hull.len() >= 2 && cross(hull[hull.len() - 2], hull[hull.len() - 1], p) <= 0.0 {
            hull.pop();
        }
        hull.push(p);
    }
    hull.pop();
    let upper_start = hull.len();
    for &p in points.iter().rev() {
        while hull.len() >= upper_start + 2
            && cross(hull[hull.len() - 2], hull[hull.len() - 1], p) <= 0.0
        {
            hull.pop();
        }
        hull.push(p);
    }
    hull.pop();
    hull
}

pub(crate) fn bounds_of(points: &[Pt]) -> Bounds<f32> {
    let (mut low, mut high) = (point(f32::MAX, f32::MAX), point(f32::MIN, f32::MIN));
    for p in points {
        low = point(low.x.min(p.x), low.y.min(p.y));
        high = point(high.x.max(p.x), high.y.max(p.y));
    }
    Bounds {
        origin: low,
        size: size(high.x - low.x, high.y - low.y),
    }
}

/// How many square pixels of `rect` the convex `hull` covers.
fn covered_area(hull: &[Pt], rect: &Bounds<f32>) -> f32 {
    if hull.len() < 3 {
        return 0.0;
    }
    let (x0, y0) = (rect.origin.x, rect.origin.y);
    let (x1, y1) = (x0 + rect.size.width, y0 + rect.size.height);
    if hull.len() <= 12 {
        let mut poly = [point(0.0, 0.0); 16];
        let mut next = [point(0.0, 0.0); 16];
        let mut plen = hull.len();
        poly[..plen].copy_from_slice(hull);
        for (across_x, way, value) in [
            (true, 1.0, x0),
            (true, -1.0, x1),
            (false, 1.0, y0),
            (false, -1.0, y1),
        ] {
            if plen == 0 {
                return 0.0;
            }
            let mut nlen = 0usize;
            for k in 0..plen {
                let a = poly[k];
                let b = poly[(k + 1) % plen];
                let da = way * (if across_x { a.x } else { a.y } - value);
                let db = way * (if across_x { b.x } else { b.y } - value);
                if da >= 0.0 {
                    next[nlen] = a;
                    nlen += 1;
                }
                if (da >= 0.0) != (db >= 0.0) {
                    let t = da / (da - db);
                    next[nlen] = point(a.x + (b.x - a.x) * t, a.y + (b.y - a.y) * t);
                    nlen += 1;
                }
            }
            poly[..nlen].copy_from_slice(&next[..nlen]);
            plen = nlen;
        }
        if plen < 3 {
            return 0.0;
        }
        let mut sum = 0.0f32;
        for k in 0..plen {
            let a = poly[k];
            let b = poly[(k + 1) % plen];
            sum += a.x * b.y - b.x * a.y;
        }
        return sum.abs() * 0.5;
    }
    let mut poly: Vec<Pt> = hull.to_vec();
    for (across_x, way, value) in [
        (true, 1.0, x0),
        (true, -1.0, x1),
        (false, 1.0, y0),
        (false, -1.0, y1),
    ] {
        let inside = |p: Pt, value: f32| way * (if across_x { p.x } else { p.y } - value);
        if poly.is_empty() {
            return 0.0;
        }
        let mut next = Vec::with_capacity(poly.len() + 2);
        for k in 0..poly.len() {
            let (a, b) = (poly[k], poly[(k + 1) % poly.len()]);
            let (da, db) = (inside(a, value), inside(b, value));
            if da >= 0.0 {
                next.push(a);
            }
            if (da >= 0.0) != (db >= 0.0) {
                let t = da / (da - db);
                next.push(point(a.x + (b.x - a.x) * t, a.y + (b.y - a.y) * t));
            }
        }
        poly = next;
    }
    if poly.len() < 3 {
        return 0.0;
    }
    (0..poly.len())
        .map(|k| {
            let (a, b) = (poly[k], poly[(k + 1) % poly.len()]);
            a.x * b.y - b.x * a.y
        })
        .sum::<f32>()
        .abs()
        / 2.0
}

#[inline]
fn length_inside_with_center(hull: &[Pt], middle: Pt, from: Pt, to: Pt) -> f32 {
    let cross = |a: Pt, b: Pt, p: Pt| (b.x - a.x) * (p.y - a.y) - (b.y - a.y) * (p.x - a.x);
    let (mut low, mut high) = (0.0f32, 1.0f32);
    let n = hull.len();
    for k in 0..n {
        let a = hull[k];
        let b = hull[(k + 1) % n];
        let side = cross(a, b, middle).signum();
        let start = side * cross(a, b, from);
        let end = side * cross(a, b, to);
        if start < 0.0 && end < 0.0 {
            return 0.0;
        }
        if start < 0.0 {
            low = low.max(start / (start - end));
        } else if end < 0.0 {
            high = high.min(start / (start - end));
        }
        if high <= low {
            return 0.0;
        }
    }
    (high - low).max(0.0) * (to.x - from.x).hypot(to.y - from.y)
}

/// How long a stretch of the line from `from` to `to` runs inside the
/// convex `hull`, in pixels.
pub(crate) fn length_inside(hull: &[Pt], from: Pt, to: Pt) -> f32 {
    if hull.len() < 3 {
        return 0.0;
    }
    let sx0 = from.x.min(to.x);
    let sx1 = from.x.max(to.x);
    let sy0 = from.y.min(to.y);
    let sy1 = from.y.max(to.y);
    let (mut hx0, mut hx1) = (f32::MAX, f32::MIN);
    let (mut hy0, mut hy1) = (f32::MAX, f32::MIN);
    let (mut cx, mut cy) = (0.0f32, 0.0f32);
    for p in hull {
        if p.x < hx0 {
            hx0 = p.x;
        }
        if p.x > hx1 {
            hx1 = p.x;
        }
        if p.y < hy0 {
            hy0 = p.y;
        }
        if p.y > hy1 {
            hy1 = p.y;
        }
        cx += p.x;
        cy += p.y;
    }
    if sx1 < hx0 || sx0 > hx1 || sy1 < hy0 || sy0 > hy1 {
        return 0.0;
    }
    let inv = 1.0 / hull.len() as f32;
    length_inside_with_center(hull, point(cx * inv, cy * inv), from, to)
}

/// How far a block's leader to the tray keeps from a name it passes.
const LEADER_CLEAR: f32 = 6.0;

fn padded_hull(b: &Bounds<f32>, clear: f32) -> Vec<Pt> {
    rect_hull(&Bounds {
        origin: point(b.origin.x - clear, b.origin.y - clear),
        size: size(b.size.width + 2.0 * clear, b.size.height + 2.0 * clear),
    })
}

fn line_meets_box(from: Pt, to: Pt, b: &Bounds<f32>, clear: f32) -> bool {
    length_inside(&padded_hull(b, clear), from, to) > 0.0
}

/// Where the leader from a chosen block's dot at `from` meets the tray's
/// top edge, at height `y` between `edge.0` and `edge.1`: straight down
/// when that line crosses none of `names` (with `LEADER_CLEAR` room),
/// else the nearest place along the edge from which it passes them all
/// (#507). `None` when no place does.
fn leader_end(from: Pt, y: f32, edge: (f32, f32), names: &[Bounds<f32>]) -> Option<Pt> {
    let straight = from.x.clamp(edge.0, edge.1);
    let hulls: Vec<Vec<Pt>> = names.iter().map(|b| padded_hull(b, LEADER_CLEAR)).collect();
    let free = |x: f32| {
        (edge.0..=edge.1).contains(&x)
            && !hulls
                .iter()
                .any(|hull| length_inside(hull, from, point(x, y)) > 0.0)
    };
    let mut step = 0.0;
    while step <= edge.1 - edge.0 {
        for x in [straight - step, straight + step] {
            if free(x) {
                return Some(point(x, y));
            }
        }
        step += 4.0;
    }
    None
}

/// Like `leader_end`, clearing every box in `must_clear` (ground names)
/// and as many in `prefer_clear` (file names) as one straight line can
/// (#512): prefers zero crossings, else the place clearing `must_clear`
/// with the fewest `prefer_clear` crossings, nearest straight down.
fn leader_end_avoiding(
    from: Pt,
    y: f32,
    edge: (f32, f32),
    must_clear: &[Bounds<f32>],
    prefer_clear: &[Bounds<f32>],
) -> Option<Pt> {
    let mut all = Vec::with_capacity(must_clear.len() + prefer_clear.len());
    all.extend_from_slice(must_clear);
    all.extend_from_slice(prefer_clear);
    if let Some(to) = leader_end(from, y, edge, &all) {
        return Some(to);
    }
    let straight = from.x.clamp(edge.0, edge.1);
    let must_hulls: Vec<Vec<Pt>> = must_clear
        .iter()
        .map(|b| padded_hull(b, LEADER_CLEAR))
        .collect();
    let prefer_hulls: Vec<Vec<Pt>> = prefer_clear
        .iter()
        .map(|b| padded_hull(b, LEADER_CLEAR))
        .collect();
    let mut best: Option<(usize, Pt)> = None;
    let mut step = 0.0;
    while step <= edge.1 - edge.0 {
        for x in [straight - step, straight + step] {
            if !(edge.0..=edge.1).contains(&x) {
                continue;
            }
            let to = point(x, y);
            if must_hulls
                .iter()
                .any(|hull| length_inside(hull, from, to) > 0.0)
            {
                continue;
            }
            let hits = prefer_hulls
                .iter()
                .filter(|hull| length_inside(hull, from, to) > 0.0)
                .count();
            if best.is_none_or(|(prev, _)| hits < prev) {
                best = Some((hits, to));
                if hits == 0 {
                    return Some(to);
                }
            }
        }
        step += 4.0;
    }
    best.map(|(_, to)| to)
}

/// The shapes of the picture at rest, as the first view puts them.
#[allow(clippy::too_many_arguments)]
fn busy_shapes(
    scene: &PartsScene,
    view: &FrameView,
    words: &PartsWords,
    measure: &dyn Measure,
    sides: (f32, f32),
    rest_names: &[Bounds<f32>],
    rest_tags: &[Option<TagPlace>],
    block_hulls: &[BoundedHull],
    bridge_hulls: &[BoundedHull],
) -> Vec<Busy> {
    let mut busy = Vec::new();
    // Each bridge's tag, where it lies at rest.
    for place in rest_tags.iter().flatten() {
        let tag = place.bounds;
        let (o, z) = (tag.origin, tag.size);
        let hull = vec![
            o,
            point(o.x + z.width, o.y),
            point(o.x + z.width, o.y + z.height),
            point(o.x, o.y + z.height),
        ];
        // A line through a tag's words reads as crossed out.
        busy.push(Busy {
            center: point(o.x + z.width * 0.5, o.y + z.height * 0.5),
            bounds: tag,
            hull,
            hard: true,
            line_cost: 60.0,
            no_line: true,
        });
    }
    // On the picture by feature, a note's line through the name of a
    // block or a file reads as crossing it out, as through a tag.
    if features::by_feature(scene) {
        let mut names = rest_names.to_vec();
        for (g, ground) in scene.grounds.iter().enumerate() {
            for (s, slab) in ground.slabs.iter().enumerate() {
                if matches!(slab.blocks.as_slice(), [only] if only.node == slab.file) || !slab.drawn
                {
                    continue;
                }
                let a = slab.area;
                let corners = [
                    view.at(a.x, a.y, a.z),
                    view.at(a.x + a.width, a.y, a.z),
                    view.at(a.x + a.width, a.y, a.z + a.depth),
                    view.at(a.x, a.y, a.z + a.depth),
                ];
                let name = &words.files[g][s];
                let width = measure.width(name, FILE_NAME_SIZE, FontWeight::NORMAL, true);
                if let Some(origin) =
                    file_name_place_bounded(&corners, width, block_hulls, bridge_hulls, sides)
                {
                    names.push(Bounds {
                        origin,
                        size: size(width, 18.0),
                    });
                }
            }
        }
        for bounds in names {
            busy.push(Busy {
                center: point(
                    bounds.origin.x + bounds.size.width * 0.5,
                    bounds.origin.y + bounds.size.height * 0.5,
                ),
                bounds,
                hull: rect_hull(&bounds),
                hard: true,
                line_cost: 400.0,
                no_line: true,
            });
        }
    }
    // On the picture by feature the grounds are full of names and lanes: a
    // note keeps off them as off a block, in the free room around them.
    let grounds_count = features::by_feature(scene);
    for h in block_hulls {
        busy.push(Busy {
            bounds: h.bounds,
            center: h.center,
            hull: h.hull.clone(),
            hard: true,
            line_cost: 12.0,
            no_line: true,
        });
    }
    for h in bridge_hulls {
        busy.push(Busy {
            bounds: h.bounds,
            center: h.center,
            hull: h.hull.clone(),
            hard: true,
            line_cost: 12.0,
            no_line: true,
        });
    }
    for ground in &scene.grounds {
        let bh = BoundedHull::of(box_outline(view, &ground.area));
        busy.push(Busy {
            bounds: bh.bounds,
            center: bh.center,
            hull: bh.hull,
            hard: grounds_count,
            line_cost: 12.0,
            no_line: false,
        });
    }
    busy
}

/// Where a note's sentence goes: near the place of board A1, but where it
/// covers as little of the picture as it can, never another note or the
/// top line, and inside the window. Near where it was in the last frame
/// (`was`), so it does not jump while the picture turns. When `cluster` is
/// provided (for warning notes), strongly prefers placing the text outside
/// the projected block cluster hull so warning copy never blends into block
/// labels behind it. Returns the end of its line and whether the sentence is
/// left of it.
#[allow(clippy::too_many_arguments)]
fn choose_note_place(
    (anchor, more): (Pt, &[Pt]),
    lines: &[(Pt, Pt)],
    preferred: (bool, Pt),
    laid: (f32, f32),
    room: (f32, f32),
    taken: &[Bounds<f32>],
    busy: &[Busy],
    cluster: Option<Bounds<f32>>,
    (was, stay, prev_on_left, orbiting): (Option<Pt>, f32, Option<bool>, bool),
    strict: bool,
) -> (Pt, bool) {
    let (width, height) = laid;
    let (preferred_left, offset) = preferred;
    let is_warning = cluster.is_some();
    let wanted = point(anchor.x + offset.x, anchor.y + offset.y);
    let mut from_pts: Vec<Pt> = Vec::with_capacity(1 + more.len());
    from_pts.push(anchor);
    from_pts.extend_from_slice(more);
    // Hoist ring_contains out of the ~150-candidate loop: it depends only on
    // the fixed anchor/more dots, never on candidate `text_at`.
    let stride = from_pts.len();
    let mut shape_contains_from = vec![false; busy.len() * stride];
    for (si, shape) in busy.iter().enumerate() {
        for (fi, &from) in from_pts.iter().enumerate() {
            let b = &shape.bounds;
            if from.x >= b.origin.x
                && from.x <= b.origin.x + b.size.width
                && from.y >= b.origin.y
                && from.y <= b.origin.y + b.size.height
                && ring_contains(&shape.hull, from)
            {
                shape_contains_from[si * stride + fi] = true;
            }
        }
    }
    let score = |text_at: Pt, on_left: bool, best_cost: f32| -> Option<f32> {
        // Freeze callout side during active 3D orbit so labels never snap
        // across blocks while rotating the scene.
        if orbiting {
            if let Some(prev) = prev_on_left {
                if on_left != prev {
                    return None;
                }
            }
        }
        let origin = note_origin(text_at, on_left, width);
        let mine = Bounds {
            origin,
            size: size(width, height),
        };
        if origin.x < EDGE
            || origin.y < EDGE
            || origin.x + width > room.0 - EDGE
            || origin.y + height > room.1 - EDGE
            || taken.iter().any(|other| overlaps(&mine, other, NOTE_PAD))
        {
            return None;
        }
        let mut cost = 0.6 * (text_at.x - wanted.x).hypot(text_at.y - wanted.y);
        if let Some(was) = was {
            cost += stay * (text_at.x - was.x).hypot(text_at.y - was.y);
        }
        if !orbiting && prev_on_left.is_some_and(|prev| prev != on_left) {
            cost += 90.0;
        }
        if cost >= best_cost {
            return None;
        }
        let padded = Bounds {
            origin: point(origin.x - NOTE_PAD, origin.y - NOTE_PAD),
            size: size(width + 2.0 * NOTE_PAD, height + 2.0 * NOTE_PAD),
        };
        if let Some(cluster_rect) = cluster {
            if overlaps(&padded, &cluster_rect, 10.0) {
                let x0 = padded.origin.x.max(cluster_rect.origin.x - 10.0);
                let y0 = padded.origin.y.max(cluster_rect.origin.y - 10.0);
                let x1 = (padded.origin.x + padded.size.width)
                    .min(cluster_rect.origin.x + cluster_rect.size.width + 10.0);
                let y1 = (padded.origin.y + padded.size.height)
                    .min(cluster_rect.origin.y + cluster_rect.size.height + 10.0);
                let overlap_area = (x1 - x0).max(0.0) * (y1 - y0).max(0.0);
                cost += overlap_area * 6.0;
                if cost >= best_cost {
                    return None;
                }
            }
        }
        // Nor across the lines of the notes placed before it.
        for &from in &from_pts {
            for &(a, b) in lines {
                if segments_cross(from, text_at, a, b) {
                    cost += LINE_CROSSING;
                }
            }
        }
        if cost >= best_cost {
            return None;
        }
        let anchor_sx0 = anchor.x.min(text_at.x);
        let anchor_sx1 = anchor.x.max(text_at.x);
        let anchor_sy0 = anchor.y.min(text_at.y);
        let anchor_sy1 = anchor.y.max(text_at.y);
        for (si, shape) in busy.iter().enumerate() {
            let sb = &shape.bounds;
            let bx0 = sb.origin.x;
            let bx1 = bx0 + sb.size.width;
            let by0 = sb.origin.y;
            let by1 = by0 + sb.size.height;
            if overlaps(&padded, sb, 0.0) {
                let area = covered_area(&shape.hull, &padded);
                cost += if shape.hard {
                    if is_warning {
                        area * 12.0
                    } else {
                        area
                    }
                } else {
                    area * 0.15
                };
            }
            // The line should not run across other blocks and bridges
            // either; it starts on its own thing. So for each line of a
            // note with more than one dot.
            let mut anchor_len: Option<f32> = None;
            if shape.hard && shape.hull.len() >= 3 {
                for (fi, &from) in from_pts.iter().enumerate() {
                    if !shape_contains_from[si * stride + fi] {
                        let (sx0, sx1, sy0, sy1) = if fi == 0 {
                            (anchor_sx0, anchor_sx1, anchor_sy0, anchor_sy1)
                        } else {
                            (
                                from.x.min(text_at.x),
                                from.x.max(text_at.x),
                                from.y.min(text_at.y),
                                from.y.max(text_at.y),
                            )
                        };
                        if sx1 >= bx0 && sx0 <= bx1 && sy1 >= by0 && sy0 <= by1 {
                            let len =
                                length_inside_with_center(&shape.hull, shape.center, from, text_at);
                            if fi == 0 {
                                anchor_len = Some(len);
                            }
                            cost += shape.line_cost * len;
                        } else if fi == 0 {
                            anchor_len = Some(0.0);
                        }
                    }
                }
            }
            // On board B6 the line from its own dot never runs across a
            // block, a bridge, a tag or a name, where any place is free;
            // warning notes also avoid running their leader over names.
            if (strict || (is_warning && shape.line_cost >= 200.0))
                && shape.no_line
                && !shape_contains_from[si * stride]
                && anchor_sx1 >= bx0
                && anchor_sx0 <= bx1
                && anchor_sy1 >= by0
                && anchor_sy0 <= by1
            {
                let len = anchor_len.unwrap_or_else(|| {
                    if shape.hull.len() >= 3 {
                        length_inside_with_center(&shape.hull, shape.center, anchor, text_at)
                    } else {
                        0.0
                    }
                });
                if len > 0.5 {
                    cost += LINE_BLOCKED;
                }
            }
            if cost >= best_cost {
                return None;
            }
        }
        Some(cost)
    };
    let mut best: Option<(f32, Pt, bool)> = None;
    let consider = |best: &mut Option<(f32, Pt, bool)>, text_at: Pt, on_left: bool| {
        let limit = best.map_or(f32::INFINITY, |(least, _, _)| least);
        if let Some(cost) = score(text_at, on_left, limit) {
            if best.is_none_or(|(least, _, _)| cost < least) {
                *best = Some((cost, text_at, on_left));
            }
        }
    };
    consider(
        &mut best,
        point(anchor.x + offset.x, anchor.y + offset.y),
        preferred_left,
    );
    for radius in [110.0, 160.0, 220.0, 290.0, 370.0] {
        for step in 0..16 {
            let angle = step as f32 / 16.0 * std::f32::consts::TAU;
            let (dx, dy) = (radius * angle.cos(), radius * 0.75 * angle.sin());
            // The sentence is on the far side of its line from the dot.
            consider(&mut best, point(anchor.x + dx, anchor.y + dy), dx < 0.0);
        }
    }
    // For warning notes, also probe clean spots directly outside the projected
    // block cluster hull (left, right, above, below) so red text sits on open canvas.
    if let Some(c) = cluster {
        let gap = 32.0;
        let left_edge = c.origin.x - gap;
        let right_edge = c.origin.x + c.size.width + gap;
        let top_edge = c.origin.y - gap - height / 2.0;
        let bottom_edge = c.origin.y + c.size.height + gap + height / 2.0;
        for &dy in &[0.0_f32, -48.0, 48.0, -96.0, 96.0] {
            consider(&mut best, point(left_edge, anchor.y + dy), true);
            consider(&mut best, point(right_edge, anchor.y + dy), false);
        }
        for &dx in &[0.0_f32, -80.0, 80.0, -160.0, 160.0] {
            let tx = anchor.x + dx;
            consider(
                &mut best,
                point(tx, top_edge),
                tx < c.origin.x + c.size.width / 2.0,
            );
            consider(
                &mut best,
                point(tx, bottom_edge),
                tx < c.origin.x + c.size.width / 2.0,
            );
        }
    }
    // Then near the best place, in finer steps, so a line can pass beside
    // a tag instead of through it.
    if let Some((_, at, on_left)) = best {
        for kx in -6..=6 {
            for ky in -2..=2 {
                let moved = point(at.x + kx as f32 * 12.0, at.y + ky as f32 * 12.0);
                consider(&mut best, moved, on_left);
            }
        }
    }
    match best {
        Some((_, text_at, on_left)) => (text_at, on_left),
        // Nowhere free: as before, moved past what it covers.
        None => (
            place_note(
                point(anchor.x + offset.x, anchor.y + offset.y),
                preferred_left,
                laid,
                room,
                taken,
            ),
            preferred_left,
        ),
    }
}

/// Moves a note's sentence into the picture and off the other text:
/// first inside the edges, then up or down past what it covers, the
/// shorter way that stays inside. Returns the moved line end.
fn place_note(
    text_at: Pt,
    on_left: bool,
    laid: (f32, f32),
    room: (f32, f32),
    taken: &[Bounds<f32>],
) -> Pt {
    let (width, height) = laid;
    let mut at = text_at;
    let clamp = |at: &mut Pt| {
        let origin = note_origin(*at, on_left, width);
        let min_x = EDGE;
        let max_x = (room.0 - EDGE - width).max(min_x);
        let min_y = EDGE;
        let max_y = (room.1 - EDGE - height).max(min_y);
        at.x += origin.x.clamp(min_x, max_x) - origin.x;
        at.y += origin.y.clamp(min_y, max_y) - origin.y;
    };
    clamp(&mut at);
    for _ in 0..8 {
        let origin = note_origin(at, on_left, width);
        let mine = Bounds {
            origin,
            size: size(width, height),
        };
        let Some(other) = taken.iter().find(|other| overlaps(&mine, other, NOTE_PAD)) else {
            break;
        };
        let down = other.origin.y + other.size.height + NOTE_PAD - origin.y;
        let up = other.origin.y - NOTE_PAD - (origin.y + height);
        let fits = |dy: f32| origin.y + dy >= EDGE && origin.y + dy + height <= room.1 - EDGE;
        let dy = match (fits(down), fits(up)) {
            (true, true) if down.abs() <= up.abs() => down,
            (true, true) | (false, true) => up,
            (true, false) => down,
            // No room above or below: beside it instead.
            (false, false) => {
                let right = other.origin.x + other.size.width + NOTE_PAD - origin.x;
                at.x += right;
                clamp(&mut at);
                continue;
            }
        };
        at.y += dy;
        clamp(&mut at);
    }
    at
}

/// The state of one box in this frame.
struct Shown {
    area: Box3,
    faces: Faces,
    alpha: f32,
    /// Pixels up on screen (a settling ground, a lit bridge).
    lift_px: f32,
}

fn box_ops(ops: &mut Vec<DrawOp>, view: &FrameView, shown: &Shown, what: Thing) {
    let Shown {
        area,
        faces,
        alpha,
        lift_px,
    } = shown;
    if *alpha <= 0.0 || area.height <= 0.0 && area.width <= 0.0 {
        return;
    }
    let faces = faded(*faces, alpha.clamp(0.0, 1.0));
    let (x0, x1) = (area.x, area.x + area.width);
    let (y0, y1) = (area.y, area.y + area.height);
    let (z0, z1) = (area.z, area.z + area.depth);
    let at = |x: f32, y: f32, z: f32| {
        let p = view.at(x, y, z);
        point(p.x, p.y - lift_px)
    };
    let side_x = if view.projection.sees_low_x() { x0 } else { x1 };
    let side_z = if view.projection.sees_low_z() { z0 } else { z1 };
    let quads = [
        (
            vec![
                at(side_x, y1, z0),
                at(side_x, y1, z1),
                at(side_x, y0, z1),
                at(side_x, y0, z0),
            ],
            faces.left,
        ),
        (
            vec![
                at(x0, y1, side_z),
                at(x1, y1, side_z),
                at(x1, y0, side_z),
                at(x0, y0, side_z),
            ],
            faces.right,
        ),
        (
            vec![
                at(x0, y1, z0),
                at(x1, y1, z0),
                at(x1, y1, z1),
                at(x0, y1, z1),
            ],
            faces.top,
        ),
    ];
    for (points, fill) in quads {
        ops.push(DrawOp::Polygon {
            points,
            fill,
            edge: Some(faces.edge),
            what,
        });
    }
}

/// The text ops of a laid out sentence with its top left at `origin`.
pub(crate) fn text_ops(
    ops: &mut Vec<DrawOp>,
    laid: &Laid,
    pieces: &[Piece],
    origin: Pt,
    alpha: impl Fn(&Placed) -> (f32, f32),
    what: Thing,
) {
    for word in &laid.words {
        let piece = &pieces[word.piece];
        let (opacity, rise) = alpha(word);
        if opacity <= 0.0 {
            continue;
        }
        ops.push(DrawOp::Text {
            text: word.text.clone(),
            at: point(
                origin.x + word.x,
                origin.y + word.row as f32 * laid.line_height + rise,
            ),
            size: piece.size,
            line_height: laid.line_height,
            color: piece.color.opacity(opacity),
            weight: piece.weight(),
            mono: piece.mono,
            halo: None,
            what,
        });
    }
}

/// Hits for the words of `pieces` that name something.
fn word_hits(hits: &mut Vec<Hit>, laid: &Laid, pieces: &[Piece], origin: Pt, group: &mut usize) {
    for (piece, bounds) in piece_boxes(laid) {
        if let Some(names) = pieces[piece].names {
            *group += 1;
            hits.push(Hit {
                target: Target::Word(names),
                area: shifted(bounds, origin),
                group: *group,
            });
        }
    }
}

/// A line under each box of the pointed run, scaled by `strength` (`0..=1`)
/// for smooth hover ease-in/out. Under Motion: Less, the full width is drawn
/// at once (`reduce_motion = true`).
fn underline_ops(
    ops: &mut Vec<DrawOp>,
    hits: &[Hit],
    pointed: Option<usize>,
    strength: f32,
    reduce_motion: bool,
    color_of: impl Fn(&Hit) -> (Hsla, f32),
    what: Thing,
) {
    let Some(group) = pointed else {
        return;
    };
    let strength = strength.clamp(0.0, 1.0);
    if strength <= 0.01 {
        return;
    }
    for hit in hits.iter().filter(|hit| hit.group == group) {
        let (color, font) = color_of(hit);
        let y = hit.area.origin.y + hit.area.size.height / 2.0 + font * 0.36 + 3.0;
        let width_scale = if reduce_motion { 1.0 } else { strength };
        ops.push(DrawOp::Rect {
            bounds: Bounds {
                origin: point(hit.area.origin.x, y),
                size: size(hit.area.size.width * width_scale, 1.5),
            },
            radius: 0.0,
            fill: color.opacity(strength),
            border: None,
            what,
        });
    }
}

/// The button row: each button, where its left edge is, and the quiet
/// words after it.
struct KeyPlace {
    plan: ButtonPlan,
    left: f32,
    /// Quiet words after the button, where they begin: on the row, or
    /// under the button when the row would not fit the window.
    tail: Vec<Piece>,
    tail_at: Pt,
}

/// Where each block's name lies on the screen when the picture is at
/// rest: the names `build_frame` draws there, a little smaller when a
/// roof is narrow.
fn rest_block_names(
    scene: &PartsScene,
    view: &FrameView,
    words: &PartsWords,
    measure: &dyn Measure,
) -> Vec<Bounds<f32>> {
    let by_feature = features::by_feature(scene);
    let mut names = Vec::new();
    for (g, ground) in scene.grounds.iter().enumerate() {
        for (s, slab) in ground.slabs.iter().enumerate() {
            for (b, block) in slab.blocks.iter().enumerate() {
                let name = &words.blocks[g][s][b];
                if name.is_empty() {
                    continue;
                }
                let width = measure.width(name, BLOCK_NAME_SIZE, FontWeight::NORMAL, true);
                let a = block.area;
                let top = slab.area.y + slab.area.height + a.height;
                let Some(roof) = looks::name_face(view, &a, top) else {
                    continue;
                };
                let (k, middle) = match name_fit(&roof, width) {
                    Some(fit) => fit,
                    None if by_feature => (MIN_NAME_SHRINK, roof_middle(&roof)),
                    None => continue,
                };
                names.push(Bounds {
                    origin: point(middle.x - width * k / 2.0, middle.y - 9.0 * k),
                    size: size(width * k, 18.0 * k),
                });
            }
        }
    }
    names
}

/// A bridge tag placed on the screen: its text (full, or shortened with
/// `…` when a long path only fits shorter) and its pill box.
#[derive(Clone)]
struct TagPlace {
    bounds: Bounds<f32>,
    text: String,
}

/// Full text of a bridge tag, then progressively shorter forms ending in
/// `…` for long paths so a wide route like `POST /password-recovery-html-content/*`
/// can fit cleanly in the gap between grounds (#512). Prefers natural
/// separator boundaries (`/`, `-`, `_`, `.`) before mid-word cuts and only
/// shortens when doing so meaningfully trims the tag (at least 3 chars).
fn tag_candidates(tag: &str) -> Vec<String> {
    let mut out = vec![tag.to_string()];
    let (head, path) = match tag.split_once(' ') {
        Some((method, rest)) => (format!("{method} "), rest),
        None => (String::new(), tag),
    };
    let chars: Vec<char> = path.chars().collect();
    const MIN_PATH: usize = 6;
    const MIN_SAVED: usize = 3;
    if chars.len() < MIN_PATH + MIN_SAVED + 1 {
        return out;
    }
    let full_len = tag.chars().count();
    let mut push_cut = |cut: usize| {
        let prefix: String = chars[..cut].iter().collect();
        let trimmed = prefix.trim_end_matches(['/', '-', '_', '.']);
        if trimmed.chars().count() < MIN_PATH {
            return;
        }
        let candidate = format!("{head}{trimmed}…");
        if candidate.chars().count() + MIN_SAVED <= full_len && !out.contains(&candidate) {
            out.push(candidate);
        }
    };
    // Natural word/segment boundaries first, longest to shortest.
    let mut boundaries: Vec<usize> = chars
        .iter()
        .enumerate()
        .filter(|&(i, ch)| matches!(ch, '/' | '-' | '_' | '.') && i >= MIN_PATH)
        .map(|(i, _)| i)
        .collect();
    boundaries.reverse();
    for cut in boundaries {
        push_cut(cut);
    }
    // Fallback steady character cuts for long unsegmented paths.
    let mut len = chars.len().saturating_sub(MIN_SAVED + 1);
    while len >= MIN_PATH {
        push_cut(len);
        len = len.saturating_sub(3);
    }
    out
}

/// Where each bridge's tag sits on the screen: clear of other tags (by
/// `TAG_GAP`), clear of all names in `avoid` (by `TAG_NAME_GAP`), and off
/// every block's outline (by `TAG_BLOCK_CLEAR`), trying the full name
/// first and shorter forms of long paths next (#512). A non-lit bridge
/// with no free place gets `None` (its full tag still shows while hovered,
/// chosen or followed).
#[allow(clippy::too_many_arguments)]
fn place_tags(
    scene: &PartsScene,
    view: &FrameView,
    words: &PartsWords,
    avoid: &[Bounds<f32>],
    sides: Option<(f32, f32)>,
    order: &[usize],
    lit: impl Fn(usize) -> bool,
    lift_of: impl Fn(usize) -> f32,
    block_hulls: &[BoundedHull],
    measure: &dyn Measure,
) -> Vec<Option<TagPlace>> {
    let island = features::by_feature(scene) && !looks::shows_part_names(scene);
    let mut placed: Vec<Option<TagPlace>> = vec![None; scene.bridges.len()];
    let mut kept: Vec<Bounds<f32>> = Vec::new();
    for &b in order {
        let bridge = &scene.bridges[b];
        let is_lit = lit(b);
        let lift = lift_of(b);
        let shares = tag_shares(scene, bridge.area);
        let texts = if is_lit {
            vec![words.tags[b].clone()]
        } else {
            tag_candidates(&words.tags[b])
        };
        let bounds_for = |width: f32, share: f32, by: Pt| {
            let (x, y, z) = bridge_point(bridge.area, share);
            let middle = view.at(x, y, z);
            Bounds {
                origin: point(
                    middle.x - width / 2.0 + by.x,
                    middle.y - lift - TAG_RISE + by.y,
                ),
                size: size(width, TAG_HEIGHT),
            }
        };
        let inside = |mine: &Bounds<f32>| {
            sides
                .is_none_or(|(lo, hi)| mine.origin.x >= lo && mine.origin.x + mine.size.width <= hi)
        };
        let free_of_tags =
            |mine: &Bounds<f32>| !kept.iter().any(|other| overlaps(mine, other, TAG_GAP));
        let free_of_names = |mine: &Bounds<f32>| {
            !avoid
                .iter()
                .any(|other| overlaps(mine, other, TAG_NAME_GAP))
        };
        let off_blocks = |mine: &Bounds<f32>| {
            let padded = Bounds {
                origin: point(
                    mine.origin.x - TAG_BLOCK_CLEAR,
                    mine.origin.y - TAG_BLOCK_CLEAR,
                ),
                size: size(
                    mine.size.width + 2.0 * TAG_BLOCK_CLEAR,
                    mine.size.height + 2.0 * TAG_BLOCK_CLEAR,
                ),
            };
            !block_hulls.iter().any(|hull| hull.meets_rect(&padded))
        };
        let offsets_for = |width: f32| -> Vec<Pt> {
            if island {
                let (row, side) = (TAG_HEIGHT + TAG_GAP, width / 2.0 + 8.0);
                vec![
                    point(0.0, 0.0),
                    point(0.0, -row),
                    point(0.0, row),
                    point(-side, 0.0),
                    point(side, 0.0),
                    point(0.0, -2.0 * row),
                    point(0.0, 2.0 * row),
                    point(-side, -row),
                    point(side, row),
                ]
            } else {
                // Keep each tag centered on its own bridge; when zoomed out
                // and blocks above crowd the usual TAG_RISE, allow sitting a
                // little closer down toward the bridge centerline.
                vec![point(0.0, 0.0), point(0.0, 8.0), point(0.0, 16.0)]
            }
        };
        let mut chosen: Option<TagPlace> = None;
        // First pass: free of tags, free of names, and off all blocks.
        for text in &texts {
            let width = measure.width(text, TAG_SIZE, FontWeight::NORMAL, true) + 18.0;
            let offsets = offsets_for(width);
            'search: for by in &offsets {
                for &share in &shares {
                    let mine = bounds_for(width, share, *by);
                    if inside(&mine)
                        && free_of_tags(&mine)
                        && free_of_names(&mine)
                        && off_blocks(&mine)
                    {
                        chosen = Some(TagPlace {
                            bounds: mine,
                            text: text.clone(),
                        });
                        break 'search;
                    }
                }
            }
            if chosen.is_some() {
                break;
            }
        }
        // On islands a bridge can be too short to sit completely off its
        // own island's blocks; allow a spot off all tags and names.
        if chosen.is_none() && island {
            for text in &texts {
                let width = measure.width(text, TAG_SIZE, FontWeight::NORMAL, true) + 18.0;
                let offsets = offsets_for(width);
                'island_search: for by in &offsets {
                    for &share in &shares {
                        let mine = bounds_for(width, share, *by);
                        if inside(&mine) && free_of_tags(&mine) && free_of_names(&mine) {
                            chosen = Some(TagPlace {
                                bounds: mine,
                                text: text.clone(),
                            });
                            break 'island_search;
                        }
                    }
                }
                if chosen.is_some() {
                    break;
                }
            }
        }
        // A hovered, chosen or followed bridge always shows its full tag,
        // picking the spot on it that covers the least.
        if chosen.is_none() && is_lit {
            let text = &words.tags[b];
            let width = measure.width(text, TAG_SIZE, FontWeight::NORMAL, true) + 18.0;
            let overlap_area = |mine: &Bounds<f32>, list: &[Bounds<f32>]| -> f32 {
                list.iter()
                    .map(|other| {
                        let w = (mine.origin.x + mine.size.width)
                            .min(other.origin.x + other.size.width)
                            - mine.origin.x.max(other.origin.x);
                        let h = (mine.origin.y + mine.size.height)
                            .min(other.origin.y + other.size.height)
                            - mine.origin.y.max(other.origin.y);
                        w.max(0.0) * h.max(0.0)
                    })
                    .sum()
            };
            let score = |mine: &Bounds<f32>| -> (u8, f32) {
                let tier = if free_of_names(mine) && off_blocks(mine) {
                    0
                } else if free_of_names(mine) {
                    1
                } else {
                    2
                };
                let area = overlap_area(mine, avoid) + overlap_area(mine, &kept);
                (tier, area)
            };
            let best = shares
                .iter()
                .map(|&share| bounds_for(width, share, point(0.0, 0.0)))
                .min_by(|a, b| {
                    let (ta, aa) = score(a);
                    let (tb, ab) = score(b);
                    ta.cmp(&tb).then_with(|| aa.total_cmp(&ab))
                })
                .unwrap_or_else(|| {
                    bounds_for(width, gap_share(scene, bridge.area), point(0.0, 0.0))
                });
            chosen = Some(TagPlace {
                bounds: best,
                text: text.clone(),
            });
        }
        if let Some(place) = chosen {
            kept.push(place.bounds);
            placed[b] = Some(place);
        }
    }
    placed
}

/// Where each bridge's tag sits when the picture is at rest.
#[allow(clippy::too_many_arguments)]
fn tag_places_at_rest_with(
    scene: &PartsScene,
    view: &FrameView,
    words: &PartsWords,
    rest_names: &[Bounds<f32>],
    avoid: &[Bounds<f32>],
    sides: Option<(f32, f32)>,
    block_hulls: &[BoundedHull],
    measure: &dyn Measure,
) -> Vec<Option<TagPlace>> {
    if scene.bridges.is_empty() {
        return Vec::new();
    }
    let mut names = rest_names.to_vec();
    names.extend_from_slice(avoid);
    let order: Vec<usize> = (0..scene.bridges.len()).collect();
    place_tags(
        scene,
        view,
        words,
        &names,
        sides,
        &order,
        |_| false,
        |_| 0.0,
        block_hulls,
        measure,
    )
}

/// Where ground `g`'s name starts on the screen: below the ground's
/// front left edge. On a picture by feature, each part's name once, below
/// the front left edge of all its strips (board B2). `None` when the
/// ground has no name of its own.
fn ground_name_at(scene: &PartsScene, view: &FrameView, g: usize) -> Option<Pt> {
    if !looks::shows_part_names(scene) {
        return None;
    }
    let a = if features::by_feature(scene) {
        features::names_side(scene, g)?
    } else {
        scene.grounds.get(g)?.area
    };
    let corners = [
        view.at(a.x, a.y, a.z),
        view.at(a.x + a.width, a.y, a.z),
        view.at(a.x + a.width, a.y, a.z + a.depth),
        view.at(a.x, a.y, a.z + a.depth),
    ];
    let leftmost = (0..4)
        .min_by(|&p, &q| corners[p].x.total_cmp(&corners[q].x))
        .unwrap_or(0);
    // Of the two edges at the leftmost corner, the one toward the viewer
    // (the lower one on screen).
    let next = [(leftmost + 1) % 4, (leftmost + 3) % 4]
        .into_iter()
        .max_by(|&p, &q| corners[p].y.total_cmp(&corners[q].y))
        .unwrap_or(0);
    let middle = point(
        (corners[leftmost].x + corners[next].x) / 2.0,
        (corners[leftmost].y + corners[next].y) / 2.0,
    );
    Some(point(middle.x - 150.0, middle.y + 25.0 - 13.0))
}

/// Places ground `g`'s label clear of every projected 3D block polygon and
/// earlier ground labels, even during 3D orbit rotation. Keeps the default
/// `ground_name_at` anchor whenever it is already collision-free; otherwise
/// pushes cleanly outward along the ground's perimeter away from block
/// centroids.
fn place_ground_name(
    scene: &PartsScene,
    view: &FrameView,
    g: usize,
    width: f32,
    block_hulls: &[BoundedHull],
    other_grounds: &[Bounds<f32>],
    room: (f32, f32),
) -> Option<Pt> {
    let preferred = ground_name_at(scene, view, g)?;
    let pad = 5.0_f32;
    let rect_at = |at: Pt| Bounds {
        origin: at,
        size: size(width, GROUND_NAME_HEIGHT),
    };
    let hits_blocks_or_grounds = |r: &Bounds<f32>| -> bool {
        let padded = Bounds {
            origin: point(r.origin.x - pad, r.origin.y - pad),
            size: size(r.size.width + 2.0 * pad, r.size.height + 2.0 * pad),
        };
        block_hulls.iter().any(|h| h.meets_rect(&padded))
            || other_grounds.iter().any(|o| overlaps(r, o, 6.0))
    };

    let pref_rect = rect_at(preferred);
    if !hits_blocks_or_grounds(&pref_rect) {
        return Some(preferred);
    }

    let is_clear = |at: Pt| -> bool {
        let r = rect_at(at);
        if r.origin.x < EDGE
            || r.origin.y < EDGE
            || r.origin.x + r.size.width > room.0 - EDGE
            || r.origin.y + r.size.height > room.1 - EDGE
        {
            return false;
        }
        !hits_blocks_or_grounds(&r)
    };

    let area = if features::by_feature(scene) {
        features::names_side(scene, g)?
    } else {
        scene.grounds.get(g)?.area
    };
    let corners = [
        view.at(area.x, area.y, area.z),
        view.at(area.x + area.width, area.y, area.z),
        view.at(area.x + area.width, area.y, area.z + area.depth),
        view.at(area.x, area.y, area.z + area.depth),
    ];
    let center = point(
        corners.iter().map(|p| p.x).sum::<f32>() * 0.25,
        corners.iter().map(|p| p.y).sum::<f32>() * 0.25,
    );

    let mut best: Option<(f32, Pt)> = None;
    let mut consider = |at: Pt, bias: f32| {
        if !is_clear(at) {
            return;
        }
        let dist = (at.x - preferred.x).hypot(at.y - preferred.y) + bias;
        if best.is_none_or(|(b, _)| dist < b) {
            best = Some((dist, at));
        }
    };

    // 1. Push outward from preferred away from ground centroid and along
    //    screen directions.
    let dir_x = preferred.x + width * 0.5 - center.x;
    let dir_y = preferred.y + GROUND_NAME_HEIGHT * 0.5 - center.y;
    let dir_len = dir_x.hypot(dir_y).max(1.0);
    let (ux, uy) = (dir_x / dir_len, dir_y / dir_len);
    for step in [16.0_f32, 32.0, 48.0, 68.0, 92.0, 120.0, 152.0, 188.0] {
        consider(point(preferred.x + ux * step, preferred.y + uy * step), 0.0);
        consider(point(preferred.x, preferred.y + step), 8.0);
        consider(point(preferred.x - step, preferred.y), 10.0);
        consider(point(preferred.x + step, preferred.y), 14.0);
        consider(point(preferred.x, preferred.y - step), 18.0);
    }

    // 2. Push outward from every perimeter edge and corner of ground `g`.
    for i in 0..4 {
        let p0 = corners[i];
        let p1 = corners[(i + 1) % 4];
        let ex = p1.x - p0.x;
        let ey = p1.y - p0.y;
        let elen = ex.hypot(ey).max(1.0);
        let mut nx = -ey / elen;
        let mut ny = ex / elen;
        let mid = point((p0.x + p1.x) * 0.5, (p0.y + p1.y) * 0.5);
        if nx * (mid.x - center.x) + ny * (mid.y - center.y) < 0.0 {
            nx = -nx;
            ny = -ny;
        }
        let edge_bias = if mid.y >= center.y { 0.0 } else { 32.0 };
        for frac in [0.25_f32, 0.5, 0.75] {
            let base = point(p0.x + ex * frac, p0.y + ey * frac);
            for dist in [18.0_f32, 34.0, 54.0, 78.0, 106.0, 140.0, 180.0] {
                let px = base.x + nx * dist;
                let py = base.y + ny * dist;
                let ax = if nx < -0.25 {
                    px - width
                } else if nx > 0.25 {
                    px
                } else {
                    px - width * 0.5
                };
                consider(point(ax, py - GROUND_NAME_HEIGHT * 0.5), edge_bias);
            }
        }
        let cx = p0.x - center.x;
        let cy = p0.y - center.y;
        let clen = cx.hypot(cy).max(1.0);
        let (cnx, cny) = (cx / clen, cy / clen);
        for dist in [22.0_f32, 42.0, 68.0, 98.0, 134.0, 174.0] {
            let px = p0.x + cnx * dist;
            let py = p0.y + cny * dist;
            let ax = if cnx < -0.2 {
                px - width
            } else if cnx > 0.2 {
                px
            } else {
                px - width * 0.5
            };
            consider(point(ax, py - GROUND_NAME_HEIGHT * 0.5), 12.0);
        }
    }

    best.map(|(_, at)| at).or(Some(preferred))
}

/// How long a call line takes to draw itself when the reader comes to its
/// stop, in seconds.
const CALL_DRAW: f32 = 0.45;

/// While a feature is walked: the call from each stop to the next, up to
/// the stop the reader is at, as a thin line on ground `g` in the quiet
/// color. Only calls between two blocks on that ground are drawn. A line
/// leaves the side of the calling block (the side the first camera sees),
/// runs along the ground beside the row of blocks and enters the side of
/// the block it calls. The newest one draws itself as the reader arrives.
fn call_line_ops(
    ops: &mut Vec<DrawOp>,
    scene: &PartsScene,
    view: &FrameView,
    following: &Following,
    g: usize,
    colors: &PartsColors,
    rm: bool,
) {
    let stops = &following.way.stops;
    let ground = scene.grounds[g].area;
    let y = ground.y + ground.height;
    let mut lane = 0;
    for n in 1..=following.stop.min(stops.len().saturating_sub(1)) {
        let (StopOn::Block(a), StopOn::Block(b)) = (stops[n - 1].on, stops[n].on) else {
            continue;
        };
        if a.ground != g || b.ground != g || a == b {
            continue;
        }
        let share = if n < following.stop || rm {
            1.0
        } else {
            crate::anim::ease_out_cubic((following.since / CALL_DRAW).clamp(0.0, 1.0))
        };
        let (from, to) = (scene.block(a).area, scene.block(b).area);
        // Calls next to each other on the ground keep a little apart.
        let x = from.x.min(to.x) - 7.0 - 5.0 * (lane % 3) as f32;
        lane += 1;
        let (from_z, to_z) = (from.z + from.depth / 2.0, to.z + to.depth / 2.0);
        let points = [
            view.at(from.x, y, from_z),
            view.at(x, y, from_z),
            view.at(x, y, to_z),
            view.at(to.x, y, to_z),
        ];
        let lengths: Vec<f32> = points
            .windows(2)
            .map(|pair| (pair[1].x - pair[0].x).hypot(pair[1].y - pair[0].y))
            .collect();
        let mut left = lengths.iter().sum::<f32>() * share;
        for (pair, length) in points.windows(2).zip(&lengths) {
            if left <= 0.0 {
                break;
            }
            let k = (left / length.max(1e-3)).min(1.0);
            ops.push(DrawOp::Line {
                from: pair[0],
                to: point(
                    pair[0].x + (pair[1].x - pair[0].x) * k,
                    pair[0].y + (pair[1].y - pair[0].y) * k,
                ),
                width: 1.5,
                color: colors.text_quiet.opacity(0.8),
                what: Thing::Call(n),
            });
            left -= length;
        }
    }
}

/// The middle of a block's top face on the screen.
fn roof_middle(roof: &[Pt; 4]) -> Pt {
    point(
        roof.iter().map(|p| p.x).sum::<f32>() / 4.0,
        roof.iter().map(|p| p.y).sum::<f32>() / 4.0,
    )
}

/// The largest share of the normal size (down to `MIN_NAME_SHRINK`) at
/// which a name `width` wide at the normal size is no wider than its
/// block's top face on the screen, with a little room at both ends, and
/// the middle of its line: the middle of the face. `None` when it is wider
/// even at the smallest size.
fn name_fit(roof: &[Pt; 4], width: f32) -> Option<(f32, Pt)> {
    let left = roof.iter().map(|p| p.x).fold(f32::MAX, f32::min);
    let right = roof.iter().map(|p| p.x).fold(f32::MIN, f32::max);
    let k = ((right - left - 2.0 * NAME_END_ROOM) / width).min(1.0);
    (k >= MIN_NAME_SHRINK - 1e-4).then(|| (k, roof_middle(roof)))
}

/// While a feature is walked, the smallest size of a block's name off the
/// way; a smaller one is left out.
const WALK_NAME_FLOOR: f32 = 10.0;

/// How far in from the window's sides a ground's or feature's name keeps
/// while a feature is walked, or the view glides to or from its stops.
const SIDE_ROOM: f32 = 8.0;

/// How much room the numbered flags need above the stops, in pixels.
const WALK_FLAG_ROOM: f32 = 48.0;
/// The free room around the stops of a walked feature, in pixels.
const WALK_MARGIN: f32 = 36.0;
/// The least room between the stops and the picture's left and right
/// edges, when their names need the view that close.
const WALK_EDGE: f32 = 4.0;
/// The largest scale the view of a walked feature takes to frame its
/// stops, when their names do not need more.
const WALK_MOST_SCALE: f32 = 2.0;

/// The view that frames the stops `range` of a walked feature (their
/// blocks and the bridges between them, with a margin and room for the
/// flags above) as large as the picture's room allows. When the names on
/// the stops would still be drawn smaller than their normal size, it
/// moves closer, as far as the stops keep inside the picture without the
/// margin. `true` when every name on them is then at least
/// `WALK_NAME_FLOOR`.
#[allow(clippy::too_many_arguments)]
fn stops_view(
    scene: &PartsScene,
    words: &PartsWords,
    way: &Way,
    range: std::ops::Range<usize>,
    active: usize,
    camera: StackCamera,
    room: (f32, f32),
    top: f32,
    measure: &dyn Measure,
) -> Option<(FrameView, bool)> {
    let stops = &way.stops[range.start.min(way.stops.len())..range.end.min(way.stops.len())];
    let plain = StackCamera {
        zoom: 1.0,
        pan_x: 0.0,
        pan_y: 0.0,
        ..camera
    };
    let view = FrameView::framed(scene, plain, room, false, Some(top))?;
    let building = looks::is_building(scene);
    let on_way = |on: StopOn| stops.iter().any(|stop| stop.on == on);
    let mut areas: Vec<Box3> = Vec::new();
    for stop in stops {
        match stop.on {
            StopOn::Block(at) => {
                areas.push(scene.block(at).area);
                if building {
                    // Keep the floor holding each framed stop cleanly above
                    // the code tray.
                    areas.push(scene.grounds[at.ground].area);
                }
            }
            StopOn::Slab(at) => areas.push(scene.slab(at).area),
            StopOn::Nowhere => {}
        }
    }
    for bridge in &scene.bridges {
        let from = bridge
            .from_block
            .is_some_and(|at| on_way(StopOn::Block(at)));
        if from && on_way(StopOn::Block(bridge.to_block)) {
            areas.push(bridge.area);
        }
    }
    let (mut low, mut high) = (point(f32::MAX, f32::MAX), point(f32::MIN, f32::MIN));
    for area in &areas {
        for (x, y, z) in area.corners() {
            let p = view.at(x, y, z);
            low = point(low.x.min(p.x), low.y.min(p.y));
            high = point(high.x.max(p.x), high.y.max(p.y));
        }
    }
    if low.x > high.x {
        return Some((view, true));
    }
    let bottom = room.1 - PICTURE_BOTTOM;
    let (seen_x, seen_y) = ((high.x - low.x).max(1.0), (high.y - low.y).max(1.0));
    // As close as the stops keep inside the picture, without the margin:
    // in a narrow window they may come near its edges, and on a tall
    // building above the code tray they shrink enough to clear the tray.
    let most_width = room.0 - 2.0 * WALK_EDGE;
    let most_height = (bottom - top - WALK_FLAG_ROOM).max(1.0);
    let most = (most_width / seen_x).min(most_height / seen_y);
    let width = room.0 - 2.0 * (PICTURE_SIDE + WALK_MARGIN);
    let height = (bottom - top - WALK_FLAG_ROOM - 2.0 * WALK_MARGIN).max(1.0);
    let framed = (width / seen_x)
        .min(height / seen_y)
        .clamp(most.min(1.0), most);
    // How close the names on the stops need it, each at its normal size:
    // on strips and islands all stops share the same roof orientation; on
    // the building the camera faces the active stop's front face, so window
    // name span is measured on `looks::name_face` for the framed stops on
    // that face.
    let active_area = building
        .then(|| match way.flag_on(active) {
            StopOn::Block(at) => Some(scene.block(at).area),
            StopOn::Slab(at) => Some(scene.slab(at).area),
            StopOn::Nowhere => None,
        })
        .flatten();
    let name_stops = if building { stops } else { &way.stops };
    let (mut names, mut floor): (f32, f32) = (1.0, 1.0);
    for stop in name_stops {
        let StopOn::Block(at) = stop.on else {
            continue;
        };
        let slab = &scene.grounds[at.ground].slabs[at.slab];
        let a = scene.block(at).area;
        if let Some(ref active_box) = active_area {
            if !looks::same_window_face(&a, active_box) {
                continue;
            }
        }
        let y = slab.area.y + slab.area.height + a.height;
        let Some(face) = looks::name_face(&view, &a, y) else {
            continue;
        };
        let span = face.iter().map(|p| p.x).fold(f32::MIN, f32::max)
            - face.iter().map(|p| p.x).fold(f32::MAX, f32::min);
        let name = &words.blocks[at.ground][at.slab][at.block];
        let width = measure.width(name, BLOCK_NAME_SIZE, FontWeight::NORMAL, true);
        names = names.max((width + 2.0 * NAME_END_ROOM) / span.max(1.0));
        let least = width * WALK_NAME_FLOOR / BLOCK_NAME_SIZE;
        floor = floor.max((least + 2.0 * NAME_END_ROOM) / span.max(1.0));
    }
    // A few small stops are not blown up past `WALK_MOST_SCALE`, unless
    // their names need it.
    let framed = framed.min((WALK_MOST_SCALE / view.scale).max(most.min(1.0)));
    let by = names.clamp(framed, most.max(framed)).min(6.0);
    let center = point((low.x + high.x) / 2.0, (low.y + high.y) / 2.0);
    let goal = point(room.0 / 2.0, (top + WALK_FLAG_ROOM + bottom) / 2.0);
    // Then the camera's own zoom and pan, around the picture's middle.
    let anchor = point(room.0 / 2.0, (top + bottom) / 2.0);
    let left = goal.x - (center.x - view.left) * by;
    let top_at = goal.y - (center.y - view.top) * by;
    let view = FrameView {
        left: anchor.x + camera.pan_x + (left - anchor.x) * camera.zoom,
        top: anchor.y + camera.pan_y + (top_at - anchor.y) * camera.zoom,
        scale: view.scale * by * camera.zoom,
        ..view
    };
    Some((view, floor <= by + 1e-3))
}

/// The view of a walked feature: it frames all the feature's stops, so
/// that what lies outside them may run out of the frame. When the window
/// is too narrow for their names, it frames the stop the reader is at and
/// the stops on either side, and glides along as the reader steps.
/// `at` is the stop, and the stop the reader came from with how far the
/// step has come (0 to 1, eased). `camera` turns and tilts the view, and
/// its zoom and pan move it from there, as on any other picture.
#[allow(clippy::too_many_arguments)]
fn walk_view(
    scene: &PartsScene,
    words: &PartsWords,
    way: &Way,
    at: (usize, Option<(usize, f32)>),
    camera: StackCamera,
    room: (f32, f32),
    top: f32,
    measure: &dyn Measure,
) -> Option<FrameView> {
    let (stop, came) = at;
    let view =
        |range, active| stops_view(scene, words, way, range, active, camera, room, top, measure);
    let (all, fits) = view(0..way.stops.len(), stop)?;
    if fits {
        return Some(all);
    }
    // The stop with the ones on either side, else with the next, else
    // with the one before, else alone.
    let near = |at_stop: usize| {
        let ranges = [
            at_stop.saturating_sub(1)..at_stop + 2,
            at_stop..at_stop + 2,
            at_stop.saturating_sub(1)..at_stop + 1,
        ];
        ranges
            .into_iter()
            .filter_map(|range| view(range, at_stop))
            .find(|(_, fits)| *fits)
            .or_else(|| view(at_stop..at_stop + 1, at_stop))
            .map(|(view, _)| view)
    };
    let here = near(stop)?;
    Some(
        match came.and_then(|(from, share)| Some((near(from)?, share))) {
            Some((from, share)) if share < 1.0 => view_between(from, here, share),
            _ => here,
        },
    )
}

/// `from` turned toward `to` (degrees) the short way round: `share` 0 is
/// `from`, 1 is `to`.
fn lerp_turn(from: f32, to: f32, share: f32) -> f32 {
    let delta = (to - from + 180.0).rem_euclid(360.0) - 180.0;
    from + delta * share
}

/// `from` on the way to `to`: `share` 0 is `from`, 1 is `to`.
fn view_between(from: FrameView, to: FrameView, share: f32) -> FrameView {
    FrameView {
        left: from.left + (to.left - from.left) * share,
        top: from.top + (to.top - from.top) * share,
        scale: from.scale + (to.scale - from.scale) * share,
        ..to
    }
}

/// How much larger the picture must be drawn for every block's name to
/// fit its roof at the smallest size: 1 when they fit already.
fn names_need(
    view: &FrameView,
    scene: &PartsScene,
    words: &PartsWords,
    measure: &dyn Measure,
) -> f32 {
    let mut need: f32 = 1.0;
    for (g, ground) in scene.grounds.iter().enumerate() {
        for (s, slab) in ground.slabs.iter().enumerate() {
            for (b, block) in slab.blocks.iter().enumerate() {
                let a = block.area;
                let y = slab.area.y + slab.area.height + a.height;
                let corners = [
                    view.at(a.x, y, a.z),
                    view.at(a.x + a.width, y, a.z),
                    view.at(a.x + a.width, y, a.z + a.depth),
                    view.at(a.x, y, a.z + a.depth),
                ];
                let xs = corners.map(|p| p.x);
                let ys = corners.map(|p| p.y);
                let roof = [
                    point(xs[0], ys[0]),
                    point(xs[1], ys[1]),
                    point(xs[2], ys[2]),
                    point(xs[3], ys[3]),
                ];
                let width = measure.width(
                    &words.blocks[g][s][b],
                    BLOCK_NAME_SIZE,
                    FontWeight::NORMAL,
                    true,
                );
                // How much larger the roof must be for the name to fit.
                let middle = roof_middle(&roof);
                let grown = |by: f32| {
                    roof.map(|p| {
                        point(
                            middle.x + (p.x - middle.x) * by,
                            middle.y + (p.y - middle.y) * by,
                        )
                    })
                };
                let mut by = 1.0;
                while name_fit(&grown(by), width).is_none() && by < 4.0 {
                    by += 0.02;
                }
                need = need.max(by);
            }
        }
    }
    need
}

/// The point at `share` (0 to 1) along a bridge's length, on its top.
fn bridge_point(a: Box3, share: f32) -> (f32, f32, f32) {
    if a.depth >= a.width {
        (a.x + a.width / 2.0, a.y + a.height, a.z + a.depth * share)
    } else {
        (a.x + a.width * share, a.y + a.height, a.z + a.depth / 2.0)
    }
}

/// Where along a bridge the gap between the grounds is: the middle of its
/// stretch that lies on no ground, else its middle.
fn gap_share(scene: &PartsScene, bridge: Box3) -> f32 {
    let free: Vec<f32> = (0..=40)
        .map(|k| k as f32 / 40.0)
        .filter(|&share| {
            let (x, _, z) = bridge_point(bridge, share);
            !scene.grounds.iter().any(|ground| {
                let a = ground.area;
                x >= a.x && x <= a.x + a.width && z >= a.z && z <= a.z + a.depth
            })
        })
        .collect();
    match (free.first(), free.last()) {
        (Some(first), Some(last)) => (first + last) / 2.0,
        _ => 0.5,
    }
}

/// The places along a bridge to try for its tag, nearest the gap between
/// the grounds first.
fn tag_shares(scene: &PartsScene, bridge: Box3) -> Vec<f32> {
    let gap = gap_share(scene, bridge);
    let mut shares: Vec<f32> = (2..=38).map(|k| k as f32 / 40.0).collect();
    shares.sort_by(|a, b| (a - gap).abs().total_cmp(&(b - gap).abs()));
    shares.insert(0, gap);
    shares
}

/// The tray of a walked step's code as it is now (`parts_tray`).
/// Where a tray comes from and goes back to.
#[derive(Clone, Copy)]
enum TrayFrom<'a> {
    Way(&'a Way),
    Block(und_core::layout_parts::BlockRef),
}

struct TrayNow<'a> {
    from: TrayFrom<'a>,
    content: parts_tray::TrayContent,
    /// The stop before's code while it crossfades into this one's.
    before: Option<parts_tray::TrayContent>,
    /// The tray's box at rest, and as drawn now (springing between steps).
    target: Bounds<f32>,
    drawn: Bounds<f32>,
    /// How strong the glass is, and the code (new and old).
    glass: f32,
    code: f32,
    old_code: f32,
    /// The room the buttons take at the tray's left end.
    buttons: f32,
    /// Seconds since following began, or since "done" when leaving.
    since: f32,
    leaving: bool,
    /// How much of its room under the picture the tray takes now, 0 to 1.
    share: f32,
    /// The room it takes under the picture at rest.
    reserve: f32,
}

impl TrayNow<'_> {
    /// The tray's shape now: its box, corner radius and glass, or `None`
    /// when it is gone. `origin` is where the drop comes from and goes
    /// back to.
    fn shape(&self, origin: Pt, rm: bool) -> Option<(Bounds<f32>, f32, f32)> {
        if rm {
            return Some((self.drawn, parts_tray::RADIUS, self.glass));
        }
        if self.leaving {
            return parts_tray::drop_out(self.target, origin, self.since)
                .map(|(shape, radius)| (shape, radius, 1.0));
        }
        if self.since < parts_tray::MORPH_IN {
            let (shape, radius) = parts_tray::drop_in(origin, self.target, self.since);
            return Some((shape, radius, 1.0));
        }
        Some((self.drawn, parts_tray::RADIUS, 1.0))
    }
}

/// Where the drop of a way's tray comes from: the middle of its bridge,
/// or the first stop on the picture of a feature's way.
fn tray_origin(from: TrayFrom, scene: &PartsScene, view: &FrameView) -> Option<Pt> {
    let way = match from {
        TrayFrom::Way(way) => way,
        TrayFrom::Block(at) => {
            let slab = scene.grounds.get(at.ground)?.slabs.get(at.slab)?;
            slab.blocks.get(at.block)?;
            return Some(flag_foot(view, &scene.block(at).area));
        }
    };
    if let Some(bridge) = way.bridge().and_then(|b| scene.bridges.get(b)) {
        let (x, y, z) = bridge_point(bridge.area, 0.5);
        return Some(view.at(x, y, z));
    }
    way.stops.iter().find_map(|stop| match stop.on {
        StopOn::Block(at) => Some(flag_foot(view, &scene.block(at).area)),
        StopOn::Slab(at) => Some(flag_foot(view, &scene.slab(at).area)),
        StopOn::Nowhere => None,
    })
}

/// How long the picture takes to glide between the whole picture and the
/// walk's, as the camera's glides.
const TRAY_GLIDE: f32 = 0.45;

#[allow(clippy::too_many_arguments, reason = "what the tray needs")]
fn tray_now<'a>(
    following: Option<&Following<'a>>,
    mode: parts_tray::TrayMode<'a>,
    key_places: &[KeyPlace],
    room: (f32, f32),
    row_top: f32,
    rm: bool,
    colors: &PartsColors,
    measure: &dyn Measure,
) -> Option<TrayNow<'a>> {
    if following.is_none() && mode.leaving.is_none() {
        return block_tray(mode, room, row_top, rm, colors, measure);
    }
    if mode.hide_walk_tray && following.is_some() {
        return None;
    }
    let (way, stop, leaving, since) = match (following, mode.leaving) {
        (Some(f), _) => (f.way, f.stop, false, mode.since_begin.unwrap_or(f32::MAX)),
        (None, Some((way, stop, since))) => (way, stop, true, since),
        (None, None) => return None,
    };
    let from = TrayFrom::Way(way);
    if stop >= way.stops.len() {
        return None;
    }
    let buttons = if leaving || key_places.is_empty() {
        parts_tray::BUTTONS_WIDTH
    } else {
        key_places.iter().map(|place| place.plan.width).sum::<f32>()
            + BUTTON_GAP * (key_places.len() - 1) as f32
    };
    let steady_buttons = if way.bridge().is_some()
        || matches!(
            way.source,
            crate::canvas::parts_follow::WaySource::Lesson(_)
                | crate::canvas::parts_follow::WaySource::Change
        ) {
        let done_row = ButtonPlan::plain(ActionKey::Back, measure).width
            + BUTTON_GAP
            + ButtonPlan::plain(ActionKey::Done, measure).width;
        buttons.max(done_row)
    } else if matches!(
        way.source,
        crate::canvas::parts_follow::WaySource::Feature(_)
    ) {
        let last_row = ButtonPlan::plain(ActionKey::Back, measure).width
            + BUTTON_GAP
            + ButtonPlan::plain(ActionKey::Next, measure).width
            + BUTTON_GAP
            + ButtonPlan::plain(ActionKey::KeepSaid, measure).width
            + BUTTON_GAP
            + ButtonPlan::plain(ActionKey::GotIt, measure).width;
        buttons.max(last_row)
    } else {
        buttons
    };
    let max_rows = parts_tray::block_rows(room);
    let content = parts_tray::stop_content(way, stop, mode.scroll, room, buttons, colors, measure);
    let (steady_w, steady_h) = parts_tray::steady_size(
        way,
        mode.sequence,
        &content,
        steady_buttons,
        max_rows,
        measure,
    );
    let target = parts_tray::tray_box(steady_w, steady_h, room);
    let reserve = steady_h + parts_tray::INSET + 16.0;
    let fade = |s: f32, len: f32| (s / len).clamp(0.0, 1.0);
    // Between steps: the tray stays steady so `<` and `>` never move out
    // from under a stationary pointer, while the code crossfades cleanly.
    let (since_step, came_from) = following.map_or((f32::MAX, None), |f| (f.since, f.came_from));
    let before = came_from
        .filter(|&prev| prev < way.stops.len() && prev != stop)
        .filter(|_| {
            since_step
                < if rm {
                    parts_tray::LESS_FADE
                } else {
                    parts_tray::CODE_FADE
                }
        })
        .map(|prev| parts_tray::stop_content(way, prev, 0, room, buttons, colors, measure));
    let drawn = target;
    let (glass, base, share) = if leaving {
        if rm {
            let k = fade(since, parts_tray::LESS_FADE);
            (1.0 - k, 1.0 - k, if k >= 1.0 { 0.0 } else { 1.0 })
        } else {
            (
                1.0,
                1.0 - fade(since, 0.12),
                1.0 - crate::anim::ease_out_cubic(fade(since, TRAY_GLIDE)),
            )
        }
    } else if rm {
        let k = fade(since, parts_tray::LESS_FADE);
        (k, k, 1.0)
    } else {
        (
            1.0,
            fade(since - parts_tray::MORPH_IN, parts_tray::CODE_IN),
            crate::anim::ease_out_cubic(fade(since, TRAY_GLIDE)),
        )
    };
    let k = if before.is_some() {
        fade(
            since_step,
            if rm {
                parts_tray::LESS_FADE
            } else {
                parts_tray::CODE_FADE
            },
        )
    } else {
        1.0
    };
    Some(TrayNow {
        from,
        content,
        target,
        drawn,
        glass,
        code: base * k,
        old_code: if before.is_some() {
            base * (1.0 - k)
        } else {
            0.0
        },
        before,
        buttons,
        since,
        leaving,
        share,
        reserve,
    })
}

/// The tray of a clicked block's code, above the key row.
fn block_tray<'a>(
    mode: parts_tray::TrayMode<'a>,
    room: (f32, f32),
    row_top: f32,
    rm: bool,
    colors: &PartsColors,
    measure: &dyn Measure,
) -> Option<TrayNow<'a>> {
    let (code, scroll, since, leaving) = mode.block?;
    let content = parts_tray::block_content(code, scroll, room, colors, measure);
    let target = parts_tray::tray_box_above(content.width, content.height, room, row_top - 10.0);
    let fade = |s: f32, len: f32| (s / len).clamp(0.0, 1.0);
    let (glass, code_alpha, share) = if leaving {
        if rm {
            let k = fade(since, parts_tray::LESS_FADE);
            (1.0 - k, 1.0 - k, if k >= 1.0 { 0.0 } else { 1.0 })
        } else {
            (
                1.0,
                1.0 - fade(since, 0.12),
                1.0 - crate::anim::ease_out_cubic(fade(since, TRAY_GLIDE)),
            )
        }
    } else if rm {
        let k = fade(since, parts_tray::LESS_FADE);
        (k, k, 1.0)
    } else {
        (
            1.0,
            fade(since - parts_tray::MORPH_IN, parts_tray::CODE_IN),
            crate::anim::ease_out_cubic(fade(since, TRAY_GLIDE)),
        )
    };
    Some(TrayNow {
        from: TrayFrom::Block(code.at),
        reserve: room.1 - target.origin.y + 16.0,
        content,
        before: None,
        target,
        drawn: target,
        glass,
        code: code_alpha,
        old_code: 0.0,
        buttons: parts_tray::NO_BUTTONS,
        since,
        leaving,
        share,
    })
}

fn key_row(
    keys: &[ActionKey],
    room: (f32, f32),
    measure: &dyn Measure,
    words_of: &dyn Fn(ActionKey) -> String,
    tail_of: &dyn Fn(ActionKey) -> Vec<Piece>,
) -> (Vec<KeyPlace>, f32) {
    let row_y = room.1 - ROW_FROM_BOTTOM;
    let tail_width = |key: ActionKey| {
        let tail = tail_of(key);
        if tail.is_empty() {
            0.0
        } else {
            lay_out(&tail, f32::MAX, KEY_WORDS_HEIGHT, measure).size().0
        }
    };
    let plans: Vec<ButtonPlan> = keys
        .iter()
        .map(|&key| ButtonPlan::new(key, words_of(key), measure))
        .collect();
    // The whole row, with the quiet words on it.
    let wide: f32 = plans
        .iter()
        .map(|plan| {
            let tail = tail_width(plan.key);
            plan.width
                + if tail > 0.0 {
                    14.0 + tail + 24.0
                } else {
                    BUTTON_GAP
                }
        })
        .sum();
    let tails_below = LEFT + wide - 24.0 > room.0 - LEFT;
    let mut x = LEFT;
    let mut places = Vec::new();
    for plan in plans {
        let left = x;
        x += plan.width;
        let tail = tail_of(plan.key);
        let tail_width = tail_width(plan.key);
        let tail_at = if tails_below {
            point(left, row_y + ROW_BELOW + 4.0)
        } else {
            point(x + 14.0, row_y - KEY_WORDS_HEIGHT / 2.0)
        };
        if tail_width > 0.0 {
            x = if tails_below {
                x.max(left + tail_width)
            } else {
                x + 14.0 + tail_width
            };
            x += 24.0;
        } else {
            x += BUTTON_GAP;
        }
        places.push(KeyPlace {
            plan,
            left,
            tail,
            tail_at,
        });
    }
    (places, row_y)
}

/// Whether an action can be done now: Back is dim only at the very first
/// stop with no previous command/request, and Next is dim only at the last
/// stop with no next command/request.
pub(crate) fn can_press(
    key: ActionKey,
    following: Option<&Following>,
    prev_request: bool,
    next_request: bool,
) -> bool {
    match (key, following) {
        (ActionKey::Back, Some(following)) => following.stop > 0 || prev_request,
        (ActionKey::Next, Some(following)) => !following.at_last() || next_request,
        _ => true,
    }
}

type FrameWidthBuckets =
    std::collections::HashMap<(u32, u16, bool), std::collections::HashMap<String, f32>>;

/// Per-frame width cache wrapping any `Measure` implementation so repeated
/// probes of the same `(text, size, weight, mono)` during `build_frame` shape
/// only once, with zero heap allocation on cache hits.
struct FrameMeasureCache<'a> {
    inner: &'a dyn Measure,
    widths: std::cell::RefCell<FrameWidthBuckets>,
}

impl<'a> FrameMeasureCache<'a> {
    fn new(inner: &'a dyn Measure) -> Self {
        Self {
            inner,
            widths: std::cell::RefCell::new(std::collections::HashMap::new()),
        }
    }
}

impl Measure for FrameMeasureCache<'_> {
    fn width(&self, text: &str, size: f32, weight: FontWeight, mono: bool) -> f32 {
        let style = (size.to_bits(), weight.0 as u16, mono);
        if let Some(w) = self
            .widths
            .borrow()
            .get(&style)
            .and_then(|bucket| bucket.get(text))
            .copied()
        {
            return w;
        }
        let w = self.inner.width(text, size, weight, mono);
        self.widths
            .borrow_mut()
            .entry(style)
            .or_default()
            .insert(text.to_string(), w);
        w
    }
}

/// Builds the whole frame.
pub fn build_frame(input: &FrameInput, measure: &dyn Measure) -> Frame {
    #[cfg(test)]
    crate::perf_counters::record_build_frame();
    let cached = FrameMeasureCache::new(measure);
    build_frame_inner(input, &cached)
}

fn build_frame_inner(input: &FrameInput, measure: &dyn Measure) -> Frame {
    let FrameInput {
        scene,
        words,
        camera,
        colors,
        size: room,
        t,
        reduce_motion: rm,
        pointer,
        press,
        follow,
        mode,
    } = *input;
    let following = mode.following;
    let bare = mode.bare;
    // While the others close up (a feature hidden, a block carried), the
    // whole picture glides from where it was: each ground, slab, block and
    // bridge from its old place. A carried block flies from where it
    // hovered. Where and how high it hovers comes from the picture it
    // glides to, so it does not jump on the way.
    let settled = match (
        mode.closing,
        mode.explained.and_then(|ex| ex.words),
        mode.edit,
    ) {
        (Some(_), Some(_), Some(edit)) if !rm && edit.carrying => {
            build_frame_inner(
                &FrameInput {
                    mode: PartsMode {
                        closing: None,
                        ..mode
                    },
                    ..*input
                },
                measure,
            )
            .carry
        }
        _ => None,
    };
    let blended = match (mode.closing, mode.explained.and_then(|ex| ex.words)) {
        (Some((old, old_explained, share)), Some(said)) if !rm && share < 1.0 => {
            let left = 1.0 - crate::anim::ease_out_cubic(share.clamp(0.0, 1.0));
            Some(blend_scene(old, old_explained, scene, said, left))
        }
        _ => None,
    };
    // Smooth look/view transition (`exact <-> by-feature`, `strips <-> islands <-> building`):
    // interpolate matching blocks, slabs, grounds, and bridges from their old
    // world boxes to their new ones while gliding the framing between views.
    let transition_blend = match mode.transition {
        Some((old_scene, _, share)) if !rm && share < 1.0 && blended.is_none() => {
            let left = (1.0 - share).clamp(0.0, 1.0);
            Some(blend_scenes_by_node(old_scene, scene, left))
        }
        _ => None,
    };
    let scene = blended
        .as_ref()
        .map(|(scene, _)| scene)
        .or_else(|| transition_blend.as_ref().map(|(scene, _)| scene))
        .unwrap_or(scene);
    let transition_matched = transition_blend.as_ref().map(|(_, matched)| matched);
    // How far each ground still is from its place, for the footprint of a
    // carried block, which moves with its ground.
    let ground_left: Vec<(f32, f32, f32)> = blended
        .as_ref()
        .map(|(_, left)| left.clone())
        .unwrap_or_else(|| vec![(0.0, 0.0, 0.0); scene.grounds.len()]);
    let mut ops: Vec<DrawOp> = Vec::new();
    let mut hits: Vec<Hit> = Vec::new();
    let mut group = 0usize;

    // The top line.
    let tab_focus = mode.tab_focus.filter(|_| !bare);
    let has_tab_focus = tab_focus.is_some();
    let found = mode
        .found
        .filter(|_| following.is_none() && !bare && !has_tab_focus);
    // While a request is followed or places are found, what is not on
    // them is dim, in one look (`parts_follow::faces_for`).
    // A feature being walked keeps the picture by feature under it.
    let walking = following.as_ref().is_some_and(|following| {
        matches!(
            following.way.source,
            crate::canvas::parts_follow::WaySource::Feature(_)
        )
    });
    let explained = mode
        .explained
        .filter(|_| (following.is_none() || walking) && found.is_none() && !bare);
    // Board C2: what the person explained is lit.
    let lights = explained
        .filter(|_| following.is_none())
        .and_then(|ex| ex.lights());
    let lights_t = mode
        .lights_since
        .map_or(t, |since| lights::LIGHTS_START + since);
    let commands = mode
        .commands
        .filter(|_| following.is_none() && found.is_none() && !bare);
    // The signs of a command-line tool stay while a command is followed:
    // its own sign lit, the others dim.
    let signed = mode.commands.filter(|_| found.is_none() && !bare);
    let followed_slab = following
        .as_ref()
        .and_then(|following| following.way.bridge())
        .and_then(|b| scene.bridges.get(b))
        .map(|bridge| bridge.from_slab.slab);
    // While a block's code is in the tray the picture is smaller too: its
    // signs keep apart the same way, the block's own sign lit.
    let code_shows = mode.tray.block.is_some_and(|(_, _, _, closing)| !closing);
    let coded_slab = mode
        .tray
        .block
        .filter(|(code, _, _, closing)| !closing && code.at.ground == 0)
        .map(|(code, _, _, _)| code.at.slab);
    let lit_slab = followed_slab.or(coded_slab);
    let pending_screen = mode
        .pending_screen
        .filter(|_| !bare && following.is_none() && found.is_none() && mode.run.is_none());
    let candidate_picker = mode.candidate_picker.filter(|_| {
        !bare
            && following.is_none()
            && found.is_none()
            && mode.run.is_none()
            && pending_screen.is_none()
    });
    let dims = following.is_some()
        || found.is_some()
        || pending_screen.is_some()
        || candidate_picker.is_some()
        || explained.is_some_and(|ex| ex.progress != Progress::Shown);
    let run = mode.run.filter(|_| following.is_none() && found.is_none());
    let run_top_line = run.and_then(|run| run.top_line_pieces(colors, LINE_SIZE));
    let screens_allowed = !bare
        && found.is_none()
        && mode.run.is_none()
        && lights.is_none()
        && candidate_picker.is_none()
        && explained.is_none_or(|ex| ex.progress == Progress::Shown);
    let active_screens = if screens_allowed && !mode.screens.is_empty() {
        crate::canvas::screens::active_screens(scene, mode.screens)
    } else {
        Vec::new()
    };
    let emphasized_screen_ids: Vec<i64> = if active_screens.is_empty() {
        Vec::new()
    } else if let Some(following) = &following {
        active_screens
            .iter()
            .filter(|(_, at)| {
                following.way.stops.iter().any(|stop| match stop.on {
                    StopOn::Block(b) => b == *at,
                    StopOn::Slab(s) => s.ground == at.ground && s.slab == at.slab,
                    StopOn::Nowhere => false,
                })
            })
            .map(|(s, _)| s.id)
            .collect()
    } else if let Some(focus) = tab_focus {
        use crate::canvas::parts::{CatchUpFocus, FocusTarget, TabFocus};
        let matches_target = |target: FocusTarget, at: BlockRef| match target {
            FocusTarget::Block(b) => b == at,
            FocusTarget::Slab(s) => s.ground == at.ground && s.slab == at.slab,
            FocusTarget::Ground(g) => g == at.ground,
        };
        active_screens
            .iter()
            .filter(|(_, at)| match focus {
                TabFocus::Story(story) => {
                    story.blocks.contains(at)
                        || story
                            .slabs
                            .iter()
                            .any(|s| s.ground == at.ground && s.slab == at.slab)
                        || story.grounds.contains(&at.ground)
                }
                TabFocus::Quiz(quiz) | TabFocus::CatchUp(CatchUpFocus::Question(quiz)) => {
                    quiz.subject.is_some_and(|t| matches_target(t, *at))
                        || quiz.choices.iter().any(|c| matches_target(c.target, *at))
                }
                TabFocus::Changes(changes) => {
                    changes.marks.iter().any(|m| matches_target(m.target, *at))
                }
                TabFocus::CatchUp(CatchUpFocus::Stop { target }) => {
                    target.is_some_and(|t| matches_target(t, *at))
                }
                TabFocus::CatchUp(CatchUpFocus::End {
                    known_blocks,
                    known_slabs,
                    known_grounds,
                }) => {
                    known_blocks.contains(at)
                        || known_slabs
                            .iter()
                            .any(|s| s.ground == at.ground && s.slab == at.slab)
                        || known_grounds.contains(&at.ground)
                }
            })
            .map(|(s, _)| s.id)
            .collect()
    } else {
        Vec::new()
    };
    let mut title_size = LINE_SIZE;
    let mut title_height = LINE_HEIGHT;
    let mut title_width = LINE_WIDTH.min(room.0 - 2.0 * LEFT);
    let line_pieces = match &following {
        _ if bare || has_tab_focus => Vec::new(),
        // A failed run says why (in the agent's red), and a file-lesson
        // offer/working run names the file in monospace.
        None if run_top_line.is_some() => run_top_line.clone().unwrap(),
        None if pending_screen.is_some() => {
            vec![Piece::plain(
                crate::canvas::screens::PENDING_HEADLINE,
                colors.text,
                LINE_SIZE,
            )]
        }
        None if candidate_picker.is_some() => {
            vec![Piece::plain(
                crate::canvas::screens::CANDIDATES_HEADLINE,
                colors.text,
                LINE_SIZE,
            )]
        }
        None if active_screens
            .iter()
            .any(|(s, _)| s.kind == und_core::screens::ArtifactKind::UiScreen) =>
        {
            vec![Piece::plain(
                crate::canvas::screens::HEADLINE,
                colors.text,
                LINE_SIZE,
            )]
        }
        None if explained.is_some() => {
            features::top_line_pieces(&explained.unwrap(), &words.project, colors, LINE_SIZE)
        }
        None if commands.is_some() => {
            crate::canvas::parts_commands::top_line_pieces(&words.project, colors, LINE_SIZE)
        }
        None if found.is_some() => {
            crate::canvas::parts_found::top_line_pieces(found.unwrap(), colors, LINE_SIZE)
        }
        // While a way is followed, the step's sentence is the title; its
        // code is in the tray at the bottom (`parts_tray`).
        Some(following) => {
            let pieces =
                crate::canvas::parts_follow::sentence(following.way, following.stop, colors);
            let chars = following
                .way
                .stops
                .get(following.stop)
                .and_then(|stop| stop.said.as_deref())
                .map_or_else(
                    || {
                        pieces
                            .iter()
                            .map(|piece| piece.text.chars().count())
                            .sum::<usize>()
                            + pieces.len().saturating_sub(1)
                    },
                    |said| said.chars().count(),
                );
            if chars > LONG_LINE_CHARS {
                title_size = LONG_LINE_SIZE;
                title_height = LONG_LINE_HEIGHT;
                title_width = LONG_LINE_WIDTH.min(room.0 - 2.0 * LEFT);
            }
            pieces
                .into_iter()
                .map(|piece| piece.sized(title_size))
                .collect()
        }
        None => top_line_pieces(words, scene, colors, mode.general),
    };
    let line = lay_out(&line_pieces, title_width, title_height, measure);
    let line_origin = point(LEFT, LINE_TOP);
    word_hits(&mut hits, &line, &line_pieces, line_origin, &mut group);
    let (mut line_w, mut line_h) = line.size();
    // Under the headline, the features whose code is gone. Who wrote
    // the words shows on hover (`wrote_hint`).
    let mark = explained
        .filter(|_| following.is_none() && !has_tab_focus)
        .and_then(|ex| features::gone_pieces(&ex, colors));
    // While a project explain, continue, or update run is working (not a
    // recipe, file lesson, or git change run): quiet reassurance under the
    // headline that progress saves as it goes (issue #598).
    let running_saved_mark = (!has_tab_focus
        && following.is_none()
        && found.is_none()
        && matches!(
            mode.run,
            Some(RunRow::Working {
                target: RunTarget::Project,
                ..
            })
        ))
    .then(|| features::running_saved_pieces(colors));
    // After a stopped explain run with features still missing ways: a short
    // plain lowercase notice under the headline (issue #427, #598).
    let stopped_mark = explained
        .filter(|ex| {
            !has_tab_focus
                && ex.progress == Progress::Shown
                && following.is_none()
                && found.is_none()
                && !mode.foreign
                && mode.run.is_none()
        })
        .and_then(|ex| {
            let shown = ex.words.map_or(0, |words| {
                words
                    .explained
                    .features
                    .iter()
                    .filter(|f| !f.hidden && !f.gone)
                    .count()
            });
            let done = shown.saturating_sub(mode.stopped_missing);
            features::stopped_pieces(done, mode.stopped_missing, colors)
        });
    // Right after an explain, continue, or update run finishes cleanly: quiet
    // confirmation under the headline (issue #598).
    let just_saved_mark = explained
        .filter(|ex| {
            !has_tab_focus
                && mode.just_saved
                && ex.progress == Progress::Shown
                && following.is_none()
                && found.is_none()
                && !mode.foreign
                && mode.run.is_none()
        })
        .map(|_| features::just_saved_pieces(colors));
    // Under an agent's sentence for a step: collapse per-step warnings/notes
    // into a compact clickable pill so they never push the walkthrough layout
    // down on every step; clicking expands the full warning/note lines.
    let walk_warning_pill: Option<(String, bool, Bounds<f32>)> =
        following.as_ref().and_then(|following| {
            let stop = following.way.stops.get(following.stop)?;
            if stop.notes.is_empty() {
                return None;
            }
            let warn_count = stop
                .notes
                .iter()
                .filter(|n| n.kind == und_core::explain::NoteKind::Warning)
                .count();
            let has_warning = warn_count > 0;
            let total = stop.notes.len();
            let label = if mode.walk_warning_expanded {
                if has_warning {
                    "Hide warning".to_string()
                } else {
                    "Hide note".to_string()
                }
            } else if has_warning {
                if warn_count == 1 {
                    "1 warning".to_string()
                } else {
                    format!("{warn_count} warnings")
                }
            } else if total == 1 {
                "1 note".to_string()
            } else {
                format!("{total} notes")
            };
            let pill_h = 24.0_f32;
            let text_w = measure.width(&label, 12.0, FontWeight::MEDIUM, false);
            let pill_w = text_w + 22.0;
            let pill_y = line_origin.y + line_h + 6.0;
            let bounds = Bounds {
                origin: point(LEFT, pill_y),
                size: size(pill_w, pill_h),
            };
            Some((label, has_warning, bounds))
        });
    if let Some((_, _, pill_bounds)) = &walk_warning_pill {
        line_w = line_w.max(pill_bounds.size.width);
        line_h += 6.0 + pill_bounds.size.height;
        hits.push(Hit {
            target: Target::WalkWarningPill,
            area: *pill_bounds,
            group: 0,
        });
    }
    let said_mark = following.as_ref().and_then(|following| {
        let stop = following.way.stops.get(following.stop)?;
        let changed = mode
            .walk_changed
            .map(|said| Piece::plain(said, colors.text_quiet, NOTE_SIZE));
        let expanded_notes = mode.walk_warning_expanded.then_some(stop.notes.as_slice());
        let pieces: Vec<Piece> = changed
            .into_iter()
            .chain(expanded_notes.into_iter().flatten().map(|note| {
                let color = match note.kind {
                    und_core::explain::NoteKind::Warning => colors.claim,
                    und_core::explain::NoteKind::Fact => colors.text_quiet,
                };
                Piece::plain(&note.text, color, NOTE_SIZE)
            }))
            .enumerate()
            .map(|(n, piece)| if n > 0 { piece.on_new_row() } else { piece })
            .collect();
        (!pieces.is_empty()).then_some(pieces)
    });
    // A map someone else made: one sentence says so (`trust::FOREIGN_MAP`),
    // and the row offers to start fresh.
    let foreign = !has_tab_focus
        && mode.foreign
        && following.is_none()
        && found.is_none()
        && mode.run.is_none();
    let foreign_note = foreign.then(|| {
        let said = match mode.from_folder {
            Some(folder) => und_core::trust::from_elsewhere(folder),
            None => und_core::trust::FOREIGN_MAP.to_string(),
        };
        vec![Piece::plain(&said, colors.warning, NOTE_SIZE)]
    });
    let mark = mark
        .or(running_saved_mark)
        .or(stopped_mark)
        .or(just_saved_mark)
        .or(said_mark)
        .or_else(|| {
            let left_out = commands.and_then(|said| said.left_out_pieces(colors, NOTE_SIZE));
            match (foreign_note, left_out) {
                (Some(mut note), Some(left_out)) => {
                    note.extend(left_out.into_iter().enumerate().map(|(n, piece)| {
                        if n == 0 {
                            piece.on_new_row()
                        } else {
                            piece
                        }
                    }));
                    Some(note)
                }
                (note, left_out) => note.or(left_out),
            }
        })
        .map(|pieces| {
            let laid = lay_out(&pieces, title_width, MARK_HEIGHT, measure);
            let origin = point(LEFT, line_origin.y + line_h + 4.0);
            (pieces, laid, origin)
        });
    if let Some((_, laid, _)) = &mark {
        let (mark_w, mark_h) = laid.size();
        line_w = line_w.max(mark_w);
        line_h += 4.0 + mark_h;
    } else if explained.is_some_and(|ex| ex.words.is_some() && ex.progress == Progress::Shown)
        && following.is_none()
    {
        // The row where "Claude Code wrote this" stood stays free, so
        // the picture keeps its place and its notes their room.
        line_h += 4.0 + MARK_HEIGHT;
    }
    // Under it, the feature the person just hid, and what the picture by
    // feature leaves out, in sentences.
    let hid = mode
        .hid
        .map(|name| Piece::plain(&format!("you hid {name}."), colors.text_quiet, NOTE_SIZE));
    let left_out = explained
        .filter(|_| following.is_none() && !bare && !has_tab_focus)
        .and_then(|_| {
            let more = looks::left_out_pieces(scene, colors, NOTE_SIZE).unwrap_or_default();
            let after_hid = hid.is_some();
            let pieces: Vec<Piece> = hid
                .into_iter()
                .chain(more.into_iter().enumerate().map(|(n, piece)| {
                    if n == 0 && after_hid {
                        piece.on_new_row()
                    } else {
                        piece
                    }
                }))
                .collect();
            (!pieces.is_empty()).then_some(pieces)
        })
        .map(|pieces| {
            let laid = lay_out(&pieces, title_width, MARK_HEIGHT, measure);
            let origin = point(LEFT, line_origin.y + line_h + 4.0);
            (pieces, laid, origin)
        });
    if let Some((_, laid, _)) = &left_out {
        line_h += 4.0 + laid.size().1;
    }
    // At the last stop of a feature's walk: the framed clickable input box.
    let walk_explain = mode
        .walk_explain
        .filter(|_| walking && following.as_ref().is_some_and(|f| f.at_last()) && !bare)
        .map(|explain| {
            let origin = point(LEFT, line_origin.y + line_h + WALK_EXPLAIN_GAP);
            let box_bounds = walk_explain_box_bounds(origin, LINE_WIDTH.min(room.0 - 2.0 * LEFT));
            hits.push(Hit {
                target: Target::WalkExplainInput,
                area: box_bounds,
                group: 0,
            });
            line_h += WALK_EXPLAIN_GAP + walk_explain_height(explain);
            (explain, origin)
        });
    let line_bounds = Bounds {
        origin: line_origin,
        size: size(line_w, line_h),
    };
    // Board B6 shows the features as they are, not dim.
    let dims = dims && explained.is_none_or(|ex| ex.out_of_date().is_none());

    // The key row.
    let selected_screen = match mode.selected {
        Some(Target::Screen(id))
            if !foreign
                && pending_screen.is_none()
                && candidate_picker.is_none()
                && active_screens.iter().any(|(screen, _)| screen.id == id) =>
        {
            Some(id)
        }
        _ => None,
    };
    let mut keys = Vec::new();
    match (&following, mode.selected) {
        (None, _) if pending_screen.is_some() => {
            keys.extend([ActionKey::KeepScreen, ActionKey::CancelScreen]);
        }
        (None, _) if candidate_picker.is_some() => {
            keys.extend([
                ActionKey::PickScreenCandidate,
                ActionKey::ChooseScreenFile,
                ActionKey::CancelScreen,
            ]);
        }
        (None, _) if selected_screen.is_some() => {
            let can_remove = selected_screen.is_some_and(|id| {
                active_screens
                    .iter()
                    .any(|(screen, _)| screen.id == id && screen.can_remove())
            });
            if can_remove {
                keys.push(ActionKey::RemoveScreen);
            }
        }
        (None, _) if run.is_some() => keys.extend_from_slice(run.unwrap().keys()),
        (None, _) if found.is_some() => {
            let pin = if found.is_some_and(|found| found.pinned) {
                ActionKey::Unpin
            } else {
                ActionKey::Pin
            };
            keys.extend([ActionKey::OpenFound, pin]);
        }
        (Some(following), _) if walking => {
            keys.extend([ActionKey::Back, ActionKey::Next]);
            if following.at_last() {
                keys.push(ActionKey::KeepSaid);
            }
            keys.push(ActionKey::GotIt);
        }
        (None, _) if commands.is_some() => {
            // Only when a command can be followed: else the button would
            // do nothing.
            if mode.can_follow {
                keys.push(ActionKey::FollowCommand);
            }
            if commands.is_some_and(|said| said.left_out > 0) {
                keys.push(ActionKey::OtherCommands);
            }
        }
        (None, _) if explained.is_some_and(|ex| ex.out_of_date().is_some()) => {
            keys.extend([ActionKey::Update, ActionKey::Later]);
        }
        (None, _) if lights.is_some() => {
            let lights = lights.expect("lights are on");
            if lights.next.is_some() {
                keys.push(ActionKey::LightUp);
            }
            if !lights.said.is_empty() {
                keys.push(ActionKey::CopySaid);
            }
            keys.push(ActionKey::HideLights);
        }
        (None, _) if explained.is_some() => {
            if mode.can_continue && mode.edit.is_none() && !foreign {
                keys.push(ActionKey::Continue);
            }
            if mode.walk.is_some() && mode.edit.is_none() {
                keys.push(ActionKey::Walk);
            }
            // Right after a feature was hidden: a way to show it again.
            if mode.hid.is_some() {
                keys.push(ActionKey::ShowAgain);
            }
            // A project laid out as areas has no exact picture to show.
            if looks::shows_exact_key(scene, mode.can_follow) {
                keys.push(ActionKey::Exact);
            }
            if mode.edit.is_none() && !foreign {
                keys.push(ActionKey::MakeYours);
            }
            if mode.edit.is_none() {
                if mode.has_lit {
                    keys.push(ActionKey::Lights);
                }
                if !foreign {
                    keys.push(ActionKey::AddScreen);
                }
            }
        }
        (Some(following), _) if following.at_last() && !mode.next_request => {
            keys.extend([ActionKey::Back, ActionKey::Done]);
        }
        (Some(_), _) => keys.extend([ActionKey::Back, ActionKey::Next]),
        // Once a block's code shows, "Show code" has nothing left to do
        // for that block: its row offers nothing.
        (None, Some(Target::Block(block)))
            if mode
                .tray
                .block
                .is_some_and(|(code, _, _, closing)| code.at == block && !closing) => {}
        (None, Some(Target::Block(_))) => keys.push(ActionKey::Open),
        (None, Some(Target::Bridge(_))) if mode.can_follow => keys.push(ActionKey::FollowThis),
        (None, _) if mode.can_follow => keys.push(ActionKey::Main),
        (None, _) => {}
    }
    if (mode.exact_back || mode.offer_back)
        && following.is_none()
        && found.is_none()
        && explained.is_none()
        && run.is_none()
        && pending_screen.is_none()
        && candidate_picker.is_none()
        && selected_screen.is_none()
    {
        keys.push(ActionKey::ByFeature);
    }
    if following.is_none()
        && found.is_none()
        && explained.is_none()
        && commands.is_none()
        && run.is_none()
        && pending_screen.is_none()
        && candidate_picker.is_none()
        && selected_screen.is_none()
    {
        keys.push(ActionKey::Quiz);
    }
    if !foreign
        && following.is_none()
        && found.is_none()
        && explained.is_none()
        && run.is_none()
        && lights.is_none()
        && pending_screen.is_none()
        && candidate_picker.is_none()
        && selected_screen.is_none()
        && mode.selected.is_none()
    {
        keys.push(ActionKey::AddScreen);
    }
    if foreign && mode.fresh_asked {
        // The yes stands alone, so it is not pressed by habit.
        keys.clear();
        keys.extend([ActionKey::SureFresh, ActionKey::KeepMap]);
    } else if foreign {
        keys.push(ActionKey::StartFresh);
    }
    if let Some(key) = mode.file_key {
        if following.is_none()
            && found.is_none()
            && run.is_none()
            && !foreign
            && !bare
            && !has_tab_focus
            && code_shows
        {
            keys.insert(0, key);
        }
    }
    if bare || has_tab_focus {
        keys.clear();
    }
    let next_light = lights.and_then(|lights| lights.next.as_ref());
    // What acts on a chosen block or bridge stands beside it, not in the
    // row: a block's code, pinning it for an agent while places are
    // found, and following a bridge's request (beside its label).
    let aside_on: Option<Target> = if following.is_some() || bare || has_tab_focus {
        None
    } else if let Some(found) = found {
        found.chosen_place().and_then(|place| match place.on {
            StopOn::Block(at) => Some(Target::Block(at)),
            _ => None,
        })
    } else if explained.is_none() && commands.is_none() {
        match mode.selected {
            Some(target @ Target::Block(_)) => Some(target),
            Some(target @ Target::Bridge(_)) if mode.can_follow => Some(target),
            _ => None,
        }
    } else {
        None
    };
    let mut aside: Vec<ActionKey> = Vec::new();
    if aside_on.is_some() {
        let beside = |key: &ActionKey| {
            matches!(
                key,
                ActionKey::Open
                    | ActionKey::OpenFound
                    | ActionKey::Pin
                    | ActionKey::Unpin
                    | ActionKey::FollowThis
            )
        };
        aside = keys.iter().copied().filter(beside).collect();
        keys.retain(|key| !beside(key));
    }
    // While a way is followed the buttons stand in the tray, back left of
    // the rest.
    if following.is_some() {
        if let Some(at) = keys.iter().position(|&key| key == ActionKey::Back) {
            let back = keys.remove(at);
            keys.insert(0, back);
        }
    }
    // An action that cannot be done now keeps its button, dimmed.
    let mut cannot: Vec<ActionKey> = keys
        .iter()
        .copied()
        .filter(|&key| {
            !can_press(
                key,
                following.as_ref(),
                mode.prev_request,
                mode.next_request,
            )
        })
        .collect();
    if let Some(edit) = mode.edit {
        if mode.walkless_grounds.contains(&edit.ground) && !cannot.contains(&ActionKey::WalkThis) {
            cannot.push(ActionKey::WalkThis);
        }
        if edit.carrying && mode.carry_at_origin && !cannot.contains(&ActionKey::PutHere) {
            cannot.push(ActionKey::PutHere);
        }
    }
    let words_of = |key: ActionKey| match key {
        ActionKey::LightUp if next_light.is_some() => next_light
            .map(|(name, _)| format!("Light up {name}"))
            .unwrap_or_default(),
        ActionKey::StartFresh if mode.from_folder.is_some() => "Start fresh here".to_string(),
        ActionKey::OtherCommands if commands.is_some() => {
            commands.map(CommandWords::next_words).unwrap_or_default()
        }
        _ => key.words().to_string(),
    };
    let tail_of = |key: ActionKey| match (run, key, explained.and_then(|ex| ex.out_of_date())) {
        (Some(run), ..) => run.tail(key, colors),
        (None, ActionKey::Update, Some(out)) => features::update_tail(out, colors, KEY_WORDS_SIZE),
        (None, ActionKey::LightUp, _) => next_light
            .map(|(_, minutes)| lights::light_up_tail(*minutes, colors, KEY_WORDS_SIZE))
            .unwrap_or_default(),
        _ => Vec::new(),
    };
    let (mut key_places, mut row_y) = key_row(&keys, room, measure, &words_of, &tail_of);
    // The tray of the step's code (`parts_tray`): while a way is followed,
    // and on its way back after "done".
    let tray = tray_now(
        following.as_ref(),
        mode.tray,
        &key_places,
        room,
        row_y - ROW_ABOVE,
        rm,
        colors,
        measure,
    );
    if let Some(tray) = &tray {
        if following.is_some() {
            let places = parts_tray::places(tray.drawn, tray.buttons);
            let mut x = places.buttons_left;
            for place in &mut key_places {
                place.left = x;
                x += place.plan.width + BUTTON_GAP;
            }
            row_y = places.row;
        }
    }
    for place in &key_places {
        hits.push(place.plan.hit(place.left, row_y));
    }
    if let Some(tray) = &tray {
        if !tray.leaving && tray.code > 0.5 {
            if let Some(open_box) =
                parts_tray::open_file_bounds(tray.drawn, tray.buttons, &tray.content, measure)
            {
                hits.push(Hit {
                    target: Target::TrayOpenFile,
                    area: open_box,
                    group: 0,
                });
            }
        }
    }
    // Plain warning sentence next to the action row when a screenshot was refused (#275, #285).
    let screen_warning_plan = mode
        .screen_warning
        .filter(|text| !text.is_empty() && !bare && following.is_none())
        .map(|text| {
            let pieces = vec![Piece::plain(text, colors.warning, NOTE_SIZE)];
            let row_end = key_places
                .last()
                .map_or(LEFT, |p| p.left + p.plan.width + 18.0);
            let avail = room.0 - LEFT - row_end;
            if avail >= 220.0 {
                let laid = lay_out(&pieces, avail, NOTE_HEIGHT, measure);
                let (w, h) = laid.size();
                let y = (row_y - h / 2.0)
                    .min(room.1 - h - 8.0)
                    .max(line_origin.y + line_h + 12.0);
                let bounds = Bounds {
                    origin: point(row_end, y),
                    size: size(w, h),
                };
                (pieces, laid, bounds)
            } else {
                let max_w = (room.0 - 2.0 * LEFT).max(160.0);
                let laid = lay_out(&pieces, max_w, NOTE_HEIGHT, measure);
                let (w, h) = laid.size();
                let y = (row_y - ROW_ABOVE - h - 6.0).max(line_origin.y + line_h + 12.0);
                let bounds = Bounds {
                    origin: point(LEFT, y),
                    size: size(w, h),
                };
                (pieces, laid, bounds)
            }
        });
    // The buttons' own room, and above them the key a pointed one shows;
    // while a way is followed, the tray.
    let mut row_bounds = match &tray {
        Some(tray) => tray.drawn,
        None => Bounds {
            origin: point(0.0, row_y - ROW_ABOVE),
            size: size(room.0, room.1 - (row_y - ROW_ABOVE)),
        },
    };
    if let Some((_, _, wb)) = &screen_warning_plan {
        let top = row_bounds.origin.y.min(wb.origin.y - 4.0);
        row_bounds = Bounds {
            origin: point(0.0, top),
            size: size(room.0, (room.1 - top).max(0.0)),
        };
    }

    // Board C2: the paragraph to say out loud, in a column at the right;
    // the picture keeps to the left of it.
    let said = lights.filter(|lights| !lights.said.is_empty()).map(|view| {
        let (x, width, size) = lights::said_column(room.0);
        let pieces = lights::said_pieces(view, colors, size);
        let laid = lay_out(&pieces, width, size * lights::SAID_LINE, measure);
        (pieces, laid, x)
    });
    let picker_shift = candidate_picker
        .map(|picker| crate::canvas::screens::candidate_picture_shift(picker, room, measure))
        .unwrap_or(0.0);
    let fit_width = mode
        .fit_width
        .or((picker_shift > 0.0).then(|| (room.0 - picker_shift).max(120.0)))
        .or(said.as_ref().map(|(_, _, x)| x - SAID_GAP));
    // A file name keeps `NAME_EDGE` from the window's sides, as the
    // grounds' names do.
    let name_sides = if picker_shift > 0.0 {
        (
            picker_shift + NAME_EDGE,
            (room.0 - NAME_EDGE).max(picker_shift + NAME_EDGE + 40.0),
        )
    } else {
        (NAME_EDGE, fit_width.unwrap_or(room.0) - NAME_EDGE)
    };

    // A headline of two lines and the mark push the picture down. When
    // visuals stand in the picture, reserve clean sky above the scene
    // so cards above top blocks stay clear of the headline and tab overlays.
    let picture_top = if !active_screens.is_empty() && has_tab_focus {
        Some(156.0)
    } else if !active_screens.is_empty() {
        Some(
            (line_origin.y + line_h + crate::canvas::screens::SKY_HEADROOM).max(PICTURE_TOP + 64.0),
        )
    } else if has_tab_focus {
        Some(44.0)
    } else if !bare && !line_pieces.is_empty() {
        Some((line_origin.y + line_h + 28.0).max(PICTURE_TOP))
    } else {
        None
    };
    // While a way is followed the picture stands above the tray: its room
    // ends higher by as much as the tray needs more than the key row did,
    // gliding there as following begins and back after "done".
    let room = match &tray {
        Some(tray) => (
            room.0,
            room.1 - (tray.reserve - PICTURE_BOTTOM).max(0.0) * tray.share,
        ),
        None => room,
    };
    // The view fitted to a scene: the one that shows, or each one a
    // carried block can lead to.
    let fit_of = |scene: &PartsScene, words: &PartsWords| -> Option<FrameView> {
        let view = FrameView::framed(
            scene,
            camera,
            (fit_width.unwrap_or(room.0), room.1),
            bare,
            picture_top,
        );
        // On the picture by feature, the picture may take the side margins
        // for its block names, but no more.
        match view {
            Some(view) if explained.is_some() => {
                let need = names_need(&view, scene, words, measure);
                let width = fit_width.unwrap_or(room.0);
                let top = picture_top.unwrap_or(PICTURE_TOP);
                let middle = point(width / 2.0, (top + room.1 - PICTURE_BOTTOM) / 2.0);
                // As far as every block, and the names of the parts and the
                // features, stay inside the window; the bare ends of a ground
                // may go past its edge.
                let mut most = f32::MAX;
                let mut keep = |p: Pt| {
                    let (low, high) = (
                        point(NAME_ROOM_SIDE, top - 24.0),
                        point(width - NAME_ROOM_SIDE, room.1 - PICTURE_BOTTOM + 24.0),
                    );
                    for (at, middle, low, high) in [
                        (p.x, middle.x, low.x, high.x),
                        (p.y, middle.y, low.y, high.y),
                    ] {
                        if at > middle + 0.5 {
                            most = most.min((high - middle) / (at - middle));
                        } else if at < middle - 0.5 {
                            most = most.min((middle - low) / (middle - at));
                        }
                    }
                };
                for ground in &scene.grounds {
                    for slab in &ground.slabs {
                        for block in &slab.blocks {
                            for (x, y, z) in block.area.corners() {
                                keep(view.at(x, y, z));
                            }
                        }
                    }
                }
                for g in 0..scene.grounds.len() {
                    if let Some(at) = ground_name_at(scene, &view, g) {
                        keep(at);
                    }
                }
                if let Some(said) = explained.and_then(|ex| ex.words) {
                    let mut probe = Vec::new();
                    for (_, area) in looks::feature_name_ops(
                        &mut probe,
                        scene,
                        &view,
                        said,
                        colors,
                        measure,
                        None,
                        |_| 1.0,
                    ) {
                        keep(area.origin);
                        keep(point(
                            area.origin.x + area.size.width,
                            area.origin.y + area.size.height,
                        ));
                    }
                }
                let grow = need.min(most).max(1.0);
                let view = FrameView {
                    left: middle.x - (middle.x - view.left) * grow,
                    top: middle.y - (middle.y - view.top) * grow,
                    scale: view.scale * grow,
                    ..view
                };
                // The building's floor names stand beside it: room for them.
                Some(match explained.and_then(|ex| ex.words) {
                    Some(said) => looks::room_for_floor_names(
                        view,
                        scene,
                        said,
                        colors,
                        measure,
                        (NAME_ROOM_SIDE, width - NAME_ROOM_SIDE),
                        // The gold notes of board B6 stand at the right of
                        // it, across from the names.
                        if explained.is_some_and(|ex| ex.out_of_date().is_some()) {
                            WARNING_WIDTH + NOTE_ROOM_GAP
                        } else {
                            0.0
                        },
                    ),
                    None => view,
                })
            }
            // The names of the grounds stand left of them: when one would
            // come nearer than `NAME_EDGE` to an edge of the window or to
            // the panel, the picture is drawn smaller about its middle
            // until it keeps that room.
            Some(view) if !bare => {
                let width = fit_width.unwrap_or(room.0);
                let middle = point(
                    width / 2.0,
                    (picture_top.unwrap_or(PICTURE_TOP) + room.1 - PICTURE_BOTTOM) / 2.0,
                );
                // Measured on the picture as framed, before the camera's own
                // zoom and pan: a reader who zooms in may take the names out.
                let framed = FrameView::framed(
                    scene,
                    StackCamera {
                        zoom: 1.0,
                        pan_x: 0.0,
                        pan_y: 0.0,
                        ..camera
                    },
                    (width, room.1),
                    bare,
                    picture_top,
                )
                .unwrap_or(view);
                let scaled_from = |view: FrameView, k: f32| FrameView {
                    left: middle.x - (middle.x - view.left) * k,
                    top: middle.y - (middle.y - view.top) * k,
                    scale: view.scale * k,
                    ..view
                };
                let scaled = |k: f32| scaled_from(framed, k);
                // A name's box at scale `k`: its place moves with the
                // picture, its size and its offset from the ground do not.
                let name_box = |g: usize, k: f32| {
                    let at = ground_name_at(scene, &scaled(k), g)?;
                    let name = words.grounds.get(g)?;
                    let w = measure.width(name, GROUND_NAME_SIZE, FontWeight::BOLD, false);
                    Some([at.x, at.y, at.x + w, at.y + GROUND_NAME_HEIGHT])
                };
                // Each side of each box is `a + b * k`: the largest `k` up
                // to 1 that keeps every side in.
                // Above the tray of a followed way, with a little room.
                let bottom = if tray.is_some() {
                    room.1 - PICTURE_BOTTOM + 8.0
                } else {
                    room.1 - NAME_EDGE
                };
                let limits = [NAME_EDGE, NAME_EDGE, width - NAME_EDGE, bottom];
                let mut k = 1.0_f32;
                for g in 0..scene.grounds.len() {
                    let (Some(one), Some(half)) = (name_box(g, 1.0), name_box(g, 0.5)) else {
                        continue;
                    };
                    for side in 0..4 {
                        let b = 2.0 * (one[side] - half[side]);
                        let a = one[side] - b;
                        let low = side < 2;
                        let out = if low {
                            one[side] < limits[side]
                        } else {
                            one[side] > limits[side]
                        };
                        if out && b.abs() > 0.01 {
                            let fit = (limits[side] - a) / b;
                            if fit > 0.2 {
                                k = k.min(fit);
                            }
                        }
                    }
                }
                Some(scaled_from(view, k))
            }
            view => view,
        }
    };
    let mut view = match mode.transition {
        Some((old_scene, old_words, share)) if !rm && share < 1.0 && blended.is_none() => {
            match (
                fit_of(old_scene, old_words),
                fit_of(input.scene, input.words),
            ) {
                (Some(old_v), Some(new_v)) => {
                    Some(view_between(old_v, new_v, share.clamp(0.0, 1.0)))
                }
                (_, new_v) => new_v,
            }
        }
        _ => fit_of(scene, words),
    };
    if picker_shift > 0.0 {
        if let Some(ref mut v) = view {
            v.left += picker_shift;
        }
    }
    // While a block is carried the view holds still: fitted once so that
    // every place the block can go stays in it, and gliding there when
    // the block is lifted and back once it is down.
    if let (Some(rest), Some((pictures, share))) = (view, mode.held_fit) {
        let held = pictures
            .iter()
            .filter_map(|picture| {
                let features = picture.features.as_ref()?;
                fit_of(&features.scene, &features.words)
            })
            .min_by(|a, b| a.scale.total_cmp(&b.scale));
        if let Some(held) = held {
            view = Some(view_between(rest, held, share.clamp(0.0, 1.0)));
        }
    }

    // While a feature is walked, the view frames its stops: it glides
    // there when the walk begins and back when it ends. On the building,
    // the camera also turns smoothly toward the active floor's front face
    // (or snaps at once with Motion: Less) and returns as the walk ends.
    let view = match (view, mode.walk_view) {
        (Some(rest), Some((way, stop, share))) => Some({
            let walk_share = if rm {
                if following.is_some() {
                    1.0
                } else {
                    0.0
                }
            } else {
                share.clamp(0.0, 1.0)
            };
            let step_from = following.as_ref().and_then(|f| {
                let step_share = crate::anim::ease_out_cubic(
                    (f.since * 1000.0 / crate::anim::CAMERA_GLIDE_MS as f32).clamp(0.0, 1.0),
                );
                Some((f.came_from?, if rm { 1.0 } else { step_share }))
            });
            let walked_camera = match looks::walk_turn(scene, way, stop) {
                Some(target_turn) => {
                    let goal_turn = match step_from.and_then(|(from, step_share)| {
                        Some((looks::walk_turn(scene, way, from)?, step_share))
                    }) {
                        Some((from_turn, step_share)) if step_share < 1.0 => {
                            lerp_turn(from_turn, target_turn, step_share)
                        }
                        _ => target_turn,
                    };
                    StackCamera {
                        turn: lerp_turn(camera.turn, goal_turn, walk_share),
                        ..camera
                    }
                }
                None => camera,
            };
            if walk_share <= 0.0 {
                rest
            } else {
                walk_view(
                    scene,
                    words,
                    way,
                    (stop, step_from),
                    walked_camera,
                    (fit_width.unwrap_or(room.0), room.1),
                    picture_top.unwrap_or(PICTURE_TOP),
                    measure,
                )
                .map_or(rest, |walked| view_between(rest, walked, walk_share))
            }
        }),
        (view, _) => view,
    };

    let view = match (view, tab_focus) {
        (Some(rest), Some(focus))
            if camera.pan_x.abs() < 0.5
                && camera.pan_y.abs() < 0.5
                && (camera.zoom - 1.0).abs() < 0.01 =>
        {
            Some(
                tab_focus_view(
                    scene,
                    rest,
                    focus,
                    (fit_width.unwrap_or(room.0), room.1),
                    picture_top.unwrap_or(44.0),
                )
                .unwrap_or(rest),
            )
        }
        (view, _) => view,
    };

    // The paragraph stands beside the middle of the picture.
    let said = said.map(|(pieces, laid, x)| {
        let top = picture_top.unwrap_or(PICTURE_TOP);
        let middle = (top + room.1 - PICTURE_BOTTOM) / 2.0;
        let y = (middle - laid.size().1 / 2.0).max(top);
        (pieces, laid, point(x, y))
    });

    // Precompute projected convex hulls (with AABBs & centroids) once per frame
    // and reuse them across note placement, file names, bridge tags, and visuals.
    let (block_hulls, bridge_hulls) = match &view {
        Some(v) => scene_bounded_hulls(scene, v),
        None => (Vec::new(), Vec::new()),
    };
    let rest_names: Vec<Bounds<f32>> = match &view {
        Some(v) if !scene.bridges.is_empty() || features::by_feature(scene) => {
            rest_block_names(scene, v, words, measure)
        }
        _ => Vec::new(),
    };
    let rest_tags: Vec<Option<TagPlace>> = match &view {
        Some(v) if !scene.bridges.is_empty() => tag_places_at_rest_with(
            scene,
            v,
            words,
            &rest_names,
            &[],
            Some(name_sides),
            &block_hulls,
            measure,
        ),
        _ => Vec::new(),
    };

    // The notes: their dots, sentences and places. While a request is
    // followed the reading panel speaks instead.
    struct NotePlan {
        kind: NoteKind,
        anchor: Pt,
        pieces: Vec<Piece>,
        laid: Laid,
        on_left: bool,
        text_at: Pt,
        goal: Pt,
        /// More dots, each with its own line to the same sentence.
        more: Vec<Pt>,
    }
    let mut plans: Vec<NotePlan> = Vec::new();
    // They wait while the view glides back from a walked feature's
    // stops, so that no sentence lies over a block on the way.
    let gliding_back = mode.walk_view.is_some();
    if let (Some(view), None, None, None, false, false, false) = (
        &view,
        &following,
        pending_screen,
        candidate_picker,
        bare,
        gliding_back,
        has_tab_focus,
    ) {
        let mut taken = vec![line_bounds, row_bounds];
        // The paragraph's whole column: a note above or below it would
        // read as part of it.
        if let Some((_, laid, origin)) = &said {
            taken.push(Bounds {
                origin: point(origin.x - SAID_GAP / 2.0, 0.0),
                size: size(laid.size().0 + SAID_GAP / 2.0, room.1),
            });
        }
        // Nor do they come near a part's name: a note beside it on the
        // same line would read as one sentence with it.
        // On its own line, twice as far: the eye runs along a line.
        let clear = PART_NAME_CLEAR - NOTE_PAD;
        let along = 2.0 * PART_NAME_CLEAR - NOTE_PAD;
        for (g, name) in words.grounds.iter().enumerate() {
            if let Some(at) = ground_name_at(scene, view, g) {
                let width = measure.width(name, GROUND_NAME_SIZE, FontWeight::BOLD, false);
                taken.push(Bounds {
                    origin: point(at.x - along, at.y - clear),
                    size: size(width + 2.0 * along, 26.0 + 2.0 * clear),
                });
            }
        }
        // Nor near the names beside the building, for the same reason.
        // On strips/islands, warning notes also avoid feature names via
        // `feature_name_rects` below without over-constraining board B6's
        // Changed/Unchanged notes.
        let mut feature_name_rects: Vec<Bounds<f32>> = Vec::new();
        if let Some(said) = explained.and_then(|ex| ex.words) {
            let mut probe = Vec::new();
            for (_, area) in looks::feature_name_ops(
                &mut probe,
                scene,
                view,
                said,
                colors,
                measure,
                None,
                |_| 1.0,
            ) {
                if looks::is_building(scene) {
                    taken.push(Bounds {
                        origin: point(area.origin.x - clear, area.origin.y - clear),
                        size: size(
                            area.size.width + 2.0 * clear,
                            area.size.height + 2.0 * clear,
                        ),
                    });
                } else {
                    feature_name_rects.push(Bounds {
                        origin: point(area.origin.x - 4.0, area.origin.y - 4.0),
                        size: size(area.size.width + 8.0, area.size.height + 8.0),
                    });
                }
            }
        }
        // Over the found places the top line has a second line; the notes
        // keep below both, across the whole width.
        if let Some(found) = found {
            taken.push(Bounds {
                origin: point(0.0, 0.0),
                size: size(room.0, line_origin.y + line_h),
            });
            // Nor do they cover the numbered flags.
            for place in &found.places {
                let area = match place.on {
                    StopOn::Block(at) => scene.block(at).area,
                    StopOn::Slab(at) => scene.slab(at).area,
                    StopOn::Nowhere => continue,
                };
                taken.push(crate::canvas::parts_found::flag_bounds(flag_foot(
                    view, &area,
                )));
            }
        }
        // Nor do they cover the signs of a command-line tool.
        if let Some(said) = commands {
            taken.extend(
                crate::canvas::parts_commands::sign_places(scene, view, said, measure)
                    .into_iter()
                    .flatten()
                    .map(|place| place.bounds),
            );
        }
        let mut busy = busy_shapes(
            scene,
            view,
            words,
            measure,
            name_sides,
            &rest_names,
            &rest_tags,
            &block_hulls,
            &bridge_hulls,
        );
        let kinds: Vec<NoteKind> = match (found, explained) {
            // While a feature is walked, the panel speaks.
            (None, Some(_)) if walking => Vec::new(),
            (Some(found), _) => (0..found.places.len().min(crate::canvas::parts_found::NOTED))
                .map(|n| NoteKind::Match(n as u8))
                .collect(),
            (None, Some(ex)) => {
                let mut kinds = Vec::new();
                if ex.reading_block(scene).is_some() {
                    kinds.push(NoteKind::Reading);
                }
                if ex.last_done(scene).is_some() {
                    kinds.push(NoteKind::Finished);
                }
                if ex.warning().is_some() {
                    kinds.push(NoteKind::Said(0));
                }
                let changed = ex.changed_grounds(scene).len().min(CHANGED_NOTES);
                kinds.extend((0..changed).map(|n| NoteKind::Changed(n as u8)));
                if !ex.unchanged_grounds(scene).is_empty() {
                    kinds.push(NoteKind::Unchanged);
                }
                if let Some(lights) = ex.lights() {
                    let dimmed = lights.dim_blocks(scene).len().min(DIMMED_NOTES);
                    kinds.extend((0..dimmed).map(|n| NoteKind::Dimmed(n as u8)));
                }
                kinds
            }
            (None, None) if commands.is_some() => {
                let said = commands.unwrap();
                let mut kinds = Vec::new();
                if said.shared.is_some() {
                    kinds.push(NoteKind::Shared);
                }
                if said.odd.is_some() {
                    kinds.push(NoteKind::Odd);
                }
                kinds
            }
            (None, None) => {
                let mut all = NoteKind::ALL.to_vec();
                // If a screenshot already explains the start block, leave out
                // the duplicate "it starts here" note ("nothing shown twice").
                if let Some(start) = &words.start {
                    if active_screens.iter().any(|(_, at)| *at == start.block) {
                        all.retain(|k| *k != NoteKind::Start);
                    }
                }
                all
            }
        };
        let on_block = |at: BlockRef| note_dot(view, &scene.block(at).area);
        // On board B6 a dot stands on the ground of its feature, where no
        // block, bridge or name is.
        let names: Vec<Bounds<f32>> = match explained.and_then(|ex| ex.words) {
            Some(said) => looks::feature_name_ops(
                &mut Vec::new(),
                scene,
                view,
                said,
                colors,
                measure,
                None,
                |_| 1.0,
            )
            .into_iter()
            .map(|(_, area)| area)
            .collect(),
            None => Vec::new(),
        };
        let on_ground = |g: usize| ground_dot(scene, view, g, &names);
        // The lines of the notes placed so far.
        let mut drawn_lines: Vec<(Pt, Pt)> = Vec::new();
        // The names a note's line keeps off: the features' and the parts'.
        let mut name_rects: Vec<Vec<Pt>> = names.iter().map(rect_hull).collect();
        for (g, name) in words.grounds.iter().enumerate() {
            if let Some(at) = ground_name_at(scene, view, g) {
                let width = measure.width(name, GROUND_NAME_SIZE, FontWeight::BOLD, false);
                name_rects.push(rect_hull(&Bounds {
                    origin: at,
                    size: size(width, 26.0),
                }));
            }
        }
        // On board B6 the notes and their lines keep off the feature names
        // as off a block.
        if explained.is_some_and(|ex| ex.out_of_date().is_some()) {
            for hull in &name_rects {
                busy.push(Busy {
                    bounds: bounds_of(hull),
                    center: hull_center(hull),
                    hull: hull.clone(),
                    hard: true,
                    line_cost: 60.0,
                    no_line: true,
                });
            }
        }
        let unchanged: Vec<Pt> = explained
            .map(|ex| ex.unchanged_grounds(scene))
            .unwrap_or_default()
            .into_iter()
            .map(on_ground)
            .collect();
        // Projected bounding hull of all blocks in the scene, used so warning
        // notes strongly prefer sitting outside the cluster rather than over
        // function labels.
        let block_cluster: Option<Bounds<f32>> = scene
            .grounds
            .iter()
            .flat_map(|ground| &ground.slabs)
            .flat_map(|slab| &slab.blocks)
            .flat_map(|block| block.area.corners())
            .map(|(x, y, z)| view.at(x, y, z))
            .fold(None, |acc: Option<(Pt, Pt)>, p| {
                Some(match acc {
                    Some((lo, hi)) => (
                        point(lo.x.min(p.x), lo.y.min(p.y)),
                        point(hi.x.max(p.x), hi.y.max(p.y)),
                    ),
                    None => (p, p),
                })
            })
            .map(|(lo, hi)| Bounds {
                origin: lo,
                size: size(hi.x - lo.x, hi.y - lo.y),
            });
        for kind in kinds {
            let anchor = match kind {
                NoteKind::Start => words.start.as_ref().map(|spot| on_block(spot.block)),
                NoteKind::Bridge => scene.bridges.len().checked_sub(1).map(|last| {
                    let a = scene.bridges[last].area;
                    view.at(a.x + a.width / 2.0, a.y + a.height, a.z + a.depth * 0.2)
                }),
                NoteKind::Warning => words
                    .warning
                    .as_ref()
                    .map(|warning| on_block(warning.spot.block)),
                NoteKind::Match(n) => found
                    .and_then(|found| found.places.get(usize::from(n)))
                    .and_then(|place| match place.on {
                        StopOn::Block(at) => Some(scene.block(at).area),
                        StopOn::Slab(at) => Some(scene.slab(at).area),
                        StopOn::Nowhere => None,
                    })
                    .map(|a| note_dot(view, &a)),
                NoteKind::Reading => explained
                    .and_then(|ex| ex.reading_block(scene))
                    .map(on_block),
                NoteKind::Finished => explained
                    .and_then(|ex| ex.last_done(scene))
                    .map(|(_, at)| on_block(at)),
                NoteKind::Said(_) => explained
                    .and_then(|ex| ex.warning())
                    .map(|warning| looks::warning_dot(scene, view, warning)),
                NoteKind::Changed(n) => explained
                    .and_then(|ex| ex.changed_grounds(scene).get(usize::from(n)).copied())
                    .map(|(g, _)| on_ground(g)),
                NoteKind::Unchanged => unchanged.first().copied(),
                NoteKind::Dimmed(n) => explained
                    .and_then(|ex| ex.lights())
                    .and_then(|lights| lights.dim_blocks(scene).get(usize::from(n)).map(|d| d.0))
                    .map(on_block),
                NoteKind::Shared => commands
                    .and_then(|said| said.shared.as_ref())
                    .map(|shared| on_block(shared.spot.block)),
                NoteKind::Odd => commands
                    .and_then(|said| said.odd.as_ref())
                    .map(|odd| on_block(odd.spot.block)),
            };
            let Some(anchor) = anchor else {
                continue;
            };
            let pieces = match (kind, found) {
                (NoteKind::Match(n), Some(found)) => crate::canvas::parts_found::note_pieces(
                    &found.places[usize::from(n)],
                    colors,
                    NOTE_SIZE,
                    PLACE_SIZE,
                ),
                (NoteKind::Reading, _) => features::reading_pieces(colors, NOTE_SIZE),
                (NoteKind::Finished, _) => explained
                    .and_then(|ex| ex.last_done(scene))
                    .map(|(name, _)| features::done_pieces(&name, colors, NOTE_SIZE))
                    .unwrap_or_default(),
                (NoteKind::Said(_), _) => explained
                    .and_then(|ex| Some((ex.warning()?, ex.words?)))
                    .map(|(warning, said)| {
                        features::warning_pieces(
                            warning,
                            &said.code_names,
                            colors,
                            NOTE_SIZE,
                            PLACE_SIZE,
                        )
                    })
                    .unwrap_or_default(),
                (NoteKind::Changed(n), _) => explained
                    .and_then(|ex| ex.changed_grounds(scene).get(usize::from(n)).copied())
                    .map(|(_, paths)| features::changed_pieces(paths, colors, NOTE_SIZE))
                    .unwrap_or_default(),
                (NoteKind::Unchanged, _) => explained
                    .map(|ex| features::unchanged_pieces(&ex, colors, NOTE_SIZE))
                    .unwrap_or_default(),
                (NoteKind::Dimmed(n), _) => explained
                    .and_then(|ex| ex.lights())
                    .and_then(|lights| {
                        let dims = lights.dim_blocks(scene);
                        let (_, dim) = dims.get(usize::from(n))?;
                        Some(crate::canvas::lights::dim_pieces(
                            dim, colors, NOTE_SIZE, PLACE_SIZE,
                        ))
                    })
                    .unwrap_or_default(),
                (NoteKind::Shared, _) => commands
                    .map(|said| said.shared_pieces(colors, NOTE_SIZE, PLACE_SIZE))
                    .unwrap_or_default(),
                (NoteKind::Odd, _) => commands
                    .map(|said| said.odd_pieces(colors, NOTE_SIZE, PLACE_SIZE))
                    .unwrap_or_default(),
                _ => note_pieces(kind, words, scene, colors, mode.general),
            };
            if pieces.is_empty() {
                continue;
            }
            let (preferred_left, offset, width) = note_offset(kind);
            let mut laid = lay_out_note(&pieces, width, measure);
            let was = follow[kind.index()];
            let more: Vec<Pt> = if kind == NoteKind::Unchanged {
                unchanged.iter().skip(1).copied().collect()
            } else {
                Vec::new()
            };
            let is_warning_note = matches!(kind, NoteKind::Warning | NoteKind::Said(_));
            let warning_taken: Vec<Bounds<f32>>;
            let taken_for_note: &[Bounds<f32>] =
                if is_warning_note && !feature_name_rects.is_empty() {
                    warning_taken = taken
                        .iter()
                        .chain(feature_name_rects.iter())
                        .copied()
                        .collect();
                    &warning_taken
                } else {
                    &taken
                };
            let prev_on_left = mode.note_sides[kind.index()];
            let (goal, on_left) = choose_note_place(
                (anchor, &more),
                &drawn_lines,
                (preferred_left, offset),
                laid.size(),
                room,
                taken_for_note,
                &busy,
                is_warning_note.then_some(block_cluster).flatten(),
                // While orbiting or carrying a block, keep notes anchored on
                // their current side so callouts never snap across blocks.
                (
                    was,
                    if mode.edit.is_some_and(|edit| edit.block.is_some()) {
                        3.0
                    } else if mode.orbiting {
                        2.2
                    } else {
                        0.3
                    },
                    prev_on_left,
                    mode.orbiting,
                ),
                matches!(kind, NoteKind::Changed(_) | NoteKind::Unchanged),
            );
            if on_left {
                laid.align_right();
            }
            // A line of the note on the features that did not change that
            // would cross a block, a bridge, a tag or a name is left out:
            // the features whose lines are free carry the note, and if none
            // is, the nearest one.
            let (anchor, more) = if kind == NoteKind::Unchanged {
                let free: Vec<Pt> = std::iter::once(anchor)
                    .chain(more.iter().copied())
                    .filter(|&from| line_is_free(from, goal, &busy, &name_rects))
                    .collect();
                match free.split_first() {
                    Some((first, rest)) => (*first, rest.to_vec()),
                    None => (anchor, Vec::new()),
                }
            } else {
                (anchor, more)
            };
            let (w, h) = laid.size();
            // Two notes of board B6 side by side on one line would read as
            // one sentence: beside each other they keep well apart.
            let apart = if matches!(kind, NoteKind::Changed(_) | NoteKind::Unchanged) {
                NOTES_APART
            } else {
                0.0
            };
            let origin = note_origin(goal, on_left, w);
            taken.push(Bounds {
                origin: point(origin.x - apart, origin.y),
                size: size(w + 2.0 * apart, h),
            });
            for &from in std::iter::once(&anchor).chain(&more) {
                drawn_lines.push((from, goal));
            }
            // The sentence follows its place with a spring
            // (`PartsMemo::take`), inside the window. If the side just flipped,
            // do not pair the old `was` with the opposite `on_left` (which
            // would jump horizontally by `width`).
            let side_flipped = prev_on_left.is_some_and(|prev| prev != on_left);
            let text_at = if side_flipped {
                goal
            } else {
                was.map_or(goal, |was| keep_inside(was, on_left, (w, h), room))
            };
            plans.push(NotePlan {
                kind,
                anchor,
                pieces,
                laid,
                on_left,
                text_at,
                goal,
                more,
            });
        }
    }
    let mut note_groups: Vec<(usize, usize)> = Vec::new();
    for plan in &plans {
        let origin = note_origin(plan.text_at, plan.on_left, plan.laid.width);
        let first = group;
        word_hits(&mut hits, &plan.laid, &plan.pieces, origin, &mut group);
        note_groups.push((first, group));
    }

    // What the pointer is on: a key, a word, then a block or a bridge.
    let pointed_hit =
        pointer.and_then(|at| hits.iter().find(|hit| contains(&hit.area, at)).copied());
    let mut pointed = pointed_hit
        .map(|hit| hit.target)
        .or_else(|| {
            // A bridge's tag, where it rests: its hit comes later, and
            // pointing at it lights its bridge as pointing at the bridge
            // does.
            let at = pointer?;
            let _view = view.as_ref()?;
            if signed.is_some() {
                return None;
            }
            rest_tags
                .iter()
                .position(|place| place.as_ref().is_some_and(|p| contains(&p.bounds, at)))
                .map(Target::Bridge)
        })
        .or_else(|| {
            let at = pointer?;
            match view.as_ref()?.item_at(scene, at)? {
                PartsItem::Block(block) => Some(Target::Block(block)),
                PartsItem::Bridge(bridge) => Some(Target::Bridge(bridge)),
                _ => None,
            }
        })
        // A thing a click would do nothing to does not light up.
        .filter(|target| {
            !(mode.pointed_inert
                && matches!(
                    target,
                    Target::Block(_) | Target::Bridge(_) | Target::Feature(_)
                ))
        });
    // The feature under the pointer is lit and shows its buttons beside
    // its name as a chosen one does, when none is chosen.
    let hovering =
        mode.edit.is_none() && explained.is_some() && following.is_none() && lights.is_none();
    let hover_edit = mode
        .hover_feature
        .filter(|_| hovering)
        .map(|ground| EditView {
            ground,
            typing: None,
            refused: None,
            block: None,
            lift: 0.0,
            carrying: false,
        });
    let hovering = hover_edit.is_some();
    let edit = mode
        .edit
        .or(hover_edit)
        .filter(|_| explained.is_some() && following.is_none() && lights.is_none());
    let item_beat = |target: Target| -> Option<ItemBeat> {
        mode.items
            .iter()
            .find(|(key, _)| *key == target)
            .map(|(_, beat)| *beat)
    };
    let item_lit = |target: Target, fallback: bool| -> f32 {
        match item_beat(target) {
            Some(beat) => beat.lit,
            None if fallback => 1.0,
            None => 0.0,
        }
    };
    let picked = |g: usize| edit.is_some_and(|edit| edit.ground == g);
    let ground_lit_strength = |g: usize| -> f32 {
        if picked(g) {
            return 1.0;
        }
        let mut lit = item_lit(Target::Feature(g), pointed == Some(Target::Feature(g)));
        lit = lit.max(item_lit(
            Target::Word(Names::Ground(g)),
            pointed == Some(Target::Word(Names::Ground(g))),
        ));
        lit = lit.max(item_lit(
            Target::Word(Names::Project),
            pointed == Some(Target::Word(Names::Project)),
        ));
        if scene.grounds[g].side == GroundSide::Answers {
            lit = lit.max(item_lit(
                Target::Word(Names::Answering),
                pointed == Some(Target::Word(Names::Answering)),
            ));
        }
        lit
    };
    // The block whose code is in the tray stays chosen while it shows.
    let coded = mode
        .tray
        .block
        .filter(|(_, _, _, closing)| !closing)
        .map(|(code, _, _, _)| Target::Block(code.at));
    let chosen = |target: Target| {
        pointed == Some(target) || mode.selected == Some(target) || coded == Some(target)
    };
    let bridge_lit_strength = |b: usize| -> f32 {
        if mode.selected == Some(Target::Bridge(b)) {
            return 1.0;
        }
        let own = item_lit(Target::Bridge(b), pointed == Some(Target::Bridge(b)));
        let by_word = item_lit(
            Target::Word(Names::Bridges),
            pointed == Some(Target::Word(Names::Bridges)),
        );
        own.max(by_word)
    };
    let lit_bridge = |b: usize| bridge_lit_strength(b) > 0.01;

    let Some(view) = view else {
        return Frame {
            ops,
            hits,
            notes: Vec::new(),
            view: None,
            pointed,
            carry: None,
            cannot,
            hover_hull: None,
            tray: None,
            tray_well: None,
            screen_goals: Vec::new(),
        };
    };

    // The order in which slabs and blocks rise: the items order, ground by
    // ground, each slab followed by its blocks.
    let mut rise_rank = std::collections::HashMap::new();
    for item in scene.items() {
        if matches!(item, PartsItem::Slab(_) | PartsItem::Block(_)) {
            let rank = rise_rank.len();
            rise_rank.insert(item, rank);
        }
    }
    let rise = |item: PartsItem| -> (f32, f32) {
        if let (Some(matched), Some((_, _, share))) = (transition_matched, mode.transition) {
            let is_matched = match item {
                PartsItem::Block(at) => matched.blocks.contains(&scene.block(at).node),
                PartsItem::Slab(at) => matched.slabs.contains(&scene.slab(at).file),
                _ => true,
            };
            return if is_matched {
                (1.0, 1.0)
            } else {
                (share.clamp(0.0, 1.0), share.clamp(0.0, 1.0))
            };
        }
        let start = block_rise_start(rise_rank.get(&item).copied().unwrap_or(0));
        let raw = if rm { 1.0 } else { span(t, start, RISE_LEN) };
        (block_rise(t, start, rm), raw)
    };
    let bridge_count = scene.bridges.len();
    // The bridge farthest along `x` grows first, as the top one in the clip.
    let bridge_rank = |b: usize| bridge_count - 1 - b;

    let changed_ground_set: std::collections::HashSet<usize> = explained
        .filter(|_| following.is_none())
        .map(|ex| {
            ex.changed_grounds(scene)
                .into_iter()
                .map(|(at, _)| at)
                .collect()
        })
        .unwrap_or_default();

    let mut lit_screen_blocks: std::collections::HashMap<BlockRef, f32> =
        std::collections::HashMap::new();
    for &(screen, at) in &active_screens {
        let strength = if selected_screen == Some(screen.id) {
            1.0
        } else {
            item_lit(
                Target::Screen(screen.id),
                pointed == Some(Target::Screen(screen.id)),
            )
        };
        if strength > 0.01 {
            lit_screen_blocks
                .entry(at)
                .and_modify(|s| *s = s.max(strength))
                .or_insert(strength);
        }
    }

    // The boxes, farthest first.
    for item in scene.paint_order(&view.projection) {
        match item {
            PartsItem::Ground(g) => {
                let settle = if transition_matched.is_some() {
                    1.0
                } else {
                    ground_settle(t, g, rm)
                };
                let shown = Shown {
                    area: scene.grounds[g].area,
                    faces: colors.ground,
                    alpha: (settle * 1.5).min(1.0),
                    lift_px: (1.0 - settle) * GROUND_SETTLE_PX,
                };
                box_ops(&mut ops, &view, &shown, Thing::Ground(g));
                if changed_ground_set.contains(&g) {
                    features::edge_ops(&mut ops, scene, &view, g, colors, t, rm);
                }
                if let Some(following) = following
                    .as_ref()
                    .filter(|_| walking && !looks::is_building(scene))
                {
                    call_line_ops(&mut ops, scene, &view, following, g, colors, rm);
                }
                let focus_rim = tab_focus.and_then(|f| tab_focus_ground_rim(f, scene, g, colors));
                let rim_lit = ground_lit_strength(g);
                if let Some((tint, strength)) = focus_rim {
                    let a = scene.grounds[g].area;
                    let y = a.y + a.height;
                    let ring = vec![
                        view.at(a.x, y, a.z),
                        view.at(a.x + a.width, y, a.z),
                        view.at(a.x + a.width, y, a.z + a.depth),
                        view.at(a.x, y, a.z + a.depth),
                    ];
                    ops.push(DrawOp::Ring {
                        points: ring.clone(),
                        width: 9.0,
                        color: tint.opacity(0.16 * strength),
                        what: Thing::Rim(g),
                    });
                    ops.push(DrawOp::Ring {
                        points: ring,
                        width: 1.8,
                        color: tint.opacity(0.92 * strength),
                        what: Thing::Rim(g),
                    });
                } else if rim_lit > 0.01 {
                    let a = scene.grounds[g].area;
                    let y = a.y + a.height;
                    let ring = vec![
                        view.at(a.x, y, a.z),
                        view.at(a.x + a.width, y, a.z),
                        view.at(a.x + a.width, y, a.z + a.depth),
                        view.at(a.x, y, a.z + a.depth),
                    ];
                    let tint = colors.part_color(scene.grounds[g].side);
                    ops.push(DrawOp::Ring {
                        points: ring.clone(),
                        width: 9.0,
                        color: tint.opacity(0.14 * rim_lit),
                        what: Thing::Rim(g),
                    });
                    ops.push(DrawOp::Ring {
                        points: ring,
                        width: 1.5,
                        color: tint.opacity(0.9 * rim_lit),
                        what: Thing::Rim(g),
                    });
                }
            }
            PartsItem::Slab(at) => {
                let (grow, raw) = rise(item);
                // A strip's slabs only carry its blocks.
                if raw <= 0.0 || !scene.slab(at).drawn {
                    continue;
                }
                let mut area = scene.slab(at).area;
                area.height *= grow;
                let faces = match (tab_focus, &following, found) {
                    (Some(focus), _, _) => tab_focus_slab_faces(focus, at, colors.slab, colors),
                    (None, Some(following), _) => {
                        following.faces(StopOn::Slab(at), colors.slab, colors, rm).0
                    }
                    (None, None, Some(found)) => {
                        faces_for(found.look(StopOn::Slab(at)), colors.slab, colors)
                    }
                    (None, None, None) => {
                        match explained.and_then(|ex| ex.look(scene, StopOn::Slab(at))) {
                            Some(look) => features::faces(look, colors.slab, colors),
                            None => colors.slab,
                        }
                    }
                };
                let shown = Shown {
                    area,
                    faces,
                    alpha: (raw * 5.0).min(1.0),
                    lift_px: 0.0,
                };
                box_ops(&mut ops, &view, &shown, Thing::Slab(at));
            }
            PartsItem::Block(at) => {
                let (grow, raw) = rise(item);
                if raw <= 0.0 {
                    continue;
                }
                let slab_at = SlabRef {
                    ground: at.ground,
                    slab: at.slab,
                };
                let slab = scene.slab(slab_at).area;
                let (slab_grow, _) = rise(PartsItem::Slab(slab_at));
                let mut area = scene.block(at).area;
                let keep_interpolated_y = transition_matched
                    .is_some_and(|matched| matched.blocks.contains(&scene.block(at).node));
                if !keep_interpolated_y {
                    area.y = slab.y + slab.height * slab_grow;
                }
                area.height = (area.height * grow).max(0.01);
                let faces = match looks::block_side(scene, at) {
                    GroundSide::Sends => colors.sends,
                    GroundSide::Answers => colors.answers,
                };
                // The blocks of a selected feature are lit with its edge.
                // While a block is carried, only it is lit on the ground
                // it hovers over; its edge shows the feature.
                let beat = item_beat(Target::Block(at)).unwrap_or_default();
                let selected_here = mode.selected == Some(Target::Block(at))
                    || coded == Some(Target::Block(at))
                    || pending_screen.is_some_and(|p| p.block == at)
                    || (picked(at.ground)
                        && edit.is_none_or(|edit| !edit.carrying || edit.block == Some(at)));
                let screen_lit = lit_screen_blocks.get(&at).copied().unwrap_or(0.0);
                let hover_lit = if selected_here {
                    1.0
                } else {
                    item_lit(Target::Block(at), pointed == Some(Target::Block(at))).max(screen_lit)
                };
                let dip = beat.cannot_since.map_or(0.0, cannot_dip);
                let faces = brighten(faces, LIT_BRIGHTEN * hover_lit);
                let faces = if dip > 0.0 {
                    blend_faces(faces, colors.ground, 0.35 * dip)
                } else {
                    faces
                };
                let (faces, focus_ring, focus_lift_px) = if let Some(focus) = tab_focus {
                    tab_focus_block_visual(focus, at, faces, colors)
                } else {
                    let f = match (&following, found, pending_screen, candidate_picker) {
                        (Some(following), _, _, _) => {
                            following.faces(StopOn::Block(at), faces, colors, rm).0
                        }
                        (None, Some(found), _, _) => {
                            faces_for(found.look(StopOn::Block(at)), faces, colors)
                        }
                        (None, None, Some(pending), _) => {
                            let look = if pending.block == at {
                                Look::Now
                            } else {
                                Look::Dim
                            };
                            features::faces(look, faces, colors)
                        }
                        (None, None, None, Some(_)) => features::faces(Look::Dim, faces, colors),
                        (None, None, None, None) => match (
                            lights,
                            explained.and_then(|ex| ex.look(scene, StopOn::Block(at))),
                        ) {
                            // Each light comes on in turn.
                            (Some(lights), _) => blend_faces(
                                features::faces(Look::Dim, faces, colors),
                                features::faces(Look::Done, faces, colors),
                                lights.share(scene.block(at).node, lights_t, rm),
                            ),
                            (None, Some(look)) => features::faces(look, faces, colors),
                            (None, None) => faces,
                        },
                    };
                    (f, None, 0.0)
                };
                // A block answers like a block: subtle tactile lift on hover
                // and crisp sink/spring on press. Motion: Less keeps it still
                // (color-only brightening / cannot dip).
                let block_lift_px = if rm {
                    0.0
                } else {
                    let lift_hover = if selected_here { 0.0 } else { beat.lit };
                    focus_lift_px + BLOCK_HOVER_LIFT_PX * lift_hover
                        - BLOCK_PRESS_SINK_PX * beat.sink
                };
                let block_shake_dx = beat.cannot_since.map_or(0.0, |ms| cannot_shake_dx(ms, rm));
                let before_box = ops.len();
                let shown = Shown {
                    area,
                    faces,
                    alpha: (raw * 5.0).min(1.0),
                    lift_px: block_lift_px,
                };
                box_ops(&mut ops, &view, &shown, Thing::Block(at));
                if let Some(ring_color) = focus_ring {
                    let mut lifted_area = area;
                    let outline: Vec<Pt> = box_outline(&view, &lifted_area)
                        .into_iter()
                        .map(|p| point(p.x, p.y - block_lift_px))
                        .collect();
                    let _ = &mut lifted_area;
                    let alpha = shown.alpha;
                    ops.push(DrawOp::Ring {
                        points: outline.clone(),
                        width: 7.0,
                        color: ring_color.opacity(0.18 * alpha),
                        what: Thing::FocusRing,
                    });
                    ops.push(DrawOp::Ring {
                        points: outline,
                        width: 1.8,
                        color: ring_color.opacity(0.95 * alpha),
                        what: Thing::FocusRing,
                    });
                }
                if block_shake_dx.abs() > 1e-4 {
                    for op in &mut ops[before_box..] {
                        *op = shift_op(op.clone(), point(block_shake_dx, 0.0));
                    }
                }
                // Bidirectional hover: hovering or selecting a 3D visual anchor
                // outlines its connected 3D block with a crisp accent ring.
                if screen_lit > 0.05 && pending_screen.is_none_or(|p| p.block != at) {
                    let outline: Vec<Pt> = box_outline(&view, &area)
                        .into_iter()
                        .map(|p| point(p.x, p.y - block_lift_px))
                        .collect();
                    let alpha = shown.alpha * screen_lit;
                    ops.push(DrawOp::Ring {
                        points: outline,
                        width: 1.8,
                        color: colors.accent.opacity(0.92 * alpha),
                        what: Thing::FocusRing,
                    });
                }
                // While pointing at the code behind a new screenshot, draw a
                // crisp accent outline around the suggested block (#285).
                if pending_screen.is_some_and(|p| p.block == at) {
                    let outline = box_outline(&view, &area);
                    let alpha = shown.alpha;
                    ops.push(DrawOp::Ring {
                        points: outline.clone(),
                        width: 7.0,
                        color: colors.accent.opacity(0.2 * alpha),
                        what: Thing::PendingScreen,
                    });
                    ops.push(DrawOp::Ring {
                        points: outline,
                        width: 1.8,
                        color: colors.accent.opacity(alpha),
                        what: Thing::PendingScreen,
                    });
                }
                // A function that changed since the person understood it
                // has a gold edge.
                if lights.is_some_and(|lights| lights.is_dim(scene.block(at).node)) {
                    let outline = box_outline(&view, &area);
                    let alpha = shown.alpha;
                    ops.push(DrawOp::Ring {
                        points: outline.clone(),
                        width: 7.0,
                        color: colors.warning.opacity(0.16 * alpha),
                        what: Thing::Dimmed(at),
                    });
                    ops.push(DrawOp::Ring {
                        points: outline,
                        width: 1.5,
                        color: colors.warning.opacity(alpha),
                        what: Thing::Dimmed(at),
                    });
                }
            }
            PartsItem::Bridge(b) => {
                let grow = if let (Some(matched), Some((_, _, share))) =
                    (transition_matched, mode.transition)
                {
                    if matched.bridges.contains(&b) {
                        1.0
                    } else {
                        share.clamp(0.0, 1.0)
                    }
                } else {
                    bridge_grow(t, bridge_rank(b), rm)
                };
                if grow <= 0.0 {
                    continue;
                }
                let mut area = scene.bridges[b].area;
                // It grows from the web app's end, at the larger `z`.
                let far = area.z + area.depth;
                area.depth *= grow;
                area.z = far - area.depth;
                let beat = item_beat(Target::Bridge(b)).unwrap_or_default();
                let lit_strength = bridge_lit_strength(b);
                let dip = beat.cannot_since.map_or(0.0, cannot_dip);
                let (faces, focus_bridge_lit) = if let Some(focus) = tab_focus {
                    tab_focus_bridge_visual(focus, b, colors.bridge, colors)
                } else {
                    let f = match &following {
                        Some(following) => {
                            faces_for(following.bridge_look_on(scene, b), colors.bridge, colors)
                        }
                        // The places found stand on the boxes; every bridge is dim.
                        None if found.is_some()
                            || pending_screen.is_some()
                            || candidate_picker.is_some() =>
                        {
                            faces_for(Look::Dim, colors.bridge, colors)
                        }
                        None if lights.is_some() => {
                            let lights = lights.expect("lights are on");
                            blend_faces(
                                features::faces(Look::Dim, colors.bridge, colors),
                                features::faces(Look::Done, colors.bridge, colors),
                                lights.bridge_share(scene, &scene.bridges[b], lights_t, rm),
                            )
                        }
                        None => match explained.and_then(|ex| ex.bridge_look(scene, b)) {
                            Some(look) => features::faces(look, colors.bridge, colors),
                            None => brighten(colors.bridge, LIT_BRIGHTEN * lit_strength),
                        },
                    };
                    (f, false)
                };
                let lit_strength = if focus_bridge_lit { 1.0 } else { lit_strength };
                let faces = if dip > 0.0 {
                    blend_faces(faces, colors.ground, 0.35 * dip)
                } else {
                    faces
                };
                let lift_px = if rm {
                    0.0
                } else {
                    BRIDGE_LIFT_PX * lit_strength - BRIDGE_PRESS_SINK_PX * beat.sink
                };
                let shake_dx = beat.cannot_since.map_or(0.0, |ms| cannot_shake_dx(ms, rm));
                let before_bridge = ops.len();
                let shown = Shown {
                    area,
                    faces,
                    alpha: (grow * 4.0).min(1.0),
                    lift_px,
                };
                box_ops(&mut ops, &view, &shown, Thing::Bridge(b));
                // A bridge answers by lighting along its length from the
                // sending end toward the server end.
                if lit_strength > 0.01
                    && following.is_none()
                    && found.is_none()
                    && pending_screen.is_none()
                    && candidate_picker.is_none()
                {
                    let top_y = area.y + area.height;
                    let mid_x = area.x + area.width / 2.0;
                    let z_start = area.z + area.depth;
                    let sweep = if rm { 1.0 } else { lit_strength };
                    let z_end = z_start - area.depth * sweep;
                    let p0 = view.at(mid_x, top_y, z_start);
                    let p1 = view.at(mid_x, top_y, z_end);
                    ops.push(DrawOp::Line {
                        from: point(p0.x, p0.y - lift_px),
                        to: point(p1.x, p1.y - lift_px),
                        width: 2.2,
                        color: mix(colors.bridge_word, colors.white, 0.55)
                            .opacity(0.85 * lit_strength * shown.alpha),
                        what: Thing::Bridge(b),
                    });
                }
                if shake_dx.abs() > 1e-4 {
                    for op in &mut ops[before_bridge..] {
                        *op = shift_op(op.clone(), point(shake_dx, 0.0));
                    }
                }
            }
        }
    }
    if bare {
        return Frame {
            ops,
            hits,
            notes: Vec::new(),
            view: Some(view),
            pointed,
            carry: None,
            cannot,
            hover_hull: None,
            tray: None,
            tray_well: None,
            screen_goals: Vec::new(),
        };
    }

    // A light travels along each bridge while idle. While a request is
    // followed, one runs along its bridge once when a step crosses it.
    for (b, bridge) in scene.bridges.iter().enumerate() {
        let light = match &following {
            Some(following) if following.way.bridge() == Some(b) => following.crossing_light(rm),
            Some(_) => None,
            None if found.is_some() => None,
            None => bridge_light(t, bridge_rank(b), rm),
        };
        let Some(light) = light else {
            continue;
        };
        let a = bridge.area;
        let along = 0.03 + 0.94 * light.position;
        let mut center = view.at(
            a.x + a.width / 2.0,
            a.y + a.height,
            a.z + a.depth * (1.0 - along),
        );
        if lit_bridge(b) && !rm {
            let beat = item_beat(Target::Bridge(b)).unwrap_or_default();
            center.y -= BRIDGE_LIFT_PX * bridge_lit_strength(b) - BRIDGE_PRESS_SINK_PX * beat.sink;
        }
        let s = light.strength;
        for (rx, ry, tint, alpha) in [
            (10.0, 6.5, colors.light, 0.18 * s),
            (6.0, 3.9, colors.light, 0.35 * s),
            (3.5, 2.3, mix(colors.light, colors.white, 0.6), 0.6 * s),
            (1.9, 1.3, colors.white, 0.95 * s),
        ] {
            ops.push(DrawOp::Ellipse {
                center,
                rx,
                ry,
                color: tint.opacity(alpha),
                what: Thing::Light(b),
            });
        }
    }

    // Names on the blocks, when they fit on the roof at this zoom, and
    // always on the block under the pointer. When zoomed out so block text
    // rects collide, cull lower-priority overlapping labels while always
    // keeping hovered, selected, walked, or warning-anchored labels visible.
    let by_feature = features::by_feature(scene);
    let warning_block = words.warning.as_ref().map(|w| w.spot.block);
    let said_warning_block = explained.and_then(|ex| ex.warning()).map(|w| w.block);
    struct BlockLabelCandidate {
        op: DrawOp,
        bounds: Bounds<f32>,
        priority: u8,
        natural_fit: bool,
        middle_y: f32,
        order: usize,
    }
    let mut block_labels: Vec<BlockLabelCandidate> = Vec::new();
    for (g, ground) in scene.grounds.iter().enumerate() {
        for (s, slab) in ground.slabs.iter().enumerate() {
            let slab_at = SlabRef { ground: g, slab: s };
            let (slab_grow, _) = rise(PartsItem::Slab(slab_at));
            for (b, block) in slab.blocks.iter().enumerate() {
                let at = BlockRef {
                    ground: g,
                    slab: s,
                    block: b,
                };
                let (grow, raw) = rise(PartsItem::Block(at));
                let alpha = ((raw - 0.55) / 0.45).clamp(0.0, 1.0);
                if alpha <= 0.0 {
                    continue;
                }
                let name = &words.blocks[g][s][b];
                if name.is_empty() {
                    continue;
                }
                let a = block.area;
                let keep_interpolated_y =
                    transition_matched.is_some_and(|matched| matched.blocks.contains(&block.node));
                let top = if keep_interpolated_y {
                    a.y + a.height * grow
                } else {
                    slab.area.y + slab.area.height * slab_grow + a.height * grow
                };
                // On the building, a window's name lies on its face; check face
                // visibility before shaping/measuring the label text.
                let Some(roof) = looks::name_face(&view, &a, top) else {
                    continue;
                };
                let width = measure.width(name, BLOCK_NAME_SIZE, FontWeight::NORMAL, true);
                let beat = item_beat(Target::Block(at)).unwrap_or_default();
                let selected_here = mode.selected == Some(Target::Block(at))
                    || coded == Some(Target::Block(at))
                    || pending_screen.is_some_and(|p| p.block == at)
                    || (picked(at.ground)
                        && edit.is_none_or(|edit| !edit.carrying || edit.block == Some(at)));
                let name_lift_px = if rm {
                    0.0
                } else {
                    let lift_hover = if selected_here { 0.0 } else { beat.lit };
                    BLOCK_HOVER_LIFT_PX * lift_hover - BLOCK_PRESS_SINK_PX * beat.sink
                };
                let name_shake_dx = beat.cannot_since.map_or(0.0, |ms| cannot_shake_dx(ms, rm));
                let pointed_here =
                    chosen(Target::Block(at)) || pending_screen.is_some_and(|p| p.block == at);
                let look = match (&following, found) {
                    (Some(following), _) => Some(following.block_look(at)),
                    (None, Some(found)) => Some(found.look(StopOn::Block(at))),
                    (None, None) => explained.and_then(|ex| ex.look(scene, StopOn::Block(at))),
                };
                let on_way = look.is_some_and(|look| look != Look::Dim);
                // A name lies inside its roof, a little smaller when the
                // roof is narrow. On the picture by feature every block keeps
                // its name. While a feature is walked the view frames its
                // stops large enough for their names (`walk_view`); a name
                // that would be drawn smaller than `WALK_NAME_FLOOR` is left
                // out, as in a narrow window are those of stops far from
                // the reader.
                let fitted = name_fit(&roof, width);
                let natural_fit = fitted.is_some();
                let (k, middle) = match fitted {
                    Some(fit) => fit,
                    None if walking => continue,
                    None if pointed_here || on_way || by_feature || signed.is_some() => {
                        (MIN_NAME_SHRINK, roof_middle(&roof))
                    }
                    None => continue,
                };
                if walking && BLOCK_NAME_SIZE * k < WALK_NAME_FLOOR - 1e-3 {
                    continue;
                }
                let (size_px, width) = (BLOCK_NAME_SIZE * k, width * k);
                // While walking, a name at or past the window's side, or
                // down among the keys, is left out whole.
                let left = middle.x - width / 2.0;
                let low = middle.y + size_px;
                if walking
                    && (left < SIDE_ROOM
                        || left + width > room.0 - SIDE_ROOM
                        || low > room.1 - PICTURE_BOTTOM)
                {
                    continue;
                }
                let color = match lights {
                    // Dim names stay readable; a lit one turns dark on its
                    // pale roof as its light comes on.
                    Some(lights) => mix(
                        lights::dim_words(colors),
                        name_color(Look::Done, colors),
                        lights.share(block.node, lights_t, rm),
                    ),
                    None => look.map_or(colors.text, |look| name_color(look, colors)),
                };
                let text_at = point(
                    middle.x - width / 2.0 + name_shake_dx,
                    middle.y - size_px * 9.0 / BLOCK_NAME_SIZE - name_lift_px,
                );
                let line_height = 18.0 * size_px / BLOCK_NAME_SIZE;
                let must_keep = pointed == Some(Target::Block(at))
                    || mode.selected == Some(Target::Block(at))
                    || coded == Some(Target::Block(at))
                    || edit.is_some_and(|e| e.block == Some(at))
                    || pending_screen.is_some_and(|p| p.block == at)
                    || (following.is_some() && on_way)
                    || warning_block == Some(at)
                    || said_warning_block == Some(at);
                let priority = if must_keep {
                    0
                } else if picked(at.ground) || on_way {
                    1
                } else {
                    2
                };
                let order = block_labels.len();
                block_labels.push(BlockLabelCandidate {
                    op: DrawOp::Text {
                        text: name.clone(),
                        at: text_at,
                        size: size_px,
                        line_height,
                        color: color.opacity(alpha),
                        weight: FontWeight::NORMAL,
                        mono: true,
                        // Dark letters on a lit roof keep a light edge, so the
                        // ends of a name stay readable where the roof narrows.
                        halo: if color.l < 0.5 {
                            Some(colors.white.opacity(0.85 * alpha))
                        } else {
                            pointed_here.then_some(colors.canvas.opacity(0.9 * alpha))
                        },
                        what: Thing::BlockName(at),
                    },
                    bounds: Bounds {
                        origin: text_at,
                        size: size(width, line_height),
                    },
                    priority,
                    natural_fit,
                    middle_y: middle.y,
                    order,
                });
            }
        }
    }
    let mut label_order: Vec<usize> = (0..block_labels.len()).collect();
    label_order.sort_by(|&a, &b| {
        let (la, lb) = (&block_labels[a], &block_labels[b]);
        la.priority
            .cmp(&lb.priority)
            .then_with(|| (!la.natural_fit).cmp(&(!lb.natural_fit)))
            .then_with(|| lb.middle_y.total_cmp(&la.middle_y))
            .then_with(|| la.order.cmp(&lb.order))
    });
    let mut keep_label = vec![false; block_labels.len()];
    let mut kept_block_rects: Vec<Bounds<f32>> = Vec::new();
    for idx in label_order {
        let cand = &block_labels[idx];
        if cand.priority == 0
            || !kept_block_rects
                .iter()
                .any(|other| overlaps(&cand.bounds, other, -1.0))
        {
            keep_label[idx] = true;
            kept_block_rects.push(cand.bounds);
        }
    }
    for (cand, keep) in block_labels.into_iter().zip(keep_label) {
        if keep {
            ops.push(cand.op);
        }
    }

    // File names beside the slabs, below the corner farthest left, or
    // where no block or bridge covers them. On a crowded ground a name
    // that would cover a name already there, or the ground's own name, is
    // left out (its blocks still say what they are).
    let mut name_room: Vec<Bounds<f32>> = ops
        .iter()
        .filter(|op| matches!(op.what(), Thing::BlockName(_)))
        .filter_map(|op| op_bounds(op, measure))
        .collect();
    // The notes' sentences, placed already, keep their room too.
    for plan in &plans {
        let (w, h) = plan.laid.size();
        name_room.push(Bounds {
            origin: note_origin(plan.text_at, plan.on_left, plan.laid.width),
            size: size(w, h),
        });
    }
    let mut placed_ground_names: Vec<Option<Pt>> = Vec::with_capacity(words.grounds.len());
    let mut ground_name_rects: Vec<Bounds<f32>> = Vec::with_capacity(words.grounds.len());
    for (g, name) in words.grounds.iter().enumerate() {
        let width = measure.width(name, GROUND_NAME_SIZE, FontWeight::BOLD, false);
        let placed = place_ground_name(
            scene,
            &view,
            g,
            width,
            &block_hulls,
            &ground_name_rects,
            room,
        );
        if let Some(at) = placed {
            let rect = Bounds {
                origin: at,
                size: size(width, GROUND_NAME_HEIGHT),
            };
            ground_name_rects.push(rect);
            name_room.push(rect);
        }
        placed_ground_names.push(placed);
    }
    let mut file_names: Vec<Bounds<f32>> = Vec::new();
    for (g, ground) in scene.grounds.iter().enumerate() {
        for (s, slab) in ground.slabs.iter().enumerate() {
            // A file whose one block stands for the whole file already
            // shows its name on that block; once is enough.
            if matches!(slab.blocks.as_slice(), [only] if only.node == slab.file) || !slab.drawn {
                continue;
            }
            let at = SlabRef { ground: g, slab: s };
            let (_, raw) = rise(PartsItem::Slab(at));
            let alpha = ((raw - 0.55) / 0.45).clamp(0.0, 1.0);
            if alpha <= 0.0 {
                continue;
            }
            let a = slab.area;
            let corners = [
                view.at(a.x, a.y, a.z),
                view.at(a.x + a.width, a.y, a.z),
                view.at(a.x + a.width, a.y, a.z + a.depth),
                view.at(a.x, a.y, a.z + a.depth),
            ];
            let name = &words.files[g][s];
            let width = measure.width(name, FILE_NAME_SIZE, FontWeight::NORMAL, true);
            let Some(place) =
                file_name_place_bounded(&corners, width, &block_hulls, &bridge_hulls, name_sides)
            else {
                continue;
            };
            let bounds = Bounds {
                origin: place,
                size: size(width, 18.0),
            };
            if name_room
                .iter()
                .chain(file_names.iter())
                .any(|other| overlaps(&bounds, other, 0.0))
            {
                continue;
            }
            file_names.push(bounds);
            ops.push(DrawOp::Text {
                text: name.clone(),
                at: place,
                size: FILE_NAME_SIZE,
                line_height: 18.0,
                // A step quieter than the names on the blocks, as on
                // board A1.
                color: mix(colors.text_quiet, colors.canvas, 0.25)
                    .opacity(alpha * if dims { 0.45 } else { 1.0 }),
                weight: FontWeight::NORMAL,
                mono: true,
                halo: Some(colors.canvas.opacity(0.9 * alpha)),
                what: Thing::FileName(at),
            });
        }
    }

    // Inside the picture: between the top line and the keys, and a little
    // in from the window's sides, so no name touches an edge.
    let inside_picture = |area: &Bounds<f32>| {
        let top = picture_top.unwrap_or(PICTURE_TOP) - 24.0;
        let bottom = room.1 - PICTURE_BOTTOM + 24.0;
        area.origin.x >= SIDE_ROOM
            && area.origin.x + area.size.width <= fit_width.unwrap_or(room.0) - SIDE_ROOM
            && area.origin.y >= top
            && area.origin.y + area.size.height <= bottom
    };

    // Each ground's name, below its front left edge, in the part's color.
    // On a picture by feature, each part's name once, below the front
    // left edge of all its strips (board B2); the features' names lie on
    // the strips.
    for (g, ground) in scene.grounds.iter().enumerate() {
        let Some(at) = placed_ground_names.get(g).copied().flatten() else {
            continue;
        };
        // While the view frames a walked feature's stops, a name that
        // falls outside the picture (into the top line, the keys or past
        // an edge) is left out.
        if mode.walk_view.is_some() {
            let width = measure.width(&words.grounds[g], GROUND_NAME_SIZE, FontWeight::BOLD, false);
            let area = Bounds {
                origin: at,
                size: size(width, 26.0),
            };
            if !inside_picture(&area) {
                continue;
            }
        }
        let arrive = if rm {
            1.0
        } else {
            crate::anim::ease_out_cubic(
                ((t - (GROUND_NAME_START + 0.08 * g as f32)) / 0.4).clamp(0.0, 1.0),
            )
        };
        if arrive <= 0.0 {
            continue;
        }
        let tint = colors.part_color(ground.side);
        let rim_lit = ground_lit_strength(g);
        let tint = if rim_lit > 0.01 {
            mix(tint, colors.white, 0.5 * rim_lit)
        } else {
            tint
        };
        ops.push(DrawOp::Text {
            text: words.grounds[g].clone(),
            at,
            size: GROUND_NAME_SIZE,
            line_height: 26.0,
            color: tint.opacity(arrive),
            weight: FontWeight::BOLD,
            mono: false,
            halo: None,
            what: Thing::GroundName(g),
        });
    }

    let typed_name = edit.and_then(|edit| Some((edit.ground, edit.typing?)));
    let mut picked_name = None;
    if let Some(said) = explained.and_then(|ex| ex.words) {
        let names_start = ops.len();
        let boxes = looks::feature_name_ops(
            &mut ops,
            scene,
            &view,
            said,
            colors,
            measure,
            typed_name,
            |g| {
                // With the lights on, the name of a feature not lit yet is
                // dim.
                let dim = match (lights, scene.grounds[g].feature) {
                    (Some(lights), Some(f)) if !lights.lit_features.contains(&f) => UNLIT_NAME,
                    _ => 1.0,
                };
                dim * if rm || transition_matched.is_some() {
                    1.0
                } else {
                    crate::anim::ease_out_cubic(
                        ((t - (GROUND_NAME_START + 0.08 * g as f32)) / 0.4).clamp(0.0, 1.0),
                    )
                }
            },
        );
        // Apply smooth hover/press/cannot feel to feature names using the
        // shared `ItemTracker` beats (color-only under Motion: Less).
        for op in &mut ops[names_start..] {
            if let DrawOp::Text {
                at,
                color,
                what: Thing::FeatureName(g),
                ..
            } = op
            {
                let beat = item_beat(Target::Feature(*g)).unwrap_or_default();
                let lit = item_lit(Target::Feature(*g), pointed == Some(Target::Feature(*g)));
                if lit > 0.01 {
                    *color = mix(*color, colors.white, 0.32 * lit);
                }
                if !rm {
                    at.y -= FEATURE_NAME_HOVER_LIFT_PX * beat.lit
                        - FEATURE_NAME_PRESS_SINK_PX * beat.sink;
                }
                if let Some(ms) = beat.cannot_since {
                    at.x += cannot_shake_dx(ms, rm);
                    let dip = cannot_dip(ms);
                    *color = color.opacity((1.0 - 0.45 * dip).clamp(0.25, 1.0));
                }
            }
        }
        // A name the window would cut (the view frames a walked
        // feature's stops) is left out whole, and so is one that falls into
        // the top line or the keys.
        let width = fit_width.unwrap_or(room.0);
        let cut: Vec<usize> = boxes
            .iter()
            .filter(|(_, area)| {
                area.origin.x < 0.0
                    || area.origin.x + area.size.width > width
                    || (mode.walk_view.is_some() && !inside_picture(area))
            })
            .map(|(g, _)| *g)
            .collect();
        ops.retain(
            |op| !matches!(op, DrawOp::Text { what: Thing::FeatureName(g), .. } if cut.contains(g)),
        );
        let mut boxes: Vec<(usize, Bounds<f32>)> = boxes
            .into_iter()
            .filter(|(g, _)| !cut.contains(g))
            .collect();
        // Screen-space vertical de-overlap pass: prevent orbited feature names
        // from smashing into an unreadable pile or entering the top-left
        // headline safe zone.
        if mode.walk_view.is_none() {
            deoverlap_feature_names(
                &mut boxes,
                &mut ops[names_start..],
                line_bounds,
                room.1 - PICTURE_BOTTOM,
            );
        }
        picked_name = edit.and_then(|edit| boxes.iter().find(|(g, _)| *g == edit.ground).copied());
        // A click on a feature's name walks it.
        for (g, area) in boxes {
            hits.push(Hit {
                target: Target::Feature(g),
                area,
                group: 0,
            });
        }
    }

    // The white sign of each command, coming with its block as its name
    // does.
    // The top of each command's drawn sign, by slab: a flag stands on it.
    let mut sign_tops: Vec<Option<Pt>> = Vec::new();
    if let Some(said) = signed {
        // While a command is followed the picture is smaller: a dim sign
        // that would cover a sign kept before it, or a name, is left out.
        // The followed command's sign is kept first; if it covers a name,
        // it reaches to the other side of its post when that side is clear.
        let mut places = crate::canvas::parts_commands::sign_places(scene, &view, said, measure);
        let mut kept: Vec<Bounds<f32>> = Vec::new();
        let mut left_out = vec![false; said.signs.len()];
        if following.is_some() || code_shows {
            let names: Vec<Bounds<f32>> = ops
                .iter()
                .filter(|op| {
                    matches!(
                        op.what(),
                        Thing::BlockName(_) | Thing::FileName(_) | Thing::GroundName(_)
                    )
                })
                .filter_map(|op| op_bounds(op, measure))
                .collect();
            let order = lit_slab
                .into_iter()
                .chain((0..places.len()).filter(|&slab| Some(slab) != lit_slab));
            for slab in order {
                let Some(Some(place)) = places.get(slab).copied() else {
                    continue;
                };
                let covers = |b: &Bounds<f32>| {
                    kept.iter()
                        .chain(names.iter())
                        .any(|other| overlaps(b, other, 2.0))
                };
                if !covers(&place.bounds) {
                    kept.push(place.bounds);
                } else if Some(slab) != lit_slab {
                    left_out[slab] = true;
                } else {
                    let other_side = place.mirrored();
                    let place = if covers(&other_side.bounds) {
                        place
                    } else {
                        other_side
                    };
                    places[slab] = Some(place);
                    kept.push(place.bounds);
                }
            }
        }
        let shown = |slab: usize| -> (f32, f32) {
            if left_out.get(slab).copied().unwrap_or(false) {
                return (0.0, 0.0);
            }
            let (_, raw) = rise(PartsItem::Block(BlockRef {
                ground: 0,
                slab,
                block: 0,
            }));
            let come_in = ((raw - 0.55) / 0.45).clamp(0.0, 1.0);
            let alpha = match lit_slab {
                Some(lit) if lit != slab => come_in * SIGN_DIM,
                _ => come_in,
            };
            (alpha, come_in)
        };
        let places =
            crate::canvas::parts_commands::sign_ops(&mut ops, places, said, colors, &shown);
        sign_tops = places
            .iter()
            .enumerate()
            .map(|(slab, place)| {
                place
                    .filter(|_| shown(slab).0 > 0.0)
                    .map(|place| point(place.top.x, place.bounds.origin.y))
            })
            .collect();
        // A click on a sign follows its command, as Enter does; on a
        // command that leads nowhere it opens its code.
        for (slab, place) in places.iter().enumerate() {
            // A sign left out is not there to click.
            let Some(place) = place.filter(|_| following.is_none() && !left_out[slab]) else {
                continue;
            };
            let from = BlockRef {
                ground: 0,
                slab,
                block: 0,
            };
            let target = scene
                .bridges
                .iter()
                .position(|bridge| bridge.from_block == Some(from))
                .map_or(Target::Block(from), Target::Bridge);
            hits.push(Hit {
                target,
                area: place.bounds,
                group: 0,
            });
        }
    }

    // A tag on each bridge: its method and path, where it covers no block,
    // no name and no other tag, as near as it can to the gap between the
    // grounds. A long path is shortened if that lets it fit; a tag with no
    // free place is left out at rest and still shows on hover (#512).
    // A command-line tool's bridges carry no tag: the signs name them.
    let tagged = if signed.is_some() {
        0
    } else {
        scene.bridges.len()
    };
    let mut names_here: Vec<Bounds<f32>> = ops
        .iter()
        .filter(|op| {
            matches!(
                op.what(),
                Thing::BlockName(_)
                    | Thing::FileName(_)
                    | Thing::GroundName(_)
                    | Thing::FeatureName(_)
            )
        })
        .filter_map(|op| op_bounds(op, measure))
        .collect();
    for plan in &plans {
        let (w, h) = plan.laid.size();
        names_here.push(Bounds {
            origin: note_origin(plan.text_at, plan.on_left, plan.laid.width),
            size: size(w, h),
        });
    }
    if let Some(following) = &following {
        for number in 0..following.way.stops.len() {
            let area = match following.way.flag_on(number) {
                StopOn::Block(at) => scene.block(at).area,
                StopOn::Slab(at) => scene.slab(at).area,
                StopOn::Nowhere => continue,
            };
            names_here.push(crate::canvas::parts_found::flag_bounds(flag_foot(
                &view, &area,
            )));
        }
    }
    let followed_bridge = following.as_ref().and_then(|f| f.way.bridge());
    let must_show_tag = |b: usize| lit_bridge(b) || followed_bridge == Some(b);
    let mut tag_order: Vec<usize> = (0..scene.bridges.len().min(tagged)).collect();
    tag_order.sort_by_key(|&b| !must_show_tag(b));
    let placed_tags = place_tags(
        scene,
        &view,
        words,
        &names_here,
        Some(name_sides),
        &tag_order,
        must_show_tag,
        |b| if lit_bridge(b) { BRIDGE_LIFT_PX } else { 0.0 },
        &block_hulls,
        measure,
    );
    for b in tag_order {
        let rank = bridge_rank(b) as f32;
        let arrive = if rm {
            1.0
        } else {
            crate::anim::ease_out_cubic(span(t, TAG_START + rank * TAG_STEP, TAG_LEN))
        };
        if arrive <= 0.0 {
            continue;
        }
        let Some(place) = &placed_tags[b] else {
            continue;
        };
        let mut bounds = place.bounds;
        bounds.origin.y += (1.0 - arrive) * 3.0;
        let origin = bounds.origin;
        let tag = &place.text;
        let lit = lit_bridge(b);
        // A click on a tag follows its request.
        hits.push(Hit {
            target: Target::Bridge(b),
            area: bounds,
            group: 0,
        });
        let look = match (&following, found) {
            (Some(following), _) => Some(following.bridge_look_on(scene, b)),
            (None, Some(_)) => Some(Look::Dim),
            // The feature being read lights its tags; a done one keeps
            // them as they are.
            (None, None) => match explained.and_then(|ex| ex.bridge_look(scene, b)) {
                Some(Look::Now) => Some(Look::Lit),
                Some(Look::Done) => None,
                other => other,
            },
        };
        let (fill, border, words_color) = match look {
            Some(Look::Lit) => (colors.bridge_word, None, colors.canvas),
            Some(_) => (
                colors.tag_fill,
                Some(colors.tag_edge.opacity(0.5)),
                colors.text_quiet.opacity(0.45),
            ),
            None if lit => (
                colors.tag_fill,
                Some(colors.bridge_word.opacity(0.8)),
                colors.text,
            ),
            None => (colors.tag_fill, Some(colors.tag_edge), colors.text_quiet),
        };
        ops.push(DrawOp::Rect {
            bounds,
            radius: TAG_HEIGHT / 2.0,
            fill: fill.opacity(arrive),
            border: border.map(|border| border.opacity(arrive)),
            what: Thing::Tag(b),
        });
        ops.push(DrawOp::Text {
            text: tag.clone(),
            at: point(origin.x + 9.0, origin.y),
            size: TAG_SIZE,
            line_height: TAG_HEIGHT,
            color: words_color.opacity(arrive),
            weight: FontWeight::NORMAL,
            mono: true,
            halo: None,
            what: Thing::Tag(b),
        });
    }

    // The numbered flags on the stops of a followed request. A flag whose
    // disc would cover a name, a command's sign, or another flag, stands
    // on a longer pole.
    if let Some(following) = &following {
        use crate::canvas::parts_follow::{FLAG_POLE, FLAG_RADIUS};
        let names: Vec<Bounds<f32>> = ops
            .iter()
            .filter(|op| {
                matches!(
                    op.what(),
                    Thing::BlockName(_)
                        | Thing::FileName(_)
                        | Thing::FeatureName(_)
                        | Thing::GroundName(_)
                        | Thing::Sign(_)
                )
            })
            .filter_map(|op| op_bounds(op, measure))
            .collect();
        let mut discs: Vec<Bounds<f32>> = Vec::new();
        let disc_at = |roof: Pt, pole: f32| {
            let r = FLAG_RADIUS + 2.0;
            Bounds {
                origin: point(roof.x - r, roof.y - pole - FLAG_RADIUS - r),
                size: size(2.0 * r, 2.0 * r),
            }
        };
        // The disc last drawn on each place, for the flags that share it.
        let mut last_on: Vec<(StopOn, Bounds<f32>)> = Vec::new();
        let one_flag = matches!(
            following.way.source,
            crate::canvas::parts_follow::WaySource::Lesson(_)
                | crate::canvas::parts_follow::WaySource::Change
        );
        for number in 0..following.way.stops.len() {
            if one_flag && number != following.stop {
                continue;
            }
            // A stop with no place of its own borrows a neighbor's, so no
            // number is missing.
            let on = following.way.flag_on(number);
            let area = match on {
                StopOn::Block(at) => scene.block(at).area,
                StopOn::Slab(at) => scene.slab(at).area,
                StopOn::Nowhere => continue,
            };
            // On a command's block with a sign, the flag stands on the
            // sign, as its post goes on.
            let on_sign = match on {
                StopOn::Block(at) if at.ground == 0 => sign_tops.get(at.slab).copied().flatten(),
                _ => None,
            };
            let roof = on_sign.unwrap_or_else(|| flag_foot(&view, &area));
            // No disc rises into the top line, and none covers another.
            let fits = |disc: &Bounds<f32>, clear_of: &[&[Bounds<f32>]]| {
                disc.origin.y >= line_origin.y + line_h
                    && !clear_of
                        .iter()
                        .flat_map(|list| list.iter())
                        .any(|other| overlaps(disc, other, 0.0))
            };
            // A flag that shares its place stands right beside the flag
            // before it there, on no pole of its own: 1 2 3 in a row.
            let beside = last_on
                .iter()
                .rev()
                .find(|(place, _)| *place == on)
                .map(|(_, disc)| {
                    let foot = point(
                        disc.origin.x + disc.size.width * 1.5,
                        disc.origin.y + disc.size.height / 2.0 + FLAG_RADIUS,
                    );
                    (foot, 0.0)
                })
                .filter(|&(foot, pole)| fits(&disc_at(foot, pole), &[&names, &discs]));
            // Else a longer pole: up to five flags fit above one another.
            // Last a shorter one, for a place so near the top line that
            // even the usual pole would rise into it.
            let poles = || {
                (0..10)
                    .map(|k| FLAG_POLE + 12.0 * k as f32)
                    .chain([FLAG_POLE / 2.0, 0.0])
                    .map(|pole| (roof, pole))
            };
            // Clear of names, signs and flags; if a roof sits tightly between
            // the top line and a nearby name, sidestep slightly along it before
            // settling for clear of the other flags alone.
            let sidesteps = || {
                [FLAG_POLE, FLAG_POLE / 2.0, 0.0]
                    .into_iter()
                    .flat_map(move |pole| {
                        [16.0_f32, -16.0, 28.0, -28.0]
                            .into_iter()
                            .map(move |dx| (point(roof.x + dx, roof.y), pole))
                    })
            };
            let (foot, pole) = beside
                .or_else(|| {
                    poles().find(|&(foot, pole)| fits(&disc_at(foot, pole), &[&names, &discs]))
                })
                .or_else(|| {
                    sidesteps().find(|&(foot, pole)| {
                        let disc = disc_at(foot, pole);
                        disc.origin.x >= 0.0
                            && disc.origin.x + disc.size.width <= room.0
                            && fits(&disc, &[&names, &discs])
                    })
                })
                .or_else(|| poles().find(|&(foot, pole)| fits(&disc_at(foot, pole), &[&discs])))
                .unwrap_or((roof, FLAG_POLE));
            discs.push(disc_at(foot, pole));
            last_on.push((on, disc_at(foot, pole)));
            flag_ops(&mut ops, following, number, foot, pole, colors, measure, rm);
        }
    }
    // The numbered flags on the found places.
    if let Some(found) = found {
        for (number, place) in found.places.iter().enumerate() {
            let area = match place.on {
                StopOn::Block(at) => scene.block(at).area,
                StopOn::Slab(at) => scene.slab(at).area,
                StopOn::Nowhere => continue,
            };
            let roof = flag_foot(&view, &area);
            crate::canvas::parts_found::flag_ops(&mut ops, found, number, roof, colors, measure);
        }
    }
    // Clickable A/B/C/D choice badges for Quiz and Catch-Up question focus.
    if let Some(quiz) = tab_focus.and_then(|focus| match focus {
        crate::canvas::parts::TabFocus::Quiz(q)
        | crate::canvas::parts::TabFocus::CatchUp(crate::canvas::parts::CatchUpFocus::Question(
            q,
        )) => Some(q),
        _ => None,
    }) {
        draw_quiz_badges(
            &mut ops, &mut hits, scene, &view, quiz, pointer, room, colors, measure,
        );
    }

    // When zoomed or orbited so blocks or labels project into the top-left
    // headline rect, paint a soft theme-bg backing scrim behind the headline
    // (no outer blur halo) so the headline stays 100% legible.
    if line_w > 0.0 && line_h > 0.0 {
        let intruded = ops.iter().any(|op| {
            matches!(
                op.what(),
                Thing::Ground(_)
                    | Thing::Slab(_)
                    | Thing::Block(_)
                    | Thing::Bridge(_)
                    | Thing::BlockName(_)
                    | Thing::FileName(_)
                    | Thing::GroundName(_)
                    | Thing::FeatureName(_)
                    | Thing::Tag(_)
                    | Thing::Sign(_)
            ) && op_bounds(op, measure).is_some_and(|b| overlaps(&b, &line_bounds, 0.0))
        });
        if intruded {
            let scrim_bounds = Bounds {
                origin: point(
                    (line_bounds.origin.x - 10.0).max(4.0),
                    (line_bounds.origin.y - 6.0).max(4.0),
                ),
                size: size(
                    line_bounds.size.width + 20.0,
                    line_bounds.size.height + 12.0,
                ),
            };
            ops.push(DrawOp::Rect {
                bounds: scrim_bounds,
                radius: 10.0,
                fill: colors.canvas.opacity(0.86),
                border: Some(colors.tag_edge.opacity(0.4)),
                what: Thing::HeadlineScrim,
            });
        }
    }

    // Compact clickable warning/note pill for a walk stop.
    if let Some((label, has_warning, pill_bounds)) = &walk_warning_pill {
        let hovered = pointed == Some(Target::WalkWarningPill);
        let accent = if *has_warning {
            colors.claim
        } else {
            colors.text_quiet
        };
        ops.push(DrawOp::Rect {
            bounds: *pill_bounds,
            radius: pill_bounds.size.height / 2.0,
            fill: accent.opacity(if hovered { 0.22 } else { 0.14 }),
            border: Some(accent.opacity(if hovered { 0.72 } else { 0.45 })),
            what: Thing::WalkWarningPill,
        });
        ops.push(DrawOp::Text {
            text: label.clone(),
            at: point(
                pill_bounds.origin.x + 11.0,
                pill_bounds.origin.y + (pill_bounds.size.height - 16.0) / 2.0,
            ),
            size: 12.0,
            line_height: 16.0,
            color: accent,
            weight: FontWeight::MEDIUM,
            mono: false,
            halo: None,
            what: Thing::WalkWarningPill,
        });
    }

    // The mark under the agent's words.
    if let Some((pieces, laid, origin)) = &mark {
        let alpha = if rm {
            1.0
        } else {
            // Under the headline: after its words have come.
            crate::anim::ease_out_cubic(span(t, crate::anim::motion::TOP_LINE_WORDS.end, 0.4))
        };
        text_ops(
            &mut ops,
            laid,
            pieces,
            *origin,
            |_| (alpha, 0.0),
            if explained.is_some_and(|ex| ex.out_of_date().is_some()) {
                Thing::Gone
            } else {
                Thing::Mark
            },
        );
    }
    if let Some((pieces, laid, origin)) = &left_out {
        let alpha = if rm {
            1.0
        } else {
            // Under the headline: after its words have come.
            crate::anim::ease_out_cubic(span(t, crate::anim::motion::TOP_LINE_WORDS.end, 0.4))
        };
        text_ops(
            &mut ops,
            laid,
            pieces,
            *origin,
            |_| (alpha, 0.0),
            Thing::LeftOut,
        );
    }

    // The agent's warning on its stub, and a check on each feature done.
    if let Some(ex) = explained.filter(|_| following.is_none()) {
        if let Some(warning) = ex.warning() {
            looks::stub_ops(&mut ops, scene, &view, warning, colors);
        }
        for at in ex.checked(scene) {
            let roof = flag_foot(&view, &scene.block(at).area);
            crate::canvas::parts_follow::check_flag_ops(&mut ops, roof, at.ground, colors);
        }
    }

    // The notes.
    let pointed_group = pointed_hit
        .filter(|hit| matches!(hit.target, Target::Word(_)))
        .map(|hit| hit.group);
    let mut notes = Vec::new();
    let lifted_bridge = scene
        .bridges
        .len()
        .checked_sub(1)
        .filter(|&last| lit_bridge(last));
    for plan in &mut plans {
        if plan.kind == NoteKind::Bridge && lifted_bridge.is_some() {
            plan.anchor.y -= BRIDGE_LIFT_PX;
        }
    }
    for (number, plan) in plans.iter().enumerate() {
        let arrival = note_arrival(t - NOTE_STAGGER * number as f32, rm);
        let what = Thing::Note(plan.kind);
        let origin = note_origin(plan.text_at, plan.on_left, plan.laid.width);
        for &anchor in std::iter::once(&plan.anchor).chain(&plan.more) {
            if arrival.line > 0.0 {
                let to = point(
                    anchor.x + (plan.text_at.x - anchor.x) * arrival.line,
                    anchor.y + (plan.text_at.y - anchor.y) * arrival.line,
                );
                let color = match plan.kind {
                    NoteKind::Said(_) => colors.claim.opacity(0.8),
                    NoteKind::Changed(_) | NoteKind::Dimmed(_) => colors.warning.opacity(0.8),
                    _ => colors.note_line,
                };
                ops.push(DrawOp::Line {
                    from: anchor,
                    to,
                    width: 1.0,
                    color,
                    what,
                });
            }
            if arrival.dot > 0.0 {
                let radius = DOT_RADIUS * arrival.dot;
                ops.push(DrawOp::Ellipse {
                    center: anchor,
                    rx: radius,
                    ry: radius,
                    color: colors.text.opacity(arrival.dot),
                    what,
                });
            }
        }
        let words_alpha = arrival.words;
        if matches!(plan.kind, NoteKind::Warning | NoteKind::Said(_)) && words_alpha.opacity > 0.01
        {
            let (w, h) = plan.laid.size();
            let backing = note_backing_bounds(Bounds {
                origin: point(origin.x, origin.y + words_alpha.rise_px),
                size: size(w, h),
            });
            let fill =
                mix(colors.canvas, colors.tag_fill, 0.55).opacity(0.88 * words_alpha.opacity);
            let border = match plan.kind {
                NoteKind::Said(_) => colors.claim.opacity(0.35 * words_alpha.opacity),
                _ => colors.tag_edge.opacity(0.75 * words_alpha.opacity),
            };
            ops.push(DrawOp::Rect {
                bounds: backing,
                radius: NOTE_BACKING_RADIUS,
                fill,
                border: Some(border),
                what: Thing::NoteBacking(plan.kind),
            });
        }
        text_ops(
            &mut ops,
            &plan.laid,
            &plan.pieces,
            origin,
            |_| (words_alpha.opacity, words_alpha.rise_px),
            what,
        );
        let (first, last) = note_groups[number];
        let in_note = pointed_group.filter(|g| *g > first && *g <= last);
        let note_word_lit = in_note
            .and_then(|g| hits.iter().find(|hit| hit.group == g))
            .map_or(0.0, |hit| item_lit(hit.target, true));
        underline_ops(
            &mut ops,
            &hits,
            in_note,
            note_word_lit,
            rm,
            |hit| {
                let color = match hit.target {
                    Target::Word(Names::Bridges) => colors.bridge_word,
                    Target::Word(Names::Answering) => colors.server,
                    _ => colors.web_app,
                };
                (color.opacity(words_alpha.opacity), NOTE_SIZE)
            },
            what,
        );
        let (w, h) = plan.laid.size();
        notes.push(NoteOut {
            kind: plan.kind,
            anchor: plan.anchor,
            text_at: plan.text_at,
            goal: plan.goal,
            bounds: Bounds {
                origin,
                size: size(w, h),
            },
            on_left: plan.on_left,
        });
    }

    // Visual anchors standing on thin posts above their blocks (Map, Story,
    // Walkthroughs, Quiz, CLI, and Notebooks).
    let mut screen_goals: Vec<(i64, Pt)> = Vec::new();
    if !active_screens.is_empty() {
        let hovered_block = match pointed.or(mode.selected).or(coded) {
            Some(Target::Block(at)) => Some(at),
            _ => None,
        };
        let screen_row_bounds = if let Some(tray) = &tray {
            Bounds {
                origin: point(0.0, tray.drawn.origin.y.min(row_bounds.origin.y)),
                size: size(
                    room.0,
                    (room.1 - tray.drawn.origin.y).max(row_bounds.size.height),
                ),
            }
        } else if has_tab_focus {
            Bounds {
                origin: point(0.0, (room.1 - 104.0).max(0.0)),
                size: size(room.0, 104.0),
            }
        } else {
            row_bounds
        };
        let story_exclusion = matches!(tab_focus, Some(crate::canvas::parts::TabFocus::Story(_)))
            .then(|| crate::canvas::screens::story_exclusion_bounds(room));
        let screen_out = crate::canvas::screens::emit_screens(
            &mut ops,
            &mut hits,
            &crate::canvas::screens::ScreenEmit {
                scene,
                view: &view,
                colors,
                room,
                line_bounds,
                row_bounds: screen_row_bounds,
                t,
                reduce_motion: rm,
                pointer,
                pointed,
                selected: selected_screen,
                hovered_block,
                items: mode.items,
                orbiting: mode.orbiting,
                story_exclusion,
                screen_anchors: mode.screen_anchors,
                emphasized_ids: (!emphasized_screen_ids.is_empty())
                    .then_some(emphasized_screen_ids.as_slice()),
                suppress_callouts: has_tab_focus || following.is_some(),
                suppress_local_note: has_tab_focus || following.is_some(),
                active: &active_screens,
                block_hulls: Some(&block_hulls),
                bridge_hulls: Some(&bridge_hulls),
            },
            measure,
        );
        if let Some(screen_hit) = screen_out.hovered {
            pointed = Some(screen_hit);
        }
        screen_goals = screen_out.goals;
    }

    // Point-at-code callout while adding a screenshot (#285).
    if let Some(pending) = pending_screen {
        crate::canvas::screens::emit_pending_screen(
            &mut ops,
            &crate::canvas::screens::PendingEmit {
                scene,
                view: &view,
                colors,
                room,
                line_bounds,
                row_bounds,
                pending,
            },
            measure,
        );
    }

    // "found in your project" candidate list while adding a screenshot (#286).
    if let Some(picker) = candidate_picker {
        if let Some(cand_hit) = crate::canvas::screens::emit_candidate_picker(
            &mut ops,
            &mut hits,
            &crate::canvas::screens::CandidatePickerEmit {
                colors,
                room,
                line_bounds,
                row_bounds,
                pointer,
                picker,
            },
            measure,
        ) {
            pointed = Some(cand_hit);
        }
    }

    // The top line: word by word, then the accent sweeps over the name.
    let groups = line.words.iter().map(|word| word.group).max().unwrap_or(1);
    let first_group = line.words.first().map_or(1, |word| word.group);
    let sweep = accent_sweep(t, motion_sweep_start(), rm);
    for word in &line.words {
        let piece = &line_pieces[word.piece];
        let arrival = word_arrival(
            TOP_LINE_WORDS,
            word.group - first_group,
            groups - first_group + 1,
            t,
            rm,
        );
        if arrival.opacity <= 0.0 {
            continue;
        }
        let at = point(
            line_origin.x + word.x,
            line_origin.y + word.row as f32 * title_height + arrival.rise_px,
        );
        let accent = piece.names == Some(Names::Project);
        if accent && sweep < 1.0 {
            // The accent arrives from the left: each letter takes it when
            // the sweep passes it, with a soft edge.
            let soft = 0.3;
            let edge = -soft + sweep * (1.0 + soft);
            let mut x = at.x;
            let total = word.width.max(1.0);
            for ch in word.text.chars() {
                let letter = ch.to_string();
                let w = measure.width(&letter, piece.size, piece.weight(), false);
                let place = (x + w / 2.0 - at.x) / total;
                let share = ((edge + soft - place) / soft).clamp(0.0, 1.0);
                ops.push(DrawOp::Text {
                    text: letter,
                    at: point(x, at.y),
                    size: piece.size,
                    line_height: title_height,
                    color: mix(colors.text, piece.color, share).opacity(arrival.opacity),
                    weight: piece.weight(),
                    mono: false,
                    halo: None,
                    what: Thing::TopLine,
                });
                x += w;
            }
            continue;
        }
        ops.push(DrawOp::Text {
            text: word.text.clone(),
            at,
            size: piece.size,
            line_height: title_height,
            color: piece.color.opacity(arrival.opacity),
            weight: piece.weight(),
            mono: piece.mono,
            halo: None,
            what: Thing::TopLine,
        });
    }
    let line_group = pointed_group.filter(|g| {
        hits.iter()
            .any(|hit| hit.group == *g && contains(&line_bounds, hit.area.origin))
    });
    let line_word_lit = line_group
        .and_then(|g| hits.iter().find(|hit| hit.group == g))
        .map_or(0.0, |hit| item_lit(hit.target, true));
    underline_ops(
        &mut ops,
        &hits,
        line_group,
        line_word_lit,
        rm,
        |_| (colors.accent, title_size),
        Thing::TopLine,
    );

    // At the last stop of a feature's walk: the framed clickable input box.
    if let Some((explain, origin)) = walk_explain {
        walk_explain_ops(
            &mut ops,
            explain,
            origin,
            LINE_WIDTH.min(room.0 - 2.0 * LEFT),
            pointed == Some(Target::WalkExplainInput),
            colors,
            t,
            rm,
            measure,
        );
    }

    // The paragraph to say out loud.
    if let (Some((pieces, laid, origin)), Some(view)) = (&said, lights) {
        let arrive = view.said_arrival(lights_t, rm);
        text_ops(
            &mut ops,
            laid,
            pieces,
            *origin,
            |_| (arrive, (1.0 - arrive) * 6.0),
            Thing::Said,
        );
    }
    // The tray of the step's code: glass over the picture, then the code.
    let tray_code = match &tray {
        Some(tray) => {
            let origin = tray_origin(tray.from, scene, &view).unwrap_or_else(|| {
                point(
                    tray.target.origin.x + tray.target.size.width / 2.0,
                    tray.target.origin.y,
                )
            });
            let shape = tray.shape(origin, rm);
            // A block's code keeps a thin line from the block to the tray's
            // top edge, as the notes do, once the drop has landed.
            if let (TrayFrom::Block(_), Some((shape, _, glass))) = (tray.from, shape) {
                let landed = (tray.code * glass).min(1.0);
                if landed > 0.0 && origin.y < shape.origin.y {
                    // Not through a ground's name or a file's name: the line
                    // leans along the tray's edge as little as it takes to
                    // pass them all, and if every line crosses some file
                    // name, any crossed file name moves to another free
                    // place around its slab or is left out (#507, #512).
                    let names_of = |what: fn(Thing) -> bool| -> Vec<Bounds<f32>> {
                        ops.iter()
                            .filter(|op| what(op.what()))
                            .filter_map(|op| op_bounds(op, measure))
                            .collect()
                    };
                    let grounds = names_of(|what| matches!(what, Thing::GroundName(_)));
                    let files = names_of(|what| matches!(what, Thing::FileName(_)));
                    let edge = (
                        shape.origin.x + 12.0,
                        shape.origin.x + shape.size.width - 12.0,
                    );
                    let y = shape.origin.y;
                    let to = leader_end_avoiding(origin, y, edge, &grounds, &files)
                        .unwrap_or(point(origin.x.clamp(edge.0, edge.1), y));
                    let crossed: Vec<(usize, SlabRef)> = ops
                        .iter()
                        .enumerate()
                        .filter_map(|(i, op)| match op.what() {
                            Thing::FileName(at) => {
                                let b = op_bounds(op, measure)?;
                                line_meets_box(origin, to, &b, LEADER_CLEAR).then_some((i, at))
                            }
                            _ => None,
                        })
                        .collect();
                    if !crossed.is_empty() {
                        let crossed_idx: Vec<usize> = crossed.iter().map(|(i, _)| *i).collect();
                        let mut obstacles: Vec<Bounds<f32>> = ops
                            .iter()
                            .enumerate()
                            .filter(|(i, op)| {
                                !crossed_idx.contains(i)
                                    && matches!(
                                        op.what(),
                                        Thing::BlockName(_)
                                            | Thing::FileName(_)
                                            | Thing::GroundName(_)
                                            | Thing::FeatureName(_)
                                            | Thing::Tag(_)
                                            | Thing::Sign(_)
                                            | Thing::Note(_)
                                            | Thing::Flag(_)
                                    )
                            })
                            .filter_map(|(_, op)| op_bounds(op, measure))
                            .collect();
                        // Keep moved file names clear of the code tray too.
                        obstacles.push(Bounds {
                            origin: point(shape.origin.x - 4.0, shape.origin.y - 4.0),
                            size: size(shape.size.width + 8.0, shape.size.height + 8.0),
                        });
                        let mut drop_idx: Vec<usize> = Vec::new();
                        for (i, slab_at) in crossed {
                            let slab = &scene.grounds[slab_at.ground].slabs[slab_at.slab];
                            let a = slab.area;
                            let corners = [
                                view.at(a.x, a.y, a.z),
                                view.at(a.x + a.width, a.y, a.z),
                                view.at(a.x + a.width, a.y, a.z + a.depth),
                                view.at(a.x, a.y, a.z + a.depth),
                            ];
                            let width = match &ops[i] {
                                DrawOp::Text { text, .. } => {
                                    measure.width(text, FILE_NAME_SIZE, FontWeight::NORMAL, true)
                                }
                                _ => continue,
                            };
                            let moved = file_name_place_if_bounded(
                                &corners,
                                width,
                                &block_hulls,
                                &bridge_hulls,
                                name_sides,
                                |cand| {
                                    !line_meets_box(origin, to, cand, LEADER_CLEAR)
                                        && !obstacles.iter().any(|o| overlaps(cand, o, 0.0))
                                },
                            );
                            if let Some(new_at) = moved {
                                if let DrawOp::Text { at, .. } = &mut ops[i] {
                                    *at = new_at;
                                }
                                obstacles.push(Bounds {
                                    origin: new_at,
                                    size: size(width, 18.0),
                                });
                            } else {
                                drop_idx.push(i);
                            }
                        }
                        for i in drop_idx.into_iter().rev() {
                            ops.remove(i);
                        }
                    }
                    ops.push(DrawOp::Line {
                        from: origin,
                        to,
                        width: 1.0,
                        color: colors.note_line.opacity(landed),
                        what: Thing::TrayLeader,
                    });
                    ops.push(DrawOp::Ellipse {
                        center: origin,
                        rx: DOT_RADIUS,
                        ry: DOT_RADIUS,
                        color: colors.text.opacity(landed),
                        what: Thing::TrayLeader,
                    });
                }
            }
            if let Some((shape, radius, glass)) = shape {
                parts_tray::glass_ops(&mut ops, shape, radius, glass, colors);
                if let Some(before) = &tray.before {
                    ops.extend(parts_tray::inside_ops(
                        shape,
                        tray.buttons,
                        before,
                        tray.old_code,
                        colors,
                        &colors.code,
                        measure,
                    ));
                }
                ops.extend(parts_tray::inside_ops(
                    shape,
                    tray.buttons,
                    &tray.content,
                    tray.code,
                    colors,
                    &colors.code,
                    measure,
                ));
            }
            tray.code.max(tray.old_code)
        }
        None => 1.0,
    };

    // Visually dim `Keep` while the Step 11 input is still empty, while
    // keeping `frame.cannot` open so clicking it still triggers inline refusal.
    let mut visual_cannot = cannot.clone();
    if mode
        .walk_explain
        .is_some_and(|we| we.typing.trim().is_empty())
        && keys.contains(&ActionKey::KeepSaid)
        && !visual_cannot.contains(&ActionKey::KeepSaid)
    {
        visual_cannot.push(ActionKey::KeepSaid);
    }
    // The key row. Inside the walk tray, keep the glass light reactive to
    // the pointer while anchoring the buttons to the tray (no parallax drift).
    let buttons_now = ButtonsNow {
        colors: &colors.buttons,
        beats: mode.buttons,
        cannot: &visual_cannot,
        press,
        reduce_motion: rm,
        glass: if following.is_some() {
            Glass {
                parallax: point(0.0, 0.0),
                ..mode.glass
            }
        } else {
            mode.glass
        },
    };
    // A button that has not arrived yet is not there to click.
    let mut unseen: Vec<ActionKey> = Vec::new();
    for (number, place) in key_places.iter().enumerate() {
        let mut drop = key_drop(t, number, rm);
        // In the tray, the buttons come with its code; after a walk the
        // key row waits until the tray has flowed back.
        if following.is_some() {
            drop.opacity *= tray_code;
        } else if let Some(tray) = tray.as_ref().filter(|tray| tray.leaving) {
            if matches!(tray.from, TrayFrom::Way(_)) {
                let gone = if rm {
                    parts_tray::LESS_FADE
                } else {
                    parts_tray::MORPH_OUT
                };
                drop.opacity *= ((tray.since - gone) / 0.12).clamp(0.0, 1.0);
            }
        }
        if drop.opacity <= 0.0 {
            unseen.push(place.plan.key);
            continue;
        }
        button_ops(
            &mut ops,
            &place.plan,
            place.left,
            row_y,
            (drop.opacity, drop.drop_px),
            &buttons_now,
            measure,
        );
        let words_in = if rm {
            1.0
        } else {
            let start = KEY_FIRST_START + KEY_STEP * number as f32;
            crate::anim::ease_out_cubic(span(t, start + 0.08, 0.26))
        };
        if words_in > 0.0 && !place.tail.is_empty() {
            let laid = lay_out(&place.tail, f32::MAX, KEY_WORDS_HEIGHT, measure);
            text_ops(
                &mut ops,
                &laid,
                &place.tail,
                place.tail_at,
                |_| (words_in, 0.0),
                Thing::KeyTail(place.plan.key),
            );
        }
    }

    hits.retain(|hit| !matches!(hit.target, Target::Key(key) if unseen.contains(&key)));

    // Plain warning sentence next to the action row when a screenshot was refused (#275, #285).
    if let Some((pieces, laid, bounds)) = &screen_warning_plan {
        text_ops(
            &mut ops,
            laid,
            pieces,
            bounds.origin,
            |_| (1.0, 0.0),
            Thing::ScreenWarning,
        );
    }

    // Beside the chosen block or bridge's label: where it covers no name
    // and keeps its room, within reach of it, else farther off.
    if let (Some(on), false) = (aside_on, aside.is_empty()) {
        let (own, at) = match on {
            Target::Block(at) => (Thing::Block(at), Some(at)),
            Target::Bridge(b) => (Thing::Tag(b), None),
            _ => unreachable!("a block or a bridge"),
        };
        let mine = |what: Thing| what == own || at.is_some_and(|at| what == Thing::BlockName(at));
        let rect = ops
            .iter()
            .filter(|op| op.what() == own)
            .filter_map(|op| op_bounds(op, measure))
            .reduce(|a, b| union(&a, &b));
        if rect.is_none() {
            // Nothing to stand beside: the buttons keep to the row.
            for plan in aside.iter().map(|&key| ButtonPlan::plain(key, measure)) {
                button_ops(
                    &mut ops,
                    &plan,
                    LEFT,
                    row_y,
                    (1.0, 0.0),
                    &buttons_now,
                    measure,
                );
                hits.push(plan.hit(LEFT, row_y));
            }
        }
        if let Some(rect) = rect {
            let mut kinds: [Vec<Mark>; 3] = Default::default();
            for op in &ops {
                let kind = match op {
                    _ if mine(op.what()) || matches!(op.what(), Thing::Light(_)) => continue,
                    DrawOp::Text { .. }
                    | DrawOp::StyledLine { .. }
                    | DrawOp::Rect { .. }
                    | DrawOp::Button { .. }
                    | DrawOp::Image { .. } => 0,
                    _ if is_edge(op.what()) => 2,
                    _ => 1,
                };
                kinds[kind].extend(marks_of(op, measure));
            }
            let room_now = (fit_width.unwrap_or(room.0), room.1);
            // Nearest first; where every near place lies over another
            // block, the first place beyond that lies over none, else the
            // nearest, and what it lies over steps back.
            let mut spot: Option<KeySpot> = None;
            for reach in [1.0, 2.0, 3.0, 4.0].map(|n| n * BLOCK_KEYS_REACH) {
                let Some(found) = block_key_spot(&rect, &aside, &kinds, room_now, reach, measure)
                else {
                    continue;
                };
                let clear = found.1[1] >= 0.0;
                if spot.is_none() || clear {
                    spot = Some(found);
                }
                if clear {
                    break;
                }
            }
            let plans: Vec<ButtonPlan> = aside
                .iter()
                .map(|&key| ButtonPlan::plain(key, measure))
                .collect();
            let (starts, middle) = match spot {
                Some((spot, _)) => spot,
                None => {
                    // Nowhere free of words: right of the block.
                    let mut x = rect.origin.x + rect.size.width + BLOCK_KEYS_ROOM;
                    let starts = plans
                        .iter()
                        .map(|plan| {
                            let at = x;
                            x += plan.width + BESIDE_KEY_GAP;
                            at
                        })
                        .collect();
                    (starts, rect.origin.y + rect.size.height / 2.0)
                }
            };
            let mut aside_spots: Vec<(f32, f32)> =
                starts.into_iter().map(|x| (x, middle)).collect();
            let viewport = Bounds {
                origin: point(0.0, 0.0),
                size: size(room_now.0, room_now.1),
            };
            if overlaps(&rect, &viewport, 0.0) {
                clamp_button_spots(&mut aside_spots, &plans, room_now, line_bounds, 16.0);
            }
            let starts: Vec<f32> = aside_spots.iter().map(|&(x, _)| x).collect();
            let middle = aside_spots.first().map_or(middle, |&(_, m)| m);
            let under: Vec<Bounds<f32>> = plans
                .iter()
                .zip(&starts)
                .map(|(plan, &x)| plan.bounds(x, middle))
                .collect();
            // A block the buttons still lie over steps back, with its name.
            let mut stepped: Vec<Thing> = Vec::new();
            for op in &ops {
                if let Thing::Block(other) = op.what() {
                    if Some(other) != at
                        && op_bounds(op, measure)
                            .is_some_and(|b| under.iter().any(|c| overlaps(c, &b, 0.0)))
                        && !stepped.contains(&Thing::Block(other))
                    {
                        stepped.extend([Thing::Block(other), Thing::BlockName(other)]);
                    }
                }
            }
            for op in &mut ops {
                if stepped.contains(&op.what()) {
                    *op = fade_op(op.clone(), UNDER_KEYS);
                }
            }
            for (plan, &x) in plans.iter().zip(&starts) {
                button_ops(&mut ops, plan, x, middle, (1.0, 0.0), &buttons_now, measure);
                hits.push(plan.hit(x, middle));
            }
        }
    }

    // A feature being hidden sinks and fades; after it, the others come
    // from their old places (`blend_scene`).
    if !rm {
        if let Some((g, share)) = mode.hiding {
            let share = crate::anim::ease_out_cubic(share.clamp(0.0, 1.0));
            for op in &mut ops {
                if ground_of(scene, op.what()) == Some(g) {
                    *op = fade_op(
                        shift_op(op.clone(), point(0.0, SINK_PX * share)),
                        1.0 - share,
                    );
                }
            }
        }
    }

    // Next to a selected feature's name: its keys, or while its name is
    // typed, the cursor and what Enter does or why the name was refused.
    // A selected block stands up from its ground over its footprint; a
    // carried one hovers high, in the accent, tied to the footprint where
    // it will stand, where it covers no name and its keys have room.
    let lifted = edit.and_then(|edit| Some((edit.block?, edit)));
    let mut carry_place: Option<CarryPlace> = None;
    let mut hover_hull: Option<(usize, Bounds<f32>)> = None;
    type Spot = ((Vec<f32>, f32), Vec<Bounds<f32>>);
    let mut beside: Option<(Bounds<f32>, Option<BlockRef>, Option<Spot>)> = None;
    let keys_of = |block: Option<BlockRef>, edit: EditView| -> &'static [ActionKey] {
        match (block, edit.carrying, edit.typing) {
            (Some(_), true, _) => &[ActionKey::PutHere, ActionKey::PutBack],
            (Some(_), false, _) => &[ActionKey::Move],
            (None, _, Some(_)) => &[ActionKey::KeepName, ActionKey::PutBack],
            // Under the pointer a click already walks the feature: its
            // buttons are the other two.
            (None, _, None) if hovering => &[ActionKey::Rename, ActionKey::Hide],
            (None, _, None) => &[ActionKey::WalkThis, ActionKey::Rename, ActionKey::Hide],
        }
    };
    let width_now = fit_width.unwrap_or(room.0);
    if let Some((at, edit)) = lifted {
        let mine = |what: Thing| what == Thing::Block(at) || what == Thing::BlockName(at);
        let first = ops.iter().position(|op| mine(op.what()));
        let (mut block_ops, rest): (Vec<DrawOp>, Vec<DrawOp>) =
            ops.drain(..).partition(|op| mine(op.what()));
        ops = rest;
        let rect = block_ops
            .iter()
            .filter(|op| op.what() == Thing::Block(at))
            .filter_map(|op| op_bounds(op, measure))
            .reduce(|a, b| union(&a, &b));
        if let (Some(first), Some(rect)) = (first, rect) {
            // The block stands on its slab's top.
            let mut area = scene.block(at).area;
            let slab = scene
                .slab(SlabRef {
                    ground: at.ground,
                    slab: at.slab,
                })
                .area;
            area.y = slab.y + slab.height;
            // The block itself flies from where it was; its footprint is
            // its place on a ground that may still be gliding.
            let flying = area;
            if let (Some(_), Some(&(dx, dy, dz))) = (&blended, ground_left.get(at.ground)) {
                let place = input.scene.block(at).area;
                let slab = input
                    .scene
                    .slab(SlabRef {
                        ground: at.ground,
                        slab: at.slab,
                    })
                    .area;
                area = Box3 {
                    x: place.x + dx,
                    y: slab.y + slab.height + dy,
                    z: place.z + dz,
                    ..place
                };
            }
            let shadow: Vec<DrawOp> = shadow_ops(&view, area, edit.lift, colors.accent);
            // What it must not cover, and what its keys keep away from.
            let names: Vec<Mark> = ops
                .iter()
                .filter(|op| match op.what() {
                    Thing::BlockName(other) => other != at,
                    Thing::FeatureName(_)
                    | Thing::GroundName(_)
                    | Thing::FileName(_)
                    | Thing::Tag(_)
                    | Thing::Note(_)
                    | Thing::NoteBacking(_)
                    | Thing::Stub(_) => true,
                    _ => false,
                })
                // A note's line and mark may pass behind the block; its
                // words may not.
                .filter(|op| {
                    matches!(
                        op,
                        DrawOp::Text { .. } | DrawOp::StyledLine { .. } | DrawOp::Rect { .. }
                    )
                })
                .flat_map(|op| marks_of(op, measure))
                .collect();
            // What the keys keep away from, in three kinds: words, tags and
            // keys, which they never lie over; blocks, footprints and lines;
            // and the edges of the grounds and bridges. The lights moving on
            // the bridges do not count, or the keys would follow them.
            let mut kinds: [Vec<Mark>; 3] = Default::default();
            for op in ops.iter().chain(&shadow) {
                let kind = match op {
                    _ if matches!(op.what(), Thing::Light(_)) => continue,
                    DrawOp::Text { .. }
                    | DrawOp::StyledLine { .. }
                    | DrawOp::Rect { .. }
                    | DrawOp::Button { .. }
                    | DrawOp::Image { .. } => 0,
                    _ if is_edge(op.what()) => 2,
                    _ => 1,
                };
                kinds[kind].extend(marks_of(op, measure));
            }
            let keys = keys_of(Some(at), edit);
            let room_now = (width_now, room.1);
            // How far it has risen, 0 at rest and 1 lifted.
            let rise = ((edit.lift - crate::canvas::parts::SELECTED_LIFT)
                / (1.0 - crate::canvas::parts::SELECTED_LIFT))
                .clamp(0.0, 1.0);
            // A carried block hovers where it covers no name: as near to
            // 44 px over its footprint as it can, tried nearest first.
            let hovers: Vec<(f32, f32)> = if let Some(place) = &settled {
                vec![(place.h, place.dx)]
            } else if edit.carrying {
                // Where every place covers a name, the ones that cover the
                // fewest.
                let mut places: Vec<(usize, f32, f32, f32)> = (HOVER_LOW..=HOVER_HIGH)
                    .step_by(4)
                    .flat_map(|h| {
                        (-HOVER_SIDE..=HOVER_SIDE)
                            .step_by(8)
                            .map(move |dx| (h as f32, dx as f32))
                    })
                    .map(|(h, dx)| {
                        let full = shifted(rect, point(dx, -h));
                        let covered = names.iter().filter(|mark| mark.near(&full, 2.0)).count();
                        (covered, dx.abs() + 0.5 * (h - LIFT_PX).abs(), h, dx)
                    })
                    .collect();
                places.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)));
                let fewest = places.first().map_or(0, |place| place.0);
                places
                    .into_iter()
                    .take_while(|place| place.0 == fewest)
                    .take(HOVER_TRIES)
                    .map(|(_, _, h, dx)| (h, dx))
                    .collect()
            } else {
                vec![(LIFT_PX, 0.0)]
            };
            let mut first_free = None;
            let mut chosen = settled.as_ref().map(|place| {
                let at_rest = shifted(rect, point(place.dx, -place.h));
                let spot = place.spot.as_ref().map(|(starts, middle, grade)| {
                    let starts = starts.iter().map(|x| x + at_rest.origin.x).collect();
                    ((starts, middle + at_rest.origin.y), at_rest, *grade)
                });
                (place.h, place.dx, spot, [0.0; 3])
            });
            // Within reach of the block; where nothing there is free of
            // words, twice as far.
            for reach in [BLOCK_KEYS_REACH, 2.0 * BLOCK_KEYS_REACH] {
                if chosen.is_some() {
                    break;
                }
                for &(h, dx) in &hovers {
                    let full = shifted(rect, point(dx, -h));
                    first_free.get_or_insert((h, dx));
                    let at_rest = if edit.carrying {
                        full
                    } else {
                        shifted(rect, point(0.0, -h * edit.lift))
                    };
                    if let Some((spot, grade)) =
                        block_key_spot(&at_rest, keys, &kinds, room_now, reach, measure)
                    {
                        let better = chosen
                            .as_ref()
                            .is_none_or(|(_, _, _, best): &(f32, f32, _, [f32; 3])| grade > *best);
                        if better {
                            chosen = Some((h, dx, Some((spot, at_rest, grade)), grade));
                        }
                        if grade == [BLOCK_KEYS_ROOM; 3] {
                            break;
                        }
                    }
                }
            }
            let (h, dx, spot) = match chosen {
                Some((h, dx, spot, _)) => (h, dx, spot),
                None => {
                    let (h, dx) = first_free.unwrap_or((LIFT_PX, 0.0));
                    (h, dx, None)
                }
            };
            carry_place = edit.carrying.then(|| CarryPlace {
                h,
                dx,
                spot: spot.as_ref().map(|((starts, middle), at_rest, grade)| {
                    (
                        starts.iter().map(|x| x - at_rest.origin.x).collect(),
                        middle - at_rest.origin.y,
                        *grade,
                    )
                }),
            });
            let by = if edit.carrying {
                point(dx * rise, -h * edit.lift)
            } else {
                point(0.0, -h * edit.lift)
            };
            let rect_now = shifted(rect, by);
            for op in &mut block_ops {
                *op = shift_op(op.clone(), by);
                if edit.carrying {
                    if let DrawOp::Polygon { fill, edge, .. } = op {
                        *fill = mix(*fill, colors.accent, 0.16);
                        *edge = Some(colors.accent);
                    }
                }
            }
            let first = first.min(ops.len());
            ops.splice(first..first, shadow);
            if edit.carrying {
                // Crisp drop-zone outline on the destination ground.
                let (x0, x1) = (area.x, area.x + area.width);
                let (z0, z1) = (area.z, area.z + area.depth);
                ops.push(DrawOp::Ring {
                    points: vec![
                        view.at(x0, area.y, z0),
                        view.at(x1, area.y, z0),
                        view.at(x1, area.y, z1),
                        view.at(x0, area.y, z1),
                    ],
                    width: 2.0,
                    color: colors.accent.opacity(0.9 * edit.lift.clamp(0.4, 1.0)),
                    what: Thing::Shadow,
                });
                // Crisp corner guide lines from the footprint up to the lifted block's bottom.
                for (x, z) in [(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)] {
                    let corner = |a: Box3| view.at(a.x + a.width * x, a.y, a.z + a.depth * z);
                    let from = corner(area);
                    let up = corner(flying);
                    let to = point(up.x + by.x, up.y + by.y);
                    ops.push(DrawOp::Line {
                        from,
                        to,
                        width: 1.4,
                        color: colors.accent.opacity(0.75 * rise),
                        what: Thing::Shadow,
                    });
                }
                ops.extend(block_ops);
                // Crisp accent silhouette outline around the carried block (no blur halo).
                let outline: Vec<Pt> = box_outline(&view, &flying)
                    .into_iter()
                    .map(|p| point(p.x + by.x, p.y + by.y))
                    .collect();
                ops.push(DrawOp::Ring {
                    points: outline,
                    width: 2.2,
                    color: colors.accent.opacity(0.95),
                    what: Thing::Shadow,
                });
            } else {
                let first = (first + 2).min(ops.len());
                ops.splice(first..first, block_ops);
            }
            // The keys move with the block while it rises.
            let spot = spot.map(|((places, middle), at_rest, grade)| {
                let (mx, my) = (
                    rect_now.origin.x - at_rest.origin.x,
                    rect_now.origin.y - at_rest.origin.y,
                );
                let places: Vec<f32> = places.into_iter().map(|x| x + mx).collect();
                // Where the keys still lie over a block, it steps back.
                let under = if grade[1] < 0.0 {
                    beside_key_marks(keys, &places, middle + my, measure)
                        .iter()
                        .map(Mark::bounds)
                        .collect()
                } else {
                    Vec::new()
                };
                ((places, middle + my), under)
            });
            beside = Some((rect_now, Some(at), spot));
        }
    }
    if beside.is_none() {
        beside = edit
            .zip(picked_name)
            .map(|(_, (_, name))| (name, None, None));
    }
    if let (Some(edit), Some((name, block, spot))) = (edit, beside) {
        let g = edit.ground;
        // The keys keep off what they would cover: a block, a bridge, a
        // name, a tag or a note, and on the building the building itself.
        let building = crate::canvas::parts_looks::is_building(scene);
        let obstacles: Vec<Vec<Pt>> = ops
            .iter()
            .filter(|op| match op.what() {
                Thing::Block(at) | Thing::BlockName(at) => Some(at) != block,
                Thing::Bridge(_)
                | Thing::FileName(_)
                | Thing::GroundName(_)
                | Thing::Tag(_)
                | Thing::Note(_)
                | Thing::NoteBacking(_)
                | Thing::Stub(_)
                | Thing::TopLine
                | Thing::HeadlineScrim
                | Thing::Mark => true,
                Thing::Ground(_) | Thing::Slab(_) => building,
                Thing::FeatureName(other) => other != g || block.is_some(),
                _ => false,
            })
            .filter_map(|op| match op {
                DrawOp::Polygon { points, fill, .. } if fill.a > 0.05 => Some(points.clone()),
                DrawOp::Polygon { .. } => None,
                _ => op_bounds(op, measure).map(|b| rect_hull(&b)),
            })
            .collect();
        // Where the key row at the bottom ends: the last place for them.
        let row_end = key_places
            .iter()
            .map(|place| {
                let tail = lay_out(&place.tail, f32::MAX, KEY_WORDS_HEIGHT, measure)
                    .size()
                    .0;
                let end = if tail > 0.0 {
                    place.tail_at.x + tail
                } else {
                    place.left + place.plan.width
                };
                end + BESIDE_KEY_GAP + 20.0
            })
            .fold(LEFT, f32::max);
        let keys = keys_of(block, edit);
        // Next to a block there is no typed line.
        let edit = match block {
            Some(_) => EditView {
                typing: None,
                ..edit
            },
            None => edit,
        };
        let (spot, under) = match spot {
            Some((spot, under)) => (Some(spot), under),
            None => (None, Vec::new()),
        };
        let mut row = None;
        let mut covered = beside_name_ops(
            &mut ops,
            &mut hits,
            edit,
            keys,
            block.is_some(),
            spot,
            name,
            &obstacles,
            (width_now, room.1),
            line_bounds,
            (row_end, row_y),
            colors,
            &buttons_now,
            mode.hover_morph.filter(|_| hovering && block.is_none()),
            &mut row,
            t,
            rm,
            measure,
        );
        covered.extend(under);
        // The hovered feature's corridor: its name, the gap and both
        // buttons together, with a margin, so that the pointer can travel
        // from the name to them without losing them.
        if hovering && block.is_none() {
            if let Some(row) = row {
                let hull = union(&name, &row);
                hover_hull = Some((
                    edit.ground,
                    Bounds {
                        origin: point(hull.origin.x - HULL_MARGIN, hull.origin.y - HULL_MARGIN),
                        size: size(
                            hull.size.width + 2.0 * HULL_MARGIN,
                            hull.size.height + 2.0 * HULL_MARGIN,
                        ),
                    },
                ));
            }
        }
        // What the keys still lie over steps back, so they read clearly.
        if !covered.is_empty() {
            // A block steps back whole, with its name.
            let mut stepped: Vec<Thing> = Vec::new();
            for op in &ops {
                if let Thing::Block(at) = op.what() {
                    if Some(at) != block
                        && op_bounds(op, measure)
                            .is_some_and(|b| covered.iter().any(|c| overlaps(c, &b, 0.0)))
                        && !stepped.contains(&Thing::Block(at))
                    {
                        stepped.extend([Thing::Block(at), Thing::BlockName(at)]);
                    }
                }
            }
            for op in &mut ops {
                if stepped.contains(&op.what()) {
                    *op = fade_op(op.clone(), UNDER_KEYS);
                    continue;
                }
                let under = match op.what() {
                    Thing::FileName(_) | Thing::Tag(_) | Thing::Bridge(_) => true,
                    Thing::FeatureName(other) => other != g || block.is_some(),
                    _ => false,
                };
                if under
                    && op_bounds(op, measure)
                        .is_some_and(|b| covered.iter().any(|c| overlaps(c, &b, 0.0)))
                {
                    *op = fade_op(op.clone(), UNDER_KEYS);
                }
            }
        }
    }

    // The foreground floats a little over the picture: the glass and the
    // top line and notes move against it with the pointer's place in the
    // window (the buttons themselves were drawn moved; their click boxes
    // move with them).
    let glass = if rm { Glass::default() } else { mode.glass };
    let (text_by, button_by) = (glass.text_shift(), glass.button_shift());
    if text_by.x != 0.0 || text_by.y != 0.0 {
        for op in &mut ops {
            match op {
                DrawOp::Text {
                    at,
                    what: Thing::TopLine | Thing::Note(_),
                    ..
                } => {
                    *at = point(at.x + text_by.x, at.y + text_by.y);
                }
                DrawOp::Rect {
                    bounds,
                    what:
                        Thing::TopLine | Thing::HeadlineScrim | Thing::Note(_) | Thing::NoteBacking(_),
                    ..
                } => {
                    bounds.origin = point(bounds.origin.x + text_by.x, bounds.origin.y + text_by.y);
                }
                _ => {}
            }
        }
    }
    if following.is_none() && (button_by.x != 0.0 || button_by.y != 0.0) {
        for hit in &mut hits {
            if matches!(hit.target, Target::Key(_)) {
                hit.area.origin = point(
                    hit.area.origin.x + button_by.x,
                    hit.area.origin.y + button_by.y,
                );
            }
        }
    }

    // What a click on the thing under the pointer will do, in a few words
    // by the pointer: no box, and none while the pointer is on a button.
    // (The names of features became places to click after `pointed` was
    // worked out, so the finished hits are asked again.)
    let under = pointer
        .and_then(|at| {
            hits.iter()
                .find(|hit| contains(&hit.area, at))
                .map(|hit| hit.target)
        })
        .or(pointed);
    let mut lines = Vec::new();
    if let (Some(_), Some(target)) = (pointer, under) {
        let says = if candidate_picker.is_some() || pending_screen.is_some() {
            None
        } else {
            match target {
                Target::Block(_) if following.is_none() && explained.is_none() => {
                    Some("click to see its code")
                }
                Target::Bridge(_) if following.is_none() && mode.can_follow => {
                    Some("click to see what happens")
                }
                Target::Feature(_) if edit.is_some() || hovering => {
                    Some("click to see how it works")
                }
                _ => None,
            }
        };
        lines.extend(says.map(str::to_string));
    }
    // Over words the agent wrote, who wrote them and when, under what a
    // click does.
    if let (Some(at), Some(ex)) = (
        pointer,
        explained
            .as_ref()
            .filter(|_| candidate_picker.is_none() && pending_screen.is_none()),
    ) {
        // While a feature is walked, the title is the agent's sentence for
        // the step: the hint names that feature's agent and time.
        let walked = following.as_ref().and_then(|following| {
            let said = following.way.stops.get(following.stop)?.said.as_ref();
            match &following.way.source {
                crate::canvas::parts_follow::WaySource::Feature(key) => {
                    said.map(|_| Some(key.as_str()))
                }
                _ => Some(None),
            }
        });
        if walked != Some(None) {
            lines.extend(wrote_hint(
                &ops,
                ex,
                scene,
                at,
                mode.now_ms,
                walked.flatten(),
                measure,
            ));
        }
    }
    // Over "N functions are not shown here" (`Thing::LeftOut`), explain why
    // they are omitted so the line never feels like dead text.
    if let Some(at) = pointer {
        if candidate_picker.is_none() && pending_screen.is_none() {
            lines.extend(left_out_hint(&ops, scene, at, measure));
        }
    }
    if pointer.is_some() {
        hint_ops(
            &mut ops,
            &lines,
            room,
            row_bounds,
            line_bounds,
            measure,
            colors,
        );
    }

    Frame {
        ops,
        hits,
        notes,
        view: Some(view),
        pointed,
        carry: carry_place,
        cannot,
        hover_hull,
        tray: tray.as_ref().map(|tray| tray.target),
        tray_well: tray
            .as_ref()
            .map(|tray| parts_tray::places(tray.target, tray.buttons).well),
        screen_goals,
    }
}

/// "written by Claude Code from your code, 2 hours ago" when `at` is on
/// words the agent wrote: the headline, a feature's name it gave, a
/// warning and its stub. A name the person gave is theirs: no hint.
fn wrote_hint(
    ops: &[DrawOp],
    ex: &ExplainedMode,
    scene: &PartsScene,
    at: Pt,
    now_ms: i64,
    walked: Option<&str>,
    measure: &dyn Measure,
) -> Option<String> {
    let words = ex.words.filter(|_| ex.progress == Progress::Shown)?;
    let features = &words.explained.features;
    let newest = match walked {
        Some(key) => features.iter().find(|feature| feature.key == key)?,
        None => features.iter().max_by_key(|feature| feature.made_at)?,
    };
    let on = ops.iter().find(|op| {
        matches!(
            op.what(),
            Thing::TopLine
                | Thing::FeatureName(_)
                | Thing::Note(NoteKind::Said(_))
                | Thing::NoteBacking(NoteKind::Said(_))
        ) && op_bounds(op, measure).is_some_and(|b| contains(&b, at))
    });
    let feature = match on.map(DrawOp::what) {
        Some(Thing::TopLine) => newest,
        Some(Thing::FeatureName(g)) => {
            let feature = features.get(scene.grounds.get(g)?.feature?)?;
            if features::renamed(feature) {
                return None;
            }
            feature
        }
        Some(Thing::Note(NoteKind::Said(n)) | Thing::NoteBacking(NoteKind::Said(n))) => {
            features.get(words.warnings.get(usize::from(n))?.feature)?
        }
        _ => return None,
    };
    Some(format!(
        "written by {} from your code, {}",
        feature.agent,
        ago(now_ms - feature.made_at)
    ))
}

/// "a moment ago", "5 minutes ago", "2 hours ago", "3 days ago".
pub fn ago(ms: i64) -> String {
    let minutes = ms.max(0) / 60_000;
    let (n, unit) = match minutes {
        0 => return "a moment ago".to_string(),
        1..=59 => (minutes, "minute"),
        60..=1439 => (minutes / 60, "hour"),
        _ => (minutes / 1440, "day"),
    };
    match n {
        1 => format!("1 {unit} ago"),
        _ => format!("{n} {unit}s ago"),
    }
}

/// Explains why omitted functions/details are hidden when the pointer hovers
/// over the `Thing::LeftOut` summary line.
fn left_out_hint(
    ops: &[DrawOp],
    scene: &PartsScene,
    at: Pt,
    measure: &dyn Measure,
) -> Option<String> {
    let over_left_out = ops.iter().any(|op| {
        op.what() == Thing::LeftOut && op_bounds(op, measure).is_some_and(|b| contains(&b, at))
    });
    if !over_left_out {
        return None;
    }
    let has_other = scene.left_out_features > 0 || scene.left_out_bridges > 0;
    Some(if has_other {
        "smaller helpers and extra details stay hidden to keep the map clear".to_string()
    } else {
        "small helpers and ungrouped functions stay hidden to keep the map clear".to_string()
    })
}

/// Anchors hover hints (click hints, `wrote_hint` attribution, and `LeftOut`
/// explanation) inside a clean compact rounded pill at one calm, collision-free
/// corner of the canvas (quiet bottom-left above the bottom margin, falling
/// back to another open corner only if occupied) so it never jumps around at
/// the cursor or covers readable text/buttons.
fn hint_ops(
    ops: &mut Vec<DrawOp>,
    lines: &[String],
    room: (f32, f32),
    row_bounds: Bounds<f32>,
    line_bounds: Bounds<f32>,
    measure: &dyn Measure,
    colors: &PartsColors,
) {
    if lines.is_empty() {
        return;
    }
    const PAD_X: f32 = 10.0;
    const PAD_Y: f32 = 6.0;
    const RADIUS: f32 = 8.0;
    let text_width = lines
        .iter()
        .map(|line| measure.width(line, HINT_SIZE, FontWeight::NORMAL, true))
        .fold(0.0, f32::max);
    let text_height = HINT_LINE * lines.len() as f32;
    let pill_w = text_width + 2.0 * PAD_X;
    let pill_h = text_height + 2.0 * PAD_Y;
    let covers: Vec<Bounds<f32>> = ops
        .iter()
        .filter(|op| {
            matches!(
                op.what(),
                Thing::BlockName(_)
                    | Thing::FileName(_)
                    | Thing::GroundName(_)
                    | Thing::FeatureName(_)
                    | Thing::Tag(_)
                    | Thing::TopLine
                    | Thing::Note(_)
                    | Thing::NoteBacking(_)
                    | Thing::Key(_)
                    | Thing::KeyWords(_)
            )
        })
        .filter_map(|op| op_bounds(op, measure))
        .collect();
    let clamp_origin = |x: f32, y: f32| {
        point(
            x.min((room.0 - pill_w - 8.0).max(8.0)).max(8.0),
            y.min((room.1 - pill_h - 8.0).max(8.0)).max(8.0),
        )
    };
    let bottom_y = (row_bounds.origin.y - pill_h - 10.0)
        .min(room.1 - pill_h - 16.0)
        .max(line_bounds.origin.y + line_bounds.size.height + 10.0);
    let anchors = [
        // Primary calm spot: quiet bottom-left above the bottom action row.
        clamp_origin(LEFT, bottom_y),
        // Quiet bottom-right above the bottom action row.
        clamp_origin(room.0 - LEFT - pill_w, bottom_y),
        // Quiet top-right opposite the headline.
        clamp_origin(room.0 - LEFT - pill_w, LINE_TOP),
        // Quiet bottom-left near bottom margin (when action row is empty/narrow).
        clamp_origin(LEFT, room.1 - pill_h - 16.0),
        clamp_origin(room.0 - LEFT - pill_w, room.1 - pill_h - 16.0),
    ];
    let overlap_area = |a: &Bounds<f32>, b: &Bounds<f32>| {
        let x0 = a.origin.x.max(b.origin.x);
        let y0 = a.origin.y.max(b.origin.y);
        let x1 = (a.origin.x + a.size.width).min(b.origin.x + b.size.width);
        let y1 = (a.origin.y + a.size.height).min(b.origin.y + b.size.height);
        (x1 - x0).max(0.0) * (y1 - y0).max(0.0)
    };
    let chosen = anchors
        .iter()
        .copied()
        .find(|&origin| {
            let rect = Bounds {
                origin,
                size: size(pill_w, pill_h),
            };
            !covers.iter().any(|b| overlaps(b, &rect, 2.0))
        })
        .unwrap_or_else(|| {
            anchors
                .into_iter()
                .min_by(|&a, &b| {
                    let cost = |origin: Pt| -> f32 {
                        let rect = Bounds {
                            origin,
                            size: size(pill_w, pill_h),
                        };
                        covers.iter().map(|c| overlap_area(&rect, c)).sum()
                    };
                    cost(a).total_cmp(&cost(b))
                })
                .unwrap_or(anchors[0])
        });
    let pill = Bounds {
        origin: chosen,
        size: size(pill_w, pill_h),
    };
    ops.push(DrawOp::Rect {
        bounds: pill,
        radius: RADIUS,
        fill: mix(colors.canvas, colors.tag_fill, 0.72).opacity(0.92),
        border: Some(colors.tag_edge.opacity(0.85)),
        what: Thing::PointerHint,
    });
    for (n, line) in lines.iter().enumerate() {
        ops.push(DrawOp::Text {
            text: line.clone(),
            at: point(
                pill.origin.x + PAD_X,
                pill.origin.y + PAD_Y + HINT_LINE * n as f32,
            ),
            size: HINT_SIZE,
            line_height: HINT_LINE,
            color: colors.text,
            weight: FontWeight::NORMAL,
            mono: true,
            halo: None,
            what: Thing::PointerHint,
        });
    }
}

/// Separates projected feature labels vertically in screen space so orbited
/// feature names never pile onto each other or overlap the top-left headline
/// safe zone. Updates both the hit boxes and the matching `FeatureName` text
/// drawing ops by the same delta.
fn deoverlap_feature_names(
    boxes: &mut [(usize, Bounds<f32>)],
    ops: &mut [DrawOp],
    headline: Bounds<f32>,
    bottom_limit: f32,
) {
    if boxes.is_empty() {
        return;
    }
    const GAP_Y: f32 = 4.0;
    const PAD_X: f32 = 6.0;
    let headline_bottom = headline.origin.y + headline.size.height + 6.0;
    let headline_right = headline.origin.x + headline.size.width + 6.0;
    let mut order: Vec<usize> = (0..boxes.len()).collect();
    order.sort_by(|&a, &b| {
        boxes[a]
            .1
            .origin
            .y
            .total_cmp(&boxes[b].1.origin.y)
            .then_with(|| boxes[a].0.cmp(&boxes[b].0))
    });
    let orig_ys: Vec<f32> = boxes.iter().map(|(_, area)| area.origin.y).collect();
    let mut placed: Vec<Bounds<f32>> = Vec::with_capacity(boxes.len());
    for &idx in &order {
        let mut area = boxes[idx].1;
        if area.origin.x < headline_right && area.origin.y < headline_bottom {
            area.origin.y = headline_bottom;
        }
        loop {
            let push_to = placed
                .iter()
                .filter(|prev| {
                    area.origin.x < prev.origin.x + prev.size.width + PAD_X
                        && prev.origin.x < area.origin.x + area.size.width + PAD_X
                        && area.origin.y < prev.origin.y + prev.size.height + GAP_Y
                        && prev.origin.y < area.origin.y + area.size.height + GAP_Y
                })
                .map(|prev| prev.origin.y + prev.size.height + GAP_Y)
                .fold(None, |acc: Option<f32>, y| {
                    Some(acc.map_or(y, |cur| cur.max(y)))
                });
            match push_to {
                Some(next_y) if next_y > area.origin.y + 0.01 => area.origin.y = next_y,
                _ => break,
            }
        }
        boxes[idx].1 = area;
        placed.push(area);
    }
    // If pushing down ran past the bottom margin, gently compact upward from
    // the bottom where room exists above without colliding.
    if let Some(&last_idx) = order.last() {
        let last = boxes[last_idx].1;
        let overflow = last.origin.y + last.size.height - bottom_limit;
        if overflow > 0.0 {
            for pos in (0..order.len()).rev() {
                let idx = order[pos];
                let area = boxes[idx].1;
                let min_y = if area.origin.x < headline_right {
                    headline_bottom
                } else {
                    LINE_TOP
                };
                let floor_above = order[..pos]
                    .iter()
                    .map(|&other_idx| boxes[other_idx].1)
                    .filter(|prev| {
                        area.origin.x < prev.origin.x + prev.size.width + PAD_X
                            && prev.origin.x < area.origin.x + area.size.width + PAD_X
                    })
                    .map(|prev| prev.origin.y + prev.size.height + GAP_Y)
                    .fold(min_y, f32::max);
                let target_y = (area.origin.y - overflow).max(floor_above);
                if target_y < area.origin.y {
                    boxes[idx].1.origin.y = target_y;
                }
            }
        }
    }
    for (idx, &(g, area)) in boxes.iter().enumerate() {
        let dy = area.origin.y - orig_ys[idx];
        if dy.abs() > 1e-4 {
            for op in ops.iter_mut() {
                if let DrawOp::Text {
                    at,
                    what: Thing::FeatureName(ground),
                    ..
                } = op
                {
                    if *ground == g {
                        at.y += dy;
                    }
                }
            }
        }
    }
}

/// Clamps floating feature/block action button positions inside the visible
/// canvas bounds (with `pad` px margin and below `headline` when horizontally
/// overlapping it) so buttons never fly off-screen on zoom/pan.
fn clamp_button_spots(
    spots: &mut [(f32, f32)],
    plans: &[ButtonPlan],
    room: (f32, f32),
    headline: Bounds<f32>,
    pad: f32,
) {
    if spots.is_empty() || plans.is_empty() {
        return;
    }
    let group_bounds = |spots: &[(f32, f32)]| -> Option<Bounds<f32>> {
        plans
            .iter()
            .zip(spots)
            .map(|(plan, &(x, mid))| plan.bounds(x, mid))
            .reduce(|a, b| union(&a, &b))
    };
    let Some(bounds) = group_bounds(spots) else {
        return;
    };
    let max_x = (room.0 - pad - bounds.size.width).max(pad);
    let clamped_x = bounds.origin.x.clamp(pad, max_x);
    let dx = clamped_x - bounds.origin.x;
    if dx.abs() > 1e-4 {
        for (x, _) in spots.iter_mut() {
            *x += dx;
        }
    }
    let Some(bounds) = group_bounds(spots) else {
        return;
    };
    let headline_right = headline.origin.x + headline.size.width + 12.0;
    let headline_bottom = headline.origin.y + headline.size.height + 12.0;
    let overlaps_headline_x = headline.size.width > 0.0 && bounds.origin.x < headline_right;
    let min_y = if overlaps_headline_x {
        headline_bottom.max(pad)
    } else {
        pad
    };
    let max_y = (room.1 - pad - bounds.size.height).max(min_y);
    let clamped_y = bounds.origin.y.clamp(min_y, max_y);
    let dy = clamped_y - bounds.origin.y;
    if dy.abs() > 1e-4 {
        for (_, mid) in spots.iter_mut() {
            *mid += dy;
        }
    }
}

/// `new` on its way from `old`, `left` of the way still to go (1 at the
/// start, 0 there): each ground, slab, block and bridge of `new` that
/// `old` has too stands between its two places. A ground is found by its
/// feature, a slab by its file, a block by its function wherever it was,
/// Items matched between an old scene and a new scene during a look or view
/// transition (`exact <-> by-feature`, `strips <-> islands <-> building`).
struct TransitionMatched {
    blocks: std::collections::HashSet<usize>,
    slabs: std::collections::HashSet<usize>,
    bridges: std::collections::HashSet<usize>,
}

/// Blends `old` and `new` scenes for a look/view switch (`left = 1.0` at start,
/// `0.0` at end): matches blocks by `block.node`, slabs by `slab.file`,
/// grounds by feature index / name / side, and bridges by `(from, to, path)`.
/// Each block's resting vertical position (`slab.y + slab.height`) is preserved
/// so blocks glide smoothly between elevations (e.g. strips <-> building).
fn blend_scenes_by_node(
    old: &PartsScene,
    new: &PartsScene,
    left: f32,
) -> (PartsScene, TransitionMatched) {
    let mix = |a: Box3, b: Box3| Box3 {
        x: b.x + (a.x - b.x) * left,
        y: b.y + (a.y - b.y) * left,
        z: b.z + (a.z - b.z) * left,
        width: b.width + (a.width - b.width) * left,
        height: b.height + (a.height - b.height) * left,
        depth: b.depth + (a.depth - b.depth) * left,
    };
    let blocks_before: std::collections::HashMap<usize, Box3> = old
        .grounds
        .iter()
        .flat_map(|ground| &ground.slabs)
        .flat_map(|slab| {
            let top = slab.area.y + slab.area.height;
            slab.blocks.iter().map(move |block| {
                let mut area = block.area;
                area.y = top;
                (block.node, area)
            })
        })
        .collect();
    let slabs_before: std::collections::HashMap<usize, Box3> = old
        .grounds
        .iter()
        .flat_map(|ground| &ground.slabs)
        .map(|slab| (slab.file, slab.area))
        .collect();
    let mut matched = TransitionMatched {
        blocks: std::collections::HashSet::new(),
        slabs: std::collections::HashSet::new(),
        bridges: std::collections::HashSet::new(),
    };
    let mut scene = new.clone();
    for ground in &mut scene.grounds {
        let was_ground = old
            .grounds
            .iter()
            .find(|was| {
                (ground.feature.is_some() && was.feature == ground.feature)
                    || (!ground.name.is_empty() && was.name == ground.name)
            })
            .or_else(|| old.grounds.iter().find(|was| was.side == ground.side));
        if let Some(was) = was_ground {
            ground.area = mix(was.area, ground.area);
        }
        for slab in &mut ground.slabs {
            let new_top = slab.area.y + slab.area.height;
            if let Some(&was_slab) = slabs_before.get(&slab.file) {
                slab.area = mix(was_slab, slab.area);
                matched.slabs.insert(slab.file);
            }
            for block in &mut slab.blocks {
                let mut target = block.area;
                target.y = new_top;
                if let Some(&was_block) = blocks_before.get(&block.node) {
                    block.area = mix(was_block, target);
                    matched.blocks.insert(block.node);
                } else {
                    block.area = target;
                }
            }
        }
    }
    for (b, bridge) in scene.bridges.iter_mut().enumerate() {
        if let Some(was) = old
            .bridges
            .iter()
            .find(|was| was.from == bridge.from && was.to == bridge.to && was.path == bridge.path)
        {
            bridge.area = mix(was.area, bridge.area);
            matched.bridges.insert(b);
        }
    }
    (scene, matched)
}

/// a bridge by its two ends; what is new moves with its ground. Also how
/// far each ground still is from its place.
#[allow(clippy::type_complexity)]
fn blend_scene(
    old: &PartsScene,
    old_explained: &und_core::explain::Explained,
    new: &PartsScene,
    said: &crate::canvas::parts_features::FeatureWords,
    left: f32,
) -> (PartsScene, Vec<(f32, f32, f32)>) {
    let mix = |a: Box3, b: Box3| Box3 {
        x: b.x + (a.x - b.x) * left,
        y: b.y + (a.y - b.y) * left,
        z: b.z + (a.z - b.z) * left,
        width: b.width + (a.width - b.width) * left,
        height: b.height + (a.height - b.height) * left,
        depth: b.depth + (a.depth - b.depth) * left,
    };
    let moved = |a: Box3, (dx, dy, dz): (f32, f32, f32)| Box3 {
        x: a.x + dx,
        y: a.y + dy,
        z: a.z + dz,
        ..a
    };
    let was_ground = |g: usize| -> Option<usize> {
        let ground = &new.grounds[g];
        match ground.feature {
            Some(f) => {
                let key = &said.explained.features.get(f)?.key;
                crate::canvas::parts_edit::ground_of(old, old_explained, key)
            }
            None => old
                .grounds
                .iter()
                .position(|was| was.feature.is_none() && was.name == ground.name),
        }
    };
    let blocks_before: std::collections::HashMap<usize, Box3> = old
        .grounds
        .iter()
        .flat_map(|ground| &ground.slabs)
        .flat_map(|slab| &slab.blocks)
        .map(|block| (block.node, block.area))
        .collect();
    let mut scene = new.clone();
    let mut grounds_left = Vec::with_capacity(new.grounds.len());
    for (g, ground) in scene.grounds.iter_mut().enumerate() {
        let was = was_ground(g).map(|w| &old.grounds[w]);
        let shift = was.map_or((0.0, 0.0, 0.0), |was| {
            (
                (was.area.x - ground.area.x) * left,
                (was.area.y - ground.area.y) * left,
                (was.area.z - ground.area.z) * left,
            )
        });
        grounds_left.push(shift);
        if let Some(was) = was {
            ground.area = mix(was.area, ground.area);
        }
        for slab in &mut ground.slabs {
            let was_slab = was.and_then(|was| was.slabs.iter().find(|s| s.file == slab.file));
            slab.area = match was_slab {
                Some(was_slab) => mix(was_slab.area, slab.area),
                None => moved(slab.area, shift),
            };
            for block in &mut slab.blocks {
                block.area = match blocks_before.get(&block.node) {
                    Some(&was_block) => mix(was_block, block.area),
                    None => moved(block.area, shift),
                };
            }
        }
    }
    for bridge in &mut scene.bridges {
        if let Some(was) = old
            .bridges
            .iter()
            .find(|was| was.from == bridge.from && was.to == bridge.to && was.path == bridge.path)
        {
            bridge.area = mix(was.area, bridge.area);
        }
    }
    (scene, grounds_left)
}

/// How high a lifted block rises, in pixels.
const LIFT_PX: f32 = 44.0;

/// The shadow of a block standing `lift` (share of `LIFT_PX`) over the
/// ground at `area`: a soft dark spread, and its footprint, dark with a
/// thin edge in `accent`, where it stands when it comes down.
fn shadow_ops(view: &FrameView, area: Box3, lift: f32, accent: Hsla) -> Vec<DrawOp> {
    let lift = lift.max(0.0);
    let y = area.y;
    let footprint = |grow: f32| {
        let (gx, gz) = (area.width * grow, area.depth * grow);
        let (x0, x1) = (area.x - gx, area.x + area.width + gx);
        let (z0, z1) = (area.z - gz, area.z + area.depth + gz);
        vec![
            view.at(x0, y, z0),
            view.at(x1, y, z0),
            view.at(x1, y, z1),
            view.at(x0, y, z1),
        ]
    };
    let strength = lift.clamp(0.4, 1.0);
    let black = |a: f32| Hsla {
        h: 0.0,
        s: 0.0,
        l: 0.0,
        a,
    };
    vec![
        DrawOp::Polygon {
            points: footprint(0.08 + 0.18 * lift),
            fill: black(0.35 * strength),
            edge: None,
            what: Thing::Shadow,
        },
        DrawOp::Polygon {
            points: footprint(0.0),
            fill: black(0.7 * strength),
            edge: Some(accent.opacity(0.65 * strength)),
            what: Thing::Shadow,
        },
    ]
}

/// Where a carried block may hover: from `HOVER_LOW` to `HOVER_HIGH` px
/// over its footprint, high enough to clear the ground visibly, and up to
/// `HOVER_SIDE` px to either side, where that covers no name. The
/// `HOVER_TRIES` nearest such places are tried for room for the keys.
const HOVER_LOW: i32 = 24;
const HOVER_HIGH: i32 = 128;
const HOVER_SIDE: i32 = 96;
const HOVER_TRIES: usize = 16;
/// The room kept between the keys next to a block and any edge, block or
/// text, and the farthest they stand from the block.
const BLOCK_KEYS_ROOM: f32 = 24.0;
const BLOCK_KEYS_REACH: f32 = 60.0;

/// What a drawing command leaves on the screen, for keeping room: the
/// lines of an edge, or the box of a shape or words.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Mark {
    Line(Pt, Pt),
    Box(Bounds<f32>),
}

impl Mark {
    /// The smallest box around it.
    fn bounds(&self) -> Bounds<f32> {
        match self {
            Mark::Box(b) => *b,
            Mark::Line(a, b) => Bounds {
                origin: point(a.x.min(b.x), a.y.min(b.y)),
                size: size((a.x - b.x).abs(), (a.y - b.y).abs()),
            },
        }
    }

    /// `true` when the two come within `pad` of each other.
    pub(crate) fn near_mark(&self, other: &Mark, pad: f32) -> bool {
        if !overlaps(&self.bounds(), &other.bounds(), pad) {
            return false;
        }
        match (self, other) {
            (_, Mark::Box(b)) => self.near(b, pad),
            (Mark::Box(a), _) => other.near(a, pad),
            (Mark::Line(a, b), Mark::Line(c, d)) => {
                let length = ((b.x - a.x).powi(2) + (b.y - a.y).powi(2)).sqrt();
                let steps = (length / 3.0).ceil().max(1.0) as usize;
                (0..=steps).any(|n| {
                    let f = n as f32 / steps as f32;
                    let p = point(a.x + (b.x - a.x) * f, a.y + (b.y - a.y) * f);
                    to_segment(p, *c, *d) < pad
                })
            }
        }
    }

    /// `true` when it comes within `pad` of `rect`.
    pub(crate) fn near(&self, rect: &Bounds<f32>, pad: f32) -> bool {
        match self {
            Mark::Box(b) => overlaps(rect, b, pad),
            Mark::Line(a, b) => {
                let length = ((b.x - a.x).powi(2) + (b.y - a.y).powi(2)).sqrt();
                let steps = (length / 3.0).ceil().max(1.0) as usize;
                (0..=steps).any(|n| {
                    let f = n as f32 / steps as f32;
                    let p = point(a.x + (b.x - a.x) * f, a.y + (b.y - a.y) * f);
                    p.x > rect.origin.x - pad
                        && p.x < rect.origin.x + rect.size.width + pad
                        && p.y > rect.origin.y - pad
                        && p.y < rect.origin.y + rect.size.height + pad
                })
            }
        }
    }
}

/// How far `p` is from the segment `a`–`b`.
fn to_segment(p: Pt, a: Pt, b: Pt) -> f32 {
    let (dx, dy) = (b.x - a.x, b.y - a.y);
    let length = dx * dx + dy * dy;
    let f = if length > 0.0 {
        (((p.x - a.x) * dx + (p.y - a.y) * dy) / length).clamp(0.0, 1.0)
    } else {
        0.0
    };
    ((p.x - a.x - dx * f).powi(2) + (p.y - a.y - dy * f).powi(2)).sqrt()
}

/// Where the buttons of a row stand and what they leave on the screen, for
/// a row whose buttons start at `starts` on a line through `middle`. The
/// same sums as `beside_name_ops`.
fn beside_key_marks(
    keys: &[ActionKey],
    starts: &[f32],
    middle: f32,
    measure: &dyn Measure,
) -> Vec<Mark> {
    keys.iter()
        .zip(starts)
        .map(|(&key, &x)| Mark::Box(ButtonPlan::plain(key, measure).bounds(x, middle)))
        .collect()
}

/// The marks of a drawing command: the edges of a ground, slab, bridge
/// or footprint, a line, or the box of anything else.
pub(crate) fn marks_of(op: &DrawOp, measure: &dyn Measure) -> Vec<Mark> {
    let edges = |points: &[Pt]| {
        (0..points.len())
            .map(|n| Mark::Line(points[n], points[(n + 1) % points.len()]))
            .collect::<Vec<Mark>>()
    };
    match op {
        DrawOp::Polygon { points, what, .. } => match what {
            Thing::Block(_) | Thing::Key(_) => {
                op_bounds(op, measure).map(Mark::Box).into_iter().collect()
            }
            _ => edges(points),
        },
        DrawOp::Ring { points, .. } => edges(points),
        DrawOp::Line { from, to, .. } => vec![Mark::Line(*from, *to)],
        DrawOp::Ellipse { center, rx, ry, .. } => vec![Mark::Box(Bounds {
            origin: point(center.x - rx, center.y - ry),
            size: size(rx * 2.0, ry * 2.0),
        })],
        DrawOp::Button { drawing, .. } => {
            let ring = drawing.ring.bounds;
            vec![Mark::Box(Bounds {
                origin: ring.origin,
                size: size(ring.size.width, ring.size.height + BUTTON_EDGE),
            })]
        }
        _ => op_bounds(op, measure).map(Mark::Box).into_iter().collect(),
    }
}

/// Where the keys next to block `rect` stand: the left of each piece and
/// the line's middle, with the room they keep from each kind of mark in
/// `kinds` (words; blocks and lines; edges), 24, 16, 8 or 0 px, or -1
/// where they lie over one. They never lie over words. Within
/// `reach` of the block, on its right when that is free, else
/// on its left, inside the window by `BLOCK_KEYS_ROOM`. The place with
/// the most room wins, the nearest of equals. `None` when every place
/// lies over words.
fn block_key_spot(
    rect: &Bounds<f32>,
    keys: &[ActionKey],
    kinds: &[Vec<Mark>; 3],
    room: (f32, f32),
    reach: f32,
    measure: &dyn Measure,
) -> Option<KeySpot> {
    const STEPS: [f32; 4] = [BLOCK_KEYS_ROOM, 16.0, 8.0, 0.0];
    const RISE: [f32; 15] = [
        0.0, -16.0, 16.0, -32.0, 32.0, -48.0, 48.0, -64.0, 64.0, -80.0, 80.0, -96.0, 96.0, -112.0,
        112.0,
    ];
    let plans: Vec<ButtonPlan> = keys
        .iter()
        .map(|&key| ButtonPlan::plain(key, measure))
        .collect();
    let pieces: Vec<f32> = plans.iter().map(|plan| plan.width).collect();
    let total: f32 = pieces.iter().sum::<f32>() + BESIDE_KEY_GAP * (pieces.len().max(1) - 1) as f32;
    let starts_at = |x: f32| {
        let mut at = x;
        pieces
            .iter()
            .map(|&width| {
                let place = at;
                at += width + BESIDE_KEY_GAP;
                place
            })
            .collect::<Vec<f32>>()
    };
    let middle = rect.origin.y + rect.size.height / 2.0;
    // Only what lies near the places can matter.
    let far = reach + total + 2.0 * BLOCK_KEYS_ROOM + BUTTON_HEIGHT;
    let around = Bounds {
        origin: point(rect.origin.x - far, middle - 112.0 - far),
        size: size(rect.size.width + 2.0 * far, 224.0 + 2.0 * far),
    };
    let near: Vec<Vec<&Mark>> = kinds
        .iter()
        .map(|marks| {
            marks
                .iter()
                .filter(|m| overlaps(&m.bounds(), &around, 0.0))
                .collect()
        })
        .collect();
    let mut places: Vec<(f32, f32, f32)> = Vec::new();
    let mut gap = BLOCK_KEYS_ROOM;
    while gap <= reach {
        for dy in RISE {
            let cost = gap + 2.0 * f32::abs(dy);
            places.push((cost, rect.origin.x + rect.size.width + gap, middle + dy));
            places.push((cost + 200.0, rect.origin.x - gap - total, middle + dy));
        }
        gap += 6.0;
    }
    // Far enough above or below, the row may also start or end under
    // the block.
    for dy in RISE.into_iter().filter(|dy| dy.abs() >= 64.0) {
        let cost = 2.0 * dy.abs() + 40.0;
        places.push((cost, rect.origin.x, middle + dy));
        places.push((
            cost + 200.0,
            rect.origin.x + rect.size.width - total,
            middle + dy,
        ));
    }
    places.sort_by(|a, b| a.0.total_cmp(&b.0));
    let block = Mark::Box(*rect);
    let room_from = |row: &[Mark], from: &[&Mark]| {
        STEPS
            .into_iter()
            .find(|&pad| {
                !row.iter()
                    .any(|mine| from.iter().any(|mark| mine.near_mark(mark, pad)))
            })
            .unwrap_or(-1.0)
    };
    let mut best: Option<(f32, f32, [f32; 3])> = None;
    let mut row: Vec<Mark> = Vec::with_capacity(plans.len());
    for (_, x, mid) in places {
        row.clear();
        let mut at = x;
        for plan in &plans {
            row.push(Mark::Box(plan.bounds(at, mid)));
            at += plan.width + BESIDE_KEY_GAP;
        }
        let Some(outer) = row.iter().map(Mark::bounds).reduce(|a, b| union(&a, &b)) else {
            continue;
        };
        let inside = outer.origin.x >= BLOCK_KEYS_ROOM
            && outer.origin.x + outer.size.width <= room.0 - BLOCK_KEYS_ROOM
            && outer.origin.y >= BLOCK_KEYS_ROOM
            && outer.origin.y + outer.size.height <= room.1 - BLOCK_KEYS_ROOM;
        if !inside
            || row
                .iter()
                .any(|mine| mine.near_mark(&block, BLOCK_KEYS_ROOM))
        {
            continue;
        }
        let words = room_from(&row, &near[0]);
        // A place with less room from words than the best so far loses.
        if words < 0.0 || best.is_some_and(|(_, _, most)| words < most[0]) {
            continue;
        }
        let grade = [words, room_from(&row, &near[1]), room_from(&row, &near[2])];
        if best.is_none_or(|(_, _, most)| grade > most) {
            best = Some((x, mid, grade));
        }
        if grade == [BLOCK_KEYS_ROOM; 3] {
            break;
        }
    }
    let (x, mid, grade) = best?;
    Some(((starts_at(x), mid), grade))
}

/// Where the keys next to a block stand (the left of each piece and the
/// line's middle) and the room they keep.
type KeySpot = ((Vec<f32>, f32), [f32; 3]);

/// The edges of the grounds and bridges: the keys next to a block keep
/// from them as far as they can, but may have to cross one.
pub(crate) fn is_edge(what: Thing) -> bool {
    matches!(
        what,
        Thing::Ground(_) | Thing::Rim(_) | Thing::Slab(_) | Thing::Edge(_) | Thing::Bridge(_)
    )
}

/// The smallest box around both.
fn union(a: &Bounds<f32>, b: &Bounds<f32>) -> Bounds<f32> {
    let x0 = a.origin.x.min(b.origin.x);
    let y0 = a.origin.y.min(b.origin.y);
    let x1 = (a.origin.x + a.size.width).max(b.origin.x + b.size.width);
    let y1 = (a.origin.y + a.size.height).max(b.origin.y + b.size.height);
    Bounds {
        origin: point(x0, y0),
        size: size(x1 - x0, y1 - y0),
    }
}

/// How far a hidden feature sinks, in pixels.
const SINK_PX: f32 = 28.0;
/// Between the picture and the paragraph of board C2.
const SAID_GAP: f32 = 48.0;
/// The most notes on functions that went dim, on board C2.
const DIMMED_NOTES: usize = 2;
/// The opacity of the name of a feature that is not lit yet.
const UNLIT_NAME: f32 = 0.6;

/// The faces between `a` (at 0) and `b` (at 1).
fn blend_faces(a: Faces, b: Faces, share: f32) -> Faces {
    Faces {
        top: mix(a.top, b.top, share),
        left: mix(a.left, b.left, share),
        right: mix(a.right, b.right, share),
        edge: mix(a.edge, b.edge, share),
    }
}
/// Between a feature's name and the keys next to it, and between them.
const BESIDE_GAP: f32 = 18.0;
const BESIDE_KEY_GAP: f32 = BUTTON_GAP;
/// The height a button takes on the line, with its edge.
const BESIDE_BAND: f32 = BUTTON_HEIGHT + BUTTON_EDGE + 4.0;
/// Room kept around the keys next to a block or name, when a free spot
/// is looked for.
const BESIDE_PAD: f32 = 6.0;
/// What the keys next to a name lie over is drawn at this share of its
/// opacity.
const UNDER_KEYS: f32 = 0.22;
/// The margin round the corridor from a hovered name to its buttons.
const HULL_MARGIN: f32 = 14.0;
/// The words in the calm hover pill: their size and line height.
const HINT_SIZE: f32 = 12.0;
const HINT_LINE: f32 = 16.0;
/// The cursor of a typed name, for the name's line.
const NAME_CARET_SHARE: f32 = 0.8;

/// The ground a drawing command belongs to, for the motion of a feature
/// being hidden or closing up: its ground, its slabs, blocks, names and
/// edges, and the bridges it sends.
fn ground_of(scene: &PartsScene, what: Thing) -> Option<usize> {
    match what {
        Thing::Ground(g)
        | Thing::Rim(g)
        | Thing::GroundName(g)
        | Thing::FeatureName(g)
        | Thing::Edge(g) => Some(g),
        Thing::Slab(at) | Thing::FileName(at) => Some(at.ground),
        Thing::Block(at) | Thing::BlockName(at) => Some(at.ground),
        Thing::Bridge(b) | Thing::Tag(b) | Thing::Light(b) => {
            Some(scene.bridges.get(b)?.from_slab.ground)
        }
        _ => None,
    }
}

/// A drawing command moved by `by`.
fn shift_op(op: DrawOp, by: Pt) -> DrawOp {
    let at = |p: Pt| point(p.x + by.x, p.y + by.y);
    match op {
        DrawOp::Polygon {
            points,
            fill,
            edge,
            what,
        } => DrawOp::Polygon {
            points: points.into_iter().map(at).collect(),
            fill,
            edge,
            what,
        },
        DrawOp::Line {
            from,
            to,
            width,
            color,
            what,
        } => DrawOp::Line {
            from: at(from),
            to: at(to),
            width,
            color,
            what,
        },
        DrawOp::Ring {
            points,
            width,
            color,
            what,
        } => DrawOp::Ring {
            points: points.into_iter().map(at).collect(),
            width,
            color,
            what,
        },
        DrawOp::Ellipse {
            center,
            rx,
            ry,
            color,
            what,
        } => DrawOp::Ellipse {
            center: at(center),
            rx,
            ry,
            color,
            what,
        },
        DrawOp::Rect {
            bounds,
            radius,
            fill,
            border,
            what,
        } => DrawOp::Rect {
            bounds: Bounds {
                origin: at(bounds.origin),
                size: bounds.size,
            },
            radius,
            fill,
            border,
            what,
        },
        DrawOp::Text {
            text,
            at: place,
            size,
            line_height,
            color,
            weight,
            mono,
            halo,
            what,
        } => DrawOp::Text {
            text,
            at: at(place),
            size,
            line_height,
            color,
            weight,
            mono,
            halo,
            what,
        },
        DrawOp::StyledLine {
            text,
            runs,
            at: place,
            size,
            line_height,
            weight,
            mono,
            what,
        } => DrawOp::StyledLine {
            text,
            runs,
            at: at(place),
            size,
            line_height,
            weight,
            mono,
            what,
        },
        DrawOp::Button { drawing, what } => DrawOp::Button {
            drawing: Box::new(drawing.moved(at(point(0.0, 0.0)))),
            what,
        },
        DrawOp::Image {
            bounds,
            radius,
            alpha,
            image,
            what,
        } => DrawOp::Image {
            bounds: Bounds {
                origin: at(bounds.origin),
                size: bounds.size,
            },
            radius,
            alpha,
            image,
            what,
        },
    }
}

/// A drawing command at `share` of its opacity.
fn fade_op(op: DrawOp, share: f32) -> DrawOp {
    let f = |color: Hsla| color.opacity(color.a * share);
    match op {
        DrawOp::Polygon {
            points,
            fill,
            edge,
            what,
        } => DrawOp::Polygon {
            points,
            fill: f(fill),
            edge: edge.map(f),
            what,
        },
        DrawOp::Line {
            from,
            to,
            width,
            color,
            what,
        } => DrawOp::Line {
            from,
            to,
            width,
            color: f(color),
            what,
        },
        DrawOp::Ring {
            points,
            width,
            color,
            what,
        } => DrawOp::Ring {
            points,
            width,
            color: f(color),
            what,
        },
        DrawOp::Ellipse {
            center,
            rx,
            ry,
            color,
            what,
        } => DrawOp::Ellipse {
            center,
            rx,
            ry,
            color: f(color),
            what,
        },
        DrawOp::Rect {
            bounds,
            radius,
            fill,
            border,
            what,
        } => DrawOp::Rect {
            bounds,
            radius,
            fill: f(fill),
            border: border.map(f),
            what,
        },
        DrawOp::Text {
            text,
            at,
            size,
            line_height,
            color,
            weight,
            mono,
            halo,
            what,
        } => DrawOp::Text {
            text,
            at,
            size,
            line_height,
            color: f(color),
            weight,
            mono,
            halo,
            what,
        },
        DrawOp::StyledLine {
            text,
            runs,
            at,
            size,
            line_height,
            weight,
            mono,
            what,
        } => DrawOp::StyledLine {
            text,
            runs: runs.into_iter().map(|(len, c)| (len, f(c))).collect(),
            at,
            size,
            line_height,
            weight,
            mono,
            what,
        },
        DrawOp::Image {
            bounds,
            radius,
            alpha,
            image,
            what,
        } => DrawOp::Image {
            bounds,
            radius,
            alpha: alpha * share,
            image,
            what,
        },
        other => other,
    }
}

/// The box a drawing command covers on the screen, for the shapes and
/// words the keys next to a name must not cover.
pub(crate) fn op_bounds(op: &DrawOp, measure: &dyn Measure) -> Option<Bounds<f32>> {
    let around = |points: &[Pt]| {
        let first = *points.first()?;
        let (mut lo, mut hi) = (first, first);
        for p in points {
            lo = point(lo.x.min(p.x), lo.y.min(p.y));
            hi = point(hi.x.max(p.x), hi.y.max(p.y));
        }
        Some(Bounds {
            origin: lo,
            size: size(hi.x - lo.x, hi.y - lo.y),
        })
    };
    match op {
        DrawOp::Polygon { points, .. } | DrawOp::Ring { points, .. } => around(points),
        DrawOp::Line { from, to, .. } => around(&[*from, *to]),
        DrawOp::Rect { bounds, .. } | DrawOp::Image { bounds, .. } => Some(*bounds),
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

/// `true` when the box `r` and the outline `poly` share some area.
pub(crate) fn box_meets_outline(r: &Bounds<f32>, poly: &[Pt]) -> bool {
    let corners = [
        point(r.origin.x, r.origin.y),
        point(r.origin.x + r.size.width, r.origin.y),
        point(r.origin.x + r.size.width, r.origin.y + r.size.height),
        point(r.origin.x, r.origin.y + r.size.height),
    ];
    let inside_box = |p: &Pt| {
        p.x > r.origin.x + 0.5
            && p.x < r.origin.x + r.size.width - 0.5
            && p.y > r.origin.y + 0.5
            && p.y < r.origin.y + r.size.height - 0.5
    };
    let cross = |p: Pt, q: Pt, r: Pt| (q.x - p.x) * (r.y - p.y) - (q.y - p.y) * (r.x - p.x);
    poly.len() >= 3
        && (poly.iter().any(inside_box)
            || corners.iter().any(|&c| ring_contains(poly, c))
            || (0..4).any(|k| {
                let (a, b) = (corners[k], corners[(k + 1) % 4]);
                (0..poly.len()).any(|m| {
                    let (c, d) = (poly[m], poly[(m + 1) % poly.len()]);
                    cross(a, b, c) * cross(a, b, d) < -0.1 && cross(c, d, a) * cross(c, d, b) < -0.1
                })
            }))
}

/// The keys next to a selected feature's name, on the name's line:
/// `Enter` "walk me through it", `R` "rename it", `H` "hide it"; where
/// that line has no room, on the name's side (left of it, under it or
/// over it), never over a block, bridge, name, tag or note. While the
/// name is typed: the cursor after it, then `Enter` "keep this name", or
/// the sentence of a refused name. Next to a carried block, the free
/// line nearest to it; what the keys still lie over is returned.
#[allow(clippy::too_many_arguments, reason = "what the keys need to be drawn")]
fn beside_name_ops(
    ops: &mut Vec<DrawOp>,
    hits: &mut Vec<Hit>,
    edit: EditView,
    keys: &[ActionKey],
    beside_block: bool,
    fixed: Option<(Vec<f32>, f32)>,
    name: Bounds<f32>,
    obstacles: &[Vec<Pt>],
    room_size: (f32, f32),
    headline: Bounds<f32>,
    bottom_row: (f32, f32),
    colors: &PartsColors,
    now: &ButtonsNow,
    morph: Option<f32>,
    buttons_box: &mut Option<Bounds<f32>>,
    t: f32,
    rm: bool,
    measure: &dyn Measure,
) -> Vec<Bounds<f32>> {
    let room = room_size.0;
    let middle = name.origin.y + name.size.height / 2.0;
    let mut x = name.origin.x + name.size.width;
    if edit.typing.is_some() {
        let height = name.size.height * NAME_CARET_SHARE;
        let on = rm || (t * 1.1).fract() < 0.6;
        if on {
            ops.push(DrawOp::Rect {
                bounds: Bounds {
                    origin: point(x + 3.0, middle - height / 2.0),
                    size: size(2.0, height),
                },
                radius: 0.0,
                fill: colors.accent,
                border: None,
                what: Thing::Caret,
            });
        }
        x += 5.0;
    }
    // A refused name, hide or move says why in warning color; while typing a
    // name, keep Cancel clickable beside the message so mouse users can exit
    // rename mode (#532).
    let mut keys = keys;
    let mut refused_hull: Option<Vec<Pt>> = None;
    if let Some(refused) = edit.refused {
        let refused_x = x + BESIDE_GAP;
        let refused_y = middle - KEY_WORDS_HEIGHT / 2.0;
        let refused_w = measure.width(refused, KEY_WORDS_SIZE, FontWeight::NORMAL, false);
        ops.push(DrawOp::Text {
            text: refused.to_string(),
            at: point(refused_x, refused_y),
            size: KEY_WORDS_SIZE,
            line_height: KEY_WORDS_HEIGHT,
            color: colors.warning,
            weight: FontWeight::NORMAL,
            mono: false,
            halo: None,
            what: Thing::Refused,
        });
        if edit.typing.is_none() {
            return Vec::new();
        }
        refused_hull = Some(rect_hull(&Bounds {
            origin: point(refused_x, refused_y),
            size: size(refused_w, KEY_WORDS_HEIGHT),
        }));
        x = refused_x + refused_w;
        keys = &[ActionKey::PutBack];
    }
    x += BESIDE_GAP;
    // Each button, as one piece on the line.
    let plans: Vec<ButtonPlan> = keys
        .iter()
        .map(|&key| {
            if key == ActionKey::PutBack && edit.typing.is_some() {
                ButtonPlan::new(key, "Cancel".to_string(), measure)
            } else {
                ButtonPlan::plain(key, measure)
            }
        })
        .collect();
    let pieces: Vec<f32> = plans.iter().map(|plan| plan.width).collect();
    let band = |x: f32, width: f32, middle: f32| Bounds {
        origin: point(x, middle - BESIDE_BAND / 2.0),
        size: size(width, BESIDE_BAND),
    };
    let total: f32 = pieces.iter().sum::<f32>() + BESIDE_KEY_GAP * (pieces.len() - 1) as f32;
    let widest = pieces.iter().copied().fold(0.0, f32::max);
    // Where each piece goes: its left end and the middle of its line.
    let row_at = |start: f32, middle: f32| {
        let mut at = start;
        pieces
            .iter()
            .map(|&width| {
                let here = (at, middle);
                at += width + BESIDE_KEY_GAP;
                here
            })
            .collect::<Vec<(f32, f32)>>()
    };
    // The key caps reach above and below their words' band.
    let line = BESIDE_BAND + 14.0;
    let column_at = |left: f32, first: f32| {
        (0..pieces.len())
            .map(|n| (left, first + n as f32 * line))
            .collect::<Vec<(f32, f32)>>()
    };
    let fits = |spots: &[(f32, f32)]| {
        spots
            .iter()
            .zip(&pieces)
            .all(|(&(x, _), &width)| x >= 12.0 && x + width <= room - 12.0)
    };
    // A place is free when every piece stays in the window and covers
    // nothing; next to a block, with a little room kept around it.
    let free = |spots: &[(f32, f32)]| {
        fits(spots)
            && spots.iter().zip(&pieces).all(|(&(x, middle), &width)| {
                let piece = if beside_block {
                    Bounds {
                        origin: point(x - BESIDE_PAD, middle - BESIDE_BAND / 2.0 - BESIDE_PAD),
                        size: size(width + 2.0 * BESIDE_PAD, BESIDE_BAND + 2.0 * BESIDE_PAD),
                    }
                } else {
                    Bounds {
                        origin: point(x, middle - line / 2.0),
                        size: size(width, line),
                    }
                };
                piece.origin.y >= 0.0
                    && !obstacles
                        .iter()
                        .chain(refused_hull.iter())
                        .any(|o| box_meets_outline(&piece, o))
            })
    };
    // First on the name's line, right of it: every piece past anything it
    // would cover, while the line still fits in the window.
    let mut stepped = Vec::new();
    let mut at = x;
    for &width in &pieces {
        let mut tries = 0;
        while let Some(block) = obstacles
            .iter()
            .filter(|o| box_meets_outline(&band(at, width, middle), o))
            .map(|o| o.iter().map(|p| p.x).fold(f32::MIN, f32::max))
            .reduce(f32::max)
        {
            at = block + 10.0;
            tries += 1;
            if tries > 20 {
                break;
            }
        }
        stepped.push((at, middle));
        at += width + BESIDE_KEY_GAP;
    }
    let left_of = name.origin.x - BESIDE_GAP - total;
    let mut covered = Vec::new();
    let spots = if beside_block {
        // Next to a block: its own line, then the line above or below it;
        // the free one nearest to the block.
        let off = name.size.height / 2.0 + BESIDE_BAND / 2.0 + 4.0;
        let mut rows = vec![stepped, row_at(left_of, middle)];
        for mid in [middle - off, middle + off] {
            rows.push(row_at(x, mid));
            rows.push(row_at(left_of, mid));
        }
        let away = |spots: &Vec<(f32, f32)>| {
            let (start, mid) = spots.first().copied().unwrap_or((x, middle));
            let gap = if start >= x {
                start - x
            } else {
                (name.origin.x - (start + total)).max(0.0)
            };
            // The block's own line comes first.
            gap + 3.0 * (mid - middle).abs()
        };
        match rows
            .into_iter()
            .filter(|spots| free(spots))
            .min_by(|a, b| away(a).total_cmp(&away(b)))
        {
            Some(found) => found,
            // When none is free, the keys stand right after the block and
            // what they lie over steps back (the bands returned).
            None => {
                let start = if x + total > room - 12.0 {
                    left_of.max(12.0)
                } else {
                    x
                };
                let spots = row_at(start, middle);
                for (&(at, mid), &width) in spots.iter().zip(&pieces) {
                    covered.push(band(at, width, mid));
                }
                spots
            }
        }
    } else if free(&stepped) {
        stepped
    } else {
        // Else on the name's side, where there is room: left of the name
        // on its line, then in a line under the name or over it, then one
        // under the other below or above the name.
        let below = name.origin.y + name.size.height + 4.0 + line / 2.0;
        let above = name.origin.y - 4.0 - line / 2.0;
        let right_end = name.origin.x + name.size.width - total;
        let mut candidates = vec![row_at(left_of, middle)];
        for mid in [below, above, below + line, above - line] {
            candidates.extend([
                row_at(right_end, mid),
                row_at(name.origin.x, mid),
                row_at(left_of, mid),
            ]);
        }
        let column_above = above - (pieces.len() - 1) as f32 * line;
        for left in [
            name.origin.x,
            name.origin.x + name.size.width - widest,
            name.origin.x - BESIDE_GAP - widest,
        ] {
            candidates.extend([column_at(left, below), column_at(left, column_above)]);
        }
        match candidates.into_iter().find(|spots| free(spots)) {
            Some(found) => found,
            // Nowhere free beside the name: the keys join the key row at
            // the bottom, after its keys, where nothing is drawn.
            None => {
                let (start, row_y) = bottom_row;
                if start + total <= room - 12.0 {
                    row_at(start, row_y)
                } else {
                    row_at(LEFT, row_y - line)
                }
            }
        }
    };
    // A place found for the keys next to a block comes first.
    let mut spots = match fixed {
        Some((fixed, mid)) => {
            covered.clear();
            fixed.into_iter().map(|x| (x, mid)).collect()
        }
        None => spots,
    };
    // Whenever the button anchor is on-screen, clamp floating action buttons
    // inside the visible canvas (with 16px padding and below the headline zone)
    // so they never fly off-screen on zoom/pan.
    let viewport = Bounds {
        origin: point(0.0, 0.0),
        size: size(room_size.0, room_size.1),
    };
    if overlaps(&name, &viewport, 0.0) {
        clamp_button_spots(&mut spots, &plans, room_size, headline, 16.0);
    }
    // Where the buttons stand, for the corridor the pointer may travel in.
    *buttons_box = plans
        .iter()
        .zip(&spots)
        .map(|(plan, &(x, mid))| band(x, plan.width, mid))
        .reduce(|a, b| union(&a, &b));
    // Rename and hide of a hovered name grow out of one drop of glass at
    // the name's end and split into their two circles, and merge back into
    // it when the pointer leaves (when they stand in one line).
    let line_middle = spots.first().map_or(middle, |spot| spot.1);
    let one_line = spots
        .iter()
        .all(|&(_, mid)| (mid - line_middle).abs() < 0.5);
    let places: Vec<f32> = spots.iter().map(|&(x, _)| x).collect();
    if let (Some(m), [first, second], [x0, x1], true) = (morph, &plans[..], &places[..], one_line) {
        let middle = line_middle;
        let ease = |from: f32, to: f32, v: f32| {
            let k = ((v - from) / (to - from)).clamp(0.0, 1.0);
            k * k * (3.0 - 2.0 * k)
        };
        let apart = x1 - x0;
        let grown = m.clamp(0.0, 1.0);
        // The drop stretches into a capsule as wide as both circles, then
        // gives way to them.
        let blob_width = first.width + apart * grown;
        let blob = ease(0.0, 0.2, m) * (1.0 - ease(0.8, 1.0, m));
        if blob > 0.0 {
            blob_ops(ops, first.key, blob_width, *x0, middle, blob, now, measure);
        }
        let circles = ease(0.7, 1.0, m);
        if circles > 0.0 {
            for (plan, &x) in [first, second].into_iter().zip([x0, x1]) {
                // The second circle goes a little past its place with the
                // spring, and back.
                let at = x0 + (x - x0) * m.max(0.0);
                button_ops(ops, plan, at, middle, (circles, 0.0), now, measure);
            }
        }
        if m >= 0.3 {
            for (plan, &x) in plans.iter().zip(&places) {
                hits.push(plan.hit(x, middle));
            }
        }
        return covered;
    }
    for (plan, &(x, mid)) in plans.iter().zip(&spots) {
        button_ops(ops, plan, x, mid, (1.0, 0.0), now, measure);
        hits.push(plan.hit(x, mid));
    }
    covered
}

fn motion_sweep_start() -> f32 {
    crate::anim::motion::ACCENT_SWEEP_START
}

/// True while something in the frame still moves by itself: the build,
/// a key going down, or the idle lights and breath.
pub fn frame_moves(t: f32, reduce_motion: bool, press: Option<(ActionKey, f32)>) -> bool {
    crate::anim::motion::build_still_moving(t, reduce_motion)
        || crate::anim::motion::picture_still_moving(t, reduce_motion)
        || press.is_some_and(|(_, since)| !reduce_motion && since < 0.3)
}

// ---------------------------------------------------------------------------
// Non-Map Tab Focus (Story, Quiz, Changes, Catch-Up) on Bespoke 3D Parts
// ---------------------------------------------------------------------------

fn tint_faces(faces: Faces, tint: Hsla, share: f32) -> Faces {
    Faces {
        top: mix(faces.top, tint, share),
        left: mix(faces.left, tint, share * 0.85),
        right: mix(faces.right, tint, share * 0.72),
        edge: mix(faces.edge, tint, (share * 1.1).min(1.0)),
    }
}

fn focus_target_box(scene: &PartsScene, target: crate::canvas::parts::FocusTarget) -> Option<Box3> {
    use crate::canvas::parts::FocusTarget;
    match target {
        FocusTarget::Block(at) => scene
            .grounds
            .get(at.ground)
            .and_then(|g| g.slabs.get(at.slab))
            .and_then(|s| s.blocks.get(at.block))
            .map(|b| b.area),
        FocusTarget::Slab(at) => scene
            .grounds
            .get(at.ground)
            .and_then(|g| g.slabs.get(at.slab))
            .map(|s| s.area),
        FocusTarget::Ground(g) => scene.grounds.get(g).map(|gr| gr.area),
    }
}

/// Gently frames the highlighted boxes of a Story stop or Catch-Up stop inside
/// the viewport while capping zoom so surrounding 3D context stays visible.
fn tab_focus_view(
    scene: &PartsScene,
    rest: FrameView,
    focus: &crate::canvas::parts::TabFocus,
    room: (f32, f32),
    top: f32,
) -> Option<FrameView> {
    use crate::canvas::parts::{CatchUpFocus, TabFocus};
    let mut boxes: Vec<Box3> = Vec::new();
    match focus {
        TabFocus::Story(story) if story.frame_targets => {
            for &b in &story.blocks {
                if let Some(a) =
                    focus_target_box(scene, crate::canvas::parts::FocusTarget::Block(b))
                {
                    boxes.push(a);
                }
            }
            for &s in &story.slabs {
                if let Some(a) = focus_target_box(scene, crate::canvas::parts::FocusTarget::Slab(s))
                {
                    boxes.push(a);
                }
            }
            for &g in &story.grounds {
                if let Some(a) =
                    focus_target_box(scene, crate::canvas::parts::FocusTarget::Ground(g))
                {
                    boxes.push(a);
                }
            }
            for &br in &story.bridges {
                if let Some(bridge) = scene.bridges.get(br) {
                    boxes.push(bridge.area);
                }
            }
        }
        TabFocus::CatchUp(CatchUpFocus::Stop { target: Some(t) }) => {
            if let Some(a) = focus_target_box(scene, *t) {
                boxes.push(a);
            }
        }
        _ => return None,
    }
    if boxes.is_empty() {
        return None;
    }
    let (mut lo_x, mut lo_y) = (f32::MAX, f32::MAX);
    let (mut hi_x, mut hi_y) = (f32::MIN, f32::MIN);
    for a in &boxes {
        for (x, y, z) in a.corners() {
            let (fx, fy) = rest
                .projection
                .project(x - rest.middle.0, y, z - rest.middle.1);
            lo_x = lo_x.min(fx);
            hi_x = hi_x.max(fx);
            lo_y = lo_y.min(fy);
            hi_y = hi_y.max(fy);
        }
    }
    let span_x = (hi_x - lo_x).max(40.0);
    let span_y = (hi_y - lo_y).max(40.0);
    let pad = 72.0;
    let avail_w = (room.0 - 2.0 * pad).max(80.0);
    let avail_h = (room.1 - top - pad).max(80.0);
    let target_scale = (avail_w / span_x)
        .min(avail_h / span_y)
        .clamp(rest.scale, rest.scale * 1.42);
    let mid_x = (lo_x + hi_x) * 0.5;
    let mid_y = (lo_y + hi_y) * 0.5;
    let center_x = room.0 * 0.5;
    let center_y = top + (room.1 - top - 32.0) * 0.5;
    // Blend 65% toward target framing so surrounding grounds remain legible.
    let focused = FrameView {
        left: center_x - mid_x * target_scale,
        top: center_y - mid_y * target_scale,
        scale: target_scale,
        ..rest
    };
    Some(view_between(rest, focused, 0.65))
}

fn tab_focus_ground_rim(
    focus: &crate::canvas::parts::TabFocus,
    scene: &PartsScene,
    g: usize,
    colors: &PartsColors,
) -> Option<(Hsla, f32)> {
    use crate::canvas::parts::{CatchUpFocus, ChangeAccent, ChoiceVisual, FocusTarget, TabFocus};
    match focus {
        TabFocus::Story(story) => {
            if story.grounds.contains(&g) {
                Some((colors.accent, 0.95))
            } else if story.highlight_all_grounds {
                Some((colors.part_color(scene.grounds[g].side), 0.72))
            } else {
                None
            }
        }
        TabFocus::Changes(changes) => {
            let mut best: Option<(Hsla, f32)> = None;
            for mark in &changes.marks {
                if mark.target == FocusTarget::Ground(g) {
                    let tint = match mark.accent {
                        ChangeAccent::Edited => colors.warning,
                        ChangeAccent::Added => colors.success,
                        ChangeAccent::Affected => colors.accent,
                    };
                    let strength = if mark.selected { 1.0 } else { 0.8 };
                    if best.is_none_or(|(_, s)| strength > s) {
                        best = Some((tint, strength));
                    }
                }
            }
            best
        }
        TabFocus::Quiz(quiz) | TabFocus::CatchUp(CatchUpFocus::Question(quiz)) => {
            for choice in &quiz.choices {
                if choice.target == FocusTarget::Ground(g) {
                    return Some(match choice.visual {
                        ChoiceVisual::Correct => (colors.success, 1.0),
                        ChoiceVisual::Wrong => (colors.claim, 0.95),
                        ChoiceVisual::Neutral => (colors.accent, 0.7),
                    });
                }
            }
            (quiz.subject == Some(FocusTarget::Ground(g))).then_some((colors.accent, 0.85))
        }
        TabFocus::CatchUp(CatchUpFocus::Stop { target }) => {
            (*target == Some(FocusTarget::Ground(g))).then_some((colors.accent, 0.9))
        }
        TabFocus::CatchUp(CatchUpFocus::End { known_grounds, .. }) => {
            known_grounds.contains(&g).then_some((colors.success, 0.75))
        }
    }
}

fn tab_focus_slab_faces(
    focus: &crate::canvas::parts::TabFocus,
    at: SlabRef,
    base: Faces,
    colors: &PartsColors,
) -> Faces {
    use crate::canvas::parts::{CatchUpFocus, ChangeAccent, FocusTarget, TabFocus};
    match focus {
        TabFocus::Story(story) => {
            let active = story.frame_targets
                || !story.blocks.is_empty()
                || !story.slabs.is_empty()
                || !story.grounds.is_empty()
                || !story.bridges.is_empty();
            if !active {
                return base;
            }
            let hit = story.slabs.contains(&at)
                || story
                    .blocks
                    .iter()
                    .any(|b| b.ground == at.ground && b.slab == at.slab)
                || story.grounds.contains(&at.ground);
            if hit {
                brighten(base, 0.16)
            } else {
                faces_for(Look::Dim, base, colors)
            }
        }
        TabFocus::Changes(changes) => {
            if changes.marks.is_empty() {
                return base;
            }
            let matched = changes.marks.iter().find(|m| match m.target {
                FocusTarget::Slab(s) => s == at,
                FocusTarget::Block(b) => b.ground == at.ground && b.slab == at.slab,
                FocusTarget::Ground(g) => g == at.ground,
            });
            match matched {
                Some(m) => {
                    let tint = match m.accent {
                        ChangeAccent::Edited => colors.warning,
                        ChangeAccent::Added => colors.success,
                        ChangeAccent::Affected => colors.accent,
                    };
                    tint_faces(base, tint, if m.selected { 0.32 } else { 0.18 })
                }
                None => faces_for(Look::Dim, base, colors),
            }
        }
        TabFocus::Quiz(quiz) | TabFocus::CatchUp(CatchUpFocus::Question(quiz)) => {
            if quiz.choices.is_empty() && quiz.subject.is_none() {
                return base;
            }
            let hit = quiz.subject.is_some_and(|t| match t {
                FocusTarget::Block(b) => b.ground == at.ground && b.slab == at.slab,
                FocusTarget::Slab(s) => s == at,
                FocusTarget::Ground(g) => g == at.ground,
            }) || quiz.choices.iter().any(|c| match c.target {
                FocusTarget::Block(b) => b.ground == at.ground && b.slab == at.slab,
                FocusTarget::Slab(s) => s == at,
                FocusTarget::Ground(g) => g == at.ground,
            });
            if hit {
                brighten(base, 0.1)
            } else {
                faces_for(Look::Dim, base, colors)
            }
        }
        TabFocus::CatchUp(CatchUpFocus::Stop { target }) => match target {
            Some(FocusTarget::Block(b)) if b.ground == at.ground && b.slab == at.slab => {
                brighten(base, 0.18)
            }
            Some(FocusTarget::Slab(s)) if *s == at => brighten(base, 0.18),
            Some(FocusTarget::Ground(g)) if *g == at.ground => brighten(base, 0.12),
            Some(_) => faces_for(Look::Dim, base, colors),
            None => base,
        },
        TabFocus::CatchUp(CatchUpFocus::End {
            known_blocks,
            known_slabs,
            known_grounds,
        }) => {
            let hit = known_slabs.contains(&at)
                || known_blocks
                    .iter()
                    .any(|b| b.ground == at.ground && b.slab == at.slab)
                || known_grounds.contains(&at.ground);
            if hit {
                tint_faces(base, colors.success, 0.2)
            } else {
                base
            }
        }
    }
}

fn tab_focus_block_visual(
    focus: &crate::canvas::parts::TabFocus,
    at: BlockRef,
    base: Faces,
    colors: &PartsColors,
) -> (Faces, Option<Hsla>, f32) {
    use crate::canvas::parts::{CatchUpFocus, ChangeAccent, ChoiceVisual, FocusTarget, TabFocus};
    let slab = SlabRef {
        ground: at.ground,
        slab: at.slab,
    };
    match focus {
        TabFocus::Story(story) => {
            let active = story.frame_targets
                || !story.blocks.is_empty()
                || !story.slabs.is_empty()
                || !story.grounds.is_empty()
                || !story.bridges.is_empty();
            if !active {
                return (base, None, 0.0);
            }
            if story.blocks.contains(&at) || story.slabs.contains(&slab) {
                (brighten(base, 0.24), Some(colors.accent), 3.0)
            } else if story.grounds.contains(&at.ground) {
                (brighten(base, 0.12), None, 1.0)
            } else {
                (faces_for(Look::Dim, base, colors), None, 0.0)
            }
        }
        TabFocus::Changes(changes) => {
            if changes.marks.is_empty() {
                return (base, None, 0.0);
            }
            // Prefer exact block/slab match and selected mark.
            let exact = changes
                .marks
                .iter()
                .filter(|m| match m.target {
                    FocusTarget::Block(b) => {
                        b == at || (b.ground == at.ground && b.slab == at.slab)
                    }
                    FocusTarget::Slab(s) => s == slab,
                    FocusTarget::Ground(_) => false,
                })
                .max_by_key(|m| m.selected);
            if let Some(m) = exact {
                let (tint, share, lift) = match m.accent {
                    ChangeAccent::Edited => (
                        colors.warning,
                        if m.selected { 0.44 } else { 0.28 },
                        if m.selected { 4.5 } else { 1.8 },
                    ),
                    ChangeAccent::Added => (
                        colors.success,
                        if m.selected { 0.44 } else { 0.28 },
                        if m.selected { 4.5 } else { 1.8 },
                    ),
                    ChangeAccent::Affected => (
                        colors.accent,
                        if m.selected { 0.34 } else { 0.2 },
                        if m.selected { 3.5 } else { 1.0 },
                    ),
                };
                return (tint_faces(base, tint, share), Some(tint), lift);
            }
            let ground_mark = changes
                .marks
                .iter()
                .filter(|m| m.target == FocusTarget::Ground(at.ground))
                .max_by_key(|m| m.selected);
            if let Some(m) = ground_mark {
                let tint = match m.accent {
                    ChangeAccent::Edited => colors.warning,
                    ChangeAccent::Added => colors.success,
                    ChangeAccent::Affected => colors.accent,
                };
                return (tint_faces(base, tint, 0.14), None, 0.0);
            }
            (faces_for(Look::Dim, base, colors), None, 0.0)
        }
        TabFocus::Quiz(quiz) | TabFocus::CatchUp(CatchUpFocus::Question(quiz)) => {
            if quiz.choices.is_empty() && quiz.subject.is_none() {
                return (base, None, 0.0);
            }
            if let Some(choice) = quiz.choices.iter().find(|c| match c.target {
                FocusTarget::Block(b) => b == at,
                FocusTarget::Slab(s) => s == slab,
                FocusTarget::Ground(_) => false,
            }) {
                return match choice.visual {
                    ChoiceVisual::Correct => (
                        tint_faces(base, colors.success, 0.45),
                        Some(colors.success),
                        4.0,
                    ),
                    ChoiceVisual::Wrong => (
                        tint_faces(base, colors.claim, 0.45),
                        Some(colors.claim),
                        2.0,
                    ),
                    ChoiceVisual::Neutral => {
                        (brighten(base, 0.18), Some(colors.accent.opacity(0.85)), 1.5)
                    }
                };
            }
            let is_subject = matches!(
                quiz.subject,
                Some(FocusTarget::Block(b)) if b == at
            ) || matches!(
                quiz.subject,
                Some(FocusTarget::Slab(s)) if s == slab
            );
            if is_subject {
                return (brighten(base, 0.25), Some(colors.accent), 3.5);
            }
            let on_involved_ground = quiz.subject == Some(FocusTarget::Ground(at.ground))
                || quiz
                    .choices
                    .iter()
                    .any(|c| c.target == FocusTarget::Ground(at.ground));
            if on_involved_ground {
                (base, None, 0.0)
            } else {
                (faces_for(Look::Dim, base, colors), None, 0.0)
            }
        }
        TabFocus::CatchUp(CatchUpFocus::Stop { target }) => match target {
            Some(FocusTarget::Block(b)) if *b == at => {
                (brighten(base, 0.25), Some(colors.accent), 3.5)
            }
            Some(FocusTarget::Slab(s)) if *s == slab => {
                (brighten(base, 0.22), Some(colors.accent), 2.5)
            }
            Some(FocusTarget::Ground(g)) if *g == at.ground => (brighten(base, 0.1), None, 0.0),
            Some(_) => (faces_for(Look::Dim, base, colors), None, 0.0),
            None => (base, None, 0.0),
        },
        TabFocus::CatchUp(CatchUpFocus::End {
            known_blocks,
            known_slabs,
            known_grounds,
        }) => {
            if known_blocks.contains(&at) || known_slabs.contains(&slab) {
                (
                    tint_faces(base, colors.success, 0.3),
                    Some(colors.success.opacity(0.85)),
                    1.5,
                )
            } else if known_grounds.contains(&at.ground) {
                (tint_faces(base, colors.success, 0.14), None, 0.0)
            } else {
                (base, None, 0.0)
            }
        }
    }
}

fn tab_focus_bridge_visual(
    focus: &crate::canvas::parts::TabFocus,
    b: usize,
    base: Faces,
    colors: &PartsColors,
) -> (Faces, bool) {
    use crate::canvas::parts::TabFocus;
    match focus {
        TabFocus::Story(story) => {
            if story.bridges.contains(&b) {
                (brighten(base, 0.3), true)
            } else if story.frame_targets
                || !story.blocks.is_empty()
                || !story.slabs.is_empty()
                || !story.grounds.is_empty()
                || !story.bridges.is_empty()
            {
                (faces_for(Look::Dim, base, colors), false)
            } else {
                (base, false)
            }
        }
        _ => (faces_for(Look::Dim, base, colors), false),
    }
}

/// Renders crisp, collision-free clickable A/B/C/D choice badges anchored onto
/// the bespoke 3D scene for Quiz and Catch-Up questions.
#[allow(clippy::too_many_arguments)]
fn draw_quiz_badges(
    ops: &mut Vec<DrawOp>,
    hits: &mut Vec<Hit>,
    scene: &PartsScene,
    view: &FrameView,
    quiz: &crate::canvas::parts::QuizFocus,
    pointer: Option<Pt>,
    room: (f32, f32),
    colors: &PartsColors,
    measure: &dyn Measure,
) {
    use crate::canvas::parts::{ChoiceVisual, FocusTarget};
    const BADGE_RADIUS: f32 = 12.5;
    const BADGE_POLE: f32 = 22.0;
    const BADGE_FONT: f32 = 13.0;
    const BADGE_SPREAD: f32 = 30.0;

    if quiz.choices.is_empty() {
        return;
    }

    // Collect label/pill rects already drawn on the scene so A/B/C/D badges
    // never cover file names (`main.tsx`), block names (`get_scan`), or bridge
    // route pills (`POST /scans`), even at compact 1100x720 viewports.
    let label_obstacles: Vec<Bounds<f32>> = ops
        .iter()
        .filter(|op| {
            matches!(
                op.what(),
                Thing::BlockName(_)
                    | Thing::FileName(_)
                    | Thing::GroundName(_)
                    | Thing::Tag(_)
                    | Thing::FeatureName(_)
                    | Thing::Sign(_)
            )
        })
        .filter_map(|op| op_bounds(op, measure))
        .collect();

    let disc_bounds = |c: Pt| Bounds {
        origin: point(c.x - BADGE_RADIUS - 2.0, c.y - BADGE_RADIUS - 2.0),
        size: size(2.0 * (BADGE_RADIUS + 2.0), 2.0 * (BADGE_RADIUS + 2.0)),
    };

    let overlap_area = |a: &Bounds<f32>, b: &Bounds<f32>, pad: f32| -> f32 {
        let ax0 = a.origin.x - pad;
        let ay0 = a.origin.y - pad;
        let ax1 = a.origin.x + a.size.width + pad;
        let ay1 = a.origin.y + a.size.height + pad;
        let bx0 = b.origin.x;
        let by0 = b.origin.y;
        let bx1 = b.origin.x + b.size.width;
        let by1 = b.origin.y + b.size.height;
        let ox = (ax1.min(bx1) - ax0.max(bx0)).max(0.0);
        let oy = (ay1.min(by1) - ay0.max(by0)).max(0.0);
        ox * oy
    };

    let min_x = BADGE_RADIUS + 8.0;
    let max_x = (room.0 - BADGE_RADIUS - 8.0).max(min_x);
    let min_y = BADGE_RADIUS + 8.0;
    let max_y = (room.1 - BADGE_RADIUS - 8.0).max(min_y);

    // Group choices that share the same anchor target so badges fan out
    // cleanly side by side instead of colliding.
    let mut group_counts: std::collections::HashMap<FocusTarget, usize> =
        std::collections::HashMap::new();
    for choice in &quiz.choices {
        *group_counts.entry(choice.target).or_default() += 1;
    }
    let mut group_seen: std::collections::HashMap<FocusTarget, usize> =
        std::collections::HashMap::new();
    let mut placed_discs: Vec<Bounds<f32>> = Vec::new();

    for choice in &quiz.choices {
        let Some(area) = focus_target_box(scene, choice.target) else {
            continue;
        };
        let base_foot = match choice.target {
            FocusTarget::Ground(_) => view.at(
                area.x + area.width * 0.5,
                area.y + area.height,
                area.z + area.depth * 0.5,
            ),
            _ => flag_foot(view, &area),
        };
        let total = group_counts[&choice.target];
        let slot = {
            let entry = group_seen.entry(choice.target).or_default();
            let s = *entry;
            *entry += 1;
            s
        };
        let spread_dx = if total > 1 {
            (slot as f32 - (total as f32 - 1.0) * 0.5) * BADGE_SPREAD
        } else {
            0.0
        };
        let foot = point((base_foot.x + spread_dx).clamp(min_x, max_x), base_foot.y);

        // Search candidate offsets (straight up first, then angled poles and
        // gentle downward/side escapes) to pick a clean spot clear of both
        // previously placed badges and all scene text/pill labels.
        let candidate_offsets: &[(f32, f32)] = &[
            (0.0, -BADGE_POLE),
            (0.0, -(BADGE_POLE + 16.0)),
            (0.0, -(BADGE_POLE + 32.0)),
            (-26.0, -(BADGE_POLE + 10.0)),
            (26.0, -(BADGE_POLE + 10.0)),
            (-36.0, -(BADGE_POLE + 28.0)),
            (36.0, -(BADGE_POLE + 28.0)),
            (0.0, -(BADGE_POLE + 52.0)),
            (-48.0, -(BADGE_POLE + 44.0)),
            (48.0, -(BADGE_POLE + 44.0)),
            (0.0, -(BADGE_POLE + 74.0)),
            (-32.0, BADGE_POLE + 16.0),
            (32.0, BADGE_POLE + 16.0),
            (0.0, BADGE_POLE + 28.0),
            (-56.0, -(BADGE_POLE + 68.0)),
            (56.0, -(BADGE_POLE + 68.0)),
            (0.0, -(BADGE_POLE + 98.0)),
        ];

        let mut best_center = point(
            foot.x,
            (foot.y - BADGE_POLE - BADGE_RADIUS).clamp(min_y, max_y),
        );
        let mut best_penalty = f32::INFINITY;
        for &(dx, dy) in candidate_offsets {
            let raw_y = if dy < 0.0 {
                foot.y + dy - BADGE_RADIUS
            } else {
                foot.y + dy + BADGE_RADIUS
            };
            let cand = point((foot.x + dx).clamp(min_x, max_x), raw_y.clamp(min_y, max_y));
            let disc = disc_bounds(cand);
            let badge_hit: f32 = placed_discs
                .iter()
                .map(|other| overlap_area(&disc, other, 3.0))
                .sum();
            let label_hit: f32 = label_obstacles
                .iter()
                .map(|obs| overlap_area(&disc, obs, 2.5))
                .sum();
            let dist = ((cand.x - foot.x).powi(2) + (cand.y - foot.y).powi(2)).sqrt();
            if badge_hit == 0.0 && label_hit == 0.0 {
                best_center = cand;
                break;
            }
            // Heavily penalize badge collisions and label overlaps; prefer closer poles.
            let penalty = badge_hit * 100.0 + label_hit * 10.0 + dist * 0.2;
            if penalty < best_penalty {
                best_penalty = penalty;
                best_center = cand;
            }
        }
        let center = best_center;
        let hit_bounds = disc_bounds(center);
        placed_discs.push(hit_bounds);
        let hovered = !quiz.answered && pointer.is_some_and(|at| contains(&hit_bounds, at));
        let what = Thing::QuizBadge(choice.index);

        // Pole from anchor to nearest point on the badge ring.
        let vx = foot.x - center.x;
        let vy = foot.y - center.y;
        let vlen = (vx * vx + vy * vy).sqrt();
        if vlen > BADGE_RADIUS + 1.0 {
            let rim = point(
                center.x + vx / vlen * BADGE_RADIUS,
                center.y + vy / vlen * BADGE_RADIUS,
            );
            ops.push(DrawOp::Line {
                from: foot,
                to: rim,
                width: 1.2,
                color: colors.text.opacity(0.55),
                what,
            });
        }

        let (fill, ring, ink) = match choice.visual {
            ChoiceVisual::Correct => (colors.success, colors.success, colors.canvas),
            ChoiceVisual::Wrong => (colors.claim, colors.claim, colors.white),
            ChoiceVisual::Neutral if hovered => (colors.accent, colors.accent, colors.canvas),
            ChoiceVisual::Neutral => (colors.canvas.opacity(0.94), colors.accent, colors.text),
        };
        ops.push(DrawOp::Ellipse {
            center,
            rx: BADGE_RADIUS,
            ry: BADGE_RADIUS,
            color: fill,
            what,
        });
        ops.push(DrawOp::Ring {
            points: crate::canvas::parts_paint::ellipse_points(center, BADGE_RADIUS, BADGE_RADIUS),
            width: if hovered { 2.0 } else { 1.6 },
            color: ring,
            what,
        });
        let label = choice.letter.to_string();
        let width = measure.width(&label, BADGE_FONT, FontWeight::BOLD, false);
        ops.push(DrawOp::Text {
            text: label,
            at: point(center.x - width * 0.5, center.y - 9.0),
            size: BADGE_FONT,
            line_height: 18.0,
            color: ink,
            weight: FontWeight::BOLD,
            mono: false,
            halo: None,
            what,
        });
        if !quiz.answered {
            hits.push(Hit {
                target: Target::QuizChoice(choice.index),
                area: hit_bounds,
                group: 0,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use super::*;

    use crate::canvas::parts::{sample, PartsPicture};

    /// Widths from the number of characters: the code font is 0.6 of its
    /// size per character, the text font a little narrower.
    struct CharMeasure;

    impl Measure for CharMeasure {
        fn width(&self, text: &str, size: f32, weight: FontWeight, mono: bool) -> f32 {
            let per = if mono {
                0.6
            } else if weight == FontWeight::BOLD {
                0.58
            } else {
                0.54
            };
            text.chars().count() as f32 * size * per
        }
    }

    fn picture() -> PartsPicture {
        static PICTURE: std::sync::OnceLock<PartsPicture> = std::sync::OnceLock::new();
        PICTURE.get_or_init(|| sample::picture("frame").1).clone()
    }

    fn colors() -> PartsColors {
        PartsColors::of(&ThemeTokens::static_noir())
    }

    fn frame_of(
        picture: &PartsPicture,
        camera: StackCamera,
        room: (f32, f32),
        t: f32,
        reduce_motion: bool,
        pointer: Option<Pt>,
    ) -> Frame {
        let colors = colors();
        let input = FrameInput {
            scene: &picture.scene,
            words: &picture.words,
            camera,
            colors: &colors,
            size: room,
            t,
            reduce_motion,
            pointer,
            press: None,
            follow: [None; 3],
            mode: PartsMode {
                can_follow: true,
                ..PartsMode::default()
            },
        };
        build_frame(&input, &CharMeasure)
    }

    /// A web app of many files and its server, as on a big project.
    fn many_files() -> PartsPicture {
        static PICTURE: std::sync::OnceLock<PartsPicture> = std::sync::OnceLock::new();
        PICTURE.get_or_init(|| many_files_called("Step")).clone()
    }

    /// A web app of many files whose names begin with `stem`, and its
    /// server.
    fn many_files_called(stem: &str) -> PartsPicture {
        let count = 36;
        let mut owned: Vec<(String, String)> = Vec::new();
        for n in 0..count {
            let next = if n + 1 < count {
                format!("import {{ step{} }} from './{stem}{}';\n\n", n + 1, n + 1)
            } else {
                "import { send } from './api';\n\n".to_string()
            };
            let body = if n + 1 < count {
                format!("  return step{}();\n", n + 1)
            } else {
                "  return send();\n".to_string()
            };
            owned.push((
                format!("src/{stem}{n}.tsx"),
                format!("{next}export function step{n}() {{\n{body}}}\n"),
            ));
        }
        let mut api = String::from(
            "export async function send() {\n  const answer = await fetch('/api/items', { method: 'POST' });\n  return answer.json();\n}\n\n",
        );
        api.push_str("export async function list() {\n  const answer = await fetch('/api/items');\n  return answer.json();\n}\n");
        let main = format!("import {{ step0 }} from './{stem}0';\nimport {{ list }} from './api';\n\nexport async function start() {{\n  await list();\n  await step0();\n}}\n\nstart();\n");
        let mut files: Vec<(&str, &str)> = vec![
            ("package.json", "{ \"name\": \"many-web\", \"dependencies\": { \"react\": \"^19.0.0\" } }\n"),
            ("src/main.tsx", main.as_str()),
            ("src/api.ts", api.as_str()),
            ("backend/pyproject.toml", "[project]\nname = \"many-server\"\nversion = \"0.1.0\"\ndependencies = [\"fastapi>=0.115\"]\n"),
            ("backend/app/__init__.py", ""),
            ("backend/app/main.py", "from fastapi import FastAPI\n\napp = FastAPI()\n\n@app.post(\"/api/items\")\ndef add_item():\n    return {}\n\n@app.get(\"/api/items\")\ndef list_items():\n    return []\n"),
        ];
        for (path, text) in &owned {
            files.push((path.as_str(), text.as_str()));
        }
        sample::picture_of("many-files", &[&files]).1
    }

    #[test]
    fn every_file_name_stays_inside_the_window() {
        // A long ground of files with long names, as on a big web app: the
        // farthest slab's corner lies near the window's left side, and a
        // name centered under it would be cut by the edge (#506).
        let long = many_files_called("UserLocationSelectorStep");
        let mut pictures = three_pictures();
        pictures.push(many_files());
        pictures.push(crowded());
        pictures.push(long);
        for (k, picture) in pictures.iter().enumerate() {
            for room in [(1100.0, 720.0), (1424.0, 838.0), (1920.0, 1080.0)] {
                let mut frames = vec![(
                    "whole".to_string(),
                    frame_of(picture, FIRST_CAMERA, room, 30.0, true, None),
                )];
                if let Some(bridge) = picture.first_way() {
                    let count = picture.ways[bridge].as_ref().unwrap().stops.len();
                    for stop in [0, count / 2, count - 1] {
                        frames.push((
                            format!("walk stop {stop}"),
                            following_frame(picture, stop, room),
                        ));
                    }
                }
                for (what, frame) in frames {
                    for op in &frame.ops {
                        if !matches!(op.what(), Thing::FileName(_)) {
                            continue;
                        }
                        let b = op_bounds(op, &CharMeasure).unwrap();
                        assert!(
                            b.origin.x >= NAME_EDGE - 0.5
                                && b.origin.x + b.size.width <= room.0 - NAME_EDGE + 0.5,
                            "picture {k}, {room:?}, {what}: {op:?} is cut by the window"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn a_file_name_with_no_place_inside_the_window_is_left_out() {
        // A slab whose corners all lie at the window's left side: no place
        // below a corner keeps a long name inside, so it gets none.
        let corners = [
            point(10.0, 300.0),
            point(30.0, 290.0),
            point(50.0, 300.0),
            point(30.0, 310.0),
        ];
        let sides = (NAME_EDGE, 300.0);
        assert_eq!(file_name_place(&corners, 400.0, &[], sides), None);
        // A short name finds a place beside the corner, inside.
        let at = file_name_place(&corners, 60.0, &[], sides).expect("a place");
        assert!(at.x >= NAME_EDGE && at.x + 60.0 <= sides.1, "{at:?}");
        // Far from the edges the first place, under the corner farthest
        // left, stays where it was.
        let middle = corners.map(|p| point(p.x + 400.0, p.y));
        assert_eq!(
            file_name_place(&middle, 60.0, &[], (NAME_EDGE, 1000.0 - NAME_EDGE)),
            Some(point(410.0 - 30.0, 300.0 + 14.0 - 9.0))
        );
    }

    #[test]
    fn on_a_ground_of_many_files_no_file_name_covers_a_name_or_a_note() {
        let picture = many_files();
        let files: usize = picture.scene.grounds.iter().map(|g| g.slabs.len()).sum();
        assert!(files >= 12, "{files} files are drawn");
        let measure =
            crate::canvas::parts_svg::FontMeasure::new(&crate::canvas::parts_svg::fonts_folder());
        let colors = colors();
        for room in [(1100.0, 720.0), (1424.0, 838.0), (1920.0, 1080.0)] {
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
                        ..PartsMode::default()
                    },
                },
                &measure,
            );
            let boxes = |what: fn(Thing) -> bool| -> Vec<(String, Bounds<f32>)> {
                frame
                    .ops
                    .iter()
                    .filter(|op| what(op.what()))
                    .filter_map(|op| match op {
                        DrawOp::Text { text, .. } if !text.trim().is_empty() => {
                            op_bounds(op, &measure).map(|b| (text.clone(), b))
                        }
                        _ => None,
                    })
                    .collect()
            };
            let files = boxes(|what| matches!(what, Thing::FileName(_)));
            assert!(!files.is_empty(), "{room:?}: some file names");
            let others = boxes(|what| {
                matches!(
                    what,
                    Thing::BlockName(_) | Thing::GroundName(_) | Thing::Note(_)
                )
            });
            for (i, (a, ab)) in files.iter().enumerate() {
                for (b, bb) in &files[i + 1..] {
                    assert!(!overlaps(ab, bb, 0.0), "{room:?}: {a} on {b}");
                }
                for (b, bb) in &others {
                    assert!(!overlaps(ab, bb, 0.0), "{room:?}: {a} on {b}");
                }
            }
        }
    }

    /// A web app with many requests to long routes in a few files, and its
    /// server, as on a big project: the tags have to share little room.
    fn crowded() -> PartsPicture {
        static PICTURE: std::sync::OnceLock<PartsPicture> = std::sync::OnceLock::new();
        PICTURE
            .get_or_init(|| {
                let names: [&str; 14] = [
                    "documents.export", "documents.users", "documents.move",
                    "groups.add_user", "groups.deleteAll", "groups.memberships",
                    "collections.import", "collections.export", "collections.duplicate",
                    "comments.add_reaction", "accessRequests.approve", "accessRequests.dismiss",
                    "shares.revoke", "stars.create",
                ];
                // Four files of requests and four of routes, as a big app
                // keeps them.
                let groups = ["documents", "groups", "collections", "comments"];
                let mut owned: Vec<(String, String)> = Vec::new();
                let mut main = String::new();
                let mut calls = Vec::new();
                for (g, group) in groups.iter().enumerate() {
                    let mut api = String::from("import { postJson } from './client';\n\n");
                    let mut server = String::from(
                        "from fastapi import APIRouter\n\nrouter = APIRouter()\n\n",
                    );
                    for n in 0..4 {
                        let name = &names[(g * 4 + n) % names.len()];
                        let route = format!("/api/{group}.{}", name.split('.').nth(1).unwrap());
                        api.push_str(&format!(
                            "export function {group}{n}() {{\n  return postJson('{route}');\n}}\n\n"
                        ));
                        server.push_str(&format!(
                            "@router.post(\"{route}\")\ndef {group}_{n}():\n    return {{}}\n\n"
                        ));
                        main.push_str(&format!("import {{ {group}{n} }} from './api/{group}';\n"));
                        calls.push(format!("{group}{n}"));
                    }
                    owned.push((format!("src/api/{group}.ts"), api));
                    owned.push((format!("backend/app/{group}.py"), server));
                }
                main.push_str("\nexport async function start() {\n");
                for call in &calls {
                    main.push_str(&format!("  await {call}();\n"));
                }
                main.push_str("}\n\nstart();\n");
                let mut app = String::from("from fastapi import FastAPI\n\n");
                for group in groups {
                    app.push_str(&format!("from .{group} import router as {group}\n"));
                }
                app.push_str("\napp = FastAPI()\n");
                for group in groups {
                    app.push_str(&format!("app.include_router({group})\n"));
                }
                let mut files: Vec<(&str, &str)> = vec![
                    ("package.json", "{ \"name\": \"big-web\", \"dependencies\": { \"react\": \"^19.0.0\" } }\n"),
                    ("src/main.tsx", main.as_str()),
                    ("src/client.ts", "export async function postJson(path: string, body?: unknown) {\n  const answer = await fetch(path, { method: 'POST', body: JSON.stringify(body) });\n  return answer.json();\n}\n"),
                    ("backend/pyproject.toml", "[project]\nname = \"big-server\"\nversion = \"0.1.0\"\ndependencies = [\"fastapi>=0.115\"]\n"),
                    ("backend/app/__init__.py", ""),
                    ("backend/app/main.py", app.as_str()),
                ];
                for (path, text) in &owned {
                    files.push((path.as_str(), text.as_str()));
                }
                sample::picture_of("crowded", &[&files]).1
            })
            .clone()
    }

    #[test]
    fn on_a_crowded_picture_no_tag_covers_a_tag_or_a_name() {
        let picture = crowded();
        assert!(
            picture.scene.bridges.len() >= 12,
            "{} bridges",
            picture.scene.bridges.len()
        );
        let measure =
            crate::canvas::parts_svg::FontMeasure::new(&crate::canvas::parts_svg::fonts_folder());
        let colors = colors();
        for room in [(1100.0, 720.0), (1424.0, 838.0), (1920.0, 1080.0)] {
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
                        ..PartsMode::default()
                    },
                },
                &measure,
            );
            let tags: Vec<Bounds<f32>> = frame
                .ops
                .iter()
                .filter_map(|op| match op {
                    DrawOp::Rect {
                        bounds,
                        what: Thing::Tag(_),
                        ..
                    } => Some(*bounds),
                    _ => None,
                })
                .collect();
            assert!(!tags.is_empty(), "{room:?}: some tags");
            let names: Vec<(String, Bounds<f32>)> = frame
                .ops
                .iter()
                .filter(|op| {
                    matches!(
                        op.what(),
                        Thing::BlockName(_) | Thing::FileName(_) | Thing::GroundName(_)
                    )
                })
                .filter_map(|op| match op {
                    DrawOp::Text { text, .. } if !text.trim().is_empty() => {
                        op_bounds(op, &measure).map(|b| (text.clone(), b))
                    }
                    _ => None,
                })
                .collect();
            for (i, a) in tags.iter().enumerate() {
                for b in &tags[i + 1..] {
                    assert!(!overlaps(a, b, 0.0), "{room:?}: two tags meet: {a:?} {b:?}");
                }
                for (text, b) in &names {
                    assert!(!overlaps(a, b, 0.0), "{room:?}: a tag on {text}");
                }
            }
        }
    }

    fn idle(picture: &PartsPicture) -> Frame {
        frame_of(picture, FIRST_CAMERA, (1424.0, 838.0), 30.0, true, None)
    }

    fn texts(frame: &Frame, what: impl Fn(Thing) -> bool) -> Vec<String> {
        frame
            .ops
            .iter()
            .filter(|op| what(op.what()))
            .filter_map(|op| match op {
                DrawOp::Text { text, .. } | DrawOp::StyledLine { text, .. } => Some(text.clone()),
                _ => None,
            })
            .collect()
    }

    fn said(frame: &Frame, what: Thing) -> String {
        texts(frame, |thing| thing == what).join(" ")
    }

    #[test]
    fn every_block_and_bridge_is_drawn_with_its_name() {
        let picture = picture();
        let frame = idle(&picture);
        let scene = &picture.scene;
        for item in scene.items() {
            let thing = match item {
                PartsItem::Ground(g) => Thing::Ground(g),
                PartsItem::Slab(at) => Thing::Slab(at),
                PartsItem::Block(at) => Thing::Block(at),
                PartsItem::Bridge(b) => Thing::Bridge(b),
            };
            let faces = frame
                .ops
                .iter()
                .filter(|op| op.what() == thing && matches!(op, DrawOp::Polygon { .. }))
                .count();
            assert_eq!(faces, 3, "{item:?} shows three faces");
        }
        let mut names = texts(&frame, |thing| matches!(thing, Thing::BlockName(_)));
        names.sort();
        for name in [
            "createScan",
            "deleteScan",
            "getScan",
            "listScans",
            "uploadVideo",
            "start",
        ] {
            assert!(
                names.iter().any(|shown| shown == name),
                "{name} in {names:?}"
            );
        }
        for name in ["create_scan", "upload_video", "get_scan", "list_scans"] {
            assert!(
                names.iter().any(|shown| shown == name),
                "{name} in {names:?}"
            );
        }
        let files = texts(&frame, |thing| matches!(thing, Thing::FileName(_)));
        for file in ["main.tsx", "api.ts", "scans.py"] {
            assert!(
                files.iter().any(|shown| shown == file),
                "{file} in {files:?}"
            );
        }
        assert_eq!(said(&frame, Thing::GroundName(0)), "web app");
        assert_eq!(said(&frame, Thing::GroundName(1)), "server");
        let mut tags = texts(&frame, |thing| matches!(thing, Thing::Tag(_)));
        tags.sort();
        assert_eq!(
            tags,
            [
                "GET /scans",
                "GET /scans/*",
                "POST /scans",
                "POST /scans/*/video"
            ]
        );
    }

    /// A map someone else made: one sentence under the headline says so,
    /// and the row has the button that starts fresh, next to the usual
    /// ones, which asks for a yes first (#401). The person's own map has
    /// neither.
    #[test]
    fn a_map_someone_else_made_says_so_and_offers_to_start_fresh() {
        let picture = picture();
        let colors = colors();
        let frame_from = |foreign: bool, fresh_asked: bool, from_folder: Option<&str>| {
            let input = FrameInput {
                scene: &picture.scene,
                words: &picture.words,
                camera: FIRST_CAMERA,
                colors: &colors,
                size: (1424.0, 838.0),
                t: 30.0,
                reduce_motion: true,
                pointer: None,
                press: None,
                follow: [None; 3],
                mode: PartsMode {
                    can_follow: true,
                    foreign,
                    fresh_asked,
                    from_folder,
                    ..PartsMode::default()
                },
            };
            build_frame(&input, &CharMeasure)
        };
        let frame_for = |foreign: bool, fresh_asked: bool| frame_from(foreign, fresh_asked, None);
        let keys = |frame: &Frame| -> Vec<ActionKey> {
            frame
                .hits
                .iter()
                .filter_map(|hit| match hit.target {
                    Target::Key(key) => Some(key),
                    _ => None,
                })
                .collect()
        };
        let theirs = frame_for(true, false);
        let said = texts(&theirs, |_| true).join(" ");
        assert!(said.contains(und_core::trust::FOREIGN_MAP), "{said}");
        assert_eq!(
            keys(&theirs),
            [ActionKey::Main, ActionKey::Quiz, ActionKey::StartFresh]
        );
        assert_eq!(ActionKey::StartFresh.label(), "F");
        assert_eq!(ActionKey::StartFresh.words(), "Start fresh");

        // Once pressed, it asks: only the yes and the way back are left.
        let asked = frame_for(true, true);
        assert_eq!(keys(&asked), [ActionKey::SureFresh, ActionKey::KeepMap]);
        assert_eq!(ActionKey::SureFresh.words(), "Yes, start fresh");

        // The person's own map of another folder names that folder.
        let copied = frame_from(true, false, Some("/work/first"));
        let said = texts(&copied, |_| true).join(" ");
        assert!(
            said.contains(&und_core::trust::from_elsewhere("/work/first")),
            "{said}"
        );
        assert!(said.contains("Start fresh here"), "{said}");

        let mine = frame_for(false, false);
        let said = texts(&mine, |_| true).join(" ");
        assert!(!said.contains("someone else"), "{said}");
        assert!(!keys(&mine).contains(&ActionKey::StartFresh));
    }

    #[test]
    fn the_three_notes_say_what_the_board_says() {
        let picture = picture();
        let frame = idle(&picture);
        assert_eq!(
            said(&frame, Thing::Note(NoteKind::Start)),
            "it starts here line 3 of src/main.tsx"
        );
        assert_eq!(
            said(&frame, Thing::Note(NoteKind::Bridge)),
            "each bridge is one request from the web app to the server"
        );
        assert_eq!(
            said(&frame, Thing::Note(NoteKind::Warning)),
            "nothing on the server answers DELETE /scans/* line 20 of src/api.ts"
        );
        // The words that name things are bold and in the thing's color.
        let colors = colors();
        let look = |word: &str| {
            frame.ops.iter().find_map(|op| match op {
                DrawOp::Text {
                    text,
                    color,
                    weight,
                    what: Thing::Note(NoteKind::Bridge),
                    ..
                } if text == word => Some((*color, *weight)),
                _ => None,
            })
        };
        assert_eq!(look("bridge"), Some((colors.bridge_word, FontWeight::BOLD)));
        assert_eq!(look("server"), Some((colors.server, FontWeight::BOLD)));
        assert_eq!(look("request"), Some((colors.text, FontWeight::NORMAL)));
    }

    #[test]
    fn every_word_of_a_warning_note_has_the_warning_color() {
        let picture = picture();
        let frame = idle(&picture);
        let colors = colors();
        let mut runs = 0;
        let mut bold = Vec::new();
        for op in &frame.ops {
            if let DrawOp::Text {
                text,
                color,
                weight,
                what: Thing::Note(NoteKind::Warning),
                ..
            } = op
            {
                runs += 1;
                assert_eq!(color.opacity(1.0), colors.warning, "{text}");
                if *weight == FontWeight::BOLD {
                    bold.push(text.as_str());
                }
            }
        }
        assert!(runs > 0, "the sample has a warning note");
        // Facts read from the code are gold, not the red of an agent's claim.
        assert_ne!(colors.warning, colors.claim);
        // Emphasis is by weight (and the code font), not by color.
        assert!(bold.contains(&"server"), "{bold:?}");
    }

    #[test]
    fn a_block_for_the_whole_file_shows_the_name_once() {
        let picture = picture();
        let frame = idle(&picture);
        let scene = &picture.scene;
        let (g, s) = scene
            .grounds
            .iter()
            .enumerate()
            .find_map(|(g, ground)| {
                let s = ground.slabs.iter().position(
                    |slab| matches!(slab.blocks.as_slice(), [only] if only.node == slab.file),
                )?;
                Some((g, s))
            })
            .expect("main.py of the sample has no function");
        assert_eq!(picture.words.files[g][s], "main.py");
        let at = SlabRef { ground: g, slab: s };
        let block = BlockRef {
            ground: g,
            slab: s,
            block: 0,
        };
        assert_eq!(said(&frame, Thing::BlockName(block)), "main.py");
        assert_eq!(said(&frame, Thing::FileName(at)), "");
        let shown = texts(&frame, |_| true);
        assert_eq!(shown.iter().filter(|text| *text == "main.py").count(), 1);
        // A file with functions keeps its name beside its slab.
        let files = texts(&frame, |thing| matches!(thing, Thing::FileName(_)));
        assert!(files.iter().any(|file| file == "scans.py"), "{files:?}");
    }

    #[test]
    fn the_action_row_has_three_buttons_and_only_the_main_one_is_light() {
        let picture = picture();
        let frame = idle(&picture);
        let buttons: Vec<(ActionKey, bool)> = frame
            .ops
            .iter()
            .filter_map(|op| match op {
                DrawOp::Button {
                    drawing,
                    what: Thing::Key(key),
                } => Some((*key, drawing.main)),
                _ => None,
            })
            .collect();
        assert_eq!(
            buttons,
            [
                (ActionKey::Main, true),
                (ActionKey::Quiz, false),
                (ActionKey::AddScreen, false),
            ]
        );
        assert_eq!(
            texts(&frame, |what| matches!(what, Thing::KeyWords(_))),
            ["See what happens", "Quiz me", "Add visual"]
        );
        // The words are plain, not bold, and sit in the middle of their
        // button.
        for op in &frame.ops {
            if let DrawOp::Text {
                weight,
                what: Thing::KeyWords(_),
                ..
            } = op
            {
                assert_eq!(*weight, FontWeight::NORMAL);
            }
        }
    }

    #[test]
    fn the_top_line_names_the_kinds_of_the_parts() {
        let picture = picture();
        assert_eq!(
            top_line_text(&picture.words, &picture.scene),
            "scan-videos is a web app that talks to its own server"
        );
        // A second server.
        let mut scene = picture.scene.clone();
        let mut words = picture.words.clone();
        scene.grounds.push(scene.grounds[1].clone());
        words.kinds.push(words.kinds[1]);
        assert_eq!(
            top_line_text(&words, &scene),
            "scan-videos is a web app that talks to its 2 servers"
        );
        // Parts of other kinds go by their kind names.
        words.kinds = vec![PartKind::DesktopApp, PartKind::Library, PartKind::Server];
        assert_eq!(
            top_line_text(&words, &scene),
            "scan-videos is a desktop app that talks to its library and its server"
        );
        let frame = idle(&picture);
        let line = said(&frame, Thing::TopLine);
        assert_eq!(
            line,
            "scan-videos is a web app that talks to its own server"
        );
    }

    /// The top face of a box, on screen.
    fn roof(view: &FrameView, area: Box3) -> Vec<Pt> {
        let top = area.y + area.height;
        vec![
            view.at(area.x, top, area.z),
            view.at(area.x + area.width, top, area.z),
            view.at(area.x + area.width, top, area.z + area.depth),
            view.at(area.x, top, area.z + area.depth),
        ]
    }

    #[test]
    fn notes_stay_in_the_window_on_their_things_and_apart() {
        let picture = picture();
        let scene = &picture.scene;
        for room in [(1424.0, 838.0), (1000.0, 640.0), (760.0, 560.0)] {
            for turn in [45.0, 20.0, 80.0, 150.0, 260.0] {
                let camera = StackCamera {
                    turn,
                    ..FIRST_CAMERA
                };
                let frame = frame_of(&picture, camera, room, 30.0, true, None);
                let view = frame.view.expect("the picture fits the window");
                assert_eq!(frame.notes.len(), 3, "{room:?} {turn}");
                for note in &frame.notes {
                    let b = note.bounds;
                    assert!(
                        b.origin.x >= 0.0
                            && b.origin.y >= 0.0
                            && b.origin.x + b.size.width <= room.0
                            && b.origin.y + b.size.height <= room.1,
                        "{:?} leaves the window {room:?} at {turn}: {b:?}",
                        note.kind
                    );
                    let thing = match note.kind {
                        NoteKind::Start => {
                            scene
                                .block(picture.words.start.as_ref().unwrap().block)
                                .area
                        }
                        NoteKind::Warning => {
                            scene
                                .block(picture.words.warning.as_ref().unwrap().spot.block)
                                .area
                        }
                        NoteKind::Bridge => scene.bridges.last().unwrap().area,
                        NoteKind::Match(_)
                        | NoteKind::Said(_)
                        | NoteKind::Reading
                        | NoteKind::Finished
                        | NoteKind::Changed(_)
                        | NoteKind::Dimmed(_)
                        | NoteKind::Unchanged
                        | NoteKind::Shared
                        | NoteKind::Odd => unreachable!("no typed words or agent here"),
                    };
                    assert!(
                        ring_contains(&roof(&view, thing), note.anchor),
                        "{:?}'s dot is off its thing at {turn}",
                        note.kind
                    );
                }
                for (k, a) in frame.notes.iter().enumerate() {
                    for b in &frame.notes[k + 1..] {
                        assert!(
                            !overlaps(&a.bounds, &b.bounds, 0.0),
                            "{:?} covers {:?} in {room:?} at {turn}",
                            a.kind,
                            b.kind
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn a_note_follows_its_dot_and_stays_in_the_window() {
        let picture = picture();
        let colors = colors();
        let mut input = FrameInput {
            scene: &picture.scene,
            words: &picture.words,
            camera: FIRST_CAMERA,
            colors: &colors,
            size: (1424.0, 838.0),
            t: 30.0,
            reduce_motion: true,
            pointer: None,
            press: None,
            follow: [None; 3],
            mode: PartsMode {
                can_follow: true,
                ..PartsMode::default()
            },
        };
        let rest = build_frame(&input, &CharMeasure);
        // The text lags far behind its dot: it is still kept inside.
        input.follow = [Some(point(-900.0, -900.0)); 3];
        let lagging = build_frame(&input, &CharMeasure);
        for (before, after) in rest.notes.iter().zip(&lagging.notes) {
            assert_eq!(before.anchor, after.anchor, "the dot stays on its thing");
            assert!(after.bounds.origin.x >= 0.0 && after.bounds.origin.y >= 0.0);
        }
    }

    /// The commands as text, without those that move while idle.
    fn still_part(frame: &Frame) -> Vec<String> {
        frame
            .ops
            .iter()
            .filter(|op| !matches!(op.what(), Thing::Key(ActionKey::Main) | Thing::Light(_)))
            .map(|op| format!("{op:?}"))
            .collect()
    }

    #[test]
    fn with_less_motion_the_first_frame_is_the_end_state() {
        let picture = picture();
        let first = frame_of(&picture, FIRST_CAMERA, (1424.0, 838.0), 0.0, true, None);
        let late = frame_of(&picture, FIRST_CAMERA, (1424.0, 838.0), 60.0, false, None);
        assert_eq!(still_part(&first), still_part(&late));
        assert!(!first
            .ops
            .iter()
            .any(|op| matches!(op.what(), Thing::Light(_))));
    }

    #[test]
    fn while_idle_only_the_bridge_lights_move() {
        let picture = picture();
        let room = (1424.0, 838.0);
        let one = frame_of(&picture, FIRST_CAMERA, room, 6.0, false, None);
        let two = frame_of(&picture, FIRST_CAMERA, room, 7.3, false, None);
        assert_eq!(still_part(&one), still_part(&two));
        // The main button stands still: it does not breathe.
        let main = |frame: &Frame| {
            frame
                .ops
                .iter()
                .filter(|op| op.what() == Thing::Key(ActionKey::Main))
                .map(|op| format!("{op:?}"))
                .collect::<Vec<_>>()
        };
        assert_eq!(main(&one), main(&two));
    }

    #[test]
    fn the_picture_builds_from_nothing() {
        let picture = picture();
        let start = frame_of(&picture, FIRST_CAMERA, (1424.0, 838.0), 0.0, false, None);
        assert!(!start.ops.iter().any(|op| matches!(
            op.what(),
            Thing::Block(_) | Thing::Bridge(_) | Thing::Key(_)
        )));
        let built = frame_of(&picture, FIRST_CAMERA, (1424.0, 838.0), 5.0, false, None);
        assert!(built.ops.len() > start.ops.len());
    }

    #[test]
    fn pointing_at_a_word_lights_its_thing_and_underlines_it() {
        let picture = picture();
        let frame = idle(&picture);
        let hit = frame
            .hits
            .iter()
            .find(|hit| hit.target == Target::Word(Names::Ground(0)))
            .expect("the note names the web app");
        let middle = point(
            hit.area.origin.x + hit.area.size.width / 2.0,
            hit.area.origin.y + hit.area.size.height / 2.0,
        );
        let pointed = frame_of(
            &picture,
            FIRST_CAMERA,
            (1424.0, 838.0),
            30.0,
            true,
            Some(middle),
        );
        assert_eq!(pointed.pointed, Some(Target::Word(Names::Ground(0))));
        assert!(pointed.ops.iter().any(|op| op.what() == Thing::Rim(0)));
        assert!(!pointed.ops.iter().any(|op| op.what() == Thing::Rim(1)));
        let lines = |frame: &Frame| {
            frame
                .ops
                .iter()
                .filter(|op| {
                    matches!(
                        op,
                        DrawOp::Rect {
                            what: Thing::Note(_),
                            ..
                        }
                    )
                })
                .count()
        };
        assert_eq!(lines(&frame), 0);
        assert!(lines(&pointed) > 0, "a line under the pointed word");
    }

    #[test]
    fn pointing_at_a_block_lights_it_and_tells_which_it_is() {
        let picture = picture();
        let frame = idle(&picture);
        let view = frame.view.unwrap();
        let at = picture.words.warning.as_ref().unwrap().spot.block;
        let area = picture.scene.block(at).area;
        let middle = view.at(
            area.x + area.width / 2.0,
            area.y + area.height,
            area.z + area.depth / 2.0,
        );
        let pointed = frame_of(
            &picture,
            FIRST_CAMERA,
            (1424.0, 838.0),
            30.0,
            true,
            Some(middle),
        );
        assert_eq!(pointed.pointed, Some(Target::Block(at)));
    }

    #[test]
    fn one_frame_is_quick() {
        let picture = picture();
        let started = Instant::now();
        let rounds = 50;
        for round in 0..rounds {
            let _ = frame_of(
                &picture,
                FIRST_CAMERA,
                (1424.0, 838.0),
                5.0 + round as f32 * 0.016,
                false,
                None,
            );
        }
        let each = started.elapsed().as_secs_f64() * 1000.0 / f64::from(rounds);
        eprintln!("one frame of the sample: {each:.3} ms");
        assert!(each < 16.0, "{each} ms");
    }

    // -----------------------------------------------------------------
    // Following one request
    // -----------------------------------------------------------------

    /// The frame while the first request is followed, at stop `stop`.
    fn following_frame(picture: &PartsPicture, stop: usize, room: (f32, f32)) -> Frame {
        following_frame_from(picture, stop, room, FIRST_CAMERA)
    }

    fn following_frame_from(
        picture: &PartsPicture,
        stop: usize,
        room: (f32, f32),
        camera: StackCamera,
    ) -> Frame {
        let colors = colors();
        let bridge = picture.first_way().expect("a way");
        let input = FrameInput {
            scene: &picture.scene,
            words: &picture.words,
            camera,
            colors: &colors,
            size: room,
            t: 30.0,
            reduce_motion: true,
            pointer: None,
            press: None,
            follow: [None; 3],
            mode: PartsMode {
                can_follow: true,
                foreign: false,
                fresh_asked: false,
                from_folder: None,
                selected: None,
                following: Some(Following {
                    way: picture.ways[bridge].as_ref().unwrap(),
                    stop,
                    since: 5.0,
                    came_from: stop.checked_sub(1),
                }),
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
                carry_at_origin: false,
                hiding: None,
                hid: None,
                closing: None,
                held_fit: None,
                commands: None,
                buttons: &[],
                items: &[],
                transition: None,
                walkless_grounds: &[],
                hover_feature: None,
                now_ms: 0,
                hover_morph: None,
                pointed_inert: false,
                glass: Glass::default(),
                file_key: None,
                tray: Default::default(),
                has_lit: false,
                lights_since: None,
                walk_explain: None,
                screens: &[],
                has_app: false,
                pending_screen: None,
                candidate_picker: None,
                screen_warning: None,
                stopped_missing: 0,
                can_continue: false,
                just_saved: false,
                general: false,
                tab_focus: None,
                walk_warning_expanded: false,
                note_sides: [None; 3],
                orbiting: false,
                screen_anchors: &[],
            },
        };
        build_frame(&input, &CharMeasure)
    }

    fn way_said(picture: &PartsPicture) -> Vec<String> {
        let way = picture.ways[picture.first_way().unwrap()].as_ref().unwrap();
        way.stops
            .iter()
            .map(|stop| format!("{} {}:{} {:?}", stop.name, stop.path, stop.line, stop.leads))
            .collect()
    }

    #[test]
    fn the_first_request_is_followed_from_the_start_to_the_server() {
        let picture = picture();
        let bridge = picture.first_way().unwrap();
        assert_eq!(picture.scene.bridges[bridge].path, "/scans");
        assert_eq!(
            way_said(&picture),
            [
                "start src/main.tsx:4 Calls",
                "createScan src/api.ts:4 Hands",
                "postJson src/client.ts:7 Sends",
                "create_scan backend/app/scans.py:6 Answers",
            ]
        );
        let way = picture.ways[bridge].as_ref().unwrap();
        assert!(way.from_start);
        for stop in &way.stops {
            // Each function on the way stands on its own block.
            let StopOn::Block(at) = stop.on else {
                panic!("{} has no block", stop.name)
            };
            assert_eq!(picture.scene.block(at).node, stop.node, "{}", stop.name);
            assert!(
                stop.code.iter().any(|(number, _)| *number == stop.line),
                "the code of {} shows its line",
                stop.name
            );
        }
    }

    /// The fill of flag `n`'s disc, and whether it has a ring.
    fn flag_of(frame: &Frame, n: usize) -> (Hsla, bool) {
        let fill = frame
            .ops
            .iter()
            .find_map(|op| match op {
                DrawOp::Ellipse { color, what, .. } if *what == Thing::Flag(n) => Some(*color),
                _ => None,
            })
            .expect("the flag has a disc");
        let ring = frame
            .ops
            .iter()
            .any(|op| matches!(op, DrawOp::Ring { what, .. } if *what == Thing::Flag(n)));
        (fill, ring)
    }

    #[test]
    fn while_following_the_flags_tell_done_now_and_later() {
        let picture = picture();
        let colors = colors();
        let count = way_said(&picture).len();
        for at in 0..count {
            let frame = following_frame(&picture, at, (1000.0, 838.0));
            for n in 0..count {
                let (fill, ring) = flag_of(&frame, n);
                match n.cmp(&at) {
                    std::cmp::Ordering::Less => {
                        assert_eq!(fill, colors.success, "flag {n} at stop {at} is done");
                        assert!(!ring);
                    }
                    std::cmp::Ordering::Equal => {
                        assert_eq!(fill, colors.white, "flag {n} is now");
                        assert!(!ring);
                    }
                    std::cmp::Ordering::Greater => assert!(ring, "flag {n} is later"),
                }
            }
        }
    }

    #[test]
    fn every_button_is_where_it_is_drawn_and_none_overlap_at_both_sizes() {
        use crate::canvas::parts_buttons::button_faults;
        let picture = picture();
        let count = way_said(&picture).len();
        let mut faults = Vec::new();
        let mut buttons = 0;
        for room in [(1280.0, 800.0), (1424.0, 838.0)] {
            let mut frames = vec![(
                "idle".to_string(),
                frame_of(&picture, FIRST_CAMERA, room, 30.0, true, None),
            )];
            for at in 0..count {
                frames.push((
                    format!("following stop {at}"),
                    following_frame(&picture, at, room),
                ));
            }
            for (name, frame) in &frames {
                buttons += frame
                    .ops
                    .iter()
                    .filter(|op| matches!(op, DrawOp::Button { .. }))
                    .count();
                faults.extend(button_faults(
                    &frame.hits,
                    &frame.ops,
                    room,
                    colors().canvas,
                    &format!("{name} at {room:?}"),
                ));
            }
        }
        assert!(buttons >= 10, "{buttons} buttons were checked");
        assert!(faults.is_empty(), "{faults:#?}");
    }

    /// The left edge of each button in `frame`, by its action.
    fn button_lefts(frame: &Frame) -> Vec<(ActionKey, f32)> {
        frame
            .ops
            .iter()
            .filter_map(|op| match op {
                DrawOp::Button {
                    drawing,
                    what: Thing::Key(key),
                } => Some((*key, drawing.ring.bounds.origin.x)),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn back_stands_left_of_next_on_every_screen_of_a_walk() {
        let picture = picture();
        let count = way_said(&picture).len();
        let mut seen = 0;
        for room in [(1280.0, 800.0), (1424.0, 838.0)] {
            for at in 0..count {
                let lefts = button_lefts(&following_frame(&picture, at, room));
                let left = |key: ActionKey| lefts.iter().find(|(of, _)| *of == key).map(|b| b.1);
                let back = left(ActionKey::Back).expect("back is always there");
                for forward in [ActionKey::Next, ActionKey::Done] {
                    if let Some(forward) = left(forward) {
                        seen += 1;
                        assert!(back < forward, "stop {at} in {room:?}: {lefts:?}");
                    }
                }
            }
        }
        assert!(seen >= 4, "{seen} pairs were checked");
    }

    /// The block `n` of the sample's picture, in the order it is drawn.
    fn block_n(picture: &PartsPicture, n: usize) -> BlockRef {
        picture
            .scene
            .items()
            .into_iter()
            .filter_map(|item| match item {
                PartsItem::Block(at) => Some(at),
                _ => None,
            })
            .nth(n)
            .expect("a block")
    }

    /// The box of the faces of block `at` in `frame`.
    fn faces_box(frame: &Frame, at: BlockRef) -> Bounds<f32> {
        frame
            .ops
            .iter()
            .filter(|op| op.what() == Thing::Block(at))
            .filter_map(|op| op_bounds(op, &CharMeasure))
            .reduce(|a, b| union(&a, &b))
            .expect("the block is drawn")
    }

    /// What the buttons beside a chosen block must keep off: every name
    /// and tag, and every other block that is not stepped back. Returns
    /// what they cover.
    fn covered_by_buttons(frame: &Frame, own: Target, keys: &[ActionKey]) -> Vec<String> {
        let mut covered = Vec::new();
        for op in &frame.ops {
            let DrawOp::Button {
                drawing,
                what: Thing::Key(key),
            } = op
            else {
                continue;
            };
            if !keys.contains(key) {
                continue;
            }
            let shape = drawing.ring.bounds;
            for other in &frame.ops {
                let hit = match other.what() {
                    Thing::BlockName(of) | Thing::Block(of) if own == Target::Block(of) => false,
                    Thing::Tag(of) if own == Target::Bridge(of) => false,
                    // A block the buttons lie over steps back; it is not
                    // covered while it is drawn faint.
                    Thing::Block(_) => {
                        matches!(other, DrawOp::Polygon { fill, .. } if fill.a > 0.5)
                            && op_bounds(other, &CharMeasure)
                                .is_some_and(|b| overlaps(&b, &shape, 0.0))
                    }
                    Thing::BlockName(_)
                    | Thing::FileName(_)
                    | Thing::GroundName(_)
                    | Thing::FeatureName(_)
                    | Thing::Tag(_) => {
                        op_bounds(other, &CharMeasure).is_some_and(|b| overlaps(&b, &shape, 0.0))
                    }
                    _ => false,
                };
                if hit {
                    covered.push(format!("{key:?} covers {:?}", other.what()));
                }
            }
        }
        covered
    }

    fn frame_selecting(
        picture: &PartsPicture,
        selected: Option<Target>,
        found: Option<&FoundState>,
        room: (f32, f32),
    ) -> Frame {
        let colors = colors();
        let input = FrameInput {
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
                selected,
                found,
                ..PartsMode::default()
            },
        };
        build_frame(&input, &CharMeasure)
    }

    #[test]
    fn the_buttons_of_a_chosen_block_stand_beside_it_and_cover_no_name_or_block() {
        use crate::canvas::parts_found::{FoundPlace, FoundState};
        let picture = picture();
        let blocks = picture
            .scene
            .items()
            .into_iter()
            .filter(|item| matches!(item, PartsItem::Block(_)))
            .count();
        assert!(blocks >= 8, "{blocks} blocks");
        let mut faults = Vec::new();
        for room in [(1280.0, 800.0), (1424.0, 838.0)] {
            for n in 0..blocks {
                let at = block_n(&picture, n);
                // A chosen block on the exact picture: its code.
                let frame = frame_selecting(&picture, Some(Target::Block(at)), None, room);
                let rect = faces_box(&frame, at);
                let lefts = button_lefts(&frame);
                let open = frame
                    .ops
                    .iter()
                    .find_map(|op| match op {
                        DrawOp::Button {
                            drawing,
                            what: Thing::Key(ActionKey::Open),
                        } => Some(drawing.ring.bounds),
                        _ => None,
                    })
                    .expect("the chosen block has its code button");
                let far = |b: &Bounds<f32>| {
                    let dx = (rect.origin.x - (b.origin.x + b.size.width))
                        .max(b.origin.x - (rect.origin.x + rect.size.width))
                        .max(0.0);
                    let dy = (rect.origin.y - (b.origin.y + b.size.height))
                        .max(b.origin.y - (rect.origin.y + rect.size.height))
                        .max(0.0);
                    dx.max(dy)
                };
                if far(&open) > 4.0 * BLOCK_KEYS_REACH + BLOCK_KEYS_ROOM {
                    faults.push(format!(
                        "block {n} in {room:?}: the button is {:.0} px away",
                        far(&open)
                    ));
                }
                // The button is no longer in the row at the bottom.
                if lefts
                    .iter()
                    .filter(|(key, _)| *key == ActionKey::Open)
                    .count()
                    != 1
                {
                    faults.push(format!("block {n} in {room:?}: one code button"));
                }
                faults.extend(
                    covered_by_buttons(&frame, Target::Block(at), &[ActionKey::Open])
                        .into_iter()
                        .map(|line| format!("block {n} in {room:?}: {line}")),
                );
                let hits = frame
                    .hits
                    .iter()
                    .filter(|hit| hit.target == Target::Key(ActionKey::Open))
                    .count();
                assert_eq!(hits, 1);
                // The same block found by words: its code and pinning.
                for pinned in [false, true] {
                    let found = FoundState {
                        typed: "scan".to_string(),
                        places: vec![FoundPlace {
                            on: StopOn::Block(at),
                            name: "scan".to_string(),
                            path: "src/api.ts".to_string(),
                            line: 1,
                            words: vec!["scan".to_string()],
                        }],
                        chosen: 0,
                        pinned,
                    };
                    let frame = frame_selecting(&picture, None, Some(&found), room);
                    let pin = if pinned {
                        ActionKey::Unpin
                    } else {
                        ActionKey::Pin
                    };
                    for key in [ActionKey::OpenFound, pin] {
                        if button_lefts(&frame)
                            .iter()
                            .filter(|(of, _)| *of == key)
                            .count()
                            != 1
                        {
                            faults.push(format!("block {n} found in {room:?}: {key:?} once"));
                        }
                    }
                    faults.extend(
                        covered_by_buttons(&frame, Target::Block(at), &[ActionKey::OpenFound, pin])
                            .into_iter()
                            .map(|line| format!("block {n} found in {room:?}: {line}")),
                    );
                    let rect = faces_box(&frame, at);
                    // The nearest of the buttons stands within reach.
                    let nearest = frame
                        .ops
                        .iter()
                        .filter_map(|op| match op {
                            DrawOp::Button {
                                drawing,
                                what: Thing::Key(key),
                            } if *key == ActionKey::OpenFound || *key == pin => {
                                let b = drawing.ring.bounds;
                                let dx = (rect.origin.x - (b.origin.x + b.size.width))
                                    .max(b.origin.x - (rect.origin.x + rect.size.width))
                                    .max(0.0);
                                let dy = (rect.origin.y - (b.origin.y + b.size.height))
                                    .max(b.origin.y - (rect.origin.y + rect.size.height))
                                    .max(0.0);
                                Some(dx.max(dy))
                            }
                            _ => None,
                        })
                        .fold(f32::MAX, f32::min);
                    let near = nearest <= 4.0 * BLOCK_KEYS_REACH + BLOCK_KEYS_ROOM;
                    if !near {
                        faults.push(format!(
                            "block {n} found in {room:?}: buttons far from block"
                        ));
                    }
                    // Hit boxes, order and the room are right in these too.
                    faults.extend(crate::canvas::parts_buttons::button_faults(
                        &frame.hits,
                        &frame.ops,
                        room,
                        colors().canvas,
                        &format!("block {n} found in {room:?}"),
                    ));
                }
                faults.extend(crate::canvas::parts_buttons::button_faults(
                    &frame.hits,
                    &frame.ops,
                    room,
                    colors().canvas,
                    &format!("block {n} chosen in {room:?}"),
                ));
            }
        }
        assert!(faults.is_empty(), "{} faults: {faults:#?}", faults.len());
    }

    #[test]
    fn the_follow_button_of_a_chosen_bridge_stands_beside_its_label() {
        let picture = picture();
        let bridges = picture.scene.bridges.len();
        assert!(bridges >= 4, "{bridges} bridges");
        let mut faults = Vec::new();
        for room in [(1280.0, 800.0), (1424.0, 838.0)] {
            for b in 0..bridges {
                let frame = frame_selecting(&picture, Some(Target::Bridge(b)), None, room);
                let what = format!("bridge {b} in {room:?}");
                let follow = frame.ops.iter().find_map(|op| match op {
                    DrawOp::Button {
                        drawing,
                        what: Thing::Key(ActionKey::FollowThis),
                    } => Some(drawing.ring.bounds),
                    _ => None,
                });
                let Some(follow) = follow else {
                    faults.push(format!("{what}: no follow button"));
                    continue;
                };
                // Its label is the bridge's tag; the button is within reach.
                let tag = frame
                    .ops
                    .iter()
                    .filter(|op| op.what() == Thing::Tag(b))
                    .filter_map(|op| op_bounds(op, &CharMeasure))
                    .reduce(|a, b| union(&a, &b))
                    .expect("the bridge has its tag");
                let dx = (tag.origin.x - (follow.origin.x + follow.size.width))
                    .max(follow.origin.x - (tag.origin.x + tag.size.width))
                    .max(0.0);
                let dy = (tag.origin.y - (follow.origin.y + follow.size.height))
                    .max(follow.origin.y - (tag.origin.y + tag.size.height))
                    .max(0.0);
                if dx.max(dy) > 4.0 * BLOCK_KEYS_REACH + BLOCK_KEYS_ROOM {
                    faults.push(format!(
                        "{what}: the button is {:.0} px from the label",
                        dx.max(dy)
                    ));
                }
                // Not in the row at the bottom left.
                if follow.origin.y > room.1 - 70.0 {
                    faults.push(format!("{what}: the button is in the bottom row"));
                }
                faults.extend(
                    covered_by_buttons(&frame, Target::Bridge(b), &[ActionKey::FollowThis])
                        .into_iter()
                        .map(|line| format!("{what}: {line}")),
                );
                faults.extend(crate::canvas::parts_buttons::button_faults(
                    &frame.hits,
                    &frame.ops,
                    room,
                    colors().canvas,
                    &what,
                ));
            }
        }
        assert!(faults.is_empty(), "{} faults: {faults:#?}", faults.len());
    }

    /// The frame with the pointer at `at` (no chosen thing).
    fn frame_pointing(picture: &PartsPicture, at: Pt, room: (f32, f32)) -> Frame {
        let colors = colors();
        let input = FrameInput {
            scene: &picture.scene,
            words: &picture.words,
            camera: FIRST_CAMERA,
            colors: &colors,
            size: room,
            t: 30.0,
            reduce_motion: true,
            pointer: Some(at),
            press: None,
            follow: [None; 3],
            mode: PartsMode {
                can_follow: true,
                ..PartsMode::default()
            },
        };
        build_frame(&input, &CharMeasure)
    }

    fn hint_of(frame: &Frame) -> Option<(String, Bounds<f32>)> {
        frame.ops.iter().find_map(|op| match op {
            DrawOp::Text {
                text,
                at,
                size: font,
                line_height,
                mono: true,
                what: Thing::PointerHint,
                ..
            } => Some((
                text.clone(),
                Bounds {
                    origin: *at,
                    size: size(
                        CharMeasure.width(text, *font, FontWeight::NORMAL, true),
                        *line_height,
                    ),
                },
            )),
            _ => None,
        })
    }

    #[test]
    fn pointing_at_a_block_or_a_bridge_says_what_a_click_does_and_covers_no_name() {
        let picture = picture();
        let mut hints = 0;
        let mut faults = Vec::new();
        for room in [(1280.0, 800.0), (1424.0, 838.0)] {
            let base = frame_pointing(&picture, point(5.0, 5.0), room);
            let view = base.view.expect("a view");
            // Every point of the picture that is a block or a bridge.
            let mut seen: Vec<Target> = Vec::new();
            for y in (0..room.1 as i32).step_by(5) {
                for x in (0..room.0 as i32).step_by(5) {
                    let at = point(x as f32, y as f32);
                    let target = match view.item_at(&picture.scene, at) {
                        Some(PartsItem::Block(b)) => Target::Block(b),
                        Some(PartsItem::Bridge(b)) => Target::Bridge(b),
                        _ => continue,
                    };
                    // A button or a name on top of it takes the pointer.
                    if base.hits.iter().any(|hit| {
                        at.x >= hit.area.origin.x
                            && at.x < hit.area.origin.x + hit.area.size.width
                            && at.y >= hit.area.origin.y
                            && at.y < hit.area.origin.y + hit.area.size.height
                    }) || seen.contains(&target)
                    {
                        continue;
                    }
                    seen.push(target);
                    let frame = frame_pointing(&picture, at, room);
                    if frame.pointed != Some(target) {
                        faults.push(format!(
                            "{target:?} at {room:?}: pointed {:?}",
                            frame.pointed
                        ));
                        continue;
                    }
                    let want = match target {
                        Target::Block(_) => "click to see its code",
                        _ => "click to see what happens",
                    };
                    let Some((said, bounds)) = hint_of(&frame) else {
                        faults.push(format!("{target:?} at {room:?}: no hint"));
                        continue;
                    };
                    hints += 1;
                    if said != want {
                        faults.push(format!("{target:?} says {said}"));
                    }
                    // Inside the room, and over no name, tag, line or button.
                    if bounds.origin.x < 0.0
                        || bounds.origin.y < 0.0
                        || bounds.origin.x + bounds.size.width > room.0
                        || bounds.origin.y + bounds.size.height > room.1
                    {
                        faults.push(format!("{target:?} at {room:?}: the hint leaves the room"));
                    }
                    for op in &frame.ops {
                        let covers = matches!(
                            op.what(),
                            Thing::BlockName(_)
                                | Thing::FileName(_)
                                | Thing::GroundName(_)
                                | Thing::Tag(_)
                                | Thing::TopLine
                                | Thing::Key(_)
                                | Thing::KeyWords(_)
                        );
                        if covers
                            && op_bounds(op, &CharMeasure)
                                .is_some_and(|b| overlaps(&b, &bounds, 0.0))
                        {
                            faults.push(format!(
                                "{target:?} at {room:?}: the hint covers {:?}",
                                op.what()
                            ));
                        }
                    }
                }
            }
            // On a button there is no hint.
            let key = base
                .hits
                .iter()
                .find(|hit| matches!(hit.target, Target::Key(_)))
                .expect("a button");
            let on_key = point(
                key.area.origin.x + key.area.size.width / 2.0,
                key.area.origin.y + key.area.size.height / 2.0,
            );
            let frame = frame_pointing(&picture, on_key, room);
            assert!(hint_of(&frame).is_none(), "no hint on a button at {room:?}");
            // And none on empty canvas.
            assert!(hint_of(&frame_pointing(&picture, point(3.0, 3.0), room)).is_none());
        }
        assert!(hints >= 8, "{hints} hints were checked");
        assert!(faults.is_empty(), "{} faults: {faults:#?}", faults.len());
    }

    /// The idle frame with `glass` on it.
    fn frame_with_glass(picture: &PartsPicture, glass: Glass, rm: bool) -> Frame {
        let colors = colors();
        let input = FrameInput {
            scene: &picture.scene,
            words: &picture.words,
            camera: FIRST_CAMERA,
            colors: &colors,
            size: (1424.0, 838.0),
            t: 30.0,
            reduce_motion: rm,
            pointer: None,
            press: None,
            follow: [None; 3],
            mode: PartsMode {
                can_follow: true,
                glass,
                ..PartsMode::default()
            },
        };
        build_frame(&input, &CharMeasure)
    }

    #[test]
    fn the_pointers_place_moves_the_foreground_a_few_pixels_and_the_picture_not_at_all() {
        let picture = picture();
        let still = frame_with_glass(&picture, Glass::default(), false);
        let moved = frame_with_glass(
            &picture,
            Glass {
                parallax: point(1.0, -1.0),
                ..Glass::default()
            },
            false,
        );
        assert_eq!(still.ops.len(), moved.ops.len());
        let (mut buttons, mut lines, mut picture_ops) = (0, 0, 0);
        for (a, b) in still.ops.iter().zip(&moved.ops) {
            match (a, b) {
                (DrawOp::Button { drawing: da, .. }, DrawOp::Button { drawing: db, .. }) => {
                    buttons += 1;
                    let (oa, ob) = (da.ring.bounds.origin, db.ring.bounds.origin);
                    assert!((ob.x - oa.x - 4.0).abs() < 1e-3 && (ob.y - oa.y + 4.0).abs() < 1e-3);
                }
                (DrawOp::Text { at: pa, what, .. }, DrawOp::Text { at: pb, .. })
                    if *what == Thing::TopLine =>
                {
                    lines += 1;
                    assert!((pb.x - pa.x - 2.0).abs() < 1e-3 && (pb.y - pa.y + 2.0).abs() < 1e-3);
                }
                (
                    DrawOp::Polygon {
                        points: pa,
                        what: Thing::Block(_) | Thing::Ground(_) | Thing::Slab(_),
                        ..
                    },
                    DrawOp::Polygon { points: pb, .. },
                ) => {
                    picture_ops += 1;
                    assert_eq!(pa, pb, "the picture does not move");
                }
                _ => {}
            }
        }
        assert!(buttons >= 2 && lines >= 1 && picture_ops >= 20);
        // The click boxes move with the glass.
        for (a, b) in still.hits.iter().zip(&moved.hits) {
            if matches!(a.target, Target::Key(_)) {
                assert!((b.area.origin.x - a.area.origin.x - 4.0).abs() < 1e-3);
            }
        }
        // With Motion: Less nothing moves.
        let calm = frame_with_glass(
            &picture,
            Glass {
                parallax: point(1.0, -1.0),
                presence: 1.0,
                at: point(10.0, 10.0),
            },
            true,
        );
        let rest = frame_with_glass(&picture, Glass::default(), true);
        for (a, b) in rest.ops.iter().zip(&calm.ops) {
            if let (DrawOp::Button { drawing: da, .. }, DrawOp::Button { drawing: db, .. }) = (a, b)
            {
                assert_eq!(da.ring.bounds, db.ring.bounds);
                assert_eq!(da.rim, db.rim, "the light stays at rest with Motion: Less");
            }
        }
    }

    #[test]
    fn the_rim_light_sits_on_the_side_of_the_button_nearest_the_pointer() {
        let picture = picture();
        let button_at = |frame: &Frame| {
            frame
                .ops
                .iter()
                .find_map(|op| match op {
                    DrawOp::Button { drawing, .. } => Some((drawing.center, drawing.rim.clone())),
                    _ => None,
                })
                .expect("a button")
        };
        let at_rest = frame_with_glass(&picture, Glass::default(), false);
        let (center, _) = button_at(&at_rest);
        let brightest = |glass: Glass| {
            let frame = frame_with_glass(&picture, glass, false);
            let (center, rim) = button_at(&frame);
            let best = rim
                .iter()
                .max_by(|a, b| a.1.a.total_cmp(&b.1.a))
                .expect("a rim");
            let p = best.0[0];
            (p.x - center.x, p.y - center.y)
        };
        let right = brightest(Glass {
            at: point(center.x + 80.0, center.y),
            presence: 1.0,
            parallax: point(0.0, 0.0),
        });
        let below = brightest(Glass {
            at: point(center.x, center.y + 80.0),
            presence: 1.0,
            parallax: point(0.0, 0.0),
        });
        let rest = brightest(Glass::default());
        assert!(right.0 > 5.0, "{right:?}");
        assert!(below.1 > 5.0, "{below:?}");
        assert!(
            rest.0 < 0.0 && rest.1 < 0.0,
            "at rest from the top left: {rest:?}"
        );
    }

    #[test]
    fn no_test_forgets_the_cost_of_the_glass() {
        // A frame with every kind of glass on it stays under 2 ms in a
        // release build; the debug build is only checked to be sane.
        let picture = picture();
        let glass = Glass {
            at: point(300.0, 700.0),
            presence: 1.0,
            parallax: point(0.6, -0.4),
        };
        let mut best = f64::MAX;
        for _ in 0..30 {
            let at = Instant::now();
            let frame = frame_with_glass(&picture, glass, false);
            best = best.min(at.elapsed().as_secs_f64() * 1000.0);
            std::hint::black_box(frame);
        }
        eprintln!("a frame with all the glass on: {best:.3} ms");
        let limit = if cfg!(debug_assertions) { 40.0 } else { 2.0 };
        assert!(best < limit, "a frame took {best:.2} ms");
    }

    #[test]
    fn no_note_dot_covers_a_name() {
        let picture = picture();
        for turn in [
            FIRST_CAMERA.turn - 30.0,
            FIRST_CAMERA.turn,
            FIRST_CAMERA.turn + 30.0,
        ] {
            let camera = StackCamera {
                turn,
                ..FIRST_CAMERA
            };
            let frame = frame_of(&picture, camera, (1424.0, 838.0), 30.0, true, None);
            assert_eq!(
                dots_on_names(&frame, &CharMeasure),
                Vec::<String>::new(),
                "{turn}"
            );
        }
        let way = picture.ways[picture.first_way().unwrap()].as_ref().unwrap();
        for stop in 0..way.stops.len() {
            let frame = following_frame(&picture, stop, (1000.0, 838.0));
            assert_eq!(
                dots_on_names(&frame, &CharMeasure),
                Vec::<String>::new(),
                "stop {stop}"
            );
        }
    }

    #[test]
    fn each_flag_stands_on_its_own_block() {
        let picture = picture();
        let frame = following_frame(&picture, 1, (1000.0, 838.0));
        let view = frame.view.expect("a view");
        let way = picture.ways[picture.first_way().unwrap()].as_ref().unwrap();
        for (n, stop) in way.stops.iter().enumerate() {
            let a = match stop.on {
                StopOn::Block(at) => picture.scene.block(at).area,
                StopOn::Slab(at) => picture.scene.slab(at).area,
                StopOn::Nowhere => unreachable!(),
            };
            let roof = flag_foot(&view, &a);
            // The foot is on the roof of the box.
            assert!(rect_meets_outline(
                &Bounds {
                    origin: point(roof.x - 0.5, roof.y - 0.5),
                    size: size(1.0, 1.0)
                },
                &box_outline(&view, &a)
            ));
            let foot = frame
                .ops
                .iter()
                .find_map(|op| match op {
                    DrawOp::Line { from, to, what, .. } if *what == Thing::Flag(n) => {
                        Some((*from, *to))
                    }
                    _ => None,
                })
                .expect("the flag has a pole");
            assert!((foot.0.x - roof.x).abs() < 0.5 && (foot.0.y - roof.y).abs() < 0.5);
            assert!(foot.1.y < foot.0.y, "the disc is above the roof");
        }
    }

    /// The top face of `what`.
    fn top_of(frame: &Frame, what: Thing) -> Hsla {
        frame
            .ops
            .iter()
            .filter_map(|op| match op {
                DrawOp::Polygon { fill, what: w, .. } if *w == what => Some(*fill),
                _ => None,
            })
            .max_by(|a, b| a.l.total_cmp(&b.l))
            .expect("drawn")
    }

    #[test]
    fn while_following_what_is_off_the_way_is_dim_and_the_notes_are_hidden() {
        let picture = picture();
        let normal = idle(&picture);
        let frame = following_frame(&picture, 0, (1424.0, 838.0));
        let way = picture.ways[picture.first_way().unwrap()].as_ref().unwrap();
        let on_way: Vec<StopOn> = way.stops.iter().map(|stop| stop.on).collect();
        // A block off the way: listScans.
        let off = picture
            .scene
            .grounds
            .iter()
            .enumerate()
            .flat_map(|(g, ground)| {
                ground.slabs.iter().enumerate().flat_map(move |(s, slab)| {
                    (0..slab.blocks.len()).map(move |b| BlockRef {
                        ground: g,
                        slab: s,
                        block: b,
                    })
                })
            })
            .find(|at| !on_way.contains(&StopOn::Block(*at)))
            .expect("a block off the way");
        assert!(
            top_of(&frame, Thing::Block(off)).l < top_of(&normal, Thing::Block(off)).l,
            "a block off the way is dim"
        );
        let StopOn::Block(first) = way.stops[0].on else {
            panic!("the start is a block")
        };
        assert!(
            top_of(&frame, Thing::Block(first)).l > top_of(&normal, Thing::Block(first)).l,
            "the stop now is lit"
        );
        let other = (0..picture.scene.bridges.len())
            .find(|b| *b != way.bridge().unwrap())
            .unwrap();
        assert!(top_of(&frame, Thing::Bridge(other)).l < top_of(&normal, Thing::Bridge(other)).l);
        assert!(
            top_of(&frame, Thing::Bridge(way.bridge().unwrap())).l
                > top_of(&normal, Thing::Bridge(way.bridge().unwrap())).l
        );
        assert!(!normal.notes.is_empty());
        assert!(frame.notes.is_empty(), "no notes while following");
        assert!(texts(&frame, |what| matches!(what, Thing::Note(_))).is_empty());
    }

    #[test]
    fn while_following_the_top_line_and_the_keys_change() {
        let picture = picture();
        let count = way_said(&picture).len();
        for at in 0..count {
            let frame = following_frame(&picture, at, (1424.0, 838.0));
            // The title is the stop's sentence.
            let way = picture.ways[picture.first_way().unwrap()].as_ref().unwrap();
            let title: String = texts(&frame, |what| what == Thing::TopLine).concat();
            let said: String = crate::canvas::parts_follow::sentence(way, at, &colors())
                .iter()
                .map(|piece| piece.text().to_string())
                .collect::<Vec<_>>()
                .concat()
                .split_whitespace()
                .collect();
            assert_eq!(title.split_whitespace().collect::<String>(), said);
            // Next and back are marks; only "done" has words.
            let words = texts(&frame, |what| matches!(what, Thing::KeyWords(_)));
            let buttons: Vec<ActionKey> = frame
                .ops
                .iter()
                .filter_map(|op| match op {
                    DrawOp::Button {
                        what: Thing::Key(key),
                        ..
                    } => Some(*key),
                    _ => None,
                })
                .collect();
            if at + 1 < count {
                assert!(words.is_empty(), "{words:?}");
                assert_eq!(buttons, [ActionKey::Back, ActionKey::Next]);
            } else {
                assert_eq!(words, ["Done"]);
                assert_eq!(buttons, [ActionKey::Back, ActionKey::Done]);
            }
            // There is no stop before the first: back is dim there.
            let cannot: &[ActionKey] = if at == 0 { &[ActionKey::Back] } else { &[] };
            assert_eq!(frame.cannot, cannot, "stop {at}");
        }
    }

    #[test]
    fn the_tray_shows_each_stop_s_file_and_lights_its_line() {
        let picture = picture();
        let way = picture.ways[picture.first_way().unwrap()].as_ref().unwrap();
        let sentences: Vec<String> = (0..way.stops.len())
            .map(|at| {
                let frame = following_frame(&picture, at, (1424.0, 838.0));
                let stop = &way.stops[at];
                assert_eq!(
                    texts(&frame, |what| what == Thing::PanelPlace),
                    [format!("{}:{}", stop.path, stop.line)]
                );
                // The bar covers the number of the stop's line.
                let band = frame
                    .ops
                    .iter()
                    .find_map(|op| match op {
                        DrawOp::Rect {
                            bounds,
                            what: Thing::PanelBand,
                            ..
                        } => Some(*bounds),
                        _ => None,
                    })
                    .expect("a lit line");
                let number = frame
                    .ops
                    .iter()
                    .find_map(|op| match op {
                        DrawOp::Text { text, at, what, .. }
                            if *what == Thing::PanelCode && *text == stop.line.to_string() =>
                        {
                            Some(*at)
                        }
                        _ => None,
                    })
                    .expect("the line's number is shown");
                assert!(number.y >= band.origin.y && number.y < band.origin.y + band.size.height);
                // The comma is drawn on its own, right after its word.
                texts(&frame, |what| what == Thing::TopLine)
                    .join(" ")
                    .replace(" ,", ",")
            })
            .collect();
        assert_eq!(
            sentences,
            [
                "start calls createScan",
                "createScan writes the request POST /scans",
                "createScan hands the request to postJson, which sends it",
                "this is where the server answers POST /scans, in create_scan",
            ]
        );
    }

    /// The three projects of these tests: the sample, the sample with a
    /// second group of requests, and a web app that calls `fetch` itself.
    fn three_pictures() -> Vec<PartsPicture> {
        vec![
            picture(),
            sample::picture_of("more", &[sample::FILES, sample::MORE_FILES]).1,
            sample::picture_of("fetch", &[sample::FETCH_FILES]).1,
        ]
    }

    /// Where the letters of a text command are, about.
    fn letters(op: &DrawOp) -> Option<Bounds<f32>> {
        match op {
            DrawOp::Text {
                text,
                at,
                size: font,
                mono,
                weight,
                ..
            } => Some(Bounds {
                origin: point(at.x, at.y + 3.0),
                size: size(CharMeasure.width(text, *font, *weight, *mono), 12.0),
            }),
            _ => None,
        }
    }

    fn meet(a: &Bounds<f32>, b: &Bounds<f32>) -> bool {
        a.origin.x < b.origin.x + b.size.width
            && b.origin.x < a.origin.x + a.size.width
            && a.origin.y < b.origin.y + b.size.height
            && b.origin.y < a.origin.y + a.size.height
    }

    #[test]
    fn a_flag_never_covers_the_name_of_its_own_block() {
        for picture in three_pictures() {
            let Some(bridge) = picture.first_way() else {
                continue;
            };
            let way = picture.ways[bridge].as_ref().unwrap();
            for turn in [0.0, -30.0, 30.0] {
                let camera = StackCamera {
                    turn: FIRST_CAMERA.turn + turn,
                    ..FIRST_CAMERA
                };
                for at in 0..way.stops.len() {
                    let frame = following_frame_from(&picture, at, (1000.0, 838.0), camera);
                    for (n, stop) in way.stops.iter().enumerate() {
                        let StopOn::Block(block) = stop.on else {
                            continue;
                        };
                        let disc = frame
                            .ops
                            .iter()
                            .find_map(|op| match op {
                                DrawOp::Ellipse {
                                    center, rx, what, ..
                                } if *what == Thing::Flag(n) => Some(Bounds {
                                    origin: point(center.x - rx, center.y - rx),
                                    size: size(2.0 * rx, 2.0 * rx),
                                }),
                                _ => None,
                            })
                            .expect("a disc");
                        for name in frame
                            .ops
                            .iter()
                            .filter(|op| op.what() == Thing::BlockName(block))
                            .filter_map(letters)
                        {
                            assert!(
                                !meet(&disc, &name),
                                "flag {} covers the name of {} at turn {turn}",
                                n + 1,
                                stop.name
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn no_file_name_is_covered_by_a_block_or_a_bridge() {
        for (k, picture) in three_pictures().into_iter().enumerate() {
            let mut frames = vec![("normal", idle(&picture))];
            if picture.first_way().is_some() {
                frames.push(("following", following_frame(&picture, 0, (978.0, 838.0))));
            }
            for (what, frame) in frames {
                let view = frame.view.expect("a view");
                let outlines = box_outlines(&picture.scene, &view);
                let names: Vec<&DrawOp> = frame
                    .ops
                    .iter()
                    .filter(|op| matches!(op.what(), Thing::FileName(_)))
                    .collect();
                assert!(!names.is_empty());
                for op in names {
                    let bounds = letters(op).unwrap();
                    assert!(
                        !outlines
                            .iter()
                            .any(|outline| rect_meets_outline(&bounds, outline)),
                        "picture {k}, {what}: {op:?} is covered"
                    );
                }
            }
        }
    }

    #[test]
    fn on_crowded_grounds_no_file_name_covers_a_block_at_any_window_size() {
        // Grounds of many files close together, as on a big web app: below
        // some slabs no place is free of the blocks around it, and the name
        // is left out rather than drawn over them (#507).
        let mut pictures = three_pictures();
        pictures.push(many_files());
        pictures.push(crowded());
        pictures.push(many_files_called("UserInformationStep"));
        for (k, picture) in pictures.iter().enumerate() {
            for room in [(1100.0, 720.0), (1424.0, 838.0), (1920.0, 1080.0)] {
                let mut frames = vec![(
                    "whole".to_string(),
                    frame_of(picture, FIRST_CAMERA, room, 30.0, true, None),
                )];
                if let Some(bridge) = picture.first_way() {
                    let count = picture.ways[bridge].as_ref().unwrap().stops.len();
                    for stop in [0, count / 2, count - 1] {
                        frames.push((
                            format!("walk stop {stop}"),
                            following_frame(picture, stop, room),
                        ));
                    }
                }
                for (what, frame) in frames {
                    let outlines = box_outlines(&picture.scene, &frame.view.expect("a view"));
                    for op in &frame.ops {
                        if !matches!(op.what(), Thing::FileName(_)) {
                            continue;
                        }
                        let bounds = letters(op).unwrap();
                        assert!(
                            !outlines
                                .iter()
                                .any(|outline| rect_meets_outline(&bounds, outline)),
                            "picture {k}, {room:?}, {what}: {op:?} covers a block"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn a_file_name_with_no_free_place_is_left_out() {
        // A slab in the middle of one big block: every place below its
        // corners is covered, so the name gets none.
        let corners = [
            point(400.0, 300.0),
            point(440.0, 290.0),
            point(480.0, 300.0),
            point(440.0, 310.0),
        ];
        let block = vec![
            point(0.0, 0.0),
            point(1000.0, 0.0),
            point(1000.0, 800.0),
            point(0.0, 800.0),
        ];
        let sides = (NAME_EDGE, 1000.0 - NAME_EDGE);
        assert_eq!(file_name_place(&corners, 60.0, &[block], sides), None);
        assert!(file_name_place(&corners, 60.0, &[], sides).is_some());
    }

    #[test]
    fn a_leader_leans_past_a_name_in_its_way_and_no_farther() {
        let from = point(450.0, 300.0);
        let edge = (300.0, 900.0);
        // Nothing in the way: straight down.
        assert_eq!(
            leader_end(from, 480.0, edge, &[]),
            Some(point(450.0, 480.0))
        );
        // A ground's name right below the dot, as "server" below EditUser.
        let name = Bounds {
            origin: point(445.0, 440.0),
            size: size(55.0, 26.0),
        };
        let to = leader_end(from, 480.0, edge, &[name]).expect("a place");
        assert_ne!(to.x, 450.0, "the line leans");
        assert_eq!(to.y, 480.0, "it still ends on the tray's edge");
        let clear = Bounds {
            origin: point(name.origin.x - 5.0, name.origin.y - 5.0),
            size: size(name.size.width + 10.0, name.size.height + 10.0),
        };
        assert_eq!(length_inside(&rect_hull(&clear), from, to), 0.0, "{to:?}");
        // It leans to the nearer side, and only as far as it must.
        assert!(to.x < 450.0 && to.x > 400.0, "{to:?}");
        // A name across the whole edge leaves no place.
        let wall = Bounds {
            origin: point(0.0, 440.0),
            size: size(1200.0, 26.0),
        };
        assert_eq!(leader_end(from, 480.0, edge, &[wall]), None);
    }

    #[test]
    fn an_outline_meets_only_what_it_covers() {
        let square = [
            point(0.0, 0.0),
            point(10.0, 0.0),
            point(10.0, 10.0),
            point(0.0, 10.0),
        ];
        let at = |x: f32, y: f32| Bounds {
            origin: point(x, y),
            size: size(4.0, 4.0),
        };
        assert!(rect_meets_outline(&at(8.0, 8.0), &square));
        assert!(!rect_meets_outline(&at(11.0, 2.0), &square));
        // A diamond: the box beside its corner is free.
        let diamond = [
            point(5.0, 0.0),
            point(10.0, 5.0),
            point(5.0, 10.0),
            point(0.0, 5.0),
        ];
        assert!(!rect_meets_outline(&at(7.5, 7.5), &diamond));
        assert!(rect_meets_outline(&at(4.0, 4.0), &diamond));
    }

    /// A crowded React + FastAPI web app modeled after
    /// `full-stack-fastapi-template`: many adjacent user/auth bridges
    /// (including repeated `/users/me` paths and a long password-recovery
    /// route) and many frontend component files (#512).
    fn crowded_fastapi() -> PartsPicture {
        static PICTURE: std::sync::OnceLock<PartsPicture> = std::sync::OnceLock::new();
        PICTURE
            .get_or_init(|| {
                let sdk = "\
export async function loginAccessToken() { return fetch('/login/access-token', { method: 'POST' }); }
export async function testToken() { return fetch('/login/test-token', { method: 'POST' }); }
export async function resetPassword() { return fetch('/reset-password', { method: 'POST' }); }
export async function recoverPassword() { return fetch('/password-recovery/1', { method: 'POST' }); }
export async function recoverHtml() { return fetch('/password-recovery-html-content/1', { method: 'POST' }); }
export async function readUsers() { return fetch('/users', { method: 'GET' }); }
export async function readUserMe() { return fetch('/users/me', { method: 'GET' }); }
export async function readUserMeAgain() { return fetch('/users/me', { method: 'GET' }); }
export async function updateUserMe() { return fetch('/users/me', { method: 'PATCH' }); }
export async function deleteUserMe() { return fetch('/users/me', { method: 'DELETE' }); }
export async function deleteUserMeAgain() { return fetch('/users/me', { method: 'DELETE' }); }
";
                let users_py = "\
from fastapi import APIRouter

router = APIRouter()

@router.get(\"/users\")
def read_users():
    return []

@router.get(\"/users/me\")
def read_user_me():
    return {}

@router.patch(\"/users/me\")
def update_user_me():
    return {}

@router.delete(\"/users/me\")
def delete_user_me():
    return {}

@router.post(\"/users/signup\")
def register_user():
    return {}

@router.get(\"/users/{user_id}\")
def read_user_by_id():
    return {}
";
                let login_py = "\
from fastapi import APIRouter

router = APIRouter()

@router.post(\"/login/access-token\")
def login_access_token():
    return {}

@router.post(\"/login/test-token\")
def test_token():
    return {}

@router.post(\"/reset-password\")
def reset_password():
    return {}

@router.post(\"/password-recovery/{email}\")
def recover_password():
    return {}

@router.post(\"/password-recovery-html-content/{email}\")
def recover_password_html_content():
    return {}
";
                let items_py = "\
from fastapi import APIRouter

router = APIRouter()

@router.get(\"/items\")
def read_items():
    return []

@router.get(\"/items/{id}\")
def read_item():
    return {}

@router.post(\"/items\")
def create_item():
    return {}

@router.put(\"/items/{id}\")
def update_item():
    return {}

@router.delete(\"/items/{id}\")
def delete_item():
    return {}
";
                let files: Vec<(&str, &str)> = vec![
                    (
                        "package.json",
                        "{ \"name\": \"fastapi-web\", \"dependencies\": { \"react\": \"^19.0.0\" } }\n",
                    ),
                    (
                        "frontend/src/main.tsx",
                        "import { Admin } from './Admin';\nimport { EditUser } from './EditUser';\nimport { DeleteUser } from './DeleteUser';\nimport { UserActionsMenu } from './UserActionsMenu';\nimport { AppSidebar } from './AppSidebar';\nimport { UserSettings } from './UserSettings';\nimport { Dashboard } from './Dashboard';\nimport { Login } from './Login';\nexport function start() { Admin(); EditUser(); DeleteUser(); UserActionsMenu(); AppSidebar(); UserSettings(); Dashboard(); Login(); }\nstart();\n",
                    ),
                    ("frontend/src/sdk.gen.ts", sdk),
                    (
                        "frontend/src/Admin.tsx",
                        "import { readUsers, updateUserMe } from './sdk.gen';\nexport function Admin() { readUsers(); updateUserMe(); }\n",
                    ),
                    (
                        "frontend/src/EditUser.tsx",
                        "import { updateUserMe, readUserMe } from './sdk.gen';\nexport function EditUser() { updateUserMe(); readUserMe(); }\nexport function EditUserForm() { return readUserMe(); }\n",
                    ),
                    (
                        "frontend/src/DeleteUser.tsx",
                        "import { deleteUserMe, deleteUserMeAgain } from './sdk.gen';\nexport function DeleteUser() { deleteUserMe(); deleteUserMeAgain(); }\nexport function DeleteUserConfirm() { return deleteUserMe(); }\n",
                    ),
                    (
                        "frontend/src/UserActionsMenu.tsx",
                        "import { readUserMeAgain } from './sdk.gen';\nexport function UserActionsMenu() { readUserMeAgain(); }\nexport function MenuItems() { return readUserMeAgain(); }\n",
                    ),
                    (
                        "frontend/src/AppSidebar.tsx",
                        "import { testToken } from './sdk.gen';\nexport function AppSidebar() { testToken(); }\nexport function SidebarLinks() { return testToken(); }\n",
                    ),
                    (
                        "frontend/src/UserSettings.tsx",
                        "import { recoverPassword, recoverHtml } from './sdk.gen';\nexport function UserSettings() { recoverPassword(); recoverHtml(); }\nexport function ChangePassword() { return recoverPassword(); }\n",
                    ),
                    (
                        "frontend/src/Dashboard.tsx",
                        "import { resetPassword } from './sdk.gen';\nexport function Dashboard() { resetPassword(); }\nexport function Summary() { return resetPassword(); }\n",
                    ),
                    (
                        "frontend/src/Login.tsx",
                        "import { loginAccessToken } from './sdk.gen';\nexport function Login() { loginAccessToken(); }\nexport function LoginForm() { return loginAccessToken(); }\n",
                    ),
                    (
                        "backend/pyproject.toml",
                        "[project]\nname = \"fastapi-server\"\nversion = \"0.1.0\"\ndependencies = [\"fastapi>=0.115\"]\n",
                    ),
                    ("backend/app/__init__.py", ""),
                    (
                        "backend/app/main.py",
                        "from fastapi import FastAPI\nfrom .users import router as users\nfrom .login import router as login\nfrom .items import router as items\napp = FastAPI()\napp.include_router(users)\napp.include_router(login)\napp.include_router(items)\n",
                    ),
                    ("backend/app/users.py", users_py),
                    ("backend/app/login.py", login_py),
                    ("backend/app/items.py", items_py),
                ];
                sample::picture_of("crowded-fastapi", &[&files]).1
            })
            .clone()
    }

    #[test]
    fn on_crowded_web_apps_request_names_stay_apart_and_off_blocks_and_show_on_hover() {
        // #512: No two request names overlap (with clear room between pills),
        // no request name covers a block or a block/file/ground name, and
        // every bridge's full request name still shows on hover.
        let measure =
            crate::canvas::parts_svg::FontMeasure::new(&crate::canvas::parts_svg::fonts_folder());
        let colors = colors();
        for (label, picture) in [("crowded", crowded()), ("fastapi", crowded_fastapi())] {
            assert!(
                picture.scene.bridges.len() >= 10,
                "{label}: {} bridges",
                picture.scene.bridges.len()
            );
            for room in [(1100.0, 720.0), (1424.0, 838.0), (1920.0, 1080.0)] {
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
                            ..PartsMode::default()
                        },
                    },
                    &measure,
                );
                let view = frame.view.as_ref().expect("a view");
                let block_hulls: Vec<Vec<Pt>> = picture
                    .scene
                    .grounds
                    .iter()
                    .flat_map(|g| g.slabs.iter())
                    .flat_map(|s| s.blocks.iter())
                    .map(|block| box_outline(view, &block.area))
                    .collect();
                let tags: Vec<(usize, Bounds<f32>)> = frame
                    .ops
                    .iter()
                    .filter_map(|op| match op {
                        DrawOp::Rect {
                            bounds,
                            what: Thing::Tag(b),
                            ..
                        } => Some((*b, *bounds)),
                        _ => None,
                    })
                    .collect();
                assert!(!tags.is_empty(), "{label} {room:?}: some tags still show");
                let names: Vec<(String, Bounds<f32>)> = frame
                    .ops
                    .iter()
                    .filter(|op| {
                        matches!(
                            op.what(),
                            Thing::BlockName(_)
                                | Thing::FileName(_)
                                | Thing::GroundName(_)
                                | Thing::FeatureName(_)
                        )
                    })
                    .filter_map(|op| match op {
                        DrawOp::Text { text, .. } if !text.trim().is_empty() => {
                            op_bounds(op, &measure).map(|b| (text.clone(), b))
                        }
                        _ => None,
                    })
                    .collect();
                for (i, (bi, a)) in tags.iter().enumerate() {
                    for (bj, b) in &tags[i + 1..] {
                        assert!(
                            !overlaps(a, b, 4.0),
                            "{label} {room:?}: tags for bridge {bi} ({}) and {bj} ({}) crowd each other: {a:?} vs {b:?}",
                            picture.words.tags[*bi],
                            picture.words.tags[*bj]
                        );
                    }
                    for (text, b) in &names {
                        assert!(
                            !overlaps(a, b, 0.0),
                            "{label} {room:?}: tag {} covers name {text:?}",
                            picture.words.tags[*bi]
                        );
                    }
                    for hull in &block_hulls {
                        assert!(
                            !rect_meets_outline(a, hull),
                            "{label} {room:?}: tag {} covers a block",
                            picture.words.tags[*bi]
                        );
                    }
                }
                // Hovering any bridge (even one whose tag was shortened or
                // left out at rest) shows its full request name.
                for b in 0..picture.scene.bridges.len() {
                    let hovered = build_frame(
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
                                selected: Some(Target::Bridge(b)),
                                ..PartsMode::default()
                            },
                        },
                        &measure,
                    );
                    let shown = said(&hovered, Thing::Tag(b));
                    assert_eq!(
                        shown, picture.words.tags[b],
                        "{label} {room:?}: bridge {b} shows its full tag when chosen"
                    );
                }
            }
        }
    }

    #[test]
    fn long_request_tags_shorten_on_word_boundaries_and_short_ones_stay_whole() {
        // Short routes are not pointlessly trimmed.
        assert_eq!(tag_candidates("GET /users"), vec!["GET /users"]);
        assert_eq!(tag_candidates("GET /users/me"), vec!["GET /users/me"]);
        // Long routes prefer clean segment/hyphen boundaries before mid-word cuts.
        let long = tag_candidates("POST /password-recovery-html-content/*");
        assert_eq!(long[0], "POST /password-recovery-html-content/*");
        assert!(
            long.contains(&"POST /password-recovery…".to_string()),
            "{long:?}"
        );
        assert!(long.contains(&"POST /password…".to_string()), "{long:?}");
        let reset = tag_candidates("POST /reset-password");
        assert_eq!(reset[0], "POST /reset-password");
        assert_eq!(reset[1], "POST /reset…");
    }

    #[test]
    fn leader_end_avoiding_picks_the_ray_with_fewest_file_crossings() {
        let from = point(450.0, 300.0);
        let edge = (300.0, 900.0);
        // A ground name right below and two file names covering the whole edge:
        // the left file covers 300..520, the right two overlap on 520..900.
        let ground = Bounds {
            origin: point(445.0, 440.0),
            size: size(55.0, 26.0),
        };
        let left_file = Bounds {
            origin: point(300.0, 380.0),
            size: size(200.0, 18.0),
        };
        let right_file_a = Bounds {
            origin: point(480.0, 360.0),
            size: size(450.0, 18.0),
        };
        let right_file_b = Bounds {
            origin: point(480.0, 400.0),
            size: size(450.0, 18.0),
        };
        let to = leader_end_avoiding(
            from,
            480.0,
            edge,
            &[ground],
            &[left_file, right_file_a, right_file_b],
        )
        .expect("a ray clearing the ground");
        // Clears the ground name and picks the left side (1 file hit vs 2 on right).
        assert!(!line_meets_box(from, to, &ground, LEADER_CLEAR), "{to:?}");
        assert!(to.x < 450.0, "prefers 1 file crossing over 2: {to:?}");
    }

    #[test]
    fn explain_file_button_and_lesson_run_rows_render_mono_path_without_dimming_or_overlap() {
        let picture = picture();
        let colors = colors();
        let room = (1424.0, 838.0);
        let normal = idle(&picture);
        let block = BlockRef {
            ground: 0,
            slab: 0,
            block: 0,
        };
        let path = "src/api.ts";
        let code = crate::canvas::parts_tray::BlockCode::of(
            block,
            path,
            "import { getJson } from './client';\nexport function createScan() {}\n",
            None,
            None,
        );
        let tray_with_code = || crate::canvas::parts_tray::TrayMode {
            block: Some((&code, 0, 1.0, false)),
            ..Default::default()
        };
        let render = |mode: PartsMode<'_>| {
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
                    mode,
                },
                &CharMeasure,
            )
        };
        let button_hits = |frame: &Frame| -> Vec<(ActionKey, Bounds<f32>)> {
            frame
                .hits
                .iter()
                .filter_map(|hit| match hit.target {
                    Target::Key(key) => Some((key, hit.area)),
                    _ => None,
                })
                .collect()
        };
        let all_blocks: Vec<BlockRef> = picture
            .scene
            .grounds
            .iter()
            .enumerate()
            .flat_map(|(g, ground)| {
                ground.slabs.iter().enumerate().flat_map(move |(s, slab)| {
                    (0..slab.blocks.len()).map(move |b| BlockRef {
                        ground: g,
                        slab: s,
                        block: b,
                    })
                })
            })
            .collect();

        let baseline = render(PartsMode {
            can_follow: true,
            tray: tray_with_code(),
            ..PartsMode::default()
        });

        // 1. ExplainFile is leftmost when no lesson exists and an agent is set up.
        assert_eq!(ActionKey::ExplainFile.label(), "W");
        assert_eq!(ActionKey::ExplainFile.words(), "Explain this file");
        let explain_key_frame = render(PartsMode {
            can_follow: true,
            file_key: Some(ActionKey::ExplainFile),
            tray: tray_with_code(),
            ..PartsMode::default()
        });
        let hits = button_hits(&explain_key_frame);
        let leftmost = hits
            .iter()
            .min_by(|a, b| a.1.origin.x.total_cmp(&b.1.origin.x))
            .map(|(k, _)| *k);
        assert_eq!(leftmost, Some(ActionKey::ExplainFile));

        // Omitted when foreign or when file_key is None.
        let foreign_frame = render(PartsMode {
            can_follow: true,
            foreign: true,
            file_key: Some(ActionKey::ExplainFile),
            tray: tray_with_code(),
            ..PartsMode::default()
        });
        assert!(!button_hits(&foreign_frame)
            .iter()
            .any(|(k, _)| *k == ActionKey::ExplainFile));
        let no_agent_frame = render(PartsMode {
            can_follow: true,
            file_key: None,
            tray: tray_with_code(),
            ..PartsMode::default()
        });
        assert!(!button_hits(&no_agent_frame)
            .iter()
            .any(|(k, _)| *k == ActionKey::ExplainFile));

        // 2. Offer, Working, and Failed states render without dimming or overlaps.
        let cases: [(&str, RunRow<'_>, &[ActionKey], bool); 3] = [
            (
                "offer",
                RunRow::Offer {
                    agent: "Claude Code",
                    estimate: 1200,
                    target: RunTarget::Lesson(path),
                },
                &[ActionKey::Explain, ActionKey::NotNow, ActionKey::OtherAgent],
                true,
            ),
            (
                "working",
                RunRow::Working {
                    agent: "Claude Code",
                    used: 400,
                    estimate: 1200,
                    target: RunTarget::Lesson(path),
                },
                &[ActionKey::Stop],
                true,
            ),
            (
                "failed",
                RunRow::Failed {
                    error: "the agent timed out",
                },
                &[ActionKey::TryAgain, ActionKey::ShowExact],
                false,
            ),
        ];

        for (label, row, expected_keys, expect_mono_path) in cases {
            let frame = render(PartsMode {
                can_follow: true,
                run: Some(row),
                tray: tray_with_code(),
                ..PartsMode::default()
            });
            let hits = button_hits(&frame);
            let actual_keys: Vec<ActionKey> = hits.iter().map(|(k, _)| *k).collect();
            assert_eq!(actual_keys, expected_keys, "{label}: keys");

            // Buttons do not overlap each other or the code tray.
            for (i, (ka, a)) in hits.iter().enumerate() {
                for (kb, b) in hits.iter().skip(i + 1) {
                    assert!(
                        !overlaps(a, b, 0.0),
                        "{label}: buttons {ka:?} and {kb:?} overlap"
                    );
                }
                if let Some(tray) = frame.tray {
                    assert!(
                        !overlaps(a, &tray, 0.0),
                        "{label}: button {ka:?} overlaps the code tray"
                    );
                }
            }

            // TopLine does not overlap the code tray, and renders path in mono.
            let top_ops: Vec<_> = frame
                .ops
                .iter()
                .filter(|op| op.what() == Thing::TopLine)
                .collect();
            assert!(!top_ops.is_empty(), "{label}: top line present");
            if let Some(tray) = frame.tray {
                for op in &top_ops {
                    if let Some(b) = letters(op) {
                        assert!(!overlaps(&b, &tray, 0.0), "{label}: top line overlaps tray");
                    }
                }
            }
            if expect_mono_path {
                assert!(
                    top_ops.iter().any(|op| matches!(
                        op,
                        DrawOp::Text {
                            text,
                            mono: true,
                            ..
                        } if text == path
                    )),
                    "{label}: expected mono path `{path}` in TopLine, got: {top_ops:?}"
                );
            } else {
                assert!(
                    top_ops.iter().any(|op| matches!(
                        op,
                        DrawOp::Text { color, .. } if *color == colors.claim
                    )),
                    "{label}: failed TopLine should be red"
                );
            }

            // Picture is NOT dimmed in any file-lesson run state: every block
            // keeps the exact brightness of the open-tray baseline, and no
            // block is dimmer than the idle picture.
            for &at in &all_blocks {
                assert!(
                    (top_of(&frame, Thing::Block(at)).l - top_of(&baseline, Thing::Block(at)).l)
                        .abs()
                        < 1e-4,
                    "{label}: block {at:?} brightness changed during file-lesson run"
                );
                assert!(
                    top_of(&frame, Thing::Block(at)).l + 1e-4
                        >= top_of(&normal, Thing::Block(at)).l,
                    "{label}: block {at:?} must not be dimmed"
                );
            }
        }
    }

    #[test]
    fn largest_fixture_frame_is_quick() {
        let (_, picture) = crate::canvas::parts::sample::explained("bench-webapp", |_| {});
        let rounds = 40u32;
        let colors = colors();
        let exact_start = Instant::now();
        for round in 0..rounds {
            let mode = crate::canvas::parts::ModeNow {
                by_feature: Some(false),
                ..Default::default()
            };
            let (scene, words) = mode.scene(&picture);
            let input = FrameInput {
                scene,
                words,
                camera: FIRST_CAMERA,
                colors: &colors,
                size: (1424.0, 838.0),
                t: 5.0 + round as f32 * 0.016,
                reduce_motion: false,
                pointer: None,
                press: None,
                follow: [None; 3],
                mode: mode.with(&picture, 1424.0, false),
            };
            std::hint::black_box(build_frame(&input, &CharMeasure));
        }
        let exact_ms = exact_start.elapsed().as_secs_f64() * 1000.0 / f64::from(rounds);

        let feature_start = Instant::now();
        for round in 0..rounds {
            let mode = crate::canvas::parts::ModeNow {
                by_feature: Some(true),
                ..Default::default()
            };
            let (scene, words) = mode.scene(&picture);
            let input = FrameInput {
                scene,
                words,
                camera: FIRST_CAMERA,
                colors: &colors,
                size: (1424.0, 838.0),
                t: 5.0 + round as f32 * 0.016,
                reduce_motion: false,
                pointer: None,
                press: None,
                follow: [None; 3],
                mode: mode.with(&picture, 1424.0, false),
            };
            std::hint::black_box(build_frame(&input, &CharMeasure));
        }
        let feature_ms = feature_start.elapsed().as_secs_f64() * 1000.0 / f64::from(rounds);

        let trans_start = Instant::now();
        for round in 0..rounds {
            let mode = crate::canvas::parts::ModeNow {
                by_feature: Some(true),
                transition: Some((std::rc::Rc::new(picture.clone()), false, 0.45)),
                ..Default::default()
            };
            let (scene, words) = mode.scene(&picture);
            let input = FrameInput {
                scene,
                words,
                camera: FIRST_CAMERA,
                colors: &colors,
                size: (1424.0, 838.0),
                t: 5.0 + round as f32 * 0.016,
                reduce_motion: false,
                pointer: None,
                press: None,
                follow: [None; 3],
                mode: mode.with(&picture, 1424.0, false),
            };
            std::hint::black_box(build_frame(&input, &CharMeasure));
        }
        let trans_ms = trans_start.elapsed().as_secs_f64() * 1000.0 / f64::from(rounds);
        eprintln!(
            "largest fixture (webapp): exact={exact_ms:.3} ms/frame, by-feature={feature_ms:.3} ms/frame, transition={trans_ms:.3} ms/frame"
        );
        assert!(exact_ms < 16.0, "exact frame took {exact_ms:.3} ms");
        assert!(
            feature_ms < 16.0,
            "by-feature frame took {feature_ms:.3} ms"
        );
        assert!(trans_ms < 16.0, "transition frame took {trans_ms:.3} ms");
    }

    #[test]
    fn canvas_items_answer_hover_press_cannot_and_respect_less_motion() {
        let (_, picture) = crate::canvas::parts::sample::explained("item-beats", |_| {});
        let colors = colors();
        let at = BlockRef {
            ground: 0,
            slab: 0,
            block: 0,
        };
        let block_top_y = |frame: &Frame, block: BlockRef| -> f32 {
            frame
                .ops
                .iter()
                .filter_map(|op| match op {
                    DrawOp::Polygon { points, what, .. } if *what == Thing::Block(block) => {
                        points.iter().map(|p| p.y).reduce(f32::min)
                    }
                    _ => None,
                })
                .reduce(f32::min)
                .expect("block polygons")
        };
        let build_exact = |items: &[(Target, ItemBeat)], rm: bool| -> Frame {
            build_frame(
                &FrameInput {
                    scene: &picture.scene,
                    words: &picture.words,
                    camera: FIRST_CAMERA,
                    colors: &colors,
                    size: (1424.0, 838.0),
                    t: 30.0,
                    reduce_motion: rm,
                    pointer: None,
                    press: None,
                    follow: [None; 3],
                    mode: PartsMode {
                        can_follow: true,
                        items,
                        ..Default::default()
                    },
                },
                &CharMeasure,
            )
        };

        // Block: lifts subtly on hover, sinks on press, stays still under Motion: Less.
        let rest = build_exact(&[], false);
        let hovered = build_exact(
            &[(
                Target::Block(at),
                ItemBeat {
                    lit: 1.0,
                    sink: 0.0,
                    cannot_since: None,
                },
            )],
            false,
        );
        let pressed = build_exact(
            &[(
                Target::Block(at),
                ItemBeat {
                    lit: 1.0,
                    sink: 1.0,
                    cannot_since: None,
                },
            )],
            false,
        );
        let hovered_rm = build_exact(
            &[(
                Target::Block(at),
                ItemBeat {
                    lit: 1.0,
                    sink: 0.0,
                    cannot_since: None,
                },
            )],
            true,
        );
        let y_rest = block_top_y(&rest, at);
        let y_hover = block_top_y(&hovered, at);
        let y_press = block_top_y(&pressed, at);
        let y_hover_rm = block_top_y(&hovered_rm, at);
        assert!(
            y_hover < y_rest - 1.5,
            "block lifts on hover: {y_hover} vs {y_rest}"
        );
        assert!(
            y_press > y_hover + 2.0,
            "block sinks on press: {y_press} vs {y_hover}"
        );
        assert!(
            (y_hover_rm - y_rest).abs() < 1e-3,
            "Motion: Less keeps block still (color-only): {y_hover_rm} vs {y_rest}"
        );

        // Bridge: lights along its length (Line op grows with lit), instant full line under Motion: Less.
        let bridge_line_len = |frame: &Frame, b: usize| -> Option<f32> {
            frame.ops.iter().find_map(|op| match op {
                DrawOp::Line { from, to, what, .. } if *what == Thing::Bridge(b) => {
                    Some(((to.x - from.x).powi(2) + (to.y - from.y).powi(2)).sqrt())
                }
                _ => None,
            })
        };
        assert_eq!(bridge_line_len(&rest, 0), None);
        let bridge_half = build_exact(
            &[(
                Target::Bridge(0),
                ItemBeat {
                    lit: 0.5,
                    sink: 0.0,
                    cannot_since: None,
                },
            )],
            false,
        );
        let bridge_full = build_exact(
            &[(
                Target::Bridge(0),
                ItemBeat {
                    lit: 1.0,
                    sink: 0.0,
                    cannot_since: None,
                },
            )],
            false,
        );
        let bridge_half_rm = build_exact(
            &[(
                Target::Bridge(0),
                ItemBeat {
                    lit: 0.5,
                    sink: 0.0,
                    cannot_since: None,
                },
            )],
            true,
        );
        let len_half = bridge_line_len(&bridge_half, 0).expect("bridge highlight at 0.5");
        let len_full = bridge_line_len(&bridge_full, 0).expect("bridge highlight at 1.0");
        let len_rm =
            bridge_line_len(&bridge_half_rm, 0).expect("bridge highlight with less motion");
        assert!(
            len_half > 1.0 && len_full > len_half * 1.5,
            "highlight sweeps along bridge length: {len_half} -> {len_full}"
        );
        assert!(
            (len_rm - len_full).abs() < 1.0,
            "Motion: Less draws full bridge highlight without sweep: {len_rm} vs {len_full}"
        );

        // Feature name: shakes sideways & dims on cannot, dims without moving under Motion: Less;
        // walkless selected feature puts ActionKey::WalkThis in `cannot`.
        let features = picture.features.as_ref().expect("explained features");
        let g = features
            .scene
            .grounds
            .iter()
            .position(|ground| ground.feature.is_some())
            .expect("feature ground");
        let feature_text_pos = |frame: &Frame| -> (Pt, f32) {
            frame
                .ops
                .iter()
                .find_map(|op| match op {
                    DrawOp::Text {
                        at, color, what, ..
                    } if *what == Thing::FeatureName(g) => Some((*at, color.a)),
                    _ => None,
                })
                .expect("feature name op")
        };
        let build_feature = |items: &[(Target, ItemBeat)], walkless: &[usize], rm: bool| -> Frame {
            build_frame(
                &FrameInput {
                    scene: &features.scene,
                    words: &features.words,
                    camera: FIRST_CAMERA,
                    colors: &colors,
                    size: (1424.0, 838.0),
                    t: 30.0,
                    reduce_motion: rm,
                    pointer: None,
                    press: None,
                    follow: [None; 3],
                    mode: PartsMode {
                        explained: Some(ExplainedMode {
                            agent: "Claude Code",
                            words: Some(&features.said),
                            progress: Progress::Shown,
                        }),
                        edit: Some(EditView {
                            ground: g,
                            typing: None,
                            refused: None,
                            block: None,
                            lift: 0.0,
                            carrying: false,
                        }),
                        items,
                        walkless_grounds: walkless,
                        ..Default::default()
                    },
                },
                &CharMeasure,
            )
        };
        let feat_rest = build_feature(&[], &[], false);
        let feat_cannot = build_feature(
            &[(
                Target::Feature(g),
                ItemBeat {
                    lit: 0.0,
                    sink: 0.0,
                    cannot_since: Some(25.0),
                },
            )],
            &[g],
            false,
        );
        let feat_cannot_rm = build_feature(
            &[(
                Target::Feature(g),
                ItemBeat {
                    lit: 0.0,
                    sink: 0.0,
                    cannot_since: Some(25.0),
                },
            )],
            &[g],
            true,
        );
        assert!(feat_cannot.cannot.contains(&ActionKey::WalkThis));
        let (pos_rest, alpha_rest) = feature_text_pos(&feat_rest);
        let (pos_cannot, alpha_cannot) = feature_text_pos(&feat_cannot);
        let (pos_cannot_rm, alpha_cannot_rm) = feature_text_pos(&feat_cannot_rm);
        assert!(
            (pos_cannot.x - pos_rest.x).abs() > 0.2,
            "cannot shakes feature name sideways: {pos_cannot:?} vs {pos_rest:?}"
        );
        assert!(alpha_cannot < alpha_rest);
        assert!(
            (pos_cannot_rm.x - pos_rest.x).abs() < 1e-3,
            "Motion: Less does not shake feature name: {pos_cannot_rm:?} vs {pos_rest:?}"
        );
        assert!(
            alpha_cannot_rm < alpha_rest,
            "Motion: Less still dims feature name on cannot"
        );
    }

    #[test]
    fn matching_blocks_interpolate_smoothly_across_looks_and_views_and_snap_with_less_motion() {
        let strips_look = crate::canvas::parts_looks::sample::in_look(
            crate::canvas::parts_looks::sample::Project::Webapp,
            "strips",
        );
        let building_look = crate::canvas::parts_looks::sample::in_look(
            crate::canvas::parts_looks::sample::Project::Webapp,
            "building",
        );
        let whole = strips_look.whole.as_ref().expect("exact picture");
        let colors = colors();
        let block_center_by_node = |frame: &Frame, scene: &PartsScene, node: usize| -> Option<Pt> {
            let mut target_ref = None;
            for (g, ground) in scene.grounds.iter().enumerate() {
                for (s, slab) in ground.slabs.iter().enumerate() {
                    for (b, block) in slab.blocks.iter().enumerate() {
                        if block.node == node {
                            target_ref = Some(BlockRef {
                                ground: g,
                                slab: s,
                                block: b,
                            });
                        }
                    }
                }
            }
            let block_ref = target_ref?;
            let (mut x_sum, mut y_sum, mut count) = (0.0f32, 0.0f32, 0usize);
            for op in &frame.ops {
                if let DrawOp::Polygon { points, what, .. } = op {
                    if *what == Thing::Block(block_ref) {
                        for p in points {
                            x_sum += p.x;
                            y_sum += p.y;
                            count += 1;
                        }
                    }
                }
            }
            (count > 0).then(|| point(x_sum / count as f32, y_sum / count as f32))
        };

        // 1. Exact -> By-feature (strips) matching-node interpolation.
        let exact_scene = &whole.scene;
        let feature_scene = &strips_look.features.scene;
        let shared_node = exact_scene
            .grounds
            .iter()
            .flat_map(|g| &g.slabs)
            .flat_map(|s| &s.blocks)
            .map(|b| b.node)
            .find(|&n| {
                feature_scene
                    .grounds
                    .iter()
                    .flat_map(|g| &g.slabs)
                    .flat_map(|s| &s.blocks)
                    .any(|b| b.node == n)
            })
            .expect("shared node between exact and by-feature");

        let exact_frame = build_frame(
            &FrameInput {
                scene: exact_scene,
                words: &whole.words,
                camera: FIRST_CAMERA,
                colors: &colors,
                size: (1424.0, 838.0),
                t: 30.0,
                reduce_motion: false,
                pointer: None,
                press: None,
                follow: [None; 3],
                mode: PartsMode::default(),
            },
            &CharMeasure,
        );
        let mid_frame = build_frame(
            &FrameInput {
                scene: feature_scene,
                words: &strips_look.features.words,
                camera: FIRST_CAMERA,
                colors: &colors,
                size: (1424.0, 838.0),
                t: 30.0,
                reduce_motion: false,
                pointer: None,
                press: None,
                follow: [None; 3],
                mode: PartsMode {
                    transition: Some((exact_scene, &whole.words, 0.5)),
                    ..Default::default()
                },
            },
            &CharMeasure,
        );
        let end_frame = build_frame(
            &FrameInput {
                scene: feature_scene,
                words: &strips_look.features.words,
                camera: FIRST_CAMERA,
                colors: &colors,
                size: (1424.0, 838.0),
                t: 30.0,
                reduce_motion: false,
                pointer: None,
                press: None,
                follow: [None; 3],
                mode: PartsMode::default(),
            },
            &CharMeasure,
        );
        let rm_mid_frame = build_frame(
            &FrameInput {
                scene: feature_scene,
                words: &strips_look.features.words,
                camera: FIRST_CAMERA,
                colors: &colors,
                size: (1424.0, 838.0),
                t: 30.0,
                reduce_motion: true,
                pointer: None,
                press: None,
                follow: [None; 3],
                mode: PartsMode {
                    transition: Some((exact_scene, &whole.words, 0.5)),
                    ..Default::default()
                },
            },
            &CharMeasure,
        );
        let p_start = block_center_by_node(&exact_frame, exact_scene, shared_node).unwrap();
        let p_mid = block_center_by_node(&mid_frame, feature_scene, shared_node).unwrap();
        let p_end = block_center_by_node(&end_frame, feature_scene, shared_node).unwrap();
        let p_rm = block_center_by_node(&rm_mid_frame, feature_scene, shared_node).unwrap();
        let dist = |a: Pt, b: Pt| ((a.x - b.x).powi(2) + (a.y - b.y).powi(2)).sqrt();
        assert!(
            dist(p_start, p_end) > 5.0,
            "node moves between views: {p_start:?} -> {p_end:?}"
        );
        assert!(
            dist(p_mid, p_start) > 1.0 && dist(p_mid, p_end) > 1.0,
            "mid-transition lies between old and new positions: {p_start:?} -> {p_mid:?} -> {p_end:?}"
        );
        assert!(
            dist(p_rm, p_end) < 1e-2,
            "Motion: Less snaps straight to target position: {p_rm:?} vs {p_end:?}"
        );

        // 2. Strips -> Building look switch: matching block glides smoothly in 3D/screen space.
        let b_scene = &building_look.features.scene;
        let look_node = feature_scene
            .grounds
            .iter()
            .flat_map(|g| &g.slabs)
            .flat_map(|s| &s.blocks)
            .map(|b| b.node)
            .find(|&n| {
                b_scene
                    .grounds
                    .iter()
                    .flat_map(|g| &g.slabs)
                    .flat_map(|s| &s.blocks)
                    .any(|b| b.node == n)
            })
            .expect("shared node between strips and building");
        let b_mid = build_frame(
            &FrameInput {
                scene: b_scene,
                words: &building_look.features.words,
                camera: FIRST_CAMERA,
                colors: &colors,
                size: (1424.0, 838.0),
                t: 0.05,
                reduce_motion: false,
                pointer: None,
                press: None,
                follow: [None; 3],
                mode: PartsMode {
                    transition: Some((feature_scene, &strips_look.features.words, 0.5)),
                    ..Default::default()
                },
            },
            &CharMeasure,
        );
        let b_end = build_frame(
            &FrameInput {
                scene: b_scene,
                words: &building_look.features.words,
                camera: FIRST_CAMERA,
                colors: &colors,
                size: (1424.0, 838.0),
                t: 30.0,
                reduce_motion: false,
                pointer: None,
                press: None,
                follow: [None; 3],
                mode: PartsMode::default(),
            },
            &CharMeasure,
        );
        let b_p_mid = block_center_by_node(&b_mid, b_scene, look_node)
            .expect("matched block stays visible at t=0.05 during look switch");
        let b_p_end = block_center_by_node(&b_end, b_scene, look_node).unwrap();
        assert!(
            dist(b_p_mid, b_p_end) > 2.0,
            "strips -> building glides smoothly: {b_p_mid:?} -> {b_p_end:?}"
        );
    }

    #[test]
    fn renaming_a_feature_shows_clickable_cancel_and_warning_color_on_refusal() {
        // #532: While typing a feature name, a clickable Cancel button stands
        // alongside Keep this name; when the typed name is refused, the
        // refusal message uses warning color and Cancel stays clickable.
        let measure =
            crate::canvas::parts_svg::FontMeasure::new(&crate::canvas::parts_svg::fonts_folder());
        let colors = colors();
        let (_, picture) = sample::explained("rename-cancel-test", |_| {});
        let features = picture.features.as_ref().expect("features");
        let build = |edit: EditView| {
            build_frame(
                &FrameInput {
                    scene: &features.scene,
                    words: &features.words,
                    camera: FIRST_CAMERA,
                    colors: &colors,
                    size: (1424.0, 838.0),
                    t: 30.0,
                    reduce_motion: true,
                    pointer: None,
                    press: None,
                    follow: [None; 3],
                    mode: PartsMode {
                        explained: Some(ExplainedMode {
                            agent: "Claude Code",
                            words: Some(&features.said),
                            progress: features::Progress::Shown,
                        }),
                        edit: Some(edit),
                        ..PartsMode::default()
                    },
                },
                &measure,
            )
        };
        let typing = build(EditView {
            ground: 0,
            typing: Some("old scans"),
            refused: None,
            block: None,
            lift: 0.0,
            carrying: false,
        });
        assert_eq!(
            said(&typing, Thing::KeyWords(ActionKey::KeepName)),
            "Keep this name"
        );
        assert_eq!(
            said(&typing, Thing::KeyWords(ActionKey::PutBack)),
            "Cancel",
            "typing state shows a Cancel button"
        );
        assert!(
            typing
                .hits
                .iter()
                .any(|hit| hit.target == Target::Key(ActionKey::PutBack)),
            "Cancel button is clickable while typing"
        );
        let refused = build(EditView {
            ground: 0,
            typing: Some("looking at past scans"),
            refused: Some("another feature is already called looking at past scans"),
            block: None,
            lift: 0.0,
            carrying: false,
        });
        let refused_color = refused
            .ops
            .iter()
            .find_map(|op| match op {
                DrawOp::Text {
                    color,
                    what: Thing::Refused,
                    ..
                } => Some(*color),
                _ => None,
            })
            .expect("refused text");
        assert_eq!(
            refused_color, colors.warning,
            "refused text uses warning color"
        );
        assert_eq!(
            said(&refused, Thing::KeyWords(ActionKey::KeepName)),
            "",
            "Keep this name stays hidden on refusal"
        );
        assert_eq!(
            said(&refused, Thing::KeyWords(ActionKey::PutBack)),
            "Cancel",
            "Cancel stays visible on refusal"
        );
        assert!(
            refused
                .hits
                .iter()
                .any(|hit| hit.target == Target::Key(ActionKey::PutBack)),
            "Cancel stays clickable on refusal"
        );
    }

    #[test]
    fn running_and_just_saved_marks_respect_target_priority_and_clear_notes() {
        use crate::canvas::parts_svg::{fonts_folder, FontMeasure};

        let (_, picture) = crate::canvas::parts::sample::explained("mark-priority", |_| {});
        let features = picture.features.as_ref().expect("explained");
        let colors = PartsColors::of(&ThemeTokens::static_noir());
        let measure = FontMeasure::new(&fonts_folder());

        let build = |mode: PartsMode<'_>| {
            build_frame(
                &FrameInput {
                    scene: &features.scene,
                    words: &features.words,
                    camera: FIRST_CAMERA,
                    colors: &colors,
                    size: (1424.0, 838.0),
                    t: 30.0,
                    reduce_motion: true,
                    pointer: None,
                    press: None,
                    follow: [None; 3],
                    mode,
                },
                &measure,
            )
        };
        let mark_of = |frame: &Frame| {
            frame
                .ops
                .iter()
                .filter_map(|op| match op {
                    DrawOp::Text {
                        text,
                        what: Thing::Mark,
                        ..
                    } => Some(text.as_str()),
                    _ => None,
                })
                .collect::<Vec<_>>()
                .join(" ")
        };

        // 1. Running sub-line shows for RunTarget::Project, NOT for Recipe or Lesson.
        let project_running = build(PartsMode {
            explained: Some(ExplainedMode {
                agent: "Claude Code",
                words: Some(&features.said),
                progress: features::Progress::Done(&[]),
            }),
            run: Some(RunRow::Working {
                agent: "Claude Code",
                used: 1200,
                estimate: 3000,
                target: RunTarget::Project,
            }),
            ..PartsMode::default()
        });
        assert_eq!(mark_of(&project_running), features::RUNNING_SAVED_NOTE);

        let recipe_running = build(PartsMode {
            explained: Some(ExplainedMode {
                agent: "Claude Code",
                words: Some(&features.said),
                progress: features::Progress::Done(&[]),
            }),
            run: Some(RunRow::Working {
                agent: "Claude Code",
                used: 400,
                estimate: 800,
                target: RunTarget::Recipe,
            }),
            ..PartsMode::default()
        });
        assert_eq!(mark_of(&recipe_running), "");

        let lesson_running = build(PartsMode {
            explained: Some(ExplainedMode {
                agent: "Claude Code",
                words: Some(&features.said),
                progress: features::Progress::Shown,
            }),
            run: Some(RunRow::Working {
                agent: "Claude Code",
                used: 400,
                estimate: 800,
                target: RunTarget::Lesson("src/api.ts"),
            }),
            ..PartsMode::default()
        });
        assert_eq!(mark_of(&lesson_running), "");

        // 2. just_saved shows "saved in this project" on B3 and clears all notes.
        let just_saved = build(PartsMode {
            explained: Some(ExplainedMode {
                agent: "Claude Code",
                words: Some(&features.said),
                progress: features::Progress::Shown,
            }),
            just_saved: true,
            ..PartsMode::default()
        });
        assert_eq!(mark_of(&just_saved), features::JUST_SAVED_NOTE);
        let mark_bounds: Vec<Bounds<f32>> = just_saved
            .ops
            .iter()
            .filter(|op| op.what() == Thing::Mark)
            .filter_map(|op| op_bounds(op, &measure))
            .collect();
        assert!(!mark_bounds.is_empty());
        for mb in &mark_bounds {
            for note in &just_saved.notes {
                let clear = mb.origin.x + mb.size.width <= note.bounds.origin.x
                    || note.bounds.origin.x + note.bounds.size.width <= mb.origin.x
                    || mb.origin.y + mb.size.height <= note.bounds.origin.y
                    || note.bounds.origin.y + note.bounds.size.height <= mb.origin.y;
                assert!(
                    clear,
                    "just_saved mark {mb:?} overlaps note {:?}",
                    note.bounds
                );
            }
        }

        // 3. Priority: stopped_mark overrides just_saved, and gone_pieces overrides both.
        let stopped_beats_saved = build(PartsMode {
            explained: Some(ExplainedMode {
                agent: "Claude Code",
                words: Some(&features.said),
                progress: features::Progress::Shown,
            }),
            stopped_missing: 2,
            just_saved: true,
            ..PartsMode::default()
        });
        assert_eq!(
            mark_of(&stopped_beats_saved),
            "stopped early, 1 saved, 2 features left to read"
        );

        let mut gone_said = features.said.clone();
        let mut gone_feat = gone_said.explained.features[0].clone();
        gone_feat.key = "removed-feature".to_string();
        gone_feat.name = "removed feature".to_string();
        gone_feat.gone = true;
        gone_said.explained.gone.push(gone_feat);
        let out = features::OutOfDate::of(&gone_said.explained, 0).expect("gone");
        let gone_beats_all = build(PartsMode {
            explained: Some(ExplainedMode {
                agent: "Claude Code",
                words: Some(&gone_said),
                progress: features::Progress::OutOfDate(&out),
            }),
            stopped_missing: 1,
            just_saved: true,
            ..PartsMode::default()
        });
        assert_eq!(mark_of(&gone_beats_all), "");
        let gone_text: String = gone_beats_all
            .ops
            .iter()
            .filter_map(|op| match op {
                DrawOp::Text {
                    text,
                    what: Thing::Gone,
                    ..
                } => Some(text.as_str()),
                _ => None,
            })
            .collect::<Vec<_>>()
            .join(" ");
        assert!(gone_text.contains("gone from the code"), "{gone_text}");
    }

    #[test]
    fn ux_3d_map_fixes_cover_labels_notes_scrim_buttons_and_calm_pills() {
        let picture = picture();
        let colors = colors();
        let room = (1424.0, 838.0);

        // 1. Default unzoomed frame has no headline scrim, and warning notes carry a crisp
        //    translucent backing rect (`Thing::NoteBacking`).
        let base = idle(&picture);
        assert!(
            !base.ops.iter().any(|op| op.what() == Thing::HeadlineScrim),
            "default unzoomed framing stays clean below the headline without a scrim"
        );
        let warning_backing = base.ops.iter().find_map(|op| match op {
            DrawOp::Rect {
                fill,
                border,
                what: Thing::NoteBacking(NoteKind::Warning),
                ..
            } => Some((*fill, *border)),
            _ => None,
        });
        let (fill, border) = warning_backing.expect("warning note should emit translucent backing");
        assert!(
            (fill.a - 0.88).abs() < 0.05,
            "warning note backing opacity should be ~0.88, got {}",
            fill.a
        );
        assert!(
            border.is_some(),
            "warning note backing has a subtle 1px border"
        );

        // 2. When zoomed/panned so blocks project into the top-left headline rect, a soft
        //    theme-bg scrim appears behind the headline.
        let zoomed_camera = StackCamera {
            zoom: 3.5,
            pan_x: -220.0,
            pan_y: -300.0,
            ..FIRST_CAMERA
        };
        let zoomed = frame_of(&picture, zoomed_camera, room, 30.0, true, None);
        assert!(
            zoomed
                .ops
                .iter()
                .any(|op| op.what() == Thing::HeadlineScrim),
            "zooming blocks into the top-left headline should add a theme-bg scrim"
        );

        // 3. Feature name de-overlap keeps stacked feature labels separated and below headline.
        let headline = Bounds {
            origin: point(36.0, 32.0),
            size: size(420.0, 44.0),
        };
        let mut boxes = vec![
            (
                0,
                Bounds {
                    origin: point(40.0, 50.0),
                    size: size(140.0, 22.0),
                },
            ),
            (
                1,
                Bounds {
                    origin: point(44.0, 54.0),
                    size: size(150.0, 22.0),
                },
            ),
            (
                2,
                Bounds {
                    origin: point(48.0, 58.0),
                    size: size(130.0, 22.0),
                },
            ),
        ];
        let mut text_ops: Vec<DrawOp> = boxes
            .iter()
            .map(|(g, area)| DrawOp::Text {
                text: format!("feature {g}"),
                at: area.origin,
                size: 16.0,
                line_height: 22.0,
                color: colors.text,
                weight: FontWeight::BOLD,
                mono: false,
                halo: None,
                what: Thing::FeatureName(*g),
            })
            .collect();
        deoverlap_feature_names(&mut boxes, &mut text_ops, headline, 740.0);
        for &(_, area) in &boxes {
            assert!(
                area.origin.y >= headline.origin.y + headline.size.height,
                "feature name entered headline safe zone: {area:?}"
            );
        }
        for i in 0..boxes.len() {
            for j in i + 1..boxes.len() {
                assert!(
                    !overlaps(&boxes[i].1, &boxes[j].1, 0.0),
                    "feature names overlapped after de-overlap: {:?} vs {:?}",
                    boxes[i].1,
                    boxes[j].1
                );
            }
        }

        // 4. Button viewport clamping keeps off-edge buttons inside 16px margin and below headline.
        let plans = vec![
            ButtonPlan::plain(ActionKey::PutHere, &CharMeasure),
            ButtonPlan::plain(ActionKey::PutBack, &CharMeasure),
        ];
        let mut spots = vec![(-40.0, 12.0), (80.0, 12.0)];
        clamp_button_spots(&mut spots, &plans, room, headline, 16.0);
        for (plan, &(x, mid)) in plans.iter().zip(&spots) {
            let b = plan.bounds(x, mid);
            assert!(b.origin.x >= 15.9, "left edge clamped: {b:?}");
            assert!(
                b.origin.x + b.size.width <= room.0 - 15.9,
                "right edge clamped: {b:?}"
            );
            assert!(
                b.origin.y >= headline.origin.y + headline.size.height,
                "kept below headline zone: {b:?}"
            );
            assert!(
                b.origin.y + b.size.height <= room.1 - 15.9,
                "bottom edge clamped: {b:?}"
            );
        }

        // 5. Carry at origin marks PutHere as `cannot`; moving off origin enables it.
        let carry_at_origin_frame = build_frame(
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
                    edit: Some(EditView {
                        ground: 0,
                        typing: None,
                        refused: None,
                        block: Some(BlockRef {
                            ground: 0,
                            slab: 0,
                            block: 0,
                        }),
                        lift: 1.0,
                        carrying: true,
                    }),
                    carry_at_origin: true,
                    ..PartsMode::default()
                },
            },
            &CharMeasure,
        );
        assert!(
            carry_at_origin_frame.cannot.contains(&ActionKey::PutHere),
            "PutHere must be marked cannot while still over the original feature"
        );

        // 6. Calm corner pill for hover hints stays anchored (same position for different targets)
        //    and LeftOut hover explains why functions are omitted.
        let mut scene_left_out = picture.scene.clone();
        scene_left_out.grounds[0].feature = Some(0);
        scene_left_out.grounds[0].left_out_functions = 5;
        let left_out_ops = vec![DrawOp::Text {
            text: "5 functions are not shown here".to_string(),
            at: point(36.0, 76.0),
            size: 13.0,
            line_height: 18.0,
            color: colors.text_quiet,
            weight: FontWeight::NORMAL,
            mono: false,
            halo: None,
            what: Thing::LeftOut,
        }];
        let explained_left_out = left_out_hint(
            &left_out_ops,
            &scene_left_out,
            point(50.0, 82.0),
            &CharMeasure,
        );
        assert!(
            explained_left_out
                .as_deref()
                .is_some_and(|s| s.contains("small helpers")),
            "hovering LeftOut should explain why functions are hidden: {explained_left_out:?}"
        );
    }

    #[test]
    fn ground_labels_never_overlap_3d_blocks_during_orbit_rotation() {
        let picture = picture();
        let colors = colors();
        let room = (1424.0_f32, 838.0_f32);

        for step in 0..24 {
            let camera = StackCamera {
                turn: FIRST_CAMERA.turn + step as f32 * 15.0,
                ..FIRST_CAMERA
            };
            let frame = build_frame(
                &FrameInput {
                    scene: &picture.scene,
                    words: &picture.words,
                    camera,
                    colors: &colors,
                    size: room,
                    t: 30.0,
                    reduce_motion: true,
                    pointer: None,
                    press: None,
                    follow: [None; 3],
                    mode: PartsMode {
                        orbiting: true,
                        ..PartsMode::default()
                    },
                },
                &CharMeasure,
            );
            let view = frame.view.expect("frame has view");
            let block_hulls: Vec<BoundedHull> = picture
                .scene
                .grounds
                .iter()
                .flat_map(|g| g.slabs.iter())
                .flat_map(|s| s.blocks.iter())
                .map(|b| BoundedHull::of(box_outline(&view, &b.area)))
                .collect();
            let ground_labels: Vec<(usize, String, Bounds<f32>)> = frame
                .ops
                .iter()
                .filter_map(|op| match op {
                    DrawOp::Text {
                        text,
                        what: Thing::GroundName(g),
                        ..
                    } => Some((*g, text.clone(), op_bounds(op, &CharMeasure)?)),
                    _ => None,
                })
                .collect();
            assert_eq!(
                ground_labels.len(),
                picture.scene.grounds.len(),
                "angle {}: every ground must still emit its label",
                camera.turn
            );
            for (g, text, rect) in &ground_labels {
                for hull in &block_hulls {
                    assert!(
                        !hull.meets_rect(rect),
                        "angle {}: ground label `{text}` (g={g}) at {rect:?} overlaps a 3D block polygon",
                        camera.turn
                    );
                }
            }
        }
    }
}
