//! Core QA gates: American-English prompt enforcement and multi-archetype scan matrix.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use und_core::explain::{ASK_TASK, CHANGE_TASK, FEATURES_TASK, LESSON_TASK, UPDATE_TASK, WAY_TASK};
use und_core::screens::{self, ArtifactKind, Shelf};
use und_core::store::Store;
use und_core::{scan, scan::scan_with_shelf, ScanOptions};

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        static NEXT_ID: AtomicU64 = AtomicU64::new(0);
        let seq = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        let path =
            std::env::temp_dir().join(format!("und-core-qa-{tag}-{}-{seq}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).expect("create QA scratch directory");
        Self(path)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Stem + inflection table for British spellings forbidden in explain prompts.
const BRITISH_STEMS: &[(&str, &[&str])] = &[
    ("colour", &["", "s", "ed", "ing", "ful"]),
    ("neighbour", &["", "s", "ed", "ing", "hood"]),
    ("flavour", &["", "s", "ed", "ing"]),
    ("behaviour", &["", "s", "al"]),
    ("organis", &["e", "es", "ed", "ing", "ation", "ations"]),
    ("centr", &["e", "es", "ed"]),
    ("grey", &["", "s", "ish"]),
    ("licenc", &["e", "es", "ed"]),
    ("minimis", &["e", "es", "ed", "ing"]),
    ("maximis", &["e", "es", "ed", "ing"]),
    ("customis", &["e", "es", "ed", "ing"]),
    ("optimis", &["e", "es", "ed", "ing"]),
    ("visualis", &["e", "es", "ed", "ing"]),
    ("normalis", &["e", "es", "ed", "ing"]),
    ("recognis", &["e", "es", "ed", "ing"]),
    ("categoris", &["e", "es", "ed", "ing"]),
];

const BRITISH_PHRASES: &[&str] = &["tick off", "full stop"];

fn find_british_spelling(text: &str) -> Option<String> {
    let lower = text.to_ascii_lowercase();
    for phrase in BRITISH_PHRASES {
        if lower.contains(phrase) {
            return Some((*phrase).to_string());
        }
    }
    for token in lower.split(|c: char| !c.is_ascii_alphabetic()) {
        for &(stem, suffixes) in BRITISH_STEMS {
            if let Some(rest) = token.strip_prefix(stem) {
                if suffixes.contains(&rest) {
                    return Some(token.to_string());
                }
            }
        }
    }
    None
}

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

    for &(name, prompt) in prompts {
        assert!(
            prompt.contains("Use American English spelling"),
            "{name} must explicitly mandate American English spelling"
        );
        if let Some(bad) = find_british_spelling(prompt) {
            panic!("{name} contains forbidden British spelling `{bad}`");
        }
    }
}

#[test]
fn multi_archetype_core_scan_matrix_with_notebook_visuals() {
    let repo = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let scratch = TempDir::new("matrix");

    for fixture in ["webapp", "cli-rust", "python", "go"] {
        let db = scratch.path().join(format!("{fixture}.db"));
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
    let nb_db = scratch.path().join("notebook-ds.db");
    let nb_shelf = Shelf::at(&scratch.path().join("shelf"));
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
}
