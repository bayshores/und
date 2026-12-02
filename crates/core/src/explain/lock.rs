//! One job per project: two jobs asking agents about the same project at
//! the same time would both write its features.

use std::fs::{File, OpenOptions};
use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};

/// Held while a job asks an agent about a project; released when dropped.
///
/// The lock is the system's own lock on an open file, not the file being
/// there, so it also ends when the process that held it ends in any way
/// (a crash, a kill): a lock left by a process that is gone is simply
/// taken. The file is not in the project, since a `.und` folder can come
/// with a cloned project and could hold a link to a file of the person's.
/// It is `und/locks/<hash of the project's canonical path>.lock` in the
/// person's own cache folder, next to the task folders, so two spellings
/// of one project's path share one lock. Nothing is ever written into it.
#[derive(Debug)]
pub struct RunLock {
    file: File,
    path: PathBuf,
}

impl RunLock {
    /// Takes the lock of the project in `root`. `None` when another job
    /// (in this process or another one) holds it. `Err` when the lock
    /// file cannot be made or is not a plain file.
    pub fn take(root: &Path) -> Result<Option<RunLock>> {
        let canonical = std::fs::canonicalize(root)
            .with_context(|| format!("could not find the folder {}", root.display()))?;
        let folder = crate::agents::private_cache_folder("locks")
            .context("could not make the folder for und's locks")?;
        let hash = blake3::hash(canonical.as_os_str().as_encoded_bytes());
        let path = folder.join(format!("{}.lock", &hash.to_hex()[..32]));
        let mut options = OpenOptions::new();
        // Not truncated, and never written: the file only carries the lock.
        options.read(true).write(true).create(true).truncate(false);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            // A link put in its place is not followed.
            options.custom_flags(libc::O_NOFOLLOW);
        }
        let file = options
            .open(&path)
            .with_context(|| format!("could not open {}", path.display()))?;
        // Checked on the open file, not on the path, so nothing can be
        // swapped in between.
        if !file.metadata()?.is_file() {
            bail!("{} is not a plain file", path.display());
        }
        match file.try_lock() {
            Ok(()) => {}
            Err(std::fs::TryLockError::WouldBlock) => return Ok(None),
            Err(std::fs::TryLockError::Error(error)) => {
                return Err(error).with_context(|| format!("could not lock {}", path.display()))
            }
        }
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
        // Not in the project, and empty.
        assert!(!first
            .path()
            .starts_with(std::fs::canonicalize(&root).unwrap()));
        assert!(!root.join(crate::store::DATA_DIR).exists());
        let path = first.path().to_path_buf();
        drop(first);
        assert_eq!(std::fs::metadata(&path).unwrap().len(), 0);
        assert!(RunLock::take(&root).unwrap().is_some());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn two_projects_have_two_locks() {
        let (a, b) = (folder("two-a"), folder("two-b"));
        let first = RunLock::take(&a).unwrap().unwrap();
        let second = RunLock::take(&b).unwrap().unwrap();
        assert_ne!(first.path(), second.path());
        drop((first, second));
        let _ = std::fs::remove_dir_all(&a);
        let _ = std::fs::remove_dir_all(&b);
    }

    #[cfg(unix)]
    #[test]
    fn a_link_at_the_old_place_in_the_project_is_not_followed_or_touched() {
        let root = folder("link");
        let target = root.join("someone-elses-file");
        std::fs::write(&target, "keep").unwrap();
        let data = root.join(crate::store::DATA_DIR);
        std::fs::create_dir_all(&data).unwrap();
        let link = data.join("explain.lock");
        std::os::unix::fs::symlink(&target, &link).unwrap();
        let lock = RunLock::take(&root).unwrap().unwrap();
        drop(lock);
        assert_eq!(std::fs::read_to_string(&target).unwrap(), "keep");
        assert!(std::fs::symlink_metadata(&link)
            .unwrap()
            .file_type()
            .is_symlink());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn two_spellings_of_one_project_share_one_lock() {
        let base = folder("spellings");
        let real = base.join("real");
        std::fs::create_dir_all(real.join("project")).unwrap();
        std::os::unix::fs::symlink(&real, base.join("other")).unwrap();
        let first = RunLock::take(&real.join("project")).unwrap().unwrap();
        assert!(RunLock::take(&base.join("other").join("project"))
            .unwrap()
            .is_none());
        assert!(RunLock::take(&base.join("real/./project"))
            .unwrap()
            .is_none());
        drop(first);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[cfg(unix)]
    #[test]
    fn a_link_in_place_of_the_lock_file_is_refused() {
        let root = folder("planted");
        let target = root.join("target");
        std::fs::write(&target, "keep").unwrap();
        let canonical = std::fs::canonicalize(&root).unwrap();
        let hash = blake3::hash(canonical.as_os_str().as_encoded_bytes());
        let folder = crate::agents::private_cache_folder("locks").unwrap();
        let path = folder.join(format!("{}.lock", &hash.to_hex()[..32]));
        std::os::unix::fs::symlink(&target, &path).unwrap();
        assert!(RunLock::take(&root).is_err());
        assert_eq!(std::fs::read_to_string(&target).unwrap(), "keep");
        std::fs::remove_file(&path).unwrap();
        let _ = std::fs::remove_dir_all(&root);
    }
}
