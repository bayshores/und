//! Canonical label disambiguation and path/text truncation helpers shared across
//! core and UI views.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use super::GENERIC_FOLDERS;

/// Disambiguate colliding display labels across `(base_label, relative_path, optional_hint)`
/// triples.
///
/// Unique labels (compared case-insensitively) are returned unchanged. When two or more items
/// share the same base label, each colliding item receives the shortest unique qualifier
/// (`"<label> · <qualifier>"`), preferring:
/// 1. distinct non-path hints (such as symbol or part names) when every colliding item has one,
/// 2. innermost non-generic folder name (e.g. `app-gpui` vs `core`),
/// 3. progressively deeper trailing folder suffixes (`made/week1` vs `practice/week1`),
/// 4. file names when colliding items share the same folder (`utils.ts` vs `helpers.ts`),
/// 5. per-item best-effort fallback.
pub fn disambiguate_labels_with_hints(items: &[(&str, &str, Option<&str>)]) -> Vec<String> {
    if items.is_empty() {
        return Vec::new();
    }

    let mut groups: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    for (idx, (label, _, _)) in items.iter().enumerate() {
        groups
            .entry(label.trim().to_ascii_lowercase())
            .or_default()
            .push(idx);
    }

    let mut out: Vec<String> = items
        .iter()
        .map(|(label, _, _)| (*label).to_string())
        .collect();
    for indices in groups.values() {
        if indices.len() < 2 {
            continue;
        }

        // Pass 0: distinct non-path hints (e.g. symbol or part names).
        let hints: Vec<&str> = indices
            .iter()
            .map(|&idx| {
                let (label, path, hint) = items[idx];
                match hint.map(str::trim) {
                    Some(h)
                        if !h.is_empty()
                            && h != path
                            && !h.eq_ignore_ascii_case(label.trim())
                            && !h.contains('/') =>
                    {
                        h
                    }
                    _ => "",
                }
            })
            .collect();
        if all_unique_and_nonempty_str(&hints) {
            for (&idx, hint) in indices.iter().zip(hints) {
                out[idx] = format!("{} · {}", items[idx].0, hint);
            }
            continue;
        }

        let paths: Vec<&str> = indices.iter().map(|&idx| items[idx].1).collect();
        let qualifiers = shortest_unique_qualifiers(&paths);
        for (&idx, qualifier) in indices.iter().zip(qualifiers) {
            if !qualifier.is_empty() {
                out[idx] = format!("{} · {}", items[idx].0, qualifier);
            }
        }
    }
    out
}

/// Disambiguate colliding display labels across a list of `(base_label, relative_path)` pairs.
///
/// Unique labels (compared case-insensitively) are returned unchanged. When two or more items
/// share the same base label, each colliding item receives the shortest unique folder suffix
/// (`"<label> · <folder>"`), preferring a meaningful non-generic folder name, then expanding
/// trailing folder segments, and falling back to the file name when two colliding items share
/// the exact same folder.
pub fn disambiguate_labels(items: &[(String, String)]) -> Vec<String> {
    let borrowed: Vec<(&str, &str, Option<&str>)> = items
        .iter()
        .map(|(label, path)| (label.as_str(), path.as_str(), None))
        .collect();
    disambiguate_labels_with_hints(&borrowed)
}

/// Disambiguate colliding file names across `(file_name, relative_path)` pairs.
///
/// Unique file names (compared case-insensitively) stay as-is (`"store.ts"`).
/// When two or more entries share the same file name, each colliding item gets
/// the shortest unique folder prefix (`"core/types.ts"` vs `"dashboard/types.ts"`).
pub fn disambiguate_file_names(items: &[(&str, &str)]) -> Vec<String> {
    if items.is_empty() {
        return Vec::new();
    }
    let mut groups: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    for (idx, (name, _)) in items.iter().enumerate() {
        groups
            .entry(name.trim().to_ascii_lowercase())
            .or_default()
            .push(idx);
    }
    let mut out: Vec<String> = items.iter().map(|(name, _)| (*name).to_string()).collect();
    for indices in groups.values() {
        if indices.len() < 2 {
            continue;
        }
        let paths: Vec<&str> = indices.iter().map(|&idx| items[idx].1).collect();
        let qualifiers = shortest_unique_qualifiers(&paths);
        for (&idx, qualifier) in indices.iter().zip(qualifiers) {
            let name = items[idx].0;
            if qualifier.is_empty() || qualifier == name {
                continue;
            }
            if qualifier.ends_with(&format!("/{name}")) {
                out[idx] = qualifier;
            } else {
                out[idx] = format!("{qualifier}/{name}");
            }
        }
    }
    out
}

fn all_unique_and_nonempty_str(candidates: &[&str]) -> bool {
    if candidates.iter().any(|c| c.is_empty()) {
        return false;
    }
    let unique: BTreeSet<String> = candidates.iter().map(|c| c.to_ascii_lowercase()).collect();
    unique.len() == candidates.len()
}

fn all_unique_and_nonempty(candidates: &[String]) -> bool {
    if candidates.iter().any(String::is_empty) {
        return false;
    }
    let unique: BTreeSet<String> = candidates.iter().map(|c| c.to_ascii_lowercase()).collect();
    unique.len() == candidates.len()
}

/// Computes the shortest unique folder (or file-name) qualifier for each path in a colliding group.
fn shortest_unique_qualifiers(paths: &[&str]) -> Vec<String> {
    let normalized_paths: Vec<String> = paths.iter().map(|p| p.replace('\\', "/")).collect();

    let dir_segments: Vec<Vec<&str>> = normalized_paths
        .iter()
        .map(|normalized| {
            let trimmed = normalized.trim_matches('/');
            let mut parts: Vec<&str> = trimmed.split('/').filter(|seg| !seg.is_empty()).collect();
            if !parts.is_empty() {
                parts.pop(); // drop file name, keep parent folders
            }
            parts
        })
        .collect();

    let file_names: Vec<&str> = normalized_paths
        .iter()
        .map(|normalized| normalized.rsplit('/').next().unwrap_or(normalized.as_str()))
        .collect();

    // Pass 1: innermost non-generic folder name (e.g. `app-gpui` vs `core`).
    let meaningful: Vec<String> = dir_segments
        .iter()
        .map(|segs| {
            segs.iter()
                .rev()
                .find(|seg| !GENERIC_FOLDERS.contains(&seg.to_ascii_lowercase().as_str()))
                .map(|seg| (*seg).to_string())
                .unwrap_or_default()
        })
        .collect();
    if all_unique_and_nonempty(&meaningful) {
        return meaningful;
    }

    // Pass 2: progressively deeper trailing folder suffixes (`a`, `b/a`, ...).
    let max_depth = dir_segments.iter().map(Vec::len).max().unwrap_or(0);
    for depth in 1..=max_depth {
        let suffixes: Vec<String> = dir_segments
            .iter()
            .map(|segs| {
                if segs.is_empty() {
                    String::new()
                } else {
                    let start = segs.len().saturating_sub(depth);
                    segs[start..].join("/")
                }
            })
            .collect();
        if all_unique_and_nonempty(&suffixes) {
            return suffixes;
        }
    }

    // Pass 3: file names when colliding labels live in the same folder (e.g. `utils.ts` vs `helpers.ts`).
    if all_unique_and_nonempty_str(&file_names) {
        return file_names.into_iter().map(ToOwned::to_owned).collect();
    }

    // Pass 4: O(K) per-item best-effort fallback (preferring unique meaningful folder,
    // else unique directory path, else normalized relative path).
    let mut meaningful_counts: HashMap<String, usize> = HashMap::new();
    for m in &meaningful {
        if !m.is_empty() {
            *meaningful_counts.entry(m.to_ascii_lowercase()).or_insert(0) += 1;
        }
    }
    let dir_joined: Vec<String> = dir_segments.iter().map(|segs| segs.join("/")).collect();
    let mut dir_counts: HashMap<String, usize> = HashMap::new();
    for dir in &dir_joined {
        if !dir.is_empty() {
            *dir_counts.entry(dir.to_ascii_lowercase()).or_insert(0) += 1;
        }
    }

    normalized_paths
        .into_iter()
        .enumerate()
        .map(|(i, normalized)| {
            if !meaningful[i].is_empty()
                && meaningful_counts
                    .get(&meaningful[i].to_ascii_lowercase())
                    .copied()
                    == Some(1)
            {
                return meaningful[i].clone();
            }
            if !dir_joined[i].is_empty()
                && dir_counts.get(&dir_joined[i].to_ascii_lowercase()).copied() == Some(1)
            {
                return dir_joined[i].clone();
            }
            normalized
        })
        .collect()
}

/// Truncates `text` to at most `max_chars` characters, appending `…` when shortened.
pub fn truncate_ellipsis(text: &str, max_chars: usize) -> String {
    if max_chars == 0 {
        return String::new();
    }
    if text.chars().count() <= max_chars {
        return text.to_string();
    }
    if max_chars == 1 {
        return "…".to_string();
    }
    let keep = max_chars - 1;
    let end = text
        .char_indices()
        .nth(keep)
        .map(|(idx, _)| idx)
        .unwrap_or(text.len());
    format!("{}…", text[..end].trim_end())
}

/// Shortens a file path to at most `max_chars` characters by replacing the middle
/// with `…`, keeping the leading context and trailing folder/file name legible.
pub fn middle_truncate_path(path: &str, max_chars: usize) -> String {
    if max_chars == 0 {
        return String::new();
    }
    let normalized = path.replace('\\', "/");
    let total_chars = normalized.chars().count();
    if total_chars <= max_chars {
        return normalized;
    }
    if max_chars == 1 {
        return "…".to_string();
    }
    if max_chars <= 4 {
        let chars: Vec<char> = normalized.chars().collect();
        let tail: String = chars[chars.len() - (max_chars - 1)..].iter().collect();
        return format!("…{tail}");
    }

    // Segment-aware truncation first: preserve clean path boundaries (`first/…/parent/file`
    // or `first/…/file` or `…/parent/file`) whenever they fit within `max_chars`.
    let segments: Vec<&str> = normalized.split('/').filter(|s| !s.is_empty()).collect();
    if segments.len() >= 3 {
        let first = segments[0];
        let first_len = first.chars().count();
        let tail_two = format!(
            "{}/{}",
            segments[segments.len() - 2],
            segments[segments.len() - 1]
        );
        let tail_two_len = tail_two.chars().count();
        if first_len + 3 + tail_two_len <= max_chars {
            return format!("{first}/…/{tail_two}");
        }
    }
    if segments.len() >= 2 {
        let first = segments[0];
        let first_len = first.chars().count();
        let file_name = segments[segments.len() - 1];
        let file_len = file_name.chars().count();
        if first_len <= max_chars / 2 && first_len + 3 + file_len <= max_chars {
            return format!("{first}/…/{file_name}");
        }
    }
    if segments.len() >= 3 {
        let tail_two = format!(
            "{}/{}",
            segments[segments.len() - 2],
            segments[segments.len() - 1]
        );
        if 2 + tail_two.chars().count() <= max_chars {
            return format!("…/{tail_two}");
        }
    }
    if segments.len() >= 2 {
        let file_name = segments[segments.len() - 1];
        if 2 + file_name.chars().count() <= max_chars {
            return format!("…/{file_name}");
        }
    }

    // Character-level fallback when even a single segment is longer than `max_chars`.
    let budget = max_chars - 1; // 1 char reserved for `…`
    let norm_chars: Vec<char> = normalized.chars().collect();
    let mut tail_len = (budget * 2).div_ceil(3);
    let mut head_len = budget.saturating_sub(tail_len);

    let tail_start_raw = norm_chars.len() - tail_len;
    if let Some(rel_slash) = norm_chars[tail_start_raw..].iter().position(|&c| c == '/') {
        let snapped_tail_len = norm_chars.len() - (tail_start_raw + rel_slash);
        if snapped_tail_len >= budget / 2 && snapped_tail_len <= budget.saturating_sub(2) {
            tail_len = snapped_tail_len;
            head_len = budget - tail_len;
        }
    }

    let head: String = norm_chars[..head_len].iter().collect();
    let tail: String = norm_chars[norm_chars.len() - tail_len..].iter().collect();
    format!("{head}…{tail}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn disambiguate_labels_only_suffixes_colliding_items() {
        let items = vec![
            ("helpers".to_string(), "frontend/src/utils.ts".to_string()),
            ("helpers".to_string(), "backend/src/utils.py".to_string()),
            (
                "toolbar".to_string(),
                "frontend/src/toolbar.tsx".to_string(),
            ),
        ];
        assert_eq!(
            disambiguate_labels(&items),
            vec![
                "helpers · frontend".to_string(),
                "helpers · backend".to_string(),
                "toolbar".to_string(),
            ]
        );

        // Nested collisions with same immediate parent expand to shortest unique suffix.
        let nested = vec![
            ("words".to_string(), "made/week1/words.py".to_string()),
            ("words".to_string(), "practice/week1/words.py".to_string()),
        ];
        assert_eq!(
            disambiguate_labels(&nested),
            vec![
                "words · made/week1".to_string(),
                "words · practice/week1".to_string(),
            ]
        );

        // Collisions inside the same folder fall back to file names.
        let same_dir = vec![
            ("helpers".to_string(), "src/utils.ts".to_string()),
            ("helpers".to_string(), "src/helpers.ts".to_string()),
        ];
        assert_eq!(
            disambiguate_labels(&same_dir),
            vec![
                "helpers · utils.ts".to_string(),
                "helpers · helpers.ts".to_string(),
            ]
        );
    }

    #[test]
    fn middle_truncate_path_preserves_ends_and_bounds_length() {
        assert_eq!(middle_truncate_path("src/api.ts", 20), "src/api.ts");
        assert_eq!(middle_truncate_path("src/api.ts", 0), "");
        assert_eq!(middle_truncate_path("src/api.ts", 1), "…");

        let long = "crates/app-gpui/src/views/settings/themes.rs";
        let cut = middle_truncate_path(long, 26);
        assert!(
            cut.chars().count() <= 26,
            "got {} chars: {cut}",
            cut.chars().count()
        );
        assert!(cut.contains('…'));
        assert!(cut.ends_with("themes.rs"), "tail lost in: {cut}");
        assert!(cut.starts_with("crates"), "head lost in: {cut}");

        let quiz_path = "crates/app-gpui/src/views/quiz_sheet.rs";
        let quiz_cut = middle_truncate_path(quiz_path, 30);
        assert!(quiz_cut.ends_with("views/quiz_sheet.rs"), "{quiz_cut}");
        assert!(quiz_cut.chars().count() <= 30, "{quiz_cut}");
    }

    #[test]
    fn disambiguate_with_hints_and_truncate_ellipsis() {
        let hinted = disambiguate_labels_with_hints(&[
            ("scans", "crates/core/src/scan.rs", Some("scan_repo")),
            ("scans", "crates/cli/src/scan.rs", Some("scan_diff")),
            ("data store", "crates/core/src/store.rs", Some("Store")),
        ]);
        assert_eq!(
            hinted,
            vec!["scans · scan_repo", "scans · scan_diff", "data store"]
        );

        let fallback_folder = disambiguate_labels_with_hints(&[
            (
                "scans",
                "crates/core/src/scan.rs",
                Some("crates/core/src/scan.rs"),
            ),
            (
                "scans",
                "crates/cli/src/scan.rs",
                Some("crates/cli/src/scan.rs"),
            ),
        ]);
        assert_eq!(fallback_folder, vec!["scans · core", "scans · cli"]);

        assert_eq!(truncate_ellipsis("view · app-gpui", 28), "view · app-gpui");
        assert_eq!(truncate_ellipsis("hello", 0), "");
        assert_eq!(truncate_ellipsis("hello", 1), "…");
        let clipped = truncate_ellipsis("super-long-module-name · another-folder", 20);
        assert!(clipped.ends_with('…'));
        assert!(clipped.chars().count() <= 20);
    }

    #[test]
    fn disambiguate_file_names_uses_shortest_unique_folder_prefix() {
        let items = [
            ("types.ts", "packages/core/src/types.ts"),
            ("types.ts", "packages/dashboard/src/types.ts"),
            ("store.ts", "packages/core/src/store.ts"),
        ];
        assert_eq!(
            disambiguate_file_names(&items),
            vec!["core/types.ts", "dashboard/types.ts", "store.ts"]
        );
    }
}
