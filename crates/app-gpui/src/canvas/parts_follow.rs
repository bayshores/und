//! Following one request on the new picture (board A2), or walking one
//! feature an agent explained (board B4): the way of each bridge or
//! feature, read from the project once; how each box looks while one is
//! followed; the numbered flags on the stops; the top line; and the
//! reading panel with its sentence and the real code.
//!
//! Like `parts_frame.rs`, everything here is worked out without a window,
//! as drawing commands.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::Path;

use gpui::{point, size, Bounds, FontWeight, Hsla};
use und_core::layout_parts::{BlockRef, GroundSide, PartsScene, SlabRef};
use und_core::request_chain::Leads;
use und_core::requests::{RequestStatus, Requests};
use und_core::view::GraphIndex;

use crate::anim::motion::{bridge_light, key_drop, span, BridgeLight, IDLE_START, LIGHT_TRIP};
use crate::anim::{ease_out_cubic, lerp};
use crate::canvas::draw::key::Faces;
use crate::canvas::draw::shape::Pt;
use crate::canvas::parts_frame::{
    brighten, lay_out, mix, request_words, text_ops, DrawOp, Measure, PartsColors, Piece, Thing,
};

/// Where a stop stands on the picture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StopOn {
    Block(BlockRef),
    /// Its file has a slab, but the function has no block of its own.
    Slab(SlabRef),
    /// Its file is not on the picture.
    Nowhere,
}

/// A note an agent wrote about a stop's function, shown under its code.
#[derive(Clone, Debug, PartialEq)]
pub struct SaidNote {
    pub kind: und_core::explain::NoteKind,
    pub line: u32,
    pub text: String,
}

/// One function on the way of a request, or of a feature.
#[derive(Clone, Debug, PartialEq)]
pub struct WayStop {
    /// The function's node (`GraphIndex::nodes()`).
    pub node: usize,
    /// The function's name, as the code writes it.
    pub name: String,
    /// The file's path in the project.
    pub path: String,
    /// The line where the next thing happens, counted from 1.
    pub line: u32,
    pub leads: Leads,
    /// The side of the ground it stands on, when it stands on one: its
    /// name takes the part's color.
    pub side: Option<GroundSide>,
    pub on: StopOn,
    /// About twelve lines of the file around `line`: (number, text).
    pub code: Vec<(u32, String)>,
    /// The agent's sentence about this stop; `None` on a request's way,
    /// whose sentence is made from the code's own names.
    pub said: Option<String>,
    /// The agent's notes about this stop's function.
    pub notes: Vec<SaidNote>,
}

/// What a way goes through.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WaySource {
    /// The request of one bridge.
    Request(usize),
    /// A feature an agent explained, by key.
    Feature(String),
    /// One command of a command-line tool, by the bridge from its block
    /// into the library.
    Command(usize),
}

/// The way of the request of one bridge, or through one feature.
#[derive(Clone, Debug, PartialEq)]
pub struct Way {
    pub source: WaySource,
    /// "POST /scans", or the feature's name: "uploading a video".
    pub title: String,
    /// `false` when no calls lead from where the web app starts to the
    /// sender: the way begins at the sender.
    pub from_start: bool,
    pub stops: Vec<WayStop>,
    /// The agent that wrote the sentences, for the mark line.
    pub agent: Option<String>,
}

impl Way {
    /// The bridge of a request's way.
    pub fn bridge(&self) -> Option<usize> {
        match self.source {
            WaySource::Request(bridge) | WaySource::Command(bridge) => Some(bridge),
            WaySource::Feature(_) => None,
        }
    }

    /// The key on the last stop that follows the next way of its kind.
    pub fn next_key(&self) -> crate::canvas::parts_frame::ActionKey {
        match self.source {
            WaySource::Command(_) => crate::canvas::parts_frame::ActionKey::NextCommand,
            _ => crate::canvas::parts_frame::ActionKey::NextRequest,
        }
    }
}

/// How many lines of code the panel shows around a stop's line.
const CODE_LINES: u32 = 12;
/// How many of them come before the stop's line.
const CODE_BEFORE: u32 = 9;

/// The lines around `line` of `text`.
fn code_around(text: &str, line: u32) -> Vec<(u32, String)> {
    let lines: Vec<&str> = text.lines().collect();
    let count = lines.len() as u32;
    if count == 0 {
        return Vec::new();
    }
    let mut first = line.saturating_sub(CODE_BEFORE).max(1);
    let last = (first + CODE_LINES - 1).min(count);
    if last + 1 - first < CODE_LINES {
        first = (last + 1).saturating_sub(CODE_LINES).max(1);
    }
    (first..=last)
        .map(|number| {
            let text = lines[number as usize - 1].replace('\t', "    ");
            (number, text.trim_end().to_string())
        })
        .collect()
}

/// Where node `node` of file `file` stands on the picture, and on which
/// side.
fn stop_on(scene: &PartsScene, node: usize, file: usize) -> (StopOn, Option<GroundSide>) {
    let mut slab_found = None;
    for (g, ground) in scene.grounds.iter().enumerate() {
        for (s, slab) in ground.slabs.iter().enumerate() {
            for (b, block) in slab.blocks.iter().enumerate() {
                if block.node == node {
                    let at = BlockRef {
                        ground: g,
                        slab: s,
                        block: b,
                    };
                    return (StopOn::Block(at), Some(ground.side));
                }
            }
            if slab.file == file && slab_found.is_none() {
                // A block that stands for the whole file stands for this
                // function too.
                let whole = slab.blocks.iter().position(|block| block.node == slab.file);
                let on = match whole {
                    Some(b) => StopOn::Block(BlockRef {
                        ground: g,
                        slab: s,
                        block: b,
                    }),
                    None => StopOn::Slab(SlabRef { ground: g, slab: s }),
                };
                slab_found = Some((on, ground.side));
            }
        }
    }
    match slab_found {
        Some((on, side)) => (on, Some(side)),
        None => (StopOn::Nowhere, None),
    }
}

/// The way of each bridge of `scene`, by bridge: `None` when it cannot be
/// followed. `root` is the project's folder, to read the code; without it
/// the stops have no code.
pub fn ways_of(
    index: &GraphIndex,
    scene: &PartsScene,
    requests: &Requests,
    root: Option<&Path>,
) -> Vec<Option<Way>> {
    let texts: RefCell<HashMap<String, Option<String>>> = RefCell::new(HashMap::new());
    let source = |path: &str| -> Option<String> {
        let root = root?;
        texts
            .borrow_mut()
            .entry(path.to_string())
            .or_insert_with(|| std::fs::read_to_string(root.join(path)).ok())
            .clone()
    };
    let start = scene
        .grounds
        .iter()
        .filter(|ground| ground.side == GroundSide::Sends)
        .flat_map(|ground| ground.slabs.iter())
        .flat_map(|slab| {
            slab.blocks
                .iter()
                .filter(move |block| block.node != slab.file)
        })
        .find(|block| block.starts)
        .map(|block| block.node);
    let nodes = index.nodes();
    scene
        .bridges
        .iter()
        .enumerate()
        .map(|(b, bridge)| {
            let request = requests.requests.iter().find(|request| {
                request.status == RequestStatus::Linked
                    && request.from == bridge.from
                    && request
                        .route
                        .as_ref()
                        .is_some_and(|route| route.place == bridge.to)
            })?;
            let chain = index.request_chain(start, request, &source)?;
            let stops = chain
                .stops
                .iter()
                .map(|stop| {
                    let node = &nodes[stop.node];
                    let path = nodes[stop.file]
                        .path
                        .clone()
                        .unwrap_or_else(|| nodes[stop.file].id.clone());
                    let (on, side) = stop_on(scene, stop.node, stop.file);
                    let side = side.or(Some(if stop.leads == Leads::Answers {
                        GroundSide::Answers
                    } else {
                        GroundSide::Sends
                    }));
                    let code = source(&path)
                        .map(|text| code_around(&text, stop.line))
                        .unwrap_or_default();
                    WayStop {
                        node: stop.node,
                        name: node.name.clone(),
                        path,
                        line: stop.line,
                        leads: stop.leads,
                        side,
                        on,
                        code,
                        said: None,
                        notes: Vec::new(),
                    }
                })
                .collect();
            Some(Way {
                source: WaySource::Request(b),
                title: request_words(bridge.method.as_deref(), &bridge.path),
                from_start: chain.from_start,
                stops,
                agent: None,
            })
        })
        .collect()
}

/// The way of each bridge of a command-line tool's `scene`
/// (`build_commands_page` of `commands` and `page`), by bridge: from the
/// command's handler through its calls to the first library function.
/// `signs` are the commands as typed, by slab of the tool's ground.
pub fn command_ways(
    index: &GraphIndex,
    scene: &PartsScene,
    commands: &und_core::commands::Commands,
    page: usize,
    signs: &[String],
    root: Option<&Path>,
) -> Vec<Option<Way>> {
    let texts: RefCell<HashMap<String, Option<String>>> = RefCell::new(HashMap::new());
    let source = |path: &str| -> Option<String> {
        let root = root?;
        texts
            .borrow_mut()
            .entry(path.to_string())
            .or_insert_with(|| std::fs::read_to_string(root.join(path)).ok())
            .clone()
    };
    let nodes = index.nodes();
    let drawn = und_core::layout_commands::drawn_commands(commands, page);
    scene
        .bridges
        .iter()
        .enumerate()
        .map(|(b, bridge)| {
            let slab = bridge.from_slab.slab;
            let command = &commands.commands[*drawn.get(slab)?];
            let last = command.chain.len().checked_sub(1)?;
            let stops = command
                .chain
                .iter()
                .enumerate()
                .map(|(n, place)| {
                    let node = place.function.unwrap_or(place.file);
                    let path = nodes[place.file]
                        .path
                        .clone()
                        .unwrap_or_else(|| nodes[place.file].id.clone());
                    let leads = match n {
                        _ if n == last => Leads::Answers,
                        _ if n + 1 == last => Leads::Sends,
                        _ => Leads::Calls,
                    };
                    let (on, side) = stop_on(scene, node, place.file);
                    // A function off the picture takes the color of the
                    // side it belongs to: the library's for the last one.
                    let side = side.or(Some(if n == last {
                        GroundSide::Answers
                    } else {
                        GroundSide::Sends
                    }));
                    let code = source(&path)
                        .map(|text| code_around(&text, place.line))
                        .unwrap_or_default();
                    WayStop {
                        node,
                        name: nodes[node].name.clone(),
                        path,
                        line: place.line,
                        leads,
                        side,
                        on,
                        code,
                        said: None,
                        notes: Vec::new(),
                    }
                })
                .collect();
            Some(Way {
                source: WaySource::Command(b),
                title: signs
                    .get(slab)
                    .cloned()
                    .unwrap_or_else(|| command.name.clone()),
                from_start: true,
                stops,
                agent: None,
            })
        })
        .collect()
}

/// The way through each feature of `explained`, by feature, on `scene`
/// (the picture by feature, or any other): the agent's stops with its
/// sentences and notes. A stop whose file changed since the agent read it
/// is left out, as its line may be wrong; a feature with no stop left is
/// walked through its blocks in order, each with the feature's sentence.
pub fn walks_of(
    index: &GraphIndex,
    scene: &PartsScene,
    explained: &und_core::explain::Explained,
    root: Option<&Path>,
) -> Vec<Way> {
    let texts: RefCell<HashMap<String, Option<String>>> = RefCell::new(HashMap::new());
    let source = |path: &str| -> Option<String> {
        let root = root?;
        texts
            .borrow_mut()
            .entry(path.to_string())
            .or_insert_with(|| std::fs::read_to_string(root.join(path)).ok())
            .clone()
    };
    let nodes = index.nodes();
    let file_of = |id: &str| id.split('#').next().unwrap_or(id).to_string();
    let stop_at = |node: usize, line: u32, said: String, notes: Vec<SaidNote>| {
        let file = index.file_of(node).unwrap_or(node);
        let path = nodes[file]
            .path
            .clone()
            .unwrap_or_else(|| nodes[file].id.clone());
        let (on, side) = stop_on(scene, node, file);
        let code = source(&path)
            .map(|text| code_around(&text, line))
            .unwrap_or_default();
        WayStop {
            node,
            name: nodes[node].name.clone(),
            path,
            line,
            leads: if side == Some(GroundSide::Answers) {
                Leads::Answers
            } else {
                Leads::Calls
            },
            side,
            on,
            code,
            said: Some(said),
            notes,
        }
    };
    explained
        .features
        .iter()
        .map(|feature| {
            let fresh = |id: &str| !feature.stale_files.contains(&file_of(id));
            let notes_at = |id: &str| -> Vec<SaidNote> {
                feature
                    .body
                    .notes
                    .iter()
                    .filter(|note| note.at == id && fresh(&note.at))
                    .map(|note| SaidNote {
                        kind: note.kind,
                        line: note.line,
                        text: note.text.clone(),
                    })
                    .collect()
            };
            let mut stops: Vec<WayStop> = feature
                .body
                .way
                .iter()
                .filter(|stop| fresh(&stop.at))
                .filter_map(|stop| {
                    let node = index.node_index(&stop.at)?;
                    Some(stop_at(
                        node,
                        stop.line,
                        stop.text.clone(),
                        notes_at(&stop.at),
                    ))
                })
                .collect();
            if stops.is_empty() {
                // Its blocks in the order of the agent's functions.
                stops = feature
                    .body
                    .functions
                    .iter()
                    .filter_map(|id| {
                        let node = index.node_index(id)?;
                        let line = nodes[node].start_line.unwrap_or(1);
                        Some(stop_at(node, line, feature.about.clone(), notes_at(id)))
                    })
                    .filter(|stop| stop.on != StopOn::Nowhere)
                    .collect();
            }
            Way {
                source: WaySource::Feature(feature.key.clone()),
                title: feature.name.to_lowercase(),
                from_start: true,
                stops,
                agent: Some(feature.agent.clone()),
            }
        })
        .collect()
}

/// "upload a video" from "uploading a video": the feature's name as what
/// a person does. An -ing word after "and" or "or" turns too: "open and
/// save a store". `None` when the name does not start with an -ing word.
pub fn doing(name: &str) -> Option<String> {
    let name = name.trim().to_lowercase();
    let mut words = name.split(' ');
    let mut said = vec![verb_of(words.next()?)?];
    let mut joined = false;
    for word in words {
        said.push(match verb_of(word) {
            Some(verb) if joined => verb,
            _ => word.to_string(),
        });
        joined = word == "and" || word == "or";
    }
    Some(said.join(" "))
}

/// "save" from "saving", or `None` for a word that does not end in -ing.
fn verb_of(word: &str) -> Option<String> {
    let stem = word.strip_suffix("ing").filter(|stem| stem.len() >= 2)?;
    let bytes = stem.as_bytes();
    let n = bytes.len();
    let vowel = |c: u8| b"aeiou".contains(&c);
    let last = bytes[n - 1];
    Some(
        if n >= 3 && last == bytes[n - 2] && !b"lsz".contains(&last) {
            // "running" -> "run", "stopping" -> "stop".
            stem[..n - 1].to_string()
        } else if b"vc".contains(&last) || stem.ends_with("us") {
            // "saving" -> "save", "placing" -> "place", "using" -> "use".
            format!("{stem}e")
        } else if n >= 3
            && !vowel(last)
            && vowel(bytes[n - 2])
            && !vowel(bytes[n - 3])
            && !b"wxyrn".contains(&last)
            && !stem.ends_with("it")
        {
            // "making" -> "make", "deleting" -> "delete"; "upload", "open",
            // "edit" keep their ending.
            format!("{stem}e")
        } else {
            stem.to_string()
        },
    )
}

/// The request being followed, at one moment.
#[derive(Clone, Copy, Debug)]
pub struct Following<'a> {
    pub way: &'a Way,
    /// The stop the reader is at.
    pub stop: usize,
    /// Seconds since the reader came to it.
    pub since: f32,
    /// The stop the reader came from, for the motion of the step.
    pub came_from: Option<usize>,
}

/// How a box looks while a request is followed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Look {
    /// Not on the way.
    Dim,
    /// A stop already passed.
    Done,
    /// The stop the reader is at.
    Now,
    /// A stop still ahead.
    Later,
    /// The bridge of the request.
    Lit,
}

/// The look of stop number `stop` when the reader is at `at`.
fn stop_look(stop: usize, at: usize) -> Look {
    match stop.cmp(&at) {
        std::cmp::Ordering::Less => Look::Done,
        std::cmp::Ordering::Equal => Look::Now,
        std::cmp::Ordering::Greater => Look::Later,
    }
}

impl Following<'_> {
    /// The stops that stand on `on`, by number.
    fn stops_on(&self, on: StopOn) -> impl Iterator<Item = usize> + '_ {
        self.way
            .stops
            .iter()
            .enumerate()
            .filter(move |(_, stop)| stop.on == on)
            .map(|(number, _)| number)
    }

    /// The look of the stops on `on` when the reader is at `at`: the one
    /// the reader is at wins, then one passed, then one ahead.
    fn look_at(&self, on: StopOn, at: usize) -> Look {
        let looks: Vec<Look> = self.stops_on(on).map(|stop| stop_look(stop, at)).collect();
        if looks.is_empty() {
            Look::Dim
        } else if looks.contains(&Look::Now) {
            Look::Now
        } else if looks.contains(&Look::Done) {
            Look::Done
        } else {
            Look::Later
        }
    }

    pub fn block_look(&self, at: BlockRef) -> Look {
        self.look_at(StopOn::Block(at), self.stop)
    }

    /// A request's bridge is lit; on a feature's way, a bridge between two
    /// of its stops is.
    pub fn bridge_look(&self, bridge: usize) -> Look {
        if self.way.bridge() == Some(bridge) {
            Look::Lit
        } else {
            Look::Dim
        }
    }

    /// `bridge_look`, knowing the scene: on a feature's way, a bridge from
    /// one of its stops to another is lit.
    pub fn bridge_look_on(&self, scene: &PartsScene, bridge: usize) -> Look {
        match (&self.way.source, scene.bridges.get(bridge)) {
            (WaySource::Feature(_), Some(b)) => {
                let on_way = |on: StopOn| self.way.stops.iter().any(|stop| stop.on == on);
                let from = b.from_block.is_some_and(|at| on_way(StopOn::Block(at)));
                if from && on_way(StopOn::Block(b.to_block)) {
                    Look::Lit
                } else {
                    Look::Dim
                }
            }
            _ => self.bridge_look(bridge),
        }
    }

    /// How far the step to this stop has gone, 0 to 1 (160 ms).
    pub fn step_done(&self, reduce_motion: bool) -> f32 {
        if reduce_motion || self.came_from.is_none() {
            1.0
        } else {
            ease_out_cubic(span(self.since, 0.0, STEP_LEN))
        }
    }

    /// The faces of a box on `on` with its usual faces `base`: the look of
    /// the step before eases into the look now.
    pub fn faces(
        &self,
        on: StopOn,
        base: Faces,
        colors: &PartsColors,
        reduce_motion: bool,
    ) -> (Faces, Look) {
        let now = self.look_at(on, self.stop);
        let faces_now = faces_for(now, base, colors);
        match self.came_from {
            Some(before) if !reduce_motion => {
                let then = self.look_at(on, before);
                let k = self.step_done(reduce_motion);
                (blend(faces_for(then, base, colors), faces_now, k), now)
            }
            _ => (faces_now, now),
        }
    }

    /// The light that runs along the bridge once when the step crosses
    /// it, from the stop that sends to the one that answers.
    pub fn crossing_light(&self, reduce_motion: bool) -> Option<BridgeLight> {
        self.way.bridge()?;
        let before = self.came_from?;
        let crossed = self.way.stops.get(before)?.leads == Leads::Sends
            && self.way.stops.get(self.stop)?.leads == Leads::Answers;
        if !crossed || reduce_motion || self.since >= LIGHT_TRIP {
            return None;
        }
        bridge_light(IDLE_START + self.since, 0, reduce_motion)
    }

    pub fn at_last(&self) -> bool {
        self.stop + 1 >= self.way.stops.len()
    }
}

/// A step takes this long: the flag drops, the lit state and the panel
/// cross-fade.
pub const STEP_LEN: f32 = 0.16;

/// The faces of a box with look `look` and usual faces `base`.
pub fn faces_for(look: Look, base: Faces, colors: &PartsColors) -> Faces {
    match look {
        Look::Dim => Faces {
            top: mix(colors.canvas, base.top, 0.18),
            left: mix(colors.canvas, base.left, 0.14),
            right: mix(colors.canvas, base.right, 0.1),
            edge: colors.white.opacity(0.1),
        },
        Look::Done => brighten(base, 0.32),
        Look::Now => brighten(base, 0.78),
        Look::Later => base,
        Look::Lit => brighten(base, 0.5),
    }
}

fn blend(a: Faces, b: Faces, k: f32) -> Faces {
    Faces {
        top: mix(a.top, b.top, k),
        left: mix(a.left, b.left, k),
        right: mix(a.right, b.right, k),
        edge: mix(a.edge, b.edge, k),
    }
}

/// The color of a name on a box with look `look`.
pub fn name_color(look: Look, colors: &PartsColors) -> Hsla {
    match look {
        Look::Dim => colors.text_quiet.opacity(0.4),
        Look::Done | Look::Now | Look::Lit => colors.canvas,
        Look::Later => colors.text,
    }
}

/// `true` when the first stop's name says it answers a click or a form:
/// `onClick`, `handleSubmit`.
fn answers_a_click(name: &str) -> bool {
    let after = |prefix: &str| {
        name.strip_prefix(prefix)
            .and_then(|rest| rest.chars().next())
            .is_some_and(char::is_uppercase)
    };
    let lower = name.to_lowercase();
    after("on") || after("handle") || lower.contains("click") || lower.contains("submit")
}

const LINE_SIZE: f32 = 26.0;

/// The top line while following: "following POST /scans from the click
/// to the server", or from the first function when no click is known;
/// on a command, "what happens when you run und scan".
pub(crate) fn top_line_pieces(following: &Following, colors: &PartsColors) -> Vec<Piece> {
    let way = following.way;
    if let WaySource::Command(_) = way.source {
        return vec![
            Piece::plain("what happens when you run", colors.text, LINE_SIZE).bold(),
            Piece::plain(&way.title, colors.bridge_word, LINE_SIZE)
                .bold()
                .mono()
                .whole(),
        ];
    }
    if let WaySource::Feature(_) = way.source {
        // "what happens when you upload a video", or the feature's name.
        return match doing(&way.title) {
            Some(doing) => vec![Piece::plain(
                &format!("what happens when you {doing}"),
                colors.text,
                LINE_SIZE,
            )
            .bold()],
            None => vec![Piece::plain(&way.title, colors.text, LINE_SIZE).bold()],
        };
    }
    let first = way.stops.first();
    let mut pieces = vec![
        Piece::plain("following", colors.text, LINE_SIZE).bold(),
        Piece::plain(&way.title, colors.bridge_word, LINE_SIZE)
            .bold()
            .whole(),
    ];
    match first {
        Some(first) if answers_a_click(&first.name) => {
            pieces.push(Piece::plain("from the click to the", colors.text, LINE_SIZE).bold());
        }
        Some(first) => {
            pieces.push(Piece::plain("from", colors.text, LINE_SIZE).bold());
            pieces.push(
                Piece::plain(&first.name, side_color(first.side, colors), LINE_SIZE)
                    .bold()
                    .mono(),
            );
            pieces.push(Piece::plain("to the", colors.text, LINE_SIZE).bold());
        }
        None => pieces.push(Piece::plain("to the", colors.text, LINE_SIZE).bold()),
    }
    pieces.push(Piece::plain("server", colors.server, LINE_SIZE).bold());
    pieces
}

/// How far a flag's disc stands above its roof, and its size.
const FLAG_POLE: f32 = 20.0;
const FLAG_RADIUS: f32 = 10.0;
const FLAG_NUMBER_SIZE: f32 = 11.5;

/// A numbered flag standing on `roof` (the middle of a stop's roof on
/// screen). Stops passed are filled green, the stop now white, stops
/// ahead only outlined.
pub fn flag_ops(
    ops: &mut Vec<DrawOp>,
    following: &Following,
    stop: usize,
    roof: Pt,
    colors: &PartsColors,
    measure: &dyn Measure,
    reduce_motion: bool,
) {
    let look = stop_look(stop, following.stop);
    // The flag of the stop now drops in on each step.
    let (opacity, drop) = if look == Look::Now && following.came_from.is_some() {
        let arrival = key_drop(KEY_DROP_FROM + following.since, 0, reduce_motion);
        (arrival.opacity, arrival.drop_px)
    } else {
        (1.0, 0.0)
    };
    let what = Thing::Flag(stop);
    let center = point(roof.x, roof.y - FLAG_POLE - FLAG_RADIUS - drop);
    ops.push(DrawOp::Line {
        from: point(roof.x, roof.y - drop),
        to: point(center.x, center.y + FLAG_RADIUS),
        width: 1.0,
        color: colors.text.opacity(0.6 * opacity),
        what,
    });
    let (fill, number) = match look {
        Look::Done => (Some(colors.success), colors.canvas),
        Look::Now => (Some(colors.white), colors.canvas),
        _ => (Some(colors.canvas.opacity(0.85)), colors.text),
    };
    if let Some(fill) = fill {
        ops.push(DrawOp::Ellipse {
            center,
            rx: FLAG_RADIUS,
            ry: FLAG_RADIUS,
            color: fill.opacity(opacity),
            what,
        });
    }
    if !matches!(look, Look::Done | Look::Now) {
        let ring = crate::canvas::parts_paint::ellipse_points(center, FLAG_RADIUS, FLAG_RADIUS);
        ops.push(DrawOp::Ring {
            points: ring,
            width: 1.2,
            color: colors.text.opacity(0.8 * opacity),
            what,
        });
    }
    let label = (stop + 1).to_string();
    let width = measure.width(&label, FLAG_NUMBER_SIZE, FontWeight::BOLD, false);
    ops.push(DrawOp::Text {
        text: label,
        at: point(center.x - width / 2.0, center.y - 9.0),
        size: FLAG_NUMBER_SIZE,
        line_height: 18.0,
        color: number.opacity(opacity),
        weight: FontWeight::BOLD,
        mono: false,
        halo: None,
        what,
    });
}

/// The check flag on a feature the agent is done with (board B2): the
/// flag of a stop passed, with a check mark instead of a number.
pub fn check_flag_ops(ops: &mut Vec<DrawOp>, roof: Pt, ground: usize, colors: &PartsColors) {
    let what = Thing::Check(ground);
    let center = point(roof.x, roof.y - FLAG_POLE - FLAG_RADIUS);
    ops.push(DrawOp::Line {
        from: roof,
        to: point(center.x, center.y + FLAG_RADIUS),
        width: 1.0,
        color: colors.text.opacity(0.6),
        what,
    });
    ops.push(DrawOp::Ellipse {
        center,
        rx: FLAG_RADIUS,
        ry: FLAG_RADIUS,
        color: colors.success,
        what,
    });
    let tick = [
        point(center.x - 4.5, center.y + 0.5),
        point(center.x - 1.5, center.y + 3.5),
        point(center.x + 4.5, center.y - 3.5),
    ];
    for pair in tick.windows(2) {
        ops.push(DrawOp::Line {
            from: pair[0],
            to: pair[1],
            width: 2.0,
            color: colors.canvas,
            what,
        });
    }
}

/// `motion::key_drop` starts its drop at this time: a flag's drop is that
/// of the first key, started when the step is.
const KEY_DROP_FROM: f32 = 4.1;

// ---------------------------------------------------------------------------
// The reading panel
// ---------------------------------------------------------------------------

/// The numbers of the panel, from board A2: its inner width is that of
/// the app's panels (`views::frame::PANEL_WIDTH`).
const PANEL_PAD: f32 = 29.0;
const PANEL_TOP: f32 = 34.0;
const SENTENCE_SIZE: f32 = 24.0;
const SENTENCE_HEIGHT: f32 = 32.0;
const PLACE_SIZE: f32 = 14.0;
const PLACE_GAP: f32 = 46.0;
const CODE_GAP: f32 = 33.0;
const CODE_SIZE: f32 = 13.5;
const CODE_ROW: f32 = 22.0;
const CODE_ITEM_GAP: f32 = 6.0;
/// The mark line under the agent's sentence, and the notes under the code.
const MARK_GAP: f32 = 8.0;
const MARK_SIZE: f32 = 16.0;
const MARK_ROW: f32 = 22.0;
const NOTES_GAP: f32 = 16.0;
const NOTE_SIZE: f32 = 15.0;
const NOTE_ROW: f32 = 22.0;
/// The right edge of the line numbers, and the left edge of the code.
const NUMBER_RIGHT: f32 = 48.0;
const CODE_LEFT: f32 = 65.0;

/// The color of a name on `side`; the text color off any ground.
fn side_color(side: Option<GroundSide>, colors: &PartsColors) -> Hsla {
    side.map_or(colors.text, |side| colors.part_color(side))
}

/// A code name in a sentence: the code font, in its part's color.
fn name_piece(name: &str, side: Option<GroundSide>, colors: &PartsColors) -> Piece {
    Piece::plain(name, side_color(side, colors), SENTENCE_SIZE)
        .bold()
        .mono()
        .whole()
}

fn words_piece(text: &str, colors: &PartsColors) -> Piece {
    Piece::plain(text, colors.text, SENTENCE_SIZE).bold()
}

/// The sentence of stop `number` of `way`, made from the code's own names.
pub(crate) fn sentence(way: &Way, number: usize, colors: &PartsColors) -> Vec<Piece> {
    let Some(stop) = way.stops.get(number) else {
        return Vec::new();
    };
    if let Some(said) = &stop.said {
        return said_pieces(said, way, colors);
    }
    if let WaySource::Command(_) = way.source {
        return command_sentence(way, number, colors);
    }
    let this = name_piece(&stop.name, stop.side, colors);
    let request = || {
        Piece::plain("request", colors.bridge_word, SENTENCE_SIZE)
            .bold()
            .whole()
    };
    let asked = || {
        Piece::plain(&way.title, colors.bridge_word, SENTENCE_SIZE)
            .bold()
            .whole()
    };
    let next = way.stops.get(number + 1);
    let before = number.checked_sub(1).and_then(|n| way.stops.get(n));
    match stop.leads {
        Leads::Calls => match next {
            Some(next) => vec![
                this,
                words_piece("calls", colors),
                name_piece(&next.name, next.side, colors),
            ],
            None => vec![this],
        },
        Leads::Hands => vec![this, words_piece("writes the", colors), request(), asked()],
        Leads::Sends => match before {
            Some(before) if before.leads == Leads::Hands => vec![
                name_piece(&before.name, before.side, colors),
                words_piece("hands the", colors),
                request(),
                words_piece("to", colors),
                this,
                words_piece(", which sends it", colors),
            ],
            _ => vec![
                this,
                words_piece("sends", colors),
                asked(),
                words_piece("to the server", colors),
            ],
        },
        Leads::Answers => vec![
            words_piece("this is where the server answers", colors),
            asked(),
            words_piece(", in", colors),
            this,
        ],
    }
}

/// The sentence of stop `number` of a command's way, in the command's
/// own words: "this is where und scan starts, in run_scan, which calls
/// work", "work calls open_map in the library", "this is where und scan
/// reaches the library, in open_map".
fn command_sentence(way: &Way, number: usize, colors: &PartsColors) -> Vec<Piece> {
    let Some(stop) = way.stops.get(number) else {
        return Vec::new();
    };
    let this = name_piece(&stop.name, stop.side, colors);
    let command = || {
        Piece::plain(&way.title, colors.bridge_word, SENTENCE_SIZE)
            .bold()
            .mono()
            .whole()
    };
    let library = || {
        Piece::plain("library", colors.server, SENTENCE_SIZE)
            .bold()
            .whole()
    };
    let next = way.stops.get(number + 1);
    let last = number + 1 == way.stops.len();
    let mut pieces = Vec::new();
    if number == 0 {
        pieces.extend([words_piece("this is where", colors), command()]);
        pieces.push(words_piece(
            if last {
                "starts and reaches the"
            } else {
                "starts, in"
            },
            colors,
        ));
        if last {
            pieces.extend([library(), words_piece(", in", colors)]);
        }
        pieces.push(this);
        if let Some(next) = next {
            pieces.extend([
                words_piece(", which calls", colors),
                name_piece(&next.name, next.side, colors),
            ]);
            if number + 2 == way.stops.len() {
                pieces.extend([words_piece("in the", colors), library()]);
            }
        }
        return pieces;
    }
    match next {
        _ if last => vec![
            words_piece("this is where", colors),
            command(),
            words_piece("reaches the", colors),
            library(),
            words_piece(", in", colors),
            this,
        ],
        Some(next) => {
            let mut pieces = vec![
                this,
                words_piece("calls", colors),
                name_piece(&next.name, next.side, colors),
            ];
            if number + 2 == way.stops.len() {
                pieces.extend([words_piece("in the", colors), library()]);
            }
            pieces
        }
        None => vec![this],
    }
}

/// The agent's sentence about a stop: the names of the way's functions
/// in the code font and their part's color, "web app" and "server" in
/// theirs.
fn said_pieces(said: &str, way: &Way, colors: &PartsColors) -> Vec<Piece> {
    let mut pieces = Vec::new();
    let mut plain = String::new();
    let flush = |plain: &mut String, pieces: &mut Vec<Piece>| {
        if !plain.trim().is_empty() {
            pieces.push(words_piece(plain.trim(), colors));
        }
        plain.clear();
    };
    for word in said.split_whitespace() {
        let bare = word.trim_end_matches([',', '.', ';', ':', '!', '?']);
        let rest = &word[bare.len()..];
        let named = way
            .stops
            .iter()
            .find(|stop| stop.name == bare)
            .map(|stop| name_piece(bare, stop.side, colors));
        let named = named.or_else(|| match bare {
            "server" => Some(
                Piece::plain(bare, colors.server, SENTENCE_SIZE)
                    .bold()
                    .whole(),
            ),
            _ => None,
        });
        match named {
            Some(piece) => {
                flush(&mut plain, &mut pieces);
                pieces.push(piece);
                if !rest.is_empty() {
                    pieces.push(words_piece(rest, colors));
                }
            }
            None => {
                plain.push_str(word);
                plain.push(' ');
            }
        }
    }
    flush(&mut plain, &mut pieces);
    pieces
}

/// What the panel shows at one moment.
pub struct PanelInput<'a> {
    pub following: Following<'a>,
    pub colors: &'a PartsColors,
    /// The panel's inner width and height.
    pub size: (f32, f32),
    pub reduce_motion: bool,
}

/// Where a stop's code puts its lit line, for the tests.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PanelOut {
    /// The band behind the stop's line, in the panel.
    pub band: Option<Bounds<f32>>,
}

/// Breaks a line of code into rows that fit `width`: at a space when one
/// is near the end, else anywhere.
fn code_rows(text: &str, width: f32, char_width: f32) -> Vec<String> {
    let most = ((width / char_width.max(1.0)).floor() as usize).max(8);
    let chars: Vec<char> = text.chars().collect();
    let mut rows = Vec::new();
    let mut start = 0;
    while chars.len() - start > most {
        let window = &chars[start..start + most];
        let cut = window
            .iter()
            .rposition(|&ch| ch == ' ')
            .filter(|&at| at > most / 2)
            .map_or(most, |at| at + 1);
        rows.push(chars[start..start + cut].iter().collect());
        start += cut;
    }
    rows.push(chars[start..].iter().collect());
    rows
}

/// The panel's content for one stop, with its own alpha.
fn stop_panel_ops(
    ops: &mut Vec<DrawOp>,
    way: &Way,
    number: usize,
    alpha: f32,
    colors: &PartsColors,
    room: (f32, f32),
    measure: &dyn Measure,
) -> Option<Bounds<f32>> {
    if alpha <= 0.0 {
        return None;
    }
    let stop = way.stops.get(number)?;
    let pieces = sentence(way, number, colors);
    let laid = lay_out(&pieces, room.0 - 2.0 * PANEL_PAD, SENTENCE_HEIGHT, measure);
    text_ops(
        ops,
        &laid,
        &pieces,
        point(PANEL_PAD, PANEL_TOP),
        |_| (alpha, 0.0),
        Thing::PanelSentence,
    );
    let mut sentence_bottom = PANEL_TOP + laid.size().1;
    // The agent's words carry the mark that says who wrote them.
    if let (Some(agent), Some(_)) = (&way.agent, &stop.said) {
        ops.push(DrawOp::Text {
            text: format!("{agent} wrote this"),
            at: point(PANEL_PAD, sentence_bottom + MARK_GAP),
            size: MARK_SIZE,
            line_height: MARK_ROW,
            color: colors.accent.opacity(alpha),
            weight: FontWeight::NORMAL,
            mono: false,
            halo: None,
            what: Thing::Mark,
        });
        sentence_bottom += MARK_GAP + MARK_ROW;
    }
    let place_top = sentence_bottom + PLACE_GAP - SENTENCE_HEIGHT / 2.0;
    ops.push(DrawOp::Text {
        text: stop.path.clone(),
        at: point(PANEL_PAD, place_top),
        size: PLACE_SIZE,
        line_height: 20.0,
        color: colors.accent.opacity(alpha),
        weight: FontWeight::NORMAL,
        mono: true,
        halo: None,
        what: Thing::PanelPlace,
    });
    let char_width = measure.width("M", CODE_SIZE, FontWeight::NORMAL, true);
    let code_width = room.0 - CODE_LEFT - PANEL_PAD * 0.7;
    let mut y = place_top + CODE_GAP;
    let mut band = None;
    for (line, text) in &stop.code {
        let rows = code_rows(text, code_width, char_width);
        let height = rows.len() as f32 * CODE_ROW;
        if y + height > room.1 - 12.0 {
            break;
        }
        let lit = *line == stop.line;
        if lit {
            let bounds = Bounds {
                origin: point(0.0, y - CODE_ITEM_GAP / 2.0 - 2.0),
                size: size(room.0, height + CODE_ITEM_GAP + 4.0),
            };
            ops.push(DrawOp::Rect {
                bounds,
                radius: 0.0,
                fill: colors.accent.opacity(0.13 * alpha),
                border: None,
                what: Thing::PanelBand,
            });
            band = Some(bounds);
        }
        let number = line.to_string();
        let width = measure.width(&number, CODE_SIZE, FontWeight::NORMAL, true);
        ops.push(DrawOp::Text {
            text: number,
            at: point(NUMBER_RIGHT - width, y),
            size: CODE_SIZE,
            line_height: CODE_ROW,
            color: if lit {
                colors.text
            } else {
                colors.text_quiet.opacity(0.6)
            }
            .opacity(alpha),
            weight: FontWeight::NORMAL,
            mono: true,
            halo: None,
            what: Thing::PanelCode,
        });
        for (k, row) in rows.iter().enumerate() {
            if row.trim().is_empty() {
                continue;
            }
            ops.push(DrawOp::Text {
                text: row.clone(),
                at: point(CODE_LEFT, y + k as f32 * CODE_ROW),
                size: CODE_SIZE,
                line_height: CODE_ROW,
                color: if lit { colors.text } else { colors.text_quiet }.opacity(alpha),
                weight: FontWeight::NORMAL,
                mono: true,
                halo: None,
                what: Thing::PanelCode,
            });
        }
        y += height + CODE_ITEM_GAP;
    }
    // Under the code, the agent's notes on this stop: a warning in the red
    // of an agent's claim (gold is for what und read from the code), a fact
    // in the quiet color, names of code in the code font.
    y += NOTES_GAP;
    for note in &stop.notes {
        let color = match note.kind {
            und_core::explain::NoteKind::Warning => colors.claim,
            und_core::explain::NoteKind::Fact => colors.text_quiet,
        };
        let pieces = note_pieces(&note.text, way, color);
        let laid = lay_out(&pieces, room.0 - 2.0 * PANEL_PAD, NOTE_ROW, measure);
        if y + laid.size().1 > room.1 - 8.0 {
            break;
        }
        text_ops(
            ops,
            &laid,
            &pieces,
            point(PANEL_PAD, y),
            |_| (alpha, 0.0),
            Thing::PanelNote,
        );
        y += laid.size().1 + CODE_ITEM_GAP * 2.0;
    }
    band
}

/// A note's words: the names of the way's functions, and words written
/// in capitals like `SCANS`, in the code font.
fn note_pieces(text: &str, way: &Way, color: Hsla) -> Vec<Piece> {
    text.split_whitespace()
        .map(|word| {
            let bare = word.trim_end_matches([',', '.', ';', ':', '!', '?']);
            let code = way.stops.iter().any(|stop| stop.name == bare)
                || (bare.len() > 1 && bare.chars().all(|c| c.is_ascii_uppercase() || c == '_'));
            let piece = Piece::plain(word, color, NOTE_SIZE);
            if code {
                piece.mono()
            } else {
                piece
            }
        })
        .collect()
}

/// The reading panel: one sentence, the file's place, and the real code
/// with the stop's line lit. On a step the old stop's content fades out
/// as the new one fades in.
pub fn build_panel(input: &PanelInput, measure: &dyn Measure) -> (Vec<DrawOp>, PanelOut) {
    let PanelInput {
        following,
        colors,
        size: room,
        reduce_motion,
    } = *input;
    let mut ops = Vec::new();
    let k = following.step_done(reduce_motion);
    if let Some(before) = following.came_from.filter(|_| k < 1.0) {
        stop_panel_ops(
            &mut ops,
            following.way,
            before,
            1.0 - k,
            colors,
            room,
            measure,
        );
    }
    let band = stop_panel_ops(
        &mut ops,
        following.way,
        following.stop,
        k,
        colors,
        room,
        measure,
    );
    (ops, PanelOut { band })
}

/// The picture's width while it glides between the room it had and the
/// room it has: `from` toward `to`, `k` of the way.
pub fn glide_width(from: f32, to: f32, k: f32) -> f32 {
    lerp(from, to, ease_out_cubic(k.clamp(0.0, 1.0)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_code_around_a_line_keeps_twelve_lines_inside_the_file() {
        let text: String = (1..=30).map(|n| format!("line {n}\n")).collect();
        let around = code_around(&text, 10);
        assert_eq!(around.first().map(|l| l.0), Some(1));
        assert_eq!(around.len(), 12);
        let late = code_around(&text, 29);
        assert_eq!(late.last().map(|l| l.0), Some(30));
        assert_eq!(late.len(), 12);
        assert!(code_around("one\ntwo\n", 1).len() == 2);
    }

    #[test]
    fn long_code_lines_break_at_a_space_near_the_end() {
        let rows = code_rows(
            "const answer = await fetch(path, { method: 'POST' });",
            200.0,
            8.0,
        );
        assert!(rows.len() > 1);
        assert!(rows.iter().all(|row| row.chars().count() <= 25));
        assert_eq!(
            rows.concat(),
            "const answer = await fetch(path, { method: 'POST' });"
        );
    }

    #[test]
    fn a_feature_name_becomes_what_a_person_does() {
        for (name, said) in [
            ("uploading a video", Some("upload a video")),
            ("Looking at past scans", Some("look at past scans")),
            (
                "keeping scans on the server",
                Some("keep scans on the server"),
            ),
            ("deleting a scan", Some("delete a scan")),
            ("making a note", Some("make a note")),
            ("saving notes", Some("save notes")),
            ("running tests", Some("run tests")),
            ("editing a tag", Some("edit a tag")),
            ("opening a file", Some("open a file")),
            ("listing users", Some("list users")),
            ("opening and saving a store", Some("open and save a store")),
            ("printing a circle", Some("print a circle")),
            ("sorting and listing things", Some("sort and list things")),
            ("past scans", None),
        ] {
            assert_eq!(doing(name).as_deref(), said, "{name}");
        }
    }

    #[test]
    fn a_click_is_named_only_when_the_code_says_so() {
        assert!(answers_a_click("onClick"));
        assert!(answers_a_click("handleSubmit"));
        assert!(answers_a_click("saveOnClick"));
        assert!(!answers_a_click("start"));
        assert!(!answers_a_click("once"));
    }
}
