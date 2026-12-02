//! A path in the temporary folder that belongs to one test.
//!
//! The tests of this program run at the same time. A path made only from
//! a name the test passes (`und-export-ua-<pid>.db`) is shared by two
//! tests that pass the same name, and then one test's scan finds the
//! other's database locked. `own_path` puts the running test's own name
//! in the path, so two tests never get the same one, and it fails loudly
//! when the path is there already.

use std::path::PathBuf;

/// A path for `what` that only the running test uses:
/// `<temp>/und-<test name>-<what>-<process id>`. Panics when the path is
/// there already: the test asked for it twice without removing it.
pub fn own_path(what: &str) -> PathBuf {
    let thread = std::thread::current();
    // The test harness names each test's thread after the test.
    let test = thread
        .name()
        .filter(|name| *name != "main")
        .expect("own_path is called from a test's own thread");
    let test: String = test
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    let path = std::env::temp_dir().join(format!("und-{test}-{what}-{}", std::process::id()));
    assert!(
        !path.exists(),
        "{} is there already: this test asked for the same path twice",
        path.display()
    );
    path
}
