//! General bespoke 3D parts layout (`layout_general`) for any scanned codebase.

use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet};

use crate::model::{EdgeKind, NodeKind};
use crate::parts::PartKind;
use crate::view::GraphIndex;

use super::assemble::{
    assemble_parts_scene, build_general_bridge_specs, cap_general_bridges, general_first_rank,
    GeneralBridge, GroundInput,
};
use super::notebook::{is_notebook_primary, layout_notebook};
use super::{
    candidate, lines_of, source_order, BlockRole, Draft, GeneralGroup, PartsScene,
    GENERAL_MAX_BLOCKS_PER_SLAB, GENERAL_MAX_GROUNDS, GENERAL_MAX_SLABS_PER_GROUND,
    MAX_BLOCKS_PER_GROUND,
};

/// Builds a bespoke 3D `PartsScene` for any scanned codebase with at least
/// one file — used whenever the web-app/server (`build_parts`), CLI command
/// (`layout_commands`), or agent-explained feature layouts do not apply.
///
/// Groups the project's real parts or top-level directories into 1–5 balanced
/// 3D island grounds, curates key entry/hub/connected file slabs and symbol
/// blocks, and spans real inter-ground dependency bridges across the gap.
/// Deterministic for a given `GraphIndex`. Returns `None` only when `index`
/// contains no files.
pub fn layout_general(index: &GraphIndex) -> Option<PartsScene> {
    if is_notebook_primary(index) {
        if let Some(notebook_scene) = layout_notebook(index) {
            return Some(notebook_scene);
        }
    }
    let nodes = index.nodes();
    let mut files: Vec<usize> = nodes
        .iter()
        .enumerate()
        .filter(|&(idx, node)| {
            node.kind == NodeKind::File && index.file_of(idx) == Some(idx) && !index.is_test(idx)
        })
        .map(|(idx, _)| idx)
        .collect();
    // If a repo only has test files, still give it a bespoke 3D scene.
    if files.is_empty() {
        files = nodes
            .iter()
            .enumerate()
            .filter(|&(idx, node)| node.kind == NodeKind::File && index.file_of(idx) == Some(idx))
            .map(|(idx, _)| idx)
            .collect();
    }
    if files.is_empty() {
        return None;
    }

    let entry_set: BTreeSet<usize> = index.entry_files().iter().copied().collect();
    let (used_by, uses) = index.file_links();
    let file_set: BTreeSet<usize> = files.iter().copied().collect();

    let groups = general_groups(index, &files, &entry_set, &used_by, &uses);
    if groups.is_empty() {
        return None;
    }

    // Map each file to its group index.
    let mut file_group: BTreeMap<usize, usize> = BTreeMap::new();
    for (g, group) in groups.iter().enumerate() {
        for &f in &group.files {
            file_group.insert(f, g);
        }
    }

    // Collect directed inter-group edges `(from_file, to_file, count)` from
    // non-test code edges.
    let mut pair_edges: BTreeMap<(usize, usize), usize> = BTreeMap::new();
    let mut file_cross_degree: BTreeMap<usize, usize> = BTreeMap::new();
    let mut group_out_count: Vec<usize> = vec![0; groups.len()];
    let mut group_in_count: Vec<usize> = vec![0; groups.len()];
    for (edge, &(src, dst)) in index.edges().iter().zip(index.edge_ends()) {
        if matches!(edge.kind, EdgeKind::Contains | EdgeKind::TestedBy) {
            continue;
        }
        let (Some(from_file), Some(to_file)) = (index.file_of(src), index.file_of(dst)) else {
            continue;
        };
        if from_file == to_file || !file_set.contains(&from_file) || !file_set.contains(&to_file) {
            continue;
        }
        let (Some(&from_g), Some(&to_g)) = (file_group.get(&from_file), file_group.get(&to_file))
        else {
            continue;
        };
        if from_g == to_g {
            continue;
        }
        *pair_edges.entry((from_file, to_file)).or_default() += 1;
        *file_cross_degree.entry(from_file).or_default() += 1;
        *file_cross_degree.entry(to_file).or_default() += 1;
        group_out_count[from_g] += 1;
        group_in_count[to_g] += 1;
    }

    // Choose the primary sending ground (ground 0): prefers a ground with
    // outgoing edges to other grounds, tie-breaking by having an entry file
    // and then by size.
    let sender_idx = (0..groups.len())
        .max_by_key(|&g| {
            let has_entry = groups[g].files.iter().any(|f| entry_set.contains(f));
            (
                group_out_count[g],
                has_entry,
                groups[g].files.len(),
                Reverse(g),
            )
        })
        .unwrap_or(0);

    // Build curated drafts per group.
    let mut drafts: Vec<Draft> = Vec::with_capacity(groups.len());
    for (g, group) in groups.iter().enumerate() {
        let mut draft = Draft::default();
        let group_files: BTreeSet<usize> = group.files.iter().copied().collect();
        let mut ranked = group.files.clone();
        ranked.sort_by_key(|&f| {
            let is_entry = entry_set.contains(&f);
            let cross = file_cross_degree.get(&f).copied().unwrap_or(0);
            let incoming = used_by.get(&f).map_or(0, BTreeSet::len);
            let outgoing = uses.get(&f).map_or(0, BTreeSet::len);
            let loc = lines_of(index, f);
            (
                !is_entry,
                Reverse(cross),
                Reverse(incoming),
                Reverse(outgoing),
                Reverse(loc),
                nodes[f].id.as_str(),
            )
        });

        let mut kept_blocks_total = 0usize;
        for (rank_pos, &file) in ranked.iter().enumerate() {
            if rank_pos >= GENERAL_MAX_SLABS_PER_GROUND
                || kept_blocks_total >= MAX_BLOCKS_PER_GROUND
            {
                break;
            }
            let is_entry = entry_set.contains(&file);
            if is_entry {
                draft.starts.insert(file);
            }
            let cross = file_cross_degree.get(&file).copied().unwrap_or(0);
            let role = if g == sender_idx && cross > 0 {
                BlockRole::Sends
            } else if g != sender_idx && cross > 0 {
                BlockRole::Handles
            } else {
                BlockRole::Used
            };

            let mut sym_list: Vec<usize> = index
                .symbols_of_file(file)
                .iter()
                .copied()
                .filter(|&s| {
                    matches!(nodes[s].kind, NodeKind::Function | NodeKind::Class)
                        && !index.is_test(s)
                })
                .collect();
            let chosen_nodes: Vec<usize> = if sym_list.is_empty() {
                vec![file]
            } else {
                // Prefer `main`, exported symbols, and symbols called by other files.
                let mut sym_in: BTreeMap<usize, usize> = BTreeMap::new();
                for (edge, &(from, to)) in index.edges().iter().zip(index.edge_ends()) {
                    if edge.kind != EdgeKind::Contains
                        && index.file_of(to) == Some(file)
                        && index.file_of(from) != Some(file)
                    {
                        *sym_in.entry(to).or_default() += 1;
                    }
                }
                sym_list.sort_by_key(|&s| {
                    let is_main = nodes[s].name == "main" && nodes[s].kind == NodeKind::Function;
                    let called = sym_in.get(&s).copied().unwrap_or(0);
                    let exported = nodes[s].exported;
                    let loc = lines_of(index, s);
                    (
                        !is_main,
                        Reverse(called),
                        !exported,
                        Reverse(loc),
                        source_order(index, s),
                    )
                });
                let budget =
                    (MAX_BLOCKS_PER_GROUND - kept_blocks_total).min(GENERAL_MAX_BLOCKS_PER_SLAB);
                let kept_count = sym_list.len().min(budget).max(1);
                let left_out = sym_list.len().saturating_sub(kept_count);
                if left_out > 0 {
                    draft.left_out.insert(file, left_out);
                }
                sym_list.into_iter().take(kept_count).collect()
            };

            let row = if cross > 0 {
                0
            } else if is_entry {
                2
            } else {
                1
            };
            draft.rows.insert(file, row);
            for &node in &chosen_nodes {
                let mut cand = candidate(index, node, file, role);
                cand.linked = cross;
                cand.total = cross + used_by.get(&file).map_or(0, BTreeSet::len);
                draft.candidates.insert(node, cand);
                draft.kept.entry(file).or_default().push(node);
                kept_blocks_total += 1;
            }
        }
        // Make sure `quiet_files` counts files in this group that didn't get a slab.
        let _ = group_files;
        drafts.push(draft);
    }

    // Collect candidate inter-ground bridges from `sender_idx` to other grounds
    // (or in either direction if `sender_idx` only receives, normalizing direction
    // from ground 0 across the gap to the answering grounds).
    let mut bridge_cands: Vec<GeneralBridge> = Vec::new();
    for (&(f1, f2), &weight) in &pair_edges {
        let g1 = file_group[&f1];
        let g2 = file_group[&f2];
        let (send_f, ans_f, ans_g) = if g1 == sender_idx && g2 != sender_idx {
            (f1, f2, g2)
        } else if g2 == sender_idx && g1 != sender_idx {
            (f2, f1, g1)
        } else {
            continue;
        };
        let Some(send_blocks) = drafts[sender_idx].kept.get(&send_f) else {
            continue;
        };
        let Some(ans_blocks) = drafts[ans_g].kept.get(&ans_f) else {
            continue;
        };
        let (Some(&from_node), Some(&to_node)) = (send_blocks.first(), ans_blocks.first()) else {
            continue;
        };
        // Avoid duplicate bridges between the same file pair.
        if bridge_cands
            .iter()
            .any(|c| c.from_file == send_f && c.to_file == ans_f)
        {
            continue;
        }
        bridge_cands.push(GeneralBridge {
            from_file: send_f,
            to_file: ans_f,
            to_group: ans_g,
            to_node,
            from_node,
            weight,
        });
    }
    let (chosen_bridges, left_out_bridges) = cap_general_bridges(nodes, bridge_cands);
    let first_rank = general_first_rank(&chosen_bridges);

    // Order the other (answering) grounds: those with bridges first, then by size.
    let mut answer_order: Vec<usize> = (0..groups.len()).filter(|&g| g != sender_idx).collect();
    answer_order.sort_by_key(|&g| {
        let first = chosen_bridges.iter().position(|c| c.to_group == g);
        (
            first.unwrap_or(usize::MAX),
            Reverse(groups[g].files.len()),
            g,
        )
    });
    let group_to_answer_pos: BTreeMap<usize, usize> = answer_order
        .iter()
        .enumerate()
        .map(|(pos, &g)| (g, pos))
        .collect();
    let answer_inputs: Vec<GroundInput<'_>> = answer_order
        .iter()
        .map(|&g| GroundInput::for_group(&groups[g], &drafts[g]))
        .collect();
    let bridge_specs = build_general_bridge_specs(
        nodes,
        &groups,
        sender_idx,
        &group_to_answer_pos,
        &chosen_bridges,
    );

    Some(assemble_parts_scene(
        index,
        GroundInput::for_group(&groups[sender_idx], &drafts[sender_idx]),
        &answer_inputs,
        &bridge_specs,
        &first_rank,
        false,
        left_out_bridges,
        0,
    ))
}

/// Groups a codebase's files into 1–5 balanced grounds for `layout_general`.
fn general_groups(
    index: &GraphIndex,
    files: &[usize],
    entry_set: &BTreeSet<usize>,
    used_by: &BTreeMap<usize, BTreeSet<usize>>,
    uses: &BTreeMap<usize, BTreeSet<usize>>,
) -> Vec<GeneralGroup> {
    let nodes = index.nodes();
    let parts = index.parts();

    // 1. First try real `GraphIndex::parts()` when the project has >= 2
    //    non-empty parts.
    let mut by_part: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for &f in files {
        let part = index.part_number_of(f).unwrap_or(0);
        by_part.entry(part).or_default().push(f);
    }
    if by_part.len() >= 2 {
        let mut groups: Vec<GeneralGroup> = by_part
            .into_iter()
            .map(|(part, pfiles)| {
                let (kind, name) = parts
                    .get(part)
                    .map(|p| (p.kind, p.name.clone()))
                    .unwrap_or((PartKind::Code, format!("part {}", part + 1)));
                GeneralGroup {
                    part,
                    kind,
                    name,
                    files: pfiles,
                }
            })
            .collect();
        collapse_groups(&mut groups, GENERAL_MAX_GROUNDS);
        return groups;
    }

    // 2. Single-part project: group by top-level meaningful directory.
    let single_part = by_part.keys().next().copied().unwrap_or(0);
    let (single_kind, single_name) = parts
        .get(single_part)
        .map(|p| (p.kind, p.name.clone()))
        .unwrap_or((PartKind::Library, "project".to_string()));

    let rel_paths: Vec<(usize, Vec<&str>)> = files
        .iter()
        .map(|&f| {
            let raw = nodes[f].path.as_deref().unwrap_or(&nodes[f].id);
            let segs: Vec<&str> = raw.split('/').filter(|s| !s.is_empty()).collect();
            (f, segs)
        })
        .collect();

    // Strip any shared leading directory prefix (such as `src/` or `lib/`)
    // as long as every file still has at least one segment left.
    let mut prefix_len = 0usize;
    loop {
        let first_dir = rel_paths
            .first()
            .and_then(|(_, segs)| (segs.len() > prefix_len + 1).then_some(segs[prefix_len]));
        let Some(dir) = first_dir else {
            break;
        };
        if rel_paths
            .iter()
            .all(|(_, segs)| segs.len() > prefix_len + 1 && segs[prefix_len] == dir)
        {
            prefix_len += 1;
        } else {
            break;
        }
    }

    let mut by_dir: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    for (f, segs) in &rel_paths {
        let key = if segs.len() > prefix_len + 1 {
            segs[prefix_len].to_string()
        } else {
            "core".to_string()
        };
        by_dir.entry(key).or_default().push(*f);
    }

    if by_dir.len() >= 2 {
        let mut groups: Vec<GeneralGroup> = by_dir
            .into_iter()
            .map(|(dir, dfiles)| GeneralGroup {
                part: single_part,
                kind: single_kind,
                name: dir,
                files: dfiles,
            })
            .collect();
        collapse_groups(&mut groups, GENERAL_MAX_GROUNDS);
        return groups;
    }

    // 3. Flat single-directory project: split into 2 balanced grounds when
    //    there are >= 4 files and clear entry/caller vs core/shared files.
    if files.len() >= 4 {
        let mut entry_side = Vec::new();
        let mut core_side = Vec::new();
        for &f in files {
            let incoming = used_by.get(&f).map_or(0, BTreeSet::len);
            let outgoing = uses.get(&f).map_or(0, BTreeSet::len);
            if entry_set.contains(&f) || (outgoing > incoming && incoming == 0) {
                entry_side.push(f);
            } else {
                core_side.push(f);
            }
        }
        if !entry_side.is_empty() && !core_side.is_empty() {
            return vec![
                GeneralGroup {
                    part: single_part,
                    kind: single_kind,
                    name: "entry".to_string(),
                    files: entry_side,
                },
                GeneralGroup {
                    part: single_part,
                    kind: single_kind,
                    name: "core".to_string(),
                    files: core_side,
                },
            ];
        }
    }

    vec![GeneralGroup {
        part: single_part,
        kind: single_kind,
        name: single_name,
        files: files.to_vec(),
    }]
}

/// Keeps at most `max_grounds` balanced groups, merging the smallest overflow
/// groups into one `"other"` group so the 3D scene stays clean and readable.
fn collapse_groups(groups: &mut Vec<GeneralGroup>, max_grounds: usize) {
    if groups.len() <= max_grounds {
        return;
    }
    groups.sort_by(|a, b| b.files.len().cmp(&a.files.len()).then(a.name.cmp(&b.name)));
    let overflow = groups.split_off(max_grounds - 1);
    let mut merged_files = Vec::new();
    let part = overflow.first().map_or(0, |g| g.part);
    let kind = overflow.first().map_or(PartKind::Code, |g| g.kind);
    for g in overflow {
        merged_files.extend(g.files);
    }
    if !merged_files.is_empty() {
        groups.push(GeneralGroup {
            part,
            kind,
            name: "other".to_string(),
            files: merged_files,
        });
    }
}
