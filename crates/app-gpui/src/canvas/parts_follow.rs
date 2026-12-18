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
use und_core::impact::{ChangeStatus, ChangedPart, DiffLineKind};
use und_core::layout_parts::{BlockRef, GroundSide, PartsScene, SlabRef};
use und_core::request_chain::Leads;
use und_core::requests::{RequestStatus, Requests};
use und_core::view::GraphIndex;

use crate::anim::motion::{bridge_light, key_drop, span, BridgeLight, IDLE_START, LIGHT_TRIP};
use crate::anim::{ease_out_cubic, lerp};
use crate::canvas::draw::shape::Pt;
use crate::canvas::draw::Faces;
use crate::canvas::parts_frame::{
    brighten, mix, request_words, DrawOp, Measure, PartsColors, Piece, Thing,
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

/// Diff summary for a change walk stop (`WaySource::Change`), used to build
/// und's own plain sentence when no agent sentence (`said`) is provided.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ChangeStopInfo {
    /// `true` when this hunk touches a function (`stop.name` is the function
    /// name); `false` for file-level edits or deleted files.
    pub has_function: bool,
    pub status: ChangeStatus,
    pub added_lines: u32,
    pub deleted_lines: u32,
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
    /// The line where the next thing happens (or the first line of a lesson
    /// part), counted from 1.
    pub line: u32,
    /// The last line of the stop's range, counted from 1 (`line` for a
    /// single-line stop).
    pub last: u32,
    pub leads: Leads,
    /// The side of the ground it stands on, when it stands on one: its
    /// name takes the part's color.
    pub side: Option<GroundSide>,
    pub on: StopOn,
    /// About twelve lines of the file around `line`: (number, text).
    pub code: Vec<(u32, String)>,
    /// Per-line diff kind for a change walk stop (parallel to `code`; empty
    /// for non-change stops).
    pub diff_kinds: Vec<DiffLineKind>,
    /// Diff summary for a change walk stop (`WaySource::Change`).
    pub change: Option<ChangeStopInfo>,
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
    /// A file's stored lesson, by file path.
    Lesson(String),
    /// A git diff walked hunk by hunk.
    Change,
}

/// One conceptual stage of a layered feature walkthrough (`How it works`),
/// mapped onto its stop range inside `Way::stops`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WalkStage {
    pub title: String,
    pub summary: String,
    pub functions: Vec<String>,
    /// Inclusive `(first_stop, last_stop)` indices into `Way::stops`.
    pub stop_range: (usize, usize),
}

/// The way of the request of one bridge, or through one feature.
#[derive(Clone, Debug, PartialEq)]
pub struct Way {
    pub source: WaySource,
    /// "POST /scans", or the feature's name: "uploading a video".
    pub title: String,
    /// Plain lowercase `feature.about` sentence explaining what this feature does.
    pub about: Option<String>,
    /// `false` when no calls lead from where the web app starts to the
    /// sender: the way begins at the sender.
    pub from_start: bool,
    pub stops: Vec<WayStop>,
    /// Layered conceptual stages (`feature.effective_stages()`), empty for non-feature ways.
    pub stages: Vec<WalkStage>,
    /// The agent that wrote the sentences, for the mark line.
    pub agent: Option<String>,
}

impl Way {
    /// Returns `(stage_index, stage)` owning `stop`, if layered stages exist.
    pub fn stage_for_stop(&self, stop: usize) -> Option<(usize, &WalkStage)> {
        if self.stages.is_empty() {
            return None;
        }
        if let Some(found) = self
            .stages
            .iter()
            .enumerate()
            .find(|(_, s)| stop >= s.stop_range.0 && stop <= s.stop_range.1)
        {
            return Some(found);
        }
        if stop < self.stages[0].stop_range.0 {
            return Some((0, &self.stages[0]));
        }
        self.stages
            .iter()
            .enumerate()
            .rfind(|(_, s)| s.stop_range.0 <= stop)
            .or_else(|| self.stages.first().map(|s| (0, s)))
    }

    /// `true` when this walk has conceptual stages (`How it works` layered view).
    pub fn has_stages(&self) -> bool {
        !self.stages.is_empty()
    }
    /// The bridge of a request's way.
    pub fn bridge(&self) -> Option<usize> {
        match self.source {
            WaySource::Request(bridge) | WaySource::Command(bridge) => Some(bridge),
            WaySource::Feature(_) | WaySource::Lesson(_) | WaySource::Change => None,
        }
    }

    /// Where the numbered flag of stop `n` stands. A stop whose file has
    /// no place on the picture (a command-line tool draws its commands, not
    /// the files their code calls) borrows the place of the nearest stop
    /// before it that has one, or after it when none does: its flag then
    /// stands beside that stop's flag, and the flags count 1, 2, 3 with no
    /// number missing (#508). On a change walk (`WaySource::Change`), a stop
    /// off the picture keeps `StopOn::Nowhere` so no flag is drawn on the
    /// wrong block. `Nowhere` also when no stop of the way stands on the
    /// picture.
    pub fn flag_on(&self, n: usize) -> StopOn {
        let Some(stop) = self.stops.get(n) else {
            return StopOn::Nowhere;
        };
        if stop.on != StopOn::Nowhere || self.source == WaySource::Change {
            return stop.on;
        }
        let before = self.stops[..n].iter().rev();
        let after = self.stops.iter().skip(n + 1);
        before
            .chain(after)
            .map(|stop| stop.on)
            .find(|on| *on != StopOn::Nowhere)
            .unwrap_or(StopOn::Nowhere)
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
/// side (taken from its slab, since islands and the building hold web app
/// and server code on one ground).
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
                    return (StopOn::Block(at), Some(slab.side));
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
                slab_found = Some((on, slab.side));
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
                        last: stop.line,
                        leads: stop.leads,
                        side,
                        on,
                        code,
                        diff_kinds: Vec::new(),
                        change: None,
                        said: None,
                        notes: Vec::new(),
                    }
                })
                .collect();
            Some(Way {
                source: WaySource::Request(b),
                title: request_words(bridge.method.as_deref(), &bridge.path),
                about: None,
                from_start: chain.from_start,
                stops,
                stages: Vec::new(),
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
                        last: place.line,
                        leads,
                        side,
                        on,
                        code,
                        diff_kinds: Vec::new(),
                        change: None,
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
                about: None,
                from_start: true,
                stops,
                stages: Vec::new(),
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
            last: line,
            leads: if side == Some(GroundSide::Answers) {
                Leads::Answers
            } else {
                Leads::Calls
            },
            side,
            on,
            code,
            diff_kinds: Vec::new(),
            change: None,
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
            let mut way_to_stop: Vec<Option<usize>> = Vec::with_capacity(feature.body.way.len());
            let mut stops: Vec<WayStop> = Vec::with_capacity(feature.body.way.len());
            for stop in &feature.body.way {
                if !fresh(&stop.at) {
                    way_to_stop.push(None);
                    continue;
                }
                let Some(node) = index.node_index(&stop.at) else {
                    way_to_stop.push(None);
                    continue;
                };
                way_to_stop.push(Some(stops.len()));
                stops.push(stop_at(
                    node,
                    stop.line,
                    stop.text.clone(),
                    notes_at(&stop.at),
                ));
            }
            let from_way = !stops.is_empty();
            if !from_way {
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
            let max_stop = stops.len().saturating_sub(1);
            let way_map = from_way.then_some(way_to_stop.as_slice());
            let stages: Vec<WalkStage> = if stops.is_empty() {
                Vec::new()
            } else {
                feature
                    .effective_stages()
                    .into_iter()
                    .map(|stage| {
                        let stop_range = remap_stage_range(stage.stop_range, way_map, max_stop);
                        WalkStage {
                            title: stage.title,
                            summary: stage.summary,
                            functions: stage.functions,
                            stop_range,
                        }
                    })
                    .collect()
            };
            let about = (!feature.about.trim().is_empty()).then(|| feature.about.clone());
            Way {
                source: WaySource::Feature(feature.key.clone()),
                title: feature.name.to_lowercase(),
                about,
                from_start: true,
                stops,
                stages,
                agent: Some(feature.agent.clone()),
            }
        })
        .collect()
}

/// Remaps a half-open `FeatureStage::stop_range` (`start..end` into
/// `feature.body.way`) into an inclusive `(first, last)` stop range into the
/// surviving `Way::stops`, compensating for stale or unresolved stops dropped
/// while building the walk.
fn remap_stage_range(
    raw: (usize, usize),
    way_to_stop: Option<&[Option<usize>]>,
    max_stop: usize,
) -> (usize, usize) {
    if let Some(map) = way_to_stop {
        let len = map.len();
        let lo = raw.0.min(len);
        let hi = raw.1.clamp(lo, len);
        if hi > lo {
            let mut first: Option<usize> = None;
            let mut last: Option<usize> = None;
            for &mapped in map[lo..hi].iter().flatten() {
                first.get_or_insert(mapped);
                last = Some(mapped);
            }
            if let (Some(a), Some(b)) = (first, last) {
                return (a, b);
            }
        }
        let fallback = map[lo..]
            .iter()
            .flatten()
            .copied()
            .next()
            .or_else(|| map[..lo].iter().rev().flatten().copied().next())
            .unwrap_or(0)
            .min(max_stop);
        return (fallback, fallback);
    }
    let start = raw.0.min(max_stop);
    let end = if raw.1 > raw.0 {
        (raw.1 - 1).min(max_stop).max(start)
    } else {
        start
    };
    (start, end)
}

/// The lines `from..=to` of `text`, counted from 1.
fn code_range(text: &str, from: u32, to: u32) -> Vec<(u32, String)> {
    let lines: Vec<&str> = text.lines().collect();
    let count = lines.len() as u32;
    if count == 0 || from > count {
        return Vec::new();
    }
    let first = from.max(1);
    let last = to.max(first).min(count);
    (first..=last)
        .map(|number| {
            let text = lines[number as usize - 1].replace('\t', "    ");
            (number, text.trim_end().to_string())
        })
        .collect()
}

/// The innermost function of `file` containing `line` (counted from 1).
fn function_at_line(index: &GraphIndex, file: usize, line: u32) -> Option<usize> {
    let nodes = index.nodes();
    index
        .symbols_of_file(file)
        .into_iter()
        .enumerate()
        .filter(|&(_, node)| nodes[node].kind == und_core::model::NodeKind::Function)
        .filter_map(|(order, node)| {
            let start = nodes[node].start_line?;
            let end = nodes[node].end_line.unwrap_or(start);
            (start <= line && line <= end).then_some((end - start, std::cmp::Reverse(order), node))
        })
        .min_by_key(|&(span, order, _)| (span, order))
        .map(|(_, _, node)| node)
}

/// The way through one file's stored lesson on `scene`: one stop per part
/// of `lesson`, its node the innermost function containing the part's first
/// line, and its code the part's line range from `lesson.text`.
pub fn lesson_way(
    index: &GraphIndex,
    scene: &PartsScene,
    path: &str,
    lesson: &und_core::enrich::Lesson,
) -> Way {
    let nodes = index.nodes();
    let file = index.node_index(path).or_else(|| {
        nodes
            .iter()
            .enumerate()
            .find(|(idx, node)| {
                index.file_of(*idx) == Some(*idx) && node.path.as_deref() == Some(path)
            })
            .map(|(idx, _)| idx)
    });
    let stops = lesson
        .parts
        .iter()
        .map(|part| {
            let (node, name, on, side) = match file {
                Some(file) => {
                    let node = function_at_line(index, file, part.from).unwrap_or(file);
                    let (on, side) = stop_on(scene, node, file);
                    (node, nodes[node].name.clone(), on, side)
                }
                None => (
                    0,
                    Path::new(path)
                        .file_name()
                        .and_then(|name| name.to_str())
                        .unwrap_or(path)
                        .to_string(),
                    StopOn::Nowhere,
                    None,
                ),
            };
            WayStop {
                node,
                name,
                path: path.to_string(),
                line: part.from,
                last: part.to,
                leads: if side == Some(GroundSide::Answers) {
                    Leads::Answers
                } else {
                    Leads::Calls
                },
                side,
                on,
                code: code_range(&lesson.text, part.from, part.to),
                diff_kinds: Vec::new(),
                change: None,
                said: Some(part.text.clone()),
                notes: Vec::new(),
            }
        })
        .collect();
    Way {
        source: WaySource::Lesson(path.to_string()),
        title: path.to_string(),
        about: None,
        from_start: true,
        stops,
        stages: Vec::new(),
        agent: None,
    }
}

/// The most stops a change walk shows before noting the rest were left out.
pub const CHANGE_STOP_LIMIT: usize = 30;

/// The way through a project's changed hunks (`parts`) on `scene`: one stop
/// per hunk (capped at `CHANGE_STOP_LIMIT`), with per-line diff kinds and
/// optional agent-written `said` sentences. Deleted files and files not on the
/// picture stand on `StopOn::Nowhere`.
pub fn change_way(
    index: &GraphIndex,
    scene: &PartsScene,
    parts: &[ChangedPart],
    said: &[Option<String>],
) -> Way {
    let nodes = index.nodes();
    let find_file = |path: &str| {
        index
            .node_index(path)
            .filter(|&idx| index.file_of(idx) == Some(idx))
            .or_else(|| {
                nodes
                    .iter()
                    .enumerate()
                    .find(|(idx, node)| {
                        index.file_of(*idx) == Some(*idx) && node.path.as_deref() == Some(path)
                    })
                    .map(|(idx, _)| idx)
            })
    };

    let mut stops: Vec<WayStop> = parts
        .iter()
        .take(CHANGE_STOP_LIMIT)
        .enumerate()
        .map(|(idx, part)| {
            let (node, name, on, side, has_function) = if part.status == ChangeStatus::Deleted {
                (0, part.path.clone(), StopOn::Nowhere, None, false)
            } else if let Some(file) = find_file(&part.path) {
                match part
                    .function
                    .as_ref()
                    .and_then(|sym| index.node_index(&sym.id).map(|n| (n, sym)))
                {
                    Some((func_node, sym)) => {
                        let (on, side) = stop_on(scene, func_node, file);
                        (func_node, sym.name.clone(), on, side, true)
                    }
                    None => {
                        let (on, side) = stop_on(scene, file, file);
                        (file, part.path.clone(), on, side, false)
                    }
                }
            } else {
                match part.function.as_ref() {
                    Some(sym) => (0, sym.name.clone(), StopOn::Nowhere, None, true),
                    None => (0, part.path.clone(), StopOn::Nowhere, None, false),
                }
            };

            let mut code = Vec::with_capacity(part.lines.len());
            let mut diff_kinds = Vec::with_capacity(part.lines.len());
            for line in &part.lines {
                let number = match line.kind {
                    DiffLineKind::Deleted => line.old_line.unwrap_or(0),
                    DiffLineKind::Context | DiffLineKind::Added => {
                        line.new_line.or(line.old_line).unwrap_or(0)
                    }
                };
                code.push((
                    number,
                    line.text.replace('\t', "    ").trim_end().to_string(),
                ));
                diff_kinds.push(line.kind);
            }

            let stop_said = said
                .get(idx)
                .and_then(|s| s.as_deref())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string);

            WayStop {
                node,
                name,
                path: part.path.clone(),
                line: part.from,
                last: part.to,
                leads: if side == Some(GroundSide::Answers) {
                    Leads::Answers
                } else {
                    Leads::Calls
                },
                side,
                on,
                code,
                diff_kinds,
                change: Some(ChangeStopInfo {
                    has_function,
                    status: part.status,
                    added_lines: part.added_lines,
                    deleted_lines: part.deleted_lines,
                }),
                said: stop_said,
                notes: Vec::new(),
            }
        })
        .collect();

    let left_out = parts.len().saturating_sub(CHANGE_STOP_LIMIT);
    if left_out > 0 {
        let text = if left_out == 1 {
            "1 more changed part was left out.".to_string()
        } else {
            format!("{left_out} more changed parts were left out.")
        };
        if let Some(last) = stops.last_mut() {
            last.notes.push(SaidNote {
                kind: und_core::explain::NoteKind::Fact,
                line: 0,
                text,
            });
        }
    }

    Way {
        source: WaySource::Change,
        title: "this change".to_string(),
        about: None,
        from_start: true,
        stops,
        stages: Vec::new(),
        agent: None,
    }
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
    /// Waiting for the agent: quieter than its own look, still readable.
    Quiet,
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
        Look::Quiet => Faces {
            top: mix(colors.canvas, base.top, 0.5),
            left: mix(colors.canvas, base.left, 0.45),
            right: mix(colors.canvas, base.right, 0.4),
            edge: colors.white.opacity(0.14),
        },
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
        Look::Quiet => colors.text_quiet.opacity(0.8),
    }
}

/// How far a flag's disc stands above its roof, and its size.
pub(crate) const FLAG_POLE: f32 = 20.0;
pub(crate) const FLAG_RADIUS: f32 = 10.0;
const FLAG_NUMBER_SIZE: f32 = 11.5;

/// A numbered flag standing on `roof` (the middle of a stop's roof on
/// screen). Stops passed are filled green, the stop now white, stops
/// ahead only outlined.
#[allow(clippy::too_many_arguments, reason = "what a flag needs")]
pub fn flag_ops(
    ops: &mut Vec<DrawOp>,
    following: &Following,
    stop: usize,
    roof: Pt,
    pole: f32,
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
    let center = point(roof.x, roof.y - pole - FLAG_RADIUS - drop);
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
// The step's sentence (the screen's title while a way is followed)
// ---------------------------------------------------------------------------

/// The size the sentence's pieces are made at; the frame sets the title's.
const SENTENCE_SIZE: f32 = 24.0;

/// The color of a name on `side`; the text color off any ground.
fn side_color(side: Option<GroundSide>, colors: &PartsColors) -> Hsla {
    side.map_or(colors.text, |side| colors.part_color(side))
}

/// A code name in a sentence: the code font, in its part's color.
fn name_piece(name: &str, side: Option<GroundSide>, colors: &PartsColors) -> Piece {
    Piece::plain(name, side_color(side, colors), SENTENCE_SIZE)
        .mono()
        .whole()
}

fn words_piece(text: &str, colors: &PartsColors) -> Piece {
    Piece::plain(text, colors.text, SENTENCE_SIZE)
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
    if way.source == WaySource::Change {
        return change_sentence(stop, colors);
    }
    let this = name_piece(&stop.name, stop.side, colors);
    let request = || Piece::plain("request", colors.bridge_word, SENTENCE_SIZE).whole();
    let asked = || Piece::plain(&way.title, colors.bridge_word, SENTENCE_SIZE).whole();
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
            .mono()
            .whole()
    };
    let library = || Piece::plain("library", colors.server, SENTENCE_SIZE).whole();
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

/// und's own plain sentence for a change walk stop when no agent sentence is
/// present, e.g. `"createScan in src/scan.ts got 4 new lines and lost 2."`.
fn change_sentence(stop: &WayStop, colors: &PartsColors) -> Vec<Piece> {
    let info = stop.change.unwrap_or(ChangeStopInfo {
        has_function: stop.name != stop.path,
        status: ChangeStatus::Modified,
        added_lines: 0,
        deleted_lines: 0,
    });
    let path_piece =
        |path: &str, color: Hsla| Piece::plain(path, color, SENTENCE_SIZE).mono().whole();
    let mut pieces = if info.has_function {
        vec![
            name_piece(&stop.name, stop.side, colors),
            words_piece("in", colors),
            path_piece(&stop.path, colors.text),
        ]
    } else {
        vec![path_piece(&stop.path, side_color(stop.side, colors))]
    };
    let lines_word = |n: u32| if n == 1 { "line" } else { "lines" };
    let tail = match (info.status, info.added_lines, info.deleted_lines) {
        (ChangeStatus::Deleted, 0, 0) => "was deleted.".to_string(),
        (ChangeStatus::Deleted, 0, del) => {
            format!("was deleted, losing {del} {}.", lines_word(del))
        }
        (_, add, del) if add > 0 && del > 0 => {
            format!("got {add} new {} and lost {del}.", lines_word(add))
        }
        (_, add, 0) if add > 0 => {
            format!("got {add} new {}.", lines_word(add))
        }
        (_, 0, del) if del > 0 => {
            format!("lost {del} {}.", lines_word(del))
        }
        _ => "changed.".to_string(),
    };
    pieces.push(words_piece(&tail, colors));
    pieces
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
            "server" => Some(Piece::plain(bare, colors.server, SENTENCE_SIZE).whole()),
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

/// The picture's width while it glides between the room it had and the
/// room it has: `from` toward `to`, `k` of the way.
pub fn glide_width(from: f32, to: f32, k: f32) -> f32 {
    lerp(from, to, ease_out_cubic(k.clamp(0.0, 1.0)))
}

// ---------------------------------------------------------------------------
// The typed line at the last stop of a feature's walk (board B4 -> C2)
// ---------------------------------------------------------------------------

/// The prompt at the last stop of a feature's walk, asking the person to
/// say what the feature does in their own words.
pub const WALK_EXPLAIN_PROMPT: &str = "type what this does in your own words…";

const WALK_EXPLAIN_SIZE: f32 = 15.0;
const WALK_EXPLAIN_LINE: f32 = 22.0;
const WALK_EXPLAIN_BOX_HEIGHT: f32 = 38.0;
const WALK_EXPLAIN_BOX_RADIUS: f32 = 10.0;
const WALK_EXPLAIN_PAD_X: f32 = 12.0;
const WALK_EXPLAIN_CARET_HEIGHT: f32 = 18.0;
const WALK_REFUSED_SIZE: f32 = 14.0;
const WALK_REFUSED_LINE: f32 = 20.0;
const WALK_REFUSED_GAP: f32 = 6.0;
pub(crate) const WALK_EXPLAIN_GAP: f32 = 10.0;

/// What the person is typing at the last stop of a feature's walk.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WalkExplainView<'a> {
    pub typing: &'a str,
    pub refused: Option<&'a str>,
}

/// Height reserved under the top line for the inline typed explanation.
pub(crate) fn walk_explain_height(view: WalkExplainView<'_>) -> f32 {
    WALK_EXPLAIN_BOX_HEIGHT
        + if view.refused.is_some() {
            WALK_REFUSED_GAP + WALK_REFUSED_LINE
        } else {
            0.0
        }
}

/// Clickable bounds of the framed Liquid Glass input box on Step 11.
pub(crate) fn walk_explain_box_bounds(origin: Pt, max_width: f32) -> Bounds<f32> {
    let box_w = max_width.clamp(240.0, 520.0).min(max_width.max(160.0));
    Bounds {
        origin,
        size: size(box_w, WALK_EXPLAIN_BOX_HEIGHT),
    }
}

/// Draws the framed Liquid Glass input box at `origin` (left, top), with
/// a clear placeholder, blinking caret, crisp top highlight, and any refusal
/// sentence beneath.
#[allow(clippy::too_many_arguments, reason = "what the typed box needs")]
pub(crate) fn walk_explain_ops(
    ops: &mut Vec<DrawOp>,
    view: WalkExplainView<'_>,
    origin: Pt,
    max_width: f32,
    hovered: bool,
    colors: &PartsColors,
    t: f32,
    rm: bool,
    measure: &dyn Measure,
) {
    let box_bounds = walk_explain_box_bounds(origin, max_width);
    let inner_w = (box_bounds.size.width - 2.0 * WALK_EXPLAIN_PAD_X).max(40.0);
    let text_x = box_bounds.origin.x + WALK_EXPLAIN_PAD_X;
    let text_y = box_bounds.origin.y + (WALK_EXPLAIN_BOX_HEIGHT - WALK_EXPLAIN_LINE) / 2.0;

    // Liquid Glass input well: subtle translucent backdrop + crisp accent rim
    // + top specular catchlight so the field unmistakably reads as clickable.
    let border_color = if view.refused.is_some() {
        colors.claim.opacity(0.85)
    } else if hovered {
        colors.accent.opacity(0.9)
    } else {
        colors.accent.opacity(0.58)
    };
    ops.push(DrawOp::Rect {
        bounds: box_bounds,
        radius: WALK_EXPLAIN_BOX_RADIUS,
        fill: colors.canvas.opacity(if hovered { 0.88 } else { 0.80 }),
        border: Some(border_color),
        what: Thing::WalkExplain,
    });
    ops.push(DrawOp::Line {
        from: point(
            box_bounds.origin.x + WALK_EXPLAIN_BOX_RADIUS,
            box_bounds.origin.y + 1.0,
        ),
        to: point(
            box_bounds.origin.x + box_bounds.size.width - WALK_EXPLAIN_BOX_RADIUS,
            box_bounds.origin.y + 1.0,
        ),
        width: 1.0,
        color: colors.white.opacity(0.16),
        what: Thing::WalkExplain,
    });

    let caret_on = rm || (t * 1.1).fract() < 0.6;
    let caret_x = if view.typing.is_empty() {
        ops.push(DrawOp::Text {
            text: WALK_EXPLAIN_PROMPT.to_string(),
            at: point(text_x + 6.0, text_y),
            size: WALK_EXPLAIN_SIZE,
            line_height: WALK_EXPLAIN_LINE,
            color: colors.text_quiet.opacity(0.85),
            weight: FontWeight::NORMAL,
            mono: false,
            halo: None,
            what: Thing::WalkExplain,
        });
        text_x
    } else {
        let mut shown = view.typing;
        let width = |text: &str| measure.width(text, WALK_EXPLAIN_SIZE, FontWeight::NORMAL, false);
        while !shown.is_empty() && width(shown) > (inner_w - 8.0).max(40.0) {
            let mut chars = shown.chars();
            chars.next();
            shown = chars.as_str();
        }
        let text_w = width(shown);
        ops.push(DrawOp::Text {
            text: shown.to_string(),
            at: point(text_x, text_y),
            size: WALK_EXPLAIN_SIZE,
            line_height: WALK_EXPLAIN_LINE,
            color: colors.text,
            weight: FontWeight::NORMAL,
            mono: false,
            halo: None,
            what: Thing::WalkExplain,
        });
        text_x + text_w + 2.0
    };

    if caret_on {
        ops.push(DrawOp::Rect {
            bounds: Bounds {
                origin: point(
                    caret_x,
                    box_bounds.origin.y
                        + (WALK_EXPLAIN_BOX_HEIGHT - WALK_EXPLAIN_CARET_HEIGHT) / 2.0,
                ),
                size: size(2.0, WALK_EXPLAIN_CARET_HEIGHT),
            },
            radius: 1.0,
            fill: colors.accent,
            border: None,
            what: Thing::Caret,
        });
    }

    if let Some(refused) = view.refused {
        ops.push(DrawOp::Text {
            text: refused.to_string(),
            at: point(
                origin.x + 2.0,
                origin.y + WALK_EXPLAIN_BOX_HEIGHT + WALK_REFUSED_GAP,
            ),
            size: WALK_REFUSED_SIZE,
            line_height: WALK_REFUSED_LINE,
            color: colors.claim,
            weight: FontWeight::NORMAL,
            mono: false,
            halo: None,
            what: Thing::Refused,
        });
    }
}

/// Vertical gap above the compact walkthrough warning/note pill.
pub(crate) const WALK_WARNING_PILL_GAP: f32 = 6.0;
const WALK_WARNING_PILL_HEIGHT: f32 = 24.0;
const WALK_WARNING_PILL_FONT: f32 = 12.0;
const WALK_WARNING_PILL_LINE: f32 = 16.0;
const WALK_WARNING_PILL_PAD_X: f32 = 11.0;

/// Layout plan for the compact clickable warning/note pill shown under a
/// walkthrough step's sentence.
pub(crate) struct WalkWarningPill {
    pub label: String,
    pub has_warning: bool,
    pub bounds: Bounds<f32>,
}

/// Computes the compact clickable warning/note pill under `following`'s active
/// stop, or `None` when the stop has no notes.
pub(crate) fn walk_warning_pill_plan(
    following: &Following<'_>,
    expanded: bool,
    left: f32,
    top: f32,
    measure: &dyn Measure,
) -> Option<WalkWarningPill> {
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
    let label = if expanded {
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
    let text_w = measure.width(&label, WALK_WARNING_PILL_FONT, FontWeight::MEDIUM, false);
    let pill_w = text_w + 2.0 * WALK_WARNING_PILL_PAD_X;
    let bounds = Bounds {
        origin: point(left, top + WALK_WARNING_PILL_GAP),
        size: size(pill_w, WALK_WARNING_PILL_HEIGHT),
    };
    Some(WalkWarningPill {
        label,
        has_warning,
        bounds,
    })
}

/// Emits the draw ops for the compact walkthrough warning/note pill.
pub(crate) fn walk_warning_pill_ops(
    ops: &mut Vec<DrawOp>,
    pill: &WalkWarningPill,
    hovered: bool,
    colors: &PartsColors,
) {
    let accent = if pill.has_warning {
        colors.claim
    } else {
        colors.text_quiet
    };
    ops.push(DrawOp::Rect {
        bounds: pill.bounds,
        radius: pill.bounds.size.height / 2.0,
        fill: accent.opacity(if hovered { 0.22 } else { 0.14 }),
        border: Some(accent.opacity(if hovered { 0.72 } else { 0.45 })),
        what: Thing::WalkWarningPill,
    });
    ops.push(DrawOp::Text {
        text: pill.label.clone(),
        at: point(
            pill.bounds.origin.x + WALK_WARNING_PILL_PAD_X,
            pill.bounds.origin.y + (pill.bounds.size.height - WALK_WARNING_PILL_LINE) / 2.0,
        ),
        size: WALK_WARNING_PILL_FONT,
        line_height: WALK_WARNING_PILL_LINE,
        color: accent,
        weight: FontWeight::MEDIUM,
        mono: false,
        halo: None,
        what: Thing::WalkWarningPill,
    });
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
    fn change_way_builds_plain_sentences_caps_at_thirty_and_maps_nowhere() {
        use crate::canvas::parts::sample;
        use crate::theme::ThemeTokens;
        use und_core::impact::{ChangedPart, DiffLine, Symbol};

        let (root, picture, index) = sample::picture_and_index("change-way", &[sample::FILES]);
        let colors = PartsColors::of(&ThemeTokens::static_noir());

        let join_sentence = |way: &Way, stop: usize| -> String {
            sentence(way, stop, &colors)
                .into_iter()
                .map(|p| p.text().to_string())
                .collect::<Vec<_>>()
                .join(" ")
        };

        let make_part = |path: &str,
                         status: ChangeStatus,
                         func: Option<(&str, &str)>,
                         added: u32,
                         deleted: u32|
         -> ChangedPart {
            let mut lines = Vec::new();
            for i in 0..deleted {
                lines.push(DiffLine {
                    kind: DiffLineKind::Deleted,
                    old_line: Some(i + 1),
                    new_line: None,
                    text: format!("old line {i}"),
                });
            }
            for i in 0..added {
                lines.push(DiffLine {
                    kind: DiffLineKind::Added,
                    old_line: None,
                    new_line: Some(i + 1),
                    text: format!("new line {i}"),
                });
            }
            ChangedPart {
                path: path.to_string(),
                status,
                from: 1,
                to: added.max(deleted).max(1),
                function: func.map(|(id, name)| Symbol {
                    id: id.to_string(),
                    name: name.to_string(),
                }),
                added_lines: added,
                deleted_lines: deleted,
                lines,
            }
        };

        // 1. Plain sentences for every combination + StopOn mapping + said override.
        let parts = vec![
            make_part(
                "src/api.ts",
                ChangeStatus::Modified,
                Some(("src/api.ts#createScan", "createScan")),
                4,
                2,
            ),
            make_part(
                "src/api.ts",
                ChangeStatus::Modified,
                Some(("src/api.ts#createScan", "createScan")),
                1,
                1,
            ),
            make_part(
                "src/api.ts",
                ChangeStatus::Modified,
                Some(("src/api.ts#createScan", "createScan")),
                1,
                0,
            ),
            make_part(
                "src/api.ts",
                ChangeStatus::Modified,
                Some(("src/api.ts#createScan", "createScan")),
                4,
                0,
            ),
            make_part(
                "src/api.ts",
                ChangeStatus::Modified,
                Some(("src/api.ts#createScan", "createScan")),
                0,
                1,
            ),
            make_part(
                "src/api.ts",
                ChangeStatus::Modified,
                Some(("src/api.ts#createScan", "createScan")),
                0,
                2,
            ),
            make_part("src/api.ts", ChangeStatus::Modified, None, 3, 1),
            make_part("src/deleted.ts", ChangeStatus::Deleted, None, 0, 3),
            make_part("src/one_gone.ts", ChangeStatus::Deleted, None, 0, 1),
            make_part("docs/unmapped.md", ChangeStatus::Modified, None, 2, 0),
        ];

        let said = vec![
            None,
            None,
            None,
            None,
            None,
            None,
            None,
            None,
            None,
            Some("Updates the unmapped docs note.".to_string()),
        ];

        let way = change_way(&index, &picture.scene, &parts, &said);
        assert_eq!(way.source, WaySource::Change);
        assert_eq!(way.stops.len(), parts.len());

        assert_eq!(
            join_sentence(&way, 0),
            "createScan in src/api.ts got 4 new lines and lost 2."
        );
        assert_eq!(
            join_sentence(&way, 1),
            "createScan in src/api.ts got 1 new line and lost 1."
        );
        assert_eq!(
            join_sentence(&way, 2),
            "createScan in src/api.ts got 1 new line."
        );
        assert_eq!(
            join_sentence(&way, 3),
            "createScan in src/api.ts got 4 new lines."
        );
        assert_eq!(
            join_sentence(&way, 4),
            "createScan in src/api.ts lost 1 line."
        );
        assert_eq!(
            join_sentence(&way, 5),
            "createScan in src/api.ts lost 2 lines."
        );
        assert_eq!(
            join_sentence(&way, 6),
            "src/api.ts got 3 new lines and lost 1."
        );
        assert_eq!(
            join_sentence(&way, 7),
            "src/deleted.ts was deleted, losing 3 lines."
        );
        assert_eq!(
            join_sentence(&way, 8),
            "src/one_gone.ts was deleted, losing 1 line."
        );
        assert_eq!(join_sentence(&way, 9), "Updates the unmapped docs note.");

        // Mapped function lands on a Block; deleted and unmapped files stay
        // StopOn::Nowhere and never borrow a neighbor's flag.
        assert!(matches!(way.stops[0].on, StopOn::Block(_)));
        assert_eq!(way.stops[7].on, StopOn::Nowhere);
        assert_eq!(way.flag_on(7), StopOn::Nowhere);
        assert_eq!(way.stops[9].on, StopOn::Nowhere);
        assert_eq!(way.flag_on(9), StopOn::Nowhere);

        // 2. Cap at 30 stops with plural and singular left-out notes.
        let many: Vec<ChangedPart> = (0..35)
            .map(|_| make_part("src/api.ts", ChangeStatus::Modified, None, 1, 0))
            .collect();
        let capped = change_way(&index, &picture.scene, &many, &[]);
        assert_eq!(capped.stops.len(), CHANGE_STOP_LIMIT);
        assert!(capped.stops[0].notes.is_empty());
        assert_eq!(
            capped.stops.last().unwrap().notes[0].text,
            "5 more changed parts were left out."
        );

        let capped_one = change_way(&index, &picture.scene, &many[..31], &[]);
        assert_eq!(capped_one.stops.len(), CHANGE_STOP_LIMIT);
        assert_eq!(
            capped_one.stops.last().unwrap().notes[0].text,
            "1 more changed part was left out."
        );

        let exact = change_way(&index, &picture.scene, &many[..30], &[]);
        assert_eq!(exact.stops.len(), CHANGE_STOP_LIMIT);
        assert!(exact.stops.last().unwrap().notes.is_empty());

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn stage_ranges_remap_half_open_and_filtered_stops() {
        // Half-open [0, 1) and [1, 2) become disjoint inclusive (0, 0) and (1, 1).
        let full = [Some(0), Some(1)];
        assert_eq!(remap_stage_range((0, 1), Some(&full), 1), (0, 0));
        assert_eq!(remap_stage_range((1, 2), Some(&full), 1), (1, 1));

        // Dropping stale stop 0 shifts remaining stops down cleanly.
        let filtered = [None, Some(0), Some(1), Some(2)];
        assert_eq!(remap_stage_range((0, 2), Some(&filtered), 2), (0, 0));
        assert_eq!(remap_stage_range((2, 4), Some(&filtered), 2), (1, 2));
        // A stage whose stops were all dropped anchors to the nearest surviving stop.
        assert_eq!(remap_stage_range((0, 1), Some(&filtered), 2), (0, 0));

        // stage_for_stop handles exact ranges, leading offsets, gaps, and trailing stops.
        let way = Way {
            source: WaySource::Feature("demo".to_string()),
            title: "demo".to_string(),
            about: None,
            from_start: true,
            stops: Vec::new(),
            stages: vec![
                WalkStage {
                    title: "first".to_string(),
                    summary: "s1".to_string(),
                    functions: Vec::new(),
                    stop_range: (1, 1),
                },
                WalkStage {
                    title: "second".to_string(),
                    summary: "s2".to_string(),
                    functions: Vec::new(),
                    stop_range: (3, 4),
                },
            ],
            agent: None,
        };
        assert_eq!(way.stage_for_stop(0).map(|(i, _)| i), Some(0));
        assert_eq!(way.stage_for_stop(1).map(|(i, _)| i), Some(0));
        assert_eq!(way.stage_for_stop(2).map(|(i, _)| i), Some(0));
        assert_eq!(way.stage_for_stop(3).map(|(i, _)| i), Some(1));
        assert_eq!(way.stage_for_stop(9).map(|(i, _)| i), Some(1));
    }
}
