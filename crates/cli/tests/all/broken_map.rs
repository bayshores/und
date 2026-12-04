//! A map that cannot be read as a map is said in plain words, with the
//! command that makes a new one, and that command works.

use std::fs;
use std::path::{Path, PathBuf};

fn copy_folder(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_folder(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), target).unwrap();
        }
    }
}

#[test]
fn a_broken_map_is_said_plainly_and_scan_fresh_makes_a_new_one() {
    for (name, cut_short) in [("not-db", false), ("cut", true)] {
        let root =
            PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("und-broken-map-{name}"));
        let _ = fs::remove_dir_all(&root);
        copy_folder(
            &Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/webapp"),
            &root,
        );
        let und = |args: &[&str]| {
            crate::common::und_program()
                .args(args)
                .current_dir(&root)
                .output()
                .unwrap()
        };
        assert!(und(&["scan", "."]).status.success());
        let db = root.join(".und/graph.db");
        if cut_short {
            let bytes = fs::read(&db).unwrap();
            fs::write(&db, &bytes[..bytes.len() / 3]).unwrap();
        } else {
            fs::write(&db, "these are not the bytes of a map").unwrap();
        }
        for args in [
            vec!["scan", "."],
            vec!["query", "def", "createScan"],
            vec!["tour"],
        ] {
            let output = und(&args);
            assert!(!output.status.success(), "{name} {args:?}");
            assert_eq!(
                String::from_utf8_lossy(&output.stderr),
                format!("error: {}\n", und_core::trust::BrokenMap),
                "{name} {args:?}"
            );
        }
        assert!(und(&["scan", ".", "--fresh"]).status.success(), "{name}");
        assert!(
            und(&["query", "def", "createScan"]).status.success(),
            "{name}"
        );
        let _ = fs::remove_dir_all(&root);
    }
}

#[test]
fn a_broken_trail_is_reported_as_trail_and_cleared_without_touching_the_map() {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("und-broken-trail");
    let _ = fs::remove_dir_all(&root);
    copy_folder(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/webapp"),
        &root,
    );
    let und = |args: &[&str]| {
        crate::common::und_program()
            .args(args)
            .current_dir(&root)
            .output()
            .unwrap()
    };
    assert!(und(&["scan", "."]).status.success());
    let map_id_before = crate::common::store_of(&root.join(".und/graph.db"))
        .meta("map_id")
        .unwrap();

    fs::write(root.join(".und/trail.db"), "not a trail database").unwrap();

    let show = und(&["trail", "show"]);
    assert!(!show.status.success());
    let stderr = String::from_utf8_lossy(&show.stderr);
    assert!(
        stderr.contains(".und/trail.db") && stderr.contains("und trail clear"),
        "expected broken trail message, got: {stderr}"
    );
    assert!(
        !stderr.contains("und scan --fresh"),
        "must not tell the user to wipe graph.db: {stderr}"
    );

    let clear = und(&["trail", "clear"]);
    assert!(
        clear.status.success(),
        "clear failed: {}",
        String::from_utf8_lossy(&clear.stderr)
    );
    assert!(
        String::from_utf8_lossy(&clear.stdout).contains("Deleted the broken agent trail."),
        "got: {}",
        String::from_utf8_lossy(&clear.stdout)
    );

    // The healthy map was not replaced or touched.
    assert_eq!(
        crate::common::store_of(&root.join(".und/graph.db"))
            .meta("map_id")
            .unwrap(),
        map_id_before
    );
    assert!(und(&["query", "def", "createScan"]).status.success());
    assert!(und(&["trail", "show"]).status.success());

    let _ = fs::remove_dir_all(&root);
}
