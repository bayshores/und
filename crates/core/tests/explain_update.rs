//! The update task: after a file changed, und asks about one out-of-date
//! feature only, keeps its key and name, and stores the answer with
//! today's hashes.
//!
//! Run with `UPDATE_SNAPSHOTS=1` to write the snapshot of the update task
//! again after a deliberate change to its text.

use std::fs;
use std::path::{Path, PathBuf};

use rusqlite::Connection;
use und_core::explain::{
    apply_features, apply_update, gone_features, map_looks_different, update_estimate, update_task,
    Feature, Refused, Task,
};
use und_core::store::Store;
use und_core::view::GraphIndex;
use und_core::{scan, ScanOptions};

const KEY: &str = "looking-at-past-scans";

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

/// A scanned copy of `fixtures/webapp` with the features of `good.json`
/// stored.
struct Project {
    work: PathBuf,
    root: PathBuf,
}

impl Project {
    fn new(test: &str) -> Project {
        let work = std::env::temp_dir().join(format!("und-update-{test}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&work);
        let root = work.join("project");
        copy_folder(
            &PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/webapp"),
            &root,
        );
        let project = Project { work, root };
        project.scan();
        apply_features(&mut project.store(), &answer("good.json"), "Claude Code").unwrap();
        project
    }

    fn scan(&self) {
        scan(&ScanOptions {
            root: self.root.clone(),
            db_path: None,
            force: false,
        })
        .unwrap();
    }

    fn store(&self) -> Store {
        Store::open(&Store::default_path(&self.root)).unwrap()
    }

    fn db(&self) -> Connection {
        Connection::open(Store::default_path(&self.root)).unwrap()
    }

    /// Add a function to the end of `src/api.ts` and scan again, so every
    /// feature that points at that file is out of date.
    fn change_api(&self) {
        let api = self.root.join("src/api.ts");
        let text = fs::read_to_string(&api).unwrap();
        fs::write(
            &api,
            format!(
                "{text}\nexport function searchScans(text: string) {{\n  return getJson(`/scans?q=${{text}}`);\n}}\n"
            ),
        )
        .unwrap();
        self.scan();
    }

    fn update_task(&self, key: &str) -> Task {
        let store = self.store();
        let index = GraphIndex::new(store.load_graph().unwrap());
        update_task(&index, &store, &self.root, key).unwrap()
    }

    fn feature(&self, key: &str) -> Feature {
        self.store()
            .features()
            .unwrap()
            .into_iter()
            .find(|f| f.key == key)
            .unwrap()
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.work);
    }
}

fn answer(name: &str) -> String {
    fs::read_to_string(
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("tests/explain")
            .join(name),
    )
    .unwrap()
}

/// The part of a task between its data lines.
fn data_block(task: &Task) -> &str {
    let start = task.text.find("\n<<<data\n").unwrap() + "\n<<<data\n".len();
    let end = task.text.find("\ndata>>>\n").unwrap();
    &task.text[start..end]
}

/// The rows of one feature, as text, to compare byte for byte.
fn rows(db: &Connection, key: &str) -> Vec<String> {
    let mut rows: Vec<String> = db
        .prepare(
            "SELECT key, name, about, place, body, agent, made_at, run FROM features WHERE key = ?1",
        )
        .unwrap()
        .query_map([key], |row| {
            Ok(format!(
                "{:?} {:?} {:?} {:?} {:?} {:?} {:?} {:?}",
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, i64>(3)?,
                row.get::<_, String>(4)?,
                row.get::<_, String>(5)?,
                row.get::<_, i64>(6)?,
                row.get::<_, i64>(7)?
            ))
        })
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    let files: Vec<String> = db
        .prepare("SELECT path, hash FROM feature_files WHERE key = ?1 ORDER BY path")
        .unwrap()
        .query_map([key], |row| {
            Ok(format!(
                "{} {}",
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?
            ))
        })
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    rows.extend(files);
    rows
}

#[test]
fn update_clears_out_of_date() {
    let project = Project::new("clears");
    let before = project.feature(KEY);
    project.change_api();
    let stale = project.feature(KEY);
    assert_eq!(stale.stale_files, ["src/api.ts"]);

    let mut store = project.store();
    let report = apply_update(
        &mut store,
        KEY,
        &answer("update-looking-at-past-scans.json"),
    )
    .unwrap();
    assert_eq!(report.stored, [KEY]);
    assert!(report.dropped.is_empty(), "{:#?}", report.dropped);

    let after = project.feature(KEY);
    assert!(!after.is_stale(), "{:?}", after.stale_files);
    assert_eq!(after.key, before.key);
    assert_eq!(after.name, before.name);
    assert_eq!(after.place, before.place);
    assert_eq!(after.run, report.run);
    assert!(after.made_at >= before.made_at);
    assert_eq!(
        after.about,
        "the web app asks the server for the scans it keeps, finds the ones you search for, and shows them"
    );
    assert_eq!(after.body.way.len(), 4);
    assert_eq!(after.body.notes.len(), 1);
    assert_eq!(after.body.requests, ["GET /scans", "GET /scans/*"]);
    assert_eq!(
        after.files,
        ["backend/app/api/scans.py", "src/api.ts", "src/client.ts"]
    );

    // The run is noted, as stored.
    let outcome: String = project
        .db()
        .query_row(
            "SELECT outcome FROM explain_runs WHERE run = ?1",
            [report.run],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(outcome, "stored");
}

#[test]
fn update_keeps_edits() {
    let project = Project::new("edits");
    project
        .db()
        .execute(
            "INSERT INTO feature_edits (key, field, value) VALUES
                 (?1, 'name', 'my scans'), (?1, 'about', 'where i find my old scans')",
            [KEY],
        )
        .unwrap();
    project.change_api();

    // The task names the feature by the person's name, marked as theirs.
    let task = project.update_task(KEY);
    assert!(data_block(&task).contains("name: my scans  (named by the person, keep it)\n"));

    apply_update(
        &mut project.store(),
        KEY,
        &answer("update-looking-at-past-scans.json"),
    )
    .unwrap();
    let after = project.feature(KEY);
    assert!(!after.is_stale());
    assert_eq!(after.name, "my scans");
    assert_eq!(
        after.about, "where i find my old scans",
        "the person's words win"
    );
    assert_eq!(after.edited, ["about", "name"]);
    // The agent's own name is the one it had; its sentence is the new one.
    let (name, about): (String, String) = project
        .db()
        .query_row(
            "SELECT name, about FROM features WHERE key = ?1",
            [KEY],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    assert_eq!(name, "looking at past scans");
    assert!(about.contains("finds the ones you search for"));
}

/// Everything the person changed, as text, to see that an update writes
/// none of it.
fn person_rows(db: &Connection) -> Vec<String> {
    let mut rows: Vec<String> = db
        .prepare("SELECT key, field, value FROM feature_edits ORDER BY key, field")
        .unwrap()
        .query_map([], |row| {
            Ok(format!(
                "edit {} {} {}",
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?
            ))
        })
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    let moves: Vec<String> = db
        .prepare("SELECT function, feature, hash FROM function_moves ORDER BY function")
        .unwrap()
        .query_map([], |row| {
            Ok(format!(
                "move {} {} {}",
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?
            ))
        })
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    rows.extend(moves);
    rows
}

#[test]
fn update_keeps_moved_functions() {
    let project = Project::new("moves");
    // The person moves `getScan` from "looking at past scans" to
    // "uploading a video", then `src/api.ts` changes.
    project
        .store()
        .move_function("src/api.ts#getScan", "uploading-a-video")
        .unwrap();
    project.change_api();
    let db = project.db();
    let person = person_rows(&db);
    assert_eq!(person.len(), 1);

    // An update of the old feature: the answer names `getScan` again (it
    // is in the changed file), but the person's move wins.
    let task = project.update_task(KEY);
    assert!(!data_block(&task).contains("functions: src/api.ts#listScans src/api.ts#getScan"));
    apply_update(
        &mut project.store(),
        KEY,
        &answer("update-looking-at-past-scans.json"),
    )
    .unwrap();
    let old = project.feature(KEY);
    let new = project.feature("uploading-a-video");
    assert!(!old
        .body
        .functions
        .contains(&"src/api.ts#getScan".to_string()));
    assert!(new
        .body
        .functions
        .contains(&"src/api.ts#getScan".to_string()));
    assert!(!old.is_stale());
    assert_eq!(
        person_rows(&db),
        person,
        "an update writes no edit and no move"
    );

    // An update of the new feature, which shows `getScan` as its own.
    let task = project.update_task("uploading-a-video");
    assert!(data_block(&task).contains("## src/api.ts#getScan  lines 16-18"));
    let answer = serde_json::json!({
        "key": "uploading-a-video",
        "about": "you pick a video, the web app sends it to the server, and it can show the scan later",
        "functions": [
            "src/main.tsx#start",
            "src/api.ts#createScan",
            "src/api.ts#uploadVideo",
            "src/client.ts#postJson",
            "src/api.ts#getScan"
        ],
        "requests": ["POST /scans", "POST /scans/*/video"]
    });
    let report = apply_update(
        &mut project.store(),
        "uploading-a-video",
        &answer.to_string(),
    )
    .unwrap();
    assert!(report.dropped.is_empty(), "{:#?}", report.dropped);
    let new = project.feature("uploading-a-video");
    assert!(new
        .body
        .functions
        .contains(&"src/api.ts#getScan".to_string()));
    assert!(!new.is_stale(), "{:?}", new.stale_files);
    assert!(!project
        .feature(KEY)
        .body
        .functions
        .contains(&"src/api.ts#getScan".to_string()));
    assert_eq!(
        person_rows(&db),
        person,
        "an update writes no edit and no move"
    );
}

#[test]
fn a_hidden_feature_is_not_asked_about() {
    let project = Project::new("hidden");
    project.change_api();
    let mut store = project.store();
    store.hide_feature(KEY, true).unwrap();
    let index = GraphIndex::new(store.load_graph().unwrap());

    let error = update_task(&index, &store, &project.root, KEY).unwrap_err();
    assert_eq!(
        error.to_string(),
        "the feature looking-at-past-scans is hidden; show it again to update it"
    );
    let error = apply_update(
        &mut store,
        KEY,
        &answer("update-looking-at-past-scans.json"),
    )
    .unwrap_err();
    assert!(error.to_string().contains("is hidden"));
    assert!(error.downcast_ref::<Refused>().is_none());

    // It costs nothing: the estimate counts only the shown feature.
    let keys = [KEY.to_string(), "uploading-a-video".to_string()];
    let both = update_estimate(&index, &store, &project.root, &keys, 1_000).unwrap();
    let shown = update_task(&index, &store, &project.root, "uploading-a-video").unwrap();
    assert_eq!(both.calls, 1);
    assert_eq!(both.tasks_b, shown.input_tokens);
    assert_eq!(both.agent, 1_000);
}

#[test]
fn a_hidden_feature_whose_code_is_gone_stays_hidden() {
    let project = Project::new("hidden-gone");
    project
        .store()
        .hide_feature("keeping-scans-on-the-server", true)
        .unwrap();
    let mut code = Code::keep(&project);
    code.remove_keeping_scans();
    let store = project.store();
    // Not listed as gone: it is not shown either way.
    assert!(gone_features(&store).unwrap().is_empty());
    let explained = store.explained().unwrap().unwrap();
    assert_eq!(explained.hidden.len(), 1);
    assert!(explained.hidden[0].gone);
    assert!(explained.gone.is_empty());
}

#[test]
fn other_features_untouched() {
    let project = Project::new("others");
    project.change_api();
    let db = project.db();
    let others = ["uploading-a-video", "keeping-scans-on-the-server"];
    let before: Vec<Vec<String>> = others.iter().map(|key| rows(&db, key)).collect();
    let recipe = |db: &Connection| -> String {
        db.query_row(
            "SELECT value FROM meta WHERE key = 'explain_recipe'",
            [],
            |row| row.get(0),
        )
        .unwrap()
    };
    let recipe_before = recipe(&db);

    apply_update(
        &mut project.store(),
        KEY,
        &answer("update-looking-at-past-scans.json"),
    )
    .unwrap();
    let after: Vec<Vec<String>> = others.iter().map(|key| rows(&db, key)).collect();
    assert_eq!(before, after);
    assert_eq!(recipe_before, recipe(&db));
    // They are still out of date: only the asked feature was updated.
    assert!(project.feature("uploading-a-video").is_stale());
}

#[test]
fn new_function_in_changed_file_can_join() {
    let project = Project::new("join");
    project.change_api();
    let task = project.update_task(KEY);
    let block = data_block(&task);
    assert!(block.contains("## src/api.ts  changed\n"), "{block}");
    assert!(
        block.contains("src/api.ts#searchScans  lines 24-26"),
        "{block}"
    );
    assert!(
        block.contains("## src/api.ts#searchScans  lines 24-26\n24 | export function searchScans"),
        "its code is shown, so a stop can point at it"
    );

    // An answer may add a function of the changed file, but not one from
    // elsewhere that the task did not list.
    let mut answer: serde_json::Value =
        serde_json::from_str(&answer("update-looking-at-past-scans.json")).unwrap();
    answer["functions"]
        .as_array_mut()
        .unwrap()
        .push("src/main.tsx#start".into());
    let report = apply_update(&mut project.store(), KEY, &answer.to_string()).unwrap();
    let reasons: Vec<String> = report
        .dropped
        .iter()
        .map(|d| format!("{}: {}", d.what, d.reason))
        .collect();
    assert_eq!(
        reasons,
        ["src/main.tsx#start: it is not one of the feature's functions or of its changed files"]
    );
    let after = project.feature(KEY);
    assert!(after
        .body
        .functions
        .contains(&"src/api.ts#searchScans".to_string()));
    assert!(!after
        .body
        .functions
        .contains(&"src/main.tsx#start".to_string()));
}

#[test]
fn refused_answers_store_nothing() {
    let project = Project::new("refused");
    project.change_api();
    let db = project.db();
    let before = rows(&db, KEY);
    for (name, reason) in [
        (
            "update-wrong-key.json",
            "it is about the feature \"uploading-a-video\", not \"looking-at-past-scans\"",
        ),
        (
            "update-mostly-wrong.json",
            "4 of its 6 references are not in this project; it may be about another project",
        ),
    ] {
        let error = apply_update(&mut project.store(), KEY, &answer(name)).unwrap_err();
        let refused = error.downcast_ref::<Refused>().unwrap();
        assert_eq!(refused.0, reason, "{name}");
        assert_eq!(rows(&db, KEY), before, "{name}");
    }
    assert!(project.feature(KEY).is_stale());

    // No functions left is refused too.
    let none = r#"{"key": "looking-at-past-scans", "functions": []}"#;
    let error = apply_update(&mut project.store(), KEY, none).unwrap_err();
    assert_eq!(
        error.downcast_ref::<Refused>().unwrap().0,
        "none of its functions is in the project"
    );
    // A feature und does not have is an error, not a refusal.
    let error = apply_update(&mut project.store(), "no-such-feature", none).unwrap_err();
    assert!(error.downcast_ref::<Refused>().is_none());
}

#[test]
fn a_new_name_in_an_update_is_ignored() {
    let project = Project::new("renamed");
    project.change_api();
    let report = apply_update(&mut project.store(), KEY, &answer("update-renamed.json")).unwrap();
    assert_eq!(report.dropped.len(), 1);
    assert_eq!(report.dropped[0].what, "name");
    assert_eq!(
        report.dropped[0].reason,
        "an update keeps the feature's name, so a new one is not stored"
    );
    let after = project.feature(KEY);
    assert_eq!(after.name, "looking at past scans");
    assert_eq!(after.key, KEY);
    assert!(!after.is_stale());
}

#[test]
fn a_feature_whose_code_leaves_and_comes_back_keeps_the_persons_changes() {
    const GONE: &str = "keeping-scans-on-the-server";
    let project = Project::new("gone");
    {
        let store = project.store();
        store.rename_feature(GONE, Some("the server")).unwrap();
        // Out of "uploading a video", into the end of this one.
        store.move_function("src/api.ts#createScan", GONE).unwrap();
        assert!(gone_features(&store).unwrap().is_empty());
    }
    let count = |table: &str| -> i64 {
        project
            .db()
            .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |row| {
                row.get(0)
            })
            .unwrap()
    };
    let before: Vec<i64> = [
        "features",
        "feature_files",
        "feature_edits",
        "function_moves",
        "explain_runs",
    ]
    .iter()
    .map(|table| count(table))
    .collect();

    let mut code = Code::keep(&project);
    code.remove_keeping_scans();
    let store = project.store();
    assert_eq!(gone_features(&store).unwrap(), [GONE]);
    assert!(
        !map_looks_different(&store).unwrap(),
        "one of three is gone"
    );
    let explained = store.explained().unwrap().unwrap();
    let shown: Vec<&str> = explained.features.iter().map(|f| f.key.as_str()).collect();
    assert_eq!(shown, ["uploading-a-video", KEY]);
    assert!(!explained.recipe.order.contains(&GONE.to_string()));
    assert_eq!(explained.gone.len(), 1);
    assert_eq!(explained.gone[0].name, "the server");
    // No agent is asked about it, and it costs nothing.
    let index = GraphIndex::new(store.load_graph().unwrap());
    let error = update_task(&index, &store, &project.root, GONE).unwrap_err();
    assert!(error.to_string().contains("gone from the map"), "{error}");
    let estimate =
        update_estimate(&index, &store, &project.root, &[GONE.to_string()], 1_000).unwrap();
    assert_eq!(estimate.calls, 0);
    // Hidden while its code is away.
    store.hide_feature(GONE, true).unwrap();
    drop(store);
    // Nothing was deleted.
    let during: Vec<i64> = [
        "features",
        "feature_files",
        "feature_edits",
        "function_moves",
        "explain_runs",
    ]
    .iter()
    .map(|table| count(table))
    .collect();
    assert_eq!(during[..2], before[..2]);
    assert_eq!(
        during[2],
        before[2] + 1,
        "the hidden flag is the one new edit"
    );
    assert_eq!(during[3..], before[3..]);

    // The code comes back (the branch is checked out again).
    code.restore();
    let store = project.store();
    let explained = store.explained().unwrap().unwrap();
    assert!(explained.gone.is_empty());
    let back = &explained.hidden[0];
    assert_eq!(
        (back.key.as_str(), back.name.as_str()),
        (GONE, "the server")
    );
    assert!(back
        .body
        .functions
        .contains(&"src/api.ts#createScan".to_string()));
    store.hide_feature(GONE, false).unwrap();
    let explained = store.explained().unwrap().unwrap();
    let back = explained.features.iter().find(|f| f.key == GONE).unwrap();
    assert_eq!(back.name, "the server");
    assert!(back
        .body
        .functions
        .contains(&"src/api.ts#createScan".to_string()));
    let upload = explained
        .features
        .iter()
        .find(|f| f.key == "uploading-a-video")
        .unwrap();
    assert!(!upload
        .body
        .functions
        .contains(&"src/api.ts#createScan".to_string()));
}

#[test]
fn a_map_where_most_features_are_gone_looks_different() {
    let project = Project::new("most-gone");
    assert!(!map_looks_different(&project.store()).unwrap());
    // Every source file goes: no function is left in the map.
    fs::remove_dir_all(project.root.join("src")).unwrap();
    fs::remove_dir_all(project.root.join("backend")).unwrap();
    project.scan();
    let store = project.store();
    assert!(map_looks_different(&store).unwrap());
    // Nothing was deleted.
    assert_eq!(store.features().unwrap().len(), 3);
}

#[test]
fn the_update_task_for_the_sample_matches_its_snapshot() {
    let project = Project::new("snapshot");
    project.change_api();
    let task = project.update_task(KEY);
    let snapshot =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/explain/update-task-webapp.txt");
    if std::env::var_os("UPDATE_SNAPSHOTS").is_some() {
        fs::write(&snapshot, &task.text).unwrap();
    }

    let first = task.text.lines().next().unwrap();
    assert_eq!(first, format!("task {}", task.id));
    let block = data_block(&task);
    assert!(block.contains("key: looking-at-past-scans\n"));
    assert!(block.contains("# Changed files\n## src/api.ts  changed\n"));
    // Code from the project stands between the data lines, and only there.
    for code in ["return getJson(`/scans?limit=${limit}`);", "def list_scans"] {
        assert!(block.contains(code), "{code}");
        let outside = task.text.replacen(block, "", 1);
        assert!(!outside.contains(code), "{code} outside the data block");
    }
    assert_eq!(
        task.text.matches("\n<<<data\n").count(),
        1,
        "one data block"
    );
    let expected = fs::read_to_string(&snapshot).unwrap();
    assert_eq!(
        task.text, expected,
        "the update task changed; run with UPDATE_SNAPSHOTS=1 if that was meant"
    );
}

#[test]
fn update_estimate_is_the_sum_of_its_parts() {
    let project = Project::new("estimate");
    project.change_api();
    let store = project.store();
    let index = GraphIndex::new(store.load_graph().unwrap());
    let task = update_task(&index, &store, &project.root, KEY).unwrap();
    let estimate =
        update_estimate(&index, &store, &project.root, &[KEY.to_string()], 6_000).unwrap();
    assert_eq!(estimate.task_a, 0);
    assert_eq!(estimate.tasks_b, task.input_tokens);
    assert_eq!(estimate.answers, 70 * 8);
    assert_eq!(estimate.agent, 6_000);
    assert_eq!(estimate.calls, 1);
    assert_eq!(estimate.features, 1);
    let sum = task.input_tokens + 560 + 6_000;
    assert_eq!(estimate.total, (sum + 50) / 100 * 100);
}

/// Every function of "keeping scans on the server" goes away (renamed),
/// and the project is scanned again.
/// The three files whose edits take every function of "keeping scans on
/// the server" out of the map, kept so they can be put back.
struct Code<'a> {
    project: &'a Project,
    kept: Vec<(PathBuf, String)>,
}

impl<'a> Code<'a> {
    fn keep(project: &'a Project) -> Code<'a> {
        let kept = ["src/api.ts", "src/main.tsx", "backend/app/api/scans.py"]
            .iter()
            .map(|file| {
                let path = project.root.join(file);
                let text = fs::read_to_string(&path).unwrap();
                (path, text)
            })
            .collect();
        Code { project, kept }
    }

    /// Renames them, so none of its functions is in the map, and scans.
    fn remove_keeping_scans(&mut self) {
        for (path, text) in &self.kept {
            let changed = text
                .replace("createScan", "makeScan")
                .replace("def create_scan", "def new_scan")
                .replace("def upload_video", "def put_video");
            fs::write(path, changed).unwrap();
        }
        self.project.scan();
    }

    /// Puts the files back as they were, and scans.
    fn restore(&self) {
        for (path, text) in &self.kept {
            fs::write(path, text).unwrap();
        }
        self.project.scan();
    }
}

#[test]
fn the_update_task_uses_the_words_the_person_chose() {
    let project = Project::new("words");
    project.change_api();
    let plain = project.update_task(KEY);
    assert!(plain.text.contains("for someone new to programming"));
    project
        .store()
        .set_words(und_core::explain::Words::Programmer)
        .unwrap();
    let programmer = project.update_task(KEY);
    let snapshot = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/explain/update-task-webapp-programmer.txt");
    if std::env::var_os("UPDATE_SNAPSHOTS").is_some() {
        fs::write(&snapshot, &programmer.text).unwrap();
    }
    assert_eq!(
        programmer.text,
        fs::read_to_string(&snapshot).unwrap(),
        "the update task in a programmer's words changed; run with UPDATE_SNAPSHOTS=1 if that was meant"
    );
    assert!(!programmer.text.contains("for someone new to programming"));
    assert_eq!(
        programmer
            .text
            .matches("for a programmer who is new to this project")
            .count(),
        2
    );
}
