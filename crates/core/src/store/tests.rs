use crate::model::{Confidence, Edge, EdgeKind, Graph, Node, NodeKind};

use super::*;

/// A text longer than any id finds nothing, instead of SQLite's error
/// about a pattern that is too complex.
#[test]
fn a_text_longer_than_any_id_finds_nothing() {
    let db = std::env::temp_dir().join(format!("und-long-lookup-{}.db", std::process::id()));
    let _ = std::fs::remove_file(&db);
    let store = Store::open(&db).unwrap();
    assert!(store.find_nodes(&"a".repeat(100_000)).unwrap().is_empty());
    assert!(store
        .find_nodes(&"a".repeat(Store::LOOKUP_LIMIT))
        .unwrap()
        .is_empty());
    drop(store);
    for suffix in ["", "-wal", "-shm"] {
        let _ = std::fs::remove_file(format!("{}{suffix}", db.display()));
    }
}

/// A map from before `screens.label` that cannot be written (here a
/// connection that may only read) is read without the column.
#[test]
fn screens_without_the_label_are_read_when_it_cannot_be_added() {
    let db = std::env::temp_dir().join(format!("und-store-label-{}.db", std::process::id()));
    let _ = std::fs::remove_file(&db);
    let writer = Connection::open(&db).unwrap();
    writer
        .execute_batch(
            "CREATE TABLE screens (
                 id INTEGER PRIMARY KEY AUTOINCREMENT, image_hash TEXT NOT NULL,
                 function TEXT NOT NULL, file TEXT NOT NULL, file_hash TEXT NOT NULL,
                 source TEXT NOT NULL, added_at INTEGER NOT NULL);
             INSERT INTO screens (image_hash, function, file, file_hash, source, added_at)
             VALUES ('ab', 'src/a.ts#f', 'src/a.ts', 'cd', 'agent', 1);",
        )
        .unwrap();
    drop(writer);
    let reader =
        Connection::open_with_flags(&db, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
    let mut store = Store {
        conn: reader,
        path: db.clone(),
        mine: true,
        home_from: None,
        key: PersonKey::random(),
        unbound: false,
        files_mine: true,
        files_seal: None,
        screens_schema: ScreensSchema::V2Visuals,
        wal: false,
        in_cache: false,
    };
    store.screens_schema = store.upgrade_screens_schema().unwrap();
    assert_eq!(store.screens_schema, ScreensSchema::LegacyV0);
    let rows = store.screen_rows().unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].label, None);
    assert_eq!(rows[0].function, "src/a.ts#f");
    assert_eq!(rows[0].kind, crate::screens::ArtifactKind::UiScreen);
    drop(store);
    let _ = std::fs::remove_file(&db);
}

/// A writable v1 `screens` table (with `label`, before unified visual
/// artifact columns) upgrades seamlessly on open and preserves existing rows.
#[test]
fn v1_screens_table_upgrades_to_unified_visual_columns_cleanly() {
    let db = fresh_db("upgrade-screens-v2");
    let key = PersonKey::random();
    // First create a genuine owned/sealed database, then replace `screens`
    // with the older v1 8-column schema and one legacy row.
    drop(Store::open_as(&db, &key).unwrap());
    let conn = Connection::open(&db).unwrap();
    conn.execute_batch(
        "DROP TABLE screens;
         CREATE TABLE screens (
             id INTEGER PRIMARY KEY AUTOINCREMENT, image_hash TEXT NOT NULL,
             function TEXT NOT NULL, file TEXT NOT NULL, file_hash TEXT NOT NULL,
             source TEXT NOT NULL, label TEXT, added_at INTEGER NOT NULL);
         INSERT INTO screens (image_hash, function, file, file_hash, source, label, added_at)
         VALUES ('ab', 'src/a.ts#f', 'src/a.ts', 'cd', 'person', NULL, 42);",
    )
    .unwrap();
    drop(conn);

    let store = Store::open_as(&db, &key).unwrap();
    assert!(store.is_mine());
    assert_eq!(store.screens_schema, ScreensSchema::V2Visuals);
    let rows = store.screen_rows().unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].kind, crate::screens::ArtifactKind::UiScreen);
    assert_eq!(rows[0].caption, None);
    assert_eq!(rows[0].function, "src/a.ts#f");
    drop(store);
    remove_db(&db);
}

/// A rename that fails part way moves nothing: the map, its `-wal`
/// and its `-shm` stay together where they were (#465).
#[test]
fn a_map_is_moved_aside_whole_or_not_at_all() {
    let dir = std::env::temp_dir().join(format!("und-aside-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let db = dir.join("graph.db");
    for (suffix, text) in [("", "map"), ("-wal", "wal"), ("-shm", "shm")] {
        std::fs::write(dir.join(format!("graph.db{suffix}")), text).unwrap();
    }
    let names = || {
        let mut names: Vec<String> = std::fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .map(|entry| entry.file_name().to_string_lossy().to_string())
            .collect();
        names.sort();
        names
    };
    // The `-shm` cannot move: the two before it come back.
    let fail_shm = |from: &Path, to: &Path| {
        if from.to_string_lossy().ends_with("-shm") {
            Err(std::io::Error::other("held open"))
        } else {
            std::fs::rename(from, to)
        }
    };
    assert!(move_aside_with(&db, &fail_shm).is_err());
    assert_eq!(names(), ["graph.db", "graph.db-shm", "graph.db-wal"]);
    assert_eq!(
        std::fs::read_to_string(dir.join("graph.db-wal")).unwrap(),
        "wal"
    );
    // The map itself cannot move (Windows, while it is open): nothing moved.
    let fail_map = |from: &Path, to: &Path| {
        if from == db.as_path() {
            Err(std::io::Error::other("held open"))
        } else {
            std::fs::rename(from, to)
        }
    };
    assert!(move_aside_with(&db, &fail_map).is_err());
    assert_eq!(names(), ["graph.db", "graph.db-shm", "graph.db-wal"]);
    // When all can move, all three move together.
    let aside = move_aside(&db).unwrap().unwrap();
    let name = aside.file_name().unwrap().to_string_lossy().to_string();
    assert_eq!(
        names(),
        [name.clone(), format!("{name}-shm"), format!("{name}-wal")]
    );
    assert_eq!(
        std::fs::read_to_string(format!("{}-wal", aside.display())).unwrap(),
        "wal"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn every_connection_waits_for_the_busy_timeout_of_the_store() {
    let db = std::env::temp_dir().join(format!("und-store-busy-{}.db", std::process::id()));
    for suffix in ["", "-wal", "-shm"] {
        let _ = std::fs::remove_file(format!("{}{suffix}", db.display()));
    }
    let store = Store::open(&db).unwrap();
    let waits: i64 = store
        .conn
        .query_row("PRAGMA busy_timeout", [], |row| row.get(0))
        .unwrap();
    assert_eq!(waits, BUSY_TIMEOUT.as_millis() as i64);
    for suffix in ["", "-wal", "-shm"] {
        let _ = std::fs::remove_file(format!("{}{suffix}", db.display()));
    }
}

use std::cell::Cell;

use crate::und_folder::{disk_wait, NO_WAL};

thread_local! {
    /// The disk wait `write_scan` ran with, on this thread.
    static SEEN: Cell<Option<DiskWait>> = const { Cell::new(None) };
    /// How the next `write_scan` on this thread ends: 0 as it should,
    /// 1 with an error, 2 with a panic.
    static SCAN_ENDS: Cell<u8> = const { Cell::new(0) };
}

/// Called at the start of `write_scan`.
pub(super) fn in_write_scan(conn: &Connection) -> Result<()> {
    SEEN.set(Some(disk_wait(conn)?));
    match SCAN_ENDS.replace(0) {
        1 => bail!("a scan that fails"),
        2 => panic!("a scan that panics"),
        _ => Ok(()),
    }
}

fn fresh_db(name: &str) -> PathBuf {
    let db = std::env::temp_dir().join(format!("und-store-{name}-{}.db", std::process::id()));
    remove_db(&db);
    db
}

fn remove_db(db: &Path) {
    for suffix in ["", "-wal", "-shm", "-lock"] {
        let _ = std::fs::remove_file(format!("{}{suffix}", db.display()));
    }
}

/// The scan runs without the disk wait, and every other write waits
/// again right after it: on a new database and on one opened again.
#[test]
fn only_the_scan_does_not_wait_for_the_disk() {
    let db = fresh_db("wait");
    for number in 0..2 {
        let mut store = Store::open(&db).unwrap();
        assert!(store.wal);
        assert_eq!(disk_wait(&store.conn).unwrap(), DiskWait::Full);
        SEEN.set(None);
        // Another map each time: the same map is not written again.
        store.save_scan(&[], &[], &map_number(number)).unwrap();
        assert_eq!(SEEN.get(), Some(DiskWait::Normal));
        assert_eq!(disk_wait(&store.conn).unwrap(), DiskWait::Full);
    }
    remove_db(&db);
}

/// A map that differs from any other by its number.
fn map_number(number: usize) -> Graph {
    let mut graph = Graph::default();
    graph.readmes.insert(String::new(), format!("map {number}"));
    graph
}

/// A scan that makes the same map again writes only its time; a
/// changed map, or a changed file, is written in full.
#[test]
fn the_same_map_is_not_written_again() {
    let db = fresh_db("same-map");
    let mut store = Store::open(&db).unwrap();
    let scanned = |store: &Store| store.meta("scanned_at").unwrap().unwrap();
    SEEN.set(None);
    store.save_scan(&[], &[], &map_number(1)).unwrap();
    assert!(SEEN.take().is_some(), "the first map is written");
    let first = scanned(&store);
    std::thread::sleep(std::time::Duration::from_millis(5));
    store.save_scan(&[], &[], &map_number(1)).unwrap();
    assert!(SEEN.take().is_none(), "the same map is written again");
    assert_ne!(scanned(&store), first, "the time of the scan is kept");
    store.save_scan(&[], &[], &map_number(2)).unwrap();
    assert!(SEEN.take().is_some(), "a changed map is not written");
    store
        .save_scan(&[], &["src/gone.ts".to_string()], &map_number(2))
        .unwrap();
    assert!(SEEN.take().is_some(), "a removed file is not written");
    drop(store);
    remove_db(&db);
}

/// A scan that fails or panics leaves the wait on for what comes next.
#[test]
fn a_failed_scan_leaves_the_disk_wait_on() {
    let db = fresh_db("wait-fail");
    let mut store = Store::open(&db).unwrap();
    SCAN_ENDS.set(1);
    assert!(store.save_scan(&[], &[], &map_number(1)).is_err());
    assert_eq!(SEEN.get(), Some(DiskWait::Normal));
    assert_eq!(disk_wait(&store.conn).unwrap(), DiskWait::Full);
    SCAN_ENDS.set(2);
    let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        store.save_scan(&[], &[], &map_number(2))
    }));
    assert!(panicked.is_err());
    assert_eq!(disk_wait(&store.conn).unwrap(), DiskWait::Full);
    drop(store);
    remove_db(&db);
}

/// The writes of what a scan cannot make again wait for the disk, also
/// right after a scan.
#[test]
fn words_screens_and_features_wait_for_the_disk() {
    let db = fresh_db("wait-words");
    let mut store = Store::open(&db).unwrap();
    assert!(store.is_mine());
    let graph = Graph::default();
    store.save_scan(&[], &[], &graph).unwrap();
    store.set_meta("shown_by", "feature").unwrap();
    assert_eq!(disk_wait(&store.conn).unwrap(), DiskWait::Full);
    store.save_scan(&[], &[], &graph).unwrap();
    let screen = crate::screens::Screen {
        id: 0,
        image_hash: "ab".to_string(),
        function: "src/a.ts#f".to_string(),
        file: "src/a.ts".to_string(),
        file_hash: "cd".to_string(),
        source: crate::screens::Source::Person,
        label: None,
        added_at: 1,
        image: PathBuf::new(),
        kind: crate::screens::ArtifactKind::UiScreen,
        caption: None,
        cell_ref: None,
        fallback_file: None,
        table_json: None,
    };
    store.add_screen(&screen).unwrap();
    assert_eq!(disk_wait(&store.conn).unwrap(), DiskWait::Full);
    store.save_scan(&[], &[], &graph).unwrap();
    store.save_features(1, "agent", "about", "{}", &[]).unwrap();
    assert_eq!(disk_wait(&store.conn).unwrap(), DiskWait::Full);
    drop(store);
    remove_db(&db);
}

/// Where SQLite cannot use WAL, nothing skips the disk wait: a commit
/// that does not wait could break the whole file there.
#[test]
fn without_wal_every_commit_waits_for_the_disk() {
    let db = fresh_db("no-wal");
    NO_WAL.set(true);
    let mut store = Store::open(&db).unwrap();
    NO_WAL.set(false);
    assert!(!store.wal);
    let mode: String = store
        .conn
        .query_row("PRAGMA journal_mode", [], |row| row.get(0))
        .unwrap();
    assert_eq!(mode, "delete");
    assert_eq!(disk_wait(&store.conn).unwrap(), DiskWait::Full);
    SEEN.set(None);
    store.save_scan(&[], &[], &Graph::default()).unwrap();
    assert_eq!(SEEN.get(), Some(DiskWait::Full));
    assert_eq!(disk_wait(&store.conn).unwrap(), DiskWait::Full);
    drop(store);
    remove_db(&db);
}

/// SQLite keeps another mode, without an error, when WAL is not
/// possible (here a database in memory): `switch_to_wal` says so.
#[test]
fn switch_to_wal_reads_the_mode_sqlite_kept() {
    let conn = Connection::open_in_memory().unwrap();
    assert!(!switch_to_wal(&conn).unwrap());
}

#[test]
fn the_print_of_the_files_changes_with_a_file_and_only_then() {
    let db = std::env::temp_dir().join(format!("und-store-print-{}.db", std::process::id()));
    for suffix in ["", "-wal", "-shm"] {
        let _ = std::fs::remove_file(format!("{}{suffix}", db.display()));
    }
    let mut store = Store::open(&db).unwrap();
    let graph = Graph::default();
    fn file<'a>(path: &'a str, hash: &'a str) -> FileToSave<'a> {
        FileToSave {
            path,
            hash,
            lang: "typescript",
            facts_json: "{}".to_string(),
        }
    }
    store
        .save_scan(&[file("a.ts", "1"), file("b.ts", "2")], &[], &graph)
        .unwrap();
    let first = store.files_print().unwrap();
    // A scan that found nothing new: the same print.
    store.save_scan(&[], &[], &graph).unwrap();
    assert_eq!(store.files_print().unwrap(), first);
    // An edited file, then a removed one: a new print each time.
    store.save_scan(&[file("a.ts", "3")], &[], &graph).unwrap();
    let edited = store.files_print().unwrap();
    assert_ne!(edited, first);
    store.save_scan(&[], &["b.ts".to_string()], &graph).unwrap();
    assert_ne!(store.files_print().unwrap(), edited);

    drop(store);
    for suffix in ["", "-wal", "-shm"] {
        let _ = std::fs::remove_file(format!("{}{suffix}", db.display()));
    }
}

#[test]
fn persists_node_loc_and_renders_edges_and_migrates_legacy_db() {
    let db = std::env::temp_dir().join(format!("und-store-loc-{}.db", std::process::id()));
    for suffix in ["", "-wal", "-shm"] {
        let _ = std::fs::remove_file(format!("{}{suffix}", db.display()));
    }

    // Simulate a legacy database whose `nodes` table predates `loc`.
    {
        let conn = Connection::open(&db).unwrap();
        conn.execute_batch(
            "CREATE TABLE nodes (
                id TEXT PRIMARY KEY, kind TEXT NOT NULL, subkind TEXT,
                name TEXT NOT NULL, path TEXT, start_line INTEGER, end_line INTEGER,
                parent TEXT, exported INTEGER NOT NULL, signature TEXT, doc TEXT
            );",
        )
        .unwrap();
    }

    let mut store = Store::open(&db).unwrap();
    let graph = Graph {
        nodes: vec![
            Node {
                id: "src/App.tsx".to_string(),
                kind: NodeKind::File,
                subkind: Some("typescript".to_string()),
                name: "App.tsx".to_string(),
                path: Some("src/App.tsx".to_string()),
                start_line: None,
                end_line: None,
                parent: None,
                exported: false,
                signature: None,
                doc: None,
                summary: None,
                loc: Some(42),
                body_hash: None,
            },
            Node {
                id: "src/Button.tsx".to_string(),
                kind: NodeKind::File,
                subkind: Some("typescript".to_string()),
                name: "Button.tsx".to_string(),
                path: Some("src/Button.tsx".to_string()),
                start_line: None,
                end_line: None,
                parent: None,
                exported: false,
                signature: None,
                doc: None,
                summary: None,
                loc: Some(15),
                body_hash: None,
            },
        ],
        edges: vec![Edge {
            src: "src/App.tsx".to_string(),
            dst: "src/Button.tsx".to_string(),
            kind: EdgeKind::Renders,
            confidence: Confidence::Exact,
            line: Some(10),
        }],
        ..Graph::default()
    };
    store.save_scan(&[], &[], &graph).unwrap();
    let loaded = store.load_graph().unwrap();
    assert_eq!(loaded.nodes[0].loc, Some(42));
    assert_eq!(loaded.nodes[1].loc, Some(15));
    assert_eq!(loaded.edges[0].kind, EdgeKind::Renders);

    for suffix in ["", "-wal", "-shm"] {
        let _ = std::fs::remove_file(format!("{}{suffix}", db.display()));
    }
}

#[test]
fn concurrent_scans_on_a_fresh_project_all_succeed_and_keep_one_valid_seal() {
    let base = std::env::temp_dir().join(format!("und-concurrent-scan-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    for round in 0..5 {
        let root = base.join(format!("round-{round}"));
        std::fs::create_dir_all(root.join("src")).unwrap();
        std::fs::write(
            root.join("src/math.ts"),
            "export function add(a: number, b: number) { return a + b; }\n",
        )
        .unwrap();
        std::fs::write(
            root.join("src/app.ts"),
            "import { add } from './math';\nexport function run() { return add(1, 2); }\n",
        )
        .unwrap();
        let barrier = std::sync::Barrier::new(6);
        let errors: Vec<String> = std::thread::scope(|scope| {
            let handles: Vec<_> = (0..6)
                .map(|_| {
                    scope.spawn(|| {
                        barrier.wait();
                        crate::scan(&crate::ScanOptions {
                            root: root.clone(),
                            db_path: None,
                            force: true,
                        })
                        .map(|_| ())
                        .map_err(|err| format!("{err:#}"))
                    })
                })
                .collect();
            handles
                .into_iter()
                .filter_map(|handle| handle.join().unwrap().err())
                .collect()
        });
        assert!(
            errors.is_empty(),
            "round {round} had scan errors: {errors:?}"
        );
        let store = Store::open(&Store::default_path(&root)).unwrap();
        assert!(store.is_mine(), "round {round} lost ownership seal");
        assert!(
            !store.find_nodes("add").unwrap().is_empty(),
            "round {round} missing scanned nodes"
        );
    }
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn concurrent_opens_on_a_fresh_database_all_succeed_and_share_one_seal() {
    let base = std::env::temp_dir().join(format!("und-concurrent-open-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let key = PersonKey::random();
    for round in 0..10 {
        let db = base.join(format!("round-{round}/.und/graph.db"));
        let barrier = std::sync::Barrier::new(8);
        let results: Vec<Result<(bool, Option<String>), String>> = std::thread::scope(|scope| {
            let handles: Vec<_> = (0..8)
                .map(|_| {
                    scope.spawn(|| {
                        barrier.wait();
                        Store::open_as(&db, &key)
                            .and_then(|store| Ok((store.is_mine(), store.meta("map_id")?)))
                            .map_err(|err| format!("{err:#}"))
                    })
                })
                .collect();
            handles.into_iter().map(|h| h.join().unwrap()).collect()
        });
        let mut ids = BTreeSet::new();
        for result in results {
            let (mine, id) = result.unwrap_or_else(|err| panic!("round {round} failed: {err}"));
            assert!(mine, "round {round} opened as not mine");
            ids.insert(id.expect("round has map_id"));
        }
        assert_eq!(
            ids.len(),
            1,
            "round {round} produced multiple map_ids: {ids:?}"
        );
        let store = Store::open_as(&db, &key).unwrap();
        assert!(store.is_mine(), "round {round} final check failed");
    }
    let _ = std::fs::remove_dir_all(&base);
}

/// A read-only v1 `screens` table (with `label`, before v2 columns) falls
/// back cleanly to `ScreensSchema::V1Label` without partial column writes.
#[test]
fn readonly_v1_screens_table_falls_back_to_v1_label_schema() {
    let db = fresh_db("readonly-v1-screens");
    let writer = Connection::open(&db).unwrap();
    writer
        .execute_batch(
            "CREATE TABLE screens (
                 id INTEGER PRIMARY KEY AUTOINCREMENT, image_hash TEXT NOT NULL,
                 function TEXT NOT NULL, file TEXT NOT NULL, file_hash TEXT NOT NULL,
                 source TEXT NOT NULL, label TEXT, added_at INTEGER NOT NULL);
             INSERT INTO screens (image_hash, function, file, file_hash, source, label, added_at)
             VALUES ('ab', 'src/a.ts#f', 'src/a.ts', 'cd', 'agent', 'bot', 7);",
        )
        .unwrap();
    drop(writer);
    let reader =
        Connection::open_with_flags(&db, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
    let mut store = Store {
        conn: reader,
        path: db.clone(),
        mine: true,
        home_from: None,
        key: PersonKey::random(),
        unbound: false,
        files_mine: true,
        files_seal: None,
        screens_schema: ScreensSchema::V2Visuals,
        wal: false,
        in_cache: false,
    };
    store.screens_schema = store.upgrade_screens_schema().unwrap();
    assert_eq!(store.screens_schema, ScreensSchema::V1Label);
    let rows = store.screen_rows().unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].label.as_deref(), Some("bot"));
    assert_eq!(rows[0].kind, crate::screens::ArtifactKind::UiScreen);
    drop(store);
    remove_db(&db);
}
