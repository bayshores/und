//! Scans the sample projects in `fixtures/` and checks how much of each
//! one gets linked. A change that makes the linker worse fails here.

use std::path::PathBuf;

use und_core::{scan, ScanOptions};

/// What a fixture must reach at least.
struct Minimum {
    /// Folder inside `fixtures/`, which is also the language's name.
    language: &'static str,
    /// Percent of the project's own imports that lead to a file.
    imports: f64,
    /// Percent of the calls to project code that are linked.
    references: f64,
    /// How many links were proven (not guessed). Catches a reader that
    /// stops finding calls at all.
    exact_links: usize,
}

const MINIMUMS: &[Minimum] = &[
    Minimum {
        language: "typescript",
        imports: 100.0,
        references: 95.0,
        exact_links: 12,
    },
    Minimum {
        language: "python",
        imports: 100.0,
        references: 95.0,
        exact_links: 10,
    },
    Minimum {
        language: "rust",
        imports: 100.0,
        references: 95.0,
        exact_links: 14,
    },
    Minimum {
        language: "go",
        imports: 100.0,
        references: 95.0,
        exact_links: 12,
    },
];

#[test]
fn fixtures_reach_their_minimum_link_rates() {
    let fixtures = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures");
    for minimum in MINIMUMS {
        let language = minimum.language;
        // The database goes to a temporary file, so the fixtures stay clean.
        let db_path =
            std::env::temp_dir().join(format!("und-fixture-{language}-{}.db", std::process::id()));
        let report = scan(&ScanOptions {
            root: fixtures.join(language),
            db_path: Some(db_path.clone()),
            force: true,
        })
        .unwrap_or_else(|error| panic!("{language}: the scan failed: {error:#}"));
        for suffix in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(format!("{}{suffix}", db_path.display()));
        }

        assert!(
            report.problems.is_empty(),
            "{language}: {:?}",
            report.problems
        );
        let stats = report
            .stats
            .get(language)
            .unwrap_or_else(|| panic!("{language}: no source files were found"));
        let unlinked: Vec<String> = report
            .unlinked
            .iter()
            .map(|r| format!("{}:{} {}", r.path, r.line, r.text))
            .collect();

        let imports = stats.import_rate().unwrap_or(0.0);
        assert!(
            imports >= minimum.imports,
            "{language}: {imports:.1}% of imports found, the minimum is {}%",
            minimum.imports
        );
        let references = stats.ref_rate().unwrap_or(0.0);
        assert!(
            references >= minimum.references,
            "{language}: {references:.1}% of references linked, the minimum is {}%. Not linked: {unlinked:?}",
            minimum.references
        );
        assert!(
            stats.refs_exact >= minimum.exact_links,
            "{language}: {} proven links, the minimum is {}",
            stats.refs_exact,
            minimum.exact_links
        );
        println!(
            "{language}: imports {imports:.1}%, references {references:.1}%, {} proven and {} guessed links",
            stats.refs_exact, stats.refs_inferred
        );
    }
}
