//! `und explain` with the flags that edit (`--rename`, `--hide`, `--show`,
//! `--move`, `--look`, `--words`), run as a program on copies of
//! `fixtures/webapp` with the canned answer `good.json` stored. No test
//! here starts or even finds an agent: `UND_AGENT_DIRS` is empty.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};

use serde_json::{json, Value};
use und_core::explain::Arrangement;

const UPLOAD: &str = "uploading-a-video";
const PAST: &str = "looking-at-past-scans";
const KEEP: &str = "keeping-scans-on-the-server";
const GET_JSON: &str = "src/client.ts#getJson";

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

fn good() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../core/tests/explain/good.json")
}

/// A copy of `fixtures/webapp` in its own folder, with `good.json` stored.
/// Returns the project folder as text.
fn project(name: &str) -> String {
    static COUNT: AtomicU64 = AtomicU64::new(0);
    let folder = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!(
        "und-edits-{name}-{}-{}",
        std::process::id(),
        COUNT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = fs::remove_dir_all(&folder);
    copy_folder(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/webapp"),
        &folder,
    );
    let path = folder.to_str().unwrap().to_string();
    store_answer(&path);
    path
}

fn und(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_und"))
        .arg("explain")
        .args(args)
        .env("UND_AGENT_DIRS", "")
        .stdin(Stdio::null())
        .output()
        .unwrap()
}

fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).replace("\r\n", "\n")
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).replace("\r\n", "\n")
}

/// The text printed, when the command succeeded.
fn ok(args: &[&str]) -> String {
    let output = und(args);
    assert!(
        output.status.success(),
        "und {args:?} failed.\n--- stdout\n{}\n--- stderr\n{}",
        stdout(&output),
        stderr(&output)
    );
    stdout(&output)
}

/// The text of the one error line, when the command failed with code 1.
fn refused(args: &[&str]) -> String {
    let output = und(args);
    assert_eq!(output.status.code(), Some(1), "und {args:?}");
    assert_eq!(stdout(&output), "", "a refused edit prints no sentence");
    stderr(&output)
}

fn store_answer(path: &str) {
    ok(&[path, "--answer", "--file", good().to_str().unwrap()]);
}

fn stored(path: &str) -> Value {
    serde_json::from_str(&ok(&[path, "--json"])).unwrap()
}

fn feature<'a>(value: &'a Value, key: &str) -> &'a Value {
    value["features"]
        .as_array()
        .unwrap()
        .iter()
        .find(|feature| feature["key"] == key)
        .unwrap()
}

#[test]
fn each_flag_changes_what_the_json_reports_and_prints_one_sentence() {
    let path = project("flags");
    let before = stored(&path);
    assert_eq!(feature(&before, PAST)["name"], "looking at past scans");
    assert_eq!(
        before["edits"],
        json!({"renamed": [], "hidden": [], "moved": [], "look": null,
               "order": null, "lead": null, "ways": null, "words": "plain"})
    );

    let said = ok(&[&path, "--rename", PAST, "browse scans"]);
    assert_eq!(said, format!("You renamed {PAST} to browse scans.\n"));
    let said = ok(&[&path, "--hide", KEEP]);
    assert_eq!(
        said,
        "You hid keeping scans on the server, so und does not show it.\n"
    );
    let said = ok(&[&path, "--move", GET_JSON, "--to", UPLOAD]);
    assert_eq!(
        said,
        format!("You moved {GET_JSON} to uploading a video.\n")
    );
    let said = ok(&[&path, "--look", "islands"]);
    assert_eq!(said, "You chose the islands look.\n");
    let said = ok(&[&path, "--words", "programmer"]);
    assert_eq!(
        said,
        "You chose programmer words for the next questions to the agent. Features already stored keep their words.\n"
    );

    let after = stored(&path);
    assert_eq!(feature(&after, PAST)["name"], "browse scans");
    assert_eq!(feature(&after, KEEP)["hidden"], true);
    assert_eq!(
        after["edits"],
        json!({
            "renamed": [{"key": PAST, "name": "browse scans"}],
            "hidden": [KEEP],
            "moved": [{"function": GET_JSON, "to": "uploading a video"}],
            "look": "islands",
            "order": null, "lead": null, "ways": null,
            "words": "programmer",
        })
    );

    // Without a flag the edits are listed, and a hidden feature once.
    let said = ok(&[&path]);
    assert!(
        said.contains(&format!("You renamed {PAST} to browse scans.\n")),
        "{said}"
    );
    assert!(
        said.contains(&format!("You moved {GET_JSON} to uploading a video.\n")),
        "{said}"
    );
    assert!(said.contains("You chose the islands look.\n"), "{said}");
    assert!(
        said.contains("You chose programmer words for the next questions to the agent.\n"),
        "{said}"
    );
    assert_eq!(said.matches("keeping scans on the server").count(), 1);

    // Showing the feature, the empty name and the same look take their
    // edit back or leave it as it is.
    assert_eq!(
        ok(&[&path, "--show", KEEP]),
        "keeping scans on the server is shown again.\n"
    );
    assert_eq!(
        ok(&[&path, "--rename", PAST, ""]),
        format!("{PAST} has the agent's name again: looking at past scans.\n")
    );
    assert_eq!(
        ok(&[&path, "--move", GET_JSON, "--to", PAST]),
        format!("You moved {GET_JSON} to looking at past scans.\n")
    );
    assert_eq!(
        ok(&[&path, "--words", "plain"]),
        "You chose plain words for the next questions to the agent. Features already stored keep their words.\n"
    );
    let edits = &stored(&path)["edits"];
    assert_eq!(edits["renamed"], json!([]));
    assert_eq!(edits["hidden"], json!([]));
    assert_eq!(edits["moved"], json!([]), "back where the agent put it");
    assert_eq!(edits["words"], "plain");
    assert_eq!(edits["look"], "islands");
}

#[test]
fn the_flags_can_be_given_together_in_a_fixed_order() {
    let path = project("together");
    let said = ok(&[
        &path,
        "--rename",
        UPLOAD,
        "send a clip",
        "--hide",
        KEEP,
        "--look",
        "building",
    ]);
    let lines: Vec<&str> = said.lines().collect();
    assert_eq!(
        lines,
        [
            format!("You renamed {UPLOAD} to send a clip."),
            "You hid keeping scans on the server, so und does not show it.".to_string(),
            "You chose the building look.".to_string(),
        ]
    );
}

#[test]
fn a_second_answer_with_the_same_answer_keeps_every_edit() {
    let path = project("again");
    ok(&[&path, "--rename", PAST, "browse scans"]);
    ok(&[&path, "--hide", KEEP]);
    ok(&[&path, "--move", GET_JSON, "--to", UPLOAD]);
    ok(&[&path, "--look", "islands"]);
    ok(&[&path, "--words", "programmer"]);
    let before = stored(&path);

    store_answer(&path);
    let after = stored(&path);
    assert_eq!(after["edits"], before["edits"]);
    assert_eq!(feature(&after, PAST)["name"], "browse scans");
    assert_eq!(feature(&after, KEEP)["hidden"], true);
    assert_eq!(after["edits"]["moved"][0]["function"], GET_JSON);
    assert_eq!(after["edits"]["look"], "islands");
    assert_eq!(after["edits"]["words"], "programmer");
}

#[test]
fn a_look_is_one_of_the_arrangements_und_has() {
    let path = project("looks");
    for arrangement in [
        Arrangement::Strips,
        Arrangement::Islands,
        Arrangement::Building,
    ] {
        // Adding an arrangement to und_core stops this match compiling,
        // so the list above and `--look` are kept in step with it.
        match arrangement {
            Arrangement::Strips | Arrangement::Islands | Arrangement::Building => {}
        }
        let look = arrangement.as_str();
        assert_eq!(
            ok(&[&path, "--look", look]),
            format!("You chose the {look} look.\n")
        );
        assert_eq!(stored(&path)["edits"]["look"], look);
    }
}

#[test]
fn a_bad_name_an_unknown_key_and_an_unknown_function_print_one_sentence_and_exit_1() {
    let path = project("refused");
    let cases: [(&[&str], &str); 8] = [
        (
            &["--rename", UPLOAD, "src/api.ts"],
            "error: the name looks like a file or function; a name says what a person does\n",
        ),
        (
            &["--rename", UPLOAD, "Looking at PAST scans"],
            "error: another feature is already called looking at past scans\n",
        ),
        (
            &["--rename", "no-such-feature", "a name"],
            "error: there is no feature with the key no-such-feature\n",
        ),
        (
            &["--hide", "no-such-feature"],
            "error: there is no feature with the key no-such-feature\n",
        ),
        (
            &["--show", "no-such-feature"],
            "error: there is no feature with the key no-such-feature\n",
        ),
        (
            &["--move", "src/api.ts#nothing", "--to", UPLOAD],
            "error: there is no function src/api.ts#nothing in the map\n",
        ),
        (
            &["--move", GET_JSON, "--to", "no-such-feature"],
            "error: there is no feature with the key no-such-feature\n",
        ),
        (
            &["--look", "tower"],
            "error: und knows no look called \"tower\". The looks are strips, islands and building\n",
        ),
    ];
    for (flags, error) in cases {
        let mut args = vec![path.as_str()];
        args.extend(flags);
        assert_eq!(refused(&args), error, "{flags:?}");
    }
    assert_eq!(
        refused(&[&path, "--words", "poetic"]),
        "error: und knows no words called \"poetic\". The words are plain and programmer\n"
    );
    // Nothing was stored by any of them.
    let edits = &stored(&path)["edits"];
    assert_eq!(edits["renamed"], json!([]));
    assert_eq!(edits["moved"], json!([]));
    assert_eq!(edits["look"], Value::Null);
}

#[test]
fn a_move_needs_its_target_and_an_edit_does_not_mix_with_a_run() {
    let path = project("mix");
    for args in [
        vec![path.as_str(), "--move", GET_JSON],
        vec![path.as_str(), "--to", UPLOAD],
        vec![path.as_str(), "--hide", UPLOAD, "--run"],
        vec![path.as_str(), "--rename", UPLOAD, "uploads", "--update"],
        vec![path.as_str(), "--look", "islands", "--task"],
        vec![path.as_str(), "--words", "plain", "--json"],
    ] {
        let output = und(&args);
        assert_eq!(output.status.code(), Some(2), "{args:?}");
    }
}

#[test]
fn escape_codes_in_a_typed_key_are_not_printed() {
    let path = project("escape");
    let error = refused(&[&path, "--hide", "bad\u{1b}[31mkey"]);
    assert!(!error.contains('\u{1b}'), "{error:?}");
    assert!(
        error.contains("there is no feature with the key"),
        "{error:?}"
    );
}
