//! The picture by feature (boards B2 and B3): the strips of the features
//! an agent found, how their boxes look while the agent works, the
//! feature names lying on their strips, the mark line that says which
//! agent wrote the words, and the agent's warnings as a stub with a note.
//! Board B6 too: which features may be out of date after the code changed.
//!
//! Like `parts_frame.rs`, everything here is worked out without a window,
//! as drawing commands. The strips themselves are placed by
//! `und_core::layout_features`; the frame draws them like any ground.
//! The screens that show this picture come with #204 and #205; until
//! then only the tests and the check pictures draw it.
#![cfg_attr(
    not(test),
    allow(dead_code, reason = "shown by the screens of #204 and #205")
)]

use std::collections::{BTreeMap, BTreeSet};

use gpui::FontWeight;
use und_core::explain::{Explained, NoteKind as SaidKind};
use und_core::layout_parts::{BlockRef, Box3, GroundSide, PartsScene, BRIDGE_WIDTH};
use und_core::view::GraphIndex;

use crate::canvas::draw::shape::Pt;
use crate::canvas::draw::Faces;
use crate::canvas::parts_follow::{faces_for, Look, StopOn};
use crate::canvas::parts_frame::{DrawOp, FrameView, Measure, PartsColors, Piece, Thing};

/// The size of a feature's name on its strip, and of the mark line.
pub const FEATURE_NAME_SIZE: f32 = 20.0;
pub const MARK_SIZE: f32 = 16.0;

/// How far along the strip, toward the gap, a warning's stub reaches from
/// its block, in scene units.
const STUB_LENGTH: f32 = 70.0;
const STUB_HEIGHT: f32 = 3.0;

/// One warning the agent wrote, found on the picture.
#[derive(Clone, Debug, PartialEq)]
pub struct SaidWarning {
    /// The feature's place in `Explained::features`.
    pub feature: usize,
    /// The block the warning is about.
    pub block: BlockRef,
    /// The agent's words.
    pub text: String,
    /// The file's path in the project, and the line.
    pub path: String,
    pub line: u32,
}

impl SaidWarning {
    /// "line 24 of src/api.ts".
    pub fn said(&self) -> String {
        format!("line {} of {}", self.line, self.path)
    }
}

/// What an agent wrote about a project, with what of it the picture
/// needs: made once from the map, then drawn in every frame.
#[derive(Clone, Debug, PartialEq)]
pub struct FeatureWords {
    pub explained: Explained,
    /// The warnings that stand on a block of the picture, in the order of
    /// the recipe.
    pub warnings: Vec<SaidWarning>,
    /// The names of the functions on the picture: in the agent's words
    /// they are code, drawn in the code font.
    pub code_names: BTreeSet<String>,
    /// The nodes of each feature's functions, by feature: on a picture
    /// with no strips (the exact one), a block looks like its features.
    pub members: Vec<BTreeSet<usize>>,
    /// The same nodes in the agent's order.
    pub order: Vec<Vec<usize>>,
    /// The map id of each function that stands as a block on the picture,
    /// by node: the blocks a person can carry to another feature.
    pub functions: BTreeMap<usize, String>,
}

impl FeatureWords {
    pub fn of(index: &GraphIndex, scene: &PartsScene, explained: &Explained) -> Self {
        let nodes = index.nodes();
        let blocks: Vec<(BlockRef, usize)> = blocks_of(scene).collect();
        let functions = blocks
            .iter()
            .filter(|(_, node)| nodes[*node].kind == und_core::model::NodeKind::Function)
            .map(|(_, node)| (*node, nodes[*node].id.clone()))
            .collect();
        let code_names = blocks
            .iter()
            .filter(|(at, node)| scene.grounds[at.ground].slabs[at.slab].file != *node)
            .map(|(_, node)| nodes[*node].name.clone())
            .collect();
        let mut warnings = Vec::new();
        for key in &explained.recipe.order {
            let Some(feature) = explained.features.iter().position(|f| &f.key == key) else {
                continue;
            };
            for note in &explained.features[feature].body.notes {
                if note.kind != SaidKind::Warning {
                    continue;
                }
                let Some(node) = index.node_index(&note.at) else {
                    continue;
                };
                // The block on the feature's own strip first, else any.
                let on_strip = |at: &BlockRef| scene.grounds[at.ground].feature == Some(feature);
                let found = blocks
                    .iter()
                    .filter(|(_, n)| *n == node)
                    .map(|(at, _)| *at)
                    .min_by_key(|at| !on_strip(at));
                let Some(block) = found else {
                    continue;
                };
                let path = note.at.split('#').next().unwrap_or(&note.at).to_string();
                warnings.push(SaidWarning {
                    feature,
                    block,
                    text: note.text.clone(),
                    path,
                    line: note.line,
                });
            }
        }
        let order: Vec<Vec<usize>> = explained
            .features
            .iter()
            .map(|feature| {
                feature
                    .body
                    .functions
                    .iter()
                    .filter_map(|id| index.node_index(id))
                    .collect()
            })
            .collect();
        let members = order
            .iter()
            .map(|nodes| nodes.iter().copied().collect())
            .collect();
        Self {
            explained: explained.clone(),
            warnings,
            code_names,
            members,
            order,
            functions,
        }
    }
}

/// Every block of `scene` with its node.
fn blocks_of(scene: &PartsScene) -> impl Iterator<Item = (BlockRef, usize)> + '_ {
    scene.grounds.iter().enumerate().flat_map(|(g, ground)| {
        ground.slabs.iter().enumerate().flat_map(move |(s, slab)| {
            slab.blocks.iter().enumerate().map(move |(b, block)| {
                (
                    BlockRef {
                        ground: g,
                        slab: s,
                        block: b,
                    },
                    block.node,
                )
            })
        })
    })
}

/// What changed in the code since the agent explained the project, for
/// board B6: the features that use a changed file, with those files, and
/// the features whose code is gone. Made from what the map says
/// (`Feature::stale_files`, `Explained::gone`); a hidden feature is never
/// in it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OutOfDate {
    /// Each shown feature that uses a changed file: its key, and the
    /// changed files' paths in the project.
    pub features: Vec<(String, Vec<String>)>,
    /// The keys of the features whose code is gone from the map.
    pub gone: Vec<String>,
    /// What updating them costs, in tokens (`explain::update_estimate`).
    pub estimate: u64,
}

impl OutOfDate {
    /// `None` when nothing the picture shows changed: no board B6.
    pub fn of(explained: &Explained, estimate: u64) -> Option<Self> {
        let features: Vec<(String, Vec<String>)> = explained
            .features
            .iter()
            .filter(|feature| feature.is_stale() && !feature.hidden && !feature.gone)
            .map(|feature| (feature.key.clone(), feature.stale_files.clone()))
            .collect();
        let gone: Vec<String> = explained
            .gone
            .iter()
            .filter(|feature| !feature.hidden)
            .map(|feature| feature.key.clone())
            .collect();
        if features.is_empty() && gone.is_empty() {
            return None;
        }
        Some(Self {
            features,
            gone,
            estimate,
        })
    }

    /// The changed files of feature `key`, when it uses one.
    pub fn changed(&self, key: &str) -> Option<&[String]> {
        self.features
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, paths)| paths.as_slice())
    }
}

/// How far an agent's run has come.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Progress<'a> {
    /// No run is going on: the features are shown (board B3).
    Shown,
    /// The agent looks for the features; none is known yet. The exact
    /// picture is drawn, every box dim.
    Waiting,
    /// The agent reads the way through feature `key`; the ways of `done`
    /// are stored (board B2).
    Reading { key: &'a str, done: &'a [String] },
    /// The ways of `done` are stored, and no other is being read.
    Done(&'a [String]),
    /// The features are shown, and the code changed since (board B6).
    OutOfDate(&'a OutOfDate),
    /// The features are shown with what the person explained lit (board
    /// C2, `canvas::lights`).
    Lights(&'a crate::canvas::lights::LightsView),
    /// The agent updates only `updating` (out-of-date features): `reading`
    /// is being read now, `done` are updated, the rest of `updating` wait
    /// (dim), and features not in `updating` stay as they are.
    Updating {
        updating: &'a [String],
        reading: Option<&'a str>,
        done: &'a [String],
    },
    /// The agent finishes task B only for `missing` features after an earlier
    /// run stopped early: `reading` is being read now, `done` are finished,
    /// the rest of `missing` wait (dim), and already-explained features stay
    /// untouched.
    Continuing {
        missing: &'a [String],
        reading: Option<&'a str>,
        done: &'a [String],
    },
}

/// The picture by feature, for the frame (`PartsMode::explained`).
#[derive(Clone, Copy, Debug)]
pub struct ExplainedMode<'a> {
    /// The name of the agent that runs, known before its words.
    pub agent: &'a str,
    /// The features, once they are known.
    pub words: Option<&'a FeatureWords>,
    pub progress: Progress<'a>,
}

impl<'a> ExplainedMode<'a> {
    /// `true` while an update of out-of-date features is running.
    pub fn is_update(&self) -> bool {
        matches!(self.progress, Progress::Updating { .. })
    }

    /// The key of the feature of ground `g`, on a feature ground.
    fn key_of(&self, scene: &PartsScene, g: usize) -> Option<&'a str> {
        let feature = scene.grounds.get(g)?.feature?;
        let words = self.words?;
        Some(words.explained.features.get(feature)?.key.as_str())
    }

    /// The look of the boxes of feature `key` (`None` on a ground that is
    /// no feature's); `None` when they keep their own look.
    fn feature_look(&self, key: Option<&str>) -> Option<Look> {
        match self.progress {
            Progress::Shown | Progress::OutOfDate(_) => None,
            // Each box looks as lit as its own function (`look`).
            Progress::Lights(_) => Some(Look::Dim),
            // Waiting for the first feature: quieter, still readable.
            Progress::Waiting => Some(Look::Quiet),
            Progress::Reading { key: reading, done } => Some(match key {
                Some(key) if key == reading => Look::Now,
                Some(key) if done.iter().any(|d| d == key) => Look::Done,
                _ => Look::Dim,
            }),
            Progress::Done(done) => Some(match key {
                Some(key) if done.iter().any(|d| d == key) => Look::Done,
                _ => Look::Dim,
            }),
            Progress::Updating {
                updating,
                reading,
                done,
            }
            | Progress::Continuing {
                missing: updating,
                reading,
                done,
            } => match key {
                Some(key) if reading == Some(key) => Some(Look::Now),
                Some(key) if done.iter().any(|d| d == key) => Some(Look::Done),
                Some(key) if updating.iter().any(|u| u == key) => Some(Look::Dim),
                _ => None,
            },
        }
    }

    /// The look of a bridge: that of the feature that sends it.
    pub fn bridge_look(&self, scene: &PartsScene, b: usize) -> Option<Look> {
        let bridge = scene.bridges.get(b)?;
        if let Some(lights) = self.lights() {
            return Some(if lights.bridge_lit(bridge) {
                Look::Done
            } else {
                Look::Dim
            });
        }
        if let Some(key) = self.key_of(scene, bridge.from_slab.ground) {
            return self.feature_look(Some(key));
        }
        // On a picture with no strips: the features of its ends.
        let ends = bridge
            .from_block
            .into_iter()
            .chain([bridge.to_block])
            .filter_map(|at| self.member_look(scene.block(at).node));
        ends.max_by_key(|look| rank(*look))
            .or_else(|| self.feature_look(None))
    }

    /// The look a node takes from the features it belongs to, the one
    /// furthest along; `None` when it belongs to none.
    fn member_look(&self, node: usize) -> Option<Look> {
        let words = self.words?;
        words
            .members
            .iter()
            .enumerate()
            .filter(|(_, nodes)| nodes.contains(&node))
            .filter_map(|(f, _)| self.feature_look(Some(&words.explained.features[f].key)))
            .max_by_key(|look| rank(*look))
    }

    /// The blocks of feature `key`, in the order of the picture: its strip,
    /// or else the blocks of its functions.
    fn feature_blocks(&self, scene: &PartsScene, key: &str) -> Vec<BlockRef> {
        if let Some(g) = (0..scene.grounds.len()).find(|&g| self.key_of(scene, g) == Some(key)) {
            let mut blocks: Vec<BlockRef> = blocks_on(scene, g).collect();
            // From the far end to the gap.
            blocks.sort_by(|a, b| scene.block(*b).area.z.total_cmp(&scene.block(*a).area.z));
            return blocks;
        }
        let Some(words) = self.words else {
            return Vec::new();
        };
        let Some(f) = words.explained.features.iter().position(|f| f.key == key) else {
            return Vec::new();
        };
        // In the agent's order of the functions.
        let mut blocks: Vec<(usize, BlockRef)> = blocks_of(scene)
            .filter_map(|(at, node)| Some((words.order[f].iter().position(|n| *n == node)?, at)))
            .collect();
        blocks.sort_by_key(|(place, _)| *place);
        blocks.into_iter().map(|(_, at)| at).collect()
    }

    /// The look of a box on `on`. A block of an answering ground looks
    /// like the feature that sends to it that is furthest along.
    pub fn look(&self, scene: &PartsScene, on: StopOn) -> Option<Look> {
        let ground = match on {
            StopOn::Block(at) => at.ground,
            StopOn::Slab(at) => at.ground,
            StopOn::Nowhere => return None,
        };
        if let Some(lights) = self.lights() {
            return Some(match on {
                StopOn::Block(at) => lights.look(scene.block(at).node),
                _ => Look::Dim,
            });
        }
        if let Some(key) = self.key_of(scene, ground) {
            return self.feature_look(Some(key));
        }
        let StopOn::Block(at) = on else {
            return self.feature_look(None);
        };
        if let Some(look) = self.member_look(scene.block(at).node) {
            return Some(look);
        }
        scene
            .bridges
            .iter()
            .enumerate()
            .filter(|(_, bridge)| bridge.to_block == at)
            .filter_map(|(b, _)| self.bridge_look(scene, b))
            .max_by_key(|look| rank(*look))
            .or_else(|| self.feature_look(None))
    }

    /// The first block of each done feature, for its check flag.
    pub fn checked(&self, scene: &PartsScene) -> Vec<BlockRef> {
        let done = match self.progress {
            Progress::Reading { done, .. }
            | Progress::Done(done)
            | Progress::Updating { done, .. }
            | Progress::Continuing { done, .. } => done,
            Progress::Shown | Progress::Waiting | Progress::OutOfDate(_) | Progress::Lights(_) => {
                return Vec::new()
            }
        };
        done.iter()
            .filter_map(|key| self.feature_blocks(scene, key).first().copied())
            .collect()
    }

    /// The block the "reading this now" note stands on.
    pub fn reading_block(&self, scene: &PartsScene) -> Option<BlockRef> {
        let key = match self.progress {
            Progress::Reading { key, .. } => key,
            Progress::Updating {
                reading: Some(key), ..
            }
            | Progress::Continuing {
                reading: Some(key), ..
            } => key,
            _ => return None,
        };
        self.feature_blocks(scene, key).first().copied()
    }

    /// The last feature done and the block its note stands on: the block
    /// of its strip nearest the gap.
    pub fn last_done(&self, scene: &PartsScene) -> Option<(String, BlockRef)> {
        let done = match self.progress {
            Progress::Reading { done, .. }
            | Progress::Done(done)
            | Progress::Updating { done, .. }
            | Progress::Continuing { done, .. } => done,
            Progress::Shown | Progress::Waiting | Progress::OutOfDate(_) | Progress::Lights(_) => {
                return None
            }
        };
        let key = done.last()?;
        let words = self.words?;
        let feature = words.explained.features.iter().find(|f| &f.key == key)?;
        let last = self.feature_blocks(scene, key).last().copied()?;
        Some((feature.name.clone(), last))
    }

    /// The warning shown on the picture: the first in the recipe's order,
    /// once the run is over. On board B6, a warning about a file that
    /// changed is not shown: its line may point at the wrong code.
    pub fn warning(&self) -> Option<&'a SaidWarning> {
        let words = self.words?;
        match self.progress {
            Progress::Shown => words.warnings.first(),
            Progress::OutOfDate(out) => words.warnings.iter().find(|warning| {
                let key = &words.explained.features[warning.feature].key;
                !out.changed(key)
                    .is_some_and(|paths| paths.contains(&warning.path))
            }),
            _ => None,
        }
    }

    /// What is lit, on board C2.
    pub fn lights(&self) -> Option<&'a crate::canvas::lights::LightsView> {
        match self.progress {
            Progress::Lights(lights) => Some(lights),
            _ => None,
        }
    }

    /// What changed, on board B6.
    pub fn out_of_date(&self) -> Option<&'a OutOfDate> {
        match self.progress {
            Progress::OutOfDate(out) => Some(out),
            _ => None,
        }
    }

    /// On board B6, the grounds of the features that use a changed file,
    /// in the order of the picture, with the files.
    pub fn changed_grounds(&self, scene: &PartsScene) -> Vec<(usize, &'a [String])> {
        let Some(out) = self.out_of_date() else {
            return Vec::new();
        };
        (0..scene.grounds.len())
            .filter_map(|g| Some((g, out.changed(self.key_of(scene, g)?)?)))
            .collect()
    }

    /// On board B6, the grounds of the features that did not change,
    /// ordered farthest from any changed ground first so the shared note
    /// anchors away from the changed feature's outline and callout.
    pub fn unchanged_grounds(&self, scene: &PartsScene) -> Vec<usize> {
        let Some(out) = self.out_of_date() else {
            return Vec::new();
        };
        let center = |g: usize| {
            let a = scene.grounds[g].area;
            (a.x + a.width / 2.0, a.z + a.depth / 2.0)
        };
        let changed: Vec<(f32, f32)> = self
            .changed_grounds(scene)
            .into_iter()
            .map(|(g, _)| center(g))
            .collect();
        let mut unchanged: Vec<usize> = (0..scene.grounds.len())
            .filter(|&g| {
                self.key_of(scene, g)
                    .is_some_and(|key| out.changed(key).is_none())
            })
            .collect();
        if !changed.is_empty() {
            let dist_sq = |g: usize| -> f32 {
                let (gx, gz) = center(g);
                changed
                    .iter()
                    .map(|&(cx, cz)| (gx - cx).powi(2) + (gz - cz).powi(2))
                    .fold(f32::INFINITY, f32::min)
            };
            unchanged.sort_by(|&a, &b| dist_sq(b).total_cmp(&dist_sq(a)));
        }
        unchanged
    }

    /// How many shown features did not change, on board B6.
    fn unchanged_count(&self) -> usize {
        let (Some(out), Some(words)) = (self.out_of_date(), self.words) else {
            return 0;
        };
        words
            .explained
            .features
            .iter()
            .filter(|feature| out.changed(&feature.key).is_none())
            .count()
    }

    /// The names of the features whose code is gone, on board B6.
    pub fn gone_names(&self) -> Vec<&'a str> {
        let (Some(out), Some(words)) = (self.out_of_date(), self.words) else {
            return Vec::new();
        };
        out.gone
            .iter()
            .filter_map(|key| {
                let feature = words.explained.gone.iter().find(|f| &f.key == key)?;
                Some(feature.name.as_str())
            })
            .collect()
    }

    /// What of the picture is the person's own and stays through an
    /// update: a name they gave a feature, or how they arranged it.
    fn kept(&self) -> Kept {
        let Some(words) = self.words else {
            return Kept::Nothing;
        };
        let explained = &words.explained;
        if explained
            .features
            .iter()
            .any(|feature| feature.edited.iter().any(|field| field == "name"))
        {
            Kept::Renamed
        } else if !explained.recipe_edited.is_empty() {
            Kept::Changed
        } else {
            Kept::Nothing
        }
    }
}

/// What of the person's own an update keeps, for the note on board B6.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kept {
    Nothing,
    Renamed,
    Changed,
}

/// How far along a look is, to pick the one furthest along.
fn rank(look: Look) -> u8 {
    match look {
        Look::Now => 3,
        Look::Done => 2,
        Look::Lit | Look::Later => 1,
        Look::Dim | Look::Quiet => 0,
    }
}

/// The first block of ground `g`: the one farthest from the gap.
#[cfg(test)]
fn first_block(scene: &PartsScene, g: usize) -> Option<BlockRef> {
    blocks_on(scene, g).max_by(|a, b| {
        let z = |at: &BlockRef| scene.block(*at).area.z;
        z(a).total_cmp(&z(b))
    })
}

fn blocks_on(scene: &PartsScene, g: usize) -> impl Iterator<Item = BlockRef> + '_ {
    scene.grounds[g]
        .slabs
        .iter()
        .enumerate()
        .flat_map(move |(s, slab)| {
            (0..slab.blocks.len()).map(move |b| BlockRef {
                ground: g,
                slab: s,
                block: b,
            })
        })
}

/// The faces of a box in look `look`, its own faces `base`. A feature
/// being read takes the accent look (the lit bridge's), a done one the
/// light look of the stop the reader is at.
pub fn faces(look: Look, base: Faces, colors: &PartsColors) -> Faces {
    use crate::canvas::parts_frame::mix;
    match look {
        Look::Now => Faces {
            top: colors.accent,
            left: mix(colors.canvas, colors.accent, 0.78),
            right: mix(colors.canvas, colors.accent, 0.6),
            edge: colors.accent,
        },
        Look::Done => faces_for(Look::Now, base, colors),
        other => faces_for(other, base, colors),
    }
}

// ---------------------------------------------------------------------------
// Words
// ---------------------------------------------------------------------------

/// The top line of the picture by feature: the agent's sentence about the
/// project, its name in the accent color when the sentence starts with
/// it; while the agent works, what it does.
pub fn top_line_pieces(
    mode: &ExplainedMode,
    project: &str,
    colors: &PartsColors,
    size: f32,
) -> Vec<Piece> {
    let agent = mode.agent;
    match (mode.progress, mode.words) {
        (Progress::Lights(_), _) => vec![Piece::plain(
            "a lit feature is one you walked and explained in your own words",
            colors.text,
            size,
        )
        .bold()],
        (Progress::Updating { .. }, _) => vec![
            Piece::plain(agent, colors.accent, size).bold(),
            Piece::plain("is reading what changed", colors.text, size).bold(),
        ],
        (Progress::OutOfDate(_), _) => vec![
            Piece::plain("your code changed since", colors.text, size).bold(),
            Piece::plain(agent, colors.accent, size).bold(),
            Piece::plain("explained it", colors.text, size).bold(),
        ],
        (Progress::Shown, Some(words)) => {
            let summary = words.explained.summary.trim_end_matches('.');
            match summary.strip_prefix(project) {
                Some(rest) if !project.is_empty() => vec![
                    Piece::plain(project, colors.accent, size).bold(),
                    Piece::plain(rest.trim_start(), colors.text, size).bold(),
                ],
                _ => vec![Piece::plain(summary, colors.text, size).bold()],
            }
        }
        _ => vec![
            Piece::plain(agent, colors.accent, size).bold(),
            Piece::plain(
                "is reading your code to see what this project does",
                colors.text,
                size,
            )
            .bold(),
        ],
    }
}

/// The note of a warning: the agent's words in the warning color, names
/// of code in the code font and bold, and the place under it in the
/// accent color.
pub fn warning_pieces(
    warning: &SaidWarning,
    code_names: &BTreeSet<String>,
    colors: &PartsColors,
    size: f32,
    place_size: f32,
) -> Vec<Piece> {
    let mut pieces = Vec::new();
    let mut plain = String::new();
    let flush = |plain: &mut String, pieces: &mut Vec<Piece>| {
        if !plain.is_empty() {
            pieces.push(Piece::plain(plain.trim(), colors.claim, size));
            plain.clear();
        }
    };
    for word in warning.text.split_whitespace() {
        let bare = word.trim_end_matches([',', '.', ';', ':', '!', '?']);
        if code_names.contains(bare) {
            flush(&mut plain, &mut pieces);
            pieces.push(Piece::plain(bare, colors.claim, size).mono().bold());
            let rest = &word[bare.len()..];
            if !rest.is_empty() {
                pieces.push(Piece::plain(rest, colors.claim, size));
            }
        } else {
            plain.push_str(word);
            plain.push(' ');
        }
    }
    flush(&mut plain, &mut pieces);
    pieces.push(
        Piece::plain(&warning.said(), colors.accent, place_size)
            .mono()
            .whole()
            .on_new_row(),
    );
    pieces
}

/// The notes of the agent at work: "reading this now" in the accent
/// color, and "uploading a video is explained. click it to see how it works".
pub fn reading_pieces(colors: &PartsColors, size: f32) -> Vec<Piece> {
    vec![Piece::plain("reading this now", colors.accent, size)]
}

pub fn done_pieces(name: &str, colors: &PartsColors, size: f32) -> Vec<Piece> {
    vec![Piece::plain(
        &format!(
            "{} is explained. click it to see how it works",
            name.to_lowercase()
        ),
        colors.text,
        size,
    )]
}

/// The gold note on a feature that uses a changed file: "`src/api.ts`
/// changed, so this may be out of date", with two files "`a` and `b`
/// changed", with more "`a` and 2 more files changed". Gold, as a fact
/// read from the code; the paths in the code font.
pub fn changed_pieces(paths: &[String], colors: &PartsColors, size: f32) -> Vec<Piece> {
    let gold = |text: &str| Piece::plain(text, colors.warning, size);
    let path = |text: &str| Piece::plain(text, colors.warning, size).mono().whole();
    let mut pieces = Vec::new();
    match paths {
        [] => return pieces,
        [one] => pieces.push(path(one)),
        [one, two] => pieces.extend([path(one), gold("and"), path(two)]),
        [one, rest @ ..] => {
            pieces.extend([path(one), gold(&format!("and {} more files", rest.len()))])
        }
    }
    pieces.push(gold("changed, so this may be out of date"));
    pieces
}

/// The one note on the features that did not change.
pub fn unchanged_pieces(mode: &ExplainedMode, colors: &PartsColors, size: f32) -> Vec<Piece> {
    let one = mode.unchanged_count() == 1;
    // Two sentences, each on its own row, broken where a person pauses.
    let kept = match mode.kept() {
        Kept::Nothing => None,
        Kept::Renamed if one => Some("and the name you gave it stays"),
        Kept::Renamed => Some("and the names you gave them stay"),
        Kept::Changed if one => Some("and your changes to it stay"),
        Kept::Changed => Some("and your changes to them stay"),
    };
    let lead = if one {
        "this feature didn't change"
    } else {
        "these features didn't change"
    };
    let mut pieces = vec![Piece::plain(lead, colors.text, size)];
    if let Some(kept) = kept {
        pieces.push(Piece::plain(kept, colors.text, size).on_new_row());
    }
    pieces
}

/// Under the headline of board B6, the features whose code is gone: they
/// are not on the picture, so the sentence cannot stand next to them.
/// "uploading a video is gone from the code"; two or more "are gone".
pub fn gone_pieces(mode: &ExplainedMode, colors: &PartsColors) -> Option<Vec<Piece>> {
    let names: Vec<String> = mode
        .gone_names()
        .iter()
        .map(|name| name.to_lowercase())
        .collect();
    let (verb, said) = match names.as_slice() {
        [] => return None,
        [one] => ("is", one.clone()),
        [first @ .., last] => ("are", format!("{} and {last}", first.join(", "))),
    };
    Some(vec![Piece::plain(
        &format!("{said} {verb} gone from the code"),
        colors.warning,
        MARK_SIZE,
    )])
}

/// Quiet lowercase note under the headline while a project explain, continue,
/// or update run is working.
pub const RUNNING_SAVED_NOTE: &str = "progress saves as it goes, stopping keeps what's done";

/// Quiet lowercase note under the headline of board B3 right after a project
/// explain, continue, or update run finishes cleanly.
pub const JUST_SAVED_NOTE: &str = "saved in this project";

/// Under the headline while a project explain/continue/update run is working:
/// quiet lowercase reassurance that progress is saved incrementally.
pub fn running_saved_pieces(colors: &PartsColors) -> Vec<Piece> {
    vec![Piece::plain(
        RUNNING_SAVED_NOTE,
        colors.text_quiet,
        MARK_SIZE,
    )]
}

/// Under the headline of board B3 right after an explain/continue/update run
/// finishes cleanly: quiet lowercase confirmation that it is saved.
pub fn just_saved_pieces(colors: &PartsColors) -> Vec<Piece> {
    vec![Piece::plain(JUST_SAVED_NOTE, colors.text_quiet, MARK_SIZE)]
}

/// Under the headline of board B3 after an explain run stopped early:
/// plain lowercase notice telling how much was saved and how many features
/// are left to read (issue #427, #598).
pub fn stopped_pieces(done: usize, missing: usize, colors: &PartsColors) -> Option<Vec<Piece>> {
    if missing == 0 {
        return None;
    }
    let unit = if missing == 1 { "feature" } else { "features" };
    let text = if done > 0 {
        format!("stopped early, {done} saved, {missing} {unit} left to read")
    } else {
        format!("stopped early, map saved, {missing} {unit} left to read")
    };
    Some(vec![Piece::plain(&text, colors.warning, MARK_SIZE)])
}

/// After "update it" in the key row: "about **600** tokens".
pub fn update_tail(out: &OutOfDate, colors: &PartsColors, size: f32) -> Vec<Piece> {
    vec![
        Piece::plain("about", colors.text_quiet, size),
        Piece::plain(&thousands(out.estimate), colors.text, size)
            .bold()
            .whole(),
        Piece::plain("tokens", colors.text_quiet, size),
    ]
}

/// 3000 as "3,000".
fn thousands(number: u64) -> String {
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

/// When the gold edge of board B6 arrives: after the picture stands, as
/// the notes come.
const EDGE_START: f32 = 3.2;
const EDGE_LEN: f32 = 0.5;

/// The gold edge around a feature that uses a changed file: a soft glow
/// and a thin line along the top of its ground.
pub fn edge_ops(
    ops: &mut Vec<DrawOp>,
    scene: &PartsScene,
    view: &FrameView,
    g: usize,
    colors: &PartsColors,
    t: f32,
    reduce_motion: bool,
) {
    let alpha = if reduce_motion {
        1.0
    } else {
        crate::anim::ease_out_cubic(crate::anim::motion::span(t, EDGE_START, EDGE_LEN))
    };
    if alpha <= 0.0 {
        return;
    }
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
        width: 8.0,
        color: colors.warning.opacity(0.16 * alpha),
        what: Thing::Edge(g),
    });
    ops.push(DrawOp::Ring {
        points: ring,
        width: 2.0,
        color: colors.warning.opacity(alpha),
        what: Thing::Edge(g),
    });
}

// ---------------------------------------------------------------------------
// Drawing
// ---------------------------------------------------------------------------

/// A feature's name lies on the ground, so its letters grow and shrink
/// with the picture: their size in scene units. At the first view of the
/// usual window this is about 20 pixels.
pub const NAME_SIZE: f32 = 24.0;
/// The name's line, for its size.
const NAME_LINE: f32 = 1.3;
/// Between the strip's far edge and the top of the name, and between the
/// name and the first block, in scene units.
const NAME_TOP_GAP: f32 = 6.0;
const NAME_BLOCK_GAP: f32 = 16.0;
/// Between the strip's side and the name's left end.
const NAME_SIDE_GAP: f32 = 6.0;

/// Where a name runs at the first view, in scene units on the ground: one
/// step to the right on the screen, and one step up.
fn name_steps() -> ((f32, f32), (f32, f32)) {
    let camera = crate::canvas::parts_frame::FIRST_CAMERA;
    let (sin_turn, cos_turn) = camera.turn.to_radians().sin_cos();
    let sin_tilt = camera.tilt.to_radians().sin();
    (
        (cos_turn, -sin_turn),
        (sin_turn / sin_tilt, cos_turn / sin_tilt),
    )
}

/// Measures text before a window exists, on the wide side of the app's
/// faces, so that room made with it is enough.
pub struct WideMeasure;

impl Measure for WideMeasure {
    fn width(&self, text: &str, size: f32, weight: FontWeight, mono: bool) -> f32 {
        let per = if mono || weight == FontWeight::BOLD {
            0.62
        } else {
            0.58
        };
        text.chars().count() as f32 * size * per
    }
}

/// The width and height of a feature's name, in scene units.
fn name_size(name: &str, measure: &dyn Measure) -> (f32, f32) {
    let width = measure.width(name, FEATURE_NAME_SIZE, FontWeight::BOLD, false) / FEATURE_NAME_SIZE
        * NAME_SIZE;
    (width, NAME_SIZE * NAME_LINE)
}

/// The room, along `z`, that `feature`'s name needs at the far end of its
/// strip, for `layout_features::build_feature_strips`: the name runs to
/// the right on the screen, which on the ground is toward the gap.
pub fn name_depth(feature: &und_core::explain::Feature, measure: &dyn Measure) -> f32 {
    let (width, height) = name_size(&feature.name.to_lowercase(), measure);
    let (right, up) = name_steps();
    let reach = NAME_TOP_GAP + height * up.1 - width * right.1;
    // A block's roof stands above its foot: on the screen it reaches as
    // far up as a foot that far along `z` on the ground.
    let camera = crate::canvas::parts_frame::FIRST_CAMERA;
    let tallest =
        und_core::layout_parts::BlockSize::Long.height() * camera.tilt.to_radians().cos() * up.1;
    reach + tallest + NAME_BLOCK_GAP - und_core::layout_parts::GROUND_MARGIN
}

/// Where the name of the feature of ground `g` lies on the screen: the
/// top left of its text, and its letter size in pixels. Every look puts
/// a feature's name here, so the keys and the typed line beside a name
/// need nothing of their own for a look.
pub fn name_place(
    scene: &PartsScene,
    view: &FrameView,
    g: usize,
    name: &str,
    measure: &dyn Measure,
) -> (Pt, f32) {
    let (_, up) = name_steps();
    let a = scene.grounds[g].area;
    let (_, height) = name_size(name, measure);
    let corner = view.at(
        a.x + NAME_SIDE_GAP + height * up.0,
        a.y + a.height,
        a.z + a.depth - NAME_TOP_GAP,
    );
    (corner, NAME_SIZE * view.scale)
}

/// The line height of a feature's name, for its letter size.
pub fn name_line(size: f32) -> f32 {
    size * NAME_LINE
}

/// `true` when the person gave the feature its name.
pub fn renamed(feature: &und_core::explain::Feature) -> bool {
    feature.edited.iter().any(|field| field == "name")
}

/// Each feature's name, lying on its strip at the far end, in white bold,
/// or in the accent color when the person gave it (the "yours" layer):
/// its left end on the strip, its top at the far edge. The strip leaves
/// it room (`name_depth`); a long name reaches over the far ends of the
/// strips behind, where no block stands. `typed` is a name being typed in
/// place of the name of its ground.
#[allow(clippy::too_many_arguments, reason = "the names and where they go")]
pub fn feature_name_ops(
    ops: &mut Vec<DrawOp>,
    scene: &PartsScene,
    view: &FrameView,
    words: &FeatureWords,
    colors: &PartsColors,
    measure: &dyn Measure,
    typed: Option<(usize, &str)>,
    alpha: impl Fn(usize) -> f32,
) -> Vec<(usize, gpui::Bounds<f32>)> {
    let mut boxes = Vec::new();
    for (g, ground) in scene.grounds.iter().enumerate() {
        let Some(feature) = ground.feature.and_then(|f| words.explained.features.get(f)) else {
            continue;
        };
        let opacity = alpha(g);
        if opacity <= 0.0 {
            continue;
        }
        let shown = feature.name.to_lowercase();
        // The typed line lies where the name lies.
        let (corner, size) = name_place(scene, view, g, &shown, measure);
        let (name, color) = match typed {
            Some((at, text)) if at == g => (text.to_string(), colors.text),
            _ if renamed(feature) => (shown, colors.accent),
            _ => (shown, colors.text),
        };
        boxes.push((
            g,
            gpui::Bounds {
                origin: corner,
                size: gpui::size(
                    measure.width(&name, size, FontWeight::BOLD, false),
                    name_line(size),
                ),
            },
        ));
        ops.push(DrawOp::Text {
            text: name,
            at: corner,
            size,
            line_height: name_line(size),
            color: color.opacity(opacity),
            weight: FontWeight::BOLD,
            mono: false,
            halo: None,
            what: Thing::FeatureName(g),
        });
    }
    boxes
}

/// The stub of a warning: a short bar in the warning color lying on the
/// strip beside its block, toward the gap, with a dot at its free end.
/// Returns the dot, where the note's line starts.
pub fn stub_ops(
    ops: &mut Vec<DrawOp>,
    scene: &PartsScene,
    view: &FrameView,
    warning: &SaidWarning,
    number: usize,
    colors: &PartsColors,
) -> Pt {
    let area = stub_area(scene, warning);
    let what = Thing::Stub(number);
    let corners = |y: f32| {
        [
            view.at(area.x, y, area.z),
            view.at(area.x + area.width, y, area.z),
            view.at(area.x + area.width, y, area.z + area.depth),
            view.at(area.x, y, area.z + area.depth),
        ]
    };
    let low = corners(area.y);
    let high = corners(area.y + area.height);
    // Red: what the agent claims is wrong, apart from the facts in gold.
    let warm = colors.claim;
    // Its two faces toward the viewer, then its top.
    for (k, shade) in [(0usize, 0.55), (1usize, 0.7)] {
        let (a, b) = (k, (k + 1) % 4);
        ops.push(DrawOp::Polygon {
            points: vec![low[a], low[b], high[b], high[a]],
            fill: crate::canvas::parts_frame::mix(colors.canvas, warm, shade),
            edge: None,
            what,
        });
    }
    ops.push(DrawOp::Polygon {
        points: high.to_vec(),
        fill: warm,
        edge: None,
        what,
    });
    let dot = stub_dot(scene, view, warning);
    ops.push(DrawOp::Ellipse {
        center: dot,
        rx: 3.5,
        ry: 3.5,
        color: colors.white,
        what,
    });
    dot
}

/// The free end of a warning's stub on the screen, where its note's line
/// starts.
pub fn stub_dot(scene: &PartsScene, view: &FrameView, warning: &SaidWarning) -> Pt {
    let area = stub_area(scene, warning);
    view.at(area.x + area.width / 2.0, area.y + area.height, area.z)
}

/// Where a warning's stub lies in the scene.
fn stub_area(scene: &PartsScene, warning: &SaidWarning) -> Box3 {
    let block = scene.block(warning.block).area;
    let ground = scene.grounds[warning.block.ground].area;
    // Beside the block on its low-x side, where the strip has its lanes,
    // from the block's near end toward the gap, kept on the strip.
    let x = (block.x - BRIDGE_WIDTH * 1.5).max(ground.x + 2.0);
    let mut end = (block.z - STUB_LENGTH).max(ground.z + 4.0);
    // It stops short of a block behind, so its dot, where the note's line
    // starts, lies on no other block or name.
    let warned = scene.grounds[warning.block.ground].slabs[warning.block.slab].area;
    for slab in &scene.grounds[warning.block.ground].slabs {
        let a = slab.area;
        let (near, overlaps) = if a == warned {
            // Its own slab: only the blocks behind the warned one.
            let behind = slab
                .blocks
                .iter()
                .map(|other| other.area)
                .filter(|other| other.z + other.depth <= block.z + 1e-3)
                .filter(|other| other.x < x + BRIDGE_WIDTH + 6.0 && x < other.x + other.width + 6.0)
                .map(|other| other.z + other.depth)
                .fold(f32::MIN, f32::max);
            (behind, behind > f32::MIN)
        } else {
            (
                a.z + a.depth,
                a.z + a.depth <= block.z && a.x < x + BRIDGE_WIDTH + 6.0 && x < a.x + a.width + 6.0,
            )
        };
        // The dot in the middle of the usual gap between two rows.
        if overlaps && near + 22.0 > end {
            end = near + 22.0;
        }
    }
    Box3 {
        x,
        y: ground.y + ground.height,
        z: end,
        width: BRIDGE_WIDTH,
        height: STUB_HEIGHT,
        depth: block.z + block.depth * 0.5 - end,
    }
}

/// Which ground of each side draws the side's name, on a picture by
/// feature: the first of the side. `None` for grounds that do not.
pub fn names_side(scene: &PartsScene, g: usize) -> Option<Box3> {
    // Areas of a project with no server stand for no part: no part name.
    if areas_only(scene) {
        return None;
    }
    let side: GroundSide = scene.grounds[g].side;
    let first = scene
        .grounds
        .iter()
        .position(|ground| ground.side == side)?;
    if first != g {
        return None;
    }
    let mut low = [f32::MAX; 3];
    let mut high = [f32::MIN; 3];
    for ground in scene.grounds.iter().filter(|ground| ground.side == side) {
        let a = ground.area;
        for (k, (from, length)) in [(a.x, a.width), (a.y, a.height), (a.z, a.depth)]
            .into_iter()
            .enumerate()
        {
            low[k] = low[k].min(from);
            high[k] = high[k].max(from + length);
        }
    }
    Some(Box3 {
        x: low[0],
        y: low[1],
        z: low[2],
        width: high[0] - low[0],
        height: high[1] - low[1],
        depth: high[2] - low[2],
    })
}

/// `true` when the scene is a picture by feature.
pub fn by_feature(scene: &PartsScene) -> bool {
    scene.grounds.iter().any(|ground| ground.feature.is_some())
}

/// True for a picture by feature of a project with no server, laid out as
/// areas (`build_feature_areas`): every ground is a feature's and there is
/// no bridge. Such a project has no exact picture to show instead.
pub fn areas_only(scene: &PartsScene) -> bool {
    !scene.grounds.is_empty()
        && scene.bridges.is_empty()
        && scene.grounds.iter().all(|ground| ground.feature.is_some())
}

/// Projects by feature for the tests and the check pictures: a project
/// scanned in a folder of its own, with a canned answer of an agent
/// stored.
#[cfg(test)]
pub(crate) mod sample {
    use std::fs;
    use std::path::{Path, PathBuf};

    use und_core::explain::{apply_features, Explained, Note, NoteKind};
    use und_core::layout_features::build_feature_strips;
    use und_core::layout_parts::{build_parts, PartsScene};
    use und_core::requests::requests_in_store;
    use und_core::store::Store;
    use und_core::view::GraphIndex;
    use und_core::{scan, ScanOptions};

    use super::FeatureWords;
    use crate::canvas::parts_frame::{Measure, PartsWords};

    /// A picture by feature, and the exact picture of the same project.
    pub struct FeaturePicture {
        pub scene: PartsScene,
        pub words: PartsWords,
        pub said: FeatureWords,
        pub exact: PartsScene,
        pub exact_words: PartsWords,
        /// The same answer, found on the exact picture.
        pub exact_said: FeatureWords,
    }

    fn copy_folder(from: &Path, to: &Path) {
        fs::create_dir_all(to).unwrap();
        for entry in fs::read_dir(from).unwrap() {
            let entry = entry.unwrap();
            let target = to.join(entry.file_name());
            if entry.file_type().unwrap().is_dir() {
                copy_folder(&entry.path(), &target);
            } else {
                fs::copy(entry.path(), target).unwrap();
            }
        }
    }

    /// The folder of the repository's own files.
    fn repository() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
    }

    /// How the features of a sample are laid out.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum Arrange {
        Strips,
        Islands,
        /// As the app builds it (`parts_looks::feature_scene`).
        Building,
    }

    /// Scans `root` and stores `answer`; `change` may change what was
    /// stored before the picture is made.
    fn picture_of(
        root: &Path,
        answer: &str,
        project: &str,
        measure: &dyn Measure,
        change: impl FnOnce(&mut Explained),
    ) -> FeaturePicture {
        arranged(root, answer, project, measure, Arrange::Strips, change)
    }

    fn arranged(
        root: &Path,
        answer: &str,
        project: &str,
        measure: &dyn Measure,
        arrange: Arrange,
        change: impl FnOnce(&mut Explained),
    ) -> FeaturePicture {
        let db = root.with_extension("db");
        let _ = fs::remove_file(&db);
        scan(&ScanOptions {
            root: root.to_path_buf(),
            db_path: Some(db.clone()),
            force: true,
        })
        .expect("the project scans");
        let mut store = Store::open(&db).unwrap();
        apply_features(&mut store, answer, "Claude Code").expect("the answer is stored");
        let mut explained = store.explained().unwrap().expect("features are stored");
        change(&mut explained);
        let index = GraphIndex::new(store.load_graph().unwrap());
        let requests = requests_in_store(&index, &store).unwrap();
        drop(store);
        let _ = fs::remove_file(&db);
        let depth = |feature: &und_core::explain::Feature| super::name_depth(feature, measure);
        let scene = match arrange {
            Arrange::Strips => build_feature_strips(&index, &requests, &explained, &depth),
            Arrange::Islands => und_core::layout_islands::build_feature_islands(
                &index, &requests, &explained, &depth,
            ),
            Arrange::Building => {
                und_core::layout_building::build_feature_building(&index, &explained, &|_| 0.0)
            }
        }
        .expect("the features fit");
        let exact = build_parts(&index, &requests).expect("the exact picture");
        FeaturePicture {
            words: PartsWords::of(&index, &scene, project),
            said: FeatureWords::of(&index, &scene, &explained),
            exact_words: PartsWords::of(&index, &exact, project),
            exact_said: FeatureWords::of(&index, &exact, &explained),
            scene,
            exact,
        }
    }

    fn folder(name: &str) -> PathBuf {
        static COUNT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let number = COUNT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        std::env::temp_dir().join(format!(
            "und-features-{name}-{}-{number}",
            std::process::id()
        ))
    }

    /// `fixtures/webapp` with the canned answer `good.json`; with
    /// `warning`, the agent also warns about `listScans`.
    pub fn webapp(name: &str, warning: bool, measure: &dyn Measure) -> FeaturePicture {
        let root = folder(name);
        let _ = fs::remove_dir_all(&root);
        copy_folder(&repository().join("fixtures/webapp"), &root);
        let answer =
            fs::read_to_string(repository().join("crates/core/tests/explain/good.json")).unwrap();
        let picture = picture_of(&root, &answer, "scan-videos", measure, |explained| {
            if warning {
                let past = explained
                    .features
                    .iter_mut()
                    .find(|feature| feature.key == "looking-at-past-scans")
                    .expect("the feature of past scans");
                past.body.notes.push(Note {
                    at: "src/api.ts#listScans".to_string(),
                    line: 21,
                    kind: NoteKind::Warning,
                    text: "older scans never show, listScans asks for ten at most".to_string(),
                });
            }
        });
        let _ = fs::remove_dir_all(&root);
        picture
    }

    /// `fixtures/webapp` with the canned answer `good.json`, laid out as
    /// `arrange`, after `change` changed what the map says (say, which
    /// files changed since).
    pub fn webapp_with(
        name: &str,
        arrange: Arrange,
        measure: &dyn Measure,
        change: impl FnOnce(&mut Explained),
    ) -> FeaturePicture {
        let root = folder(name);
        let _ = fs::remove_dir_all(&root);
        copy_folder(&repository().join("fixtures/webapp"), &root);
        let answer =
            fs::read_to_string(repository().join("crates/core/tests/explain/good.json")).unwrap();
        let picture = arranged(&root, &answer, "scan-videos", measure, arrange, change);
        let _ = fs::remove_dir_all(&root);
        picture
    }

    /// Marks `paths` as changed since the agent explained feature `key`.
    pub fn changed(explained: &mut Explained, key: &str, paths: &[&str]) {
        let feature = explained
            .features
            .iter_mut()
            .find(|feature| feature.key == key)
            .expect("the feature");
        feature.stale_files = paths.iter().map(|path| path.to_string()).collect();
    }

    /// Takes feature `key` off the picture, as when its code is gone.
    pub fn gone(explained: &mut Explained, key: &str) {
        let at = explained
            .features
            .iter()
            .position(|feature| feature.key == key)
            .expect("the feature");
        let mut feature = explained.features.remove(at);
        feature.gone = true;
        explained.recipe.order.retain(|k| k != key);
        if explained.recipe.lead == key {
            explained.recipe.lead = explained.recipe.order.first().cloned().unwrap_or_default();
        }
        explained.gone.push(feature);
    }

    /// A project with no server, laid out as areas: `"typescript"`,
    /// `"rust"` or `"eight"` (`parts::sample::areas`). It has no exact
    /// picture: `exact` is the same scene.
    pub fn areas(name: &str) -> FeaturePicture {
        let (_, picture) = crate::canvas::parts::sample::areas(name);
        let features = picture.features.expect("features");
        FeaturePicture {
            exact: features.scene.clone(),
            exact_words: features.words.clone(),
            exact_said: features.said.clone(),
            scene: features.scene,
            words: features.words,
            said: features.said,
        }
    }

    /// A web app of `count` files with two senders each and a server that
    /// answers them, and one feature for each file.
    pub fn many(count: usize, measure: &dyn Measure) -> FeaturePicture {
        let names: Vec<String> = (0..count).map(|k| format!("doing thing {k}")).collect();
        named(&names, measure)
    }

    /// `many`, with the features named `names`.
    pub fn named(names: &[String], measure: &dyn Measure) -> FeaturePicture {
        let count = names.len();
        let root = folder("many");
        let _ = fs::remove_dir_all(&root);
        let mut server = String::from("from fastapi import FastAPI\n\napp = FastAPI()\n\n");
        let mut features = Vec::new();
        let write = |path: &str, text: &str| {
            let file = root.join(path);
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(file, text).unwrap();
        };
        write(
            "web/package.json",
            "{ \"name\": \"web\", \"dependencies\": { \"react\": \"^19.0.0\" } }\n",
        );
        write(
            "server/pyproject.toml",
            "[project]\nname = \"server\"\nversion = \"0.1.0\"\ndependencies = [\"fastapi>=0.115\"]\n",
        );
        for (file, name) in names.iter().enumerate() {
            let mut web = String::new();
            for function in 0..2 {
                web.push_str(&format!(
                    "export async function f{file}_{function}() {{\n  await fetch('/r{file}/{function}');\n}}\n"
                ));
                server.push_str(&format!(
                    "@app.get(\"/r{file}/{function}\")\ndef h{file}_{function}():\n    pass\n\n"
                ));
            }
            write(&format!("web/src/f{file:02}.ts"), &web);
            features.push(format!(
                "{{ \"name\": \"{name}\", \"about\": \"thing {file}\", \"functions\": [\"web/src/f{file:02}.ts#f{file}_0\", \"web/src/f{file:02}.ts#f{file}_1\"], \"requests\": [\"GET /r{file}/0\", \"GET /r{file}/1\"] }}"
            ));
        }
        write("server/app.py", &server);
        let answer = format!(
            "{{ \"summary\": \"web keeps {count} things\", \"features\": [{}] }}",
            features.join(", ")
        );
        let picture = picture_of(&root, &answer, "web", measure, |_| {});
        let _ = fs::remove_dir_all(&root);
        picture
    }
}

#[cfg(test)]
mod tests {
    use gpui::FontWeight;

    use super::sample::{self, FeaturePicture};
    use super::*;
    use crate::canvas::parts_frame::{
        build_frame, Frame, FrameInput, Measure, NoteKind, PartsMode, FIRST_CAMERA,
    };
    use crate::theme::ThemeTokens;
    use und_core::explain::Explained;
    use und_core::layout_parts::SlabRef;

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

    /// The projects with no server, made once.
    fn areas(name: &str) -> &'static FeaturePicture {
        static PICTURES: std::sync::OnceLock<Vec<(&'static str, FeaturePicture)>> =
            std::sync::OnceLock::new();
        let all = PICTURES.get_or_init(|| {
            ["typescript", "rust", "eight"]
                .into_iter()
                .map(|name| (name, sample::areas(name)))
                .collect()
        });
        &all.iter().find(|(n, _)| *n == name).expect("a sample").1
    }

    fn webapp() -> &'static FeaturePicture {
        static PICTURE: std::sync::OnceLock<FeaturePicture> = std::sync::OnceLock::new();
        PICTURE.get_or_init(|| sample::webapp("frame", true, &CharMeasure))
    }

    fn frame(
        scene: &PartsScene,
        words: &crate::canvas::parts_frame::PartsWords,
        mode: ExplainedMode,
        t: f32,
        reduce_motion: bool,
    ) -> Frame {
        frame_from(scene, words, mode, t, reduce_motion, FIRST_CAMERA)
    }

    fn frame_from(
        scene: &PartsScene,
        words: &crate::canvas::parts_frame::PartsWords,
        mode: ExplainedMode,
        t: f32,
        reduce_motion: bool,
        camera: crate::canvas::stack::StackCamera,
    ) -> Frame {
        let colors = PartsColors::of(&ThemeTokens::static_noir());
        build_frame(
            &FrameInput {
                scene,
                words,
                camera,
                colors: &colors,
                size: (1424.0, 838.0),
                t,
                reduce_motion,
                pointer: None,
                press: None,
                follow: [None; 3],
                mode: PartsMode {
                    explained: Some(mode),
                    ..PartsMode::default()
                },
            },
            &CharMeasure,
        )
    }

    fn shown(picture: &FeaturePicture) -> Frame {
        let mode = ExplainedMode {
            agent: "Claude Code",
            words: Some(&picture.said),
            progress: Progress::Shown,
        };
        frame(&picture.scene, &picture.words, mode, 30.0, true)
    }

    fn texts(frame: &Frame, what: impl Fn(Thing) -> bool) -> Vec<String> {
        frame
            .ops
            .iter()
            .filter(|op| what(op.what()))
            .filter_map(|op| match op {
                DrawOp::Text { text, .. } => Some(text.clone()),
                _ => None,
            })
            .collect()
    }

    fn drawn(frame: &Frame, what: Thing) -> bool {
        frame.ops.iter().any(|op| op.what() == what)
    }

    /// The top face of a box: its lightest polygon.
    fn top_of(frame: &Frame, what: Thing) -> Option<gpui::Hsla> {
        frame
            .ops
            .iter()
            .filter_map(|op| match op {
                DrawOp::Polygon { fill, what: w, .. } if *w == what => Some(*fill),
                _ => None,
            })
            .max_by(|a, b| a.l.total_cmp(&b.l))
    }

    fn ground_of(picture: &FeaturePicture, key: &str) -> usize {
        let feature = picture
            .said
            .explained
            .features
            .iter()
            .position(|f| f.key == key)
            .unwrap();
        picture
            .scene
            .grounds
            .iter()
            .position(|ground| ground.feature == Some(feature))
            .unwrap()
    }

    fn blocks_of_ground(picture: &FeaturePicture, g: usize) -> Vec<BlockRef> {
        blocks_on(&picture.scene, g).collect()
    }

    #[test]
    fn each_feature_lies_on_its_strip_with_its_name_and_no_slab() {
        let picture = webapp();
        let frame = shown(picture);
        let strips: Vec<usize> = (0..picture.scene.grounds.len())
            .filter(|&g| picture.scene.grounds[g].feature.is_some())
            .collect();
        assert_eq!(strips.len(), 3);
        for &g in &strips {
            assert!(drawn(&frame, Thing::Ground(g)));
            let feature = picture.scene.grounds[g].feature.unwrap();
            assert_eq!(
                texts(&frame, |what| what == Thing::FeatureName(g)),
                [picture.said.explained.features[feature].name.to_lowercase()]
            );
            for (s, slab) in picture.scene.grounds[g].slabs.iter().enumerate() {
                assert!(!slab.drawn);
                let at = SlabRef { ground: g, slab: s };
                assert!(!drawn(&frame, Thing::Slab(at)), "no slab on a strip");
                assert!(
                    !drawn(&frame, Thing::FileName(at)),
                    "no file name on a strip"
                );
            }
        }
        // The part names, once each.
        let names = texts(&frame, |what| matches!(what, Thing::GroundName(_)));
        assert_eq!(names, ["web app", "server"]);
        // The headline is the agent's; who wrote it shows only on hover.
        let line = texts(&frame, |what| what == Thing::TopLine).join(" ");
        assert!(line.starts_with("scan-videos lets you"), "{line}");
        assert_eq!(texts(&frame, |what| what == Thing::Mark).join(" "), "");
        // With no way to walk, the keys for the exact map, make it yours, and add visual.
        assert_eq!(
            texts(&frame, |what| matches!(what, Thing::KeyWords(_))),
            ["Exact map", "Make it yours", "Add visual"]
        );
    }

    #[test]
    fn a_warning_draws_its_stub_its_words_and_its_place() {
        let picture = webapp();
        let frame = shown(picture);
        assert!(drawn(&frame, Thing::Stub(0)));
        let note = texts(&frame, |what| what == Thing::Note(NoteKind::Said(0)));
        assert!(
            note.join(" ").ends_with("line 21 of src/api.ts"),
            "{note:?}"
        );
        assert!(note.contains(&"listScans".to_string()), "{note:?}");
        // The code name is in the code font.
        let mono = frame.ops.iter().any(|op| {
            matches!(op, DrawOp::Text { text, mono: true, what: Thing::Note(NoteKind::Said(0)), .. } if text == "listScans")
        });
        assert!(mono);
        // The stub stands beside its block, on that block's strip.
        let warning = &picture.said.warnings[0];
        assert_eq!(
            picture.scene.grounds[warning.block.ground].feature,
            Some(warning.feature)
        );

        let plain = sample::webapp("plain", false, &CharMeasure);
        let frame = shown(&plain);
        assert!(!frame
            .ops
            .iter()
            .any(|op| matches!(op.what(), Thing::Stub(_))));
        assert!(!frame
            .ops
            .iter()
            .any(|op| matches!(op.what(), Thing::Note(NoteKind::Said(_)))));
    }

    #[test]
    fn while_the_agent_looks_for_features_every_box_is_dim() {
        let picture = webapp();
        let mode = ExplainedMode {
            agent: "Claude Code",
            words: None,
            progress: Progress::Waiting,
        };
        let waiting = frame(&picture.exact, &picture.exact_words, mode, 30.0, false);
        let normal = {
            let colors = PartsColors::of(&ThemeTokens::static_noir());
            build_frame(
                &FrameInput {
                    scene: &picture.exact,
                    words: &picture.exact_words,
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
            )
        };
        for (at, _) in blocks_of(&picture.exact) {
            let what = Thing::Block(at);
            assert!(top_of(&waiting, what).unwrap().l < top_of(&normal, what).unwrap().l);
        }
        let line = texts(&waiting, |what| what == Thing::TopLine).join(" ");
        assert_eq!(
            line,
            "Claude Code is reading your code to see what this project does"
        );
        assert!(!drawn(&waiting, Thing::Mark), "no words of the agent yet");
        // The light still travels on the bridges.
        assert!(waiting
            .ops
            .iter()
            .any(|op| matches!(op.what(), Thing::Light(_))));
    }

    #[test]
    fn the_feature_being_read_is_lit_and_a_done_one_has_its_check() {
        let picture = webapp();
        let done = vec!["uploading-a-video".to_string()];
        let mode = ExplainedMode {
            agent: "Claude Code",
            words: Some(&picture.said),
            progress: Progress::Reading {
                key: "looking-at-past-scans",
                done: &done,
            },
        };
        let frame = frame(&picture.scene, &picture.words, mode, 30.0, true);
        let normal = shown(picture);
        let reading = ground_of(picture, "looking-at-past-scans");
        let finished = ground_of(picture, "uploading-a-video");
        let waiting = ground_of(picture, "keeping-scans-on-the-server");
        let light = |frame: &Frame, at: BlockRef| top_of(frame, Thing::Block(at)).unwrap().l;
        for at in blocks_of_ground(picture, reading) {
            assert!(light(&frame, at) > light(&normal, at), "being read is lit");
        }
        for at in blocks_of_ground(picture, finished) {
            assert!(light(&frame, at) > light(&normal, at), "done is light");
        }
        for at in blocks_of_ground(picture, waiting) {
            assert!(
                light(&frame, at) < light(&normal, at),
                "not read yet is dim"
            );
        }
        // Being read takes the accent look, done the light one.
        let reading_top =
            top_of(&frame, Thing::Block(blocks_of_ground(picture, reading)[0])).unwrap();
        let done_top =
            top_of(&frame, Thing::Block(blocks_of_ground(picture, finished)[0])).unwrap();
        assert!(reading_top.s > done_top.s);
        assert_eq!(
            texts(&frame, |what| what == Thing::Note(NoteKind::Reading)).join(" "),
            "reading this now"
        );
        assert_eq!(
            texts(&frame, |what| what == Thing::Note(NoteKind::Finished)).join(" "),
            "uploading a video is explained. click it to see how it works"
        );
        assert!(drawn(&frame, Thing::Check(finished)));
        assert!(!drawn(&frame, Thing::Check(reading)));
        // The check stands on the strip's first block.
        let first = first_block(&picture.scene, finished).unwrap();
        let view = frame.view.unwrap();
        let foot = crate::canvas::parts_frame::flag_foot(&view, &picture.scene.block(first).area);
        assert!(frame.ops.iter().any(|op| matches!(op, DrawOp::Line { from, what: Thing::Check(_), .. } if (from.x - foot.x).abs() < 0.5 && (from.y - foot.y).abs() < 0.5)));
        // The agent's warning waits for the end of the run.
        assert!(!frame
            .ops
            .iter()
            .any(|op| matches!(op.what(), Thing::Stub(_))));
    }

    #[test]
    fn while_waiting_the_picture_stays_readable() {
        let picture = webapp();
        let colors = PartsColors::of(&ThemeTokens::static_noir());
        let mode = ExplainedMode {
            agent: "Claude Code",
            words: None,
            progress: Progress::Waiting,
        };
        let waiting = frame(&picture.exact, &picture.exact_words, mode, 30.0, true);
        let normal = build_frame(
            &FrameInput {
                scene: &picture.exact,
                words: &picture.exact_words,
                camera: FIRST_CAMERA,
                colors: &colors,
                size: (1424.0, 838.0),
                t: 30.0,
                reduce_motion: true,
                pointer: None,
                press: None,
                follow: [None; 3],
                mode: PartsMode::default(),
            },
            &CharMeasure,
        );
        for (at, _) in blocks_of(&picture.exact) {
            let what = Thing::Block(at);
            let (w, n) = (
                top_of(&waiting, what).unwrap(),
                top_of(&normal, what).unwrap(),
            );
            // At least 40 % of the way from the canvas to its own look.
            assert!(
                w.l >= colors.canvas.l + 0.4 * (n.l - colors.canvas.l),
                "{at:?}: {:.3} against {:.3}",
                w.l,
                n.l
            );
        }
    }

    #[test]
    fn the_done_note_covers_no_block_bridge_tag_or_name() {
        let picture = webapp();
        let done = vec!["uploading-a-video".to_string()];
        let colors = PartsColors::of(&ThemeTokens::static_noir());
        let measure =
            crate::canvas::parts_svg::FontMeasure::new(&crate::canvas::parts_svg::fonts_folder());
        for (key, size) in [
            ("looking-at-past-scans", (1100.0, 720.0)),
            ("looking-at-past-scans", (1424.0, 838.0)),
            ("keeping-scans-on-the-server", (1100.0, 720.0)),
            ("keeping-scans-on-the-server", (1424.0, 838.0)),
        ] {
            let mode = ExplainedMode {
                agent: "Claude Code",
                words: Some(&picture.said),
                progress: Progress::Reading { key, done: &done },
            };
            let frame = build_frame(
                &FrameInput {
                    scene: &picture.scene,
                    words: &picture.words,
                    camera: FIRST_CAMERA,
                    colors: &colors,
                    size,
                    t: 30.0,
                    reduce_motion: true,
                    pointer: None,
                    press: None,
                    follow: [None; 3],
                    mode: PartsMode {
                        explained: Some(mode),
                        ..PartsMode::default()
                    },
                },
                &measure,
            );
            let note: Vec<gpui::Bounds<f32>> = frame
                .ops
                .iter()
                .filter(|op| op.what() == Thing::Note(NoteKind::Finished))
                .filter_map(letters_of)
                .collect();
            assert!(!note.is_empty(), "the done note is drawn");
            for op in &frame.ops {
                let shape: Option<Vec<Pt>> = match op {
                    DrawOp::Polygon {
                        points,
                        what: Thing::Block(_) | Thing::Bridge(_),
                        ..
                    } => Some(points.clone()),
                    _ if matches!(
                        op.what(),
                        Thing::Tag(_) | Thing::BlockName(_) | Thing::FeatureName(_)
                    ) =>
                    {
                        letters_of(op).map(|b| {
                            vec![
                                b.origin,
                                gpui::point(b.origin.x + b.size.width, b.origin.y),
                                gpui::point(b.origin.x + b.size.width, b.origin.y + b.size.height),
                                gpui::point(b.origin.x, b.origin.y + b.size.height),
                            ]
                        })
                    }
                    _ => None,
                };
                let Some(shape) = shape else { continue };
                for word in &note {
                    assert!(
                        !meets(*word, &shape),
                        "{key}: the done note on {:?}",
                        op.what()
                    );
                }
            }
        }
    }

    #[test]
    fn with_less_motion_the_final_state_is_drawn_at_once() {
        let picture = webapp();
        let mode = ExplainedMode {
            agent: "Claude Code",
            words: Some(&picture.said),
            progress: Progress::Shown,
        };
        let early = frame(&picture.scene, &picture.words, mode, 0.0, true);
        let late = frame(&picture.scene, &picture.words, mode, 30.0, true);
        assert_eq!(early.ops.len(), late.ops.len());
        assert!(!early
            .ops
            .iter()
            .any(|op| matches!(op.what(), Thing::Light(_))));
        let note = texts(&early, |what| what == Thing::Note(NoteKind::Said(0)));
        assert!(!note.is_empty(), "the note is there at once");
    }

    #[test]
    fn features_without_a_server_draw_without_panics() {
        use und_core::layout_features::{place_feature_areas, AreaBlock, FeatureArea};
        use und_core::layout_parts::{BlockRole, BlockSize, PartsBlock};
        use und_core::parts::PartKind;
        let picture = webapp();
        // Two areas of the web app's blocks, and no server.
        let blocks: Vec<(usize, PartsBlock)> = picture
            .scene
            .grounds
            .iter()
            .filter(|ground| ground.feature.is_some())
            .flat_map(|ground| ground.slabs.iter())
            .flat_map(|slab| {
                slab.blocks
                    .iter()
                    .map(move |block| (slab.file, block.clone()))
            })
            .collect();
        let areas: Vec<FeatureArea> = (0..2)
            .map(|feature| FeatureArea {
                feature,
                part: picture.scene.grounds[0].part,
                kind: PartKind::WebApp,
                name: "Web app".to_string(),
                blocks: blocks
                    .iter()
                    .skip(feature)
                    .step_by(2)
                    .map(|(file, block)| AreaBlock {
                        file: *file,
                        block: PartsBlock {
                            role: BlockRole::Used,
                            size: BlockSize::Short,
                            ..block.clone()
                        },
                    })
                    .collect(),
                left_out_functions: 0,
                aside: 0.0,
                name_depth: und_core::layout_features::NAME_DEPTH,
            })
            .collect();
        let scene = place_feature_areas(&areas);
        assert!(scene.bridges.is_empty());
        let words = crate::canvas::parts_frame::PartsWords {
            grounds: vec!["web app".to_string(); scene.grounds.len()],
            kinds: vec![PartKind::WebApp; scene.grounds.len()],
            files: scene
                .grounds
                .iter()
                .map(|g| vec![String::new(); g.slabs.len()])
                .collect(),
            file_ids: scene
                .grounds
                .iter()
                .map(|g| vec![String::new(); g.slabs.len()])
                .collect(),
            blocks: scene
                .grounds
                .iter()
                .map(|g| {
                    g.slabs
                        .iter()
                        .map(|s| vec!["f".to_string(); s.blocks.len()])
                        .collect()
                })
                .collect(),
            tags: Vec::new(),
            ..picture.words.clone()
        };
        let mut said = picture.said.clone();
        said.warnings.clear();
        for progress in [Progress::Shown, Progress::Waiting, Progress::Done(&[])] {
            let mode = ExplainedMode {
                agent: "Claude Code",
                words: Some(&said),
                progress,
            };
            let frame = frame(&scene, &words, mode, 30.0, false);
            assert!(frame.view.is_some());
        }
    }

    /// `true` when the rectangle `r` and the polygon `p` meet.
    fn meets(r: gpui::Bounds<f32>, p: &[Pt]) -> bool {
        let (left, top) = (r.origin.x, r.origin.y);
        let (right, bottom) = (left + r.size.width, top + r.size.height);
        let inside_r = |q: &Pt| q.x > left && q.x < right && q.y > top && q.y < bottom;
        if p.iter().any(inside_r) {
            return true;
        }
        let corners = [
            gpui::point(left, top),
            gpui::point(right, top),
            gpui::point(right, bottom),
            gpui::point(left, bottom),
        ];
        if corners
            .iter()
            .any(|c| crate::canvas::draw::shape::ring_contains(p, *c))
        {
            return true;
        }
        let side = |p: Pt, q: Pt, r: Pt| (q.x - p.x) * (r.y - p.y) - (q.y - p.y) * (r.x - p.x);
        let cross = |a: Pt, b: Pt, c: Pt, d: Pt| {
            side(a, b, c) * side(a, b, d) < 0.0 && side(c, d, a) * side(c, d, b) < 0.0
        };
        (0..p.len()).any(|i| {
            let (a, b) = (p[i], p[(i + 1) % p.len()]);
            (0..4).any(|k| cross(a, b, corners[k], corners[(k + 1) % 4]))
        })
    }

    /// The box of the letters of a text op.
    fn letters_of(op: &DrawOp) -> Option<gpui::Bounds<f32>> {
        match op {
            DrawOp::Text {
                text,
                at,
                size,
                weight,
                mono,
                ..
            } => Some(gpui::Bounds {
                origin: gpui::point(at.x, at.y + 0.1 * size),
                size: gpui::size(CharMeasure.width(text, *size, *weight, *mono), 1.1 * size),
            }),
            _ => None,
        }
    }

    #[test]
    fn the_agents_warning_is_red_and_its_place_is_in_the_accent_color() {
        let picture = sample::webapp("red-warning", true, &CharMeasure);
        let frame = shown(&picture);
        let colors = PartsColors::of(&ThemeTokens::static_noir());
        assert_eq!(
            colors.claim,
            crate::canvas::parts_frame::color(0xE2705C),
            "the default theme's red"
        );
        let mut words = 0;
        let mut place = 0;
        for op in &frame.ops {
            match op {
                DrawOp::Text {
                    text,
                    color,
                    mono,
                    what: Thing::Note(NoteKind::Said(_)),
                    ..
                } => {
                    if *mono && text.starts_with("line ") {
                        place += 1;
                        assert_eq!(color.opacity(1.0), colors.accent, "{text}");
                    } else {
                        words += 1;
                        assert_eq!(color.opacity(1.0), colors.claim, "{text}");
                    }
                }
                DrawOp::Line {
                    color,
                    what: Thing::Note(NoteKind::Said(_)),
                    ..
                } => assert_eq!(gpui::Hsla { a: 1.0, ..*color }, colors.claim),
                DrawOp::Polygon {
                    fill,
                    what: Thing::Stub(_),
                    ..
                } => {
                    assert_ne!(*fill, colors.warning);
                    let hue = |c: gpui::Hsla| c.h;
                    assert!((hue(*fill) - hue(colors.claim)).abs() < 0.02, "{fill:?}");
                }
                _ => {}
            }
        }
        assert!(words > 0 && place == 1, "{words} words, {place} places");
    }

    /// The four views of a picture: the first one, and turned a quarter
    /// at a time.
    fn four_views() -> [crate::canvas::stack::StackCamera; 4] {
        [0.0, 90.0, 180.0, 270.0].map(|by| crate::canvas::stack::StackCamera {
            turn: FIRST_CAMERA.turn + by,
            ..FIRST_CAMERA
        })
    }

    #[test]
    fn every_block_keeps_its_name_and_no_tag_or_name_covers_another() {
        let warned = sample::webapp("names-warned", true, &CharMeasure);
        let eight = sample::many(8, &CharMeasure);
        let pictures = [
            ("webapp", &warned),
            ("eight", &eight),
            ("typescript areas", areas("typescript")),
            ("rust areas", areas("rust")),
            ("eight areas", areas("eight")),
        ];
        for (label, picture) in pictures {
            for (view, camera) in four_views().into_iter().enumerate() {
                let mode = ExplainedMode {
                    agent: "Claude Code",
                    words: Some(&picture.said),
                    progress: Progress::Shown,
                };
                let frame = frame_from(&picture.scene, &picture.words, mode, 30.0, true, camera);
                let label = format!("{label}, view {view}");
                let blocks: BTreeSet<BlockRef> = frame
                    .ops
                    .iter()
                    .filter_map(|op| match op.what() {
                        Thing::Block(at) => Some(at),
                        _ => None,
                    })
                    .collect();
                let names: Vec<(BlockRef, gpui::Bounds<f32>)> = frame
                    .ops
                    .iter()
                    .filter_map(|op| match op.what() {
                        Thing::BlockName(at) => Some((at, letters_of(op)?)),
                        _ => None,
                    })
                    .collect();
                for at in &blocks {
                    assert!(
                        names.iter().any(|(named, _)| named == at),
                        "{label}: {at:?} has no name"
                    );
                }
                // Readable: a few pixels of room between two names.
                let room = |b: &gpui::Bounds<f32>| gpui::Bounds {
                    origin: gpui::point(b.origin.x - 3.0, b.origin.y - 3.0),
                    size: gpui::size(b.size.width + 6.0, b.size.height + 6.0),
                };
                for (i, (a, one)) in names.iter().enumerate() {
                    for (b, other) in &names[..i] {
                        assert!(
                            !room(one).intersects(other),
                            "{label}: the names of {a:?} and {b:?} meet"
                        );
                    }
                }
                for op in &frame.ops {
                    let DrawOp::Rect {
                        bounds,
                        what: Thing::Tag(t),
                        ..
                    } = op
                    else {
                        continue;
                    };
                    for (at, name) in &names {
                        assert!(
                            !bounds.intersects(name),
                            "{label}: the tag of bridge {t} covers the name of {at:?}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn a_note_keeps_clear_of_every_part_name() {
        use crate::canvas::parts_frame::PART_NAME_CLEAR;
        let warned = sample::webapp("notes-clear", true, &CharMeasure);
        let eight = sample::many(8, &CharMeasure);
        let pictures = [
            ("webapp", &warned),
            ("eight", &eight),
            ("typescript areas", areas("typescript")),
            ("rust areas", areas("rust")),
        ];
        for (label, picture) in pictures {
            for (view, camera) in four_views().into_iter().enumerate() {
                let mode = ExplainedMode {
                    agent: "Claude Code",
                    words: Some(&picture.said),
                    progress: Progress::Shown,
                };
                let frame = frame_from(&picture.scene, &picture.words, mode, 30.0, true, camera);
                let label = format!("{label}, view {view}");
                let names: Vec<gpui::Bounds<f32>> = frame
                    .ops
                    .iter()
                    .filter(|op| matches!(op.what(), Thing::GroundName(_)))
                    .filter_map(letters_of)
                    .collect();
                // Areas of a project with no server have no part names.
                assert_eq!(names.is_empty(), label.contains(" areas"), "{label}");
                let notes: Vec<gpui::Bounds<f32>> = frame
                    .ops
                    .iter()
                    .filter(|op| {
                        matches!(op, DrawOp::Text { .. }) && matches!(op.what(), Thing::Note(_))
                    })
                    .filter_map(letters_of)
                    .collect();
                // The sample with eight features has no warning.
                assert!(
                    label.starts_with("eight") || !notes.is_empty(),
                    "{label}: no note"
                );
                for note in &notes {
                    for name in &names {
                        // Apart by the room in one direction at least: then
                        // they share no line either within that distance.
                        let apart_x = note.origin.x
                            >= name.origin.x + name.size.width + PART_NAME_CLEAR
                            || name.origin.x >= note.origin.x + note.size.width + PART_NAME_CLEAR;
                        let apart_y = note.origin.y
                            >= name.origin.y + name.size.height + PART_NAME_CLEAR
                            || name.origin.y >= note.origin.y + note.size.height + PART_NAME_CLEAR;
                        assert!(
                            apart_x || apart_y,
                            "{label}: a note at {note:?} is near a part name at {name:?}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn a_feature_name_meets_nothing_else() {
        for count in [1usize, 3, 8] {
            for length in [2usize, 9, 17, 30] {
                let names: Vec<String> = (0..count)
                    .map(|k| {
                        // At most five words, as the answer allows.
                        let name: String = format!("{k}x uploading videos fromyesterdayandtoday")
                            .chars()
                            .take(length)
                            .collect();
                        name.trim().to_string()
                    })
                    .collect();
                let picture = sample::named(&names, &CharMeasure);
                let frame = shown(&picture);
                let label = format!("{count} features, names of {length}");
                assert_feature_names_meet_nothing(&frame, count, &label);
            }
        }
        // And on the areas of the projects with no server, as on the strips
        // at the first view (turned, a name the window would cut is left
        // out whole).
        for name in ["typescript", "rust", "eight"] {
            let picture = areas(name);
            let count = picture.scene.grounds.len();
            assert_feature_names_meet_nothing(&shown(picture), count, name);
        }
    }

    /// No feature's name in `frame` meets a block, a bridge, a tag or
    /// another feature's name; there are `count` of them.
    fn assert_feature_names_meet_nothing(frame: &Frame, count: usize, label: &str) {
        let names: Vec<(usize, gpui::Bounds<f32>)> = frame
            .ops
            .iter()
            .filter_map(|op| match op.what() {
                Thing::FeatureName(g) => Some((g, letters_of(op)?)),
                _ => None,
            })
            .collect();
        assert_eq!(names.len(), count, "{label}");
        for (g, name) in &names {
            for op in &frame.ops {
                let other = match op.what() {
                    Thing::Block(_) | Thing::Bridge(_) | Thing::Tag(_) => true,
                    Thing::FeatureName(h) => h != *g,
                    _ => false,
                };
                if !other {
                    continue;
                }
                let hit = match op {
                    DrawOp::Polygon { points, .. } => meets(*name, points),
                    DrawOp::Rect { bounds, .. } => name.intersects(bounds),
                    DrawOp::Text { .. } => letters_of(op).is_some_and(|b| name.intersects(&b)),
                    _ => false,
                };
                assert!(
                    !hit,
                    "{label}: the name of ground {g} meets {:?}",
                    op.what()
                );
            }
        }
    }

    #[test]
    fn the_picture_by_feature_fills_its_room() {
        for count in [1usize, 3, 8] {
            let picture = sample::many(count, &CharMeasure);
            let frame = shown(&picture);
            let (mut low_x, mut high_x) = (f32::MAX, f32::MIN);
            let (mut low_y, mut high_y) = (f32::MAX, f32::MIN);
            for op in &frame.ops {
                if let DrawOp::Polygon {
                    points,
                    what: Thing::Ground(_),
                    ..
                } = op
                {
                    for p in points {
                        low_x = low_x.min(p.x);
                        high_x = high_x.max(p.x);
                        low_y = low_y.min(p.y);
                        high_y = high_y.max(p.y);
                    }
                }
            }
            let (width, height) = (1424.0, 838.0);
            // The headline, and the free row under it where the mark
            // line stood.
            let mark_bottom = frame
                .ops
                .iter()
                .filter(|op| op.what() == Thing::TopLine)
                .filter_map(letters_of)
                .map(|b| b.origin.y + b.size.height)
                .fold(0.0, f32::max)
                + 4.0
                + crate::canvas::parts_frame::MARK_HEIGHT;
            let room_w = width - 2.0 * 48.0;
            let room_h = height - 95.0 - (mark_bottom + 28.0);
            let fills_w = (high_x - low_x) / room_w;
            let fills_h = (high_y - low_y) / room_h;
            eprintln!("{count}: fills {fills_w:.2} of the width and {fills_h:.2} of the height");
            assert!(
                fills_w > 0.97 || fills_h > 0.95,
                "{count}: fills {fills_w:.2} of the width and {fills_h:.2} of the height"
            );
            assert!(fills_w <= 1.01 && fills_h <= 1.03, "{count}: stays inside");
            let (free_left, free_right) = (low_x, width - high_x);
            assert!(
                (free_left - free_right).abs() < 12.0,
                "{count}: {free_left} left, {free_right} right"
            );
        }
    }

    #[test]
    fn no_note_dot_covers_a_name() {
        use crate::canvas::parts_frame::dots_on_names;
        let picture = webapp();
        let done = vec!["uploading-a-video".to_string()];
        let reading = Progress::Reading {
            key: "looking-at-past-scans",
            done: &done,
        };
        let on_strips = ExplainedMode {
            agent: "Claude Code",
            words: Some(&picture.said),
            progress: reading,
        };
        let on_exact = ExplainedMode {
            words: Some(&picture.exact_said),
            ..on_strips
        };
        for frame in [
            shown(picture),
            frame(&picture.scene, &picture.words, on_strips, 30.0, true),
            frame(&picture.exact, &picture.exact_words, on_exact, 30.0, true),
        ] {
            assert_eq!(dots_on_names(&frame, &CharMeasure), Vec::<String>::new());
        } // And on the areas of the projects with no server.
        for name in ["typescript", "rust", "eight"] {
            let frame = shown(areas(name));
            assert_eq!(
                dots_on_names(&frame, &CharMeasure),
                Vec::<String>::new(),
                "{name}"
            );
        }
    }

    /// Board B6 of the webapp sample, after `change`, laid out as
    /// `arrange`, in a window `width` wide.
    fn changed_frame(
        name: &str,
        arrange: sample::Arrange,
        width: f32,
        change: impl FnOnce(&mut Explained),
    ) -> (FeaturePicture, Frame) {
        let picture = sample::webapp_with(name, arrange, &CharMeasure, change);
        let out = OutOfDate::of(&picture.said.explained, 600).expect("something changed");
        let mode = ExplainedMode {
            agent: "Claude Code",
            words: Some(&picture.said),
            progress: Progress::OutOfDate(&out),
        };
        let colors = PartsColors::of(&ThemeTokens::static_noir());
        let frame = build_frame(
            &FrameInput {
                scene: &picture.scene,
                words: &picture.words,
                camera: FIRST_CAMERA,
                colors: &colors,
                size: (width, 838.0),
                t: 30.0,
                reduce_motion: true,
                pointer: None,
                press: None,
                follow: [None; 3],
                mode: PartsMode {
                    explained: Some(mode),
                    ..PartsMode::default()
                },
            },
            &CharMeasure,
        );
        (picture, frame)
    }

    const UPLOAD: &str = "uploading-a-video";
    const PAST: &str = "looking-at-past-scans";
    const KEEP: &str = "keeping-scans-on-the-server";

    fn joined(frame: &Frame, what: impl Fn(Thing) -> bool) -> String {
        texts(frame, what).join(" ")
    }

    fn keys(frame: &Frame) -> Vec<crate::canvas::parts_frame::ActionKey> {
        frame
            .ops
            .iter()
            .filter_map(|op| match op.what() {
                Thing::Key(key) => Some(key),
                _ => None,
            })
            .collect()
    }

    fn lines_of(frame: &Frame, kind: NoteKind) -> usize {
        frame
            .ops
            .iter()
            .filter(|op| op.what() == Thing::Note(kind) && matches!(op, DrawOp::Line { .. }))
            .count()
    }

    #[test]
    fn one_changed_file_gets_a_gold_edge_and_a_gold_note() {
        use crate::canvas::parts_frame::ActionKey;
        let (picture, frame) = changed_frame("b6-one", sample::Arrange::Strips, 1424.0, |e| {
            sample::changed(e, UPLOAD, &["src/main.tsx"])
        });
        let colors = PartsColors::of(&ThemeTokens::static_noir());
        assert_eq!(
            joined(&frame, |what| what == Thing::TopLine),
            "your code changed since Claude Code explained it"
        );
        // Not "Claude Code wrote this": the headline says who explained it.
        assert!(!drawn(&frame, Thing::Mark));
        // The gold edge on the changed feature only.
        let upload = ground_of(&picture, UPLOAD);
        for g in 0..picture.scene.grounds.len() {
            assert_eq!(drawn(&frame, Thing::Edge(g)), g == upload, "ground {g}");
        }
        for op in frame
            .ops
            .iter()
            .filter(|op| op.what() == Thing::Edge(upload))
        {
            if let DrawOp::Ring { color, .. } = op {
                let gold = colors.warning;
                assert_eq!((color.h, color.s, color.l), (gold.h, gold.s, gold.l));
            }
        }
        // Its gold note, the path in the code font.
        let note = Thing::Note(NoteKind::Changed(0));
        assert_eq!(
            joined(&frame, |what| what == note),
            "src/main.tsx changed, so this may be out of date"
        );
        for op in frame.ops.iter().filter(|op| op.what() == note) {
            if let DrawOp::Text {
                text, color, mono, ..
            } = op
            {
                assert_eq!(color.opacity(1.0), colors.warning, "{text}");
                assert_eq!(*mono, text == "src/main.tsx", "{text}");
            }
        }
        // One note for the two that did not change, a line to each.
        assert_eq!(
            joined(&frame, |what| what == Thing::Note(NoteKind::Unchanged)),
            "these features didn't change"
        );
        assert_eq!(lines_of(&frame, NoteKind::Unchanged), 2);
        assert_eq!(lines_of(&frame, NoteKind::Changed(0)), 1);
        // The keys, with the cost after "update it".
        assert_eq!(keys(&frame), [ActionKey::Update, ActionKey::Later]);
        assert_eq!(
            joined(&frame, |what| matches!(what, Thing::KeyWords(_))),
            "Update it Later"
        );
        assert_eq!(
            joined(&frame, |what| what == Thing::KeyTail(ActionKey::Update)),
            "about 600 tokens"
        );
    }

    #[test]
    fn two_and_three_changed_files_are_said_in_one_sentence() {
        let (_, two) = changed_frame("b6-two", sample::Arrange::Strips, 1424.0, |e| {
            sample::changed(e, UPLOAD, &["src/main.tsx", "src/client.ts"])
        });
        assert_eq!(
            joined(&two, |what| what == Thing::Note(NoteKind::Changed(0))),
            "src/main.tsx and src/client.ts changed, so this may be out of date"
        );
        let (_, three) = changed_frame("b6-three", sample::Arrange::Strips, 1424.0, |e| {
            sample::changed(e, UPLOAD, &["src/main.tsx", "src/client.ts", "src/api.ts"])
        });
        assert_eq!(
            joined(&three, |what| what == Thing::Note(NoteKind::Changed(0))),
            "src/main.tsx and 2 more files changed, so this may be out of date"
        );
    }

    #[test]
    fn a_feature_whose_code_is_gone_is_said_under_the_headline() {
        let (picture, frame) = changed_frame("b6-gone", sample::Arrange::Strips, 1424.0, |e| {
            sample::changed(e, UPLOAD, &["src/main.tsx"]);
            sample::gone(e, KEEP);
        });
        assert_eq!(
            picture
                .scene
                .grounds
                .iter()
                .filter(|g| g.feature.is_some())
                .count(),
            2
        );
        assert_eq!(
            joined(&frame, |what| what == Thing::Gone),
            "keeping scans on the server is gone from the code"
        );
        // Gone alone is enough for board B6.
        let only_gone =
            sample::webapp_with("b6-only-gone", sample::Arrange::Strips, &CharMeasure, |e| {
                sample::gone(e, KEEP)
            });
        let out = OutOfDate::of(&only_gone.said.explained, 0).expect("board B6");
        assert!(out.features.is_empty());
        assert_eq!(out.gone, [KEEP]);
    }

    #[test]
    fn a_renamed_feature_that_did_not_change_keeps_its_name() {
        let (_, frame) = changed_frame("b6-renamed", sample::Arrange::Strips, 1424.0, |e| {
            sample::changed(e, UPLOAD, &["src/main.tsx"]);
            let past = e.features.iter_mut().find(|f| f.key == PAST).unwrap();
            past.name = "browsing old scans".into();
            past.edited.push("name".into());
        });
        assert_eq!(
            joined(&frame, |what| what == Thing::Note(NoteKind::Unchanged)),
            "these features didn't change and the names you gave them stay"
        );
        // Broken where a person pauses, each part on its own row.
        let rows: std::collections::BTreeSet<i32> = frame
            .ops
            .iter()
            .filter(|op| op.what() == Thing::Note(NoteKind::Unchanged))
            .filter_map(|op| match op {
                DrawOp::Text { at, .. } => Some(at.y.round() as i32),
                _ => None,
            })
            .collect();
        assert_eq!(rows.len(), 2);
        assert!(joined(&frame, |what| matches!(what, Thing::FeatureName(_)))
            .contains("browsing old scans"));
    }

    #[test]
    fn with_nothing_changed_there_is_no_board_b6() {
        let picture = webapp();
        assert_eq!(OutOfDate::of(&picture.said.explained, 600), None);
        assert!(!drawn(&shown(picture), Thing::Edge(0)));
    }

    #[test]
    fn a_hidden_feature_is_never_marked() {
        let picture =
            sample::webapp_with("b6-hidden", sample::Arrange::Strips, &CharMeasure, |e| {
                sample::changed(e, UPLOAD, &["src/main.tsx"]);
                let at = e.features.iter().position(|f| f.key == UPLOAD).unwrap();
                let mut hidden = e.features.remove(at);
                hidden.hidden = true;
                e.recipe.order.retain(|k| k != UPLOAD);
                e.recipe.lead = PAST.into();
                e.hidden.push(hidden);
            });
        assert_eq!(OutOfDate::of(&picture.said.explained, 600), None);
        // Nor when a hidden feature's code is gone.
        let mut explained = picture.said.explained.clone();
        let mut hidden = explained.hidden.remove(0);
        hidden.gone = true;
        explained.gone.push(hidden);
        assert_eq!(OutOfDate::of(&explained, 600), None);
    }

    /// `true` when `p` is inside the polygon `points`.
    fn inside(points: &[gpui::Point<f32>], p: gpui::Point<f32>) -> bool {
        let mut inside = false;
        let mut j = points.len() - 1;
        for i in 0..points.len() {
            let (a, b) = (points[i], points[j]);
            if (a.y > p.y) != (b.y > p.y) && p.x < (b.x - a.x) * (p.y - a.y) / (b.y - a.y) + a.x {
                inside = !inside;
            }
            j = i;
        }
        inside
    }

    #[test]
    fn the_notes_of_board_b6_cover_no_block_bridge_or_other_note() {
        let one = |e: &mut Explained| sample::changed(e, UPLOAD, &["src/main.tsx"]);
        type Change = Box<dyn FnOnce(&mut Explained)>;
        let cases: Vec<(&str, sample::Arrange, f32, Change)> = vec![
            ("strips", sample::Arrange::Strips, 1424.0, Box::new(one)),
            ("narrow", sample::Arrange::Strips, 1100.0, Box::new(one)),
            ("islands", sample::Arrange::Islands, 1424.0, Box::new(one)),
            ("building", sample::Arrange::Building, 1424.0, Box::new(one)),
            (
                "building narrow",
                sample::Arrange::Building,
                1100.0,
                Box::new(one),
            ),
            (
                "three",
                sample::Arrange::Strips,
                1424.0,
                Box::new(|e: &mut Explained| {
                    sample::changed(e, UPLOAD, &["src/main.tsx", "src/client.ts", "src/api.ts"]);
                    sample::changed(e, PAST, &["src/api.ts"]);
                }),
            ),
            (
                "renamed",
                sample::Arrange::Strips,
                1424.0,
                Box::new(|e: &mut Explained| {
                    sample::changed(e, UPLOAD, &["src/main.tsx"]);
                    let past = e.features.iter_mut().find(|f| f.key == PAST).unwrap();
                    past.name = "browsing old scans".into();
                    past.edited.push("name".into());
                }),
            ),
        ];
        for (name, arrange, width, change) in cases {
            let (_, frame) = changed_frame(&format!("b6-layout-{name}"), arrange, width, change);
            let notes: Vec<_> = frame
                .notes
                .iter()
                .filter(|note| matches!(note.kind, NoteKind::Changed(_) | NoteKind::Unchanged))
                .collect();
            assert!(!notes.is_empty(), "{name}");
            for (k, note) in frame.notes.iter().enumerate() {
                let b = note.bounds;
                for other in &frame.notes[k + 1..] {
                    let o = other.bounds;
                    let apart = b.origin.x + b.size.width <= o.origin.x
                        || o.origin.x + o.size.width <= b.origin.x
                        || b.origin.y + b.size.height <= o.origin.y
                        || o.origin.y + o.size.height <= b.origin.y;
                    assert!(
                        apart,
                        "{name}: {:?} and {:?} overlap",
                        note.kind, other.kind
                    );
                }
            }
            // Their lines cross no block, bridge, tag or name either.
            let names: Vec<gpui::Bounds<f32>> = frame
                .ops
                .iter()
                .filter_map(|op| match op {
                    DrawOp::Text {
                        text,
                        at,
                        size,
                        line_height,
                        weight,
                        mono,
                        what: Thing::FeatureName(_) | Thing::GroundName(_),
                        ..
                    } => Some(gpui::Bounds {
                        origin: *at,
                        size: gpui::size(
                            CharMeasure.width(text, *size, *weight, *mono),
                            *line_height,
                        ),
                    }),
                    _ => None,
                })
                .collect();
            for op in &frame.ops {
                let DrawOp::Line { from, to, what, .. } = op else {
                    continue;
                };
                if !matches!(
                    what,
                    Thing::Note(NoteKind::Changed(_) | NoteKind::Unchanged)
                ) {
                    continue;
                }
                let length = (to.x - from.x).hypot(to.y - from.y);
                let steps = (length / 3.0) as usize;
                for k in 3..steps {
                    let share = k as f32 / steps as f32;
                    let p = gpui::point(
                        from.x + (to.x - from.x) * share,
                        from.y + (to.y - from.y) * share,
                    );
                    for shape in &frame.ops {
                        let DrawOp::Polygon {
                            points, what: w, ..
                        } = shape
                        else {
                            continue;
                        };
                        if matches!(w, Thing::Block(_) | Thing::Bridge(_) | Thing::Tag(_)) {
                            assert!(
                                !inside(points, p),
                                "{name}: the line of {what:?} crosses {w:?}"
                            );
                        }
                    }
                    for b in &names {
                        let within = p.x > b.origin.x
                            && p.x < b.origin.x + b.size.width
                            && p.y > b.origin.y
                            && p.y < b.origin.y + b.size.height;
                        assert!(!within, "{name}: the line of {what:?} crosses a name");
                    }
                }
            }
            for note in notes {
                let b = note.bounds;
                for op in &frame.ops {
                    let DrawOp::Polygon { points, what, .. } = op else {
                        continue;
                    };
                    if !matches!(what, Thing::Block(_) | Thing::Bridge(_) | Thing::Tag(_)) {
                        continue;
                    }
                    for i in 0..=(b.size.width / 4.0) as usize {
                        for j in 0..=(b.size.height / 4.0) as usize {
                            let p = gpui::point(
                                b.origin.x + i as f32 * 4.0,
                                b.origin.y + j as f32 * 4.0,
                            );
                            assert!(
                                !inside(points, p),
                                "{name}: the note {:?} covers {what:?}",
                                note.kind
                            );
                        }
                    }
                }
            }
        }
    }

    /// The picture by feature of `picture` as the app draws it at first.
    fn first_frame(picture: &crate::canvas::parts::PartsPicture) -> Option<Frame> {
        let f = picture.features.as_ref()?;
        Some(frame(
            &f.scene,
            &f.words,
            ExplainedMode {
                agent: "Claude Code",
                words: Some(&f.said),
                progress: Progress::Shown,
            },
            30.0,
            true,
        ))
    }

    /// The names of files drawn more than once on one ground, and the notes
    /// whose line runs over a file's, a block's or a feature's name.
    fn names_twice_and_lines_over_names(frame: &Frame) -> Vec<String> {
        let mut wrong = Vec::new();
        let mut seen = BTreeSet::new();
        let mut names = Vec::new();
        for op in &frame.ops {
            let DrawOp::Text {
                text,
                at,
                size,
                line_height,
                weight,
                mono,
                what,
                ..
            } = op
            else {
                continue;
            };
            if let Thing::FileName(slab) = what {
                if !seen.insert((slab.ground, text.clone())) {
                    wrong.push(format!("{text} twice"));
                }
            }
            if matches!(
                what,
                Thing::FileName(_) | Thing::BlockName(_) | Thing::FeatureName(_)
            ) {
                let width = CharMeasure.width(text, *size, *weight, *mono);
                names.push((text.clone(), *at, width, *line_height));
            }
        }
        for op in &frame.ops {
            let DrawOp::Line {
                from,
                to,
                what: Thing::Note(kind),
                ..
            } = op
            else {
                continue;
            };
            let length = (to.x - from.x).hypot(to.y - from.y);
            let steps = (length / 2.0) as usize;
            // From a little past the dot: the dot may stand by its name.
            for k in 4..steps {
                let share = k as f32 / steps as f32;
                let (x, y) = (
                    from.x + (to.x - from.x) * share,
                    from.y + (to.y - from.y) * share,
                );
                if let Some((name, ..)) = names.iter().find(|(_, at, w, h)| {
                    x > at.x + 1.0 && x < at.x + w - 1.0 && y > at.y + 2.0 && y < at.y + h - 2.0
                }) {
                    wrong.push(format!("the line of {kind:?} over {name}"));
                    break;
                }
            }
        }
        wrong
    }

    #[test]
    fn a_file_is_named_once_and_no_note_line_runs_over_a_name() {
        use crate::canvas::parts::sample as parts_sample;
        let keys = [UPLOAD, PAST, KEEP];
        let mut hides: Vec<Vec<&str>> = keys.iter().map(|key| vec![*key]).collect();
        for (k, a) in keys.iter().enumerate() {
            for b in &keys[k + 1..] {
                hides.push(vec![*a, *b]);
            }
        }
        let mut wrong = Vec::new();
        for hide in &hides {
            let (_, picture) = parts_sample::explained("named-once", |root| {
                let store =
                    und_core::store::Store::open(&und_core::store::Store::default_path(root))
                        .unwrap();
                for key in hide {
                    store.hide_feature(key, true).unwrap();
                }
            });
            let frame = first_frame(&picture).expect("a picture by feature");
            if let Ok(out) = std::env::var("UND_PARTS_OUT") {
                let colors = PartsColors::of(&ThemeTokens::static_noir());
                let svg = crate::canvas::parts_svg::to_svg(
                    &frame.ops,
                    1424.0,
                    838.0,
                    colors.canvas,
                    &crate::canvas::parts_svg::fonts_folder(),
                );
                let name = format!("without-{}.svg", hide.join("-and-"));
                std::fs::write(std::path::Path::new(&out).join(name), svg).unwrap();
            }
            for found in names_twice_and_lines_over_names(&frame) {
                wrong.push(format!("webapp without {hide:?}: {found}"));
            }
        }
        // The same on the areas of the projects with no server.
        for name in ["typescript", "rust"] {
            let (_, all) = parts_sample::areas(name);
            let keys: Vec<String> = all
                .features
                .as_ref()
                .unwrap()
                .said
                .explained
                .features
                .iter()
                .map(|feature| feature.key.clone())
                .collect();
            let mut hides: Vec<Vec<String>> = keys.iter().map(|key| vec![key.clone()]).collect();
            for (k, a) in keys.iter().enumerate() {
                for b in &keys[k + 1..] {
                    hides.push(vec![a.clone(), b.clone()]);
                }
            }
            for hide in hides.iter().filter(|hide| hide.len() < keys.len()) {
                let (_, picture) = parts_sample::areas_with(name, |store| {
                    for key in hide {
                        store.hide_feature(key, true).unwrap();
                    }
                });
                let Some(frame) = first_frame(&picture) else {
                    continue;
                };
                for found in names_twice_and_lines_over_names(&frame) {
                    wrong.push(format!("{name} without {hide:?}: {found}"));
                }
            }
        }
        assert_eq!(wrong, Vec::<String>::new());
    }

    #[test]
    fn eight_features_each_get_a_named_strip() {
        let picture = sample::many(8, &CharMeasure);
        let frame = shown(&picture);
        let names = texts(&frame, |what| matches!(what, Thing::FeatureName(_)));
        assert_eq!(names.len(), 8);
    }

    #[test]
    fn updating_progress_dims_only_targeted_stale_features_and_uses_update_headline() {
        let picture = webapp();
        let colors = PartsColors::of(&ThemeTokens::static_noir());
        let updating = vec![UPLOAD.to_string(), PAST.to_string()];
        let done = vec![UPLOAD.to_string()];
        let mode = ExplainedMode {
            agent: "Claude Code",
            words: Some(&picture.said),
            progress: Progress::Updating {
                updating: &updating,
                reading: Some(PAST),
                done: &done,
            },
        };
        assert!(mode.is_update());
        // Headline says who is reading what changed, with agent name in accent color.
        let drawn = frame(&picture.scene, &picture.words, mode, 30.0, true);
        assert_eq!(
            joined(&drawn, |what| what == Thing::TopLine),
            "Claude Code is reading what changed"
        );
        let first_top_color = drawn.ops.iter().find_map(|op| match op {
            DrawOp::Text {
                color,
                what: Thing::TopLine,
                ..
            } => Some(*color),
            _ => None,
        });
        assert_eq!(first_top_color, Some(colors.accent));
        // Done targeted feature gets Look::Done and a check flag; reading
        // targeted feature gets Look::Now and "reading this now"; unchanged
        // feature (`KEEP`, not in `updating`) keeps its normal look (`None`).
        assert_eq!(mode.feature_look(Some(UPLOAD)), Some(Look::Done));
        assert_eq!(mode.feature_look(Some(PAST)), Some(Look::Now));
        assert_eq!(mode.feature_look(Some(KEEP)), None);
        assert!(mode.reading_block(&picture.scene).is_some());
        assert_eq!(mode.checked(&picture.scene).len(), 1);
        // Waiting targeted feature (not reading, not done, in `updating`) is dim.
        let waiting = ExplainedMode {
            agent: "Claude Code",
            words: Some(&picture.said),
            progress: Progress::Updating {
                updating: &updating,
                reading: None,
                done: &[],
            },
        };
        assert_eq!(waiting.feature_look(Some(UPLOAD)), Some(Look::Dim));
        assert_eq!(waiting.feature_look(Some(PAST)), Some(Look::Dim));
        assert_eq!(waiting.feature_look(Some(KEEP)), None);
    }

    #[test]
    fn continuing_progress_dims_only_missing_features_and_stopped_pieces_formats_notice() {
        let picture = webapp();
        let colors = PartsColors::of(&ThemeTokens::static_noir());
        let missing = vec![PAST.to_string(), KEEP.to_string()];
        let done = vec![PAST.to_string()];
        let mode = ExplainedMode {
            agent: "Claude Code",
            words: Some(&picture.said),
            progress: Progress::Continuing {
                missing: &missing,
                reading: Some(KEEP),
                done: &done,
            },
        };
        assert!(!mode.is_update());
        // Already-explained `UPLOAD` (not in `missing`) stays untouched (`None`),
        // `PAST` (in `done`) gets `Look::Done` + check flag, `KEEP` (reading)
        // gets `Look::Now` + reading block.
        assert_eq!(mode.feature_look(Some(UPLOAD)), None);
        assert_eq!(mode.feature_look(Some(PAST)), Some(Look::Done));
        assert_eq!(mode.feature_look(Some(KEEP)), Some(Look::Now));
        assert!(mode.reading_block(&picture.scene).is_some());
        assert_eq!(mode.checked(&picture.scene).len(), 1);

        let waiting = ExplainedMode {
            agent: "Claude Code",
            words: Some(&picture.said),
            progress: Progress::Continuing {
                missing: &missing,
                reading: None,
                done: &[],
            },
        };
        assert_eq!(waiting.feature_look(Some(UPLOAD)), None);
        assert_eq!(waiting.feature_look(Some(PAST)), Some(Look::Dim));
        assert_eq!(waiting.feature_look(Some(KEEP)), Some(Look::Dim));

        assert!(stopped_pieces(1, 0, &colors).is_none());
        assert!(stopped_pieces(0, 0, &colors).is_none());
        let one = stopped_pieces(2, 1, &colors).expect("2 saved, 1 missing");
        assert_eq!(
            one[0].text(),
            "stopped early, 2 saved, 1 feature left to read"
        );
        let two = stopped_pieces(1, 2, &colors).expect("1 saved, 2 missing");
        assert_eq!(
            two[0].text(),
            "stopped early, 1 saved, 2 features left to read"
        );
        let map_only = stopped_pieces(0, 3, &colors).expect("map saved, 3 missing");
        assert_eq!(
            map_only[0].text(),
            "stopped early, map saved, 3 features left to read"
        );
        let map_only_one = stopped_pieces(0, 1, &colors).expect("map saved, 1 missing");
        assert_eq!(
            map_only_one[0].text(),
            "stopped early, map saved, 1 feature left to read"
        );

        let running = running_saved_pieces(&colors);
        assert_eq!(running[0].text(), RUNNING_SAVED_NOTE);
        let saved = just_saved_pieces(&colors);
        assert_eq!(saved[0].text(), JUST_SAVED_NOTE);
    }

    #[test]
    fn a_single_unchanged_feature_uses_singular_wording() {
        let (_, frame) = changed_frame(
            "b6-single-unchanged",
            sample::Arrange::Strips,
            1424.0,
            |e| {
                sample::changed(e, UPLOAD, &["src/main.tsx"]);
                sample::gone(e, KEEP);
            },
        );
        assert_eq!(
            joined(&frame, |what| what == Thing::Note(NoteKind::Unchanged)),
            "this feature didn't change"
        );
        let (_, renamed) = changed_frame(
            "b6-single-unchanged-renamed",
            sample::Arrange::Strips,
            1424.0,
            |e| {
                sample::changed(e, UPLOAD, &["src/main.tsx"]);
                sample::gone(e, KEEP);
                let past = e.features.iter_mut().find(|f| f.key == PAST).unwrap();
                past.name = "browsing old scans".into();
                past.edited.push("name".into());
            },
        );
        assert_eq!(
            joined(&renamed, |what| what == Thing::Note(NoteKind::Unchanged)),
            "this feature didn't change and the name you gave it stays"
        );
    }

    #[test]
    fn unchanged_note_clears_changed_feature_dot_at_narrow_width() {
        use crate::canvas::parts_svg::{fonts_folder, FontMeasure};
        let measure = FontMeasure::new(&fonts_folder());
        let picture =
            sample::webapp_with("b6-narrow-clear", sample::Arrange::Strips, &measure, |e| {
                sample::changed(e, UPLOAD, &["src/main.tsx"]);
            });
        let out = OutOfDate::of(&picture.said.explained, 600).expect("something changed");
        let mode = ExplainedMode {
            agent: "Claude Code",
            words: Some(&picture.said),
            progress: Progress::OutOfDate(&out),
        };
        let colors = PartsColors::of(&ThemeTokens::static_noir());
        for room in [(1100.0, 838.0), (1100.0, 720.0), (1424.0, 838.0)] {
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
                        explained: Some(mode),
                        ..PartsMode::default()
                    },
                },
                &measure,
            );
            let unchanged = frame
                .notes
                .iter()
                .find(|note| note.kind == NoteKind::Unchanged)
                .expect("unchanged note");
            let b = unchanged.bounds;
            for op in &frame.ops {
                if let DrawOp::Ellipse {
                    center,
                    rx,
                    ry,
                    what: Thing::Note(NoteKind::Changed(_)),
                    ..
                } = op
                {
                    let clear = center.x + rx + 4.0 <= b.origin.x
                        || center.x - rx - 4.0 >= b.origin.x + b.size.width
                        || center.y + ry + 4.0 <= b.origin.y
                        || center.y - ry - 4.0 >= b.origin.y + b.size.height;
                    assert!(
                        clear,
                        "at {room:?} unchanged note {b:?} collides with changed anchor dot ({center:?}, r=({rx},{ry}))"
                    );
                }
            }
        }
    }
}
