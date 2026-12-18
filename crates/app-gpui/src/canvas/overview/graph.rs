//! Graph & part ranking helpers for building Story beats from `GraphIndex`.

use std::collections::{BTreeMap, BTreeSet};

use und_core::model::{EdgeKind, NodeKind};
use und_core::overview::{Overview, OverviewPart};
use und_core::parts::spoken_part_name;
use und_core::plain::{humanize_words, plain_role_for_file};
use und_core::view::{GraphIndex, ROOT_VIEW};

use crate::assets::icon_path_for_file;

use super::prose::{link_words, sanitize_plain_text, strip_trailing_parens};
use super::{OverviewLink, OverviewPartCard, OverviewPreviewFile, StoryKeyFile};

pub(super) fn part_id_for_node(index: &GraphIndex, node_id: &str) -> Option<String> {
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

pub(super) fn file_edge_degrees(index: &GraphIndex) -> (Vec<usize>, Vec<usize>) {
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

pub(super) fn collect_root_links(index: &GraphIndex) -> Vec<OverviewLink> {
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

pub(super) fn select_overview_parts<'a>(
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
pub(super) fn arrange_part_slots<'a>(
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

/// A part's name as the app shows it: "web app". A name an AI gave
/// stays as it wrote it.
pub(crate) fn shown_part_name(part: &OverviewPart) -> String {
    if part.named_by_ai {
        part.name.clone()
    } else {
        spoken_part_name(&part.name)
    }
}

/// Removes parenthetical disambiguators from part names (since the real folder is
/// rendered directly underneath) and differentiates collisions with plain words.
pub(super) fn clean_distinct_part_titles(parts: &[&OverviewPart]) -> Vec<String> {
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

pub(super) fn build_preview_files(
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

pub(super) fn collect_entry_key_files(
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

pub(super) fn collect_part_lead_files(
    parts: &[OverviewPartCard],
    limit: usize,
) -> Vec<StoryKeyFile> {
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

pub(super) fn collect_most_relied_files(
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

pub(super) fn key_files_from_paths(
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

/// Two key files of one stop can have the same plain name, for example
/// "App Entry" for the start file of two parts. Shown like that, they
/// read as one file listed twice. Each of them gets what tells it apart
/// behind its name: its part ("App Entry · Web app"), or its file name
/// when they are in one part, or its path when the file names are the
/// same too. A name that is there once stays as it is.
pub(super) fn tell_same_names_apart(files: &mut [StoryKeyFile]) {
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
