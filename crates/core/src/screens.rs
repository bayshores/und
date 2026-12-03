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

use std::collections::HashMap;
use std::io::Cursor;
use std::path::{Path, PathBuf};

use anyhow::{anyhow, Context, Result};
use image::{DynamicImage, ImageDecoder, ImageFormat, ImageReader, Limits};

use crate::explain::strip_controls;
use crate::screen_sweep;
use crate::store::Store;
use crate::trust::{is_map_id, settings_folder, NotYours};
use crate::und_folder::{self, is_link, read_plain, write_bytes, NotRead, ReadFailed};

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

/// Where a screenshot came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    /// The person picked, pasted or dropped it.
    Person,
    /// An agent the person runs gave it (command line, MCP).
    Agent,
    /// An image file in the project that the person confirmed.
    Project,
}

impl Source {
    pub fn as_str(self) -> &'static str {
        match self {
            Source::Person => "person",
            Source::Agent => "agent",
            Source::Project => "project",
        }
    }

    /// The stored name back; `None` for any other text.
    pub fn from_name(text: &str) -> Option<Source> {
        [Source::Person, Source::Agent, Source::Project]
            .into_iter()
            .find(|source| source.as_str() == text)
    }
}

/// One screenshot on the map.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Screen {
    pub id: i64,
    /// The blake3 hash of the stored PNG, as hex: its name on disk.
    pub image_hash: String,
    /// The id of the function or class it points at.
    pub function: String,
    /// That function's file, and the file's hash when it was added.
    pub file: String,
    pub file_hash: String,
    pub source: Source,
    /// Who added it, as they named themselves (an agent's own name), for
    /// showing only: cleaned and short (`label`). It decides nothing.
    pub label: Option<String>,
    /// Milliseconds since 1970.
    pub added_at: i64,
    /// The stored PNG in the person's settings folder (`list`, `add`).
    pub image: PathBuf,
}

impl Screen {
    /// The function's file has another hash than when the screenshot was
    /// added, or is gone. `hashes` is `Store::file_hashes`.
    pub fn is_out_of_date(&self, hashes: &HashMap<String, String>) -> bool {
        hashes.get(&self.file) != Some(&self.file_hash)
    }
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

impl std::error::Error for NotAdded {}

/// The sentence is cleaned here, so that a file name or function id with
/// escape codes or line breaks in it cannot reach a terminal or a log.
fn refuse(sentence: String) -> anyhow::Error {
    NotAdded {
        sentence: strip_controls(&sentence).replace('\n', " "),
        about_the_file: false,
    }
    .into()
}

/// `refuse` for a sentence that is `about_the_file`.
fn refuse_file(sentence: String) -> anyhow::Error {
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
        return Err(NotYours.into());
    }
    store
        .meta("map_id")?
        .ok_or_else(|| anyhow!("the map has no id und wrote"))
}

/// Adds the image file `image` as a screenshot of `function` (a function
/// or class id on the map). The file is read without following a link.
pub fn add(
    store: &Store,
    shelf: &Shelf,
    image: &Path,
    function: &str,
    source: Source,
    label: Option<&str>,
) -> Result<Screen> {
    let name = image
        .file_name()
        .map(|name| name.to_string_lossy().to_string())
        .unwrap_or_else(|| image.display().to_string());
    let (map, file, file_hash) = check_target(store, function)?;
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
        Err(ReadFailed::Refused(NotRead::TooLarge)) => return Err(too_large(&name)),
        Err(ReadFailed::Other(error)) => {
            return Err(refuse_file(format!(
                "und could not read {name} ({}), so it did not add it",
                error.root_cause()
            )))
        }
    };
    store_image(
        store, shelf, &bytes, &name, &map, function, &file, &file_hash, source, label,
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
    let (map, file, file_hash) = check_target(store, function)?;
    if bytes.len() as u64 > FILE_LIMIT {
        return Err(too_large("the image"));
    }
    store_image(
        store,
        shelf,
        bytes,
        "the image",
        &map,
        function,
        &file,
        &file_hash,
        source,
        label,
    )
}

fn too_large(name: &str) -> anyhow::Error {
    refuse_file(format!(
        "{name} is over {} MB, so und did not add it. use a smaller screenshot",
        FILE_LIMIT >> 20
    ))
}

/// The map's id, and the file of `function` with its hash now.
fn check_target(store: &Store, function: &str) -> Result<(String, String, String)> {
    let map = own_map(store)?;
    let Some((file, hash)) = store.function_file(function)? else {
        return Err(refuse(format!(
            "{function} is not a function on the map, so und did not add the screenshot. scan the project again or pick another function"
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
    source: Source,
    label: Option<&str>,
) -> Result<Screen> {
    let png = clean_png(bytes, name)?;
    let image_hash = blake3::hash(&png).to_hex().to_string();
    let path = shelf
        .image_path(map, &image_hash)?
        .context("a hash und made itself")?;
    // Stored once: the name is the content's hash.
    let there = std::fs::symlink_metadata(&path).is_ok_and(|meta| meta.is_file());
    if !there {
        write_bytes(&path, &png)?;
    }
    let mut screen = Screen {
        id: 0,
        image_hash,
        function: function.to_string(),
        file: file.to_string(),
        file_hash: file_hash.to_string(),
        source,
        label: label.and_then(self::label),
        added_at: std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |time| time.as_millis() as i64),
        image: path,
    };
    screen.id = store.add_screen(&screen)?;
    screen_sweep::note_seen(shelf, map, store.path(), screen.added_at);
    Ok(screen)
}

/// The number of scans (start-of-scan markers) in the JPEG `bytes`. Each
/// scan of a progressive JPEG makes the decoder walk the whole picture
/// again, so a small file with thousands of near-empty scans takes very
/// long to open. zune-jpeg stops a progressive file after 100 scans on its
/// own, but only once it has decoded them; this count is made before.
fn jpeg_scans(bytes: &[u8]) -> usize {
    let mut scans = 0;
    let mut at = 2;
    while at + 1 < bytes.len() {
        if bytes[at] != 0xFF {
            at += 1;
            continue;
        }
        let marker = bytes[at + 1];
        match marker {
            // Fill bytes, and markers without a length.
            0xFF => at += 1,
            0x00 | 0x01 | 0xD0..=0xD7 => at += 2,
            0xD9 => break,
            _ => {
                let Some(length) = bytes.get(at + 2..at + 4) else {
                    break;
                };
                at += 2 + usize::from(u16::from_be_bytes([length[0], length[1]]));
                if marker == 0xDA {
                    scans += 1;
                    // The coded data after a scan's header ends at the next
                    // marker that is not 0xFF00 or a restart marker.
                    while at + 1 < bytes.len()
                        && !(bytes[at] == 0xFF && !matches!(bytes[at + 1], 0x00 | 0xD0..=0xD7))
                    {
                        at += 1;
                    }
                }
            }
        }
    }
    scans
}

/// The format of `bytes` by its first bytes: PNG, JPEG or WebP only.
fn format_of(bytes: &[u8]) -> Option<ImageFormat> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some(ImageFormat::Png)
    } else if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some(ImageFormat::Jpeg)
    } else if bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        Some(ImageFormat::WebP)
    } else {
        None
    }
}

/// The image in `bytes` as a new PNG, at most `STORED_WIDTH` wide, with
/// nothing but its pixels. Every check happens before the pixels are
/// decoded.
fn clean_png(bytes: &[u8], name: &str) -> Result<Vec<u8>> {
    let Some(format) = format_of(bytes) else {
        return Err(refuse_file(format!(
            "{name} is not a PNG, JPEG or WebP image, so und did not add it"
        )));
    };
    let unreadable = |error: image::ImageError| {
        refuse_file(format!(
            "und could not read the image in {name} ({error}), so it did not add it"
        ))
    };
    if format == ImageFormat::Jpeg && jpeg_scans(bytes) > SCAN_LIMIT {
        return Err(refuse(format!(
            "{name} is a JPEG in more than {SCAN_LIMIT} parts, far more than a screenshot has, so und did not add it. save it again as a PNG"
        )));
    }
    // The decoder is chosen by the first bytes above, never guessed:
    // `with_guessed_format` and `image::load_from_memory` must not be used
    // here. The app's build of `image` also holds the GIF, TIFF, EXR, AVIF
    // and QOI decoders (GPUI turns them on), and a guess would hand an
    // untrusted file to them.
    // The header first, with no side limit, so the sentence can name the
    // size. Reading it allocates nothing that grows with the size.
    let mut reader = ImageReader::with_format(Cursor::new(bytes), format);
    let mut header_limits = Limits::no_limits();
    header_limits.max_alloc = Some(DECODE_LIMIT);
    reader.limits(header_limits);
    let mut decoder = match reader.into_decoder() {
        Ok(decoder) => decoder,
        Err(image::ImageError::Limits(_)) => return Err(too_many_pixels(name, None)),
        Err(error) => return Err(unreadable(error)),
    };
    let (width, height) = decoder.dimensions();
    if width > SIDE_LIMIT || height > SIDE_LIMIT {
        return Err(too_many_pixels(name, Some((width, height))));
    }
    if u64::from(width) * u64::from(height) > PIXEL_LIMIT {
        return Err(refuse(format!(
            "{name} is {width} by {height} pixels, more than the {} million und takes, so und did not add it. use a smaller screenshot",
            PIXEL_LIMIT / 1_000_000
        )));
    }
    if decoder.total_bytes() > DECODE_LIMIT {
        return Err(refuse(format!(
            "{name} would take more than {} MB to open, so und did not add it. use a smaller screenshot",
            DECODE_LIMIT >> 20
        )));
    }
    let mut limits = Limits::default();
    limits.max_image_width = Some(SIDE_LIMIT);
    limits.max_image_height = Some(SIDE_LIMIT);
    limits.max_alloc = Some(DECODE_LIMIT);
    if let Err(error) = decoder.set_limits(limits) {
        return Err(match error {
            image::ImageError::Limits(_) => too_many_pixels(name, None),
            error => unreadable(error),
        });
    }
    let image = match DynamicImage::from_decoder(decoder) {
        Ok(image) => image,
        Err(image::ImageError::Limits(_)) => return Err(too_many_pixels(name, None)),
        Err(error) => return Err(unreadable(error)),
    };
    // Made smaller first, then turned into RGBA, so the copy is small.
    // `thumbnail_exact` averages areas with whole numbers: it needs no
    // buffer of floats the size of the picture, as `resize` does.
    let image = if image.width() > STORED_WIDTH {
        let height = (u64::from(image.height()) * u64::from(STORED_WIDTH)
            / u64::from(image.width()))
        .max(1) as u32;
        image.thumbnail_exact(STORED_WIDTH, height)
    } else {
        image
    };
    let image = DynamicImage::ImageRgba8(image.into_rgba8());
    let mut png = Vec::new();
    image
        .write_to(&mut Cursor::new(&mut png), ImageFormat::Png)
        .context("und could not save the screenshot as a PNG")?;
    Ok(png)
}

fn too_many_pixels(name: &str, size: Option<(u32, u32)>) -> anyhow::Error {
    let size = match size {
        Some((width, height)) => format!("{width} by {height} pixels"),
        None => "too large".to_string(),
    };
    refuse(format!(
        "{name} is {size}, more than the {SIDE_LIMIT} und takes on a side, so und did not add it. use a smaller screenshot"
    ))
}

/// The screenshots of the map in `store`, oldest first, each with its
/// image in `shelf`. None for a map someone else made, and a row whose
/// image is missing is left out.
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
    let shared = rows
        .iter()
        .any(|screen| screen.id != id && screen.image_hash == gone.image_hash);
    let image = shelf.image_path(&map, &gone.image_hash)?;
    let removed = store.remove_screen(id)?;
    if let (false, Some(image)) = (shared, image) {
        // A link is deleted itself, never what it points at.
        und_folder::remove(&image)?;
    }
    Ok(removed)
}
