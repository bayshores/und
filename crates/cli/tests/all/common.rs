//! What every test that starts the `und` program shares.

use std::path::{Path, PathBuf};
use std::process::Command;

use und_core::store::Store;
use und_core::trust::PersonKey;

/// The settings folder of the person the tests play: the key lives here,
/// never in the real settings folder of this computer.
fn settings_folder() -> PathBuf {
    PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("und-settings")
}

/// The cache folder of the tests: cached maps and locks live here, never
/// in the real cache folder of this computer.
fn cache_folder() -> PathBuf {
    PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("und-cache")
}

/// The `und` program, ready to be given arguments. It never finds a real
/// agent (`UND_AGENT_DIRS` is empty), and it keeps the person's key and
/// cached maps in the tests' own folders (`UND_SETTINGS_DIR`,
/// `UND_CACHE_DIR`). Every test that starts `und` uses this.
pub fn und_program() -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_und"));
    command
        .env("UND_AGENT_DIRS", "")
        .env("UND_SETTINGS_DIR", settings_folder())
        .env("UND_CACHE_DIR", cache_folder());
    command
}

/// The store of a map that `und_program` made, opened as the same person.
#[allow(dead_code)]
pub fn store_of(db: &Path) -> Store {
    let key = PersonKey::in_folder(&settings_folder()).unwrap();
    Store::open_as(db, &key).unwrap()
}
