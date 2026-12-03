//! A map und cannot write, because the map file, the `.und` folder or the
//! project folder is read-only, is said in one plain sentence: what is
//! read-only, and that `--db` keeps the map somewhere else. Unix only:
//! there a folder can be made read-only for its owner.

#![cfg(unix)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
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

fn set_mode(path: &Path, mode: u32) {
    fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
}

#[test]
fn what_is_read_only_is_said_with_the_way_around_it() {
    let tail = "is read-only, and und needs to write the project's map in its .und folder. on the command line, `--db <path>` keeps the map somewhere else, like `und scan --db ~/und-maps/project.db`";
    for case in ["map-file", "und-folder", "project-folder"] {
        let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("und-read-only-{case}"));
        if root.exists() {
            set_mode(&root, 0o755);
            let _ = fs::remove_dir_all(&root);
        }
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
        let db = root.join(".und/graph.db");
        let (locked, what) = match case {
            "map-file" => {
                assert!(und(&["scan", "."]).status.success());
                (db.clone(), format!("the map file {}", db.display()))
            }
            "und-folder" => {
                assert!(und(&["scan", "."]).status.success());
                let dir = root.join(".und");
                (dir.clone(), format!("the .und folder {}", dir.display()))
            }
            _ => (
                root.clone(),
                format!("the project folder {}", root.display()),
            ),
        };
        set_mode(&locked, if locked.is_dir() { 0o555 } else { 0o444 });
        let output = und(&["tour", root.to_str().unwrap()]);
        // Another map elsewhere works.
        let elsewhere =
            PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("und-elsewhere-{case}.db"));
        let _ = fs::remove_file(&elsewhere);
        let with_db = und(&[
            "scan",
            root.to_str().unwrap(),
            "--db",
            elsewhere.to_str().unwrap(),
        ]);
        set_mode(&locked, if locked.is_dir() { 0o755 } else { 0o644 });
        assert!(!output.status.success(), "{case}");
        assert_eq!(
            String::from_utf8_lossy(&output.stderr),
            format!("error: {what} {tail}\n"),
            "{case}"
        );
        assert!(with_db.status.success(), "{case}");
        let _ = fs::remove_file(&elsewhere);
        let _ = fs::remove_dir_all(&root);
    }
}
