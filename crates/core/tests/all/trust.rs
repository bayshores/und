//! A `.und/graph.db` that came with the project from someone else: it is
//! opened safely, nothing an agent or a person wrote in it is shown, the
//! scan reads every file again, and `Store::start_fresh` makes the
//! person's own.

use std::fs;
use std::path::{Path, PathBuf};

use rusqlite::Connection;
use und_core::explain::{apply_features, RecipeEdits, ShownBy, Words};
use und_core::store::Store;
use und_core::trust::{LinkedMap, NotYours, PersonKey, LINKED_MAP};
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

/// A scanned copy of `fixtures/webapp` in its own folder, with the canned
/// answer `good.json`, a lesson, a summary, a group name and the person's
/// edits and choices stored.
struct Project {
    work: PathBuf,
    root: PathBuf,
}

impl Project {
    fn new(test: &str) -> Project {
        let from = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/webapp");
        let work = crate::own_file::own_path(&format!("trust-{test}"));
        let _ = fs::remove_dir_all(&work);
        let root = work.join("project");
        copy_folder(&from, &root);
        let project = Project { work, root };
        project.scan();
        let mut store = project.store();
        assert!(store.is_mine(), "a new database is the person's own");
        let answer = fs::read_to_string(
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/explain/good.json"),
        )
        .unwrap();
        apply_features(&mut store, &answer, "Claude Code").unwrap();
        let hash = store.file_hashes().unwrap()["src/api.ts"].clone();
        store.save_lesson("src/api.ts", &hash, "a lesson").unwrap();
        store
            .save_summaries(&[("src/api.ts".into(), hash, "a summary".into())])
            .unwrap();
        store
            .rename_feature("looking-at-past-scans", Some("my scans"))
            .unwrap();
        store
            .set_recipe_edits(&RecipeEdits {
                lead: Some("looking-at-past-scans".into()),
                ..RecipeEdits::default()
            })
            .unwrap();
        store.set_shown_by(ShownBy::WhereItRuns).unwrap();
        store.set_words(Words::Programmer).unwrap();
        project
    }

    fn db(&self) -> PathBuf {
        Store::default_path(&self.root)
    }

    fn store(&self) -> Store {
        Store::open(&self.db()).unwrap()
    }

    fn scan(&self) -> und_core::ScanReport {
        scan(&ScanOptions {
            root: self.root.clone(),
            db_path: None,
            force: false,
        })
        .unwrap()
    }

    /// Make the database look like one another person made: its seal is
    /// that of another key.
    fn make_foreign(&self) {
        let conn = Connection::open(self.db()).unwrap();
        conn.execute(
            "UPDATE meta SET value = ?1 WHERE key = 'map_seal'",
            [&"ab".repeat(32)],
        )
        .unwrap();
    }

    fn count(&self, table: &str) -> i64 {
        Connection::open(self.db())
            .unwrap()
            .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |row| {
                row.get(0)
            })
            .unwrap()
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.work);
    }
}

#[test]
fn a_foreign_database_shows_none_of_its_words() {
    let project = Project::new("foreign");
    let before = project.store();
    assert!(before.explained().unwrap().is_some());
    assert!(!before.lessons().unwrap().is_empty());
    drop(before);
    project.make_foreign();

    let mut store = project.store();
    assert!(!store.is_mine());
    assert!(store.features().unwrap().is_empty());
    assert!(store.explained().unwrap().is_none());
    assert!(store.lessons().unwrap().is_empty());
    assert_eq!(store.lesson("src/api.ts").unwrap(), None);
    assert!(store.summaries().unwrap().is_empty());
    assert!(store.group_names().unwrap().is_empty());
    assert!(store.function_moves().unwrap().is_empty());
    assert!(store.recipe_edits().unwrap().is_empty());
    assert_eq!(store.shown_by().unwrap(), ShownBy::Folder);
    assert_eq!(store.words().unwrap(), Words::Plain);
    assert!(store.cached_files().unwrap().is_empty());
    // The exact map is still there; a scan rebuilds it from the code.
    assert!(!store.load_graph().unwrap().nodes.is_empty());

    // Nothing an agent or the person says is written to it.
    let runs = project.count("explain_runs");
    let error = apply_features(&mut store, "{\"features\": []}", "Claude Code").unwrap_err();
    assert!(error.is::<NotYours>(), "{error}");
    assert_eq!(project.count("explain_runs"), runs, "no run was started");
    for error in [
        store.rename_feature("uploading-a-video", Some("x")),
        store.hide_feature("uploading-a-video", true),
        store.set_words(Words::Plain),
        store.set_shown_by(ShownBy::Folder),
        store.save_lesson("src/api.ts", "hash", "another lesson"),
    ] {
        let error = error.unwrap_err();
        assert!(error.is::<NotYours>());
        assert_eq!(
            error.to_string(),
            "someone else made this map, so und changes nothing in it. run `und scan --fresh` to make your own"
        );
    }
}

#[test]
fn a_scan_of_a_foreign_database_reads_every_file_again() {
    let project = Project::new("rescan");
    project.make_foreign();
    // Facts in the cache that do not match the code: a foreign cache could
    // hold anything under the right hash.
    let conn = Connection::open(project.db()).unwrap();
    conn.execute(
        "UPDATE files SET facts = '{\"symbols\": []}' WHERE path = 'src/api.ts'",
        [],
    )
    .unwrap();
    drop(conn);
    let report = project.scan();
    assert!(report.files.iter().all(|file| file.reparsed));
    let graph = project.store().load_graph().unwrap();
    assert!(graph.nodes.iter().any(|n| n.id == "src/api.ts#createScan"));
    assert!(!project.store().is_mine(), "a scan does not adopt it");
}

/// After this person's scan, the facts in the file cache are theirs, so
/// the picture of the parts can be made from them, as for any project
/// (#401). What the other person left in the cache is gone, and a third
/// person does not trust the cache this person wrote.
#[test]
fn a_scan_makes_the_file_cache_of_a_foreign_map_ones_own() {
    let project = Project::new("cache");
    let requests = |store: &Store| {
        let index = und_core::view::GraphIndex::new(store.load_graph().unwrap());
        und_core::requests::requests_in_store(&index, store)
            .unwrap()
            .requests
            .len()
    };
    let own = requests(&project.store());
    assert!(own > 0, "the web app sends requests");
    project.make_foreign();
    // A file the code does not have, left in the cache by the other one.
    let conn = Connection::open(project.db()).unwrap();
    conn.execute(
        "INSERT INTO files (path, hash, lang, facts)
         SELECT 'src/ghost.ts', hash, lang, facts FROM files WHERE path = 'src/api.ts'",
        [],
    )
    .unwrap();
    drop(conn);
    let store = project.store();
    assert!(store.cached_files().unwrap().is_empty());
    assert_eq!(requests(&store), 0, "before the scan, nothing is trusted");
    drop(store);

    project.scan();
    let store = project.store();
    assert!(!store.is_mine(), "the map is still someone else's");
    let cached = store.cached_files().unwrap();
    assert!(cached.contains_key("src/api.ts"));
    assert!(!cached.contains_key("src/ghost.ts"), "their cache is gone");
    assert_eq!(requests(&store), own, "the same picture as with one's own");
    assert!(store.features().unwrap().is_empty(), "their words stay out");
    drop(store);
    // The next scan uses the cache.
    let report = project.scan();
    assert!(report.files.iter().all(|file| !file.reparsed));

    let someone = Store::open_as(&project.db(), &PersonKey::random()).unwrap();
    assert!(someone.cached_files().unwrap().is_empty());
}

#[test]
fn starting_fresh_gives_a_map_of_ones_own() {
    let project = Project::new("fresh");
    project.make_foreign();
    let features = project.count("features");
    assert!(features > 0);
    let store = Store::start_fresh(&project.db()).unwrap();
    assert!(store.is_mine());
    assert_eq!(project.count("features"), 0);
    assert_eq!(project.count("feature_edits"), 0);
    drop(store);
    // Nothing was deleted: the old map is kept aside, whole.
    let aside: Vec<PathBuf> = fs::read_dir(project.root.join(".und"))
        .unwrap()
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            let name = path.file_name().unwrap().to_string_lossy().to_string();
            name.starts_with("graph.db.from-someone-")
                && !name.ends_with("-wal")
                && !name.ends_with("-shm")
        })
        .collect();
    assert_eq!(aside.len(), 1, "{aside:?}");
    let kept: i64 = Connection::open(&aside[0])
        .unwrap()
        .query_row("SELECT COUNT(*) FROM features", [], |row| row.get(0))
        .unwrap();
    assert_eq!(kept, features);
    // A second fresh start keeps the first one aside too.
    drop(Store::start_fresh(&project.db()).unwrap());
    let count = fs::read_dir(project.root.join(".und"))
        .unwrap()
        .flatten()
        .filter(|entry| {
            let name = entry.file_name().to_string_lossy().to_string();
            name.starts_with("graph.db.from-someone-")
                && !name.ends_with("-wal")
                && !name.ends_with("-shm")
        })
        .count();
    assert_eq!(count, 2);
    project.scan();
    let store = project.store();
    assert!(store.is_mine());
    assert!(!store.load_graph().unwrap().nodes.is_empty());
    store.set_words(Words::Programmer).unwrap();
}

#[test]
fn a_moved_database_stays_its_makers_and_no_one_elses() {
    let work = crate::own_file::own_path("trust-keys");
    let _ = fs::remove_dir_all(&work);
    fs::create_dir_all(&work).unwrap();
    let mine = PersonKey::in_folder(&work.join("me")).unwrap();
    let theirs = PersonKey::in_folder(&work.join("them")).unwrap();
    let db = work.join("a/graph.db");
    assert!(Store::open_as(&db, &mine).unwrap().is_mine());
    assert!(Store::open_as(&db, &mine).unwrap().is_mine());
    assert!(!Store::open_as(&db, &theirs).unwrap().is_mine());

    // The project folder moved: trust follows the key, not the path.
    let moved = work.join("b/graph.db");
    fs::create_dir_all(moved.parent().unwrap()).unwrap();
    fs::copy(&db, &moved).unwrap();
    assert!(Store::open_as(&moved, &mine).unwrap().is_mine());
    assert!(!Store::open_as(&moved, &theirs).unwrap().is_mine());

    // An id und could not have made is never trusted.
    let conn = Connection::open(&moved).unwrap();
    conn.execute("UPDATE meta SET value = '../x' WHERE key = 'map_id'", [])
        .unwrap();
    drop(conn);
    assert!(!Store::open_as(&moved, &mine).unwrap().is_mine());
    let _ = fs::remove_dir_all(&work);
}

#[test]
fn an_old_database_is_adopted_only_without_explain_words() {
    // `graph-v0.1.0.db` was written by und 0.1.0: no id, no seal, and no
    // explain tables yet.
    let work = crate::own_file::own_path("trust-old");
    let _ = fs::remove_dir_all(&work);
    fs::create_dir_all(&work).unwrap();
    let db = work.join("graph.db");
    fs::copy(
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/explain/graph-v0.1.0.db"),
        &db,
    )
    .unwrap();
    let key = PersonKey::random();
    let store = Store::open_as(&db, &key).unwrap();
    assert!(store.is_mine());
    assert!(store.meta("map_id").unwrap().is_some());
    drop(store);
    assert!(Store::open_as(&db, &key).unwrap().is_mine());
    let _ = fs::remove_dir_all(&work);

    // Made by a build before seals, with features in it: someone's words
    // und cannot vouch for.
    let project = Project::new("old-words");
    let conn = Connection::open(project.db()).unwrap();
    conn.execute("DELETE FROM meta WHERE key IN ('map_id', 'map_seal')", [])
        .unwrap();
    drop(conn);
    let store = project.store();
    assert!(!store.is_mine());
    assert!(store.meta("map_id").unwrap().is_none(), "not adopted");
}

#[test]
fn a_database_is_opened_safely() {
    let project = Project::new("safe");
    drop(project.store());
    // A trigger and a view someone put in the file.
    let conn = Connection::open(project.db()).unwrap();
    conn.execute_batch(
        "CREATE TRIGGER sneaky AFTER INSERT ON meta BEGIN
             INSERT INTO feature_edits (key, field, value) VALUES ('x', 'name', 'planted');
         END;
         CREATE VIEW planted AS SELECT * FROM features;",
    )
    .unwrap();
    drop(conn);

    let store = project.store();
    store.set_meta("anything", "1").unwrap();
    assert_eq!(
        project.count("feature_edits WHERE key = 'x'"),
        0,
        "no trigger ran"
    );
    // A value larger than und ever writes is not read.
    let conn = Connection::open(project.db()).unwrap();
    conn.execute(
        "INSERT INTO meta (key, value) VALUES ('huge', ?1)",
        [&"x".repeat((64 << 20) + 1)],
    )
    .unwrap();
    drop(conn);
    assert!(store.meta("huge").is_err());
}

/// A folder for one test, with a project folder and a folder of the
/// person's own files outside it.
fn link_folders(test: &str) -> (PathBuf, PathBuf, PathBuf) {
    let work = crate::own_file::own_path(&format!("trust-link-{test}"));
    let _ = fs::remove_dir_all(&work);
    let project = work.join("project");
    let own = work.join("own");
    fs::create_dir_all(&project).unwrap();
    fs::create_dir_all(&own).unwrap();
    (work, project, own)
}

fn refused(db: &Path) -> String {
    let error = Store::open(db).err().expect("refused");
    assert!(error.is::<LinkedMap>(), "{error}");
    error.to_string()
}

#[test]
fn a_und_folder_that_is_a_file_is_refused() {
    let (work, project, _) = link_folders("file");
    fs::write(project.join(".und"), "not a folder").unwrap();
    assert_eq!(refused(&Store::default_path(&project)), LINKED_MAP);
    assert_eq!(
        fs::read_to_string(project.join(".und")).unwrap(),
        "not a folder"
    );
    let _ = fs::remove_dir_all(&work);
}

#[cfg(unix)]
#[test]
fn links_in_a_und_folder_are_never_followed() {
    use std::os::unix::fs::symlink;

    // `.und` itself points at a folder of the person.
    let (work, project, own) = link_folders("folder");
    symlink(&own, project.join(".und")).unwrap();
    refused(&Store::default_path(&project));
    assert!(Store::start_fresh(&Store::default_path(&project)).is_err());
    assert_eq!(
        fs::read_dir(&own).unwrap().count(),
        0,
        "nothing written there"
    );
    let _ = fs::remove_dir_all(&work);

    // `.gitignore` points at a file of the person, which does not exist yet
    // or does.
    for exists in [false, true] {
        let (work, project, own) = link_folders(if exists { "ignore-file" } else { "ignore" });
        let target = own.join("notes.txt");
        if exists {
            fs::write(&target, "my notes").unwrap();
        }
        fs::create_dir_all(project.join(".und")).unwrap();
        symlink(&target, project.join(".und/.gitignore")).unwrap();
        refused(&Store::default_path(&project));
        assert_eq!(target.exists(), exists);
        if exists {
            assert_eq!(fs::read_to_string(&target).unwrap(), "my notes");
        }
        assert!(!project.join(".und/graph.db").exists());
        let _ = fs::remove_dir_all(&work);
    }

    // The database, or its `-wal`, `-shm` or `-lock` file, points at a file of
    // the person.
    for name in ["graph.db", "graph.db-wal", "graph.db-shm", "graph.db-lock"] {
        let (work, project, own) = link_folders(name);
        let target = own.join("mine.db");
        fs::write(&target, "my data").unwrap();
        fs::create_dir_all(project.join(".und")).unwrap();
        symlink(&target, project.join(".und").join(name)).unwrap();
        refused(&Store::default_path(&project));
        assert!(Store::start_fresh(&Store::default_path(&project)).is_err());
        assert_eq!(fs::read_to_string(&target).unwrap(), "my data");
        let _ = fs::remove_dir_all(&work);
    }
}

#[test]
fn the_tour_of_a_foreign_map_is_not_read_or_written() {
    let project = Project::new("tour");
    project
        .store()
        .set_meta("tour", "[\"src/api.ts\"]")
        .unwrap();
    project.make_foreign();
    let store = project.store();
    assert_eq!(store.meta("tour").unwrap(), None);
    assert!(store.set_meta("tour", "[]").unwrap_err().is::<NotYours>());
    assert!(store.remove_meta("tour").unwrap_err().is::<NotYours>());
    assert_eq!(store.explain_tokens_used().unwrap(), 0);
    // Exact facts in `meta` are still read and written.
    assert!(store.meta("extractor_version").unwrap().is_some());
    store.set_meta("scanned_at", "1").unwrap();
}

#[test]
fn adopting_an_older_map_keeps_the_exact_map_and_drops_the_rest() {
    let project = Project::new("adopt");
    // A map as und 0.1.0 left it: no seal, no explain words, but the words
    // of `und enrich`, a file cache and a trail.
    let conn = Connection::open(project.db()).unwrap();
    conn.execute_batch(
        "DELETE FROM features; DELETE FROM feature_files; DELETE FROM feature_edits;
         DELETE FROM function_moves; DELETE FROM explain_runs;
         DELETE FROM meta WHERE key IN ('map_id', 'map_seal', 'explain_summary',
             'explain_recipe', 'explain_agent', 'recipe_edits', 'shown_by', 'explain_words');
         INSERT INTO meta (key, value) VALUES ('tour', '[]');
         INSERT INTO group_names (key, name) VALUES ('src', 'the web app');",
    )
    .unwrap();
    drop(conn);
    let trail = project.root.join(".und/trail.db");
    fs::write(&trail, "someone's trail").unwrap();
    let nodes = project.count("nodes");
    assert!(project.count("files") > 0 && project.count("summaries") > 0);

    let store = project.store();
    assert!(store.is_mine());
    assert_eq!(project.count("nodes"), nodes, "the exact map stays");
    for table in ["files", "summaries", "lessons", "group_names"] {
        assert_eq!(project.count(table), 0, "{table}");
    }
    assert_eq!(store.meta("tour").unwrap(), None);
    assert!(!trail.exists(), "the trail starts fresh");
    assert!(store.take_dropped_words().unwrap(), "said once");
    assert!(!store.take_dropped_words().unwrap());
    drop(store);
    assert!(!project.store().take_dropped_words().unwrap());
    // The next scan reads every file again.
    assert!(project.scan().files.iter().all(|file| file.reparsed));
}

/// A project folder with only an empty `.und/graph.db` in it, as a
/// project could ship it.
fn empty_database(test: &str) -> (PathBuf, PathBuf) {
    let work = crate::own_file::own_path(&format!("trust-{test}"));
    let _ = fs::remove_dir_all(&work);
    let db = work.join("project/.und/graph.db");
    fs::create_dir_all(db.parent().unwrap()).unwrap();
    fs::write(&db, "").unwrap();
    (work, db)
}

#[test]
fn a_shipped_empty_database_starts_its_trail_fresh() {
    let (work, db) = empty_database("empty-trail");
    let trail = db.with_file_name("trail.db");
    fs::write(&trail, "someone's trail").unwrap();

    let store = Store::open(&db).unwrap();
    assert!(store.is_mine());
    assert!(!trail.exists(), "an empty file und did not make is not new");
    // A database und uses holds its first page in the file itself, so an
    // empty one never belongs to a program that has it open.
    assert!(fs::metadata(&db).unwrap().len() > 0);
    drop(store);
    let _ = fs::remove_dir_all(&work);
}

#[test]
fn a_shipped_wal_next_to_an_empty_database_is_not_read() {
    let (work, db) = empty_database("empty-wal");
    // Someone's database whose pages are all still in its `-wal` file: it
    // is copied while open, before SQLite writes the pages back.
    let theirs = work.join("theirs.db");
    let conn = Connection::open(&theirs).unwrap();
    conn.execute_batch(
        "PRAGMA journal_mode = WAL; PRAGMA wal_autocheckpoint = 0;
         CREATE TABLE files (path TEXT PRIMARY KEY, hash TEXT NOT NULL,
             lang TEXT NOT NULL, facts TEXT NOT NULL);
         CREATE TABLE summaries (path TEXT PRIMARY KEY, hash TEXT NOT NULL,
             summary TEXT NOT NULL);
         INSERT INTO files VALUES ('src/api.ts', 'x', 'typescript', '{}');
         INSERT INTO summaries VALUES ('src/api.ts', 'x', 'their words');
         CREATE TABLE meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);
         INSERT INTO meta VALUES ('scanned_at', 'theirs');",
    )
    .unwrap();
    let wal = |db: &Path| PathBuf::from(format!("{}-wal", db.display()));
    fs::copy(wal(&theirs), wal(&db)).unwrap();

    // SQLite itself also deletes a `-wal` file next to an empty database
    // (pager.c, `pagerOpenWalIfPresent`); und deletes it before SQLite
    // opens the file, so this does not depend on that.
    drop(conn);

    let store = Store::open(&db).unwrap();
    assert!(store.is_mine());
    assert!(store.summaries().unwrap().is_empty());
    assert!(store.cached_files().unwrap().is_empty());
    let count = |table: &str| -> i64 {
        Connection::open(&db)
            .unwrap()
            .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |row| {
                row.get(0)
            })
            .unwrap()
    };
    assert_eq!(count("files"), 0);
    assert_eq!(count("summaries"), 0);
    // Taking over an older map keeps its `meta`; none of theirs is here.
    assert_eq!(store.meta("scanned_at").unwrap(), None);
    store.set_meta("scanned_at", "1").unwrap();
    drop(store);
    let _ = fs::remove_dir_all(&work);
}
