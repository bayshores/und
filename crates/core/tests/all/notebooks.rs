use std::path::{Path, PathBuf};

use und_core::lang::{classify, FileClass, Lang};
use und_core::layout_parts::{layout_general, layout_notebook};
use und_core::model::EdgeKind;
use und_core::parts::PartKind;
use und_core::scan::scan_with_shelf;
use und_core::screens::{self, ArtifactKind, Shelf, Source};
use und_core::store::Store;
use und_core::view::GraphIndex;
use und_core::walk::{walk_with_skipped, MAX_NOTEBOOK_BYTES};
use und_core::ScanOptions;

fn fixture_dir(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures")
        .join(name)
}

fn temp_work(label: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("und-nb-{label}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn classifies_notebooks_and_datasets_cleanly() {
    assert_eq!(
        classify("analysis.ipynb"),
        Some(FileClass::Code(
            Lang::Notebook,
            und_core::lang::Grammar::Python
        ))
    );
    for path in [
        "data/sales.csv",
        "data/metrics.tsv",
        "data/events.parquet",
        "data/features.feather",
    ] {
        assert_eq!(classify(path), Some(FileClass::Dataset), "{path}");
    }
}

#[test]
fn walks_large_notebooks_up_to_25mb_while_skipping_large_normal_code() {
    let dir = temp_work("large-nb");
    // 1.2 MB notebook should be kept (well under MAX_NOTEBOOK_BYTES = 25 MB).
    let padding = "x".repeat(1_200_000);
    let nb = serde_json::json!({
        "nbformat": 4,
        "nbformat_minor": 4,
        "metadata": {},
        "cells": [
            { "cell_type": "markdown", "source": ["# Big Notebook\n", padding] },
            { "cell_type": "code", "source": ["x = 1\n"], "outputs": [] }
        ]
    });
    std::fs::write(dir.join("big.ipynb"), nb.to_string()).unwrap();
    // 1.2 MB regular Python file should still be skipped by MAX_FILE_BYTES (1 MB).
    std::fs::write(dir.join("huge.py"), "a = 1\n".repeat(250_000)).unwrap();

    let walked = walk_with_skipped(&dir).unwrap();
    assert_eq!(MAX_NOTEBOOK_BYTES, 25_000_000);
    assert!(walked.files.iter().any(|f| f.path == "big.ipynb"));
    assert!(walked.skipped_large.iter().any(|p| p == "huge.py"));

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn scans_notebook_ds_fixture_end_to_end_with_sections_edges_visuals_and_pipeline_layout() {
    let work = temp_work("fixture-ds");
    let db = work.join("graph.db");
    let shelf = Shelf::at(&work.join("settings"));
    let root = fixture_dir("notebook-ds");

    let report = scan_with_shelf(
        &ScanOptions {
            root: root.clone(),
            db_path: Some(db.clone()),
            force: true,
        },
        &shelf,
    )
    .expect("scan notebook-ds fixture");
    assert!(
        report.problems.is_empty(),
        "unexpected problems: {:?}",
        report.problems
    );

    let store = Store::open(&db).unwrap();
    let graph = store.load_graph().unwrap();
    let index = GraphIndex::new(graph);

    // Notebook file + NotebookSection nodes with inferred pipeline stages.
    let nb_node = index
        .nodes()
        .iter()
        .find(|n| n.id == "analysis.ipynb")
        .expect("analysis.ipynb node");
    assert_eq!(nb_node.subkind.as_deref(), Some("notebook"));
    assert!(nb_node
        .doc
        .as_deref()
        .is_some_and(|d| d.contains("Weather and Sales Analysis")));

    let mut section_nodes: Vec<_> = index
        .nodes()
        .iter()
        .filter(|n| n.is_notebook_section())
        .collect();
    section_nodes.sort_by_key(|n| n.start_line);
    let sections: Vec<(&str, Option<&str>)> = section_nodes
        .into_iter()
        .map(|n| (n.name.as_str(), n.notebook_stage()))
        .collect();
    assert_eq!(
        sections,
        vec![
            ("Data Loading", Some("data")),
            ("Data Cleaning", Some("clean")),
            ("Exploratory Visualization", Some("explore")),
        ]
    );

    // Helper Python module calls resolved dynamically via `sys.path.insert(0, "helpers")`.
    assert!(
        index.edges().iter().any(|e| {
            e.src == "analysis.ipynb" && e.dst == "helpers/charts.py" && e.kind == EdgeKind::Imports
        }),
        "expected Imports edge from analysis.ipynb to helpers/charts.py"
    );
    assert!(
        index.edges().iter().any(|e| {
            e.src == "analysis.ipynb#Exploratory Visualization"
                && e.dst == "helpers/charts.py#plot_trend"
                && e.kind == EdgeKind::Calls
        }),
        "expected Calls edge from notebook section to helpers/charts.py#plot_trend"
    );

    // Dataset nodes & Reads/Writes edges.
    assert!(index
        .nodes()
        .iter()
        .any(|n| n.id == "data/raw_sales.csv" && n.is_dataset()));
    assert!(index.edges().iter().any(|e| {
        e.src == "analysis.ipynb#Data Loading"
            && e.dst == "data/raw_sales.csv"
            && e.kind == EdgeKind::Reads
    }));
    assert!(index.edges().iter().any(|e| {
        e.src == "analysis.ipynb#Data Cleaning"
            && e.dst == "data/clean_sales.csv"
            && e.kind == EdgeKind::Writes
    }));

    // PartKind::Notebook detected without any manifest.
    assert!(index.parts().iter().any(|p| p.kind == PartKind::Notebook));

    // 3D notebook pipeline layout places Notebooks, helper modules, and Datasets with bridges.
    let scene = layout_notebook(&index).expect("notebook pipeline scene");
    assert_eq!(scene.grounds.len(), 3);
    assert_eq!(scene.grounds[0].kind, PartKind::Notebook);
    assert!(scene.grounds.iter().any(|g| g.name == "Datasets"));
    assert!(!scene.bridges.is_empty());
    // layout_general automatically routes notebook repos through layout_notebook.
    assert_eq!(layout_general(&index), Some(scene));

    // Auto-extracted PNG plot + HTML DataFrame table persisted to local visual store.
    let visuals = screens::list(&store, &shelf).unwrap();
    assert_eq!(visuals.len(), 2, "expected 1 table + 1 plot: {visuals:?}");
    let table_v = visuals
        .iter()
        .find(|v| v.kind == ArtifactKind::Table)
        .expect("table visual");
    assert_eq!(table_v.source, Source::NotebookOutput);
    assert_eq!(table_v.function, "analysis.ipynb#Exploratory Visualization");
    assert_eq!(table_v.caption.as_deref(), Some("Regional sales summary"));
    let snap = table_v.table().expect("table snapshot");
    assert_eq!(
        snap.headers,
        vec!["Index", "region", "mean_temp_c", "mean_revenue"]
    );
    assert_eq!(snap.rows.len(), 2);

    let plot_v = visuals
        .iter()
        .find(|v| v.kind == ArtifactKind::Plot)
        .expect("plot visual");
    assert_eq!(plot_v.source, Source::NotebookOutput);
    assert_eq!(plot_v.caption.as_deref(), Some("Mean Revenue by Region"));
    assert!(plot_v.image.is_file());

    // Expanded candidate discovery finds `figures/overview.png`.
    let cands = screens::candidates(&root, &index);
    assert!(cands.iter().any(|p| p.ends_with("figures/overview.png")));

    // Rescanning unchanged notebook does not duplicate auto-extracted visuals.
    let _ = scan_with_shelf(
        &ScanOptions {
            root,
            db_path: Some(db.clone()),
            force: true,
        },
        &shelf,
    )
    .unwrap();
    let visuals_after = screens::list(&Store::open(&db).unwrap(), &shelf).unwrap();
    assert_eq!(visuals_after.len(), 2);

    let _ = std::fs::remove_dir_all(&work);
}

#[test]
fn single_standalone_notebook_without_helpers_or_datasets_builds_clean_layout() {
    let work = temp_work("standalone-nb");
    let root = work.join("repo");
    std::fs::create_dir_all(&root).unwrap();
    let nb = serde_json::json!({
        "nbformat": 4,
        "nbformat_minor": 4,
        "metadata": {},
        "cells": [
            { "cell_type": "markdown", "source": ["# Quick Exploration\n", "## Load\n"] },
            { "cell_type": "code", "source": ["xs = [1, 2, 3]\n"], "outputs": [] },
            { "cell_type": "markdown", "source": ["## Results\n"] },
            { "cell_type": "code", "source": ["print(sum(xs))\n"], "outputs": [] }
        ]
    });
    std::fs::write(root.join("explore.ipynb"), nb.to_string()).unwrap();

    let db = work.join("graph.db");
    let shelf = Shelf::at(&work.join("settings"));
    scan_with_shelf(
        &ScanOptions {
            root,
            db_path: Some(db.clone()),
            force: true,
        },
        &shelf,
    )
    .unwrap();

    let index = GraphIndex::new(Store::open(&db).unwrap().load_graph().unwrap());
    let scene = layout_general(&index).expect("single-ground notebook scene");
    assert_eq!(scene.grounds.len(), 1);
    assert_eq!(scene.grounds[0].kind, PartKind::Notebook);
    assert_eq!(scene.grounds[0].slabs[0].blocks.len(), 2);

    let _ = std::fs::remove_dir_all(&work);
}
