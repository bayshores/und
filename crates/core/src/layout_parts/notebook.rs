//! Pipeline-oriented 3D parts layout (`layout_notebook`) for Jupyter notebook projects.

use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet};

use crate::model::{EdgeKind, NodeKind};
use crate::parts::PartKind;
use crate::view::GraphIndex;

use super::assemble::{
    assemble_parts_scene, build_general_bridge_specs, cap_general_bridges, general_first_rank,
    GeneralBridge, GroundInput,
};
use super::{
    candidate, lines_of, source_order, BlockRole, Draft, GeneralGroup, PartsScene,
    GENERAL_MAX_BLOCKS_PER_SLAB, GENERAL_MAX_SLABS_PER_GROUND, MAX_BLOCKS_PER_GROUND,
    MAX_BLOCKS_PER_SLAB,
};

/// True when `index` is primarily a Jupyter notebook / data-science project
/// rather than a general app/server/library repo that merely contains an
/// incidental example notebook.
pub(super) fn is_notebook_primary(index: &GraphIndex) -> bool {
    if index.parts().iter().any(|p| {
        matches!(
            p.kind,
            PartKind::WebApp
                | PartKind::Server
                | PartKind::DesktopApp
                | PartKind::PhoneApp
                | PartKind::CommandLine
        )
    }) {
        return false;
    }
    let nodes = index.nodes();
    let mut notebooks: BTreeSet<usize> = BTreeSet::new();
    let mut code_helpers: BTreeSet<usize> = BTreeSet::new();
    for (idx, node) in nodes.iter().enumerate() {
        if node.kind != NodeKind::File || index.file_of(idx) != Some(idx) || index.is_test(idx) {
            continue;
        }
        if node.is_notebook() {
            notebooks.insert(idx);
        } else if !node.is_dataset() {
            code_helpers.insert(idx);
        }
    }
    if notebooks.is_empty() {
        return false;
    }
    if code_helpers.is_empty() || notebooks.len() >= code_helpers.len() {
        return true;
    }
    let mut linked_helpers: BTreeSet<usize> = BTreeSet::new();
    for (edge, &(src, dst)) in index.edges().iter().zip(index.edge_ends()) {
        if matches!(edge.kind, EdgeKind::Contains | EdgeKind::TestedBy) {
            continue;
        }
        let (Some(from_file), Some(to_file)) = (index.file_of(src), index.file_of(dst)) else {
            continue;
        };
        if notebooks.contains(&from_file) && code_helpers.contains(&to_file) {
            linked_helpers.insert(to_file);
        }
    }
    code_helpers.len() <= GENERAL_MAX_SLABS_PER_GROUND
        && linked_helpers.len() * 2 >= code_helpers.len()
}

/// Builds a pipeline-oriented 3D `PartsScene` for Jupyter Notebook / data
/// science projects:
/// - Ground 0 (`GroundSide::Sends`, `PartKind::Notebook`): `.ipynb` notebooks,
///   each laid out with its `NotebookSection` blocks in analytical pipeline
///   order (`Data` -> `Clean` -> `Explore` -> `Analyze` -> `Model` -> `Results`).
/// - Answering grounds (`GroundSide::Answers`): structured `Datasets` (`.csv`,
///   `.tsv`, `.parquet`, `.feather`) and linked helper code modules (`.py`,
///   etc.) anchored across the gap with bridges for real `Calls`/`Imports`/
///   `Reads`/`Writes` edges.
///
/// Returns `None` when `index` has no `.ipynb` notebook files.
pub fn layout_notebook(index: &GraphIndex) -> Option<PartsScene> {
    let nodes = index.nodes();
    let mut notebooks: Vec<usize> = nodes
        .iter()
        .enumerate()
        .filter(|&(idx, node)| {
            node.is_notebook() && index.file_of(idx) == Some(idx) && !index.is_test(idx)
        })
        .map(|(idx, _)| idx)
        .collect();
    if notebooks.is_empty() {
        return None;
    }

    let datasets: Vec<usize> = nodes
        .iter()
        .enumerate()
        .filter(|&(idx, node)| node.is_dataset() && index.file_of(idx) == Some(idx))
        .map(|(idx, _)| idx)
        .collect();

    let helper_files: Vec<usize> = nodes
        .iter()
        .enumerate()
        .filter(|&(idx, node)| {
            node.kind == NodeKind::File
                && index.file_of(idx) == Some(idx)
                && !node.is_notebook()
                && !node.is_dataset()
                && !index.is_test(idx)
        })
        .map(|(idx, _)| idx)
        .collect();

    let nb_set: BTreeSet<usize> = notebooks.iter().copied().collect();
    let ds_set: BTreeSet<usize> = datasets.iter().copied().collect();
    let helper_set: BTreeSet<usize> = helper_files.iter().copied().collect();

    // Count cross-links between notebooks, datasets, and helper modules.
    let mut nb_to_target: BTreeMap<(usize, usize), (usize, usize, usize)> = BTreeMap::new();
    let mut file_degree: BTreeMap<usize, usize> = BTreeMap::new();
    let mut sym_in: BTreeMap<usize, usize> = BTreeMap::new();

    for (edge, &(src, dst)) in index.edges().iter().zip(index.edge_ends()) {
        if matches!(edge.kind, EdgeKind::Contains | EdgeKind::TestedBy) {
            continue;
        }
        let (Some(from_file), Some(to_file)) = (index.file_of(src), index.file_of(dst)) else {
            continue;
        };
        if from_file == to_file {
            continue;
        }
        if nb_set.contains(&from_file)
            && (ds_set.contains(&to_file) || helper_set.contains(&to_file))
        {
            *file_degree.entry(from_file).or_default() += 1;
            *file_degree.entry(to_file).or_default() += 1;
            if dst != to_file {
                *sym_in.entry(dst).or_default() += 1;
            }
            let entry = nb_to_target
                .entry((from_file, to_file))
                .or_insert((0, src, dst));
            entry.0 += 1;
            // Prefer section/symbol endpoints over bare file nodes when available.
            if entry.1 == from_file && src != from_file {
                entry.1 = src;
            }
            if entry.2 == to_file && dst != to_file {
                entry.2 = dst;
            }
        }
    }

    // Order notebooks: those with sections & cross-links first (so the main
    // analysis/final notebook leads), then by section count and filename.
    notebooks.sort_by_key(|&f| {
        let sections = index
            .symbols_of_file(f)
            .iter()
            .filter(|&&s| nodes[s].is_notebook_section())
            .count();
        let deg = file_degree.get(&f).copied().unwrap_or(0);
        (
            sections == 0,
            Reverse(deg),
            Reverse(sections),
            nodes[f].id.as_str(),
        )
    });

    let nb_part = index
        .parts()
        .iter()
        .position(|p| p.kind == PartKind::Notebook)
        .unwrap_or(0);
    let mut groups: Vec<GeneralGroup> = vec![GeneralGroup {
        part: nb_part,
        kind: PartKind::Notebook,
        name: "Notebooks".to_string(),
        files: notebooks.clone(),
    }];

    if !helper_files.is_empty() {
        let helper_part = index.part_number_of(helper_files[0]).unwrap_or(0);
        let helper_kind = index
            .parts()
            .get(helper_part)
            .map_or(PartKind::Code, |p| p.kind);
        let helper_name = index
            .parts()
            .get(helper_part)
            .map(|p| p.name.trim_end_matches('/').to_string())
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| "Modules".to_string());
        groups.push(GeneralGroup {
            part: helper_part,
            kind: helper_kind,
            name: helper_name,
            files: helper_files.clone(),
        });
    }

    if !datasets.is_empty() {
        let ds_part = index.part_number_of(datasets[0]).unwrap_or(0);
        groups.push(GeneralGroup {
            part: ds_part,
            kind: PartKind::Docs,
            name: "Datasets".to_string(),
            files: datasets.clone(),
        });
    }

    let mut file_group: BTreeMap<usize, usize> = BTreeMap::new();
    for (g, group) in groups.iter().enumerate() {
        for &f in &group.files {
            file_group.insert(f, g);
        }
    }

    // Build Draft per group.
    let mut drafts: Vec<Draft> = Vec::with_capacity(groups.len());
    for (g, group) in groups.iter().enumerate() {
        let mut draft = Draft::default();
        let mut ranked = group.files.clone();
        if g > 0 {
            ranked.sort_by_key(|&f| {
                let deg = file_degree.get(&f).copied().unwrap_or(0);
                let loc = lines_of(index, f);
                (Reverse(deg), Reverse(loc), nodes[f].id.as_str())
            });
        }
        let mut kept_blocks_total = 0usize;
        for (rank_pos, &file) in ranked.iter().enumerate() {
            if rank_pos >= GENERAL_MAX_SLABS_PER_GROUND
                || kept_blocks_total >= MAX_BLOCKS_PER_GROUND
            {
                break;
            }
            let deg = file_degree.get(&file).copied().unwrap_or(0);
            let role = if g == 0 {
                if deg > 0 {
                    BlockRole::Sends
                } else {
                    BlockRole::Used
                }
            } else if deg > 0 {
                BlockRole::Handles
            } else {
                BlockRole::Used
            };
            if g == 0 && rank_pos == 0 {
                draft.starts.insert(file);
            }

            let chosen_nodes: Vec<usize> = if g == 0 {
                // Keep NotebookSections in exact analytical pipeline/source order!
                let mut secs: Vec<usize> = index
                    .symbols_of_file(file)
                    .iter()
                    .copied()
                    .filter(|&s| nodes[s].is_notebook_section())
                    .collect();
                secs.sort_by_key(|&s| source_order(index, s));
                if secs.is_empty() {
                    vec![file]
                } else {
                    let budget =
                        (MAX_BLOCKS_PER_GROUND - kept_blocks_total).min(MAX_BLOCKS_PER_SLAB);
                    let kept_count = secs.len().min(budget).max(1);
                    let left_out = secs.len().saturating_sub(kept_count);
                    if left_out > 0 {
                        draft.left_out.insert(file, left_out);
                    }
                    secs.into_iter().take(kept_count).collect()
                }
            } else if nodes[file].is_dataset() {
                vec![file]
            } else {
                let mut syms: Vec<usize> = index
                    .symbols_of_file(file)
                    .iter()
                    .copied()
                    .filter(|&s| {
                        matches!(nodes[s].kind, NodeKind::Function | NodeKind::Class)
                            && !index.is_test(s)
                    })
                    .collect();
                if syms.is_empty() {
                    vec![file]
                } else {
                    syms.sort_by_key(|&s| {
                        let called = sym_in.get(&s).copied().unwrap_or(0);
                        let loc = lines_of(index, s);
                        (
                            Reverse(called),
                            !nodes[s].exported,
                            Reverse(loc),
                            source_order(index, s),
                        )
                    });
                    let budget = (MAX_BLOCKS_PER_GROUND - kept_blocks_total)
                        .min(GENERAL_MAX_BLOCKS_PER_SLAB);
                    let kept_count = syms.len().min(budget).max(1);
                    let left_out = syms.len().saturating_sub(kept_count);
                    if left_out > 0 {
                        draft.left_out.insert(file, left_out);
                    }
                    syms.into_iter().take(kept_count).collect()
                }
            };

            let row = if deg > 0 { 0 } else { 1 };
            draft.rows.insert(file, row);
            for &node in &chosen_nodes {
                let mut cand = candidate(index, node, file, role);
                cand.linked = deg;
                cand.total = deg;
                draft.candidates.insert(node, cand);
                draft.kept.entry(file).or_default().push(node);
                kept_blocks_total += 1;
            }
        }
        drafts.push(draft);
    }

    // Collect bridges from notebooks (group 0) to datasets and helper modules.
    let mut bridge_cands: Vec<GeneralBridge> = Vec::new();
    for (&(from_file, to_file), &(weight, raw_src, raw_dst)) in &nb_to_target {
        let Some(&to_group) = file_group.get(&to_file) else {
            continue;
        };
        if to_group == 0 {
            continue;
        }
        let Some(send_blocks) = drafts[0].kept.get(&from_file) else {
            continue;
        };
        let Some(ans_blocks) = drafts[to_group].kept.get(&to_file) else {
            continue;
        };
        let (Some(&first_send), Some(&first_ans)) = (send_blocks.first(), ans_blocks.first())
        else {
            continue;
        };
        let from_node = if send_blocks.contains(&raw_src) {
            raw_src
        } else {
            first_send
        };
        let to_node = if ans_blocks.contains(&raw_dst) {
            raw_dst
        } else {
            first_ans
        };
        bridge_cands.push(GeneralBridge {
            from_file,
            from_group: 0,
            from_node,
            to_file,
            to_group,
            to_node,
            weight,
        });
    }
    let (chosen_bridges, left_out_bridges) = cap_general_bridges(nodes, bridge_cands);
    let first_rank = general_first_rank(&chosen_bridges);

    let answer_order: Vec<usize> = (1..groups.len()).collect();
    let group_to_answer_pos: BTreeMap<usize, usize> = answer_order
        .iter()
        .enumerate()
        .map(|(pos, &g)| (g, pos))
        .collect();
    let answer_inputs: Vec<GroundInput<'_>> = answer_order
        .iter()
        .map(|&g| GroundInput::for_group(&groups[g], &drafts[g]))
        .collect();
    let bridge_specs =
        build_general_bridge_specs(nodes, &groups, 0, &group_to_answer_pos, &chosen_bridges);

    Some(assemble_parts_scene(
        index,
        GroundInput::for_group(&groups[0], &drafts[0]),
        &answer_inputs,
        &bridge_specs,
        &first_rank,
        true,
        left_out_bridges,
        0,
    ))
}
