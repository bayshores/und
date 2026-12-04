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
    let work = crate::own_file::own_path("impact");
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

#[test]
fn changed_parts_orders_like_changes_list_and_finds_innermost_function() {
    use und_core::impact::{changed_parts, DiffLineKind};

    let work = crate::own_file::own_path("changed-parts");
    let _ = fs::remove_dir_all(&work);
    let project = work.join("app");
    fs::create_dir_all(project.join("src")).unwrap();

    // A TypeScript file with:
    // - top-level import (file-level, outside every function)
    // - outer function `outerWork` containing nested inner function `innerStep`
    // - a separate function `tailWork` far enough below to form a second hunk
    let initial_main = "\
import { helper } from './helper';

const VERSION = 1;
const FLAG_A = true;
const FLAG_B = false;
const FLAG_C = 'ok';
const FLAG_D = 0;

export function outerWork(x: number): number {
  const prep = x + 1;
  function innerStep(v: number): number {
    return v * 2;
  }
  const mid = innerStep(prep);
  const a = mid + 1;
  const b = a + 1;
  const c = b + 1;
  return c + VERSION + FLAG_D + (FLAG_A && !FLAG_B ? FLAG_C.length : 0);
}

export function tailWork(y: number): number {
  return helper(y);
}
";
    let initial_helper = "export function helper(n: number): number {\n  return n + 1;\n}\n";
    let initial_gone = "export function obsolete(): number {\n  return 42;\n}\n";

    fs::write(project.join("src/main.ts"), initial_main).unwrap();
    fs::write(project.join("src/helper.ts"), initial_helper).unwrap();
    fs::write(project.join("src/gone.ts"), initial_gone).unwrap();

    git(&project, &["init", "--quiet"]);
    git(&project, &["add", "."]);
    git(&project, &["commit", "--quiet", "-m", "initial"]);

    // 1. Modify src/main.ts in 3 separate hunks:
    //    - hunk 1: file-level edit (const VERSION)
    //    - hunk 2: edit inside innerStep (nested inside outerWork)
    //    - hunk 3: edit inside tailWork
    let updated_main = "\
import { helper } from './helper';

const VERSION = 2;
const FLAG_A = true;
const FLAG_B = false;
const FLAG_C = 'ok';
const FLAG_D = 0;

export function outerWork(x: number): number {
  const prep = x + 1;
  function innerStep(v: number): number {
    const doubled = v * 2;
    return doubled;
  }
  const mid = innerStep(prep);
  const a = mid + 1;
  const b = a + 1;
  const c = b + 1;
  return c + VERSION + FLAG_D + (FLAG_A && !FLAG_B ? FLAG_C.length : 0);
}

export function tailWork(y: number): number {
  return helper(y) + 10;
}
";
    fs::write(project.join("src/main.ts"), updated_main).unwrap();

    // 2. Add a brand new file (alphabetically BEFORE src/main.ts, to verify
    //    Changes-list ordering puts Modified before Added!).
    fs::write(
        project.join("src/aaa_new.ts"),
        "export function addedFn(): number {\n  return 7;\n}\n",
    )
    .unwrap();

    // 3. Delete src/gone.ts (alphabetically BEFORE src/main.ts, to verify
    //    Deleted comes AFTER Modified and Added!).
    fs::remove_file(project.join("src/gone.ts")).unwrap();

    let changes = changes_since(&project, "HEAD").unwrap();
    let db_path = work.join("graph.db");
    scan(&ScanOptions {
        root: project.clone(),
        db_path: Some(db_path.clone()),
        force: true,
    })
    .unwrap();
    let index = GraphIndex::new(Store::open(&db_path).unwrap().load_graph().unwrap());
    let impact = index.impact("HEAD", &changes);

    let parts = changed_parts(&impact, &index);
    // Expected order:
    //   Modified: src/main.ts (3 hunks, top to bottom)
    //   Added:    src/aaa_new.ts (1 hunk)
    //   Deleted:  src/gone.ts (1 hunk)
    let summary: Vec<(&str, ChangeStatus, Option<&str>)> = parts
        .iter()
        .map(|p| {
            (
                p.path.as_str(),
                p.status,
                p.function.as_ref().map(|s| s.name.as_str()),
            )
        })
        .collect();
    assert_eq!(
        summary,
        vec![
            ("src/main.ts", ChangeStatus::Modified, None),
            (
                "src/main.ts",
                ChangeStatus::Modified,
                Some("outerWork.innerStep")
            ),
            ("src/main.ts", ChangeStatus::Modified, Some("tailWork")),
            ("src/aaa_new.ts", ChangeStatus::Added, Some("addedFn")),
            ("src/gone.ts", ChangeStatus::Deleted, None),
        ]
    );

    // Check line counts & kinds on the nested-function hunk.
    let inner = &parts[1];
    assert_eq!(inner.added_lines, 2);
    assert_eq!(inner.deleted_lines, 1);
    assert!(inner.from <= inner.to);
    assert!(inner.lines.iter().any(|l| l.kind == DiffLineKind::Added));
    assert!(inner.lines.iter().any(|l| l.kind == DiffLineKind::Deleted));
    assert!(inner.lines.iter().any(|l| l.kind == DiffLineKind::Context));

    // Check deleted file hunk.
    let gone = &parts[4];
    assert_eq!(gone.added_lines, 0);
    assert_eq!(gone.deleted_lines, 3);
    assert!(gone.lines.iter().all(|l| l.kind == DiffLineKind::Deleted));

    fs::remove_dir_all(&work).unwrap();
}
