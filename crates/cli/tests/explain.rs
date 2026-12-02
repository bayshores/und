//! `und explain` run as a program, on copies of `fixtures/webapp`, with
//! fake agents made from the system's own tools. No test here starts or
//! even finds a real agent: `UND_AGENT_DIRS` is empty for every run.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};

use serde_json::Value;
use und_core::agents::KNOWN;
use und_core::explain::CHANGED_FILES;

const KEYS: [&str; 3] = [
    "uploading-a-video",
    "looking-at-past-scans",
    "keeping-scans-on-the-server",
];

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

/// A new folder for one test with a copy of `fixtures/webapp` in
/// `project`.
fn work_folder(name: &str) -> PathBuf {
    static COUNT: AtomicU64 = AtomicU64::new(0);
    let folder = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!(
        "und-explain-{name}-{}-{}",
        std::process::id(),
        COUNT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = fs::remove_dir_all(&folder);
    copy_folder(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/webapp"),
        &folder.join("project"),
    );
    folder
}

/// The canned answers of und-core's tests.
fn answers() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../core/tests/explain")
}

/// Writes a fake agent into `folder` and returns the line for
/// `--command`. Task A gets `good.json`, task B of each feature gets
/// `way-<key>.json`. With `touch`, it first appends a line to that file.
fn fake_agent(folder: &Path, touch: Option<&Path>) -> String {
    let answers = answers();
    let text = |p: &Path| p.to_str().unwrap().to_string();
    if cfg!(windows) {
        let mut script = String::from("@echo off\r\n");
        if let Some(file) = touch {
            script.push_str(&format!("echo changed>>\"{}\"\r\n", text(file)));
        }
        for key in KEYS {
            let way = text(&answers.join(format!("way-{key}.json")));
            script.push_str(&format!(
                "findstr /C:\"key: {key}\" \"%~1\" >nul && (type \"{way}\" & exit /b 0)\r\n"
            ));
        }
        script.push_str(&format!(
            "type \"{}\"\r\n",
            text(&answers.join("good.json"))
        ));
        let path = folder.join("fake.cmd");
        fs::write(&path, script).unwrap();
        format!("\"{}\" {{task_file}}", text(&path))
    } else {
        let mut script = String::from("task=$(cat)\n");
        if let Some(file) = touch {
            script.push_str(&format!("echo changed >> '{}'\n", text(file)));
        }
        script.push_str("case \"$task\" in\n");
        for key in KEYS {
            let way = text(&answers.join(format!("way-{key}.json")));
            script.push_str(&format!("  *\"key: {key}\"*) cat '{way}' ;;\n"));
        }
        script.push_str(&format!(
            "  *) cat '{}' ;;\nesac\n",
            text(&answers.join("good.json"))
        ));
        let path = folder.join("fake.sh");
        fs::write(&path, script).unwrap();
        format!("sh '{}'", text(&path))
    }
}

/// Runs `und explain <args>` with `input` on standard input.
fn und(args: &[&str], input: &str) -> Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_und"))
        .arg("explain")
        .args(args)
        .env("UND_AGENT_DIRS", "")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    stdin.write_all(input.as_bytes()).unwrap();
    drop(stdin);
    child.wait_with_output().unwrap()
}

fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).replace("\r\n", "\n")
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).replace("\r\n", "\n")
}

fn ok(output: Output) -> String {
    assert!(
        output.status.success(),
        "und failed.\n--- stdout\n{}\n--- stderr\n{}",
        stdout(&output),
        stderr(&output)
    );
    stdout(&output)
}

/// What is stored, read through `und explain --json`.
fn stored(project: &str) -> Value {
    serde_json::from_str(&ok(und(&[project, "--json"], ""))).unwrap()
}

#[test]
fn the_copy_and_paste_way_stores_features_and_a_way() {
    let folder = work_folder("paste");
    let project = folder.join("project");
    let project = project.to_str().unwrap();

    let task = ok(und(&[project, "--task"], ""));
    assert!(task.starts_with("task "), "{task}");
    assert!(task.contains("src/api.ts#createScan"), "{task}");

    let good = answers().join("good.json");
    let said = ok(und(
        &[project, "--answer", "--file", good.to_str().unwrap()],
        "",
    ));
    assert!(said.starts_with("Stored 3 features"), "{said}");
    assert!(
        said.contains("und explain --task --feature uploading-a-video"),
        "{said}"
    );

    let task = ok(und(&[project, "--task", "--feature", KEYS[0]], ""));
    assert!(task.contains(&format!("key: {}", KEYS[0])), "{task}");

    // The answer on standard input, the way a pipe gives it.
    let way = fs::read_to_string(answers().join(format!("way-{}.json", KEYS[0]))).unwrap();
    let said = ok(und(&[project, "--answer", "--feature", KEYS[0]], &way));
    assert!(
        said.starts_with(&format!("Stored the way through {}: 3 stops", KEYS[0])),
        "{said}"
    );

    let value = stored(project);
    let features = value["features"].as_array().unwrap();
    assert_eq!(features.len(), 3);
    assert_eq!(features[0]["stops"], 3);
    assert_eq!(features[0]["agent"], "your AI");

    // A refused answer is an error with its reason.
    let refused = und(&[project, "--answer"], "this is not an answer");
    assert!(!refused.status.success());
    assert!(
        stderr(&refused).contains("the answer was refused, and nothing was stored"),
        "{}",
        stderr(&refused)
    );
}

#[test]
fn a_run_stores_features_and_ways_with_one_line_per_feature() {
    let folder = work_folder("run");
    let project = folder.join("project");
    let command = fake_agent(&folder, None);
    let project = project.to_str().unwrap();

    let said = ok(und(&[project, "--run", "--command", &command, "--yes"], ""));
    for key in KEYS {
        let line = format!("{}, done", key.replace('-', " "));
        assert_eq!(said.matches(&line).count(), 1, "{said}");
    }
    assert!(
        said.contains("Stored 3 features, 3 with their way."),
        "{said}"
    );

    let value = stored(project);
    let features = value["features"].as_array().unwrap();
    assert_eq!(features.len(), 3);
    assert!(features.iter().all(|f| f["stops"].as_u64().unwrap() >= 2));
}

#[test]
fn an_agent_that_changes_a_file_gets_nothing_stored() {
    let folder = work_folder("changes");
    let project = folder.join("project");
    let command = fake_agent(&folder, Some(&project.join("src/api.ts")));
    let project = project.to_str().unwrap();

    let output = und(&[project, "--run", "--command", &command, "--yes"], "");
    assert!(!output.status.success());
    let said = stderr(&output);
    assert!(said.contains(CHANGED_FILES), "{said}");
    assert!(said.contains("Nothing was stored"), "{said}");
    assert_eq!(stored(project)["features"].as_array().unwrap().len(), 0);
}

#[test]
fn answering_no_stops_before_the_agent_runs() {
    let folder = work_folder("no");
    let project = folder.join("project");
    // The fake agent would leave this file behind if it ran.
    let ran = folder.join("ran.txt");
    let command = fake_agent(&folder, Some(&ran));
    let project = project.to_str().unwrap();

    let said = ok(und(&[project, "--run", "--command", &command], "n\n"));
    assert!(said.contains("tokens with"), "{said}");
    assert!(said.contains("Stopped. Nothing was spent."), "{said}");
    assert!(!ran.exists());
    assert_eq!(stored(project)["features"].as_array().unwrap().len(), 0);
}

#[test]
fn the_first_form_shows_the_estimate_then_what_is_out_of_date() {
    let folder = work_folder("show");
    let project = folder.join("project");
    let path = project.to_str().unwrap();

    let said = ok(und(&[path], ""));
    assert!(said.starts_with("Nothing is explained yet."), "{said}");
    assert!(
        said.contains("Explaining the project takes 4 calls"),
        "{said}"
    );
    assert!(said.contains("Nothing has been spent yet."), "{said}");
    // UND_AGENT_DIRS is empty, so no agent is found.
    assert!(said.contains("No agent that und knows"), "{said}");

    let value = stored(path);
    assert!(value["estimate"]["total"].as_u64().unwrap() > 0);
    assert_eq!(value["estimate"]["features_assumed"], true);
    assert!(value["agent"].is_null());

    let good = answers().join("good.json");
    ok(und(
        &[path, "--answer", "--file", good.to_str().unwrap()],
        "",
    ));
    let api = project.join("src/api.ts");
    let code = fs::read_to_string(&api).unwrap();
    fs::write(&api, format!("{code}\n// changed\n")).unwrap();

    let said = ok(und(&[path], ""));
    assert!(said.starts_with("3 features are stored"), "{said}");
    assert!(
        said.contains("It is out of date, because src/api.ts changed since."),
        "{said}"
    );
    let value = stored(path);
    let stale: Vec<&Value> = value["features"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|f| f["out_of_date"] == serde_json::json!(["src/api.ts"]))
        .collect();
    assert!(!stale.is_empty(), "{value}");
}

/// The README's table of known agents lists each agent of `KNOWN` with
/// the exact command und runs, and no other agent.
#[test]
fn the_readme_lists_the_exact_commands_of_the_known_agents() {
    let readme =
        fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../README.md")).unwrap();
    let start = readme
        .find("| Agent | The command und runs |")
        .expect("the README has the table of known agents");
    let rows: Vec<(String, String)> = readme[start..]
        .lines()
        .skip(2)
        .take_while(|line| line.starts_with('|'))
        .map(|line| {
            let cells: Vec<&str> = line.trim_matches('|').split(" | ").collect();
            assert_eq!(cells.len(), 2, "{line}");
            (
                cells[0].trim().to_string(),
                cells[1].trim().trim_matches('`').to_string(),
            )
        })
        .collect();
    let expected: Vec<(String, String)> = KNOWN
        .iter()
        .map(|agent| {
            let words: Vec<String> = std::iter::once(agent.binary.to_string())
                .chain(agent.template.iter().map(|word| {
                    if word.is_empty() {
                        "\"\"".to_string()
                    } else {
                        word.to_string()
                    }
                }))
                .collect();
            (agent.name.to_string(), words.join(" "))
        })
        .collect();
    assert_eq!(rows, expected);
}

#[test]
fn a_command_with_a_relative_program_is_refused_before_anything_runs() {
    let folder = work_folder("relative");
    let project = folder.join("project");
    let project = project.to_str().unwrap();
    for line in ["./my-agent --print", "tools/my-agent", "'open quote"] {
        let output = und(&[project, "--run", "--command", line, "--yes"], "");
        assert!(!output.status.success(), "{line}");
        assert!(stdout(&output).is_empty(), "{line}: {}", stdout(&output));
    }
    let output = und(&[project, "--run", "--command", "./my-agent", "--yes"], "");
    assert!(
        stderr(&output).contains("A relative path is refused"),
        "{}",
        stderr(&output)
    );
}
