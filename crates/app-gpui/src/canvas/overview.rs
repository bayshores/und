//! The Story: 6 stops through a project, built from the code map with
//! no AI. The panel tells each stop, and the Stack marks its files.

use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

use gpui::Window;
use und_core::explain::{Explained, ProjectStory, StoryChapter};
use und_core::model::{EdgeKind, NodeKind};
use und_core::overview::{Overview, OverviewPart};
use und_core::parts::spoken_part_name;
use und_core::plain::{humanize_words, plain_role_for_file};
use und_core::tour::{RELIED_STOP_TITLE, REQUEST_STOP_TITLE};
use und_core::view::{GraphIndex, ROOT_VIEW};
use und_core::voice::Voice;

use crate::assets::icon_path_for_file;

#[allow(dead_code)]
pub const STORY_STOP_COUNT: usize = 6;

/// Callback invoked when the user clicks a file in the Story panel.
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

    /// Returns the currently active Story stop.
    pub fn current_stop(&self) -> &StoryStop {
        &self.stops[self.current_step.min(self.stops.len().saturating_sub(1))]
    }

    /// 1-based step number for display (`Step 1 of 6` .. `Step 6 of 6`).
    pub fn step_number(&self) -> usize {
        self.current_step + 1
    }

    /// Total number of stops in the Story tour (always 6).
    pub fn total_steps(&self) -> usize {
        self.stops.len()
    }

    /// Jumps to a 0-based step index.
    pub fn go_to_step(&mut self, index: usize) {
        if self.stops.is_empty() {
            return;
        }
        let clamped = index.min(self.stops.len() - 1);
        self.current_step = clamped;
        self.copied_feedback = false;
    }

    /// Advances to the next Story stop. Returns `false` if already on the final stop.
    /// The last stop sounds as the end of the walk.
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

    /// Moves back to the previous Story stop. Returns `false` if already on Step 1.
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

    /// Sets temporary `Copied` feedback state on Step 6.
    pub fn set_copied_feedback(&mut self, copied: bool) {
        self.copied_feedback = copied;
    }
}

// ---------------------------------------------------------------------------
// Story Builder Helpers (Deterministic, Zero-Token, Anti-Slop Sanitized)
// ---------------------------------------------------------------------------

fn part_id_for_node(index: &GraphIndex, node_id: &str) -> Option<String> {
    let home = index.home_view(node_id)?;
    if let Some(rest) = home.strip_prefix("layer:") {
        let slug = rest.split('|').next().unwrap_or(rest);
        return Some(format!("layer:{slug}"));
    }
    if let Some(rest) = home.strip_prefix("group:") {
        let slug = rest.split('|').next().unwrap_or(rest);
        return Some(format!("layer:{slug}"));
    }
    None
}

fn file_edge_degrees(index: &GraphIndex) -> (Vec<usize>, Vec<usize>) {
    let n = index.nodes().len();
    let mut incoming: Vec<BTreeSet<usize>> = vec![BTreeSet::new(); n];
    let mut outgoing: Vec<BTreeSet<usize>> = vec![BTreeSet::new(); n];
    for (edge, &(src, dst)) in index.edges().iter().zip(index.edge_ends()) {
        if edge.kind == EdgeKind::TestedBy {
            continue;
        }
        let (Some(from), Some(to)) = (index.file_of(src), index.file_of(dst)) else {
            continue;
        };
        if from != to {
            incoming[to].insert(from);
            outgoing[from].insert(to);
        }
    }
    (
        incoming.into_iter().map(|s| s.len()).collect(),
        outgoing.into_iter().map(|s| s.len()).collect(),
    )
}

/// How two parts are linked, as the small line under "How Web app talks
/// to Server": the answer to that title. It holds no name of a part (the
/// title has both) and no timing.
fn link_words(has_request: bool, code_links: usize) -> String {
    if has_request {
        "they talk with web requests".to_string()
    } else if code_links == 1 {
        "1 place in the code connects them".to_string()
    } else {
        format!("{code_links} places in the code connect them")
    }
}

fn collect_root_links(index: &GraphIndex) -> Vec<OverviewLink> {
    let Some(root) = index.view(ROOT_VIEW) else {
        return Vec::new();
    };
    let mut links: Vec<OverviewLink> = root
        .edges
        .into_iter()
        .filter(|e| e.src != e.dst && e.src.starts_with("layer:") && e.dst.starts_with("layer:"))
        .map(|edge| {
            let total = edge.count + edge.back_count;
            let has_request =
                edge.kinds.contains(&"requests") || edge.back_kinds.contains(&"requests");
            let label = link_words(has_request, total);
            OverviewLink {
                src_part_id: edge.src,
                dst_part_id: edge.dst,
                edge_count: total,
                label,
                has_request,
            }
        })
        .collect();
    links.sort_by(|a, b| {
        b.has_request
            .cmp(&a.has_request)
            .then_with(|| b.edge_count.cmp(&a.edge_count))
            .then_with(|| a.src_part_id.cmp(&b.src_part_id))
    });
    links
}

fn select_overview_parts<'a>(
    all_parts: &'a [OverviewPart],
    links: &[OverviewLink],
) -> Vec<&'a OverviewPart> {
    let programs: Vec<&OverviewPart> = all_parts.iter().filter(|p| p.program).collect();
    let pool: Vec<&OverviewPart> = if programs.len() >= 2 {
        programs
    } else {
        all_parts.iter().collect()
    };

    if pool.len() <= 4 {
        return pool;
    }

    // Score by participation in strongest inter-part links and code_files volume.
    let mut selected: Vec<&OverviewPart> = Vec::new();
    let mut push_unique = |part: &'a OverviewPart| {
        if selected.len() < 4 && !selected.iter().any(|p| p.id == part.id) {
            selected.push(part);
        }
    };

    // Always include endpoints of the top connection first.
    if let Some(top) = links.first() {
        if let Some(p) = pool.iter().find(|p| p.id == top.src_part_id) {
            push_unique(p);
        }
        if let Some(p) = pool.iter().find(|p| p.id == top.dst_part_id) {
            push_unique(p);
        }
    }

    let mut ranked = pool;
    ranked.sort_by(|a, b| {
        b.code_files
            .cmp(&a.code_files)
            .then_with(|| b.files.cmp(&a.files))
            .then_with(|| a.id.cmp(&b.id))
    });
    for part in ranked {
        push_unique(part);
    }
    selected
}

/// Orders the selected parts: the part with the most links comes second
/// and the part it is linked with the most comes third. The Story names
/// the parts in this order.
fn arrange_part_slots<'a>(
    mut selected: Vec<&'a OverviewPart>,
    links: &[OverviewLink],
) -> Vec<&'a OverviewPart> {
    if selected.len() < 3 {
        return selected;
    }
    let Some(primary) = links.iter().find(|link| {
        selected.iter().any(|p| p.id == link.src_part_id)
            && selected.iter().any(|p| p.id == link.dst_part_id)
    }) else {
        return selected;
    };

    // Count how many displayed links touch each selected part to pick the central hub.
    let degree = |id: &str| -> usize {
        links
            .iter()
            .filter(|l| {
                (l.src_part_id == id || l.dst_part_id == id)
                    && selected.iter().any(|p| p.id == l.src_part_id)
                    && selected.iter().any(|p| p.id == l.dst_part_id)
            })
            .count()
    };

    let (hub_id, partner_id) = if degree(&primary.dst_part_id) >= degree(&primary.src_part_id) {
        (primary.dst_part_id.as_str(), primary.src_part_id.as_str())
    } else {
        (primary.src_part_id.as_str(), primary.dst_part_id.as_str())
    };

    let hub_pos = selected.iter().position(|p| p.id == hub_id);
    let hub = hub_pos.map(|i| selected.remove(i));
    let partner_pos = selected.iter().position(|p| p.id == partner_id);
    let partner = partner_pos.map(|i| selected.remove(i));

    let mut ordered: Vec<&OverviewPart> = Vec::with_capacity(4);
    if !selected.is_empty() {
        ordered.push(selected.remove(0));
    }
    if let Some(h) = hub {
        ordered.push(h); // The part with the most links
    }
    if let Some(p) = partner {
        ordered.push(p); // The part it is linked with the most
    }
    ordered.extend(selected);
    ordered
}

/// Removes parenthetical disambiguators from part names (since the real folder is
/// rendered directly underneath) and differentiates collisions with plain words.
fn clean_distinct_part_titles(parts: &[&OverviewPart]) -> Vec<String> {
    let base_names: Vec<String> = parts
        .iter()
        .map(|part| {
            let stripped = strip_trailing_parens(&shown_part_name(part));
            sanitize_plain_text(&stripped)
        })
        .collect();

    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
    for name in &base_names {
        *counts.entry(name.as_str()).or_insert(0) += 1;
    }

    parts
        .iter()
        .zip(base_names.iter())
        .map(|(part, base)| {
            if counts.get(base.as_str()).copied().unwrap_or(0) > 1 {
                let leaf = part
                    .folder
                    .trim_end_matches('/')
                    .rsplit('/')
                    .next()
                    .unwrap_or("");
                let base_words: BTreeSet<String> = base
                    .split_whitespace()
                    .map(|w| w.to_ascii_lowercase())
                    .collect();
                let qualifier_words: Vec<String> = humanize_words(leaf)
                    .split_whitespace()
                    .filter(|w| !base_words.contains(&w.to_ascii_lowercase()))
                    .map(ToOwned::to_owned)
                    .collect();
                let qualifier = qualifier_words.join(" ");
                if !qualifier.is_empty() {
                    return format!("{qualifier} {base}");
                }
            }
            base.clone()
        })
        .collect()
}

/// A part's name as the app shows it: "web app". A name an AI gave
/// stays as it wrote it.
/// "the web app", but "backend/" for a part named after its folder.
fn with_the(name: &str) -> String {
    if name.ends_with('/') {
        name.to_string()
    } else {
        format!("the {name}")
    }
}

pub(crate) fn shown_part_name(part: &OverviewPart) -> String {
    if part.named_by_ai {
        part.name.clone()
    } else {
        spoken_part_name(&part.name)
    }
}

fn strip_trailing_parens(text: &str) -> String {
    let trimmed = text.trim();
    if let Some(open) = trimmed.rfind(" (") {
        if trimmed.ends_with(')') && open > 0 {
            return trimmed[..open].trim().to_string();
        }
    }
    trimmed.to_string()
}

/// Removes inline parenthetical path disambiguators like ` (crates/app-gpui)` from
/// generated tour sentences so copy stays free of parenthetical tags.
fn strip_inline_path_parens(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(open) = rest.find(" (") {
        out.push_str(&rest[..open]);
        let after_open = &rest[open + 2..];
        if let Some(close) = after_open.find(')') {
            let inside = &after_open[..close];
            if inside.contains('/') || inside.contains('_') || inside.contains('-') {
                rest = &after_open[close + 1..];
                continue;
            }
            out.push_str(" (");
            out.push_str(inside);
            out.push(')');
            rest = &after_open[close + 1..];
        } else {
            out.push_str(&rest[open..]);
            rest = "";
            break;
        }
    }
    out.push_str(rest);
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn build_preview_files(
    index: &GraphIndex,
    file_indices: &[usize],
    entry_set: &BTreeSet<usize>,
    incoming: &[usize],
    outgoing: &[usize],
) -> Vec<OverviewPreviewFile> {
    let mut ranked: Vec<usize> = file_indices.to_vec();
    ranked.sort_by(|&a, &b| {
        let a_entry = entry_set.contains(&a);
        let b_entry = entry_set.contains(&b);
        b_entry
            .cmp(&a_entry)
            .then_with(|| incoming[b].cmp(&incoming[a]))
            .then_with(|| outgoing[b].cmp(&outgoing[a]))
            .then_with(|| index.nodes()[a].id.cmp(&index.nodes()[b].id))
    });

    let mut seen_roles: BTreeSet<String> = BTreeSet::new();
    let mut out = Vec::new();
    for idx in ranked {
        if out.len() >= 4 {
            break;
        }
        let node = &index.nodes()[idx];
        let mut role = sanitize_plain_text(&plain_role_for_file(node));
        if seen_roles.contains(&role) {
            role = sanitize_plain_text(&node.name);
        }
        seen_roles.insert(role.clone());
        let path = node.path.as_deref().unwrap_or(&node.id);
        out.push(OverviewPreviewFile {
            file_id: node.id.clone(),
            plain_role: role,
            file_name: node.name.clone(),
            icon_path: icon_path_for_file(path),
            is_entry: entry_set.contains(&idx),
        });
    }
    out
}

#[allow(clippy::too_many_arguments)]
fn build_six_stops(
    project_name: &str,
    index: &GraphIndex,
    overview: &Overview,
    tour: &und_core::tour::Tour,
    parts: &[OverviewPartCard],
    links: &[OverviewLink],
    entry_set: &BTreeSet<usize>,
    incoming: &[usize],
    // Two wordings of the link page once differed by it; they say the
    // same now.
    _elapsed_ms: u128,
) -> Vec<StoryStop> {
    let part_names_list: String = parts
        .iter()
        .map(|p| p.name.as_str())
        .collect::<Vec<_>>()
        .join(", ");

    // Helper to look up a generated tour step by its page marker or position.
    let find_page = |page: &str| tour.steps.iter().find(|s| s.page.as_deref() == Some(page));

    // Stop 1: What this project is.
    let step1_text = find_page("about")
        .map(|s| strip_robotic_folder_filler(&sanitize_plain_text(&s.text), project_name, parts))
        .unwrap_or_else(|| {
            strip_robotic_folder_filler(
                &sanitize_plain_text(&index.summary_in(Voice::Spoken)),
                project_name,
                parts,
            )
        });
    let step1_files = collect_entry_key_files(index, overview, 2);
    let stop1 = StoryStop {
        index: 0,
        title: "what this project is".to_string(),
        short_subtitle: "before you see the map".to_string(),
        explanation: concise_two_sentences(&step1_text),
        highlighted_files: Vec::new(),
        key_files: step1_files,
        feature_keys: Vec::new(),
        is_explained: false,
        beat_kind: StoryBeatKind::Overview,
    };

    // Stop 2: Its N parts.
    // The list of the parts' names under it says how many there are.
    let parts_heading = "what it's made of".to_string();
    let step2_text = find_page("parts")
        .map(|s| strip_robotic_folder_filler(&sanitize_plain_text(&s.text), project_name, parts))
        .unwrap_or_else(|| format!("{project_name} is organized into {part_names_list}"));
    let stop2 = StoryStop {
        index: 1,
        title: parts_heading,
        short_subtitle: if part_names_list.is_empty() {
            "how it's split up".to_string()
        } else {
            part_names_list.clone()
        },
        // The Map's panel says how many of these files it shows. Both
        // take the words for the numbers from `und_core`.
        explanation: format!(
            "{}. there are {}",
            concise_two_sentences(&step2_text),
            overview.files_line()
        )
        .trim_start()
        .to_string(),
        highlighted_files: Vec::new(),
        key_files: collect_part_lead_files(parts, 3),
        feature_keys: Vec::new(),
        is_explained: false,
        beat_kind: StoryBeatKind::Structural,
    };

    // Stop 3: Where each part starts.
    let step3_text = find_page("starts")
        .map(|s| strip_robotic_folder_filler(&sanitize_plain_text(&s.text), project_name, parts))
        .unwrap_or_else(|| {
            "a starting file is where the code begins when you launch that part".to_string()
        });
    let start_files = collect_entry_key_files(index, overview, 3);
    let start_file_ids: Vec<String> = parts
        .iter()
        .flat_map(|p| {
            p.preview_files
                .iter()
                .filter(|f| f.is_entry)
                .map(|f| f.file_id.clone())
        })
        .collect();
    let stop3 = StoryStop {
        index: 2,
        title: "where each part starts".to_string(),
        short_subtitle: "the first file to read".to_string(),
        explanation: concise_two_sentences(&step3_text),
        highlighted_files: start_file_ids,
        key_files: start_files,
        feature_keys: Vec::new(),
        is_explained: false,
        beat_kind: StoryBeatKind::Structural,
    };

    // Stop 4: How the main parts talk to each other.
    let primary_link = links.first();
    let (step4_title, step4_sub, step4_text, step4_files, step4_keys) =
        if let Some(link) = primary_link {
            let src_card = parts.iter().find(|p| p.id == link.src_part_id);
            let dst_card = parts.iter().find(|p| p.id == link.dst_part_id);
            let src_name = src_card.map(|p| p.name.as_str()).unwrap_or("app");
            let dst_name = dst_card.map(|p| p.name.as_str()).unwrap_or("core");

            let title = format!("how {} talks to {}", with_the(src_name), with_the(dst_name));
            let sub = link.label.clone();
            let flow_step = tour
                .steps
                .iter()
                .find(|s| s.page.is_none() && s.title.starts_with(REQUEST_STOP_TITLE));
            let explanation = flow_step
                .map(|s| concise_two_sentences(&sanitize_plain_text(&s.text)))
                .unwrap_or_else(|| match link.edge_count {
                    1 => format!(
                        "{} uses {} in 1 place",
                        with_the(src_name),
                        with_the(dst_name)
                    ),
                    count => format!(
                        "{} uses {} in {count} places",
                        with_the(src_name),
                        with_the(dst_name)
                    ),
                });

            let mut hi_files = Vec::new();
            let mut key_files = Vec::new();
            for card in [src_card, dst_card].into_iter().flatten() {
                for f in card.preview_files.iter().take(2) {
                    hi_files.push(f.file_id.clone());
                    if key_files.len() < 3 {
                        key_files.push(StoryKeyFile {
                            id: f.file_id.clone(),
                            plain_role: f.plain_role.clone(),
                            file_name: f.file_name.clone(),
                            part_name: card.name.clone(),
                            icon_path: f.icon_path,
                        });
                    }
                }
            }

            (title, sub, explanation, hi_files, key_files)
        } else {
            let title = "what happens when it runs".to_string();
            let sub = "the path most of the work takes".to_string();
            let text = tour
                .steps
                .iter()
                .find(|s| s.page.is_none())
                .map(|s| concise_two_sentences(&sanitize_plain_text(&s.text)))
                .unwrap_or_else(|| {
                    format!(
                    "{project_name} begins in its starting files and calls shared code from there"
                )
                });
            (
                title,
                sub,
                text,
                Vec::new(),
                collect_entry_key_files(index, overview, 3),
            )
        };

    let stop4 = StoryStop {
        index: 3,
        title: step4_title,
        short_subtitle: step4_sub,
        explanation: step4_text,
        highlighted_files: step4_files,
        key_files: step4_keys,
        feature_keys: Vec::new(),
        is_explained: false,
        beat_kind: StoryBeatKind::Structural,
    };

    // Stop 5: What most code relies on.
    let hub_files = collect_most_relied_files(index, entry_set, incoming, parts, 3);
    let hub_file_ids: Vec<String> = hub_files.iter().map(|f| f.id.clone()).collect();
    let relied_tour_step = tour
        .steps
        .iter()
        .find(|s| s.title.starts_with(RELIED_STOP_TITLE));
    let step5_text = relied_tour_step
        .map(|s| concise_two_sentences(&sanitize_plain_text(&s.text)))
        .unwrap_or_else(|| {
            if let Some(first) = hub_files.first() {
                format!(
                    "most of {project_name} uses {}. a change to it reaches every file that uses it",
                    first.plain_role
                )
            } else {
                format!(
                    "a few shared files hold the data and helpers the rest of {project_name} uses"
                )
            }
        });
    let stop5 = StoryStop {
        index: 4,
        title: "what most of the code uses".to_string(),
        short_subtitle: "a change here reaches far".to_string(),
        explanation: step5_text,
        highlighted_files: hub_file_ids,
        key_files: hub_files,
        feature_keys: Vec::new(),
        is_explained: false,
        beat_kind: StoryBeatKind::Structural,
    };

    // Stop 6: Explain it in 30 seconds.
    let stop6 = StoryStop {
        index: 5,
        title: "explain it in 30 seconds".to_string(),
        short_subtitle: "something you can say out loud".to_string(),
        explanation: format!(
            "this is {project_name} in plain words. copy it when someone asks what it does"
        ),
        highlighted_files: Vec::new(),
        key_files: Vec::new(),
        feature_keys: Vec::new(),
        is_explained: false,
        beat_kind: StoryBeatKind::Summary,
    };

    let mut stops = vec![stop1, stop2, stop3, stop4, stop5, stop6];
    for stop in &mut stops {
        tell_same_names_apart(&mut stop.key_files);
    }
    stops
}

/// Two key files of one stop can have the same plain name, for example
/// "App Entry" for the start file of two parts. Shown like that, they
/// read as one file listed twice. Each of them gets what tells it apart
/// behind its name: its part ("App Entry · Web app"), or its file name
/// when they are in one part, or its path when the file names are the
/// same too. A name that is there once stays as it is.
fn tell_same_names_apart(files: &mut [StoryKeyFile]) {
    let ways: [fn(&StoryKeyFile) -> &str; 3] = [
        |file| file.part_name.as_str(),
        |file| file.file_name.as_str(),
        |file| file.id.as_str(),
    ];
    let mut told: Vec<Option<String>> = vec![None; files.len()];
    for (number, file) in files.iter().enumerate() {
        let same: Vec<&StoryKeyFile> = files
            .iter()
            .filter(|other| other.plain_role == file.plain_role)
            .collect();
        if same.len() < 2 {
            continue;
        }
        // The first way that gives each of them something else.
        let way = ways.iter().find(|way| {
            let said: BTreeSet<&str> = same.iter().map(|other| way(other)).collect();
            said.len() == same.len() && !said.contains("")
        });
        if let Some(way) = way {
            told[number] = Some(format!("{} · {}", file.plain_role, way(file)));
        }
    }
    for (file, name) in files.iter_mut().zip(told) {
        if let Some(name) = name {
            file.plain_role = name;
        }
    }
}

fn build_30s_summary(
    project_name: &str,
    overview: &Overview,
    tour_explain: &str,
    parts: &[OverviewPartCard],
) -> StorySummary {
    let clean_explain = strip_inline_path_parens(&sanitize_plain_text(tour_explain));
    let sentences: Vec<String> = split_clean_sentences(&clean_explain);

    let bullet1 = sentences.first().cloned().unwrap_or_else(|| {
        format!(
            "{project_name} has {} in {}",
            match overview.files {
                1 => "1 file".to_string(),
                more => format!("{more} files"),
            },
            match parts.len() {
                0 | 1 => "1 part".to_string(),
                more => format!("{more} parts"),
            }
        )
    });

    let bullet2 = sentences.get(1).cloned().unwrap_or_else(|| {
        let names = parts
            .iter()
            .map(|p| p.name.as_str())
            .collect::<Vec<_>>()
            .join(", ");
        if names.is_empty() {
            sanitize_plain_text(&overview.summary)
        } else {
            format!("its main parts are {names}")
        }
    });

    let bullet3 = sentences.get(2).cloned().unwrap_or_else(|| {
        if let Some(first_start) = overview.starts.first() {
            let file_name = first_start.id.rsplit('/').next().unwrap_or(&first_start.id);
            let part_clean =
                sanitize_plain_text(&strip_trailing_parens(&spoken_part_name(&first_start.part)));
            if let Some(folder) = part_clean.strip_suffix('/') {
                format!("the {folder} code starts in {file_name}")
            } else {
                format!("it starts in {file_name}, in {}", with_the(&part_clean))
            }
        } else {
            "every file and link here is read from the code".to_string()
        }
    });

    // Each line uses clean lowercase plain English, ends without a period,
    // and never emits robotic `"code in X/"` or `"X/ starts in X/file"` filler.
    let bullets =
        [bullet1, bullet2, bullet3].map(|bullet| clean_story_bullet(&bullet, project_name, parts));
    let clipboard_text = format!(
        "{project_name} in 30 seconds\n- {}\n- {}\n- {}",
        bullets[0], bullets[1], bullets[2]
    );
    StorySummary {
        bullets,
        clipboard_text,
    }
}

fn collect_entry_key_files(
    index: &GraphIndex,
    overview: &Overview,
    limit: usize,
) -> Vec<StoryKeyFile> {
    overview
        .starts
        .iter()
        .take(limit)
        .map(|start| {
            let plain_role = index
                .node_index(&start.id)
                .map(|idx| sanitize_plain_text(&plain_role_for_file(&index.nodes()[idx])))
                .unwrap_or_else(|| sanitize_plain_text(&start.name));
            StoryKeyFile {
                id: start.id.clone(),
                plain_role,
                file_name: start.name.clone(),
                part_name: sanitize_plain_text(&strip_trailing_parens(&spoken_part_name(
                    &start.part,
                ))),
                icon_path: icon_path_for_file(&start.id),
            }
        })
        .collect()
}

fn collect_part_lead_files(parts: &[OverviewPartCard], limit: usize) -> Vec<StoryKeyFile> {
    parts
        .iter()
        .filter_map(|card| {
            let lead = card.preview_files.first()?;
            Some(StoryKeyFile {
                id: lead.file_id.clone(),
                plain_role: lead.plain_role.clone(),
                file_name: lead.file_name.clone(),
                part_name: card.name.clone(),
                icon_path: lead.icon_path,
            })
        })
        .take(limit)
        .collect()
}

fn collect_most_relied_files(
    index: &GraphIndex,
    entry_set: &BTreeSet<usize>,
    incoming: &[usize],
    parts: &[OverviewPartCard],
    limit: usize,
) -> Vec<StoryKeyFile> {
    let part_names: BTreeMap<&str, &str> = parts
        .iter()
        .map(|p| (p.id.as_str(), p.name.as_str()))
        .collect();

    let mut ranked: Vec<usize> = (0..index.nodes().len())
        .filter(|&idx| {
            index.nodes()[idx].kind == NodeKind::File
                && index.file_of(idx) == Some(idx)
                && !entry_set.contains(&idx)
                && incoming[idx] > 0
        })
        .collect();
    ranked.sort_by(|&a, &b| {
        incoming[b]
            .cmp(&incoming[a])
            .then_with(|| index.nodes()[a].id.cmp(&index.nodes()[b].id))
    });

    ranked
        .into_iter()
        .take(limit)
        .map(|idx| {
            let node = &index.nodes()[idx];
            let pid = part_id_for_node(index, &node.id).unwrap_or_default();
            let part_name = part_names
                .get(pid.as_str())
                .copied()
                .unwrap_or("top folder")
                .to_string();
            let path = node.path.as_deref().unwrap_or(&node.id);
            StoryKeyFile {
                id: node.id.clone(),
                plain_role: sanitize_plain_text(&plain_role_for_file(node)),
                file_name: node.name.clone(),
                part_name,
                icon_path: icon_path_for_file(path),
            }
        })
        .collect()
}

fn split_clean_sentences(text: &str) -> Vec<String> {
    let chars: Vec<char> = text.chars().collect();
    let mut out = Vec::new();
    let mut current = String::new();
    for (idx, &ch) in chars.iter().enumerate() {
        current.push(ch);
        let next = chars.get(idx + 1).copied();
        let is_sentence_end =
            matches!(ch, '!' | '?') || (ch == '.' && next.is_none_or(char::is_whitespace));
        if is_sentence_end {
            let trimmed = current.trim();
            if trimmed.len() >= 12 {
                out.push(trimmed.to_string());
                current.clear();
            }
        }
    }
    let tail = current.trim();
    if !tail.is_empty() {
        out.push(tail.to_string());
    }
    out
}

fn lowercase_sentence_start(text: &str) -> String {
    let trimmed = text.trim();
    let mut chars = trimmed.chars();
    let Some(first) = chars.next() else {
        return String::new();
    };
    if !first.is_uppercase() {
        return trimmed.to_string();
    }
    let first_word = trimmed.split_whitespace().next().unwrap_or("");
    // Preserve acronyms (API, HTTP, CLI) and code paths/identifiers (App.tsx, FastAPI).
    let rest_has_upper_or_code = first_word
        .chars()
        .skip(1)
        .any(|c| c.is_uppercase() || matches!(c, '.' | '/' | '_' | '-'));
    if rest_has_upper_or_code {
        return trimmed.to_string();
    }
    let mut out = String::with_capacity(trimmed.len());
    for ch in first.to_lowercase() {
        out.push(ch);
    }
    out.push_str(chars.as_str());
    out
}

fn concise_two_sentences(text: &str) -> String {
    let sentences = split_clean_sentences(text);
    if sentences.is_empty() {
        return lowercase_sentence_start(text);
    }
    // The app's texts end without a period: the last sentence of the two
    // may still have the one that stood between it and the next.
    let joined = sentences
        .into_iter()
        .take(2)
        .map(|s| lowercase_sentence_start(&s))
        .collect::<Vec<_>>()
        .join(" ");
    let joined = joined.trim_end_matches('.');
    let clipped = if joined.chars().count() <= 240 {
        joined.to_string()
    } else {
        let mut clipped: String = joined.chars().take(236).collect();
        if let Some(space) = clipped.rfind(' ') {
            clipped.truncate(space);
        }
        clipped.trim_end_matches([',', '.']).to_string()
    };
    lowercase_sentence_start(&clipped)
}

/// Cleans a single Story 30-second summary bullet into plain lowercase prose,
/// stripping trailing periods, parenthetical paths, and robotic folder phrasing.
fn clean_story_bullet(text: &str, project_name: &str, parts: &[OverviewPartCard]) -> String {
    let sanitized = strip_inline_path_parens(&sanitize_plain_text(text));
    let trimmed = sanitized.trim().trim_end_matches('.');
    let natural = strip_robotic_folder_filler(trimmed, project_name, parts);
    lowercase_sentence_start(natural.trim().trim_end_matches('.'))
}

/// Replaces robotic `"code in X/"` and `"X/ starts in X/file"` boilerplate with
/// plain conversational English grounded in the project's real parts.
fn strip_robotic_folder_filler(
    text: &str,
    project_name: &str,
    parts: &[OverviewPartCard],
) -> String {
    let mut result = text.trim().to_string();

    // 1. `"modules/ starts in modules/superstar_moves.py"` ->
    //    `"the modules code starts in superstar_moves.py"`.
    if let Some(starts_pos) = result.to_ascii_lowercase().find("/ starts in ") {
        let folder = result[..starts_pos]
            .trim()
            .trim_end_matches('/')
            .rsplit('/')
            .next()
            .unwrap_or("")
            .trim();
        let after = result[starts_pos + "/ starts in ".len()..].trim();
        let clean_path = after.trim_end_matches('.');
        if !folder.is_empty() && !clean_path.is_empty() {
            let file_name = clean_path.rsplit('/').next().unwrap_or(clean_path);
            let folder_prefix = format!("{folder}/");
            if clean_path.starts_with(&folder_prefix) || clean_path.contains('/') {
                return format!("the {folder} code starts in {file_name}");
            }
            return format!("the {folder} code starts in {clean_path}");
        }
    }

    // 2. Pure `"It has code in modules/"` manifest-less filler.
    let lower = result.to_ascii_lowercase();
    if lower.contains("has code in ") && lower.contains('/') {
        let names: Vec<String> = parts
            .iter()
            .map(|p| p.name.trim_end_matches('/').to_string())
            .filter(|n| !n.is_empty())
            .collect();
        if !names.is_empty() {
            return format!(
                "{project_name} brings together {} mapped straight from the code",
                names.join(", ")
            );
        }
        return format!("{project_name} is mapped straight from its source files and connections");
    }

    // 3. Inline `"and code in modules/"` / `"code in modules/"` inside mixed sentences
    //    like `"It has a notebook made with Jupyter and code in modules/"`.
    let mut search_from = 0usize;
    while search_from < result.len() {
        let Some(rel_pos) = result[search_from..].to_ascii_lowercase().find("code in ") else {
            break;
        };
        let pos = search_from + rel_pos;
        let after_start = pos + "code in ".len();
        let after = &result[after_start..];
        let token_len = after
            .find(|c: char| c.is_whitespace() || matches!(c, ',' | ';' | '.'))
            .unwrap_or(after.len());
        let token = &after[..token_len];
        let folder = token.trim_end_matches('/');
        if token.ends_with('/') && !folder.is_empty() {
            let replacement = format!("supporting code in {folder}");
            let next_pos = pos + replacement.len();
            result.replace_range(pos..after_start + token_len, &replacement);
            search_from = next_pos;
        } else {
            search_from = after_start + token_len;
        }
    }

    lowercase_sentence_start(&result)
}

/// Builds dynamic full-canvas beats from a verified `ProjectStory` + `Explained`
/// map, merging any features the user already put in their own words into the
/// final 30-second pitch.
#[allow(clippy::too_many_arguments)]
fn build_explained_story(
    project_name: &str,
    index: &GraphIndex,
    overview: &Overview,
    story: &ProjectStory,
    explained: &Explained,
    own_words: &[(String, String)],
    parts: &[OverviewPartCard],
) -> (Vec<StoryStop>, StorySummary, String) {
    let what_it_is = {
        let raw = if !story.what_it_is.trim().is_empty() {
            story.what_it_is.as_str()
        } else if !explained.summary.trim().is_empty() {
            explained.summary.as_str()
        } else {
            ""
        };
        let clean = lowercase_sentence_start(&sanitize_plain_text(raw));
        if clean.is_empty() {
            format!("{project_name} explained from its code")
        } else {
            clean
        }
    };

    let mut stops: Vec<StoryStop> = Vec::new();

    // Beat 1: Big picture.
    let beat1_keys = collect_entry_key_files(index, overview, 3);
    stops.push(StoryStop {
        index: 0,
        title: "what this project is".to_string(),
        short_subtitle: "the big picture".to_string(),
        explanation: what_it_is.clone(),
        highlighted_files: Vec::new(),
        key_files: beat1_keys,
        feature_keys: explained
            .features
            .iter()
            .filter(|f| !f.hidden && !f.gone)
            .take(1)
            .map(|f| f.key.clone())
            .collect(),
        is_explained: true,
        beat_kind: StoryBeatKind::Overview,
    });

    // Beats 2..N: Verified Story chapters.
    let chapters: Vec<StoryChapter> = if !story.chapters.is_empty() {
        story.chapters.clone()
    } else {
        explained.synthesize_story().chapters
    };

    for chapter in chapters.into_iter().take(5) {
        let idx = stops.len();
        let mut highlighted_files: Vec<String> = Vec::new();
        let mut push_file = |f: String| {
            if !highlighted_files.contains(&f) {
                highlighted_files.push(f);
            }
        };
        for file in &chapter.files {
            push_file(file.clone());
        }
        for key in &chapter.features {
            if let Some(feat) = explained.features.iter().find(|f| f.key == *key) {
                for func_id in &feat.body.functions {
                    if let Some(file_path) = func_id.split('#').next() {
                        push_file(file_path.to_string());
                    }
                }
                for stop in &feat.body.way {
                    if let Some(file_path) = stop.at.split('#').next() {
                        push_file(file_path.to_string());
                    }
                }
            }
        }
        let key_files = key_files_from_paths(index, &highlighted_files, parts, 3);
        let title = sanitize_plain_text(&chapter.title).to_lowercase();
        let explanation = lowercase_sentence_start(&sanitize_plain_text(&chapter.summary));
        let beat_kind = if !title.is_empty() && !chapter.features.is_empty() {
            StoryBeatKind::FeatureChapter
        } else {
            StoryBeatKind::Structural
        };
        stops.push(StoryStop {
            index: idx,
            title: if title.is_empty() {
                format!("part {idx}")
            } else {
                title
            },
            short_subtitle: chapter
                .visual_hint
                .as_deref()
                .map(sanitize_plain_text)
                .unwrap_or_default(),
            explanation,
            highlighted_files,
            key_files,
            feature_keys: chapter.features,
            is_explained: true,
            beat_kind,
        });
    }

    // Final beat: Explain it in 30 seconds (merging `pitch_30s` with user's own words).
    let mut pitch_lines: Vec<String> = Vec::new();
    for (feat_name, said) in own_words {
        let clean = clean_story_bullet(said, project_name, parts);
        if !clean.is_empty() {
            let line = if clean
                .to_ascii_lowercase()
                .contains(&feat_name.to_ascii_lowercase())
            {
                clean
            } else {
                format!("{} {}", feat_name.to_lowercase(), clean)
            };
            pitch_lines.push(line);
        }
    }
    for line in &story.pitch_30s {
        let clean = clean_story_bullet(line, project_name, parts);
        if !clean.is_empty() && !pitch_lines.contains(&clean) {
            pitch_lines.push(clean);
        }
    }
    if pitch_lines.is_empty() {
        pitch_lines.push(clean_story_bullet(&what_it_is, project_name, parts));
    }
    for feat in explained.features.iter().filter(|f| !f.hidden && !f.gone) {
        if pitch_lines.len() >= 3 {
            break;
        }
        let clean = clean_story_bullet(&feat.about, project_name, parts);
        if !clean.is_empty() && !pitch_lines.contains(&clean) {
            pitch_lines.push(clean);
        }
    }
    while pitch_lines.len() < 3 {
        pitch_lines.push("every piece here is verified directly from the code".to_string());
    }
    let bullets = [
        pitch_lines[0].clone(),
        pitch_lines[1].clone(),
        pitch_lines[2].clone(),
    ];
    let clipboard_text = format!(
        "{project_name} in 30 seconds\n- {}\n- {}\n- {}",
        bullets[0], bullets[1], bullets[2]
    );
    let summary = StorySummary {
        bullets,
        clipboard_text,
    };

    let final_idx = stops.len();
    let final_explanation = if own_words.is_empty() {
        format!("this is {project_name} in plain words. copy it when someone asks what it does")
    } else {
        format!("this blends your own words with {project_name}'s story. copy it or test yourself")
    };
    stops.push(StoryStop {
        index: final_idx,
        title: "explain it in 30 seconds".to_string(),
        short_subtitle: "something you can say out loud".to_string(),
        explanation: final_explanation,
        highlighted_files: Vec::new(),
        key_files: Vec::new(),
        feature_keys: Vec::new(),
        is_explained: true,
        beat_kind: StoryBeatKind::Summary,
    });

    for stop in &mut stops {
        tell_same_names_apart(&mut stop.key_files);
    }

    (stops, summary, what_it_is)
}

fn key_files_from_paths(
    index: &GraphIndex,
    paths: &[String],
    parts: &[OverviewPartCard],
    limit: usize,
) -> Vec<StoryKeyFile> {
    let mut out = Vec::new();
    let mut seen = BTreeSet::new();
    for path in paths {
        if out.len() >= limit {
            break;
        }
        let Some(node_idx) = index.node_index(path) else {
            continue;
        };
        let file_idx = index.file_of(node_idx).unwrap_or(node_idx);
        let node = &index.nodes()[file_idx];
        if !seen.insert(node.id.clone()) {
            continue;
        }
        let file_path = node.path.as_deref().unwrap_or(&node.id);
        let part_name = part_id_for_node(index, &node.id)
            .and_then(|pid| parts.iter().find(|p| p.id == pid))
            .map(|p| p.name.clone())
            .unwrap_or_default();
        out.push(StoryKeyFile {
            id: node.id.clone(),
            plain_role: sanitize_plain_text(&plain_role_for_file(node)),
            file_name: node.name.clone(),
            part_name,
            icon_path: icon_path_for_file(file_path),
        });
    }
    out
}

/// Removes backticks and any banned UI glyphs (em-dash, middot, dots, squares, arrows).
pub fn sanitize_plain_text(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        match ch {
            '`' => {}
            '\u{2014}' | '\u{2013}' => out.push_str(", "),
            '\u{00B7}' | '\u{25CF}' | '\u{25A1}' | '\u{2190}' | '\u{2192}' | '\u{21B5}' => {
                out.push(' ');
            }
            _ => out.push(ch),
        }
    }
    let collapsed = out.split_whitespace().collect::<Vec<_>>().join(" ");
    collapsed
        .replace(" ,", ",")
        .replace("<-", " ")
        .replace("->", " ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use und_core::extract::extract;
    use und_core::lang::{classify, FileClass};
    use und_core::resolve::{build_graph, ProjectFile};

    fn sample_story_state() -> StoryState {
        let sources = [
            (
                "ui/package.json",
                r#"{"name":"web-ui","dependencies":{"react":"19.0.0","vite":"6.0.0"}}"#,
            ),
            (
                "ui/src/main.tsx",
                "import { App } from './App';\nexport function start() { return <App />; }\n",
            ),
            (
                "ui/src/App.tsx",
                "import { loadMap } from './api';\nexport function App() { return loadMap(); }\n",
            ),
            (
                "ui/src/api.ts",
                "export async function loadMap() { return fetch('/api/map'); }\n",
            ),
            (
                "backend/pyproject.toml",
                "[project]\nname = \"scanner\"\ndependencies = [\"fastapi\"]\n",
            ),
            (
                "backend/app/main.py",
                "from fastapi import FastAPI\nfrom .scanner import scan_repo\napp = FastAPI()\n@app.get('/api/map')\ndef get_map():\n    return scan_repo()\n",
            ),
            (
                "backend/app/scanner.py",
                "def scan_repo():\n    return {'files': 6}\n",
            ),
            (
                "README.md",
                "UnderstandAnything maps real code connections so newcomers can explore any folder.\n",
            ),
        ];

        let files: Vec<ProjectFile> = sources
            .iter()
            .map(|(path, src)| {
                let class = classify(path).unwrap_or(FileClass::Document);
                let facts = match class {
                    FileClass::Code(_, g) => Some(extract(g, src).unwrap()),
                    _ => None,
                };
                ProjectFile {
                    path: path.to_string(),
                    class,
                    facts,
                    loc: Some(src.lines().count() as u32),
                }
            })
            .collect();

        let graph = build_graph(std::path::Path::new("/sample"), &files).graph;
        let index = GraphIndex::new(graph);
        let overview = index.overview();
        StoryState::from_project("UnderstandAnything", &index, &overview, 70)
    }

    #[test]
    fn builds_six_stops_with_explicit_code_files_and_clean_copy() {
        let state = sample_story_state();
        assert_eq!(state.total_steps(), STORY_STOP_COUNT);
        assert_eq!(state.step_number(), 1);

        // Ensure zero banned glyphs exist across all titles, subtitles, explanations, and summary.
        let banned = [
            '\u{2014}', '\u{00B7}', '\u{25CF}', '\u{25A1}', '\u{2190}', '\u{2192}', '\u{21B5}',
        ];
        for stop in &state.stops {
            for ch in banned {
                assert!(
                    !stop.title.contains(ch),
                    "banned char in title: {}",
                    stop.title
                );
                assert!(
                    !stop.short_subtitle.contains(ch),
                    "banned char in subtitle: {}",
                    stop.short_subtitle
                );
                assert!(
                    !stop.explanation.contains(ch),
                    "banned char in explanation: {}",
                    stop.explanation
                );
            }
            assert!(!stop.title.contains("01"));
            assert!(!stop.title.contains("->"));
            assert!(!stop.title.contains("<-"));
        }
    }

    #[test]
    fn the_stop_about_the_parts_counts_the_code_and_the_other_files() {
        let state = sample_story_state();
        let parts = &state.stops[1].explanation;
        // The sample has 5 files of code, 2 settings files and a README.
        // The rest is named once, at the end of what the stop says.
        assert!(
            parts.ends_with(
                ". there are 8 files in all, 5 of them code and 3 documents or settings"
            ),
            "{parts}"
        );
        assert_eq!(parts.matches("of them code").count(), 1, "{parts}");
    }

    #[test]
    fn two_key_files_with_the_same_plain_name_are_told_apart() {
        let file = |id: &str, role: &str, part: &str| StoryKeyFile {
            id: id.to_string(),
            plain_role: role.to_string(),
            file_name: id.rsplit('/').next().unwrap().to_string(),
            part_name: part.to_string(),
            icon_path: None,
        };
        let names = |mut files: Vec<StoryKeyFile>| -> Vec<String> {
            tell_same_names_apart(&mut files);
            files.into_iter().map(|file| file.plain_role).collect()
        };
        // In two parts: the part says which is which. The name that is
        // there once stays as it is.
        assert_eq!(
            names(vec![
                file("ui/src/main.tsx", "App Entry", "Web app"),
                file("ui/src/view.ts", "View", "Web app"),
                file("cli/src/main.rs", "App Entry", "Command line"),
            ]),
            ["App Entry · Web app", "View", "App Entry · Command line"]
        );
        // In one part: the file's name does.
        assert_eq!(
            names(vec![
                file("ui/src/main.tsx", "App Entry", "Web app"),
                file("ui/src/index.tsx", "App Entry", "Web app"),
            ]),
            ["App Entry · main.tsx", "App Entry · index.tsx"]
        );
        // The same file name in one part: the path does.
        assert_eq!(
            names(vec![
                file("ui/a/main.tsx", "App Entry", "Web app"),
                file("ui/b/main.tsx", "App Entry", "Web app"),
            ]),
            ["App Entry · ui/a/main.tsx", "App Entry · ui/b/main.tsx"]
        );
    }

    #[test]
    fn the_line_of_a_link_says_how_two_parts_are_linked_and_holds_no_timing() {
        assert_eq!(link_words(true, 4), "they talk with web requests");
        assert_eq!(link_words(false, 1), "1 place in the code connects them");
        assert_eq!(link_words(false, 12), "12 places in the code connect them");
    }

    #[test]
    fn no_stop_of_a_story_lists_the_same_key_file_name_twice() {
        let state = sample_story_state();
        for stop in &state.stops {
            let mut names: Vec<&str> = stop
                .key_files
                .iter()
                .map(|file| file.plain_role.as_str())
                .collect();
            let all = names.len();
            names.sort();
            names.dedup();
            assert_eq!(names.len(), all, "{}: {:?}", stop.title, stop.key_files);
        }
    }

    #[test]
    fn story_step_navigation_clamps_cleanly() {
        let mut state = sample_story_state();
        assert!(!state.prev_step());
        assert_eq!(state.step_number(), 1);

        assert!(state.next_step());
        assert_eq!(state.step_number(), 2);

        state.go_to_step(5);
        assert_eq!(state.step_number(), 6);
        assert!(!state.next_step());
        assert_eq!(state.step_number(), 6);

        state.go_to_step(99);
        assert_eq!(state.step_number(), 6);

        assert!(state.prev_step());
        assert_eq!(state.step_number(), 5);
    }

    #[test]
    fn step_6_thirty_second_summary_formats_three_clean_bullets() {
        let state = sample_story_state();
        assert_eq!(state.summary.bullets.len(), 3);
        for bullet in &state.summary.bullets {
            assert!(!bullet.trim().is_empty());
            assert!(!bullet.contains('`'));
            assert!(!bullet.contains('\u{2014}'));
            assert!(!bullet.contains('\u{00B7}'));
        }
        let formatted = state.format_30s_summary();
        assert!(formatted.starts_with("UnderstandAnything in 30 seconds\n- "));
        assert_eq!(formatted.matches("\n- ").count(), 3);
    }

    #[test]
    fn strips_parenthetical_tags() {
        assert_eq!(
            strip_trailing_parens("Desktop app (crates/app-gpui)"),
            "Desktop app"
        );
        assert_eq!(strip_trailing_parens("Code Scanner"), "Code Scanner");
    }

    #[test]
    fn sentence_splitter_preserves_filenames_and_decimals() {
        let sentences = split_clean_sentences(
            "When it runs, main.rs reads the graph in 0.07s. Then App.tsx renders the screen.",
        );
        assert_eq!(sentences.len(), 2);
        assert_eq!(
            sentences[0],
            "When it runs, main.rs reads the graph in 0.07s."
        );
        assert_eq!(sentences[1], "Then App.tsx renders the screen.");
    }

    #[test]
    fn cleans_robotic_notebook_and_folder_boilerplate_into_plain_lowercase_copy() {
        let parts = vec![
            OverviewPartCard {
                id: "layer:notebook".to_string(),
                name: "notebook".to_string(),
                preview_files: Vec::new(),
            },
            OverviewPartCard {
                id: "layer:modules".to_string(),
                name: "modules/".to_string(),
                preview_files: Vec::new(),
            },
        ];

        assert_eq!(
            clean_story_bullet(
                "This is your group repo for your final project for COGS108.",
                "Group036_FA26",
                &parts
            ),
            "this is your group repo for your final project for COGS108"
        );
        let b2 = clean_story_bullet(
            "It has a notebook made with Jupyter and code in modules/.",
            "Group036_FA26",
            &parts,
        );
        assert!(
            !b2.contains("code in modules/"),
            "must strip robotic `code in modules/` phrasing: {b2:?}"
        );
        assert!(
            b2.starts_with("it "),
            "must lowercase sentence start: {b2:?}"
        );

        let b3 = clean_story_bullet(
            "modules/ starts in modules/superstar_moves.py.",
            "Group036_FA26",
            &parts,
        );
        assert_eq!(b3, "the modules code starts in superstar_moves.py");

        // Regression: multiple inline `"code in X/"` phrases and earlier
        // non-folder `"code in ..."` text must all be rewritten cleanly.
        let b4 = clean_story_bullet(
            "It explains code in plain English, code in modules/, and code in scripts/.",
            "Group036_FA26",
            &parts,
        );
        assert_eq!(
            b4,
            "it explains code in plain English, supporting code in modules, and supporting code in scripts"
        );
    }

    #[test]
    fn offline_story_beats_have_expected_typed_beat_kinds() {
        let state = sample_story_state();
        assert_eq!(state.stops.first().unwrap().beat_kind, StoryBeatKind::Overview);
        assert_eq!(state.stops.last().unwrap().beat_kind, StoryBeatKind::Summary);
        for middle in &state.stops[1..state.stops.len() - 1] {
            assert_eq!(middle.beat_kind, StoryBeatKind::Structural);
        }
    }
}
