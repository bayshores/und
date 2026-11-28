//! Decides where each node of a view is drawn.
//!
//! The layout is "layered": a node that uses another node is drawn above
//! it, so arrows mostly point down. The result depends only on the input,
//! so the same project always produces the same picture.

/// Horizontal distance between neighbors in a row.
const DX: f64 = 2.4;
/// Vertical distance between rows.
const DY: f64 = 1.6;

/// `edges` are (from, to) pairs of node numbers in `0..node_count`.
/// Returns one (x, y) per node. `y` grows downward.
pub fn layered_layout(node_count: usize, edges: &[(usize, usize)]) -> Vec<(f64, f64)> {
    if node_count == 0 {
        return Vec::new();
    }

    // Neighbor lists, without duplicates and without self-loops.
    let mut out: Vec<Vec<usize>> = vec![Vec::new(); node_count];
    let mut connected = vec![false; node_count];
    for &(from, to) in edges {
        if from != to && from < node_count && to < node_count {
            out[from].push(to);
            connected[from] = true;
            connected[to] = true;
        }
    }
    for list in &mut out {
        list.sort_unstable();
        list.dedup();
    }

    let (order, forward) = topological_order(&out);

    // rank = length of the longest chain of "uses" arrows leading to a node.
    let mut rank = vec![0usize; node_count];
    for &node in &order {
        for &next in &forward[node] {
            rank[next] = rank[next].max(rank[node] + 1);
        }
    }

    // Group the connected nodes into rows by rank.
    let rank_count = rank.iter().copied().max().unwrap_or(0) + 1;
    let mut rows: Vec<Vec<usize>> = vec![Vec::new(); rank_count];
    for node in 0..node_count {
        if connected[node] {
            rows[rank[node]].push(node);
        }
    }
    rows.retain(|row| !row.is_empty());

    // Neighbors in both directions, for ordering nodes inside a row.
    let mut neighbors: Vec<Vec<usize>> = vec![Vec::new(); node_count];
    for (from, targets) in forward.iter().enumerate() {
        for &to in targets {
            neighbors[from].push(to);
            neighbors[to].push(from);
        }
    }
    reduce_crossings(&mut rows, &neighbors, node_count);

    // Long rows are wrapped so the picture does not become one thin line.
    // Six boxes fit across a normal window at a size where their names can
    // still be read, so rows only grow wider than that for big views.
    let max_per_row = (node_count as f64).sqrt().ceil().max(6.0) as usize;
    let mut positions = vec![(0.0, 0.0); node_count];
    let mut y = 0.0;
    for row in &rows {
        for chunk in row.chunks(max_per_row) {
            place_row(chunk, y, &mut positions);
            y += DY;
        }
    }

    // Nodes with no arrows at all go in a block underneath.
    let isolated: Vec<usize> = (0..node_count).filter(|&n| !connected[n]).collect();
    if !isolated.is_empty() {
        if !rows.is_empty() {
            y += DY * 0.5;
        }
        for chunk in isolated.chunks(max_per_row) {
            place_row(chunk, y, &mut positions);
            y += DY;
        }
    }
    positions
}

/// Put the nodes of one row side by side, centered on x = 0.
fn place_row(row: &[usize], y: f64, positions: &mut [(f64, f64)]) {
    let width = (row.len() as f64 - 1.0) * DX;
    for (i, &node) in row.iter().enumerate() {
        positions[node] = (i as f64 * DX - width / 2.0, y);
    }
}

/// Returns the nodes ordered so that every kept arrow points forward, plus
/// the kept arrows. Arrows that would close a loop are dropped; without
/// that, two files that import each other would have no valid order.
fn topological_order(out: &[Vec<usize>]) -> (Vec<usize>, Vec<Vec<usize>>) {
    #[derive(Clone, Copy, PartialEq)]
    enum State {
        Unseen,
        Open,
        Done,
    }
    let node_count = out.len();
    let mut state = vec![State::Unseen; node_count];
    let mut forward: Vec<Vec<usize>> = vec![Vec::new(); node_count];
    let mut finished: Vec<usize> = Vec::with_capacity(node_count);

    for start in 0..node_count {
        if state[start] != State::Unseen {
            continue;
        }
        // Depth-first search with our own stack: (node, next neighbor to try).
        let mut stack: Vec<(usize, usize)> = vec![(start, 0)];
        state[start] = State::Open;
        while let Some(top) = stack.last_mut() {
            let node = top.0;
            let next_index = top.1;
            top.1 += 1;
            if let Some(&next) = out[node].get(next_index) {
                match state[next] {
                    State::Open => {} // this arrow closes a loop: drop it
                    State::Done => forward[node].push(next),
                    State::Unseen => {
                        forward[node].push(next);
                        state[next] = State::Open;
                        stack.push((next, 0));
                    }
                }
            } else {
                state[node] = State::Done;
                finished.push(node);
                stack.pop();
            }
        }
    }
    finished.reverse();
    (finished, forward)
}

/// Reorder the nodes inside each row so that connected nodes sit near each
/// other, which reduces crossing arrows. Each node moves toward the average
/// position of its neighbors in the rows already placed.
fn reduce_crossings(rows: &mut [Vec<usize>], neighbors: &[Vec<usize>], node_count: usize) {
    // A node's position inside its row, scaled to 0..1.
    let mut slot = vec![0.5f64; node_count];
    let update_slots = |row: &[usize], slot: &mut [f64]| {
        for (i, &node) in row.iter().enumerate() {
            slot[node] = (i as f64 + 0.5) / row.len() as f64;
        }
    };
    let mut row_of = vec![usize::MAX; node_count];
    for (row_index, row) in rows.iter().enumerate() {
        for &node in row {
            row_of[node] = row_index;
        }
        update_slots(row, &mut slot);
    }

    for sweep in 0..4 {
        let downward = sweep % 2 == 0;
        let row_indices: Vec<usize> = if downward {
            (0..rows.len()).collect()
        } else {
            (0..rows.len()).rev().collect()
        };
        for row_index in row_indices {
            let mut keyed: Vec<(f64, usize)> = rows[row_index]
                .iter()
                .map(|&node| {
                    let relevant: Vec<f64> = neighbors[node]
                        .iter()
                        .filter(|&&other| {
                            if downward {
                                row_of[other] < row_index
                            } else {
                                row_of[other] > row_index
                            }
                        })
                        .map(|&other| slot[other])
                        .collect();
                    let key = if relevant.is_empty() {
                        slot[node]
                    } else {
                        relevant.iter().sum::<f64>() / relevant.len() as f64
                    };
                    (key, node)
                })
                .collect();
            // Ties keep their node number order, so the result is stable.
            keyed.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
            rows[row_index] = keyed.into_iter().map(|(_, node)| node).collect();
            update_slots(&rows[row_index], &mut slot);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn users_are_drawn_above_what_they_use() {
        // 0 uses 1, 1 uses 2.
        let positions = layered_layout(3, &[(0, 1), (1, 2)]);
        assert!(positions[0].1 < positions[1].1);
        assert!(positions[1].1 < positions[2].1);
    }

    #[test]
    fn loops_do_not_hang_and_every_node_gets_a_place() {
        let positions = layered_layout(4, &[(0, 1), (1, 0), (1, 2), (2, 2)]);
        assert_eq!(positions.len(), 4);
        // Node 3 has no arrows, so it sits below the connected ones.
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
        let edges = [(0, 3), (1, 3), (2, 4), (3, 5), (4, 5), (0, 4)];
        assert_eq!(layered_layout(6, &edges), layered_layout(6, &edges));
    }

    #[test]
    fn wide_rows_are_wrapped() {
        // 40 nodes that all use node 40.
        let edges: Vec<(usize, usize)> = (0..40).map(|n| (n, 40)).collect();
        let positions = layered_layout(41, &edges);
        let top_row = positions[..40].iter().filter(|p| p.1 == 0.0).count();
        assert!(top_row < 40, "the 40 nodes are split over several rows");
    }
}
