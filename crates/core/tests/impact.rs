//! Makes a real git repository out of the Rust fixture, changes two things
//! in it, and checks what `impact` reports.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use und_core::impact::{changes_since, ChangeStatus};
use und_core::store::Store;
use und_core::view::GraphIndex;
use und_core::{scan, ScanOptions};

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

fn git(folder: &Path, args: &[&str]) {
    let done = Command::new("git")
        .arg("-C")
        .arg(folder)
        .args([
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.com",
            "-c",
            "commit.gpgsign=false",
        ])
        .args(args)
        .output()
        .expect("git is needed for this test");
    assert!(
        done.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&done.stderr)
    );
}

#[test]
fn changed_code_and_the_files_that_use_it() {
    let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/rust");
    let work = std::env::temp_dir().join(format!("und-impact-{}", std::process::id()));
    let _ = fs::remove_dir_all(&work);
    let project = work.join("shop");
    copy_folder(&fixture, &project);
    let project = project.canonicalize().unwrap();

    git(&project, &["init", "--quiet"]);
    git(&project, &["add", "."]);
    git(&project, &["commit", "--quiet", "-m", "first"]);

    // Before any change, nothing differs.
    assert_eq!(changes_since(&project, "HEAD").unwrap(), vec![]);
    assert!(changes_since(&project, "no-such-commit").is_err());

    // Change the inside of one method, and add one file git has not seen.
    let store_file = project.join("src/store.rs");
    let text = fs::read_to_string(&store_file).unwrap();
    assert!(text.contains("self.flush();"));
    fs::write(
        &store_file,
        text.replace("self.flush();", "self.flush();\n        self.flush();"),
    )
    .unwrap();
    fs::write(project.join("src/extra.rs"), "pub fn extra() {}\n").unwrap();

    let changes = changes_since(&project, "HEAD").unwrap();
    let seen: Vec<(&str, ChangeStatus)> = changes
        .iter()
        .map(|c| (c.path.as_str(), c.status))
        .collect();
    assert_eq!(
        seen,
        vec![
            ("src/extra.rs", ChangeStatus::Added),
            ("src/store.rs", ChangeStatus::Modified)
        ]
    );

    let db_path = work.join("graph.db");
    scan(&ScanOptions {
        root: project.clone(),
        db_path: Some(db_path.clone()),
        force: true,
    })
    .unwrap();
    let index = GraphIndex::new(Store::open(&db_path).unwrap().load_graph().unwrap());
    let impact = index.impact("HEAD", &changes);

    let store = impact
        .changed
        .iter()
        .find(|file| file.path == "src/store.rs")
        .unwrap();
    let changed: Vec<&str> = store.symbols.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(
        changed,
        vec!["Store.save"],
        "only the method whose lines changed"
    );
    assert!(!store.whole_file);
    assert_eq!(store.added_lines, 1);
    assert_eq!(store.deleted_lines, 0);
    assert_eq!(store.diff_hunks.len(), 1);
    let extra = impact
        .changed
        .iter()
        .find(|file| file.path == "src/extra.rs")
        .unwrap();
    assert!(extra.whole_file && extra.in_map);
    assert_eq!(extra.added_lines, 1);
    assert_eq!(extra.diff_hunks.len(), 1);

    let note = und_core::impact::format_claude_note(&impact, Some("src/store.rs"));
    assert!(note.contains("src/store.rs"));
    assert!(note.contains("src/lib.rs"));
    assert!(note.contains("tests/it.rs"));

    // `run` in lib.rs and the test `opens` both call `Store::save`.
    let affected: Vec<(&str, Vec<&str>, Vec<&str>)> = impact
        .affected
        .iter()
        .map(|file| {
            (
                file.path.as_str(),
                file.symbols.iter().map(|s| s.name.as_str()).collect(),
                file.uses.iter().map(|s| s.name.as_str()).collect(),
            )
        })
        .collect();
    assert_eq!(
        affected,
        vec![
            ("src/lib.rs", vec!["run"], vec!["Store.save"]),
            ("tests/it.rs", vec!["opens"], vec!["Store.save"]),
        ]
    );
    assert_eq!(impact.tests, vec!["tests/it.rs"]);

    fs::remove_dir_all(&work).unwrap();
}
