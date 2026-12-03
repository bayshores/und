//! A project that came with a map someone else made, run as a program.
//! Each person is a settings folder of their own (`UND_SETTINGS_DIR`), so
//! no test reads or writes the real one.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Output;

use und_core::trust::NOT_YOURS;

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

/// Run `und` as the person whose settings are in `person`.
fn und(person: &Path, args: &[&str]) -> Output {
    crate::common::und_program()
        .args(args)
        .env("UND_SETTINGS_DIR", person)
        .env("UND_AGENT_DIRS", "")
        .output()
        .unwrap()
}

fn text(output: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
}

#[test]
fn a_map_from_someone_else_is_not_shown_until_started_fresh() {
    let work = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("und-foreign-{}", std::process::id()));
    let _ = fs::remove_dir_all(&work);
    let project = work.join("project");
    copy_folder(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/webapp"),
        &project,
    );
    let (them, me) = (work.join("them"), work.join("me"));
    let path = project.to_str().unwrap();
    let good = Path::new(env!("CARGO_MANIFEST_DIR")).join("../core/tests/explain/good.json");

    // Someone else scans and explains the project; the folder then comes
    // to this person with its `.und` folder.
    assert!(und(&them, &["scan", path]).status.success());
    let stored = und(
        &them,
        &[
            "explain",
            path,
            "--answer",
            "--file",
            good.to_str().unwrap(),
        ],
    );
    assert!(stored.status.success(), "{}", text(&stored));
    let shown = und(&them, &["explain", path]);
    assert!(
        text(&shown).contains("uploading a video"),
        "{}",
        text(&shown)
    );

    // To this person, none of it is shown, and nothing can be added.
    let fresh =
        "someone else made this map, so und changes nothing in it. run `und scan --fresh` to make your own";
    for args in [
        vec!["explain", path],
        vec!["explain", path, "--task"],
        vec![
            "explain",
            path,
            "--answer",
            "--file",
            good.to_str().unwrap(),
        ],
    ] {
        let output = und(&me, &args);
        assert!(!output.status.success(), "{args:?}");
        let said = text(&output);
        assert!(said.contains(fresh), "{args:?}: {said}");
        assert!(!said.contains("uploading a video"), "{said}");
    }
    // A scan still works: it reads the code again, and says why the words
    // are gone.
    let scanned = und(&me, &["scan", path]);
    assert!(scanned.status.success());
    assert!(text(&scanned).contains(fresh), "{}", text(&scanned));

    // Starting fresh makes the map this person's own, and empty of words.
    let started = und(&me, &["scan", path, "--fresh"]);
    assert!(started.status.success(), "{}", text(&started));
    assert!(!text(&started).contains(NOT_YOURS));
    let shown = und(&me, &["explain", path]);
    assert!(shown.status.success(), "{}", text(&shown));
    assert!(!text(&shown).contains("uploading a video"));
    // And now it is the other person's map that does not fit.
    let theirs = und(&them, &["explain", path]);
    assert!(text(&theirs).contains(fresh), "{}", text(&theirs));

    let _ = fs::remove_dir_all(&work);
}

#[test]
fn without_a_usable_key_und_stops_and_deletes_nothing() {
    let work = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("und-no-key-{}", std::process::id()));
    let _ = fs::remove_dir_all(&work);
    let project = work.join("project");
    copy_folder(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/webapp"),
        &project,
    );
    let path = project.to_str().unwrap();
    let me = work.join("me");
    assert!(und(&me, &["scan", path]).status.success());
    let map = project.join(".und/graph.db");
    let before = fs::read(&map).unwrap();

    // The settings "folder" is a file, or holds a broken key.
    let file = work.join("settings-file");
    fs::write(&file, "not a folder").unwrap();
    let broken = work.join("broken");
    fs::create_dir_all(&broken).unwrap();
    fs::write(broken.join("person-key"), "").unwrap();
    for person in [&file, &broken] {
        for args in [
            vec!["scan", path],
            vec!["scan", path, "--fresh"],
            vec!["explain", path],
        ] {
            let output = und(person, &args);
            assert!(!output.status.success(), "{args:?}");
            let said = text(&output);
            assert!(said.contains("und keeps a key in "), "{said}");
            assert!(said.contains(person.to_str().unwrap()), "{said}");
            assert!(!said.contains(NOT_YOURS), "{said}");
        }
        assert_eq!(fs::read(&map).unwrap(), before, "the map is untouched");
    }
    assert_eq!(fs::read_to_string(broken.join("person-key")).unwrap(), "");
    assert!(und(&me, &["explain", path]).status.success());
    let _ = fs::remove_dir_all(&work);
}
