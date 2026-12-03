//! Cross-process lock showing that some `und` process is working (scanning a
//! project or running an agent job), so the desktop app waits before installing
//! an update.
//!
//! Workers take a **shared** OS lock (`File::lock_shared`) on
//! `<cache>/und/locks/working.lock`:
//! - Multiple `und` processes can work at the same time.
//! - A nested `Job::run` -> `scan` in one process takes two shared locks on
//!   separate file handles and never self-deadlocks; when `scan` drops its
//!   handle, `Job::run`'s handle keeps the lock held.
//! - The desktop updater probes with a non-blocking **exclusive** lock
//!   (`File::try_lock`): `WouldBlock` means at least one worker holds a shared
//!   lock; otherwise it immediately unlocks and drops the file.
//! - Because it is an OS lock on an open file, a crashed or killed process
//!   releases it automatically.

use std::fs::{File, OpenOptions};
use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};

/// Optional environment override for the cache root, used by tests so they
/// never touch the user's real cache folder.
pub const CACHE_DIR_ENV: &str = "UND_CACHE_DIR";

const FILE_NAME: &str = "working.lock";

/// Held while a scan or an agent job is working; released when dropped.
#[derive(Debug)]
pub struct WorkingLock {
    file: File,
    path: PathBuf,
}

impl WorkingLock {
    /// Takes a shared working lock in the default cache folder (or
    /// `UND_CACHE_DIR` when set to an absolute path).
    pub fn take() -> Result<WorkingLock> {
        let folder = locks_folder(true).context("could not make the folder for und's locks")?;
        Self::take_in_locks_folder(folder)
    }

    /// Takes a shared working lock under `<cache_dir>/und/locks/working.lock`.
    pub fn take_in(cache_dir: &Path) -> Result<WorkingLock> {
        let folder = locks_folder_in(cache_dir, true)
            .context("could not make the folder for und's locks")?;
        Self::take_in_locks_folder(folder)
    }

    fn take_in_locks_folder(folder: PathBuf) -> Result<WorkingLock> {
        let path = folder.join(FILE_NAME);
        let file = open_lock_file(&path, true)?
            .expect("open_lock_file with create=true always opens or errors");
        // Blocking shared lock: workers never block each other, and this avoids
        // a brief `WouldBlock` if the updater is in the middle of a probe.
        file.lock_shared()
            .with_context(|| format!("could not lock {}", path.display()))?;
        Ok(WorkingLock { file, path })
    }

    /// The lock file's path.
    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for WorkingLock {
    fn drop(&mut self) {
        // Closing the file releases the lock too; unlocking first makes it
        // free at once, also on systems that close files later.
        let _ = self.file.unlock();
    }
}

/// Whether a scan or an agent job holds the working lock (typically in another
/// `und` process).
///
/// Opens `<cache>/und/locks/working.lock` and tries a non-blocking exclusive
/// lock: `WouldBlock` means a worker holds a shared lock (`true`); otherwise
/// the lock is released at once (`false`). Returns `false` if the lock file
/// does not exist yet or cannot be safely opened.
pub fn other_process_working() -> bool {
    let Ok(folder) = locks_folder(false) else {
        return false;
    };
    probe_locks_folder(&folder)
}

/// Like [`other_process_working`], probing `<cache_dir>/und/locks/working.lock`.
pub fn other_process_working_in(cache_dir: &Path) -> bool {
    let Ok(folder) = locks_folder_in(cache_dir, false) else {
        return false;
    };
    probe_locks_folder(&folder)
}

fn probe_locks_folder(folder: &Path) -> bool {
    let path = folder.join(FILE_NAME);
    let Ok(Some(file)) = open_lock_file(&path, false) else {
        return false;
    };
    match file.try_lock() {
        Ok(()) => {
            let _ = file.unlock();
            false
        }
        Err(std::fs::TryLockError::WouldBlock) => true,
        Err(std::fs::TryLockError::Error(_)) => false,
    }
}

fn locks_folder_in(cache_dir: &Path, create: bool) -> std::io::Result<PathBuf> {
    let folder = cache_dir.join("und").join("locks");
    if create {
        std::fs::create_dir_all(&folder)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o700))?;
        }
    }
    Ok(folder)
}

fn locks_folder(create: bool) -> std::io::Result<PathBuf> {
    if let Some(dir) = std::env::var_os(CACHE_DIR_ENV)
        .map(PathBuf::from)
        .filter(|dir| dir.is_absolute())
    {
        return locks_folder_in(&dir, create);
    }
    if create {
        return crate::agents::private_cache_folder("locks");
    }
    let home = || std::env::var_os("HOME").map(PathBuf::from);
    let base = if cfg!(windows) {
        std::env::var_os("LOCALAPPDATA").map(PathBuf::from)
    } else if cfg!(target_os = "macos") {
        home().map(|home| home.join("Library").join("Caches"))
    } else {
        std::env::var_os("XDG_CACHE_HOME")
            .map(PathBuf::from)
            .filter(|dir| dir.is_absolute())
            .or_else(|| home().map(|home| home.join(".cache")))
    }
    .filter(|dir| dir.is_absolute())
    .ok_or_else(|| std::io::Error::other("there is no cache folder for this user"))?;
    Ok(base.join("und").join("locks"))
}

fn open_lock_file(path: &Path, create: bool) -> Result<Option<File>> {
    let mut options = OpenOptions::new();
    // Not truncated, and never written: the file only carries the lock.
    // Opened read+write so both shared locks and Windows exclusive probes work.
    options
        .read(true)
        .write(true)
        .create(create)
        .truncate(false);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        // A link put in its place is not followed.
        options.custom_flags(libc::O_NOFOLLOW);
    }
    let file = match options.open(path) {
        Ok(file) => file,
        Err(error) if !create && error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(None);
        }
        Err(error) => {
            return Err(error).with_context(|| format!("could not open {}", path.display()));
        }
    };
    // Checked on the open file, not on the path, so nothing can be swapped in
    // between.
    if !file.metadata()?.is_file() {
        bail!("{} is not a plain file", path.display());
    }
    Ok(Some(file))
}

#[cfg(test)]
mod tests {
    use std::io::{BufRead, BufReader, Write};
    use std::process::{Command, Stdio};
    use std::sync::Once;

    use super::*;

    const HELPER_ENV: &str = "UND_WORK_LOCK_TEST_HELPER";

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("und-work-lock-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn shared_locks_nest_without_deadlock_and_stay_held_until_all_drop() {
        let cache = temp_dir("shared");
        assert!(!other_process_working_in(&cache));
        assert!(
            !cache.join("und").exists(),
            "probing a missing lock file should not create directories"
        );

        let outer = WorkingLock::take_in(&cache).unwrap();
        assert!(other_process_working_in(&cache));

        // Nested lock (as in Job::run -> scan) must not deadlock.
        let inner = WorkingLock::take_in(&cache).unwrap();
        assert_eq!(outer.path(), inner.path());
        assert_eq!(std::fs::metadata(outer.path()).unwrap().len(), 0);
        assert!(other_process_working_in(&cache));

        // Dropping the inner lock must leave the outer lock held.
        drop(inner);
        assert!(other_process_working_in(&cache));

        drop(outer);
        assert!(!other_process_working_in(&cache));
        let _ = std::fs::remove_dir_all(&cache);
    }

    #[cfg(unix)]
    #[test]
    fn a_link_in_place_of_the_working_lock_is_refused_and_untouched() {
        let cache = temp_dir("symlink");
        let target = cache.join("someone-elses-file");
        std::fs::write(&target, "keep").unwrap();
        let locks = locks_folder_in(&cache, true).unwrap();
        let path = locks.join(FILE_NAME);
        std::os::unix::fs::symlink(&target, &path).unwrap();

        assert!(WorkingLock::take_in(&cache).is_err());
        assert!(!other_process_working_in(&cache));
        assert_eq!(std::fs::read_to_string(&target).unwrap(), "keep");
        assert!(std::fs::symlink_metadata(&path)
            .unwrap()
            .file_type()
            .is_symlink());
        let _ = std::fs::remove_dir_all(&cache);
    }

    #[test]
    fn a_directory_in_place_of_the_working_lock_is_refused() {
        let cache = temp_dir("dir");
        let locks = locks_folder_in(&cache, true).unwrap();
        std::fs::create_dir_all(locks.join(FILE_NAME)).unwrap();

        assert!(WorkingLock::take_in(&cache).is_err());
        assert!(!other_process_working_in(&cache));
        let _ = std::fs::remove_dir_all(&cache);
    }

    /// Child process entrypoint for `scan_and_nested_lock_are_seen_across_processes`.
    /// No-op unless `UND_WORK_LOCK_TEST_HELPER=1` is set.
    #[test]
    #[ignore]
    fn cross_process_worker_helper() {
        if std::env::var_os(HELPER_ENV).is_none() {
            return;
        }
        let project = PathBuf::from(std::env::var_os("UND_WORK_LOCK_TEST_PROJECT").unwrap());

        let signal_and_wait = |marker: &str| {
            let mut stdout = std::io::stdout();
            writeln!(stdout, "{marker}").unwrap();
            stdout.flush().unwrap();
            let mut line = String::new();
            let _ = std::io::stdin().read_line(&mut line);
        };

        // Phase 1: a real scan holds the working lock while running.
        let paused = Once::new();
        crate::scan_with_progress(
            &crate::ScanOptions {
                root: project.clone(),
                db_path: None,
                force: false,
            },
            &|_| {
                paused.call_once(|| {
                    signal_and_wait("SCAN_READY");
                });
            },
        )
        .unwrap();

        signal_and_wait("SCAN_DONE");

        // Phase 2: an outer WorkingLock (like Job::run) survives a nested scan,
        // and stays held until the parent kills this process.
        let _outer = WorkingLock::take().unwrap();
        crate::scan(&crate::ScanOptions {
            root: project,
            db_path: None,
            force: false,
        })
        .unwrap();
        signal_and_wait("NESTED_READY");
    }

    fn wait_for_line(reader: &mut BufReader<std::process::ChildStdout>, expected: &str) {
        let mut line = String::new();
        loop {
            line.clear();
            let read = reader.read_line(&mut line).unwrap();
            assert!(read > 0, "worker exited before printing {expected}");
            if line.trim() == expected {
                return;
            }
        }
    }

    #[test]
    fn scan_and_nested_lock_are_seen_across_processes_and_released_on_kill() {
        let cache = temp_dir("xproc-cache");
        let project = temp_dir("xproc-proj");
        std::fs::write(project.join("lib.rs"), "pub fn hello() -> i32 { 42 }\n").unwrap();

        let exe = std::env::current_exe().unwrap();
        let mut child = Command::new(exe)
            .args([
                "--exact",
                "work_lock::tests::cross_process_worker_helper",
                "--ignored",
                "--nocapture",
            ])
            .env(CACHE_DIR_ENV, &cache)
            .env(HELPER_ENV, "1")
            .env("UND_WORK_LOCK_TEST_PROJECT", &project)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .unwrap();

        let mut child_in = child.stdin.take().unwrap();
        let mut child_out = BufReader::new(child.stdout.take().unwrap());

        // Phase 1: mid-scan in another process -> detected as working.
        wait_for_line(&mut child_out, "SCAN_READY");
        assert!(
            other_process_working_in(&cache),
            "scan in another process must hold working.lock"
        );
        writeln!(child_in).unwrap();
        child_in.flush().unwrap();

        // Once the scan finishes, the lock is released.
        wait_for_line(&mut child_out, "SCAN_DONE");
        assert!(
            !other_process_working_in(&cache),
            "working.lock must be released when scan returns"
        );
        writeln!(child_in).unwrap();
        child_in.flush().unwrap();

        // Phase 2: outer lock held across a nested scan, then killed abruptly.
        wait_for_line(&mut child_out, "NESTED_READY");
        assert!(
            other_process_working_in(&cache),
            "outer working.lock must stay held after nested scan finishes"
        );
        let _ = child.kill();
        let _ = child.wait();
        assert!(
            !other_process_working_in(&cache),
            "OS must release working.lock when the worker process is killed"
        );

        let _ = std::fs::remove_dir_all(&cache);
        let _ = std::fs::remove_dir_all(&project);
    }
}
