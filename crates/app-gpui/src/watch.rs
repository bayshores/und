//! Notices a file that is saved in the opened project, whoever saved
//! it: a person in an editor, or a coding agent with or without hooks.
//!
//! The operating system tells of each change in the project's folder
//! (the `notify` library: FSEvents on macOS, inotify on Linux,
//! ReadDirectoryChangesW on Windows). While nothing is saved, nothing
//! runs. A change is kept only when it is about a file the map would
//! show (`und_core::walk::Belongs`): not `.git/`, not `.und/`, not what
//! `.gitignore` leaves out.

use std::path::Path;
use std::sync::{Arc, Mutex};

use notify::event::ModifyKind;
use notify::{Event, EventKind, RecursiveMode, Watcher};
use und_core::walk::Belongs;

use crate::agent::now_ms;

/// One change of a file or folder of the project.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Save {
    /// Inside the project, with `/` between folders.
    pub path: String,
    pub at_ms: i64,
    /// `true` when there is no such file now: it was deleted or moved
    /// away, or the change is about a folder. The project is read
    /// again, but nothing is marked.
    pub gone: bool,
}

/// The changes the watcher heard of and nobody took yet.
#[derive(Clone, Default)]
pub struct Saved(Arc<Mutex<Vec<Save>>>);

impl Saved {
    /// Hands out the changes, oldest first, and forgets them.
    pub fn take(&self) -> Vec<Save> {
        self.0
            .lock()
            .map(|mut saves| std::mem::take(&mut *saves))
            .unwrap_or_default()
    }

    fn add(&self, saves: Vec<Save>) {
        if let Ok(mut kept) = self.0.lock() {
            kept.extend(saves);
        }
    }
}

/// Watches one project for as long as it lives.
pub struct SaveWatch {
    pub saved: Saved,
    _watcher: notify::RecommendedWatcher,
}

impl SaveWatch {
    /// Starts to watch `root` and everything below it. `wake` is
    /// called, on another thread, each time a change was kept. `None`
    /// when the system gives no watcher: the app then goes without
    /// (the "Refresh" button and the agent's own record still work).
    pub fn start(root: &Path, mut wake: impl FnMut() + Send + 'static) -> Option<SaveWatch> {
        // The system names files by their real path.
        let root = root.canonicalize().ok()?;
        let saved = Saved::default();
        let into = saved.clone();
        let rules_file = root.join(".gitignore");
        let mut belongs = Belongs::of(&root);
        let from = root.clone();
        let mut watcher = notify::recommended_watcher(move |event: notify::Result<Event>| {
            let Ok(event) = event else {
                return;
            };
            if event.paths.contains(&rules_file) {
                belongs = Belongs::of(&from);
            }
            let saves = saves_of(&event, &belongs, now_ms());
            if !saves.is_empty() {
                into.add(saves);
                wake();
            }
        })
        .ok()?;
        watcher.watch(&root, RecursiveMode::Recursive).ok()?;
        Some(SaveWatch {
            saved,
            _watcher: watcher,
        })
    }
}

/// What one message of the system means for the map. Empty for a file
/// that was only opened, for a change of a file's rights or dates, and
/// for a file the map does not show.
fn saves_of(event: &Event, belongs: &Belongs, at_ms: i64) -> Vec<Save> {
    if matches!(
        event.kind,
        EventKind::Access(_) | EventKind::Modify(ModifyKind::Metadata(_))
    ) {
        return Vec::new();
    }
    event
        .paths
        .iter()
        .filter_map(|absolute| {
            let path = belongs.path_of(absolute)?;
            let gone = if belongs.file(&path) {
                // An editor may save by writing a new file and moving it
                // over the old one: what counts is that the file is there.
                !absolute.is_file()
            } else if absolute.is_dir() || (!absolute.exists() && !path.contains('.')) {
                // A folder that was made, moved or deleted: its files
                // came or went with it.
                if !belongs.folder(&path) {
                    return None;
                }
                true
            } else {
                return None;
            };
            Some(Save { path, at_ms, gone })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use notify::event::{AccessKind, CreateKind, DataChange, MetadataKind, RemoveKind};
    use std::path::PathBuf;

    fn project(name: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!("und-watch-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("src/cart")).unwrap();
        std::fs::create_dir_all(root.join("target/debug")).unwrap();
        std::fs::create_dir_all(root.join(".und")).unwrap();
        std::fs::write(root.join("src/cart/add.ts"), "export const a = 1;\n").unwrap();
        std::fs::write(root.join("target/debug/out.rs"), "fn main() {}\n").unwrap();
        std::fs::write(root.join(".und/graph.db"), "").unwrap();
        root.canonicalize().unwrap()
    }

    #[test]
    fn only_a_change_of_a_file_of_the_map_is_kept() {
        let root = project("kept");
        let belongs = Belongs::of(&root);
        let of = |kind: EventKind, path: &str| {
            let event = Event::new(kind).add_path(root.join(path));
            saves_of(&event, &belongs, 7)
                .into_iter()
                .map(|save| (save.path, save.gone))
                .collect::<Vec<_>>()
        };
        let written = EventKind::Modify(ModifyKind::Data(DataChange::Content));

        assert_eq!(
            of(written, "src/cart/add.ts"),
            [("src/cart/add.ts".to_string(), false)]
        );
        assert_eq!(
            of(EventKind::Create(CreateKind::File), "src/cart/add.ts"),
            [("src/cart/add.ts".to_string(), false)]
        );
        // Deleted: the project is read again, nothing is marked.
        assert_eq!(
            of(EventKind::Remove(RemoveKind::File), "src/cart/old.ts"),
            [("src/cart/old.ts".to_string(), true)]
        );
        // A folder that came or went.
        assert_eq!(
            of(EventKind::Create(CreateKind::Folder), "src/cart"),
            [("src/cart".to_string(), true)]
        );
        assert_eq!(
            of(EventKind::Remove(RemoveKind::Folder), "src/coupon"),
            [("src/coupon".to_string(), true)]
        );

        // Not a change of what the file says.
        assert!(of(EventKind::Access(AccessKind::Read), "src/cart/add.ts").is_empty());
        let rights = EventKind::Modify(ModifyKind::Metadata(MetadataKind::Permissions));
        assert!(of(rights, "src/cart/add.ts").is_empty());
        // Not files of the map: a build's output, und's own data, a
        // kind of file the map does not show.
        assert!(of(written, "target/debug/out.rs").is_empty());
        assert!(of(EventKind::Create(CreateKind::Folder), "target/debug").is_empty());
        assert!(of(written, ".und/graph.db").is_empty());
        assert!(of(written, ".git/index").is_empty());
        assert!(of(written, "src/cart/add.ts.tmp.4411").is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_saved_file_is_heard_of_and_wakes_the_window() {
        let root = project("heard");
        let (woke, woken) = std::sync::mpsc::channel();
        let watch = SaveWatch::start(&root, move || {
            let _ = woke.send(());
        })
        .expect("this system gives a watcher");
        // A build writes its own files: that wakes nobody.
        std::fs::write(root.join("target/debug/out.rs"), "fn main() { }\n").unwrap();
        std::fs::write(root.join("src/cart/add.ts"), "export const a = 2;\n").unwrap();
        // One save can be told of in several messages (emptied, written,
        // closed), and the first one may only be about a folder the test
        // made. So wait, up to a time limit, until the saved file itself
        // is told of.
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
        let mut saves = Vec::new();
        while !saves
            .iter()
            .any(|save: &Save| save.path == "src/cart/add.ts" && !save.gone)
        {
            let left = deadline.saturating_duration_since(std::time::Instant::now());
            woken
                .recv_timeout(left)
                .expect("the saved file was heard of within 20 seconds");
            saves.extend(watch.saved.take());
        }
        // The system may also tell of the folders that were just made.
        // What a build writes is never among it.
        assert!(saves.iter().all(|save| save.path.starts_with("src")));
        drop(watch);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_change_is_handed_out_once() {
        let saved = Saved::default();
        let save = |path: &str| Save {
            path: path.to_string(),
            at_ms: 1,
            gone: false,
        };
        saved.add(vec![save("a.ts")]);
        saved.add(vec![save("b.ts")]);
        // Oldest first, and what was taken is not kept.
        assert_eq!(saved.take(), [save("a.ts"), save("b.ts")]);
        assert!(saved.take().is_empty());
        // The watcher and the window hold the same store.
        let other = saved.clone();
        other.add(vec![save("c.ts")]);
        assert_eq!(saved.take(), [save("c.ts")]);
    }
}
