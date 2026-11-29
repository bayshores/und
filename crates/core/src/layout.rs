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
//! 5. `order_rows`: order each row so that few lines cross.
//! 6. Every row is centered, with the same distance between its boxes, so
//!    the boxes sit on one grid and the picture is even on both sides.
//! 7. `LaneFinder`: a line that skips rows gets a straight lane past the
//!    boxes of those rows. Lines into one much-used box share a lane on
//!    each side of the picture.

use std::collections::BTreeMap;

/// Free space between two boxes in a row, in box widths.
const GAP: f64 = 0.4;
/// From the middle of one box to the middle of the next in its row.
const PITCH: f64 = 1.0 + GAP;
/// Free space between a passing line and a box, or between two passing lines.
const LANE: f64 = 0.05;
/// How often the rows are swept when ordering.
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
    layered_layout_below(node_count, links, &[])
}

/// `layered_layout`, with the boxes of `below` drawn under the boxes they
/// are linked with, also when they use them: the tests and scripts of a
/// project go under the programs they check and run.
pub fn layered_layout_below(
    node_count: usize,
    links: &[(usize, usize, usize)],
    below: &[usize],
) -> Layout {
    let mut lines = merge_links(node_count, links);
    let mut positions = vec![(0.0, 0.0); node_count];
    if node_count == 0 {
        return Layout { positions, lines };
    }

    // For the order only, a line from a box of `below` to another box
    // runs the other way.
    let mut ordering = lines.clone();
    for line in &mut ordering {
        if below.contains(&line.from) && !below.contains(&line.to) {
            std::mem::swap(&mut line.from, &mut line.to);
        }
    }
    let place = flow_order(node_count, &ordering);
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
    // Five boxes fit across a laptop window, beside the side panel, at a
    // size where their names can be read, so rows only grow wider than
    // that for big views.
    let row_limit = ((node_count as f64).sqrt().ceil() as usize).max(5);

    let mut row_of = assign_rows(&turned, &strength, &place, &connected);
    split_full_rows(&mut row_of, &turned, &strength, &connected, row_limit);
    let row_count = (0..node_count)
        .filter(|&node| connected[node])
        .map(|node| row_of[node] + 1)
        .max()
        .unwrap_or(0);

    // Vertices: the boxes first (same numbers as the nodes), then one
    // waypoint per row that a line skips. The waypoints only take part in
    // the ordering, so that long lines are counted when crossings are.
    let mut vertex_row = row_of.clone();
    let mut long_lines = vec![0usize; node_count];
    for &(upper, lower) in &turned {
        if row_of[lower] - row_of[upper] > 1 {
            long_lines[upper] += 1;
            long_lines[lower] += 1;
        }
    }
    // The end that a long line shares with the most other long lines.
    let hub_of = |upper: usize, lower: usize| {
        if long_lines[upper] > long_lines[lower] {
            upper
        } else {
            lower
        }
    };
    let mut waypoint_at: BTreeMap<(usize, usize), usize> = BTreeMap::new();
    let mut segments: Vec<(usize, usize)> = Vec::new();
    for &(upper, lower) in &turned {
        let hub = hub_of(upper, lower);
        let mut previous = upper;
        for row in row_of[upper] + 1..row_of[lower] {
            let waypoint = *waypoint_at.entry((hub, row)).or_insert_with(|| {
                vertex_row.push(row);
                vertex_row.len() - 1
            });
            segments.push((previous, waypoint));
            previous = waypoint;
        }
        segments.push((previous, lower));
    }
    segments.sort_unstable();
    segments.dedup();
    let vertex_count = vertex_row.len();
    let mut above: Vec<Vec<usize>> = vec![Vec::new(); vertex_count];
    let mut below: Vec<Vec<usize>> = vec![Vec::new(); vertex_count];
    for &(upper, lower) in &segments {
        below[upper].push(lower);
        above[lower].push(upper);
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

    // The boxes of every row, in order.
    let box_rows: Vec<Vec<usize>> = rows
        .iter()
        .map(|row| row.iter().copied().filter(|&v| v < node_count).collect())
        .collect();

    // All rows share one grid of columns, so boxes line up under each
    // other and the free strips between columns run through the whole
    // picture. Every row is placed evenly around the middle.
    let columns = column_count(&box_rows);
    let mut x = vec![0.0f64; node_count];
    for (y, row) in box_rows.iter().enumerate() {
        for (&node, slot) in row.iter().zip(even_slots(row.len(), columns)) {
            x[node] = (slot as f64 - (columns as f64 - 1.0) / 2.0) * PITCH;
            positions[node] = (x[node], y as f64);
        }
    }

    // Boxes with no lines at all come last, in a block of their own under
    // the others, with a little more room above it. The block is no wider
    // than the rows above it, so it does not make the picture wider, and
    // it does not change their grid. Each of its rows is centered.
    let alone: Vec<usize> = (0..node_count).filter(|&node| !connected[node]).collect();
    let widest = box_rows.iter().map(Vec::len).max().unwrap_or(0);
    let gap_above = if row_count > 0 { 0.5 } else { 0.0 };
    for (index, row) in alone.chunks(block_columns(alone.len(), widest)).enumerate() {
        let y = (row_count + index) as f64 + gap_above;
        for (slot, &node) in row.iter().enumerate() {
            let x = (slot as f64 - (row.len() as f64 - 1.0) / 2.0) * PITCH;
            positions[node] = (x, y);
        }
    }

    let box_rows: Vec<Vec<f64>> = box_rows
        .iter()
        .map(|row| row.iter().map(|&node| x[node]).collect())
        .collect();

    // Long lines, grouped by the box they share and by whether they reach
    // it from above or from below. Each group is a trunk.
    let mut trunks: BTreeMap<(usize, bool), Vec<usize>> = BTreeMap::new();
    for (index, &(upper, lower)) in turned.iter().enumerate() {
        if row_of[lower] - row_of[upper] > 1 {
            let hub = hub_of(upper, lower);
            trunks.entry((hub, hub == lower)).or_default().push(index);
        }
    }
    // The longest trunks choose their lanes first, so they stay closest
    // to their box.
    let mut order: Vec<((usize, bool), Vec<usize>)> = trunks.into_iter().collect();
    let far_end = |index: usize, hub: usize| {
        let (upper, lower) = turned[index];
        if hub == upper {
            lower
        } else {
            upper
        }
    };
    let span = |hub: usize, members: &[usize]| {
        members
            .iter()
            .map(|&index| row_of[far_end(index, hub)].abs_diff(row_of[hub]))
            .max()
            .unwrap_or(0)
    };
    order.sort_by_key(|((hub, _), members)| (std::cmp::Reverse(span(*hub, members)), *hub));

    let mut lanes = LaneFinder {
        box_rows: &box_rows,
        taken: Vec::new(),
    };
    for ((hub, from_above), mut members) in order {
        // The rows a member passes on its way to the hub.
        let passed = |index: usize| {
            let other = row_of[far_end(index, hub)];
            if from_above {
                other + 1..row_of[hub]
            } else {
                row_of[hub] + 1..other
            }
        };
        let rows_of = |members: &[usize]| {
            let low = members.iter().map(|&i| passed(i).start).min().unwrap_or(0);
            let high = members.iter().map(|&i| passed(i).end).max().unwrap_or(0);
            low..high
        };
        members.sort_by(|&a, &b| {
            let (a, b) = (far_end(a, hub), far_end(b, hub));
            row_of[a].cmp(&row_of[b]).then(x[a].total_cmp(&x[b]))
        });
        // When nothing stands straight above (or below) the hub, one lane
        // straight into its middle serves every member.
        let all_rows = rows_of(&members);
        let sides: Vec<(Vec<usize>, f64)> = if lanes.is_free(x[hub], &all_rows) {
            vec![(members, 0.0)]
        } else {
            // Otherwise the members left of the hub share a lane on its
            // left and the others one on its right. Members in the hub's
            // own column go to the two sides in turn.
            let mut left = Vec::new();
            let mut right = Vec::new();
            for &index in &members {
                let offset = x[far_end(index, hub)] - x[hub];
                let goes_left = if offset.abs() < 1e-9 {
                    left.len() <= right.len()
                } else {
                    offset < 0.0
                };
                if goes_left {
                    left.push(index);
                } else {
                    right.push(index);
                }
            }
            vec![(left, -1.0), (right, 1.0)]
        };
        for (members, direction) in sides {
            if members.is_empty() {
                continue;
            }
            let rows = rows_of(&members);
            let lane = lanes.nearest_free(x[hub], direction, &rows);
            lanes.taken.push((lane, rows));
            for index in members {
                let mut points: Vec<(f64, f64)> =
                    passed(index).map(|row| (lane, row as f64)).collect();
                // `passed` runs down the picture; the points run from
                // `from` to `to`.
                if turned[index].0 != lines[index].from {
                    points.reverse();
                }
                lines[index].points = points;
            }
        }
    }

    Layout { positions, lines }
}

/// How many columns the block of `count` boxes with no lines has: about
/// as many as it has rows, at least 3, and no more than the widest row of
/// linked boxes (or 5 when there are none).
fn block_columns(count: usize, widest_linked: usize) -> usize {
    let square = (count as f64).sqrt().ceil() as usize;
    let most = if widest_linked > 0 {
        widest_linked.max(3)
    } else {
        5
    };
    square.clamp(3, most).min(count).max(1)
}

/// How many columns the grid needs. A row with an odd number of boxes
/// has one in the middle column, so with such a row the grid has an odd
/// number of columns.
fn column_count(rows: &[Vec<usize>]) -> usize {
    let widest = rows.iter().map(Vec::len).max().unwrap_or(0).max(1);
    let any_odd = rows.iter().any(|row| row.len() % 2 == 1);
    if any_odd && widest.is_multiple_of(2) {
        widest + 1
    } else {
        widest
    }
}

/// The columns for a row of `count` boxes in a grid of `columns`: the
/// same number of boxes left and right of the middle. An even row in a
/// grid with a middle column leaves that column empty.
fn even_slots(count: usize, columns: usize) -> Vec<usize> {
    let first = (columns - count) / 2;
    if columns % 2 == 1 && count.is_multiple_of(2) {
        let middle = columns / 2;
        (middle - count / 2..middle)
            .chain(middle + 1..=middle + count / 2)
            .collect()
    } else {
        (first..first + count).collect()
    }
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
fn crossings(rows: &[Vec<usize>], below: &[Vec<usize>], slot: &mut [usize]) -> usize {
    let mut total = 0;
    for pair in rows.windows(2) {
        for (i, &vertex) in pair[1].iter().enumerate() {
            slot[vertex] = i;
        }
        // The lower ends, read from left to right along the upper row. Two
        // pieces cross when their lower ends are in the opposite order.
        let mut ends: Vec<usize> = Vec::new();
        for &vertex in &pair[0] {
            let mut own: Vec<usize> = below[vertex].iter().map(|&other| slot[other]).collect();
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
    above: &[Vec<usize>],
    below: &[Vec<usize>],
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
                            .map(|&other| slot[other] as f64 + 0.5)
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
                    for &a in &side[left] {
                        for &b in &side[right] {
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

/// Finds free vertical lanes for lines that pass rows of boxes.
struct LaneFinder<'a> {
    /// The x of every box, per row.
    box_rows: &'a [Vec<f64>],
    /// The lanes already given out: their x and the rows they pass.
    taken: Vec<(f64, std::ops::Range<usize>)>,
}

impl LaneFinder<'_> {
    /// The stretches of x where a lane through `rows` may not run: on a
    /// box or closer than `LANE` to one, or closer than `LANE` to a lane
    /// that passes one of the same rows. The flag says "this is a box".
    fn blocked(&self, rows: &std::ops::Range<usize>) -> Vec<(f64, f64, bool)> {
        let mut blocked = Vec::new();
        for row in rows.clone() {
            for &center in &self.box_rows[row] {
                blocked.push((center - 0.5 - LANE, center + 0.5 + LANE, true));
            }
        }
        for (lane, lane_rows) in &self.taken {
            if lane_rows.start < rows.end && rows.start < lane_rows.end {
                blocked.push((lane - LANE, lane + LANE, false));
            }
        }
        blocked
    }

    fn is_free(&self, x: f64, rows: &std::ops::Range<usize>) -> bool {
        self.blocked(rows)
            .iter()
            .all(|&(low, high, _)| x <= low + 1e-9 || x >= high - 1e-9)
    }

    /// A free x near `start`, looking left (`direction` below 0), right
    /// (above 0) or both ways (0). `start` itself when it is free.
    ///
    /// In the free strip that is found, the lane runs down the middle when
    /// the strip has boxes on both sides, and next to the lane that is
    /// already there otherwise. So one line between two columns is
    /// centered, and several are evenly spaced.
    fn nearest_free(&self, start: f64, direction: f64, rows: &std::ops::Range<usize>) -> f64 {
        let blocked = self.blocked(rows);
        let walk = |step_left: bool| {
            let mut x = start;
            // Each step leaves one blocked stretch, so this ends.
            while let Some(&(low, high, _)) = blocked
                .iter()
                .find(|&&(low, high, _)| x > low + 1e-9 && x < high - 1e-9)
            {
                x = if step_left { low } else { high };
            }
            x
        };
        let edge = if direction < 0.0 {
            walk(true)
        } else if direction > 0.0 {
            walk(false)
        } else {
            let (left, right) = (walk(true), walk(false));
            if start - left <= right - start {
                left
            } else {
                right
            }
        };
        if (edge - start).abs() < 1e-9 {
            return start;
        }
        // The free strip that `edge` is one end of: what ends it on the
        // left and on the right, and whether that is a box.
        let left = blocked
            .iter()
            .filter(|&&(_, high, _)| high <= edge + 1e-9)
            .max_by(|a, b| a.1.total_cmp(&b.1))
            .map(|&(_, high, is_box)| (high, is_box));
        let right = blocked
            .iter()
            .filter(|&&(low, _, _)| low >= edge - 1e-9)
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .map(|&(low, _, is_box)| (low, is_box));
        // Outside all boxes a lane keeps the distance it would have in
        // the middle of a strip between two columns.
        let outside = GAP / 2.0 - LANE;
        match (left, right) {
            (Some((low, true)), Some((high, true))) | (Some((low, false)), Some((high, false))) => {
                (low + high) / 2.0
            }
            (Some((lane, false)), _) | (_, Some((lane, false))) => lane,
            (Some((low, true)), None) => low + outside,
            (None, Some((high, true))) => high - outside,
            (None, None) => edge,
        }
    }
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
    fn boxes_sit_in_columns_and_every_row_is_even_around_the_middle() {
        for (count, links) in [
            (10, session_links()),
            (6, pairs(&[(0, 1), (0, 2), (1, 3), (2, 3), (3, 4)])),
        ] {
            let layout = layered_layout(count, &links);
            let mut rows: BTreeMap<i64, Vec<f64>> = BTreeMap::new();
            for &(x, y) in &layout.positions {
                rows.entry((y * 2.0) as i64).or_default().push(x);
                // Every box is in a column of the grid.
                let column = x / PITCH * 2.0;
                assert!(
                    (column - column.round()).abs() < 1e-9,
                    "x {x} is in a column"
                );
            }
            for (row, mut xs) in rows {
                xs.sort_by(f64::total_cmp);
                // The row is its own mirror picture.
                for (a, b) in xs.iter().zip(xs.iter().rev()) {
                    assert!(
                        (a + b).abs() < 1e-9,
                        "row {row} is even around the middle: {xs:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn a_lane_between_two_columns_is_centered_and_the_next_one_sits_beside_it() {
        // One row with boxes at x = 0 and x = PITCH; lanes pass that row.
        let box_rows = vec![vec![0.0, PITCH]];
        let mut lanes = LaneFinder {
            box_rows: &box_rows,
            taken: Vec::new(),
        };
        let middle = PITCH / 2.0;
        let first = lanes.nearest_free(0.0, 1.0, &(0..1));
        assert!((first - middle).abs() < 1e-9, "{first} is in the middle");
        lanes.taken.push((first, 0..1));
        let second = lanes.nearest_free(0.0, 1.0, &(0..1));
        assert!(
            (second - (middle - LANE)).abs() < 1e-9,
            "{second} is beside the first"
        );
        // Left of the outermost box a lane keeps the same distance.
        let outer = lanes.nearest_free(0.0, -1.0, &(0..1));
        assert!((outer - (-0.5 - GAP / 2.0)).abs() < 1e-9, "{outer}");
        // A free start is kept.
        assert_eq!(lanes.nearest_free(3.0 * PITCH, 0.0, &(0..1)), 3.0 * PITCH);
    }

    #[test]
    fn boxes_with_no_lines_do_not_make_the_picture_wider() {
        // One box that uses six, and twelve boxes with no lines: the view
        // of a file with a few linked functions and many others.
        let links: Vec<(usize, usize, usize)> = (1..7).map(|to| (0, to, 1)).collect();
        let layout = layered_layout(19, &links);
        let width = |nodes: std::ops::Range<usize>| {
            let xs: Vec<f64> = nodes.map(|node| layout.positions[node].0).collect();
            xs.iter().copied().fold(f64::MIN, f64::max)
                - xs.iter().copied().fold(f64::MAX, f64::min)
        };
        assert!(
            width(7..19) <= width(1..7) + 1e-9,
            "the block is not wider than the linked rows"
        );
        // Every box of the block is under the linked boxes.
        let lowest_linked = (0..7)
            .map(|node| layout.positions[node].1)
            .fold(f64::MIN, f64::max);
        assert!((7..19).all(|node| layout.positions[node].1 > lowest_linked));
        assert_eq!(block_columns(12, 6), 4);
        assert_eq!(block_columns(19, 0), 5);
        assert_eq!(block_columns(2, 6), 2);
        assert_eq!(block_columns(10, 1), 3);
    }

    #[test]
    fn rows_share_one_grid() {
        assert_eq!(even_slots(3, 5), vec![1, 2, 3]);
        assert_eq!(even_slots(2, 5), vec![1, 3]);
        assert_eq!(even_slots(4, 5), vec![0, 1, 3, 4]);
        assert_eq!(even_slots(2, 4), vec![1, 2]);
        assert_eq!(column_count(&[vec![0, 1], vec![2]]), 3);
        assert_eq!(column_count(&[vec![0, 1], vec![2, 3, 4, 5]]), 4);
    }

    #[test]
    fn a_long_line_runs_straight_past_the_rows_it_skips() {
        let layout = layered_layout(10, &session_links());
        let mut long = 0;
        for line in &layout.lines {
            if let Some(&(lane, _)) = line.points.first() {
                long += 1;
                assert!(line.points.iter().all(|&(x, _)| x == lane));
            }
        }
        assert!(long > 0, "the session has lines that skip rows");
        // Lines into `mod` from both halves of the picture use a lane on
        // their own side, so the picture stays even.
        let hub = number("mod");
        let lanes: Vec<f64> = layout
            .lines
            .iter()
            .filter(|line| line.from == hub || line.to == hub)
            .filter_map(|line| line.points.first().map(|point| point.0))
            .collect();
        let left = lanes.iter().filter(|&&x| x < 0.0).count();
        let right = lanes.iter().filter(|&&x| x > 0.0).count();
        assert!(
            left > 0 && right > 0,
            "{left} on the left, {right} on the right"
        );
        assert!(
            left.abs_diff(right) <= 1,
            "{left} on the left, {right} on the right"
        );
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
