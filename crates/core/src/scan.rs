//! Runs a whole scan: find files, read facts from the changed ones, link
//! everything into a graph, save it.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use rayon::prelude::*;

use crate::body_hash::body_hashes;
use crate::extract::{
    extract,
    notebook::{extract_notebook, stitch_python_source},
    EXTRACTOR_VERSION,
};
use crate::lang::{classify, FileClass, Lang};
use crate::manifest::{read_manifests, read_readmes};
use crate::model::FileFacts;
use crate::resolve::{build_graph, Linked, ProjectFile, ResolveStats, UnlinkedRef};
use crate::screens::{self, NotebookVisualInput, Shelf};
use crate::store::{
    CachedCodeToSave, CachedFile, CachedFileStat, CachedOtherFile, CodeStatToSave, MapLocation,
    OtherFileToSave, ScanCacheSave, Store,
};
use crate::walk::{system_time_ns, walk_with_skipped, FoundFile, WalkResult};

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
    /// Classified files left out because they exceed their per-class size
    /// limit (`MAX_FILE_BYTES`, or `MAX_NOTEBOOK_BYTES` for `.ipynb`).
    pub skipped_large: Vec<String>,
    /// Code files left out because they contain binary bytes (a NUL byte in
    /// the first 8 KB or invalid UTF-8).
    pub skipped_binary: Vec<String>,
    /// Exact skip reason for each entry in `skipped_binary` (`ContainsNulByte`
    /// vs `InvalidUtf8`), so callers never mislabel a NUL-byte file as invalid UTF-8.
    pub skipped_binary_reasons: Vec<(String, BinarySkipReason)>,
    pub db_path: PathBuf,
    /// Whether the map was saved in the project (or `--db`) or fell back to
    /// und's private cache folder because `.und` is read-only.
    pub map_location: MapLocation,
    pub elapsed: Duration,
}

impl ScanReport {
    /// True when the scan stored the map in und's private cache folder.
    pub fn is_in_cache(&self) -> bool {
        self.map_location.is_in_cache()
    }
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
    Code(CodeOutcome),
    /// Non-extracted text file (HTML, CSS, Markdown, config) with its exact line count.
    Other {
        loc: Option<u32>,
        read_from_disk: bool,
    },
}

/// Why a code file was skipped as binary/unreadable text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BinarySkipReason {
    /// Contains a NUL (`\0`) byte in the first 8 KB.
    ContainsNulByte,
    /// Contains bytes that are not valid UTF-8.
    InvalidUtf8,
}

impl BinarySkipReason {
    pub fn as_str(self) -> &'static str {
        match self {
            BinarySkipReason::ContainsNulByte => "contains NUL byte / binary",
            BinarySkipReason::InvalidUtf8 => "not valid UTF-8 text",
        }
    }
}

/// What happened when reading and parsing one code file.
enum CodeOutcome {
    Parsed(Box<Processed>),
    Binary(BinarySkipReason),
    Failed(String),
}

/// How many leading bytes to check for NUL when detecting binary files.
const BINARY_CHECK_BYTES: usize = 8192;

/// Returns `Ok(text)` when `bytes` are valid UTF-8 and contain no NUL byte in
/// the first 8 KB. Otherwise returns the exact [`BinarySkipReason`] so NUL-byte
/// files are never mislabeled as invalid UTF-8.
fn as_utf8_source(bytes: &[u8]) -> std::result::Result<&str, BinarySkipReason> {
    let prefix = &bytes[..bytes.len().min(BINARY_CHECK_BYTES)];
    if prefix.contains(&0) {
        return Err(BinarySkipReason::ContainsNulByte);
    }
    std::str::from_utf8(bytes).map_err(|_| BinarySkipReason::InvalidUtf8)
}

/// What happened to one source file during the scan.
struct Processed {
    hash: String,
    facts: FileFacts,
    /// The hash of the own lines of each of `facts.defs` (`body_hash`).
    body_hashes: Vec<Option<String>>,
    /// Automatically extracted notebook outputs (plots and DataFrame tables)
    /// when this file is a parsed `.ipynb` notebook.
    notebook_visuals: Vec<NotebookVisualInput>,
    reparsed: bool,
    read_from_disk: bool,
}

const STAT_SAFETY_MARGIN_NS: i64 = 2_000_000_000;

/// True when a file's modified timestamp is more than 2 seconds earlier
/// than the previous scan started, guarding coarse filesystems (such as
/// FAT/exFAT 2-second steps and ms-only timestamps) against racy edits.
fn stat_safe(mtime_ns: i64, prev_scan_started_ns: Option<i64>) -> bool {
    let Some(prev) = prev_scan_started_ns else {
        return false;
    };
    mtime_ns.saturating_add(STAT_SAFETY_MARGIN_NS) < prev
}

#[derive(serde::Serialize, serde::Deserialize)]
struct CachedScanSummary {
    und_version: String,
    extractor_version: u32,
    files_total: usize,
    code_files: usize,
    nodes: usize,
    edges: usize,
    stats: ResolveStats,
}

pub fn scan(options: &ScanOptions) -> Result<ScanReport> {
    scan_inner(options, &|_| {}, &AtomicBool::new(false), false, None)
}

/// Like `scan`, using an explicit local `Shelf` for automatically extracted
/// notebook visual artifacts (useful in tests to stay isolated from the
/// user's real settings folder).
pub fn scan_with_shelf(options: &ScanOptions, shelf: &Shelf) -> Result<ScanReport> {
    scan_inner(
        options,
        &|_| {},
        &AtomicBool::new(false),
        false,
        Some(shelf),
    )
}

/// Like `scan`, but also computes `ScanReport::unlinked` when nothing changed.
pub fn scan_with_unlinked(options: &ScanOptions) -> Result<ScanReport> {
    scan_inner(options, &|_| {}, &AtomicBool::new(false), true, None)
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
    scan_inner(options, progress, stop, false, None)
}

/// Like `scan_until_stopped`, writing any auto-extracted notebook visual blobs
/// into `shelf` when provided (keeping tests, offscreen QA capture, and custom
/// settings folders aligned with the UI's visual loader).
pub fn scan_until_stopped_with_shelf(
    options: &ScanOptions,
    progress: &(dyn Fn(ScanProgress) + Sync),
    stop: &AtomicBool,
    shelf: Option<&Shelf>,
) -> Result<ScanReport> {
    scan_inner(options, progress, stop, false, shelf)
}

fn has_untracked_go_mod(root: &Path, found: &[FoundFile]) -> bool {
    let has_go = found.iter().any(|f| f.path.ends_with(".go"));
    if !has_go {
        return false;
    }
    if found
        .iter()
        .any(|f| f.path == "go.mod" || f.path.ends_with("/go.mod"))
    {
        return false;
    }
    let mut dirs: std::collections::BTreeSet<&str> = std::collections::BTreeSet::new();
    for file in found {
        if !file.path.ends_with(".go") {
            continue;
        }
        let mut current = match file.path.rsplit_once('/') {
            Some((dir, _)) => dir,
            None => "",
        };
        loop {
            dirs.insert(current);
            if current.is_empty() {
                break;
            }
            current = match current.rsplit_once('/') {
                Some((parent, _)) => parent,
                None => "",
            };
        }
    }
    dirs.into_iter()
        .any(|dir| root.join(dir).join("go.mod").is_file())
}

#[allow(clippy::too_many_arguments)]
fn try_fast_unchanged_scan(
    root: &Path,
    found: &[FoundFile],
    skipped_large: &[String],
    store: &mut Store,
    scan_started_ns: Option<i64>,
    started: Instant,
    db_path: &Path,
    progress: &(dyn Fn(ScanProgress) + Sync),
    stop: &AtomicBool,
) -> Result<Option<ScanReport>> {
    if !store.has_graph_hash()? {
        return Ok(None);
    }
    let Some(prev_scan_started_ns) = store
        .meta("scan_started_ns")?
        .and_then(|value| value.parse::<i64>().ok())
    else {
        return Ok(None);
    };
    let Some(summary_json) = store.meta("scan_summary")? else {
        return Ok(None);
    };
    let Ok(summary) = serde_json::from_str::<CachedScanSummary>(&summary_json) else {
        return Ok(None);
    };
    if summary.und_version != env!("CARGO_PKG_VERSION")
        || summary.extractor_version != EXTRACTOR_VERSION
        || summary.files_total != found.len()
    {
        return Ok(None);
    }

    let code_stats: std::collections::HashMap<String, CachedFileStat> =
        store.cached_file_stats()?;
    let other_stats = store.cached_other_files()?;

    let mut code_count = 0usize;
    let mut other_count = 0usize;
    let mut summaries = Vec::with_capacity(code_stats.len());
    for file in found {
        let Some(mtime_ns) = file.mtime_ns else {
            return Ok(None);
        };
        if !stat_safe(mtime_ns, Some(prev_scan_started_ns)) {
            return Ok(None);
        }
        match file.class {
            FileClass::Code(lang_enum, _) => {
                code_count += 1;
                let Some(stat) = code_stats.get(&file.path) else {
                    return Ok(None);
                };
                let language = lang_enum.as_str();
                if stat.lang != language
                    || stat.size != Some(file.size)
                    || stat.mtime_ns != Some(mtime_ns)
                    || !stat.has_body_hashes
                {
                    return Ok(None);
                }
                let (Some(symbols), Some(imports)) = (stat.symbols, stat.imports) else {
                    return Ok(None);
                };
                summaries.push(FileSummary {
                    path: file.path.clone(),
                    language,
                    symbols,
                    imports,
                    reparsed: false,
                });
            }
            _ => {
                other_count += 1;
                let Some(stat) = other_stats.get(&file.path) else {
                    return Ok(None);
                };
                if stat.size != file.size || stat.mtime_ns != Some(mtime_ns) {
                    return Ok(None);
                }
            }
        }
    }
    if code_count != code_stats.len() || other_count != other_stats.len() {
        return Ok(None);
    }
    if has_untracked_go_mod(root, found) {
        return Ok(None);
    }
    if stop.load(Ordering::Relaxed) {
        return Err(ScanStopped.into());
    }

    progress(ScanProgress::Reading {
        done: code_count,
        total: code_count,
    });
    progress(ScanProgress::Linking);
    progress(ScanProgress::Saving);
    store.touch_scan_time(scan_started_ns)?;

    let unchanged = summaries.len();
    Ok(Some(ScanReport {
        files_total: summary.files_total,
        code_files: summary.code_files,
        reparsed: 0,
        unchanged,
        removed: 0,
        nodes: summary.nodes,
        edges: summary.edges,
        stats: summary.stats,
        unlinked: Vec::new(),
        files: summaries,
        problems: Vec::new(),
        skipped_large: skipped_large.to_vec(),
        skipped_binary: Vec::new(),
        skipped_binary_reasons: Vec::new(),
        db_path: db_path.to_path_buf(),
        map_location: store.map_location(),
        elapsed: started.elapsed(),
    }))
}

fn scan_inner(
    options: &ScanOptions,
    progress: &(dyn Fn(ScanProgress) + Sync),
    stop: &AtomicBool,
    need_unlinked: bool,
    shelf_override: Option<&Shelf>,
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
    // Tell the desktop app's updater that a scan is working until this
    // function returns, on every way out.
    let _working = crate::work_lock::WorkingLock::take().ok();

    let scan_started_ns = system_time_ns(std::time::SystemTime::now());
    let WalkResult {
        files: found,
        skipped_large,
    } = walk_with_skipped(&root)?;
    let mut store = match &options.db_path {
        Some(explicit) => {
            if std::fs::symlink_metadata(explicit).is_ok() {
                Some(Store::open(explicit)?)
            } else {
                crate::und_folder::refuse_links(explicit)?;
                None
            }
        }
        None => Store::open_existing_for_project(&root)?,
    };
    let db_path = match (&store, &options.db_path) {
        (Some(existing), _) => existing.path().to_path_buf(),
        (None, Some(explicit)) => explicit.clone(),
        (None, None) => Store::default_path(&root),
    };
    if found.is_empty() && store.is_none() {
        return Ok(ScanReport {
            files_total: 0,
            code_files: 0,
            reparsed: 0,
            unchanged: 0,
            removed: 0,
            nodes: 0,
            edges: 0,
            stats: ResolveStats::default(),
            unlinked: Vec::new(),
            files: Vec::new(),
            problems: Vec::new(),
            skipped_large,
            skipped_binary: Vec::new(),
            skipped_binary_reasons: Vec::new(),
            db_path,
            map_location: MapLocation::InProject,
            elapsed: started.elapsed(),
        });
    }
    if let Some(existing) = store.as_mut() {
        if !options.force && !need_unlinked && existing.can_fast_rescan() {
            if let Some(report) = try_fast_unchanged_scan(
                &root,
                &found,
                &skipped_large,
                existing,
                scan_started_ns,
                started,
                &db_path,
                progress,
                stop,
            )? {
                return Ok(report);
            }
        }
    }

    let previously_cached = match store.as_ref() {
        Some(existing) => existing.cached_files()?,
        None => std::collections::HashMap::new(),
    };
    let previously_cached_other = match store.as_ref() {
        Some(existing) => existing.cached_other_files()?,
        None => std::collections::HashMap::new(),
    };
    // With --force we pretend the cache is empty, so every file is read again.
    let empty = std::collections::HashMap::new();
    let empty_other: std::collections::HashMap<String, CachedOtherFile> =
        std::collections::HashMap::new();
    let (cached, cached_other, prev_scan_started_ns) = match store.as_ref() {
        Some(existing) if !options.force && existing.files_are_mine() => {
            let prev = existing
                .meta("scan_started_ns")?
                .and_then(|value| value.parse::<i64>().ok());
            (&previously_cached, &previously_cached_other, prev)
        }
        _ => (&empty, &empty_other, None),
    };

    // Check file size and mtime first; read and hash only files whose
    // stat entry is missing, newer than the last scan start, or changed.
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
            _ if stopped() => FileOutcome::Other {
                loc: None,
                read_from_disk: false,
            },
            FileClass::Code(lang, grammar) => {
                let outcome = process_code_file(
                    &root,
                    file,
                    lang,
                    grammar,
                    cached.get(&file.path),
                    prev_scan_started_ns,
                );
                let now = done.fetch_add(1, Ordering::Relaxed) + 1;
                if now.is_multiple_of(every) || now == total {
                    progress(ScanProgress::Reading { done: now, total });
                }
                FileOutcome::Code(outcome)
            }
            _ => {
                if let (Some(prev), Some(mtime_ns)) = (cached_other.get(&file.path), file.mtime_ns)
                {
                    if prev.size == file.size
                        && prev.mtime_ns == Some(mtime_ns)
                        && stat_safe(mtime_ns, prev_scan_started_ns)
                    {
                        return FileOutcome::Other {
                            loc: prev.loc,
                            read_from_disk: false,
                        };
                    }
                }
                let loc = if file.class == FileClass::Dataset {
                    dataset_line_estimate(&root.join(&file.path), &file.path)
                } else {
                    std::fs::read(root.join(&file.path))
                        .ok()
                        .map(|bytes| crate::extract::count_lines(&String::from_utf8_lossy(&bytes)))
                };
                FileOutcome::Other {
                    loc,
                    read_from_disk: true,
                }
            }
        })
        .collect();
    if stopped() {
        return Err(ScanStopped.into());
    }
    progress(ScanProgress::Linking);

    let mut kept_found: Vec<&FoundFile> = Vec::with_capacity(found.len());
    let mut project_files: Vec<ProjectFile> = Vec::with_capacity(found.len());
    let mut summaries = Vec::new();
    let mut problems = Vec::new();
    let mut skipped_binary = Vec::new();
    let mut skipped_binary_reasons = Vec::new();
    let mut hashes: Vec<Option<(String, bool, bool)>> = Vec::with_capacity(found.len());
    // The hash of the own lines of each definition, per file.
    let mut body_of: Vec<Vec<Option<String>>> = Vec::with_capacity(found.len());
    let mut notebook_visual_sync: Vec<(String, String, Vec<NotebookVisualInput>)> = Vec::new();
    let mut other_changed: Vec<OtherFileToSave<'_>> = Vec::new();
    for (file, outcome) in found.iter().zip(processed) {
        let mut facts = None;
        let mut hash = None;
        let mut loc = None;
        let mut body = Vec::new();
        match outcome {
            FileOutcome::Other {
                loc: other_loc,
                read_from_disk,
            } => {
                loc = other_loc;
                if read_from_disk {
                    let same = previously_cached_other.get(&file.path).is_some_and(|prev| {
                        prev.size == file.size
                            && prev.mtime_ns == file.mtime_ns
                            && prev.loc == other_loc
                    });
                    if !same {
                        other_changed.push(OtherFileToSave {
                            path: &file.path,
                            size: file.size,
                            mtime_ns: file.mtime_ns,
                            loc: other_loc,
                        });
                    }
                }
            }
            FileOutcome::Code(CodeOutcome::Binary(reason)) => {
                skipped_binary.push(file.path.clone());
                skipped_binary_reasons.push((file.path.clone(), reason));
                continue;
            }
            FileOutcome::Code(CodeOutcome::Failed(reason)) => {
                problems.push((file.path.clone(), reason))
            }
            FileOutcome::Code(CodeOutcome::Parsed(done)) => {
                if let FileClass::Code(lang, _) = file.class {
                    summaries.push(FileSummary {
                        path: file.path.clone(),
                        language: lang.as_str(),
                        symbols: done.facts.defs.len(),
                        imports: done.facts.imports.len(),
                        reparsed: done.reparsed,
                    });
                    if lang == Lang::Notebook && done.reparsed {
                        notebook_visual_sync.push((
                            file.path.clone(),
                            done.hash.clone(),
                            done.notebook_visuals,
                        ));
                    }
                }
                loc = done.facts.loc;
                hash = Some((done.hash, done.reparsed, done.read_from_disk));
                body = done.body_hashes;
                facts = Some(done.facts);
            }
        }
        kept_found.push(file);
        hashes.push(hash);
        body_of.push(body);
        project_files.push(ProjectFile {
            path: file.path.clone(),
            class: file.class,
            facts,
            loc,
        });
    }

    if project_files.is_empty() && store.is_none() {
        return Ok(ScanReport {
            files_total: 0,
            code_files: 0,
            reparsed: 0,
            unchanged: 0,
            removed: 0,
            nodes: 0,
            edges: 0,
            stats: ResolveStats::default(),
            unlinked: Vec::new(),
            files: Vec::new(),
            problems,
            skipped_large,
            skipped_binary,
            skipped_binary_reasons,
            db_path,
            map_location: MapLocation::InProject,
            elapsed: started.elapsed(),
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
    struct ChangedEntry<'a> {
        path: &'a str,
        hash: &'a str,
        lang: &'static str,
        facts_json: String,
        size: u64,
        mtime_ns: Option<i64>,
        body_hashes_json: String,
        symbols: usize,
        imports: usize,
    }
    struct StatEntry<'a> {
        path: &'a str,
        size: u64,
        mtime_ns: Option<i64>,
        body_hashes_json: String,
        symbols: usize,
        imports: usize,
    }
    let mut changed_owned: Vec<ChangedEntry<'_>> = Vec::new();
    let mut stat_owned: Vec<StatEntry<'_>> = Vec::new();
    for ((walked, file), (hash, body)) in kept_found
        .iter()
        .copied()
        .zip(&project_files)
        .zip(hashes.iter().zip(&body_of))
    {
        let (Some((hash, reparsed, _read_from_disk)), Some(facts)) = (hash, &file.facts) else {
            continue;
        };
        let FileClass::Code(lang, _) = file.class else {
            continue;
        };
        if *reparsed {
            changed_owned.push(ChangedEntry {
                path: &file.path,
                hash,
                lang: lang.as_str(),
                facts_json: serde_json::to_string(facts)?,
                size: walked.size,
                mtime_ns: walked.mtime_ns,
                body_hashes_json: serde_json::to_string(body)?,
                symbols: facts.defs.len(),
                imports: facts.imports.len(),
            });
        } else {
            let needs_stat = previously_cached.get(&file.path).is_some_and(|prev| {
                prev.size != Some(walked.size)
                    || prev.mtime_ns != walked.mtime_ns
                    || prev.body_hashes.is_none()
                    || prev.symbols.is_none()
                    || prev.imports.is_none()
            });
            if needs_stat {
                stat_owned.push(StatEntry {
                    path: &file.path,
                    size: walked.size,
                    mtime_ns: walked.mtime_ns,
                    body_hashes_json: serde_json::to_string(body)?,
                    symbols: facts.defs.len(),
                    imports: facts.imports.len(),
                });
            }
        }
    }
    let to_save: Vec<CachedCodeToSave<'_>> = changed_owned
        .iter()
        .map(|entry| CachedCodeToSave {
            path: entry.path,
            hash: entry.hash,
            lang: entry.lang,
            facts_json: &entry.facts_json,
            size: Some(entry.size),
            mtime_ns: entry.mtime_ns,
            body_hashes_json: Some(&entry.body_hashes_json),
            symbols: Some(entry.symbols),
            imports: Some(entry.imports),
        })
        .collect();
    let stat_updates: Vec<CodeStatToSave<'_>> = stat_owned
        .iter()
        .map(|entry| CodeStatToSave {
            path: entry.path,
            size: entry.size,
            mtime_ns: entry.mtime_ns,
            body_hashes_json: &entry.body_hashes_json,
            symbols: entry.symbols,
            imports: entry.imports,
        })
        .collect();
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
    let other_present: std::collections::HashSet<&str> = kept_found
        .iter()
        .filter(|f| !matches!(f.class, FileClass::Code(..)))
        .map(|f| f.path.as_str())
        .collect();
    let other_removed: Vec<String> = previously_cached_other
        .keys()
        .filter(|path| !other_present.contains(path.as_str()))
        .cloned()
        .collect();

    let code_files = project_files
        .iter()
        .filter(|f| matches!(f.class, FileClass::Code(..) | FileClass::OtherCode(_)))
        .count();
    let scan_summary_json = if problems.is_empty() && skipped_binary.is_empty() {
        Some(serde_json::to_string(&CachedScanSummary {
            und_version: env!("CARGO_PKG_VERSION").to_string(),
            extractor_version: EXTRACTOR_VERSION,
            files_total: project_files.len(),
            code_files,
            nodes: graph.nodes.len(),
            edges: graph.edges.len(),
            stats: stats.clone(),
        })?)
    } else {
        None
    };

    if stopped() {
        return Err(ScanStopped.into());
    }
    progress(ScanProgress::Saving);
    let mut store = match store {
        Some(existing) => existing,
        None => match &options.db_path {
            Some(explicit) => Store::open(explicit)?,
            None => Store::open_for_project(&root)?,
        },
    };
    let db_path = store.path().to_path_buf();
    let before = store.home_places()?;
    store.save_scan_cached(
        &ScanCacheSave {
            changed: &to_save,
            stat_updates: &stat_updates,
            removed: &removed,
            other_changed: &other_changed,
            other_removed: &other_removed,
            scan_started_ns,
            scan_summary_json: scan_summary_json.as_deref(),
        },
        &graph,
    )?;
    store.settle_home(&root, &before)?;

    // Sync automatically extracted Jupyter notebook plots & DataFrame tables
    // into the local visual store (preserving any user/agent-added visuals).
    let removed_notebooks: Vec<&String> = removed
        .iter()
        .filter(|path| matches!(classify(path), Some(FileClass::Code(Lang::Notebook, _))))
        .collect();
    if store.is_mine() && (!notebook_visual_sync.is_empty() || !removed_notebooks.is_empty()) {
        let owned_shelf = if shelf_override.is_none() {
            Shelf::person().ok()
        } else {
            None
        };
        let shelf = shelf_override.or(owned_shelf.as_ref());
        for gone in removed_notebooks {
            let res = match shelf {
                Some(shelf) => screens::remove_notebook_visuals(&store, shelf, gone).map(|_| ()),
                None => store.remove_notebook_visuals_for_file(gone).map(|_| ()),
            };
            if let Err(err) = res {
                problems.push((
                    gone.clone(),
                    format!("could not remove notebook visuals: {err}"),
                ));
            }
        }
        for (path, file_hash, visuals) in &notebook_visual_sync {
            if let Err(err) =
                screens::sync_notebook_visuals(&store, shelf, path, file_hash, visuals)
            {
                problems.push((
                    path.clone(),
                    format!("could not sync notebook visuals: {err}"),
                ));
            }
        }
    }

    let reparsed = summaries.iter().filter(|s| s.reparsed).count();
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
        skipped_binary,
        skipped_binary_reasons,
        db_path,
        map_location: store.map_location(),
        elapsed: started.elapsed(),
    })
}

/// Reads at most 64 KB of a text dataset (`.csv`/`.tsv`) to estimate its row
/// count without loading multi-megabyte data files into memory. Returns `None`
/// for binary columnar formats (`.parquet`/`.feather`).
fn dataset_line_estimate(path: &Path, rel_path: &str) -> Option<u32> {
    use std::io::Read;
    if crate::lang::is_binary_dataset(rel_path) {
        return None;
    }
    let meta = std::fs::metadata(path).ok()?;
    let mut file = std::fs::File::open(path).ok()?;
    let mut buf = vec![0u8; (meta.len().min(65_536)) as usize];
    let n = file.read(&mut buf).ok()?;
    if n == 0 {
        return Some(0);
    }
    let sample = &buf[..n];
    let newlines = sample.iter().filter(|&&b| b == b'\n').count() as u64;
    if meta.len() <= n as u64 {
        let lines = if sample.ends_with(b"\n") {
            newlines
        } else {
            newlines + 1
        };
        Some(lines.min(u32::MAX as u64) as u32)
    } else if newlines > 0 {
        let est = (newlines.saturating_mul(meta.len()) / n as u64).max(newlines);
        Some(est.min(u32::MAX as u64) as u32)
    } else {
        Some(1)
    }
}

fn process_code_file(
    root: &Path,
    file: &FoundFile,
    lang: Lang,
    grammar: crate::lang::Grammar,
    cached: Option<&CachedFile>,
    prev_scan_started_ns: Option<i64>,
) -> CodeOutcome {
    if let (Some(cached), Some(mtime_ns)) = (cached, file.mtime_ns) {
        if cached.size == Some(file.size)
            && cached.mtime_ns == Some(mtime_ns)
            && stat_safe(mtime_ns, prev_scan_started_ns)
        {
            if let Some(body_hashes) = &cached.body_hashes {
                if let Ok(facts) = serde_json::from_str::<FileFacts>(&cached.facts_json) {
                    return CodeOutcome::Parsed(Box::new(Processed {
                        hash: cached.hash.clone(),
                        facts,
                        body_hashes: body_hashes.clone(),
                        notebook_visuals: Vec::new(),
                        reparsed: false,
                        read_from_disk: false,
                    }));
                }
            }
        }
    }

    let bytes = match std::fs::read(root.join(&file.path)) {
        Ok(bytes) => bytes,
        Err(e) => return CodeOutcome::Failed(format!("could not read: {e}")),
    };
    let source = match as_utf8_source(&bytes) {
        Ok(source) => source,
        Err(reason) => return CodeOutcome::Binary(reason),
    };
    let hash = blake3::hash(&bytes).to_hex().to_string();

    if let Some(cached) = cached {
        if cached.hash == hash {
            if let Ok(facts) = serde_json::from_str::<FileFacts>(&cached.facts_json) {
                let body_hashes = match &cached.body_hashes {
                    Some(hashes) if hashes.len() == facts.defs.len() => hashes.clone(),
                    _ if lang == Lang::Notebook => stitch_python_source(source)
                        .map(|stitched| body_hashes(&stitched, &facts.defs))
                        .unwrap_or_else(|| vec![None; facts.defs.len()]),
                    _ => body_hashes(source, &facts.defs),
                };
                return CodeOutcome::Parsed(Box::new(Processed {
                    hash,
                    facts,
                    body_hashes,
                    notebook_visuals: Vec::new(),
                    reparsed: false,
                    read_from_disk: true,
                }));
            }
        }
    }

    let (facts, body_hashes, notebook_visuals) = if lang == Lang::Notebook {
        match extract_notebook(source) {
            Ok(extracted) => {
                let (facts, stitched, visuals) = extracted.into_visual_inputs(&file.path);
                let hashes = body_hashes(&stitched, &facts.defs);
                (facts, hashes, visuals)
            }
            Err(e) => return CodeOutcome::Failed(format!("could not parse notebook: {e}")),
        }
    } else {
        match extract(grammar, source) {
            Ok(facts) => {
                let hashes = body_hashes(source, &facts.defs);
                (facts, hashes, Vec::new())
            }
            Err(e) => return CodeOutcome::Failed(format!("could not parse: {e}")),
        }
    };
    CodeOutcome::Parsed(Box::new(Processed {
        hash,
        facts,
        body_hashes,
        notebook_visuals,
        reparsed: true,
        read_from_disk: true,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, SystemTime};

    fn temp_dir(label: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("und-scan-{label}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn write_with_mtime(path: &Path, content: &str, mtime: SystemTime) {
        std::fs::write(path, content).unwrap();
        let file = std::fs::File::options().write(true).open(path).unwrap();
        file.set_modified(mtime).unwrap();
    }

    #[test]
    fn unchanged_rescan_skips_reading_when_stat_matches() {
        let root = temp_dir("stat-hit");
        let old = SystemTime::now() - Duration::from_secs(10);
        write_with_mtime(
            &root.join("a.ts"),
            "export function alpha() { return 1; }\n",
            old,
        );
        write_with_mtime(&root.join("notes.md"), "hello\nworld\n", old);

        let first = scan(&ScanOptions {
            root: root.clone(),
            db_path: None,
            force: false,
        })
        .unwrap();
        assert_eq!(first.reparsed, 1);

        // Overwrite with same byte count and restore old mtime: a scan
        // that uses the stat cache sees identical (size, mtime) and does
        // not read or reparse the file.
        write_with_mtime(
            &root.join("a.ts"),
            "export function omega() { return 2; }\n",
            old,
        );

        let second = scan(&ScanOptions {
            root: root.clone(),
            db_path: None,
            force: false,
        })
        .unwrap();
        assert_eq!(second.reparsed, 0);
        let store = Store::open(&Store::default_path(&root)).unwrap();
        assert!(!store.find_nodes("alpha").unwrap().is_empty());
        assert!(store.find_nodes("omega").unwrap().is_empty());
        drop(store);

        // With --force the stat cache is ignored and the edit is seen.
        let forced = scan(&ScanOptions {
            root: root.clone(),
            db_path: None,
            force: true,
        })
        .unwrap();
        assert_eq!(forced.reparsed, 1);
        let store = Store::open(&Store::default_path(&root)).unwrap();
        assert!(!store.find_nodes("omega").unwrap().is_empty());
        drop(store);

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn same_length_edit_with_newer_mtime_or_same_second_is_caught() {
        let root = temp_dir("stat-miss");
        let old = SystemTime::now() - Duration::from_secs(10);
        write_with_mtime(
            &root.join("a.ts"),
            "export function alpha() { return 1; }\n",
            old,
        );

        scan(&ScanOptions {
            root: root.clone(),
            db_path: None,
            force: false,
        })
        .unwrap();

        // Normal write updates mtime, catching same-length edit.
        let newer = SystemTime::now() - Duration::from_secs(2);
        write_with_mtime(
            &root.join("a.ts"),
            "export function omega() { return 2; }\n",
            newer,
        );
        let second = scan(&ScanOptions {
            root: root.clone(),
            db_path: None,
            force: false,
        })
        .unwrap();
        assert_eq!(second.reparsed, 1);
        let store = Store::open(&Store::default_path(&root)).unwrap();
        assert!(!store.find_nodes("omega").unwrap().is_empty());
        drop(store);

        // Coarse whole-second mtime inside the same second as the scan start
        // is treated as unsafe to trust without hashing.
        let now_secs = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_secs();
        let whole_second = SystemTime::UNIX_EPOCH + Duration::from_secs(now_secs);
        write_with_mtime(
            &root.join("a.ts"),
            "export function gamma() { return 3; }\n",
            whole_second,
        );
        scan(&ScanOptions {
            root: root.clone(),
            db_path: None,
            force: false,
        })
        .unwrap();
        write_with_mtime(
            &root.join("a.ts"),
            "export function delta() { return 4; }\n",
            whole_second,
        );
        let third = scan(&ScanOptions {
            root: root.clone(),
            db_path: None,
            force: false,
        })
        .unwrap();
        assert_eq!(third.reparsed, 1);
        let store = Store::open(&Store::default_path(&root)).unwrap();
        assert!(!store.find_nodes("delta").unwrap().is_empty());
        drop(store);

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn old_db_without_stat_columns_upgrades_and_populates_cache() {
        let root = temp_dir("stat-upgrade");
        let old = SystemTime::now() - Duration::from_secs(10);
        write_with_mtime(
            &root.join("a.ts"),
            "export function alpha() { return 1; }\n",
            old,
        );
        write_with_mtime(&root.join("notes.md"), "one\ntwo\n", old);

        scan(&ScanOptions {
            root: root.clone(),
            db_path: None,
            force: false,
        })
        .unwrap();

        // Simulate a database from before stat columns existed.
        {
            let conn = rusqlite::Connection::open(Store::default_path(&root)).unwrap();
            conn.execute_batch(
                "ALTER TABLE files DROP COLUMN size;
                 ALTER TABLE files DROP COLUMN mtime_ns;
                 ALTER TABLE files DROP COLUMN body_hashes;
                 ALTER TABLE files DROP COLUMN symbols;
                 ALTER TABLE files DROP COLUMN imports;
                 DROP TABLE other_files;
                 DELETE FROM meta WHERE key IN ('scan_started_ns', 'scan_summary');",
            )
            .unwrap();
        }

        // First scan after upgrade hashes once (without reparsing) and fills the cache.
        let upgraded = scan(&ScanOptions {
            root: root.clone(),
            db_path: None,
            force: false,
        })
        .unwrap();
        assert_eq!(upgraded.reparsed, 0);

        let store = Store::open(&Store::default_path(&root)).unwrap();
        let cached = store.cached_files().unwrap();
        let entry = cached.get("a.ts").unwrap();
        assert!(entry.size.is_some());
        assert!(entry.mtime_ns.is_some());
        assert!(entry.body_hashes.is_some());
        assert!(store.cached_other_files().unwrap().contains_key("notes.md"));
        drop(store);

        // Subsequent unchanged scan skips reading with stat cache populated.
        write_with_mtime(
            &root.join("a.ts"),
            "export function omega() { return 2; }\n",
            old,
        );
        let cached_hit = scan(&ScanOptions {
            root: root.clone(),
            db_path: None,
            force: false,
        })
        .unwrap();
        assert_eq!(cached_hit.reparsed, 0);

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn non_code_other_files_stat_cache_and_force_refresh() {
        let root = temp_dir("stat-other");
        let old = SystemTime::now() - Duration::from_secs(10);
        write_with_mtime(
            &root.join("a.ts"),
            "export function alpha() { return 1; }\n",
            old,
        );
        write_with_mtime(&root.join("notes.md"), "one\ntwo\n", old);

        scan(&ScanOptions {
            root: root.clone(),
            db_path: None,
            force: false,
        })
        .unwrap();

        // Same byte size and mtime on non-code file: stat cache keeps old loc (2).
        write_with_mtime(&root.join("notes.md"), "123\n4\n56", old);
        scan(&ScanOptions {
            root: root.clone(),
            db_path: None,
            force: false,
        })
        .unwrap();
        let store = Store::open(&Store::default_path(&root)).unwrap();
        assert_eq!(
            store
                .cached_other_files()
                .unwrap()
                .get("notes.md")
                .unwrap()
                .loc,
            Some(2)
        );
        drop(store);

        // --force re-reads non-code file and updates its loc to 3.
        scan(&ScanOptions {
            root: root.clone(),
            db_path: None,
            force: true,
        })
        .unwrap();
        let store = Store::open(&Store::default_path(&root)).unwrap();
        assert_eq!(
            store
                .cached_other_files()
                .unwrap()
                .get("notes.md")
                .unwrap()
                .loc,
            Some(3)
        );
        drop(store);

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn unchanged_fast_path_matches_full_scan_and_invalidates_on_changes() {
        let root = temp_dir("fast-path");
        let old = SystemTime::now() - Duration::from_secs(10);
        write_with_mtime(
            &root.join("a.ts"),
            "export function alpha() { return 1; }\n",
            old,
        );
        write_with_mtime(&root.join("notes.md"), "one\ntwo\n", old);

        let full = scan(&ScanOptions {
            root: root.clone(),
            db_path: None,
            force: true,
        })
        .unwrap();
        let fast = scan(&ScanOptions {
            root: root.clone(),
            db_path: None,
            force: false,
        })
        .unwrap();

        assert_eq!(fast.files_total, full.files_total);
        assert_eq!(fast.code_files, full.code_files);
        assert_eq!(fast.nodes, full.nodes);
        assert_eq!(fast.edges, full.edges);
        assert_eq!(fast.reparsed, 0);
        assert_eq!(fast.unchanged, full.files.len());
        assert_eq!(fast.files.len(), full.files.len());
        assert_eq!(fast.files[0].symbols, full.files[0].symbols);
        assert_eq!(fast.files[0].imports, full.files[0].imports);
        assert_eq!(
            fast.stats.get("typescript").map(|s| s.symbols),
            full.stats.get("typescript").map(|s| s.symbols)
        );

        // Adding a file invalidates the fast path.
        write_with_mtime(
            &root.join("b.ts"),
            "export function beta() { return 2; }\n",
            old,
        );
        let added = scan(&ScanOptions {
            root: root.clone(),
            db_path: None,
            force: false,
        })
        .unwrap();
        assert_eq!(added.reparsed, 1);
        assert_eq!(added.files_total, 3);

        // Removing a file invalidates the fast path.
        std::fs::remove_file(root.join("b.ts")).unwrap();
        let removed = scan(&ScanOptions {
            root: root.clone(),
            db_path: None,
            force: false,
        })
        .unwrap();
        assert_eq!(removed.removed, 1);
        assert_eq!(removed.files_total, 2);

        // Dropping `nodes.body_hash` triggers migration (forgets graph hash),
        // bypassing the fast path until nodes are repopulated.
        {
            let conn = rusqlite::Connection::open(Store::default_path(&root)).unwrap();
            conn.execute("ALTER TABLE nodes DROP COLUMN body_hash", [])
                .unwrap();
        }
        let migrated = scan(&ScanOptions {
            root: root.clone(),
            db_path: None,
            force: false,
        })
        .unwrap();
        assert_eq!(migrated.reparsed, 0);
        let store = Store::open(&Store::default_path(&root)).unwrap();
        assert!(store.has_graph_hash().unwrap());
        drop(store);

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn scan_with_unlinked_returns_unlinked_refs_on_unchanged_rescan() {
        let root = temp_dir("fast-unlinked");
        let old = SystemTime::now() - Duration::from_secs(10);
        write_with_mtime(
            &root.join("a.ts"),
            "export function helper() { return 1; }\n",
            old,
        );
        write_with_mtime(
            &root.join("b.ts"),
            "export function caller() { return helper(); }\n",
            old,
        );

        let first = scan(&ScanOptions {
            root: root.clone(),
            db_path: None,
            force: false,
        })
        .unwrap();
        assert!(!first.unlinked.is_empty());

        let unchanged = scan_with_unlinked(&ScanOptions {
            root: root.clone(),
            db_path: None,
            force: false,
        })
        .unwrap();
        assert_eq!(unchanged.unlinked.len(), first.unlinked.len());

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn fast_path_rebuilds_when_und_or_extractor_version_changes() {
        let root = temp_dir("fast-version");
        let old = SystemTime::now() - Duration::from_secs(10);
        write_with_mtime(
            &root.join("a.ts"),
            "export function alpha() { return 1; }\n",
            old,
        );

        scan(&ScanOptions {
            root: root.clone(),
            db_path: None,
            force: false,
        })
        .unwrap();

        let db_path = Store::default_path(&root);
        // Simulate an older und version with the same EXTRACTOR_VERSION.
        {
            let store = Store::open(&db_path).unwrap();
            let raw = store.meta("scan_summary").unwrap().unwrap();
            let mut summary: serde_json::Value = serde_json::from_str(&raw).unwrap();
            summary["und_version"] = serde_json::Value::String("0.0.0-old".to_string());
            store
                .set_meta("scan_summary", &summary.to_string())
                .unwrap();
            store.set_meta("graph_hash", "stale-hash").unwrap();
        }
        let rebuilt = scan(&ScanOptions {
            root: root.clone(),
            db_path: None,
            force: false,
        })
        .unwrap();
        assert_eq!(rebuilt.reparsed, 0);
        {
            let store = Store::open(&db_path).unwrap();
            assert_ne!(
                store.meta("graph_hash").unwrap().as_deref(),
                Some("stale-hash")
            );
            let raw = store.meta("scan_summary").unwrap().unwrap();
            let summary: serde_json::Value = serde_json::from_str(&raw).unwrap();
            assert_eq!(
                summary["und_version"].as_str(),
                Some(env!("CARGO_PKG_VERSION"))
            );
        }

        // Simulate a stale EXTRACTOR_VERSION in scan_summary.
        {
            let store = Store::open(&db_path).unwrap();
            let raw = store.meta("scan_summary").unwrap().unwrap();
            let mut summary: serde_json::Value = serde_json::from_str(&raw).unwrap();
            summary["extractor_version"] = serde_json::json!(EXTRACTOR_VERSION.saturating_sub(1));
            store
                .set_meta("scan_summary", &summary.to_string())
                .unwrap();
            store.set_meta("graph_hash", "stale-hash-2").unwrap();
        }
        scan(&ScanOptions {
            root: root.clone(),
            db_path: None,
            force: false,
        })
        .unwrap();
        {
            let store = Store::open(&db_path).unwrap();
            assert_ne!(
                store.meta("graph_hash").unwrap().as_deref(),
                Some("stale-hash-2")
            );
            let raw = store.meta("scan_summary").unwrap().unwrap();
            let summary: serde_json::Value = serde_json::from_str(&raw).unwrap();
            assert_eq!(
                summary["extractor_version"].as_u64(),
                Some(u64::from(EXTRACTOR_VERSION))
            );
        }

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn stat_safe_requires_two_second_margin() {
        let prev = 10_000_000_000_i64;
        assert!(!stat_safe(prev - 1_500_000_000, Some(prev)));
        assert!(!stat_safe(prev - 2_000_000_000, Some(prev)));
        assert!(stat_safe(prev - 2_000_000_001, Some(prev)));
        assert!(!stat_safe(prev - 5_000_000_000, None));
    }

    #[test]
    fn unchanged_fast_path_reports_skipped_large_files() {
        let root = temp_dir("fast-skipped-large");
        let old = SystemTime::now() - Duration::from_secs(10);
        write_with_mtime(
            &root.join("a.ts"),
            "export function alpha() { return 1; }\n",
            old,
        );
        let huge_path = root.join("huge.ts");
        std::fs::write(&huge_path, vec![b'a'; 1_000_001]).unwrap();
        std::fs::File::options()
            .write(true)
            .open(&huge_path)
            .unwrap()
            .set_modified(old)
            .unwrap();

        let first = scan(&ScanOptions {
            root: root.clone(),
            db_path: None,
            force: false,
        })
        .unwrap();
        assert_eq!(first.skipped_large, vec!["huge.ts"]);

        let second = scan(&ScanOptions {
            root: root.clone(),
            db_path: None,
            force: false,
        })
        .unwrap();
        assert_eq!(second.reparsed, 0);
        assert_eq!(second.skipped_large, vec!["huge.ts"]);

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn skips_binary_code_files_with_nul_or_invalid_utf8() {
        let root = temp_dir("binary-code");
        std::fs::write(root.join("good.py"), "def greet():\n    return 1\n").unwrap();
        // File with NUL bytes in the first 8 KB.
        let mut with_nul = b"def fake():\n".to_vec();
        with_nul.push(0);
        with_nul.extend_from_slice(b"    return unknown_sym()\n");
        std::fs::write(root.join("nul_blob.py"), &with_nul).unwrap();
        // File with invalid UTF-8 bytes and no NUL bytes.
        std::fs::write(
            root.join("bad_utf8.py"),
            [0xff, 0xfe, b'd', b'e', b'f', 0x80],
        )
        .unwrap();

        let first = scan(&ScanOptions {
            root: root.clone(),
            db_path: None,
            force: false,
        })
        .unwrap();
        assert_eq!(first.files.len(), 1);
        assert_eq!(first.files[0].path, "good.py");
        assert_eq!(first.files_total, 1);
        assert_eq!(first.skipped_binary, vec!["bad_utf8.py", "nul_blob.py"]);
        assert_eq!(
            first.skipped_binary_reasons,
            vec![
                ("bad_utf8.py".to_string(), BinarySkipReason::InvalidUtf8),
                ("nul_blob.py".to_string(), BinarySkipReason::ContainsNulByte),
            ]
        );
        assert_eq!(
            BinarySkipReason::ContainsNulByte.as_str(),
            "contains NUL byte / binary"
        );
        assert_eq!(
            BinarySkipReason::InvalidUtf8.as_str(),
            "not valid UTF-8 text"
        );
        let py = first.stats.get("python").expect("python stats");
        assert_eq!(py.files, 1);
        assert_eq!(py.refs_outside, 0);

        // Rescan still reports the skipped binary files and does not parse them.
        let second = scan(&ScanOptions {
            root: root.clone(),
            db_path: None,
            force: false,
        })
        .unwrap();
        assert_eq!(second.skipped_binary, vec!["bad_utf8.py", "nul_blob.py"]);
        assert_eq!(second.files.len(), 1);

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn empty_or_binary_only_folder_does_not_create_graph_db() {
        let empty = temp_dir("empty-no-db");
        let report = scan(&ScanOptions {
            root: empty.clone(),
            db_path: None,
            force: false,
        })
        .unwrap();
        assert_eq!(report.files_total, 0);
        assert!(!empty.join(".und").exists());
        assert!(!report.db_path.exists());

        let binary_only = temp_dir("binary-only-no-db");
        std::fs::write(binary_only.join("blob.py"), [0_u8, 1, 2, 0xff, 0xfe]).unwrap();
        let bin_report = scan(&ScanOptions {
            root: binary_only.clone(),
            db_path: None,
            force: false,
        })
        .unwrap();
        assert_eq!(bin_report.files_total, 0);
        assert_eq!(bin_report.skipped_binary, vec!["blob.py"]);
        assert!(!binary_only.join(".und").exists());
        assert!(!bin_report.db_path.exists());

        let _ = std::fs::remove_dir_all(&empty);
        let _ = std::fs::remove_dir_all(&binary_only);
    }
}
