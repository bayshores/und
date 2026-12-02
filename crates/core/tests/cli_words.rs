//! The command line prints texts that `und_core` writes: the tour (`und
//! tour`), the quiz questions (`und rehearse`), the project's summary and
//! the git errors (`und check`, `und changes`). The desktop app words the
//! same facts in its own voice (`Voice::Spoken`), and that must not change
//! a single byte of what the command line prints. This test compares the
//! command line's texts for the sample projects with the copies kept in
//! `tests/cli_words/`.
//!
//! After a change to these texts that is meant, run the test once with
//! `UND_BLESS=1` to write the new copies, and read the difference.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use und_core::impact::changes_since;
use und_core::store::Store;
use und_core::view::GraphIndex;
use und_core::{scan, ScanOptions};

fn fixtures() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures")
}

/// Compares `text` with the kept copy `name`, or writes the copy when
/// `UND_BLESS` is set.
fn same_as_kept(name: &str, text: &str) {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/cli_words")
        .join(name);
    if std::env::var_os("UND_BLESS").is_some() {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, text).unwrap();
        return;
    }
    let kept = fs::read_to_string(&path)
        .unwrap_or_else(|_| panic!("{} is missing: run with UND_BLESS=1", path.display()));
    assert!(
        kept == text,
        "the command line's text in {name} changed.\n--- kept\n{kept}\n--- now\n{text}"
    );
}

fn index_of(fixture: &str) -> GraphIndex {
    let db_path =
        std::env::temp_dir().join(format!("und-cli-words-{fixture}-{}.db", std::process::id()));
    let report = scan(&ScanOptions {
        root: fixtures().join(fixture),
        db_path: Some(db_path.clone()),
        force: true,
    })
    .unwrap();
    let graph = Store::open(&report.db_path).unwrap().load_graph().unwrap();
    let _ = fs::remove_file(&db_path);
    GraphIndex::new(graph)
}

#[test]
fn the_tour_the_quiz_and_the_summary_read_as_before() {
    for fixture in ["webapp", "typescript", "python", "rust", "go"] {
        let index = index_of(fixture);
        let root = fixtures().join(fixture);
        let read = |file: &str| fs::read_to_string(root.join(file)).ok();
        let mut text = String::new();
        text.push_str(&format!("summary: {}\n\n", index.overview().summary));
        text.push_str(&serde_json::to_string_pretty(&index.tour(None)).unwrap());
        text.push_str("\n\n");
        for seed in [1, 7, 42] {
            text.push_str(&serde_json::to_string_pretty(&index.rehearse(8, seed, &read)).unwrap());
            text.push('\n');
        }
        same_as_kept(&format!("{fixture}.txt"), &text);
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
    assert!(done.status.success(), "git {args:?} failed");
}

#[test]
fn the_git_errors_read_as_before() {
    let base = std::env::temp_dir().join(format!("und-cli-words-git-{}", std::process::id()));
    let _ = fs::remove_dir_all(&base);
    let outside = base.join("outside");
    let empty = base.join("empty");
    let one = base.join("one");
    for folder in [&outside, &empty, &one] {
        fs::create_dir_all(folder).unwrap();
    }
    git(&empty, &["init", "-q"]);
    git(&one, &["init", "-q"]);
    fs::write(one.join("a.txt"), "a\n").unwrap();
    git(&one, &["add", "."]);
    git(&one, &["commit", "-q", "-m", "first"]);

    let error = |root: &Path, since: &str| {
        changes_since(root, since)
            .unwrap_err()
            .to_string()
            .replace(&root.display().to_string(), "<folder>")
    };
    // A folder in the temporary folder is in no git project, unless the
    // temporary folder itself is in one: then that message is not checked.
    let outside_is_free = Command::new("git")
        .arg("-C")
        .arg(&outside)
        .args(["rev-parse", "--is-inside-work-tree"])
        .output()
        .is_ok_and(|done| !done.status.success());
    if outside_is_free {
        same_as_kept("git-outside.txt", &error(&outside, "HEAD"));
    }
    let text = [
        error(&empty, "HEAD"),
        error(&one, "--all"),
        error(&one, "nope"),
    ]
    .join("\n");
    let _ = fs::remove_dir_all(&base);
    same_as_kept("git.txt", &text);
}
