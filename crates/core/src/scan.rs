//! Runs a whole scan: find files, read facts from the changed ones, link
//! everything into a graph, save it.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use rayon::prelude::*;

use crate::body_hash::body_hashes;
use crate::extract::extract;
use crate::lang::FileClass;
use crate::manifest::{read_manifests, read_readmes};
use crate::model::FileFacts;
use crate::resolve::{build_graph, Linked, ProjectFile, ResolveStats, UnlinkedRef};
use crate::store::{FileToSave, Store};
use crate::walk::{walk_with_skipped, WalkResult};

pub struct ScanOptions {
    /// The project folder to scan.
    pub root: PathBuf,
    /// Where to keep the database. `None` means `<root>/.und/graph.db`.
    pub db_path: Option<PathBuf>,
    /// Ignore the cache and read every file again.
    pub force: bool,
}

/// One line of the per-file listing.
#[derive(Debug, Clone)]
pub struct FileSummary {
    pub path: String,
    pub language: &'static str,
    pub symbols: usize,
    pub imports: usize,
    pub reparsed: bool,
}

#[derive(Debug)]
pub struct ScanReport {
    /// Every file in the graph, including documents and config files.
    pub files_total: usize,
    /// Every code file of the map: the ones whose structure was read, a
    /// code file that could not be read, and code in a language whose
    /// structure is not read yet (like shell, HTML or CSS). The same count
    /// as `Overview::code_files`. `files` lists only the ones that were read.
    pub code_files: usize,
    /// Source files that were new or changed, so we read them again.
    pub reparsed: usize,
    /// Source files taken from the cache.
    pub unchanged: usize,
    /// Files that were in the cache but no longer exist.
    pub removed: usize,
    pub nodes: usize,
    pub edges: usize,
    pub stats: ResolveStats,
    /// References we did not link although the project defines that name.
    pub unlinked: Vec<UnlinkedRef>,
    pub files: Vec<FileSummary>,
    /// Files we could not read, with the reason.
    pub problems: Vec<(String, String)>,
    /// Classified files left out because they exceed 1 MB.
    pub skipped_large: Vec<String>,
    pub db_path: PathBuf,
    pub elapsed: Duration,
}

/// How far a scan has come, for a line that tells someone waiting what
/// is going on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(tag = "step", rename_all = "snake_case")]
pub enum ScanProgress {
    /// Reading the files of code: `done` of `total`. Files that did not
    /// change since the last scan count as read at once.
    Reading { done: usize, total: usize },
    /// Joining the files into a map: who uses what.
    Linking,
    /// Saving the map.
    Saving,
}

/// What happened to one file during the scan.
enum FileOutcome {
    Code(Result<Box<Processed>, String>),
    /// Non-extracted text file (HTML, CSS, Markdown, config) with its exact line count.
    Other {
        loc: Option<u32>,
    },
}

/// What happened to one source file during the scan.
struct Processed {
    hash: String,
    facts: FileFacts,
    /// The hash of the own lines of each of `facts.defs` (`body_hash`),
    /// made from the text read now, also when the facts come from the
    /// cache.
    body_hashes: Vec<Option<String>>,
    reparsed: bool,
}

pub fn scan(options: &ScanOptions) -> Result<ScanReport> {
    scan_with_progress(options, &|_| {})
}

/// `scan`, calling `progress` as it goes: about a hundred times while it
/// reads files, and once at each later step. It may be called from
/// several threads.
pub fn scan_with_progress(
    options: &ScanOptions,
    progress: &(dyn Fn(ScanProgress) + Sync),
) -> Result<ScanReport> {
    scan_until_stopped(options, progress, &AtomicBool::new(false))
}

/// The error of a scan that was stopped before it saved anything.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScanStopped;

impl std::fmt::Display for ScanStopped {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("the reading was stopped")
    }
}

impl std::error::Error for ScanStopped {}

/// `scan_with_progress`, ending early with [`ScanStopped`] once `stop` is
/// set. A stopped scan leaves the saved map as it was: it stops before
/// it saves.
pub fn scan_until_stopped(
    options: &ScanOptions,
    progress: &(dyn Fn(ScanProgress) + Sync),
    stop: &AtomicBool,
) -> Result<ScanReport> {
    let stopped = || stop.load(Ordering::Relaxed);
    let started = Instant::now();
    let root = options
        .root
        .canonicalize()
        .with_context(|| format!("the folder {} does not exist", options.root.display()))?;
    if !root.is_dir() {
        anyhow::bail!(
            "{} is a file, not a folder. Give the project's folder, like `und scan .`",
            options.root.display()
        );
    }

    let WalkResult {
        files: found,
        skipped_large,
    } = walk_with_skipped(&root)?;
    let db_path = options
        .db_path
        .clone()
        .unwrap_or_else(|| Store::default_path(&root));
    let mut store = Store::open(&db_path)?;
    let previously_cached = store.cached_files()?;
    // With --force we pretend the cache is empty, so every file is read again.
    let empty = std::collections::HashMap::new();
    let cached = if options.force {
        &empty
    } else {
        &previously_cached
    };

    // Read and hash every source file in parallel. A file whose hash matches
    // the cache is not parsed again.
    let total = found
        .iter()
        .filter(|file| matches!(file.class, FileClass::Code(..)))
        .count();
    let done = AtomicUsize::new(0);
    let every = (total / 100).max(1);
    progress(ScanProgress::Reading { done: 0, total });
    let processed: Vec<FileOutcome> = found
        .par_iter()
        .map(|file| match file.class {
            // Once stopped, the files left are not read.
            _ if stopped() => FileOutcome::Other { loc: None },
            FileClass::Code(_, grammar) => {
                let outcome = process_file(&root, &file.path, grammar, cached.get(&file.path));
                let now = done.fetch_add(1, Ordering::Relaxed) + 1;
                if now.is_multiple_of(every) || now == total {
                    progress(ScanProgress::Reading { done: now, total });
                }
                FileOutcome::Code(outcome.map(Box::new))
            }
            _ => {
                let loc = std::fs::read(root.join(&file.path))
                    .ok()
                    .map(|bytes| crate::extract::count_lines(&String::from_utf8_lossy(&bytes)));
                FileOutcome::Other { loc }
            }
        })
        .collect();
    if stopped() {
        return Err(ScanStopped.into());
    }
    progress(ScanProgress::Linking);

    let mut project_files: Vec<ProjectFile> = Vec::with_capacity(found.len());
    let mut summaries = Vec::new();
    let mut problems = Vec::new();
    let mut hashes: Vec<Option<(String, bool)>> = Vec::with_capacity(found.len());
    // The hash of the own lines of each definition, per file.
    let mut body_of: Vec<Vec<Option<String>>> = Vec::with_capacity(found.len());
    for (file, outcome) in found.iter().zip(processed) {
        let mut facts = None;
        let mut hash = None;
        let mut loc = None;
        let mut body = Vec::new();
        match outcome {
            FileOutcome::Other { loc: other_loc } => {
                loc = other_loc;
            }
            FileOutcome::Code(Err(reason)) => problems.push((file.path.clone(), reason)),
            FileOutcome::Code(Ok(done)) => {
                if let FileClass::Code(lang, _) = file.class {
                    summaries.push(FileSummary {
                        path: file.path.clone(),
                        language: lang.as_str(),
                        symbols: done.facts.defs.len(),
                        imports: done.facts.imports.len(),
                        reparsed: done.reparsed,
                    });
                }
                loc = done.facts.loc;
                hash = Some((done.hash, done.reparsed));
                body = done.body_hashes;
                facts = Some(done.facts);
            }
        }
        hashes.push(hash);
        body_of.push(body);
        project_files.push(ProjectFile {
            path: file.path.clone(),
            class: file.class,
            facts,
            loc,
        });
    }

    let Linked {
        mut graph,
        stats,
        unlinked,
    } = build_graph(&root, &project_files);

    // The hash of each function's and class's own lines goes onto its
    // node. A node is found by its file, name and lines.
    let mut by_lines: std::collections::HashMap<(&str, &str, u32, u32), &str> =
        std::collections::HashMap::new();
    for (file, body) in project_files.iter().zip(&body_of) {
        let Some(facts) = &file.facts else { continue };
        for (def, hash) in facts.defs.iter().zip(body) {
            if let Some(hash) = hash {
                by_lines.insert((&file.path, &def.name, def.start_line, def.end_line), hash);
            }
        }
    }
    for node in &mut graph.nodes {
        if let (Some(path), Some(start), Some(end)) = (&node.path, node.start_line, node.end_line) {
            node.body_hash = by_lines
                .get(&(path.as_str(), node.name.as_str(), start, end))
                .map(|hash| hash.to_string());
        }
    }

    // What the manifests and READMEs say, for the map's parts.
    let paths: Vec<&str> = project_files.iter().map(|f| f.path.as_str()).collect();
    let go_main: Vec<String> = project_files
        .iter()
        .filter(|f| {
            f.facts
                .as_ref()
                .is_some_and(|facts| facts.package.as_deref() == Some("main"))
        })
        .map(|f| f.path.clone())
        .collect();
    graph.manifests = read_manifests(&root, &paths, &go_main);
    graph.readmes = read_readmes(&root, &paths);

    // Work out what to write to the cache.
    let mut to_save: Vec<FileToSave> = Vec::new();
    for (file, hash) in project_files.iter().zip(&hashes) {
        let (Some((hash, true)), Some(facts)) = (hash, &file.facts) else {
            continue;
        };
        let FileClass::Code(lang, _) = file.class else {
            continue;
        };
        to_save.push(FileToSave {
            path: &file.path,
            hash,
            lang: lang.as_str(),
            facts_json: serde_json::to_string(facts)?,
        });
    }
    let still_present: std::collections::HashSet<&str> = project_files
        .iter()
        .filter(|f| f.facts.is_some())
        .map(|f| f.path.as_str())
        .collect();
    let removed: Vec<String> = previously_cached
        .keys()
        .filter(|path| !still_present.contains(path.as_str()))
        .cloned()
        .collect();

    if stopped() {
        return Err(ScanStopped.into());
    }
    progress(ScanProgress::Saving);
    let before = store.home_places()?;
    store.save_scan(&to_save, &removed, &graph)?;
    store.settle_home(&root, &before)?;

    let reparsed = summaries.iter().filter(|s| s.reparsed).count();
    let code_files = project_files
        .iter()
        .filter(|f| matches!(f.class, FileClass::Code(..) | FileClass::OtherCode(_)))
        .count();
    Ok(ScanReport {
        files_total: project_files.len(),
        code_files,
        reparsed,
        unchanged: summaries.len() - reparsed,
        removed: removed.len(),
        nodes: graph.nodes.len(),
        edges: graph.edges.len(),
        stats,
        unlinked,
        files: summaries,
        problems,
        skipped_large,
        db_path,
        elapsed: started.elapsed(),
    })
}

fn process_file(
    root: &Path,
    path: &str,
    grammar: crate::lang::Grammar,
    cached: Option<&crate::store::CachedFile>,
) -> Result<Processed, String> {
    let bytes = std::fs::read(root.join(path)).map_err(|e| format!("could not read: {e}"))?;
    let hash = blake3::hash(&bytes).to_hex().to_string();
    // Source files are nearly always UTF-8. Bytes that are not get replaced
    // by a placeholder character instead of failing the whole file.
    let source = String::from_utf8_lossy(&bytes);

    if let Some(cached) = cached {
        if cached.hash == hash {
            if let Ok(facts) = serde_json::from_str::<FileFacts>(&cached.facts_json) {
                let body_hashes = body_hashes(&source, &facts.defs);
                return Ok(Processed {
                    hash,
                    facts,
                    body_hashes,
                    reparsed: false,
                });
            }
        }
    }

    let facts = extract(grammar, &source).map_err(|e| format!("could not parse: {e}"))?;
    let body_hashes = body_hashes(&source, &facts.defs);
    Ok(Processed {
        hash,
        facts,
        body_hashes,
        reparsed: true,
    })
}
