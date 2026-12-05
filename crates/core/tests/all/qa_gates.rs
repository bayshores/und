//! Core QA gates: American-English prompt enforcement and multi-archetype scan matrix.

use std::path::PathBuf;

use und_core::explain::{ASK_TASK, CHANGE_TASK, FEATURES_TASK, LESSON_TASK, UPDATE_TASK, WAY_TASK};
use und_core::screens::{self, ArtifactKind, Shelf};
use und_core::store::Store;
use und_core::{scan, scan::scan_with_shelf, ScanOptions};

#[test]
fn all_core_explain_prompts_mandate_american_english() {
    let prompts: &[(&str, &str)] = &[
        ("FEATURES_TASK", FEATURES_TASK),
        ("WAY_TASK", WAY_TASK),
        ("LESSON_TASK", LESSON_TASK),
        ("UPDATE_TASK", UPDATE_TASK),
        ("CHANGE_TASK", CHANGE_TASK),
        ("ASK_TASK", ASK_TASK),
    ];

    let british = [
        "colour",
        "neighbour",
        "flavour",
        "behaviour",
        "organise",
        "centre",
        "grey",
        "tick off",
        "full stop",
    ];

    for &(name, prompt) in prompts {
        assert!(
            prompt.contains("Use American English spelling"),
            "{name} must explicitly mandate American English spelling"
        );
        let lower = prompt.to_ascii_lowercase();
        for bad in british {
            assert!(
                !lower.contains(bad),
                "{name} contains forbidden British spelling `{bad}`"
            );
        }
    }
}

#[test]
fn multi_archetype_core_scan_matrix_with_notebook_visuals() {
    let repo = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let scratch = std::env::temp_dir().join(format!("und-core-qa-matrix-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&scratch);
    std::fs::create_dir_all(&scratch).unwrap();

    for fixture in ["webapp", "cli-rust", "python", "go"] {
        let db = scratch.join(format!("{fixture}.db"));
        let report = scan(&ScanOptions {
            root: repo.join("fixtures").join(fixture),
            db_path: Some(db),
            force: true,
        })
        .unwrap_or_else(|e| panic!("scan {fixture} failed: {e}"));
        assert!(
            report.code_files >= 1 && report.nodes >= 1,
            "{fixture}: expected non-empty graph, got files={} nodes={}",
            report.code_files,
            report.nodes
        );
    }

    // Notebook-DS with isolated shelf extracts both PNG plot and native DataFrame table.
    let nb_db = scratch.join("notebook-ds.db");
    let nb_shelf = Shelf::at(&scratch.join("shelf"));
    let nb_report = scan_with_shelf(
        &ScanOptions {
            root: repo.join("fixtures/notebook-ds"),
            db_path: Some(nb_db.clone()),
            force: true,
        },
        &nb_shelf,
    )
    .expect("scan notebook-ds with shelf");
    assert!(nb_report.nodes >= 4);
    let store = Store::open(&nb_db).expect("open notebook-ds store");
    let screens = screens::list(&store, &nb_shelf).expect("list notebook screens");
    assert!(
        screens.iter().any(|s| s.kind == ArtifactKind::Plot),
        "notebook-ds must auto-extract PNG plot"
    );
    assert!(
        screens.iter().any(|s| s.kind == ArtifactKind::Table),
        "notebook-ds must auto-extract native DataFrame table"
    );

    let _ = std::fs::remove_dir_all(&scratch);
}
