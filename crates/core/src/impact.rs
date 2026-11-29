//! Change impact: which files differ from a commit, and what else in the
//! project uses the parts that changed.
//!
//! git tells us which lines changed. The graph tells us which functions
//! those lines belong to and who uses them. No AI is involved.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::Path;
use std::process::Command;

use anyhow::{bail, Result};
use serde::Serialize;

use crate::lang::is_test_path;
use crate::model::{EdgeKind, NodeKind};
use crate::view::GraphIndex;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ChangeStatus {
    Added,
    Modified,
    Deleted,
    Renamed,
}

/// One file that differs from the commit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    /// Path relative to the project folder.
    pub path: String,
    pub status: ChangeStatus,
    /// The changed lines of the file as it is now, as (first, last) pairs.
    /// `None` means the whole file, as for a new file.
    pub lines: Option<Vec<(u32, u32)>>,
}

/// A function or class, named for people.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub struct Symbol {
    pub id: String,
    /// `Store.save` for the id `src/store.rs#Store.save`.
    pub name: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct ChangedFile {
    pub path: String,
    pub status: ChangeStatus,
    pub layer: Option<String>,
    /// `false` for a deleted file and for files the map leaves out.
    pub in_map: bool,
    /// The functions and classes whose lines changed.
    pub symbols: Vec<Symbol>,
    /// `true` when lines outside every function and class changed too
    /// (imports, constants), or when the file is new.
    pub whole_file: bool,
}

/// A file that did not change but uses something that did.
#[derive(Debug, Clone, Serialize)]
pub struct AffectedFile {
    pub path: String,
    pub layer: Option<String>,
    /// Its functions and classes that use changed code.
    pub symbols: Vec<Symbol>,
    /// The changed functions and classes it uses.
    pub uses: Vec<Symbol>,
    /// The changed files it imports. Listed only for changes that can
    /// reach an importer without a call: see `Impact::affected`.
    pub imports: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Impact {
    pub since: String,
    pub changed: Vec<ChangedFile>,
    /// Files that call, extend or implement a changed function or class.
    /// A file that only imports a changed file is listed too, unless the
    /// change stayed inside functions it does not call.
    pub affected: Vec<AffectedFile>,
    /// Test files that cover the changed files or use the changed code.
    pub tests: Vec<String>,
}

/// Run git in the project folder and return what it printed.
fn git(root: &Path, args: &[&str]) -> Result<String> {
    // `core.fsmonitor` in a repository's settings can name a program for
    // git to start. A project somebody else made must not get to do that.
    let output = match Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["-c", "core.fsmonitor=false"])
        .args(args)
        .output()
    {
        Ok(output) => output,
        Err(error) => bail!("could not run git ({error}). Is git installed?"),
    };
    if !output.status.success() {
        bail!("{}", String::from_utf8_lossy(&output.stderr).trim());
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

/// The id of the commit the project folder is on, if it is in git.
pub fn head_commit(root: &Path) -> Option<String> {
    git(root, &["rev-parse", "--verify", "--quiet", "HEAD"])
        .ok()
        .map(|id| id.trim().to_string())
}

/// A commit name is handed to git as an argument. Refuse anything that
/// git could read as an option or as something other than a commit.
fn check_commit_name(since: &str) -> Result<()> {
    let allowed = |c: char| c.is_ascii_alphanumeric() || "._/~^@{}-".contains(c);
    if since.is_empty()
        || since.len() > 200
        || since.starts_with('-')
        || !since.chars().all(allowed)
    {
        bail!("`{since}` is not a commit name. Examples: HEAD, HEAD~1, main, a1b2c3d");
    }
    Ok(())
}

/// The files that differ between the commit `since` and the project
/// folder as it is now. Files that are new and not yet added to git count.
pub fn changes_since(root: &Path, since: &str) -> Result<Vec<Change>> {
    check_commit_name(since)?;
    if git(root, &["rev-parse", "--is-inside-work-tree"]).is_err() {
        bail!(
            "{} is not a git project, so there is no earlier version to compare with. To start using git, run `git init` in that folder and make a first commit",
            root.display()
        );
    }
    if git(root, &["rev-parse", "--verify", "--quiet", "HEAD"]).is_err() {
        bail!("this project has no commits yet. Make a first commit, then changes after it can be shown");
    }
    if git(
        root,
        &[
            "rev-parse",
            "--verify",
            "--quiet",
            &format!("{since}^{{commit}}"),
        ],
    )
    .is_err()
    {
        bail!("git knows no commit called `{since}`. Examples: HEAD, HEAD~1, main, a1b2c3d");
    }

    let names = git(
        root,
        &[
            "diff",
            "--name-status",
            "-z",
            "-M",
            "--relative",
            "--no-ext-diff",
            since,
            "--",
        ],
    )?;
    let patch = git(
        root,
        &[
            "-c",
            "core.quotePath=false",
            "diff",
            "--no-color",
            "--unified=0",
            "-M",
            "--relative",
            "--no-ext-diff",
            "--no-textconv",
            since,
            "--",
        ],
    )?;
    let untracked = git(root, &["ls-files", "--others", "--exclude-standard", "-z"])?;

    let mut lines = parse_patch(&patch);
    let mut changes = parse_name_status(&names);
    for change in &mut changes {
        // A changed file without readable line numbers (a file that is not
        // text, a moved file) counts as changed everywhere.
        change.lines = match change.status {
            ChangeStatus::Added | ChangeStatus::Deleted => None,
            ChangeStatus::Modified | ChangeStatus::Renamed => lines.remove(&change.path),
        };
    }
    // Our own data folder is not part of the project.
    let ours = format!("{}/", crate::store::DATA_DIR);
    changes.retain(|change| !change.path.starts_with(&ours));
    for path in untracked
        .split('\0')
        .filter(|path| !path.is_empty() && !path.starts_with(&ours))
    {
        changes.push(Change {
            path: path.to_string(),
            status: ChangeStatus::Added,
            lines: None,
        });
    }
    changes.sort_by(|a, b| a.path.cmp(&b.path));
    changes.dedup_by(|b, a| a.path == b.path);
    Ok(changes)
}

/// Reads `git diff --name-status -z`: `M\0path\0`, and for a renamed
/// file `R100\0old path\0new path\0`.
fn parse_name_status(text: &str) -> Vec<Change> {
    let mut changes = Vec::new();
    let mut parts = text.split('\0');
    while let Some(status) = parts.next() {
        let status = match status.chars().next() {
            Some('A' | 'C') => ChangeStatus::Added,
            Some('D') => ChangeStatus::Deleted,
            Some('R') => ChangeStatus::Renamed,
            Some(_) => ChangeStatus::Modified,
            None => continue,
        };
        // A renamed file lists its old path first.
        if status == ChangeStatus::Renamed {
            parts.next();
        }
        let Some(path) = parts.next() else { break };
        changes.push(Change {
            path: path.to_string(),
            status,
            lines: None,
        });
    }
    changes
}

/// Reads the changed line ranges out of `git diff --unified=0`.
/// Returns path -> ranges in the new version of the file.
fn parse_patch(patch: &str) -> BTreeMap<String, Vec<(u32, u32)>> {
    let mut ranges: BTreeMap<String, Vec<(u32, u32)>> = BTreeMap::new();
    let mut path: Option<String> = None;
    // Lines of the current hunk still to skip. Their text is file content
    // and can look like anything, also like a header.
    let mut content_left = 0u32;
    for line in patch.lines() {
        if content_left > 0 {
            if !line.starts_with('\\') {
                content_left -= 1;
            }
            continue;
        }
        if let Some(new_path) = line.strip_prefix("+++ ") {
            let new_path = new_path.trim_end_matches('\t');
            path = new_path.strip_prefix("b/").map(str::to_string);
        } else if line.starts_with("diff --git ") {
            path = None;
        } else if let Some(hunk) = line.strip_prefix("@@ ") {
            // `-12,3 +14,2 @@ ...`
            let mut numbers = hunk.split(' ');
            let old = numbers
                .next()
                .and_then(|part| part.strip_prefix('-'))
                .map(start_and_count);
            let new = numbers
                .next()
                .and_then(|part| part.strip_prefix('+'))
                .map(start_and_count);
            let (Some((_, old_count)), Some((start, count))) = (old, new) else {
                continue;
            };
            content_left = old_count + count;
            let range = if count == 0 {
                // Lines were only removed, between `start` and the next line.
                (start.max(1), start + 1)
            } else {
                (start, start + count - 1)
            };
            if let Some(path) = &path {
                ranges.entry(path.clone()).or_default().push(range);
            }
        }
    }
    ranges
}

/// `14,2` gives (14, 2). `14` gives (14, 1).
fn start_and_count(text: &str) -> (u32, u32) {
    let (start, count) = text.split_once(',').unwrap_or((text, "1"));
    (start.parse().unwrap_or(0), count.parse().unwrap_or(1))
}

fn symbol_name(id: &str) -> String {
    id.rsplit_once('#')
        .map(|(_, name)| name)
        .unwrap_or(id)
        .to_string()
}

impl GraphIndex {
    fn symbol(&self, node: usize) -> Symbol {
        let id = &self.nodes[node].id;
        Symbol {
            id: id.clone(),
            name: symbol_name(id),
        }
    }

    /// Every function and class inside a file, however deeply nested.
    fn symbols_in(&self, file: usize) -> Vec<usize> {
        let mut found = Vec::new();
        let mut todo = self.children[file].clone();
        while let Some(node) = todo.pop() {
            found.push(node);
            todo.extend(self.children[node].iter().copied());
        }
        found
    }

    /// The functions and classes that the line ranges touch (the
    /// innermost ones), and whether any range lies outside all of them.
    fn touched_symbols(&self, file: usize, ranges: &[(u32, u32)]) -> (Vec<usize>, bool) {
        let spans: Vec<(usize, u32, u32)> = self
            .symbols_in(file)
            .into_iter()
            .filter_map(|node| {
                Some((
                    node,
                    self.nodes[node].start_line?,
                    self.nodes[node].end_line?,
                ))
            })
            .collect();
        let mut touched: BTreeSet<usize> = BTreeSet::new();
        let mut outside = false;
        for &(first, last) in ranges {
            let hit: Vec<&(usize, u32, u32)> = spans
                .iter()
                .filter(|(_, start, end)| *start <= last && first <= *end)
                .collect();
            outside |= hit.is_empty();
            for (node, start, end) in &hit {
                // Skip a class when the change is inside one of its methods.
                let has_inner = hit.iter().any(|(other, other_start, other_end)| {
                    other != node
                        && start <= other_start
                        && other_end <= end
                        && (other_end - other_start) < (end - start)
                });
                if !has_inner {
                    touched.insert(*node);
                }
            }
        }
        (touched.into_iter().collect(), outside)
    }

    /// What the given changes touch, and what else uses it.
    pub fn impact(&self, since: &str, changes: &[Change]) -> Impact {
        let mut changed: Vec<ChangedFile> = Vec::new();
        let mut changed_files: HashSet<usize> = HashSet::new();
        let mut changed_symbols: HashSet<usize> = HashSet::new();
        // Changed files whose change is not only inside functions: new
        // files, changed imports or constants, changed classes and types.
        // Such a change can matter to every file that imports the file.
        let mut open_changes: HashSet<usize> = HashSet::new();

        for change in changes {
            let file = self
                .by_id
                .get(&change.path)
                .copied()
                .filter(|&index| self.file_of[index] == Some(index));
            let (symbols, whole_file) = match (file, &change.lines) {
                (Some(file), Some(ranges)) => self.touched_symbols(file, ranges),
                (Some(file), None) => (self.symbols_in(file), true),
                (None, _) => (Vec::new(), true),
            };
            if let Some(file) = file {
                changed_files.insert(file);
                if whole_file
                    || symbols
                        .iter()
                        .any(|&node| self.nodes[node].kind != NodeKind::Function)
                {
                    open_changes.insert(file);
                }
            }
            changed_symbols.extend(symbols.iter().copied());
            let mut symbols: Vec<Symbol> =
                symbols.into_iter().map(|node| self.symbol(node)).collect();
            symbols.sort();
            changed.push(ChangedFile {
                path: change.path.clone(),
                status: change.status,
                layer: file
                    .and_then(|file| self.layer_of(file))
                    .map(|layer| layer.id.clone()),
                in_map: file.is_some(),
                symbols,
                whole_file,
            });
        }

        /// What one unchanged file uses of the changed code.
        #[derive(Default)]
        struct Uses {
            symbols: BTreeSet<usize>,
            uses: BTreeSet<usize>,
            imports: BTreeSet<usize>,
        }
        let mut affected: BTreeMap<usize, Uses> = BTreeMap::new();
        let mut tests: BTreeSet<String> = BTreeSet::new();

        for (edge, &(src, dst)) in self.edges.iter().zip(&self.edge_ends) {
            if edge.kind == EdgeKind::TestedBy {
                if changed_files.contains(&src) {
                    tests.insert(self.nodes[dst].id.clone());
                }
                continue;
            }
            let Some(src_file) = self.file_of[src] else {
                continue;
            };
            if changed_files.contains(&src_file) {
                continue;
            }
            if changed_symbols.contains(&dst) {
                let entry = affected.entry(src_file).or_default();
                entry.uses.insert(dst);
                if src != src_file {
                    entry.symbols.insert(src);
                }
            } else if edge.kind == EdgeKind::Imports && open_changes.contains(&dst) {
                affected.entry(src_file).or_default().imports.insert(dst);
            }
        }

        let symbols_of = |nodes: &BTreeSet<usize>| {
            let mut symbols: Vec<Symbol> = nodes.iter().map(|&node| self.symbol(node)).collect();
            symbols.sort();
            symbols
        };
        let mut affected: Vec<AffectedFile> = affected
            .into_iter()
            .map(|(file, uses)| AffectedFile {
                path: self.nodes[file].id.clone(),
                layer: self.layer_of(file).map(|layer| layer.id.clone()),
                symbols: symbols_of(&uses.symbols),
                uses: symbols_of(&uses.uses),
                imports: uses
                    .imports
                    .iter()
                    .map(|&node| self.nodes[node].id.clone())
                    .collect(),
            })
            .collect();
        // Files that use changed code come before files that only import
        // a changed file.
        affected.sort_by(|a, b| (a.uses.is_empty(), &a.path).cmp(&(b.uses.is_empty(), &b.path)));

        for file in changed
            .iter()
            .filter(|file| file.in_map && file.status != ChangeStatus::Deleted)
        {
            let is_code = self
                .by_id
                .get(&file.path)
                .is_some_and(|&index| self.nodes[index].kind == NodeKind::File);
            if is_code && is_test_path(&file.path) {
                tests.insert(file.path.clone());
            }
        }
        tests.extend(
            affected
                .iter()
                .filter(|file| is_test_path(&file.path))
                .map(|file| file.path.clone()),
        );

        Impact {
            since: since.to_string(),
            changed,
            affected,
            tests: tests.into_iter().collect(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_changed_line_ranges() {
        let patch = "diff --git a/src/a.rs b/src/a.rs\nindex 1..2 100644\n--- a/src/a.rs\n+++ b/src/a.rs\n@@ -3 +3,2 @@ fn a() {\n-old\n+new\n++++ b/not/a/header\n@@ -10,2 +10,0 @@\n-gone\n-gone too\ndiff --git a/my file.txt b/my file.txt\n--- a/my file.txt\t\n+++ b/my file.txt\t\n@@ -0,0 +1 @@\n+hello\n\\ No newline at end of file\n";
        let ranges = parse_patch(patch);
        assert_eq!(ranges["src/a.rs"], vec![(3, 4), (10, 11)]);
        assert_eq!(ranges["my file.txt"], vec![(1, 1)]);
        assert_eq!(ranges.len(), 2);
    }

    #[test]
    fn reads_file_statuses() {
        let changes =
            parse_name_status("M\0src/a.rs\0A\0new.rs\0D\0old.rs\0R087\0was.rs\0now.rs\0");
        let seen: Vec<(&str, ChangeStatus)> = changes
            .iter()
            .map(|c| (c.path.as_str(), c.status))
            .collect();
        assert_eq!(
            seen,
            vec![
                ("src/a.rs", ChangeStatus::Modified),
                ("new.rs", ChangeStatus::Added),
                ("old.rs", ChangeStatus::Deleted),
                ("now.rs", ChangeStatus::Renamed),
            ]
        );
    }

    #[test]
    fn refuses_names_that_are_not_commits() {
        assert!(check_commit_name("HEAD~1").is_ok());
        assert!(check_commit_name("feature/login").is_ok());
        assert!(check_commit_name("v1.2.0").is_ok());
        assert!(check_commit_name("--output=/tmp/x").is_err());
        assert!(check_commit_name("HEAD; rm -rf x").is_err());
        assert!(check_commit_name("").is_err());
    }
}
