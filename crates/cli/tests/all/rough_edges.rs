//! Small things a first-time user meets: a name that is almost right, an
//! answer under the wrong key, a refused answer, someone else's pins and
//! a shallow clone.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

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

/// A copy of `fixtures/webapp` for one test.
fn project(test: &str) -> PathBuf {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("und-rough-{test}"));
    let _ = fs::remove_dir_all(&root);
    copy_folder(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/webapp"),
        &root,
    );
    root
}

fn und(root: &Path, args: &[&str], input: &str) -> Output {
    use std::io::Write;
    let mut child = crate::common::und_program()
        .args(args)
        .current_dir(root)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(input.as_bytes())
        .unwrap();
    child.wait_with_output().unwrap()
}

fn err(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).to_string()
}

#[test]
fn a_name_that_is_part_of_real_names_gets_them_offered() {
    let root = project("near");
    assert!(und(&root, &["scan", "."], "").status.success());
    let output = und(&root, &["query", "def", "create"], "");
    assert_eq!(
        err(&output),
        "error: nothing on the map is called `create`. Did you mean `src/api.ts#createScan` or `backend/app/api/scans.py#create_scan`?\n"
    );
    let output = und(&root, &["query", "def", "zzzz"], "");
    assert_eq!(err(&output), "error: nothing on the map is called `zzzz`\n");
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn an_answer_under_no_known_key_says_nothing_was_stored() {
    let root = project("enrich");
    assert!(und(&root, &["scan", "."], "").status.success());
    let output = und(&root, &["enrich-apply"], r#"{"files":[]}"#);
    assert!(!output.status.success());
    assert!(
        err(&output).starts_with(
            "error: the answer holds none of the lists und reads (summaries, tour, lessons, groups), so nothing was stored."
        ),
        "{}",
        err(&output)
    );
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn a_refused_answer_says_refused_once() {
    let root = project("refused");
    assert!(und(&root, &["scan", "."], "").status.success());
    let output = und(&root, &["explain", "--answer"], "{}");
    assert_eq!(
        err(&output),
        "error: the answer was refused, and nothing was stored: it holds no JSON object with \"features\"\n"
    );
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn someone_elses_pins_are_said_to_be_hidden() {
    let root = project("pins");
    let other = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("und-rough-pins-other");
    let _ = fs::remove_dir_all(&other);
    let as_other = |args: &[&str]| {
        crate::common::und_program()
            .env("UND_SETTINGS_DIR", &other)
            .args(args)
            .current_dir(&root)
            .output()
            .unwrap()
    };
    assert!(as_other(&["scan", "."]).status.success());
    assert!(as_other(&["pin", "add", "src"]).status.success());
    let output = und(&root, &["pin", "list"], "");
    let out = String::from_utf8_lossy(&output.stdout);
    assert!(out.starts_with(und_core::trust::NOT_YOURS), "{out}");
    let _ = fs::remove_dir_all(&root);
    let _ = fs::remove_dir_all(&other);
}

#[test]
fn a_shallow_clone_says_why_an_older_commit_is_missing() {
    let work = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("und-rough-shallow");
    let _ = fs::remove_dir_all(&work);
    let origin = work.join("origin");
    copy_folder(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/webapp"),
        &origin,
    );
    let git = |dir: &Path, args: &[&str]| {
        let status = Command::new("git")
            .args(["-c", "user.name=und", "-c", "user.email=und@example.com"])
            .args(args)
            .current_dir(dir)
            .output()
            .unwrap();
        assert!(status.status.success(), "{args:?}: {}", err(&status));
    };
    git(&origin, &["init", "-q"]);
    git(&origin, &["add", "."]);
    git(&origin, &["commit", "-q", "-m", "one"]);
    fs::write(origin.join("notes.md"), "two\n").unwrap();
    git(&origin, &["add", "."]);
    git(&origin, &["commit", "-q", "-m", "two"]);
    // `file:///C:/...` on Windows, `file:///tmp/...` elsewhere.
    let path = origin.display().to_string().replace('\\', "/");
    let url = format!(
        "file://{}{path}",
        if path.starts_with('/') { "" } else { "/" }
    );
    git(&work, &["clone", "-q", "--depth", "1", &url, "shallow"]);
    let output = und(&work.join("shallow"), &["diff", "--since", "HEAD~1"], "");
    assert_eq!(
        err(&output),
        "error: git knows no commit called `HEAD~1`. This copy of the project holds only its latest commits (a shallow clone). Run `git fetch --unshallow` to get the older ones\n"
    );
    let _ = fs::remove_dir_all(&work);
}

#[test]
fn beginner_aliases_pin_shorthand_no_args_diff_hint_and_corrupt_backup() {
    let root = project("beginner");

    // Bare `und` prints the 2-line "Start here" hint and exits cleanly.
    let bare = und(&root, &[], "");
    assert!(bare.status.success(), "{}", err(&bare));
    let bare_out = String::from_utf8_lossy(&bare.stdout);
    assert!(
        bare_out.contains("Start here: `und scan` then `und map` (or `und serve`)"),
        "{bare_out}"
    );

    // `und ask` routes to `pack`.
    let asked = und(&root, &["ask", "create", "scan"], "");
    assert!(asked.status.success(), "{}", err(&asked));
    let asked_out = String::from_utf8_lossy(&asked.stdout);
    assert!(asked_out.contains("scans.py"), "{asked_out}");

    // `und pin <file>` works directly like `und pin add <file>`.
    let pinned = und(&root, &["pin", "src/api.ts"], "");
    assert!(pinned.status.success(), "{}", err(&pinned));
    assert!(
        String::from_utf8_lossy(&pinned.stdout).contains("Pinned src/api.ts."),
        "{}",
        String::from_utf8_lossy(&pinned.stdout)
    );
    let listed = und(&root, &["pin", "list"], "");
    assert!(
        String::from_utf8_lossy(&listed.stdout).contains("src/api.ts"),
        "{}",
        String::from_utf8_lossy(&listed.stdout)
    );

    // `und diff HEAD~1` suggests `--since HEAD~1`.
    let diff = und(&root, &["diff", "HEAD~1"], "");
    assert!(!diff.status.success());
    assert!(
        err(&diff).contains("und diff --since HEAD~1"),
        "{}",
        err(&diff)
    );

    // Corrupt DB error starts sentences with capital letters and `--fresh` backs it up as `graph.db.corrupt-*`.
    let db = root.join(".und/graph.db");
    fs::write(&db, "not a sqlite database").unwrap();
    let broken = und(&root, &["scan", "."], "");
    assert!(!broken.status.success());
    let broken_err = err(&broken);
    assert!(
        broken_err.contains("The map of this project"),
        "{broken_err}"
    );
    assert!(
        broken_err.contains("A copy that stopped halfway"),
        "{broken_err}"
    );
    assert!(
        broken_err.contains("Run `und scan --fresh`"),
        "{broken_err}"
    );

    let fresh = und(&root, &["scan", ".", "--fresh"], "");
    assert!(fresh.status.success(), "{}", err(&fresh));
    let names: Vec<String> = fs::read_dir(root.join(".und"))
        .unwrap()
        .flatten()
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect();
    assert!(
        names
            .iter()
            .any(|name| name.starts_with("graph.db.corrupt-")),
        "expected graph.db.corrupt-* backup, got {names:?}"
    );
    assert!(
        !names
            .iter()
            .any(|name| name.starts_with("graph.db.from-someone-")),
        "corrupt DB should not use from-someone backup name: {names:?}"
    );

    // Truncated SQLite DB also gets backed up as `graph.db.corrupt-*`.
    let bytes = fs::read(&db).unwrap();
    fs::write(&db, &bytes[..bytes.len() / 3]).unwrap();
    let fresh_cut = und(&root, &["scan", ".", "--fresh"], "");
    assert!(fresh_cut.status.success(), "{}", err(&fresh_cut));
    let corrupt_backups = fs::read_dir(root.join(".und"))
        .unwrap()
        .flatten()
        .filter(|entry| {
            let name = entry.file_name().to_string_lossy().into_owned();
            name.starts_with("graph.db.corrupt-")
                && !name.ends_with("-wal")
                && !name.ends_with("-shm")
        })
        .count();
    assert_eq!(corrupt_backups, 2, "expected 2 corrupt DB backups");

    // Scanning an empty folder lists supported languages and does not leave behind `.und`.
    let empty = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("und-rough-empty-folder");
    let _ = fs::remove_dir_all(&empty);
    fs::create_dir_all(&empty).unwrap();
    let empty_scan = und(&empty, &["scan", "."], "");
    assert!(empty_scan.status.success(), "{}", err(&empty_scan));
    let empty_out = String::from_utf8_lossy(&empty_scan.stdout);
    assert!(
        empty_out.contains("TypeScript, JavaScript, Python, Rust, and Go"),
        "{empty_out}"
    );
    assert!(!empty.join(".und").exists());

    let _ = fs::remove_dir_all(&root);
    let _ = fs::remove_dir_all(&empty);
}
