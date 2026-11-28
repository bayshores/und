//! Decides where each box of a view is drawn, and how its lines run.
//!
//! The layout is "layered": a box that uses another box is drawn above
//! it, so lines mostly point down. The result depends only on the input,
//! so the same project always produces the same picture.
//!
//! Units: `x` is measured in box widths and `y` in rows. The UI decides
//! how many pixels a box width and a row are.
//!
//! The steps, in order:
//! 1. `merge_links`: "A uses B" and "B uses A" become one line.
//! 2. `flow_order`: put the boxes in an order in which most lines, counted
//!    by strength, point forward. This is what breaks loops.
//! 3. `mark_implied`: find lines that say nothing a path of other lines
//!    does not already say.
//! 4. `assign_rows`, `split_full_rows`: give every box a row.
//! 5. A line that skips rows gets a waypoint in each skipped row, so it
//!    has its own lane between the boxes there.
//! 6. `order_rows`: order each row so that few lines cross.
//! 7. `place_rows`: spread each row sideways, close to what it connects to.

use std::collections::BTreeMap;

/// Free space between two boxes in a row, in box widths.
const GAP: f64 = 0.2;
/// Free space between a passing line and a box, or between two passing lines.
const LANE: f64 = 0.16;
/// How far a point of a trunk may move to make the trunk straight.
const STRAIGHTEN: f64 = 0.6;
/// How often the rows are swept when ordering and when placing.
const SWEEPS: usize = 12;

/// One line of the picture. It stands for "from uses to", and also for
/// "to uses from" when `back_count` is not zero.
#[derive(Debug, Clone, PartialEq)]
pub struct Line {
    pub from: usize,
    pub to: usize,
    /// How many times `from` uses `to`. Never smaller than `back_count`.
    pub count: usize,
    /// How many times `to` uses `from`. Zero for a one-way line.
    pub back_count: usize,
    /// `true` when other lines already lead from `from` to `to`, so this
    /// line can be hidden without hiding a dependency.
    pub implied: bool,
    /// Points the line passes between its two boxes, from `from` to `to`.
    /// Empty when the boxes are in neighboring rows.
    pub points: Vec<(f64, f64)>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Layout {
    /// The middle of each box.
    pub positions: Vec<(f64, f64)>,
    pub lines: Vec<Line>,
}

/// `links` are (from, to, count) with node numbers in `0..node_count`:
/// "from uses to, count times".
pub fn layered_layout(node_count: usize, links: &[(usize, usize, usize)]) -> Layout {
    let mut lines = merge_links(node_count, links);
    let mut positions = vec![(0.0, 0.0); node_count];
    if node_count == 0 {
        return Layout { positions, lines };
    }

    let place = flow_order(node_count, &lines);
    mark_implied(&mut lines, &place);

    // Every line, turned so that it runs with the order: (upper, lower).
    let turned: Vec<(usize, usize)> = lines
        .iter()
        .map(|line| {
            if place[line.from] < place[line.to] {
                (line.from, line.to)
            } else {
                (line.to, line.from)
            }
        })
        .collect();
    let strength: Vec<f64> = lines
        .iter()
        .map(|line| (line.count + line.back_count) as f64)
        .collect();
    let mut connected = vec![false; node_count];
    for &(upper, lower) in &turned {
        connected[upper] = true;
        connected[lower] = true;
    }
    // Six boxes fit across a normal window at a size where their names can
    // still be read, so rows only grow wider than that for big views.
    let row_limit = ((node_count as f64).sqrt().ceil() as usize).max(6);

    let mut row_of = assign_rows(&turned, &strength, &place, &connected);
    split_full_rows(&mut row_of, &turned, &strength, &connected, row_limit);
    let row_count = (0..node_count)
        .filter(|&node| connected[node])
        .map(|node| row_of[node] + 1)
        .max()
        .unwrap_or(0);

    // Vertices: the boxes first (same numbers as the nodes), then the
    // waypoints. `vertex_row` and `is_box` describe both kinds.
    let mut vertex_row = row_of.clone();
    let mut long_lines = vec![0usize; node_count];
    for &(upper, lower) in &turned {
        if row_of[lower] - row_of[upper] > 1 {
            long_lines[upper] += 1;
            long_lines[lower] += 1;
        }
    }
    // Long lines that share an end share their waypoints, so many lines
    // into one much-used box run together as one trunk instead of each
    // taking a lane of its own.
    let mut waypoint_at: BTreeMap<(usize, usize), usize> = BTreeMap::new();
    let mut chains: Vec<Vec<usize>> = Vec::with_capacity(lines.len());
    let mut segments: BTreeMap<(usize, usize), f64> = BTreeMap::new();
    for (index, &(upper, lower)) in turned.iter().enumerate() {
        let shared_end = if long_lines[upper] > long_lines[lower] {
            upper
        } else {
            lower
        };
        let pull = if lines[index].implied { 0.25 } else { 1.0 };
        let mut chain = Vec::new();
        let mut previous = upper;
        for row in row_of[upper] + 1..row_of[lower] {
            let waypoint = match waypoint_at.get(&(shared_end, row)) {
                Some(&existing) => existing,
                None => {
                    vertex_row.push(row);
                    waypoint_at.insert((shared_end, row), vertex_row.len() - 1);
                    vertex_row.len() - 1
                }
            };
            chain.push(waypoint);
            *segments.entry((previous, waypoint)).or_insert(0.0) += pull;
            previous = waypoint;
        }
        *segments.entry((previous, lower)).or_insert(0.0) += pull;
        chains.push(chain);
    }
    let vertex_count = vertex_row.len();
    let is_box = |vertex: usize| vertex < node_count;

    let mut above: Vec<Vec<(usize, f64)>> = vec![Vec::new(); vertex_count];
    let mut below: Vec<Vec<(usize, f64)>> = vec![Vec::new(); vertex_count];
    // The box each waypoint's trunk leads to.
    let mut hub_of = vec![0usize; vertex_count];
    let mut trunks: BTreeMap<(usize, bool), Vec<usize>> = BTreeMap::new();
    for (&(hub, row), &waypoint) in &waypoint_at {
        hub_of[waypoint] = hub;
        trunks
            .entry((hub, row < row_of[hub]))
            .or_default()
            .push(waypoint);
    }
    for (&(upper, lower), &pull) in &segments {
        // How hard each end is pulled toward the other. A trunk stays
        // straight and under its box; a box that joins a trunk moves
        // toward it, but does not bend it.
        let (on_upper, on_lower) = match (is_box(upper), is_box(lower)) {
            (true, true) => (1.0, 1.0),
            (false, false) => (8.0, 8.0),
            (true, false) if hub_of[lower] == upper => (2.0, 2.0),
            (false, true) if hub_of[upper] == lower => (2.0, 2.0),
            (true, false) => (1.0, 0.1),
            (false, true) => (0.1, 1.0),
        };
        below[upper].push((lower, pull * on_upper));
        above[lower].push((upper, pull * on_lower));
    }

    let mut rows: Vec<Vec<usize>> = vec![Vec::new(); row_count];
    let mut boxes: Vec<usize> = (0..node_count).filter(|&node| connected[node]).collect();
    boxes.sort_by_key(|&node| place[node]);
    for node in boxes {
        rows[row_of[node]].push(node);
    }
    for (vertex, &row) in vertex_row.iter().enumerate().skip(node_count) {
        rows[row].push(vertex);
    }

    order_rows(&mut rows, &above, &below, vertex_count);
    let trunks: Vec<(usize, Vec<usize>)> = trunks
        .into_iter()
        .map(|((hub, _), waypoints)| (hub, waypoints))
        .collect();
    let x = place_rows(&rows, &above, &below, &trunks, vertex_count, &is_box);

    // Center the picture on x = 0.
    let mut left = f64::INFINITY;
    let mut right = f64::NEG_INFINITY;
    for row in &rows {
        for &vertex in row {
            let half = if is_box(vertex) { 0.5 } else { 0.0 };
            left = left.min(x[vertex] - half);
            right = right.max(x[vertex] + half);
        }
    }
    let shift = if left.is_finite() {
        (left + right) / 2.0
    } else {
        0.0
    };
    let point = |vertex: usize| (x[vertex] - shift, vertex_row[vertex] as f64);

    for node in 0..node_count {
        if connected[node] {
            positions[node] = point(node);
        }
    }
    for (index, line) in lines.iter_mut().enumerate() {
        line.points = chains[index].iter().map(|&vertex| point(vertex)).collect();
        if turned[index].0 != line.from {
            line.points.reverse();
        }
    }

    // Boxes with no lines at all go in a block underneath.
    let alone: Vec<usize> = (0..node_count).filter(|&node| !connected[node]).collect();
    let mut y = if row_count == 0 {
        0.0
    } else {
        row_count as f64 + 0.5
    };
    for chunk in alone.chunks(row_limit) {
        let width = (chunk.len() as f64 - 1.0) * (1.0 + GAP);
        for (i, &node) in chunk.iter().enumerate() {
            positions[node] = (i as f64 * (1.0 + GAP) - width / 2.0, y);
        }
        y += 1.0;
    }

    Layout { positions, lines }
}

/// Turn the links into lines: one per pair of boxes, pointing the way that
/// is used more. Links of a box to itself, and links to boxes that do not
/// exist, are dropped.
fn merge_links(node_count: usize, links: &[(usize, usize, usize)]) -> Vec<Line> {
    let mut counts: BTreeMap<(usize, usize), usize> = BTreeMap::new();
    for &(from, to, count) in links {
        if from != to && from < node_count && to < node_count && count > 0 {
            *counts.entry((from, to)).or_insert(0) += count;
        }
    }
    let mut lines = Vec::new();
    for (&(a, b), &forward) in &counts {
        let backward = counts.get(&(b, a)).copied().unwrap_or(0);
        // Each pair is seen from both sides; keep the stronger side, and
        // for a tie the side that starts at the lower number.
        if backward > forward || (backward == forward && b < a) {
            continue;
        }
        lines.push(Line {
            from: a,
            to: b,
            count: forward,
            back_count: backward,
            implied: false,
            points: Vec::new(),
        });
    }
    lines
}

/// Returns each node's place in an order where the lines that point
/// backward are few and weak (the greedy method of Eades, Lin and Smyth).
/// A box that only uses others comes early; a box that is only used comes
/// late. Inside a loop, the box that uses much more than it is used goes
/// first, so the weakest line of the loop is the one that points backward.
fn flow_order(node_count: usize, lines: &[Line]) -> Vec<usize> {
    let mut targets: Vec<Vec<(usize, f64)>> = vec![Vec::new(); node_count];
    let mut sources: Vec<Vec<(usize, f64)>> = vec![Vec::new(); node_count];
    let mut out_sum = vec![0.0f64; node_count];
    let mut in_sum = vec![0.0f64; node_count];
    let mut out_left = vec![0usize; node_count];
    let mut in_left = vec![0usize; node_count];
    for line in lines {
        let strength = (line.count + line.back_count) as f64;
        targets[line.from].push((line.to, strength));
        sources[line.to].push((line.from, strength));
        out_sum[line.from] += strength;
        in_sum[line.to] += strength;
        out_left[line.from] += 1;
        in_left[line.to] += 1;
    }

    let mut waiting = vec![true; node_count];
    let mut waiting_count = node_count;
    let mut front: Vec<usize> = Vec::with_capacity(node_count);
    let mut back: Vec<usize> = Vec::new();

    while waiting_count > 0 {
        // Take away every box that nothing waiting points away from (it
        // goes to the end) or points to (it goes to the start), again and
        // again, because taking one away can free the next.
        let mut found = true;
        while found {
            found = false;
            for node in 0..node_count {
                if !waiting[node] || (out_left[node] > 0 && in_left[node] > 0) {
                    continue;
                }
                if out_left[node] == 0 {
                    back.push(node);
                } else {
                    front.push(node);
                }
                waiting[node] = false;
                waiting_count -= 1;
                found = true;
                for &(other, strength) in &targets[node] {
                    in_left[other] -= 1;
                    in_sum[other] -= strength;
                }
                for &(other, strength) in &sources[node] {
                    out_left[other] -= 1;
                    out_sum[other] -= strength;
                }
            }
        }
        // Only loops are left. Start with the box that uses the most.
        let best = (0..node_count)
            .filter(|&node| waiting[node])
            .max_by(|&a, &b| {
                (out_sum[a] - in_sum[a])
                    .total_cmp(&(out_sum[b] - in_sum[b]))
                    .then(b.cmp(&a))
            });
        if let Some(node) = best {
            front.push(node);
            waiting[node] = false;
            waiting_count -= 1;
            for &(other, strength) in &targets[node] {
                if waiting[other] {
                    in_left[other] -= 1;
                    in_sum[other] -= strength;
                }
            }
            for &(other, strength) in &sources[node] {
                if waiting[other] {
                    out_left[other] -= 1;
                    out_sum[other] -= strength;
                }
            }
        }
    }

    let mut place = vec![0usize; node_count];
    for (index, &node) in front.iter().chain(back.iter().rev()).enumerate() {
        place[node] = index;
    }
    place
}

/// Mark the one-way lines that another path of lines already explains:
/// with A -> B and B -> C drawn, A -> C adds no new dependency. A two-way
/// line is never marked, because nothing else shows its way back.
fn mark_implied(lines: &mut [Line], place: &[usize]) {
    let node_count = place.len();
    let words = node_count.div_ceil(64);
    let mut next: Vec<Vec<usize>> = vec![Vec::new(); node_count];
    for line in lines.iter() {
        if place[line.from] < place[line.to] {
            next[line.from].push(line.to);
        }
    }
    // reach[a] = every box that a path of lines leads to from a, as bits.
    let mut latest_first: Vec<usize> = (0..node_count).collect();
    latest_first.sort_by_key(|&node| std::cmp::Reverse(place[node]));
    let mut reach = vec![vec![0u64; words]; node_count];
    for &node in &latest_first {
        let mut bits = vec![0u64; words];
        for &other in &next[node] {
            bits[other / 64] |= 1 << (other % 64);
            for (word, &more) in bits.iter_mut().zip(&reach[other]) {
                *word |= more;
            }
        }
        reach[node] = bits;
    }
    for line in lines.iter_mut() {
        if line.back_count > 0 || place[line.from] > place[line.to] {
            continue;
        }
        let to = line.to;
        line.implied = next[line.from]
            .iter()
            .any(|&via| via != to && (reach[via][to / 64] >> (to % 64)) & 1 == 1);
    }
}

/// Give every connected box a row, so that each line runs from a higher
/// row to a lower one. First the longest chain decides, then every box
/// moves to the row nearest to what it connects to.
fn assign_rows(
    turned: &[(usize, usize)],
    strength: &[f64],
    place: &[usize],
    connected: &[bool],
) -> Vec<usize> {
    let node_count = place.len();
    let mut above: Vec<Vec<(usize, f64)>> = vec![Vec::new(); node_count];
    let mut below: Vec<Vec<(usize, f64)>> = vec![Vec::new(); node_count];
    for (&(upper, lower), &pull) in turned.iter().zip(strength) {
        below[upper].push((lower, pull));
        above[lower].push((upper, pull));
    }
    let mut in_order: Vec<usize> = (0..node_count).filter(|&node| connected[node]).collect();
    in_order.sort_by_key(|&node| place[node]);

    let mut row = vec![0usize; node_count];
    for &node in &in_order {
        for &(lower, _) in &below[node] {
            row[lower] = row[lower].max(row[node] + 1);
        }
    }
    let last = in_order.iter().map(|&node| row[node]).max().unwrap_or(0);

    for _ in 0..4 {
        for &node in in_order.iter().rev().chain(in_order.iter()) {
            let lowest = above[node]
                .iter()
                .map(|&(other, _)| row[other] + 1)
                .max()
                .unwrap_or(0);
            let highest = below[node]
                .iter()
                .map(|&(other, _)| row[other] - 1)
                .min()
                .unwrap_or(last);
            // The row each neighbor would like this box in, with its pull.
            let mut wishes: Vec<(usize, f64)> = above[node]
                .iter()
                .map(|&(other, pull)| (row[other] + 1, pull))
                .chain(
                    below[node]
                        .iter()
                        .map(|&(other, pull)| (row[other] - 1, pull)),
                )
                .collect();
            wishes.sort_by_key(|wish| wish.0);
            let half: f64 = wishes.iter().map(|wish| wish.1).sum::<f64>() / 2.0;
            let mut seen = 0.0;
            let mut wanted = row[node];
            for &(wish, pull) in &wishes {
                seen += pull;
                if seen >= half {
                    wanted = wish;
                    break;
                }
            }
            row[node] = wanted.clamp(lowest, highest.max(lowest));
        }
    }

    // Close rows that ended up empty.
    let mut used: Vec<usize> = in_order.iter().map(|&node| row[node]).collect();
    used.sort_unstable();
    used.dedup();
    for &node in &in_order {
        row[node] = used.binary_search(&row[node]).unwrap_or(0);
    }
    row
}

/// A row with more than `limit` boxes is cut in two rows. Boxes that are
/// mostly used from above stay; boxes that mostly use what is below move
/// down. Every row underneath moves down with them.
fn split_full_rows(
    row_of: &mut [usize],
    turned: &[(usize, usize)],
    strength: &[f64],
    connected: &[bool],
    limit: usize,
) {
    let node_count = row_of.len();
    let mut pull_down = vec![0.0f64; node_count];
    for (&(upper, lower), &pull) in turned.iter().zip(strength) {
        pull_down[upper] += pull;
        pull_down[lower] -= pull;
    }
    let mut row = 0;
    loop {
        let mut members: Vec<usize> = (0..node_count)
            .filter(|&node| connected[node] && row_of[node] == row)
            .collect();
        if members.is_empty() {
            return;
        }
        if members.len() > limit {
            members.sort_by(|&a, &b| pull_down[a].total_cmp(&pull_down[b]).then(a.cmp(&b)));
            for node in 0..node_count {
                if connected[node] && row_of[node] > row {
                    row_of[node] += 1;
                }
            }
            for &node in &members[limit..] {
                row_of[node] = row + 1;
            }
        }
        row += 1;
    }
}

/// How many pairs of line pieces cross between each row and the next.
fn crossings(rows: &[Vec<usize>], below: &[Vec<(usize, f64)>], slot: &mut [usize]) -> usize {
    let mut total = 0;
    for pair in rows.windows(2) {
        for (i, &vertex) in pair[1].iter().enumerate() {
            slot[vertex] = i;
        }
        // The lower ends, read from left to right along the upper row. Two
        // pieces cross when their lower ends are in the opposite order.
        let mut ends: Vec<usize> = Vec::new();
        for &vertex in &pair[0] {
            let mut own: Vec<usize> = below[vertex]
                .iter()
                .map(|&(other, _)| slot[other])
                .collect();
            own.sort_unstable();
            ends.extend(own);
        }
        // Count the pairs in the wrong order with a tree of running sums.
        let mut tree = vec![0usize; pair[1].len() + 1];
        for (seen, &end) in ends.iter().enumerate() {
            let mut not_after = 0;
            let mut i = end + 1;
            while i > 0 {
                not_after += tree[i];
                i -= 1 << i.trailing_zeros();
            }
            total += seen - not_after;
            let mut i = end + 1;
            while i < tree.len() {
                tree[i] += 1;
                i += 1 << i.trailing_zeros();
            }
        }
    }
    total
}

/// Reorder the vertices inside each row so that few lines cross. Each
/// vertex moves toward the average place of what it connects to in the
/// row before, sweeping down and up; the best order seen is kept. Then
/// neighbors swap places wherever that removes a crossing.
fn order_rows(
    rows: &mut Vec<Vec<usize>>,
    above: &[Vec<(usize, f64)>],
    below: &[Vec<(usize, f64)>],
    vertex_count: usize,
) {
    let mut slot = vec![0usize; vertex_count];
    let mut best = rows.clone();
    let mut best_count = crossings(rows, below, &mut slot);

    for sweep in 0..SWEEPS {
        if best_count == 0 {
            break;
        }
        let downward = sweep % 2 == 0;
        let row_indices: Vec<usize> = if downward {
            (1..rows.len()).collect()
        } else {
            (0..rows.len().saturating_sub(1)).rev().collect()
        };
        for row_index in row_indices {
            let fixed = if downward {
                row_index - 1
            } else {
                row_index + 1
            };
            for (i, &vertex) in rows[fixed].iter().enumerate() {
                slot[vertex] = i;
            }
            let fixed_len = rows[fixed].len() as f64;
            let row_len = rows[row_index].len() as f64;
            let mut keyed: Vec<(f64, usize, usize)> = rows[row_index]
                .iter()
                .enumerate()
                .map(|(i, &vertex)| {
                    let others = if downward {
                        &above[vertex]
                    } else {
                        &below[vertex]
                    };
                    let key = if others.is_empty() {
                        // Nothing to follow: stay where it is, on the same scale.
                        (i as f64 + 0.5) / row_len
                    } else {
                        others
                            .iter()
                            .map(|&(other, _)| slot[other] as f64 + 0.5)
                            .sum::<f64>()
                            / others.len() as f64
                            / fixed_len
                    };
                    (key, i, vertex)
                })
                .collect();
            // Ties keep their order, so the result is stable.
            keyed.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
            rows[row_index] = keyed.into_iter().map(|(_, _, vertex)| vertex).collect();
        }
        let count = crossings(rows, below, &mut slot);
        if count < best_count {
            best_count = count;
            best = rows.clone();
        }
    }
    *rows = best;

    // Swap neighbors while that helps.
    for _ in 0..4 {
        let mut changed = false;
        for row_index in 0..rows.len() {
            if row_index > 0 {
                for (i, &vertex) in rows[row_index - 1].iter().enumerate() {
                    slot[vertex] = i;
                }
            }
            if row_index + 1 < rows.len() {
                for (i, &vertex) in rows[row_index + 1].iter().enumerate() {
                    slot[vertex] = i;
                }
            }
            // Crossings between the lines of `left` and `right`, if `left`
            // is drawn to the left of `right`.
            let cost = |left: usize, right: usize| -> usize {
                let mut count = 0;
                for side in [above, below] {
                    for &(a, _) in &side[left] {
                        for &(b, _) in &side[right] {
                            if slot[a] > slot[b] {
                                count += 1;
                            }
                        }
                    }
                }
                count
            };
            for i in 0..rows[row_index].len().saturating_sub(1) {
                let (left, right) = (rows[row_index][i], rows[row_index][i + 1]);
                if cost(right, left) < cost(left, right) {
                    rows[row_index].swap(i, i + 1);
                    changed = true;
                }
            }
        }
        if !changed {
            break;
        }
    }
}

/// The positions closest to `wanted` that keep the order of the row and
/// leave at least `room[i]` between vertex `i` and the next one. "Closest"
/// counts a vertex with a larger `weight` more.
fn settle_row(wanted: &[f64], weight: &[f64], room: &[f64]) -> Vec<f64> {
    let len = wanted.len();
    // With the needed room taken out, the rule is just "never decreasing".
    let mut offset = vec![0.0; len];
    for i in 1..len {
        offset[i] = offset[i - 1] + room[i - 1];
    }
    // Neighbors that would overlap are joined into one block that sits at
    // their weighted average: (sum of weight * value, sum of weight, size).
    let mut blocks: Vec<(f64, f64, usize)> = Vec::with_capacity(len);
    for i in 0..len {
        blocks.push((weight[i] * (wanted[i] - offset[i]), weight[i], 1));
        while blocks.len() >= 2 {
            let last = blocks[blocks.len() - 1];
            let before = blocks[blocks.len() - 2];
            if before.0 / before.1 <= last.0 / last.1 {
                break;
            }
            blocks.truncate(blocks.len() - 2);
            blocks.push((before.0 + last.0, before.1 + last.1, before.2 + last.2));
        }
    }
    let mut settled = Vec::with_capacity(len);
    for (sum, total, size) in blocks {
        for _ in 0..size {
            let i = settled.len();
            settled.push(sum / total + offset[i]);
        }
    }
    settled
}

/// Choose the x of every vertex. Each one is pulled toward the vertices it
/// connects to, while the order of its row and the free space between
/// neighbors are kept.
fn place_rows(
    rows: &[Vec<usize>],
    above: &[Vec<(usize, f64)>],
    below: &[Vec<(usize, f64)>],
    trunks: &[(usize, Vec<usize>)],
    vertex_count: usize,
    is_box: &dyn Fn(usize) -> bool,
) -> Vec<f64> {
    let half = |vertex: usize| if is_box(vertex) { 0.5 } else { 0.0 };
    let rooms: Vec<Vec<f64>> = rows
        .iter()
        .map(|row| {
            row.windows(2)
                .map(|pair| {
                    let free = if is_box(pair[0]) && is_box(pair[1]) {
                        GAP
                    } else {
                        LANE
                    };
                    half(pair[0]) + half(pair[1]) + free
                })
                .collect()
        })
        .collect();

    // Start with every row packed tight and centered.
    let mut x = vec![0.0f64; vertex_count];
    for (row, room) in rows.iter().zip(&rooms) {
        let width: f64 = room.iter().sum();
        let mut at = -width / 2.0;
        for (i, &vertex) in row.iter().enumerate() {
            x[vertex] = at;
            if i < room.len() {
                at += room[i];
            }
        }
    }

    /// Which neighbors pull during a sweep.
    #[derive(Clone, Copy, PartialEq)]
    enum Pull {
        FromAbove,
        FromBelow,
        Both,
    }
    let sweep = |pull: Pull, x: &mut Vec<f64>| {
        let indices: Vec<usize> = if pull == Pull::FromBelow {
            (0..rows.len()).rev().collect()
        } else {
            (0..rows.len()).collect()
        };
        for row_index in indices {
            let row = &rows[row_index];
            let mut wanted = Vec::with_capacity(row.len());
            let mut weight = Vec::with_capacity(row.len());
            for &vertex in row {
                let mut sum = 0.0;
                let mut total = 0.0;
                if pull != Pull::FromBelow {
                    for &(other, strength) in &above[vertex] {
                        sum += x[other] * strength;
                        total += strength;
                    }
                }
                if pull != Pull::FromAbove {
                    for &(other, strength) in &below[vertex] {
                        sum += x[other] * strength;
                        total += strength;
                    }
                }
                if total > 0.0 {
                    wanted.push(sum / total);
                    weight.push(total);
                } else {
                    // Nothing pulls: it only makes room for the others.
                    wanted.push(x[vertex]);
                    weight.push(0.01);
                }
            }
            for (&vertex, value) in row
                .iter()
                .zip(settle_row(&wanted, &weight, &rooms[row_index]))
            {
                x[vertex] = value;
            }
        }
    };
    for round in 0..SWEEPS {
        sweep(
            if round % 2 == 0 {
                Pull::FromAbove
            } else {
                Pull::FromBelow
            },
            &mut x,
        );
    }
    for _ in 0..4 {
        sweep(Pull::Both, &mut x);
    }

    // Straighten the trunks. Starting at its box, each trunk keeps one x
    // for as many rows as the free space allows without moving any of its
    // points far, and then steps sideways once.
    let mut slot = vec![(0usize, 0usize); vertex_count];
    for (row_index, row) in rows.iter().enumerate() {
        for (i, &vertex) in row.iter().enumerate() {
            slot[vertex] = (row_index, i);
        }
    }
    for (hub, waypoints) in trunks {
        let hub_row = slot[*hub].0;
        let mut from_hub = waypoints.clone();
        from_hub.sort_by_key(|&waypoint| slot[waypoint].0.abs_diff(hub_row));
        let mut anchor = x[*hub];
        let mut start = 0;
        while start < from_hub.len() {
            let mut low = f64::NEG_INFINITY;
            let mut high = f64::INFINITY;
            let mut end = start;
            while end < from_hub.len() {
                let waypoint = from_hub[end];
                let (row_index, i) = slot[waypoint];
                let mut free_low = x[waypoint] - STRAIGHTEN;
                let mut free_high = x[waypoint] + STRAIGHTEN;
                if i > 0 {
                    free_low = free_low.max(x[rows[row_index][i - 1]] + rooms[row_index][i - 1]);
                }
                if i + 1 < rows[row_index].len() {
                    free_high = free_high.min(x[rows[row_index][i + 1]] - rooms[row_index][i]);
                }
                if low.max(free_low) > high.min(free_high) && end > start {
                    break;
                }
                low = low.max(free_low);
                high = high.min(free_high);
                end += 1;
            }
            if low <= high {
                anchor = anchor.clamp(low, high);
                for &waypoint in &from_hub[start..end] {
                    x[waypoint] = anchor;
                }
            } else {
                anchor = x[from_hub[start]];
            }
            start = end;
        }
    }
    x
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The files of one real folder (`src/session/` of a Rust project) and
    /// how often each uses each. Every file uses `mod.rs`, and `mod.rs`
    /// uses most of them back.
    const NAMES: [&str; 10] = [
        "asks", "custom", "events", "extend", "fill", "helpers", "hooked", "login", "mod", "slash",
    ];
    const USES: [(&str, &str, usize); 37] = [
        ("slash", "mod", 22),
        ("events", "mod", 21),
        ("extend", "mod", 11),
        ("events", "helpers", 8),
        ("login", "mod", 8),
        ("fill", "asks", 7),
        ("helpers", "mod", 7),
        ("asks", "mod", 6),
        ("asks", "fill", 5),
        ("custom", "mod", 5),
        ("hooked", "mod", 5),
        ("login", "extend", 5),
        ("slash", "helpers", 5),
        ("extend", "login", 4),
        ("mod", "asks", 4),
        ("mod", "custom", 4),
        ("mod", "helpers", 4),
        ("hooked", "extend", 3),
        ("events", "extend", 2),
        ("extend", "hooked", 2),
        ("fill", "mod", 2),
        ("helpers", "asks", 2),
        ("mod", "extend", 2),
        ("mod", "slash", 2),
        ("slash", "custom", 2),
        ("slash", "extend", 2),
        ("asks", "helpers", 1),
        ("custom", "helpers", 1),
        ("events", "asks", 1),
        ("events", "hooked", 1),
        ("events", "login", 1),
        ("extend", "custom", 1),
        ("mod", "events", 1),
        ("mod", "fill", 1),
        ("mod", "hooked", 1),
        ("mod", "login", 1),
        ("slash", "hooked", 1),
    ];

    fn number(name: &str) -> usize {
        NAMES.iter().position(|&n| n == name).expect("a known name")
    }

    fn session_links() -> Vec<(usize, usize, usize)> {
        USES.iter()
            .map(|&(a, b, count)| (number(a), number(b), count))
            .collect()
    }

    fn pairs(list: &[(usize, usize)]) -> Vec<(usize, usize, usize)> {
        list.iter().map(|&(a, b)| (a, b, 1)).collect()
    }

    #[test]
    fn users_are_drawn_above_what_they_use() {
        // 0 uses 1, 1 uses 2.
        let layout = layered_layout(3, &pairs(&[(0, 1), (1, 2)]));
        assert!(layout.positions[0].1 < layout.positions[1].1);
        assert!(layout.positions[1].1 < layout.positions[2].1);
    }

    #[test]
    fn loops_do_not_hang_and_every_node_gets_a_place() {
        let layout = layered_layout(4, &pairs(&[(0, 1), (1, 0), (1, 2), (2, 2)]));
        let positions = &layout.positions;
        assert_eq!(positions.len(), 4);
        // Node 3 has no lines, so it sits below the connected ones.
        assert!(positions[3].1 > positions[2].1);
        // No two nodes share a spot.
        for a in 0..4 {
            for b in a + 1..4 {
                assert_ne!(positions[a], positions[b]);
            }
        }
    }

    #[test]
    fn the_same_input_gives_the_same_picture() {
        let links = session_links();
        assert_eq!(layered_layout(10, &links), layered_layout(10, &links));
    }

    #[test]
    fn two_way_links_become_one_line() {
        // 0 uses 1 three times, 1 uses 0 once.
        let layout = layered_layout(2, &[(0, 1, 3), (1, 0, 1)]);
        assert_eq!(layout.lines.len(), 1);
        let line = &layout.lines[0];
        assert_eq!(
            (line.from, line.to, line.count, line.back_count),
            (0, 1, 3, 1)
        );
        assert!(!line.implied, "a two-way line is never hidden");

        let session = layered_layout(10, &session_links());
        assert_eq!(
            session.lines.len(),
            24,
            "37 arrows, 13 of them the way back of another"
        );
    }

    #[test]
    fn a_line_that_a_path_already_explains_is_implied() {
        // 0 uses 1, 1 uses 2, and 0 also uses 2 directly.
        let layout = layered_layout(3, &pairs(&[(0, 1), (1, 2), (0, 2)]));
        let implied: Vec<(usize, usize)> = layout
            .lines
            .iter()
            .filter(|line| line.implied)
            .map(|line| (line.from, line.to))
            .collect();
        assert_eq!(implied, vec![(0, 2)]);
    }

    #[test]
    fn the_file_that_everything_uses_is_at_the_bottom() {
        let layout = layered_layout(10, &session_links());
        let hub = layout.positions[number("mod")].1;
        for (node, position) in layout.positions.iter().enumerate() {
            if node != number("mod") {
                assert!(position.1 < hub, "{} is above mod", NAMES[node]);
            }
        }
        // No line points up: the weaker way of each loop was the one cut.
        for line in &layout.lines {
            assert!(
                layout.positions[line.from].1 < layout.positions[line.to].1,
                "{} -> {} points down",
                NAMES[line.from],
                NAMES[line.to]
            );
        }
    }

    /// Checks the promises the UI relies on: boxes in a row do not overlap,
    /// and a line passes a row at a spot where no box is.
    fn check_free_lanes(node_count: usize, layout: &Layout) {
        let positions = &layout.positions;
        for a in 0..node_count {
            for b in a + 1..node_count {
                if positions[a].1 == positions[b].1 {
                    let distance = (positions[a].0 - positions[b].0).abs();
                    assert!(
                        distance >= 1.0 + GAP - 1e-6,
                        "boxes {a} and {b} overlap: {distance}"
                    );
                }
            }
        }
        for line in &layout.lines {
            let from = positions[line.from];
            let to = positions[line.to];
            let rows_between = (to.1 - from.1).abs() as usize;
            assert_eq!(
                line.points.len() + 1,
                rows_between.max(1),
                "one point per skipped row"
            );
            for &(x, y) in &line.points {
                for (node, &(box_x, box_y)) in positions.iter().enumerate() {
                    if box_y == y {
                        let distance = (x - box_x).abs();
                        assert!(
                            distance >= 0.5 + LANE - 1e-6,
                            "line {} -> {} runs through box {node}",
                            line.from,
                            line.to
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn no_line_runs_through_a_box() {
        let session = layered_layout(10, &session_links());
        check_free_lanes(10, &session);

        // A long chain with shortcuts over several rows.
        let links = pairs(&[
            (0, 1),
            (1, 2),
            (2, 3),
            (3, 4),
            (0, 4),
            (0, 3),
            (1, 4),
            (5, 4),
            (5, 2),
        ]);
        check_free_lanes(6, &layered_layout(6, &links));
    }

    #[test]
    fn wide_rows_are_split() {
        // 40 nodes that all use node 40.
        let links: Vec<(usize, usize, usize)> = (0..40).map(|n| (n, 40, 1)).collect();
        let layout = layered_layout(41, &links);
        let mut per_row: BTreeMap<i64, usize> = BTreeMap::new();
        for position in &layout.positions {
            *per_row.entry(position.1 as i64).or_insert(0) += 1;
        }
        assert!(
            per_row.values().all(|&count| count <= 7),
            "at most 7 boxes per row: {per_row:?}"
        );
        check_free_lanes(41, &layout);
    }

    #[test]
    fn one_more_weak_link_does_not_redraw_the_picture() {
        let before = layered_layout(10, &session_links());
        let mut links = session_links();
        links.push((number("fill"), number("custom"), 1));
        let after = layered_layout(10, &links);
        let moved = (0..10)
            .filter(|&node| before.positions[node].1 != after.positions[node].1)
            .count();
        assert!(moved <= 2, "{moved} boxes changed rows");
    }

    #[test]
    fn big_views_are_laid_out_quickly() {
        // A made-up project: every box uses a few boxes with higher numbers.
        let links_for = |count: usize| -> Vec<(usize, usize, usize)> {
            let mut links = Vec::new();
            for node in 0..count {
                for step in [1, 3, 7, 19] {
                    let other = node + step + node % 5;
                    if other < count {
                        links.push((node, other, 1 + node % 3));
                    }
                }
            }
            links
        };
        // An unoptimized test build is many times slower than the program
        // that is shipped, so it gets more time.
        let slack = if cfg!(debug_assertions) { 20 } else { 1 };
        for (count, limit_ms) in [(60, 5), (300, 50)] {
            let links = links_for(count);
            let start = std::time::Instant::now();
            let layout = layered_layout(count, &links);
            let took = start.elapsed();
            assert_eq!(layout.positions.len(), count);
            assert!(
                took.as_millis() <= limit_ms * slack,
                "{count} boxes took {took:?}, the limit is {limit_ms} ms"
            );
        }
    }
}
