//! Pins: the files and folders a person marked "Start here" for their
//! coding agent. `und pack` lists a pinned file first and gives what it
//! links to a better place.
//!
//! A pin is a hint. It changes what und hands to the agent; it does not
//! stop the agent from reading any other file with its own tools.
//!
//! The pins of a project are the file `.und/pins.json` inside it. It
//! never leaves the computer, and git ignores the `.und` folder.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use crate::store::DATA_DIR;

/// What is written to `pins.json`.
#[derive(Debug, Default, Serialize, Deserialize)]
struct PinsFile {
    #[serde(default)]
    pins: Vec<String>,
}

/// The pinned files and folders of one project, as the map writes
/// them: relative to the project, with `/`. A folder ends with `/`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Pins {
    paths: BTreeSet<String>,
}

impl Pins {
    /// Where the pins of the project in `root` are kept.
    pub fn default_path(root: &Path) -> PathBuf {
        root.join(DATA_DIR).join("pins.json")
    }

    /// The pins of the project in `root`. A project without the file
    /// has none.
    pub fn load(root: &Path) -> Result<Pins> {
        let path = Pins::default_path(root);
        let text = match std::fs::read_to_string(&path) {
            Ok(text) => text,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(Pins::default()),
            Err(err) => {
                return Err(err).with_context(|| format!("could not read {}", path.display()))
            }
        };
        let file: PinsFile = serde_json::from_str(&text)
            .with_context(|| format!("{} is not a list of pins", path.display()))?;
        Ok(Pins {
            paths: file.pins.into_iter().collect(),
        })
    }

    /// Writes the pins. The file is written beside its place first and
    /// then moved there, so a reader never sees half of it.
    pub fn save(&self, root: &Path) -> Result<()> {
        let path = Pins::default_path(root);
        if self.paths.is_empty() {
            return match std::fs::remove_file(&path) {
                Err(err) if err.kind() != std::io::ErrorKind::NotFound => {
                    Err(err).with_context(|| format!("could not remove {}", path.display()))
                }
                _ => Ok(()),
            };
        }
        if let Some(folder) = path.parent() {
            std::fs::create_dir_all(folder)
                .with_context(|| format!("could not make {}", folder.display()))?;
            // Keep our data out of the user's git history, as the map does.
            let ignore_file = folder.join(".gitignore");
            if !ignore_file.exists() {
                let _ = std::fs::write(&ignore_file, "*\n");
            }
        }
        let file = PinsFile {
            pins: self.paths.iter().cloned().collect(),
        };
        let beside = path.with_extension("json.new");
        std::fs::write(&beside, serde_json::to_string_pretty(&file)? + "\n")
            .with_context(|| format!("could not write {}", beside.display()))?;
        std::fs::rename(&beside, &path)
            .with_context(|| format!("could not write {}", path.display()))
    }

    /// Pins a file or folder. `false` when it was pinned already.
    pub fn add(&mut self, path: &str) -> bool {
        self.paths.insert(path.to_string())
    }

    /// Takes a pin away. `false` when there was none.
    pub fn remove(&mut self, path: &str) -> bool {
        self.paths.remove(path)
    }

    pub fn contains(&self, path: &str) -> bool {
        self.paths.contains(path)
    }

    pub fn is_empty(&self) -> bool {
        self.paths.is_empty()
    }

    /// In the order of their paths.
    pub fn list(&self) -> Vec<String> {
        self.paths.iter().cloned().collect()
    }
}

/// `true` when the file `path` lies in the pinned folder `folder`
/// (which ends with `/`). The folder `/` is the project's own folder:
/// it holds the files that lie in no other folder.
pub fn in_pinned_folder(path: &str, folder: &str) -> bool {
    if folder == "/" {
        !path.contains('/')
    } else {
        path.starts_with(folder)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pins_are_kept_in_the_projects_data_folder_and_read_back() {
        let root = std::env::temp_dir().join(format!("und-pins-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();

        // A project without the file has no pins.
        assert!(Pins::load(&root).unwrap().is_empty());

        let mut pins = Pins::default();
        assert!(pins.add("src/cart.ts"));
        assert!(pins.add("src/api/"));
        assert!(!pins.add("src/cart.ts"));
        pins.save(&root).unwrap();
        assert!(Pins::default_path(&root).starts_with(root.join(DATA_DIR)));

        let mut read = Pins::load(&root).unwrap();
        assert_eq!(read.list(), ["src/api/", "src/cart.ts"]);
        assert!(read.contains("src/cart.ts"));

        // The last pin taken away: the file goes too.
        assert!(read.remove("src/cart.ts"));
        assert!(read.remove("src/api/"));
        assert!(!read.remove("src/api/"));
        read.save(&root).unwrap();
        assert!(!Pins::default_path(&root).exists());

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_pinned_folder_holds_the_files_under_it() {
        assert!(in_pinned_folder("src/api/users.ts", "src/api/"));
        assert!(in_pinned_folder("src/api/v2/users.ts", "src/api/"));
        assert!(!in_pinned_folder("src/apiary.ts", "src/api/"));
        assert!(in_pinned_folder("main.ts", "/"));
        assert!(!in_pinned_folder("src/main.ts", "/"));
    }
}
