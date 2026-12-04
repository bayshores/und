//! `und explain` run as a program, on copies of `fixtures/webapp`, with
//! fake agents made from the system's own tools. No test here starts or
//! even finds a real agent: `UND_AGENT_DIRS` is empty for every run.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Output, Stdio};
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

/// A new folder for one test with a copy of `fixtures/<fixture>` in
/// `project`.
fn fixture_folder(name: &str, fixture: &str) -> PathBuf {
    static COUNT: AtomicU64 = AtomicU64::new(0);
    let folder = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!(
        "und-explain-{name}-{}-{}",
        std::process::id(),
        COUNT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = fs::remove_dir_all(&folder);
    copy_folder(
        &Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures")
            .join(fixture),
        &folder.join("project"),
    );
    folder
}

/// A new folder for one test with a copy of `fixtures/webapp` in
/// `project`.
fn work_folder(name: &str) -> PathBuf {
    fixture_folder(name, "webapp")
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
    let mut child = crate::common::und_program()
        .arg("explain")
        .args(args)
        .env("UND_AGENT_DIRS", "")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    // und may stop reading early, as it does past the answer limit.
    if let Err(error) = stdin.write_all(input.as_bytes()) {
        assert_eq!(error.kind(), std::io::ErrorKind::BrokenPipe);
    }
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
        said.starts_with(&format!("Stored the walk-through for {}: 3 steps", KEYS[0])),
        "{said}"
    );

    let value = stored(project);
    let features = value["features"].as_array().unwrap();
    assert_eq!(features.len(), 3);
    assert_eq!(features[0]["stops"], 3);
    assert_eq!(features[0]["agent"], "an AI you pasted in");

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
        let line = format!("Done: \"{}\".", key.replace('-', " "));
        assert_eq!(said.matches(&line).count(), 1, "{said}");
    }
    assert!(
        said.contains("Stored 3 features, 3 with a walk-through."),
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
    assert!(said.starts_with("3 features are shown"), "{said}");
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

#[test]
fn the_question_stops_on_an_empty_input() {
    let folder = work_folder("eof");
    let project = folder.join("project");
    let ran = folder.join("ran.txt");
    let command = fake_agent(&folder, Some(&ran));
    let project = project.to_str().unwrap();
    // No line at all: the input ends at once.
    let said = ok(und(&[project, "--run", "--command", &command], ""));
    assert!(said.contains("Stopped. Nothing was spent."), "{said}");
    assert!(!ran.exists());
}

#[test]
fn an_answer_is_read_only_up_to_the_limit() {
    let folder = work_folder("limit");
    let project = folder.join("project");
    let big = folder.join("big.txt");
    let limit = und_core::explain::ANSWER_LIMIT;
    fs::write(&big, "x".repeat(limit * 2)).unwrap();
    let project = project.to_str().unwrap();
    let output = und(&[project, "--answer", "--file", big.to_str().unwrap()], "");
    assert!(!output.status.success());
    // One byte more than the limit was read, not the whole file.
    let said = stderr(&output);
    assert!(said.contains(&format!("{} bytes", limit + 1)), "{said}");
    let output = und(&[project, "--answer"], &"x".repeat(limit * 2));
    assert!(stderr(&output).contains(&format!("{} bytes", limit + 1)));
}

/// Text from an agent, a project or a stored map never brings terminal
/// escape codes to the screen.
#[test]
fn escape_codes_from_answers_and_the_map_are_not_printed() {
    let folder = work_folder("escapes");
    let project = folder.join("project");
    let path = project.to_str().unwrap();
    let good = answers().join("good.json");
    ok(und(
        &[path, "--answer", "--file", good.to_str().unwrap()],
        "",
    ));

    // A key with an escape code in the agent's answer.
    // The escape code is written as JSON writes it, so it reaches und's
    // check as a real control sign.
    let way = r#"{"key": "\u001b[2Jevil", "way": []}"#;
    let output = und(&[path, "--answer", "--feature", KEYS[0]], way);
    assert!(!output.status.success());
    let said = stderr(&output);
    assert!(
        said.contains("evil") && !said.contains('\u{1b}'),
        "{said:?}"
    );

    // A stored name and agent with escape codes, as a cloned `.und`
    // folder could bring. The agent names repeat, not side by side.
    let db = rusqlite::Connection::open(project.join(".und/graph.db")).unwrap();
    db.execute(
        "UPDATE features SET name = 'bad \u{1b}]0;title\u{7}name', agent = 'A\u{1b}[31m' WHERE place = 0",
        [],
    )
    .unwrap();
    db.execute("UPDATE features SET agent = 'B' WHERE place = 1", [])
        .unwrap();
    db.execute(
        "UPDATE features SET agent = 'A\u{1b}[31m' WHERE place = 2",
        [],
    )
    .unwrap();
    let said = ok(und(&[path], ""));
    assert!(
        !said.contains('\u{1b}') && !said.contains('\u{7}'),
        "{said:?}"
    );
    assert!(said.contains("bad name"), "{said}");
    assert!(said.contains("written by A and B."), "{said}");
}

/// A file name with an escape code, in the reason for a changed file.
/// Unix only: Windows allows no control signs in file names.
#[cfg(unix)]
#[test]
fn escape_codes_in_file_names_are_not_printed() {
    let folder = work_folder("escape-file");
    let project = folder.join("project");
    let evil = project.join("src/e\u{1b}[31mvil.ts");
    fs::write(&evil, "export function evil() {}\n").unwrap();
    let path = project.to_str().unwrap();
    ok(und(&[path, "--task"], ""));
    let command = fake_agent(&folder, Some(&evil));
    let output = und(&[path, "--run", "--command", &command, "--yes"], "");
    assert!(!output.status.success());
    let said = stderr(&output);
    assert!(said.contains("evil.ts"), "{said:?}");
    assert!(!said.contains('\u{1b}'), "{said:?}");
}

/// Ctrl-C during a run: once stops the agent and und ends with an
/// error; twice ends und at once with code 130. Either way the agent, the
/// program it started, and its task folder are gone. Unix only, where a
/// test can send the signal to one process.
#[cfg(unix)]
#[test]
fn ctrl_c_stops_the_run_and_twice_ends_und() {
    use std::io::{BufRead, BufReader};

    for presses in [1, 2] {
        let folder = work_folder("ctrl-c");
        let project = folder.join("project");
        // The fake agent starts a program of its own, then writes where it
        // runs and both ids, its own last.
        let note = |name: &str| folder.join(name);
        let script = folder.join("agent.sh");
        fs::write(
            &script,
            format!(
                "pwd -P > '{}'\nsleep 600 &\necho $! > '{}'\necho $$ > '{}.part' && mv '{}.part' '{}'\nwait\n",
                note("cwd.txt").display(),
                note("child.txt").display(),
                note("agent.txt").display(),
                note("agent.txt").display(),
                note("agent.txt").display(),
            ),
        )
        .unwrap();
        let mut child = crate::common::und_program()
            .args(["explain", project.to_str().unwrap(), "--run", "--yes"])
            .args(["--command", &format!("sh '{}'", script.display())])
            .env("UND_AGENT_DIRS", "")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
        let started = lines
            .by_ref()
            .map_while(Result::ok)
            .any(|line| line.contains("Ctrl+C stops it"));
        assert!(started);
        let net = std::time::Instant::now() + std::time::Duration::from_secs(60);
        while !note("agent.txt").exists() && std::time::Instant::now() < net {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let id = |name: &str| -> i32 {
            fs::read_to_string(note(name))
                .unwrap()
                .trim()
                .parse()
                .unwrap()
        };
        let (agent, program) = (id("agent.txt"), id("child.txt"));
        let task_folder = PathBuf::from(fs::read_to_string(note("cwd.txt")).unwrap().trim());
        assert!(task_folder.exists());
        // Standard error is read on its own thread, so a full pipe never
        // holds und up.
        let (said_tx, said_rx) = std::sync::mpsc::channel::<String>();
        let errors = BufReader::new(child.stderr.take().unwrap());
        let reader = std::thread::spawn(move || {
            for line in errors.lines().map_while(Result::ok) {
                let _ = said_tx.send(line);
            }
        });
        let pid = child.id().to_string();
        let press = || {
            std::process::Command::new("kill")
                .args(["-INT", &pid])
                .status()
                .unwrap()
                .success()
        };
        // For the second press: und must still be stopping when it comes.
        // Stopping ends by writing the end of the run into the map, so
        // this test holds the map's write lock (undone below) while it
        // presses; und waits for it, up to `BUSY_TIMEOUT`, and so is
        // certainly still stopping when the second press arrives, however
        // fast or slow the machine is. No pauses and no guessing: each
        // step waits for what the one before it did.
        let held = (presses == 2).then(|| {
            let lock = rusqlite::Connection::open(project.join(".und/graph.db")).unwrap();
            lock.execute_batch("BEGIN IMMEDIATE").unwrap();
            lock
        });
        assert!(press());
        let mut said = Vec::new();
        // Und has taken the first press when it says it is stopping.
        while let Ok(line) = said_rx.recv_timeout(std::time::Duration::from_secs(60)) {
            let stopping = line.contains("What und stored so far stays.");
            said.push(line);
            if stopping {
                break;
            }
        }
        assert!(
            said.iter()
                .any(|line| line.contains("What und stored so far stays.")),
            "und did not say it was stopping: {said:?}"
        );
        if presses == 2 {
            // The second press ends und at once, with the code of a
            // program stopped by Ctrl-C; the map's lock is let go after.
            assert!(
                child.try_wait().unwrap().is_none(),
                "und ended before the second press"
            );
            assert!(press());
        }
        let status = child.wait().unwrap();
        drop(held);
        reader.join().unwrap();
        said.extend(said_rx.try_iter());
        let said = said.join("\n");
        if presses == 1 {
            assert_eq!(status.code(), Some(1), "{said}");
            assert!(said.contains("What und stored so far stays."), "{said}");
            assert!(said.contains("you stopped sh"), "{said}");
        } else {
            assert_eq!(status.code(), Some(130), "{said}");
        }
        // SAFETY: signal 0 sends nothing; it only asks whether the id runs.
        let runs = |pid: i32| unsafe { libc::kill(pid, 0) } == 0;
        let net = std::time::Instant::now() + std::time::Duration::from_secs(60);
        while (runs(agent) || runs(program)) && std::time::Instant::now() < net {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(!runs(agent) && !runs(program), "an agent outlived und");
        assert!(!task_folder.exists(), "the task folder stayed");
    }
}

#[test]
fn hidden_features_are_named_once_and_not_listed() {
    let folder = work_folder("hidden");
    let project = folder.join("project");
    let path = project.to_str().unwrap();
    let good = answers().join("good.json");
    ok(und(
        &[path, "--answer", "--file", good.to_str().unwrap()],
        "",
    ));
    let store = crate::common::store_of(&project.join(".und/graph.db"));
    store.hide_feature(KEYS[1], true).unwrap();
    let hidden = store
        .features()
        .unwrap()
        .into_iter()
        .find(|f| f.key == KEYS[1])
        .unwrap();
    drop(store);

    let said = ok(und(&[path], ""));
    assert!(said.starts_with("2 features are shown"), "{said}");
    assert!(
        said.contains(&format!(
            "You hid {}, so und does not show it.",
            hidden.name
        )),
        "{said}"
    );
    assert!(!said.contains(&hidden.about), "{said}");
    let value = stored(path);
    let flags: Vec<bool> = value["features"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["hidden"].as_bool().unwrap())
        .collect();
    assert_eq!(flags, [false, true, false]);
}

/// A fake agent for the update task: it prints `update-<key>.json` for
/// the feature named in the task, and appends a line to `ran` first.
fn fake_update_agent(folder: &Path, ran: &Path) -> String {
    let answers = answers();
    let text = |p: &Path| p.to_str().unwrap().to_string();
    if cfg!(windows) {
        let mut script = format!("@echo off\r\necho ran>>\"{}\"\r\n", text(ran));
        for key in KEYS {
            let update = text(&answers.join(format!("update-{key}.json")));
            script.push_str(&format!(
                "findstr /C:\"key: {key}\" \"%~1\" >nul && (type \"{update}\" & exit /b 0)\r\n"
            ));
        }
        let path = folder.join("update.cmd");
        fs::write(&path, script).unwrap();
        format!("\"{}\" {{task_file}}", text(&path))
    } else {
        let mut script = format!(
            "task=$(cat)\necho ran >> '{}'\ncase \"$task\" in\n",
            text(ran)
        );
        for key in KEYS {
            let update = text(&answers.join(format!("update-{key}.json")));
            script.push_str(&format!("  *\"key: {key}\"*) cat '{update}' ;;\n"));
        }
        script.push_str("esac\n");
        let path = folder.join("update.sh");
        fs::write(&path, script).unwrap();
        format!("sh '{}'", text(&path))
    }
}

#[test]
fn an_update_asks_again_only_about_what_is_out_of_date() {
    let folder = work_folder("update");
    let project = folder.join("project");
    let path = project.to_str().unwrap();
    let ran = folder.join("ran.txt");
    let command = fake_update_agent(&folder, &ran);

    // Nothing explained, then nothing out of date: no agent, no tokens.
    let said = ok(und(&[path, "--update", "--command", &command, "--yes"], ""));
    assert!(said.starts_with("Nothing is explained yet"), "{said}");
    let good = answers().join("good.json");
    ok(und(
        &[path, "--answer", "--file", good.to_str().unwrap()],
        "",
    ));
    let said = ok(und(&[path, "--update", "--command", &command, "--yes"], ""));
    assert_eq!(said, "Nothing is out of date.\n");
    assert!(!ran.exists());

    // A new function in `src/api.ts`, which every feature points at.
    let api = project.join("src/api.ts");
    let code = fs::read_to_string(&api).unwrap();
    fs::write(
        &api,
        format!("{code}\nexport function searchScans(text: string) {{\n  return getJson(`/scans?q=${{text}}`);\n}}\n"),
    )
    .unwrap();
    let said = ok(und(&[path], ""));
    assert!(
        said.contains("Run `und explain --update` to ask again only about these."),
        "{said}"
    );

    // Answering no runs nothing.
    let said = ok(und(&[path, "--update", "--command", &command], "n\n"));
    assert!(
        said.contains("uploading a video is out of date, because src/api.ts changed."),
        "{said}"
    );
    assert!(
        said.contains("Updating them takes 3 calls of the agent"),
        "{said}"
    );
    assert!(said.contains("Stopped. Nothing was spent."), "{said}");
    assert!(!ran.exists());

    let said = ok(und(&[path, "--update", "--command", &command, "--yes"], ""));
    for key in KEYS {
        let line = format!("Updated \"{}\".", key.replace('-', " "));
        assert_eq!(said.matches(&line).count(), 1, "{said}");
    }
    assert!(said.contains("Updated 3 of 3 features."), "{said}");
    let value = stored(path);
    for feature in value["features"].as_array().unwrap() {
        assert_eq!(feature["out_of_date"], serde_json::json!([]), "{value}");
    }
    let said = ok(und(&[path, "--update", "--command", &command, "--yes"], ""));
    assert_eq!(said, "Nothing is out of date.\n");
}

#[test]
fn a_feature_whose_code_is_gone_is_left_out_without_an_agent() {
    let folder = work_folder("gone");
    let project = folder.join("project");
    let path = project.to_str().unwrap();
    let good = answers().join("good.json");
    ok(und(
        &[path, "--answer", "--file", good.to_str().unwrap()],
        "",
    ));
    // Every function of "keeping scans on the server" goes away, and the
    // others are untouched in their code. No agent is found (the agent
    // folders are empty), and none is needed.
    let scans = project.join("backend/app/api/scans.py");
    let code = fs::read_to_string(&scans).unwrap();
    fs::write(
        &scans,
        code.replace("def create_scan", "def new_scan")
            .replace("def upload_video", "def put_video"),
    )
    .unwrap();
    for file in ["src/api.ts", "src/main.tsx"] {
        let file = project.join(file);
        let code = fs::read_to_string(&file).unwrap();
        fs::write(&file, code.replace("createScan", "makeScan")).unwrap();
    }
    // The other features point at the changed files too, and no agent
    // is found: an error, after the gone one was named.
    let said = und(&[path, "--update", "--yes"], "");
    assert!(!said.status.success());
    assert!(
        stdout(&said).starts_with(
            "und does not show keeping scans on the server, because its code is gone from the map.\n"
        ),
        "{}",
        stdout(&said)
    );
    assert!(
        stderr(&said).contains("no agent that und knows"),
        "{}",
        stderr(&said)
    );
    // Nothing was deleted: it is stored and marked, not shown.
    let value = stored(path);
    let features = value["features"].as_array().unwrap();
    assert_eq!(features.len(), 3);
    let gone: Vec<&str> = features
        .iter()
        .filter(|f| f["gone"] == true)
        .map(|f| f["key"].as_str().unwrap())
        .collect();
    assert_eq!(gone, ["keeping-scans-on-the-server"]);
}

#[test]
fn an_update_on_a_map_without_functions_asks_nothing_and_deletes_nothing() {
    let folder = work_folder("empty-map");
    let project = folder.join("project");
    let path = project.to_str().unwrap();
    let good = answers().join("good.json");
    ok(und(
        &[path, "--answer", "--file", good.to_str().unwrap()],
        "",
    ));
    // As if another branch with none of this code were checked out.
    fs::remove_dir_all(project.join("src")).unwrap();
    fs::remove_dir_all(project.join("backend")).unwrap();
    let ran = folder.join("ran.txt");
    let agent = fake_update_agent(&folder, &ran);
    let said = und(&[path, "--update", "--yes", "--command", &agent], "");
    assert!(said.status.success(), "{}", stderr(&said));
    assert!(
        stdout(&said)
            .starts_with("The map looks different from the one the features were written for"),
        "{}",
        stdout(&said)
    );
    assert!(!ran.exists(), "no agent was asked");
    assert_eq!(stored(path)["features"].as_array().unwrap().len(), 3);
}

/// Writes a fake agent into `folder` that prints `task_a` for task A and
/// each feature's file in `ways` for its task B.
fn fake_fixture_agent(folder: &Path, task_a: &Path, ways: &[(&str, PathBuf)]) -> String {
    let text = |p: &Path| p.to_str().unwrap().to_string();
    if cfg!(windows) {
        let mut script = String::from("@echo off\r\n");
        for (key, way) in ways {
            script.push_str(&format!(
                "findstr /C:\"key: {key}\" \"%~1\" >nul && (type \"{}\" & exit /b 0)\r\n",
                text(way)
            ));
        }
        script.push_str(&format!("type \"{}\"\r\n", text(task_a)));
        let path = folder.join("fake-fixture.cmd");
        fs::write(&path, script).unwrap();
        format!("\"{}\" {{task_file}}", text(&path))
    } else {
        let mut script = String::from("task=$(cat)\ncase \"$task\" in\n");
        for (key, way) in ways {
            script.push_str(&format!("  *\"key: {key}\"*) cat '{}' ;;\n", text(way)));
        }
        script.push_str(&format!("  *) cat '{}' ;;\nesac\n", text(task_a)));
        let path = folder.join("fake-fixture.sh");
        fs::write(&path, script).unwrap();
        format!("sh '{}'", text(&path))
    }
}

#[test]
fn a_run_works_on_typescript_and_rust_projects_without_a_server() {
    // TypeScript project without a server (`fixtures/typescript`).
    {
        let folder = fixture_folder("run-ts", "typescript");
        let project = folder.join("project");
        let keep_way = folder.join("way-keep.json");
        fs::write(
            &keep_way,
            r#"{
  "key": "keeping-shapes-in-a-list",
  "way": [
    {"at": "src/app.ts#main", "line": 8, "text": "main makes a store for the shapes"},
    {"at": "src/store.ts#Store.keep", "line": 7, "text": "keep adds the circle to the list"},
    {"at": "src/store.ts#Store.report", "line": 12, "text": "report asks the newest shape to show itself"}
  ],
  "notes": []
}"#,
        )
        .unwrap();
        let area_way = folder.join("way-area.json");
        fs::write(
            &area_way,
            r#"{
  "key": "working-out-an-area",
  "way": [
    {"at": "src/lib/shapes.ts#Shape.area", "line": 4, "text": "a base shape starts with area zero"},
    {"at": "src/lib/shapes.ts#Circle.area", "line": 18, "text": "a circle works out its own area"}
  ],
  "notes": []
}"#,
        )
        .unwrap();
        let command = fake_fixture_agent(
            &folder,
            &answers().join("typescript-areas.json"),
            &[
                ("printing-a-circle", answers().join("typescript-way.json")),
                ("keeping-shapes-in-a-list", keep_way),
                ("working-out-an-area", area_way),
            ],
        );
        let path = project.to_str().unwrap();

        let said = ok(und(&[path, "--run", "--command", &command, "--yes"], ""));
        for name in [
            "printing a circle",
            "keeping shapes in a list",
            "working out an area",
        ] {
            let line = format!("Done: \"{name}\".");
            assert_eq!(said.matches(&line).count(), 1, "{said}");
        }
        assert!(
            said.contains("Stored 3 features, 3 with a walk-through."),
            "{said}"
        );

        let value = stored(path);
        let features = value["features"].as_array().unwrap();
        assert_eq!(features.len(), 3);
        // The bogus Square.area stop in `typescript-way.json` was dropped,
        // leaving 6 valid stops for the lead feature.
        assert_eq!(features[0]["key"], "printing-a-circle");
        assert_eq!(features[0]["stops"], 6);
        assert!(features.iter().all(|f| f["stops"].as_u64().unwrap() >= 2));

        let summary = ok(und(&[path], ""));
        assert!(summary.starts_with("3 features are shown"), "{summary}");
    }

    // Rust library project without a server (`fixtures/rust`).
    {
        let folder = fixture_folder("run-rust", "rust");
        let project = folder.join("project");
        let describe_way = folder.join("way-describe.json");
        fs::write(
            &describe_way,
            r#"{
  "key": "describing-items",
  "way": [
    {"at": "src/model.rs#Describe.describe", "line": 4, "text": "describe asks the item for its name"},
    {"at": "src/model.rs#Item.name", "line": 21, "text": "an item hands back its name"}
  ],
  "notes": []
}"#,
        )
        .unwrap();
        let test_way = folder.join("way-test.json");
        fs::write(
            &test_way,
            r#"{
  "key": "testing-the-store",
  "way": [
    {"at": "tests/it.rs#opens", "line": 4, "text": "the test opens a store and saves it"},
    {"at": "src/store.rs#Store.open", "line": 11, "text": "open makes a store with one item"},
    {"at": "src/store.rs#Store.save", "line": 15, "text": "save flushes the store and describes its item"}
  ],
  "notes": []
}"#,
        )
        .unwrap();
        let command = fake_fixture_agent(
            &folder,
            &answers().join("rust-areas.json"),
            &[
                (
                    "opening-and-saving-a-store",
                    answers().join("rust-way.json"),
                ),
                ("describing-items", describe_way),
                ("testing-the-store", test_way),
            ],
        );
        let path = project.to_str().unwrap();

        let said = ok(und(&[path, "--run", "--command", &command, "--yes"], ""));
        for name in [
            "opening and saving a store",
            "describing items",
            "testing the store",
        ] {
            let line = format!("Done: \"{name}\".");
            assert_eq!(said.matches(&line).count(), 1, "{said}");
        }
        assert!(
            said.contains("Stored 3 features, 3 with a walk-through."),
            "{said}"
        );

        let value = stored(path);
        let features = value["features"].as_array().unwrap();
        assert_eq!(features.len(), 3);
        // The bogus Store.load stop in `rust-way.json` was dropped,
        // leaving 6 valid stops for the lead feature.
        assert_eq!(features[0]["key"], "opening-and-saving-a-store");
        assert_eq!(features[0]["stops"], 6);
        assert!(features.iter().all(|f| f["stops"].as_u64().unwrap() >= 2));

        let summary = ok(und(&[path], ""));
        assert!(summary.starts_with("3 features are shown"), "{summary}");
    }
}
