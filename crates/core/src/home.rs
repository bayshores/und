//! Which project folder a map belongs to (#398).
//!
//! The seal of a map (`trust.rs`) binds its id and, once a scan of the
//! person ran, its home: the project folder, and where the folder is in
//! git, the first commit of its history and the folder's place inside the
//! repository. A `.und` folder copied from one of the person's projects
//! into another then no longer fits its seal there, so nothing in it is
//! shown as the second project's own.
//!
//! A moved or renamed project is the same project. When the folder moved,
//! the map is bound to the new place without a word if git says it is the
//! same repository and the same place inside it, and it stays another
//! project's when git says the histories differ (two projects made from
//! one template). Otherwise (no git on one of the two sides, or another
//! place in the same repository), the code decides after the next scan:
//! when at least half of the places the map names (the functions, files,
//! stops and notes of its features, else its files) are in the new scan,
//! it is the same project.
//! Nothing is ever deleted on that guess.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::store::DATA_DIR;

/// The folder a map was made for.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Home {
    /// The project folder, as the system names it in full.
    pub path: String,
    /// The first commits of the repository's history (more than one when
    /// histories were joined), sorted and joined with commas. `None`
    /// outside git or without a commit.
    #[serde(default)]
    pub git_root: Option<String>,
    /// The folder's place inside the repository, "" at its top.
    #[serde(default)]
    pub git_sub: Option<String>,
}

impl Home {
    /// The home of the project in `root`. Runs git twice.
    pub(crate) fn of(root: &Path) -> Home {
        let git = |args: &[&str]| crate::impact::git(root, args).ok();
        let git_root = git(&["rev-list", "--max-parents=0", "HEAD"])
            .map(|text| {
                let mut roots: Vec<&str> = text.split_whitespace().collect();
                roots.sort_unstable();
                roots.join(",")
            })
            .filter(|roots| !roots.is_empty());
        let git_sub = git_root
            .as_ref()
            .and_then(|_| git(&["rev-parse", "--show-prefix"]))
            .map(|prefix| prefix.trim().trim_end_matches('/').to_string());
        Home {
            path: path_text(root),
            git_root,
            git_sub,
        }
    }

    /// The text kept in `meta` and sealed.
    pub(crate) fn text(&self) -> String {
        serde_json::to_string(self).expect("a home is always written")
    }

    pub(crate) fn from_text(text: &str) -> Option<Home> {
        serde_json::from_str(text).ok()
    }

    /// What git says: `Some(true)` for the same repository and the same
    /// place in it, `Some(false)` for two repositories with another
    /// history, `None` when it cannot tell (one side is not in git, or the
    /// place in the same repository changed).
    pub(crate) fn same_in_git(&self, other: &Home) -> Option<bool> {
        match (&self.git_root, &other.git_root) {
            (Some(a), Some(b)) if a != b => Some(false),
            (Some(_), Some(_)) if self.git_sub == other.git_sub => Some(true),
            _ => None,
        }
    }
}

/// `root` as the system names it in full, as text.
pub(crate) fn path_text(root: &Path) -> String {
    root.canonicalize()
        .unwrap_or_else(|_| root.to_path_buf())
        .to_string_lossy()
        .into_owned()
}

/// The project folder of a map at `<root>/.und/<file>`; `None` for a map
/// kept anywhere else (a test, `--db`), which is not bound to a folder.
pub(crate) fn root_of(db_path: &Path) -> Option<PathBuf> {
    let dir = db_path.parent()?;
    if dir.file_name()? != DATA_DIR {
        return None;
    }
    Some(dir.parent()?.to_path_buf())
}
