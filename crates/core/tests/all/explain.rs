//! The features a coding agent finds: canned answers checked against the
//! map of `fixtures/webapp` and `fixtures/typescript`, then stored.

use std::fs;
use std::path::{Path, PathBuf};

use rusqlite::Connection;
use serde_json::{json, Value};
use und_core::explain::{apply_features, Arrangement};
use und_core::store::{RunOutcome, Store};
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

/// A copy of a fixture in its own folder, scanned. Each test has its own,
/// so tests can run at the same time and change files.
struct Project {
    work: PathBuf,
    root: PathBuf,
    db: PathBuf,
}

impl Project {
    fn new(fixture: &str, test: &str) -> Project {
        let from = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures")
            .join(fixture);
        let work = crate::own_file::own_path(&format!("explain-{test}"));
        let _ = fs::remove_dir_all(&work);
        let root = work.join("project");
        copy_folder(&from, &root);
        let project = Project {
            db: work.join("graph.db"),
            root,
            work,
        };
        project.scan();
        project
    }

    fn scan(&self) {
        scan(&ScanOptions {
            root: self.root.clone(),
            db_path: Some(self.db.clone()),
            force: false,
        })
        .unwrap();
    }

    fn store(&self) -> Store {
        Store::open(&self.db).unwrap()
    }

    /// Every row of the feature tables, as text, to compare two states.
    fn rows(&self) -> Vec<String> {
        let conn = Connection::open(&self.db).unwrap();
        let mut rows = Vec::new();
        for sql in [
            "SELECT key || '|' || name || '|' || about || '|' || place || '|' || body || '|' ||
                    agent || '|' || made_at || '|' || run FROM features ORDER BY key",
            "SELECT key || '|' || path || '|' || hash FROM feature_files ORDER BY key, path",
        ] {
            let mut statement = conn.prepare(sql).unwrap();
            let found = statement
                .query_map([], |row| row.get::<_, String>(0))
                .unwrap()
                .collect::<rusqlite::Result<Vec<_>>>()
                .unwrap();
            rows.extend(found);
        }
        rows
    }

    fn outcomes(&self) -> Vec<String> {
        let conn = Connection::open(&self.db).unwrap();
        let mut statement = conn
            .prepare("SELECT outcome FROM explain_runs ORDER BY run")
            .unwrap();
        statement
            .query_map([], |row| row.get::<_, String>(0))
            .unwrap()
            .collect::<rusqlite::Result<Vec<_>>>()
            .unwrap()
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.work);
    }
}

fn answer(name: &str) -> String {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/explain")
        .join(name);
    fs::read_to_string(path).unwrap()
}

const KEYS: [&str; 3] = [
    "uploading-a-video",
    "looking-at-past-scans",
    "keeping-scans-on-the-server",
];

#[test]
fn a_good_answer_is_checked_and_stored() {
    let project = Project::new("webapp", "good");
    let mut store = project.store();
    let report = apply_features(&mut store, &answer("good.json"), "Claude Code").unwrap();
    assert_eq!(report.stored, KEYS);
    assert!(report.dropped.is_empty(), "{:#?}", report.dropped);
    assert_eq!(report.unknown_references, 0);
    assert_eq!(report.references, 16);
    assert!(!report.default_recipe);

    let explained = store.explained().unwrap().unwrap();
    assert_eq!(explained.agent, "Claude Code");
    assert_eq!(
        explained.summary,
        "scan-videos lets you upload a video to get it scanned, then look at your past scans"
    );
    let keys: Vec<&str> = explained.features.iter().map(|f| f.key.as_str()).collect();
    assert_eq!(keys, KEYS);

    let upload = &explained.features[0];
    assert_eq!(upload.name, "uploading a video");
    assert_eq!(
        upload.about,
        "you pick a video and the web app sends it to the server, which keeps it as a new scan"
    );
    assert_eq!(upload.place, 0);
    assert_eq!(upload.agent, "Claude Code");
    assert_eq!(upload.body.requests, ["POST /scans", "POST /scans/*/video"]);
    // The files of its functions and of both ends of its requests.
    assert_eq!(
        upload.files,
        [
            "backend/app/api/scans.py",
            "src/api.ts",
            "src/client.ts",
            "src/main.tsx"
        ]
    );
    assert!(upload.stale_files.is_empty() && upload.edited.is_empty());

    // A bare name that one function has stands for its id.
    let past = &explained.features[1];
    assert!(past
        .body
        .functions
        .contains(&"src/api.ts#getScan".to_string()));
    assert_eq!(past.body.requests, ["GET /scans", "GET /scans/*"]);

    let recipe = &explained.recipe;
    assert_eq!(recipe.arrangement, Arrangement::Strips);
    assert_eq!(recipe.order, KEYS);
    assert_eq!(recipe.lead, "uploading-a-video");
    assert_eq!(
        recipe.home["src/api.ts#createScan"],
        "keeping-scans-on-the-server"
    );
    assert_eq!(
        recipe.show,
        ["src/client.ts#postJson", "src/client.ts#getJson"]
    );

    assert_eq!(project.outcomes(), ["stored"]);
    assert_eq!(store.explain_tokens_used().unwrap(), 0);
}

#[test]
fn the_answer_is_found_however_the_agent_wraps_it() {
    let project = Project::new("webapp", "wrapped");
    let mut store = project.store();
    for name in ["chatter.txt", "fence.txt", "claude-code.json", "amp.jsonl"] {
        let report = apply_features(&mut store, &answer(name), "Amp")
            .unwrap_or_else(|error| panic!("{name}: {error}"));
        assert_eq!(report.stored, KEYS, "{name}");
        assert!(report.dropped.is_empty(), "{name}: {:#?}", report.dropped);
    }
}

#[test]
fn wrong_ids_are_dropped_with_a_reason_and_the_rest_is_stored() {
    let project = Project::new("webapp", "wrong");
    let mut store = project.store();
    let report = apply_features(&mut store, &answer("wrong-ids.json"), "Codex").unwrap();
    assert_eq!(report.stored, KEYS);
    assert_eq!(report.unknown_references, 3);
    let dropped: Vec<&str> = report.dropped.iter().map(|d| d.what.as_str()).collect();
    assert_eq!(
        dropped,
        ["src/api.ts#deleteScan", "DELETE /scans/*", "save"]
    );
    for item in &report.dropped {
        assert!(item.reason.starts_with("in feature \""), "{item:?}");
    }
    let features = store.features().unwrap();
    assert!(!features[0]
        .body
        .functions
        .iter()
        .any(|id| id.contains("deleteScan")));
}

#[test]
fn answers_that_cannot_be_trusted_are_refused_and_nothing_is_stored() {
    let project = Project::new("webapp", "refused");
    let mut store = project.store();
    let cases = [
        ("mostly-wrong.json", "not in this project"),
        ("not-json.txt", "no JSON object"),
        ("none-left.json", "no feature is left"),
        ("cut-off.txt", "cut off"),
    ];
    for (name, reason) in cases {
        let error = apply_features(&mut store, &answer(name), "Claude Code").unwrap_err();
        assert!(error.to_string().contains(reason), "{name}: {error}");
        assert!(store.explained().unwrap().is_none(), "{name}");
    }
    assert_eq!(project.outcomes(), ["refused"; 4]);

    // A refused answer leaves what was stored before as it was.
    apply_features(&mut store, &answer("good.json"), "Claude Code").unwrap();
    let before = project.rows();
    apply_features(&mut store, &answer("mostly-wrong.json"), "Claude Code").unwrap_err();
    assert_eq!(project.rows(), before);
}

#[test]
fn hostile_answers_are_cleaned_or_dropped() {
    let project = Project::new("webapp", "hostile");
    let mut store = project.store();
    let huge = "a".repeat(100_000);
    let text = json!({
        "summary": "\u{1b}[2J\u{1b}[31mScan\u{1b}[0m-videos\u{7} keeps \u{202e}videos",
        "features": [
            // The same function in two features is fine.
            {"name": "uploading a video", "about": "sends it",
             "functions": ["src/main.tsx#start", "src/client.ts#postJson", "src/api.ts#createScan",
                           "src/api.ts#uploadVideo", "src/api.ts#getScan"]},
            {"key": "../../etc", "name": "sending things", "about": "\u{1b}]0;owned\u{7}posts **data**",
             "functions": ["postJson", "postJson", 42, null, {"id": "x"}, ["src/main.tsx#start"],
                           "src/api.ts"]},
            // Words and keys that repeat an earlier one.
            {"name": "Uploading a video", "about": "again", "functions": ["src/main.tsx#start"]},
            {"name": "", "about": "no name", "functions": ["src/main.tsx#start"]},
            {"name": huge, "about": "huge", "functions": ["src/main.tsx#start"]},
            {"name": "huge sentence", "about": huge, "functions": ["src/main.tsx#start"]},
            {"name": 7, "about": "a number", "functions": ["src/main.tsx#start"]},
            {"name": "no list", "about": "functions is text", "functions": "src/main.tsx#start"},
            "a feature that is only text",
            // Not a function: a folder, a document, a line.
            {"name": "reading the readme", "about": "a document",
             "functions": ["README.md", "src/", "src/main.tsx#start:3"],
             "requests": ["POST", "POST /scans extra", "PO$T /scans", 9]},
        ],
        "recipe": {"arrangement": "building", "order": "uploading-a-video",
                   "lead": ["x"], "home": [], "show": "all", "paint": "red"}
    })
    .to_string();
    let report = apply_features(&mut store, &text, "Claude Code\u{1b}[0m").unwrap();
    // The recipe's order is broken, so und's order is used: by name.
    assert_eq!(report.stored, ["sending-things", "uploading-a-video"]);

    let explained = store.explained().unwrap().unwrap();
    assert_eq!(explained.agent, "Claude Code");
    assert_eq!(explained.summary, "scan-videos keeps videos");
    assert_eq!(explained.recipe.arrangement, Arrangement::Building);
    let sending = &explained.features[0];
    assert_eq!(sending.key, "sending-things", "an unknown key is not kept");
    assert_eq!(sending.about, "posts data");
    assert_eq!(
        sending.body.functions,
        ["src/client.ts#postJson", "src/api.ts"],
        "a file path stands for the file; the same id twice is kept once"
    );
    for text in explained
        .features
        .iter()
        .flat_map(|f| [&f.name, &f.about])
        .chain([&explained.summary, &explained.agent])
    {
        assert!(!text.chars().any(char::is_control), "{text:?}");
        assert!(text.chars().count() <= 300);
    }
    for item in &report.dropped {
        assert!(item.what.chars().count() <= 81, "{item:?}");
        assert!(!item.reason.is_empty());
    }
    let reasons: Vec<&str> = report.dropped.iter().map(|d| d.reason.as_str()).collect();
    for expected in [
        "an earlier feature has the same name",
        "its name is empty",
        "its name is too long. a name has at most 5 words and 40 characters",
        "its sentence must have 1 to 280 characters, it has 100000",
        "it has no name",
        "`functions` is not a list",
        "it is not an object",
        "none of its functions is in the project",
        "it is not a list of keys",
        "this is a document of the project, not a function, class or source file",
        "a request is written as a method and a path: POST /scans",
        "a recipe has only arrangement, order, lead, home, show and ways",
    ] {
        assert!(
            reasons.iter().any(|reason| reason.contains(expected)),
            "{expected}: {reasons:#?}"
        );
    }
    // The recipe's arrangement was fine; its broken parts gave way to
    // und's own choices.
    assert_eq!(explained.recipe.order.len(), 2);
    assert!(explained.recipe.order.contains(&explained.recipe.lead));
    assert!(explained.recipe.show.is_empty());
    assert_eq!(
        explained.recipe.home["src/client.ts#postJson"],
        explained.recipe.order[0]
    );
}

#[test]
fn an_ambiguous_bare_name_is_dropped() {
    let project = Project::new("typescript", "ambiguous");
    let mut store = project.store();
    let text = json!({
        "features": [{"name": "working out areas", "about": "areas of shapes",
                      "functions": ["area", "Circle.area", "src/lib/shapes.ts#Shape.area"]}]
    })
    .to_string();
    let report = apply_features(&mut store, &text, "Claude Code").unwrap();
    assert_eq!(report.dropped.len(), 1);
    assert!(report.dropped[0]
        .reason
        .contains("2 functions have this name"));
    let features = store.features().unwrap();
    assert_eq!(
        features[0].body.functions,
        [
            "src/lib/shapes.ts#Circle.area",
            "src/lib/shapes.ts#Shape.area"
        ]
    );
}

#[test]
fn a_feature_with_functions_only_is_stored_for_a_project_without_a_server() {
    let project = Project::new("typescript", "no-server");
    let mut store = project.store();
    let report = apply_features(&mut store, &answer("typescript.json"), "Gemini CLI").unwrap();
    assert_eq!(report.stored, ["describing-a-shape", "keeping-a-list"]);
    assert!(report.dropped.is_empty(), "{:#?}", report.dropped);
    let explained = store.explained().unwrap().unwrap();
    for feature in &explained.features {
        assert!(feature.body.requests.is_empty());
        assert!(!feature.files.is_empty());
    }
    assert_eq!(
        explained.features[1].body.functions[0],
        "src/store.ts#Store"
    );
    // No requests: the default order is by name.
    assert!(report.default_recipe);
    assert_eq!(
        explained.recipe.order,
        ["describing-a-shape", "keeping-a-list"]
    );
}

/// The canned answers for the two projects with no server: each one is
/// checked (one function and one stop that point at nothing are dropped,
/// the rest is stored), and the picture by feature lays them out as one
/// area per feature with no bridge, the same every time.
#[test]
fn canned_answers_for_projects_without_a_server_are_checked_and_laid_out_as_areas() {
    let cases = [
        (
            "typescript",
            "src/lib/shapes.ts#Square",
            "src/lib/shapes.ts#Square.area",
            [
                "printing-a-circle",
                "keeping-shapes-in-a-list",
                "working-out-an-area",
            ],
        ),
        (
            "rust",
            "src/store.rs#Store.load",
            "src/store.rs#Store.load",
            [
                "opening-and-saving-a-store",
                "describing-items",
                "testing-the-store",
            ],
        ),
    ];
    for (fixture, missing, missing_stop, keys) in cases {
        let project = Project::new(fixture, &format!("areas-{fixture}"));
        let mut store = project.store();
        let report = apply_features(
            &mut store,
            &answer(&format!("{fixture}-areas.json")),
            "Claude Code",
        )
        .unwrap();
        assert_eq!(report.stored, keys, "{fixture}: {:#?}", report.dropped);
        let dropped: Vec<&str> = report.dropped.iter().map(|d| d.what.as_str()).collect();
        assert_eq!(dropped, [missing], "{fixture}: {:#?}", report.dropped);
        assert!(!report.default_recipe, "{fixture}");
        let way = und_core::explain::apply_way(
            &mut store,
            keys[0],
            &answer(&format!("{fixture}-way.json")),
        )
        .unwrap();
        let dropped: Vec<&str> = way.dropped.iter().map(|d| d.what.as_str()).collect();
        assert_eq!(dropped.len(), 1, "{fixture}: {:#?}", way.dropped);
        // The seventh stop, at `missing_stop`, points at nothing.
        assert_eq!(dropped[0], "stop 7", "{fixture}: {missing_stop}");

        let explained = store.explained().unwrap().unwrap();
        let lead = &explained.features[0];
        assert_eq!(lead.body.way.len(), 6, "{fixture}");
        assert_eq!(lead.body.notes.len(), 1, "{fixture}");
        let index = und_core::view::GraphIndex::new(store.load_graph().unwrap());
        let scene = und_core::layout_features::build_feature_areas(&index, &explained, &|_| {
            und_core::layout_features::NAME_DEPTH
        });
        assert_eq!(scene.grounds.len(), 3, "{fixture}: one area per feature");
        assert!(scene.bridges.is_empty(), "{fixture}");
        for (g, ground) in scene.grounds.iter().enumerate() {
            assert_eq!(ground.feature, Some(g), "{fixture}");
            assert!(!ground.slabs.is_empty(), "{fixture}: area {g} has blocks");
        }
        let again = und_core::layout_features::build_feature_areas(&index, &explained, &|_| {
            und_core::layout_features::NAME_DEPTH
        });
        assert_eq!(scene, again, "{fixture}");
    }
}

#[test]
fn a_changed_file_marks_only_the_features_that_use_it() {
    let project = Project::new("webapp", "stale");
    let mut store = project.store();
    apply_features(&mut store, &answer("good.json"), "Claude Code").unwrap();
    let before = store.features().unwrap();
    assert!(before.iter().all(|f| f.stale_files.is_empty()));

    // Only "uploading a video" points at `src/main.tsx`.
    let main = project.root.join("src/main.tsx");
    let text = fs::read_to_string(&main).unwrap();
    fs::write(&main, format!("{text}\n// changed\n")).unwrap();
    project.scan();

    let after = store.features().unwrap();
    assert_eq!(after.len(), 3, "a changed file removes no feature");
    assert_eq!(after[0].key, "uploading-a-video");
    assert_eq!(after[0].stale_files, ["src/main.tsx"]);
    assert!(after[0].is_stale());
    for (old, new) in before.iter().zip(&after).skip(1) {
        assert_eq!(old, new);
    }

    // A file that is gone counts as changed too.
    fs::remove_file(project.root.join("src/client.ts")).unwrap();
    project.scan();
    let gone = store.features().unwrap();
    assert_eq!(gone[0].stale_files, ["src/client.ts", "src/main.tsx"]);
    assert_eq!(gone[1].stale_files, ["src/client.ts"]);
    assert!(gone[2].stale_files.is_empty());
}

#[test]
fn the_user_s_own_words_win_over_the_agent_s() {
    let project = Project::new("webapp", "edits");
    let mut store = project.store();
    apply_features(&mut store, &answer("good.json"), "Claude Code").unwrap();
    let conn = Connection::open(&project.db).unwrap();
    conn.execute(
        "INSERT INTO feature_edits (key, field, value) VALUES
             ('looking-at-past-scans', 'name', 'my scans'),
             ('looking-at-past-scans', 'color', 'red'),
             ('a-feature-that-is-gone', 'name', 'old')",
        [],
    )
    .unwrap();
    let features = store.features().unwrap();
    assert_eq!(features[1].name, "my scans");
    assert_eq!(features[1].edited, ["name"]);
    assert_eq!(
        features[1].about,
        "the web app asks the server for the scans it keeps and shows them"
    );
    assert_eq!(features[0].name, "uploading a video");

    // A new answer keeps the edit: it belongs to the user.
    apply_features(&mut store, &answer("good.json"), "Claude Code").unwrap();
    assert_eq!(store.features().unwrap()[1].name, "my scans");
}

#[test]
fn every_recipe_gives_a_valid_recipe() {
    let project = Project::new("webapp", "recipe");
    let mut store = project.store();
    let good: Value = serde_json::from_str(&answer("good.json")).unwrap();
    let variants = [
        (
            "wrong arrangement",
            json!({"arrangement": "spiral", "lead": "keeping-scans-on-the-server"}),
        ),
        (
            "unknown keys",
            json!({"order": ["nope", "keeping-scans-on-the-server"], "lead": "nope",
                                "home": {"src/api.ts#createScan": "nope"}, "show": ["src/nothing.ts#x"],
                                "palette": ["#ff0000"]}),
        ),
        ("missing", Value::Null),
    ];
    for (case, recipe) in variants {
        let mut answer = good.clone();
        match recipe {
            Value::Null => {
                answer.as_object_mut().unwrap().remove("recipe");
            }
            recipe => answer["recipe"] = recipe,
        }
        let report = apply_features(&mut store, &answer.to_string(), "Claude Code").unwrap();
        let recipe = store.explained().unwrap().unwrap().recipe;
        let mut order = recipe.order.clone();
        order.sort();
        let mut keys = KEYS.to_vec();
        keys.sort();
        assert_eq!(order, keys, "{case}: every feature once");
        assert!(KEYS.contains(&recipe.lead.as_str()), "{case}");
        assert_eq!(recipe.arrangement, Arrangement::Strips, "{case}");
        // `createScan` is in two features, so it always has a home.
        assert!(
            ["uploading-a-video", "keeping-scans-on-the-server"]
                .contains(&recipe.home["src/api.ts#createScan"].as_str()),
            "{case}"
        );
        let features = store.features().unwrap();
        for (place, key) in recipe.order.iter().enumerate() {
            let feature = features.iter().find(|f| &f.key == key).unwrap();
            assert_eq!(feature.place, place, "{case}");
        }
        match case {
            "wrong arrangement" => {
                assert_eq!(recipe.lead, "keeping-scans-on-the-server");
                assert_eq!(report.dropped.len(), 1);
            }
            "unknown keys" => {
                assert_eq!(recipe.order[0], "keeping-scans-on-the-server");
                assert_eq!(report.dropped.len(), 5, "{:#?}", report.dropped);
            }
            _ => {
                assert!(report.default_recipe);
                // The default: most requests first, the first one leads.
                assert_eq!(
                    recipe.order,
                    [
                        "looking-at-past-scans",
                        "uploading-a-video",
                        "keeping-scans-on-the-server"
                    ]
                );
                assert_eq!(recipe.lead, "looking-at-past-scans");
            }
        }
    }

    // A stored recipe that no longer reads is replaced when reading.
    store.set_meta("explain_recipe", "{not json").unwrap();
    let recipe = store.explained().unwrap().unwrap().recipe;
    assert_eq!(recipe.order.len(), 3);
}

#[test]
fn storing_the_same_answer_twice_gives_the_same_rows() {
    let project = Project::new("webapp", "twice");
    let mut store = project.store();
    let first = apply_features(&mut store, &answer("good.json"), "Claude Code").unwrap();
    let rows = project.rows();
    assert!(!rows.is_empty());
    let second = apply_features(&mut store, &answer("fence.txt"), "Claude Code").unwrap();
    assert_ne!(first.run, second.run, "each answer is a run of its own");
    assert_eq!(project.rows(), rows);

    // A second run that gives back a stored key keeps that feature's row,
    // even under a new name; a feature the answer no longer has goes.
    let mut renamed: Value = serde_json::from_str(&answer("good.json")).unwrap();
    renamed["features"][0]["key"] = json!("uploading-a-video");
    renamed["features"][0]["name"] = json!("sending a video");
    renamed["features"].as_array_mut().unwrap().pop();
    renamed.as_object_mut().unwrap().remove("recipe");
    let report = apply_features(&mut store, &renamed.to_string(), "Claude Code").unwrap();
    assert_eq!(
        report.stored,
        ["looking-at-past-scans", "uploading-a-video"]
    );
    let features = store.features().unwrap();
    assert_eq!(features[1].name, "sending a video");
    assert_eq!(features.len(), 2);
    let conn = Connection::open(&project.db).unwrap();
    let files: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM feature_files WHERE key = 'keeping-scans-on-the-server'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(files, 0);
}

#[test]
fn tokens_used_add_up_over_runs() {
    let project = Project::new("typescript", "tokens");
    let store = project.store();
    let first = store
        .start_explain_run("Claude Code", Some("2.1.0"), 9000)
        .unwrap();
    store
        .finish_explain_run(first, RunOutcome::Stored, Some(8200), true)
        .unwrap();
    let second = store.start_explain_run("Codex", None, 3000).unwrap();
    store
        .finish_explain_run(second, RunOutcome::Failed, Some(1200), false)
        .unwrap();
    // A run that never finished counts as stopped, with nothing used.
    store.start_explain_run("Amp", None, 100).unwrap();
    assert_eq!(store.explain_tokens_used().unwrap(), 9400);
    assert_eq!(project.outcomes(), ["stored", "failed", "stopped"]);
}

#[test]
fn a_store_made_by_the_released_version_opens_and_keeps_its_data() {
    // `graph-v0.1.0.db` was written by und 0.1.0 scanning
    // `fixtures/typescript`, before the feature tables existed.
    let work = crate::own_file::own_path("explain-old");
    let _ = fs::remove_dir_all(&work);
    fs::create_dir_all(&work).unwrap();
    let db = work.join("graph.db");
    fs::copy(
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/explain/graph-v0.1.0.db"),
        &db,
    )
    .unwrap();
    let tables = |db: &Path| -> Vec<String> {
        let conn = Connection::open(db).unwrap();
        let mut statement = conn
            .prepare("SELECT name FROM sqlite_master WHERE type = 'table' ORDER BY name")
            .unwrap();
        statement
            .query_map([], |row| row.get(0))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap()
    };
    assert!(!tables(&db).contains(&"features".to_string()));

    let store = Store::open(&db).unwrap();
    let graph = store.load_graph().unwrap();
    assert_eq!(graph.nodes.len(), 23);
    assert!(graph
        .nodes
        .iter()
        .any(|node| node.id == "src/store.ts#Store"));
    assert!(!graph.edges.is_empty());
    assert!(store
        .meta("readmes")
        .unwrap()
        .unwrap()
        .contains("TypeScript"));
    assert!(store.features().unwrap().is_empty());
    assert!(store.explained().unwrap().is_none());
    assert_eq!(store.explain_tokens_used().unwrap(), 0);
    drop(store);
    for table in [
        "explain_runs",
        "feature_edits",
        "feature_files",
        "features",
        "function_moves",
    ] {
        assert!(tables(&db).contains(&table.to_string()), "{table}");
    }
    let _ = fs::remove_dir_all(&work);
}

#[test]
fn project_story_two_tier_stages_and_ask_pins_round_trip_with_validation() {
    use und_core::explain::{
        apply_features, apply_way, ask_answers_of, ask_task, parse_and_check_ask, project_story_of,
        save_ask_answer, stored_project_story, ASK_HISTORY_LIMIT, ASK_TASK, CHANGE_TASK,
        FEATURES_TASK, LESSON_TASK, UPDATE_TASK, WAY_TASK,
    };

    // Every explain prompt explicitly enforces American English and avoids British "tick off".
    for (name, prompt) in [
        ("FEATURES_TASK", FEATURES_TASK),
        ("WAY_TASK", WAY_TASK),
        ("UPDATE_TASK", UPDATE_TASK),
        ("LESSON_TASK", LESSON_TASK),
        ("CHANGE_TASK", CHANGE_TASK),
        ("ASK_TASK", ASK_TASK),
    ] {
        assert!(
            prompt.contains("Use American English spelling"),
            "{name} must enforce American English"
        );
        let lower = prompt.to_lowercase();
        assert!(!lower.contains("tick off"), "{name} has British 'tick off'");
        assert!(
            !lower.contains("tick them off"),
            "{name} has British 'tick them off'"
        );
        assert!(
            !lower.contains("ticking off"),
            "{name} has British 'ticking off'"
        );
    }

    let project = Project::new("webapp", "story-stages-ask");
    let mut store = project.store();
    let case = |name: &str| {
        fs::read_to_string(
            PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("tests/explain")
                .join(name),
        )
        .unwrap()
    };

    // 1. Older Task A answer without `story`: `project_story_of` synthesizes one cleanly.
    let older_answer = case("good.json");
    apply_features(&mut store, &older_answer, "Claude Code").unwrap();
    assert!(stored_project_story(&store).unwrap().is_none());
    let synthesized = project_story_of(&store)
        .unwrap()
        .expect("synthesized story");
    assert!(!synthesized.what_it_is.is_empty());
    assert!(!synthesized.chapters.is_empty());
    assert!(!synthesized.pitch_30s.is_empty());

    // 2. Older Task B answer without `stages`: `effective_stages()` auto-synthesizes stages.
    let older_way = case("way-uploading-a-video.json");
    apply_way(&mut store, "uploading-a-video", &older_way).unwrap();
    let explained = store.explained().unwrap().unwrap();
    let upload = explained
        .features
        .iter()
        .find(|f| f.key == "uploading-a-video")
        .unwrap();
    assert!(upload.body.stages.is_empty());
    let auto_stages = upload.effective_stages();
    assert!(!auto_stages.is_empty());
    assert_eq!(auto_stages.first().unwrap().stop_range.0, 0);
    assert_eq!(
        auto_stages.last().unwrap().stop_range.1,
        upload.body.way.len()
    );

    // 3. Rich Task A answer WITH `story` (including hallucinated refs that must be dropped).
    let rich_answer = r#"{
        "summary": "lets you record a video scan and inspect past scans",
        "story": {
            "what_it_is": "a web app and FastAPI server that lets you upload video scans and browse past ones",
            "chapters": [
                {
                    "title": "uploading a scan",
                    "summary": "the browser creates a scan record and sends the video file to the server",
                    "features": ["uploading-a-video", "fake-feature"],
                    "files": ["src/api.ts", "backend/app/api/scans.py", "does/not/exist.ts"],
                    "visual_hint": "upload page showing the video picker"
                }
            ],
            "pitch_30s": [
                "this app records and stores video scans",
                "the React web app sends each video to a FastAPI server",
                "you can browse past scans anytime from the list"
            ]
        },
        "features": [
            {
                "key": "uploading-a-video",
                "name": "uploading a video",
                "about": "asks the server for a new scan id and streams your video up to it so it can be stored and reviewed later",
                "functions": ["src/api.ts#createScan", "src/api.ts#uploadVideo", "backend/app/api/scans.py#create_scan", "backend/app/api/scans.py#upload_video"],
                "requests": ["POST /scans", "POST /scans/*/video"]
            }
        ],
        "recipe": { "arrangement": "strips", "lead": "uploading-a-video" }
    }"#;
    let report = apply_features(&mut store, rich_answer, "Claude Code").unwrap();
    assert!(report.dropped.iter().any(|d| d.what == "fake-feature"));
    assert!(report.dropped.iter().any(|d| d.what == "does/not/exist.ts"));

    let stored_story = stored_project_story(&store)
        .unwrap()
        .expect("stored ProjectStory");
    assert_eq!(stored_story.chapters.len(), 1);
    assert_eq!(stored_story.chapters[0].features, vec!["uploading-a-video"]);
    assert_eq!(
        stored_story.chapters[0].files,
        vec!["src/api.ts", "backend/app/api/scans.py"]
    );
    assert_eq!(
        stored_story.chapters[0].visual_hint.as_deref(),
        Some("upload page showing the video picker")
    );
    assert_eq!(stored_story.pitch_30s.len(), 3);

    // 4. Rich Task B answer WITH conceptual `stages`.
    let rich_way = r#"{
        "key": "uploading-a-video",
        "stages": [
            {
                "title": "starting a new scan",
                "summary": "the web app asks the server to create an empty scan record",
                "functions": ["src/api.ts#createScan", "src/fake.ts#nope"],
                "stop_range": [0, 1]
            },
            {
                "title": "sending the video",
                "summary": "the web app posts the video bytes to that scan",
                "functions": ["src/api.ts#uploadVideo"],
                "stop_range": [1, 2]
            }
        ],
        "way": [
            { "at": "src/api.ts#createScan", "line": 6, "text": "this is where the web app asks the server for a new scan id" },
            { "at": "src/api.ts#uploadVideo", "line": 13, "text": "this is where the video file is sent to the server" }
        ],
        "notes": []
    }"#;
    let way_report = apply_way(&mut store, "uploading-a-video", rich_way).unwrap();
    assert!(way_report
        .dropped
        .iter()
        .any(|d| d.what == "src/fake.ts#nope"));
    let explained = store.explained().unwrap().unwrap();
    let upload = &explained.features[0];
    assert_eq!(upload.body.stages.len(), 2);
    assert_eq!(
        upload.body.stages[0].functions,
        vec!["src/api.ts#createScan"]
    );
    assert_eq!(upload.effective_stages(), upload.body.stages);

    // 5. Freeform Ask Q&A task, verification, and 20-item pin cap.
    let index = und_core::view::GraphIndex::new(store.load_graph().unwrap());
    let q_task = ask_task(
        &index,
        Some(&explained),
        "how does video upload reach the server?",
    )
    .unwrap();
    assert!(q_task.text.contains("src/api.ts#uploadVideo"));
    let raw_ask = r#"{
        "answer": "createScan first reserves an id, then uploadVideo sends the file to the server",
        "anchors": [
            { "feature": "uploading-a-video", "node": "src/api.ts#uploadVideo", "line": 13 },
            { "feature": "hallucinated", "node": "src/ghost.ts#boo", "line": 1 }
        ]
    }"#;
    let checked_ask = parse_and_check_ask(
        &index,
        Some(&explained),
        "how does video upload reach the server?",
        raw_ask,
    )
    .unwrap();
    assert_eq!(checked_ask.anchors.len(), 1);
    assert_eq!(
        checked_ask.anchors[0].feature.as_deref(),
        Some("uploading-a-video")
    );
    assert_eq!(
        checked_ask.anchors[0].node.as_deref(),
        Some("src/api.ts#uploadVideo")
    );

    for i in 0..(ASK_HISTORY_LIMIT + 5) {
        let mut pin = checked_ask.clone();
        pin.question = format!("question {i}");
        save_ask_answer(&store, pin).unwrap();
    }
    let saved_asks = ask_answers_of(&store).unwrap();
    assert_eq!(saved_asks.len(), ASK_HISTORY_LIMIT);
    assert_eq!(
        saved_asks[0].question,
        format!("question {}", ASK_HISTORY_LIMIT + 4)
    );
}
