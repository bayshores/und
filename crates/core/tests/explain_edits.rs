//! The person's own changes to the features an agent found: renames,
//! hidden features and moved functions. They win over every answer of the
//! agent and stay stored while the feature they belong to is gone.
//!
//! Run with `UPDATE_SNAPSHOTS=1` to write the snapshot of task A with
//! edits again after a deliberate change to its text.

use std::fs;
use std::path::{Path, PathBuf};

use rusqlite::Connection;
use serde_json::Value;
use und_core::explain::{apply_features, features_task, Feature};
use und_core::requests::requests_in_store;
use und_core::store::Store;
use und_core::view::GraphIndex;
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

/// A scanned copy of `fixtures/webapp` with the canned answer `good.json`
/// stored, in its own folder.
struct Project {
    work: PathBuf,
    root: PathBuf,
}

impl Project {
    fn new(test: &str) -> Project {
        let from = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/webapp");
        let work = std::env::temp_dir().join(format!("und-edits-{test}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&work);
        let root = work.join("project");
        copy_folder(&from, &root);
        let project = Project { work, root };
        project.scan();
        project.answer(&good());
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

    fn db(&self) -> PathBuf {
        Store::default_path(&self.root)
    }

    fn store(&self) -> Store {
        Store::open(&self.db()).unwrap()
    }

    fn answer(&self, text: &str) {
        apply_features(&mut self.store(), text, "Claude Code").unwrap();
    }

    fn feature(&self, key: &str) -> Feature {
        self.store()
            .features()
            .unwrap()
            .into_iter()
            .find(|feature| feature.key == key)
            .unwrap()
    }

    fn moves(&self) -> Vec<String> {
        let conn = Connection::open(self.db()).unwrap();
        let mut statement = conn
            .prepare("SELECT function || ' -> ' || feature FROM function_moves ORDER BY function")
            .unwrap();
        statement
            .query_map([], |row| row.get::<_, String>(0))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap()
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.work);
    }
}

fn good() -> String {
    fs::read_to_string(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/explain/good.json"))
        .unwrap()
}

/// `good.json` without the feature "keeping scans on the server".
fn good_without_keeping() -> String {
    let mut answer: Value = serde_json::from_str(&good()).unwrap();
    answer["features"].as_array_mut().unwrap().pop();
    answer["recipe"]["order"].as_array_mut().unwrap().pop();
    answer["recipe"].as_object_mut().unwrap().remove("home");
    answer.to_string()
}

const UPLOAD: &str = "uploading-a-video";
const PAST: &str = "looking-at-past-scans";
const KEEP: &str = "keeping-scans-on-the-server";
const GET_JSON: &str = "src/client.ts#getJson";

fn has(feature: &Feature, function: &str) -> bool {
    feature.body.functions.iter().any(|id| id == function)
}

#[test]
fn edits_survive_a_new_answer() {
    let project = Project::new("survive");
    let store = project.store();
    store
        .rename_feature(PAST, Some("my  scans\u{1b}[31m"))
        .unwrap();
    store.hide_feature(KEEP, true).unwrap();
    store.move_function(GET_JSON, UPLOAD).unwrap();

    let check = || {
        let past = project.feature(PAST);
        assert_eq!(past.name, "my scans");
        assert_eq!(past.edited, ["name"]);
        assert!(!has(&past, GET_JSON));
        let keep = project.feature(KEEP);
        assert!(keep.hidden);
        assert_eq!(keep.edited, ["hidden"]);
        let upload = project.feature(UPLOAD);
        assert_eq!(upload.body.functions.last().unwrap(), GET_JSON);
        assert!(upload.edited.is_empty() && !upload.hidden);
    };
    check();
    // The agent answers again with the same keys: the person's changes win.
    project.answer(&good());
    check();
    assert_eq!(project.moves(), [format!("{GET_JSON} -> {UPLOAD}")]);
    assert_eq!(
        store.function_moves().unwrap(),
        [(GET_JSON.to_string(), UPLOAD.to_string())]
    );

    // An empty name gives the agent's name back.
    store.rename_feature(PAST, Some("  ")).unwrap();
    assert_eq!(project.feature(PAST).name, "looking at past scans");
    store.rename_feature(PAST, Some("my scans")).unwrap();
    store.rename_feature(PAST, None).unwrap();
    assert_eq!(project.feature(PAST).name, "looking at past scans");
    store.hide_feature(KEEP, false).unwrap();
    assert!(!project.feature(KEEP).hidden);
}

#[test]
fn a_name_that_cannot_be_stored_is_refused_with_a_reason() {
    let project = Project::new("refuse");
    let store = project.store();
    let refused = |key: &str, name: &str| {
        store
            .rename_feature(key, Some(name))
            .unwrap_err()
            .to_string()
    };
    assert_eq!(
        refused(UPLOAD, "Looking at PAST scans"),
        "another feature is already called looking at past scans"
    );
    assert_eq!(
        refused(UPLOAD, "src/api.ts"),
        "the name looks like a file or function; a name says what a person does"
    );
    assert!(refused(UPLOAD, "one two three four five six").starts_with("the name is too long"));
    assert_eq!(
        refused("no-such-feature", "a name"),
        "there is no feature with the key no-such-feature"
    );
    assert_eq!(
        store
            .hide_feature("no-such-feature", true)
            .unwrap_err()
            .to_string(),
        "there is no feature with the key no-such-feature"
    );
    assert_eq!(
        store
            .move_function("src/api.ts#nothing", UPLOAD)
            .unwrap_err()
            .to_string(),
        "there is no function src/api.ts#nothing in the map"
    );
    // The name of a hidden feature is free; its own name is too.
    store.hide_feature(PAST, true).unwrap();
    store
        .rename_feature(UPLOAD, Some("looking at past scans"))
        .unwrap();
    store
        .rename_feature(UPLOAD, Some("Uploading a video"))
        .unwrap();
    assert_eq!(project.feature(UPLOAD).name, "Uploading a video");
}

#[test]
fn edits_read_from_the_store_are_cleaned() {
    // A `.und` folder can come with a project someone else made.
    let project = Project::new("clean");
    let conn = Connection::open(project.db()).unwrap();
    conn.execute(
        "INSERT INTO feature_edits (key, field, value) VALUES
             ('uploading-a-video', 'name', 'sending\u{1b}]8;;http://x\u{7}   a video'),
             ('looking-at-past-scans', 'name', 'see ../../etc/passwd'),
             ('looking-at-past-scans', 'about', 'line one\nline\u{202e}two'),
             ('keeping-scans-on-the-server', 'hidden', 'yes')",
        [],
    )
    .unwrap();
    let upload = project.feature(UPLOAD);
    assert_eq!(upload.name, "sending a video");
    let past = project.feature(PAST);
    assert_eq!(
        past.name, "looking at past scans",
        "a name that breaks the rules is not used"
    );
    assert_eq!(past.edited, ["about"]);
    assert_eq!(past.about, "line one linetwo");
    assert!(!project.feature(KEEP).hidden, "only \"1\" hides a feature");
}

#[test]
fn edit_kept_when_feature_goes_and_comes_back() {
    let project = Project::new("comes-back");
    let store = project.store();
    store
        .rename_feature(KEEP, Some("the server keeps scans"))
        .unwrap();
    store.hide_feature(KEEP, true).unwrap();
    store.move_function(GET_JSON, KEEP).unwrap();
    assert!(has(&project.feature(KEEP), GET_JSON));

    // The feature is gone: the move does nothing, and nothing is lost.
    project.answer(&good_without_keeping());
    let features = store.features().unwrap();
    assert_eq!(features.len(), 2);
    assert!(has(&project.feature(PAST), GET_JSON));
    assert_eq!(project.moves(), [format!("{GET_JSON} -> {KEEP}")]);
    let explained = store.explained().unwrap().unwrap();
    assert!(explained.hidden.is_empty());

    // It comes back with the same key: every edit applies again.
    project.answer(&good());
    let keep = project.feature(KEEP);
    assert_eq!(keep.name, "the server keeps scans");
    assert!(keep.hidden);
    assert_eq!(keep.edited, ["hidden", "name"]);
    assert!(has(&keep, GET_JSON));
    assert!(!has(&project.feature(PAST), GET_JSON));
}

#[test]
fn moved_function_makes_its_new_feature_stale() {
    let project = Project::new("move-stale");
    let store = project.store();
    let keep = project.feature(KEEP);
    assert!(!keep.files.contains(&"src/client.ts".to_string()));
    assert!(project
        .feature(PAST)
        .files
        .contains(&"src/client.ts".to_string()));

    store.move_function(GET_JSON, KEEP).unwrap();
    let keep = project.feature(KEEP);
    assert!(keep.files.contains(&"src/client.ts".to_string()));
    assert!(!keep.is_stale());
    // Its old feature has no other reason to point at the file.
    let past = project.feature(PAST);
    assert!(!has(&past, GET_JSON));
    assert!(!past.files.contains(&"src/client.ts".to_string()));
    // The way and notes stay the agent's.
    assert_eq!(past.body.way, project.feature(PAST).body.way);

    // The function's file changes: its new feature is out of date.
    let client = project.root.join("src/client.ts");
    let text = fs::read_to_string(&client).unwrap();
    fs::write(&client, format!("{text}\n// changed\n")).unwrap();
    project.scan();
    assert_eq!(project.feature(KEEP).stale_files, ["src/client.ts"]);
    assert!(!project
        .feature(PAST)
        .stale_files
        .contains(&"src/client.ts".to_string()));
    // "uploading a video" still uses `postJson` in that file.
    assert_eq!(project.feature(UPLOAD).stale_files, ["src/client.ts"]);

    // Moved back to the only feature the agent put it in: no move is left.
    store.move_function(GET_JSON, PAST).unwrap();
    assert!(project.moves().is_empty());
    assert!(has(&project.feature(PAST), GET_JSON));
}

#[test]
fn a_function_the_agent_put_in_two_features_can_be_moved_to_either() {
    let project = Project::new("move-shared");
    let store = project.store();
    let create = "src/api.ts#createScan";
    assert!(has(&project.feature(UPLOAD), create) && has(&project.feature(KEEP), create));
    store.move_function(create, KEEP).unwrap();
    assert_eq!(project.moves(), [format!("{create} -> {KEEP}")]);
    assert!(!has(&project.feature(UPLOAD), create));
    assert!(has(&project.feature(KEEP), create));
}

#[test]
fn hidden_features_leave_the_picture() {
    let project = Project::new("hidden");
    let store = project.store();
    // The lead is hidden: the first shown feature in the order leads.
    store.hide_feature(UPLOAD, true).unwrap();
    let explained = store.explained().unwrap().unwrap();
    let keys: Vec<&str> = explained.features.iter().map(|f| f.key.as_str()).collect();
    assert_eq!(keys, [PAST, KEEP]);
    assert_eq!(explained.recipe.order, [PAST, KEEP]);
    assert_eq!(explained.recipe.lead, PAST);
    assert_eq!(explained.hidden.len(), 1);
    assert_eq!(explained.hidden[0].key, UPLOAD);
    assert!(explained
        .recipe
        .home
        .values()
        .chain(explained.recipe.order.iter())
        .all(|key| key != UPLOAD));

    // Every feature hidden: still explained, with nothing to show.
    store.hide_feature(PAST, true).unwrap();
    store.hide_feature(KEEP, true).unwrap();
    let explained = store.explained().unwrap().unwrap();
    assert!(explained.features.is_empty());
    assert!(explained.recipe.order.is_empty());
    assert_eq!(explained.hidden.len(), 3);

    for key in [UPLOAD, PAST, KEEP] {
        store.hide_feature(key, false).unwrap();
    }
    let explained = store.explained().unwrap().unwrap();
    assert_eq!(explained.features.len(), 3);
    assert_eq!(explained.recipe.lead, UPLOAD);
    assert!(explained.hidden.is_empty());
}

#[test]
fn task_a_marks_the_person_s_names_and_hidden_features() {
    let project = Project::new("task-a");
    let store = project.store();
    store.rename_feature(PAST, Some("my scans")).unwrap();
    store.hide_feature(KEEP, true).unwrap();
    let index = GraphIndex::new(store.load_graph().unwrap());
    let requests = requests_in_store(&index, &store).unwrap();
    let task = features_task(&index, &requests, &store).unwrap();
    let current = task.text.split("# Current features\n").nth(1).unwrap();
    let lines: Vec<&str> = current.lines().take(3).collect();
    assert!(
        lines[0].starts_with("uploading-a-video  uploading a video  src/"),
        "{}",
        lines[0]
    );
    assert!(
        lines[1].starts_with(
            "looking-at-past-scans  my scans (named by the person, give its key back)  "
        ),
        "{}",
        lines[1]
    );
    assert!(
        lines[2].starts_with(
            "keeping-scans-on-the-server  keeping scans on the server (hidden by the person, give its key back)  "
        ),
        "{}",
        lines[2]
    );

    let snapshot = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/explain/features-task-webapp-edited.txt");
    if std::env::var_os("UPDATE_SNAPSHOTS").is_some() {
        fs::write(&snapshot, &task.text).unwrap();
    }
    let expected = fs::read_to_string(&snapshot).unwrap().replace("\r\n", "\n");
    assert_eq!(
        task.text, expected,
        "task A changed; check the text and run with UPDATE_SNAPSHOTS=1"
    );
}
