//! Project Story persistence, synthesis, validation, and conceptual feature stages.

use std::collections::HashSet;

use anyhow::Result;
use serde_json::Value;

use super::{
    clean_text, cut, read_meta_json, write_meta_json, Dropped, ExplainReport, Explained, Facts,
    Feature, FeatureBody, FeatureStage, ProjectStory, Stop, StoryChapter, QUOTE_LIMIT,
};
use crate::store::Store;

/// The `Store::meta` key holding the project's `ProjectStory` JSON.
pub const STORY_META_KEY: &str = "explain_story";
/// Limits for `ProjectStory`, `StoryChapter`, and `FeatureStage`.
pub const STORY_WHAT_LIMIT: usize = 360;
pub const CHAPTER_TITLE_LIMIT: usize = 80;
pub const CHAPTER_SUMMARY_LIMIT: usize = 360;
pub const CHAPTERS_KEPT: usize = 5;
pub const PITCH_SENTENCE_LIMIT: usize = 240;
pub const STAGES_KEPT: usize = 5;
pub const STAGE_TITLE_LIMIT: usize = 80;
pub const STAGE_SUMMARY_LIMIT: usize = 280;

impl FeatureBody {
    /// Returns the stored conceptual stages if present, or synthesizes 1 to 5
    /// sensible stages from `way` stops so older `.und` caches work out of the box.
    pub fn effective_stages(&self) -> Vec<FeatureStage> {
        if !self.stages.is_empty() {
            let max_len = self.way.len();
            return self
                .stages
                .iter()
                .map(|stage| {
                    let start = stage.stop_range.0.min(max_len);
                    let end = stage.stop_range.1.clamp(start, max_len);
                    FeatureStage {
                        title: stage.title.clone(),
                        summary: stage.summary.clone(),
                        functions: stage.functions.clone(),
                        stop_range: (start, end),
                    }
                })
                .collect();
        }
        synthesize_stages_from_way(&self.way)
    }
}

impl Feature {
    /// Conceptual stages for this feature's layered walkthrough, falling back
    /// to auto-synthesized stages from `way` (or a single summary stage when
    /// no way is stored yet).
    pub fn effective_stages(&self) -> Vec<FeatureStage> {
        let stages = self.body.effective_stages();
        if !stages.is_empty() {
            return stages;
        }
        if self.body.functions.is_empty() {
            return Vec::new();
        }
        vec![FeatureStage {
            title: self.name.to_lowercase(),
            summary: self.about.clone(),
            functions: self.body.functions.clone(),
            stop_range: (0, 0),
        }]
    }
}

impl Explained {
    /// Builds a cohesive `ProjectStory` from this `Explained` value when an
    /// older `.und` cache (or simpler agent answer) did not store an explicit
    /// `ProjectStory`.
    pub fn synthesize_story(&self) -> ProjectStory {
        let ordered: Vec<&Feature> = {
            let mut list: Vec<&Feature> = Vec::new();
            for key in &self.recipe.order {
                if let Some(f) = self.features.iter().find(|f| &f.key == key) {
                    list.push(f);
                }
            }
            for f in &self.features {
                if !list.iter().any(|existing| existing.key == f.key) {
                    list.push(f);
                }
            }
            list
        };

        let what_it_is = if !self.summary.trim().is_empty() {
            self.summary.trim().trim_end_matches('.').to_string()
        } else if let Some(first) = ordered.first() {
            first.about.trim().trim_end_matches('.').to_string()
        } else {
            String::new()
        };

        let chapters: Vec<StoryChapter> = ordered
            .iter()
            .take(CHAPTERS_KEPT)
            .map(|feature| StoryChapter {
                title: feature.name.to_lowercase(),
                summary: feature.about.trim().trim_end_matches('.').to_string(),
                features: vec![feature.key.clone()],
                files: feature.files.iter().take(4).cloned().collect(),
                visual_hint: None,
            })
            .collect();

        let mut pitch_30s: Vec<String> = Vec::new();
        if !what_it_is.is_empty() {
            pitch_30s.push(what_it_is.clone());
        }
        if !ordered.is_empty() {
            let names: Vec<String> = ordered
                .iter()
                .take(4)
                .map(|f| f.name.to_lowercase())
                .collect();
            let listed = match names.as_slice() {
                [one] => one.clone(),
                [first @ .., last] => format!("{} and {last}", first.join(", ")),
                [] => String::new(),
            };
            if !listed.is_empty() {
                pitch_30s.push(format!("its main parts focus on {listed}"));
            }
        }
        if let Some(lead) = ordered
            .iter()
            .find(|f| f.key == self.recipe.lead)
            .or_else(|| ordered.first())
        {
            let lead_about = lead.about.trim().trim_end_matches('.');
            if !lead_about.is_empty() && !pitch_30s.iter().any(|p| p == lead_about) {
                pitch_30s.push(lead_about.to_string());
            }
        }
        pitch_30s.truncate(3);

        ProjectStory {
            what_it_is,
            chapters,
            pitch_30s,
        }
    }
}

/// Reads the stored `ProjectStory` from `Store::meta`, returning `Ok(None)`
/// for unowned maps, missing keys, or unreadable JSON.
pub fn stored_project_story(store: &Store) -> Result<Option<ProjectStory>> {
    let Some(story) = read_meta_json::<ProjectStory>(store, STORY_META_KEY)? else {
        return Ok(None);
    };
    if story.what_it_is.trim().is_empty() && story.chapters.is_empty() {
        return Ok(None);
    }
    Ok(Some(story))
}

/// Returns the project's `ProjectStory`: the agent-written story stored in
/// `.und` when present, or a synthesized story derived from `Store::explained()`
/// for older `.und` caches. Returns `Ok(None)` when the project is unexplained.
pub fn project_story_of(store: &Store) -> Result<Option<ProjectStory>> {
    if let Some(story) = stored_project_story(store)? {
        return Ok(Some(story));
    }
    Ok(store
        .explained()?
        .map(|explained| explained.synthesize_story()))
}

/// Persists a `ProjectStory` in `Store::meta` (refuses on unowned maps).
pub fn save_project_story(store: &Store, story: &ProjectStory) -> Result<()> {
    write_meta_json(store, STORY_META_KEY, story)
}

/// Synthesizes 1 to 5 conceptual stages from a feature's line-level `way` stops
/// by grouping contiguous stops that share the same function (or merging into
/// balanced chunks when there are more than 5 distinct function runs).
fn synthesize_stages_from_way(way: &[Stop]) -> Vec<FeatureStage> {
    if way.is_empty() {
        return Vec::new();
    }

    // Group contiguous stops by function id first.
    let mut runs: Vec<(usize, usize)> = Vec::new();
    let mut start = 0usize;
    for idx in 1..way.len() {
        if way[idx].at != way[start].at {
            runs.push((start, idx));
            start = idx;
        }
    }
    runs.push((start, way.len()));

    // If there are more than STAGES_KEPT runs, merge adjacent runs into balanced
    // chunks targeting 4 stages (between 3 and 5).
    let ranges: Vec<(usize, usize)> = if runs.len() <= STAGES_KEPT {
        runs
    } else {
        let target = if way.len() >= 8 { 4 } else { 3 };
        let mut chunks = Vec::with_capacity(target);
        for chunk_idx in 0..target {
            let from = chunk_idx * runs.len() / target;
            let to = (chunk_idx + 1) * runs.len() / target;
            if from < to {
                chunks.push((runs[from].0, runs[to - 1].1));
            }
        }
        chunks
    };

    ranges
        .into_iter()
        .map(|(from, to)| {
            let slice = &way[from..to];
            let mut functions = Vec::new();
            for stop in slice {
                if !functions.contains(&stop.at) {
                    functions.push(stop.at.clone());
                }
            }
            let primary_name = slice[0]
                .at
                .rsplit_once('#')
                .map(|(_, sym)| sym)
                .unwrap_or(&slice[0].at);
            let title = {
                let plain = crate::plain::humanize_words(primary_name);
                if plain.is_empty() {
                    format!("step {}", from + 1)
                } else {
                    crate::plain::truncate_ellipsis(&plain, STAGE_TITLE_LIMIT)
                }
            };
            let summary = if slice.len() == 1 {
                slice[0].text.clone()
            } else {
                let first = slice[0].text.trim().trim_end_matches('.');
                let last = slice[slice.len() - 1].text.trim().trim_end_matches('.');
                let combined = if first.eq_ignore_ascii_case(last) {
                    first.to_string()
                } else {
                    format!("{first}, then {last}")
                };
                if combined.chars().count() <= STAGE_SUMMARY_LIMIT {
                    combined
                } else {
                    crate::plain::truncate_ellipsis(first, STAGE_SUMMARY_LIMIT)
                }
            };
            FeatureStage {
                title,
                summary,
                functions,
                stop_range: (from, to),
            }
        })
        .collect()
}

/// Checks an optional `"story"` object returned in Task A. Every feature key
/// and file path is verified against the stored features and map; hallucinated
/// references are dropped with a reason into `report.dropped`.
pub(super) fn check_story(
    raw: Option<&Value>,
    summary: &str,
    map: &Facts,
    kept_keys: &HashSet<&str>,
    report: &mut ExplainReport,
) -> Option<ProjectStory> {
    let raw = match raw {
        None | Some(Value::Null) => return None,
        Some(Value::Object(obj)) => obj,
        Some(_) => {
            report.dropped.push(Dropped {
                what: "story".to_string(),
                reason: "it is not an object".to_string(),
            });
            return None;
        }
    };

    let what_it_is = match raw.get("what_it_is") {
        Some(Value::String(text)) => {
            let cleaned = clean_text(text, &map.names);
            let len = cleaned.chars().count();
            if len > STORY_WHAT_LIMIT {
                report.dropped.push(Dropped {
                    what: "story.what_it_is".to_string(),
                    reason: format!("it has {len} characters, the limit is {STORY_WHAT_LIMIT}"),
                });
                crate::plain::truncate_ellipsis(&cleaned, STORY_WHAT_LIMIT)
            } else {
                cleaned
            }
        }
        None | Some(Value::Null) => summary.to_string(),
        Some(_) => {
            report.dropped.push(Dropped {
                what: "story.what_it_is".to_string(),
                reason: "it is not text".to_string(),
            });
            summary.to_string()
        }
    };

    let mut chapters = Vec::new();
    if let Some(entries) = raw.get("chapters").and_then(Value::as_array) {
        for (idx, entry) in entries.iter().enumerate() {
            let label = format!("story chapter {}", idx + 1);
            let Some(obj) = entry.as_object() else {
                report.dropped.push(Dropped {
                    what: label,
                    reason: "it is not an object".to_string(),
                });
                continue;
            };
            if chapters.len() >= CHAPTERS_KEPT {
                report.dropped.push(Dropped {
                    what: label,
                    reason: format!("at most {CHAPTERS_KEPT} chapters are kept"),
                });
                continue;
            }
            let title = obj
                .get("title")
                .and_then(Value::as_str)
                .map(|raw| clean_text(raw, &map.names))
                .unwrap_or_default();
            let ch_summary = obj
                .get("summary")
                .and_then(Value::as_str)
                .map(|raw| clean_text(raw, &map.names))
                .unwrap_or_default();
            if title.is_empty() || title.chars().count() > CHAPTER_TITLE_LIMIT {
                report.dropped.push(Dropped {
                    what: label,
                    reason: format!("its title must have 1 to {CHAPTER_TITLE_LIMIT} characters"),
                });
                continue;
            }
            if ch_summary.is_empty() || ch_summary.chars().count() > CHAPTER_SUMMARY_LIMIT {
                report.dropped.push(Dropped {
                    what: label,
                    reason: format!(
                        "its summary must have 1 to {CHAPTER_SUMMARY_LIMIT} characters"
                    ),
                });
                continue;
            }

            let mut features = Vec::new();
            if let Some(list) = obj.get("features").and_then(Value::as_array) {
                for item in list {
                    if let Some(key) = item.as_str().map(str::trim) {
                        if kept_keys.contains(key) {
                            if !features.iter().any(|k| k == key) {
                                features.push(key.to_string());
                            }
                        } else {
                            report.dropped.push(Dropped {
                                what: cut(key, QUOTE_LIMIT),
                                reason: format!("in {label}: no feature has this key"),
                            });
                        }
                    }
                }
            }

            let mut files = Vec::new();
            if let Some(list) = obj.get("files").and_then(Value::as_array) {
                for item in list {
                    if let Some(raw_file) = item.as_str().map(str::trim) {
                        let resolved = map
                            .index
                            .node_index(raw_file.trim_start_matches("./"))
                            .and_then(|at| map.index.file_of(at))
                            .map(|file| map.index.nodes()[file].id.clone())
                            .or_else(|| {
                                map.function(raw_file).ok().and_then(|id| map.file_of(&id))
                            });
                        match resolved {
                            Some(path) => {
                                if !files.contains(&path) {
                                    files.push(path);
                                }
                            }
                            None => {
                                report.dropped.push(Dropped {
                                    what: cut(raw_file, QUOTE_LIMIT),
                                    reason: format!(
                                        "in {label}: no file in the project matches this path"
                                    ),
                                });
                            }
                        }
                    }
                }
            }

            let visual_hint = obj
                .get("visual_hint")
                .and_then(Value::as_str)
                .map(|s| clean_text(s, &map.names))
                .filter(|s| !s.is_empty())
                .map(|s| crate::plain::truncate_ellipsis(&s, 160));

            chapters.push(StoryChapter {
                title,
                summary: ch_summary,
                features,
                files,
                visual_hint,
            });
        }
    }

    let mut pitch_30s = Vec::new();
    if let Some(entries) = raw.get("pitch_30s").and_then(Value::as_array) {
        for item in entries.iter().take(3) {
            if let Some(raw_line) = item.as_str() {
                let cleaned = clean_text(raw_line, &map.names);
                if !cleaned.is_empty() && cleaned.chars().count() <= PITCH_SENTENCE_LIMIT {
                    pitch_30s.push(cleaned);
                }
            }
        }
    }

    if what_it_is.is_empty() && chapters.is_empty() && pitch_30s.is_empty() {
        return None;
    }

    Some(ProjectStory {
        what_it_is,
        chapters,
        pitch_30s,
    })
}
