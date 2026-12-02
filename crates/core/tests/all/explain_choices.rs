//! The person's choices for a project's picture: its look (the recipe
//! fields they set), which picture the map shows first, and the words the
//! agent writes in. They win over every answer of the agent.
//!
//! Run with `UPDATE_SNAPSHOTS=1` to write the snapshots of task A and task
//! B in a programmer's words again after a deliberate change to their text.

use std::fs;
use std::path::{Path, PathBuf};

use serde_json::Value;
use und_core::explain::{
    apply_features, features_task, way_task, Arrangement, RecipeEdits, ShownBy, Ways, Words,
};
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

/// A scanned copy of `fixtures/webapp` in its own folder.
struct Project {
    work: PathBuf,
    root: PathBuf,
}

impl Project {
    fn new(test: &str) -> Project {
        let from = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/webapp");
        let work = std::env::temp_dir().join(format!("und-choices-{test}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&work);
        let root = work.join("project");
        copy_folder(&from, &root);
        scan(&ScanOptions {
            root: root.clone(),
            db_path: None,
            force: false,
        })
        .unwrap();
        Project { work, root }
    }

    fn store(&self) -> Store {
        Store::open(&Store::default_path(&self.root)).unwrap()
    }

    fn answer(&self, text: &str) {
        apply_features(&mut self.store(), text, "Claude Code").unwrap();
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

#[test]
fn person_look_wins_over_a_new_answer() {
    let project = Project::new("look");
    project.answer(&good());
    let store = project.store();
    let edits = RecipeEdits {
        arrangement: Some(Arrangement::Islands),
        ..RecipeEdits::default()
    };
    store.set_recipe_edits(&edits).unwrap();

    // The new answer's recipe says strips.
    project.answer(&good());
    assert_eq!(
        store.recipe_edits().unwrap(),
        edits,
        "an answer never writes it"
    );
    let explained = store.explained().unwrap().unwrap();
    assert_eq!(explained.recipe.arrangement, Arrangement::Islands);
    assert_eq!(explained.recipe_edited, ["arrangement"]);
    // The other fields stay the agent's.
    assert_eq!(explained.recipe.order, [UPLOAD, PAST, KEEP]);
    assert_eq!(
        explained.recipe.home["src/api.ts#createScan"],
        "keeping-scans-on-the-server"
    );

    // Nothing chosen: all the agent's again.
    store.set_recipe_edits(&RecipeEdits::default()).unwrap();
    let explained = store.explained().unwrap().unwrap();
    assert_eq!(explained.recipe.arrangement, Arrangement::Strips);
    assert!(explained.recipe_edited.is_empty());
    assert_eq!(store.meta("recipe_edits").unwrap(), None);
}

#[test]
fn person_order_is_completed() {
    let project = Project::new("order");
    project.answer(&good_without_keeping());
    let store = project.store();
    store
        .set_recipe_edits(&RecipeEdits {
            order: Some(vec![PAST.into(), "gone".into(), PAST.into(), UPLOAD.into()]),
            ways: Some(Ways::Lines),
            ..RecipeEdits::default()
        })
        .unwrap();
    let explained = store.explained().unwrap().unwrap();
    assert_eq!(explained.recipe.order, [PAST, UPLOAD]);
    assert_eq!(
        explained.recipe.lead, UPLOAD,
        "the lead is still the agent's"
    );
    assert_eq!(explained.recipe_edited, ["order", "ways"]);

    // A feature added later joins at the end, once.
    project.answer(&good());
    let explained = store.explained().unwrap().unwrap();
    assert_eq!(explained.recipe.order, [PAST, UPLOAD, KEEP]);

    // A hidden feature leaves the person's order too.
    store.hide_feature(UPLOAD, true).unwrap();
    let explained = store.explained().unwrap().unwrap();
    assert_eq!(explained.recipe.order, [PAST, KEEP]);
    assert_eq!(explained.recipe.lead, PAST);
    assert_eq!(store.recipe_edits().unwrap().ways, Some(Ways::Lines));
    assert_eq!(explained.recipe.ways, Ways::Lines);
}

#[test]
fn a_lead_that_is_gone_falls_back() {
    let project = Project::new("lead");
    project.answer(&good());
    let store = project.store();
    store
        .set_recipe_edits(&RecipeEdits {
            lead: Some(KEEP.into()),
            ..RecipeEdits::default()
        })
        .unwrap();
    let explained = store.explained().unwrap().unwrap();
    assert_eq!(explained.recipe.lead, KEEP);
    assert_eq!(explained.recipe_edited, ["lead"]);

    // The feature is gone: the first in the order leads, and the lead is
    // not the person's while it lasts.
    project.answer(&good_without_keeping());
    let explained = store.explained().unwrap().unwrap();
    assert_eq!(explained.recipe.lead, UPLOAD);
    assert!(explained.recipe_edited.is_empty());

    // It comes back: the person's lead again.
    project.answer(&good());
    assert_eq!(store.explained().unwrap().unwrap().recipe.lead, KEEP);

    // Hidden counts as gone.
    store.hide_feature(KEEP, true).unwrap();
    assert_eq!(store.explained().unwrap().unwrap().recipe.lead, UPLOAD);
}

#[test]
fn shown_by_and_words_round_trip_with_defaults() {
    let project = Project::new("defaults");
    let store = project.store();
    // Nothing stored: no picture by feature to show first.
    assert_eq!(store.shown_by().unwrap(), ShownBy::Folder);
    assert_eq!(store.words().unwrap(), Words::Plain);
    assert!(store.recipe_edits().unwrap().is_empty());
    project.answer(&good());
    assert_eq!(store.shown_by().unwrap(), ShownBy::WhatItDoes);

    for shown_by in [ShownBy::WhereItRuns, ShownBy::Folder, ShownBy::WhatItDoes] {
        store.set_shown_by(shown_by).unwrap();
        assert_eq!(store.shown_by().unwrap(), shown_by);
    }
    store.set_words(Words::Programmer).unwrap();
    assert_eq!(store.words().unwrap(), Words::Programmer);
    store.set_words(Words::Plain).unwrap();
    assert_eq!(store.words().unwrap(), Words::Plain);
    assert_eq!(
        store.meta("shown_by").unwrap().as_deref(),
        Some("what-it-does")
    );

    // Changing the words does not touch stored features.
    let before = store.features().unwrap();
    store.set_words(Words::Programmer).unwrap();
    assert_eq!(store.features().unwrap(), before);

    assert_eq!(
        ShownBy::offered(false),
        [ShownBy::WhatItDoes, ShownBy::Folder]
    );
    assert_eq!(
        ShownBy::offered(true),
        [ShownBy::WhatItDoes, ShownBy::WhereItRuns, ShownBy::Folder]
    );
}

#[test]
fn values_und_does_not_know_count_as_not_chosen() {
    // A `.und` folder can come with a project someone else made.
    let project = Project::new("foreign");
    project.answer(&good());
    let store = project.store();
    store.set_meta("shown_by", "everything").unwrap();
    store.set_meta("explain_words", "Programmer").unwrap();
    store
        .set_meta(
            "recipe_edits",
            r#"{"arrangement": "pyramid", "order": ["looking-at-past-scans\u001b[2J", 7, null],
                "lead": {"key": "x"}, "ways": "yes", "colors": ["red"]}"#,
        )
        .unwrap();
    assert_eq!(store.shown_by().unwrap(), ShownBy::WhatItDoes);
    assert_eq!(store.words().unwrap(), Words::Plain);
    let edits = store.recipe_edits().unwrap();
    assert_eq!(
        edits,
        RecipeEdits {
            order: Some(vec![PAST.to_string()]),
            ..RecipeEdits::default()
        }
    );
    let explained = store.explained().unwrap().unwrap();
    assert_eq!(explained.recipe.arrangement, Arrangement::Strips);
    assert_eq!(explained.recipe.order, [PAST, UPLOAD, KEEP]);

    // Not JSON at all.
    store.set_meta("recipe_edits", "{not json").unwrap();
    assert!(store.recipe_edits().unwrap().is_empty());
    assert_eq!(
        store.explained().unwrap().unwrap().recipe.order,
        [UPLOAD, PAST, KEEP]
    );
}

fn matches_snapshot(text: &str, name: &str) {
    let snapshot = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/explain")
        .join(name);
    if std::env::var_os("UPDATE_SNAPSHOTS").is_some() {
        fs::write(&snapshot, text).unwrap();
    }
    let expected = fs::read_to_string(&snapshot).unwrap().replace("\r\n", "\n");
    assert_eq!(
        text, expected,
        "{name} changed; check the text and run with UPDATE_SNAPSHOTS=1"
    );
}

#[test]
fn tasks_in_a_programmer_s_words_match_their_snapshots() {
    let project = Project::new("words");
    project.answer(&good());
    let store = project.store();
    store.set_words(Words::Programmer).unwrap();
    let index = GraphIndex::new(store.load_graph().unwrap());
    let requests = requests_in_store(&index, &store).unwrap();

    let task_a = features_task(&index, &requests, &store).unwrap();
    assert!(task_a.text.contains(
        "- about: one sentence of at most 160 characters for a programmer who is new to this project: name the patterns and libraries it uses, no file names.\n"
    ));
    assert!(!task_a.text.contains("for someone new to programming"));
    matches_snapshot(&task_a.text, "features-task-webapp-programmer.txt");

    let task_b = way_task(&index, &store, &project.root, UPLOAD).unwrap();
    assert!(task_b.text.contains(
        "At most 240 characters, for a programmer who is new to this project: name the patterns and libraries it uses, no file names.\n"
    ));
    assert!(!task_b.text.contains("for someone new to programming"));
    matches_snapshot(&task_b.text, "way-task-webapp-programmer.txt");

    // Back to plain words: task B says it as before.
    store.set_words(Words::Plain).unwrap();
    let plain = way_task(&index, &store, &project.root, UPLOAD).unwrap();
    assert!(plain
        .text
        .contains("At most 240 characters, for someone new to programming, no jargon.\n"));
}
