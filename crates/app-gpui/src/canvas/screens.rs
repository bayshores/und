//! Screenshots standing framed on thin posts in the picture (board B7).
//!
//! Each screenshot (`und_core::screens::Screen`) points at one function on
//! the map. It stands framed on a thin vertical post above its function's
//! block, with a line running from the screen to the block, und's own words
//! (`"{fn} runs from this screen"` and mono `file:line`), a gold warning when
//! the function's file changed since the screenshot was added, and
//! `"screenshots stay on your computer"` at the bottom right.
//!
//! Like `parts_frame.rs`, everything here is worked out without a window as
//! pure drawing commands. Images are decoded once into a cached BGRA
//! `gpui::RenderImage` (for GPUI's `window.paint_image`) alongside their
//! clean PNG bytes (for SVG embedding in `parts_svg.rs`).

use std::collections::HashMap;
use std::fmt;
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use gpui::{point, size, Bounds, FontWeight, RenderImage};
use image::{DynamicImage, ImageDecoder, ImageFormat, ImageReader, Limits};
use und_core::layout_parts::{BlockRef, GroundSide, PartsScene};
use und_core::model::NodeKind;
use und_core::screens::{Screen, Shelf, DECODE_LIMIT, FILE_LIMIT, PIXEL_LIMIT, SIDE_LIMIT};
use und_core::store::Store;
use und_core::view::GraphIndex;

use crate::anim::motion::span;
use crate::canvas::draw::note::{DOT_RADIUS, TEXT_GAP};
use crate::canvas::draw::shape::Pt;
use crate::canvas::parts::PartsPicture;
use crate::canvas::parts_follow::StopOn;
use crate::canvas::parts_frame::{
    bounds_of, box_outline, lay_out, length_inside, mix, note_dot, op_bounds, overlaps,
    rect_meets_outline, text_ops, DrawOp, FrameView, Hit, Measure, PartsColors, Piece, Target,
    Thing,
};
use crate::canvas::parts_looks as looks;

/// Board B7 headline when screenshots stand in the picture.
pub const HEADLINE: &str = "this is what you see in the app, and the code behind each screen";
/// Board B7 headline while pointing at the code behind a new screenshot (#285).
pub const PENDING_HEADLINE: &str = "point at the code behind this screen";
/// Board B7 headline when offering images already in the project (#286).
pub const CANDIDATES_HEADLINE: &str = "found in your project";
/// Plain lowercase helper line beside the suggested block while adding a screenshot.
pub const PENDING_HINT: &str = "pick another block if it comes from somewhere else";
/// Gold note on an out-of-date screenshot (code changed after it was added).
pub const OUT_OF_DATE_NOTE: &str = "this screenshot is older than the code, it may be out of date";
/// Local-only privacy line at the bottom right of the picture.
pub const LOCAL_NOTE: &str = "screenshots stay on your computer";

/// The screenshot shelf for the running app.
///
/// In tests this always resolves to the per-thread `TestConfigFolder` (never
/// the real computer's settings folder). In the app it uses `Shelf::person()`,
/// falling back to `config::folder()`.
pub fn app_shelf() -> Option<Shelf> {
    #[cfg(test)]
    {
        crate::config::folder().map(|dir| Shelf::at(&dir))
    }
    #[cfg(not(test))]
    {
        Shelf::person()
            .ok()
            .or_else(|| crate::config::folder().map(|dir| Shelf::at(&dir)))
    }
}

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
                if !matches!(node.kind, NodeKind::Function | NodeKind::Class) {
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

/// When screenshots begin rising onto their posts, in seconds.
pub const SCREEN_RISE_START: f32 = 1.6;
/// Delay between consecutive screenshots rising, in seconds.
pub const SCREEN_RISE_STEP: f32 = 0.22;
/// How long one screenshot takes to rise onto its post, in seconds.
pub const SCREEN_RISE_LEN: f32 = 0.45;
/// How many pixels a screenshot rises during its arrival animation.
pub const SCREEN_RISE_PX: f32 = 36.0;

/// Maximum inner image size inside a screenshot frame, matching board B7
/// (`110 x 70` inside a `116 x 76` frame with a `3 px` bezel).
const MAX_IMAGE_W: f32 = 110.0;
const MAX_IMAGE_H: f32 = 70.0;
const MIN_IMAGE_W: f32 = 28.0;
const MIN_IMAGE_H: f32 = 20.0;
const FRAME_BEZEL: f32 = 3.0;
const FRAME_RADIUS: f32 = 5.0;
const IMAGE_RADIUS: f32 = 3.0;
/// Height of the thin vertical post below the frame.
const POST_HEIGHT: f32 = 16.0;
const POST_WIDTH: f32 = 2.0;
/// Half-width, half-depth and thickness of the tiny isometric foot.
const FOOT_RX: f32 = 11.0;
const FOOT_RY: f32 = 5.5;
const FOOT_H: f32 = 3.5;

/// Screen-edge margin and clearances kept during placement.
const SCREEN_EDGE: f32 = 16.0;
const BLOCK_PAD: f32 = 6.0;
const NAME_PAD: f32 = 6.0;
const SCREEN_GAP: f32 = 12.0;
const CALLOUT_MAX_W: f32 = 300.0;
const NOTE_SIZE: f32 = 16.0;
const NOTE_HEIGHT: f32 = 22.4;
const PLACE_SIZE: f32 = 15.0;
const LOCAL_MARGIN: f32 = 36.0;

/// Extra sky headroom reserved above the 3D scene when screenshots show, so
/// even the highest block has clean air above it below the headline.
pub const SKY_HEADROOM: f32 = 108.0;

/// A decoded screenshot image shared cheaply across frames.
///
/// Holds both the clean PNG bytes (so `parts_svg.rs` can embed them with no
/// re-encoding) and a pre-built BGRA `Arc<gpui::RenderImage>` with one stable
/// `ImageId` (so GPUI caches the texture in its sprite atlas across frames
/// instead of re-uploading every tick).
#[derive(Clone)]
pub struct ScreenImage {
    inner: Arc<ScreenImageData>,
}

struct ScreenImageData {
    width: u32,
    height: u32,
    png: Vec<u8>,
    render: Arc<RenderImage>,
}

impl fmt::Debug for ScreenImage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ScreenImage")
            .field("width", &self.inner.width)
            .field("height", &self.inner.height)
            .field("png_bytes", &self.inner.png.len())
            .field("render_id", &self.inner.render.id)
            .finish()
    }
}

impl PartialEq for ScreenImage {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.inner, &other.inner) || self.inner.png == other.inner.png
    }
}

impl Eq for ScreenImage {}

impl ScreenImage {
    /// Decodes strict PNG bytes into a cached BGRA `RenderImage`.
    /// Returns `None` for non-PNG, corrupt, empty, or oversized input so the
    /// caller can skip the screenshot without panicking or breaking the frame.
    pub fn from_png(bytes: Vec<u8>) -> Option<Self> {
        if bytes.is_empty() || bytes.len() as u64 > FILE_LIMIT {
            return None;
        }
        if !bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
            return None;
        }
        let mut reader = ImageReader::with_format(Cursor::new(&bytes), ImageFormat::Png);
        let mut limits = Limits::default();
        limits.max_image_width = Some(SIDE_LIMIT);
        limits.max_image_height = Some(SIDE_LIMIT);
        limits.max_alloc = Some(DECODE_LIMIT);
        reader.limits(limits.clone());
        let mut decoder = reader.into_decoder().ok()?;
        let (width, height) = decoder.dimensions();
        if width == 0
            || height == 0
            || width > SIDE_LIMIT
            || height > SIDE_LIMIT
            || u64::from(width) * u64::from(height) > PIXEL_LIMIT
            || decoder.total_bytes() > DECODE_LIMIT
        {
            return None;
        }
        decoder.set_limits(limits).ok()?;
        let mut bgra = DynamicImage::from_decoder(decoder).ok()?.into_rgba8();
        // GPUI 0.2.2 RenderImage expects BGRA pixel order (see gpui::elements::img).
        for pixel in bgra.as_chunks_mut::<4>().0 {
            pixel.swap(0, 2);
        }
        let render = Arc::new(RenderImage::new(vec![image::Frame::new(bgra)]));
        Some(Self {
            inner: Arc::new(ScreenImageData {
                width,
                height,
                png: bytes,
                render,
            }),
        })
    }

    /// Builds a `ScreenImage` directly from decoded RGBA8 pixels.
    /// Useful in headless tests that construct decoded test images in memory.
    #[cfg(test)]
    pub fn from_rgba(width: u32, height: u32, mut rgba: Vec<u8>) -> Option<Self> {
        let expected = (width as usize)
            .checked_mul(height as usize)?
            .checked_mul(4)?;
        if width == 0 || height == 0 || rgba.len() != expected {
            return None;
        }
        let rgba_img = image::RgbaImage::from_raw(width, height, rgba.clone())?;
        let mut png = Vec::new();
        DynamicImage::ImageRgba8(rgba_img)
            .write_to(&mut Cursor::new(&mut png), ImageFormat::Png)
            .ok()?;
        // Convert RGBA -> BGRA for GPUI 0.2.2 RenderImage.
        for pixel in rgba.as_chunks_mut::<4>().0 {
            pixel.swap(0, 2);
        }
        let bgra_img = image::RgbaImage::from_raw(width, height, rgba)?;
        let render = Arc::new(RenderImage::new(vec![image::Frame::new(bgra_img)]));
        Some(Self {
            inner: Arc::new(ScreenImageData {
                width,
                height,
                png,
                render,
            }),
        })
    }

    /// Reads an ordinary (non-symlink) PNG file from disk and decodes it.
    /// Returns `None` if the file is missing, a symlink, too large, unreadable,
    /// or corrupt.
    pub fn from_path(path: &Path) -> Option<Self> {
        let meta = std::fs::symlink_metadata(path).ok()?;
        if meta.file_type().is_symlink() || !meta.is_file() || meta.len() > FILE_LIMIT {
            return None;
        }
        let bytes = std::fs::read(path).ok()?;
        Self::from_png(bytes)
    }

    pub fn dimensions(&self) -> (u32, u32) {
        (self.inner.width, self.inner.height)
    }

    #[cfg(test)]
    pub fn png_bytes(&self) -> &[u8] {
        &self.inner.png
    }

    pub fn render_image(&self) -> Arc<RenderImage> {
        Arc::clone(&self.inner.render)
    }
}

/// One screenshot ready to stand in the picture.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LoadedScreen {
    pub id: i64,
    /// Index of the function node in `GraphIndex`.
    pub node: usize,
    /// Display name of the function (e.g. `"start"`).
    pub function_name: String,
    /// Mono location string (e.g. `"src/main.tsx:3"`).
    pub place: String,
    /// True when the function's file changed since the screenshot was added.
    pub out_of_date: bool,
    pub image: ScreenImage,
}

/// Loads all screenshots of `store` from `shelf`.
///
/// On a foreign map (`!store.is_mine()`), `und_core::screens::list` returns an
/// empty list (`trust::NotYours`), so no screenshots are loaded. Any screenshot
/// whose function is missing from `index` or whose image file cannot be read or
/// decoded is gracefully skipped.
pub fn load_screens(index: &GraphIndex, store: &Store, shelf: &Shelf) -> Vec<LoadedScreen> {
    let Ok(records) = und_core::screens::list(store, shelf) else {
        return Vec::new();
    };
    if records.is_empty() {
        return Vec::new();
    }
    let hashes = store.file_hashes().unwrap_or_default();
    load_from_records(index, &records, &hashes, |screen| {
        ScreenImage::from_path(&screen.image)
    })
}

/// Resolves `records` against `index` and `hashes`, decoding each image with
/// `decode`. Unresolved functions and unloadable images are omitted cleanly.
pub fn load_from_records(
    index: &GraphIndex,
    records: &[Screen],
    hashes: &HashMap<String, String>,
    decode: impl Fn(&Screen) -> Option<ScreenImage>,
) -> Vec<LoadedScreen> {
    let nodes = index.nodes();
    let mut loaded = Vec::new();
    for screen in records {
        let Some(node_idx) = index.node_index(&screen.function) else {
            continue;
        };
        let Some(image) = decode(screen) else {
            continue;
        };
        let node = &nodes[node_idx];
        let path = node.path.clone().unwrap_or_else(|| screen.file.clone());
        let place = match node.start_line {
            Some(line) => format!("{path}:{line}"),
            None => path,
        };
        loaded.push(LoadedScreen {
            id: screen.id,
            node: node_idx,
            function_name: node.name.clone(),
            place,
            out_of_date: screen.is_out_of_date(hashes),
            image,
        });
    }
    loaded
}

/// Returns the `(LoadedScreen, BlockRef)` pairs that match a block in `scene`.
pub fn active_screens<'a>(
    scene: &PartsScene,
    screens: &'a [LoadedScreen],
) -> Vec<(&'a LoadedScreen, BlockRef)> {
    screens
        .iter()
        .filter_map(|screen| Some((screen, first_block_of(scene, screen.node)?)))
        .collect()
}

/// First block in `scene` standing for `node`.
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

/// Frame dimensions (outer bezel + inner image) preserving the image's aspect
/// ratio within `MAX_IMAGE_W x MAX_IMAGE_H`.
fn frame_size(image: &ScreenImage) -> (f32, f32) {
    let (iw, ih) = image.dimensions();
    let (w, h) = (iw.max(1) as f32, ih.max(1) as f32);
    let scale = (MAX_IMAGE_W / w).min(MAX_IMAGE_H / h);
    let img_w = (w * scale).clamp(MIN_IMAGE_W, MAX_IMAGE_W);
    let img_h = (h * scale).clamp(MIN_IMAGE_H, MAX_IMAGE_H);
    (img_w + 2.0 * FRAME_BEZEL, img_h + 2.0 * FRAME_BEZEL)
}

/// Where the leader line anchors on a function block.
fn block_anchor(scene: &PartsScene, view: &FrameView, at: BlockRef) -> Pt {
    let a = scene.block(at).area;
    if looks::is_window(&a) {
        if let Some(face) = looks::name_face(view, &a, a.y + a.height) {
            // Near the upper corner of the window's face, clear of its centered name.
            let right_mid = point((face[1].x + face[2].x) / 2.0, (face[1].y + face[2].y) / 2.0);
            let left_mid = point((face[0].x + face[3].x) / 2.0, (face[0].y + face[3].y) / 2.0);
            let chosen = if right_mid.x >= left_mid.x {
                right_mid
            } else {
                left_mid
            };
            return chosen;
        }
    }
    note_dot(view, &a)
}

/// Outer bounds of the entire stand (frame + post + foot) for collision checks.
fn stand_bounds(frame: Bounds<f32>) -> Bounds<f32> {
    Bounds {
        origin: frame.origin,
        size: size(
            frame.size.width,
            frame.size.height + POST_HEIGHT + FOOT_RY + FOOT_H,
        ),
    }
}

fn rect_inside(r: &Bounds<f32>, min_x: f32, min_y: f32, max_x: f32, max_y: f32) -> bool {
    r.origin.x >= min_x
        && r.origin.y >= min_y
        && r.origin.x + r.size.width <= max_x
        && r.origin.y + r.size.height <= max_y
}

fn inflated(r: &Bounds<f32>, pad: f32) -> Bounds<f32> {
    Bounds {
        origin: point(r.origin.x - pad, r.origin.y - pad),
        size: size(r.size.width + 2.0 * pad, r.size.height + 2.0 * pad),
    }
}

/// Inputs for placing and emitting screenshots into a frame.
pub(crate) struct ScreenEmit<'a> {
    pub scene: &'a PartsScene,
    pub view: &'a FrameView,
    pub colors: &'a PartsColors,
    pub room: (f32, f32),
    pub line_bounds: Bounds<f32>,
    pub row_bounds: Bounds<f32>,
    pub t: f32,
    pub reduce_motion: bool,
    pub pointer: Option<Pt>,
    pub pointed: Option<Target>,
    pub selected: Option<i64>,
    pub active: &'a [(&'a LoadedScreen, BlockRef)],
}

/// Places every active screenshot above its block without overlapping blocks,
/// names, tags, headline, buttons, or other screenshots, and appends their
/// drawing commands and hit targets to `ops` and `hits`.
///
/// Returns `Some(Target::Screen(id))` if `pointer` rests over a drawn
/// screenshot frame (and `pointed` was `None`).
pub(crate) fn emit_screens(
    ops: &mut Vec<DrawOp>,
    hits: &mut Vec<Hit>,
    input: &ScreenEmit<'_>,
    measure: &dyn Measure,
) -> Option<Target> {
    if input.active.is_empty() {
        return None;
    }

    let ScreenEmit {
        scene,
        view,
        colors,
        room,
        line_bounds,
        row_bounds,
        t,
        reduce_motion: rm,
        pointer,
        pointed,
        selected,
        active,
    } = *input;

    // 1. Place the bottom-right local-only line first so screenshots and
    //    callouts keep clear of it.
    let local_w = measure.width(LOCAL_NOTE, NOTE_SIZE, FontWeight::NORMAL, false);
    let local_h = NOTE_HEIGHT;
    let local_x = (room.0 - LOCAL_MARGIN - local_w).max(SCREEN_EDGE);
    let local_y = (row_bounds.origin.y - local_h - 10.0)
        .min(room.1 - local_h - SCREEN_EDGE)
        .max(line_bounds.origin.y + line_bounds.size.height + 12.0);
    let local_bounds = Bounds {
        origin: point(local_x, local_y),
        size: size(local_w, local_h),
    };

    // 2. Collect every obstacle already drawn in the frame: block & bridge
    //    convex hulls, all drawn text names, tags, existing notes, headline,
    //    action row, and bottom-right local line.
    let block_hulls: Vec<Vec<Pt>> = scene
        .grounds
        .iter()
        .flat_map(|g| g.slabs.iter())
        .flat_map(|s| s.blocks.iter())
        .map(|b| box_outline(view, &b.area))
        .collect();
    let bridge_hulls: Vec<Vec<Pt>> = scene
        .bridges
        .iter()
        .map(|b| box_outline(view, &b.area))
        .collect();

    let mut forbidden_rects: Vec<Bounds<f32>> = vec![
        inflated(&line_bounds, 10.0),
        inflated(&row_bounds, 8.0),
        inflated(&local_bounds, 10.0),
    ];
    for op in ops.iter() {
        let keep = matches!(
            op.what(),
            Thing::BlockName(_)
                | Thing::FileName(_)
                | Thing::GroundName(_)
                | Thing::FeatureName(_)
                | Thing::Tag(_)
                | Thing::Sign(_)
                | Thing::Note(_)
                | Thing::Mark
                | Thing::LeftOut
                | Thing::Gone
                | Thing::Stub(_)
                | Thing::Flag(_)
        );
        if keep {
            if let Some(b) = op_bounds(op, measure) {
                forbidden_rects.push(inflated(&b, NAME_PAD));
            }
        }
    }

    let top_limit = (line_bounds.origin.y + line_bounds.size.height + 12.0).max(SCREEN_EDGE);
    let bottom_limit = (row_bounds.origin.y - 10.0).min(room.1 - SCREEN_EDGE);
    let min_x = SCREEN_EDGE;
    let max_x = (room.0 - SCREEN_EDGE).max(min_x + 40.0);
    let building = looks::is_building(scene);

    // 3. Order screenshots deterministically top-to-bottom, left-to-right by
    //    their block so higher screenshots claim higher sky cleanly.
    let mut ordered: Vec<(usize, &LoadedScreen, BlockRef, Bounds<f32>, Pt)> = active
        .iter()
        .enumerate()
        .map(|(orig_idx, &(screen, at))| {
            let hull = box_outline(view, &scene.block(at).area);
            let rect = bounds_of(&hull);
            let anchor = block_anchor(scene, view, at);
            (orig_idx, screen, at, rect, anchor)
        })
        .collect();
    ordered.sort_by(|a, b| {
        a.3.origin
            .y
            .total_cmp(&b.3.origin.y)
            .then_with(|| a.3.origin.x.total_cmp(&b.3.origin.x))
            .then_with(|| a.1.id.cmp(&b.1.id))
    });

    // 4. First pass: place every screenshot stand strictly above its block,
    //    completely clear of all blocks, bridges, names, tags, and each other.
    struct PlacedScreen<'a> {
        rank: usize,
        screen: &'a LoadedScreen,
        at: BlockRef,
        anchor: Pt,
        frame: Bounds<f32>,
    }
    let mut placed: Vec<PlacedScreen<'_>> = Vec::with_capacity(ordered.len());
    let mut taken_stands: Vec<Bounds<f32>> = Vec::new();

    for (rank, (_, screen, at, block_rect, anchor)) in ordered.iter().enumerate() {
        let (fw, fh) = frame_size(&screen.image);
        let stand_h = fh + POST_HEIGHT + FOOT_RY + FOOT_H;
        let block_cx = block_rect.origin.x + block_rect.size.width / 2.0;
        let block_top = block_rect.origin.y;

        // Preferred resting center: on the building, floor names sit on the
        // left so prefer the right side above the block; on strips, islands,
        // and exact picture, prefer slightly upper-left (matching board B7).
        let pref_x = if building {
            block_cx + 150.0
        } else {
            block_cx - fw * 0.6
        };
        let pref_y = (block_top - stand_h - 14.0).max(top_limit);

        let is_clear = |frame: Bounds<f32>, strict_above: bool| -> bool {
            let stand = stand_bounds(frame);
            if !rect_inside(&stand, min_x, top_limit, max_x, bottom_limit) {
                return false;
            }
            if strict_above && frame.origin.y + frame.size.height > block_top - 4.0 {
                return false;
            }
            let padded_stand = inflated(&stand, BLOCK_PAD);
            if block_hulls
                .iter()
                .any(|h| rect_meets_outline(&padded_stand, h))
            {
                return false;
            }
            if bridge_hulls.iter().any(|h| rect_meets_outline(&stand, h)) {
                return false;
            }
            if forbidden_rects.iter().any(|obs| overlaps(&stand, obs, 0.0)) {
                return false;
            }
            if taken_stands
                .iter()
                .any(|other| overlaps(&stand, other, SCREEN_GAP))
            {
                return false;
            }
            true
        };

        let score = |frame: Bounds<f32>| -> f32 {
            let cx = frame.origin.x + fw / 2.0;
            let cy = frame.origin.y + fh / 2.0;
            let dx = cx - pref_x;
            let dy = cy - (pref_y + fh / 2.0);
            let dist = dx.hypot(dy);
            // Slight preference for staying close to the block horizontally
            // and for clean leader lines that cross few blocks.
            let from = frame_edge_toward(frame, *anchor);
            let crossed: f32 = block_hulls
                .iter()
                .map(|h| length_inside(h, from, *anchor))
                .sum();
            dist + (cx - block_cx).abs() * 0.25 + crossed * 1.5
        };

        let best = search_frame_place(
            fw,
            fh,
            (min_x, max_x),
            (
                top_limit,
                (block_top - 4.0 - fh).min(bottom_limit - stand_h),
            ),
            (pref_x - fw / 2.0, pref_y),
            |f| is_clear(f, true),
            score,
        )
        .or_else(|| {
            // Fallback only if extreme zoom leaves no sky strictly above
            // `block_top`: still keep frame center above block center.
            let block_cy = block_rect.origin.y + block_rect.size.height / 2.0;
            search_frame_place(
                fw,
                fh,
                (min_x, max_x),
                (top_limit, (block_cy - fh / 2.0).min(bottom_limit - stand_h)),
                (pref_x - fw / 2.0, top_limit),
                |f| is_clear(f, false),
                score,
            )
        })
        .or_else(|| {
            // Last resort on tiny canvases: any clear place in the window.
            search_frame_place(
                fw,
                fh,
                (min_x, max_x),
                (top_limit, bottom_limit - stand_h),
                (pref_x - fw / 2.0, top_limit),
                |f| is_clear(f, false),
                score,
            )
        });

        let Some(frame) = best else {
            continue;
        };
        taken_stands.push(stand_bounds(frame));
        placed.push(PlacedScreen {
            rank,
            screen,
            at: *at,
            anchor: *anchor,
            frame,
        });
    }

    if placed.is_empty() {
        return None;
    }

    // 5. Second pass: lay out and place each screenshot's callout clear of
    //    all blocks, bridges, names, placed screenshots, and earlier callouts.
    struct PlacedCallout {
        pieces: Vec<Piece>,
        laid: crate::canvas::parts_frame::Laid,
        bounds: Bounds<f32>,
        on_left: bool,
    }
    let mut callout_rects: Vec<Bounds<f32>> = Vec::new();
    let mut placed_callouts: Vec<Option<PlacedCallout>> = Vec::with_capacity(placed.len());

    for item in &placed {
        let side = looks::block_side(scene, item.at);
        let fn_color = colors.part_color(side);
        let mut pieces = vec![
            Piece::plain(&item.screen.function_name, fn_color, NOTE_SIZE).mono(),
            Piece::plain("runs from this screen", colors.text, NOTE_SIZE),
            Piece::plain(&item.screen.place, colors.accent, PLACE_SIZE)
                .mono()
                .on_new_row(),
        ];
        if item.screen.out_of_date {
            pieces.push(Piece::plain(OUT_OF_DATE_NOTE, colors.warning, NOTE_SIZE).on_new_row());
        }
        let mut laid = lay_out(&pieces, CALLOUT_MAX_W, NOTE_HEIGHT, measure);
        let (cw, ch) = laid.size();

        let callout_clear = |r: Bounds<f32>| -> bool {
            if !rect_inside(&r, min_x, top_limit, max_x, bottom_limit) {
                return false;
            }
            let padded = inflated(&r, BLOCK_PAD);
            if block_hulls.iter().any(|h| rect_meets_outline(&padded, h)) {
                return false;
            }
            if bridge_hulls.iter().any(|h| rect_meets_outline(&r, h)) {
                return false;
            }
            if forbidden_rects.iter().any(|obs| overlaps(&r, obs, 0.0)) {
                return false;
            }
            if taken_stands.iter().any(|s| overlaps(&r, s, SCREEN_GAP)) {
                return false;
            }
            if callout_rects.iter().any(|c| overlaps(&r, c, 10.0)) {
                return false;
            }
            true
        };

        let found = find_callout_place(
            item.frame,
            (cw, ch),
            (min_x, top_limit, max_x, bottom_limit),
            &callout_clear,
            &block_hulls,
            &taken_stands,
        );
        if let Some((bounds, on_left)) = found {
            if on_left {
                laid.align_right();
            }
            callout_rects.push(bounds);
            placed_callouts.push(Some(PlacedCallout {
                pieces,
                laid,
                bounds,
                on_left,
            }));
        } else {
            placed_callouts.push(None);
        }
    }

    // 6. Emit drawing ops and hit targets with rise animation (instant when
    //    Motion: Less is enabled).
    let mut hovered_screen: Option<Target> = None;
    for (item, callout) in placed.iter().zip(placed_callouts) {
        let start = SCREEN_RISE_START + SCREEN_RISE_STEP * item.rank as f32;
        let raw = if rm {
            1.0
        } else {
            span(t, start, SCREEN_RISE_LEN)
        };
        if raw <= 0.0 {
            continue;
        }
        let rise = if rm {
            1.0
        } else {
            crate::anim::ease_out_cubic(raw)
        };
        let frame_alpha = if rm { 1.0 } else { (raw * 2.5).min(1.0) };
        let foot_alpha = if rm { 1.0 } else { (raw * 3.0).min(1.0) };
        let post_share = if rm { 1.0 } else { (raw * 2.0).min(1.0) };
        let note_alpha = if rm {
            1.0
        } else {
            crate::anim::ease_out_cubic(span(t, start + SCREEN_RISE_LEN * 0.55, 0.3))
        };

        let rise_offset = (1.0 - rise) * SCREEN_RISE_PX;
        let drawn_frame = Bounds {
            origin: point(item.frame.origin.x, item.frame.origin.y + rise_offset),
            size: item.frame.size,
        };
        let what = Thing::Screen(item.screen.id);
        let pointer_inside = pointer.is_some_and(|p| {
            p.x >= drawn_frame.origin.x
                && p.x < drawn_frame.origin.x + drawn_frame.size.width
                && p.y >= drawn_frame.origin.y
                && p.y < drawn_frame.origin.y + drawn_frame.size.height
        });
        if pointed.is_none() && hovered_screen.is_none() && pointer_inside {
            hovered_screen = Some(Target::Screen(item.screen.id));
        }
        let is_selected = selected == Some(item.screen.id);
        let is_pointed = is_selected
            || pointed == Some(Target::Screen(item.screen.id))
            || hovered_screen == Some(Target::Screen(item.screen.id));

        // Foot at resting base (frame_cx, frame_bottom + POST_HEIGHT).
        let cx = item.frame.origin.x + item.frame.size.width / 2.0;
        let rest_bottom = item.frame.origin.y + item.frame.size.height;
        let foot_center = point(cx, rest_bottom + POST_HEIGHT);
        emit_foot(ops, foot_center, colors, foot_alpha, what);

        // Thin vertical post rising from foot up to the frame's bottom edge.
        let drawn_bottom = drawn_frame.origin.y + drawn_frame.size.height;
        let post_top_y = foot_center.y + (drawn_bottom - foot_center.y) * post_share;
        ops.push(DrawOp::Line {
            from: point(cx, foot_center.y),
            to: point(cx, post_top_y),
            width: POST_WIDTH,
            color: colors.text_quiet.opacity(frame_alpha),
            what,
        });

        // Leader line connecting the screenshot to its function block.
        if note_alpha > 0.0 {
            let from = frame_edge_toward(drawn_frame, item.anchor);
            let to = point(
                from.x + (item.anchor.x - from.x) * note_alpha,
                from.y + (item.anchor.y - from.y) * note_alpha,
            );
            let line_color = if is_pointed {
                colors.accent
            } else {
                colors.accent.opacity(0.8)
            };
            ops.push(DrawOp::Line {
                from,
                to,
                width: if is_selected { 2.2 } else { 1.5 },
                color: line_color.opacity(note_alpha),
                what,
            });
            ops.push(DrawOp::Ellipse {
                center: item.anchor,
                rx: DOT_RADIUS * note_alpha,
                ry: DOT_RADIUS * note_alpha,
                color: colors.accent.opacity(note_alpha),
                what,
            });
        }

        // Framed screenshot bezel + decoded image.
        let frame_fill = mix(colors.canvas, colors.text, 0.22).opacity(frame_alpha);
        let frame_border = if is_pointed {
            colors.accent.opacity(frame_alpha)
        } else if item.screen.out_of_date {
            colors.warning.opacity(0.85 * frame_alpha)
        } else {
            colors.text.opacity(0.6 * frame_alpha)
        };
        ops.push(DrawOp::Rect {
            bounds: drawn_frame,
            radius: FRAME_RADIUS,
            fill: frame_fill,
            border: Some(frame_border),
            what,
        });
        if is_selected {
            let outer = inflated(&drawn_frame, 2.5);
            ops.push(DrawOp::Ring {
                points: vec![
                    outer.origin,
                    point(outer.origin.x + outer.size.width, outer.origin.y),
                    point(
                        outer.origin.x + outer.size.width,
                        outer.origin.y + outer.size.height,
                    ),
                    point(outer.origin.x, outer.origin.y + outer.size.height),
                ],
                width: 2.0,
                color: colors.accent.opacity(frame_alpha),
                what,
            });
        }
        let img_bounds = Bounds {
            origin: point(
                drawn_frame.origin.x + FRAME_BEZEL,
                drawn_frame.origin.y + FRAME_BEZEL,
            ),
            size: size(
                (drawn_frame.size.width - 2.0 * FRAME_BEZEL).max(1.0),
                (drawn_frame.size.height - 2.0 * FRAME_BEZEL).max(1.0),
            ),
        };
        ops.push(DrawOp::Image {
            bounds: img_bounds,
            radius: IMAGE_RADIUS,
            alpha: frame_alpha,
            image: item.screen.image.clone(),
            what,
        });

        hits.push(Hit {
            target: Target::Screen(item.screen.id),
            area: drawn_frame,
            group: 0,
        });

        // Callout line + words (`"{fn} runs from this screen"`, `file:line`,
        // and gold out-of-date note when stale).
        if let Some(PlacedCallout {
            pieces,
            laid,
            bounds,
            on_left,
        }) = callout
        {
            if note_alpha > 0.0 {
                let text_mid_y = bounds.origin.y + NOTE_HEIGHT / 2.0;
                let frame_dot = if on_left {
                    point(
                        drawn_frame.origin.x,
                        (drawn_frame.origin.y + drawn_frame.size.height * 0.5)
                            .clamp(drawn_frame.origin.y + 8.0, drawn_bottom - 8.0),
                    )
                } else {
                    point(
                        drawn_frame.origin.x + drawn_frame.size.width,
                        (drawn_frame.origin.y + drawn_frame.size.height * 0.5)
                            .clamp(drawn_frame.origin.y + 8.0, drawn_bottom - 8.0),
                    )
                };
                let text_end = if on_left {
                    point(bounds.origin.x + bounds.size.width + TEXT_GAP, text_mid_y)
                } else {
                    point(bounds.origin.x - TEXT_GAP, text_mid_y)
                };
                let conn_color = if item.screen.out_of_date {
                    colors.warning.opacity(0.8 * note_alpha)
                } else {
                    colors.note_line.opacity(note_alpha)
                };
                let dot_color = if item.screen.out_of_date {
                    colors.warning.opacity(note_alpha)
                } else {
                    colors.text.opacity(note_alpha)
                };
                ops.push(DrawOp::Line {
                    from: frame_dot,
                    to: point(
                        frame_dot.x + (text_end.x - frame_dot.x) * note_alpha,
                        frame_dot.y + (text_end.y - frame_dot.y) * note_alpha,
                    ),
                    width: 1.0,
                    color: conn_color,
                    what,
                });
                ops.push(DrawOp::Ellipse {
                    center: frame_dot,
                    rx: (DOT_RADIUS * 0.85) * note_alpha,
                    ry: (DOT_RADIUS * 0.85) * note_alpha,
                    color: dot_color,
                    what,
                });
                text_ops(
                    ops,
                    &laid,
                    &pieces,
                    bounds.origin,
                    |_| (note_alpha, (1.0 - note_alpha) * 4.0),
                    what,
                );
            }
        }
    }

    // 7. Bottom-right local-only line: "screenshots stay on your computer".
    let local_alpha = if rm {
        1.0
    } else {
        crate::anim::ease_out_cubic(span(t, SCREEN_RISE_START + 0.25, 0.4))
    };
    if local_alpha > 0.0 {
        ops.push(DrawOp::Text {
            text: LOCAL_NOTE.to_string(),
            at: local_bounds.origin,
            size: NOTE_SIZE,
            line_height: local_h,
            color: colors.text_quiet.opacity(local_alpha),
            weight: FontWeight::NORMAL,
            mono: false,
            halo: None,
            what: Thing::ScreensLocal,
        });
    }

    hovered_screen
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

    let block_hulls: Vec<Vec<Pt>> = scene
        .grounds
        .iter()
        .flat_map(|g| g.slabs.iter())
        .flat_map(|s| s.blocks.iter())
        .map(|b| box_outline(view, &b.area))
        .collect();
    let bridge_hulls: Vec<Vec<Pt>> = scene
        .bridges
        .iter()
        .map(|b| box_outline(view, &b.area))
        .collect();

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
        if block_hulls.iter().any(|h| rect_meets_outline(&padded, h)) {
            return false;
        }
        if bridge_hulls.iter().any(|h| rect_meets_outline(&r, h)) {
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
        &block_hulls,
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

/// Left edge margin matching `parts_frame::LEFT`.
const PICKER_LEFT: f32 = 48.0;
/// Equal vertical step between candidate rows.
const PICKER_ROW_STEP: f32 = 34.0;
/// Font size and line height for candidate relative paths (JetBrains Mono).
const PICKER_TEXT_SIZE: f32 = 16.0;
const PICKER_TEXT_HEIGHT: f32 = 22.0;
/// Accent cursor block beside the active candidate (matches und's logo mark).
const PICKER_MARK_W: f32 = 4.0;
const PICKER_MARK_H: f32 = 18.0;
const PICKER_MARK_GAP: f32 = 12.0;
/// Breathing room between the candidate list and the dimmed picture to its right.
const PICKER_PICTURE_GAP: f32 = 36.0;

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

fn fit_candidate_label(label: &str, max_w: f32, measure: &dyn Measure) -> String {
    if measure.width(label, PICKER_TEXT_SIZE, FontWeight::BOLD, true) <= max_w {
        return label.to_string();
    }
    let chars: Vec<char> = label.chars().collect();
    for start in 1..chars.len() {
        let tail: String = std::iter::once('…')
            .chain(chars[start..].iter().copied())
            .collect();
        if measure.width(&tail, PICKER_TEXT_SIZE, FontWeight::BOLD, true) <= max_w {
            return tail;
        }
    }
    "…".to_string()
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
        let is_hovered = pointer.is_some_and(|p| {
            p.x >= hit_area.origin.x
                && p.x < hit_area.origin.x + hit_area.size.width
                && p.y >= hit_area.origin.y
                && p.y < hit_area.origin.y + hit_area.size.height
        });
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

/// Emits a small 3-face isometric plinth at the base of the screenshot post,
/// matching the ground/slab material of the picture.
fn emit_foot(ops: &mut Vec<DrawOp>, center: Pt, colors: &PartsColors, alpha: f32, what: Thing) {
    if alpha <= 0.0 {
        return;
    }
    let top = [
        point(center.x, center.y - FOOT_RY),
        point(center.x + FOOT_RX, center.y),
        point(center.x, center.y + FOOT_RY),
        point(center.x - FOOT_RX, center.y),
    ];
    let left_side = vec![
        top[3],
        top[2],
        point(top[2].x, top[2].y + FOOT_H),
        point(top[3].x, top[3].y + FOOT_H),
    ];
    let right_side = vec![
        top[2],
        top[1],
        point(top[1].x, top[1].y + FOOT_H),
        point(top[2].x, top[2].y + FOOT_H),
    ];
    let edge = Some(colors.tag_edge.opacity(alpha));
    ops.push(DrawOp::Polygon {
        points: left_side,
        fill: colors.slab.left.opacity(alpha),
        edge,
        what,
    });
    ops.push(DrawOp::Polygon {
        points: right_side,
        fill: colors.slab.right.opacity(alpha),
        edge,
        what,
    });
    ops.push(DrawOp::Polygon {
        points: top.to_vec(),
        fill: colors.slab.top.opacity(alpha),
        edge,
        what,
    });
}

/// Point on the edge of `frame` facing `target` for the screen-to-block leader.
fn frame_edge_toward(frame: Bounds<f32>, target: Pt) -> Pt {
    let cx = frame.origin.x + frame.size.width / 2.0;
    let cy = frame.origin.y + frame.size.height / 2.0;
    let dx = target.x - cx;
    let dy = target.y - cy;
    let hw = frame.size.width / 2.0;
    let hh = frame.size.height / 2.0;
    if dx.abs() < 1e-3 && dy.abs() < 1e-3 {
        return point(cx, frame.origin.y + frame.size.height);
    }
    let tx = if dx.abs() > 1e-3 {
        hw / dx.abs()
    } else {
        f32::MAX
    };
    let ty = if dy.abs() > 1e-3 {
        hh / dy.abs()
    } else {
        f32::MAX
    };
    let k = tx.min(ty);
    point(cx + dx * k, cy + dy * k)
}

/// Grid search for the best overlap-free frame position within the allowed
/// rectangle `[x_range.0..x_range.1] x [y_range.0..y_range.1]`.
fn search_frame_place(
    fw: f32,
    fh: f32,
    x_range: (f32, f32),
    y_range: (f32, f32),
    preferred: (f32, f32),
    is_clear: impl Fn(Bounds<f32>) -> bool,
    score: impl Fn(Bounds<f32>) -> f32,
) -> Option<Bounds<f32>> {
    let max_x = x_range.1 - fw;
    let max_y = y_range.1;
    if max_x < x_range.0 || max_y < y_range.0 {
        return None;
    }
    let mut best: Option<(f32, Bounds<f32>)> = None;
    let mut consider = |x: f32, y: f32| {
        let candidate = Bounds {
            origin: point(x, y),
            size: size(fw, fh),
        };
        if !is_clear(candidate) {
            return;
        }
        let s = score(candidate);
        if best.is_none_or(|(best_s, _)| s < best_s) {
            best = Some((s, candidate));
        }
    };

    // Try the exact preferred point first.
    consider(
        preferred.0.clamp(x_range.0, max_x),
        preferred.1.clamp(y_range.0, max_y),
    );

    // Scan from the bottom of y_range upward (closest above block first) across
    // x_range so we never miss an available sky pocket.
    let step_x = 20.0;
    let step_y = 14.0;
    let mut y = max_y;
    loop {
        let mut x = x_range.0;
        loop {
            consider(x, y);
            if x >= max_x {
                break;
            }
            x = (x + step_x).min(max_x);
        }
        if y <= y_range.0 {
            break;
        }
        y = (y - step_y).max(y_range.0);
    }

    best.map(|(_, b)| b)
}

/// Finds a clear place for a screenshot's callout beside its frame.
fn find_callout_place(
    frame: Bounds<f32>,
    callout_size: (f32, f32),
    limits: (f32, f32, f32, f32),
    is_clear: &impl Fn(Bounds<f32>) -> bool,
    block_hulls: &[Vec<Pt>],
    taken_stands: &[Bounds<f32>],
) -> Option<(Bounds<f32>, bool)> {
    let (cw, ch) = callout_size;
    let (min_x, top_limit, max_x, bottom_limit) = limits;
    let frame_mid_y = frame.origin.y + frame.size.height / 2.0;

    let mut best: Option<(f32, Bounds<f32>, bool)> = None;
    let consider = |best: &mut Option<(f32, Bounds<f32>, bool)>, x: f32, y: f32, on_left: bool| {
        let bounds = Bounds {
            origin: point(x, y),
            size: size(cw, ch),
        };
        if !is_clear(bounds) {
            return;
        }
        let from = if on_left {
            point(frame.origin.x, frame_mid_y)
        } else {
            point(frame.origin.x + frame.size.width, frame_mid_y)
        };
        let to = if on_left {
            point(
                bounds.origin.x + cw + TEXT_GAP,
                bounds.origin.y + NOTE_HEIGHT / 2.0,
            )
        } else {
            point(
                bounds.origin.x - TEXT_GAP,
                bounds.origin.y + NOTE_HEIGHT / 2.0,
            )
        };
        let dist = (to.x - from.x).hypot(to.y - from.y);
        let crossed_blocks: f32 = block_hulls.iter().map(|h| length_inside(h, from, to)).sum();
        let crossed_screens: f32 = taken_stands
            .iter()
            .filter(|s| {
                (s.origin.x - frame.origin.x).abs() > 1.0
                    || (s.origin.y - frame.origin.y).abs() > 1.0
            })
            .map(|s| {
                let hull = vec![
                    s.origin,
                    point(s.origin.x + s.size.width, s.origin.y),
                    point(s.origin.x + s.size.width, s.origin.y + s.size.height),
                    point(s.origin.x, s.origin.y + s.size.height),
                ];
                length_inside(&hull, from, to)
            })
            .sum();
        let cost = dist + crossed_blocks * 4.0 + crossed_screens * 8.0;
        if best.is_none_or(|(best_cost, _, _)| cost < best_cost) {
            *best = Some((cost, bounds, on_left));
        }
    };

    // Prefer right or left directly beside the frame at modest gaps.
    for gap in [22.0_f32, 42.0, 68.0, 100.0, 140.0, 190.0] {
        for dy in [
            0.0_f32, -16.0, 16.0, -32.0, 32.0, -52.0, 52.0, -76.0, 76.0, -104.0, 104.0,
        ] {
            let y = frame.origin.y + dy;
            consider(&mut best, frame.origin.x + frame.size.width + gap, y, false);
            consider(&mut best, frame.origin.x - gap - cw, y, true);
        }
    }

    if let Some((_, bounds, on_left)) = best {
        return Some((bounds, on_left));
    }

    // Fallback: scan the full canvas for any clear spot.
    let frame_cx = frame.origin.x + frame.size.width / 2.0;
    let mut y = top_limit;
    while y + ch <= bottom_limit {
        let mut x = min_x;
        while x + cw <= max_x {
            let on_left = x + cw / 2.0 < frame_cx;
            consider(&mut best, x, y, on_left);
            x += 28.0;
        }
        y += 20.0;
    }

    best.map(|(_, bounds, on_left)| (bounds, on_left))
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;
    use crate::canvas::parts::{FeaturePicture, PartsPicture};
    use crate::canvas::parts_features::{ExplainedMode, Progress};
    use crate::canvas::parts_frame::{build_frame, FrameInput, PartsMode, FIRST_CAMERA};
    use crate::canvas::parts_svg::{fonts_folder, to_svg, FontMeasure};
    use crate::theme::ThemeTokens;
    use und_core::requests::requests_in_store;
    use und_core::screens::{self, Source};
    use und_core::store::Store;
    use und_core::view::GraphIndex;
    use und_core::{scan, ScanOptions};

    /// Synthesizes a clean decoded RGBA test image (160x100) that looks like a
    /// miniature app screen (dark header bar, light page body, accent button).
    fn test_screen_image(accent: [u8; 3]) -> ScreenImage {
        let (w, h) = (160u32, 100u32);
        let mut rgba = vec![0u8; (w * h * 4) as usize];
        for y in 0..h {
            for x in 0..w {
                let color = if y < 16 {
                    [28, 31, 40, 255]
                } else if y > 72 && x > 102 && x < 146 && y < 88 {
                    [accent[0], accent[1], accent[2], 255]
                } else if y > 26 && y < 62 && x > 14 && x < 146 {
                    [213, 219, 228, 255]
                } else {
                    [230, 234, 240, 255]
                };
                let i = ((y * w + x) * 4) as usize;
                rgba[i..i + 4].copy_from_slice(&color);
            }
        }
        ScreenImage::from_rgba(w, h, rgba).expect("synthesized RGBA decodes cleanly")
    }

    /// Loads the `fixtures/webapp` sample project in a temp directory, scans
    /// it, applies the canned three-feature explanation, and returns
    /// `(temp_dir, index, store, picture)`.
    fn webapp_fixture(tag: &str, arrangement: &str) -> (PathBuf, GraphIndex, Store, PartsPicture) {
        let repo = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
        let fixture = repo.join("fixtures/webapp");
        let dir = std::env::temp_dir().join(format!(
            "und-screens-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos())
        ));
        let _ = std::fs::remove_dir_all(&dir);
        copy_dir(&fixture, &dir);

        let report = scan(&ScanOptions {
            root: dir.clone(),
            db_path: None,
            force: true,
        })
        .expect("webapp fixture scans");
        let mut store = Store::open(&report.db_path).expect("store opens");
        let answers = repo.join("crates/core/tests/explain");
        let mut good = std::fs::read_to_string(answers.join("good.json")).unwrap();
        if arrangement != "strips" {
            good = good.replace(
                "\"arrangement\": \"strips\"",
                &format!("\"arrangement\": \"{arrangement}\""),
            );
            if !good.contains("\"arrangement\"") {
                good = good.replace(
                    "\"recipe\": {",
                    &format!("\"recipe\": {{ \"arrangement\": \"{arrangement}\","),
                );
            }
        }
        und_core::explain::apply_features(&mut store, &good, "Claude Code")
            .expect("good.json applies");
        for key in [
            "uploading-a-video",
            "looking-at-past-scans",
            "keeping-scans-on-the-server",
        ] {
            let way_path = answers.join(format!("way-{key}.json"));
            if way_path.is_file() {
                let way = std::fs::read_to_string(&way_path).unwrap();
                let _ = und_core::explain::apply_way(&mut store, key, &way);
            }
        }
        let index = GraphIndex::new(store.load_graph().unwrap());
        let requests = requests_in_store(&index, &store).unwrap();
        let explained = store.explained().unwrap().unwrap();
        let mut picture =
            PartsPicture::of(&index, &requests, "scan-videos", Some(&dir)).expect("exact picture");
        let mut explained_with_look = explained;
        explained_with_look.recipe.arrangement = match arrangement {
            "islands" => und_core::explain::Arrangement::Islands,
            "building" => und_core::explain::Arrangement::Building,
            _ => und_core::explain::Arrangement::Strips,
        };
        picture.features = FeaturePicture::of(
            &index,
            &requests,
            &explained_with_look,
            "scan-videos",
            Some(&dir),
        );
        (dir, index, store, picture)
    }

    fn copy_dir(src: &Path, dst: &Path) {
        std::fs::create_dir_all(dst).unwrap();
        for entry in std::fs::read_dir(src).unwrap() {
            let entry = entry.unwrap();
            let path = entry.path();
            let target = dst.join(entry.file_name());
            if path.is_dir() {
                if entry.file_name() == ".und" {
                    continue;
                }
                copy_dir(&path, &target);
            } else {
                std::fs::copy(&path, &target).unwrap();
            }
        }
    }

    /// Builds three decoded test screenshots bound to three web-app functions
    /// present on the `fixtures/webapp` picture (the second marked out of date).
    fn three_test_screens(index: &GraphIndex) -> Vec<LoadedScreen> {
        let pick = |name: &str| {
            let (node_idx, node) = index
                .nodes()
                .iter()
                .enumerate()
                .find(|(_, n)| n.name == name)
                .unwrap_or_else(|| panic!("function {name} not in webapp fixture"));
            let path = node.path.clone().unwrap_or_else(|| node.id.clone());
            let place = match node.start_line {
                Some(line) => format!("{path}:{line}"),
                None => path,
            };
            (node_idx, node.name.clone(), place)
        };
        let (n1, fn1, p1) = pick("start");
        let (n2, fn2, p2) = pick("listScans");
        let (n3, fn3, p3) = pick("createScan");
        vec![
            LoadedScreen {
                id: 1,
                node: n1,
                function_name: fn1,
                place: p1,
                out_of_date: false,
                image: test_screen_image([140, 192, 250]),
            },
            LoadedScreen {
                id: 2,
                node: n2,
                function_name: fn2,
                place: p2,
                out_of_date: true,
                image: test_screen_image([217, 160, 74]),
            },
            LoadedScreen {
                id: 3,
                node: n3,
                function_name: fn3,
                place: p3,
                out_of_date: false,
                image: test_screen_image([226, 112, 92]),
            },
        ]
    }

    fn build_screen_frame(
        picture: &PartsPicture,
        by_feature: bool,
        screens: &[LoadedScreen],
        t: f32,
        reduce_motion: bool,
        colors: &PartsColors,
        measure: &dyn Measure,
    ) -> crate::canvas::parts_frame::Frame {
        let (scene, words, explained) = if by_feature {
            let f = picture.features.as_ref().expect("features present");
            (
                &f.scene,
                &f.words,
                Some(ExplainedMode {
                    agent: &f.said.explained.agent,
                    words: Some(&f.said),
                    progress: Progress::Shown,
                }),
            )
        } else {
            (&picture.scene, &picture.words, None)
        };
        let input = FrameInput {
            scene,
            words,
            camera: FIRST_CAMERA,
            colors,
            size: (1424.0, 838.0),
            t,
            reduce_motion,
            pointer: None,
            press: None,
            follow: [None; 3],
            mode: PartsMode {
                can_follow: picture.first_way().is_some(),
                explained,
                screens,
                ..Default::default()
            },
        };
        build_frame(&input, measure)
    }

    #[test]
    fn screen_image_swaps_rgba_to_bgra_for_gpui_render_image() {
        // Pure red pixel in RGBA: [255, 10, 20, 255] -> BGRA: [20, 10, 255, 255]
        let img = ScreenImage::from_rgba(1, 1, vec![255, 10, 20, 255]).expect("valid 1x1");
        let render = img.render_image();
        assert_eq!(render.as_bytes(0), Some(&[20u8, 10, 255, 255][..]));
        // Round-trip from the PNG bytes keeps the exact same BGRA order.
        let reloaded = ScreenImage::from_png(img.png_bytes().to_vec()).expect("valid PNG");
        assert_eq!(
            reloaded.render_image().as_bytes(0),
            Some(&[20u8, 10, 255, 255][..])
        );
    }

    #[test]
    fn three_screenshots_stand_cleanly_across_all_four_looks() {
        let theme = ThemeTokens::static_noir();
        let colors = PartsColors::of(&theme);
        let measure = FontMeasure::new(&fonts_folder());

        for (label, arrangement, by_feature) in [
            ("strips", "strips", true),
            ("islands", "islands", true),
            ("building", "building", true),
            ("exact", "strips", false),
        ] {
            let (dir, index, _store, picture) = webapp_fixture(label, arrangement);
            let screens = three_test_screens(&index);
            let frame = build_screen_frame(
                &picture, by_feature, &screens, 30.0, false, &colors, &measure,
            );
            let scene = if by_feature {
                &picture.features.as_ref().unwrap().scene
            } else {
                &picture.scene
            };
            let view = frame.view.expect("frame has view");

            // 1. Headline matches board B7 verbatim.
            let headline: String = frame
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
                .collect::<Vec<_>>()
                .join(" ");
            assert_eq!(headline, HEADLINE, "{label}: headline mismatch");

            // 2. Bottom-right local line is drawn in the lower-right quadrant.
            let local_op = frame.ops.iter().find_map(|op| match op {
                DrawOp::Text {
                    text,
                    at,
                    what: Thing::ScreensLocal,
                    ..
                } => Some((text.as_str(), *at)),
                _ => None,
            });
            let (local_text, local_at) = local_op.expect("bottom-right local line drawn");
            assert_eq!(local_text, LOCAL_NOTE, "{label}");
            assert!(
                local_at.x > 700.0 && local_at.y > 600.0,
                "{label}: bottom-right note not at bottom right: {local_at:?}"
            );

            // 3. All 3 screenshots are drawn as DrawOp::Image + Target::Screen hits.
            let images: Vec<(i64, Bounds<f32>)> = frame
                .ops
                .iter()
                .filter_map(|op| match op {
                    DrawOp::Image {
                        bounds,
                        what: Thing::Screen(id),
                        ..
                    } => Some((*id, *bounds)),
                    _ => None,
                })
                .collect();
            assert_eq!(images.len(), 3, "{label}: expected 3 screenshots");
            for screen in &screens {
                assert!(
                    frame
                        .hits
                        .iter()
                        .any(|h| h.target == Target::Screen(screen.id)),
                    "{label}: missing Target::Screen({}) hit",
                    screen.id
                );
            }

            // 4. Collect all blocks and all drawn names for zero-overlap checks.
            let block_hulls: Vec<Vec<Pt>> = scene
                .grounds
                .iter()
                .flat_map(|g| g.slabs.iter())
                .flat_map(|s| s.blocks.iter())
                .map(|b| box_outline(&view, &b.area))
                .collect();
            let name_boxes: Vec<(String, Bounds<f32>)> = frame
                .ops
                .iter()
                .filter_map(|op| match op {
                    DrawOp::Text {
                        text,
                        what:
                            Thing::BlockName(_)
                            | Thing::FileName(_)
                            | Thing::GroundName(_)
                            | Thing::FeatureName(_)
                            | Thing::TopLine
                            | Thing::ScreensLocal,
                        ..
                    } => Some((text.clone(), op_bounds(op, &measure)?)),
                    _ => None,
                })
                .collect();

            // 5. Each screenshot frame stands above its block and overlaps no
            //    block, no name, and no other screenshot.
            let frames: Vec<(i64, Bounds<f32>)> = frame
                .ops
                .iter()
                .filter_map(|op| match op {
                    DrawOp::Rect {
                        bounds,
                        what: Thing::Screen(id),
                        ..
                    } => Some((*id, *bounds)),
                    _ => None,
                })
                .collect();
            assert_eq!(frames.len(), 3, "{label}: expected 3 framed screenshots");

            for (i, (id, rect)) in frames.iter().enumerate() {
                let screen = screens.iter().find(|s| s.id == *id).unwrap();
                let block_ref = first_block_of(scene, screen.node).unwrap();
                let block_bounds = bounds_of(&box_outline(&view, &scene.block(block_ref).area));
                assert!(
                    rect.origin.y + rect.size.height <= block_bounds.origin.y,
                    "{label}: screen {id} bottom ({}) is not above its block top ({})",
                    rect.origin.y + rect.size.height,
                    block_bounds.origin.y
                );

                for hull in &block_hulls {
                    assert!(
                        !rect_meets_outline(rect, hull),
                        "{label}: screen {id} overlaps a block"
                    );
                }
                for (name, nb) in &name_boxes {
                    assert!(
                        !overlaps(rect, nb, 0.0),
                        "{label}: screen {id} overlaps name `{name}`"
                    );
                }
                for (other_id, other_rect) in &frames[i + 1..] {
                    assert!(
                        !overlaps(rect, other_rect, 0.0),
                        "{label}: screen {id} overlaps screen {other_id}"
                    );
                }

                // Every callout text word for this screen also clears blocks,
                // names, and all screenshot frames.
                for op in &frame.ops {
                    if matches!(op, DrawOp::Text { what, .. } if *what == Thing::Screen(*id)) {
                        let tb = op_bounds(op, &measure).unwrap();
                        for hull in &block_hulls {
                            assert!(
                                !rect_meets_outline(&tb, hull),
                                "{label}: callout text of screen {id} overlaps a block"
                            );
                        }
                        for (_, sr) in &frames {
                            assert!(
                                !overlaps(&tb, sr, 0.0),
                                "{label}: callout text of screen {id} overlaps a screenshot"
                            );
                        }
                    }
                }

                // Leader line + "{fn} runs from this screen" + mono file:line.
                let screen_lines = frame
                    .ops
                    .iter()
                    .filter(
                        |op| matches!(op, DrawOp::Line { what, .. } if *what == Thing::Screen(*id)),
                    )
                    .count();
                assert!(
                    screen_lines >= 2,
                    "{label}: screen {id} should have post + leader line (found {screen_lines})"
                );
                let screen_words: String = frame
                    .ops
                    .iter()
                    .filter_map(|op| match op {
                        DrawOp::Text { text, what, .. } if *what == Thing::Screen(*id) => {
                            Some(text.as_str())
                        }
                        _ => None,
                    })
                    .collect::<Vec<_>>()
                    .join(" ");
                let expected_phrase = format!("{} runs from this screen", screen.function_name);
                assert!(
                    screen_words.contains(&expected_phrase),
                    "{label}: screen {id} missing `{expected_phrase}` in `{screen_words}`"
                );
                let has_mono_place = frame.ops.iter().any(|op| {
                    matches!(
                        op,
                        DrawOp::Text { text, mono: true, what, .. }
                            if *what == Thing::Screen(*id) && text == &screen.place
                    )
                });
                assert!(
                    has_mono_place,
                    "{label}: screen {id} missing mono `{}`",
                    screen.place
                );

                // Out-of-date gold warning check.
                let gold_words: String = frame
                    .ops
                    .iter()
                    .filter_map(|op| match op {
                        DrawOp::Text {
                            text, color, what, ..
                        } if *what == Thing::Screen(*id)
                            && (color.h - colors.warning.h).abs() < 0.02
                            && color.s > 0.2 =>
                        {
                            Some(text.as_str())
                        }
                        _ => None,
                    })
                    .collect::<Vec<_>>()
                    .join(" ");
                if screen.out_of_date {
                    assert!(
                        gold_words.contains(OUT_OF_DATE_NOTE),
                        "{label}: out-of-date screen {id} missing gold warning (got `{gold_words}`)"
                    );
                } else {
                    assert!(
                        !gold_words.contains(OUT_OF_DATE_NOTE),
                        "{label}: fresh screen {id} should not show gold warning"
                    );
                }
            }

            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    #[test]
    fn motion_less_shows_screenshots_immediately_while_motion_rises_them() {
        let theme = ThemeTokens::static_noir();
        let colors = PartsColors::of(&theme);
        let measure = FontMeasure::new(&fonts_folder());
        let (dir, index, _store, picture) = webapp_fixture("motion", "strips");
        let screens = three_test_screens(&index);

        // Motion: Less at t = 0.0 -> all 3 screenshots at full resting place immediately.
        let instant = build_screen_frame(&picture, true, &screens, 0.0, true, &colors, &measure);
        let rested = build_screen_frame(&picture, true, &screens, 30.0, false, &colors, &measure);

        let image_pos = |frame: &crate::canvas::parts_frame::Frame| -> Vec<(i64, f32, f32)> {
            frame
                .ops
                .iter()
                .filter_map(|op| match op {
                    DrawOp::Image {
                        bounds,
                        alpha,
                        what: Thing::Screen(id),
                        ..
                    } => Some((*id, bounds.origin.y, *alpha)),
                    _ => None,
                })
                .collect()
        };
        let instant_imgs = image_pos(&instant);
        let rested_imgs = image_pos(&rested);
        assert_eq!(instant_imgs.len(), 3);
        assert_eq!(instant_imgs, rested_imgs);
        assert!(instant_imgs.iter().all(|(_, _, a)| (*a - 1.0).abs() < 1e-3));

        // Normal motion: at t = 0.0 no screenshots yet; mid-rise they are lower than rest.
        let early = build_screen_frame(&picture, true, &screens, 0.0, false, &colors, &measure);
        assert!(image_pos(&early).is_empty());

        let rising = build_screen_frame(
            &picture,
            true,
            &screens,
            SCREEN_RISE_START + 0.12,
            false,
            &colors,
            &measure,
        );
        let rising_imgs = image_pos(&rising);
        assert!(!rising_imgs.is_empty(), "first screenshot should be rising");
        let (first_id, rising_y, _) = rising_imgs[0];
        let (_, rested_y, _) = rested_imgs
            .iter()
            .copied()
            .find(|(id, _, _)| *id == first_id)
            .unwrap();
        assert!(
            rising_y > rested_y + 1.0,
            "rising screenshot ({rising_y}) should start below resting y ({rested_y})"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn unloadable_image_is_skipped_and_nothing_else_changes() {
        let theme = ThemeTokens::static_noir();
        let colors = PartsColors::of(&theme);
        let measure = FontMeasure::new(&fonts_folder());
        let (dir, index, store, picture) = webapp_fixture("corrupt", "strips");

        let shelf_dir = dir.join("shelf");
        let shelf = Shelf::at(&shelf_dir);
        let start_node = index
            .nodes()
            .iter()
            .find(|n| n.name == "start")
            .expect("start function");
        let valid = test_screen_image([140, 192, 250]);
        let added = screens::add_bytes(
            &store,
            &shelf,
            valid.png_bytes(),
            &start_node.id,
            Source::Person,
            None,
        )
        .expect("valid screenshot added");

        // Corrupt the stored PNG file on disk.
        std::fs::write(&added.image, b"not a valid png at all").unwrap();

        let loaded = load_screens(&index, &store, &shelf);
        assert!(
            loaded.is_empty(),
            "corrupt screenshot must be silently omitted"
        );

        // Picture with the unloadable screenshot produces the exact same ops as
        // a picture with no screenshots at all.
        let with_corrupt =
            build_screen_frame(&picture, true, &loaded, 30.0, true, &colors, &measure);
        let baseline = build_screen_frame(&picture, true, &[], 30.0, true, &colors, &measure);
        assert_eq!(with_corrupt.ops.len(), baseline.ops.len());
        let texts_of = |frame: &crate::canvas::parts_frame::Frame| -> Vec<String> {
            frame
                .ops
                .iter()
                .filter_map(|op| match op {
                    DrawOp::Text { text, .. } => Some(text.clone()),
                    _ => None,
                })
                .collect()
        };
        assert_eq!(texts_of(&with_corrupt), texts_of(&baseline));

        // Corrupt bytes directly passed to ScreenImage::from_png also return None.
        assert!(ScreenImage::from_png(b"garbage".to_vec()).is_none());
        assert!(ScreenImage::from_png(b"\x89PNG\r\n\x1a\ntruncated".to_vec()).is_none());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn foreign_map_skips_loading_screenshots() {
        let (dir, index, store, _) = webapp_fixture("foreign", "strips");
        let shelf_dir = dir.join("shelf");
        let shelf = Shelf::at(&shelf_dir);
        let start_node = index
            .nodes()
            .iter()
            .find(|n| n.name == "start")
            .expect("start function");
        let valid = test_screen_image([140, 192, 250]);
        screens::add_bytes(
            &store,
            &shelf,
            valid.png_bytes(),
            &start_node.id,
            Source::Person,
            None,
        )
        .expect("screenshot stored on own map");
        assert_eq!(load_screens(&index, &store, &shelf).len(), 1);

        // Open the same map with a different person's key so it reads as someone else's.
        let db_path = store.path().to_path_buf();
        drop(store);
        let foreign_store =
            Store::open_as(&db_path, &und_core::trust::PersonKey::random()).unwrap();
        assert!(!foreign_store.is_mine());
        assert!(
            load_screens(&index, &foreign_store, &shelf).is_empty(),
            "foreign maps must not load screenshots"
        );
        let err = screens::add_bytes(
            &foreign_store,
            &shelf,
            valid.png_bytes(),
            &start_node.id,
            Source::Person,
            None,
        )
        .expect_err("adding to a foreign map must fail with NotYours");
        assert!(
            err.downcast_ref::<und_core::trust::NotYours>().is_some(),
            "expected trust::NotYours, got {err:#}"
        );
        if let Some(foreign_picture) = PartsPicture::from_store_with_shelf(
            &index,
            &foreign_store,
            "scan-videos",
            &dir,
            Some(&shelf),
        ) {
            assert!(
                foreign_picture.screens.is_empty(),
                "PartsPicture::from_store_with_shelf must skip screenshots on foreign maps"
            );
        }

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn from_store_with_shelf_loads_and_detects_out_of_date_screenshots() {
        let (dir, index, store, _) = webapp_fixture("from-store", "strips");
        let shelf_dir = dir.join("shelf");
        let shelf = Shelf::at(&shelf_dir);
        let start_node = index
            .nodes()
            .iter()
            .find(|n| n.name == "start")
            .expect("start function");
        let valid = test_screen_image([140, 192, 250]);
        screens::add_bytes(
            &store,
            &shelf,
            valid.png_bytes(),
            &start_node.id,
            Source::Person,
            None,
        )
        .expect("screenshot stored");

        let pic_fresh =
            PartsPicture::from_store_with_shelf(&index, &store, "scan-videos", &dir, Some(&shelf))
                .expect("picture builds");
        assert_eq!(pic_fresh.screens.len(), 1);
        assert!(!pic_fresh.screens[0].out_of_date);

        // Modify src/main.tsx and rescan so the stored file_hash becomes stale.
        let main_tsx = dir.join("src/main.tsx");
        let mut src = std::fs::read_to_string(&main_tsx).unwrap();
        src.push_str("\n// touched after screenshot\n");
        std::fs::write(&main_tsx, src).unwrap();
        drop(store);

        let report = scan(&ScanOptions {
            root: dir.clone(),
            db_path: None,
            force: true,
        })
        .expect("rescan succeeds");
        let store2 = Store::open(&report.db_path).unwrap();
        let index2 = GraphIndex::new(store2.load_graph().unwrap());
        let pic_stale = PartsPicture::from_store_with_shelf(
            &index2,
            &store2,
            "scan-videos",
            &dir,
            Some(&shelf),
        )
        .expect("picture builds after rescan");
        assert_eq!(pic_stale.screens.len(), 1);
        assert!(
            pic_stale.screens[0].out_of_date,
            "screenshot should be marked out of date after its file changes"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn svg_embeds_png_data_uri_for_draw_op_image() {
        let theme = ThemeTokens::static_noir();
        let colors = PartsColors::of(&theme);
        let fonts = fonts_folder();
        let measure = FontMeasure::new(&fonts);
        let (dir, index, _store, picture) = webapp_fixture("svg-embed", "strips");
        let screens = three_test_screens(&index);
        let frame = build_screen_frame(&picture, true, &screens, 30.0, true, &colors, &measure);
        let svg = to_svg(&frame.ops, 1424.0, 838.0, colors.canvas, &fonts);
        assert_eq!(
            svg.matches("href=\"data:image/png;base64,").count(),
            3,
            "SVG must embed all 3 PNGs as base64 data URIs"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn pending_candidates_suggests_first_web_app_stop_on_b3_and_start_on_exact() {
        let (dir, index, _store, picture) = webapp_fixture("pending-suggest", "strips");

        let (b3_cands, b3_idx) = pending_candidates(&index, &picture, true).expect("B3 candidates");
        assert!(b3_cands.len() >= 3);
        assert_eq!(
            b3_cands[b3_idx].function_name, "start",
            "B3 must suggest the first web-app stop of the lead feature"
        );

        let (exact_cands, exact_idx) =
            pending_candidates(&index, &picture, false).expect("exact candidates");
        assert!(exact_cands.len() >= 3);
        assert_eq!(
            exact_cands[exact_idx].function_name, "start",
            "exact picture must suggest the first starting block"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn pending_screen_frame_highlights_block_with_callout_and_keep_cancel_buttons() {
        use crate::canvas::parts_frame::ActionKey;

        let theme = ThemeTokens::static_noir();
        let colors = PartsColors::of(&theme);
        let fonts = fonts_folder();
        let measure = FontMeasure::new(&fonts);
        let (dir, index, _store, picture) = webapp_fixture("pending-frame", "strips");
        let (cands, chosen) = pending_candidates(&index, &picture, true).unwrap();
        let pending = PendingScreen {
            source: PendingSource::Bytes(Vec::new()),
            candidates: cands,
            chosen,
        };
        let features = picture.features.as_ref().unwrap();
        let frame = build_frame(
            &FrameInput {
                scene: &features.scene,
                words: &features.words,
                camera: FIRST_CAMERA,
                size: (1424.0, 838.0),
                colors: &colors,
                t: 30.0,
                reduce_motion: true,
                pointer: None,
                press: None,
                follow: [None; 3],
                mode: PartsMode {
                    explained: Some(ExplainedMode {
                        agent: "Claude Code",
                        words: Some(&features.said),
                        progress: Progress::Shown,
                    }),
                    has_app: true,
                    pending_screen: pending.as_view(),
                    ..PartsMode::default()
                },
            },
            &measure,
        );

        let headline: String = frame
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
            .collect::<Vec<_>>()
            .join(" ");
        assert_eq!(headline, PENDING_HEADLINE);

        assert!(frame.ops.iter().any(|op| matches!(
            op,
            DrawOp::Ring {
                what: Thing::PendingScreen,
                ..
            }
        )));
        let callout: String = frame
            .ops
            .iter()
            .filter_map(|op| match op {
                DrawOp::Text {
                    text,
                    what: Thing::PendingScreen,
                    ..
                } => Some(text.as_str()),
                _ => None,
            })
            .collect::<Vec<_>>()
            .join(" ");
        assert!(
            callout.contains("this screen comes from start"),
            "{callout}"
        );
        assert!(callout.contains(PENDING_HINT), "{callout}");
        // Plain lowercase sentences never list key names.
        assert!(
            !callout.contains("Enter") && !callout.contains("Esc"),
            "{callout}"
        );

        assert!(frame
            .hits
            .iter()
            .any(|h| h.target == Target::Key(ActionKey::KeepScreen)));
        assert!(frame
            .hits
            .iter()
            .any(|h| h.target == Target::Key(ActionKey::CancelScreen)));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn screen_warning_renders_in_warning_color_next_to_row() {
        let theme = ThemeTokens::static_noir();
        let colors = PartsColors::of(&theme);
        let fonts = fonts_folder();
        let measure = FontMeasure::new(&fonts);
        let (dir, _index, _store, picture) = webapp_fixture("screen-warning", "strips");
        let features = picture.features.as_ref().unwrap();
        let msg = "logo.svg is not a PNG, JPEG or WebP image, so und did not add it";
        let frame = build_frame(
            &FrameInput {
                scene: &features.scene,
                words: &features.words,
                camera: FIRST_CAMERA,
                size: (1424.0, 838.0),
                colors: &colors,
                t: 30.0,
                reduce_motion: true,
                pointer: None,
                press: None,
                follow: [None; 3],
                mode: PartsMode {
                    explained: Some(ExplainedMode {
                        agent: "Claude Code",
                        words: Some(&features.said),
                        progress: Progress::Shown,
                    }),
                    has_app: true,
                    screen_warning: Some(msg),
                    ..PartsMode::default()
                },
            },
            &measure,
        );

        let warning_ops: Vec<_> = frame
            .ops
            .iter()
            .filter_map(|op| match op {
                DrawOp::Text {
                    text,
                    color,
                    what: Thing::ScreenWarning,
                    ..
                } => Some((text.as_str(), *color)),
                _ => None,
            })
            .collect();
        assert!(
            !warning_ops.is_empty(),
            "expected Thing::ScreenWarning text"
        );
        let joined: String = warning_ops
            .iter()
            .map(|(t, _)| *t)
            .collect::<Vec<_>>()
            .join(" ");
        assert_eq!(joined, msg);
        for (_, color) in warning_ops {
            assert_eq!(
                gpui::Hsla { a: 1.0, ..color },
                colors.warning,
                "refusal sentence must use theme warning color"
            );
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn candidate_picker_frame_aligns_paths_and_buttons_clear_of_picture() {
        use crate::canvas::parts_frame::ActionKey;

        let theme = ThemeTokens::static_noir();
        let colors = PartsColors::of(&theme);
        let fonts = fonts_folder();
        let measure = FontMeasure::new(&fonts);
        let (dir, _index, _store, picture) = webapp_fixture("cand-picker-frame", "strips");
        let features = picture.features.as_ref().unwrap();

        let picker = CandidatePicker::from_paths(
            &dir,
            vec![
                dir.join("assets/preview.png"),
                dir.join("docs/screenshot.png"),
                dir.join("docs/mobile-screen.webp"),
            ],
        )
        .expect("picker with 3 candidates");

        let frame = build_frame(
            &FrameInput {
                scene: &features.scene,
                words: &features.words,
                camera: FIRST_CAMERA,
                size: (1424.0, 838.0),
                colors: &colors,
                t: 30.0,
                reduce_motion: true,
                pointer: None,
                press: None,
                follow: [None; 3],
                mode: PartsMode {
                    explained: Some(ExplainedMode {
                        agent: "Claude Code",
                        words: Some(&features.said),
                        progress: Progress::Shown,
                    }),
                    has_app: true,
                    candidate_picker: Some(picker.as_view()),
                    ..PartsMode::default()
                },
            },
            &measure,
        );

        let headline: String = frame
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
            .collect::<Vec<_>>()
            .join(" ");
        assert_eq!(headline, CANDIDATES_HEADLINE);

        let rows: Vec<(usize, &str, Pt, FontWeight)> = frame
            .ops
            .iter()
            .filter_map(|op| match op {
                DrawOp::Text {
                    text,
                    at,
                    weight,
                    what: Thing::ScreenCandidate(idx),
                    ..
                } => Some((*idx, text.as_str(), *at, *weight)),
                _ => None,
            })
            .collect();
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0].1, "assets/preview.png");
        assert_eq!(rows[1].1, "docs/screenshot.png");
        assert_eq!(rows[2].1, "docs/mobile-screen.webp");
        // Shared left edge and equal vertical gaps.
        assert!((rows[0].2.x - rows[1].2.x).abs() < 0.01);
        assert!((rows[1].2.x - rows[2].2.x).abs() < 0.01);
        assert!((rows[1].2.y - rows[0].2.y - PICKER_ROW_STEP).abs() < 0.01);
        assert!((rows[2].2.y - rows[1].2.y - PICKER_ROW_STEP).abs() < 0.01);
        assert_eq!(rows[0].3, FontWeight::BOLD);
        assert_eq!(rows[1].3, FontWeight::NORMAL);

        // Clickable candidate hits and glass action buttons.
        for idx in 0..3 {
            assert!(frame
                .hits
                .iter()
                .any(|h| h.target == Target::ScreenCandidate(idx)));
        }
        assert!(frame
            .hits
            .iter()
            .any(|h| h.target == Target::Key(ActionKey::PickScreenCandidate)));
        assert!(frame
            .hits
            .iter()
            .any(|h| h.target == Target::Key(ActionKey::ChooseScreenFile)));
        assert!(frame
            .hits
            .iter()
            .any(|h| h.target == Target::Key(ActionKey::CancelScreen)));

        // Candidate rows never overlap drawn blocks or action buttons.
        let cand_boxes: Vec<Bounds<f32>> = frame
            .hits
            .iter()
            .filter(|h| matches!(h.target, Target::ScreenCandidate(_)))
            .map(|h| h.area)
            .collect();
        let button_boxes: Vec<Bounds<f32>> = frame
            .hits
            .iter()
            .filter(|h| matches!(h.target, Target::Key(_)))
            .map(|h| h.area)
            .collect();
        for cb in &cand_boxes {
            for bb in &button_boxes {
                assert!(!overlaps(cb, bb, 0.0), "candidate overlaps button");
            }
        }
        if let Some(view) = frame.view {
            for g in &features.scene.grounds {
                for s in &g.slabs {
                    for b in &s.blocks {
                        let hull = box_outline(&view, &b.area);
                        for cb in &cand_boxes {
                            assert!(
                                !rect_meets_outline(cb, &hull),
                                "candidate row must stay clear of 3D picture blocks"
                            );
                        }
                    }
                }
            }
        }

        // Empty list returns None; 20 candidates stay within bounds and scroll cleanly.
        assert!(CandidatePicker::from_paths(&dir, Vec::new()).is_none());
        let twenty_paths: Vec<PathBuf> = (0..20)
            .map(|i| dir.join(format!("docs/screen-{i:02}.png")))
            .collect();
        let mut twenty = CandidatePicker::from_paths(&dir, twenty_paths).unwrap();
        twenty.chosen = 19;
        let twenty_frame = build_frame(
            &FrameInput {
                scene: &features.scene,
                words: &features.words,
                camera: FIRST_CAMERA,
                size: (1280.0, 520.0),
                colors: &colors,
                t: 30.0,
                reduce_motion: true,
                pointer: None,
                press: None,
                follow: [None; 3],
                mode: PartsMode {
                    explained: Some(ExplainedMode {
                        agent: "Claude Code",
                        words: Some(&features.said),
                        progress: Progress::Shown,
                    }),
                    has_app: true,
                    candidate_picker: Some(twenty.as_view()),
                    ..PartsMode::default()
                },
            },
            &measure,
        );
        assert!(
            twenty_frame
                .hits
                .iter()
                .any(|h| h.target == Target::ScreenCandidate(19)),
            "chosen 20th candidate must remain visible in scrolled window"
        );
        let twenty_buttons: Vec<Bounds<f32>> = twenty_frame
            .hits
            .iter()
            .filter(|h| matches!(h.target, Target::Key(_)))
            .map(|h| h.area)
            .collect();
        for hit in twenty_frame
            .hits
            .iter()
            .filter(|h| matches!(h.target, Target::ScreenCandidate(_)))
        {
            for bb in &twenty_buttons {
                assert!(
                    !overlaps(&hit.area, bb, 0.0),
                    "scrolled candidates must stay clear of action row"
                );
            }
        }

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Writes SVG check pictures of the add step with project candidates
    /// into `UND_PARTS_OUT/screen-candidates` (board B7, #286).
    /// Run manually with:
    /// `UND_PARTS_OUT=/tmp/und-screen-candidates cargo test -p und-app-gpui candidate_picker_svg_writes_stills -- --ignored`
    #[test]
    #[ignore]
    fn candidate_picker_svg_writes_stills() {
        let Ok(out) = std::env::var("UND_PARTS_OUT") else {
            eprintln!("UND_PARTS_OUT is not set: nothing to write");
            return;
        };
        let out_dir = PathBuf::from(&out).join("screen-candidates");
        let _ = std::fs::remove_dir_all(&out_dir);
        std::fs::create_dir_all(&out_dir).unwrap();

        let theme = ThemeTokens::static_noir();
        let colors = PartsColors::of(&theme);
        let fonts = fonts_folder();
        let measure = FontMeasure::new(&fonts);
        let (dir, index, _store, picture) = webapp_fixture("cand-svg", "strips");
        let features = picture.features.as_ref().unwrap();
        let (cands, chosen) = pending_candidates(&index, &picture, true).unwrap();

        let base_explained = || {
            Some(ExplainedMode {
                agent: "Claude Code",
                words: Some(&features.said),
                progress: Progress::Shown,
            })
        };
        let render = |mode: PartsMode<'_>, pointer: Option<Pt>| {
            let f = build_frame(
                &FrameInput {
                    scene: &features.scene,
                    words: &features.words,
                    camera: FIRST_CAMERA,
                    size: (1424.0, 838.0),
                    colors: &colors,
                    t: 30.0,
                    reduce_motion: true,
                    pointer,
                    press: None,
                    follow: [None; 3],
                    mode,
                },
                &measure,
            );
            to_svg(&f.ops, 1424.0, 838.0, colors.canvas, &fonts)
        };

        let mut picker = CandidatePicker::from_paths(
            &dir,
            vec![
                dir.join("assets/home-preview.png"),
                dir.join("docs/screenshot.png"),
                dir.join("docs/upload-screen.png"),
            ],
        )
        .unwrap();

        let first = render(
            PartsMode {
                explained: base_explained(),
                has_app: true,
                candidate_picker: Some(picker.as_view()),
                ..PartsMode::default()
            },
            None,
        );
        std::fs::write(out_dir.join("01-candidates.svg"), &first).unwrap();

        picker.chosen = 1;
        let second = render(
            PartsMode {
                explained: base_explained(),
                has_app: true,
                candidate_picker: Some(picker.as_view()),
                ..PartsMode::default()
            },
            None,
        );
        std::fs::write(out_dir.join("02-candidates-selected-second.svg"), &second).unwrap();

        let pending = PendingScreen {
            source: PendingSource::ProjectFile(picker.candidates[1].path.clone()),
            candidates: cands,
            chosen,
        };
        let point_at_code = render(
            PartsMode {
                explained: base_explained(),
                has_app: true,
                pending_screen: pending.as_view(),
                ..PartsMode::default()
            },
            None,
        );
        std::fs::write(
            out_dir.join("03-candidate-point-at-code.svg"),
            &point_at_code,
        )
        .unwrap();

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Writes SVG check pictures and 30 fps clip frames for `add-screen.mp4`
    /// into `UND_PARTS_OUT/add-screen` (board B7, #285).
    /// Run manually with:
    /// `UND_PARTS_OUT=/tmp/und-add-screen cargo test -p und-app-gpui add_screen_svg_writes_stills_and_clip -- --ignored`
    #[test]
    #[ignore]
    fn add_screen_svg_writes_stills_and_clip() {
        let Ok(out) = std::env::var("UND_PARTS_OUT") else {
            eprintln!("UND_PARTS_OUT is not set: nothing to write");
            return;
        };
        let out_dir = PathBuf::from(&out).join("add-screen");
        let frames_dir = out_dir.join("clip-frames");
        let _ = std::fs::remove_dir_all(&out_dir);
        std::fs::create_dir_all(&frames_dir).unwrap();

        let theme = ThemeTokens::static_noir();
        let colors = PartsColors::of(&theme);
        let fonts = fonts_folder();
        let measure = FontMeasure::new(&fonts);
        let (dir, index, _store, picture) = webapp_fixture("add-screen-svg", "strips");
        let features = picture.features.as_ref().unwrap();
        let (cands, chosen) = pending_candidates(&index, &picture, true).unwrap();
        let screens = three_test_screens(&index);

        let render_mode = |mode: PartsMode<'_>, t: f32, rm: bool| {
            let f = build_frame(
                &FrameInput {
                    scene: &features.scene,
                    words: &features.words,
                    camera: FIRST_CAMERA,
                    size: (1424.0, 838.0),
                    colors: &colors,
                    t,
                    reduce_motion: rm,
                    pointer: None,
                    press: None,
                    follow: [None; 3],
                    mode,
                },
                &measure,
            );
            to_svg(&f.ops, 1424.0, 838.0, colors.canvas, &fonts)
        };
        let base_explained = || {
            Some(ExplainedMode {
                agent: "Claude Code",
                words: Some(&features.said),
                progress: Progress::Shown,
            })
        };

        // 1. Before screenshot: B3 with "Add a screenshot" 4th button.
        let before = render_mode(
            PartsMode {
                explained: base_explained(),
                has_app: true,
                ..PartsMode::default()
            },
            30.0,
            true,
        );
        std::fs::write(out_dir.join("01-before.svg"), &before).unwrap();

        // 2. Point-at-code mode on suggested block (`start`).
        let pending_first = PendingScreen {
            source: PendingSource::Bytes(Vec::new()),
            candidates: cands.clone(),
            chosen,
        };
        let suggest = render_mode(
            PartsMode {
                explained: base_explained(),
                has_app: true,
                pending_screen: pending_first.as_view(),
                ..PartsMode::default()
            },
            30.0,
            true,
        );
        std::fs::write(out_dir.join("02-suggest.svg"), &suggest).unwrap();

        // 3. Arrow moved to next block.
        let next_idx = (chosen + 1) % cands.len();
        let pending_next = PendingScreen {
            source: PendingSource::Bytes(Vec::new()),
            candidates: cands,
            chosen: next_idx,
        };
        let moved = render_mode(
            PartsMode {
                explained: base_explained(),
                has_app: true,
                pending_screen: pending_next.as_view(),
                ..PartsMode::default()
            },
            30.0,
            true,
        );
        std::fs::write(out_dir.join("03-moved.svg"), &moved).unwrap();

        // 4. Kept screenshot standing on its post.
        let one_screen = &screens[..1];
        let kept = render_mode(
            PartsMode {
                explained: base_explained(),
                has_app: true,
                screens: one_screen,
                ..PartsMode::default()
            },
            30.0,
            true,
        );
        std::fs::write(out_dir.join("04-kept.svg"), &kept).unwrap();

        // 5. Selected screenshot showing Remove button.
        let selected = render_mode(
            PartsMode {
                explained: base_explained(),
                has_app: true,
                screens: one_screen,
                selected: Some(Target::Screen(one_screen[0].id)),
                ..PartsMode::default()
            },
            30.0,
            true,
        );
        std::fs::write(out_dir.join("05-selected.svg"), &selected).unwrap();

        // 6. Refused image warning next to row.
        let refused = render_mode(
            PartsMode {
                explained: base_explained(),
                has_app: true,
                screen_warning: Some(
                    "logo.svg is not a PNG, JPEG or WebP image, so und did not add it",
                ),
                ..PartsMode::default()
            },
            30.0,
            true,
        );
        std::fs::write(out_dir.join("06-refused.svg"), &refused).unwrap();

        // Short 30 fps clip sequence: before -> suggest -> moved -> rising kept screenshot.
        let mut frame_idx = 0usize;
        for svg in [&before, &suggest, &moved] {
            for _ in 0..20 {
                std::fs::write(frames_dir.join(format!("f{frame_idx:04}.svg")), svg).unwrap();
                frame_idx += 1;
            }
        }
        for i in 0..36 {
            let t = SCREEN_RISE_START + (i as f32 / 30.0);
            let svg = render_mode(
                PartsMode {
                    explained: base_explained(),
                    has_app: true,
                    screens: one_screen,
                    ..PartsMode::default()
                },
                t,
                false,
            );
            std::fs::write(frames_dir.join(format!("f{frame_idx:04}.svg")), svg).unwrap();
            frame_idx += 1;
        }

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Writes SVG check pictures (strips, islands, building, exact, motion-less)
    /// and 30 fps animation frames for `screens.mp4` into `UND_PARTS_OUT/screens`.
    /// Run manually with:
    /// `UND_PARTS_OUT=/tmp/und-screens cargo test -p und-app-gpui screens_svg_writes_stills_and_clip -- --ignored`
    #[test]
    #[ignore]
    fn screens_svg_writes_stills_and_clip() {
        let Ok(out) = std::env::var("UND_PARTS_OUT") else {
            eprintln!("UND_PARTS_OUT is not set: nothing to write");
            return;
        };
        let out_dir = PathBuf::from(&out).join("screens");
        let frames_dir = out_dir.join("clip-frames");
        let _ = std::fs::remove_dir_all(&out_dir);
        std::fs::create_dir_all(&frames_dir).unwrap();

        let theme = ThemeTokens::static_noir();
        let colors = PartsColors::of(&theme);
        let fonts = fonts_folder();
        let measure = FontMeasure::new(&fonts);

        for (label, arrangement, by_feature) in [
            ("strips", "strips", true),
            ("islands", "islands", true),
            ("building", "building", true),
            ("exact", "strips", false),
        ] {
            let (dir, index, _store, picture) = webapp_fixture(label, arrangement);
            let screens = three_test_screens(&index);
            let frame = build_screen_frame(
                &picture, by_feature, &screens, 30.0, false, &colors, &measure,
            );
            let svg = to_svg(&frame.ops, 1424.0, 838.0, colors.canvas, &fonts);
            std::fs::write(out_dir.join(format!("{label}.svg")), svg).unwrap();

            if label == "strips" {
                let less =
                    build_screen_frame(&picture, true, &screens, 0.0, true, &colors, &measure);
                let less_svg = to_svg(&less.ops, 1424.0, 838.0, colors.canvas, &fonts);
                std::fs::write(out_dir.join("strips-motion-less.svg"), less_svg).unwrap();

                const FPS: f32 = 30.0;
                let total = (3.6 * FPS) as usize;
                for i in 0..total {
                    let t = i as f32 / FPS;
                    let f =
                        build_screen_frame(&picture, true, &screens, t, false, &colors, &measure);
                    let svg = to_svg(&f.ops, 1424.0, 838.0, colors.canvas, &fonts);
                    std::fs::write(frames_dir.join(format!("f{i:04}.svg")), svg).unwrap();
                }
            }
            let _ = std::fs::remove_dir_all(&dir);
        }
    }
}
