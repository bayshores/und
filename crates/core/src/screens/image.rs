//! Strict image decoding and PNG re-encoding for stored visual artifacts.

use std::io::Cursor;

use ::image::{DynamicImage, ImageDecoder, ImageFormat, ImageReader, Limits};
use anyhow::{Context, Result};

use super::{
    refuse, refuse_file, DECODE_LIMIT, FILE_LIMIT, PIXEL_LIMIT, SCAN_LIMIT, SIDE_LIMIT,
    STORED_WIDTH,
};

pub(super) fn too_large(name: &str) -> anyhow::Error {
    refuse_file(format!(
        "{name} is over {} MB, so und did not add it. use a smaller screenshot",
        FILE_LIMIT >> 20
    ))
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
pub(super) fn clean_png(bytes: &[u8], name: &str) -> Result<Vec<u8>> {
    let Some(format) = format_of(bytes) else {
        return Err(refuse_file(format!(
            "{name} is not a PNG, JPEG or WebP image, so und did not add it"
        )));
    };
    let unreadable = |error: ::image::ImageError| {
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
        Err(::image::ImageError::Limits(_)) => return Err(too_many_pixels(name, None)),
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
            ::image::ImageError::Limits(_) => too_many_pixels(name, None),
            error => unreadable(error),
        });
    }
    let image = match DynamicImage::from_decoder(decoder) {
        Ok(image) => image,
        Err(::image::ImageError::Limits(_)) => return Err(too_many_pixels(name, None)),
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
