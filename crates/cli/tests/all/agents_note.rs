//! `und agents-note --write` and `und export` write files in the project
//! folder. A project that came from someone else can hold such a file as
//! a link to a file elsewhere, and und must not write through it.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Output;
use std::sync::atomic::{AtomicU64, Ordering};

fn project(name: &str) -> PathBuf {
    static COUNT: AtomicU64 = AtomicU64::new(0);
    let folder = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!(
        "und-note-{name}-{}-{}",
        std::process::id(),
        COUNT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = fs::remove_dir_all(&folder);
    fs::create_dir_all(folder.join("src")).unwrap();
    fs::write(folder.join("src/a.ts"), "export const a = 1;\n").unwrap();
    folder
}

fn und(args: &[&str]) -> Output {
    crate::common::und_program().args(args).output().unwrap()
}

fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).replace("\r\n", "\n")
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).replace("\r\n", "\n")
}

fn note(root: &Path, write: bool) -> Output {
    let mut args = vec!["agents-note", "--path", root.to_str().unwrap()];
    if write {
        args.push("--write");
    }
    und(&args)
}

#[test]
fn a_project_without_the_file_gets_a_new_one_with_the_note() {
    let root = project("new");
    let output = note(&root, true);
    assert!(output.status.success(), "{}", stderr(&output));
    assert!(stdout(&output).starts_with("Made "), "{}", stdout(&output));
    let text = fs::read_to_string(root.join("AGENTS.md")).unwrap();
    assert!(text.contains("<!-- und: start -->"));
    assert!(!root.join("CLAUDE.md").exists());
}

#[test]
fn a_file_without_the_note_gets_it_once_and_keeps_what_it_had() {
    let root = project("add");
    fs::write(root.join("CLAUDE.md"), "# Rules\n\nBe kind.\n").unwrap();
    let output = note(&root, true);
    assert!(output.status.success(), "{}", stderr(&output));
    assert!(stdout(&output).starts_with("Added "), "{}", stdout(&output));
    let text = fs::read_to_string(root.join("CLAUDE.md")).unwrap();
    assert!(text.starts_with("# Rules\n\nBe kind.\n\n<!-- und: start -->"));

    let again = note(&root, true);
    assert!(again.status.success(), "{}", stderr(&again));
    assert!(stdout(&again).contains("already has the note"));
    assert_eq!(fs::read_to_string(root.join("CLAUDE.md")).unwrap(), text);
    // No draft is left in the project folder.
    let names: Vec<String> = fs::read_dir(&root)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert!(
        names.iter().all(|name| !name.ends_with(".new")),
        "{names:?}"
    );
}

#[cfg(unix)]
#[test]
fn a_replaced_file_keeps_its_permissions() {
    use std::os::unix::fs::PermissionsExt;
    let root = project("mode");
    let file = root.join("CLAUDE.md");
    fs::write(&file, "# Rules\n").unwrap();
    fs::set_permissions(&file, fs::Permissions::from_mode(0o640)).unwrap();
    let output = note(&root, true);
    assert!(output.status.success(), "{}", stderr(&output));
    assert!(fs::read_to_string(&file).unwrap().contains("und: start"));
    assert_eq!(
        fs::metadata(&file).unwrap().permissions().mode() & 0o777,
        0o640
    );
}

#[cfg(unix)]
#[test]
fn a_read_only_file_is_refused_and_stays_as_it_is() {
    use std::os::unix::fs::PermissionsExt;
    let root = project("read-only");
    let file = root.join("CLAUDE.md");
    fs::write(&file, "# Rules\n").unwrap();
    fs::set_permissions(&file, fs::Permissions::from_mode(0o444)).unwrap();
    let output = note(&root, true);
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(
        stderr(&output),
        "error: CLAUDE.md is read-only, so und did not change it. Make it writable and run the command again.\n"
    );
    assert_eq!(fs::read_to_string(&file).unwrap(), "# Rules\n");
}

/// The file the link points at, outside the project, and its text.
#[cfg(unix)]
fn outside(root: &Path) -> (PathBuf, &'static str) {
    let text = "export PATH=/safe\n";
    let file = root.parent().unwrap().join(format!(
        "{}-outside.sh",
        root.file_name().unwrap().to_string_lossy()
    ));
    fs::write(&file, text).unwrap();
    (file, text)
}

#[cfg(unix)]
#[test]
fn a_link_as_the_instructions_file_is_refused_and_its_target_is_unchanged() {
    use std::os::unix::fs::symlink;
    for name in ["CLAUDE.md", "AGENTS.md"] {
        for write in [true, false] {
            let root = project("link");
            let (target, text) = outside(&root);
            symlink(&target, root.join(name)).unwrap();

            let output = note(&root, write);
            assert_eq!(output.status.code(), Some(1), "{name} write={write}");
            let said = stderr(&output);
            assert!(said.contains(&format!("{name} is a link")), "{said}");
            assert_eq!(said.lines().count(), 1, "one sentence: {said}");
            assert_eq!(stdout(&output), "");
            assert_eq!(fs::read_to_string(&target).unwrap(), text);
            assert!(fs::symlink_metadata(root.join(name))
                .unwrap()
                .file_type()
                .is_symlink());
        }
    }
}

#[cfg(unix)]
#[test]
fn a_link_that_points_nowhere_is_refused_and_nothing_is_made_there() {
    use std::os::unix::fs::symlink;
    let root = project("dangling");
    let nowhere = root.parent().unwrap().join(format!(
        "{}-nowhere.sh",
        root.file_name().unwrap().to_string_lossy()
    ));
    symlink(&nowhere, root.join("AGENTS.md")).unwrap();
    let output = note(&root, true);
    assert_eq!(output.status.code(), Some(1));
    assert!(
        stderr(&output).contains("AGENTS.md is a link"),
        "{}",
        stderr(&output)
    );
    assert!(!nowhere.exists());
}

#[cfg(unix)]
#[test]
fn an_export_does_not_write_through_a_link_under_its_own_name() {
    use std::os::unix::fs::symlink;
    // Not "html": that page is made from the built web app, which a plain
    // test build does not have. It is written by the same closure.
    for (format, name) in [("svg", "und-map.svg"), ("ua-json", "knowledge-graph.json")] {
        let root = project("export");
        let (target, text) = outside(&root);
        symlink(&target, root.join(name)).unwrap();
        let output = und(&["export", root.to_str().unwrap(), "--format", format]);
        assert_eq!(
            output.status.code(),
            Some(1),
            "{format}: {}",
            stderr(&output)
        );
        assert!(
            stderr(&output).contains(&format!("{name} is a link")),
            "{}",
            stderr(&output)
        );
        assert_eq!(fs::read_to_string(&target).unwrap(), text);
    }
}

#[test]
fn an_export_still_writes_its_file_in_the_project_folder() {
    let root = project("export-ok");
    let output = und(&["export", root.to_str().unwrap(), "--format", "svg"]);
    assert!(output.status.success(), "{}", stderr(&output));
    assert!(fs::read_to_string(root.join("und-map.svg"))
        .unwrap()
        .contains("<svg"));
    // Again: the file is replaced.
    let output = und(&["export", root.to_str().unwrap(), "--format", "svg"]);
    assert!(output.status.success(), "{}", stderr(&output));
}
