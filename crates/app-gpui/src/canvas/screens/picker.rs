//! Board B7 "found in your project" candidate list (#286) and "point at the
//! code behind this screen" pending-screen mode (#285).

use std::path::{Path, PathBuf};

use gpui::{point, size, Bounds, FontWeight};
use und_core::layout_parts::{BlockRef, GroundSide, PartsScene};
use und_core::model::NodeKind;
use und_core::view::GraphIndex;

use crate::canvas::draw::note::{DOT_RADIUS, TEXT_GAP};
use crate::canvas::draw::shape::Pt;
use crate::canvas::parts::PartsPicture;
use crate::canvas::parts_follow::StopOn;
use crate::canvas::parts_frame::{
    lay_out, op_bounds, overlaps, text_ops, DrawOp, FrameView, Hit, Measure, PartsColors, Piece,
    Target, Thing,
};
use crate::canvas::parts_geom::scene_bounded_hulls;
use crate::canvas::parts_looks as looks;

use super::obstacles::{block_anchor, find_callout_place, inflated, point_in_bounds, rect_inside};
use super::{
    BLOCK_PAD, CALLOUT_MAX_W, NAME_PAD, NOTE_HEIGHT, NOTE_SIZE, PENDING_HINT, PLACE_SIZE,
    SCREEN_EDGE,
};

/// Left edge margin matching `parts_frame::LEFT`.
const PICKER_LEFT: f32 = 48.0;
/// Equal vertical step between candidate rows.
pub(super) const PICKER_ROW_STEP: f32 = 34.0;
/// Font size and line height for candidate relative paths (JetBrains Mono).
const PICKER_TEXT_SIZE: f32 = 16.0;
const PICKER_TEXT_HEIGHT: f32 = 22.0;
/// Accent cursor block beside the active candidate (matches und's logo mark).
const PICKER_MARK_W: f32 = 4.0;
const PICKER_MARK_H: f32 = 18.0;
const PICKER_MARK_GAP: f32 = 12.0;
/// Breathing room between the candidate list and the dimmed picture to its right.
const PICKER_PICTURE_GAP: f32 = 36.0;

/// Where a pending screenshot came from before the person keeps or cancels it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PendingSource {
    /// A file chosen by the person via file chooser or drag-and-drop (`Source::Person`).
    File(PathBuf),
    /// An image already in the project confirmed from `"found in your project"` (`Source::Project`).
    ProjectFile(PathBuf),
    /// Pasted clipboard image bytes (`Source::Person`).
    Bytes(Vec<u8>),
}

/// One project image file offered in the `"found in your project"` picker (#286).
///
/// The image file is never opened or decoded when listed; validation and
/// decoding happen only when the person confirms it in the point-at-code step.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProjectCandidate {
    /// Relative POSIX-style display path (e.g. `"docs/screenshot.png"`).
    pub display: String,
    /// Full path rooted at the project folder.
    pub path: PathBuf,
}

/// State held while offering images already in the project alongside the file
/// chooser (board B7, #286).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CandidatePicker {
    pub candidates: Vec<ProjectCandidate>,
    pub chosen: usize,
}

impl CandidatePicker {
    /// Builds a picker from `und_core::screens::candidates` paths rooted at
    /// `root`. Returns `None` when `paths` is empty.
    pub fn from_paths(root: &Path, paths: Vec<PathBuf>) -> Option<Self> {
        if paths.is_empty() {
            return None;
        }
        let candidates = paths
            .into_iter()
            .map(|path| ProjectCandidate {
                display: clean_display_path(root, &path),
                path,
            })
            .collect();
        Some(Self {
            candidates,
            chosen: 0,
        })
    }

    pub fn current(&self) -> Option<&ProjectCandidate> {
        self.candidates.get(self.chosen)
    }

    pub fn as_view(&self) -> CandidatePickerView<'_> {
        CandidatePickerView {
            candidates: &self.candidates,
            chosen: self.chosen,
        }
    }
}

/// Frame-level view of the `"found in your project"` candidate list (#286).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CandidatePickerView<'a> {
    pub candidates: &'a [ProjectCandidate],
    pub chosen: usize,
}

fn clean_display_path(root: &Path, path: &Path) -> String {
    let raw = path
        .strip_prefix(root)
        .map(|rel| rel.to_string_lossy().replace('\\', "/"))
        .unwrap_or_else(|_| path.to_string_lossy().into_owned());
    raw.chars()
        .map(|c| {
            if matches!(c, '\n' | '\r' | '\t') {
                ' '
            } else {
                c
            }
        })
        .filter(|c| !c.is_control())
        .collect()
}

/// One function or class block on the active scene that a screenshot can point at.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PendingCandidate {
    pub block: BlockRef,
    pub function_id: String,
    pub function_name: String,
    pub place: String,
}

/// State held while the person is pointing at the code behind a new screenshot.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PendingScreen {
    pub source: PendingSource,
    pub candidates: Vec<PendingCandidate>,
    pub chosen: usize,
}

impl PendingScreen {
    pub fn current(&self) -> Option<&PendingCandidate> {
        self.candidates.get(self.chosen)
    }

    pub fn as_view(&self) -> Option<PendingScreenView<'_>> {
        let cand = self.current()?;
        Some(PendingScreenView {
            block: cand.block,
            function_name: &cand.function_name,
            place: &cand.place,
        })
    }
}

/// Frame-level view of the currently suggested block while adding a screenshot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PendingScreenView<'a> {
    pub block: BlockRef,
    pub function_name: &'a str,
    pub place: &'a str,
}

/// Collects every attachable function/class block on the active scene and
/// chooses the suggested initial index:
/// - on the picture by feature: the first web-app stop of the lead feature;
/// - on the exact picture: the first starting block (`words.start`).
pub fn pending_candidates(
    index: &GraphIndex,
    picture: &PartsPicture,
    by_feature: bool,
) -> Option<(Vec<PendingCandidate>, usize)> {
    let features = picture.features.as_ref().filter(|_| by_feature);
    let scene = features.map_or(&picture.scene, |f| &f.scene);
    let nodes = index.nodes();

    let mut sends: Vec<PendingCandidate> = Vec::new();
    let mut answers: Vec<PendingCandidate> = Vec::new();
    for (g, ground) in scene.grounds.iter().enumerate() {
        for (s, slab) in ground.slabs.iter().enumerate() {
            for (b, block) in slab.blocks.iter().enumerate() {
                let Some(node) = nodes.get(block.node) else {
                    continue;
                };
                if node.kind == NodeKind::Module {
                    continue;
                }
                let at = BlockRef {
                    ground: g,
                    slab: s,
                    block: b,
                };
                let path = node.path.clone().unwrap_or_else(|| node.id.clone());
                let place = match node.start_line {
                    Some(line) => format!("{path}:{line}"),
                    None => path,
                };
                let cand = PendingCandidate {
                    block: at,
                    function_id: node.id.clone(),
                    function_name: node.name.clone(),
                    place,
                };
                if looks::block_side(scene, at) == GroundSide::Sends {
                    sends.push(cand);
                } else {
                    answers.push(cand);
                }
            }
        }
    }

    let mut candidates = sends;
    candidates.extend(answers);
    if candidates.is_empty() {
        return None;
    }

    let suggested_block = if let Some(features) = features {
        let lead = features.lead().unwrap_or(0);
        let walk = features.walks.get(lead);
        walk.and_then(|w| {
            w.stops.iter().find_map(|stop| match stop.on {
                StopOn::Block(at)
                    if looks::block_side(&features.scene, at) == GroundSide::Sends
                        && candidates.iter().any(|c| c.block == at) =>
                {
                    Some(at)
                }
                _ => None,
            })
        })
        .or_else(|| {
            walk.and_then(|w| {
                w.stops.iter().find_map(|stop| match stop.on {
                    StopOn::Block(at) if candidates.iter().any(|c| c.block == at) => Some(at),
                    _ => None,
                })
            })
        })
    } else {
        picture
            .words
            .start
            .as_ref()
            .map(|spot| spot.block)
            .filter(|at| candidates.iter().any(|c| c.block == *at))
    };

    let chosen = suggested_block
        .and_then(|at| candidates.iter().position(|c| c.block == at))
        .unwrap_or(0);
    Some((candidates, chosen))
}

/// Inputs for drawing the point-at-code callout while adding a screenshot (#285).
pub(crate) struct PendingEmit<'a> {
    pub scene: &'a PartsScene,
    pub view: &'a FrameView,
    pub colors: &'a PartsColors,
    pub room: (f32, f32),
    pub line_bounds: Bounds<f32>,
    pub row_bounds: Bounds<f32>,
    pub pending: PendingScreenView<'a>,
}

/// Draws the leader line, dot, and plain lowercase prompt beside the suggested
/// block in point-at-code mode, keeping clear of blocks, names, and buttons.
pub(crate) fn emit_pending_screen(
    ops: &mut Vec<DrawOp>,
    input: &PendingEmit<'_>,
    measure: &dyn Measure,
) {
    let PendingEmit {
        scene,
        view,
        colors,
        room,
        line_bounds,
        row_bounds,
        pending,
    } = *input;

    let anchor = block_anchor(scene, view, pending.block);
    let side = looks::block_side(scene, pending.block);
    let fn_color = colors.part_color(side);
    let pieces = vec![
        Piece::plain("this screen comes from", colors.text, NOTE_SIZE),
        Piece::plain(pending.function_name, fn_color, NOTE_SIZE).mono(),
        Piece::plain(pending.place, colors.accent, PLACE_SIZE)
            .mono()
            .on_new_row(),
        Piece::plain(PENDING_HINT, colors.text_quiet, NOTE_SIZE).on_new_row(),
    ];
    let mut laid = lay_out(&pieces, CALLOUT_MAX_W + 40.0, NOTE_HEIGHT, measure);
    let (cw, ch) = laid.size();

    let (block_hulls, bridge_hulls) = scene_bounded_hulls(scene, view);

    let mut forbidden: Vec<Bounds<f32>> =
        vec![inflated(&line_bounds, 10.0), inflated(&row_bounds, 10.0)];
    for op in ops.iter() {
        let keep = matches!(
            op.what(),
            Thing::BlockName(_)
                | Thing::FileName(_)
                | Thing::GroundName(_)
                | Thing::FeatureName(_)
                | Thing::Tag(_)
                | Thing::Screen(_)
                | Thing::ScreensLocal
        );
        if keep {
            if let Some(b) = op_bounds(op, measure) {
                forbidden.push(inflated(&b, NAME_PAD));
            }
        }
    }

    let top_limit = (line_bounds.origin.y + line_bounds.size.height + 12.0).max(SCREEN_EDGE);
    let bottom_limit = (row_bounds.origin.y - 12.0).min(room.1 - SCREEN_EDGE);
    let min_x = SCREEN_EDGE;
    let max_x = (room.0 - SCREEN_EDGE).max(min_x + 40.0);

    let is_clear = |r: Bounds<f32>| -> bool {
        if !rect_inside(&r, min_x, top_limit, max_x, bottom_limit) {
            return false;
        }
        let padded = inflated(&r, BLOCK_PAD);
        if block_hulls.iter().any(|h| h.meets_rect(&padded)) {
            return false;
        }
        if bridge_hulls.iter().any(|h| h.meets_rect(&r)) {
            return false;
        }
        if forbidden.iter().any(|obs| overlaps(&r, obs, 0.0)) {
            return false;
        }
        true
    };

    let anchor_box = Bounds {
        origin: point(anchor.x - 16.0, anchor.y - 16.0),
        size: size(32.0, 32.0),
    };
    let (bounds, on_left) = find_callout_place(
        anchor_box,
        (cw, ch),
        (min_x, top_limit, max_x, bottom_limit),
        &is_clear,
        &|from, to| block_hulls.iter().map(|h| h.length_inside(from, to)).sum(),
        &[],
    )
    .unwrap_or_else(|| {
        let on_left = anchor.x > room.0 * 0.6;
        let x = if on_left {
            (anchor.x - 28.0 - cw).clamp(min_x, (max_x - cw).max(min_x))
        } else {
            (anchor.x + 28.0).clamp(min_x, (max_x - cw).max(min_x))
        };
        let y = (anchor.y - ch * 0.5).clamp(top_limit, (bottom_limit - ch).max(top_limit));
        (
            Bounds {
                origin: point(x, y),
                size: size(cw, ch),
            },
            on_left,
        )
    });

    if on_left {
        laid.align_right();
    }
    let text_mid_y = bounds.origin.y + NOTE_HEIGHT / 2.0;
    let text_end = if on_left {
        point(bounds.origin.x + bounds.size.width + TEXT_GAP, text_mid_y)
    } else {
        point(bounds.origin.x - TEXT_GAP, text_mid_y)
    };
    let what = Thing::PendingScreen;
    ops.push(DrawOp::Line {
        from: anchor,
        to: text_end,
        width: 1.5,
        color: colors.accent,
        what,
    });
    ops.push(DrawOp::Ellipse {
        center: anchor,
        rx: DOT_RADIUS,
        ry: DOT_RADIUS,
        color: colors.accent,
        what,
    });
    text_ops(ops, &laid, &pieces, bounds.origin, |_| (1.0, 0.0), what);
}

fn candidate_column_width(
    picker: CandidatePickerView<'_>,
    room: (f32, f32),
    measure: &dyn Measure,
) -> f32 {
    let widest = picker
        .candidates
        .iter()
        .map(|c| measure.width(&c.display, PICKER_TEXT_SIZE, FontWeight::BOLD, true))
        .fold(0.0_f32, f32::max);
    let max_col = (room.0 * 0.42).clamp(220.0, 480.0);
    (PICKER_MARK_W + PICKER_MARK_GAP + widest + 12.0).clamp(180.0, max_col)
}

/// Horizontal space reserved on the left for the `"found in your project"` list
/// so the dimmed 3D picture sits cleanly to its right with zero overlap (#286).
pub(crate) fn candidate_picture_shift(
    picker: CandidatePickerView<'_>,
    room: (f32, f32),
    measure: &dyn Measure,
) -> f32 {
    let col_w = candidate_column_width(picker, room, measure);
    (PICKER_LEFT + col_w + PICKER_PICTURE_GAP).min(room.0 * 0.48)
}

/// Left-truncates a candidate path with a leading ellipsis so the filename tail
/// stays visible, using binary search (`O(log N)` width probes).
fn fit_candidate_label(label: &str, max_w: f32, measure: &dyn Measure) -> String {
    if measure.width(label, PICKER_TEXT_SIZE, FontWeight::BOLD, true) <= max_w {
        return label.to_string();
    }
    let chars: Vec<char> = label.chars().collect();
    if chars.len() <= 1 {
        return "…".to_string();
    }
    let mut lo = 1usize;
    let mut hi = chars.len();
    let mut best = "…".to_string();
    while lo < hi {
        let mid = lo + (hi - lo) / 2;
        let tail: String = std::iter::once('…')
            .chain(chars[mid..].iter().copied())
            .collect();
        if measure.width(&tail, PICKER_TEXT_SIZE, FontWeight::BOLD, true) <= max_w {
            best = tail;
            hi = mid;
        } else {
            lo = mid + 1;
        }
    }
    best
}

/// Inputs for emitting the `"found in your project"` candidate list (#286).
pub(crate) struct CandidatePickerEmit<'a> {
    pub colors: &'a PartsColors,
    pub room: (f32, f32),
    pub line_bounds: Bounds<f32>,
    pub row_bounds: Bounds<f32>,
    pub pointer: Option<Pt>,
    pub picker: CandidatePickerView<'a>,
}

/// Emits the left-aligned `"found in your project"` candidate list under the
/// headline, sharing `PICKER_LEFT` with the headline and action row, with equal
/// row gaps, clickable `Target::ScreenCandidate(idx)` hits, and zero boxes/cards.
pub(crate) fn emit_candidate_picker(
    ops: &mut Vec<DrawOp>,
    hits: &mut Vec<Hit>,
    input: &CandidatePickerEmit<'_>,
    measure: &dyn Measure,
) -> Option<Target> {
    let CandidatePickerEmit {
        colors,
        room,
        line_bounds,
        row_bounds,
        pointer,
        picker,
    } = *input;
    let total = picker.candidates.len();
    if total == 0 {
        return None;
    }

    let col_w = candidate_column_width(picker, room, measure);
    let text_x = PICKER_LEFT + PICKER_MARK_W + PICKER_MARK_GAP;
    let max_text_w = (col_w - PICKER_MARK_W - PICKER_MARK_GAP - 4.0).max(60.0);
    let list_top = line_bounds.origin.y + line_bounds.size.height + 24.0;
    let list_bottom = (row_bounds.origin.y - 20.0).max(list_top + PICKER_ROW_STEP);
    let max_visible = ((list_bottom - list_top) / PICKER_ROW_STEP)
        .floor()
        .max(1.0) as usize;

    let chosen = picker.chosen.min(total - 1);
    let (start, end) = if total <= max_visible {
        (0, total)
    } else {
        let half = max_visible / 2;
        let s = chosen.saturating_sub(half).min(total - max_visible);
        (s, (s + max_visible).min(total))
    };

    let mut hovered: Option<Target> = None;
    for (vis_i, idx) in (start..end).enumerate() {
        let cand = &picker.candidates[idx];
        let row_y = list_top + vis_i as f32 * PICKER_ROW_STEP;
        let is_chosen = idx == chosen;
        let hit_area = Bounds {
            origin: point(PICKER_LEFT - 4.0, row_y - 4.0),
            size: size(col_w + 8.0, PICKER_ROW_STEP - 4.0),
        };
        let is_hovered = pointer.is_some_and(|p| point_in_bounds(p, hit_area));
        if is_hovered && hovered.is_none() {
            hovered = Some(Target::ScreenCandidate(idx));
        }

        let what = Thing::ScreenCandidate(idx);
        if is_chosen || is_hovered {
            ops.push(DrawOp::Rect {
                bounds: Bounds {
                    origin: point(
                        PICKER_LEFT,
                        row_y + (PICKER_TEXT_HEIGHT - PICKER_MARK_H) / 2.0,
                    ),
                    size: size(PICKER_MARK_W, PICKER_MARK_H),
                },
                radius: 1.5,
                fill: if is_chosen {
                    colors.accent
                } else {
                    colors.accent.opacity(0.45)
                },
                border: None,
                what,
            });
        }

        let label = fit_candidate_label(&cand.display, max_text_w, measure);
        ops.push(DrawOp::Text {
            text: label,
            at: point(text_x, row_y),
            size: PICKER_TEXT_SIZE,
            line_height: PICKER_TEXT_HEIGHT,
            color: if is_chosen || is_hovered {
                colors.accent
            } else {
                colors.text
            },
            weight: if is_chosen {
                FontWeight::BOLD
            } else {
                FontWeight::NORMAL
            },
            mono: true,
            halo: None,
            what,
        });

        hits.push(Hit {
            target: Target::ScreenCandidate(idx),
            area: hit_area,
            group: 0,
        });
    }

    hovered
}
