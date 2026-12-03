//! A scan can be stopped while it reads, and then saves nothing (#408).

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};

use und_core::store::Store;
use und_core::{scan, scan_until_stopped, ScanOptions, ScanProgress, ScanStopped};

#[test]
fn a_scan_stopped_while_it_reads_saves_nothing() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/typescript");
    let db_path = crate::own_file::own_path("stopped.db");
    let options = ScanOptions {
        root,
        db_path: Some(db_path.clone()),
        force: true,
    };
    let first = scan(&options).unwrap();
    let saved = || Store::open(&db_path).unwrap().load_graph().unwrap();
    let before = saved();

    // Stopped as soon as the first file is read.
    let stop = AtomicBool::new(false);
    let steps = std::sync::Mutex::new(Vec::new());
    let result = scan_until_stopped(
        &options,
        &|step| {
            steps.lock().unwrap().push(step);
            if matches!(step, ScanProgress::Reading { done, .. } if done > 0) {
                stop.store(true, Ordering::Relaxed);
            }
        },
        &stop,
    );
    let error = result.expect_err("a stopped scan ends with an error");
    assert!(error.downcast_ref::<ScanStopped>().is_some(), "{error}");
    let steps = steps.into_inner().unwrap();
    assert!(
        !steps
            .iter()
            .any(|step| matches!(step, ScanProgress::Linking | ScanProgress::Saving)),
        "it stops before linking and saving: {steps:?}"
    );
    let after = saved();
    assert_eq!(after.nodes.len(), before.nodes.len());
    assert_eq!(after.edges.len(), before.edges.len());
    assert_eq!(first.nodes, before.nodes.len());
}
