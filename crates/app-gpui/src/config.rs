//! The folder where the app keeps its own files (`repos.json` and
//! `settings.json`).
//!
//! In the app this is `und` inside the config folder of the computer
//! (`dirs::config_dir()`). In tests it is never that folder: a test that
//! wants files saved uses [`TestConfigFolder`], which gives it an empty
//! folder of its own and removes it afterward. A test without one saves
//! nothing and reads nothing.

use std::path::PathBuf;

/// The folder for the app's own files, or `None` when there is none.
#[cfg(not(test))]
pub fn folder() -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os("UND_SETTINGS_DIR").filter(|value| !value.is_empty()) {
        return Some(PathBuf::from(dir));
    }
    dirs::config_dir().map(|dir| dir.join("und"))
}

/// In tests: the folder of the [`TestConfigFolder`] that is alive on this
/// thread, or `None`. Never the config folder of the computer.
#[cfg(test)]
pub fn folder() -> Option<PathBuf> {
    test_folder::current()
}

#[cfg(test)]
pub use test_folder::TestConfigFolder;

#[cfg(test)]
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
