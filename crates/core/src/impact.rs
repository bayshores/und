//! Change impact: which files differ from a commit, and what else in the
//! project uses the parts that changed.
//!
//! git tells us which lines changed. The graph tells us which functions
//! those lines belong to and who uses them. No AI is involved.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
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

/// Kind of one line inside a unified diff hunk.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum DiffLineKind {
    Context,
    Added,
    Deleted,
}

/// One line inside a unified diff hunk, with 1-based line numbers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DiffLine {
    pub kind: DiffLineKind,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub old_line: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub new_line: Option<u32>,
    pub text: String,
}

/// One contiguous changed section parsed from `git diff -U2`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DiffHunk {
    pub old_start: u32,
    pub old_count: u32,
    pub new_start: u32,
    pub new_count: u32,
    pub header: String,
    pub lines: Vec<DiffLine>,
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
    pub added_lines: u32,
    pub deleted_lines: u32,
    pub diff_hunks: Vec<DiffHunk>,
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
    pub added_lines: u32,
    pub deleted_lines: u32,
    pub diff_hunks: Vec<DiffHunk>,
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

/// Words in the message `changes_since` gives for a folder that is not
/// in git. The desktop app finds this case by them and shows its own
/// words for it.
pub const NOT_A_GIT_PROJECT: &str = "is not a git project";

/// The start of the message `changes_since` gives for a git project
/// without a commit. The desktop app finds this case by it.
pub const NO_COMMITS_YET: &str = "this project has no commits yet";

/// The start of the message for a computer without git.
pub const GIT_DID_NOT_RUN: &str = "could not run git";

/// The end of the messages for a commit name that is wrong.
pub const COMMIT_EXAMPLES: &str = "Examples: HEAD, HEAD~1, main, a1b2c3d";

/// Words of the message for a commit name git would read as an option.
pub const NOT_A_COMMIT_NAME: &str = "is not a commit name";

/// The start of the message for a commit name git does not know.
pub const NO_COMMIT_CALLED: &str = "git knows no commit called";

/// Run git in the project folder and return what it printed.
pub(crate) fn git(root: &Path, args: &[&str]) -> Result<String> {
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
        Err(error) => bail!("{GIT_DID_NOT_RUN} ({error}). Is git installed?"),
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
        bail!(
            "`{}` {NOT_A_COMMIT_NAME}. {COMMIT_EXAMPLES}",
            crate::manifest::shorten(since, 80)
        );
    }
    Ok(())
}

/// The files that differ between the commit `since` and the project
/// folder as it is now. Files that are new and not yet added to git count.
pub fn changes_since(root: &Path, since: &str) -> Result<Vec<Change>> {
    check_commit_name(since)?;
    if git(root, &["rev-parse", "--is-inside-work-tree"]).is_err() {
        bail!(
            "{} {NOT_A_GIT_PROJECT}, so there is no earlier version to compare with. To start using git, run `git init` in that folder and make a first commit",
            root.display()
        );
    }
    if git(root, &["rev-parse", "--verify", "--quiet", "HEAD"]).is_err() {
        bail!("{NO_COMMITS_YET}. Make a first commit, then changes after it can be shown");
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
        // A shallow clone holds only its latest commits.
        if git(root, &["rev-parse", "--is-shallow-repository"])
            .is_ok_and(|said| said.trim() == "true")
        {
            bail!(
                "{NO_COMMIT_CALLED} `{since}`. This copy of the project holds only its latest commits (a shallow clone). Run `git fetch --unshallow` to get the older ones"
            );
        }
        bail!("{NO_COMMIT_CALLED} `{since}`. {COMMIT_EXAMPLES}");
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
            "--unified=2",
            "-M",
            "--relative",
            "--no-ext-diff",
            "--no-textconv",
            since,
            "--",
        ],
    )?;
    let untracked = git(root, &["ls-files", "--others", "--exclude-standard", "-z"])?;

    let mut parsed = parse_patch_details(&patch);
    let mut changes = parse_name_status(&names);
    for change in &mut changes {
        let detail = parsed.remove(&change.path);
        // A changed file without readable line numbers (a file that is not
        // text, a moved file) counts as changed everywhere.
        if let Some(detail) = detail {
            change.added_lines = detail.added_lines;
            change.deleted_lines = detail.deleted_lines;
            change.diff_hunks = detail.diff_hunks;
            change.lines = match change.status {
                ChangeStatus::Added | ChangeStatus::Deleted => None,
                ChangeStatus::Modified | ChangeStatus::Renamed => {
                    (!detail.ranges.is_empty()).then_some(detail.ranges)
                }
            };
        } else {
            change.lines = None;
        }
    }
    // Our own data folder is not part of the project.
    let ours = format!("{}/", crate::store::DATA_DIR);
    changes.retain(|change| !change.path.starts_with(&ours));
    let mut cache_dirs: HashMap<String, bool> = HashMap::new();
    for path in untracked.split('\0').filter(|path| {
        !path.is_empty()
            && !path.starts_with(&ours)
            && !is_in_cache_dir(root, path, &mut cache_dirs)
    }) {
        let (added_lines, diff_hunks) = untracked_diff(root, path);
        changes.push(Change {
            path: path.to_string(),
            status: ChangeStatus::Added,
            lines: None,
            added_lines,
            deleted_lines: 0,
            diff_hunks,
        });
    }
    changes.sort_by(|a, b| a.path.cmp(&b.path));
    changes.dedup_by(|b, a| a.path == b.path);
    Ok(changes)
}

/// Only the paths of the files that differ from the last commit, new
/// files included. Empty without git or before the first commit.
///
/// `changes_since` also reads every changed line, with six runs of git.
/// This needs two, for a caller that runs on every prompt of an agent.
pub fn changed_paths(root: &Path) -> Vec<String> {
    let Ok(names) = git(
        root,
        &[
            "diff",
            "--name-status",
            "-z",
            "-M",
            "--relative",
            "--no-ext-diff",
            "HEAD",
            "--",
        ],
    ) else {
        return Vec::new();
    };
    let mut paths: Vec<String> = parse_name_status(&names)
        .into_iter()
        .map(|change| change.path)
        .collect();
    if let Ok(untracked) = git(root, &["ls-files", "--others", "--exclude-standard", "-z"]) {
        let mut cache_dirs: HashMap<String, bool> = HashMap::new();
        paths.extend(
            untracked
                .split('\0')
                .filter(|path| !path.is_empty() && !is_in_cache_dir(root, path, &mut cache_dirs))
                .map(str::to_string),
        );
    }
    // Our own data folder is not part of the project.
    let ours = format!("{}/", crate::store::DATA_DIR);
    paths.retain(|path| !path.is_empty() && !path.starts_with(&ours));
    paths.sort();
    paths.dedup();
    paths
}

/// True when any ancestor directory of `rel_path` under `root` is a cache or
/// custom Cargo build directory (`CACHEDIR.TAG` or `target-*` with Cargo
/// artifacts). Memoized per folder prefix so large build trees cost O(1)
/// filesystem checks.
fn is_in_cache_dir(root: &Path, rel_path: &str, cache: &mut HashMap<String, bool>) -> bool {
    let mut prefix = String::new();
    let mut parts = rel_path.split('/').peekable();
    while let Some(part) = parts.next() {
        // Only check directories (skip the file name itself).
        if parts.peek().is_none() {
            break;
        }
        if !prefix.is_empty() {
            prefix.push('/');
        }
        prefix.push_str(part);
        let is_cache = *cache
            .entry(prefix.clone())
            .or_insert_with(|| crate::walk::is_cache_or_build_dir(&root.join(&prefix)));
        if is_cache {
            return true;
        }
    }
    false
}

/// Build an added-file hunk preview for an untracked text file.
fn untracked_diff(root: &Path, path: &str) -> (u32, Vec<DiffHunk>) {
    const PREVIEW_LIMIT: usize = 200;
    let Ok(bytes) = std::fs::read(root.join(path)) else {
        return (0, Vec::new());
    };
    let Ok(text) = std::str::from_utf8(&bytes) else {
        return (0, Vec::new());
    };
    let total = if text.is_empty() {
        0
    } else {
        text.lines().count() as u32
    };
    if total == 0 {
        return (0, Vec::new());
    }
    let lines: Vec<DiffLine> = text
        .lines()
        .take(PREVIEW_LIMIT)
        .enumerate()
        .map(|(i, line)| DiffLine {
            kind: DiffLineKind::Added,
            old_line: None,
            new_line: Some(i as u32 + 1),
            text: line.to_string(),
        })
        .collect();
    let hunk = DiffHunk {
        old_start: 0,
        old_count: 0,
        new_start: 1,
        new_count: total,
        header: "new file".to_string(),
        lines,
    };
    (total, vec![hunk])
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
            added_lines: 0,
            deleted_lines: 0,
            diff_hunks: Vec::new(),
        });
    }
    changes
}

#[derive(Default)]
struct FilePatch {
    ranges: Vec<(u32, u32)>,
    added_lines: u32,
    deleted_lines: u32,
    diff_hunks: Vec<DiffHunk>,
}

/// Reads the changed line ranges, line counts, and structured diff hunks out
/// of a unified diff (`git diff --unified=2` or `--unified=0`).
fn parse_patch_details(patch: &str) -> BTreeMap<String, FilePatch> {
    let mut files: BTreeMap<String, FilePatch> = BTreeMap::new();
    let mut path: Option<String> = None;
    let mut cur_old_path: Option<String> = None;

    struct ActiveHunk {
        old_left: u32,
        new_left: u32,
        old_cur: u32,
        new_cur: u32,
        hunk: DiffHunk,
        block_added: Option<(u32, u32)>,
        block_deleted: bool,
        ranges: Vec<(u32, u32)>,
        added_lines: u32,
        deleted_lines: u32,
    }

    impl ActiveHunk {
        fn flush_block(&mut self) {
            if let Some(range) = self.block_added.take() {
                self.ranges.push(range);
            } else if self.block_deleted {
                let anchor = self.new_cur.max(1);
                self.ranges.push((anchor, anchor + 1));
            }
            self.block_deleted = false;
        }
    }

    let mut active: Option<ActiveHunk> = None;

    let finish_hunk = |active: &mut Option<ActiveHunk>,
                       path: &Option<String>,
                       cur_old_path: &Option<String>,
                       files: &mut BTreeMap<String, FilePatch>| {
        if let Some(mut h) = active.take() {
            h.flush_block();
            if let Some(target_path) = path.as_ref().or(cur_old_path.as_ref()) {
                let entry = files.entry(target_path.clone()).or_default();
                entry.ranges.extend(h.ranges);
                entry.added_lines += h.added_lines;
                entry.deleted_lines += h.deleted_lines;
                entry.diff_hunks.push(h.hunk);
            }
        }
    };

    for line in patch.lines() {
        if let Some(h) = active.as_mut() {
            if h.old_left > 0 || h.new_left > 0 {
                if line.starts_with('\\') {
                    continue;
                }
                if let Some(rest) = line.strip_prefix('+') {
                    let cur = h.new_cur;
                    h.hunk.lines.push(DiffLine {
                        kind: DiffLineKind::Added,
                        old_line: None,
                        new_line: Some(cur),
                        text: rest.to_string(),
                    });
                    h.added_lines += 1;
                    h.block_added = Some(match h.block_added {
                        Some((first, _)) => (first, cur),
                        None => (cur, cur),
                    });
                    h.new_cur += 1;
                    h.new_left = h.new_left.saturating_sub(1);
                    if h.old_left == 0 && h.new_left == 0 {
                        finish_hunk(&mut active, &path, &cur_old_path, &mut files);
                    }
                    continue;
                } else if let Some(rest) = line.strip_prefix('-') {
                    let cur = h.old_cur;
                    h.hunk.lines.push(DiffLine {
                        kind: DiffLineKind::Deleted,
                        old_line: Some(cur),
                        new_line: None,
                        text: rest.to_string(),
                    });
                    h.deleted_lines += 1;
                    h.block_deleted = true;
                    h.old_cur += 1;
                    h.old_left = h.old_left.saturating_sub(1);
                    if h.old_left == 0 && h.new_left == 0 {
                        finish_hunk(&mut active, &path, &cur_old_path, &mut files);
                    }
                    continue;
                } else if let Some(rest) = line.strip_prefix(' ') {
                    h.flush_block();
                    h.hunk.lines.push(DiffLine {
                        kind: DiffLineKind::Context,
                        old_line: Some(h.old_cur),
                        new_line: Some(h.new_cur),
                        text: rest.to_string(),
                    });
                    h.old_cur += 1;
                    h.new_cur += 1;
                    h.old_left = h.old_left.saturating_sub(1);
                    h.new_left = h.new_left.saturating_sub(1);
                    if h.old_left == 0 && h.new_left == 0 {
                        finish_hunk(&mut active, &path, &cur_old_path, &mut files);
                    }
                    continue;
                }
            }
            finish_hunk(&mut active, &path, &cur_old_path, &mut files);
        }

        if let Some(old_path) = line.strip_prefix("--- ") {
            let old_path = old_path.trim_end_matches('\t');
            cur_old_path = old_path.strip_prefix("a/").map(str::to_string);
        } else if let Some(new_path) = line.strip_prefix("+++ ") {
            let new_path = new_path.trim_end_matches('\t');
            path = new_path.strip_prefix("b/").map(str::to_string);
        } else if line.starts_with("diff --git ") {
            path = None;
            cur_old_path = None;
        } else if let Some(rest) = line.strip_prefix("@@ ") {
            // `-12,3 +14,2 @@ optional context`
            let Some((counts_part, header_part)) = rest.split_once(" @@") else {
                continue;
            };
            let mut numbers = counts_part.split(' ');
            let old = numbers
                .next()
                .and_then(|part| part.strip_prefix('-'))
                .map(start_and_count);
            let new = numbers
                .next()
                .and_then(|part| part.strip_prefix('+'))
                .map(start_and_count);
            let (Some((old_start, old_count)), Some((new_start, new_count))) = (old, new) else {
                continue;
            };
            let hunk = DiffHunk {
                old_start,
                old_count,
                new_start,
                new_count,
                header: header_part.trim().to_string(),
                lines: Vec::new(),
            };
            active = Some(ActiveHunk {
                old_left: old_count,
                new_left: new_count,
                old_cur: old_start,
                new_cur: new_start,
                hunk,
                block_added: None,
                block_deleted: false,
                ranges: Vec::new(),
                added_lines: 0,
                deleted_lines: 0,
            });
            if old_count == 0 && new_count == 0 {
                finish_hunk(&mut active, &path, &cur_old_path, &mut files);
            }
        }
    }
    finish_hunk(&mut active, &path, &cur_old_path, &mut files);
    files
}

/// Reads the changed line ranges out of a unified diff patch.
/// Returns path -> ranges in the new version of the file.
#[cfg(test)]
fn parse_patch(patch: &str) -> BTreeMap<String, Vec<(u32, u32)>> {
    parse_patch_details(patch)
        .into_iter()
        .map(|(path, detail)| (path, detail.ranges))
        .collect()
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
                added_lines: change.added_lines,
                deleted_lines: change.deleted_lines,
                diff_hunks: change.diff_hunks.clone(),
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

/// One changed hunk of a project's diff, paired with the innermost function
/// it touches when the file is on the graph.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ChangedPart {
    pub path: String,
    pub status: ChangeStatus,
    /// First line of the hunk (1-based, new side; old side for a deleted file).
    pub from: u32,
    /// Last line of the hunk (1-based, new side; old side for a deleted file).
    pub to: u32,
    /// The innermost function or method touched by this hunk, if any.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub function: Option<Symbol>,
    /// Number of added lines in this hunk.
    pub added_lines: u32,
    /// Number of deleted lines in this hunk.
    pub deleted_lines: u32,
    /// The hunk's lines (context, added, deleted) with 1-based line numbers.
    pub lines: Vec<DiffLine>,
}

fn change_status_order(status: ChangeStatus) -> u8 {
    match status {
        ChangeStatus::Modified | ChangeStatus::Renamed => 0,
        ChangeStatus::Added => 1,
        ChangeStatus::Deleted => 2,
    }
}

fn hunk_range(hunk: &DiffHunk) -> (u32, u32) {
    if hunk.new_count > 0 {
        let from = hunk.new_start.max(1);
        (from, from + hunk.new_count - 1)
    } else if hunk.new_start > 0 {
        (hunk.new_start, hunk.new_start)
    } else if hunk.old_count > 0 {
        let from = hunk.old_start.max(1);
        (from, from + hunk.old_count - 1)
    } else {
        let from = hunk.old_start.max(1);
        (from, from)
    }
}

/// The changed new-side line range inside `hunk`, ignoring surrounding context
/// lines so edits near a boundary do not falsely match a neighboring function.
fn changed_line_range(hunk: &DiffHunk, fallback: (u32, u32)) -> (u32, u32) {
    let mut added_min: Option<u32> = None;
    let mut added_max: Option<u32> = None;
    for line in &hunk.lines {
        if line.kind == DiffLineKind::Added {
            if let Some(n) = line.new_line {
                added_min = Some(added_min.map_or(n, |m| m.min(n)));
                added_max = Some(added_max.map_or(n, |m| m.max(n)));
            }
        }
    }
    if let (Some(a), Some(b)) = (added_min, added_max) {
        return (a, b);
    }

    let mut del_min: Option<u32> = None;
    let mut del_max: Option<u32> = None;
    let mut push = |n: u32| {
        del_min = Some(del_min.map_or(n, |m| m.min(n)));
        del_max = Some(del_max.map_or(n, |m| m.max(n)));
    };
    for (i, line) in hunk.lines.iter().enumerate() {
        if line.kind == DiffLineKind::Deleted {
            if let Some(prev) = hunk.lines[..i].iter().rev().find_map(|l| l.new_line) {
                push(prev);
            }
            if let Some(next) = hunk.lines[i + 1..].iter().find_map(|l| l.new_line) {
                push(next);
            }
        }
    }
    if let (Some(a), Some(b)) = (del_min, del_max) {
        return (a, b);
    }

    fallback
}

/// The innermost function or method of `file` whose `start_line..=end_line`
/// intersects `first..=last`.
fn innermost_function(index: &GraphIndex, file: usize, first: u32, last: u32) -> Option<Symbol> {
    let nodes = index.nodes();
    index
        .symbols_of_file(file)
        .into_iter()
        .enumerate()
        .filter(|&(_, node)| nodes[node].kind == NodeKind::Function)
        .filter_map(|(order, node)| {
            let start = nodes[node].start_line?;
            let end = nodes[node].end_line.unwrap_or(start).max(start);
            (start <= last && first <= end).then_some((end - start, std::cmp::Reverse(order), node))
        })
        .min_by_key(|&(span, order, _)| (span, order))
        .map(|(_, _, node)| index.symbol(node))
}

/// One changed part per diff hunk across `impact.changed`, ordered to match
/// the Changes list (edited/renamed files first, then new files, then deleted
/// files; within each file, hunks in file order).
pub fn changed_parts(impact: &Impact, index: &GraphIndex) -> Vec<ChangedPart> {
    let mut files: Vec<&ChangedFile> = impact.changed.iter().collect();
    files.sort_by_key(|file| change_status_order(file.status));

    let nodes = index.nodes();
    let mut parts = Vec::new();
    for file in files {
        if file.diff_hunks.is_empty() {
            continue;
        }
        let file_node = (file.status != ChangeStatus::Deleted)
            .then(|| {
                index
                    .node_index(&file.path)
                    .filter(|&idx| index.file_of(idx) == Some(idx))
                    .or_else(|| {
                        nodes
                            .iter()
                            .enumerate()
                            .find(|(idx, node)| {
                                index.file_of(*idx) == Some(*idx)
                                    && node.path.as_deref() == Some(file.path.as_str())
                            })
                            .map(|(idx, _)| idx)
                    })
            })
            .flatten();

        for hunk in &file.diff_hunks {
            let (from, to) = hunk_range(hunk);
            let (hit_from, hit_to) = changed_line_range(hunk, (from, to));
            let function =
                file_node.and_then(|node| innermost_function(index, node, hit_from, hit_to));
            let mut added_lines = hunk
                .lines
                .iter()
                .filter(|line| line.kind == DiffLineKind::Added)
                .count() as u32;
            let deleted_lines = hunk
                .lines
                .iter()
                .filter(|line| line.kind == DiffLineKind::Deleted)
                .count() as u32;
            // For an untracked new file whose preview hunk was capped, keep
            // the full added line count reported by `hunk.new_count`.
            if file.status == ChangeStatus::Added
                && deleted_lines == 0
                && file.diff_hunks.len() == 1
            {
                added_lines = added_lines.max(hunk.new_count);
            }
            parts.push(ChangedPart {
                path: file.path.clone(),
                status: file.status,
                from,
                to,
                function,
                added_lines,
                deleted_lines,
                lines: hunk.lines.clone(),
            });
        }
    }
    parts
}

/// Format a crisp, read-only plain-English warning note ready to paste into
/// Claude or another coding assistant before committing.
///
/// When `focused_file` is `Some(path)`, the note highlights that specific
/// changed file and any untouched callers that depend on it.
pub fn format_claude_note(impact: &Impact, focused_file: Option<&str>) -> String {
    if impact.changed.is_empty() {
        return format!("No code changes found since {}.", impact.since);
    }

    let selected: Vec<&ChangedFile> = match focused_file {
        Some(path) => {
            let matched: Vec<&ChangedFile> = impact
                .changed
                .iter()
                .filter(|file| file.path == path)
                .collect();
            if matched.is_empty() {
                impact.changed.iter().collect()
            } else {
                matched
            }
        }
        None => impact.changed.iter().collect(),
    };

    let selected_paths: HashSet<&str> = selected.iter().map(|f| f.path.as_str()).collect();
    let selected_symbols: HashSet<&str> = selected
        .iter()
        .flat_map(|f| f.symbols.iter().map(|s| s.id.as_str()))
        .collect();

    let relevant_affected: Vec<&AffectedFile> = impact
        .affected
        .iter()
        .filter(|aff| {
            if focused_file.is_none() {
                return true;
            }
            aff.uses
                .iter()
                .any(|sym| selected_symbols.contains(sym.id.as_str()))
                || aff
                    .imports
                    .iter()
                    .any(|imp| selected_paths.contains(imp.as_str()))
        })
        .collect();

    let mut lines: Vec<String> = Vec::new();
    match focused_file {
        Some(path) if selected_paths.contains(path) => {
            lines.push(format!(
                "Check before committing changes to {path} (since {}):",
                impact.since
            ));
        }
        _ => {
            lines.push(format!(
                "Check before committing ({} changed since {}):",
                selected.len(),
                impact.since
            ));
        }
    }

    lines.push(String::new());
    lines.push("Changed:".to_string());
    for file in &selected {
        let stats = format!("+{} -{}", file.added_lines, file.deleted_lines);
        let detail = if file.symbols.is_empty() {
            if file.whole_file {
                "whole file".to_string()
            } else {
                "file edit".to_string()
            }
        } else {
            let names: Vec<&str> = file.symbols.iter().map(|s| s.name.as_str()).collect();
            format!("touches {}", names.join(", "))
        };
        lines.push(format!("- {} ({stats}, {detail})", file.path));
    }

    if !relevant_affected.is_empty() {
        lines.push(String::new());
        lines.push("Untouched files that still use these changes:".to_string());
        for aff in &relevant_affected {
            if !aff.uses.is_empty() {
                let names: Vec<&str> = aff.uses.iter().map(|s| s.name.as_str()).collect();
                lines.push(format!("- {} uses {}", aff.path, names.join(", ")));
            } else if !aff.imports.is_empty() {
                lines.push(format!("- {} imports {}", aff.path, aff.imports.join(", ")));
            } else {
                lines.push(format!("- {}", aff.path));
            }
        }
    }

    if !impact.tests.is_empty() {
        lines.push(String::new());
        lines.push("Related test files:".to_string());
        for test in &impact.tests {
            lines.push(format!("- {test}"));
        }
    }

    lines.push(String::new());
    if relevant_affected.is_empty() {
        lines.push(
            "No other file that uses the changed code was found in the map. Please review the changes and run the related tests before committing."
                .to_string(),
        );
    } else {
        lines.push(
            "Please verify whether the untouched files above need updates for these changes and run the related tests before committing."
                .to_string(),
        );
    }

    lines.join("\n")
}

/// One selectable Git comparison point for the Changes UI (desktop and web).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CommitOption {
    pub rev: String,
    pub label: String,
    pub subject: String,
    /// `"working"`, `"branch"`, or `"commit"`.
    pub kind: String,
}

/// Detects the repository's default base branch (e.g. `"main"` or `"master"`),
/// returning `None` if no standard base ref exists or if `HEAD` is already on it.
pub fn default_base_branch(root: &Path) -> Option<String> {
    let current = git(root, &["symbolic-ref", "--short", "HEAD"])
        .ok()
        .map(|s| s.trim().to_string());

    let mut candidates: Vec<String> = Vec::new();
    if let Ok(sym) = git(
        root,
        &["symbolic-ref", "--short", "refs/remotes/origin/HEAD"],
    ) {
        let trimmed = sym.trim();
        if !trimmed.is_empty() {
            candidates.push(trimmed.to_string());
            if let Some(short) = trimmed.strip_prefix("origin/") {
                candidates.push(short.to_string());
            }
        }
    }
    for name in ["main", "master", "origin/main", "origin/master"] {
        if !candidates.iter().any(|c| c == name) {
            candidates.push(name.to_string());
        }
    }

    for candidate in candidates {
        let short = candidate.strip_prefix("origin/").unwrap_or(&candidate);
        if current.as_deref() == Some(short) {
            return None;
        }
        if git(
            root,
            &[
                "rev-parse",
                "--verify",
                "--quiet",
                &format!("{candidate}^{{commit}}"),
            ],
        )
        .is_ok()
        {
            return Some(candidate);
        }
    }
    None
}

/// Computes the merge-base commit between `target_ref` and `HEAD`.
pub fn resolve_merge_base(root: &Path, target_ref: &str) -> Result<String> {
    check_commit_name(target_ref)?;
    let out = git(root, &["merge-base", target_ref, "HEAD"])?;
    let sha = out.trim();
    if sha.is_empty() {
        bail!("git found no common ancestor with `{target_ref}`");
    }
    Ok(sha.to_string())
}

/// Loads recent Git comparison options (`HEAD`, optional `Branch vs <base>` via
/// `merge-base`, `HEAD~1`, and the last 5 commits).
pub fn recent_commits(root: &Path) -> Vec<CommitOption> {
    let mut options = vec![CommitOption {
        rev: "HEAD".to_string(),
        label: "right now".to_string(),
        subject: "your edits since the last commit".to_string(),
        kind: "working".to_string(),
    }];

    let mut branch_rev: Option<String> = None;
    if let Some(base_branch) = default_base_branch(root) {
        if let Ok(merge_base) = resolve_merge_base(root, &base_branch) {
            let short_sha = git(root, &["rev-parse", "--short", &merge_base])
                .ok()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| merge_base.chars().take(7).collect());
            let head_sha = head_commit(root);
            if head_sha.as_deref() != Some(merge_base.as_str()) {
                let short_branch = base_branch.strip_prefix("origin/").unwrap_or(&base_branch);
                branch_rev = Some(short_sha.clone());
                options.push(CommitOption {
                    rev: short_sha,
                    label: format!("branch vs {short_branch}"),
                    subject: format!("all changes on this branch since {base_branch}"),
                    kind: "branch".to_string(),
                });
            }
        }
    }

    let Ok(stdout) = git(root, &["log", "-n", "6", "--format=%h\t%s"]) else {
        return options;
    };

    let log_lines: Vec<(&str, &str)> = stdout
        .lines()
        .filter_map(|line| line.split_once('\t'))
        .collect();

    if log_lines.len() >= 2 {
        options.push(CommitOption {
            rev: "HEAD~1".to_string(),
            label: "the commit before".to_string(),
            subject: log_lines[1].1.to_string(),
            kind: "commit".to_string(),
        });
    }
    for (idx, &(hash, subject)) in log_lines.iter().skip(1).take(5).enumerate() {
        if branch_rev.as_deref() == Some(hash) {
            continue;
        }
        options.push(CommitOption {
            rev: hash.to_string(),
            label: if idx == 0 {
                "1 commit ago".to_string()
            } else {
                format!("{} commits ago", idx + 1)
            },
            subject: subject.to_string(),
            kind: "commit".to_string(),
        });
    }
    options
}

/// Returns a clean runnable test command for a related test file path.
pub fn suggested_test_command(project_root: &Path, test_path: &str) -> String {
    let lower = test_path.to_ascii_lowercase();
    if lower.ends_with(".rs") {
        if let Some(rest) = test_path.strip_prefix("crates/") {
            if let Some((crate_dir, _)) = rest.split_once('/') {
                if !crate_dir.is_empty()
                    && crate_dir != "."
                    && crate_dir != ".."
                    && !crate_dir.contains('\\')
                {
                    let manifest = project_root
                        .join("crates")
                        .join(crate_dir)
                        .join("Cargo.toml");
                    if let Some(package_name) = cargo_package_name(&manifest) {
                        return format!("cargo test -p {package_name}");
                    }
                }
                return "cargo test".to_string();
            }
        }
        let stem = test_path
            .rsplit('/')
            .next()
            .unwrap_or(test_path)
            .trim_end_matches(".rs");
        return format!("cargo test {stem}");
    }
    if lower.ends_with(".ts")
        || lower.ends_with(".tsx")
        || lower.ends_with(".js")
        || lower.ends_with(".jsx")
    {
        return format!("npx vitest run {test_path}");
    }
    if lower.ends_with(".py") {
        return format!("pytest {test_path}");
    }
    if lower.ends_with(".go") {
        let dir = test_path.rsplit_once('/').map(|(d, _)| d).unwrap_or(".");
        return format!("go test ./{dir}/...");
    }
    format!("run the test file {test_path}")
}

fn cargo_package_name(manifest_path: &Path) -> Option<String> {
    let contents = std::fs::read_to_string(manifest_path).ok()?;
    parse_cargo_package_name(&contents)
}

fn parse_cargo_package_name(contents: &str) -> Option<String> {
    let mut in_package = false;
    for raw_line in contents.trim_start_matches('\u{feff}').lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if line.starts_with('[') {
            let header = line.split('#').next().unwrap_or("").trim();
            in_package = header
                .strip_prefix('[')
                .and_then(|s| s.strip_suffix(']'))
                .is_some_and(|s| !s.starts_with('[') && s.trim() == "package");
            continue;
        }
        if !in_package {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        if key.trim() != "name" {
            continue;
        }
        let value = value.trim();
        let (quote, rest) = if let Some(rest) = value.strip_prefix('"') {
            ('"', rest)
        } else {
            ('\'', value.strip_prefix('\'')?)
        };
        let (parsed, after) = rest.split_once(quote)?;
        let trailing = after.trim();
        if !trailing.is_empty() && !trailing.starts_with('#') {
            return None;
        }
        if !parsed.is_empty()
            && parsed
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
        {
            return Some(parsed.to_string());
        }
        return None;
    }
    None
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

    #[test]
    fn parses_unified_two_hunks_and_counts_without_polluting_ranges() {
        let patch = concat!(
            "diff --git a/src/store.rs b/src/store.rs\n",
            "index 111..222 100644\n",
            "--- a/src/store.rs\n",
            "+++ b/src/store.rs\n",
            "@@ -10,5 +10,6 @@ impl Store {\n",
            "     pub fn save(&self) {\n",
            "         self.flush();\n",
            "-        let old = 1;\n",
            "+        let next = 2;\n",
            "+        self.verify(next);\n",
            "         self.close();\n",
            "     }\n",
        );
        let details = parse_patch_details(patch);
        let file = &details["src/store.rs"];
        assert_eq!(file.added_lines, 2);
        assert_eq!(file.deleted_lines, 1);
        assert_eq!(file.ranges, vec![(12, 13)]);
        assert_eq!(file.diff_hunks.len(), 1);
        let hunk = &file.diff_hunks[0];
        assert_eq!(hunk.header, "impl Store {");
        assert_eq!(hunk.lines.len(), 7);
        assert_eq!(hunk.lines[0].kind, DiffLineKind::Context);
        assert_eq!(hunk.lines[2].kind, DiffLineKind::Deleted);
        assert_eq!(hunk.lines[2].old_line, Some(12));
        assert_eq!(hunk.lines[3].kind, DiffLineKind::Added);
        assert_eq!(hunk.lines[3].new_line, Some(12));
        assert_eq!(hunk.lines[4].kind, DiffLineKind::Added);
        assert_eq!(hunk.lines[4].new_line, Some(13));
    }

    #[test]
    fn formats_plain_english_claude_note_without_banned_glyphs() {
        let impact = Impact {
            since: "HEAD".to_string(),
            changed: vec![ChangedFile {
                path: "src/store.rs".to_string(),
                status: ChangeStatus::Modified,
                layer: Some("library".to_string()),
                in_map: true,
                symbols: vec![Symbol {
                    id: "src/store.rs#Store.save".to_string(),
                    name: "Store.save".to_string(),
                }],
                whole_file: false,
                added_lines: 4,
                deleted_lines: 1,
                diff_hunks: Vec::new(),
            }],
            affected: vec![AffectedFile {
                path: "src/lib.rs".to_string(),
                layer: Some("library".to_string()),
                symbols: vec![Symbol {
                    id: "src/lib.rs#run".to_string(),
                    name: "run".to_string(),
                }],
                uses: vec![Symbol {
                    id: "src/store.rs#Store.save".to_string(),
                    name: "Store.save".to_string(),
                }],
                imports: Vec::new(),
            }],
            tests: vec!["tests/it.rs".to_string()],
        };

        let note = format_claude_note(&impact, Some("src/store.rs"));
        assert!(note.contains("src/store.rs"));
        assert!(note.contains("+4 -1"));
        assert!(note.contains("Store.save"));
        assert!(note.contains("src/lib.rs"));
        assert!(note.contains("tests/it.rs"));
        for banned in [
            '\u{2014}', '\u{00b7}', '\u{25cf}', '\u{2190}', '\u{2192}', '\u{21b5}',
        ] {
            assert!(!note.contains(banned), "banned glyph {banned:?} in note");
        }
    }

    #[test]
    fn changed_paths_names_the_same_files_as_changes_since() {
        let root = std::env::temp_dir().join(format!("und-changed-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("src")).unwrap();
        let root = root.canonicalize().unwrap();
        // Not a git project: nothing counts as changed.
        assert!(changed_paths(&root).is_empty());

        let run = |args: &[&str]| {
            let done = Command::new("git")
                .args(["-c", "user.name=und", "-c", "user.email=und@example.com"])
                .args(args)
                .current_dir(&root)
                .output()
                .expect("git is installed");
            assert!(done.status.success(), "git {args:?}");
        };
        std::fs::write(root.join("src/kept.ts"), "export const a = 1;\n").unwrap();
        std::fs::write(root.join("src/edited.ts"), "export const b = 1;\n").unwrap();
        run(&["init", "-q"]);
        // Before the first commit: nothing either.
        assert!(changed_paths(&root).is_empty());
        run(&["add", "-A"]);
        run(&["commit", "-q", "-m", "start"]);
        assert!(changed_paths(&root).is_empty());

        std::fs::write(root.join("src/edited.ts"), "export const b = 2;\n").unwrap();
        std::fs::write(root.join("src/new.ts"), "export const c = 3;\n").unwrap();
        std::fs::create_dir_all(root.join(crate::store::DATA_DIR)).unwrap();
        std::fs::write(root.join(crate::store::DATA_DIR).join("pins.json"), "{}").unwrap();
        assert_eq!(changed_paths(&root), ["src/edited.ts", "src/new.ts"]);
        let full: Vec<String> = changes_since(&root, "HEAD")
            .unwrap()
            .into_iter()
            .map(|change| change.path)
            .collect();
        assert_eq!(changed_paths(&root), full);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn untracked_cache_and_custom_cargo_target_dirs_are_excluded_from_changes() {
        let root = std::env::temp_dir().join(format!("und-impact-cache-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("src")).unwrap();
        let root = root.canonicalize().unwrap();

        let run = |args: &[&str]| {
            let done = Command::new("git")
                .args(["-c", "user.name=und", "-c", "user.email=und@example.com"])
                .args(args)
                .current_dir(&root)
                .output()
                .expect("git is installed");
            assert!(done.status.success(), "git {args:?}");
        };
        std::fs::write(root.join("src/lib.rs"), "pub fn ok() {}\n").unwrap();
        run(&["init", "-q"]);
        run(&["add", "-A"]);
        run(&["commit", "-q", "-m", "start"]);

        // Create untracked cache & custom Cargo target dirs with no `.gitignore`.
        std::fs::create_dir_all(root.join("target-gemini/debug/deps")).unwrap();
        std::fs::write(root.join("target-gemini/.rustc_info.json"), "{}\n").unwrap();
        std::fs::write(
            root.join("target-gemini/debug/deps/generated.rs"),
            "pub fn g() {}\n",
        )
        .unwrap();

        std::fs::create_dir_all(root.join("tool-cache/sub")).unwrap();
        std::fs::write(
            root.join("tool-cache/CACHEDIR.TAG"),
            "Signature: 8a477f597d28d172789f06886806bc55\n",
        )
        .unwrap();
        std::fs::write(root.join("tool-cache/sub/data.json"), "{}\n").unwrap();

        // Legitimate untracked source files (including a non-Cargo `target-*` dir) stay visible.
        std::fs::create_dir_all(root.join("target-audience")).unwrap();
        std::fs::write(root.join("target-audience/app.ts"), "export const x = 1;\n").unwrap();
        std::fs::write(root.join("src/new.rs"), "pub fn n() {}\n").unwrap();

        let expected = ["src/new.rs", "target-audience/app.ts"];
        assert_eq!(changed_paths(&root), expected);
        let full: Vec<String> = changes_since(&root, "HEAD")
            .unwrap()
            .into_iter()
            .map(|change| change.path)
            .collect();
        assert_eq!(full, expected);

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn recent_commits_detects_branch_merge_base_against_main() {
        let root = std::env::temp_dir().join(format!("und-impact-branch-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let root = root.canonicalize().unwrap();

        let run = |args: &[&str]| {
            let done = Command::new("git")
                .args(["-c", "user.name=und", "-c", "user.email=und@example.com"])
                .args(args)
                .current_dir(&root)
                .output()
                .expect("git is installed");
            assert!(done.status.success(), "git {args:?}");
        };

        run(&["init", "-q", "-b", "main"]);
        std::fs::write(root.join("app.rs"), "fn a() {}\n").unwrap();
        run(&["add", "-A"]);
        run(&["commit", "-q", "-m", "initial on main"]);

        run(&["checkout", "-q", "-b", "feature/changes"]);
        std::fs::write(root.join("app.rs"), "fn a() {}\nfn b() {}\n").unwrap();
        run(&["add", "-A"]);
        run(&["commit", "-q", "-m", "add b"]);

        let options = recent_commits(&root);
        assert_eq!(options[0].rev, "HEAD");
        assert_eq!(options[0].kind, "working");
        assert!(
            options
                .iter()
                .any(|o| o.kind == "branch" && o.label == "branch vs main"),
            "expected branch vs main option, got {options:?}"
        );
        assert!(options.iter().any(|o| o.rev == "HEAD~1"));
        let unique_revs: std::collections::HashSet<&str> =
            options.iter().map(|o| o.rev.as_str()).collect();
        assert_eq!(
            unique_revs.len(),
            options.len(),
            "recent_commits should not return duplicate revs: {options:?}"
        );

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn suggested_test_command_handles_common_languages() {
        let root = Path::new("/nonexistent");
        assert_eq!(
            suggested_test_command(root, "src/auth.test.ts"),
            "npx vitest run src/auth.test.ts"
        );
        assert_eq!(
            suggested_test_command(root, "tests/test_api.py"),
            "pytest tests/test_api.py"
        );
        assert_eq!(
            suggested_test_command(root, "pkg/server/handler_test.go"),
            "go test ./pkg/server/..."
        );
    }
}
