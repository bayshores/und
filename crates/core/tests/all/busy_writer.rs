//! Two und programs can use one map at the same time. A write that comes
//! while another program is writing waits for it, and then succeeds.
//!
//! The other program is a second connection that holds the write lock
//! until the test lets it go. No sleep decides the result: the scan
//! succeeds whether it reached the lock before or after the release, and
//! it can only fail when it gives up waiting.

use std::path::PathBuf;
use std::sync::mpsc::channel;
use std::time::Duration;

use rusqlite::Connection;
use und_core::model::Graph;
use und_core::store::{FileToSave, Store};

fn db_path(test: &str) -> PathBuf {
    let folder = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("und-busy-{test}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&folder);
    folder.join(".und").join("graph.db")
}

#[test]
fn a_scan_waits_for_the_other_writer_and_then_saves() {
    let db = db_path("scan");
    let mut store = Store::open(&db).unwrap();
    let before = store.files_print().unwrap();

    let (held_tx, held_rx) = channel();
    let (release_tx, release_rx) = channel::<()>();
    let (reached_tx, reached_rx) = channel();
    let other_db = db.clone();
    // The other program: takes the write lock and keeps it until told.
    let other = std::thread::spawn(move || {
        let conn = Connection::open(other_db).unwrap();
        conn.execute_batch("BEGIN IMMEDIATE").unwrap();
        held_tx.send(()).unwrap();
        release_rx.recv().unwrap();
        conn.execute_batch("COMMIT").unwrap();
    });
    held_rx.recv().unwrap();

    // This program: its scan starts while the lock is held.
    let scan = std::thread::spawn(move || {
        reached_tx.send(()).unwrap();
        let file = FileToSave {
            path: "a.ts",
            hash: "1",
            lang: "typescript",
            facts_json: "{}".to_string(),
        };
        store.save_scan(&[file], &[], &Graph::default())
    });
    reached_rx.recv().unwrap();
    // A moment for the scan to run into the lock. The test does not
    // depend on it: a scan that is slower finds the lock free.
    std::thread::sleep(Duration::from_millis(200));
    release_tx.send(()).unwrap();
    other.join().unwrap();

    scan.join()
        .unwrap()
        .expect("the scan waited for the other writer and saved");
    let after = Store::open(&db).unwrap().files_print().unwrap();
    assert_ne!(after, before, "the scan's file was saved");
}
