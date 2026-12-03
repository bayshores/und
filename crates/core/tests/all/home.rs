//! A map is bound to its project folder (#398): a `.und` folder copied
//! from one of the person's projects into another shows nothing of the
//! first one there, a moved project keeps its map, and nothing is deleted
//! on the way.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use rusqlite::Connection;
use und_core::explain::{apply_features, RecipeEdits, ShownBy, Words};
use und_core::store::Store;
use und_core::trust::FromElsewhere;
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
            "-c",
            "init.defaultBranch=main",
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

/// Makes `folder` a repository with one commit named `message`.
fn git_repo(folder: &Path, message: &str) {
    git(folder, &["init", "-q"]);
    git(folder, &["add", "-A"]);
    git(folder, &["commit", "-q", "-m", message]);
}

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures")
        .join(name)
}

fn answer() -> String {
    fs::read_to_string(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/explain/good.json"))
        .unwrap()
}

/// One test's folder.
struct Work(PathBuf);

impl Work {
    fn new(test: &str) -> Work {
        let work = crate::own_file::own_path(&format!("home-{test}"));
        let _ = fs::remove_dir_all(&work);
        fs::create_dir_all(&work).unwrap();
        Work(work)
    }

    fn at(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }
}

impl Drop for Work {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn scan_at(root: &Path) {
    scan(&ScanOptions {
        root: root.to_path_buf(),
        db_path: None,
        force: false,
    })
    .unwrap();
}

fn store(root: &Path) -> Store {
    Store::open(&Store::default_path(root)).unwrap()
}

/// Scans the project in `root` and stores the canned answer, a rename,
/// a lesson and the person's choices in its map.
fn explain(root: &Path) {
    scan_at(root);
    let mut store = store(root);
    assert!(store.is_mine());
    apply_features(&mut store, &answer(), "Claude Code").unwrap();
    store
        .rename_feature("looking-at-past-scans", Some("my scans"))
        .unwrap();
    let hash = store.file_hashes().unwrap()["src/api.ts"].clone();
    store.save_lesson("src/api.ts", &hash, "a lesson").unwrap();
    store.set_words(Words::Programmer).unwrap();
}

fn copy_map(from: &Path, to: &Path) {
    let _ = fs::remove_dir_all(to.join(".und"));
    copy_folder(&from.join(".und"), &to.join(".und"));
}

fn count(root: &Path, table: &str) -> i64 {
    Connection::open(Store::default_path(root))
        .unwrap()
        .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |row| {
            row.get(0)
        })
        .unwrap()
}

/// Every row an agent or the person wrote, to check that nothing went.
fn words(root: &Path) -> Vec<i64> {
    [
        "features",
        "feature_files",
        "feature_edits",
        "explain_runs",
        "lessons",
    ]
    .iter()
    .map(|table| count(root, table))
    .collect()
}

/// The map from `from` shows nothing of itself in `root`, names `from`,
/// and refuses every write without deleting anything.
fn shows_nothing_and_keeps_all(root: &Path, from: &Path) {
    let before = words(root);
    let mut store = store(root);
    assert!(!store.is_mine());
    let folder = store.made_for_folder().expect("made for another folder");
    // The full path of the first folder (it may be gone since).
    assert_eq!(Path::new(folder).file_name(), from.file_name());
    assert!(Path::new(folder).is_absolute());
    assert!(store.features().unwrap().is_empty());
    assert!(store.explained().unwrap().is_none());
    // The trail, pins, marks and screenshots go by the map's id, which is
    // not given out for it here.
    assert_eq!(und_core::und_folder::map_if_mine(root).unwrap(), None);
    assert!(store.lessons().unwrap().is_empty());
    assert_eq!(store.words().unwrap(), Words::Plain);
    assert!(!store
        .refusal()
        .to_string()
        .contains("someone else made the map"));
    let results = [
        store.rename_feature("looking-at-past-scans", Some("x")),
        store.hide_feature("looking-at-past-scans", true),
        store.move_function("src/api.ts#listScans", "uploading-a-video"),
        store.set_words(Words::Plain),
        store.set_shown_by(ShownBy::Folder),
        store.set_recipe_edits(&RecipeEdits::default()),
        store.save_lesson("src/api.ts", "hash", "another lesson"),
        apply_features(&mut store, &answer(), "Claude Code").map(|_| ()),
    ];
    for result in results {
        let error = result.unwrap_err();
        assert!(error.is::<FromElsewhere>(), "{error}");
    }
    drop(store);
    assert_eq!(words(root), before, "nothing was deleted or written");
}

#[test]
fn a_map_copied_between_two_unrelated_repositories_shows_nothing() {
    let work = Work::new("unrelated");
    let (a, b) = (work.at("a"), work.at("b"));
    copy_folder(&fixture("webapp"), &a);
    git_repo(&a, "the web app");
    copy_folder(&fixture("typescript"), &b);
    git_repo(&b, "the shapes");
    explain(&a);
    copy_map(&a, &b);

    // Before any scan of the copy: nothing of the first shows.
    shows_nothing_and_keeps_all(&b, &a);
    // After it, still nothing; the exact map is the second project's.
    scan_at(&b);
    shows_nothing_and_keeps_all(&b, &a);
    let graph = store(&b).load_graph().unwrap();
    assert!(graph.nodes.iter().any(|n| n.id == "src/store.ts#Store"));
    // The first project keeps everything.
    let first = store(&a);
    assert!(first.is_mine());
    assert_eq!(first.features().unwrap().len(), 3);
}

#[test]
fn two_repositories_from_one_template_are_two_projects() {
    let work = Work::new("template");
    let (a, b) = (work.at("a"), work.at("b"));
    copy_folder(&fixture("webapp"), &a);
    git_repo(&a, "start from the template");
    copy_folder(&fixture("webapp"), &b);
    git_repo(&b, "start from the template, again");
    explain(&a);
    copy_map(&a, &b);
    // The same code, but another history: git says another project.
    scan_at(&b);
    shows_nothing_and_keeps_all(&b, &a);
}

#[test]
fn a_fork_keeps_the_map_after_a_scan() {
    let work = Work::new("fork");
    let (a, b) = (work.at("a"), work.at("b"));
    copy_folder(&fixture("webapp"), &a);
    git_repo(&a, "the web app");
    let clone = Command::new("git")
        .args(["clone", "-q"])
        .arg(&a)
        .arg(&b)
        .output()
        .unwrap();
    assert!(clone.status.success());
    explain(&a);
    copy_map(&a, &b);
    // Opening runs no git: until a scan, nothing of it shows.
    assert!(!store(&b).is_mine());
    // The same first commit and place: the same project, whatever the code.
    fs::remove_dir_all(b.join("backend")).unwrap();
    scan_at(&b);
    let store = store(&b);
    assert!(store.is_mine());
    assert_eq!(store.made_for_folder(), None);
    assert_eq!(store.features().unwrap().len(), 3);
}

#[test]
fn another_folder_of_one_repository_is_another_project() {
    let work = Work::new("monorepo");
    let repo = work.at("repo");
    let (a, b) = (repo.join("packages/a"), repo.join("packages/b"));
    copy_folder(&fixture("webapp"), &a);
    copy_folder(&fixture("typescript"), &b);
    git_repo(&repo, "two packages");
    explain(&a);
    copy_map(&a, &b);
    scan_at(&b);
    shows_nothing_and_keeps_all(&b, &a);
}

#[test]
fn a_project_moved_inside_its_repository_keeps_its_map_after_a_scan() {
    let work = Work::new("moved-in-repo");
    let repo = work.at("repo");
    let a = repo.join("packages/a");
    copy_folder(&fixture("webapp"), &a);
    git_repo(&repo, "one package");
    explain(&a);
    let moved = repo.join("apps/a");
    fs::create_dir_all(moved.parent().unwrap()).unwrap();
    fs::rename(&a, &moved).unwrap();
    scan_at(&moved);
    let store = store(&moved);
    assert!(store.is_mine());
    assert_eq!(store.features().unwrap().len(), 3);
}

#[test]
fn a_project_moved_without_git_keeps_its_map_after_a_scan() {
    let work = Work::new("moved");
    let (a, moved) = (work.at("a"), work.at("moved"));
    copy_folder(&fixture("webapp"), &a);
    explain(&a);
    fs::rename(&a, &moved).unwrap();
    // Before the scan nothing tells that it is the same project.
    assert!(!store(&moved).is_mine());
    // The scan finds the same code: it is bound here, nothing lost.
    scan_at(&moved);
    let store = store(&moved);
    assert!(store.is_mine());
    assert_eq!(store.made_for_folder(), None);
    let explained = store.explained().unwrap().unwrap();
    assert_eq!(explained.features[1].name, "my scans");
    assert_eq!(store.words().unwrap(), Words::Programmer);
    assert_eq!(store.lessons().unwrap().len(), 1);
}

#[test]
fn a_project_moved_and_rewritten_asks_and_deletes_nothing() {
    let work = Work::new("rewritten");
    let (a, moved) = (work.at("a"), work.at("moved"));
    copy_folder(&fixture("webapp"), &a);
    explain(&a);
    fs::rename(&a, &moved).unwrap();
    // Most of the code is new.
    fs::remove_dir_all(moved.join("src")).unwrap();
    fs::remove_dir_all(moved.join("backend")).unwrap();
    copy_folder(&fixture("typescript").join("src"), &moved.join("src"));
    scan_at(&moved);
    shows_nothing_and_keeps_all(&moved, &a);
    // Starting fresh moves the old map aside; nothing is deleted.
    Store::start_fresh(&Store::default_path(&moved)).unwrap();
    let aside = fs::read_dir(moved.join(".und"))
        .unwrap()
        .flatten()
        .filter(|entry| {
            let name = entry.file_name().to_string_lossy().to_string();
            name.starts_with("graph.db.from-someone-")
                && !name.ends_with("-wal")
                && !name.ends_with("-shm")
        })
        .count();
    assert_eq!(aside, 1);
    scan_at(&moved);
    assert!(store(&moved).is_mine());
}

/// A map sealed before maps had a home: made here with its file kept
/// outside a project folder (`--db`), which is never bound.
fn legacy_map(work: &Work) -> PathBuf {
    let a = work.at("a");
    copy_folder(&fixture("webapp"), &a);
    let db = work.at("legacy.db");
    scan(&ScanOptions {
        root: a.clone(),
        db_path: Some(db.clone()),
        force: false,
    })
    .unwrap();
    let mut store = Store::open(&db).unwrap();
    assert!(store.is_mine());
    apply_features(&mut store, &answer(), "Claude Code").unwrap();
    db
}

fn put_map(db: &Path, root: &Path) {
    fs::create_dir_all(root.join(".und")).unwrap();
    fs::copy(db, Store::default_path(root)).unwrap();
}

#[test]
fn an_older_map_copied_into_another_project_is_not_bound_there() {
    let work = Work::new("legacy-other");
    let db = legacy_map(&work);
    let b = work.at("b");
    copy_folder(&fixture("typescript"), &b);
    put_map(&db, &b);
    let before = words(&b);
    scan_at(&b);
    let map = store(&b);
    assert!(
        !map.is_mine(),
        "not bound to the first folder that scans it"
    );
    assert_eq!(map.made_for_folder(), Some(""));
    assert!(map.features().unwrap().is_empty());
    assert!(map
        .refusal()
        .to_string()
        .starts_with("this map was made for another project,"));
    drop(map);
    assert_eq!(words(&b), before, "nothing was deleted");
    // It stays so on the next scan.
    scan_at(&b);
    assert!(!store(&b).is_mine());
}

#[test]
fn an_older_map_of_this_project_is_bound_by_its_scan() {
    let work = Work::new("legacy-same");
    let db = legacy_map(&work);
    let a = work.at("a");
    put_map(&db, &a);
    scan_at(&a);
    let store = store(&a);
    assert!(store.is_mine());
    assert_eq!(store.features().unwrap().len(), 3);
    drop(store);
    // Bound now: a copy into another folder shows nothing there.
    let b = work.at("b");
    copy_folder(&fixture("typescript"), &b);
    copy_map(&a, &b);
    scan_at(&b);
    shows_nothing_and_keeps_all(&b, &a);
}

#[cfg(unix)]
fn copy_preserving_mtimes(from: &Path, to: &Path) {
    let done = Command::new("cp")
        .args(["-Rp"])
        .arg(from)
        .arg(to)
        .output()
        .expect("cp is needed for this test");
    assert!(
        done.status.success(),
        "cp -Rp failed: {}",
        String::from_utf8_lossy(&done.stderr)
    );
}

#[cfg(not(unix))]
fn copy_preserving_mtimes(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let src = entry.path();
        let dst = to.join(entry.file_name());
        let meta = fs::symlink_metadata(&src).unwrap();
        if meta.is_dir() {
            copy_preserving_mtimes(&src, &dst);
        } else {
            fs::copy(&src, &dst).unwrap();
            let modified = meta.modified().unwrap();
            fs::File::options()
                .write(true)
                .open(&dst)
                .unwrap()
                .set_modified(modified)
                .unwrap();
        }
    }
}

fn write_with_mtime(path: &Path, content: &str, modified: SystemTime) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    fs::write(path, content).unwrap();
    fs::File::options()
        .write(true)
        .open(path)
        .unwrap()
        .set_modified(modified)
        .unwrap();
}

#[test]
fn a_copied_map_with_preserved_mtimes_does_a_full_read_and_becomes_the_copys_own() {
    let work = Work::new("copied-fast-path");
    let (a, b) = (work.at("a"), work.at("b"));
    let now_secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let old = UNIX_EPOCH + Duration::from_secs(now_secs.saturating_sub(10));

    write_with_mtime(
        &a.join("src/a.ts"),
        "export function alpha() { return 1; }\n",
        old,
    );
    write_with_mtime(&a.join("README.md"), "# sample\n", old);

    let first_a = scan(&ScanOptions {
        root: a.clone(),
        db_path: None,
        force: false,
    })
    .unwrap();
    assert_eq!(first_a.reparsed, 1);
    assert_eq!(first_a.files.len(), 1);
    {
        let s = store(&a);
        assert!(s.is_mine());
        s.set_meta("graph_hash", "sentinel-fast-path").unwrap();
    }

    copy_preserving_mtimes(&a, &b);
    assert_eq!(
        fs::metadata(b.join("src/a.ts"))
            .unwrap()
            .modified()
            .unwrap(),
        old
    );
    {
        let s = store(&b);
        assert!(!s.is_mine());
        assert!(s.made_for_folder().is_some());
    }

    let scan_b = scan(&ScanOptions {
        root: b.clone(),
        db_path: None,
        force: false,
    })
    .unwrap();
    assert_eq!(scan_b.reparsed, first_a.files.len());
    assert_eq!(scan_b.unchanged, 0);
    {
        let s = store(&b);
        assert_ne!(
            s.meta("graph_hash").unwrap().as_deref(),
            Some("sentinel-fast-path")
        );
        assert!(s.is_mine());
        assert_eq!(s.made_for_folder(), None);
    }

    let rescan_a = scan(&ScanOptions {
        root: a.clone(),
        db_path: None,
        force: false,
    })
    .unwrap();
    assert_eq!(rescan_a.reparsed, 0);
    assert_eq!(rescan_a.unchanged, first_a.files.len());
    assert_eq!(
        store(&a).meta("graph_hash").unwrap().as_deref(),
        Some("sentinel-fast-path")
    );
}
