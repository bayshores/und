//! Decoded visual image wrapper, `LoadedScreen` metadata, shelf loading, and
//! scene-block binding.

use std::collections::HashMap;
use std::fmt;
use std::io::Cursor;
use std::path::Path;
use std::sync::Arc;

use gpui::RenderImage;
use image::{DynamicImage, ImageDecoder, ImageFormat, ImageReader, Limits, RgbaImage};
use und_core::layout_parts::{BlockRef, PartsScene};
use und_core::screens::{
    parse_cell_index, ArtifactKind, Screen, Shelf, Source, TableSnapshot, DECODE_LIMIT, FILE_LIMIT,
    PIXEL_LIMIT, SIDE_LIMIT,
};
use und_core::store::Store;
use und_core::view::GraphIndex;

/// Alpha threshold below which an image is treated as having transparency
/// (so dark-theme plots/diagrams receive a crisp paper matte).
const TRANSPARENCY_ALPHA_THRESHOLD: u8 = 250;

/// Converts an `RgbaImage` in place to BGRA order for GPUI 0.2.2 `RenderImage`,
/// returning `(has_transparency, cached_render_image)`.
fn bgra_render_image(mut rgba: RgbaImage) -> (bool, Arc<RenderImage>) {
    let mut has_transparency = false;
    // GPUI 0.2.2 RenderImage expects BGRA pixel order (see gpui::elements::img).
    for pixel in rgba.as_chunks_mut::<4>().0 {
        if pixel[3] < TRANSPARENCY_ALPHA_THRESHOLD {
            has_transparency = true;
        }
        pixel.swap(0, 2);
    }
    let render = Arc::new(RenderImage::new(vec![image::Frame::new(rgba)]));
    (has_transparency, render)
}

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
        let rgba = DynamicImage::from_decoder(decoder).ok()?.into_rgba8();
        let (has_transparency, render) = bgra_render_image(rgba);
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
    pub fn from_rgba(width: u32, height: u32, rgba: Vec<u8>) -> Option<Self> {
        let expected = (width as usize)
            .checked_mul(height as usize)?
            .checked_mul(4)?;
        if width == 0 || height == 0 || rgba.len() != expected {
            return None;
        }
        let rgba_img = RgbaImage::from_raw(width, height, rgba)?;
        let mut png = Vec::new();
        DynamicImage::ImageRgba8(rgba_img.clone())
            .write_to(&mut Cursor::new(&mut png), ImageFormat::Png)
            .ok()?;
        let (has_transparency, render) = bgra_render_image(rgba_img);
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
    /// Mono location string (e.g. `"src/main.tsx:3"` or `"analysis.ipynb#cell-4"`).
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
        let place = if let Some(cell_idx) = screen.cell_index() {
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
