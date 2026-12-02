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

use std::collections::HashMap;
use std::io::Cursor;
use std::path::{Path, PathBuf};

use anyhow::{anyhow, Context, Result};
use image::{DynamicImage, ImageDecoder, ImageFormat, ImageReader, Limits};

use crate::store::Store;
use crate::trust::{is_map_id, settings_folder, NotYours};
use crate::und_folder::{self, is_link, read_plain, write_bytes, NotRead, ReadFailed};

/// The largest image file taken, in bytes.
pub const FILE_LIMIT: u64 = 20 << 20;
/// The most pixels an image may have on a side.
pub const SIDE_LIMIT: u32 = 8000;
/// The most bytes the decoded image may take. 160 MiB holds 40 million
/// pixels with 4 bytes each, more than a full 6K screen.
pub const DECODE_LIMIT: u64 = 160 << 20;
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
pub struct NotAdded(pub String);

impl std::fmt::Display for NotAdded {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for NotAdded {}

fn refuse(sentence: String) -> anyhow::Error {
    NotAdded(sentence).into()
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
                "und keeps screenshots in your settings folder, and this program named none"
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
) -> Result<Screen> {
    let name = image
        .file_name()
        .map(|name| name.to_string_lossy().to_string())
        .unwrap_or_else(|| image.display().to_string());
    let (map, file, file_hash) = check_target(store, function)?;
    let bytes = match read_plain(image, FILE_LIMIT) {
        Ok(Some(bytes)) => bytes,
        Ok(None) => {
            return Err(refuse(format!(
                "{name} is not there, so und did not add it"
            )))
        }
        Err(ReadFailed::Refused(NotRead::Link)) => {
            return Err(refuse(format!(
                "{name} is a link, so und did not add it. add the file it points to"
            )))
        }
        Err(ReadFailed::Refused(NotRead::NotPlain)) => {
            return Err(refuse(format!(
                "{name} is not an ordinary file, so und did not add it"
            )))
        }
        Err(ReadFailed::Refused(NotRead::TooLarge)) => return Err(too_large(&name)),
        Err(ReadFailed::Other(error)) => return Err(error),
    };
    store_image(
        store, shelf, &bytes, &name, &map, function, &file, &file_hash, source,
    )
}

/// `add` for an image given as bytes (pasted, or sent by an agent).
pub fn add_bytes(
    store: &Store,
    shelf: &Shelf,
    bytes: &[u8],
    function: &str,
    source: Source,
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
    )
}

fn too_large(name: &str) -> anyhow::Error {
    refuse(format!(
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
        added_at: std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |time| time.as_millis() as i64),
        image: path,
    };
    screen.id = store.add_screen(&screen)?;
    Ok(screen)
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
        return Err(refuse(format!(
            "{name} is not a PNG, JPEG or WebP image, so und did not add it"
        )));
    };
    let unreadable = |error: image::ImageError| {
        refuse(format!(
            "und could not read the image in {name} ({error}), so it did not add it"
        ))
    };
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
    let image = if image.width() > STORED_WIDTH {
        let height = (u64::from(image.height()) * u64::from(STORED_WIDTH)
            / u64::from(image.width()))
        .max(1) as u32;
        image.resize_exact(STORED_WIDTH, height, image::imageops::FilterType::Triangle)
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
    let mut screens = Vec::new();
    for mut screen in store.screen_rows()? {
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
