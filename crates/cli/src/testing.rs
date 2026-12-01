//! Help for the tests of this program.

use std::path::{Path, PathBuf};

/// A copy of the TypeScript sample project, so that a test can write a
/// map and other data into it. `name` must differ from test to test.
pub fn project(name: &str) -> PathBuf {
    let from = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/typescript");
    let to = std::env::temp_dir().join(format!("und-test-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&to);
    copy_folder(&from, &to);
    to.canonicalize().unwrap()
}

fn copy_folder(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            if entry.file_name() != ".und" {
                copy_folder(&entry.path(), &target);
            }
        } else {
            std::fs::copy(entry.path(), target).unwrap();
        }
    }
}
