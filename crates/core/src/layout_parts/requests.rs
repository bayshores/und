//! Request/route-based parts layout (`build_parts`) for web-app + server projects.

use std::cmp::Reverse;
use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, BTreeSet, VecDeque};

use crate::model::{EdgeKind, NodeKind};
use crate::requests::{CodePlace, Request, RequestStatus, Requests};
use crate::view::GraphIndex;

use super::assemble::{assemble_parts_scene, BridgeSpec, GroundInput};
use super::{
    candidate, mark, BlockMark, BlockRole, DoesNotFit, Draft, MarkKind, NoFitReason, PartsScene,
    MAX_BLOCKS_PER_GROUND, MAX_BLOCKS_PER_SLAB, MAX_BRIDGES, MAX_BRIDGES_PER_BLOCK,
};

/// Lays out the project in `index` as grounds and bridges, from its
/// `requests` (`find_requests` or `requests_in_store` with the same index).
///
/// The sending ground is the part that sends the most linked requests to
/// other parts, and the answering grounds are the parts that answer them.
/// The same input gives the same scene every time.
pub fn build_parts(index: &GraphIndex, requests: &Requests) -> Result<PartsScene, DoesNotFit> {
    let linked: Vec<&Request> = requests
        .requests
        .iter()
        .filter(|request| {
            request.status == RequestStatus::Linked
                && index.parts()[request.from.part].kind.is_program()
                && request.route.as_ref().is_some_and(|route| {
                    route.place.part != request.from.part
                        && index.parts()[route.place.part].kind.is_program()
                })
        })
        .collect();
    if linked.is_empty() {
        let (reason, message) = if requests.requests.is_empty() {
            (
                NoFitReason::NoRequests,
                "The scan found no request that one part of this project sends to another.",
            )
        } else {
            (
                NoFitReason::NoLinkedRequest,
                "This project sends requests, but no part of it answers them.",
            )
        };
        return Err(DoesNotFit {
            reason,
            message: message.to_string(),
        });
    }

    // The part that sends the most; of two equal ones, the first.
    let mut per_part: BTreeMap<usize, usize> = BTreeMap::new();
    for request in &linked {
        *per_part.entry(request.from.part).or_default() += 1;
    }
    let sender = per_part
        .iter()
        .max_by_key(|&(&part, &count)| (count, Reverse(part)))
        .map_or(0, |(&part, _)| part);
    let other_requests = linked.len() - per_part[&sender];
    // The requests that may get a bridge, in the order of `requests`: by
    // sending file, then by line. Its place in this list is a request's
    // rank, which orders the answering blocks and the bridges alike.
    let wanted: Vec<&Request> = linked
        .into_iter()
        .filter(|request| request.from.part == sender)
        .collect();
    let route_of = |rank: usize| {
        wanted[rank]
            .route
            .as_ref()
            .expect("a linked request has a route")
    };
    let answer_parts: BTreeSet<usize> = (0..wanted.len())
        .map(|rank| route_of(rank).place.part)
        .collect();

    let mut send_draft = sending_draft(index, sender, requests, &answer_parts);
    let mut answer_drafts: BTreeMap<usize, Draft> = answer_parts
        .iter()
        .map(|&part| (part, answering_draft(index, part, sender, requests)))
        .collect();
    for (&part, draft) in
        std::iter::once((&sender, &mut send_draft)).chain(answer_drafts.iter_mut())
    {
        add_used_files(index, part, draft);
        apply_caps(index, draft);
    }

    // The bridges: those whose answering block fit, the ones that end on
    // the blocks with the most requests first, at most
    // `MAX_BRIDGES_PER_BLOCK` to a block and `MAX_BRIDGES` in all.
    let block_of = |place: &CodePlace| place.function.unwrap_or(place.file);
    let answered = |rank: usize| -> Option<(usize, usize)> {
        let place = &route_of(rank).place;
        let node = block_of(place);
        let draft = &answer_drafts[&place.part];
        let kept = draft.kept.get(&place.file)?.contains(&node);
        kept.then(|| (node, draft.candidates[&node].linked))
    };
    let mut by_weight: Vec<usize> = (0..wanted.len()).collect();
    by_weight.sort_by_key(|&rank| (Reverse(answered(rank).map_or(0, |(_, n)| n)), rank));
    let mut chosen: Vec<usize> = Vec::new();
    let mut per_block: BTreeMap<usize, usize> = BTreeMap::new();
    for rank in by_weight {
        let Some((node, _)) = answered(rank) else {
            continue;
        };
        let count = per_block.entry(node).or_default();
        if *count < MAX_BRIDGES_PER_BLOCK && chosen.len() < MAX_BRIDGES {
            *count += 1;
            chosen.push(rank);
        }
    }
    chosen.sort_unstable();
    let left_out_bridges = wanted.len() - chosen.len();
    // The rank of the first bridge to each answering block and file.
    let mut first_rank: BTreeMap<usize, usize> = BTreeMap::new();
    for &rank in chosen.iter().rev() {
        let place = &route_of(rank).place;
        first_rank.insert(block_of(place), rank);
        first_rank.insert(place.file, rank);
    }
    // A sending file keeps its slab for its bridges, even with no block.
    for &rank in &chosen {
        send_draft.kept.entry(wanted[rank].from.file).or_default();
    }

    // The answering grounds, side by side along `x`: the one with the
    // first bridge first. Their edges at the gap line up.
    let mut answer_order: Vec<usize> = answer_parts.iter().copied().collect();
    answer_order.sort_by_key(|&part| {
        let first = chosen
            .iter()
            .copied()
            .find(|&rank| route_of(rank).place.part == part);
        (first.unwrap_or(usize::MAX), part)
    });
    let part_to_answer_pos: BTreeMap<usize, usize> = answer_order
        .iter()
        .enumerate()
        .map(|(pos, &part)| (part, pos))
        .collect();
    let answer_inputs: Vec<GroundInput<'_>> = answer_order
        .iter()
        .map(|&part| GroundInput {
            part,
            general: None,
            draft: &answer_drafts[&part],
        })
        .collect();
    let bridge_specs: Vec<BridgeSpec> = chosen
        .iter()
        .map(|&rank| {
            let request = wanted[rank];
            let route = route_of(rank);
            BridgeSpec {
                answer_pos: part_to_answer_pos[&route.place.part],
                from_file: request.from.file,
                from_node: block_of(&request.from),
                to_file: route.place.file,
                to_node: block_of(&route.place),
                method: route.method.clone().or_else(|| request.method.clone()),
                path: route.path.clone(),
                from: request.from.clone(),
                to: route.place.clone(),
            }
        })
        .collect();

    Ok(assemble_parts_scene(
        index,
        GroundInput {
            part: sender,
            general: None,
            draft: &send_draft,
        },
        &answer_inputs,
        &bridge_specs,
        &first_rank,
        false,
        left_out_bridges,
        other_requests,
    ))
}

fn sending_draft(
    index: &GraphIndex,
    part: usize,
    requests: &Requests,
    answer_parts: &BTreeSet<usize>,
) -> Draft {
    let mut draft = Draft::default();
    for request in requests.requests.iter().filter(|r| r.from.part == part) {
        let from = &request.from;
        let node = from.function.unwrap_or(from.file);
        let entry = draft
            .candidates
            .entry(node)
            .or_insert_with(|| candidate(index, node, from.file, BlockRole::Sends));
        entry.total += 1;
        let kind = match request.status {
            RequestStatus::Linked => {
                if request
                    .route
                    .as_ref()
                    .is_some_and(|route| answer_parts.contains(&route.place.part))
                {
                    entry.linked += 1;
                }
                None
            }
            RequestStatus::NoRoute => Some(MarkKind::NoRoute),
            RequestStatus::TooManyRoutes => Some(MarkKind::TooManyRoutes),
        };
        if let Some(kind) = kind {
            entry
                .marks
                .push(mark(kind, &request.method, &request.path, from));
        }
        draft.rows.insert(from.file, 0);
    }

    // Who calls whom inside the part, read backward from the senders.
    let in_part = |node: usize| {
        matches!(
            index.nodes()[node].kind,
            NodeKind::Function | NodeKind::Class
        ) && !index.is_test(node)
            && index
                .file_of(node)
                .and_then(|file| index.part_number_of(file))
                == Some(part)
    };
    let mut callers: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for (edge, &(from, to)) in index.edges().iter().zip(index.edge_ends()) {
        if matches!(edge.kind, EdgeKind::Calls | EdgeKind::Renders) && in_part(from) && in_part(to)
        {
            callers.entry(to).or_default().push(from);
        }
    }
    let senders: Vec<(usize, usize, usize)> = draft
        .candidates
        .iter()
        .map(|(&node, c)| (node, c.linked, c.total))
        .collect();
    // For each function that leads to a sender: the fewest calls to one,
    // and the requests of all the senders it leads to.
    let mut leads: BTreeMap<usize, (usize, usize, usize)> = BTreeMap::new();
    for (sender, linked, total) in senders {
        let mut steps: BTreeMap<usize, usize> = BTreeMap::from([(sender, 0)]);
        let mut queue = VecDeque::from([sender]);
        while let Some(node) = queue.pop_front() {
            let here = steps[&node];
            for &caller in callers.get(&node).into_iter().flatten() {
                if let Entry::Vacant(step) = steps.entry(caller) {
                    step.insert(here + 1);
                    queue.push_back(caller);
                }
            }
        }
        for (node, step) in steps {
            if node != sender {
                let lead = leads.entry(node).or_insert((step, 0, 0));
                lead.0 = lead.0.min(step);
                lead.1 += linked;
                lead.2 += total;
            }
        }
    }
    for (node, (step, linked, total)) in leads {
        let file = index.file_of(node).expect("a function is in a file");
        let entry = draft
            .candidates
            .entry(node)
            .or_insert_with(|| candidate(index, node, file, BlockRole::LeadsToSender));
        entry.linked = entry.linked.max(linked);
        entry.total = entry.total.max(total);
        let row = draft.rows.entry(file).or_insert(step);
        *row = (*row).min(step);
    }
    draft
}

/// An answering part: every function that answers a route of it, linked
/// or not.
fn answering_draft(index: &GraphIndex, part: usize, sender: usize, requests: &Requests) -> Draft {
    let mut draft = Draft::default();
    let linked = requests
        .requests
        .iter()
        .filter(|request| request.from.part == sender)
        .filter_map(|request| request.route.as_ref());
    for route in linked.filter(|route| route.place.part == part) {
        let place = &route.place;
        let node = place.function.unwrap_or(place.file);
        let entry = draft
            .candidates
            .entry(node)
            .or_insert_with(|| candidate(index, node, place.file, BlockRole::Handles));
        entry.linked += 1;
        entry.total += 1;
        draft.rows.insert(place.file, 0);
    }
    for route in requests
        .unused_routes
        .iter()
        .filter(|route| route.place.part == part)
    {
        let place = &route.place;
        let node = place.function.unwrap_or(place.file);
        draft
            .candidates
            .entry(node)
            .or_insert_with(|| candidate(index, node, place.file, BlockRole::Handles))
            .marks
            .push(mark(
                MarkKind::UnusedRoute,
                &route.method,
                &route.path,
                place,
            ));
        draft.rows.insert(place.file, 0);
    }
    draft
}

/// Adds the files of the part that the files with blocks use, and the
/// files where the part starts. A file whose functions the senders call
/// gets one block for each of them, so that the way of a request can
/// stand on the function that sends it (`postJson` in `client.ts`). Any
/// other such file gets one block, for its main symbol. A used file lies
/// one row behind the files that send or answer; a file where the part
/// starts lies in the last row, unless it sends or answers itself.
fn add_used_files(index: &GraphIndex, part: usize, draft: &mut Draft) {
    let (_, uses) = index.file_links();
    let mattering: BTreeSet<usize> = draft.candidates.values().map(|c| c.file).collect();
    let in_part = |file: usize| index.part_number_of(file) == Some(part) && !index.is_test(file);
    let used: BTreeSet<usize> = mattering
        .iter()
        .filter_map(|file| uses.get(file))
        .flatten()
        .copied()
        .filter(|&file| in_part(file) && !mattering.contains(&file))
        .collect();
    let starts: BTreeSet<usize> = index
        .entry_files()
        .iter()
        .copied()
        .filter(|&file| in_part(file))
        .collect();
    let called = called_by_senders(index, draft, &used);
    for &file in used.union(&starts) {
        if !draft.candidates.values().any(|c| c.file == file) {
            let in_file: Vec<(usize, (usize, usize))> = called
                .iter()
                .filter(|(&node, _)| index.file_of(node) == Some(file))
                .map(|(&node, &counts)| (node, counts))
                .collect();
            if in_file.is_empty() {
                let node = main_symbol(index, file, &mattering);
                draft
                    .candidates
                    .insert(node, candidate(index, node, file, BlockRole::Used));
            }
            for (node, (linked, total)) in in_file {
                let mut block = candidate(index, node, file, BlockRole::Used);
                block.linked = linked;
                block.total = total;
                draft.candidates.insert(node, block);
            }
        }
        let row = draft.rows.entry(file).or_insert(1);
        if starts.contains(&file) && *row != 0 {
            *row = usize::MAX;
        } else {
            *row = (*row).min(1);
        }
    }
    draft.starts = starts;
}

/// The functions of the files in `used` that the functions that send a
/// request call, directly or through others in those files, each with the
/// linked and all requests of the senders that reach it.
fn called_by_senders(
    index: &GraphIndex,
    draft: &Draft,
    used: &BTreeSet<usize>,
) -> BTreeMap<usize, (usize, usize)> {
    let nodes = index.nodes();
    let in_used = |node: usize| {
        matches!(nodes[node].kind, NodeKind::Function | NodeKind::Class)
            && index.file_of(node).is_some_and(|file| used.contains(&file))
    };
    let mut calls: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for (edge, &(from, to)) in index.edges().iter().zip(index.edge_ends()) {
        if edge.kind == EdgeKind::Calls && from != to && in_used(to) {
            calls.entry(from).or_default().push(to);
        }
    }
    let mut called: BTreeMap<usize, (usize, usize)> = BTreeMap::new();
    let senders = draft
        .candidates
        .iter()
        .filter(|(_, c)| c.role == BlockRole::Sends);
    for (&sender, c) in senders {
        let mut seen = BTreeSet::from([sender]);
        let mut queue = VecDeque::from([sender]);
        while let Some(node) = queue.pop_front() {
            for &next in calls.get(&node).into_iter().flatten() {
                if seen.insert(next) {
                    let counts = called.entry(next).or_default();
                    counts.0 += c.linked;
                    counts.1 += c.total;
                    queue.push_back(next);
                }
            }
        }
    }
    called
}

/// The symbol a file is known by: its `main` function, else the symbol the
/// files in `users` use the most, else its first exported symbol, else its
/// first symbol. The file itself when it has no symbol.
fn main_symbol(index: &GraphIndex, file: usize, users: &BTreeSet<usize>) -> usize {
    let symbols = index.symbols_of_file(file);
    let nodes = index.nodes();
    if let Some(&main) = symbols
        .iter()
        .find(|&&s| nodes[s].name == "main" && nodes[s].kind == NodeKind::Function)
    {
        return main;
    }
    let mut used: BTreeMap<usize, usize> = BTreeMap::new();
    for (edge, &(from, to)) in index.edges().iter().zip(index.edge_ends()) {
        if edge.kind != EdgeKind::Contains
            && symbols.contains(&to)
            && index.file_of(from).is_some_and(|f| users.contains(&f))
        {
            *used.entry(to).or_default() += 1;
        }
    }
    symbols
        .iter()
        .enumerate()
        .filter_map(|(at, s)| used.get(s).map(|&count| (count, Reverse(at), *s)))
        .max()
        .map(|(_, _, s)| s)
        .or_else(|| symbols.iter().copied().find(|&s| nodes[s].exported))
        .or_else(|| symbols.first().copied())
        .unwrap_or(file)
}

/// Keeps at most `MAX_BLOCKS_PER_SLAB` blocks on a slab and
/// `MAX_BLOCKS_PER_GROUND` on the ground: the blocks of the files where
/// the part starts first, then the ones with the most requests.
fn apply_caps(index: &GraphIndex, draft: &mut Draft) {
    let path = |file: usize| index.nodes()[file].id.as_str();
    let mut order: Vec<usize> = draft.candidates.keys().copied().collect();
    order.sort_by_key(|node| {
        let c = &draft.candidates[node];
        (
            !draft.starts.contains(&c.file),
            Reverse(c.linked),
            Reverse(c.total),
            draft.rows.get(&c.file).copied().unwrap_or(0),
            path(c.file),
            c.order,
        )
    });
    let mut kept = 0;
    for node in order {
        let file = draft.candidates[&node].file;
        let on_slab = draft.kept.get(&file).map_or(0, Vec::len);
        if kept < MAX_BLOCKS_PER_GROUND && on_slab < MAX_BLOCKS_PER_SLAB {
            draft.kept.entry(file).or_default().push(node);
            kept += 1;
        } else {
            *draft.left_out.entry(file).or_default() += 1;
        }
    }
}

/// What `build_parts` knows about each function of the sending `part`
/// that matters, before any cap: its role, the linked requests it sends,
/// answers or leads to, and its marks. The same code as the exact picture,
/// so a block placed elsewhere (`layout_features`) shows the same facts.
pub(crate) fn sending_facts(
    index: &GraphIndex,
    requests: &Requests,
    part: usize,
) -> BTreeMap<usize, (BlockRole, usize, Vec<BlockMark>)> {
    let answer_parts: BTreeSet<usize> = requests
        .requests
        .iter()
        .filter(|request| request.status == RequestStatus::Linked && request.from.part == part)
        .filter_map(|request| request.route.as_ref())
        .map(|route| route.place.part)
        .filter(|&answers| answers != part)
        .collect();
    let mut draft = sending_draft(index, part, requests, &answer_parts);
    add_used_files(index, part, &mut draft);
    draft
        .candidates
        .into_iter()
        .map(|(node, c)| (node, (c.role, c.linked, c.marks)))
        .collect()
}
