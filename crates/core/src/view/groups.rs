//! Splits a view with too many files into groups of files that use each
//! other, so a view never holds more boxes than a person can read.
//!
//! Two files that use each other a lot go into one group first. A file
//! that many others use (a "hub") joins a group last, so it usually keeps
//! a box of its own. Only the files of the view and the links between
//! them count, so a change elsewhere in the project never moves a file
//! from one group to another.

use std::collections::{BTreeMap, BTreeSet};

/// A view with more boxes than this gets its files grouped.
pub(super) const GROUP_LIMIT: usize = 20;

/// Grouping stops once the view has this many boxes or fewer.
const GROUP_TARGET: usize = 12;

/// No group holds more files than this, so each one can be read when
/// opened.
const GROUP_MOST: usize = 20;

/// One group of files, before it gets its words.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct FileGroup {
    /// The file the group is named after: the one with the most links to
    /// the others.
    pub anchor: usize,
    /// The files of the group, the most linked first.
    pub members: Vec<usize>,
    /// `true` for the group of the files left on their own: with no links
    /// in this view, or only to groups that were full.
    pub loose: bool,
}

/// Puts `files` (sorted by path) into groups when the view would have more
/// than `GROUP_LIMIT` boxes. `others` is the number of other boxes of the
/// view (folders). `uses` gives, for each file, the files it uses, and
/// `users` how much the whole project uses each file. Returns the groups;
/// files in none of them keep a box of their own. Empty when grouping
/// would not help. A file for which `door` is true (like `lib.rs`, which
/// lists every module) is a front door: its links say nothing about which
/// files belong together, so they are not counted, and it never names a
/// group unless it is all there is.
pub(super) fn group_files(
    files: &[usize],
    others: usize,
    uses: &BTreeMap<usize, BTreeSet<usize>>,
    users: &[usize],
    door: &dyn Fn(usize) -> bool,
) -> Vec<FileGroup> {
    let count = files.len();
    if others + count <= GROUP_LIMIT || count < 2 {
        return Vec::new();
    }
    let position: BTreeMap<usize, usize> = files.iter().enumerate().map(|(i, &f)| (f, i)).collect();

    // Link weight between two files: 1 when one uses the other, 2 when
    // both use each other.
    let mut adjacent: Vec<BTreeMap<usize, u64>> = vec![BTreeMap::new(); count];
    for (i, &file) in files.iter().enumerate() {
        if door(file) {
            continue;
        }
        for used in uses.get(&file).into_iter().flatten() {
            if let Some(&j) = position.get(used) {
                if i != j && !door(*used) {
                    *adjacent[i].entry(j).or_insert(0) += 1;
                    *adjacent[j].entry(i).or_insert(0) += 1;
                }
            }
        }
    }
    let degree: Vec<u64> = adjacent.iter().map(|links| links.values().sum()).collect();
    // The links between single files, kept for naming the groups.
    let first_links = adjacent.clone();

    // Every group is known by its first file, which keeps that number.
    let mut members: Vec<Vec<usize>> = (0..count).map(|i| vec![i]).collect();
    let mut volume: Vec<u64> = degree.clone();
    let mut alive = vec![true; count];
    let mut boxes = others + count;

    while boxes > GROUP_TARGET {
        // The pair whose link is strongest for the size of their links:
        // weight / (volume a * volume b). Compared without division, so
        // the result is exact. Of equal pairs, the first by file order.
        let mut best: Option<(usize, usize, u64, u128)> = None;
        for a in 0..count {
            if !alive[a] {
                continue;
            }
            for (&b, &weight) in &adjacent[a] {
                if b < a || members[a].len() + members[b].len() > GROUP_MOST {
                    continue;
                }
                let size = u128::from(volume[a]) * u128::from(volume[b]);
                let better = match best {
                    None => true,
                    Some((_, _, best_weight, best_size)) => {
                        u128::from(weight) * best_size > u128::from(best_weight) * size
                    }
                };
                if better {
                    best = Some((a, b, weight, size));
                }
            }
        }
        let Some((a, b, _, _)) = best else { break };

        // Merge b into a.
        let moved = std::mem::take(&mut members[b]);
        members[a].extend(moved);
        volume[a] += volume[b];
        alive[b] = false;
        let links = std::mem::take(&mut adjacent[b]);
        for (other, weight) in links {
            adjacent[other].remove(&b);
            if other != a {
                *adjacent[a].entry(other).or_insert(0) += weight;
                *adjacent[other].entry(a).or_insert(0) += weight;
            }
        }
        adjacent[a].remove(&a);
        boxes -= 1;
    }

    let mut groups: Vec<Vec<usize>> = (0..count)
        .filter(|&i| alive[i] && members[i].len() > 1)
        .map(|i| members[i].clone())
        .collect();
    if groups.len() < 2 {
        return Vec::new();
    }
    // Still too many boxes: the files left on their own, with no links
    // here or only to groups that are full, share one box.
    let mut loose_files: Vec<usize> = Vec::new();
    if boxes > GROUP_LIMIT {
        loose_files = (0..count)
            .filter(|&i| alive[i] && members[i].len() == 1)
            .collect();
        if loose_files.len() < 2 {
            loose_files.clear();
        }
    }

    // Most links to the other members first; then the file the project
    // uses most. Front doors last.
    let order = |list: &mut Vec<usize>| {
        let inside: BTreeSet<usize> = list.iter().copied().collect();
        let links = |i: usize| -> u64 {
            first_links[i]
                .iter()
                .filter(|(j, _)| inside.contains(j))
                .map(|(_, weight)| weight)
                .sum()
        };
        list.sort_by_cached_key(|&i| {
            (
                door(files[i]),
                std::cmp::Reverse(links(i)),
                std::cmp::Reverse(users[files[i]]),
                i,
            )
        });
    };
    let mut result: Vec<FileGroup> = groups
        .iter_mut()
        .map(|list| {
            order(list);
            FileGroup {
                anchor: files[list[0]],
                members: list.iter().map(|&i| files[i]).collect(),
                loose: false,
            }
        })
        .collect();
    // In parts of at most `GROUP_MOST` files, by name, so each one can
    // be read when opened.
    if !loose_files.is_empty() {
        let parts = loose_files.len().div_ceil(GROUP_MOST);
        let size = loose_files.len().div_ceil(parts);
        for part in loose_files.chunks(size) {
            result.push(FileGroup {
                anchor: files[part[0]],
                members: part.iter().map(|&i| files[i]).collect(),
                loose: true,
            });
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Links among 40 files: two tight sets and many files with no links.
    fn two_sets() -> BTreeMap<usize, BTreeSet<usize>> {
        let mut uses: BTreeMap<usize, BTreeSet<usize>> = BTreeMap::new();
        // Files 0..12 all use file 0; files 12..18 use each other in a ring.
        for file in 1..12 {
            uses.entry(file).or_default().insert(0);
            uses.entry(file).or_default().insert(file % 11 + 1);
        }
        for file in 12..18 {
            uses.entry(file).or_default().insert(12 + (file - 11) % 6);
        }
        uses
    }

    #[test]
    fn a_small_view_is_not_grouped() {
        let files: Vec<usize> = (0..15).collect();
        assert!(group_files(&files, 3, &two_sets(), &[0; 40], &|_| false).is_empty());
    }

    #[test]
    fn files_that_use_each_other_share_a_group() {
        let files: Vec<usize> = (0..40).collect();
        let groups = group_files(&files, 0, &two_sets(), &[0; 40], &|_| false);
        let of = |file: usize| {
            groups
                .iter()
                .position(|group| group.members.contains(&file))
        };
        assert_eq!(of(13), of(14), "the ring is one group");
        assert_ne!(of(1), of(13), "the two sets stay apart");
        // Files with no links draw no lines, so only linked groups are capped.
        assert!(groups
            .iter()
            .filter(|group| !group.loose)
            .all(|group| group.members.len() <= GROUP_MOST));
        // The 22 files with no links share two boxes of at most 20.
        let loose: Vec<usize> = groups
            .iter()
            .filter(|group| group.loose)
            .map(|group| group.members.len())
            .collect();
        assert_eq!(loose, vec![11, 11]);
        // The most used file names its group.
        assert!(groups.iter().any(|group| group.anchor == 0));
    }

    #[test]
    fn grouping_does_not_change_with_files_elsewhere() {
        let uses = two_sets();
        let files: Vec<usize> = (0..40).collect();
        let before = group_files(&files, 0, &uses, &[0; 50], &|_| false);
        // A file with no links added at the end leaves the other groups as they were.
        let more: Vec<usize> = (0..41).collect();
        let after = group_files(&more, 0, &uses, &[0; 50], &|_| false);
        let linked = |groups: &[FileGroup]| {
            groups
                .iter()
                .filter(|group| !group.loose)
                .cloned()
                .collect::<Vec<_>>()
        };
        assert_eq!(linked(&before), linked(&after));
    }
}
