use std::path::{Path, PathBuf};

use und_core::lang::{classify, FileClass, Lang};
use und_core::layout_parts::{layout_general, layout_notebook};
use und_core::model::{Confidence, EdgeKind};
use und_core::parts::PartKind;
use und_core::scan::scan_with_shelf;
use und_core::screens::{self, ArtifactKind, Shelf, Source, MAX_TABLE_ROWS};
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
    assert!(nb_node.is_notebook());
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

#[test]
fn notebook_body_hashes_track_stitched_python_not_raw_json() {
    let work = temp_work("body-hashes");
    let root = work.join("repo");
    std::fs::create_dir_all(&root).unwrap();
    let db = work.join("graph.db");
    let shelf = Shelf::at(&work.join("settings"));

    let make_nb = |md_note: &str, analyze_line: &str| {
        serde_json::json!({
            "nbformat": 4,
            "nbformat_minor": 4,
            "metadata": {},
            "cells": [
                { "cell_type": "markdown", "source": ["# Study\n", md_note] },
                { "cell_type": "markdown", "source": ["## Load\n"] },
                { "cell_type": "code", "source": ["xs = [1, 2, 3]\n"], "outputs": [] },
                { "cell_type": "markdown", "source": ["## Analyze\n"] },
                { "cell_type": "code", "source": [analyze_line], "outputs": [] }
            ]
        })
        // Compact single-line JSON proves hashing is NOT reading raw JSON lines.
        .to_string()
    };

    let nb_path = root.join("study.ipynb");
    let scan_hashes = |db_path: &Path| -> (Option<String>, Option<String>) {
        scan_with_shelf(
            &ScanOptions {
                root: root.clone(),
                db_path: Some(db_path.to_path_buf()),
                force: true,
            },
            &shelf,
        )
        .unwrap();
        let graph = Store::open(db_path).unwrap().load_graph().unwrap();
        let load = graph
            .nodes
            .iter()
            .find(|n| n.id == "study.ipynb#Load")
            .and_then(|n| n.body_hash.clone());
        let analyze = graph
            .nodes
            .iter()
            .find(|n| n.id == "study.ipynb#Analyze")
            .and_then(|n| n.body_hash.clone());
        (load, analyze)
    };

    std::fs::write(&nb_path, make_nb("Original intro.\n", "total = sum(xs)\n")).unwrap();
    let (load_1, analyze_1) = scan_hashes(&db);
    assert!(load_1.is_some(), "Load section must have a body_hash");
    assert!(analyze_1.is_some(), "Analyze section must have a body_hash");
    assert_ne!(load_1, analyze_1);

    // Editing only Markdown prose must keep both section code body_hashes unchanged.
    std::fs::write(
        &nb_path,
        make_nb("Edited intro text.\n", "total = sum(xs)\n"),
    )
    .unwrap();
    let (load_2, analyze_2) = scan_hashes(&db);
    assert_eq!(load_1, load_2);
    assert_eq!(analyze_1, analyze_2);

    // Editing only Analyze's Python code must change only Analyze's body_hash.
    std::fs::write(
        &nb_path,
        make_nb("Edited intro text.\n", "total = sum(xs) * 2\n"),
    )
    .unwrap();
    let (load_3, analyze_3) = scan_hashes(&db);
    assert_eq!(load_1, load_3);
    assert_ne!(analyze_1, analyze_3);

    let _ = std::fs::remove_dir_all(&work);
}

#[test]
fn nested_notebook_resolves_parent_sys_path_multiline_io_and_python_methods() {
    let work = temp_work("nested-nb");
    let root = work.join("repo");
    std::fs::create_dir_all(root.join("notebooks")).unwrap();
    std::fs::create_dir_all(root.join("helpers")).unwrap();
    std::fs::create_dir_all(root.join("data")).unwrap();
    // Duplicate basenames in `other/` ensure resolution uses normalized `../data/...`
    // rather than an ambiguous basename fallback.
    std::fs::create_dir_all(root.join("other")).unwrap();

    std::fs::write(root.join("data/raw.csv"), "a,b\n1,2\n").unwrap();
    std::fs::write(root.join("data/clean.csv"), "a,b\n1,2\n").unwrap();
    std::fs::write(root.join("other/raw.csv"), "a,b\n9,9\n").unwrap();
    std::fs::write(root.join("other/clean.csv"), "a,b\n9,9\n").unwrap();
    std::fs::write(
        root.join("helpers/analyzer.py"),
        "class SalesAnalyzer:\n    def compute_margin(self):\n        return 42\n",
    )
    .unwrap();

    let nb = serde_json::json!({
        "nbformat": 4,
        "nbformat_minor": 4,
        "metadata": {},
        "cells": [
            { "cell_type": "markdown", "source": ["## HelperBox\n"] },
            {
                "cell_type": "code",
                "source": [
                    "import sys\n",
                    "sys.path.insert(0, \"..\")\n",
                    "from helpers.analyzer import SalesAnalyzer\n",
                    "df = pd.read_csv(\n",
                    "    \"../data/raw.csv\"\n",
                    ")\n",
                    "df.to_csv(\n",
                    "    \"../data/clean.csv\",\n",
                    "    index=False,\n",
                    ")\n"
                ],
                "outputs": []
            },
            { "cell_type": "markdown", "source": ["## Modeling\n"] },
            {
                "cell_type": "code",
                "source": [
                    "obj = unknown_factory()\n",
                    "obj.compute_margin()\n",
                    "HelperBox().compute_margin()\n"
                ],
                "outputs": []
            }
        ]
    });
    std::fs::write(root.join("notebooks/analysis.ipynb"), nb.to_string()).unwrap();

    let db = work.join("graph.db");
    let shelf = Shelf::at(&work.join("settings"));
    let report = scan_with_shelf(
        &ScanOptions {
            root: root.clone(),
            db_path: Some(db.clone()),
            force: true,
        },
        &shelf,
    )
    .unwrap();
    assert!(report.problems.is_empty(), "{:?}", report.problems);

    let graph = Store::open(&db).unwrap().load_graph().unwrap();
    assert!(
        graph.edges.iter().any(|e| {
            e.src == "notebooks/analysis.ipynb"
                && e.dst == "helpers/analyzer.py"
                && e.kind == EdgeKind::Imports
        }),
        "sys.path.insert(0, \"..\") must resolve helpers/analyzer.py"
    );
    assert!(
        graph.edges.iter().any(|e| {
            e.src == "notebooks/analysis.ipynb#HelperBox"
                && e.dst == "data/raw.csv"
                && e.kind == EdgeKind::Reads
                && e.confidence == Confidence::Exact
        }),
        "multi-line read_csv(\"../data/raw.csv\") must link exactly to data/raw.csv"
    );
    assert!(
        graph.edges.iter().any(|e| {
            e.src == "notebooks/analysis.ipynb#HelperBox"
                && e.dst == "data/clean.csv"
                && e.kind == EdgeKind::Writes
                && e.confidence == Confidence::Exact
        }),
        "multi-line to_csv(\"../data/clean.csv\") must link as Writes with Exact confidence"
    );
    assert!(
        graph.edges.iter().any(|e| {
            e.src == "notebooks/analysis.ipynb#Modeling"
                && e.dst == "helpers/analyzer.py#SalesAnalyzer.compute_margin"
                && e.kind == EdgeKind::Calls
        }),
        "Notebook must share Python language family for unique_method linking"
    );
    // `holds_methods(DefKind::NotebookSection)` must be false: `HelperBox()` must not
    // resolve as a class holding `compute_margin` with Exact confidence.
    let call_edge = graph
        .edges
        .iter()
        .find(|e| {
            e.src == "notebooks/analysis.ipynb#Modeling"
                && e.dst == "helpers/analyzer.py#SalesAnalyzer.compute_margin"
                && e.kind == EdgeKind::Calls
        })
        .unwrap();
    assert_eq!(call_edge.confidence, Confidence::Inferred);

    let _ = std::fs::remove_dir_all(&work);
}

#[test]
fn notebook_section_collision_thead_without_tbody_and_delete_visual_gc() {
    let work = temp_work("collision-gc");
    let root = work.join("repo");
    std::fs::create_dir_all(&root).unwrap();
    let db = work.join("graph.db");
    let shelf = Shelf::at(&work.join("settings"));

    let tiny_png_b64 = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==";
    let mut rows_html = String::new();
    for i in 0..(MAX_TABLE_ROWS + 5) {
        rows_html.push_str(&format!("<tr><td>{i}</td><td>v{i}</td></tr>"));
    }
    let table_html = format!(
        "<table><track src=\"ignored\"/><thead><tr><th>ID</th><th>Score</th></tr></thead>{rows_html}</table>"
    );
    let nb = serde_json::json!({
        "nbformat": 4,
        "nbformat_minor": 4,
        "metadata": {},
        "cells": [
            {
                "cell_type": "code",
                "source": ["def Setup():\n", "    return 1\n"],
                "outputs": [
                    {
                        "output_type": "display_data",
                        "data": { "image/png": tiny_png_b64 }
                    },
                    {
                        "output_type": "display_data",
                        "data": { "text/html": table_html }
                    }
                ]
            }
        ]
    });
    let nb_path = root.join("nb.ipynb");
    std::fs::write(&nb_path, nb.to_string()).unwrap();

    let report = scan_with_shelf(
        &ScanOptions {
            root: root.clone(),
            db_path: Some(db.clone()),
            force: true,
        },
        &shelf,
    )
    .unwrap();
    assert!(report.problems.is_empty(), "{:?}", report.problems);

    let store = Store::open(&db).unwrap();
    let visuals = screens::list(&store, &shelf).unwrap();
    assert_eq!(visuals.len(), 2);

    let plot = visuals
        .iter()
        .find(|v| v.kind == ArtifactKind::Plot)
        .expect("plot visual");
    assert_eq!(plot.function, "nb.ipynb#Setup~2");
    assert!(plot.image.is_file());
    let plot_file = plot.image.clone();

    let table_v = visuals
        .iter()
        .find(|v| v.kind == ArtifactKind::Table)
        .expect("table visual");
    assert_eq!(table_v.function, "nb.ipynb#Setup~2");
    let snap = table_v.table().expect("table snapshot");
    assert_eq!(snap.headers, vec!["ID", "Score"]);
    assert_eq!(snap.rows.len(), MAX_TABLE_ROWS);
    assert_eq!(snap.rows[0], vec!["0", "v0"]);
    assert_eq!(snap.total_rows, MAX_TABLE_ROWS + 5);
    drop(store);

    // Removing the notebook and rescanning must delete DB rows and GC the orphan shelf PNG.
    std::fs::remove_file(&nb_path).unwrap();
    let rescan = scan_with_shelf(
        &ScanOptions {
            root,
            db_path: Some(db.clone()),
            force: false,
        },
        &shelf,
    )
    .unwrap();
    assert!(rescan.problems.is_empty(), "{:?}", rescan.problems);
    let visuals_after = screens::list(&Store::open(&db).unwrap(), &shelf).unwrap();
    assert!(visuals_after.is_empty());
    assert!(
        !plot_file.exists(),
        "orphan shelf PNG should be deleted when notebook is removed"
    );

    let _ = std::fs::remove_dir_all(&work);
}
