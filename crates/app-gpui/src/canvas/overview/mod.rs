//! Guided Story narrative built from the code map (dynamic AI chapters when
//! explained, or clean deterministic structural beats offline).

mod builders;
mod graph;
mod prose;
#[cfg(test)]
mod tests;

use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

use gpui::Window;
use und_core::explain::{Explained, ProjectStory};
use und_core::model::NodeKind;
use und_core::overview::Overview;
use und_core::view::GraphIndex;
use und_core::voice::Voice;

pub(crate) use graph::shown_part_name;
pub use prose::sanitize_plain_text;

use builders::{build_30s_summary, build_explained_story, build_six_stops};
use graph::{
    arrange_part_slots, build_preview_files, clean_distinct_part_titles, collect_root_links,
    file_edge_degrees, part_id_for_node, select_overview_parts,
};

/// Number of beats in the deterministic offline Story tour.
#[allow(dead_code)]
pub const STORY_STOP_COUNT: usize = 6;

/// Callback invoked when the user clicks a file in the Story bar.
pub type FileOpenCallback = Rc<dyn Fn(String, &mut Window, &mut gpui::App)>;

/// One of the files a part is best known by. The stops take their key
/// files from these.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OverviewPreviewFile {
    pub file_id: String,
    pub plain_role: String,
    pub file_name: String,
    pub icon_path: Option<&'static str>,
    pub is_entry: bool,
}

/// One of the parts the Story tells of: its name and its best known files.
#[derive(Debug, Clone, PartialEq)]
pub struct OverviewPartCard {
    pub id: String,
    pub name: String,
    pub preview_files: Vec<OverviewPreviewFile>,
}

/// Aggregated connection between two parts the Story tells of.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OverviewLink {
    pub src_part_id: String,
    pub dst_part_id: String,
    pub edge_count: usize,
    pub label: String,
    pub has_request: bool,
}

/// A clickable file anchored to a Story stop.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoryKeyFile {
    pub id: String,
    pub plain_role: String,
    pub file_name: String,
    pub part_name: String,
    pub icon_path: Option<&'static str>,
}

/// Role of a Story beat so UI consumers (such as contextual Ask seeding)
/// can classify beats without pattern-matching English titles.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StoryBeatKind {
    /// Opening big-picture overview beat (`what this project is`).
    Overview,
    /// Deterministic structural beat (parts, entry files, links, hubs, or untitled fallback).
    Structural,
    /// Verified AI-explained feature chapter from `ProjectStory`.
    FeatureChapter,
    /// Closing 30-second pitch beat (`explain it in 30 seconds`).
    Summary,
}

/// One beat of the guided Story tour (dynamic AI chapters when explained,
/// or clean structural beats offline).
#[derive(Debug, Clone, PartialEq)]
pub struct StoryStop {
    pub index: usize,
    pub title: String,
    pub short_subtitle: String,
    pub explanation: String,
    pub highlighted_files: Vec<String>,
    pub key_files: Vec<StoryKeyFile>,
    /// Verified explained feature keys anchored to this beat (for `"See how it works"`).
    pub feature_keys: Vec<String>,
    /// `true` when this beat comes from an AI-explained `ProjectStory`.
    pub is_explained: bool,
    /// Typed classification of this Story beat.
    pub beat_kind: StoryBeatKind,
}

/// Final beat ("Explain it in 30 seconds") plain-English summary content.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StorySummary {
    pub bullets: [String; 3],
    pub clipboard_text: String,
}

/// The state of the Story tab: its beats and the one you are at.
#[derive(Debug, Clone)]
pub struct StoryState {
    #[allow(dead_code)]
    pub project_name: String,
    #[allow(dead_code)]
    pub elapsed_ms: u128,
    pub stops: Vec<StoryStop>,
    pub summary: StorySummary,
    pub current_step: usize,
    pub copied_feedback: bool,
    /// `true` when built from an explained `ProjectStory` / `Explained` map.
    pub is_explained: bool,
    /// Top-of-canvas big-picture conversational summary (kept for callers & tests).
    #[allow(dead_code)]
    pub what_it_is: String,
}

impl StoryState {
    /// Builds the offline structural Story narrative from real `und_core` graph,
    /// overview, and tour data.
    #[allow(dead_code)]
    pub fn from_project(
        project_name: &str,
        index: &GraphIndex,
        overview: &Overview,
        elapsed_ms: u128,
    ) -> Self {
        Self::from_project_with_story(project_name, index, overview, None, None, &[], elapsed_ms)
    }

    /// Builds the full-canvas 3D Story narrative, preferring `ProjectStory` and
    /// `Explained` chapters (plus any features the user already put in their own
    /// words) when available, and falling back to clean structural beats offline.
    #[allow(clippy::too_many_arguments)]
    pub fn from_project_with_story(
        project_name: &str,
        index: &GraphIndex,
        overview: &Overview,
        story: Option<&ProjectStory>,
        explained: Option<&Explained>,
        own_words: &[(String, String)],
        elapsed_ms: u128,
    ) -> Self {
        let clean_project_name = sanitize_plain_text(project_name);

        // Gather real inter-part edges from the root view and select/order
        // up to 4 primary parts with clean distinct titles.
        let root_links = collect_root_links(index);
        let selected_overview_parts = select_overview_parts(&overview.parts, &root_links);
        let ordered_parts = arrange_part_slots(selected_overview_parts, &root_links);
        let part_titles = clean_distinct_part_titles(&ordered_parts);

        // Short-circuit before expensive offline tour/degree/preview-file graph
        // scans when building from an explained `ProjectStory`.
        if let (Some(ps), Some(ex)) = (story, explained) {
            let part_cards: Vec<OverviewPartCard> = ordered_parts
                .iter()
                .zip(part_titles)
                .map(|(part, clean_name)| OverviewPartCard {
                    id: part.id.clone(),
                    name: clean_name,
                    preview_files: Vec::new(),
                })
                .collect();
            let (stops, summary, what_it_is) = build_explained_story(
                &clean_project_name,
                index,
                overview,
                ps,
                ex,
                own_words,
                &part_cards,
            );
            return Self {
                project_name: clean_project_name,
                elapsed_ms,
                stops,
                summary,
                current_step: 0,
                copied_feedback: false,
                is_explained: true,
                what_it_is,
            };
        }

        let tour = index.tour_in(None, Voice::Spoken);

        // Map every code file to its owning part id (`layer:<slug>`) and edge degrees.
        let entry_set: BTreeSet<usize> = index.program_entry_files().into_iter().collect();
        let (incoming_counts, outgoing_counts) = file_edge_degrees(index);

        let mut part_files: BTreeMap<String, Vec<usize>> = BTreeMap::new();
        for (idx, node) in index.nodes().iter().enumerate() {
            if node.kind != NodeKind::File || index.file_of(idx) != Some(idx) {
                continue;
            }
            if let Some(part_id) = part_id_for_node(index, &node.id) {
                part_files.entry(part_id).or_default().push(idx);
            }
        }

        let mut part_cards: Vec<OverviewPartCard> = Vec::with_capacity(ordered_parts.len());

        for (part, clean_name) in ordered_parts.iter().zip(part_titles) {
            let file_indices = part_files.get(&part.id).cloned().unwrap_or_default();
            let preview_files = build_preview_files(
                index,
                &file_indices,
                &entry_set,
                &incoming_counts,
                &outgoing_counts,
            );

            part_cards.push(OverviewPartCard {
                id: part.id.clone(),
                name: clean_name,
                preview_files,
            });
        }

        let displayed_ids: BTreeSet<&str> = part_cards.iter().map(|p| p.id.as_str()).collect();
        let links: Vec<OverviewLink> = root_links
            .into_iter()
            .filter(|link| {
                displayed_ids.contains(link.src_part_id.as_str())
                    && displayed_ids.contains(link.dst_part_id.as_str())
            })
            .collect();

        let summary = build_30s_summary(&clean_project_name, overview, &tour.explain, &part_cards);
        let stops = build_six_stops(
            &clean_project_name,
            index,
            overview,
            &tour,
            &part_cards,
            &links,
            &entry_set,
            &incoming_counts,
            elapsed_ms,
        );
        let what_it_is = stops
            .first()
            .map(|s| s.explanation.clone())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| format!("{clean_project_name} mapped straight from its code"));

        Self {
            project_name: clean_project_name,
            elapsed_ms,
            stops,
            summary,
            current_step: 0,
            copied_feedback: false,
            is_explained: false,
            what_it_is,
        }
    }

    /// Returns the currently active Story beat.
    pub fn current_stop(&self) -> &StoryStop {
        &self.stops[self.current_step.min(self.stops.len().saturating_sub(1))]
    }

    /// 1-based step number for display (`1..=total_steps()`).
    pub fn step_number(&self) -> usize {
        self.current_step + 1
    }

    /// Total number of beats in the Story tour.
    pub fn total_steps(&self) -> usize {
        self.stops.len()
    }

    /// Jumps to a 0-based beat index.
    pub fn go_to_step(&mut self, index: usize) {
        if self.stops.is_empty() {
            return;
        }
        let clamped = index.min(self.stops.len() - 1);
        self.current_step = clamped;
        self.copied_feedback = false;
    }

    /// Advances to the next Story beat. Returns `false` if already on the final beat.
    /// The last beat sounds as the end of the walk.
    pub fn next_step(&mut self) -> bool {
        use crate::sound::{play, Moment};
        if self.current_step + 1 < self.stops.len() {
            self.go_to_step(self.current_step + 1);
            play(if self.current_step + 1 == self.stops.len() {
                Moment::WalkDone
            } else {
                Moment::WalkStep
            });
            true
        } else {
            play(Moment::Cannot);
            false
        }
    }

    /// Moves back to the previous Story beat. Returns `false` if already on beat 1.
    pub fn prev_step(&mut self) -> bool {
        use crate::sound::{play, Moment};
        if self.current_step > 0 {
            self.go_to_step(self.current_step - 1);
            play(Moment::WalkStep);
            true
        } else {
            play(Moment::Cannot);
            false
        }
    }

    /// Returns the clean plain-English 30-second pitch formatted for clipboard copy.
    pub fn format_30s_summary(&self) -> String {
        self.summary.clipboard_text.clone()
    }

    /// Sets temporary `Copied` feedback state on the summary beat.
    pub fn set_copied_feedback(&mut self, copied: bool) {
        self.copied_feedback = copied;
    }
}
