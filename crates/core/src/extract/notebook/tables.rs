//! Parses HTML DataFrame `<table>` outputs and plain-text / Markdown tabular
//! fallbacks into bounded `TableSnapshot` values.

use crate::screens::{caption as clean_caption, TableSnapshot, MAX_TABLE_COLS, MAX_TABLE_ROWS};

/// Parses the first `<table ...>...</table>` inside `html` (including pandas
/// `<table border="1" class="dataframe">` outputs with MultiIndex headers)
/// into a bounded `TableSnapshot`.
pub fn parse_html_table(html: &str) -> Option<TableSnapshot> {
    let lower = html.to_ascii_lowercase();
    let table_start = find_open_tag(&lower, "table")?;
    let table_end = lower[table_start..]
        .find("</table>")
        .map(|off| table_start + off + "</table>".len())
        .unwrap_or(html.len());
    let slice = &html[table_start..table_end];
    let slice_lower = &lower[table_start..table_end];

    let caption = extract_tag_span(slice, slice_lower, "caption")
        .map(|(_, _, inner)| strip_html_tags(&inner))
        .and_then(|s| clean_caption(&s));

    let thead = extract_tag_span(slice, slice_lower, "thead");
    let tbody = extract_tag_span(slice, slice_lower, "tbody");

    let mut header_rows: Vec<Vec<String>> = Vec::new();
    if let Some((_, _, th)) = &thead {
        header_rows = extract_html_rows(th, 4).0;
    }
    let (body_rows, total_rows): (Vec<Vec<String>>, usize) = if let Some((_, _, tb)) = &tbody {
        extract_html_rows(tb, MAX_TABLE_ROWS)
    } else if let Some((th_start, th_end, _)) = thead {
        // Strip the `<thead>...</thead>` region so header rows are not duplicated
        // into `body_rows` when `<tbody>` is omitted.
        let without_thead = format!("{}{}", &slice[..th_start], &slice[th_end..]);
        extract_html_rows(&without_thead, MAX_TABLE_ROWS)
    } else {
        let (mut all_rows, total_found) = extract_html_rows(slice, MAX_TABLE_ROWS + 1);
        if header_rows.is_empty() && all_rows.len() >= 2 {
            header_rows.push(all_rows.remove(0));
            (all_rows, total_found.saturating_sub(1))
        } else {
            (all_rows, total_found)
        }
    };

    // Merge multi-row pandas `<thead>` (e.g. column names on row 0, index
    // level names like `Side` / `Outcome` on row 1).
    let mut headers: Vec<String> = Vec::new();
    if let Some(first) = header_rows.first() {
        headers = first.clone();
        for extra in header_rows.iter().skip(1) {
            for (idx, cell) in extra.iter().enumerate() {
                if cell.is_empty() {
                    continue;
                }
                if idx >= headers.len() {
                    headers.resize(idx + 1, String::new());
                }
                if headers[idx].is_empty() {
                    headers[idx] = cell.clone();
                } else {
                    headers[idx] = format!("{} / {}", headers[idx], cell);
                }
            }
        }
    }

    let total_cols = headers
        .len()
        .max(body_rows.iter().map(Vec::len).max().unwrap_or(0));
    if total_cols == 0 || (headers.is_empty() && body_rows.is_empty()) {
        return None;
    }

    // Fill blank leading index headers if pandas left them empty.
    if headers.len() < total_cols {
        headers.resize(total_cols, String::new());
    }
    for (idx, h) in headers.iter_mut().enumerate() {
        if h.is_empty() {
            *h = if idx == 0 {
                "Index".to_string()
            } else {
                format!("Col {}", idx + 1)
            };
        }
    }

    Some(
        TableSnapshot {
            caption,
            headers,
            rows: body_rows,
            total_rows,
            total_cols,
        }
        .bounded(),
    )
}

/// Finds the byte offset of `<tag` where the next byte is `>`, `/`, or ASCII
/// whitespace (so `<tr` never matches `<track>` and `<th` never matches
/// `<thead>`).
fn find_open_tag(lower: &str, tag: &str) -> Option<usize> {
    let needle = format!("<{tag}");
    let mut offset = 0;
    while let Some(rel) = lower[offset..].find(&needle) {
        let start = offset + rel;
        let after = start + needle.len();
        let boundary_ok = lower
            .as_bytes()
            .get(after)
            .is_none_or(|&b| b == b'>' || b == b'/' || b.is_ascii_whitespace());
        if boundary_ok {
            return Some(start);
        }
        offset = after;
    }
    None
}

/// Returns `(tag_start, tag_end_exclusive, inner_html)` for the first
/// `<tag ...>...</tag>` element in `html`.
fn extract_tag_span(html: &str, lower: &str, tag: &str) -> Option<(usize, usize, String)> {
    let close = format!("</{tag}>");
    let start = find_open_tag(lower, tag)?;
    let open_end = lower[start..].find('>')? + start + 1;
    let close_start = lower[open_end..].find(&close)? + open_end;
    let tag_end = close_start + close.len();
    Some((start, tag_end, html[open_end..close_start].to_string()))
}

/// Extracts up to `max_rows` parsed rows from `html` while returning the exact
/// total number of non-empty `<tr>` rows present.
fn extract_html_rows(html: &str, max_rows: usize) -> (Vec<Vec<String>>, usize) {
    let lower = html.to_ascii_lowercase();
    let mut rows = Vec::new();
    let mut total_rows = 0usize;
    let mut pos = 0;
    while let Some(tr_rel) = find_open_tag(&lower[pos..], "tr") {
        let tr_start = pos + tr_rel;
        let Some(open_end_rel) = lower[tr_start..].find('>') else {
            break;
        };
        let content_start = tr_start + open_end_rel + 1;
        let content_end = lower[content_start..]
            .find("</tr>")
            .map(|off| content_start + off)
            .unwrap_or(html.len());
        if rows.len() < max_rows {
            let cells = extract_html_cells(&html[content_start..content_end], MAX_TABLE_COLS + 8);
            if !cells.is_empty() {
                total_rows += 1;
                rows.push(cells);
            }
        } else {
            let row_lower = &lower[content_start..content_end];
            if find_open_tag(row_lower, "td").is_some() || find_open_tag(row_lower, "th").is_some()
            {
                total_rows += 1;
            }
        }
        pos = (content_end + 5).min(html.len());
    }
    (rows, total_rows)
}

fn extract_html_cells(row_html: &str, max_cols: usize) -> Vec<String> {
    let lower = row_html.to_ascii_lowercase();
    let mut cells = Vec::new();
    let mut pos = 0;
    while cells.len() < max_cols && pos < lower.len() {
        let next_th = find_open_tag(&lower[pos..], "th");
        let next_td = find_open_tag(&lower[pos..], "td");
        let (rel, close_tag) = match (next_th, next_td) {
            (Some(a), Some(b)) if a <= b => (a, "</th>"),
            (Some(_), Some(b)) => (b, "</td>"),
            (Some(a), None) => (a, "</th>"),
            (None, Some(b)) => (b, "</td>"),
            (None, None) => break,
        };
        let start = pos + rel;
        let Some(open_end_rel) = lower[start..].find('>') else {
            break;
        };
        let content_start = start + open_end_rel + 1;
        let content_end = lower[content_start..]
            .find(close_tag)
            .map(|off| content_start + off)
            .unwrap_or(row_html.len());
        cells.push(strip_html_tags(&row_html[content_start..content_end]));
        pos = (content_end + close_tag.len()).min(row_html.len());
    }
    cells
}

fn strip_html_tags(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut in_tag = false;
    for ch in input.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => {
                in_tag = false;
                out.push(' ');
            }
            _ if !in_tag => out.push(ch),
            _ => {}
        }
    }
    decode_html_entities(&out)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn decode_html_entities(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'&' {
            if let Some(semi) = bytes[i..bytes.len().min(i + 12)]
                .iter()
                .position(|&b| b == b';')
            {
                let entity = &text[i + 1..i + semi];
                let decoded = match entity {
                    "amp" => Some('&'),
                    "lt" => Some('<'),
                    "gt" => Some('>'),
                    "quot" => Some('"'),
                    "apos" | "#39" | "#x27" => Some('\''),
                    "nbsp" => Some(' '),
                    num if num.starts_with("#x") || num.starts_with("#X") => {
                        u32::from_str_radix(&num[2..], 16)
                            .ok()
                            .and_then(char::from_u32)
                    }
                    num if num.starts_with('#') => {
                        num[1..].parse::<u32>().ok().and_then(char::from_u32)
                    }
                    _ => None,
                };
                if let Some(ch) = decoded {
                    out.push(ch);
                    i += semi + 1;
                    continue;
                }
            }
        }
        let ch = text[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

/// Parses a plain-text pandas DataFrame representation (e.g. ending with
/// `[N rows x M columns]`) or Markdown/pipe table into a `TableSnapshot`.
pub fn parse_plain_table(plain: &str) -> Option<TableSnapshot> {
    let trimmed = plain.trim();
    if trimmed.is_empty() || trimmed.starts_with('<') {
        return None;
    }
    let mut lines: Vec<&str> = trimmed
        .lines()
        .map(str::trim_end)
        .filter(|l| !l.trim().is_empty())
        .collect();
    if lines.len() < 2 {
        return None;
    }

    // Check for pandas footer `[N rows x M columns]`.
    let mut declared_dims: Option<(usize, usize)> = None;
    if let Some(last) = lines.last() {
        let lt = last.trim();
        if lt.starts_with('[') && lt.ends_with("columns]") && lt.contains("rows x") {
            let inner = lt.trim_start_matches('[').trim_end_matches(']');
            let parts: Vec<&str> = inner.split_whitespace().collect();
            if parts.len() >= 5 {
                if let (Ok(r), Ok(c)) = (parts[0].parse::<usize>(), parts[3].parse::<usize>()) {
                    declared_dims = Some((r, c));
                    lines.pop();
                }
            }
        }
    }

    // Pipe-delimited table (`| a | b |`).
    let is_pipe_table = lines.iter().take(3).all(|l| l.trim().contains('|'));
    if is_pipe_table {
        let split_pipe = |line: &str| -> Vec<String> {
            line.trim()
                .trim_matches('|')
                .split('|')
                .map(|c| c.trim().to_string())
                .collect()
        };
        let headers = split_pipe(lines[0]);
        if headers.len() < 2 {
            return None;
        }
        let rows: Vec<Vec<String>> = lines
            .iter()
            .skip(1)
            .filter(|l| !l.chars().all(|c| matches!(c, '|' | '-' | ':' | ' ')))
            .take(MAX_TABLE_ROWS)
            .map(|l| split_pipe(l).into_iter().take(MAX_TABLE_COLS).collect())
            .collect();
        if rows.is_empty() {
            return None;
        }
        let total_cols = headers.len();
        let total_rows = rows.len();
        return Some(TableSnapshot {
            caption: None,
            headers: headers.into_iter().take(MAX_TABLE_COLS).collect(),
            rows,
            total_rows,
            total_cols,
        });
    }

    // Only treat whitespace-aligned text as a table when pandas explicitly
    // marked `[N rows x M columns]` so ordinary printouts aren't misread.
    let (decl_rows, decl_cols) = declared_dims?;
    if lines.len() < 2 {
        return None;
    }
    let header_tokens: Vec<String> = lines[0].split_whitespace().map(str::to_string).collect();
    if header_tokens.is_empty() {
        return None;
    }
    let mut rows: Vec<Vec<String>> = Vec::new();
    for line in lines.iter().skip(1).take(MAX_TABLE_ROWS) {
        let toks: Vec<String> = line.split_whitespace().map(str::to_string).collect();
        if toks.len() >= 2 {
            rows.push(toks.into_iter().take(MAX_TABLE_COLS).collect());
        }
    }
    if rows.is_empty() {
        return None;
    }
    let row_cols = rows.iter().map(Vec::len).max().unwrap_or(0);
    let mut headers = header_tokens;
    if row_cols == headers.len() + 1 {
        headers.insert(0, "Index".to_string());
    }
    let total_cols = decl_cols.max(headers.len());
    Some(TableSnapshot {
        caption: None,
        headers: headers.into_iter().take(MAX_TABLE_COLS).collect(),
        rows,
        total_rows: decl_rows,
        total_cols,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_pandas_multiindex_html_table() {
        let html = r#"
        <div>
        <table border="1" class="dataframe">
          <thead>
            <tr><th></th><th></th><th>LeBron mean</th><th>Other stars</th></tr>
            <tr><th>Side</th><th>Outcome</th><th></th><th></th></tr>
          </thead>
          <tbody>
            <tr><th>Joined</th><th>Win %</th><td>+0.21</td><td>+0.08</td></tr>
            <tr><th>Left</th><th>Win %</th><td>-0.25</td><td>-0.06</td></tr>
          </tbody>
        </table>
        </div>"#;
        let table = parse_html_table(html).expect("html table");
        assert_eq!(
            table.headers,
            vec!["Side", "Outcome", "LeBron mean", "Other stars"]
        );
        assert_eq!(table.rows.len(), 2);
        assert_eq!(table.rows[0], vec!["Joined", "Win %", "+0.21", "+0.08"]);
        assert_eq!(table.total_rows, 2);
        assert_eq!(table.total_cols, 4);
    }

    #[test]
    fn parses_plain_pandas_dataframe_fallback() {
        let plain = "   team  wins\n0  CLE   61\n1  MIA   58\n\n[2 rows x 2 columns]";
        let table = parse_plain_table(plain).expect("plain table");
        assert_eq!(table.headers, vec!["Index", "team", "wins"]);
        assert_eq!(table.rows.len(), 2);
        assert_eq!(table.total_rows, 2);
    }

    #[test]
    fn html_table_handles_thead_without_tbody_tag_boundaries_and_exact_row_count() {
        let mut rows_html = String::new();
        for i in 0..(MAX_TABLE_ROWS + 25) {
            rows_html.push_str(&format!("<tr><td>{i}</td><td>val-{i}</td></tr>"));
        }
        let html = format!(
            "<table><track src=\"x\"/><thead><tr><th>ID</th><th>Name</th></tr></thead>{rows_html}</table>"
        );
        let table = parse_html_table(&html).expect("table");
        assert_eq!(table.headers, vec!["ID", "Name"]);
        assert_eq!(table.rows.len(), MAX_TABLE_ROWS);
        assert_eq!(table.rows[0], vec!["0", "val-0"]);
        assert_eq!(table.total_rows, MAX_TABLE_ROWS + 25);
    }
}
