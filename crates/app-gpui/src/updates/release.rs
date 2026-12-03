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

/// The first lines of a release's text, for the notice: at most `lines`
/// non-empty lines, headings and list marks taken off, terminal escape
/// codes and signs that change the direction of text taken out, and each
/// line cut at `LONGEST_LINE` signs. The text comes from the internet.
pub fn whats_new(notes: &str, lines: usize) -> Vec<String> {
    und_core::explain::strip_controls(notes)
        .lines()
        .map(|line| {
            let line = line
                .trim()
                .trim_start_matches('#')
                .trim_start_matches(['-', '*'])
                .trim()
                .replace("**", "");
            if line.chars().count() > LONGEST_LINE {
                let kept: String = line.chars().take(LONGEST_LINE - 1).collect();
                format!("{}…", kept.trim_end())
            } else {
                line
            }
        })
        .filter(|line| !line.is_empty())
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
            ["What is new", "A tray for code", "Updates from settings"]
        );
        assert!(whats_new("", 3).is_empty());
    }
}
