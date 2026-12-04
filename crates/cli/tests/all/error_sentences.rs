//! Error sentences that say what is wrong and what to do, instead of the
//! system's own words.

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

/// A copy of `fixtures/webapp` for one test.
fn project(test: &str) -> PathBuf {
    let root =
        PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("und-error-sentences-{test}"));
    let _ = fs::remove_dir_all(&root);
    copy_folder(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/webapp"),
        &root,
    );
    root
}

fn stderr_of(root: &Path, args: &[&str]) -> String {
    let output = crate::common::und_program()
        .args(args)
        .current_dir(root)
        .output()
        .unwrap();
    assert!(!output.status.success());
    String::from_utf8_lossy(&output.stderr).to_string()
}

#[test]
fn a_scan_of_a_file_says_to_give_the_folder() {
    let root = project("file");
    let said = stderr_of(&root, &["scan", "README.md"]);
    assert_eq!(
        said,
        "error: README.md is a file, not a folder. Give the project's folder, like `und scan .`\n"
    );
    assert!(!root.join("README.md").is_dir());
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn rehearse_with_no_questions_asks_for_at_least_one() {
    let root = project("count");
    for command in ["quiz", "rehearse"] {
        let said = stderr_of(&root, &[command, "--count", "0"]);
        assert_eq!(
            said,
            "error: ask for at least 1 question, like `und quiz --count 5`\n"
        );
    }
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn cli_help_shows_friendly_names_and_hides_hook_plumbing() {
    let output = crate::common::und_program().arg("--help").output().unwrap();
    assert!(output.status.success());
    let help = String::from_utf8_lossy(&output.stdout);
    assert!(help.contains("\n  changes "), "{help}");
    assert!(help.contains("\n  quiz "), "{help}");
    assert!(!help.contains("\n  prompt-pack "), "{help}");

    let trail_help = crate::common::und_program()
        .args(["trail", "--help"])
        .output()
        .unwrap();
    assert!(trail_help.status.success());
    let trail_help = String::from_utf8_lossy(&trail_help.stdout);
    assert!(trail_help.contains("\n  show "), "{trail_help}");
    assert!(trail_help.contains("\n  clear "), "{trail_help}");
    assert!(!trail_help.contains("\n  record "), "{trail_help}");
}

#[test]
fn unknown_agent_is_refused_with_answer_and_mcp_refuses_a_file_path() {
    let root = project("flags");
    let answer = Path::new(env!("CARGO_MANIFEST_DIR")).join("../core/tests/explain/good.json");
    let said = stderr_of(
        &root,
        &[
            "explain",
            "--agent",
            "bogus",
            "--answer",
            "--file",
            answer.to_str().unwrap(),
        ],
    );
    assert!(
        said.contains("und does not know an agent called \"bogus\""),
        "got: {said}"
    );
    let mcp_said = stderr_of(&root, &["mcp", "--path", "README.md"]);
    assert!(
        mcp_said.contains("is a file, not a folder"),
        "got: {mcp_said}"
    );
    let _ = fs::remove_dir_all(&root);
}
