//! The list of releases of und on GitHub, read from its JSON, and the
//! choice of the newest one worth offering.

use std::collections::BTreeMap;
use std::sync::OnceLock;

use semver::Version;
use serde_json::Value;

/// One titled (or untitled) group of bullet items in a release's changelog.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChangelogSection {
    pub heading: Option<String>,
    pub items: Vec<String>,
}

/// Structured release notes for one version, parsed from the bundled
/// `CHANGELOG.md` or from a live GitHub release.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChangelogEntry {
    pub version: Version,
    pub tag: String,
    pub date: Option<String>,
    pub summary: Option<String>,
    pub sections: Vec<ChangelogSection>,
    pub page: Option<String>,
}

/// A file of a release.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Asset {
    pub name: String,
    /// The address to download it from (`browser_download_url`).
    pub url: String,
    /// The size GitHub says it has, in bytes.
    pub size: u64,
}

/// One published release.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Release {
    pub version: Version,
    /// The tag as GitHub has it, like `v0.2.0`.
    pub tag: String,
    /// A version with a semver pre-release part (`0.3.0-rc.1`), or a
    /// release GitHub marks as a pre-release.
    pub prerelease: bool,
    /// The text of the release, as written.
    pub notes: String,
    pub assets: Vec<Asset>,
    /// The page of the release.
    pub page: String,
}

impl Release {
    pub fn asset(&self, name: &str) -> Option<&Asset> {
        self.assets.iter().find(|asset| asset.name == name)
    }
}

/// The version a tag names: `v0.2.0` or `0.2.0`. Build metadata
/// (`+1`) is left off: `0.2.0+1` is the same version as `0.2.0`.
pub fn version_of(tag: &str) -> Option<Version> {
    let mut version = Version::parse(tag.strip_prefix('v').unwrap_or(tag)).ok()?;
    version.build = semver::BuildMetadata::EMPTY;
    Some(version)
}

/// Reads the answer of the releases list. A release that is a draft, whose
/// tag is no version, or whose fields are not what GitHub sends is left
/// out; the answer as a whole must be a list.
pub fn parse_releases(json: &[u8]) -> Option<Vec<Release>> {
    let value: Value = serde_json::from_slice(json).ok()?;
    let list = value.as_array()?;
    let mut releases = Vec::new();
    for item in list {
        let Some(tag) = item.get("tag_name").and_then(Value::as_str) else {
            continue;
        };
        if item.get("draft").and_then(Value::as_bool) != Some(false) {
            continue;
        }
        let Some(version) = version_of(tag) else {
            continue;
        };
        let flagged = item
            .get("prerelease")
            .and_then(Value::as_bool)
            .unwrap_or(true);
        let prerelease = !version.pre.is_empty() || flagged;
        let assets = item
            .get("assets")
            .and_then(Value::as_array)
            .map(|assets| {
                assets
                    .iter()
                    .filter_map(|asset| {
                        Some(Asset {
                            name: asset.get("name")?.as_str()?.to_string(),
                            url: asset.get("browser_download_url")?.as_str()?.to_string(),
                            size: asset.get("size")?.as_u64()?,
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();
        releases.push(Release {
            version,
            tag: tag.to_string(),
            prerelease,
            notes: item
                .get("body")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
            assets,
            page: item
                .get("html_url")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
        });
    }
    Some(releases)
}

fn without_build(version: &Version) -> Version {
    Version {
        build: semver::BuildMetadata::EMPTY,
        ..version.clone()
    }
}

/// The newest release that is newer than `current`, leaving out
/// pre-releases unless `with_prereleases`.
pub fn newest(releases: &[Release], current: &Version, with_prereleases: bool) -> Option<Release> {
    releases
        .iter()
        .filter(|release| release.version > without_build(current))
        .filter(|release| with_prereleases || !release.prerelease)
        .max_by(|a, b| a.version.cmp(&b.version))
        .cloned()
}

/// The longest line of a release's text that the notice shows.
const LONGEST_LINE: usize = 200;

/// Strips `[label](url)` Markdown links to `label` (and `![alt](url)` to
/// `alt`), leaving plain brackets alone.
fn strip_markdown_links(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len());
    let mut i = 0;
    while i < bytes.len() {
        let is_image = bytes[i] == b'!' && bytes.get(i + 1) == Some(&b'[');
        let bracket_start = if is_image { i + 1 } else { i };
        if bytes[bracket_start] == b'[' {
            if let Some(close_bracket_rel) = input[bracket_start + 1..].find(']') {
                let close_bracket = bracket_start + 1 + close_bracket_rel;
                if bytes.get(close_bracket + 1) == Some(&b'(') {
                    let mut depth = 1usize;
                    let mut j = close_bracket + 2;
                    while j < bytes.len() && depth > 0 {
                        match bytes[j] {
                            b'(' => depth += 1,
                            b')' => depth -= 1,
                            _ => {}
                        }
                        j += 1;
                    }
                    if depth == 0 {
                        out.push_str(&input[bracket_start + 1..close_bracket]);
                        i = j;
                        continue;
                    }
                }
            }
        }
        let ch = input[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

/// ATX Markdown heading level (number of leading `#`) and heading text.
fn heading(line: &str) -> Option<(usize, &str)> {
    let trimmed = line.trim();
    let hashes = trimmed.bytes().take_while(|&b| b == b'#').count();
    if hashes == 0 || hashes > 6 {
        return None;
    }
    let rest = trimmed[hashes..].trim();
    if rest.is_empty() {
        return None;
    }
    Some((hashes, rest))
}

/// Whether a heading introduces the release's summary of changes.
fn is_whats_new_heading(text: &str) -> bool {
    let lower = text.to_lowercase().replace('\u{2019}', "'");
    lower.starts_with("what's new")
        || lower.starts_with("what is new")
        || lower.starts_with("what's changed")
        || lower.starts_with("what is changed")
}

/// Whether `trimmed` is a Markdown table row or alignment row.
fn is_table_line(trimmed: &str) -> bool {
    trimmed.starts_with('|')
        || (trimmed.contains('|')
            && trimmed
                .chars()
                .all(|c| matches!(c, '|' | '-' | ':' | ' ' | '\t')))
}

/// Whether `trimmed` is a Markdown horizontal rule (`---`, `***`, `___`).
fn is_horizontal_rule(trimmed: &str) -> bool {
    let non_space: Vec<char> = trimmed.chars().filter(|c| !c.is_whitespace()).collect();
    non_space.len() >= 3
        && matches!(non_space[0], '-' | '*' | '_')
        && non_space.iter().all(|&c| c == non_space[0])
}

/// Whether `trimmed` is a standalone HTML tag line like `<details>`.
fn is_html_tag_line(trimmed: &str) -> bool {
    trimmed.starts_with('<') && trimmed.ends_with('>') && !trimmed.contains('\n')
}

fn clean_summary_line(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || is_table_line(trimmed)
        || is_horizontal_rule(trimmed)
        || is_html_tag_line(trimmed)
    {
        return None;
    }
    let without_marks = trimmed
        .trim_start_matches('#')
        .trim_start_matches(['-', '*'])
        .trim();
    let line = strip_markdown_links(without_marks)
        .replace("**", "")
        .trim()
        .to_string();
    if line.is_empty() {
        return None;
    }
    if line.chars().count() > LONGEST_LINE {
        let kept: String = line.chars().take(LONGEST_LINE - 1).collect();
        Some(format!("{}…", kept.trim_end()))
    } else {
        Some(line)
    }
}

/// Summary lines of a release's text, for the notice: when a `## What's new`
/// (or `## What is new`) section exists, takes at most `lines` plain lines
/// from that section; otherwise falls back to the body. Markdown tables,
/// horizontal rules, and `[label](url)` link URLs are stripped, terminal
/// escape codes and direction-changing signs are removed, and each line is
/// cut at `LONGEST_LINE` signs. The text comes from the internet.
pub fn whats_new(notes: &str, lines: usize) -> Vec<String> {
    if lines == 0 {
        return Vec::new();
    }
    let clean = und_core::explain::strip_controls(notes);
    let raw_lines: Vec<&str> = clean.lines().collect();

    if let Some((start, level)) = raw_lines.iter().enumerate().find_map(|(idx, line)| {
        let (lvl, text) = heading(line)?;
        is_whats_new_heading(text).then_some((idx, lvl))
    }) {
        let mut section = Vec::new();
        for &line in &raw_lines[start + 1..] {
            if let Some((lvl, _)) = heading(line) {
                if lvl <= level {
                    break;
                }
            }
            if let Some(summary) = clean_summary_line(line) {
                section.push(summary);
                if section.len() == lines {
                    break;
                }
            }
        }
        if !section.is_empty() {
            return section;
        }
    }

    raw_lines
        .into_iter()
        .filter_map(clean_summary_line)
        .take(lines)
        .collect()
}

const BUNDLED_CHANGELOG: &str = include_str!("../../../../CHANGELOG.md");

fn find_url_start(text: &str) -> Option<usize> {
    match (text.find("https://"), text.find("http://")) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (Some(a), None) => Some(a),
        (None, Some(b)) => Some(b),
        (None, None) => None,
    }
}

fn strip_bare_urls(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(pos) = find_url_start(rest) {
        let prefix = &rest[..pos];
        let after = &rest[pos..];
        let end = after
            .find(|c: char| c.is_whitespace() || matches!(c, ')' | '>' | ']'))
            .unwrap_or(after.len());
        let wrapped_angle = prefix.ends_with('<') && after[end..].starts_with('>');
        let wrapped_paren = prefix.ends_with('(') && after[end..].starts_with(')');
        let trimmed_prefix = if wrapped_angle || wrapped_paren {
            &prefix[..prefix.len() - 1]
        } else {
            prefix
        };
        let skip_close = usize::from(wrapped_angle || wrapped_paren);
        out.push_str(trimmed_prefix);
        rest = &after[end + skip_close..];
    }
    out.push_str(rest);
    out
}

fn collapse_whitespace(input: &str) -> String {
    input.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn clean_changelog_text(raw: &str, strip_urls: bool) -> String {
    let mut text = strip_markdown_links(raw).replace("**", "").replace('`', "");
    if strip_urls {
        text = strip_bare_urls(&text);
    }
    collapse_whitespace(&text)
}

fn is_full_changelog_noise(cleaned: &str, strip_urls: bool) -> bool {
    if !strip_urls {
        return false;
    }
    let lower = cleaned.trim_end_matches(':').trim().to_lowercase();
    lower == "full changelog"
}

fn standalone_bold_heading(trimmed: &str) -> Option<&str> {
    let inner = trimmed.strip_prefix("**")?.strip_suffix("**")?;
    if inner.is_empty() || inner.contains("**") {
        return None;
    }
    Some(inner.trim())
}

fn strip_bullet_prefix(trimmed: &str) -> Option<&str> {
    trimmed
        .strip_prefix("- ")
        .or_else(|| trimmed.strip_prefix("* "))
        .or_else(|| trimmed.strip_prefix("• "))
        .map(str::trim)
}

fn parse_release_heading(text: &str) -> Option<(Version, String, Option<String>)> {
    let trimmed = text.trim();
    let mut parts = trimmed.splitn(2, char::is_whitespace);
    let raw_ver = parts.next()?.trim_matches(|c| matches!(c, '[' | ']'));
    let version = version_of(raw_ver)?;
    let tag = format!("v{version}");
    let date = parts.next().and_then(|rest| {
        let rest = rest.trim();
        let inner = if let Some(paren) = rest.strip_prefix('(').and_then(|s| s.strip_suffix(')')) {
            paren.trim()
        } else {
            rest.trim_start_matches(['-', '–', '—']).trim()
        };
        let cleaned = clean_changelog_text(inner, true);
        (!cleaned.is_empty()).then_some(cleaned)
    });
    Some((version, tag, date))
}

fn extract_iso_date(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    if bytes.len() < 10 {
        return None;
    }
    for i in 0..=bytes.len() - 10 {
        let s = &bytes[i..i + 10];
        if s[0..4].iter().all(u8::is_ascii_digit)
            && s[4] == b'-'
            && s[5..7].iter().all(u8::is_ascii_digit)
            && s[7] == b'-'
            && s[8..10].iter().all(u8::is_ascii_digit)
        {
            let before_ok = i == 0 || !bytes[i - 1].is_ascii_alphanumeric();
            let after_ok = i + 10 == bytes.len() || !bytes[i + 10].is_ascii_alphanumeric();
            if before_ok && after_ok {
                return std::str::from_utf8(s).ok().map(str::to_string);
            }
        }
    }
    None
}

fn is_stop_heading(text: &str) -> bool {
    let lower = text.to_lowercase().replace('\u{2019}', "'");
    lower.starts_with("what to know")
}

fn is_download_heading(text: &str) -> bool {
    let lower = text.to_lowercase();
    lower == "download" || lower == "downloads" || lower.starts_with("download ")
}

fn flush_section(sections: &mut Vec<ChangelogSection>, current: &mut Option<ChangelogSection>) {
    if let Some(section) = current.take() {
        if !section.items.is_empty() {
            sections.push(section);
        }
    }
}

fn parse_body_lines(
    lines: &[&str],
    strip_urls: bool,
    drop_trailing_prose: bool,
) -> (Option<String>, Vec<ChangelogSection>) {
    let mut summary_parts: Vec<String> = Vec::new();
    let mut in_summary = true;
    let mut sections: Vec<ChangelogSection> = Vec::new();
    let mut current: Option<ChangelogSection> = None;
    let mut in_bullet = false;

    for &line in lines {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            in_bullet = false;
            continue;
        }
        if is_table_line(trimmed) || is_horizontal_rule(trimmed) || is_html_tag_line(trimmed) {
            in_bullet = false;
            continue;
        }
        if let Some((lvl, text)) = heading(line) {
            if lvl >= 2 {
                let title = clean_changelog_text(text, strip_urls);
                if !title.is_empty() {
                    flush_section(&mut sections, &mut current);
                    current = Some(ChangelogSection {
                        heading: Some(title),
                        items: Vec::new(),
                    });
                    in_summary = false;
                    in_bullet = false;
                }
                continue;
            }
        }
        if let Some(bold) = standalone_bold_heading(trimmed) {
            let title = clean_changelog_text(bold, strip_urls);
            if !title.is_empty() {
                flush_section(&mut sections, &mut current);
                current = Some(ChangelogSection {
                    heading: Some(title),
                    items: Vec::new(),
                });
                in_summary = false;
                in_bullet = false;
            }
            continue;
        }
        if let Some(bullet) = strip_bullet_prefix(trimmed) {
            let item = clean_changelog_text(bullet, strip_urls);
            if !item.is_empty() && !is_full_changelog_noise(&item, strip_urls) {
                in_summary = false;
                current
                    .get_or_insert_with(|| ChangelogSection {
                        heading: None,
                        items: Vec::new(),
                    })
                    .items
                    .push(item);
                in_bullet = true;
            } else {
                in_bullet = false;
            }
            continue;
        }

        let cleaned = clean_changelog_text(trimmed, strip_urls);
        if cleaned.is_empty() || is_full_changelog_noise(&cleaned, strip_urls) {
            continue;
        }
        if in_bullet {
            if let Some(last) = current.as_mut().and_then(|sec| sec.items.last_mut()) {
                last.push(' ');
                last.push_str(&cleaned);
            }
        } else if in_summary {
            summary_parts.push(cleaned);
        } else if !drop_trailing_prose {
            current
                .get_or_insert_with(|| ChangelogSection {
                    heading: None,
                    items: Vec::new(),
                })
                .items
                .push(cleaned);
            in_bullet = true;
        }
    }

    flush_section(&mut sections, &mut current);
    let summary = (!summary_parts.is_empty()).then(|| summary_parts.join(" "));
    (summary, sections)
}

/// Parses `CHANGELOG.md` markdown into structured changelog entries, sorted
/// newest-first by semver version.
pub fn parse_changelog_markdown(markdown: &str) -> Vec<ChangelogEntry> {
    let clean = und_core::explain::strip_controls(markdown);
    let lines: Vec<&str> = clean.lines().collect();

    let mut headers: Vec<(usize, Version, String, Option<String>)> = Vec::new();
    for (idx, line) in lines.iter().enumerate() {
        if let Some((2, text)) = heading(line) {
            if let Some((version, tag, date)) = parse_release_heading(text) {
                headers.push((idx, version, tag, date));
            }
        }
    }

    let mut entries = Vec::with_capacity(headers.len());
    for (pos, (start, version, tag, date)) in headers.iter().enumerate() {
        let end = headers
            .get(pos + 1)
            .map_or(lines.len(), |(next_idx, _, _, _)| *next_idx);
        let body = &lines[*start + 1..end];
        let (summary, sections) = parse_body_lines(body, false, false);
        entries.push(ChangelogEntry {
            version: version.clone(),
            tag: tag.clone(),
            date: date.clone(),
            summary,
            sections,
            page: None,
        });
    }

    entries.sort_by(|a, b| b.version.cmp(&a.version));
    entries
}

/// Structured changelog entries embedded from the repository's `CHANGELOG.md`.
pub fn bundled_changelog() -> Vec<ChangelogEntry> {
    static CACHE: OnceLock<Vec<ChangelogEntry>> = OnceLock::new();
    CACHE
        .get_or_init(|| parse_changelog_markdown(BUNDLED_CHANGELOG))
        .clone()
}

/// Parses a live GitHub release body into a structured [`ChangelogEntry`],
/// skipping download tables, horizontal rules, HTML tags, URLs, and any
/// `## What to know before you try it` footer.
pub fn changelog_from_release(release: &Release) -> ChangelogEntry {
    let clean = und_core::explain::strip_controls(&release.notes);
    let raw_lines: Vec<&str> = clean.lines().collect();

    let date = raw_lines
        .iter()
        .take_while(|line| heading(line).is_none())
        .find_map(|line| extract_iso_date(line));

    let (summary, sections) = if let Some((start, level)) =
        raw_lines.iter().enumerate().find_map(|(idx, line)| {
            let (lvl, text) = heading(line)?;
            is_whats_new_heading(text).then_some((idx, lvl))
        }) {
        let mut end = raw_lines.len();
        for (offset, line) in raw_lines[start + 1..].iter().enumerate() {
            if let Some((lvl, text)) = heading(line) {
                if lvl <= level || is_stop_heading(text) {
                    end = start + 1 + offset;
                    break;
                }
            }
        }
        parse_body_lines(&raw_lines[start + 1..end], true, true)
    } else {
        let mut filtered: Vec<&str> = Vec::new();
        let mut skipping_download_level: Option<usize> = None;
        for &line in &raw_lines {
            if let Some((lvl, text)) = heading(line) {
                if is_stop_heading(text) {
                    break;
                }
                if let Some(skip_lvl) = skipping_download_level {
                    if lvl <= skip_lvl {
                        skipping_download_level = None;
                    } else {
                        continue;
                    }
                }
                if is_download_heading(text) {
                    skipping_download_level = Some(lvl);
                    continue;
                }
            }
            if skipping_download_level.is_some() {
                if is_horizontal_rule(line.trim()) {
                    skipping_download_level = None;
                }
                continue;
            }
            filtered.push(line);
        }
        parse_body_lines(&filtered, true, false)
    };

    let page = (!release.page.trim().is_empty())
        .then(|| und_core::explain::strip_controls(release.page.trim()));

    ChangelogEntry {
        version: without_build(&release.version),
        tag: release.tag.clone(),
        date,
        summary,
        sections,
        page,
    }
}

fn entry_richness(entry: &ChangelogEntry) -> (usize, usize, usize, usize) {
    let named_sections = entry
        .sections
        .iter()
        .filter(|s| s.heading.is_some())
        .count();
    let items: usize = entry.sections.iter().map(|s| s.items.len()).sum();
    let has_date = usize::from(entry.date.is_some());
    let has_summary = usize::from(entry.summary.is_some());
    (named_sections, items, has_date, has_summary)
}

fn entry_has_content(entry: &ChangelogEntry) -> bool {
    !entry.sections.is_empty() || entry.summary.is_some() || entry.date.is_some()
}

/// Merges live GitHub releases (respecting `include_prereleases`) with bundled
/// changelog entries, deduplicated by semver version (ignoring build metadata)
/// and sorted newest-first.
pub fn merged_changelog(
    live: &[Release],
    bundled: &[ChangelogEntry],
    include_prereleases: bool,
) -> Vec<ChangelogEntry> {
    let mut bundled_by_ver: BTreeMap<Version, ChangelogEntry> = BTreeMap::new();
    for entry in bundled {
        let key = without_build(&entry.version);
        if !include_prereleases && !key.pre.is_empty() {
            continue;
        }
        let mut normalized = entry.clone();
        normalized.version = key.clone();
        bundled_by_ver.insert(key, normalized);
    }

    let mut live_by_ver: BTreeMap<Version, ChangelogEntry> = BTreeMap::new();
    for release in live {
        if !include_prereleases && release.prerelease {
            continue;
        }
        let parsed = changelog_from_release(release);
        let key = without_build(&parsed.version);
        live_by_ver.entry(key).or_insert(parsed);
    }

    let mut merged: BTreeMap<Version, ChangelogEntry> = BTreeMap::new();
    for (ver, bundled_entry) in bundled_by_ver {
        if let Some(live_entry) = live_by_ver.remove(&ver) {
            let prefer_bundled = entry_has_content(&bundled_entry)
                && entry_richness(&bundled_entry) >= entry_richness(&live_entry);
            let combined = if prefer_bundled {
                let mut entry = bundled_entry;
                if entry.page.is_none() {
                    entry.page = live_entry.page;
                }
                entry
            } else {
                let mut entry = live_entry;
                if entry.date.is_none() {
                    entry.date = bundled_entry.date;
                }
                if entry.summary.is_none() {
                    entry.summary = bundled_entry.summary;
                }
                entry
            };
            merged.insert(ver, combined);
        } else {
            merged.insert(ver, bundled_entry);
        }
    }

    for (ver, live_entry) in live_by_ver {
        merged.insert(ver, live_entry);
    }

    merged.into_values().rev().collect()
}

/// Plain lowercase English description of when und last checked for updates.
pub fn last_checked_words(last: Option<u64>, now: u64) -> String {
    let Some(ts) = last else {
        return "not checked yet".to_string();
    };
    let elapsed = now.saturating_sub(ts);
    if elapsed < 60 {
        "checked just now".to_string()
    } else if elapsed < 3600 {
        let mins = elapsed / 60;
        if mins == 1 {
            "checked 1 minute ago".to_string()
        } else {
            format!("checked {mins} minutes ago")
        }
    } else if elapsed < 86_400 {
        let hours = elapsed / 3600;
        if hours == 1 {
            "checked 1 hour ago".to_string()
        } else {
            format!("checked {hours} hours ago")
        }
    } else {
        let days = elapsed / 86_400;
        if days == 1 {
            "checked yesterday".to_string()
        } else {
            format!("checked {days} days ago")
        }
    }
}

#[cfg(test)]
pub(crate) fn sample_list(entries: &[(&str, bool, bool, &str)]) -> Vec<u8> {
    // (tag, draft, prerelease flag, body)
    let items: Vec<Value> = entries
        .iter()
        .map(|(tag, draft, pre, body)| {
            serde_json::json!({
                "tag_name": tag,
                "draft": draft,
                "prerelease": pre,
                "body": body,
                "html_url": format!("https://github.com/bayshores/und/releases/tag/{tag}"),
                "assets": [],
            })
        })
        .collect();
    serde_json::to_vec(&items).unwrap()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn current(text: &str) -> Version {
        Version::parse(text).unwrap()
    }

    #[test]
    fn the_newest_release_newer_than_this_version_is_offered() {
        let list = parse_releases(&sample_list(&[
            ("v0.3.0", false, false, "new things"),
            ("v0.2.0", false, false, ""),
            ("v0.1.0", false, false, ""),
        ]))
        .unwrap();
        let found = newest(&list, &current("0.2.0"), false).unwrap();
        assert_eq!(found.tag, "v0.3.0");
        assert_eq!(found.notes, "new things");
    }

    #[test]
    fn the_same_or_an_older_version_offers_nothing() {
        let list = parse_releases(&sample_list(&[
            ("v0.2.0", false, false, ""),
            ("v0.1.0", false, false, ""),
        ]))
        .unwrap();
        assert!(newest(&list, &current("0.2.0"), false).is_none());
        assert!(newest(&list, &current("0.2.1"), false).is_none());
    }

    #[test]
    fn versions_are_compared_as_numbers_not_as_text() {
        let list = parse_releases(&sample_list(&[
            ("v0.10.0", false, false, ""),
            ("v0.9.0", false, false, ""),
        ]))
        .unwrap();
        assert_eq!(
            newest(&list, &current("0.9.0"), false).unwrap().tag,
            "v0.10.0"
        );
    }

    #[test]
    fn a_pre_release_is_skipped_unless_the_setting_asks_for_it() {
        let list = parse_releases(&sample_list(&[
            ("v0.3.0-rc.1", false, true, ""),
            ("v0.2.0", false, true, ""),
        ]))
        .unwrap();
        assert!(newest(&list, &current("0.2.0"), false).is_none());
        assert_eq!(
            newest(&list, &current("0.2.0"), true).unwrap().tag,
            "v0.3.0-rc.1"
        );
        // GitHub's own flag counts too, for every version.
        let list = parse_releases(&sample_list(&[("v1.1.0", false, true, "")])).unwrap();
        assert!(newest(&list, &current("1.0.0"), false).is_none());
        let list = parse_releases(&sample_list(&[("v0.3.0", false, true, "")])).unwrap();
        assert!(newest(&list, &current("0.2.0"), false).is_none());
        let list = parse_releases(&sample_list(&[("v0.3.0", false, false, "")])).unwrap();
        assert!(newest(&list, &current("0.2.0"), false).is_some());
    }

    #[test]
    fn build_metadata_does_not_make_a_version_newer() {
        let list = parse_releases(&sample_list(&[("v0.2.0+1", false, false, "")])).unwrap();
        assert!(newest(&list, &current("0.2.0"), false).is_none());
        assert!(newest(&list, &current("0.2.0+5"), false).is_none());
        assert_eq!(
            list[0].version.to_string(),
            "0.2.0",
            "the file names use no build metadata"
        );
        let list = parse_releases(&sample_list(&[("v0.2.1+7", false, false, "")])).unwrap();
        assert!(newest(&list, &current("0.2.0+9"), false).is_some());
    }

    #[test]
    fn drafts_and_tags_that_are_no_version_are_left_out() {
        let list = parse_releases(&sample_list(&[
            ("v0.4.0", true, false, ""),
            ("nightly", false, false, ""),
            ("v0.3.0", false, false, ""),
        ]))
        .unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].tag, "v0.3.0");
    }

    #[test]
    fn an_answer_that_is_not_a_list_is_refused() {
        assert!(parse_releases(b"{\"message\":\"rate limit\"}").is_none());
        assert!(parse_releases(b"not json").is_none());
        assert_eq!(parse_releases(b"[]").unwrap().len(), 0);
    }

    #[test]
    fn the_text_of_a_release_is_cleaned_and_cut_before_it_is_shown() {
        let notes = format!(
            "## New\u{1b}[31m red\u{1b}[0m\n- a\u{202e}b\u{200b}c\u{7}\n- {}\n",
            "x".repeat(500)
        );
        let lines = whats_new(&notes, 5);
        assert_eq!(lines[0], "New red");
        assert_eq!(lines[1], "abc");
        assert!(
            lines[2].chars().count() <= 200 && lines[2].ends_with('…'),
            "{}",
            lines[2]
        );
        assert!(lines.iter().all(|l| !l.chars().any(char::is_control)));
    }

    #[test]
    fn the_first_lines_of_the_text_say_what_is_new() {
        let notes = "## What is new\n\n- **A tray** for code\n- Updates from settings\n- More\n";
        assert_eq!(
            whats_new(notes, 3),
            ["A tray for code", "Updates from settings", "More"]
        );
        assert!(whats_new("", 3).is_empty());
        assert!(whats_new(notes, 0).is_empty());
    }

    #[test]
    fn a_download_table_at_the_top_is_skipped_in_favor_of_whats_new() {
        let notes = "\
Early alpha: und works, and parts of it will still change.

## Download

| Your computer | Download |
|---|---|
| Mac (Apple Silicon or Intel) | [und-mac.dmg](https://github.com/bayshores/und/releases/download/v0.2.2/und-mac.dmg) |
| Windows (64-bit) | [und-windows-x64.msi](https://github.com/bayshores/und/releases/download/v0.2.2/und-windows-x64.msi) |
| Linux (AppImage) | [und-linux-x64.AppImage](https://github.com/bayshores/und/releases/download/v0.2.2/und-linux-x64.AppImage) |
| Linux (Ubuntu / Debian .deb) | [und-linux-x64.deb](https://github.com/bayshores/und/releases/download/v0.2.2/und-linux-x64.deb) |

You only need one file for the desktop app. The `und-cli-*` files below are for the command line, and `SHA256SUMS` checks downloads.

---

## What's new

- **Plain release files** for Mac, Windows, and Linux
- Faster map layout on large repos
- Full notes in the [changelog](https://github.com/bayshores/und/blob/main/CHANGELOG.md)

## What to know before you try it

- Ignored because it is in a later section
";
        let lines = whats_new(notes, 4);
        assert_eq!(
            lines,
            [
                "Plain release files for Mac, Windows, and Linux",
                "Faster map layout on large repos",
                "Full notes in the changelog",
            ]
        );
        assert!(lines.iter().all(|l| !l.contains('|')));
        assert!(lines.iter().all(|l| !l.contains("https://")));
    }

    #[test]
    fn fallback_without_whats_new_still_drops_tables_rules_and_link_urls() {
        let notes = "\
| Your computer | Download |
|---|---|
| Mac | [und-mac.dmg](https://example.com/und-mac.dmg) |

---

- Fixed [startup crash](https://example.com/issues/1) on Windows
- Added [Wiki](https://en.wikipedia.org/wiki/Rust_(programming_language)) link
";
        assert_eq!(
            whats_new(notes, 4),
            ["Fixed startup crash on Windows", "Added Wiki link",]
        );
    }

    #[test]
    fn parse_changelog_markdown_extracts_sections_summaries_wrapped_bullets_and_sorts_newest_first()
    {
        let md = "\
# Changelog

All notable changes are listed here.

## 0.1.0 (2026-12-01)

First alpha release
across two lines.

### Highlights

- Initial [map](https://example.com/map) view with **bold** labels
  and wrapped continuation text.
- Runs `und scan` cleanly.

## 0.2.0 (2026-12-03)

Second release.

**Desktop polish**

- Fixed \u{1b}[31mred\u{1b}[0m \u{202e}bidi text\u{7}
  on macOS.

---

| Ignored | Table |
|---|---|
| a | b |

**CLI**

- Faster scans
";
        let entries = parse_changelog_markdown(md);
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].version, Version::new(0, 2, 0));
        assert_eq!(entries[0].tag, "v0.2.0");
        assert_eq!(entries[0].date.as_deref(), Some("2026-12-03"));
        assert_eq!(entries[0].summary.as_deref(), Some("Second release."));
        assert_eq!(entries[0].sections.len(), 2);
        assert_eq!(
            entries[0].sections[0],
            ChangelogSection {
                heading: Some("Desktop polish".to_string()),
                items: vec!["Fixed red bidi text on macOS.".to_string()],
            }
        );
        assert_eq!(
            entries[0].sections[1],
            ChangelogSection {
                heading: Some("CLI".to_string()),
                items: vec!["Faster scans".to_string()],
            }
        );

        assert_eq!(entries[1].version, Version::new(0, 1, 0));
        assert_eq!(
            entries[1].summary.as_deref(),
            Some("First alpha release across two lines.")
        );
        assert_eq!(
            entries[1].sections,
            vec![ChangelogSection {
                heading: Some("Highlights".to_string()),
                items: vec![
                    "Initial map view with bold labels and wrapped continuation text.".to_string(),
                    "Runs und scan cleanly.".to_string(),
                ],
            }]
        );
    }

    #[test]
    fn bundled_changelog_parses_real_repo_changelog_newest_first() {
        let entries = bundled_changelog();
        assert!(
            entries.len() >= 6,
            "expected real releases: {}",
            entries.len()
        );
        for pair in entries.windows(2) {
            assert!(
                pair[0].version > pair[1].version,
                "not sorted newest-first: {} vs {}",
                pair[0].version,
                pair[1].version
            );
        }
        let v024 = entries
            .iter()
            .find(|e| e.version == Version::new(0, 2, 4))
            .expect("0.2.4 entry");
        assert_eq!(v024.tag, "v0.2.4");
        assert_eq!(v024.date.as_deref(), Some("2026-12-04"));
        assert!(v024.summary.as_deref().unwrap().contains("macOS"));
        assert_eq!(v024.sections.len(), 1);
        assert_eq!(v024.sections[0].heading, None);
        assert_eq!(v024.sections[0].items.len(), 1);

        let v023 = entries
            .iter()
            .find(|e| e.version == Version::new(0, 2, 3))
            .expect("0.2.3 entry");
        assert_eq!(v023.sections.len(), 4);
        assert_eq!(
            v023.sections[0].heading.as_deref(),
            Some("Liquid Glass desktop UI and bespoke 3D views")
        );
        for entry in &entries {
            if let Some(summary) = &entry.summary {
                assert!(!summary.chars().any(char::is_control));
                assert!(!summary.contains("]("));
            }
            for sec in &entry.sections {
                for item in &sec.items {
                    assert!(!item.chars().any(char::is_control));
                    assert!(!item.contains("]("));
                    assert!(!item.contains("**"));
                }
            }
        }
    }

    #[test]
    fn changelog_from_release_skips_tables_html_urls_and_stops_before_what_to_know() {
        let release = Release {
            version: Version::parse("0.3.0+42").unwrap(),
            tag: "v0.3.0".to_string(),
            prerelease: false,
            notes: "\
**Version 0.3.0, 2026-12-18.** Early alpha: und works.

## Download

| Your computer | Download |
|---|---|
| Mac | [und-mac.dmg](https://github.com/bayshores/und/releases/download/v0.3.0/und-mac.dmg) |

---

<details>
<summary>Checksums</summary>
</details>

## What's new

- **Structured changelogs** with [release notes](https://github.com/bayshores/und/blob/main/CHANGELOG.md)
- Smarter \u{1b}[32mauto-update\u{1b}[0m retry when idle (https://github.com/bayshores/und/pull/99)

**Full Changelog**: https://github.com/bayshores/und/compare/v0.2.4...v0.3.0

The full list is in the [changelog](https://github.com/bayshores/und/blob/main/CHANGELOG.md).

## What to know before you try it

- Should never appear in the changelog
"
            .to_string(),
            assets: Vec::new(),
            page: "https://github.com/bayshores/und/releases/tag/v0.3.0".to_string(),
        };

        let entry = changelog_from_release(&release);
        assert_eq!(entry.version, Version::new(0, 3, 0));
        assert_eq!(entry.tag, "v0.3.0");
        assert_eq!(entry.date.as_deref(), Some("2026-12-18"));
        assert_eq!(
            entry.page.as_deref(),
            Some("https://github.com/bayshores/und/releases/tag/v0.3.0")
        );
        assert_eq!(entry.sections.len(), 1);
        assert_eq!(
            entry.sections[0].items,
            vec![
                "Structured changelogs with release notes".to_string(),
                "Smarter auto-update retry when idle".to_string(),
            ]
        );
        for item in &entry.sections[0].items {
            assert!(!item.contains("https://"));
            assert!(!item.contains('|'));
            assert!(!item.chars().any(char::is_control));
        }
    }

    #[test]
    fn changelog_from_release_fallback_without_whats_new_still_cleans_body() {
        let release = Release {
            version: Version::new(0, 3, 1),
            tag: "v0.3.1".to_string(),
            prerelease: false,
            notes: "\
## Download

| OS | File |
|---|---|
| Mac | [dmg](https://example.com/mac.dmg) |

---

<details>
</details>

- Fixed crash https://example.com/issue/12
- Added dark glass polish

## What to know before you try it

- Ignored warning
"
            .to_string(),
            assets: Vec::new(),
            page: String::new(),
        };
        let entry = changelog_from_release(&release);
        assert_eq!(entry.page, None);
        assert_eq!(entry.sections.len(), 1);
        assert_eq!(
            entry.sections[0].items,
            vec![
                "Fixed crash".to_string(),
                "Added dark glass polish".to_string(),
            ]
        );
    }

    #[test]
    fn merged_changelog_deduplicates_prefers_richer_bundled_copies_page_and_respects_prereleases() {
        let bundled = vec![
            ChangelogEntry {
                version: Version::new(0, 2, 4),
                tag: "v0.2.4".to_string(),
                date: Some("2026-12-04".to_string()),
                summary: Some("Bundled summary.".to_string()),
                sections: vec![ChangelogSection {
                    heading: Some("Fixes".to_string()),
                    items: vec!["Detailed bundled fix".to_string()],
                }],
                page: None,
            },
            ChangelogEntry {
                version: Version::new(0, 2, 0),
                tag: "v0.2.0".to_string(),
                date: Some("2026-12-03".to_string()),
                summary: None,
                sections: Vec::new(),
                page: None,
            },
        ];

        let live = parse_releases(&sample_list(&[
            (
                "v0.3.0",
                false,
                false,
                "## What's new\n- Brand new live release",
            ),
            ("v0.3.1-rc.1", false, true, "## What's new\n- Preview build"),
            (
                "v0.2.4+7",
                false,
                false,
                "## What's new\n- Shorter live note",
            ),
            (
                "v0.2.0",
                false,
                false,
                "## What's new\n- Live item one\n- Live item two",
            ),
        ]))
        .unwrap();

        let stable = merged_changelog(&live, &bundled, false);
        let versions: Vec<String> = stable.iter().map(|e| e.version.to_string()).collect();
        assert_eq!(versions, ["0.3.0", "0.2.4", "0.2.0"]);

        // Newer live release is included at top.
        assert_eq!(stable[0].sections[0].items, ["Brand new live release"]);
        assert_eq!(
            stable[0].page.as_deref(),
            Some("https://github.com/bayshores/und/releases/tag/v0.3.0")
        );

        // Matching version keeps richer bundled sections/date and copies live page URL.
        assert_eq!(stable[1].summary.as_deref(), Some("Bundled summary."));
        assert_eq!(stable[1].sections[0].heading.as_deref(), Some("Fixes"));
        assert_eq!(stable[1].sections[0].items, ["Detailed bundled fix"]);
        assert_eq!(
            stable[1].page.as_deref(),
            Some("https://github.com/bayshores/und/releases/tag/v0.2.4+7")
        );

        // Sparse bundled stub yields to richer live notes while preserving bundled date.
        assert_eq!(stable[2].date.as_deref(), Some("2026-12-03"));
        assert_eq!(
            stable[2].sections[0].items,
            ["Live item one", "Live item two"]
        );

        // Including prereleases brings in 0.3.1-rc.1 at the very top.
        let with_pre = merged_changelog(&live, &bundled, true);
        let pre_versions: Vec<String> = with_pre.iter().map(|e| e.version.to_string()).collect();
        assert_eq!(pre_versions, ["0.3.1-rc.1", "0.3.0", "0.2.4", "0.2.0"]);
    }

    #[test]
    fn last_checked_words_formats_plain_lowercase_english() {
        let now = 1_800_000_000;
        assert_eq!(last_checked_words(None, now), "not checked yet");
        assert_eq!(last_checked_words(Some(now), now), "checked just now");
        assert_eq!(last_checked_words(Some(now + 100), now), "checked just now");
        assert_eq!(last_checked_words(Some(now - 59), now), "checked just now");
        assert_eq!(
            last_checked_words(Some(now - 60), now),
            "checked 1 minute ago"
        );
        assert_eq!(
            last_checked_words(Some(now - 12 * 60), now),
            "checked 12 minutes ago"
        );
        assert_eq!(
            last_checked_words(Some(now - 3600), now),
            "checked 1 hour ago"
        );
        assert_eq!(
            last_checked_words(Some(now - 3 * 3600), now),
            "checked 3 hours ago"
        );
        assert_eq!(
            last_checked_words(Some(now - 86_400), now),
            "checked yesterday"
        );
        assert_eq!(
            last_checked_words(Some(now - 4 * 86_400), now),
            "checked 4 days ago"
        );
    }
}
