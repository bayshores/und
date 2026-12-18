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
use und_core::screens::{
    ArtifactKind, Screen, Shelf, Source, TableSnapshot, DECODE_LIMIT, FILE_LIMIT, PIXEL_LIMIT,
    SIDE_LIMIT,
};
use und_core::store::Store;
use und_core::view::GraphIndex;

use crate::anim::motion::span;
use crate::canvas::draw::note::{DOT_RADIUS, TEXT_GAP};
use crate::canvas::draw::shape::Pt;
use crate::canvas::parts::PartsPicture;
use crate::canvas::parts_follow::StopOn;
#[cfg(test)]
use crate::canvas::parts_frame::rect_meets_outline;
use crate::canvas::parts_frame::{
    bounds_of, box_outline, lay_out, mix, note_dot, op_bounds, overlaps, rect_length_inside,
    text_ops, BoundedHull, DrawOp, FrameView, Hit, Measure, PartsColors, Piece, Target, Thing,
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
pub const VISUALS_LOCAL_NOTE: &str = "visuals stay on your computer";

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
        if std::env::var_os("UND_SETTINGS_DIR").is_some() {
            if let Some(dir) = crate::config::folder() {
                return Some(Shelf::at(&dir));
            }
        }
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

/// When screenshots begin rising onto their posts, in seconds.
pub const SCREEN_RISE_START: f32 = 1.6;
/// Delay between consecutive screenshots rising, in seconds.
pub const SCREEN_RISE_STEP: f32 = 0.22;
/// How long one screenshot takes to rise onto its post, in seconds.
pub const SCREEN_RISE_LEN: f32 = 0.45;
/// How many pixels a screenshot rises during its arrival animation.
pub const SCREEN_RISE_PX: f32 = 36.0;

/// Maximum inner image size inside a 3D visual card (`154 x 99` inside a
/// `160 x 105` frame with a `3 px` bezel) so website screenshots, notebook
/// plots, and native DataFrame tables stay crisp and readable right in 3D.
const MAX_IMAGE_W: f32 = 154.0;
const MAX_IMAGE_H: f32 = 99.0;
const MIN_IMAGE_W: f32 = 44.0;
const MIN_IMAGE_H: f32 = 30.0;
/// Outer dimensions for native DataFrame table cards standing in 3D.
const TABLE_CARD_W: f32 = 160.0;
const TABLE_CARD_H: f32 = 105.0;
const FRAME_BEZEL: f32 = 3.0;
const FRAME_RADIUS: f32 = 6.0;
const IMAGE_RADIUS: f32 = 3.5;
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
const SCREEN_GAP: f32 = 14.0;
const CALLOUT_MAX_W: f32 = 300.0;
const NOTE_SIZE: f32 = 16.0;
const NOTE_HEIGHT: f32 = 22.4;
const PLACE_SIZE: f32 = 15.0;
const LOCAL_MARGIN: f32 = 36.0;

/// Extra sky headroom reserved above the 3D scene when visuals stand in the
/// picture, so even the highest block has clean air above it below the headline.
pub const SKY_HEADROOM: f32 = 138.0;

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
    has_transparency: bool,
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
        let mut has_transparency = false;
        // GPUI 0.2.2 RenderImage expects BGRA pixel order (see gpui::elements::img).
        for pixel in bgra.as_chunks_mut::<4>().0 {
            if pixel[3] < 250 {
                has_transparency = true;
            }
            pixel.swap(0, 2);
        }
        let render = Arc::new(RenderImage::new(vec![image::Frame::new(bgra)]));
        Some(Self {
            inner: Arc::new(ScreenImageData {
                width,
                height,
                has_transparency,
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
        let mut has_transparency = false;
        // Convert RGBA -> BGRA for GPUI 0.2.2 RenderImage.
        for pixel in rgba.as_chunks_mut::<4>().0 {
            if pixel[3] < 250 {
                has_transparency = true;
            }
            pixel.swap(0, 2);
        }
        let bgra_img = image::RgbaImage::from_raw(width, height, rgba)?;
        let render = Arc::new(RenderImage::new(vec![image::Frame::new(bgra_img)]));
        Some(Self {
            inner: Arc::new(ScreenImageData {
                width,
                height,
                has_transparency,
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
        let bytes = std::fs::read(path).ok()?; // perf-allow: background screen load, never called in render/paint
        Self::from_png(bytes)
    }

    pub fn dimensions(&self) -> (u32, u32) {
        (self.inner.width, self.inner.height)
    }

    pub fn has_transparency(&self) -> bool {
        self.inner.has_transparency
    }

    #[cfg(test)]
    pub fn png_bytes(&self) -> &[u8] {
        &self.inner.png
    }

    pub fn render_image(&self) -> Arc<RenderImage> {
        Arc::clone(&self.inner.render)
    }
}

/// Parses the 0-based cell index from a notebook `cell_ref` such as `"cell:12:0"`.
pub fn parse_cell_index(cell_ref: Option<&str>) -> Option<usize> {
    let raw = cell_ref?.trim();
    let rest = raw.strip_prefix("cell:")?;
    let first = rest.split(':').next()?;
    first.parse::<usize>().ok()
}

/// One visual artifact (UI screenshot, notebook plot, DataFrame table, or diagram)
/// ready to stand in the 3D picture and open in the Visual Inspector Lightbox.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LoadedScreen {
    pub id: i64,
    /// Index of the primary target node in `GraphIndex` (function, class, file,
    /// notebook section, dataset, etc.).
    pub node: usize,
    /// Optional fallback file node index in `GraphIndex`, used when `node` is
    /// not directly visible in the current `PartsScene`.
    pub fallback_node: Option<usize>,
    /// Target node id in the graph (`Screen::function`).
    pub target_id: String,
    /// Owning file path (`Screen::file`).
    pub file: String,
    /// Optional source line range of the target node.
    pub start_line: Option<u32>,
    pub end_line: Option<u32>,
    /// Display name of the target node (e.g. `"start"` or `"Explore"`).
    pub function_name: String,
    /// Mono location string (e.g. `"src/main.tsx:3"` or `"analysis.ipynb · cell 4"`).
    pub place: String,
    /// Kind of visual artifact (`UiScreen`, `Plot`, `Table`, `Diagram`).
    pub kind: ArtifactKind,
    /// Provenance (`Person`, `Agent`, `Project`, `NotebookOutput`).
    pub source: Source,
    /// Optional short human-readable caption.
    pub caption: Option<String>,
    /// Optional notebook cell reference (e.g. `"cell:12:0"`).
    pub cell_ref: Option<String>,
    /// Optional label (e.g. agent name).
    pub label: Option<String>,
    /// True when the target's file changed since the visual was added.
    pub out_of_date: bool,
    /// Decoded image for image-backed visuals (`None` for native tables).
    pub image: Option<ScreenImage>,
    /// Structured table snapshot for `ArtifactKind::Table` visuals.
    pub table: Option<TableSnapshot>,
}

impl LoadedScreen {
    /// True when this visual renders as a native vector/text DataFrame table.
    pub fn is_table(&self) -> bool {
        self.kind == ArtifactKind::Table && self.table.is_some()
    }

    /// Short lowercase badge word describing the visual kind.
    pub fn kind_badge(&self) -> &'static str {
        match self.kind {
            ArtifactKind::UiScreen => "screen",
            ArtifactKind::Plot => "chart",
            ArtifactKind::Table => "table",
            ArtifactKind::Diagram => "diagram",
        }
    }

    /// True when this visual was added by a person, agent, or project picker
    /// (and can be removed from the Lightbox). Auto-extracted notebook outputs
    /// live inside the `.ipynb` file and stay synced with scans.
    pub fn can_remove(&self) -> bool {
        self.source != Source::NotebookOutput
    }

    /// 0-based notebook cell index parsed from `cell_ref`, if present.
    pub fn cell_index(&self) -> Option<usize> {
        parse_cell_index(self.cell_ref.as_deref())
    }

    /// Plain lowercase provenance phrase for the Lightbox companion pane.
    pub fn source_phrase(&self) -> String {
        match self.source {
            Source::NotebookOutput => match self.cell_index() {
                Some(idx) => format!("from notebook cell {}", idx + 1),
                None => "from notebook".to_string(),
            },
            Source::Agent => match self.label.as_deref() {
                Some(agent) if !agent.trim().is_empty() => format!("from {agent}"),
                _ => "from your agent".to_string(),
            },
            Source::Project => "from your project".to_string(),
            Source::Person => match self.kind {
                ArtifactKind::UiScreen => "screenshot".to_string(),
                ArtifactKind::Plot => "chart".to_string(),
                ArtifactKind::Table => "table".to_string(),
                ArtifactKind::Diagram => "diagram".to_string(),
            },
        }
    }

    /// Plain lowercase caption for display in the Lightbox (falls back cleanly
    /// when no explicit caption was stored).
    pub fn display_caption(&self) -> String {
        if let Some(cap) = self.caption.as_deref().filter(|s| !s.trim().is_empty()) {
            return cap.to_lowercase();
        }
        match self.kind {
            ArtifactKind::UiScreen => format!("{} runs from this screen", self.function_name),
            ArtifactKind::Plot => format!("chart from {}", self.function_name),
            ArtifactKind::Table => format!("table from {}", self.function_name),
            ArtifactKind::Diagram => format!("diagram for {}", self.function_name),
        }
    }
}

/// Loads all visual artifacts of `store` from `shelf` (including auto-extracted
/// notebook plots and native `TableSnapshot`s).
///
/// On a foreign map (`!store.is_mine()`), `und_core::screens::list` returns an
/// empty list (`trust::NotYours`), so no visuals are loaded. Any visual whose
/// target and fallback are missing from `index`, or whose image cannot be read
/// or decoded, is gracefully skipped.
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

/// Resolves `records` against `index` and `hashes`, decoding image artifacts
/// with `decode` and parsing `TableSnapshot`s for `ArtifactKind::Table`.
/// Unresolved targets and unloadable images are omitted cleanly.
pub fn load_from_records(
    index: &GraphIndex,
    records: &[Screen],
    hashes: &HashMap<String, String>,
    decode: impl Fn(&Screen) -> Option<ScreenImage>,
) -> Vec<LoadedScreen> {
    let nodes = index.nodes();
    let mut loaded = Vec::new();
    for screen in records {
        let fallback_node = screen
            .fallback_file
            .as_deref()
            .and_then(|f| index.node_index(f))
            .or_else(|| index.node_index(&screen.file));
        let Some(node_idx) = index.node_index(&screen.function).or(fallback_node) else {
            continue;
        };
        let resolved_fallback = fallback_node.or_else(|| index.file_of(node_idx));

        let (image, table) = if screen.kind == ArtifactKind::Table {
            let Some(tbl) = screen.table() else {
                continue;
            };
            (None, Some(tbl))
        } else {
            let Some(img) = decode(screen) else {
                continue;
            };
            (Some(img), None)
        };

        let node = &nodes[node_idx];
        let path = node.path.clone().unwrap_or_else(|| screen.file.clone());
        let place = if let Some(cell_idx) = parse_cell_index(screen.cell_ref.as_deref()) {
            format!("{path}#cell-{}", cell_idx + 1)
        } else {
            match node.start_line {
                Some(line) => format!("{path}:{line}"),
                None => path.clone(),
            }
        };
        loaded.push(LoadedScreen {
            id: screen.id,
            node: node_idx,
            fallback_node: resolved_fallback,
            target_id: screen.function.clone(),
            file: screen.file.clone(),
            start_line: node.start_line,
            end_line: node.end_line,
            function_name: node.name.clone(),
            place,
            kind: screen.kind,
            source: screen.source,
            caption: screen.display_caption().map(str::to_string),
            cell_ref: screen.cell_ref.clone(),
            label: screen.label.clone(),
            out_of_date: screen.is_out_of_date(hashes),
            image,
            table,
        });
    }
    loaded
}

/// Returns the `(LoadedScreen, BlockRef)` pairs that match a block in `scene`,
/// using flexible fallback binding:
/// 1. Exact block whose `block.node == screen.node`
/// 2. First block on a slab whose `slab.file == screen.node`
/// 3. Exact block whose `block.node == fallback_node`
/// 4. First block on a slab whose `slab.file == fallback_node`
///
/// Visuals anchored to functions, classes, files, notebook sections, or
/// datasets therefore stay visible even when a scene groups them at file level.
pub fn active_screens<'a>(
    scene: &PartsScene,
    screens: &'a [LoadedScreen],
) -> Vec<(&'a LoadedScreen, BlockRef)> {
    if screens.is_empty() {
        return Vec::new();
    }
    // Single O(blocks) index pass instead of 4 linear scene scans per visual.
    let mut by_block_node: HashMap<usize, BlockRef> = HashMap::new();
    let mut by_slab_file: HashMap<usize, BlockRef> = HashMap::new();
    for (g, ground) in scene.grounds.iter().enumerate() {
        for (s, slab) in ground.slabs.iter().enumerate() {
            if !slab.blocks.is_empty() {
                by_slab_file.entry(slab.file).or_insert(BlockRef {
                    ground: g,
                    slab: s,
                    block: 0,
                });
            }
            for (b, block) in slab.blocks.iter().enumerate() {
                by_block_node.entry(block.node).or_insert(BlockRef {
                    ground: g,
                    slab: s,
                    block: b,
                });
            }
        }
    }
    screens
        .iter()
        .filter_map(|screen| {
            let at = by_block_node
                .get(&screen.node)
                .copied()
                .or_else(|| by_slab_file.get(&screen.node).copied())
                .or_else(|| {
                    screen
                        .fallback_node
                        .and_then(|fb| by_block_node.get(&fb).copied())
                })
                .or_else(|| {
                    screen
                        .fallback_node
                        .and_then(|fb| by_slab_file.get(&fb).copied())
                })?;
            Some((screen, at))
        })
        .collect()
}

#[cfg(test)]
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

/// Outer frame dimensions for a 3D visual card (bezel + image or native table),
/// targeting up to `160 x 105` on normal viewports and gently compacting on
/// smaller windows so cards stay overlap-free.
fn card_size_for(screen: &LoadedScreen, room: (f32, f32)) -> (f32, f32) {
    let scale_room = if room.0 < 1050.0 || room.1 < 680.0 {
        0.82
    } else {
        1.0
    };
    if screen.is_table() {
        return (
            (TABLE_CARD_W * scale_room).round(),
            (TABLE_CARD_H * scale_room).round(),
        );
    }
    let Some(image) = screen.image.as_ref() else {
        return (
            (TABLE_CARD_W * scale_room).round(),
            (TABLE_CARD_H * scale_room).round(),
        );
    };
    let max_w = MAX_IMAGE_W * scale_room;
    let max_h = MAX_IMAGE_H * scale_room;
    let (iw, ih) = image.dimensions();
    let (w, h) = (iw.max(1) as f32, ih.max(1) as f32);
    let scale = (max_w / w).min(max_h / h);
    let img_w = (w * scale).clamp(MIN_IMAGE_W, max_w);
    let img_h = (h * scale).clamp(MIN_IMAGE_H, max_h);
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

/// Maximum number of full expanded 3D preview cards shown simultaneously when
/// a project has more than 2 visual stacks. All remaining stacks render as
/// compact 3D visual pins above their blocks and expand smoothly on hover.
pub const MAX_EXPANDED_CARDS: usize = 2;

/// Centered bottom exclusion zone reserved for the floating Story bar when
/// `TabFocus::Story` is active so no 3D visual card or pin ever draws behind
/// or on top of it.
pub const STORY_EXCLUSION_W: f32 = 780.0;
pub const STORY_EXCLUSION_H: f32 = 230.0;

/// Returns the hard bottom-centered Story bar exclusion rectangle for `room`.
pub fn story_exclusion_bounds(room: (f32, f32)) -> Bounds<f32> {
    let w = STORY_EXCLUSION_W.min(room.0);
    let h = STORY_EXCLUSION_H.min(room.1);
    Bounds {
        origin: point(((room.0 - w) * 0.5).max(0.0), (room.1 - h).max(0.0)),
        size: size(w, h),
    }
}

/// Compact 3D visual pin dimensions (perched directly above each non-expanded
/// visual block in dense multi-visual scenes).
const PIN_HEIGHT: f32 = 22.0;
const PIN_MIN_W: f32 = 54.0;
const PIN_MAX_W: f32 = 98.0;
const PIN_POST_H: f32 = 12.0;
const PIN_RADIUS: f32 = 7.0;
const PIN_GAP: f32 = 6.0;
const PIN_FONT_SIZE: f32 = 9.5;
const PIN_LINE_HEIGHT: f32 = 13.0;

/// Inputs for placing and emitting visual artifacts into a frame.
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
    pub hovered_block: Option<BlockRef>,
    /// Shared per-item hover/press beats (`ItemTracker`) driving smooth
    /// pin-to-card reveal transitions.
    pub items: &'a [(Target, crate::anim::button::ItemBeat)],
    /// True while the user is actively orbiting/dragging the 3D scene.
    pub orbiting: bool,
    /// Optional hard exclusion rectangle (e.g. centered Story floating bar)
    /// that NO visual card or compact pin may ever overlap.
    pub story_exclusion: Option<Bounds<f32>>,
    /// Spring-damped previous origins for expanded visual cards (`PartsMemo`),
    /// preventing abrupt jumps across frames.
    pub screen_anchors: &'a [(i64, Pt)],
    /// When `Some` and non-empty (e.g. focused Story chapter or Walkthrough stop),
    /// matching visuals stay full-strength while other scene visuals gently dim.
    pub emphasized_ids: Option<&'a [i64]>,
    /// Suppress side callouts during Story/Quiz/Walkthrough so 3D visual cards
    /// never crowd mode overlays.
    pub suppress_callouts: bool,
    /// Suppress bottom-right local privacy note when bottom chrome occupies that edge.
    pub suppress_local_note: bool,
    pub active: &'a [(&'a LoadedScreen, BlockRef)],
    /// Precomputed bounded convex hulls for all scene blocks (optional; built once if `None`).
    pub block_hulls: Option<&'a [BoundedHull]>,
    /// Precomputed bounded convex hulls for all scene bridges (optional; built once if `None`).
    pub bridge_hulls: Option<&'a [BoundedHull]>,
}

/// Output of `emit_screens`: hovered visual target (if any) and resting origins
/// of expanded visual cards for smooth spring damping in `PartsMemo`.
pub(crate) struct ScreenEmitOut {
    pub hovered: Option<Target>,
    pub goals: Vec<(i64, Pt)>,
}

/// True when a cell string looks like a numeric value (for right alignment in
/// native DataFrame tables on both the 3D canvas and the Lightbox).
pub fn is_numeric_cell(text: &str) -> bool {
    let t = text.trim();
    if t.is_empty() {
        return false;
    }
    let stripped = t
        .trim_start_matches(['$', '€', '£', '+', '-'])
        .trim_end_matches('%');
    if stripped.is_empty() {
        return false;
    }
    let compact: String = stripped.chars().filter(|&c| c != ',' && c != '_').collect();
    compact.parse::<f64>().is_ok()
}

fn fit_mono_text(
    text: &str,
    font_size: f32,
    weight: FontWeight,
    max_w: f32,
    measure: &dyn Measure,
) -> String {
    if max_w <= 4.0 || text.is_empty() {
        return String::new();
    }
    if measure.width(text, font_size, weight, true) <= max_w {
        return text.to_string();
    }
    // Binary search over character length (O(log N) width queries instead of linear).
    let chars: Vec<char> = text.chars().collect();
    let mut lo = 0usize;
    let mut hi = chars.len().saturating_sub(1);
    let mut best = String::new();
    while lo < hi {
        let mid = lo + (hi - lo).div_ceil(2);
        let mut cand: String = chars[..mid].iter().collect();
        cand.push('…');
        if measure.width(&cand, font_size, weight, true) <= max_w {
            best = cand;
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    best
}

/// Emits a crisp native vector/text DataFrame mini-table directly inside
/// `inner` on the 3D canvas — zero rasterized blur.
fn emit_table_card(
    ops: &mut Vec<DrawOp>,
    inner: Bounds<f32>,
    table: &TableSnapshot,
    colors: &PartsColors,
    alpha: f32,
    what: Thing,
    measure: &dyn Measure,
) {
    let w = inner.size.width;
    let h = inner.size.height;
    if w < 30.0 || h < 24.0 {
        return;
    }

    // Crisp recessed table surface.
    let bg = mix(colors.canvas, colors.slab.top, 0.45).opacity(0.96 * alpha);
    ops.push(DrawOp::Rect {
        bounds: inner,
        radius: IMAGE_RADIUS,
        fill: bg,
        border: None,
        what,
    });

    let header_h: f32 = 18.0;
    let footer_h: f32 = 15.0;
    let body_top = inner.origin.y + header_h;
    let body_h = (h - header_h - footer_h).max(0.0);

    // Header tint strip.
    ops.push(DrawOp::Rect {
        bounds: Bounds {
            origin: inner.origin,
            size: size(w, header_h.min(h)),
        },
        radius: IMAGE_RADIUS,
        fill: colors.accent.opacity(0.14 * alpha),
        border: None,
        what,
    });
    ops.push(DrawOp::Line {
        from: point(inner.origin.x, body_top),
        to: point(inner.origin.x + w, body_top),
        width: 1.0,
        color: colors.tag_edge.opacity(0.75 * alpha),
        what,
    });

    // Determine how many columns fit comfortably (up to 4).
    let total_cols = table
        .headers
        .len()
        .max(table.rows.first().map_or(0, Vec::len));
    let max_fit = ((w - 8.0) / 36.0).floor().max(1.0) as usize;
    let visible_cols = total_cols.clamp(1, max_fit.min(4));
    let pad_x = 4.0;
    let col_w = (w - 2.0 * pad_x) / visible_cols as f32;

    // Header labels.
    let hdr_size = 8.5;
    let hdr_lh = 12.0;
    let hdr_y = inner.origin.y + (header_h - hdr_lh) * 0.5;
    for col in 0..visible_cols {
        let raw = table.headers.get(col).map(String::as_str).unwrap_or("");
        let fitted = fit_mono_text(raw, hdr_size, FontWeight::MEDIUM, col_w - 4.0, measure);
        if !fitted.is_empty() {
            let x = inner.origin.x + pad_x + col as f32 * col_w + 2.0;
            ops.push(DrawOp::Text {
                text: fitted,
                at: point(x, hdr_y),
                size: hdr_size,
                line_height: hdr_lh,
                color: colors.text.opacity(0.95 * alpha),
                weight: FontWeight::MEDIUM,
                mono: true,
                halo: None,
                what,
            });
        }
    }

    // Data rows (up to 4 compact rows).
    let row_h = 15.0;
    let max_rows = ((body_h / row_h).floor() as usize).min(4);
    let cell_size = 8.0;
    let cell_lh = 11.5;
    for (r_idx, row) in table.rows.iter().take(max_rows).enumerate() {
        let ry = body_top + r_idx as f32 * row_h;
        if r_idx % 2 == 1 {
            ops.push(DrawOp::Rect {
                bounds: Bounds {
                    origin: point(inner.origin.x + 1.0, ry),
                    size: size((w - 2.0).max(1.0), row_h),
                },
                radius: 0.0,
                fill: colors.text.opacity(0.04 * alpha),
                border: None,
                what,
            });
        }
        for col in 0..visible_cols {
            let raw = row.get(col).map(String::as_str).unwrap_or("");
            let fitted = fit_mono_text(raw, cell_size, FontWeight::NORMAL, col_w - 4.0, measure);
            if fitted.is_empty() {
                continue;
            }
            let text_w = measure.width(&fitted, cell_size, FontWeight::NORMAL, true);
            let cell_left = inner.origin.x + pad_x + col as f32 * col_w + 2.0;
            let x = if is_numeric_cell(raw) {
                (cell_left + (col_w - 4.0) - text_w).max(cell_left)
            } else {
                cell_left
            };
            let ty = ry + (row_h - cell_lh) * 0.5;
            ops.push(DrawOp::Text {
                text: fitted,
                at: point(x, ty),
                size: cell_size,
                line_height: cell_lh,
                color: colors.text.opacity(0.86 * alpha),
                weight: FontWeight::NORMAL,
                mono: true,
                halo: None,
                what,
            });
        }
        if r_idx + 1 < max_rows {
            ops.push(DrawOp::Line {
                from: point(inner.origin.x + 2.0, ry + row_h),
                to: point(inner.origin.x + w - 2.0, ry + row_h),
                width: 0.5,
                color: colors.tag_edge.opacity(0.35 * alpha),
                what,
            });
        }
    }

    // Footer strip with exact row x col dimensions.
    let footer_y = inner.origin.y + h - footer_h;
    ops.push(DrawOp::Line {
        from: point(inner.origin.x, footer_y),
        to: point(inner.origin.x + w, footer_y),
        width: 0.75,
        color: colors.tag_edge.opacity(0.55 * alpha),
        what,
    });
    let dims = format!("{} rows x {} cols", table.total_rows, table.total_cols);
    let foot_size = 8.0;
    let foot_lh = 11.0;
    let fitted_dims = fit_mono_text(&dims, foot_size, FontWeight::NORMAL, w - 10.0, measure);
    if !fitted_dims.is_empty() {
        ops.push(DrawOp::Text {
            text: fitted_dims,
            at: point(inner.origin.x + 5.0, footer_y + (footer_h - foot_lh) * 0.5),
            size: foot_size,
            line_height: foot_lh,
            color: colors.text_quiet.opacity(0.92 * alpha),
            weight: FontWeight::NORMAL,
            mono: true,
            halo: None,
            what,
        });
    }
}

fn point_in_bounds(p: Pt, r: Bounds<f32>) -> bool {
    p.x >= r.origin.x
        && p.x < r.origin.x + r.size.width
        && p.y >= r.origin.y
        && p.y < r.origin.y + r.size.height
}

fn pin_label_for(lead: &LoadedScreen, stack_len: usize) -> String {
    if stack_len > 1 {
        format!("{} · {}", lead.kind_badge(), stack_len)
    } else {
        lead.kind_badge().to_string()
    }
}

/// Places every active visual anchor (grouping multiple outputs on the same
/// block into a crisp stack) with a focused hierarchy:
/// - `<= 2` stacks: all stacks show as full expanded 3D preview cards.
/// - `> 2` stacks: at most 1–2 stacks expand at once (selected, hovered, or
///   top-priority focused/lead stack), while every other stack renders as a
///   compact Liquid Glass visual pin directly above its block.
/// - During 3D orbit drag (`orbiting == true`), expanded cards and pins remain
///   smoothly anchored to their projected 3D blocks without viewport-edge
///   teleportation, while strictly honoring hard exclusion zones (Story bar,
///   headline, action row, Quiz badges, and non-overlap between cards/pins).
pub(crate) fn emit_screens(
    ops: &mut Vec<DrawOp>,
    hits: &mut Vec<Hit>,
    input: &ScreenEmit<'_>,
    measure: &dyn Measure,
) -> ScreenEmitOut {
    if input.active.is_empty() {
        return ScreenEmitOut {
            hovered: None,
            goals: Vec::new(),
        };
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
        hovered_block,
        items,
        orbiting,
        story_exclusion,
        screen_anchors,
        emphasized_ids,
        suppress_callouts,
        suppress_local_note,
        active,
        block_hulls: pre_block_hulls,
        bridge_hulls: pre_bridge_hulls,
    } = *input;

    // 1. Place the bottom-right local-only line first (on Map) so visuals and
    //    callouts keep clear of it.
    let local_note = if active.iter().all(|(s, _)| s.kind == ArtifactKind::UiScreen) {
        LOCAL_NOTE
    } else {
        VISUALS_LOCAL_NOTE
    };
    let local_w = measure.width(local_note, NOTE_SIZE, FontWeight::NORMAL, false);
    let local_h = NOTE_HEIGHT;
    let local_x = (room.0 - LOCAL_MARGIN - local_w).max(SCREEN_EDGE);
    let local_y = (row_bounds.origin.y - local_h - 10.0)
        .min(room.1 - local_h - SCREEN_EDGE)
        .max(line_bounds.origin.y + line_bounds.size.height + 12.0);
    let local_bounds = Bounds {
        origin: point(local_x, local_y),
        size: size(local_w, local_h),
    };

    // 2. Collect obstacles: hard UI exclusion zones (always needed, even during
    //    orbit drag), plus block & bridge hulls, drawn text names/notes, and
    //    the spatial obstacle index ONLY when settled (`!orbiting`). During
    //    60fps 3D orbit drag, cards and pins only check `hard_exclusions` and
    //    `taken_stands`, so skipping hull/op_bounds/prefix-sum construction
    //    avoids ~1.3 MB of per-frame allocation and scanning.
    let mut hard_exclusions: Vec<Bounds<f32>> = Vec::new();
    if line_bounds.size.width > 0.0 && line_bounds.size.height > 0.0 {
        hard_exclusions.push(inflated(&line_bounds, 10.0));
    }
    if row_bounds.size.width > 0.0 && row_bounds.size.height > 0.0 {
        hard_exclusions.push(inflated(&row_bounds, 8.0));
    }
    if let Some(story_rect) = story_exclusion {
        hard_exclusions.push(inflated(&story_rect, 6.0));
    }
    for op in ops.iter() {
        if matches!(op.what(), Thing::QuizBadge(_) | Thing::Tray) {
            if let Some(b) = op_bounds(op, measure) {
                hard_exclusions.push(inflated(&b, NAME_PAD));
            }
        }
    }

    let owned_block_hulls;
    let block_hulls: &[BoundedHull] = if orbiting {
        &[]
    } else {
        match pre_block_hulls {
            Some(h) => h,
            None => {
                owned_block_hulls = scene
                    .grounds
                    .iter()
                    .flat_map(|g| g.slabs.iter())
                    .flat_map(|s| s.blocks.iter())
                    .map(|b| BoundedHull::of(box_outline(view, &b.area)))
                    .collect::<Vec<_>>();
                &owned_block_hulls
            }
        }
    };
    let owned_bridge_hulls;
    let bridge_hulls: &[BoundedHull] = if orbiting {
        &[]
    } else {
        match pre_bridge_hulls {
            Some(h) => h,
            None => {
                owned_bridge_hulls = scene
                    .bridges
                    .iter()
                    .map(|b| BoundedHull::of(box_outline(view, &b.area)))
                    .collect::<Vec<_>>();
                &owned_bridge_hulls
            }
        }
    };

    let forbidden_rects: Vec<Bounds<f32>> = if orbiting {
        Vec::new()
    } else {
        let mut rects: Vec<Bounds<f32>> = hard_exclusions.clone();
        if !suppress_local_note {
            rects.push(inflated(&local_bounds, 10.0));
        }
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
                    | Thing::WalkWarningPill
                    | Thing::WalkExplain
            );
            if keep {
                if let Some(b) = op_bounds(op, measure) {
                    rects.push(inflated(&b, NAME_PAD));
                }
            }
        }
        rects
    };

    let top_limit = if line_bounds.size.height > 0.0 {
        (line_bounds.origin.y + line_bounds.size.height + 12.0).max(SCREEN_EDGE)
    } else {
        SCREEN_EDGE
    };
    let story_bottom_limit = story_exclusion.map(|r| r.origin.y - 8.0);
    let mut bottom_limit = (row_bounds.origin.y - 10.0).min(room.1 - SCREEN_EDGE);
    if let Some(sb) = story_bottom_limit {
        bottom_limit = bottom_limit.min(sb);
    }
    bottom_limit = bottom_limit.max(top_limit + 40.0);
    let min_x = SCREEN_EDGE;
    let max_x = (room.0 - SCREEN_EDGE).max(min_x + 40.0);
    let building = looks::is_building(scene);

    let mut obstacle_index: Option<ScreenObstacleIndex> = (!orbiting)
        .then(|| ScreenObstacleIndex::new(room, block_hulls, bridge_hulls, &forbidden_rects));

    // 3. Group multiple visuals anchored to the same BlockRef into crisp stacks.
    struct StackGroup<'a> {
        at: BlockRef,
        block_rect: Bounds<f32>,
        anchor: Pt,
        members: Vec<&'a LoadedScreen>,
        min_id: i64,
        lead_idx: usize,
        emphasized: bool,
        pin_label: String,
        pin_w: f32,
        pin_pref: Bounds<f32>,
    }
    let has_emphasis_filter = emphasized_ids.is_some_and(|ids| !ids.is_empty());
    let is_id_emphasized = |id: i64| -> bool {
        match emphasized_ids {
            Some(ids) if !ids.is_empty() => ids.contains(&id),
            _ => true,
        }
    };
    let item_lit_for = |target: Target| -> f32 {
        items
            .iter()
            .find(|(t, _)| *t == target)
            .map_or(0.0, |(_, beat)| beat.lit)
    };

    let mut groups: Vec<StackGroup<'_>> = Vec::new();
    let mut group_by_block: HashMap<BlockRef, usize> = HashMap::new();
    for &(screen, at) in active {
        if let Some(&idx) = group_by_block.get(&at) {
            groups[idx].members.push(screen);
            groups[idx].min_id = groups[idx].min_id.min(screen.id);
        } else {
            let hull = box_outline(view, &scene.block(at).area);
            let rect = bounds_of(&hull);
            let anchor = block_anchor(scene, view, at);
            let idx = groups.len();
            group_by_block.insert(at, idx);
            groups.push(StackGroup {
                at,
                block_rect: rect,
                anchor,
                members: vec![screen],
                min_id: screen.id,
                lead_idx: 0,
                emphasized: true,
                pin_label: String::new(),
                pin_w: PIN_MIN_W,
                pin_pref: Bounds {
                    origin: point(0.0, 0.0),
                    size: size(PIN_MIN_W, PIN_HEIGHT),
                },
            });
        }
    }
    for group in &mut groups {
        group.emphasized = group.members.iter().any(|s| is_id_emphasized(s.id));
        group.lead_idx = selected
            .and_then(|sel| group.members.iter().position(|s| s.id == sel))
            .or_else(|| match pointed {
                Some(Target::Screen(pid)) => group.members.iter().position(|s| s.id == pid),
                _ => None,
            })
            .or_else(|| {
                group
                    .members
                    .iter()
                    .position(|s| item_lit_for(Target::Screen(s.id)) > 0.01)
            })
            .or_else(|| {
                has_emphasis_filter
                    .then(|| group.members.iter().position(|s| is_id_emphasized(s.id)))
                    .flatten()
            })
            .unwrap_or(0);
        let lead = group.members[group.lead_idx];
        group.pin_label = pin_label_for(lead, group.members.len());
        let text_w = measure.width(&group.pin_label, PIN_FONT_SIZE, FontWeight::MEDIUM, true);
        group.pin_w = (18.0 + text_w + 8.0).clamp(PIN_MIN_W, PIN_MAX_W);
        let px =
            (group.anchor.x - group.pin_w * 0.5).clamp(min_x, (max_x - group.pin_w).max(min_x));
        let py = (group.block_rect.origin.y - PIN_POST_H - PIN_HEIGHT)
            .clamp(top_limit, (bottom_limit - PIN_HEIGHT).max(top_limit));
        group.pin_pref = Bounds {
            origin: point(px, py),
            size: size(group.pin_w, PIN_HEIGHT),
        };
    }

    // Order stacks by a 100% camera-invariant key (emphasized first, then
    // richest visual stack, then deterministic lowest screen id) so rotating
    // the 3D scene NEVER swaps which stack leads or flips placement priority!
    groups.sort_by(|a, b| {
        b.emphasized
            .cmp(&a.emphasized)
            .then_with(|| b.members.len().cmp(&a.members.len()))
            .then_with(|| a.min_id.cmp(&b.min_id))
    });

    // 4. Focused 3D visual hierarchy:
    //    - `<= 2` stacks: all expand as full 3D preview cards.
    //    - `> 2` stacks: at most 1-2 stacks expand (selected, hovered/animating,
    //      or the single top-priority focused/lead stack); all others render as
    //      compact 3D visual pins directly above their blocks.
    let dense = groups.len() > MAX_EXPANDED_CARDS;
    let mut expand_plan: Vec<(usize, f32, bool)> = Vec::new(); // (group_idx, reveal, interactive)

    if !dense {
        for idx in 0..groups.len() {
            expand_plan.push((idx, 1.0, false));
        }
    } else {
        let selected_idx = selected.and_then(|sel| {
            groups
                .iter()
                .position(|g| g.members.iter().any(|s| s.id == sel))
        });
        let hovered_idx = if orbiting {
            None
        } else {
            match pointed {
                Some(Target::Screen(pid)) => groups
                    .iter()
                    .position(|g| g.members.iter().any(|s| s.id == pid)),
                _ => hovered_block
                    .and_then(|hb| groups.iter().position(|g| g.at == hb))
                    .or_else(|| {
                        pointer.and_then(|p| {
                            groups.iter().position(|g| point_in_bounds(p, g.pin_pref))
                        })
                    }),
            }
        };
        let animating_idx = if orbiting || hovered_idx.is_some() {
            None
        } else {
            groups.iter().enumerate().find_map(|(i, g)| {
                let lit = g
                    .members
                    .iter()
                    .map(|s| item_lit_for(Target::Screen(s.id)))
                    .fold(item_lit_for(Target::Block(g.at)), f32::max);
                (lit > 0.01).then_some((i, lit))
            })
        };

        if let Some(i) = selected_idx {
            expand_plan.push((i, 1.0, true));
        }
        if let Some(i) = hovered_idx {
            if !expand_plan.iter().any(|&(idx, _, _)| idx == i)
                && expand_plan.len() < MAX_EXPANDED_CARDS
            {
                let g = &groups[i];
                let lead_id = g.members[g.lead_idx].id;
                let beat_lit =
                    item_lit_for(Target::Screen(lead_id)).max(item_lit_for(Target::Block(g.at)));
                let reveal = if rm {
                    1.0
                } else if beat_lit > 0.001 {
                    beat_lit.clamp(0.08, 1.0)
                } else {
                    1.0
                };
                expand_plan.push((i, reveal, true));
            }
        } else if let Some((i, lit)) = animating_idx {
            if !expand_plan.iter().any(|&(idx, _, _)| idx == i)
                && expand_plan.len() < MAX_EXPANDED_CARDS
            {
                let reveal = if rm { 1.0 } else { lit.clamp(0.0, 1.0) };
                expand_plan.push((i, reveal, true));
            }
        }

        // Always keep the single top-priority focused/lead stack expanded when
        // there is an open slot (so resting state has 1 card, and hovering a
        // different pin keeps at most 2 cards without flickering the lead card).
        if expand_plan.is_empty()
            || (expand_plan.len() < MAX_EXPANDED_CARDS
                && !expand_plan.iter().any(|&(idx, _, _)| idx == 0)
                && (!orbiting || selected_idx.is_none()))
        {
            let lead_slot = 0usize;
            if !expand_plan.iter().any(|&(idx, _, _)| idx == lead_slot) {
                expand_plan.push((lead_slot, 1.0, false));
            }
        }
    }

    // 5. Place expanded 3D preview cards (at most 2).
    struct PlacedScreen<'a> {
        rank: usize,
        screen: &'a LoadedScreen,
        stack_idx: usize,
        stack_len: usize,
        emphasized: bool,
        at: BlockRef,
        anchor: Pt,
        frame: Bounds<f32>,
        goal_origin: Pt,
        reveal: f32,
        pin_hit_rect: Option<Bounds<f32>>,
    }
    let mut placed_expanded: Vec<PlacedScreen<'_>> = Vec::with_capacity(expand_plan.len());
    let mut expanded_group_set: Vec<usize> = Vec::with_capacity(expand_plan.len());
    let mut taken_stands: Vec<Bounds<f32>> = Vec::new();

    let hard_clear = |stand: &Bounds<f32>, taken: &[Bounds<f32>]| -> bool {
        if !rect_inside(stand, min_x, top_limit, max_x, bottom_limit) {
            return false;
        }
        if hard_exclusions
            .iter()
            .any(|excl| overlaps(stand, excl, 0.0))
        {
            return false;
        }
        if taken.iter().any(|other| overlaps(stand, other, SCREEN_GAP)) {
            return false;
        }
        true
    };

    for (rank, &(group_idx, reveal, interactive)) in expand_plan.iter().enumerate() {
        let group = &groups[group_idx];
        let screen = group.members[group.lead_idx];
        let stack_len = group.members.len();
        let (fw, fh) = card_size_for(screen, room);
        let stack_back_off = if stack_len > 2 {
            8.0
        } else if stack_len > 1 {
            4.0
        } else {
            0.0
        };
        let stack_pad_top = if stack_len > 1 {
            stack_back_off + 20.0
        } else {
            0.0
        };
        let stack_pad_right = stack_back_off;
        let stand_h = fh + POST_HEIGHT + FOOT_RY + FOOT_H;
        let total_w = fw + stack_pad_right;
        let block_cx = group.block_rect.origin.x + group.block_rect.size.width / 2.0;
        let block_top = group.block_rect.origin.y;

        let stand_for = |frame: Bounds<f32>| -> Bounds<f32> {
            let mut stand = stand_bounds(frame);
            if stack_pad_top > 0.0 {
                stand.origin.y -= stack_pad_top;
                stand.size.height += stack_pad_top;
                stand.size.width += stack_pad_right;
            }
            stand
        };

        let y_min = top_limit + stack_pad_top;
        let y_max = (bottom_limit - stand_h).max(y_min);
        let x_max = (max_x - total_w).max(min_x);
        let prev_origin = screen_anchors
            .iter()
            .find(|(id, _)| *id == screen.id)
            .map(|(_, p)| *p);

        // Preferred resting anchor directly above the block's 3D post.
        let pref_center_x = if !orbiting && !interactive && building {
            block_cx + 150.0
        } else if !dense && !orbiting {
            block_cx - fw * 0.05
        } else if interactive {
            // Center over the pin so hovering the pin keeps pointer inside card.
            group.pin_pref.origin.x + group.pin_pref.size.width * 0.5
        } else {
            block_cx
        };
        let anchored_x = (pref_center_x - fw * 0.5).clamp(min_x, x_max);
        let anchored_y = if interactive {
            (group.pin_pref.origin.y + group.pin_pref.size.height - fh).clamp(y_min, y_max)
        } else {
            (block_top - stand_h - 10.0).clamp(y_min, y_max)
        };

        let placed_frame: Option<Bounds<f32>> = if orbiting {
            // Smooth 3D-anchored drag placement: stay locked to the projected
            // 3D block above its post with continuous clamping and minimal
            // obstacle separation — NEVER run a full-screen repack grid scan!
            let candidate = Bounds {
                origin: point(anchored_x, anchored_y),
                size: size(fw, fh),
            };
            if hard_clear(&stand_for(candidate), &taken_stands) {
                Some(candidate)
            } else {
                // Continuous minimal-displacement local adjustment around the
                // 3D anchor so the card clears any hard UI exclusion or the
                // single other expanded card without jumping across screen.
                let mut best: Option<(f32, Bounds<f32>)> = None;
                let mut try_pos = |x: f32, y: f32| {
                    let cx = x.clamp(min_x, x_max);
                    let cy = y.clamp(y_min, y_max);
                    let cand = Bounds {
                        origin: point(cx, cy),
                        size: size(fw, fh),
                    };
                    if !hard_clear(&stand_for(cand), &taken_stands) {
                        return;
                    }
                    let mut cost = (cx - anchored_x).hypot(cy - anchored_y);
                    if let Some(prev) = prev_origin {
                        cost += (cx - prev.x).hypot(cy - prev.y) * 0.35;
                    }
                    if best.is_none_or(|(b, _)| cost < b) {
                        best = Some((cost, cand));
                    }
                };
                for dy in [
                    0.0_f32, -16.0, 16.0, -32.0, 32.0, -56.0, 56.0, -88.0, 88.0, -124.0,
                ] {
                    for dx in [
                        0.0_f32, -24.0, 24.0, -52.0, 52.0, -88.0, 88.0, -132.0, 132.0, -184.0,
                        184.0,
                    ] {
                        try_pos(anchored_x + dx, anchored_y + dy);
                    }
                }
                for excl in &taken_stands {
                    try_pos(excl.origin.x - total_w - SCREEN_GAP, anchored_y);
                    try_pos(excl.origin.x + excl.size.width + SCREEN_GAP, anchored_y);
                    try_pos(anchored_x, excl.origin.y - stand_h - SCREEN_GAP);
                }
                best.map(|(_, b)| b)
            }
        } else {
            // Settled placement: prefer clean block-free sky directly above the
            // block in a local neighborhood first so cards stay anchored near
            // their 3D blocks and never create cross-screen spiderweb lines.
            let obs = obstacle_index
                .as_ref()
                .expect("obstacle index is built when !orbiting");
            let is_clear = |frame: Bounds<f32>, strict_above: bool| -> bool {
                let stand = stand_for(frame);
                if !hard_clear(&stand, &taken_stands) {
                    return false;
                }
                if strict_above && frame.origin.y + frame.size.height > block_top - 4.0 {
                    return false;
                }
                if obs.definitely_blocked(&stand) {
                    return false;
                }
                let padded_stand = inflated(&stand, BLOCK_PAD);
                obs.is_clear(
                    &stand,
                    &padded_stand,
                    block_hulls,
                    bridge_hulls,
                    &forbidden_rects,
                )
            };

            let pref_x = pref_center_x;
            let pref_y = anchored_y;
            let pref_cy = pref_y + fh * 0.5;
            let score_lower_bound = |x: f32, y: f32| -> f32 {
                let cx = x + fw * 0.5;
                let cy = y + fh * 0.5;
                let base = (cx - pref_x).hypot(cy - pref_cy) + (cx - block_cx).abs() * 0.25;
                if let Some(prev) = prev_origin {
                    base + (x - prev.x).hypot(y - prev.y) * 0.15
                } else {
                    base
                }
            };
            let score = |frame: Bounds<f32>, lb: f32| -> f32 {
                let from = frame_edge_toward(frame, group.anchor);
                let crossed = obs.crossed_blocks_length(from, group.anchor, block_hulls);
                lb + crossed * 1.5
            };

            let pass1_max_y = (block_top - 4.0 - fh).min(y_max);
            let block_cy = group.block_rect.origin.y + group.block_rect.size.height / 2.0;
            let pass2_max_y = (block_cy - fh / 2.0).min(y_max);

            if dense {
                // In dense multi-visual scenes, keep the expanded card tightly
                // anchored near its 3D post (within local sky window) rather
                // than teleporting across the viewport; if surrounded closely
                // by blocks, float cleanly directly above its own post while
                // still strictly honoring every hard UI exclusion and card gap.
                let local_min_x = (anchored_x - 220.0).max(min_x);
                let local_max_x = (anchored_x + fw + 220.0).min(max_x - stack_pad_right);
                let local_min_y = (anchored_y - 160.0).max(y_min);
                let local_max_y = (anchored_y + 80.0).min(y_max);

                search_frame_place(
                    fw,
                    fh,
                    (local_min_x, local_max_x),
                    (local_min_y, pass1_max_y.min(local_max_y)),
                    (anchored_x, anchored_y),
                    score_lower_bound,
                    |f| is_clear(f, true),
                    score,
                )
                .or_else(|| {
                    search_frame_place(
                        fw,
                        fh,
                        (local_min_x, local_max_x),
                        (local_min_y, local_max_y),
                        (anchored_x, anchored_y),
                        score_lower_bound,
                        |f| is_clear(f, false),
                        score,
                    )
                })
                .or_else(|| {
                    let cand = Bounds {
                        origin: point(anchored_x, anchored_y),
                        size: size(fw, fh),
                    };
                    if hard_clear(&stand_for(cand), &taken_stands) {
                        return Some(cand);
                    }
                    let mut best: Option<(f32, Bounds<f32>)> = None;
                    for dy in [0.0_f32, -20.0, 20.0, -44.0, 44.0, -76.0, 76.0, -112.0] {
                        for dx in [
                            0.0_f32, -28.0, 28.0, -64.0, 64.0, -108.0, 108.0, -160.0, 160.0,
                        ] {
                            let cx = (anchored_x + dx).clamp(min_x, x_max);
                            let cy = (anchored_y + dy).clamp(y_min, y_max);
                            let c = Bounds {
                                origin: point(cx, cy),
                                size: size(fw, fh),
                            };
                            if hard_clear(&stand_for(c), &taken_stands) {
                                let d = (cx - anchored_x).hypot(cy - anchored_y);
                                if best.is_none_or(|(bd, _)| d < bd) {
                                    best = Some((d, c));
                                }
                            }
                        }
                    }
                    best.map(|(_, b)| b)
                })
            } else {
                // 1–2 visual scenes: full clean sky search preserving Board B7
                // and Notebook-DS zero-overlap guarantees.
                search_frame_place(
                    fw,
                    fh,
                    (min_x, max_x - stack_pad_right),
                    (y_min, pass1_max_y),
                    (pref_x - fw / 2.0, pref_y),
                    score_lower_bound,
                    |f| is_clear(f, true),
                    score,
                )
                .or_else(|| {
                    let y_lo = if pass1_max_y >= y_min {
                        (pass1_max_y + 1.0).max(y_min)
                    } else {
                        y_min
                    };
                    search_frame_place(
                        fw,
                        fh,
                        (min_x, max_x - stack_pad_right),
                        (y_lo, pass2_max_y),
                        (pref_x - fw / 2.0, y_lo),
                        score_lower_bound,
                        |f| is_clear(f, false),
                        score,
                    )
                })
                .or_else(|| {
                    let prev_max = pass1_max_y.max(pass2_max_y);
                    let y_lo = if prev_max >= y_min {
                        (prev_max + 1.0).max(y_min)
                    } else {
                        y_min
                    };
                    search_frame_place(
                        fw,
                        fh,
                        (min_x, max_x - stack_pad_right),
                        (y_lo, y_max),
                        (pref_x - fw / 2.0, y_lo),
                        score_lower_bound,
                        |f| is_clear(f, false),
                        score,
                    )
                })
            }
        };

        let Some(goal_frame) = placed_frame else {
            continue;
        };

        // Use spring-damped resting origin from PartsMemo when available and
        // still clear of every hard exclusion and placed stand.
        let frame = if let Some(prev) = prev_origin.filter(|_| !rm) {
            let candidate = Bounds {
                origin: point(prev.x.clamp(min_x, x_max), prev.y.clamp(y_min, y_max)),
                size: goal_frame.size,
            };
            if hard_clear(&stand_for(candidate), &taken_stands) {
                candidate
            } else {
                goal_frame
            }
        } else {
            goal_frame
        };

        let taken = stand_for(frame);
        if let Some(obs) = obstacle_index.as_mut() {
            obs.add_blocked_rect(&inflated(&taken, SCREEN_GAP));
        }
        taken_stands.push(taken);
        expanded_group_set.push(group_idx);
        placed_expanded.push(PlacedScreen {
            rank,
            screen,
            stack_idx: group.lead_idx,
            stack_len,
            emphasized: group.emphasized,
            at: group.at,
            anchor: group.anchor,
            frame,
            goal_origin: goal_frame.origin,
            reveal,
            pin_hit_rect: (dense && interactive).then_some(group.pin_pref),
        });
    }

    // 6. Place sleek compact 3D visual pins for ALL remaining non-expanded
    //    stacks directly above their own blocks, strictly clear of every hard
    //    exclusion (Story bar, headline, action row, Quiz badges), expanded
    //    card stand, and earlier compact pin.
    struct PlacedPin<'a> {
        rank: usize,
        screen: &'a LoadedScreen,
        label: &'a str,
        emphasized: bool,
        at: BlockRef,
        anchor: Pt,
        rect: Bounds<f32>,
    }
    let mut placed_pins: Vec<PlacedPin<'_>> = Vec::new();
    let mut taken_pins: Vec<Bounds<f32>> = Vec::new();

    if dense {
        let pin_clear = |r: &Bounds<f32>, taken_pins: &[Bounds<f32>]| -> bool {
            if !rect_inside(r, min_x, top_limit, max_x, bottom_limit) {
                return false;
            }
            if hard_exclusions.iter().any(|excl| overlaps(r, excl, 0.0)) {
                return false;
            }
            if taken_stands.iter().any(|s| overlaps(r, s, PIN_GAP)) {
                return false;
            }
            if taken_pins.iter().any(|p| overlaps(r, p, PIN_GAP)) {
                return false;
            }
            true
        };

        for (group_idx, group) in groups.iter().enumerate() {
            if expanded_group_set.contains(&group_idx) {
                continue;
            }
            let screen = group.members[group.lead_idx];
            let pw = group.pin_w;
            let ph = PIN_HEIGHT;
            let pref_x = group.pin_pref.origin.x;
            let pref_y = group.pin_pref.origin.y;
            let pin_max_x = (max_x - pw).max(min_x);
            let pin_max_y = (bottom_limit - ph).max(top_limit);

            let mut best: Option<(f32, Bounds<f32>)> = None;
            let consider_pin = |best: &mut Option<(f32, Bounds<f32>)>, x: f32, y: f32| {
                let cx = x.clamp(min_x, pin_max_x);
                let cy = y.clamp(top_limit, pin_max_y);
                let cand = Bounds {
                    origin: point(cx, cy),
                    size: size(pw, ph),
                };
                if !pin_clear(&cand, &taken_pins) {
                    return;
                }
                let dist = (cx - pref_x).hypot(cy - pref_y);
                if best.is_none_or(|(b, _)| dist < b) {
                    *best = Some((dist, cand));
                }
            };

            consider_pin(&mut best, pref_x, pref_y);
            if best.is_none() {
                for dy in [
                    0.0_f32, -26.0, -52.0, 26.0, -78.0, 52.0, -104.0, 78.0, -130.0,
                ] {
                    for dx in [0.0_f32, -32.0, 32.0, -68.0, 68.0, -104.0, 104.0] {
                        consider_pin(&mut best, pref_x + dx, pref_y + dy);
                    }
                    if best.is_some() {
                        break;
                    }
                }
            }

            if let Some((_, rect)) = best {
                taken_pins.push(rect);
                placed_pins.push(PlacedPin {
                    rank: placed_expanded.len() + placed_pins.len(),
                    screen,
                    label: &group.pin_label,
                    emphasized: group.emphasized,
                    at: group.at,
                    anchor: group.anchor,
                    rect,
                });
            }
        }
    }

    if placed_expanded.is_empty() && placed_pins.is_empty() {
        return ScreenEmitOut {
            hovered: None,
            goals: Vec::new(),
        };
    }

    // 7. Callouts for expanded cards (on Map at rest only, clear of blocks,
    //    names, expanded stands, compact pins, and earlier callouts).
    struct PlacedCallout {
        pieces: Vec<Piece>,
        laid: crate::canvas::parts_frame::Laid,
        bounds: Bounds<f32>,
        on_left: bool,
    }
    let mut callout_rects: Vec<Bounds<f32>> = Vec::new();
    let mut placed_callouts: Vec<Option<PlacedCallout>> = Vec::with_capacity(placed_expanded.len());

    for item in &placed_expanded {
        if suppress_callouts || orbiting || item.reveal < 0.85 {
            placed_callouts.push(None);
            continue;
        }
        let side = looks::block_side(scene, item.at);
        let fn_color = colors.part_color(side);
        let mut pieces = if let Some(cap) = item
            .screen
            .caption
            .as_deref()
            .filter(|s| !s.trim().is_empty())
        {
            vec![
                Piece::plain(&cap.to_lowercase(), colors.text, NOTE_SIZE),
                Piece::plain(&item.screen.place, colors.accent, PLACE_SIZE)
                    .mono()
                    .on_new_row(),
            ]
        } else {
            let verb = match item.screen.kind {
                ArtifactKind::UiScreen => "runs from this screen",
                ArtifactKind::Plot => "draws this chart",
                ArtifactKind::Table => "produces this table",
                ArtifactKind::Diagram => "shows this diagram",
            };
            vec![
                Piece::plain(&item.screen.function_name, fn_color, NOTE_SIZE).mono(),
                Piece::plain(verb, colors.text, NOTE_SIZE),
                Piece::plain(&item.screen.place, colors.accent, PLACE_SIZE)
                    .mono()
                    .on_new_row(),
            ]
        };
        if item.screen.out_of_date {
            pieces.push(Piece::plain(OUT_OF_DATE_NOTE, colors.warning, NOTE_SIZE).on_new_row());
        }
        let mut laid = lay_out(&pieces, CALLOUT_MAX_W, NOTE_HEIGHT, measure);
        let (cw, ch) = laid.size();

        let obs = obstacle_index
            .as_ref()
            .expect("obstacle index is built when !orbiting");
        let callout_clear = |r: Bounds<f32>| -> bool {
            if !rect_inside(&r, min_x, top_limit, max_x, bottom_limit) {
                return false;
            }
            if obs.definitely_blocked(&r) {
                return false;
            }
            if taken_stands.iter().any(|s| overlaps(&r, s, SCREEN_GAP)) {
                return false;
            }
            if taken_pins.iter().any(|p| overlaps(&r, p, PIN_GAP)) {
                return false;
            }
            if callout_rects.iter().any(|c| overlaps(&r, c, 10.0)) {
                return false;
            }
            let padded = inflated(&r, BLOCK_PAD);
            obs.is_clear(&r, &padded, block_hulls, bridge_hulls, &forbidden_rects)
        };

        let found = find_callout_place(
            item.frame,
            (cw, ch),
            (min_x, top_limit, max_x, bottom_limit),
            &callout_clear,
            &|from, to| obs.crossed_blocks_length(from, to, block_hulls),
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

    // 8. Emit compact 3D visual pins first in `ops` (so expanded cards draw
    //    cleanly in front), while recording expanded card `Hit`s first in
    //    `hits` so pointer hit-testing always prioritizes expanded cards.
    let mut hovered_screen: Option<Target> = None;
    let mut pin_hits: Vec<Hit> = Vec::with_capacity(placed_pins.len());

    for pin in &placed_pins {
        let start = SCREEN_RISE_START + SCREEN_RISE_STEP * (pin.rank.min(4) as f32) * 0.5;
        let raw = if rm {
            1.0
        } else {
            span(t, start, SCREEN_RISE_LEN * 0.75)
        };
        if raw <= 0.0 {
            continue;
        }
        let rise = if rm {
            1.0
        } else {
            crate::anim::ease_out_cubic(raw)
        };
        let emphasis_scale = if pin.emphasized { 1.0 } else { 0.58 };
        let pin_alpha = (if rm { 1.0 } else { (raw * 2.5).min(1.0) }) * emphasis_scale;
        let rise_offset = (1.0 - rise) * 10.0;
        let drawn = Bounds {
            origin: point(pin.rect.origin.x, pin.rect.origin.y + rise_offset),
            size: pin.rect.size,
        };
        let what = Thing::Screen(pin.screen.id);
        let pointer_inside = pointer.is_some_and(|p| point_in_bounds(p, drawn));
        if pointed.is_none() && hovered_screen.is_none() && pointer_inside {
            hovered_screen = Some(Target::Screen(pin.screen.id));
        }
        let is_highlighted = selected == Some(pin.screen.id)
            || pointed == Some(Target::Screen(pin.screen.id))
            || hovered_screen == Some(Target::Screen(pin.screen.id))
            || hovered_block == Some(pin.at);
        let pin_alpha = if is_highlighted {
            if rm {
                1.0
            } else {
                (raw * 2.5).min(1.0)
            }
        } else {
            pin_alpha
        };

        // Short vertical stem right down onto the block's roof (no spiderweb
        // lines across the 3D scene, and never penetrating the Story bar).
        let stem_top = point(
            drawn.origin.x + drawn.size.width * 0.5,
            drawn.origin.y + drawn.size.height,
        );
        let anchor_in_story = story_exclusion.is_some_and(|sr| point_in_bounds(pin.anchor, sr));
        let anchor_dist = (pin.anchor.x - stem_top.x).hypot(pin.anchor.y - stem_top.y);
        let stem_bottom = if !anchor_in_story && anchor_dist <= 44.0 {
            pin.anchor
        } else {
            point(stem_top.x, (stem_top.y + PIN_POST_H).min(bottom_limit))
        };
        ops.push(DrawOp::Line {
            from: stem_top,
            to: stem_bottom,
            width: if is_highlighted { 1.8 } else { 1.4 },
            color: if is_highlighted {
                colors.accent.opacity(0.9 * pin_alpha)
            } else {
                colors.text_quiet.opacity(0.65 * pin_alpha)
            },
            what,
        });
        ops.push(DrawOp::Ellipse {
            center: stem_bottom,
            rx: 2.2 * pin_alpha,
            ry: 2.2 * pin_alpha,
            color: if is_highlighted {
                colors.accent.opacity(pin_alpha)
            } else {
                colors.accent.opacity(0.72 * pin_alpha)
            },
            what,
        });

        // Liquid Glass compact chip: crisp 1px top specular glint + 2px hard
        // bottom edge, zero blurred CSS halos.
        let chip_fill = mix(colors.canvas, colors.slab.top, 0.42).opacity(0.92 * pin_alpha);
        let chip_border = if is_highlighted {
            colors.accent.opacity(pin_alpha)
        } else if pin.screen.out_of_date {
            colors.warning.opacity(0.85 * pin_alpha)
        } else {
            colors.text.opacity(0.36 * pin_alpha)
        };
        ops.push(DrawOp::Rect {
            bounds: drawn,
            radius: PIN_RADIUS,
            fill: chip_fill,
            border: Some(chip_border),
            what,
        });
        let rim_inset = PIN_RADIUS * 0.65;
        ops.push(DrawOp::Line {
            from: point(drawn.origin.x + rim_inset, drawn.origin.y + 0.75),
            to: point(
                drawn.origin.x + drawn.size.width - rim_inset,
                drawn.origin.y + 0.75,
            ),
            width: 1.0,
            color: colors
                .white
                .opacity((if is_highlighted { 0.42 } else { 0.24 }) * pin_alpha),
            what,
        });
        ops.push(DrawOp::Line {
            from: point(
                drawn.origin.x + rim_inset,
                drawn.origin.y + drawn.size.height + 1.0,
            ),
            to: point(
                drawn.origin.x + drawn.size.width - rim_inset,
                drawn.origin.y + drawn.size.height + 1.0,
            ),
            width: 2.0,
            color: colors.canvas.opacity(0.72 * pin_alpha),
            what,
        });

        // Small crisp square kind indicator (matching und's cursor block mark).
        let mark_color = match pin.screen.kind {
            ArtifactKind::Table => colors.part_color(looks::block_side(scene, pin.at)),
            ArtifactKind::Plot | ArtifactKind::Diagram | ArtifactKind::UiScreen => colors.accent,
        };
        ops.push(DrawOp::Rect {
            bounds: Bounds {
                origin: point(
                    drawn.origin.x + 7.0,
                    drawn.origin.y + (drawn.size.height - 5.0) * 0.5,
                ),
                size: size(5.0, 5.0),
            },
            radius: 1.2,
            fill: mark_color.opacity(0.95 * pin_alpha),
            border: None,
            what,
        });

        let fitted_pin = fit_mono_text(
            pin.label,
            PIN_FONT_SIZE,
            FontWeight::MEDIUM,
            (drawn.size.width - 20.0).max(16.0),
            measure,
        );
        if !fitted_pin.is_empty() {
            ops.push(DrawOp::Text {
                text: fitted_pin,
                at: point(
                    drawn.origin.x + 16.0,
                    drawn.origin.y + (drawn.size.height - PIN_LINE_HEIGHT) * 0.5,
                ),
                size: PIN_FONT_SIZE,
                line_height: PIN_LINE_HEIGHT,
                color: colors.text.opacity(0.94 * pin_alpha),
                weight: FontWeight::MEDIUM,
                mono: true,
                halo: None,
                what,
            });
        }

        pin_hits.push(Hit {
            target: Target::Screen(pin.screen.id),
            area: drawn,
            group: 0,
        });
    }

    // 9. Emit expanded 3D preview cards (at most 2) with rise & hover-reveal
    //    animations (instant when Motion: Less is enabled).
    let mut goals: Vec<(i64, Pt)> = Vec::with_capacity(placed_expanded.len());
    for (item, callout) in placed_expanded.iter().zip(placed_callouts) {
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
        let reveal_eased = if rm {
            1.0
        } else {
            crate::anim::ease_out_cubic(item.reveal.clamp(0.0, 1.0))
        };
        let reveal_scale = 0.78 + 0.22 * reveal_eased;
        let reveal_alpha = 0.25 + 0.75 * reveal_eased;
        let reveal_rise_px = (1.0 - reveal_eased) * 10.0;

        let emphasis_scale = if item.emphasized { 1.0 } else { 0.52 };
        let frame_alpha =
            (if rm { 1.0 } else { (raw * 2.5).min(1.0) }) * emphasis_scale * reveal_alpha;
        let foot_alpha =
            (if rm { 1.0 } else { (raw * 3.0).min(1.0) }) * emphasis_scale * reveal_alpha;
        let post_share = if rm { 1.0 } else { (raw * 2.0).min(1.0) };
        let note_alpha = (if rm {
            1.0
        } else {
            crate::anim::ease_out_cubic(span(t, start + SCREEN_RISE_LEN * 0.55, 0.3))
        }) * emphasis_scale
            * reveal_alpha;

        let rise_offset = (1.0 - rise) * SCREEN_RISE_PX + reveal_rise_px;
        let scaled_w = item.frame.size.width * reveal_scale;
        let scaled_h = item.frame.size.height * reveal_scale;
        let frame_cx = item.frame.origin.x + item.frame.size.width * 0.5;
        let frame_bottom = item.frame.origin.y + item.frame.size.height;
        let drawn_frame = Bounds {
            origin: point(
                frame_cx - scaled_w * 0.5,
                frame_bottom - scaled_h + rise_offset,
            ),
            size: size(scaled_w, scaled_h),
        };
        goals.push((item.screen.id, item.goal_origin));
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
        let block_hovered = hovered_block == Some(item.at);
        let highlighted = is_pointed || block_hovered;
        // Hovering a dimmed visual restores full clarity (while still honoring
        // smooth pin-to-card reveal opacity).
        let frame_alpha = if highlighted {
            (if rm { 1.0 } else { (raw * 2.5).min(1.0) }) * reveal_alpha
        } else {
            frame_alpha
        };
        let note_alpha = if highlighted {
            (if rm {
                1.0
            } else {
                crate::anim::ease_out_cubic(span(t, start + SCREEN_RISE_LEN * 0.55, 0.3))
            }) * reveal_alpha
        } else {
            note_alpha
        };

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
            color: if highlighted {
                colors.accent.opacity(0.85 * frame_alpha)
            } else {
                colors.text_quiet.opacity(frame_alpha)
            },
            what,
        });

        // Leader line connecting the visual card to its source 3D block
        // (never penetrating the bottom Story exclusion zone).
        let anchor_in_story = story_exclusion.is_some_and(|sr| point_in_bounds(item.anchor, sr));
        if note_alpha > 0.0 && !anchor_in_story {
            let from = frame_edge_toward(drawn_frame, item.anchor);
            let to = point(
                from.x + (item.anchor.x - from.x) * note_alpha,
                from.y + (item.anchor.y - from.y) * note_alpha,
            );
            let line_color = if highlighted {
                colors.accent
            } else {
                colors.accent.opacity(0.78)
            };
            let line_width = if is_selected {
                2.2
            } else if highlighted {
                2.0
            } else {
                1.5
            };
            ops.push(DrawOp::Line {
                from,
                to,
                width: line_width,
                color: line_color.opacity(note_alpha),
                what,
            });
            ops.push(DrawOp::Ellipse {
                center: item.anchor,
                rx: (if highlighted {
                    DOT_RADIUS * 1.25
                } else {
                    DOT_RADIUS
                }) * note_alpha,
                ry: (if highlighted {
                    DOT_RADIUS * 1.25
                } else {
                    DOT_RADIUS
                }) * note_alpha,
                color: colors.accent.opacity(note_alpha),
                what,
            });
        }

        // Stacked back-cards when multiple outputs share this block.
        if item.stack_len > 1 {
            let back_layers = if item.stack_len >= 3 { 2 } else { 1 };
            for layer in (1..=back_layers).rev() {
                let off = layer as f32 * 4.0;
                let back_rect = Bounds {
                    origin: point(drawn_frame.origin.x + off, drawn_frame.origin.y - off),
                    size: drawn_frame.size,
                };
                let layer_opacity = (0.76 - 0.16 * (layer - 1) as f32) * frame_alpha;
                ops.push(DrawOp::Rect {
                    bounds: back_rect,
                    radius: FRAME_RADIUS,
                    fill: mix(colors.canvas, colors.slab.top, 0.5).opacity(layer_opacity),
                    border: Some(colors.text.opacity(0.32 * layer_opacity)),
                    what,
                });
            }
        }

        // Framed Liquid Glass card bezel: crisp 1px top-bright rim + 2px hard edge
        // underneath (zero blurred CSS halos).
        let frame_fill = mix(colors.canvas, colors.text, 0.18).opacity(frame_alpha);
        let frame_border = if highlighted {
            colors.accent.opacity(frame_alpha)
        } else if item.screen.out_of_date {
            colors.warning.opacity(0.85 * frame_alpha)
        } else {
            colors.text.opacity(0.55 * frame_alpha)
        };
        ops.push(DrawOp::Rect {
            bounds: drawn_frame,
            radius: FRAME_RADIUS,
            fill: frame_fill,
            border: Some(frame_border),
            what,
        });
        // Crisp 1px top specular glint + 2px hard bottom edge.
        let rim_inset = FRAME_RADIUS * 0.7;
        ops.push(DrawOp::Line {
            from: point(
                drawn_frame.origin.x + rim_inset,
                drawn_frame.origin.y + 0.75,
            ),
            to: point(
                drawn_frame.origin.x + drawn_frame.size.width - rim_inset,
                drawn_frame.origin.y + 0.75,
            ),
            width: 1.0,
            color: colors
                .white
                .opacity((if highlighted { 0.45 } else { 0.24 }) * frame_alpha),
            what,
        });
        ops.push(DrawOp::Line {
            from: point(drawn_frame.origin.x + rim_inset, drawn_bottom + 1.0),
            to: point(
                drawn_frame.origin.x + drawn_frame.size.width - rim_inset,
                drawn_bottom + 1.0,
            ),
            width: 2.0,
            color: colors.canvas.opacity(0.75 * frame_alpha),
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
        if let Some(table) = item
            .screen
            .table
            .as_ref()
            .filter(|_| item.screen.is_table())
        {
            emit_table_card(ops, img_bounds, table, colors, frame_alpha, what, measure);
        } else if let Some(image) = item.screen.image.as_ref() {
            // Plots & diagrams with transparent PNG backgrounds often use black
            // axis labels; give them a crisp paper matte so they stay sharp on dark themes.
            if image.has_transparency()
                && matches!(item.screen.kind, ArtifactKind::Plot | ArtifactKind::Diagram)
            {
                ops.push(DrawOp::Rect {
                    bounds: img_bounds,
                    radius: IMAGE_RADIUS,
                    fill: gpui::hsla(0.6, 0.10, 0.96, 0.96 * frame_alpha),
                    border: None,
                    what,
                });
            }
            ops.push(DrawOp::Image {
                bounds: img_bounds,
                radius: IMAGE_RADIUS,
                alpha: frame_alpha,
                image: image.clone(),
                what,
            });
        }

        // Multi-output stack badge (e.g. "1 of 6 · chart") perched cleanly
        // ABOVE the top-right corner of the card so it never covers table
        // headers, plot titles, or UI navbars inside the frame.
        if item.stack_len > 1 {
            let back_off = if item.stack_len >= 3 { 8.0 } else { 4.0 };
            let badge_text = format!(
                "{} of {} · {}",
                item.stack_idx + 1,
                item.stack_len,
                item.screen.kind_badge()
            );
            let badge_size = 9.5;
            let badge_lh = 13.0;
            let text_w = measure.width(&badge_text, badge_size, FontWeight::MEDIUM, true);
            let bw = (text_w + 12.0).min(drawn_frame.size.width);
            let bh = 16.0;
            let badge_rect = Bounds {
                origin: point(
                    drawn_frame.origin.x + drawn_frame.size.width + back_off - bw,
                    drawn_frame.origin.y - back_off - bh - 3.0,
                ),
                size: size(bw, bh),
            };
            ops.push(DrawOp::Rect {
                bounds: badge_rect,
                radius: 5.0,
                fill: mix(colors.canvas, colors.slab.top, 0.35).opacity(0.94 * frame_alpha),
                border: Some(if highlighted {
                    colors.accent.opacity(0.95 * frame_alpha)
                } else {
                    colors.text.opacity(0.38 * frame_alpha)
                }),
                what,
            });
            let fitted_badge = fit_mono_text(
                &badge_text,
                badge_size,
                FontWeight::MEDIUM,
                bw - 8.0,
                measure,
            );
            if !fitted_badge.is_empty() {
                ops.push(DrawOp::Text {
                    text: fitted_badge,
                    at: point(
                        badge_rect.origin.x + 6.0,
                        badge_rect.origin.y + (bh - badge_lh) * 0.5,
                    ),
                    size: badge_size,
                    line_height: badge_lh,
                    color: colors.text.opacity(frame_alpha),
                    weight: FontWeight::MEDIUM,
                    mono: true,
                    halo: None,
                    what,
                });
            }
        }

        hits.push(Hit {
            target: Target::Screen(item.screen.id),
            area: drawn_frame,
            group: 0,
        });
        if let Some(pin_hit) = item.pin_hit_rect {
            hits.push(Hit {
                target: Target::Screen(item.screen.id),
                area: pin_hit,
                group: 0,
            });
        }

        // Callout line + words beside the visual card (on Map).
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

    // Append compact pin hits after expanded card hits so expanded cards take
    // hit priority whenever both exist.
    hits.extend(pin_hits);

    // 10. Bottom-right local-only line: "screenshots stay on your computer".
    if !suppress_local_note {
        let local_alpha = if rm {
            1.0
        } else {
            crate::anim::ease_out_cubic(span(t, SCREEN_RISE_START + 0.25, 0.4))
        };
        if local_alpha > 0.0 {
            ops.push(DrawOp::Text {
                text: local_note.to_string(),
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
    }

    ScreenEmitOut {
        hovered: hovered_screen,
        goals,
    }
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

    let block_hulls: Vec<BoundedHull> = scene
        .grounds
        .iter()
        .flat_map(|g| g.slabs.iter())
        .flat_map(|s| s.blocks.iter())
        .map(|b| BoundedHull::of(box_outline(view, &b.area)))
        .collect();
    let bridge_hulls: Vec<BoundedHull> = scene
        .bridges
        .iter()
        .map(|b| BoundedHull::of(box_outline(view, &b.area)))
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

/// Spatial acceleration structure for `emit_screens`:
/// 1. A 64px coarse cell grid indexing `block_hulls`, `bridge_hulls`, and `forbidden_rects`
///    so `is_clear` tests only overlapping nearby obstacles.
/// 2. A conservative 8px interior-blocked 2D prefix-sum grid so any candidate
///    overlapping the interior of a `forbidden_rect` or placed `taken_stand`
///    is rejected in O(1) (4 array lookups) with zero false negatives.
struct ScreenObstacleIndex {
    grid_w: usize,
    grid_h: usize,
    block_cells: Vec<Vec<u32>>,
    bridge_cells: Vec<Vec<u32>>,
    forbidden_cells: Vec<Vec<u32>>,
    // 8px conservative interior-blocked occupancy + prefix sum.
    occ_w: usize,
    occ_h: usize,
    occ: Vec<u8>,
    prefix: Vec<u32>,
    // Deduplication stamp array for spatial segment-crossing queries.
    seen_block: std::cell::RefCell<(u32, Vec<u32>)>,
}

impl ScreenObstacleIndex {
    const CELL: f32 = 64.0;
    const OCC_CELL: f32 = 8.0;

    fn new(
        room: (f32, f32),
        block_hulls: &[BoundedHull],
        bridge_hulls: &[BoundedHull],
        forbidden_rects: &[Bounds<f32>],
    ) -> Self {
        let grid_w = ((room.0 / Self::CELL).ceil() as usize).clamp(1, 128);
        let grid_h = ((room.1 / Self::CELL).ceil() as usize).clamp(1, 128);
        let total = grid_w * grid_h;
        let mut block_cells = vec![Vec::new(); total];
        let mut bridge_cells = vec![Vec::new(); total];
        let mut forbidden_cells = vec![Vec::new(); total];

        let insert = |cells: &mut [Vec<u32>], bounds: &Bounds<f32>, idx: u32| {
            let x0 = ((bounds.origin.x / Self::CELL).floor() as isize).clamp(0, grid_w as isize - 1)
                as usize;
            let x1 = (((bounds.origin.x + bounds.size.width) / Self::CELL).floor() as isize)
                .clamp(0, grid_w as isize - 1) as usize;
            let y0 = ((bounds.origin.y / Self::CELL).floor() as isize).clamp(0, grid_h as isize - 1)
                as usize;
            let y1 = (((bounds.origin.y + bounds.size.height) / Self::CELL).floor() as isize)
                .clamp(0, grid_h as isize - 1) as usize;
            for cy in y0..=y1 {
                let row = cy * grid_w;
                for cx in x0..=x1 {
                    cells[row + cx].push(idx);
                }
            }
        };

        for (i, h) in block_hulls.iter().enumerate() {
            insert(&mut block_cells, &h.bounds, i as u32);
        }
        for (i, h) in bridge_hulls.iter().enumerate() {
            insert(&mut bridge_cells, &h.bounds, i as u32);
        }
        for (i, r) in forbidden_rects.iter().enumerate() {
            insert(&mut forbidden_cells, r, i as u32);
        }

        let occ_w = ((room.0 / Self::OCC_CELL).ceil() as usize).clamp(1, 512);
        let occ_h = ((room.1 / Self::OCC_CELL).ceil() as usize).clamp(1, 512);
        let mut this = Self {
            grid_w,
            grid_h,
            block_cells,
            bridge_cells,
            forbidden_cells,
            occ_w,
            occ_h,
            occ: vec![0u8; occ_w * occ_h],
            prefix: vec![0u32; (occ_w + 1) * (occ_h + 1)],
            seen_block: std::cell::RefCell::new((0, vec![0u32; block_hulls.len()])),
        };
        for r in forbidden_rects {
            this.mark_interior_rect(r);
        }
        this.rebuild_prefix();
        this
    }

    fn mark_interior_rect(&mut self, r: &Bounds<f32>) {
        // Mark cell `(cx, cy)` ONLY if its entire `[cx*8, (cx+1)*8] x [cy*8, (cy+1)*8]`
        // square lies strictly inside `r` — guaranteeing zero false positives.
        let x0 = (r.origin.x / Self::OCC_CELL).ceil().max(0.0) as usize;
        let x1 = (((r.origin.x + r.size.width) / Self::OCC_CELL)
            .floor()
            .max(0.0) as usize)
            .min(self.occ_w);
        let y0 = (r.origin.y / Self::OCC_CELL).ceil().max(0.0) as usize;
        let y1 = (((r.origin.y + r.size.height) / Self::OCC_CELL)
            .floor()
            .max(0.0) as usize)
            .min(self.occ_h);
        if x0 >= x1 || y0 >= y1 {
            return;
        }
        for cy in y0..y1 {
            let row = cy * self.occ_w;
            for cx in x0..x1 {
                self.occ[row + cx] = 1;
            }
        }
    }

    fn rebuild_prefix(&mut self) {
        let stride = self.occ_w + 1;
        for v in &mut self.prefix[..stride] {
            *v = 0;
        }
        for y in 0..self.occ_h {
            let mut row_sum = 0u32;
            let occ_row = y * self.occ_w;
            let prev_row = y * stride;
            let cur_row = (y + 1) * stride;
            self.prefix[cur_row] = 0;
            for x in 0..self.occ_w {
                row_sum += self.occ[occ_row + x] as u32;
                self.prefix[cur_row + x + 1] = self.prefix[prev_row + x + 1] + row_sum;
            }
        }
    }

    fn add_blocked_rect(&mut self, r: &Bounds<f32>) {
        self.mark_interior_rect(r);
        self.rebuild_prefix();
    }

    #[inline]
    fn definitely_blocked(&self, r: &Bounds<f32>) -> bool {
        let x0 = (r.origin.x / Self::OCC_CELL).ceil().max(0.0) as usize;
        let x1 = (((r.origin.x + r.size.width) / Self::OCC_CELL)
            .floor()
            .max(0.0) as usize)
            .min(self.occ_w);
        let y0 = (r.origin.y / Self::OCC_CELL).ceil().max(0.0) as usize;
        let y1 = (((r.origin.y + r.size.height) / Self::OCC_CELL)
            .floor()
            .max(0.0) as usize)
            .min(self.occ_h);
        if x0 >= x1 || y0 >= y1 {
            return false;
        }
        let stride = self.occ_w + 1;
        let count = self.prefix[y1 * stride + x1] + self.prefix[y0 * stride + x0]
            - self.prefix[y0 * stride + x1]
            - self.prefix[y1 * stride + x0];
        count > 0
    }

    #[inline]
    fn cell_range(&self, r: &Bounds<f32>) -> (usize, usize, usize, usize) {
        let x0 = ((r.origin.x / Self::CELL).floor() as isize).clamp(0, self.grid_w as isize - 1)
            as usize;
        let x1 = (((r.origin.x + r.size.width) / Self::CELL).floor() as isize)
            .clamp(0, self.grid_w as isize - 1) as usize;
        let y0 = ((r.origin.y / Self::CELL).floor() as isize).clamp(0, self.grid_h as isize - 1)
            as usize;
        let y1 = (((r.origin.y + r.size.height) / Self::CELL).floor() as isize)
            .clamp(0, self.grid_h as isize - 1) as usize;
        (x0, x1, y0, y1)
    }

    fn is_clear(
        &self,
        stand: &Bounds<f32>,
        padded_stand: &Bounds<f32>,
        block_hulls: &[BoundedHull],
        bridge_hulls: &[BoundedHull],
        forbidden_rects: &[Bounds<f32>],
    ) -> bool {
        let (fx0, fx1, fy0, fy1) = self.cell_range(stand);
        for cy in fy0..=fy1 {
            let row = cy * self.grid_w;
            for cx in fx0..=fx1 {
                for &idx in &self.forbidden_cells[row + cx] {
                    if overlaps(stand, &forbidden_rects[idx as usize], 0.0) {
                        return false;
                    }
                }
            }
        }
        let (bx0, bx1, by0, by1) = self.cell_range(padded_stand);
        for cy in by0..=by1 {
            let row = cy * self.grid_w;
            for cx in bx0..=bx1 {
                for &idx in &self.block_cells[row + cx] {
                    if block_hulls[idx as usize].meets_rect(padded_stand) {
                        return false;
                    }
                }
            }
        }
        if !bridge_hulls.is_empty() {
            for cy in fy0..=fy1 {
                let row = cy * self.grid_w;
                for cx in fx0..=fx1 {
                    for &idx in &self.bridge_cells[row + cx] {
                        if bridge_hulls[idx as usize].meets_rect(stand) {
                            return false;
                        }
                    }
                }
            }
        }
        true
    }

    /// Computes total length of `from..to` passing through `block_hulls` by
    /// visiting only the 64px cells intersecting the segment's AABB.
    fn crossed_blocks_length(&self, from: Pt, to: Pt, block_hulls: &[BoundedHull]) -> f32 {
        if block_hulls.is_empty() {
            return 0.0;
        }
        let seg_bounds = Bounds {
            origin: point(from.x.min(to.x), from.y.min(to.y)),
            size: size((from.x - to.x).abs(), (from.y - to.y).abs()),
        };
        let (x0, x1, y0, y1) = self.cell_range(&seg_bounds);
        let mut seen = self.seen_block.borrow_mut();
        seen.0 = seen.0.wrapping_add(1);
        if seen.0 == 0 {
            seen.1.fill(0);
            seen.0 = 1;
        }
        let stamp = seen.0;
        let marks = &mut seen.1;
        let mut total = 0.0f32;
        for cy in y0..=y1 {
            let row = cy * self.grid_w;
            for cx in x0..=x1 {
                for &idx in &self.block_cells[row + cx] {
                    let i = idx as usize;
                    if marks[i] == stamp {
                        continue;
                    }
                    marks[i] = stamp;
                    total += block_hulls[i].length_inside(from, to);
                }
            }
        }
        total
    }
}

/// Grid search for the best overlap-free frame position within the allowed
/// rectangle `[x_range.0..x_range.1] x [y_range.0..y_range.1]`.
/// Uses exact branch-and-bound pruning (`lower_bound(x, y) >= best_s`) so once
/// a valid spot near `preferred` is found, distant grid cells are skipped in O(1).
#[allow(clippy::too_many_arguments)]
fn search_frame_place(
    fw: f32,
    fh: f32,
    x_range: (f32, f32),
    y_range: (f32, f32),
    preferred: (f32, f32),
    lower_bound: impl Fn(f32, f32) -> f32,
    is_clear: impl Fn(Bounds<f32>) -> bool,
    score: impl Fn(Bounds<f32>, f32) -> f32,
) -> Option<Bounds<f32>> {
    let max_x = x_range.1 - fw;
    let max_y = y_range.1;
    if max_x < x_range.0 || max_y < y_range.0 {
        return None;
    }
    let mut best: Option<(f32, Bounds<f32>)> = None;
    let mut consider = |x: f32, y: f32| {
        let lb = lower_bound(x, y);
        if best.is_some_and(|(best_s, _)| lb >= best_s) {
            return;
        }
        let candidate = Bounds {
            origin: point(x, y),
            size: size(fw, fh),
        };
        if !is_clear(candidate) {
            return;
        }
        let s = score(candidate, lb);
        if best.is_none_or(|(best_s, _)| s < best_s) {
            best = Some((s, candidate));
        }
    };

    // Try the exact preferred point and a tight local neighborhood first so
    // branch-and-bound immediately gets a strong upper bound when sky is open.
    let px = preferred.0.clamp(x_range.0, max_x);
    let py = preferred.1.clamp(y_range.0, max_y);
    consider(px, py);
    for dy in [0.0_f32, -14.0, 14.0, -28.0, 28.0, -42.0] {
        let y = (py + dy).clamp(y_range.0, max_y);
        for dx in [0.0_f32, -20.0, 20.0, -40.0, 40.0, -60.0, 60.0] {
            consider((px + dx).clamp(x_range.0, max_x), y);
        }
    }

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
    crossed_blocks_len: &impl Fn(Pt, Pt) -> f32,
    taken_stands: &[Bounds<f32>],
) -> Option<(Bounds<f32>, bool)> {
    let (cw, ch) = callout_size;
    let (min_x, top_limit, max_x, bottom_limit) = limits;
    let frame_mid_y = frame.origin.y + frame.size.height / 2.0;

    let mut best: Option<(f32, Bounds<f32>, bool)> = None;
    let consider = |best: &mut Option<(f32, Bounds<f32>, bool)>, x: f32, y: f32, on_left: bool| {
        let from = if on_left {
            point(frame.origin.x, frame_mid_y)
        } else {
            point(frame.origin.x + frame.size.width, frame_mid_y)
        };
        let to = if on_left {
            point(x + cw + TEXT_GAP, y + NOTE_HEIGHT / 2.0)
        } else {
            point(x - TEXT_GAP, y + NOTE_HEIGHT / 2.0)
        };
        let dist = (to.x - from.x).hypot(to.y - from.y);
        if best.is_some_and(|(best_cost, _, _)| dist >= best_cost) {
            return;
        }
        let bounds = Bounds {
            origin: point(x, y),
            size: size(cw, ch),
        };
        if !is_clear(bounds) {
            return;
        }
        let crossed_blocks = crossed_blocks_len(from, to);
        let crossed_screens: f32 = taken_stands
            .iter()
            .filter(|s| {
                (s.origin.x - frame.origin.x).abs() > 1.0
                    || (s.origin.y - frame.origin.y).abs() > 1.0
            })
            .map(|s| rect_length_inside(s, from, to))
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
                None => path.clone(),
            };
            (
                node_idx,
                index.file_of(node_idx),
                node.id.clone(),
                path,
                node.start_line,
                node.end_line,
                node.name.clone(),
                place,
            )
        };
        let (n1, fb1, id1, f1, sl1, el1, fn1, p1) = pick("start");
        let (n2, fb2, id2, f2, sl2, el2, fn2, p2) = pick("listScans");
        let (n3, fb3, id3, f3, sl3, el3, fn3, p3) = pick("createScan");
        vec![
            LoadedScreen {
                id: 1,
                node: n1,
                fallback_node: fb1,
                target_id: id1,
                file: f1,
                start_line: sl1,
                end_line: el1,
                function_name: fn1,
                place: p1,
                kind: ArtifactKind::UiScreen,
                source: Source::Person,
                caption: None,
                cell_ref: None,
                label: None,
                out_of_date: false,
                image: Some(test_screen_image([140, 192, 250])),
                table: None,
            },
            LoadedScreen {
                id: 2,
                node: n2,
                fallback_node: fb2,
                target_id: id2,
                file: f2,
                start_line: sl2,
                end_line: el2,
                function_name: fn2,
                place: p2,
                kind: ArtifactKind::UiScreen,
                source: Source::Person,
                caption: None,
                cell_ref: None,
                label: None,
                out_of_date: true,
                image: Some(test_screen_image([217, 160, 74])),
                table: None,
            },
            LoadedScreen {
                id: 3,
                node: n3,
                fallback_node: fb3,
                target_id: id3,
                file: f3,
                start_line: sl3,
                end_line: el3,
                function_name: fn3,
                place: p3,
                kind: ArtifactKind::UiScreen,
                source: Source::Person,
                caption: None,
                cell_ref: None,
                label: None,
                out_of_date: false,
                image: Some(test_screen_image([226, 112, 92])),
                table: None,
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

            // 3. Focused 3D visual hierarchy (> 2 stacks): at rest, 1 lead
            //    screenshot is expanded as a full framed preview card while
            //    all 3 stacks expose clickable `Target::Screen(id)` hits
            //    (1 full card + 2 compact 3D visual pins).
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
            assert_eq!(
                images.len(),
                1,
                "{label}: expected 1 expanded lead screenshot when > 2 stacks exist"
            );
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

            // 5. The expanded lead screenshot stands above its block and
            //    overlaps no block, no name, and no pin. Selecting any other
            //    pin expands it cleanly with its callout and out-of-date warning.
            let expanded_ids: Vec<i64> = images.iter().map(|(id, _)| *id).collect();
            let frames: Vec<(i64, Bounds<f32>)> = frame
                .ops
                .iter()
                .filter_map(|op| match op {
                    DrawOp::Rect {
                        bounds,
                        border: Some(_),
                        what: Thing::Screen(id),
                        ..
                    } if expanded_ids.contains(id) => Some((*id, *bounds)),
                    _ => None,
                })
                .collect();
            assert_eq!(
                frames.len(),
                1,
                "{label}: expected 1 expanded framed screenshot"
            );

            let pins: Vec<(i64, Bounds<f32>)> = frame
                .ops
                .iter()
                .filter_map(|op| match op {
                    DrawOp::Rect {
                        bounds,
                        border: Some(_),
                        what: Thing::Screen(id),
                        ..
                    } if !expanded_ids.contains(id) => Some((*id, *bounds)),
                    _ => None,
                })
                .collect();
            assert_eq!(pins.len(), 2, "{label}: expected 2 compact 3D visual pins");

            for (id, rect) in &frames {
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
                for (pin_id, pin_rect) in &pins {
                    assert!(
                        !overlaps(rect, pin_rect, 0.0),
                        "{label}: expanded screen {id} overlaps compact pin {pin_id}"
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
            }

            // Selecting each screenshot in turn expands its full preview card,
            // post + leader line, "{fn} runs from this screen", mono file:line,
            // and out-of-date gold warning when stale.
            for screen in &screens {
                let (scene_ref, words_ref) = if by_feature {
                    let f = picture.features.as_ref().unwrap();
                    (&f.scene, &f.words)
                } else {
                    (&picture.scene, &picture.words)
                };
                let sel_frame = build_frame(
                    &FrameInput {
                        scene: scene_ref,
                        words: words_ref,
                        camera: FIRST_CAMERA,
                        colors: &colors,
                        size: (1424.0, 838.0),
                        t: 30.0,
                        reduce_motion: true,
                        pointer: None,
                        press: None,
                        follow: [None; 3],
                        mode: PartsMode {
                            screens: &screens,
                            selected: Some(Target::Screen(screen.id)),
                            explained: by_feature.then(|| ExplainedMode {
                                agent: "Claude Code",
                                words: Some(&picture.features.as_ref().unwrap().said),
                                progress: Progress::Shown,
                            }),
                            ..Default::default()
                        },
                    },
                    &measure,
                );
                let id = screen.id;
                assert!(
                    sel_frame.ops.iter().any(|op| matches!(
                        op,
                        DrawOp::Image { what, .. } if *what == Thing::Screen(id)
                    )),
                    "{label}: selecting screen {id} must expand its DrawOp::Image"
                );
                let screen_lines = sel_frame
                    .ops
                    .iter()
                    .filter(
                        |op| matches!(op, DrawOp::Line { what, .. } if *what == Thing::Screen(id)),
                    )
                    .count();
                assert!(
                    screen_lines >= 2,
                    "{label}: screen {id} should have post + leader line (found {screen_lines})"
                );
                let screen_words: String = sel_frame
                    .ops
                    .iter()
                    .filter_map(|op| match op {
                        DrawOp::Text { text, what, .. } if *what == Thing::Screen(id) => {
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
                let has_mono_place = sel_frame.ops.iter().any(|op| {
                    matches!(
                        op,
                        DrawOp::Text { text, mono: true, what, .. }
                            if *what == Thing::Screen(id) && text == &screen.place
                    )
                });
                assert!(
                    has_mono_place,
                    "{label}: screen {id} missing mono `{}`",
                    screen.place
                );

                let gold_words: String = sel_frame
                    .ops
                    .iter()
                    .filter_map(|op| match op {
                        DrawOp::Text {
                            text, color, what, ..
                        } if *what == Thing::Screen(id)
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
        let screens = three_test_screens(&index)[..2].to_vec();

        // Motion: Less at t = 0.0 -> both screenshots at full resting place immediately.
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
        assert_eq!(instant_imgs.len(), 2);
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
        let screens = three_test_screens(&index)[..2].to_vec();
        let frame = build_screen_frame(&picture, true, &screens, 30.0, true, &colors, &measure);
        let svg = to_svg(&frame.ops, 1424.0, 838.0, colors.canvas, &fonts);
        assert_eq!(
            svg.matches("href=\"data:image/png;base64,").count(),
            2,
            "SVG must embed expanded PNGs as base64 data URIs"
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

    fn copy_dir_recursive(src: &Path, dst: &Path) {
        std::fs::create_dir_all(dst).unwrap();
        for entry in std::fs::read_dir(src).unwrap() {
            let entry = entry.unwrap();
            let ty = entry.file_type().unwrap();
            let to = dst.join(entry.file_name());
            if ty.is_dir() {
                copy_dir_recursive(&entry.path(), &to);
            } else {
                std::fs::copy(entry.path(), &to).unwrap();
            }
        }
    }

    fn notebook_ds_fixture(tag: &str) -> (PathBuf, GraphIndex, Store, Shelf, PartsPicture) {
        let repo = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
        let fixture = repo.join("fixtures/notebook-ds");
        let dir = std::env::temp_dir().join(format!(
            "und-notebook-ds-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos())
        ));
        let project_dir = dir.join("project");
        let shelf_dir = dir.join("shelf");
        copy_dir_recursive(&fixture, &project_dir);
        let shelf = Shelf::at(&shelf_dir);
        let report = und_core::scan::scan_with_shelf(
            &ScanOptions {
                root: project_dir.clone(),
                db_path: None,
                force: true,
            },
            &shelf,
        )
        .expect("scan notebook-ds fixture with shelf");
        let store = Store::open(&report.db_path).expect("open notebook-ds store");
        let graph = store.load_graph().expect("load notebook-ds graph");
        let index = GraphIndex::new(graph);
        let picture = PartsPicture::from_store_with_shelf(
            &index,
            &store,
            "notebook-ds",
            &project_dir,
            Some(&shelf),
        )
        .expect("notebook-ds parts picture");
        (dir, index, store, shelf, picture)
    }

    #[test]
    fn notebook_ds_auto_loads_plots_and_native_tables_into_3d_scene() {
        let theme = ThemeTokens::static_noir();
        let colors = PartsColors::of(&theme);
        let measure = FontMeasure::new(&fonts_folder());

        let (dir, index, _store, _shelf, picture) = notebook_ds_fixture("auto-load");
        let project_dir = dir.join("project");

        // 1. Auto-loaded without needing `explained`: both Plot and native Table exist.
        assert!(picture.features.is_none());
        let plots: Vec<&LoadedScreen> = picture
            .screens
            .iter()
            .filter(|s| s.kind == ArtifactKind::Plot)
            .collect();
        let tables: Vec<&LoadedScreen> = picture.screens.iter().filter(|s| s.is_table()).collect();
        assert!(
            !plots.is_empty(),
            "expected auto-extracted notebook PNG plot in picture.screens"
        );
        assert!(
            !tables.is_empty(),
            "expected auto-extracted notebook TableSnapshot in picture.screens"
        );

        // 2. Active binding attaches both plot & table to blocks in the 3D scene.
        let active = active_screens(&picture.scene, &picture.screens);
        assert_eq!(
            active.len(),
            picture.screens.len(),
            "every notebook visual must bind onto the 3D scene"
        );

        // 3. Build frame -> renders native table vector/text ops, plot image, and "Add visual" button.
        let frame = build_frame(
            &FrameInput {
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
                    screens: &picture.screens,
                    ..Default::default()
                },
            },
            &measure,
        );

        // "Add visual" button is always discoverable on non-foreign notebooks.
        assert!(frame
            .hits
            .iter()
            .any(|h| h.target == Target::Key(crate::canvas::parts_frame::ActionKey::AddScreen)));
        assert!(frame.ops.iter().any(|op| matches!(
            op,
            DrawOp::Text {
                text,
                what: Thing::KeyWords(crate::canvas::parts_frame::ActionKey::AddScreen),
                ..
            } if text == "Add visual"
        )));

        // Native DataFrame table emits crisp text ("rows x ... cols") and NO DrawOp::Image.
        let table_id = tables[0].id;
        assert!(
            frame.ops.iter().any(|op| matches!(
                op,
                DrawOp::Text { text, what, .. }
                    if *what == Thing::Screen(table_id) && text.contains("rows x")
            )),
            "expected native DataFrame table dimensions text on 3D card"
        );
        assert!(
            !frame.ops.iter().any(|op| matches!(
                op,
                DrawOp::Image { what, .. } if *what == Thing::Screen(table_id)
            )),
            "native table card must not rasterize as DrawOp::Image"
        );

        // Plot emits a DrawOp::Image (when it is the lead card in its stack).
        let plot_id = plots[0].id;
        let plot_selected_frame = build_frame(
            &FrameInput {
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
                    screens: &picture.screens,
                    selected: Some(Target::Screen(plot_id)),
                    ..Default::default()
                },
            },
            &measure,
        );
        assert!(plot_selected_frame.ops.iter().any(|op| matches!(
            op,
            DrawOp::Image { what, .. } if *what == Thing::Screen(plot_id)
        )));

        // Expanded candidate picker finds `figures/overview.png` in notebook-ds.
        let cands = screens::candidates(&project_dir, &index);
        assert!(
            cands.iter().any(|p| p.ends_with("figures/overview.png")),
            "expected figures/overview.png in candidates: {cands:?}"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn visual_anchors_visible_across_map_story_walkthrough_and_quiz() {
        use crate::canvas::parts::{
            ChoiceVisual, FocusTarget, QuizChoiceMark, QuizFocus, StoryFocus, TabFocus,
        };
        use crate::canvas::parts_follow::Following;

        let theme = ThemeTokens::static_noir();
        let colors = PartsColors::of(&theme);
        let measure = FontMeasure::new(&fonts_folder());
        let (dir, index, _store, picture) = webapp_fixture("multi-mode", "strips");
        let screens = three_test_screens(&index);
        let first_block = first_block_of(&picture.scene, screens[0].node).unwrap();

        // 1. Story mode (with chapter focus on first_block).
        let story_focus = TabFocus::Story(StoryFocus {
            step: 1,
            blocks: vec![first_block],
            slabs: Vec::new(),
            grounds: vec![first_block.ground],
            bridges: Vec::new(),
            frame_targets: false,
            highlight_all_grounds: false,
        });
        let story_frame = build_frame(
            &FrameInput {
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
                    screens: &screens,
                    tab_focus: Some(&story_focus),
                    ..Default::default()
                },
            },
            &measure,
        );
        assert!(
            story_frame
                .hits
                .iter()
                .any(|h| matches!(h.target, Target::Screen(_))),
            "3D visual anchors must remain visible in Story mode"
        );

        // 2. Walkthrough mode (`How it works` / Following).
        let way_idx = picture.first_way().expect("webapp has a request way");
        let way = picture.ways[way_idx].as_ref().expect("way present");
        let walk_frame = build_frame(
            &FrameInput {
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
                    screens: &screens,
                    following: Some(Following {
                        way,
                        stop: 0,
                        since: 5.0,
                        came_from: None,
                    }),
                    ..Default::default()
                },
            },
            &measure,
        );
        assert!(
            walk_frame
                .hits
                .iter()
                .any(|h| matches!(h.target, Target::Screen(_))),
            "3D visual anchors must remain visible during Walkthroughs"
        );

        // 3. Quiz mode (visuals visible AND zero overlap with A/B/C/D badges).
        let quiz_focus = TabFocus::Quiz(QuizFocus {
            subject: Some(FocusTarget::Block(first_block)),
            choices: vec![
                QuizChoiceMark {
                    index: 0,
                    letter: 'A',
                    target: FocusTarget::Block(first_block),
                    visual: ChoiceVisual::Neutral,
                },
                QuizChoiceMark {
                    index: 1,
                    letter: 'B',
                    target: FocusTarget::Ground(0),
                    visual: ChoiceVisual::Neutral,
                },
            ],
            answered: false,
        });
        let quiz_frame = build_frame(
            &FrameInput {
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
                    screens: &screens,
                    tab_focus: Some(&quiz_focus),
                    ..Default::default()
                },
            },
            &measure,
        );
        let screen_hits: Vec<Bounds<f32>> = quiz_frame
            .hits
            .iter()
            .filter(|h| matches!(h.target, Target::Screen(_)))
            .map(|h| h.area)
            .collect();
        assert!(
            !screen_hits.is_empty(),
            "3D visual anchors must remain visible in Quiz mode"
        );
        let badge_boxes: Vec<Bounds<f32>> = quiz_frame
            .ops
            .iter()
            .filter(|op| matches!(op.what(), Thing::QuizBadge(_)))
            .filter_map(|op| op_bounds(op, &measure))
            .collect();
        for s_rect in &screen_hits {
            for b_rect in &badge_boxes {
                assert!(
                    !overlaps(s_rect, b_rect, 0.0),
                    "3D visual card must never overlap Quiz A/B/C/D badge"
                );
            }
        }

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn multi_output_stack_and_bidirectional_hover_and_fallback_binding() {
        let theme = ThemeTokens::static_noir();
        let colors = PartsColors::of(&theme);
        let measure = FontMeasure::new(&fonts_folder());
        let (dir, index, _store, picture) = webapp_fixture("stack-hover", "strips");
        let base = three_test_screens(&index);
        let shared_node = base[0].node;
        let shared_block = first_block_of(&picture.scene, shared_node).unwrap();

        // 1. Three outputs anchored to the exact same block group into one stack.
        let stacked = vec![
            LoadedScreen {
                id: 10,
                kind: ArtifactKind::Plot,
                caption: Some("latency trend".to_string()),
                ..base[0].clone()
            },
            LoadedScreen {
                id: 11,
                kind: ArtifactKind::Table,
                image: None,
                table: Some(TableSnapshot {
                    caption: Some("summary stats".to_string()),
                    headers: vec!["metric".into(), "p50".into(), "p99".into()],
                    rows: vec![
                        vec!["upload".into(), "42.1".into(), "118.4".into()],
                        vec!["scan".into(), "88.0".into(), "210.5".into()],
                    ],
                    total_rows: 2,
                    total_cols: 3,
                }),
                ..base[0].clone()
            },
            LoadedScreen {
                id: 12,
                kind: ArtifactKind::UiScreen,
                ..base[0].clone()
            },
        ];

        let frame = build_screen_frame(&picture, false, &stacked, 30.0, true, &colors, &measure);
        // Only ONE hit target for the stacked block (lead id = 10) with "1 of 3 · chart" badge.
        let screen_hits: Vec<Target> = frame
            .hits
            .iter()
            .filter(|h| matches!(h.target, Target::Screen(_)))
            .map(|h| h.target)
            .collect();
        assert_eq!(screen_hits, vec![Target::Screen(10)]);
        assert!(frame.ops.iter().any(|op| matches!(
            op,
            DrawOp::Text { text, what: Thing::Screen(10), .. } if text == "1 of 3 · chart"
        )));

        // Selecting the 2nd stack member switches the lead card to the native table ("2 of 3 · table")
        // AND highlights the connected 3D block with a FocusRing (bidirectional hover/selection).
        let sel_frame = build_frame(
            &FrameInput {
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
                    screens: &stacked,
                    selected: Some(Target::Screen(11)),
                    ..Default::default()
                },
            },
            &measure,
        );
        assert!(sel_frame.ops.iter().any(|op| matches!(
            op,
            DrawOp::Text { text, what: Thing::Screen(11), .. } if text == "2 of 3 · table"
        )));
        assert!(sel_frame.ops.iter().any(|op| matches!(
            op,
            DrawOp::Ring {
                what: Thing::FocusRing,
                ..
            }
        )));

        // Hovering the connected 3D block brightens & thickens the visual's leader line.
        let block_hover_frame = build_frame(
            &FrameInput {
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
                    screens: &stacked,
                    selected: Some(Target::Block(shared_block)),
                    ..Default::default()
                },
            },
            &measure,
        );
        assert!(
            block_hover_frame.ops.iter().any(|op| matches!(
                op,
                DrawOp::Line { width, what: Thing::Screen(10), .. } if *width >= 1.95
            )),
            "hovering/selecting connected block must brighten visual leader line"
        );

        // 2. Fallback binding: a visual targeting an unrendered node falls back to its slab's block.
        let slab_ref = und_core::layout_parts::SlabRef {
            ground: shared_block.ground,
            slab: shared_block.slab,
        };
        let fallback_visual = LoadedScreen {
            id: 99,
            node: usize::MAX, // not present directly in scene
            fallback_node: Some(picture.scene.slab(slab_ref).file),
            ..base[0].clone()
        };
        let fallback_list = [fallback_visual];
        let bound = active_screens(&picture.scene, &fallback_list);
        assert_eq!(bound.len(), 1);
        assert_eq!(bound[0].1.ground, shared_block.ground);
        assert_eq!(bound[0].1.slab, shared_block.slab);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn dense_eight_stacks_hierarchy_story_exclusion_and_zero_orbit_teleportation() {
        use crate::anim::button::ItemBeat;
        use crate::canvas::parts::{StoryFocus, TabFocus};
        use crate::canvas::stack::StackCamera;

        let theme = ThemeTokens::static_noir();
        let colors = PartsColors::of(&theme);
        let measure = FontMeasure::new(&fonts_folder());
        let room = (1424.0_f32, 838.0_f32);
        let (dir, index, _store, picture) = webapp_fixture("dense-8-stacks", "strips");

        // Gather 8 distinct blocks across the scene and attach 44 visual outputs
        // across those 8 stacks (mix of charts, native DataFrame tables, and UI screens).
        let mut target_blocks: Vec<(BlockRef, usize, String)> = Vec::new();
        for (g, ground) in picture.scene.grounds.iter().enumerate() {
            for (s, slab) in ground.slabs.iter().enumerate() {
                for (b, block) in slab.blocks.iter().enumerate() {
                    if let Some(node) = index.nodes().get(block.node) {
                        target_blocks.push((
                            BlockRef {
                                ground: g,
                                slab: s,
                                block: b,
                            },
                            block.node,
                            node.name.clone(),
                        ));
                    }
                }
            }
        }
        assert!(
            target_blocks.len() >= 8,
            "expected at least 8 blocks in webapp fixture, got {}",
            target_blocks.len()
        );
        target_blocks.truncate(8);

        let plot_img = test_screen_image([118, 178, 245]);
        let mut dense_screens: Vec<LoadedScreen> = Vec::new();
        let mut next_id = 1000i64;
        for (stack_i, &(_, node_idx, ref fn_name)) in target_blocks.iter().enumerate() {
            let count = 5 + (stack_i % 3); // 5..7 outputs per stack => 44 total outputs
            for item_i in 0..count {
                let is_table = (stack_i + item_i) % 2 == 1;
                dense_screens.push(LoadedScreen {
                    id: next_id,
                    node: node_idx,
                    fallback_node: Some(node_idx),
                    target_id: format!("dense_{stack_i}_{item_i}"),
                    file: "analysis.ipynb".to_string(),
                    start_line: Some(10),
                    end_line: Some(24),
                    function_name: fn_name.clone(),
                    place: format!("analysis.ipynb#cell-{}", stack_i * 4 + item_i + 1),
                    kind: if is_table {
                        ArtifactKind::Table
                    } else {
                        ArtifactKind::Plot
                    },
                    source: Source::NotebookOutput,
                    caption: Some(format!("visual stack {stack_i} output {item_i}")),
                    cell_ref: Some(format!("cell:{}:0", stack_i * 4 + item_i)),
                    label: None,
                    out_of_date: false,
                    image: (!is_table).then(|| plot_img.clone()),
                    table: is_table.then(|| TableSnapshot {
                        caption: Some(format!("table {stack_i}-{item_i}")),
                        headers: vec!["team".into(), "pts".into(), "win_pct".into()],
                        rows: vec![
                            vec!["LAL".into(), "118.2".into(), "0.64".into()],
                            vec!["BOS".into(), "121.4".into(), "0.72".into()],
                        ],
                        total_rows: 30,
                        total_cols: 3,
                    }),
                });
                next_id += 1;
            }
        }
        assert!(dense_screens.len() >= 40);

        let inspect_visual_rects = |frame: &crate::canvas::parts_frame::Frame| {
            let mut expanded: Vec<(i64, Bounds<f32>)> = Vec::new();
            let mut pins: Vec<(i64, Bounds<f32>)> = Vec::new();
            for op in &frame.ops {
                if let DrawOp::Rect {
                    bounds,
                    border: Some(_),
                    what: Thing::Screen(id),
                    ..
                } = op
                {
                    if bounds.size.height >= 50.0 {
                        // Ignore stacked back-card layers by keeping only the
                        // frontmost card per screen id.
                        if let Some(slot) = expanded.iter_mut().find(|(eid, _)| *eid == *id) {
                            slot.1 = *bounds;
                        } else {
                            expanded.push((*id, *bounds));
                        }
                    } else if (bounds.size.height - PIN_HEIGHT).abs() < 1.0 {
                        pins.push((*id, *bounds));
                    }
                }
            }
            (expanded, pins)
        };

        // 1. Map tab at rest: strictly <= 2 expanded (1 lead card), remaining
        //    stacks render as compact visual pins, zero card/pin/headline overlaps.
        let map_rest = build_frame(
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
                    screens: &dense_screens,
                    ..Default::default()
                },
            },
            &measure,
        );
        let (map_expanded, map_pins) = inspect_visual_rects(&map_rest);
        assert_eq!(
            map_expanded.len(),
            1,
            "Map at rest with 8 stacks must expand only 1 lead preview card, got {}",
            map_expanded.len()
        );
        assert!(
            map_pins.len() >= 5,
            "remaining stacks must render as compact 3D visual pins, got {}",
            map_pins.len()
        );
        let headline_boxes: Vec<Bounds<f32>> = map_rest
            .ops
            .iter()
            .filter(|op| matches!(op.what(), Thing::TopLine))
            .filter_map(|op| op_bounds(op, &measure))
            .collect();
        let all_map_rects: Vec<(i64, Bounds<f32>)> = map_expanded
            .iter()
            .chain(map_pins.iter())
            .copied()
            .collect();
        for (i, (id_a, a)) in all_map_rects.iter().enumerate() {
            for (id_b, b) in &all_map_rects[i + 1..] {
                assert!(
                    !overlaps(a, b, 0.0),
                    "Map visual {id_a} overlaps visual {id_b}: {a:?} vs {b:?}"
                );
            }
            for hb in &headline_boxes {
                assert!(
                    !overlaps(a, hb, 0.0),
                    "Map visual {id_a} overlaps top-left headline: {a:?} vs {hb:?}"
                );
            }
        }

        // 2. Hovering a compact pin smoothly expands its full preview card
        //    (partial reveal at ItemBeat.lit=0.35 -> full at lit=1.0), while
        //    keeping total expanded cards <= 2.
        let (pin_id, pin_rect) = map_pins[0];
        let pin_center = point(
            pin_rect.origin.x + pin_rect.size.width * 0.5,
            pin_rect.origin.y + pin_rect.size.height * 0.5,
        );
        let mid_items = [(
            Target::Screen(pin_id),
            ItemBeat {
                lit: 0.35,
                sink: 0.0,
                cannot_since: None,
            },
        )];
        let mid_reveal = build_frame(
            &FrameInput {
                scene: &picture.scene,
                words: &picture.words,
                camera: FIRST_CAMERA,
                colors: &colors,
                size: room,
                t: 30.0,
                reduce_motion: false,
                pointer: Some(pin_center),
                press: None,
                follow: [None; 3],
                mode: PartsMode {
                    screens: &dense_screens,
                    items: &mid_items,
                    ..Default::default()
                },
            },
            &measure,
        );
        let full_reveal = build_frame(
            &FrameInput {
                scene: &picture.scene,
                words: &picture.words,
                camera: FIRST_CAMERA,
                colors: &colors,
                size: room,
                t: 30.0,
                reduce_motion: true,
                pointer: Some(pin_center),
                press: None,
                follow: [None; 3],
                mode: PartsMode {
                    screens: &dense_screens,
                    ..Default::default()
                },
            },
            &measure,
        );
        let (mid_exp, _) = inspect_visual_rects(&mid_reveal);
        let (full_exp, _) = inspect_visual_rects(&full_reveal);
        assert!(mid_exp.len() <= MAX_EXPANDED_CARDS);
        assert!(full_exp.len() <= MAX_EXPANDED_CARDS);
        let mid_rect = mid_exp
            .iter()
            .find(|(id, _)| *id == pin_id)
            .expect("hovered pin must begin expanding at lit=0.35")
            .1;
        let full_rect = full_exp
            .iter()
            .find(|(id, _)| *id == pin_id)
            .expect("hovered pin must fully expand")
            .1;
        assert!(
            mid_rect.size.width < full_rect.size.width - 1.0,
            "mid-reveal width ({}) should scale up smoothly toward full width ({})",
            mid_rect.size.width,
            full_rect.size.width
        );

        // 3. Story tab (`TabFocus::Story`) across rotated orbit angles:
        //    - <= 2 expanded cards
        //    - ZERO overlap with the bottom 780x230 centered Story bar zone
        //    - ZERO card-on-card / card-on-pin / pin-on-pin overlap
        //    - ZERO card teleportation (> 60px jump per 5-degree orbit step)
        let story_focus = TabFocus::Story(StoryFocus {
            step: 2,
            blocks: vec![target_blocks[2].0],
            slabs: Vec::new(),
            grounds: vec![target_blocks[2].0.ground],
            bridges: Vec::new(),
            frame_targets: false,
            highlight_all_grounds: false,
        });
        let story_excl = story_exclusion_bounds(room);
        let mut prev_pos: HashMap<i64, Pt> = HashMap::new();
        for step in 0..72 {
            let camera = StackCamera {
                turn: FIRST_CAMERA.turn + step as f32 * 5.0,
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
                        screens: &dense_screens,
                        tab_focus: Some(&story_focus),
                        orbiting: true,
                        ..Default::default()
                    },
                },
                &measure,
            );
            let (expanded, pins) = inspect_visual_rects(&frame);
            assert!(
                expanded.len() <= MAX_EXPANDED_CARDS && !expanded.is_empty(),
                "orbit step {step}: expected 1..=2 expanded cards, got {}",
                expanded.len()
            );
            let all_rects: Vec<(i64, Bounds<f32>)> =
                expanded.iter().chain(pins.iter()).copied().collect();
            for (i, (id_a, a)) in all_rects.iter().enumerate() {
                assert!(
                    !overlaps(a, &story_excl, 0.0),
                    "orbit step {step}: visual {id_a} overlaps Story bar exclusion zone {story_excl:?}: {a:?}"
                );
                for (id_b, b) in &all_rects[i + 1..] {
                    assert!(
                        !overlaps(a, b, 0.0),
                        "orbit step {step}: visual {id_a} overlaps visual {id_b}"
                    );
                }
            }
            for &(id, rect) in &expanded {
                if let Some(prev) = prev_pos.get(&id) {
                    let jump = (rect.origin.x - prev.x).hypot(rect.origin.y - prev.y);
                    assert!(
                        jump <= 60.0,
                        "orbit step {step}: expanded card {id} teleported {jump:.1}px (> 60px) from {prev:?} to {:?}",
                        rect.origin
                    );
                }
                prev_pos.insert(id, rect.origin);
            }
        }

        // 4. Map tab orbit drag (5-degree steps across 360 degrees):
        //    ZERO teleportation (> 60px) and ZERO overlaps.
        let mut map_prev_pos: HashMap<i64, Pt> = HashMap::new();
        for step in 0..72 {
            let camera = StackCamera {
                turn: FIRST_CAMERA.turn + step as f32 * 5.0,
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
                        screens: &dense_screens,
                        orbiting: true,
                        ..Default::default()
                    },
                },
                &measure,
            );
            let (expanded, pins) = inspect_visual_rects(&frame);
            assert!(expanded.len() <= MAX_EXPANDED_CARDS && !expanded.is_empty());
            let all_rects: Vec<(i64, Bounds<f32>)> =
                expanded.iter().chain(pins.iter()).copied().collect();
            for (i, (id_a, a)) in all_rects.iter().enumerate() {
                for (id_b, b) in &all_rects[i + 1..] {
                    assert!(
                        !overlaps(a, b, 0.0),
                        "Map orbit step {step}: visual {id_a} overlaps visual {id_b}"
                    );
                }
            }
            for &(id, rect) in &expanded {
                if let Some(prev) = map_prev_pos.get(&id) {
                    let jump = (rect.origin.x - prev.x).hypot(rect.origin.y - prev.y);
                    assert!(
                        jump <= 60.0,
                        "Map orbit step {step}: expanded card {id} teleported {jump:.1}px (> 60px) from {prev:?} to {:?}",
                        rect.origin
                    );
                }
                map_prev_pos.insert(id, rect.origin);
            }
        }

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Headless visual inspection helper: writes SVGs of Track 4 3D scenes
    /// (notebook plots + native tables, stacked outputs, Story & Quiz
    /// multi-mode visibility) into `UND_TRACK4_OUT` for rasterization and inspection.
    #[test]
    #[ignore]
    fn render_track4_visual_check_svgs() {
        use crate::canvas::parts::{
            ChoiceVisual, FocusTarget, QuizChoiceMark, QuizFocus, StoryFocus, TabFocus,
        };

        let out_dir = PathBuf::from(
            std::env::var("UND_TRACK4_OUT").unwrap_or_else(|_| "/tmp/und-track4-check".to_string()),
        );
        std::fs::create_dir_all(&out_dir).unwrap();

        let fonts = fonts_folder();
        let measure = FontMeasure::new(&fonts);

        let save_svg = |svg: &str, name: &str| {
            std::fs::write(out_dir.join(name), svg).unwrap();
        };

        for (theme, suffix) in [
            (ThemeTokens::static_noir(), "dark"),
            (ThemeTokens::coastal_linen(), "light"),
        ] {
            let colors = PartsColors::of(&theme);

            // 1. Notebook-DS with auto-loaded Plot + native DataFrame Table.
            let (nb_dir, _nb_idx, _nb_store, _nb_shelf, nb_pic) =
                notebook_ds_fixture(&format!("png-{suffix}"));
            let nb_frame = build_frame(
                &FrameInput {
                    scene: &nb_pic.scene,
                    words: &nb_pic.words,
                    camera: FIRST_CAMERA,
                    colors: &colors,
                    size: (1424.0, 838.0),
                    t: 30.0,
                    reduce_motion: true,
                    pointer: None,
                    press: None,
                    follow: [None; 3],
                    mode: PartsMode {
                        screens: &nb_pic.screens,
                        ..Default::default()
                    },
                },
                &measure,
            );
            let svg = to_svg(&nb_frame.ops, 1424.0, 838.0, colors.canvas, &fonts);
            save_svg(&svg, &format!("01-notebook-3d-{suffix}.svg"));
            let _ = std::fs::remove_dir_all(&nb_dir);

            // 2. Webapp with multi-output stack + native DataFrame table + Quiz mode.
            let (wa_dir, wa_idx, _wa_store, wa_pic) =
                webapp_fixture(&format!("png-wa-{suffix}"), "strips");
            let mut screens = three_test_screens(&wa_idx);
            let first_block = first_block_of(&wa_pic.scene, screens[0].node).unwrap();
            screens.push(LoadedScreen {
                id: 99,
                kind: ArtifactKind::Table,
                image: None,
                caption: Some("scan throughput by region".to_string()),
                table: Some(TableSnapshot {
                    caption: Some("scan throughput by region".to_string()),
                    headers: vec!["region".into(), "scans".into(), "ms".into()],
                    rows: vec![
                        vec!["us-west".into(), "1,240".into(), "42.3".into()],
                        vec!["us-east".into(), "980".into(), "51.0".into()],
                        vec!["eu-west".into(), "715".into(), "63.8".into()],
                    ],
                    total_rows: 24,
                    total_cols: 3,
                }),
                ..screens[0].clone()
            });
            // Select the table so it displays on top of the stack ("2 of 2 · table").
            let stack_frame = build_frame(
                &FrameInput {
                    scene: &wa_pic.scene,
                    words: &wa_pic.words,
                    camera: FIRST_CAMERA,
                    colors: &colors,
                    size: (1424.0, 838.0),
                    t: 30.0,
                    reduce_motion: true,
                    pointer: None,
                    press: None,
                    follow: [None; 3],
                    mode: PartsMode {
                        screens: &screens,
                        selected: Some(Target::Screen(99)),
                        ..Default::default()
                    },
                },
                &measure,
            );
            let svg = to_svg(&stack_frame.ops, 1424.0, 838.0, colors.canvas, &fonts);
            save_svg(&svg, &format!("02-stack-table-hover-{suffix}.svg"));

            // 3. Quiz mode with visuals + A/B/C/D badges.
            let quiz_focus = TabFocus::Quiz(QuizFocus {
                subject: Some(FocusTarget::Block(first_block)),
                choices: vec![
                    QuizChoiceMark {
                        index: 0,
                        letter: 'A',
                        target: FocusTarget::Block(first_block),
                        visual: ChoiceVisual::Neutral,
                    },
                    QuizChoiceMark {
                        index: 1,
                        letter: 'B',
                        target: FocusTarget::Ground(0),
                        visual: ChoiceVisual::Neutral,
                    },
                ],
                answered: false,
            });
            let quiz_frame = build_frame(
                &FrameInput {
                    scene: &wa_pic.scene,
                    words: &wa_pic.words,
                    camera: FIRST_CAMERA,
                    colors: &colors,
                    size: (1424.0, 838.0),
                    t: 30.0,
                    reduce_motion: true,
                    pointer: None,
                    press: None,
                    follow: [None; 3],
                    mode: PartsMode {
                        screens: &screens,
                        tab_focus: Some(&quiz_focus),
                        ..Default::default()
                    },
                },
                &measure,
            );
            let svg = to_svg(&quiz_frame.ops, 1424.0, 838.0, colors.canvas, &fonts);
            save_svg(&svg, &format!("03-quiz-visuals-{suffix}.svg"));

            // 4. Story mode with chapter focus + emphasized visual.
            let story_focus = TabFocus::Story(StoryFocus {
                step: 1,
                blocks: vec![first_block],
                slabs: Vec::new(),
                grounds: vec![first_block.ground],
                bridges: Vec::new(),
                frame_targets: false,
                highlight_all_grounds: false,
            });
            let story_frame = build_frame(
                &FrameInput {
                    scene: &wa_pic.scene,
                    words: &wa_pic.words,
                    camera: FIRST_CAMERA,
                    colors: &colors,
                    size: (1424.0, 838.0),
                    t: 30.0,
                    reduce_motion: true,
                    pointer: None,
                    press: None,
                    follow: [None; 3],
                    mode: PartsMode {
                        screens: &screens,
                        tab_focus: Some(&story_focus),
                        ..Default::default()
                    },
                },
                &measure,
            );
            let svg = to_svg(&story_frame.ops, 1424.0, 838.0, colors.canvas, &fonts);
            save_svg(&svg, &format!("04-story-visuals-{suffix}.svg"));

            let _ = std::fs::remove_dir_all(&wa_dir);
        }
    }
}
