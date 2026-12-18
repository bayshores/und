//! Extracts embedded raster plots (`image/png`, `image/jpeg`, `image/webp`)
//! and tabular DataFrame outputs (`text/html`, `text/plain`) from nbformat 4
//! code cell `outputs` arrays.

use serde_json::Value;

use crate::screens::{caption as clean_caption, ArtifactKind, NotebookVisualPayload, FILE_LIMIT};

use super::tables::{parse_html_table, parse_plain_table};
use super::{json_text, ExtractedNotebookArtifact, SectionDraft};

/// Extracts the first single- or double-quoted literal from `text`, ignoring
/// triple quotes, comments, and `{...}` format strings.
fn first_quoted_literal(text: &str) -> Option<&str> {
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let q = bytes[i];
        if q == b'#' {
            break;
        }
        if q != b'"' && q != b'\'' {
            i += 1;
            continue;
        }
        if bytes.get(i + 1) == Some(&q) && bytes.get(i + 2) == Some(&q) {
            i += 3;
            continue;
        }
        let start = i + 1;
        i = start;
        while i < bytes.len() {
            if bytes[i] == b'\\' && i + 1 < bytes.len() {
                i += 2;
                continue;
            }
            if bytes[i] == q {
                let slice = &text[start..i];
                if !slice.is_empty() && !slice.contains('{') && !slice.contains('\n') {
                    return Some(slice);
                }
                i += 1;
                break;
            }
            i += 1;
        }
    }
    None
}

/// Looks for a `plt.title("...")`, `set_title("...")`, or `suptitle("...")`
/// call in a code cell to provide a meaningful automatic caption for its plot.
pub(super) fn extract_plot_title_hint(code: &str) -> Option<String> {
    for line in code.lines() {
        let lower = line.to_ascii_lowercase();
        for marker in ["set_title(", "suptitle(", "plt.title("] {
            if let Some(pos) = lower.find(marker) {
                let rest = &line[pos + marker.len()..];
                if let Some(lit) = first_quoted_literal(rest) {
                    if let Some(clean) = clean_caption(lit) {
                        return Some(clean);
                    }
                }
            }
        }
    }
    None
}

/// Extracts plot images (`image/png`, `image/jpeg`, `image/webp`) and tabular
/// outputs (`text/html` `<table>` and tabular `text/plain`) from a cell's
/// `outputs` array.
pub(super) fn extract_cell_outputs(
    outputs: &[Value],
    cell_index: usize,
    sec_idx: usize,
    section: &SectionDraft,
    title_hint: Option<&str>,
    out: &mut Vec<ExtractedNotebookArtifact>,
) {
    let section_name = section.name.as_str();
    let section_heading = section.heading.as_str();
    let mut last_stream_line: Option<String> = None;

    for (output_index, output) in outputs.iter().enumerate() {
        let output_type = output
            .get("output_type")
            .and_then(Value::as_str)
            .unwrap_or_default();

        if output_type == "stream" {
            let text = json_text(output.get("text"));
            let line = text
                .lines()
                .rev()
                .map(str::trim)
                .find(|l| !l.is_empty() && l.len() <= 140);
            if let Some(line) = line {
                last_stream_line = clean_caption(line);
            }
            continue;
        }

        if !matches!(output_type, "display_data" | "execute_result") {
            continue;
        }
        let Some(data) = output.get("data").and_then(Value::as_object) else {
            continue;
        };

        // 1. Embedded raster plot/chart images (`image/png`, `image/jpeg`, `image/webp`).
        let mut extracted_image = false;
        for mime in ["image/png", "image/jpeg", "image/webp"] {
            if let Some(raw) = data.get(mime) {
                let b64 = json_text(Some(raw));
                if let Some(bytes) = decode_base64_bounded(&b64, FILE_LIMIT as usize) {
                    if !bytes.is_empty() {
                        let caption = title_hint
                            .and_then(clean_caption)
                            .or_else(|| last_stream_line.clone())
                            .or_else(|| clean_caption(section_heading));
                        out.push(ExtractedNotebookArtifact {
                            section_name: section_name.to_string(),
                            section_def_index: Some(sec_idx),
                            cell_index,
                            output_index,
                            kind: ArtifactKind::Plot,
                            caption,
                            payload: NotebookVisualPayload::Image(bytes),
                        });
                        extracted_image = true;
                        break;
                    }
                }
            }
        }

        // 2. HTML DataFrame table (`<table ...>`).
        let mut extracted_table = false;
        if let Some(html_val) = data.get("text/html") {
            let html = json_text(Some(html_val));
            if let Some(mut table) = parse_html_table(&html) {
                let cap = table
                    .caption
                    .clone()
                    .or_else(|| last_stream_line.clone())
                    .or_else(|| clean_caption(section_heading));
                table.caption = cap.clone();
                out.push(ExtractedNotebookArtifact {
                    section_name: section_name.to_string(),
                    section_def_index: Some(sec_idx),
                    cell_index,
                    output_index,
                    kind: ArtifactKind::Table,
                    caption: cap,
                    payload: NotebookVisualPayload::Table(table),
                });
                extracted_table = true;
            }
        }

        // 3. Plain-text tabular fallback when neither an image nor HTML table was extracted.
        if !extracted_image && !extracted_table {
            if let Some(plain_val) = data.get("text/plain") {
                let plain = json_text(Some(plain_val));
                if let Some(mut table) = parse_plain_table(&plain) {
                    let cap = last_stream_line
                        .clone()
                        .or_else(|| clean_caption(section_heading));
                    table.caption = cap.clone();
                    out.push(ExtractedNotebookArtifact {
                        section_name: section_name.to_string(),
                        section_def_index: Some(sec_idx),
                        cell_index,
                        output_index,
                        kind: ArtifactKind::Table,
                        caption: cap,
                        payload: NotebookVisualPayload::Table(table.bounded()),
                    });
                }
            }
        }
    }
}

/// Decodes standard RFC 4648 base64 (ignoring ASCII whitespace) up to
/// `max_bytes`. Returns `None` on invalid characters or overflow.
fn decode_base64_bounded(input: &str, max_bytes: usize) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity((input.len() / 4).saturating_mul(3).min(max_bytes));
    let mut buf = [0u8; 4];
    let mut count = 0usize;
    let mut pad = 0usize;

    for b in input.bytes() {
        if b.is_ascii_whitespace() {
            continue;
        }
        if b == b'=' {
            pad += 1;
            buf[count] = 0;
            count += 1;
        } else {
            if pad > 0 {
                return None;
            }
            let val = match b {
                b'A'..=b'Z' => b - b'A',
                b'a'..=b'z' => b - b'a' + 26,
                b'0'..=b'9' => b - b'0' + 52,
                b'+' | b'-' => 62,
                b'/' | b'_' => 63,
                _ => return None,
            };
            buf[count] = val;
            count += 1;
        }
        if count == 4 {
            let b0 = (buf[0] << 2) | (buf[1] >> 4);
            let b1 = (buf[1] << 4) | (buf[2] >> 2);
            let b2 = (buf[2] << 6) | buf[3];
            let emit = match pad {
                0 => 3,
                1 => 2,
                2 => 1,
                _ => return None,
            };
            if out.len() + emit > max_bytes {
                return None;
            }
            out.push(b0);
            if emit >= 2 {
                out.push(b1);
            }
            if emit == 3 {
                out.push(b2);
            }
            count = 0;
            pad = 0;
        }
    }
    if count != 0 {
        return None;
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_decodes_valid_and_rejects_corrupt() {
        assert_eq!(
            decode_base64_bounded("SGVsbG8g\nV29ybGQ=", 64).as_deref(),
            Some(b"Hello World".as_slice())
        );
        assert_eq!(decode_base64_bounded("!!!bad!!!", 64), None);
        assert_eq!(decode_base64_bounded("SGVsbG8=", 2), None);
    }
}
