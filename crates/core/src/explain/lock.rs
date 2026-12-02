//! One job per project: two jobs asking agents about the same project at
//! the same time would both write its features.

use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};

use crate::store::DATA_DIR;

/// The lock file, in the project's `.und` folder.
pub const LOCK_FILE: &str = "explain.lock";

/// Held while a job asks an agent about a project; released when dropped.
///
/// The lock is the system's own lock on the open file `.und/explain.lock`,
/// not the file being there, so it also ends when the process that held
/// it ends in any way (a crash, a kill): a lock left by a process that is
/// gone is simply taken. The file holds the process id of its last
/// holder, for a person who looks (on Windows only once it is released,
/// since a lock there also keeps others from reading the file).
#[derive(Debug)]
pub struct RunLock {
    file: File,
    path: PathBuf,
}

impl RunLock {
    /// Takes the lock of the project in `root`. `None` when another job
    /// (in this process or another one) holds it. `Err` when the lock
    /// file cannot be made.
    pub fn take(root: &Path) -> Result<Option<RunLock>> {
        let folder = root.join(DATA_DIR);
        std::fs::create_dir_all(&folder)
            .with_context(|| format!("could not make the folder {}", folder.display()))?;
        let path = folder.join(LOCK_FILE);
        // Not truncated on open: a file another job holds keeps its id.
        let mut file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(&path)
            .with_context(|| format!("could not open {}", path.display()))?;
        match file.try_lock() {
            Ok(()) => {}
            Err(std::fs::TryLockError::WouldBlock) => return Ok(None),
            Err(std::fs::TryLockError::Error(error)) => {
                return Err(error).with_context(|| format!("could not lock {}", path.display()))
            }
        }
        file.set_len(0)?;
        write!(file, "{}", std::process::id())?;
        Ok(Some(RunLock { file, path }))
    }

    /// The lock file's path.
    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for RunLock {
    fn drop(&mut self) {
        // Closing the file releases the lock too; unlocking first makes
        // it free at once, also on systems that close files later.
        let _ = self.file.unlock();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str) -> PathBuf {
        let folder = std::env::temp_dir().join(format!("und-lock-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        folder
    }

    #[test]
    fn one_holder_at_a_time_and_free_again_after_drop() {
        let root = folder("one");
        let first = RunLock::take(&root).unwrap().unwrap();
        assert!(RunLock::take(&root).unwrap().is_none());
        let path = first.path().to_path_buf();
        drop(first);
        let id = std::fs::read_to_string(&path).unwrap();
        assert_eq!(id, std::process::id().to_string());
        assert!(RunLock::take(&root).unwrap().is_some());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_lock_file_left_by_a_process_that_is_gone_is_taken() {
        let root = folder("left");
        std::fs::create_dir_all(root.join(DATA_DIR)).unwrap();
        // A file with a long-gone process id and no system lock on it.
        std::fs::write(root.join(DATA_DIR).join(LOCK_FILE), "4194303").unwrap();
        let lock = RunLock::take(&root).unwrap().unwrap();
        let path = lock.path().to_path_buf();
        drop(lock);
        let id = std::fs::read_to_string(&path).unwrap();
        assert_eq!(id, std::process::id().to_string());
        let _ = std::fs::remove_dir_all(&root);
    }
}
