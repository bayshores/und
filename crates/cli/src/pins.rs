//! `und pin`: mark files and folders as starting points for `und pack`.
//! The pins themselves are in `und_core::pins`.

use std::fmt::Write as _;
use std::path::Path;

use anyhow::{bail, Result};
use und_core::model::NodeKind;
use und_core::pins::{in_pinned_folder, Pins};
use und_core::store::Store;
use und_core::trail::path_in_project;
use und_core::view::GraphIndex;

use crate::answers::{note_cached_map, rescan};
use crate::terminal::name;

/// What a pin is, said wherever one is made. A pin is a hint: und must
/// not promise that it keeps the agent anywhere.
pub const WHAT_A_PIN_IS: &str = "`und pack` lists a pinned file first for your agent. \
A pin is a hint, not a lock: the agent can still read any file.";

/// The paths of the files on the map of the project in `root`.
fn files_on_the_map(root: &Path, db: Option<&Path>) -> Result<Vec<String>> {
    let report = rescan(root, db)?;
    let store = Store::open(&report.db_path)?;
    note_cached_map(&store);
    let index = GraphIndex::new(store.load_graph()?);
    Ok(index
        .nodes()
        .iter()
        .filter(|node| {
            matches!(
                node.kind,
                NodeKind::File | NodeKind::Document | NodeKind::Config
            )
        })
        .map(|node| node.id.clone())
        .collect())
}

/// `given` as a pin: a path inside the project with `/`, a folder with
/// `/` at its end. A path that names a file from the folder the command
/// runs in is understood too.
fn as_pin(root: &Path, given: &str) -> Result<String> {
    let from_here = std::env::current_dir()
        .ok()
        .map(|here| here.join(given))
        .filter(|path| path.exists() && !Path::new(given).is_absolute());
    let inside = from_here
        .as_deref()
        .and_then(|path| path_in_project(root, &path.to_string_lossy()))
        .or_else(|| path_in_project(root, given));
    let Some(inside) = inside else {
        bail!(
            "`{}` is not inside the project {}",
            name(given),
            name(&root.display().to_string())
        );
    };
    let is_folder = inside.is_empty()
        || given.ends_with('/')
        || given.ends_with(std::path::MAIN_SEPARATOR)
        || root.join(&inside).is_dir();
    Ok(if is_folder {
        format!("{inside}/")
    } else {
        inside
    })
}

fn on_the_map(pin: &str, files: &[String]) -> bool {
    if pin.ends_with('/') {
        files.iter().any(|file| in_pinned_folder(file, pin))
    } else {
        files.iter().any(|file| file == pin)
    }
}

/// Pins each of `given`. Nothing is pinned if one of them is not on the map.
pub fn add(root: &Path, given: &[String], db: Option<&Path>) -> Result<String> {
    if Pins::is_turned_off(root)? {
        return Err(und_core::trust::PinsOffReadOnly.into());
    }
    let files = files_on_the_map(root, db)?;
    let mut wanted = Vec::new();
    for path in given {
        let pin = as_pin(root, path)?;
        if !on_the_map(&pin, &files) {
            bail!(
                "`{}` is not on the map of this project. Pin a file or folder that `und scan` finds.",
                name(&pin)
            );
        }
        wanted.push(pin);
    }
    let mut pins = Pins::load_for(root, db)?;
    let mut out = String::new();
    for pin in wanted {
        if pins.add(&pin) {
            writeln!(out, "Pinned {}.", name(&pin))?;
        } else {
            writeln!(out, "{} was already pinned.", name(&pin))?;
        }
    }
    pins.save_for(root, db)?;
    writeln!(out, "\n{WHAT_A_PIN_IS}")?;
    Ok(out)
}

/// Takes the pins of `given` away. A pin of a file that is gone from
/// the map can be removed too.
pub fn remove(root: &Path, given: &[String], db: Option<&Path>) -> Result<String> {
    if Pins::is_turned_off(root)? {
        return Err(und_core::trust::PinsOffReadOnly.into());
    }
    let mut pins = Pins::load_for(root, db)?;
    let mut out = String::new();
    for path in given {
        let pin = as_pin(root, path)?;
        // A folder that was deleted is given without `/` at its end.
        let as_folder = format!("{pin}/");
        if pins.remove(&pin) {
            writeln!(out, "Removed the pin from {}.", name(&pin))?;
        } else if pins.remove(&as_folder) {
            writeln!(out, "Removed the pin from {}.", name(&as_folder))?;
        } else {
            writeln!(out, "{} was not pinned.", name(&pin))?;
        }
    }
    pins.save_for(root, db)?;
    Ok(out)
}

pub fn list(root: &Path, db: Option<&Path>) -> Result<String> {
    if Pins::is_turned_off(root)? {
        return Ok(format!("{}\n", und_core::trust::PINS_OFF_READ_ONLY));
    }
    let pins = Pins::load_for(root, db)?;
    let mut out = String::new();
    if pins.is_empty() {
        // The pins of a map someone else made are not shown: say so,
        // instead of "nothing is pinned".
        let db_path = db.map_or_else(|| Store::default_path(root), Path::to_path_buf);
        if db_path.exists() && !Store::open(&db_path)?.is_mine() {
            writeln!(out, "{}", und_core::trust::NotYours)?;
            return Ok(out);
        }
        writeln!(
            out,
            "Nothing is pinned. To pin a starting point, run: und pin add <file or folder>"
        )?;
        writeln!(out, "\n{WHAT_A_PIN_IS}")?;
        return Ok(out);
    }
    let files = files_on_the_map(root, db)?;
    writeln!(out, "Pinned as starting points for `und pack`:\n")?;
    for pin in pins.list() {
        if on_the_map(&pin, &files) {
            writeln!(out, "  {}", name(&pin))?;
        } else {
            writeln!(
                out,
                "  {}  (not on the map now; it counts again when it is back)",
                name(&pin)
            )?;
        }
    }
    writeln!(out, "\n{WHAT_A_PIN_IS}")?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::project;

    #[test]
    fn a_file_is_pinned_listed_used_by_pack_and_unpinned() {
        let root = project("flow");
        let files = files_on_the_map(&root, None).unwrap();
        let file = files
            .iter()
            .find(|file| file.ends_with(".ts"))
            .expect("the sample has a TypeScript file")
            .clone();

        let said = add(&root, std::slice::from_ref(&file), None).unwrap();
        assert!(said.contains(&format!("Pinned {file}")), "{said}");
        assert!(said.contains("a hint, not a lock"), "{said}");
        assert!(list(&root, None).unwrap().contains(&file));

        // `und pack` lists it first and says why, whatever the task is.
        let pack = crate::answers::pack_of(&root, "words that match nothing here", None).unwrap();
        assert_eq!(pack.files[0].path, file);
        assert_eq!(pack.files[0].reasons[0], "you pinned it");

        assert!(remove(&root, std::slice::from_ref(&file), None)
            .unwrap()
            .contains("Removed the pin from"));
        assert!(list(&root, None).unwrap().contains("Nothing is pinned"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_path_that_is_not_on_the_map_is_refused_and_nothing_is_pinned() {
        let root = project("refuse");
        let files = files_on_the_map(&root, None).unwrap();
        let err = add(
            &root,
            &[files[0].clone(), "src/no-such-file.ts".to_string()],
            None,
        )
        .unwrap_err()
        .to_string();
        assert!(err.contains("is not on the map"), "{err}");
        assert!(Pins::load(&root).unwrap().is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn relative_pin_resolves_inside_path_when_cwd_has_same_name() {
        let root = project("cwd-collision");
        // `Cargo.toml` exists in the test's current working directory (`crates/cli`),
        // and `.` always exists in the current working directory.
        std::fs::write(root.join("Cargo.toml"), "[package]\nname = \"demo\"\n").unwrap();
        let said = add(&root, &["Cargo.toml".to_string()], None).unwrap();
        assert!(said.contains("Pinned Cargo.toml."), "{said}");
        let said_root = add(&root, &[".".to_string()], None).unwrap();
        assert!(said_root.contains("Pinned /."), "{said_root}");
        let removed = remove(&root, &["Cargo.toml".to_string(), ".".to_string()], None).unwrap();
        assert!(
            removed.contains("Removed the pin from Cargo.toml."),
            "{removed}"
        );
        assert!(removed.contains("Removed the pin from /."), "{removed}");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn pins_and_pack_honor_custom_db_without_default_graph_db() {
        let root = project("custom-db");
        let db = std::env::temp_dir().join(format!("und-pins-custom-{}.db", std::process::id()));
        let _ = std::fs::remove_file(&db);

        let said = add(&root, &["src/app.ts".to_string()], Some(&db)).unwrap();
        assert!(said.contains("Pinned src/app.ts."), "{said}");
        assert!(!Store::default_path(&root).exists());
        assert!(list(&root, Some(&db)).unwrap().contains("src/app.ts"));

        let pack =
            crate::answers::pack_of(&root, "words that match nothing here", Some(&db)).unwrap();
        assert_eq!(pack.files[0].path, "src/app.ts");
        assert_eq!(pack.files[0].reasons[0], "you pinned it");

        let removed = remove(&root, &["src/app.ts".to_string()], Some(&db)).unwrap();
        assert!(
            removed.contains("Removed the pin from src/app.ts."),
            "{removed}"
        );
        assert!(list(&root, Some(&db))
            .unwrap()
            .contains("Nothing is pinned"));

        let _ = std::fs::remove_file(&db);
        let _ = std::fs::remove_dir_all(&root);
    }
}
