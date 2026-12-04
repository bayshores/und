//! The list of releases of und on GitHub, read from its JSON, and the
//! choice of the newest one worth offering.

use semver::Version;
use serde_json::Value;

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
}
