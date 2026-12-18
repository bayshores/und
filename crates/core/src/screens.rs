//! Screenshots of the person's app, each pointing at the function behind
//! it, and marked out of date when that function's file changes.
//!
//! und never takes a screenshot. One comes from the person (a file they
//! pick, paste or drop), from an agent the person runs themselves, or
//! from an image file in the project that the person confirms. Every
//! image is untrusted input to a decoder, so:
//! - only PNG, JPEG and WebP are taken, known by their first bytes, at
//!   most 20 MB, read without following a link;
//! - the size in pixels is read from the header and checked before
//!   anything is decoded, and the decoder runs with the image library's
//!   own limits;
//! - an animated image gives its first frame;
//! - the image is saved again as a PNG at most 1600 px wide, which drops
//!   hidden data such as the place a photo was taken.
//!
//! The images live in the person's own settings folder, never in the
//! project: `<settings>/screens/<map id>/<content hash>.png`. The map's
//! `screens` table holds one row per screenshot. A map someone else made
//! shows none and takes none (`trust::NotYours`), and an image is only
//! ever looked up in the person's folder by its hash.
//!
//! Two copies of one project, copied with their `.und` folder, have the
//! same map id, so they share one folder of images: a screenshot added in
//! one copy has its image there for the other copy too, though only the
//! copy whose table has the row lists it. Images of a map that no longer
//! exists stay in the folder until a sweep removes them (not built yet).

mod candidates;
mod image;

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use anyhow::{anyhow, Context, Result};
use serde::{Deserialize, Serialize};

use crate::explain::strip_controls;
use crate::screen_sweep;
use crate::store::Store;
use crate::trust::{is_map_id, settings_folder};
use crate::und_folder::{self, is_link, read_plain, write_bytes, NotRead, ReadFailed};

pub use candidates::candidates;

/// The largest image file taken, in bytes.
pub const FILE_LIMIT: u64 = 20 << 20;
/// The most pixels an image may have on a side.
pub const SIDE_LIMIT: u32 = 8000;
/// The most pixels an image may have in all: a 6K screen (6016 by 3384)
/// has 20.4 million.
///
/// It bounds the memory that opening an image takes at its peak, which is
/// more than the finished picture. Measured once with a counting
/// allocator around `add_bytes` (a one-off program, release build, the
/// file's own bytes not counted), for the largest image of each kind und
/// takes (6000 by 4000 pixels, and 8000 by 3000 where it differs):
/// - PNG: 84 MB for RGB, 103 MB for RGBA, 178 MB for a 16-bit RGBA image
///   of 8000 by 2621 pixels (held back by `DECODE_LIMIT`)
/// - JPEG: 84 MB baseline, 72 MB progressive gray, 146 MB progressive
///   color, as the decoder keeps the coefficients of every pixel
/// - WebP: 111 MB lossy, 168 MB lossless, 288 MB animated, as the decoder
///   keeps a canvas and a frame (192 MB with five frames)
///
/// A 6016 by 3384 screenshot took 124 MB (progressive JPEG) to 244 MB
/// (animated WebP). Without this limit, 8000 by 6990 pixels took 338 MB
/// as a progressive JPEG and 503 MB as an animated WebP.
pub const PIXEL_LIMIT: u64 = 24_000_000;
/// The most bytes the decoded picture may take: 160 MiB. Only a 16-bit
/// image comes near it below `PIXEL_LIMIT`.
pub const DECODE_LIMIT: u64 = 160 << 20;
/// The most scans a JPEG may have (`jpeg_scans`). A progressive JPEG
/// from a camera or a browser has about 10.
pub const SCAN_LIMIT: usize = 100;
/// The widest image stored; a wider one is made smaller.
pub const STORED_WIDTH: u32 = 1600;
/// The most project image files `candidates` lists.
pub const CANDIDATE_LIMIT: usize = 20;

/// Maximum rows kept in a stored `TableSnapshot` preview (scrollable in lightbox).
pub const MAX_TABLE_ROWS: usize = 40;
/// Maximum columns kept in a stored `TableSnapshot` preview.
pub const MAX_TABLE_COLS: usize = 16;
/// Maximum characters per cell stored in a `TableSnapshot`.
pub const MAX_TABLE_CELL_CHARS: usize = 120;
/// Maximum characters of a visual caption (`Screen::caption`).
pub const CAPTION_LIMIT: usize = 140;

/// What kind of visual artifact a row represents.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ArtifactKind {
    #[default]
    UiScreen,
    Plot,
    Table,
    Diagram,
}

impl ArtifactKind {
    /// Visual artifact kinds that store an image file on the shelf (as opposed
    /// to `ArtifactKind::Table`, which stores a structured `TableSnapshot`).
    pub const IMAGE_KINDS: &'static [ArtifactKind] = &[
        ArtifactKind::UiScreen,
        ArtifactKind::Plot,
        ArtifactKind::Diagram,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            ArtifactKind::UiScreen => "ui_screen",
            ArtifactKind::Plot => "plot",
            ArtifactKind::Table => "table",
            ArtifactKind::Diagram => "diagram",
        }
    }

    pub fn is_image(self) -> bool {
        Self::IMAGE_KINDS.contains(&self)
    }

    pub fn from_name(text: &str) -> Option<ArtifactKind> {
        match text.trim().to_ascii_lowercase().as_str() {
            "ui_screen" | "screen" | "screenshot" => Some(ArtifactKind::UiScreen),
            "plot" | "chart" | "figure" => Some(ArtifactKind::Plot),
            "table" | "dataframe" => Some(ArtifactKind::Table),
            "diagram" => Some(ArtifactKind::Diagram),
            _ => None,
        }
    }

    /// Infers a sensible image `ArtifactKind` from a project image file path
    /// (files under `plots/`, `figures/`, or `charts/` become `Plot`, files
    /// under `diagrams/` become `Diagram`, everything else defaults to
    /// `UiScreen`).
    pub fn infer_from_path(path: &Path) -> ArtifactKind {
        let lower = path
            .to_string_lossy()
            .replace('\\', "/")
            .to_ascii_lowercase();
        let mut dirs = lower.split('/').rev().skip(1);
        if dirs
            .clone()
            .any(|seg| matches!(seg, "plots" | "figures" | "charts"))
        {
            ArtifactKind::Plot
        } else if dirs.any(|seg| seg == "diagrams") {
            ArtifactKind::Diagram
        } else {
            ArtifactKind::UiScreen
        }
    }
}

/// A compact, bounded snapshot of a tabular output (such as a pandas DataFrame
/// rendered as HTML or plain text in a Jupyter notebook), stored as JSON so
/// the UI can render crisp native table cards and scrollable lightbox views.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TableSnapshot {
    #[serde(default)]
    pub caption: Option<String>,
    pub headers: Vec<String>,
    pub rows: Vec<Vec<String>>,
    pub total_rows: usize,
    pub total_cols: usize,
}

impl TableSnapshot {
    /// Truncates columns, rows, and individual cell strings to safe storage bounds.
    pub fn bounded(mut self) -> Self {
        let trunc = |s: String| -> String {
            let clean = strip_controls(&s).replace(['\n', '\r', '\t'], " ");
            let trimmed = clean.trim();
            if trimmed.chars().count() > MAX_TABLE_CELL_CHARS {
                let mut out: String = trimmed.chars().take(MAX_TABLE_CELL_CHARS - 1).collect();
                out.push('…');
                out
            } else {
                trimmed.to_string()
            }
        };
        self.caption = self.caption.as_deref().and_then(caption);
        self.headers = self
            .headers
            .into_iter()
            .take(MAX_TABLE_COLS)
            .map(trunc)
            .collect();
        self.rows = self
            .rows
            .into_iter()
            .take(MAX_TABLE_ROWS)
            .map(|row| row.into_iter().take(MAX_TABLE_COLS).map(trunc).collect())
            .collect();
        self
    }

    pub fn to_json(&self) -> Result<String> {
        Ok(serde_json::to_string(self)?)
    }

    pub fn from_json(text: &str) -> Option<Self> {
        serde_json::from_str(text).ok()
    }
}

/// Where a visual artifact came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Source {
    /// The person picked, pasted or dropped it.
    Person,
    /// An agent the person runs gave it (command line, MCP).
    Agent,
    /// An image file in the project that the person confirmed.
    Project,
    /// Automatically extracted from a Jupyter notebook cell output during scan.
    NotebookOutput,
}

impl Source {
    pub fn as_str(self) -> &'static str {
        match self {
            Source::Person => "person",
            Source::Agent => "agent",
            Source::Project => "project",
            Source::NotebookOutput => "notebook_output",
        }
    }

    /// The stored name back; `None` for any other text.
    pub fn from_name(text: &str) -> Option<Source> {
        [
            Source::Person,
            Source::Agent,
            Source::Project,
            Source::NotebookOutput,
        ]
        .into_iter()
        .find(|source| source.as_str() == text)
    }
}

/// One visual artifact (UI screenshot, notebook plot, data table, or diagram)
/// anchored to a node on the map.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Screen {
    pub id: i64,
    /// The blake3 hash of the stored PNG, as hex: its name on disk.
    /// Empty for native table artifacts (`kind == ArtifactKind::Table`).
    pub image_hash: String,
    /// The id of the target node it points at (function, class, file, notebook section, ...).
    pub function: String,
    /// That target's file, and the file's hash when it was added.
    pub file: String,
    pub file_hash: String,
    pub source: Source,
    /// Who added it, as they named themselves (an agent's own name), for
    /// showing only: cleaned and short (`label`). It decides nothing.
    pub label: Option<String>,
    /// Milliseconds since 1970.
    pub added_at: i64,
    /// The stored PNG in the person's settings folder (`list`, `add`).
    /// Empty path for native table artifacts (`kind == ArtifactKind::Table`).
    pub image: PathBuf,
    /// What kind of visual artifact this is (default `ArtifactKind::UiScreen`).
    pub kind: ArtifactKind,
    /// Short human-readable title/caption (separate from `label` / agent name).
    pub caption: Option<String>,
    /// Optional notebook cell output reference, e.g. `"cell:12:0"`.
    pub cell_ref: Option<String>,
    /// Optional fallback file path if `function` is not directly visible in a scene.
    pub fallback_file: Option<String>,
    /// Optional serialized `TableSnapshot` JSON when `kind == ArtifactKind::Table`.
    pub table_json: Option<String>,
}

impl Screen {
    /// The target's file has another hash than when the artifact was
    /// added, or is gone. `hashes` is `Store::file_hashes`.
    pub fn is_out_of_date(&self, hashes: &HashMap<String, String>) -> bool {
        if self.file_hash.is_empty() {
            return false;
        }
        hashes.get(&self.file) != Some(&self.file_hash)
    }

    /// Parses the stored `TableSnapshot` when this artifact is a table.
    pub fn table(&self) -> Option<TableSnapshot> {
        self.table_json
            .as_deref()
            .and_then(TableSnapshot::from_json)
    }

    /// Best short human caption for this artifact, if present.
    pub fn display_caption(&self) -> Option<&str> {
        self.caption.as_deref().filter(|s| !s.is_empty())
    }

    /// Parses the 0-based notebook cell index from `self.cell_ref`
    /// (for example `"cell:12:0"` -> `Some(12)`).
    pub fn cell_index(&self) -> Option<usize> {
        parse_cell_index(self.cell_ref.as_deref())
    }
}

/// Parses the 0-based notebook cell index from a `cell_ref` such as `"cell:12:0"`.
pub fn parse_cell_index(cell_ref: Option<&str>) -> Option<usize> {
    let raw = cell_ref?.trim();
    let rest = raw.strip_prefix("cell:")?;
    let first = rest.split(':').next()?;
    first.parse::<usize>().ok()
}

/// Optional metadata when storing a visual artifact via `add_visual`,
/// `add_visual_bytes`, or `add_table_visual`.
#[derive(Debug, Clone, Copy, Default)]
pub struct AddVisualOptions<'a> {
    pub kind: ArtifactKind,
    pub source: Option<Source>,
    pub label: Option<&'a str>,
    pub caption: Option<&'a str>,
    pub cell_ref: Option<&'a str>,
    pub fallback_file: Option<&'a str>,
}

/// Input item for `sync_notebook_visuals`, produced during notebook extraction.
#[derive(Debug, Clone)]
pub enum NotebookVisualPayload {
    Image(Vec<u8>),
    Table(TableSnapshot),
}

/// One notebook cell output ready to sync into the local visual store.
#[derive(Debug, Clone)]
pub struct NotebookVisualInput {
    pub target_node: String,
    pub kind: ArtifactKind,
    pub caption: Option<String>,
    pub cell_ref: String,
    pub payload: NotebookVisualPayload,
}

/// Why a screenshot was not added, in one sentence for the person. Nothing
/// was written.
#[derive(Debug)]
pub struct NotAdded {
    pub sentence: String,
    /// The sentence says something about a file that may not be an image
    /// at all: that it is not there, not readable, a link, too large, or
    /// not a PNG, JPEG or WebP. A caller that takes paths from an agent
    /// says one sentence for all of these instead (`UNUSABLE_FILE`), so
    /// that adding a screenshot cannot be used to look around the disk.
    pub about_the_file: bool,
}

impl std::fmt::Display for NotAdded {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.sentence)
    }
}

/// One sentence for every refusal that is `about_the_file`, for a caller
/// that takes paths from an agent.
pub const UNUSABLE_FILE: &str = "und did not add the screenshot. it takes a PNG, JPEG or WebP image of at most 20 MB, saved as an ordinary file in the project or in the temp folder. save the screenshot there and give its path";

/// The most characters of a label (`Screen::label`).
pub const LABEL_LIMIT: usize = 40;

/// `given` as a label: no escape codes or line breaks, at most
/// `LABEL_LIMIT` characters. `None` when nothing is left.
pub fn label(given: &str) -> Option<String> {
    let clean = strip_controls(given).replace(['\n', '\r', '\t'], " ");
    let clean: String = clean.trim().chars().take(LABEL_LIMIT).collect();
    let clean = clean.trim_end().to_string();
    (!clean.is_empty()).then_some(clean)
}

/// `given` as a short human-readable visual caption: no escape codes or line
/// breaks, at most `CAPTION_LIMIT` characters.
pub fn caption(given: &str) -> Option<String> {
    let clean = strip_controls(given).replace(['\n', '\r', '\t'], " ");
    let collapsed = clean.split_whitespace().collect::<Vec<_>>().join(" ");
    let trimmed: String = collapsed.chars().take(CAPTION_LIMIT).collect();
    let trimmed = trimmed.trim_end().to_string();
    (!trimmed.is_empty()).then_some(trimmed)
}

/// Cleans an optional cell reference such as `"cell:12:0"`.
pub fn clean_cell_ref(given: &str) -> Option<String> {
    let clean = strip_controls(given).replace(['\n', '\r', '\t'], " ");
    let trimmed: String = clean.trim().chars().take(48).collect();
    (!trimmed.is_empty()).then_some(trimmed)
}

impl std::error::Error for NotAdded {}

/// The sentence is cleaned here, so that a file name or function id with
/// escape codes or line breaks in it cannot reach a terminal or a log.
pub(super) fn refuse(sentence: String) -> anyhow::Error {
    NotAdded {
        sentence: strip_controls(&sentence).replace('\n', " "),
        about_the_file: false,
    }
    .into()
}

/// `refuse` for a sentence that is `about_the_file`.
pub(super) fn refuse_file(sentence: String) -> anyhow::Error {
    NotAdded {
        sentence: strip_controls(&sentence).replace('\n', " "),
        about_the_file: true,
    }
    .into()
}

/// The folder that holds the screenshots: the person's settings folder,
/// or one a test or a library user names.
#[derive(Debug, Clone)]
pub struct Shelf {
    folder: PathBuf,
}

impl Shelf {
    /// The person's own settings folder (`trust::settings_folder`). An
    /// error when this program named none.
    pub fn person() -> Result<Shelf> {
        match settings_folder()? {
            Some(folder) => Ok(Shelf { folder }),
            None => Err(anyhow!(
                "und keeps screenshots in your settings folder, but this program could not find one"
            )),
        }
    }

    /// The screenshots kept in `folder`, which stands for the settings
    /// folder.
    pub fn at(folder: &Path) -> Shelf {
        Shelf {
            folder: folder.to_path_buf(),
        }
    }

    /// The settings folder this shelf stands for.
    pub fn folder(&self) -> &Path {
        &self.folder
    }

    /// The folder of one map's images. Neither it nor `screens` above it
    /// may be a link.
    fn map_folder(&self, map: &str) -> Result<PathBuf> {
        if !is_map_id(map) {
            return Err(anyhow!("the map has no id und wrote"));
        }
        let screens = self.folder.join("screens");
        let folder = screens.join(map);
        for dir in [&screens, &folder] {
            if is_link(dir) {
                return Err(anyhow!(
                    "{} is a link to another place, so und did not use it. delete it and add the screenshot again",
                    dir.display()
                ));
            }
        }
        Ok(folder)
    }

    fn image_path(&self, map: &str, hash: &str) -> Result<Option<PathBuf>> {
        if hash.len() != 64 || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Ok(None);
        }
        Ok(Some(self.map_folder(map)?.join(format!("{hash}.png"))))
    }
}

/// The id of the map in `store` when it is the person's own.
fn own_map(store: &Store) -> Result<String> {
    if !store.is_mine() {
        return Err(store.refusal());
    }
    store
        .meta("map_id")?
        .ok_or_else(|| anyhow!("the map has no id und wrote"))
}

/// Adds the image file `image` as a screenshot of `function` (any node id
/// on the map: function, class, file, notebook section, etc.). The file is
/// read without following a link.
pub fn add(
    store: &Store,
    shelf: &Shelf,
    image: &Path,
    function: &str,
    source: Source,
    label: Option<&str>,
) -> Result<Screen> {
    add_visual(
        store,
        shelf,
        image,
        function,
        AddVisualOptions {
            kind: ArtifactKind::UiScreen,
            source: Some(source),
            label,
            ..Default::default()
        },
    )
}

/// Adds an image file as a typed visual artifact anchored to `target` (any
/// node on the map).
pub fn add_visual(
    store: &Store,
    shelf: &Shelf,
    image: &Path,
    target: &str,
    opts: AddVisualOptions<'_>,
) -> Result<Screen> {
    check_image_kind(opts.kind)?;
    let name = image
        .file_name()
        .map(|name| name.to_string_lossy().to_string())
        .unwrap_or_else(|| image.display().to_string());
    let (map, file, file_hash) = check_target(store, target)?;
    let bytes = match read_plain(image, FILE_LIMIT) {
        Ok(Some(bytes)) => bytes,
        Ok(None) => {
            return Err(refuse_file(format!(
                "{name} is not there, so und did not add it"
            )))
        }
        Err(ReadFailed::Refused(NotRead::Link)) => {
            return Err(refuse_file(format!(
                "{name} is a link, so und did not add it. add the file it points to"
            )))
        }
        Err(ReadFailed::Refused(NotRead::NotPlain)) => {
            return Err(refuse_file(format!(
                "{name} is not an ordinary file, so und did not add it"
            )))
        }
        Err(ReadFailed::Refused(NotRead::TooLarge)) => return Err(self::image::too_large(&name)),
        Err(ReadFailed::Other(error)) => {
            return Err(refuse_file(format!(
                "und could not read {name} ({}), so it did not add it",
                error.root_cause()
            )))
        }
    };
    store_image(
        store, shelf, &bytes, &name, &map, target, &file, &file_hash, opts,
    )
}

/// `add` for an image given as bytes (pasted, or sent by an agent).
pub fn add_bytes(
    store: &Store,
    shelf: &Shelf,
    bytes: &[u8],
    function: &str,
    source: Source,
    label: Option<&str>,
) -> Result<Screen> {
    add_visual_bytes(
        store,
        shelf,
        bytes,
        function,
        AddVisualOptions {
            kind: ArtifactKind::UiScreen,
            source: Some(source),
            label,
            ..Default::default()
        },
    )
}

/// `add_visual` for an image given as raw bytes (PNG, JPEG, or WebP).
pub fn add_visual_bytes(
    store: &Store,
    shelf: &Shelf,
    bytes: &[u8],
    target: &str,
    opts: AddVisualOptions<'_>,
) -> Result<Screen> {
    check_image_kind(opts.kind)?;
    let (map, file, file_hash) = check_target(store, target)?;
    if bytes.len() as u64 > FILE_LIMIT {
        return Err(self::image::too_large("the image"));
    }
    store_image(
        store,
        shelf,
        bytes,
        "the image",
        &map,
        target,
        &file,
        &file_hash,
        opts,
    )
}

/// Stores a native tabular visual artifact (`ArtifactKind::Table`) anchored to
/// `target` without needing an image file on the shelf.
pub fn add_table_visual(
    store: &Store,
    target: &str,
    table: &TableSnapshot,
    opts: AddVisualOptions<'_>,
) -> Result<Screen> {
    let (_map, file, file_hash) = check_target(store, target)?;
    let mut screen = build_table_screen(
        target,
        &file,
        &file_hash,
        table,
        opts,
        screen_sweep::now_ms(),
    )?;
    screen.id = store.add_screen(&screen)?;
    Ok(screen)
}

fn build_table_screen(
    target: &str,
    file: &str,
    file_hash: &str,
    table: &TableSnapshot,
    opts: AddVisualOptions<'_>,
    added_at: i64,
) -> Result<Screen> {
    let bounded = table.clone().bounded();
    let table_json = bounded.to_json()?;
    let caption = opts
        .caption
        .and_then(self::caption)
        .or_else(|| bounded.caption.clone());
    let fallback_file = opts
        .fallback_file
        .map(str::to_string)
        .or_else(|| Some(file.to_string()));
    Ok(Screen {
        id: 0,
        image_hash: String::new(),
        function: target.to_string(),
        file: file.to_string(),
        file_hash: file_hash.to_string(),
        source: opts.source.unwrap_or(Source::NotebookOutput),
        label: opts.label.and_then(self::label),
        added_at,
        image: PathBuf::new(),
        kind: ArtifactKind::Table,
        caption,
        cell_ref: opts.cell_ref.and_then(clean_cell_ref),
        fallback_file,
        table_json: Some(table_json),
    })
}

/// Removes all automatically extracted `notebook_output` visuals for `file`
/// from `store` and deletes any shelf PNGs that are no longer referenced by
/// another visual row. Existing user- and agent-added visuals are preserved.
pub fn remove_notebook_visuals(store: &Store, shelf: &Shelf, file: &str) -> Result<usize> {
    let map = own_map(store)?;
    let (removed, orphaned) = store.delete_notebook_visuals_for_file(file)?;
    unlink_shelf_images(shelf, &map, &orphaned);
    Ok(removed)
}

/// Synchronizes automatically extracted notebook outputs (`Source::NotebookOutput`)
/// for `file` in a single atomic database transaction, deleting any shelf PNGs
/// orphaned by the replacement. Existing user/agent visuals are preserved
/// untouched. Invalid or oversized individual cell images are skipped cleanly so
/// a scan never fails because of one bad cell output.
pub fn sync_notebook_visuals(
    store: &Store,
    shelf: Option<&Shelf>,
    file: &str,
    file_hash: &str,
    artifacts: &[NotebookVisualInput],
) -> Result<usize> {
    if !store.is_mine() {
        return Ok(0);
    }
    if artifacts.is_empty() {
        if !store.has_notebook_visuals_for_file(file)? {
            return Ok(0);
        }
    } else if store.notebook_visuals_match_hash(file, file_hash)? {
        return Ok(0);
    }
    let map = own_map(store)?;
    let target_ids: Vec<&str> = artifacts
        .iter()
        .map(|item| item.target_node.as_str())
        .collect();
    let valid_targets = store.existing_attachable_nodes(&target_ids)?;
    let added_at = screen_sweep::now_ms();

    let mut prepared: Vec<Screen> = Vec::with_capacity(artifacts.len());
    for item in artifacts {
        let target = if valid_targets.contains(&item.target_node) {
            item.target_node.as_str()
        } else {
            file
        };
        let opts = AddVisualOptions {
            kind: item.kind,
            source: Some(Source::NotebookOutput),
            label: None,
            caption: item.caption.as_deref(),
            cell_ref: Some(item.cell_ref.as_str()),
            fallback_file: Some(file),
        };
        match &item.payload {
            NotebookVisualPayload::Image(bytes) => {
                let Some(shelf) = shelf else { continue };
                if bytes.len() as u64 > FILE_LIMIT || !item.kind.is_image() {
                    continue;
                }
                let (image_hash, path) =
                    match write_clean_png_to_shelf(shelf, &map, bytes, "notebook output") {
                        Ok(pair) => pair,
                        Err(err) if err.downcast_ref::<NotAdded>().is_some() => continue,
                        Err(err) => return Err(err),
                    };
                prepared.push(build_image_screen(
                    image_hash, path, target, file, file_hash, opts, added_at,
                ));
            }
            NotebookVisualPayload::Table(table) => {
                prepared.push(build_table_screen(
                    target, file, file_hash, table, opts, added_at,
                )?);
            }
        }
    }

    let orphaned = store.replace_notebook_visuals(file, &prepared)?;
    if let Some(shelf) = shelf {
        unlink_shelf_images(shelf, &map, &orphaned);
        if !prepared.is_empty() {
            screen_sweep::note_seen(shelf, &map, store.path(), added_at);
        }
    }
    Ok(prepared.len())
}

fn check_image_kind(kind: ArtifactKind) -> Result<()> {
    if !kind.is_image() {
        return Err(refuse(
            "table visuals hold structured data rather than an image file, so und did not add it. use `ui_screen`, `plot`, or `diagram` for an image".to_string(),
        ));
    }
    Ok(())
}

fn write_clean_png_to_shelf(
    shelf: &Shelf,
    map: &str,
    bytes: &[u8],
    name: &str,
) -> Result<(String, PathBuf)> {
    let png = self::image::clean_png(bytes, name)?;
    let image_hash = blake3::hash(&png).to_hex().to_string();
    let path = shelf
        .image_path(map, &image_hash)?
        .context("a hash und made itself")?;
    // Stored once: the name is the content's hash.
    let there = std::fs::symlink_metadata(&path).is_ok_and(|meta| meta.is_file());
    if !there {
        write_bytes(&path, &png)?;
    }
    Ok((image_hash, path))
}

fn build_image_screen(
    image_hash: String,
    image: PathBuf,
    function: &str,
    file: &str,
    file_hash: &str,
    opts: AddVisualOptions<'_>,
    added_at: i64,
) -> Screen {
    Screen {
        id: 0,
        image_hash,
        function: function.to_string(),
        file: file.to_string(),
        file_hash: file_hash.to_string(),
        source: opts.source.unwrap_or(Source::Person),
        label: opts.label.and_then(self::label),
        added_at,
        image,
        kind: opts.kind,
        caption: opts.caption.and_then(self::caption),
        cell_ref: opts.cell_ref.and_then(clean_cell_ref),
        fallback_file: opts
            .fallback_file
            .map(str::to_string)
            .or_else(|| Some(file.to_string())),
        table_json: None,
    }
}

fn unlink_shelf_images(shelf: &Shelf, map: &str, hashes: &[String]) {
    for hash in hashes {
        if hash.is_empty() {
            continue;
        }
        if let Ok(Some(path)) = shelf.image_path(map, hash) {
            let _ = und_folder::remove(&path);
        }
    }
}

/// The map's id, and the file of `target` with its hash now. Accepts any node
/// kind on the map (function, class, file, notebook section, dataset, etc.).
fn check_target(store: &Store, target: &str) -> Result<(String, String, String)> {
    let map = own_map(store)?;
    let Some((file, hash)) = store.node_file(target)? else {
        return Err(refuse(format!(
            "{target} is not a function on the map, so und did not add the screenshot. scan the project again or pick another function"
        )));
    };
    Ok((map, file, hash))
}

#[allow(clippy::too_many_arguments)]
fn store_image(
    store: &Store,
    shelf: &Shelf,
    bytes: &[u8],
    name: &str,
    map: &str,
    function: &str,
    file: &str,
    file_hash: &str,
    opts: AddVisualOptions<'_>,
) -> Result<Screen> {
    check_image_kind(opts.kind)?;
    let (image_hash, path) = write_clean_png_to_shelf(shelf, map, bytes, name)?;
    let mut screen = build_image_screen(
        image_hash,
        path,
        function,
        file,
        file_hash,
        opts,
        screen_sweep::now_ms(),
    );
    screen.id = store.add_screen(&screen)?;
    screen_sweep::note_seen(shelf, map, store.path(), screen.added_at);
    Ok(screen)
}

/// The visual artifacts of the map in `store`, oldest first, each with its
/// image in `shelf` (or its `table_json` when `kind == ArtifactKind::Table`).
/// None for a map someone else made, and an image row whose PNG is missing is
/// left out.
pub fn list(store: &Store, shelf: &Shelf) -> Result<Vec<Screen>> {
    if !store.is_mine() {
        return Ok(Vec::new());
    }
    let Some(map) = store.meta("map_id")? else {
        return Ok(Vec::new());
    };
    let rows = store.screen_rows()?;
    if !rows.is_empty() {
        screen_sweep::note_seen(shelf, &map, store.path(), screen_sweep::now_ms());
    }
    let mut screens = Vec::new();
    for mut screen in rows {
        if screen.kind == ArtifactKind::Table && screen.image_hash.is_empty() {
            if screen.table_json.is_some() {
                screens.push(screen);
            }
            continue;
        }
        let Some(path) = shelf.image_path(&map, &screen.image_hash)? else {
            continue;
        };
        if !std::fs::symlink_metadata(&path).is_ok_and(|meta| meta.is_file()) {
            continue;
        }
        screen.image = path;
        screens.push(screen);
    }
    Ok(screens)
}

/// Takes the screenshot `id` away; `false` when there was none. Its image
/// is deleted too when no other screenshot of the map shows it.
pub fn remove(store: &Store, shelf: &Shelf, id: i64) -> Result<bool> {
    let map = own_map(store)?;
    let rows = store.screen_rows()?;
    let Some(gone) = rows.iter().find(|screen| screen.id == id) else {
        return Ok(false);
    };
    let shared = !gone.image_hash.is_empty()
        && rows
            .iter()
            .any(|screen| screen.id != id && screen.image_hash == gone.image_hash);
    let image = if gone.image_hash.is_empty() {
        None
    } else {
        shelf.image_path(&map, &gone.image_hash)?
    };
    let removed = store.remove_screen(id)?;
    if let (false, Some(image)) = (shared, image) {
        // A link is deleted itself, never what it points at.
        und_folder::remove(&image)?;
    }
    Ok(removed)
}
