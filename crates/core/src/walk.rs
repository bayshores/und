//! Finds the files of a project.

use std::path::Path;

use anyhow::Result;
use ignore::WalkBuilder;

use crate::lang::{classify, FileClass};

/// Files larger than this are skipped. Real source files are almost never
/// this big; generated bundles and data dumps often are.
const MAX_FILE_BYTES: u64 = 1_000_000;

/// Folders that are never part of the project's own code, even when the
/// project has no `.gitignore`.
const SKIP_DIRS: &[&str] = &[
    ".git",
    ".und",
    ".ua",
    "node_modules",
    "target",
    "dist",
    "build",
    "out",
    ".next",
    ".venv",
    "venv",
    "__pycache__",
    "vendor",
    "coverage",
];

/// Files `und export` writes. They describe the project and are not part
/// of it, so a later scan leaves them out.
const SKIP_FILES: &[&str] = &["und-map.html", "knowledge-graph.json"];

#[derive(Debug, Clone)]
pub struct FoundFile {
    /// Path relative to the project root, always with `/` separators.
    pub path: String,
    pub class: FileClass,
}

/// Walk `root` and return every file that belongs in the graph, sorted by
/// path. Respects `.gitignore`.
pub fn walk(root: &Path) -> Result<Vec<FoundFile>> {
    let mut found = Vec::new();

    let walker = WalkBuilder::new(root)
        .hidden(true) // skip dot-files and dot-folders
        .git_ignore(true)
        .require_git(false) // honor .gitignore even outside a git repo
        .filter_entry(|entry| {
            let name = entry.file_name().to_string_lossy();
            !SKIP_DIRS.contains(&name.as_ref()) && !SKIP_FILES.contains(&name.as_ref())
        })
        .build();

    for entry in walker {
        let Ok(entry) = entry else { continue };
        let Some(file_type) = entry.file_type() else {
            continue;
        };
        if !file_type.is_file() {
            continue;
        }
        let Ok(relative) = entry.path().strip_prefix(root) else {
            continue;
        };
        let path = to_posix(relative);
        let Some(class) = classify(&path) else {
            continue;
        };
        if let Ok(metadata) = entry.metadata() {
            if metadata.len() > MAX_FILE_BYTES {
                continue;
            }
        }
        found.push(FoundFile { path, class });
    }

    found.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(found)
}

/// Windows uses `\` between folders. We store `/` everywhere so that a graph
/// made on one system reads the same on another.
fn to_posix(path: &Path) -> String {
    path.components()
        .map(|c| c.as_os_str().to_string_lossy())
        .collect::<Vec<_>>()
        .join("/")
}
