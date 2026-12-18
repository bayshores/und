//! General bespoke 3D parts layout (`layout_general`) for any scanned codebase.

use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet};

use crate::model::{EdgeKind, NodeKind};
use crate::parts::PartKind;
use crate::view::GraphIndex;

use super::assemble::{
    assemble_general_scene, build_general_bank_bridge_specs, general_first_rank, GeneralBridge,
    GroundInput,
};
use super::notebook::{is_notebook_primary, layout_notebook};
use super::{
    candidate, lines_of, source_order, BlockRole, Draft, GeneralGroup, PartsScene,
    GENERAL_MAX_BRIDGES, GENERAL_MAX_GROUNDS, MAX_BRIDGES_PER_BLOCK,
};

/// Builds a bespoke 3D `PartsScene` for any scanned codebase with at least
/// one file — used whenever the web-app/server (`build_parts`), CLI command
/// (`layout_commands`), or agent-explained feature layouts do not apply.
///
/// Groups the project's real parts or top-level directories into 1–5 balanced
/// 3D island grounds arranged in a compact 2D archipelago (1–3 sending grounds
/// facing 1–3 answering grounds across a central bridge aisle), curates key
/// entry/hub/connected file slabs in a compact 2D grid inside each ground, and
/// spans real inter-ground dependency bridges across the aisle.
/// Deterministic for a given `GraphIndex`. Returns `None` only when `index`
/// contains no files.
pub fn layout_general(index: &GraphIndex) -> Option<PartsScene> {
    if is_notebook_primary(index) {
        if let Some(notebook_scene) = layout_notebook(index) {
            return Some(notebook_scene);
        }
    }
    let nodes = index.nodes();
    let is_test_like = |idx: usize| -> bool {
        if index.is_test(idx) {
            return true;
        }
        let path = nodes[idx].path.as_deref().unwrap_or(&nodes[idx].id);
        let lower = path.to_ascii_lowercase();
        let file = lower.rsplit('/').next().unwrap_or(&lower);
        let stem = file.rsplit_once('.').map_or(file, |(s, _)| s);
        stem.ends_with("_tests")
            || stem.ends_with("_test")
            || stem.ends_with(".test")
            || stem.ends_with(".spec")
            || stem.ends_with("_spec")
            || stem.ends_with("_specs")
            || lower.contains("/__tests__/")
            || lower.contains("/fixtures/")
    };
    let mut files: Vec<usize> = nodes
        .iter()
        .enumerate()
        .filter(|&(idx, node)| {
            node.kind == NodeKind::File && index.file_of(idx) == Some(idx) && !is_test_like(idx)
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
    let mut group_pair_weight: BTreeMap<(usize, usize), usize> = BTreeMap::new();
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
        *group_pair_weight.entry((from_g, to_g)).or_default() += 1;
    }

    let (raw_senders, raw_answers) =
        partition_general_banks(&groups, &entry_set, &group_pair_weight);
    let (senders, answers) = order_general_banks(raw_senders, raw_answers, &group_pair_weight);

    let scene = build_clustered_scene(
        index,
        &groups,
        &entry_set,
        &used_by,
        &uses,
        &file_group,
        &pair_edges,
        &file_cross_degree,
        &senders,
        &answers,
    );

    // If a multi-sender split dropped all cross-bank bridges due to extreme
    // horizontal skew while real cross-part edges exist, fall back cleanly to a
    // single primary sender facing the rest so real bridges still appear.
    if senders.len() >= 2 && scene.bridges.is_empty() && !pair_edges.is_empty() {
        let primary = senders[0];
        let fallback_senders = vec![primary];
        let fallback_answers: Vec<usize> = (0..groups.len()).filter(|&g| g != primary).collect();
        let (ordered_s, ordered_a) =
            order_general_banks(fallback_senders, fallback_answers, &group_pair_weight);
        let fallback = build_clustered_scene(
            index,
            &groups,
            &entry_set,
            &used_by,
            &uses,
            &file_group,
            &pair_edges,
            &file_cross_degree,
            &ordered_s,
            &ordered_a,
        );
        if !fallback.bridges.is_empty() {
            return Some(fallback);
        }
    }

    Some(scene)
}

#[allow(clippy::too_many_arguments)]
fn build_clustered_scene(
    index: &GraphIndex,
    groups: &[GeneralGroup],
    entry_set: &BTreeSet<usize>,
    used_by: &BTreeMap<usize, BTreeSet<usize>>,
    uses: &BTreeMap<usize, BTreeSet<usize>>,
    file_group: &BTreeMap<usize, usize>,
    pair_edges: &BTreeMap<(usize, usize), usize>,
    file_cross_degree: &BTreeMap<usize, usize>,
    senders: &[usize],
    answers: &[usize],
) -> PartsScene {
    let nodes = index.nodes();
    let sender_set: BTreeSet<usize> = senders.iter().copied().collect();
    let group_to_sender_pos: BTreeMap<usize, usize> = senders
        .iter()
        .enumerate()
        .map(|(pos, &g)| (g, pos))
        .collect();
    let group_to_answer_pos: BTreeMap<usize, usize> = answers
        .iter()
        .enumerate()
        .map(|(pos, &g)| (g, pos))
        .collect();

    // Scale per-ground slab and block budgets with the number of grounds so
    // every real multi-part repo stays calm, compact, and legible with
    // readable roof labels (~18–28 total blocks across 3–5 parts).
    let (max_slabs, max_blocks_per_slab, max_blocks_per_ground, max_slabs_per_row) =
        match groups.len() {
            1 => (6, 3, 14, 3),
            2 => (5, 3, 12, 3),
            3 => (4, 2, 7, 2),
            _ => (4, 2, 6, 2),
        };

    // Count cross-bank degree per file so files that actually connect across
    // the central aisle rank at the front of their ground.
    let mut file_bank_degree: BTreeMap<usize, usize> = BTreeMap::new();
    for (&(f1, f2), &weight) in pair_edges {
        let g1 = file_group[&f1];
        let g2 = file_group[&f2];
        if sender_set.contains(&g1) != sender_set.contains(&g2) {
            *file_bank_degree.entry(f1).or_default() += weight;
            *file_bank_degree.entry(f2).or_default() += weight;
        }
    }

    // Build curated drafts per group (without final rows yet; rows are assigned
    // after choosing bridges so every bridge landing stays on row 0).
    let mut drafts: Vec<Draft> = Vec::with_capacity(groups.len());
    let mut curated_order: Vec<Vec<usize>> = Vec::with_capacity(groups.len());
    for (g, group) in groups.iter().enumerate() {
        let mut draft = Draft::default();
        let is_sender = sender_set.contains(&g);
        let mut ranked = group.files.clone();
        ranked.sort_by_key(|&f| {
            let bank_deg = file_bank_degree.get(&f).copied().unwrap_or(0);
            let is_entry = entry_set.contains(&f);
            let cross = file_cross_degree.get(&f).copied().unwrap_or(0);
            let incoming = used_by.get(&f).map_or(0, BTreeSet::len);
            let outgoing = uses.get(&f).map_or(0, BTreeSet::len);
            let loc = lines_of(index, f);
            (
                Reverse(bank_deg),
                !is_entry,
                Reverse(cross),
                Reverse(incoming),
                Reverse(outgoing),
                Reverse(loc),
                nodes[f].id.as_str(),
            )
        });

        let mut kept_blocks_total = 0usize;
        let mut kept_files = Vec::new();
        for &file in &ranked {
            if kept_files.len() >= max_slabs || kept_blocks_total >= max_blocks_per_ground {
                break;
            }
            let is_entry = entry_set.contains(&file);
            if is_entry {
                draft.starts.insert(file);
            }
            let cross = file_cross_degree.get(&file).copied().unwrap_or(0);
            let role = if is_sender && cross > 0 {
                BlockRole::Sends
            } else if !is_sender && cross > 0 {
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
                    let is_class = nodes[s].kind == NodeKind::Class;
                    let loc = lines_of(index, s);
                    (
                        !is_main,
                        Reverse(called),
                        !exported,
                        !is_class,
                        Reverse(loc),
                        source_order(index, s),
                    )
                });
                let remaining_slabs = max_slabs.saturating_sub(kept_files.len() + 1);
                let reserve_for_rest =
                    remaining_slabs.min(ranked.len().saturating_sub(kept_files.len() + 1));
                let budget = max_blocks_per_ground
                    .saturating_sub(kept_blocks_total)
                    .saturating_sub(reserve_for_rest)
                    .max(1)
                    .min(max_blocks_per_slab);
                let kept_count = sym_list.len().min(budget).max(1);
                let left_out = sym_list.len().saturating_sub(kept_count);
                if left_out > 0 {
                    draft.left_out.insert(file, left_out);
                }
                sym_list.into_iter().take(kept_count).collect()
            };

            kept_files.push(file);
            for &node in &chosen_nodes {
                let mut cand = candidate(index, node, file, role);
                cand.linked = cross;
                cand.total = cross + used_by.get(&file).map_or(0, BTreeSet::len);
                draft.candidates.insert(node, cand);
                draft.kept.entry(file).or_default().push(node);
                kept_blocks_total += 1;
            }
        }
        curated_order.push(kept_files);
        drafts.push(draft);
    }

    // Collect candidate cross-bank bridges from sending grounds to answering
    // grounds (also normalizing reverse cross-bank edges when no forward edge
    // exists for that pair).
    let mut bridge_cands: Vec<(bool, GeneralBridge)> = Vec::new();
    for (&(f1, f2), &weight) in pair_edges {
        let g1 = file_group[&f1];
        let g2 = file_group[&f2];
        let (forward, send_f, send_g, ans_f, ans_g) =
            if sender_set.contains(&g1) && !sender_set.contains(&g2) {
                (true, f1, g1, f2, g2)
            } else if sender_set.contains(&g2) && !sender_set.contains(&g1) {
                (false, f2, g2, f1, g1)
            } else {
                continue;
            };
        let Some(send_blocks) = drafts[send_g].kept.get(&send_f) else {
            continue;
        };
        let Some(ans_blocks) = drafts[ans_g].kept.get(&ans_f) else {
            continue;
        };
        let (Some(&from_node), Some(&to_node)) = (send_blocks.first(), ans_blocks.first()) else {
            continue;
        };
        if bridge_cands
            .iter()
            .any(|(_, c)| c.from_file == send_f && c.to_file == ans_f)
        {
            continue;
        }
        bridge_cands.push((
            forward,
            GeneralBridge {
                from_file: send_f,
                from_group: send_g,
                from_node,
                to_file: ans_f,
                to_group: ans_g,
                to_node,
                weight,
            },
        ));
    }

    let (chosen_bridges, left_out_bridges) = select_clustered_bridges(
        nodes,
        bridge_cands,
        &group_to_sender_pos,
        &group_to_answer_pos,
        senders.len(),
        answers.len(),
        max_slabs_per_row,
    );
    let first_rank = general_first_rank(&chosen_bridges);

    // Assign compact 2D rows inside each ground:
    // - On answering grounds, every slab that receives a bridge MUST sit on
    //   row 0 (facing the central aisle).
    // - On sending grounds, bridged slabs sit on row 0 first (up to
    //   `max_slabs_per_row`).
    // - Remaining slabs pack evenly across rows of at most `max_slabs_per_row`
    //   slabs so every ground stays square and calm instead of a 1D ribbon.
    let mut bridged_send_files: BTreeMap<usize, BTreeSet<usize>> = BTreeMap::new();
    let mut bridged_ans_files: BTreeMap<usize, BTreeSet<usize>> = BTreeMap::new();
    for b in &chosen_bridges {
        bridged_send_files
            .entry(b.from_group)
            .or_default()
            .insert(b.from_file);
        bridged_ans_files
            .entry(b.to_group)
            .or_default()
            .insert(b.to_file);
    }

    for (g, files) in curated_order.iter().enumerate() {
        let draft = &mut drafts[g];
        let is_sender = sender_set.contains(&g);
        let front_set = if is_sender {
            bridged_send_files.get(&g)
        } else {
            bridged_ans_files.get(&g)
        };
        let mut front: Vec<usize> = Vec::new();
        let mut rest: Vec<usize> = Vec::new();
        for &f in files {
            if front_set.is_some_and(|set| set.contains(&f)) {
                front.push(f);
            } else {
                rest.push(f);
            }
        }
        // Keep bridged files first, then distribute into balanced rows of at
        // most `max_slabs_per_row` slabs.
        let ordered: Vec<usize> = front.into_iter().chain(rest).collect();
        let row_cap = if ordered.len() <= max_slabs_per_row {
            max_slabs_per_row
        } else {
            // Balance two rows cleanly (e.g. 4 slabs -> 2 + 2, 5 slabs -> 3 + 2).
            let rows_needed = ordered.len().div_ceil(max_slabs_per_row);
            ordered.len().div_ceil(rows_needed).min(max_slabs_per_row)
        };
        for (idx, &file) in ordered.iter().enumerate() {
            // Answering bridge targets always stay in row 0 (select_clustered_bridges
            // caps distinct bridged target files per answering ground to `max_slabs_per_row`).
            let row = if !is_sender && front_set.is_some_and(|set| set.contains(&file)) {
                0
            } else {
                idx / row_cap.max(1)
            };
            draft.rows.insert(file, row);
        }
    }

    let sender_inputs: Vec<GroundInput<'_>> = senders
        .iter()
        .map(|&g| GroundInput::for_group(&groups[g], &drafts[g]))
        .collect();
    let answer_inputs: Vec<GroundInput<'_>> = answers
        .iter()
        .map(|&g| GroundInput::for_group(&groups[g], &drafts[g]))
        .collect();
    let bridge_specs = build_general_bank_bridge_specs(
        nodes,
        groups,
        &group_to_sender_pos,
        &group_to_answer_pos,
        &chosen_bridges,
    );

    assemble_general_scene(
        index,
        &sender_inputs,
        &answer_inputs,
        &bridge_specs,
        &first_rank,
        left_out_bridges,
    )
}

/// Scores a `PartKind` for preference on the sending (consumer/app) bank vs
/// the answering (shared/provider) bank.
fn sender_kind_score(kind: PartKind) -> i32 {
    match kind {
        PartKind::WebApp | PartKind::DesktopApp | PartKind::PhoneApp => 4,
        PartKind::CommandLine => 3,
        PartKind::MachineLearning => 2,
        PartKind::Scripts | PartKind::Extras => 1,
        PartKind::Code => 0,
        PartKind::Notebook => -1,
        PartKind::Server => -2,
        PartKind::Library => -3,
        PartKind::Settings | PartKind::Docs | PartKind::Tests => -4,
    }
}

/// Splits 1..=5 groups into two balanced banks (`senders` facing `answers`
/// across the central aisle), maximizing real directed cross-bank edges.
fn partition_general_banks(
    groups: &[GeneralGroup],
    entry_set: &BTreeSet<usize>,
    group_pair_weight: &BTreeMap<(usize, usize), usize>,
) -> (Vec<usize>, Vec<usize>) {
    let n = groups.len();
    if n <= 1 {
        return ((0..n).collect(), Vec::new());
    }
    if n == 2 {
        let w01 = group_pair_weight.get(&(0, 1)).copied().unwrap_or(0);
        let w10 = group_pair_weight.get(&(1, 0)).copied().unwrap_or(0);
        let s0 = (
            w01,
            sender_kind_score(groups[0].kind),
            groups[0].files.iter().any(|f| entry_set.contains(f)),
            groups[0].files.len(),
            1usize,
        );
        let s1 = (
            w10,
            sender_kind_score(groups[1].kind),
            groups[1].files.iter().any(|f| entry_set.contains(f)),
            groups[1].files.len(),
            0usize,
        );
        return if s0 >= s1 {
            (vec![0], vec![1])
        } else {
            (vec![1], vec![0])
        };
    }

    let allowed_sender_sizes: &[usize] = match n {
        3 => &[1, 2],
        4 => &[2],
        _ => &[2, 3],
    };

    type BankSplitScore = (usize, usize, i32, bool, Reverse<Vec<usize>>);
    let mut best: Option<(BankSplitScore, Vec<usize>, Vec<usize>)> = None;
    for mask in 1usize..(1usize << n) {
        let count = mask.count_ones() as usize;
        if !allowed_sender_sizes.contains(&count) {
            continue;
        }
        let mut s = Vec::with_capacity(count);
        let mut a = Vec::with_capacity(n - count);
        for g in 0..n {
            if (mask & (1 << g)) != 0 {
                s.push(g);
            } else {
                a.push(g);
            }
        }
        let mut directed = 0usize;
        let mut total = 0usize;
        for &sg in &s {
            for &ag in &a {
                let fwd = group_pair_weight.get(&(sg, ag)).copied().unwrap_or(0);
                let rev = group_pair_weight.get(&(ag, sg)).copied().unwrap_or(0);
                directed += fwd;
                total += fwd + rev;
            }
        }
        let kind_score: i32 = s
            .iter()
            .map(|&g| sender_kind_score(groups[g].kind))
            .sum::<i32>()
            - a.iter()
                .map(|&g| sender_kind_score(groups[g].kind))
                .sum::<i32>();
        let prefer_pyramid = s.len() <= a.len();
        let key = (
            directed,
            total,
            kind_score,
            prefer_pyramid,
            Reverse(s.clone()),
        );
        if best.as_ref().is_none_or(|(best_key, _, _)| key > *best_key) {
            best = Some((key, s, a));
        }
    }

    best.map(|(_, s, a)| (s, a))
        .unwrap_or_else(|| (vec![0], (1..n).collect()))
}

fn permutations(items: &[usize]) -> Vec<Vec<usize>> {
    if items.len() <= 1 {
        return vec![items.to_vec()];
    }
    let mut out = Vec::new();
    for i in 0..items.len() {
        let mut rest = items.to_vec();
        let head = rest.remove(i);
        for mut tail in permutations(&rest) {
            tail.insert(0, head);
            out.push(tail);
        }
    }
    out
}

/// Orders `senders` and `answers` left-to-right so heavily linked grounds sit
/// directly across the central aisle from each other with minimal crossings.
fn order_general_banks(
    senders: Vec<usize>,
    answers: Vec<usize>,
    group_pair_weight: &BTreeMap<(usize, usize), usize>,
) -> (Vec<usize>, Vec<usize>) {
    if senders.len() <= 1 && answers.len() <= 1 {
        return (senders, answers);
    }
    let s_perms = permutations(&senders);
    let a_perms = permutations(&answers);
    let mut best: Option<(i64, Vec<usize>, Vec<usize>)> = None;

    for sp in &s_perms {
        for ap in &a_perms {
            let mut cost = 0i64;
            let s_len = sp.len().max(1) as f32;
            let a_len = ap.len().max(1) as f32;
            let mut edges: Vec<(f32, f32, i64)> = Vec::new();
            for (si, &sg) in sp.iter().enumerate() {
                let sx = (si as f32 + 0.5) / s_len;
                for (ai, &ag) in ap.iter().enumerate() {
                    let ax = (ai as f32 + 0.5) / a_len;
                    let w = group_pair_weight.get(&(sg, ag)).copied().unwrap_or(0)
                        + group_pair_weight.get(&(ag, sg)).copied().unwrap_or(0);
                    if w > 0 {
                        let dist = ((sx - ax).abs() * 1000.0).round() as i64;
                        cost += dist * w as i64;
                        edges.push((sx, ax, w as i64));
                    }
                }
            }
            // Strongly penalize crossing pairs so bridges run parallel across the aisle.
            for i in 0..edges.len() {
                for j in i + 1..edges.len() {
                    let (s1, a1, w1) = edges[i];
                    let (s2, a2, w2) = edges[j];
                    if (s1 < s2 && a1 > a2) || (s1 > s2 && a1 < a2) {
                        cost += 2000 * (w1 + w2);
                    }
                }
            }
            if best
                .as_ref()
                .is_none_or(|(best_cost, _, _)| cost < *best_cost)
            {
                best = Some((cost, sp.clone(), ap.clone()));
            }
        }
    }

    best.map(|(_, s, a)| (s, a)).unwrap_or((senders, answers))
}

/// Picks up to `GENERAL_MAX_BRIDGES` bridges distributed cleanly across
/// opposite-bank ground pairs, favoring aligned pairs and ensuring at most
/// `max_slabs_per_row` distinct target files per answering ground receive
/// bridges (so every bridge lands on unobstructed row 0).
fn select_clustered_bridges(
    nodes: &[crate::model::Node],
    mut cands: Vec<(bool, GeneralBridge)>,
    group_to_sender_pos: &BTreeMap<usize, usize>,
    group_to_answer_pos: &BTreeMap<usize, usize>,
    sender_count: usize,
    answer_count: usize,
    max_slabs_per_row: usize,
) -> (Vec<GeneralBridge>, usize) {
    let aligned_score = |c: &GeneralBridge| -> i32 {
        let (Some(&sp), Some(&ap)) = (
            group_to_sender_pos.get(&c.from_group),
            group_to_answer_pos.get(&c.to_group),
        ) else {
            return 1000;
        };
        if sender_count <= 1 || answer_count <= 1 {
            return 0;
        }
        let sx = (sp as f32 + 0.5) / sender_count as f32;
        let ax = (ap as f32 + 0.5) / answer_count as f32;
        ((sx - ax).abs() * 100.0).round() as i32
    };

    cands.sort_by_key(|(forward, c)| {
        let align = aligned_score(c);
        // Prefer directly opposite / adjacent ground pairs first when both
        // banks have >= 2 grounds so bridges stay straight without crossing.
        let far_cross = sender_count >= 2 && answer_count >= 2 && align > 40;
        (
            far_cross,
            !*forward,
            align,
            Reverse(c.weight),
            nodes[c.from_file].id.as_str(),
            nodes[c.to_file].id.as_str(),
        )
    });

    let total = cands.len();
    let mut chosen: Vec<GeneralBridge> = Vec::new();
    let mut per_target: BTreeMap<usize, usize> = BTreeMap::new();
    let mut per_pair: BTreeMap<(usize, usize), usize> = BTreeMap::new();
    let mut per_sender_target: BTreeSet<(usize, usize)> = BTreeSet::new();
    let mut ans_target_files: BTreeMap<usize, BTreeSet<usize>> = BTreeMap::new();

    // Two passes: first give every connected (sender, answer) pair at least 1
    // bridge so the whole archipelago feels visibly connected; second pass
    // fills remaining slots up to GENERAL_MAX_BRIDGES (max 2 per pair, and
    // distinct target symbols per sending ground so pill labels never repeat).
    let mut used = vec![false; cands.len()];
    for max_per_pair in [1usize, 2usize] {
        for (idx, (_, cand)) in cands.iter().enumerate() {
            if used[idx] || chosen.len() >= GENERAL_MAX_BRIDGES {
                continue;
            }
            if per_sender_target.contains(&(cand.from_group, cand.to_node)) {
                continue;
            }
            let pair_count = per_pair
                .get(&(cand.from_group, cand.to_group))
                .copied()
                .unwrap_or(0);
            if pair_count >= max_per_pair {
                continue;
            }
            let target_count = per_target.get(&cand.to_node).copied().unwrap_or(0);
            if target_count >= MAX_BRIDGES_PER_BLOCK {
                continue;
            }
            let ans_files = ans_target_files.entry(cand.to_group).or_default();
            if !ans_files.contains(&cand.to_file) && ans_files.len() >= max_slabs_per_row {
                continue;
            }
            ans_files.insert(cand.to_file);
            per_sender_target.insert((cand.from_group, cand.to_node));
            *per_pair
                .entry((cand.from_group, cand.to_group))
                .or_default() += 1;
            *per_target.entry(cand.to_node).or_default() += 1;
            used[idx] = true;
            chosen.push(GeneralBridge {
                from_file: cand.from_file,
                from_group: cand.from_group,
                from_node: cand.from_node,
                to_file: cand.to_file,
                to_group: cand.to_group,
                to_node: cand.to_node,
                weight: cand.weight,
            });
        }
    }

    let left_out = total.saturating_sub(chosen.len());
    (chosen, left_out)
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

/// Keeps at most `max_grounds` balanced groups, prioritizing real program
/// parts (`PartKind::is_program`) before scripts/docs/settings and merging the
/// smallest overflow groups into one `"other"` group so the 3D scene stays
/// clean and readable.
fn collapse_groups(groups: &mut Vec<GeneralGroup>, max_grounds: usize) {
    if groups.len() <= max_grounds {
        return;
    }
    groups.sort_by(|a, b| {
        b.kind
            .is_program()
            .cmp(&a.kind.is_program())
            .then(b.files.len().cmp(&a.files.len()))
            .then(a.name.cmp(&b.name))
    });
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
