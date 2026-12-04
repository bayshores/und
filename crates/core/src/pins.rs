//! Pins: the files and folders a person marked "Start here" for their
//! coding agent. `und pack` lists a pinned file first and gives what it
//! links to a better place.
//!
//! A pin is a hint. It changes what und hands to the agent; it does not
//! stop the agent from reading any other file with its own tools.
//!
//! The pins of a project are the file `.und/pins.json` inside it. It
//! never leaves the computer, and git ignores the `.und` folder. It names
//! the map it was written for, and is used only next to that map, when
//! the map is the person's own (`und_folder`).

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use crate::store::{Store, DATA_DIR};
use crate::trust::{is_read_only, PinsOffReadOnly};
use crate::und_folder::{
    map_if_mine_at, own_map_at, project_is_read_only, read_text, remove, write_text,
};

/// What is written to `pins.json`.
#[derive(Debug, Default, Serialize, Deserialize)]
struct PinsFile {
    /// The id of the map the pins were written for.
    #[serde(default)]
    map: Option<String>,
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

    /// True when pins are turned off for `root` because its `.und` folder
    /// (or map file) is read-only.
    pub fn is_turned_off(root: &Path) -> Result<bool> {
        project_is_read_only(root)
    }

    /// The pins of the project in `root`. A project without the file
    /// has none, and so has one whose map is not the person's own or is
    /// not the map the pins were written for.
    pub fn load(root: &Path) -> Result<Pins> {
        Pins::load_for(root, None)
    }

    /// Like `load`, using the map at `db` instead of `<root>/.und/graph.db`
    /// when `db` is given.
    pub fn load_for(root: &Path, db: Option<&Path>) -> Result<Pins> {
        let db_path = db.map_or_else(|| Store::default_path(root), Path::to_path_buf);
        let Some(map) = map_if_mine_at(&db_path)? else {
            return Ok(Pins::default());
        };
        let path = Pins::default_path(root);
        let Some(text) = read_text(&path)? else {
            return Ok(Pins::default());
        };
        let file: PinsFile = serde_json::from_str(&text)
            .with_context(|| format!("{} is not a list of pins", path.display()))?;
        if file.map.as_deref() != Some(map.as_str()) {
            return Ok(Pins::default());
        }
        Ok(Pins {
            paths: file.pins.into_iter().collect(),
        })
    }

    /// Writes the pins, for the person's own map of the project. The
    /// file is written beside its place first and then moved there, so a
    /// reader never sees half of it.
    pub fn save(&self, root: &Path) -> Result<()> {
        self.save_for(root, None)
    }

    /// Like `save`, binding the pins to the map at `db` instead of
    /// `<root>/.und/graph.db` when `db` is given.
    pub fn save_for(&self, root: &Path, db: Option<&Path>) -> Result<()> {
        if project_is_read_only(root)? {
            return Err(PinsOffReadOnly.into());
        }
        let db_path = db.map_or_else(|| Store::default_path(root), Path::to_path_buf);
        let map = own_map_at(&db_path)?;
        let path = Pins::default_path(root);
        let outcome = if self.paths.is_empty() {
            remove(&path)
        } else {
            let file = PinsFile {
                map: Some(map),
                pins: self.paths.iter().cloned().collect(),
            };
            write_text(&path, &(serde_json::to_string_pretty(&file)? + "\n"))
        };
        outcome.map_err(|err| {
            if is_read_only(&err) {
                PinsOffReadOnly.into()
            } else {
                err
            }
        })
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

        // A project without the file has no pins, and one without a map
        // keeps none.
        assert!(Pins::load(&root).unwrap().is_empty());
        let mut pins = Pins::default();
        pins.add("src/cart.ts");
        assert!(pins.save(&root).is_err());
        crate::store::Store::open(&crate::store::Store::default_path(&root)).unwrap();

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
