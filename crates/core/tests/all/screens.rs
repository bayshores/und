//! Screenshots taken in (`screens`): every image is untrusted, made small
//! and clean, kept in the person's settings folder (here a folder of the
//! test's own), and shown only for the person's own map.

use std::fs;
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use image::{DynamicImage, ImageFormat, Rgba, RgbaImage};
use rusqlite::Connection;
use und_core::screens::{self, NotAdded, Shelf, Source, CANDIDATE_LIMIT, FILE_LIMIT, STORED_WIDTH};
use und_core::store::Store;
use und_core::trust::NotYours;
use und_core::view::GraphIndex;
use und_core::{scan, ScanOptions};

const FUNCTION: &str = "src/api.ts#createScan";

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

/// A scanned copy of `fixtures/webapp`, a settings folder and a folder for
/// the images a test makes.
struct Project {
    work: PathBuf,
    root: PathBuf,
    shelf: Shelf,
    settings: PathBuf,
}

impl Project {
    fn new(test: &str) -> Project {
        let from = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/webapp");
        let work = crate::own_file::own_path(&format!("screens-{test}"));
        let _ = fs::remove_dir_all(&work);
        let root = work.join("project");
        copy_folder(&from, &root);
        fs::create_dir_all(work.join("images")).unwrap();
        let settings = work.join("settings");
        let project = Project {
            shelf: Shelf::at(&settings),
            settings,
            work,
            root,
        };
        project.scan();
        project
    }

    fn scan(&self) {
        scan(&ScanOptions {
            root: self.root.clone(),
            db_path: None,
            force: false,
        })
        .unwrap();
    }

    fn store(&self) -> Store {
        Store::open(&Store::default_path(&self.root)).unwrap()
    }

    /// Writes `bytes` as the image file `name` and adds it.
    fn add(&self, name: &str, bytes: &[u8]) -> anyhow::Result<screens::Screen> {
        let file = self.work.join("images").join(name);
        fs::write(&file, bytes).unwrap();
        screens::add(
            &self.store(),
            &self.shelf,
            &file,
            FUNCTION,
            Source::Person,
            None,
        )
    }

    fn refused(&self, name: &str, bytes: &[u8]) -> String {
        let error = self.add(name, bytes).unwrap_err();
        assert!(error.is::<NotAdded>(), "{error:#}");
        error.to_string()
    }

    /// The images stored for the map.
    fn stored(&self) -> Vec<PathBuf> {
        let Ok(maps) = fs::read_dir(self.settings.join("screens")) else {
            return Vec::new();
        };
        maps.flat_map(|map| fs::read_dir(map.unwrap().path()).unwrap())
            .map(|entry| entry.unwrap().path())
            .collect()
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.work);
    }
}

fn picture(width: u32, height: u32, color: [u8; 4]) -> DynamicImage {
    DynamicImage::ImageRgba8(RgbaImage::from_pixel(width, height, Rgba(color)))
}

fn encoded(image: &DynamicImage, format: ImageFormat) -> Vec<u8> {
    let image = match format {
        // JPEG has no alpha.
        ImageFormat::Jpeg => DynamicImage::ImageRgb8(image.to_rgb8()),
        _ => image.clone(),
    };
    let mut bytes = Vec::new();
    image
        .write_to(&mut Cursor::new(&mut bytes), format)
        .unwrap();
    bytes
}

const RED: [u8; 4] = [255, 0, 0, 255];
const BLUE: [u8; 4] = [0, 0, 255, 255];

fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &byte in bytes {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            crc = if crc & 1 == 1 {
                (crc >> 1) ^ 0xEDB8_8320
            } else {
                crc >> 1
            };
        }
    }
    !crc
}

fn png_chunk(kind: &[u8; 4], data: &[u8]) -> Vec<u8> {
    let mut chunk = (data.len() as u32).to_be_bytes().to_vec();
    chunk.extend_from_slice(kind);
    chunk.extend_from_slice(data);
    let mut summed = kind.to_vec();
    summed.extend_from_slice(data);
    chunk.extend_from_slice(&crc32(&summed).to_be_bytes());
    chunk
}

/// The chunks of a PNG file: (kind, data).
fn png_chunks(png: &[u8]) -> Vec<([u8; 4], Vec<u8>)> {
    let mut chunks = Vec::new();
    let mut at = 8;
    while at + 8 <= png.len() {
        let length = u32::from_be_bytes(png[at..at + 4].try_into().unwrap()) as usize;
        let kind: [u8; 4] = png[at + 4..at + 8].try_into().unwrap();
        chunks.push((kind, png[at + 8..at + 8 + length].to_vec()));
        at += 12 + length;
    }
    chunks
}

/// A PNG of a few bytes whose header says `width` by `height` pixels with
/// `bit_depth` bits per channel, RGBA. Its pixel data is not there.
fn png_claiming(width: u32, height: u32, bit_depth: u8) -> Vec<u8> {
    let mut header = width.to_be_bytes().to_vec();
    header.extend_from_slice(&height.to_be_bytes());
    header.extend_from_slice(&[bit_depth, 6, 0, 0, 0]);
    let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
    png.extend(png_chunk(b"IHDR", &header));
    png.extend(png_chunk(
        b"IDAT",
        &[0x78, 0x9C, 0x03, 0x00, 0x00, 0x00, 0x00, 0x01],
    ));
    png.extend(png_chunk(b"IEND", &[]));
    png
}

/// The color of the stored image's first pixel.
fn first_pixel(path: &Path) -> [u8; 4] {
    image::open(path).unwrap().to_rgba8().get_pixel(0, 0).0
}

#[test]
fn png_jpeg_and_webp_are_stored_once_small_and_clean() {
    let project = Project::new("formats");
    let wide = encoded(&picture(2000, 100, RED), ImageFormat::Png);
    let first = project.add("wide.png", &wide).unwrap();
    assert_eq!(first.function, FUNCTION);
    assert_eq!(first.file, "src/api.ts");
    assert!(
        first.image.starts_with(&project.settings),
        "{:?}",
        first.image
    );
    let stored = image::open(&first.image).unwrap();
    assert_eq!((stored.width(), stored.height()), (STORED_WIDTH, 80));
    assert!(fs::read(&first.image)
        .unwrap()
        .starts_with(b"\x89PNG\r\n\x1a\n"));

    // The same image again: one file, two rows.
    let again = project.add("again.png", &wide).unwrap();
    assert_eq!(again.image_hash, first.image_hash);
    assert_eq!(project.stored().len(), 1);

    // A JPEG with a location tag comes out without it.
    let mut jpeg = encoded(&picture(40, 30, BLUE), ImageFormat::Jpeg);
    let mut exif = b"Exif\0\0GPSLatitude 52.5200 GPSLongitude 13.4050".to_vec();
    let mut segment = vec![0xFF, 0xE1];
    segment.extend_from_slice(&((exif.len() + 2) as u16).to_be_bytes());
    segment.append(&mut exif);
    jpeg.splice(2..2, segment);
    let photo = project.add("photo.jpg", &jpeg).unwrap();
    let kept = fs::read(&photo.image).unwrap();
    assert!(!kept.windows(11).any(|w| w == b"GPSLatitude"));
    assert!(!kept.windows(4).any(|w| w == b"Exif"));
    let pixel = first_pixel(&photo.image);
    assert!(pixel[2] > 200 && pixel[0] < 50, "{pixel:?}");

    let webp = encoded(&picture(30, 20, RED), ImageFormat::WebP);
    let small = project.add("small.webp", &webp).unwrap();
    assert_eq!(first_pixel(&small.image), RED);

    let listed = screens::list(&project.store(), &project.shelf).unwrap();
    assert_eq!(listed.len(), 4);
    assert!(listed.iter().all(|screen| screen.source == Source::Person));
    assert_eq!(project.stored().len(), 3);
}

#[test]
fn what_is_not_a_small_png_jpeg_or_webp_is_refused_in_one_sentence() {
    let project = Project::new("refused");
    let svg = br#"<svg xmlns="http://www.w3.org/2000/svg"><rect width="9" height="9"/></svg>"#;
    assert_eq!(
        project.refused("logo.svg", svg),
        "logo.svg is not a PNG, JPEG or WebP image, so und did not add it"
    );
    assert_eq!(
        project.refused("notes.png", b"just some text, named like an image"),
        "notes.png is not a PNG, JPEG or WebP image, so und did not add it"
    );
    // Formats the app's build of `image` could decode, refused by their
    // first bytes all the same.
    for (name, bytes) in [
        ("moving.gif", &b"GIF89a\x04\x00\x04\x00\x80\x00\x00"[..]),
        ("scan.tif", &b"II*\x00\x08\x00\x00\x00"[..]),
        ("scan.tiff", &b"MM\x00*\x00\x00\x00\x08"[..]),
    ] {
        assert_eq!(
            project.refused(name, bytes),
            format!("{name} is not a PNG, JPEG or WebP image, so und did not add it")
        );
    }
    let mut huge = encoded(&picture(4, 4, RED), ImageFormat::Png);
    huge.resize(20 * 1024 * 1024 + 1, 0);
    assert_eq!(
        project.refused("huge.png", &huge),
        "huge.png is over 20 MB, so und did not add it. use a smaller screenshot"
    );
    assert_eq!(
        project.refused("tall.png", &png_claiming(10, 9000, 8)),
        "tall.png is 10 by 9000 pixels, more than the 8000 und takes on a side, so und did not add it. use a smaller screenshot"
    );
    let png = encoded(&picture(4, 4, RED), ImageFormat::Png);
    let file = project.work.join("images/ok.png");
    fs::write(&file, &png).unwrap();
    let error = screens::add(
        &project.store(),
        &project.shelf,
        &file,
        "src/api.ts#noSuchFunction",
        Source::Agent,
        None,
    )
    .unwrap_err();
    assert_eq!(
        error.to_string(),
        "src/api.ts#noSuchFunction is not a function on the map, so und did not add the screenshot. scan the project again or pick another function"
    );
    #[cfg(unix)]
    {
        let link = project.work.join("images/link.png");
        std::os::unix::fs::symlink(&file, &link).unwrap();
        let error = screens::add(
            &project.store(),
            &project.shelf,
            &link,
            FUNCTION,
            Source::Person,
            None,
        )
        .unwrap_err();
        assert_eq!(
            error.to_string(),
            "link.png is a link, so und did not add it. add the file it points to"
        );
    }
    assert!(project.stored().is_empty(), "nothing was written");
    assert!(screens::list(&project.store(), &project.shelf)
        .unwrap()
        .is_empty());
}

#[test]
fn a_header_that_claims_a_huge_image_is_refused_before_decoding() {
    let project = Project::new("bombs");
    // A few bytes that claim 100000 by 100000 pixels.
    let started = Instant::now();
    let said = project.refused("claims.png", &png_claiming(100_000, 100_000, 8));
    assert!(said.contains("100000 by 100000 pixels"), "{said}");
    // A few bytes that would unpack to 6001 by 4000 pixels, just over the
    // pixel limit.
    let said = project.refused("wide.png", &png_claiming(6001, 4000, 8));
    assert_eq!(
        said,
        "wide.png is 6001 by 4000 pixels, more than the 24 million und takes, so und did not add it. use a smaller screenshot"
    );
    // A few bytes that would unpack to 5000 by 4500 pixels of 8 bytes
    // each, 180 MB.
    let said = project.refused("unpacks.png", &png_claiming(5000, 4500, 16));
    assert_eq!(
        said,
        "unpacks.png would take more than 160 MB to open, so und did not add it. use a smaller screenshot"
    );
    // None was decoded: decoding 180 MB takes far longer.
    assert!(started.elapsed() < Duration::from_secs(5));
}

#[test]
fn an_animated_png_is_stored_as_its_first_frame() {
    let project = Project::new("apng");
    let red = encoded(&picture(8, 8, RED), ImageFormat::Png);
    let blue = encoded(&picture(8, 8, BLUE), ImageFormat::Png);
    let chunks = png_chunks(&red);
    let header = &chunks.iter().find(|(kind, _)| kind == b"IHDR").unwrap().1;
    let data = |png: &[u8]| -> Vec<u8> {
        png_chunks(png)
            .into_iter()
            .filter(|(kind, _)| kind == b"IDAT")
            .flat_map(|(_, data)| data)
            .collect()
    };
    let frame_control = |sequence: u32| {
        let mut fctl = sequence.to_be_bytes().to_vec();
        for value in [8u32, 8, 0, 0] {
            fctl.extend_from_slice(&value.to_be_bytes());
        }
        fctl.extend_from_slice(&[0, 1, 0, 10, 0, 0]);
        fctl
    };
    let mut apng = b"\x89PNG\r\n\x1a\n".to_vec();
    apng.extend(png_chunk(b"IHDR", header));
    apng.extend(png_chunk(b"acTL", &[0, 0, 0, 2, 0, 0, 0, 0]));
    apng.extend(png_chunk(b"fcTL", &frame_control(0)));
    apng.extend(png_chunk(b"IDAT", &data(&red)));
    apng.extend(png_chunk(b"fcTL", &frame_control(1)));
    let mut fdat = 2u32.to_be_bytes().to_vec();
    fdat.extend(data(&blue));
    apng.extend(png_chunk(b"fdAT", &fdat));
    apng.extend(png_chunk(b"IEND", &[]));

    let screen = project.add("moving.png", &apng).unwrap();
    assert_eq!(first_pixel(&screen.image), RED);
}

#[test]
fn an_animated_webp_is_stored_as_its_first_frame() {
    let project = Project::new("animated-webp");
    // The lossless bitstream of a one-frame WebP.
    let frame = |color: [u8; 4]| -> Vec<u8> {
        let webp = encoded(&picture(8, 8, color), ImageFormat::WebP);
        let mut at = 12;
        loop {
            let kind = &webp[at..at + 4];
            let length = u32::from_le_bytes(webp[at + 4..at + 8].try_into().unwrap()) as usize;
            if kind == b"VP8L" {
                let mut chunk = webp[at..at + 8 + length].to_vec();
                if length % 2 == 1 {
                    chunk.push(0);
                }
                return chunk;
            }
            at += 8 + length + length % 2;
        }
    };
    let chunk = |kind: &[u8; 4], data: &[u8]| {
        let mut chunk = kind.to_vec();
        chunk.extend_from_slice(&(data.len() as u32).to_le_bytes());
        chunk.extend_from_slice(data);
        if data.len() % 2 == 1 {
            chunk.push(0);
        }
        chunk
    };
    let three = |value: u32| value.to_le_bytes()[..3].to_vec();
    let mut vp8x = vec![0x02 | 0x10, 0, 0, 0];
    vp8x.extend(three(7));
    vp8x.extend(three(7));
    let mut body = b"WEBP".to_vec();
    body.extend(chunk(b"VP8X", &vp8x));
    body.extend(chunk(b"ANIM", &[0, 0, 0, 0, 0, 0]));
    for color in [RED, BLUE] {
        let mut anmf = Vec::new();
        for value in [0, 0, 7, 7, 100] {
            anmf.extend(three(value));
        }
        anmf.push(0);
        anmf.extend(frame(color));
        body.extend(chunk(b"ANMF", &anmf));
    }
    let mut webp = b"RIFF".to_vec();
    webp.extend_from_slice(&(body.len() as u32).to_le_bytes());
    webp.extend(body);

    let screen = project.add("moving.webp", &webp).unwrap();
    // Red, give or take the rounding of drawing the frame on its canvas.
    let pixel = first_pixel(&screen.image);
    assert!(pixel[0] > 240 && pixel[2] < 15, "{pixel:?}");
}

#[test]
fn a_map_from_someone_else_shows_and_takes_no_screenshots() {
    let project = Project::new("foreign");
    let png = encoded(&picture(4, 4, RED), ImageFormat::Png);
    project.add("mine.png", &png).unwrap();
    Connection::open(Store::default_path(&project.root))
        .unwrap()
        .execute(
            "UPDATE meta SET value = ?1 WHERE key = 'map_seal'",
            [&"ab".repeat(32)],
        )
        .unwrap();
    assert!(screens::list(&project.store(), &project.shelf)
        .unwrap()
        .is_empty());
    let error = project.add("theirs.png", &png).unwrap_err();
    assert!(error.is::<NotYours>(), "{error:#}");
}

#[test]
fn adopting_a_map_und_did_not_seal_drops_its_screenshots() {
    let project = Project::new("adopt");
    let png = encoded(&picture(4, 4, RED), ImageFormat::Png);
    project.add("shot.png", &png).unwrap();
    // As an older und left a map: no id and no seal.
    Connection::open(Store::default_path(&project.root))
        .unwrap()
        .execute("DELETE FROM meta WHERE key IN ('map_id', 'map_seal')", [])
        .unwrap();
    let store = project.store();
    assert!(store.is_mine());
    assert!(screens::list(&store, &project.shelf).unwrap().is_empty());
    let rows: i64 = Connection::open(Store::default_path(&project.root))
        .unwrap()
        .query_row("SELECT COUNT(*) FROM screens", [], |row| row.get(0))
        .unwrap();
    assert_eq!(rows, 0);
    assert!(store.take_dropped_words().unwrap(), "said once");
}

#[test]
fn a_row_whose_image_is_missing_is_left_out() {
    let project = Project::new("missing");
    let red = encoded(&picture(4, 4, RED), ImageFormat::Png);
    let blue = encoded(&picture(4, 4, BLUE), ImageFormat::Png);
    let gone = project.add("red.png", &red).unwrap();
    let kept = project.add("blue.png", &blue).unwrap();
    fs::remove_file(&gone.image).unwrap();
    let listed = screens::list(&project.store(), &project.shelf).unwrap();
    assert_eq!(listed, std::slice::from_ref(&kept));

    // Taken away: the row and its image.
    assert!(screens::remove(&project.store(), &project.shelf, kept.id).unwrap());
    assert!(!kept.image.exists());
    assert!(!screens::remove(&project.store(), &project.shelf, kept.id).unwrap());
}

#[test]
fn a_change_to_the_functions_file_marks_the_screenshot_out_of_date() {
    let project = Project::new("out-of-date");
    let png = encoded(&picture(4, 4, RED), ImageFormat::Png);
    project.add("shot.png", &png).unwrap();
    let hashes = || project.store().file_hashes().unwrap();
    let screen = screens::list(&project.store(), &project.shelf).unwrap()[0].clone();
    assert!(!screen.is_out_of_date(&hashes()));

    let api = project.root.join("src/api.ts");
    let text = fs::read_to_string(&api).unwrap();
    fs::write(&api, format!("{text}\n// changed\n")).unwrap();
    project.scan();
    assert!(screen.is_out_of_date(&hashes()));
}

#[test]
fn a_jpeg_in_too_many_scans_is_refused_before_decoding() {
    let project = Project::new("scan-bomb");
    let jpeg = encoded(&picture(64, 64, BLUE), ImageFormat::Jpeg);
    let scan = jpeg
        .windows(2)
        .position(|pair| pair == [0xFF, 0xDA])
        .unwrap();
    let end = jpeg.len() - 2;
    assert_eq!(&jpeg[end..], &[0xFF, 0xD9]);
    // The same scan again and again: a small file the decoder would walk
    // 5000 times.
    let mut bomb = jpeg[..scan].to_vec();
    for _ in 0..5000 {
        bomb.extend_from_slice(&jpeg[scan..end]);
    }
    bomb.extend_from_slice(&[0xFF, 0xD9]);
    let started = Instant::now();
    assert_eq!(
        project.refused("scans.jpg", &bomb),
        "scans.jpg is a JPEG in more than 100 parts, far more than a screenshot has, so und did not add it. save it again as a PNG"
    );
    assert!(started.elapsed() < Duration::from_secs(1));
    // One scan is fine.
    project.add("one.jpg", &jpeg).unwrap();
}

#[test]
fn a_full_6k_screenshot_is_taken() {
    let project = Project::new("6k");
    let gray =
        DynamicImage::ImageLuma8(image::GrayImage::from_pixel(6016, 3384, image::Luma([90])));
    let screen = project
        .add("6k.png", &encoded(&gray, ImageFormat::Png))
        .unwrap();
    let stored = image::open(&screen.image).unwrap();
    assert_eq!((stored.width(), stored.height()), (STORED_WIDTH, 900));
}

#[test]
fn escape_codes_in_a_name_do_not_reach_the_sentence() {
    let project = Project::new("escapes");
    let png = encoded(&picture(4, 4, RED), ImageFormat::Png);
    let file = project.work.join("images/ok.png");
    fs::write(&file, &png).unwrap();
    let function = "src/api.ts#\u{1b}]0;owned\u{7}evil\u{1b}[31m\nnext";
    let error = screens::add(
        &project.store(),
        &project.shelf,
        &file,
        function,
        Source::Agent,
        None,
    )
    .unwrap_err()
    .to_string();
    assert!(
        !error.contains('\u{1b}') && !error.contains('\n'),
        "{error:?}"
    );
    assert!(error.starts_with("src/api.ts#evil"), "{error:?}");
    #[cfg(unix)]
    {
        let said = project.refused("bad\u{1b}[2J\nname.svg", b"<svg/>");
        assert!(!said.contains('\u{1b}') && !said.contains('\n'), "{said:?}");
    }
}

#[test]
fn an_agents_name_is_kept_only_as_a_short_clean_label() {
    assert_eq!(
        screens::label("claude-code\u{1b}[31m\nnext").as_deref(),
        Some("claude-code next")
    );
    assert_eq!(
        screens::label(&"x".repeat(500)).unwrap().len(),
        screens::LABEL_LIMIT
    );
    assert_eq!(screens::label(" \u{1b}[2J "), None);
}

#[test]
fn refusals_about_the_file_are_marked_so_an_agent_hears_one_sentence() {
    let project = Project::new("about-file");
    let marked = |error: anyhow::Error| error.downcast_ref::<NotAdded>().unwrap().about_the_file;
    let file = project.work.join("images/notes.png");
    fs::write(&file, "text").unwrap();
    let add = |path: &Path, function: &str| {
        screens::add(
            &project.store(),
            &project.shelf,
            path,
            function,
            Source::Agent,
            None,
        )
    };
    assert!(marked(add(&file, FUNCTION).unwrap_err()));
    assert!(marked(
        add(&project.work.join("images/gone.png"), FUNCTION).unwrap_err()
    ));
    assert!(marked(
        add(&project.work.join("images"), FUNCTION).unwrap_err()
    ));
    let wrong = add(&file, "src/api.ts#nothing").unwrap_err();
    assert!(!marked(wrong));
    let tall = project.work.join("images/tall.png");
    fs::write(&tall, png_claiming(10, 9000, 8)).unwrap();
    assert!(
        !marked(add(&tall, FUNCTION).unwrap_err()),
        "an image may say its size"
    );
}

#[test]
fn a_screens_table_from_before_the_label_gets_one() {
    let project = Project::new("old-table");
    Connection::open(Store::default_path(&project.root))
        .unwrap()
        .execute("ALTER TABLE screens DROP COLUMN label", [])
        .unwrap();
    let png = encoded(&picture(4, 4, RED), ImageFormat::Png);
    let file = project.work.join("images/shot.png");
    fs::write(&file, &png).unwrap();
    let screen = screens::add(
        &project.store(),
        &project.shelf,
        &file,
        FUNCTION,
        Source::Agent,
        Some("codex"),
    )
    .unwrap();
    assert_eq!(screen.label.as_deref(), Some("codex"));
    let listed = screens::list(&project.store(), &project.shelf).unwrap();
    assert_eq!(listed[0].label.as_deref(), Some("codex"));
}

fn rel_paths(root: &Path, paths: &[PathBuf]) -> Vec<String> {
    paths
        .iter()
        .map(|p| {
            p.strip_prefix(root)
                .unwrap()
                .components()
                .map(|c| c.as_os_str().to_string_lossy())
                .collect::<Vec<_>>()
                .join("/")
        })
        .collect()
}

fn write_file(root: &Path, rel: &str, bytes: &[u8]) {
    let path = root.join(rel);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    fs::write(path, bytes).unwrap();
}

#[test]
fn candidates_finds_docs_screenshot_and_readme_images_and_skips_ignored_decoys() {
    let project = Project::new("candidates-basic");
    let png = encoded(&picture(4, 4, RED), ImageFormat::Png);
    let jpg = encoded(&picture(4, 4, BLUE), ImageFormat::Jpeg);
    let webp = encoded(&picture(4, 4, RED), ImageFormat::WebP);

    write_file(&project.root, ".gitignore", b"ignored_dir/\n*.ignore.png\n");
    write_file(&project.root, "docs/screenshot.png", &png);
    write_file(&project.root, "assets/overview.webp", &webp);
    write_file(&project.root, "assets/home.JPG", &jpg);
    write_file(&project.root, "assets/ref-demo.jpeg", &jpg);
    write_file(&project.root, "assets/my app.png", &png);
    write_file(&project.root, "assets/unlinked-icon.png", &png);
    write_file(&project.root, "misc/code-block-only.png", &png);
    write_file(&project.root, "misc/commented-out.png", &png);

    // Decoys in ignored or hidden folders.
    write_file(&project.root, "node_modules/x/screen.png", &png);
    write_file(&project.root, "target/screenshot.png", &png);
    write_file(&project.root, ".hidden/screenshot.png", &png);
    write_file(&project.root, ".screen.png", &png);
    write_file(&project.root, "ignored_dir/screenshot.png", &png);
    write_file(&project.root, "docs/draft-screen.ignore.png", &png);

    write_file(
        &project.root,
        "README.md",
        b"# Demo\n\
          ![Overview](assets/overview.webp)\n\
          <img width=\"600\" src=\"./assets/home.JPG?raw=true#gh-dark-mode-only\" />\n\
          ![Ref demo][demo]\n\
          ![Spaces](assets/my%20app.png)\n\
          ![Ignored](node_modules/x/screen.png)\n\
          ![Gitignored](ignored_dir/screenshot.png)\n\
          <!-- ![Commented](misc/commented-out.png) -->\n\
          ```md\n\
          ![In code](misc/code-block-only.png)\n\
          ```\n\
          \n\
          [demo]: assets/ref-demo.jpeg\n",
    );

    project.scan();
    let index = GraphIndex::new(project.store().load_graph().unwrap());
    let found = screens::candidates(&project.root, &index);
    assert_eq!(
        rel_paths(&project.root, &found),
        vec![
            "assets/home.JPG",
            "assets/my app.png",
            "assets/overview.webp",
            "assets/ref-demo.jpeg",
            "docs/screenshot.png",
        ]
    );
}

#[test]
fn candidates_skips_svg_links_and_files_over_20_mb() {
    let project = Project::new("candidates-limits");
    let png = encoded(&picture(4, 4, RED), ImageFormat::Png);

    write_file(&project.root, "docs/ok-screenshot.png", &png);
    write_file(&project.root, "docs/screenshot.svg", b"<svg/>");
    write_file(&project.root, "assets/diagram.svg", b"<svg/>");
    write_file(&project.root, "docs/screen.gif", b"GIF89a");

    // Sparse file exactly at FILE_LIMIT (allowed) and one byte over (skipped).
    let at_limit = project.root.join("docs/at-limit-screen.png");
    fs::create_dir_all(at_limit.parent().unwrap()).unwrap();
    fs::File::create(&at_limit)
        .unwrap()
        .set_len(FILE_LIMIT)
        .unwrap();

    let over_limit = project.root.join("docs/over-limit-screen.png");
    fs::File::create(&over_limit)
        .unwrap()
        .set_len(FILE_LIMIT + 1)
        .unwrap();

    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;
        let outside = project.work.join("images/real.png");
        fs::write(&outside, &png).unwrap();
        symlink(&outside, project.root.join("docs/link-screenshot.png")).unwrap();

        let outside_dir = project.work.join("images/linked-dir");
        fs::create_dir_all(&outside_dir).unwrap();
        fs::write(outside_dir.join("screenshot.png"), &png).unwrap();
        symlink(&outside_dir, project.root.join("docs/linked-dir")).unwrap();
    }

    write_file(
        &project.root,
        "README.md",
        b"![SVG](assets/diagram.svg)\n\
          ![Link](docs/link-screenshot.png)\n\
          ![Huge](docs/over-limit-screen.png)\n",
    );

    project.scan();
    let index = GraphIndex::new(project.store().load_graph().unwrap());
    let found = screens::candidates(&project.root, &index);
    assert_eq!(
        rel_paths(&project.root, &found),
        vec!["docs/at-limit-screen.png", "docs/ok-screenshot.png"]
    );
}

#[cfg(unix)]
#[test]
fn candidates_does_not_follow_a_symlinked_readme() {
    use std::os::unix::fs::symlink;

    let project = Project::new("candidates-link-readme");
    let png = encoded(&picture(4, 4, RED), ImageFormat::Png);
    write_file(&project.root, "misc/hero.png", &png);

    let outside_readme = project.work.join("outside-readme.md");
    fs::write(&outside_readme, "![Hero](misc/hero.png)\n").unwrap();
    let readme_path = project.root.join("README.md");
    let _ = fs::remove_file(&readme_path);
    symlink(&outside_readme, &readme_path).unwrap();

    let index = GraphIndex::new(project.store().load_graph().unwrap());
    let found = screens::candidates(&project.root, &index);
    assert!(found.is_empty(), "{found:?}");
}

#[test]
fn candidates_ignores_readme_traversal_and_external_urls() {
    let project = Project::new("candidates-traversal");
    let png = encoded(&picture(4, 4, RED), ImageFormat::Png);
    fs::write(project.work.join("outside-screen.png"), &png).unwrap();
    write_file(&project.root, "docs/inside.png", &png);

    write_file(
        &project.root,
        "README.md",
        b"![Up](../outside-screen.png)\n\
          ![Deep](docs/../../outside-screen.png)\n\
          ![Encoded](docs/%2e%2e/%2e%2e/outside-screen.png)\n\
          ![Abs](/etc/passwd.png)\n\
          ![Web](https://example.com/screen.png)\n\
          ![Proto](//host/share/screen.png)\n\
          ![Good](docs/sub/../inside.png)\n",
    );

    let index = GraphIndex::new(project.store().load_graph().unwrap());
    let found = screens::candidates(&project.root, &index);
    assert_eq!(rel_paths(&project.root, &found), vec!["docs/inside.png"]);
}

#[test]
fn candidates_lists_fake_bytes_without_opening_and_add_refuses_on_confirm() {
    let project = Project::new("candidates-no-open");
    write_file(
        &project.root,
        "docs/fake-screenshot.png",
        b"not really a png at all",
    );
    write_file(
        &project.root,
        "assets/fake-readme.webp",
        b"also not a real webp",
    );
    write_file(
        &project.root,
        "README.md",
        b"![Fake](assets/fake-readme.webp)\n",
    );

    let index = GraphIndex::new(project.store().load_graph().unwrap());
    let found = screens::candidates(&project.root, &index);
    assert_eq!(
        rel_paths(&project.root, &found),
        vec!["assets/fake-readme.webp", "docs/fake-screenshot.png"]
    );

    // Refused only when the person confirms it and passes it to `add`.
    let store = project.store();
    for candidate in &found {
        let error = screens::add(
            &store,
            &project.shelf,
            candidate,
            FUNCTION,
            Source::Project,
            None,
        )
        .unwrap_err();
        assert!(error.is::<NotAdded>(), "{error:#}");
        assert!(
            error
                .to_string()
                .contains("is not a PNG, JPEG or WebP image"),
            "{error}"
        );
    }
}

#[test]
fn candidates_deduplicates_orders_deterministically_and_caps_at_20() {
    let project = Project::new("candidates-cap");
    let png = encoded(&picture(4, 4, RED), ImageFormat::Png);

    for i in 1..=25 {
        write_file(&project.root, &format!("docs/screen-{i:02}.png"), &png);
    }
    write_file(&project.root, "zz/hero.png", &png);
    // `docs/screen-01.png` matches both README and path; must appear once.
    write_file(
        &project.root,
        "README.md",
        b"![Hero](zz/hero.png)\n![First](docs/screen-01.png)\n![Dup](zz/hero.png)\n",
    );

    let index = GraphIndex::new(project.store().load_graph().unwrap());
    let first = screens::candidates(&project.root, &index);
    let second = screens::candidates(&project.root, &index);
    assert_eq!(first, second);
    assert_eq!(first.len(), CANDIDATE_LIMIT);

    let mut expected = vec!["docs/screen-01.png".to_string(), "zz/hero.png".to_string()];
    for i in 2..=19 {
        expected.push(format!("docs/screen-{i:02}.png"));
    }
    assert_eq!(rel_paths(&project.root, &first), expected);
}

#[test]
fn candidates_discovers_plots_figures_docs_assets_and_nested_readmes() {
    let project = Project::new("candidates-expanded");
    let png = encoded(&picture(4, 4, BLUE), ImageFormat::Png);

    write_file(&project.root, "plots/revenue.png", &png);
    write_file(&project.root, "figures/distribution.png", &png);
    write_file(&project.root, "docs/architecture.png", &png);
    write_file(&project.root, "assets/dashboard.png", &png);
    write_file(&project.root, "assets/app-icon.png", &png); // filtered icon noise
    write_file(&project.root, "sub/local/diagram.png", &png);
    write_file(
        &project.root,
        "sub/README.md",
        b"# Submodule\n![Diagram](local/diagram.png)\n",
    );

    let index = GraphIndex::new(project.store().load_graph().unwrap());
    let found = screens::candidates(&project.root, &index);
    assert_eq!(
        rel_paths(&project.root, &found),
        vec![
            "sub/local/diagram.png",
            "figures/distribution.png",
            "plots/revenue.png",
            "assets/dashboard.png",
            "docs/architecture.png",
        ]
    );
}

#[test]
fn visual_artifacts_support_file_targets_captions_tables_and_v1_migration() {
    let project = Project::new("visual-artifacts-v2");
    let png = encoded(&picture(8, 6, RED), ImageFormat::Png);
    let shot = project.work.join("images/diagram.png");
    fs::write(&shot, &png).unwrap();

    // Target a File node directly (not only Function/Class) with kind + caption.
    let added = screens::add_visual(
        &project.store(),
        &project.shelf,
        &shot,
        "src/api.ts",
        screens::AddVisualOptions {
            kind: screens::ArtifactKind::Diagram,
            source: Some(Source::Agent),
            label: Some("claude-code"),
            caption: Some("API data flow"),
            cell_ref: None,
            fallback_file: Some("src/api.ts"),
        },
    )
    .expect("add visual for file target");
    assert_eq!(added.kind, screens::ArtifactKind::Diagram);
    assert_eq!(added.caption.as_deref(), Some("API data flow"));
    assert_eq!(added.label.as_deref(), Some("claude-code"));

    // Store a native TableSnapshot artifact with no PNG file on the shelf.
    let table = screens::TableSnapshot {
        caption: Some("Summary metrics".to_string()),
        headers: vec!["Region".to_string(), "Revenue".to_string()],
        rows: vec![
            vec!["North".to_string(), "432.5".to_string()],
            vec!["South".to_string(), "655.0".to_string()],
        ],
        total_rows: 2,
        total_cols: 2,
    };
    let table_art = screens::add_table_visual(
        &project.store(),
        "src/api.ts#createScan",
        &table,
        screens::AddVisualOptions {
            kind: screens::ArtifactKind::Table,
            source: Some(Source::NotebookOutput),
            caption: Some("Summary metrics"),
            cell_ref: Some("cell:3:0"),
            ..Default::default()
        },
    )
    .expect("add table visual");
    assert_eq!(table_art.kind, screens::ArtifactKind::Table);
    assert!(table_art.image_hash.is_empty());
    assert_eq!(table_art.cell_ref.as_deref(), Some("cell:3:0"));
    assert_eq!(table_art.table().as_ref(), Some(&table));

    let listed = screens::list(&project.store(), &project.shelf).unwrap();
    assert_eq!(listed.len(), 2);
    assert_eq!(listed[0].kind, screens::ArtifactKind::Diagram);
    assert_eq!(listed[1].kind, screens::ArtifactKind::Table);
    assert_eq!(listed[1].table().as_ref(), Some(&table));
    assert_eq!(listed[1].cell_index(), Some(3));
}

#[test]
fn add_visual_rejects_table_kind_for_images() {
    let project = Project::new("reject-table-image");
    let png = encoded(&picture(8, 6, RED), ImageFormat::Png);
    let shot = project.work.join("images/table.png");
    fs::write(&shot, &png).unwrap();

    let err = screens::add_visual(
        &project.store(),
        &project.shelf,
        &shot,
        "src/api.ts",
        screens::AddVisualOptions {
            kind: screens::ArtifactKind::Table,
            source: Some(Source::Agent),
            ..Default::default()
        },
    )
    .unwrap_err();
    assert!(err.downcast_ref::<screens::NotAdded>().is_some(), "{err}");

    let err_bytes = screens::add_visual_bytes(
        &project.store(),
        &project.shelf,
        &png,
        "src/api.ts",
        screens::AddVisualOptions {
            kind: screens::ArtifactKind::Table,
            source: Some(Source::Agent),
            ..Default::default()
        },
    )
    .unwrap_err();
    assert!(
        err_bytes.downcast_ref::<screens::NotAdded>().is_some(),
        "{err_bytes}"
    );
    assert!(screens::list(&project.store(), &project.shelf)
        .unwrap()
        .is_empty());
}

#[test]
fn sync_notebook_visuals_replaces_atomically_and_gcs_orphaned_shelf_pngs() {
    let project = Project::new("nb-sync-gc");
    let store = project.store();
    let red_png = encoded(&picture(8, 6, RED), ImageFormat::Png);
    let blue_png = encoded(&picture(8, 6, BLUE), ImageFormat::Png);
    let green_png = encoded(&picture(8, 6, [40, 200, 80, 255]), ImageFormat::Png);

    // User adds a screenshot using the exact same blue image bytes.
    let user_shot = screens::add_bytes(
        &store,
        &project.shelf,
        &blue_png,
        "src/api.ts#createScan",
        Source::Person,
        None,
    )
    .unwrap();
    assert!(user_shot.image.is_file());

    // First notebook sync stores red plot (exclusive) + blue plot (shared with user) + table.
    let v1_items = vec![
        screens::NotebookVisualInput {
            target_node: "src/api.ts#createScan".to_string(),
            kind: screens::ArtifactKind::Plot,
            caption: Some("Red chart".to_string()),
            cell_ref: "cell:1:0".to_string(),
            payload: screens::NotebookVisualPayload::Image(red_png.clone()),
        },
        screens::NotebookVisualInput {
            target_node: "src/api.ts#createScan".to_string(),
            kind: screens::ArtifactKind::Plot,
            caption: Some("Blue chart".to_string()),
            cell_ref: "cell:2:0".to_string(),
            payload: screens::NotebookVisualPayload::Image(blue_png.clone()),
        },
        screens::NotebookVisualInput {
            target_node: "src/api.ts#createScan".to_string(),
            kind: screens::ArtifactKind::Table,
            caption: Some("Metrics".to_string()),
            cell_ref: "cell:3:0".to_string(),
            payload: screens::NotebookVisualPayload::Table(screens::TableSnapshot {
                caption: Some("Metrics".to_string()),
                headers: vec!["k".to_string()],
                rows: vec![vec!["1".to_string()]],
                total_rows: 1,
                total_cols: 1,
            }),
        },
    ];
    let stored = screens::sync_notebook_visuals(
        &store,
        Some(&project.shelf),
        "src/api.ts",
        "hash-v1",
        &v1_items,
    )
    .unwrap();
    assert_eq!(stored, 3);
    let listed_v1 = screens::list(&store, &project.shelf).unwrap();
    let red_path = listed_v1
        .iter()
        .find(|s| s.caption.as_deref() == Some("Red chart"))
        .unwrap()
        .image
        .clone();
    assert!(red_path.is_file());

    // Re-syncing with the same hash is a no-op.
    assert_eq!(
        screens::sync_notebook_visuals(
            &store,
            Some(&project.shelf),
            "src/api.ts",
            "hash-v1",
            &v1_items
        )
        .unwrap(),
        0
    );

    // Second sync with a new hash replaces notebook outputs with a green plot only:
    // red PNG is unlinked, shared blue PNG stays, user screenshot stays.
    let v2_items = vec![screens::NotebookVisualInput {
        target_node: "src/api.ts#createScan".to_string(),
        kind: screens::ArtifactKind::Plot,
        caption: Some("Green chart".to_string()),
        cell_ref: "cell:0:0".to_string(),
        payload: screens::NotebookVisualPayload::Image(green_png),
    }];
    assert_eq!(
        screens::sync_notebook_visuals(
            &store,
            Some(&project.shelf),
            "src/api.ts",
            "hash-v2",
            &v2_items
        )
        .unwrap(),
        1
    );
    assert!(
        !red_path.exists(),
        "orphaned red notebook PNG should be deleted"
    );
    assert!(
        user_shot.image.is_file(),
        "shared blue PNG still referenced by user screenshot must stay"
    );
    let listed_v2 = screens::list(&store, &project.shelf).unwrap();
    assert_eq!(listed_v2.len(), 2);
    let green_path = listed_v2
        .iter()
        .find(|s| s.caption.as_deref() == Some("Green chart"))
        .unwrap()
        .image
        .clone();
    assert!(green_path.is_file());

    // Explicit remove_notebook_visuals removes the notebook plot and its shelf PNG,
    // leaving the user's screenshot intact.
    let removed = screens::remove_notebook_visuals(&store, &project.shelf, "src/api.ts").unwrap();
    assert_eq!(removed, 1);
    assert!(
        !green_path.exists(),
        "removed notebook PNG should be deleted"
    );
    assert!(user_shot.image.is_file());
    let listed_after = screens::list(&store, &project.shelf).unwrap();
    assert_eq!(listed_after.len(), 1);
    assert_eq!(listed_after[0].id, user_shot.id);
}

#[test]
fn artifact_kind_infer_from_path_and_nested_readme_backslash_rejection() {
    use std::path::Path;
    use und_core::screens::ArtifactKind;

    assert_eq!(
        ArtifactKind::infer_from_path(Path::new("plots/rev.png")),
        ArtifactKind::Plot
    );
    assert_eq!(
        ArtifactKind::infer_from_path(Path::new(r"a\figures\dist.png")),
        ArtifactKind::Plot
    );
    assert_eq!(
        ArtifactKind::infer_from_path(Path::new("docs/diagrams/arch.png")),
        ArtifactKind::Diagram
    );
    assert_eq!(
        ArtifactKind::infer_from_path(Path::new("screenshots/home.png")),
        ArtifactKind::UiScreen
    );
    assert_eq!(
        ArtifactKind::infer_from_path(Path::new("not_plots.png")),
        ArtifactKind::UiScreen
    );

    let project = Project::new("nested-readme-backslash");
    let png = encoded(&picture(4, 4, BLUE), ImageFormat::Png);
    write_file(&project.root, "sub/local/pic.png", &png);
    write_file(
        &project.root,
        "sub/README.md",
        b"# Sub\n![Bad](\\local\\pic.png)\n",
    );
    let index = GraphIndex::new(project.store().load_graph().unwrap());
    let found = screens::candidates(&project.root, &index);
    assert!(
        rel_paths(&project.root, &found).is_empty(),
        "nested README leading backslash target must be rejected: {found:?}"
    );
}
