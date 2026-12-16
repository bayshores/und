//! The folder where the app keeps its own files (`repos.json` and
//! `settings.json`), plus atomic and debounced file writers.
//!
//! In production this is `und` inside `dirs::config_dir()`. In tests (including
//! downstream crates enabling the `test-support` feature) it never touches the
//! user's real config folder: a test that wants saved files creates a
//! [`TestConfigFolder`].

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Context, Result};

/// The folder for the app's own files, or `None` when there is none.
#[cfg(not(any(test, feature = "test-support")))]
pub fn folder() -> Option<PathBuf> {
    dirs::config_dir().map(|dir| dir.join("und"))
}

/// In tests: the folder of the [`TestConfigFolder`] that is alive on this
/// thread, or `None`. Never the config folder of the computer.
#[cfg(any(test, feature = "test-support"))]
pub fn folder() -> Option<PathBuf> {
    test_folder::current()
}

#[cfg(any(test, feature = "test-support"))]
pub use test_folder::TestConfigFolder;

#[cfg(any(test, feature = "test-support"))]
mod test_folder {
    use std::cell::RefCell;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicUsize, Ordering};

    thread_local! {
        static CURRENT: RefCell<Option<PathBuf>> = const { RefCell::new(None) };
    }

    static NEXT: AtomicUsize = AtomicUsize::new(0);

    pub fn current() -> Option<PathBuf> {
        CURRENT.with(|current| current.borrow().clone())
    }

    /// An empty folder that stands in for the config folder while it is
    /// alive, on the thread that made it. Each test runs on its own
    /// thread, so two tests never share one. Removed when dropped.
    pub struct TestConfigFolder {
        path: PathBuf,
    }

    impl Default for TestConfigFolder {
        fn default() -> Self {
            Self::new()
        }
    }

    impl TestConfigFolder {
        pub fn new() -> Self {
            let path = std::env::temp_dir().join(format!(
                "und-test-config-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            let _ = std::fs::remove_dir_all(&path);
            std::fs::create_dir_all(&path).expect("make the test config folder");
            CURRENT.with(|current| *current.borrow_mut() = Some(path.clone()));
            Self { path }
        }

        pub fn path(&self) -> &Path {
            &self.path
        }
    }

    impl Drop for TestConfigFolder {
        fn drop(&mut self) {
            CURRENT.with(|current| *current.borrow_mut() = None);
            let _ = std::fs::remove_dir_all(&self.path);
        }
    }
}

type SerializeTask = Box<dyn FnOnce() -> Option<String> + Send + 'static>;

struct PendingWrites {
    pending: BTreeMap<PathBuf, SerializeTask>,
    enqueued_gen: u64,
    flushed_gen: u64,
    dirty_since: Option<Instant>,
    force_flush: bool,
}

/// Latest-wins debounced background file writer for small JSON preference
/// files (`repos.json`, `settings.json`). Keeps UI-thread updates completely
/// non-blocking while coalescing rapid bursts into a single atomic disk write.
pub struct DebouncedWriter {
    state: Arc<(Mutex<PendingWrites>, Condvar)>,
}

impl DebouncedWriter {
    pub fn new(name: &'static str, debounce: Duration) -> Self {
        let state = Arc::new((
            Mutex::new(PendingWrites {
                pending: BTreeMap::new(),
                enqueued_gen: 0,
                flushed_gen: 0,
                dirty_since: None,
                force_flush: false,
            }),
            Condvar::new(),
        ));
        let worker_state = Arc::clone(&state);
        let _ = std::thread::Builder::new()
            .name(name.into())
            .spawn(move || Self::worker_loop(worker_state, debounce));
        Self { state }
    }

    /// Enqueues a latest-wins write for `path`. Serialization runs off the UI
    /// thread on the background writer thread.
    pub fn enqueue(
        &self,
        path: PathBuf,
        serialize: impl FnOnce() -> Option<String> + Send + 'static,
    ) {
        let (lock, cvar) = &*self.state;
        let mut guard = lock.lock().unwrap_or_else(|e| e.into_inner());
        guard.pending.insert(path, Box::new(serialize));
        guard.enqueued_gen = guard.enqueued_gen.wrapping_add(1);
        guard.dirty_since = Some(Instant::now());
        cvar.notify_all();
    }

    /// Blocks until every currently queued write has been flushed to disk.
    pub fn flush(&self) {
        let (lock, cvar) = &*self.state;
        let mut guard = lock.lock().unwrap_or_else(|e| e.into_inner());
        let target = guard.enqueued_gen;
        if guard.flushed_gen >= target && guard.pending.is_empty() {
            return;
        }
        guard.force_flush = true;
        cvar.notify_all();
        while guard.flushed_gen < target || !guard.pending.is_empty() {
            guard = cvar.wait(guard).unwrap_or_else(|e| e.into_inner());
        }
    }

    fn worker_loop(state: Arc<(Mutex<PendingWrites>, Condvar)>, debounce: Duration) {
        let (lock, cvar) = &*state;
        loop {
            let (batch, target_gen) = {
                let mut guard = lock.lock().unwrap_or_else(|e| e.into_inner());
                while guard.pending.is_empty() {
                    guard.force_flush = false;
                    guard = cvar.wait(guard).unwrap_or_else(|e| e.into_inner());
                }
                while !guard.force_flush && debounce > Duration::ZERO {
                    let Some(since) = guard.dirty_since else {
                        break;
                    };
                    let elapsed = since.elapsed();
                    if elapsed >= debounce {
                        break;
                    }
                    let wait = debounce - elapsed;
                    let (next, _) = cvar
                        .wait_timeout(guard, wait)
                        .unwrap_or_else(|e| e.into_inner());
                    guard = next;
                }
                let batch = std::mem::take(&mut guard.pending);
                let target_gen = guard.enqueued_gen;
                guard.dirty_since = None;
                guard.force_flush = false;
                (batch, target_gen)
            };

            for (path, serialize) in batch {
                if let Some(body) = serialize() {
                    let _ = write_file_atomic(&path, &body);
                }
            }

            let mut guard = lock.lock().unwrap_or_else(|e| e.into_inner());
            if target_gen > guard.flushed_gen {
                guard.flushed_gen = target_gen;
            }
            cvar.notify_all();
        }
    }
}

static ATOMIC_TMP_SEQ: AtomicUsize = AtomicUsize::new(0);

/// Writes `body` to `path` via a sibling temporary file + rename so readers
/// never observe a half-written JSON file.
pub fn write_file_atomic(path: &Path, body: &str) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .with_context(|| format!("couldn't create {}", parent.display()))?;
    }
    let seq = ATOMIC_TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp = path.with_extension(format!("json.tmp.{}.{seq}", std::process::id()));
    if fs::write(&tmp, body).is_ok() {
        if fs::rename(&tmp, path).is_ok() {
            return Ok(());
        }
        let _ = fs::remove_file(&tmp);
    }
    fs::write(path, body).with_context(|| format!("couldn't write {}", path.display()))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_test_never_gets_the_real_config_folder() {
        assert_eq!(folder(), None);
        let made = TestConfigFolder::new();
        assert_eq!(folder().as_deref(), Some(made.path()));
        assert!(made.path().is_dir());
        let path = made.path().to_path_buf();
        drop(made);
        assert_eq!(folder(), None);
        assert!(!path.exists());
    }
}
