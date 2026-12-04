//! "Lights on" (board C2): the picture by feature with what the person
//! explained in their own words lit, and the paragraph they can say out
//! loud beside it.
//!
//! What is lit comes from `und_core::lights`. Here it is turned into what
//! the frame needs (`LightsView`): the lit and dim nodes, the lit
//! requests, the next feature to light and the paragraph. The frame draws
//! it when `ExplainedMode::progress` is `Progress::Lights`. Like the rest
//! of the canvas, everything is worked out without a window, as drawing
//! commands.
#![cfg_attr(not(test), allow(dead_code, reason = "shown by the screen of #282"))]

use gpui::Hsla;
use und_core::explain::Explained;
use und_core::layout_parts::{BlockRef, PartsBridge, PartsScene};
use und_core::lights::{Lights, Mark, Paragraph};
use und_core::parts::PartKind;
use und_core::view::GraphIndex;

use crate::canvas::parts_follow::Look;
use crate::canvas::parts_frame::{mix, PartsColors, Piece};

/// The lights come on block by block from this time, each next one this
/// much later, each taking `LIGHT_LEN`.
pub const LIGHTS_START: f32 = 1.6;
pub const LIGHT_STEP: f32 = 0.09;
pub const LIGHT_LEN: f32 = 0.35;
/// The paragraph arrives this long after the last light, in this time.
const SAID_AFTER: f32 = 0.15;
const SAID_LEN: f32 = 0.6;

/// The paragraph's type, on a wide window and on a narrow one.
pub const SAID_SIZE: f32 = 28.0;
pub const SAID_SIZE_NARROW: f32 = 22.0;
/// The paragraph's line, for its size.
pub const SAID_LINE: f32 = 1.5;

/// A function that went dim, as the picture shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DimView {
    /// Its node in the map.
    pub node: usize,
    /// "changed since you understood it", or with the agent's name.
    pub words: String,
    /// "src/api.ts:24", in the code font under the words.
    pub place: String,
}

/// What is lit, for the frame (`Progress::Lights`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LightsView {
    /// The lit nodes, in the order their lights come on.
    pub lit: Vec<usize>,
    /// The functions that were lit and went dim.
    pub dim: Vec<DimView>,
    /// The lit requests, as (method, path).
    pub bridges: Vec<(Option<String>, String)>,
    /// The places of the lit features in `Explained::features`.
    pub lit_features: Vec<usize>,
    /// The feature to light next: its name as a sentence says it, and how
    /// many minutes walking it takes.
    pub next: Option<(String, u32)>,
    /// The paragraph to say out loud; empty while nothing is lit.
    pub said: Vec<und_core::lights::Piece>,
}

impl LightsView {
    /// The view of `lights` and `paragraph` (`und_core::lights`) for the
    /// map `index` and the features `explained`.
    pub fn of(
        index: &GraphIndex,
        explained: &Explained,
        lights: &Lights,
        paragraph: &Paragraph,
    ) -> Self {
        let nodes = index.nodes();
        let lit: Vec<usize> = lights
            .lit_functions
            .iter()
            .filter_map(|id| index.node_index(id))
            .collect();
        let dim = lights
            .dim_functions
            .iter()
            .filter_map(|function| {
                let node = index.node_index(&function.id)?;
                let at = &nodes[node];
                let path = at.path.clone().unwrap_or_else(|| function.id.clone());
                let place = match at.start_line {
                    Some(line) => format!("line {line} of {path}"),
                    None => path,
                };
                Some(DimView {
                    node,
                    words: function.why.words(),
                    place,
                })
            })
            .collect();
        let bridges = lights
            .lit_bridges
            .iter()
            .map(|bridge| (bridge.method.clone(), bridge.path.clone()))
            .collect();
        let lit_features = lights
            .lit_features
            .iter()
            .filter_map(|key| explained.features.iter().position(|f| &f.key == key))
            .collect();
        let next = lights.next.as_ref().and_then(|next| {
            let feature = explained.features.iter().find(|f| f.key == next.key)?;
            Some((lower_start(&feature.name), next.minutes))
        });
        // Nothing lit: nothing to say yet.
        let said = if lights.lit_features.is_empty() {
            Vec::new()
        } else {
            paragraph.pieces.clone()
        };
        Self {
            lit,
            dim,
            bridges,
            lit_features,
            next,
            said,
        }
    }

    /// How lit the box of `node` is at `t`: 0 dim, 1 lit. Each lit node's
    /// light comes on after the one before; with less motion all at once.
    pub fn share(&self, node: usize, t: f32, reduce_motion: bool) -> f32 {
        let Some(rank) = self.lit.iter().position(|&n| n == node) else {
            return 0.0;
        };
        if reduce_motion {
            return 1.0;
        }
        let start = LIGHTS_START + LIGHT_STEP * rank as f32;
        crate::anim::ease_out_cubic(crate::anim::motion::span(t, start, LIGHT_LEN))
    }

    /// The look of the box of `node` once its light is on.
    pub fn look(&self, node: usize) -> Look {
        if self.lit.contains(&node) {
            Look::Done
        } else {
            Look::Dim
        }
    }

    /// `true` when the request of `bridge` is lit.
    pub fn bridge_lit(&self, bridge: &PartsBridge) -> bool {
        self.bridges
            .iter()
            .any(|(method, path)| *method == bridge.method && *path == bridge.path)
    }

    /// How lit `bridge` is at `t`: it comes on with the later of its two
    /// ends.
    pub fn bridge_share(
        &self,
        scene: &PartsScene,
        bridge: &PartsBridge,
        t: f32,
        reduce_motion: bool,
    ) -> f32 {
        if !self.bridge_lit(bridge) {
            return 0.0;
        }
        let ends = bridge
            .from_block
            .into_iter()
            .chain([bridge.to_block])
            .map(|at| scene.block(at).node)
            .filter(|node| self.lit.contains(node));
        ends.map(|node| self.share(node, t, reduce_motion))
            .reduce(f32::min)
            .unwrap_or(if reduce_motion { 1.0 } else { 0.0 })
    }

    /// The dim functions with the block each note stands on: its block on
    /// the strip of the feature it was lit in when it has one, else its
    /// first block. A dim function with no block is left out.
    pub fn dim_blocks(&self, scene: &PartsScene) -> Vec<(BlockRef, &DimView)> {
        self.dim
            .iter()
            .filter_map(|dim| Some((first_block_of(scene, dim.node)?, dim)))
            .collect()
    }

    /// `true` when the box of `node` went dim.
    pub fn is_dim(&self, node: usize) -> bool {
        self.dim.iter().any(|dim| dim.node == node)
    }

    /// When the paragraph has arrived, from 0 to 1.
    pub fn said_arrival(&self, t: f32, reduce_motion: bool) -> f32 {
        if reduce_motion {
            return 1.0;
        }
        let start = LIGHTS_START + LIGHT_STEP * self.lit.len() as f32 + SAID_AFTER;
        crate::anim::ease_out_cubic(crate::anim::motion::span(t, start, SAID_LEN))
    }
}

/// The first block of `node` on the picture, in the order of the grounds.
fn first_block_of(scene: &PartsScene, node: usize) -> Option<BlockRef> {
    for (g, ground) in scene.grounds.iter().enumerate() {
        for (s, slab) in ground.slabs.iter().enumerate() {
            for (b, block) in slab.blocks.iter().enumerate() {
                if block.node == node {
                    return Some(BlockRef {
                        ground: g,
                        slab: s,
                        block: b,
                    });
                }
            }
        }
    }
    None
}

/// "Uploading a video" as a sentence says it: "uploading a video". A
/// first word with a capital inside (an acronym, a code name) stays.
fn lower_start(name: &str) -> String {
    let first_word = name.split(' ').next().unwrap_or("");
    if first_word.chars().skip(1).any(char::is_uppercase) {
        return name.to_string();
    }
    let mut chars = name.chars();
    match chars.next() {
        Some(first) => first.to_lowercase().chain(chars).collect(),
        None => String::new(),
    }
}

/// The color of a kind of program in the paragraph.
fn kind_color(kind: PartKind, colors: &PartsColors) -> Hsla {
    match kind {
        PartKind::WebApp | PartKind::PhoneApp | PartKind::DesktopApp => colors.web_app,
        PartKind::Server => colors.server,
        _ => colors.text,
    }
}

/// The color the paragraph's end is drawn in: the features that are not
/// lit yet. Dim, and still readable.
pub fn dim_words(colors: &PartsColors) -> Hsla {
    mix(colors.text_quiet, colors.canvas, 0.15)
}

/// The paragraph as pieces of the frame: each word in the color of the
/// thing it names.
pub(crate) fn said_pieces(view: &LightsView, colors: &PartsColors, size: f32) -> Vec<Piece> {
    let mut pieces = Vec::new();
    for piece in &view.said {
        let text = piece.text.trim();
        if text.is_empty() {
            continue;
        }
        pieces.push(match piece.mark {
            Mark::Plain | Mark::Lit => Piece::plain(text, colors.text, size),
            Mark::Part(kind) => Piece::plain(text, kind_color(kind, colors), size).bold(),
            Mark::Code => Piece::plain(text, colors.text, size).mono(),
            Mark::Dim => Piece::plain(text, dim_words(colors), size),
        });
    }
    pieces
}

/// The gold note on a function that went dim: its words, and under them
/// its place in the code font.
pub(crate) fn dim_pieces(
    dim: &DimView,
    colors: &PartsColors,
    size: f32,
    place_size: f32,
) -> Vec<Piece> {
    vec![
        Piece::plain(&dim.words, colors.warning, size),
        Piece::plain(&dim.place, colors.warning, place_size)
            .mono()
            .whole()
            .on_new_row(),
    ]
}

/// After "light up looking at past scans" in the key row: "about **2**
/// minutes".
pub(crate) fn light_up_tail(minutes: u32, colors: &PartsColors, size: f32) -> Vec<Piece> {
    let unit = if minutes == 1 { "minute" } else { "minutes" };
    vec![
        Piece::plain("about", colors.text_quiet, size),
        Piece::plain(&minutes.to_string(), colors.text, size)
            .bold()
            .whole(),
        Piece::plain(unit, colors.text_quiet, size),
    ]
}

/// The paragraph's column at the right of a window `room` wide: its left
/// edge, its width and its type size.
pub fn said_column(room: f32) -> (f32, f32, f32) {
    let size = if room >= 1200.0 {
        SAID_SIZE
    } else {
        SAID_SIZE_NARROW
    };
    let width = (room * 0.27).clamp(260.0, 400.0);
    (room - 36.0 - width, width, size)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::canvas::parts::FeaturePicture;
    use crate::canvas::parts_features::{ExplainedMode, Progress};
    use crate::canvas::parts_frame::{
        build_frame, op_bounds, ActionKey, DrawOp, Frame, FrameInput, NoteKind, PartsMode, Thing,
        FIRST_CAMERA,
    };
    use crate::canvas::parts_svg::{fonts_folder, FontMeasure};
    use crate::canvas::ways_lines::{
        add_lines, lines_input, move_names_off_lines, sample, segment_meets,
    };
    use crate::theme::ThemeTokens;
    use und_core::catchup::Understood;
    use und_core::lights::{hashes_of, lights as lights_of, say_out_loud};
    use und_core::requests::Requests;
    use und_core::trail::{TrailEvent, TrailKind};

    const LOOKS: [&str; 3] = ["strips", "islands", "building"];
    const WAYS: [&str; 3] = [
        "uploading-a-video",
        "looking-at-past-scans",
        "keeping-scans-on-the-server",
    ];
    /// What the person said about each feature, in the sample's words.
    const SAID: [(&str, &str); 3] = [
        (
            "uploading-a-video",
            "you pick a video, the web app creates a scan and uploads the video to it",
        ),
        (
            "looking-at-past-scans",
            "the web app asks the server for the scans and shows them in a list",
        ),
        (
            "keeping-scans-on-the-server",
            "the server keeps scans in memory, so a restart loses them",
        ),
    ];
    const WIDE: (f32, f32) = (1424.0, 838.0);
    /// When everything has arrived.
    const LATE: f32 = 30.0;

    fn measure() -> &'static FontMeasure {
        static MEASURE: std::sync::OnceLock<FontMeasure> = std::sync::OnceLock::new();
        MEASURE.get_or_init(|| FontMeasure::new(&fonts_folder()))
    }

    fn colors() -> PartsColors {
        PartsColors::of(&ThemeTokens::static_noir())
    }

    struct Made {
        picture: FeaturePicture,
        index: GraphIndex,
        requests: Requests,
    }

    /// The web app sample in `look`, with every way stored and its lines
    /// drawn, made once.
    fn made(look: &'static str) -> &'static Made {
        static MADE: std::sync::OnceLock<std::sync::Mutex<Vec<(&'static str, &'static Made)>>> =
            std::sync::OnceLock::new();
        let lock = MADE.get_or_init(Default::default);
        let mut all = lock.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((_, made)) = all.iter().find(|(name, _)| *name == look) {
            return made;
        }
        let (picture, index, requests) = sample::subway_parts(look, "lines", &WAYS);
        let made: &'static Made = Box::leak(Box::new(Made {
            picture,
            index,
            requests,
        }));
        all.push((look, made));
        made
    }

    /// The states of board C2 the tests and the stills show.
    #[derive(Clone, Copy, Debug, PartialEq)]
    enum State {
        Nothing,
        /// The lead feature is lit.
        One,
        /// Two features are lit, and Claude Code changed a function of the
        /// lead since.
        Changed,
        All,
    }

    const STATES: [State; 4] = [State::Nothing, State::One, State::Changed, State::All];

    impl State {
        fn name(self) -> &'static str {
            match self {
                State::Nothing => "nothing",
                State::One => "one",
                State::Changed => "changed",
                State::All => "all",
            }
        }
    }

    /// The lead feature's key and the function of it that changes.
    fn lead(made: &Made) -> (&str, String) {
        let explained = &made.picture.said.explained;
        let lead = &explained.recipe.lead;
        let feature = explained.features.iter().find(|f| &f.key == lead).unwrap();
        // A function of it with a block on the picture.
        let on_picture: std::collections::BTreeSet<usize> = made
            .picture
            .scene
            .grounds
            .iter()
            .flat_map(|g| g.slabs.iter().flat_map(|s| s.blocks.iter().map(|b| b.node)))
            .collect();
        let changed = feature
            .body
            .functions
            .iter()
            .find(|id| {
                made.index
                    .node_index(id)
                    .is_some_and(|node| on_picture.contains(&node))
            })
            .unwrap()
            .clone();
        (lead.as_str(), changed)
    }

    fn view_of(made: &Made, state: State) -> LightsView {
        let explained = &made.picture.said.explained;
        let (lead, changed) = lead(made);
        let keys: Vec<&str> = match state {
            State::Nothing => Vec::new(),
            State::One => vec![lead],
            State::Changed => vec![lead, "looking-at-past-scans"],
            State::All => WAYS.to_vec(),
        };
        let mut understood = Understood::default();
        let at = 1_000_000;
        for key in keys {
            let feature = explained.features.iter().find(|f| f.key == key).unwrap();
            let mut hashes = hashes_of(&made.index, feature);
            if state == State::Changed && key == lead {
                hashes.insert(changed.clone(), "before".to_string());
            }
            let said = SAID.iter().find(|(k, _)| *k == key).unwrap().1;
            understood.explain_at(key, said, hashes, at).unwrap();
        }
        let path = made.index.nodes()[made.index.node_index(&changed).unwrap()]
            .path
            .clone();
        let trail = [TrailEvent {
            id: 1,
            at_ms: at + 60_000,
            session: "one".to_string(),
            agent: "claude-code".to_string(),
            kind: TrailKind::Edit,
            path,
            detail: None,
        }];
        let lights = lights_of(&made.index, &made.requests, explained, &understood, &trail);
        let paragraph = say_out_loud(&made.index, explained, &lights, &understood);
        LightsView::of(&made.index, explained, &lights, &paragraph)
    }

    fn frame(made: &Made, view: &LightsView, size: (f32, f32), t: f32, rm: bool) -> Frame {
        let colors = colors();
        let picture = &made.picture;
        let mut frame = build_frame(
            &FrameInput {
                scene: &picture.scene,
                words: &picture.words,
                camera: FIRST_CAMERA,
                colors: &colors,
                size,
                t,
                reduce_motion: rm,
                pointer: None,
                press: None,
                follow: [None; 3],
                mode: PartsMode {
                    can_follow: true,
                    explained: Some(ExplainedMode {
                        agent: "Claude Code",
                        words: Some(&picture.said),
                        progress: Progress::Lights(view),
                    }),
                    ..PartsMode::default()
                },
            },
            measure(),
        );
        let at = frame.view.expect("a view");
        let mut input = lines_input(picture, &at, &colors, t, rm, None);
        input.lights = Some(&view.lit_features);
        add_lines(&mut frame.ops, &input, measure());
        move_names_off_lines(&mut frame, &picture.scene, measure());
        frame
    }

    fn texts(frame: &Frame, what: impl Fn(Thing) -> bool) -> Vec<String> {
        frame
            .ops
            .iter()
            .filter_map(|op| match op {
                DrawOp::Text { text, what: w, .. } if what(*w) => Some(text.clone()),
                _ => None,
            })
            .collect()
    }

    fn has_key(frame: &Frame, key: ActionKey) -> bool {
        frame.ops.iter().any(|op| op.what() == Thing::Key(key))
    }

    /// The top face of block `at`: its largest polygon's fill lightness.
    fn roof_light(frame: &Frame, node: usize, scene: &PartsScene) -> Option<f32> {
        frame
            .ops
            .iter()
            .filter_map(|op| match op {
                DrawOp::Polygon {
                    fill,
                    what: Thing::Block(at),
                    ..
                } if scene.block(*at).node == node => Some(fill.l),
                _ => None,
            })
            .reduce(f32::max)
    }

    #[test]
    fn with_nothing_lit_there_is_no_paragraph_and_the_row_offers_the_lead() {
        for look in LOOKS {
            let made = made(look);
            let view = view_of(made, State::Nothing);
            let frame = frame(made, &view, WIDE, LATE, false);
            assert!(texts(&frame, |w| w == Thing::Said).is_empty(), "{look}");
            assert!(has_key(&frame, ActionKey::LightUp), "{look}");
            assert!(!has_key(&frame, ActionKey::CopySaid), "{look}");
            let words = texts(&frame, |w| w == Thing::KeyWords(ActionKey::LightUp));
            let lead = made
                .picture
                .said
                .explained
                .features
                .iter()
                .find(|f| f.key == made.picture.said.explained.recipe.lead)
                .unwrap();
            assert_eq!(
                words,
                [format!("Light up {}", lower_start(&lead.name))],
                "{look}"
            );
            let tail = texts(&frame, |w| w == Thing::KeyTail(ActionKey::LightUp)).join(" ");
            assert!(
                tail.starts_with("about") && tail.contains("minute"),
                "{look}: {tail}"
            );
            assert_eq!(
                texts(&frame, |w| w == Thing::TopLine).join(" "),
                "a lit feature is one you walked and explained in your own words"
            );
        }
    }

    #[test]
    fn with_one_feature_lit_its_blocks_are_bright_and_the_paragraph_says_it() {
        for look in LOOKS {
            let made = made(look);
            let view = view_of(made, State::One);
            let frame = frame(made, &view, WIDE, LATE, false);
            let said = texts(&frame, |w| w == Thing::Said).join(" ");
            assert!(said.contains("uploads the video to it"), "{look}: {said}");
            assert!(said.contains("lit yet"), "{look}: {said}");
            assert!(has_key(&frame, ActionKey::LightUp), "{look}");
            assert!(has_key(&frame, ActionKey::CopySaid), "{look}");
            let scene = &made.picture.scene;
            let lit = view.lit[0];
            let dim = scene
                .grounds
                .iter()
                .flat_map(|g| g.slabs.iter().flat_map(|s| s.blocks.iter().map(|b| b.node)))
                .find(|node| !view.lit.contains(node))
                .unwrap();
            let (lit, dim) = (
                roof_light(&frame, lit, scene).unwrap(),
                roof_light(&frame, dim, scene).unwrap(),
            );
            assert!(lit > dim + 0.3, "{look}: lit {lit}, dim {dim}");
            assert!(frame
                .ops
                .iter()
                .all(|op| !matches!(op.what(), Thing::Dimmed(_))));
        }
    }

    #[test]
    fn a_function_the_agent_changed_goes_dim_with_its_note_and_place() {
        for look in LOOKS {
            let made = made(look);
            let view = view_of(made, State::Changed);
            assert_eq!(view.dim.len(), 1, "{look}");
            let frame = frame(made, &view, WIDE, LATE, false);
            let note = texts(&frame, |w| w == Thing::Note(NoteKind::Dimmed(0))).join(" ");
            assert!(
                note.contains("Claude Code changed this since you understood it"),
                "{look}: {note}"
            );
            assert!(note.contains(&view.dim[0].place), "{look}: {note}");
            // The place is in the code font.
            assert!(frame.ops.iter().any(|op| matches!(
                op,
                DrawOp::Text { text, mono: true, what: Thing::Note(NoteKind::Dimmed(0)), .. }
                    if *text == view.dim[0].place
            )));
            assert!(frame
                .ops
                .iter()
                .any(|op| matches!(op.what(), Thing::Dimmed(_))));
            // It is dim: as dim as a block that was never lit.
            let scene = &made.picture.scene;
            let gone = roof_light(&frame, view.dim[0].node, scene).unwrap();
            let lit = roof_light(&frame, view.lit[0], scene).unwrap();
            assert!(lit > gone + 0.3, "{look}");
        }
    }

    #[test]
    fn with_everything_lit_there_is_no_enter_and_nothing_is_said_dim() {
        for look in LOOKS {
            let made = made(look);
            let view = view_of(made, State::All);
            let frame = frame(made, &view, WIDE, LATE, false);
            assert!(!has_key(&frame, ActionKey::LightUp), "{look}");
            assert!(has_key(&frame, ActionKey::CopySaid), "{look}");
            assert!(!texts(&frame, |w| w == Thing::Said)
                .join(" ")
                .contains("lit yet"));
        }
    }

    #[test]
    fn feature_names_keep_off_the_window_s_edges() {
        use crate::canvas::parts_frame::op_bounds;
        let mut faults = Vec::new();
        for look in LOOKS {
            let made = made(look);
            for state in STATES {
                let view = view_of(made, state);
                for size in [(1024.0, 700.0), (1280.0, 800.0), WIDE] {
                    let frame = frame(made, &view, size, LATE, true);
                    let names: Vec<(String, Bounds)> = frame
                        .ops
                        .iter()
                        .filter(|op| matches!(op.what(), Thing::FeatureName(_)))
                        .filter_map(|op| match op {
                            DrawOp::Text { text, .. } if !text.trim().is_empty() => {
                                op_bounds(op, measure()).map(|b| (text.clone(), b))
                            }
                            _ => None,
                        })
                        .collect();
                    for (text, b) in &names {
                        if b.origin.x < 23.5 || b.origin.x + b.size.width > size.0 - 23.5 {
                            faults.push(format!(
                                "{look} {} {size:?}: {text} near the edge {b:?}",
                                state.name()
                            ));
                        }
                    }
                }
            }
        }
        faults.sort();
        faults.dedup();
        assert!(faults.is_empty(), "{faults:#?}");
    }

    #[test]
    fn the_paragraph_never_covers_the_picture_and_its_lines_share_a_left_edge() {
        for look in LOOKS {
            let made = made(look);
            for state in [State::One, State::Changed, State::All] {
                let view = view_of(made, state);
                for size in [(1280.0, 800.0), (1024.0, 700.0), WIDE] {
                    let frame = frame(made, &view, size, LATE, false);
                    let said: Vec<Bounds> = frame
                        .ops
                        .iter()
                        .filter(|op| op.what() == Thing::Said)
                        .filter_map(|op| op_bounds(op, measure()))
                        .collect();
                    assert!(!said.is_empty());
                    let left = said.iter().map(|b| b.origin.x).fold(f32::MAX, f32::min);
                    let bottom = said
                        .iter()
                        .map(|b| b.origin.y + b.size.height)
                        .fold(0.0, f32::max);
                    assert!(
                        said.iter()
                            .map(|b| b.origin.x + b.size.width)
                            .fold(0.0, f32::max)
                            <= size.0 - 20.0,
                        "{look} {state:?} {size:?}: past the window"
                    );
                    // Each row starts at the same left edge.
                    let mut rows: Vec<(f32, f32)> = Vec::new();
                    for b in &said {
                        match rows.iter_mut().find(|r| (r.0 - b.origin.y).abs() < 1.0) {
                            Some(row) => row.1 = row.1.min(b.origin.x),
                            None => rows.push((b.origin.y, b.origin.x)),
                        }
                    }
                    assert!(rows.iter().all(|r| (r.1 - left).abs() < 0.5), "{look}");
                    assert!(
                        bottom < size.1 - 60.0,
                        "{look} {state:?} {size:?}: into the keys"
                    );
                    for op in &frame.ops {
                        let picture = matches!(
                            op.what(),
                            Thing::Block(_)
                                | Thing::Bridge(_)
                                | Thing::BlockName(_)
                                | Thing::FeatureName(_)
                                | Thing::GroundName(_)
                                | Thing::Tag(_)
                                | Thing::Note(_)
                                | Thing::WayLine(_)
                        );
                        let Some(b) = op_bounds(op, measure()).filter(|_| picture) else {
                            continue;
                        };
                        for s in &said {
                            let apart = b.origin.x + b.size.width <= s.origin.x
                                || s.origin.x + s.size.width <= b.origin.x
                                || b.origin.y + b.size.height <= s.origin.y
                                || s.origin.y + s.size.height <= b.origin.y;
                            assert!(
                                apart,
                                "{look} {state:?} {size:?}: {:?} under the paragraph",
                                op.what()
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn the_lights_come_on_block_by_block_and_at_once_with_less_motion() {
        for look in LOOKS {
            let made = made(look);
            let view = view_of(made, State::All);
            let scene = &made.picture.scene;
            let (first, last) = (view.lit[0], *view.lit.last().unwrap());
            let at_start = frame(made, &view, WIDE, LIGHTS_START + LIGHT_LEN, false);
            let first_on = roof_light(&at_start, first, scene).unwrap();
            let last_off = roof_light(&at_start, last, scene).unwrap();
            assert!(first_on > last_off + 0.3, "{look}: one after the other");
            let said: Vec<f32> = at_start
                .ops
                .iter()
                .filter_map(|op| match op {
                    DrawOp::Text {
                        color,
                        what: Thing::Said,
                        ..
                    } => Some(color.a),
                    _ => None,
                })
                .collect();
            assert!(
                said.iter().all(|a| *a < 0.01),
                "{look}: the paragraph waits"
            );
            let at_once = frame(made, &view, WIDE, 0.0, true);
            let late = frame(made, &view, WIDE, LATE, false);
            for node in [first, last] {
                let now = roof_light(&at_once, node, scene).unwrap();
                let then = roof_light(&late, node, scene).unwrap();
                assert!((now - then).abs() < 1e-3, "{look}: at once");
            }
        }
    }

    #[test]
    fn a_lit_feature_has_its_line_lit_and_the_others_are_quiet() {
        for look in LOOKS {
            let made = made(look);
            let view = view_of(made, State::One);
            let frame = frame(made, &view, WIDE, LATE, false);
            let alphas = |f: usize| -> Vec<f32> {
                frame
                    .ops
                    .iter()
                    .filter_map(|op| match op {
                        DrawOp::Polygon {
                            fill,
                            what: Thing::WayLine(n),
                            ..
                        } if *n == f => Some(fill.a),
                        _ => None,
                    })
                    .collect()
            };
            let lead = view.lit_features[0];
            assert!(
                alphas(lead).iter().any(|a| *a > 0.99),
                "{look}: the lit line"
            );
            for other in made.picture.lines.iter().map(|l| l.feature) {
                if other != lead {
                    assert!(
                        alphas(other).iter().all(|a| *a < 0.31),
                        "{look}: line {other} is quiet"
                    );
                }
            }
        }
    }

    /// No way line runs across a feature's name, on any look, in any
    /// state, at 1024, 1280 and 1424 wide (#420). (A line ends on its
    /// blocks, so it meets their names by design.)
    #[test]
    fn no_way_line_crosses_a_feature_s_name() {
        let mut faults = Vec::new();
        for look in LOOKS {
            let made = made(look);
            for state in STATES {
                let view = view_of(made, state);
                for size in [(1024.0, 700.0), (1280.0, 800.0), WIDE] {
                    let frame = frame(made, &view, size, LATE, true);
                    let names: Vec<(String, gpui::Bounds<f32>)> = frame
                        .ops
                        .iter()
                        .filter(|op| matches!(op.what(), Thing::FeatureName(_)))
                        .filter_map(|op| match op {
                            DrawOp::Text { text, color, .. }
                                if !text.trim().is_empty() && color.a > 0.05 =>
                            {
                                op_bounds(op, measure()).map(|b| (text.clone(), b))
                            }
                            _ => None,
                        })
                        .collect();
                    for op in &frame.ops {
                        let DrawOp::Polygon {
                            points,
                            what: Thing::WayLine(_),
                            ..
                        } = op
                        else {
                            continue;
                        };
                        for (text, b) in &names {
                            let n = points.len();
                            if (0..n).any(|i| segment_meets(points[i], points[(i + 1) % n], *b)) {
                                faults.push(format!(
                                    "{look} {} {size:?}: a way line crosses {text}",
                                    state.name()
                                ));
                            }
                        }
                    }
                }
            }
        }
        faults.sort();
        faults.dedup();
        assert!(faults.is_empty(), "{faults:#?}");
    }

    /// WCAG contrast of `fg` over `bg`.
    fn contrast(fg: Hsla, bg: Hsla) -> f32 {
        let lum = |c: Hsla| {
            let c = c.to_rgb();
            let f = |v: f32| {
                if v <= 0.039_28 {
                    v / 12.92
                } else {
                    ((v + 0.055) / 1.055).powf(2.4)
                }
            };
            0.2126 * f(c.r) + 0.7152 * f(c.g) + 0.0722 * f(c.b)
        };
        let over = |c: Hsla| {
            let mut solid = mix(bg, c.opacity(1.0), c.a);
            solid.a = 1.0;
            solid
        };
        let (a, b) = (lum(over(fg)), lum(bg));
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    #[test]
    fn dim_names_stay_readable() {
        let colors = colors();
        for look in LOOKS {
            let made = made(look);
            let view = view_of(made, State::Nothing);
            let frame = frame(made, &view, WIDE, LATE, false);
            let scene = &made.picture.scene;
            for op in &frame.ops {
                let DrawOp::Text {
                    color,
                    what: Thing::BlockName(at),
                    ..
                } = op
                else {
                    continue;
                };
                let roof = frame
                    .ops
                    .iter()
                    .filter_map(|op| match op {
                        DrawOp::Polygon {
                            fill,
                            what: Thing::Block(b),
                            ..
                        } if b == at => Some(*fill),
                        _ => None,
                    })
                    .max_by(|a, b| a.l.total_cmp(&b.l))
                    .unwrap_or(colors.canvas);
                let ratio = contrast(*color, roof);
                assert!(
                    ratio >= 4.5,
                    "{look}: {:?} at {ratio}",
                    scene.block(*at).node
                );
            }
        }
    }

    #[test]
    fn the_words_are_plain_lowercase_sentences() {
        for look in LOOKS {
            let made = made(look);
            for state in STATES {
                let view = view_of(made, state);
                let frame = frame(made, &view, WIDE, LATE, false);
                for op in &frame.ops {
                    let DrawOp::Text {
                        text,
                        mono: false,
                        what,
                        ..
                    } = op
                    else {
                        continue;
                    };
                    if !matches!(
                        what,
                        Thing::TopLine | Thing::KeyWords(_) | Thing::KeyTail(_) | Thing::Said
                    ) {
                        continue;
                    }
                    assert!(!text.contains(':'), "{look}: {text}");
                    assert!(!text.contains('%'), "{look}: {text}");
                    // Button labels start with a capital, like every
                    // button of the app; the rest is lowercase.
                    if matches!(what, Thing::KeyWords(_)) {
                        continue;
                    }
                    let first = text.chars().next().unwrap_or('a');
                    assert!(!first.is_uppercase() || text == "Claude", "{look}: {text}");
                }
            }
        }
    }

    type Bounds = gpui::Bounds<f32>;

    /// `UND_LIGHTS_OUT=<folder> cargo test -p und-app-gpui
    /// lights_writes_the_stills -- --ignored` writes board C2 on strips,
    /// islands and the building, in each state, at 1424 wide.
    #[test]
    #[ignore]
    fn lights_writes_the_stills() {
        let Ok(out) = std::env::var("UND_LIGHTS_OUT") else {
            eprintln!("UND_LIGHTS_OUT is not set: nothing to write");
            return;
        };
        let folder = std::path::PathBuf::from(out);
        std::fs::create_dir_all(&folder).unwrap();
        let colors = colors();
        let fonts = fonts_folder();
        for look in LOOKS {
            let made = made(look);
            for state in STATES {
                let view = view_of(made, state);
                for size in [WIDE, (1024.0, 700.0)] {
                    let frame = frame(made, &view, size, LATE, false);
                    let svg = crate::canvas::parts_svg::to_svg(
                        &frame.ops,
                        size.0,
                        size.1,
                        colors.canvas,
                        &fonts,
                    );
                    let name = format!("{look}-{}-{}.svg", state.name(), size.0);
                    std::fs::write(folder.join(name), svg).unwrap();
                }
            }
        }
    }

    /// `UND_LIGHTS_OUT=<folder> cargo test -p und-app-gpui
    /// lights_writes_the_clip -- --ignored` writes one SVG a frame, at 30
    /// frames a second, into `UND_LIGHTS_OUT/frames`: on strips, islands
    /// and the building in turn, the picture arrives and its lights come on
    /// block by block.
    #[test]
    #[ignore]
    fn lights_writes_the_clip() {
        let Ok(out) = std::env::var("UND_LIGHTS_OUT") else {
            eprintln!("UND_LIGHTS_OUT is not set: nothing to write");
            return;
        };
        let folder = std::path::PathBuf::from(out).join("frames");
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        let colors = colors();
        let fonts = fonts_folder();
        const FPS: f32 = 30.0;
        const HOLD: f32 = 6.0;
        let shots = [
            ("strips", State::Changed),
            ("islands", State::One),
            ("building", State::All),
        ];
        let views: Vec<LightsView> = shots
            .iter()
            .map(|(look, state)| view_of(made(look), *state))
            .collect();
        let total = (HOLD * shots.len() as f32 * FPS) as usize;
        for i in 0..total {
            let time = i as f32 / FPS;
            let k = ((time / HOLD) as usize).min(shots.len() - 1);
            let frame = frame(
                made(shots[k].0),
                &views[k],
                WIDE,
                time - k as f32 * HOLD,
                false,
            );
            let svg =
                crate::canvas::parts_svg::to_svg(&frame.ops, WIDE.0, WIDE.1, colors.canvas, &fonts);
            std::fs::write(folder.join(format!("f{i:04}.svg")), svg).unwrap();
        }
    }
}
