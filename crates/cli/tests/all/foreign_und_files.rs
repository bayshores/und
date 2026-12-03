//! The pins and the trail in a `.und` folder that came with a project
//! from someone else, run as a program: `und pin` and `und trail` show
//! none of them, write none, and the person's own map starts without
//! them.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Output, Stdio};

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

/// Run `und` as the person whose settings are in `person`, with `input`
/// on standard input.
fn und(person: &Path, args: &[&str], input: &str) -> Output {
    let mut child = crate::common::und_program()
        .args(args)
        .env("UND_SETTINGS_DIR", person)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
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

fn text(output: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
}

#[test]
fn pins_and_a_trail_from_someone_else_are_not_shown() {
    let work = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("und-foreign-files-{}", std::process::id()));
    let _ = fs::remove_dir_all(&work);
    let project = work.join("project");
    copy_folder(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/webapp"),
        &project,
    );
    let project = project.canonicalize().unwrap();
    let (them, me) = (work.join("them"), work.join("me"));
    let path = project.to_str().unwrap();

    // Someone else scans, pins a file, and lets an agent read one.
    assert!(und(&them, &["scan", path], "").status.success());
    let pinned = und(&them, &["pin", "add", "src/api.ts", "--path", path], "");
    assert!(pinned.status.success(), "{}", text(&pinned));
    let hook = serde_json::json!({
        "session_id": "their-session",
        "hook_event_name": "PostToolUse",
        "cwd": project,
        "tool_name": "Read",
        "tool_input": { "file_path": project.join("src/api.ts") },
    })
    .to_string();
    und(&them, &["trail", "record", "--path", path], &hook);
    let shown = und(&them, &["trail", "show", "--json", "--path", path], "");
    assert!(text(&shown).contains("their-session"), "{}", text(&shown));

    // The folder comes to this person with its `.und` folder.
    let list = und(&me, &["pin", "list", "--path", path], "");
    // Their pins are not shown, and the list says why.
    assert!(
        text(&list).contains(und_core::trust::NOT_YOURS),
        "{}",
        text(&list)
    );
    assert!(!text(&list).contains("src/api.ts"), "{}", text(&list));
    let shown = und(&me, &["trail", "show", "--json", "--path", path], "");
    assert_eq!(String::from_utf8_lossy(&shown.stdout).trim(), "[]");
    let add = und(&me, &["pin", "add", "src/client.ts", "--path", path], "");
    assert!(!add.status.success());
    assert!(
        text(&add).contains(und_core::trust::NOT_YOURS),
        "{}",
        text(&add)
    );
    // A hook of this person's agent writes nothing into their trail.
    let mine = hook.replace("their-session", "my-session");
    und(&me, &["trail", "record", "--path", path], &mine);
    let shown = und(&them, &["trail", "show", "--json", "--path", path], "");
    assert!(!text(&shown).contains("my-session"), "{}", text(&shown));

    // A map of this person's own starts without their pins and trail.
    assert!(und(&me, &["scan", "--fresh", path], "").status.success());
    let list = und(&me, &["pin", "list", "--path", path], "");
    assert!(text(&list).contains("Nothing is pinned"), "{}", text(&list));
    let shown = und(&me, &["trail", "show", "--json", "--path", path], "");
    assert_eq!(String::from_utf8_lossy(&shown.stdout).trim(), "[]");
    und(&me, &["trail", "record", "--path", path], &mine);
    let shown = und(&me, &["trail", "show", "--json", "--path", path], "");
    assert!(text(&shown).contains("my-session"), "{}", text(&shown));
    assert!(!text(&shown).contains("their-session"), "{}", text(&shown));

    let _ = fs::remove_dir_all(&work);
}
