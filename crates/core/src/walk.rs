//! Finds the files of a project.

use std::io::Read;
use std::path::{Path, PathBuf};

use anyhow::Result;
use ignore::gitignore::{Gitignore, GitignoreBuilder};
use ignore::WalkBuilder;

use crate::lang::{classify, FileClass, Lang};

/// Files larger than this are skipped. Real source files are almost never
/// this big; generated bundles and data dumps often are.
const MAX_FILE_BYTES: u64 = 1_000_000;

/// Jupyter notebooks often embed base64-encoded PNG plots inside JSON and
/// routinely exceed 1 MB even for short analytical notebooks.
pub const MAX_NOTEBOOK_BYTES: u64 = 25_000_000;

/// Maximum byte size allowed for `class`, or `None` for dataset files whose
/// bodies are never loaded into memory during scanning.
fn max_bytes_for(class: FileClass) -> Option<u64> {
    match class {
        FileClass::Code(Lang::Notebook, _) => Some(MAX_NOTEBOOK_BYTES),
        FileClass::Dataset => None,
        _ => Some(MAX_FILE_BYTES),
    }
}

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

/// Files `und export` writes, or wrote: `und-map.html` came from the
/// HTML export of older versions. They describe the project and are not
/// part of it, so a later scan leaves them out.
const SKIP_FILES: &[&str] = &["und-map.html", "knowledge-graph.json"];

/// Standard header for `CACHEDIR.TAG` (Cache Directory Tagging Standard).
const CACHEDIR_TAG_SIGNATURE: &[u8] = b"Signature: 8a477f597d28d172789f06886806bc55";

/// True when `dir` contains a plain `CACHEDIR.TAG` file starting with the
/// Cache Directory Tagging Standard signature. Never follows symlinks.
fn has_cachedir_tag(dir: &Path) -> bool {
    let tag = dir.join("CACHEDIR.TAG");
    let Ok(meta) = std::fs::symlink_metadata(&tag) else {
        return false;
    };
    if !meta.is_file() {
        return false;
    }
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    crate::und_folder::no_follow(&mut options);
    let Ok(mut file) = options.open(&tag) else {
        return false;
    };
    let mut buf = [0u8; 43];
    file.read_exact(&mut buf).is_ok() && buf == CACHEDIR_TAG_SIGNATURE
}

/// True when `dir` is a custom Cargo build directory matching `target-*` that
/// holds Cargo artifacts (`.rustc_info.json`, `CACHEDIR.TAG`, `debug/`, or
/// `release/`). Legitimate source folders like `target-audience/` without
/// Cargo artifacts return `false`.
fn is_cargo_target_dir(dir: &Path) -> bool {
    let Some(name) = dir.file_name().and_then(|n| n.to_str()) else {
        return false;
    };
    if !name.starts_with("target-") {
        return false;
    }
    let has_file =
        |name: &str| std::fs::symlink_metadata(dir.join(name)).is_ok_and(|meta| meta.is_file());
    let has_dir =
        |name: &str| std::fs::symlink_metadata(dir.join(name)).is_ok_and(|meta| meta.is_dir());
    has_file(".rustc_info.json")
        || has_file("CACHEDIR.TAG")
        || has_dir("debug")
        || has_dir("release")
}

/// True when `dir` should be treated as a cache or custom build directory and
/// excluded from project scans and untracked change lists.
pub(crate) fn is_cache_or_build_dir(dir: &Path) -> bool {
    has_cachedir_tag(dir) || is_cargo_target_dir(dir)
}

#[derive(Debug, Clone)]
pub struct FoundFile {
    /// Path relative to the project root, always with `/` separators.
    pub path: String,
    pub class: FileClass,
    pub size: u64,
    pub mtime_ns: Option<i64>,
}

/// Converts a filesystem timestamp to nanoseconds since the Unix epoch.
pub(crate) fn system_time_ns(time: std::time::SystemTime) -> Option<i64> {
    match time.duration_since(std::time::UNIX_EPOCH) {
        Ok(d) => i64::try_from(d.as_nanos()).ok(),
        Err(err) => {
            let d = err.duration();
            i64::try_from(d.as_nanos())
                .ok()
                .and_then(|n| n.checked_neg())
        }
    }
}

/// What `walk_with_skipped` found in a project folder.
#[derive(Debug, Clone, Default)]
pub struct WalkResult {
    pub files: Vec<FoundFile>,
    /// Files belonging to the project's languages/configs that exceeded
    /// their per-class size limit (`MAX_FILE_BYTES`, or `MAX_NOTEBOOK_BYTES`
    /// for `.ipynb`) and were left out.
    pub skipped_large: Vec<String>,
}

/// Walk `root` and return every file that belongs in the graph, sorted by
/// path. Respects `.gitignore`.
pub fn walk(root: &Path) -> Result<Vec<FoundFile>> {
    Ok(walk_with_skipped(root)?.files)
}

/// Builds a directory walker for a project at `root` using the scan's
/// ignore rules: skips hidden files and folders, respects `.gitignore`
/// even outside a git repository, never follows links, and skips
/// `SKIP_DIRS` and `SKIP_FILES`.
pub(crate) fn project_walker(root: &Path) -> ignore::Walk {
    WalkBuilder::new(root)
        .hidden(true) // skip dot-files and dot-folders
        .git_ignore(true)
        .require_git(false) // honor .gitignore even outside a git repo
        .follow_links(false)
        .filter_entry(|entry| {
            if entry.depth() == 0 {
                return true;
            }
            let name = entry.file_name().to_string_lossy();
            if SKIP_DIRS.contains(&name.as_ref()) || SKIP_FILES.contains(&name.as_ref()) {
                return false;
            }
            if entry.file_type().is_some_and(|ft| ft.is_dir())
                && is_cache_or_build_dir(entry.path())
            {
                return false;
            }
            true
        })
        .build()
}

/// Walk `root`, returning both kept files and any classified files left out
/// because they exceed their per-class size limit (`MAX_FILE_BYTES`, or
/// `MAX_NOTEBOOK_BYTES` for `.ipynb`).
pub fn walk_with_skipped(root: &Path) -> Result<WalkResult> {
    let mut found = Vec::new();
    let mut skipped_large = Vec::new();

    let walker = project_walker(root);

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
        let (size, mtime_ns) = match entry.metadata() {
            Ok(metadata) => {
                if let Some(limit) = max_bytes_for(class) {
                    if metadata.len() > limit {
                        skipped_large.push(path);
                        continue;
                    }
                }
                let mtime_ns = metadata.modified().ok().and_then(system_time_ns);
                (metadata.len(), mtime_ns)
            }
            Err(_) => (0, None),
        };
        found.push(FoundFile {
            path,
            class,
            size,
            mtime_ns,
        });
    }

    found.sort_by(|a, b| a.path.cmp(&b.path));
    skipped_large.sort();
    Ok(WalkResult {
        files: found,
        skipped_large,
    })
}

/// Says whether one path belongs to the project's map, without a walk
/// over the project. For a program that hears of single files, like the
/// desktop app when a file is saved.
///
/// It follows the rules of `walk`: no hidden files and folders, none of
/// the folders that are never the project's own code, only kinds of
/// files the map shows, and nothing the project's `.gitignore` leaves
/// out. It reads the `.gitignore` at the top of the project and
/// `.git/info/exclude`. A `.gitignore` deeper in the project is not
/// read here, so a file it leaves out counts as the project's; the scan
/// is what decides in the end.
pub struct Belongs {
    root: PathBuf,
    ignores: Gitignore,
}

impl Belongs {
    pub fn of(root: &Path) -> Self {
        let mut builder = GitignoreBuilder::new(root);
        // A file that is not there, or a line that cannot be read, is
        // left out: the other lines still hold.
        let _ = builder.add(root.join(".gitignore"));
        let _ = builder.add(root.join(".git").join("info").join("exclude"));
        Self {
            root: root.to_path_buf(),
            ignores: builder.build().unwrap_or_else(|_| Gitignore::empty()),
        }
    }

    /// The path as the map writes it: from the top of the project, with
    /// `/` between folders. `None` for a path outside the project.
    pub fn path_of(&self, absolute: &Path) -> Option<String> {
        let relative = absolute.strip_prefix(&self.root).ok()?;
        let path = to_posix(relative);
        (!path.is_empty()).then_some(path)
    }

    /// `true` for a file the map would show, if it is there.
    pub fn file(&self, path: &str) -> bool {
        let name = path.rsplit('/').next().unwrap_or(path);
        !SKIP_FILES.contains(&name) && classify(path).is_some() && self.inside(path, false)
    }

    /// `true` for a folder whose files the map would show.
    pub fn folder(&self, path: &str) -> bool {
        self.inside(path, true)
    }

    fn inside(&self, path: &str, is_folder: bool) -> bool {
        let skipped = path
            .split('/')
            .any(|part| part.starts_with('.') || SKIP_DIRS.contains(&part));
        if skipped
            || self
                .ignores
                .matched_path_or_any_parents(path, is_folder)
                .is_ignore()
        {
            return false;
        }
        let mut cursor = self.root.clone();
        let parts: Vec<&str> = path.split('/').collect();
        let dir_count = if is_folder {
            parts.len()
        } else {
            parts.len().saturating_sub(1)
        };
        for part in &parts[..dir_count] {
            cursor.push(part);
            if is_cache_or_build_dir(&cursor) {
                return false;
            }
        }
        true
    }
}

/// Windows uses `\` between folders. We store `/` everywhere so that a graph
/// made on one system reads the same on another.
pub(crate) fn to_posix(path: &Path) -> String {
    path.components()
        .map(|c| c.as_os_str().to_string_lossy())
        .collect::<Vec<_>>()
        .join("/")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_path_is_judged_like_the_walk_judges_it() {
        let root = std::env::temp_dir().join(format!("und-belongs-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("src")).unwrap();
        std::fs::create_dir_all(root.join("gen")).unwrap();
        std::fs::create_dir_all(root.join("node_modules/lib")).unwrap();
        std::fs::write(root.join(".gitignore"), "gen/\n*.min.js\n").unwrap();
        for file in [
            "src/cart.ts",
            "src/cart.min.js",
            "src/notes.xyz",
            "gen/api.ts",
            "node_modules/lib/index.js",
            "und-map.html",
        ] {
            std::fs::write(root.join(file), "export const a = 1;\n").unwrap();
        }

        let belongs = Belongs::of(&root);
        let walked: Vec<String> = walk(&root).unwrap().into_iter().map(|f| f.path).collect();
        assert_eq!(walked, ["src/cart.ts"]);
        for file in [
            "src/cart.ts",
            "src/cart.min.js",
            "src/notes.xyz",
            "gen/api.ts",
            "node_modules/lib/index.js",
            "und-map.html",
            ".und/graph.db",
            ".git/index",
        ] {
            assert_eq!(
                belongs.file(file),
                walked.iter().any(|w| w == file),
                "{file}"
            );
        }
        // A file that is not there yet is judged by its path alone.
        assert!(belongs.file("src/new/coupon.ts"));
        assert!(belongs.folder("src/new"));
        assert!(!belongs.folder("gen"));
        assert!(!belongs.folder("node_modules/lib"));
        assert!(!belongs.folder(".git/refs"));

        assert_eq!(
            belongs
                .path_of(&root.join("src").join("cart.ts"))
                .as_deref(),
            Some("src/cart.ts")
        );
        assert_eq!(belongs.path_of(&root), None);
        assert_eq!(belongs.path_of(Path::new("/somewhere/else.ts")), None);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn walk_with_skipped_records_files_over_max_size() {
        let root = std::env::temp_dir().join(format!("und-walk-large-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("src")).unwrap();
        std::fs::write(root.join("src/a.ts"), "export const a = 1;\n").unwrap();
        std::fs::write(
            root.join("huge.ts"),
            vec![b'a'; (MAX_FILE_BYTES as usize) + 1],
        )
        .unwrap();
        // Unclassified binary files are already ignored rather than reported as large code.
        std::fs::write(
            root.join("blob.bin"),
            vec![0_u8; (MAX_FILE_BYTES as usize) + 1],
        )
        .unwrap();

        let result = walk_with_skipped(&root).unwrap();
        let kept: Vec<&str> = result.files.iter().map(|f| f.path.as_str()).collect();
        assert_eq!(kept, ["src/a.ts"]);
        assert_eq!(result.skipped_large, ["huge.ts"]);

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn walk_skips_cachedir_tag_and_custom_cargo_target_dirs() {
        let root = std::env::temp_dir().join(format!("und-walk-cache-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("src")).unwrap();
        std::fs::create_dir_all(root.join("my-cache/nested")).unwrap();
        std::fs::create_dir_all(root.join("bogus-tag")).unwrap();
        std::fs::create_dir_all(root.join("target-gemini/debug/build")).unwrap();
        std::fs::create_dir_all(root.join("target-alt")).unwrap();
        std::fs::create_dir_all(root.join("target-audience")).unwrap();

        std::fs::write(root.join("src/lib.rs"), "pub fn ok() {}\n").unwrap();
        std::fs::write(
            root.join("my-cache/CACHEDIR.TAG"),
            "Signature: 8a477f597d28d172789f06886806bc55\n# created by tool\n",
        )
        .unwrap();
        std::fs::write(root.join("my-cache/nested/gen.rs"), "pub fn gen() {}\n").unwrap();
        // A CACHEDIR.TAG without the standard signature does not exclude the folder.
        std::fs::write(root.join("bogus-tag/CACHEDIR.TAG"), "not a real tag\n").unwrap();
        std::fs::write(root.join("bogus-tag/kept.rs"), "pub fn kept() {}\n").unwrap();
        // Custom Cargo target dirs with `debug/` or `.rustc_info.json` are excluded.
        std::fs::write(
            root.join("target-gemini/debug/build/out.rs"),
            "pub fn artifact() {}\n",
        )
        .unwrap();
        std::fs::write(root.join("target-alt/.rustc_info.json"), "{}\n").unwrap();
        std::fs::write(root.join("target-alt/tmp.rs"), "pub fn tmp() {}\n").unwrap();
        // Legitimate source folder named `target-*` with no Cargo artifacts is kept.
        std::fs::write(
            root.join("target-audience/index.ts"),
            "export const audience = 1;\n",
        )
        .unwrap();

        let walked: Vec<String> = walk(&root).unwrap().into_iter().map(|f| f.path).collect();
        assert_eq!(
            walked,
            [
                "bogus-tag/kept.rs",
                "src/lib.rs",
                "target-audience/index.ts",
            ]
        );

        let belongs = Belongs::of(&root);
        assert!(belongs.file("src/lib.rs"));
        assert!(belongs.file("target-audience/index.ts"));
        assert!(!belongs.file("my-cache/nested/gen.rs"));
        assert!(!belongs.folder("my-cache"));
        assert!(!belongs.file("target-gemini/debug/build/out.rs"));
        assert!(!belongs.folder("target-gemini"));
        assert!(!belongs.file("target-alt/tmp.rs"));

        let _ = std::fs::remove_dir_all(&root);
    }
}
