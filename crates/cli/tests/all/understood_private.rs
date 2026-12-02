//! What the person said about a feature is their own data: the programs
//! that hand text to an agent (`und explain --task`, `und pack`) must not
//! print it. Run as the real program on a copy of `fixtures/webapp`, where
//! `.und/understood.json` holds a sentence.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Output, Stdio};

use serde_json::json;

const UPLOAD: &str = "uploading-a-video";
const PAST: &str = "looking-at-past-scans";
const KEEP: &str = "keeping-scans-on-the-server";

/// A word nothing else has, so that finding it in an output means the
/// sentence got there, whole or cut.
const MARK: &str = "zebrafruit";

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

fn run(args: &[&str]) -> String {
    let output: Output = crate::common::und_program()
        .args(args)
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "und {args:?} failed.\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).into_owned()
}

#[test]
fn the_sentence_is_in_no_text_an_agent_is_given_and_not_in_a_pack() {
    let folder = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("und-understood-private-{}", std::process::id()));
    let _ = fs::remove_dir_all(&folder);
    copy_folder(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/webapp"),
        &folder,
    );
    let path = folder.to_str().unwrap().to_string();
    let good = Path::new(env!("CARGO_MANIFEST_DIR")).join("../core/tests/explain/good.json");
    run(&[
        "explain",
        &path,
        "--answer",
        "--file",
        good.to_str().unwrap(),
    ]);

    // The file as und writes it, for the map of the same person.
    let map = crate::common::store_of(&folder.join(".und/graph.db"))
        .meta("map_id")
        .unwrap()
        .unwrap();
    let sentence = format!("you pick a {MARK} video and the server keeps it");
    let file = json!({
        "map": map,
        "explanations": {
            UPLOAD: {"sentence": sentence, "at_ms": 1, "hashes": {}},
            PAST: {"sentence": format!("the {MARK} web app asks for scans"), "at_ms": 2, "hashes": {}},
        }
    });
    fs::write(
        folder.join(".und/understood.json"),
        serde_json::to_string_pretty(&file).unwrap(),
    )
    .unwrap();

    // The file holds the sentence, next to the map it is for.
    let kept = fs::read_to_string(folder.join(".und/understood.json")).unwrap();
    assert!(kept.contains(MARK));

    let mut outputs: Vec<(String, String)> = Vec::new();
    outputs.push(("features task".into(), run(&["explain", &path, "--task"])));
    for key in [UPLOAD, PAST, KEEP] {
        outputs.push((
            format!("way task of {key}"),
            run(&["explain", &path, "--task", "--feature", key]),
        ));
    }
    // A pack for words that the sentence has too.
    for task in ["pick a video and keep it on the server", "scans web app"] {
        outputs.push((
            format!("pack {task}"),
            run(&["pack", task, "--path", &path]),
        ));
        outputs.push((
            format!("json pack {task}"),
            run(&["pack", task, "--path", &path, "--json"]),
        ));
    }
    for (what, text) in &outputs {
        assert!(
            !text.to_lowercase().contains(MARK),
            "the person's sentence is in the output of {what}"
        );
    }
    // The outputs are real: they are not empty.
    assert!(outputs.iter().all(|(_, text)| text.len() > 50));
    let _ = fs::remove_dir_all(&folder);
}
