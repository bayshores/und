//! The Story: 6 stops through a project, built from the code map with
//! no AI. The panel tells each stop, and the Stack marks its files.

use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

use gpui::Window;
use und_core::model::{EdgeKind, NodeKind};
use und_core::overview::{Overview, OverviewPart};
use und_core::parts::PartKind;
use und_core::plain::{humanize_words, plain_role_for_file};
use und_core::view::{GraphIndex, ROOT_VIEW};

use crate::assets::{
    icon_path_for_file, ICON_CSS, ICON_GNUBASH, ICON_HTML5, ICON_PYTHON, ICON_REACT, ICON_RUST,
    ICON_TYPESCRIPT, ICON_VITE,
};

#[allow(dead_code)]
pub const STORY_STOP_COUNT: usize = 6;

const WORLD_CARD_W: f32 = 260.0;
const WORLD_CARD_H: f32 = 266.0;
const WORLD_CARD_BOTTOM_H: f32 = 250.0;
const WORLD_GAP_X: f32 = 42.0;
const WORLD_GAP_Y: f32 = 62.0;

/// Callback invoked when the user clicks a file in the Story panel.
pub type FileOpenCallback = Rc<dyn Fn(String, &mut Window, &mut gpui::App)>;

/// Visual language tint for a part card's official Simple Icon.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PartIconKind {
    Rust,
    React,
    TypeScript,
    Python,
    Html,
    Css,
    Bash,
    Vite,
    Neutral,
}

/// One key file preview row rendered inside an Overview part card.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OverviewPreviewFile {
    pub file_id: String,
    pub plain_role: String,
    pub file_name: String,
    pub icon_path: Option<&'static str>,
    pub is_entry: bool,
}

/// A real project part laid out in deterministic world space on the Overview canvas.
#[derive(Debug, Clone, PartialEq)]
pub struct OverviewPartCard {
    pub id: String,
    pub name: String,
    pub folder: String,
    pub description: String,
    pub files: usize,
    pub code_files: usize,
    pub other_files: usize,
    pub program: bool,
    pub icon_path: Option<&'static str>,
    pub icon_kind: PartIconKind,
    pub preview_files: Vec<OverviewPreviewFile>,
    pub world_cx: f32,
    pub world_cy: f32,
    pub world_w: f32,
    pub world_h: f32,
}

/// Aggregated connection between two displayed Overview part cards.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OverviewLink {
    pub src_part_id: String,
    pub dst_part_id: String,
    pub edge_count: usize,
    pub label: String,
    pub has_request: bool,
}

/// Highlighted corridor drawn with a luminous bus and anchored pill on the active stop.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActiveCorridor {
    pub src_part_id: String,
    pub dst_part_id: String,
    pub label: String,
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

/// One stop of the 6-stop guided Story tour.
#[derive(Debug, Clone, PartialEq)]
pub struct StoryStop {
    pub index: usize,
    pub title: String,
    pub short_subtitle: String,
    pub explanation: String,
    pub highlighted_parts: Vec<String>,
    pub highlighted_files: Vec<String>,
    pub active_corridor: Option<ActiveCorridor>,
    pub key_files: Vec<StoryKeyFile>,
}

/// Step 6 ("Explain it in 30 seconds") plain-English summary content.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StorySummary {
    pub bullets: [String; 3],
    pub clipboard_text: String,
}

/// The state of the Story tab: its 6 stops and the one you are at. The
/// panel (`StorySheet`) reads it, and so does the Stack, to mark the
/// files of the stop.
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
}

impl StoryState {
    /// Builds the 4-part Overview layout and 6-stop Story narrative from real
    /// `und_core` graph, overview, and tour data.
    pub fn from_project(
        project_name: &str,
        index: &GraphIndex,
        overview: &Overview,
        elapsed_ms: u128,
    ) -> Self {
        let clean_project_name = sanitize_plain_text(project_name);
        let tour = index.tour(None);

        // Map every code file to its owning part id (`layer:<slug>`) and incoming user count.
        let entry_set: BTreeSet<usize> = index.program_entry_files().into_iter().collect();
        let incoming_counts = file_incoming_counts(index);
        let outgoing_counts = file_outgoing_counts(index);

        let mut part_files: BTreeMap<String, Vec<usize>> = BTreeMap::new();
        for (idx, node) in index.nodes().iter().enumerate() {
            if node.kind != NodeKind::File || index.file_of(idx) != Some(idx) {
                continue;
            }
            if let Some(part_id) = part_id_for_node(index, &node.id) {
                part_files.entry(part_id).or_default().push(idx);
            }
        }

        // Gather real inter-part edges from the root view.
        let root_links = collect_root_links(index, elapsed_ms);

        // Pick up to 4 primary parts for the Overview canvas, ensuring the strongest
        // connected pair is included and placed in adjacent hub/target slots.
        let selected_overview_parts = select_overview_parts(&overview.parts, &root_links);
        let ordered_parts = arrange_part_slots(selected_overview_parts, &root_links);
        let part_titles = clean_distinct_part_titles(&ordered_parts);

        let mut part_cards: Vec<OverviewPartCard> = Vec::with_capacity(ordered_parts.len());
        let slot_positions = compute_slot_positions(ordered_parts.len());

        for ((part, clean_name), (cx, cy, w, h)) in
            ordered_parts.iter().zip(part_titles).zip(slot_positions)
        {
            let file_indices = part_files.get(&part.id).cloned().unwrap_or_default();
            let preview_files = build_preview_files(
                index,
                &file_indices,
                &entry_set,
                &incoming_counts,
                &outgoing_counts,
            );
            let (icon_path, icon_kind) =
                detect_part_icon(index, &part.id, &file_indices, &preview_files);
            let folder = if part.folder.is_empty() {
                "project root".to_string()
            } else {
                part.folder.trim_end_matches('/').to_string()
            };
            let description = sanitize_plain_text(&part.line);

            part_cards.push(OverviewPartCard {
                id: part.id.clone(),
                name: clean_name,
                folder,
                description,
                files: part.files,
                code_files: part.code_files,
                other_files: part.other_files,
                program: part.program,
                icon_path,
                icon_kind,
                preview_files,
                world_cx: cx,
                world_cy: cy,
                world_w: w,
                world_h: h,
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

        Self {
            project_name: clean_project_name,
            elapsed_ms,
            stops,
            summary,
            current_step: 0,
            copied_feedback: false,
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
    pub fn next_step(&mut self) -> bool {
        if self.current_step + 1 < self.stops.len() {
            self.go_to_step(self.current_step + 1);
            true
        } else {
            false
        }
    }

    /// Moves back to the previous Story stop. Returns `false` if already on Step 1.
    pub fn prev_step(&mut self) -> bool {
        if self.current_step > 0 {
            self.go_to_step(self.current_step - 1);
            true
        } else {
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

fn file_incoming_counts(index: &GraphIndex) -> Vec<usize> {
    let mut incoming: Vec<BTreeSet<usize>> = vec![BTreeSet::new(); index.nodes().len()];
    for (edge, &(src, dst)) in index.edges().iter().zip(index.edge_ends()) {
        if edge.kind == EdgeKind::TestedBy {
            continue;
        }
        let (Some(from), Some(to)) = (index.file_of(src), index.file_of(dst)) else {
            continue;
        };
        if from != to {
            incoming[to].insert(from);
        }
    }
    incoming.into_iter().map(|s| s.len()).collect()
}

fn file_outgoing_counts(index: &GraphIndex) -> Vec<usize> {
    let mut outgoing: Vec<BTreeSet<usize>> = vec![BTreeSet::new(); index.nodes().len()];
    for (edge, &(src, dst)) in index.edges().iter().zip(index.edge_ends()) {
        if edge.kind == EdgeKind::TestedBy {
            continue;
        }
        let (Some(from), Some(to)) = (index.file_of(src), index.file_of(dst)) else {
            continue;
        };
        if from != to {
            outgoing[from].insert(to);
        }
    }
    outgoing.into_iter().map(|s| s.len()).collect()
}

fn collect_root_links(index: &GraphIndex, elapsed_ms: u128) -> Vec<OverviewLink> {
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
            let label = if has_request {
                if elapsed_ms > 0 {
                    format!("reads live map in {:.2}s", elapsed_ms as f64 / 1000.0)
                } else {
                    "sends live requests".to_string()
                }
            } else if total == 1 {
                "shares 1 code link".to_string()
            } else {
                format!("shares {total} code links")
            };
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

/// Orders selected parts so the most-connected hub sits in slot 1 (top-center)
/// and its primary partner sits in slot 2 (top-right), matching the visual
/// rhythm of the approved 4-part Overview canvas.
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
        ordered.push(selected.remove(0)); // Slot 0: top-left
    }
    if let Some(h) = hub {
        ordered.push(h); // Slot 1: top-center hub
    }
    if let Some(p) = partner {
        ordered.push(p); // Slot 2: top-right partner
    }
    ordered.extend(selected); // Slot 3: bottom-center
    ordered
}

fn compute_slot_positions(count: usize) -> Vec<(f32, f32, f32, f32)> {
    let dx = WORLD_CARD_W + WORLD_GAP_X;
    let top_y = -(WORLD_CARD_H * 0.5 + WORLD_GAP_Y * 0.5) + 18.0;
    let bottom_y = WORLD_CARD_BOTTOM_H * 0.5 + WORLD_GAP_Y * 0.5 + 18.0;
    match count {
        0 => Vec::new(),
        1 => vec![(0.0, 0.0, WORLD_CARD_W + 48.0, WORLD_CARD_H + 16.0)],
        2 => vec![
            (-dx * 0.55, 0.0, WORLD_CARD_W + 20.0, WORLD_CARD_H),
            (dx * 0.55, 0.0, WORLD_CARD_W + 20.0, WORLD_CARD_H),
        ],
        3 => vec![
            (-dx * 0.55, top_y, WORLD_CARD_W + 12.0, WORLD_CARD_H),
            (dx * 0.55, top_y, WORLD_CARD_W + 12.0, WORLD_CARD_H),
            (0.0, bottom_y, WORLD_CARD_W + 12.0, WORLD_CARD_BOTTOM_H),
        ],
        _ => vec![
            (-dx, top_y, WORLD_CARD_W, WORLD_CARD_H),
            (0.0, top_y, WORLD_CARD_W, WORLD_CARD_H),
            (dx, top_y, WORLD_CARD_W, WORLD_CARD_H),
            (0.0, bottom_y, WORLD_CARD_W, WORLD_CARD_BOTTOM_H),
        ],
    }
}

/// Removes parenthetical disambiguators from part names (since the real folder is
/// rendered directly underneath) and differentiates collisions with plain words.
fn clean_distinct_part_titles(parts: &[&OverviewPart]) -> Vec<String> {
    let base_names: Vec<String> = parts
        .iter()
        .map(|part| {
            let stripped = strip_trailing_parens(&part.name);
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

fn detect_part_icon(
    index: &GraphIndex,
    part_id: &str,
    file_indices: &[usize],
    preview_files: &[OverviewPreviewFile],
) -> (Option<&'static str>, PartIconKind) {
    let slug = part_id.strip_prefix("layer:").unwrap_or(part_id);
    if let Some(part) = index.parts().iter().find(|p| p.id == slug) {
        if let Some(made) = part.made_with {
            let lower = made.to_ascii_lowercase();
            if lower.contains("react") {
                return (Some(ICON_REACT), PartIconKind::React);
            }
            if lower.contains("vite") {
                return (Some(ICON_VITE), PartIconKind::Vite);
            }
            if lower.contains("fastapi") || lower.contains("flask") || lower.contains("django") {
                return (Some(ICON_PYTHON), PartIconKind::Python);
            }
            if lower.contains("gpui") || lower.contains("tauri") || lower.contains("clap") {
                return (Some(ICON_RUST), PartIconKind::Rust);
            }
        }
        if matches!(part.kind, PartKind::Scripts) {
            return (Some(ICON_GNUBASH), PartIconKind::Bash);
        }
    }

    let mut icon_counts: BTreeMap<&'static str, usize> = BTreeMap::new();
    for &idx in file_indices {
        let node = &index.nodes()[idx];
        let path = node.path.as_deref().unwrap_or(&node.id);
        if let Some(icon) = icon_path_for_file(path) {
            *icon_counts.entry(icon).or_insert(0) += 1;
        }
    }
    let dominant = icon_counts
        .into_iter()
        .max_by_key(|&(_, count)| count)
        .map(|(icon, _)| icon)
        .or_else(|| preview_files.iter().find_map(|f| f.icon_path));

    let kind = match dominant {
        Some(ICON_RUST) => PartIconKind::Rust,
        Some(ICON_REACT) => PartIconKind::React,
        Some(ICON_TYPESCRIPT) => PartIconKind::TypeScript,
        Some(ICON_PYTHON) => PartIconKind::Python,
        Some(ICON_HTML5) => PartIconKind::Html,
        Some(ICON_CSS) => PartIconKind::Css,
        Some(ICON_GNUBASH) => PartIconKind::Bash,
        Some(ICON_VITE) => PartIconKind::Vite,
        _ => PartIconKind::Neutral,
    };
    (dominant, kind)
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
    elapsed_ms: u128,
) -> Vec<StoryStop> {
    let all_part_ids: Vec<String> = parts.iter().map(|p| p.id.clone()).collect();
    let part_names_list: String = parts
        .iter()
        .map(|p| p.name.as_str())
        .collect::<Vec<_>>()
        .join(", ");

    // Helper to look up a generated tour step by its page marker or position.
    let find_page = |page: &str| tour.steps.iter().find(|s| s.page.as_deref() == Some(page));

    // Stop 1: What this project is.
    let step1_text = find_page("about")
        .map(|s| sanitize_plain_text(&s.text))
        .unwrap_or_else(|| sanitize_plain_text(&overview.summary));
    let step1_files = collect_entry_key_files(index, overview, 2);
    let stop1 = StoryStop {
        index: 0,
        title: "What this project is".to_string(),
        short_subtitle: "Plain overview before any map".to_string(),
        explanation: concise_two_sentences(&step1_text),
        highlighted_parts: all_part_ids.clone(),
        highlighted_files: Vec::new(),
        active_corridor: None,
        key_files: step1_files,
    };

    // Stop 2: Its N parts.
    let parts_heading = if parts.len() == 1 {
        "Its main part".to_string()
    } else {
        format!("Its {} parts", parts.len())
    };
    let step2_text = find_page("parts")
        .map(|s| sanitize_plain_text(&s.text))
        .unwrap_or_else(|| format!("{project_name} is organized into {part_names_list}."));
    let stop2 = StoryStop {
        index: 1,
        title: parts_heading,
        short_subtitle: if part_names_list.is_empty() {
            "How the project is organized".to_string()
        } else {
            part_names_list.clone()
        },
        // The Map's panel says how many of these files it shows. Both
        // take the words for the numbers from `und_core`.
        explanation: format!(
            "{} In all, {}.",
            concise_two_sentences(&step2_text),
            overview.files_line()
        )
        .trim_start()
        .to_string(),
        highlighted_parts: all_part_ids.clone(),
        highlighted_files: Vec::new(),
        active_corridor: None,
        key_files: collect_part_lead_files(parts, 3),
    };

    // Stop 3: Where each part starts.
    let step3_text = find_page("starts")
        .map(|s| sanitize_plain_text(&s.text))
        .unwrap_or_else(|| {
            "A starting file is the first place code runs when you launch a part of the project."
                .to_string()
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
    let start_part_ids: Vec<String> = parts
        .iter()
        .filter(|p| p.preview_files.iter().any(|f| f.is_entry))
        .map(|p| p.id.clone())
        .collect();
    let stop3_parts = if start_part_ids.is_empty() {
        all_part_ids.clone()
    } else {
        start_part_ids
    };
    let stop3 = StoryStop {
        index: 2,
        title: "Where each part starts".to_string(),
        short_subtitle: "First files that run when it starts".to_string(),
        explanation: concise_two_sentences(&step3_text),
        highlighted_parts: stop3_parts,
        highlighted_files: start_file_ids,
        active_corridor: None,
        key_files: start_files,
    };

    // Stop 4: How the main parts talk to each other (with anchored corridor pill!).
    let primary_link = links.first();
    let (step4_title, step4_sub, step4_text, step4_corridor, step4_parts, step4_files, step4_keys) =
        if let Some(link) = primary_link {
            let src_card = parts.iter().find(|p| p.id == link.src_part_id);
            let dst_card = parts.iter().find(|p| p.id == link.dst_part_id);
            let src_name = src_card.map(|p| p.name.as_str()).unwrap_or("App");
            let dst_name = dst_card.map(|p| p.name.as_str()).unwrap_or("Core");

            let title = format!("How {src_name} talks to {dst_name}");
            let sub = format!("{src_name} {}", link.label);
            let flow_step = tour
                .steps
                .iter()
                .find(|s| s.page.is_none() && s.title.starts_with("From the "));
            let explanation = flow_step
                .map(|s| concise_two_sentences(&sanitize_plain_text(&s.text)))
                .unwrap_or_else(|| {
                    if elapsed_ms > 0 {
                        format!(
                            "When you open {project_name}, {src_name} reads from {dst_name} across {} real code links so every screen stays grounded in source files.",
                            link.edge_count
                        )
                    } else {
                        format!(
                            "{src_name} reads directly from {dst_name} across {} real code links so every interaction traces back to proven files.",
                            link.edge_count
                        )
                    }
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

            (
                title,
                sub,
                explanation,
                Some(ActiveCorridor {
                    src_part_id: link.src_part_id.clone(),
                    dst_part_id: link.dst_part_id.clone(),
                    label: link.label.clone(),
                }),
                vec![link.src_part_id.clone(), link.dst_part_id.clone()],
                hi_files,
                key_files,
            )
        } else {
            let first_part = parts.first().map(|p| p.id.clone()).into_iter().collect();
            let title = "What happens when it runs".to_string();
            let sub = "How files work together when the program runs".to_string();
            let text = tour
                .steps
                .iter()
                .find(|s| s.page.is_none())
                .map(|s| concise_two_sentences(&sanitize_plain_text(&s.text)))
                .unwrap_or_else(|| {
                    format!(
                        "{project_name} runs from its starting files and calls into shared helpers as you use it."
                    )
                });
            (
                title,
                sub,
                text,
                None,
                first_part,
                Vec::new(),
                collect_entry_key_files(index, overview, 3),
            )
        };

    let stop4 = StoryStop {
        index: 3,
        title: step4_title,
        short_subtitle: step4_sub,
        explanation: step4_text,
        highlighted_parts: step4_parts,
        highlighted_files: step4_files,
        active_corridor: step4_corridor,
        key_files: step4_keys,
    };

    // Stop 5: What most code relies on.
    let hub_files = collect_most_relied_files(index, entry_set, incoming, parts, 3);
    let hub_file_ids: Vec<String> = hub_files.iter().map(|f| f.id.clone()).collect();
    let mut hub_part_ids: Vec<String> = hub_files
        .iter()
        .filter_map(|f| part_id_for_node(index, &f.id))
        .collect();
    hub_part_ids.sort();
    hub_part_ids.dedup();
    if hub_part_ids.is_empty() {
        hub_part_ids = all_part_ids.clone();
    }
    let relied_tour_step = tour
        .steps
        .iter()
        .find(|s| s.title.starts_with("What most of the code relies on"));
    let step5_text = relied_tour_step
        .map(|s| concise_two_sentences(&sanitize_plain_text(&s.text)))
        .unwrap_or_else(|| {
            if let Some(first) = hub_files.first() {
                format!(
                    "{} is one of the shared pieces used most widely across {project_name}. Changing a shared hub reaches every screen that depends on it.",
                    first.plain_role
                )
            } else {
                format!(
                    "Shared modules hold data shapes and helpers reused across {project_name}."
                )
            }
        });
    let stop5 = StoryStop {
        index: 4,
        title: "What most code relies on".to_string(),
        short_subtitle: "Shared pieces used across the project".to_string(),
        explanation: step5_text,
        highlighted_parts: hub_part_ids,
        highlighted_files: hub_file_ids,
        active_corridor: None,
        key_files: hub_files,
    };

    // Stop 6: Explain it in 30 seconds.
    let stop6 = StoryStop {
        index: 5,
        title: "Explain it in 30 seconds".to_string(),
        short_subtitle: "One short summary you can say out loud".to_string(),
        explanation: format!(
            "Here is {project_name} in plain English. Copy this summary anytime you need to explain how the project fits together."
        ),
        highlighted_parts: all_part_ids,
        highlighted_files: Vec::new(),
        active_corridor: None,
        key_files: Vec::new(),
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
            "{project_name} has {} in {}.",
            overview.files_line(),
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
            format!("Its main parts are {names}.")
        }
    });

    let bullet3 = sentences.get(2).cloned().unwrap_or_else(|| {
        if let Some(first_start) = overview.starts.first() {
            format!(
                "Execution starts in {} inside {}.",
                sanitize_plain_text(&first_start.id),
                sanitize_plain_text(&strip_trailing_parens(&first_start.part))
            )
        } else {
            format!(
                "Every file and connection in {project_name} is mapped directly from local source code."
            )
        }
    });

    let bullets = [bullet1, bullet2, bullet3];
    let clipboard_text = format!(
        "{project_name} in 30 seconds:\n- {}\n- {}\n- {}",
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
                part_name: sanitize_plain_text(&strip_trailing_parens(&start.part)),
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
                .unwrap_or("Project")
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
        if tail.ends_with(['.', '!', '?']) {
            out.push(tail.to_string());
        } else {
            out.push(format!("{tail}."));
        }
    }
    out
}

fn concise_two_sentences(text: &str) -> String {
    let sentences = split_clean_sentences(text);
    if sentences.is_empty() {
        return text.trim().to_string();
    }
    let joined = sentences.into_iter().take(2).collect::<Vec<_>>().join(" ");
    if joined.chars().count() <= 240 {
        joined
    } else {
        let mut clipped: String = joined.chars().take(236).collect();
        if let Some(space) = clipped.rfind(' ') {
            clipped.truncate(space);
        }
        clipped.push('.');
        clipped
    }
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
                " In all, 8 files: 5 code files, 3 other files (documents and settings)."
            ),
            "{parts}"
        );
        assert_eq!(parts.matches("code files").count(), 1, "{parts}");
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
        assert!(formatted.starts_with("UnderstandAnything in 30 seconds:\n- "));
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
}
