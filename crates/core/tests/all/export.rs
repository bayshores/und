//! Each way of sharing the map, made from the sample projects.

use std::collections::BTreeSet;
use std::path::PathBuf;

use und_core::store::Store;
use und_core::view::GraphIndex;
use und_core::{scan, ScanOptions};

/// Scan one sample project and hand its store, index and folder to `check`.
/// Tests run at the same time, so each gives its own `test` name and gets
/// its own database file.
fn with_fixture(test: &str, language: &str, check: impl Fn(&Store, &GraphIndex, &PathBuf)) {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures")
        .join(language);
    let db_path = std::env::temp_dir().join(format!(
        "und-export-{test}-{language}-{}.db",
        std::process::id()
    ));
    scan(&ScanOptions {
        root: root.clone(),
        db_path: Some(db_path.clone()),
        force: true,
    })
    .unwrap();
    let store = Store::open(&db_path).unwrap();
    let index = GraphIndex::new(store.load_graph().unwrap());
    check(&store, &index, &root);
    drop(store);
    for suffix in ["", "-wal", "-shm"] {
        let _ = std::fs::remove_file(format!("{}{suffix}", db_path.display()));
    }
}

#[test]
fn the_picture_is_valid_svg_and_names_every_layer() {
    for language in ["typescript", "python", "rust", "go"] {
        with_fixture("svg", language, |_, index, _| {
            // A name with every character that needs escaping.
            let svg = index.svg("a <b> & \"c\"");
            let parsed = roxmltree::Document::parse(&svg)
                .unwrap_or_else(|error| panic!("{language}: {error}"));
            assert_eq!(parsed.root_element().tag_name().name(), "svg");
            let texts: Vec<&str> = parsed
                .descendants()
                .filter_map(|node| node.text())
                .collect();
            assert!(
                texts.contains(&"Map of a <b> & \"c\""),
                "{language}: the title is in the picture"
            );
            let top = index.view("root").unwrap();
            assert!(!top.nodes.is_empty());
            for layer in &top.nodes {
                assert!(
                    texts.contains(&layer.label.as_str()),
                    "{language}: {} is drawn",
                    layer.label
                );
            }
        });
    }
}

#[test]
fn the_mermaid_diagram_has_a_box_for_every_layer_and_a_line_for_every_arrow() {
    with_fixture("mermaid", "typescript", |_, index, _| {
        let text = index.mermaid();
        let top = index.view("root").unwrap();
        let mut lines = text.lines();
        assert_eq!(lines.next(), Some("flowchart TD"));
        let rest: Vec<&str> = lines.collect();
        assert_eq!(
            rest.iter().filter(|line| line.contains("[\"")).count(),
            top.nodes.len()
        );
        assert_eq!(
            rest.iter().filter(|line| line.contains("-->")).count(),
            top.edges.len()
        );
        // Every line is either a box or an arrow between two known boxes.
        let boxes: BTreeSet<&str> = rest
            .iter()
            .filter_map(|line| line.trim().split_once('[').map(|(id, _)| id))
            .collect();
        for line in rest.iter().filter(|line| line.contains("-->")) {
            let words: Vec<&str> = line.split_whitespace().collect();
            assert!(
                boxes.contains(words[0]) && boxes.contains(words[2]),
                "{line}"
            );
        }
    });
}

/// `true` when every object in `text` has its keys sorted. Read with
/// serde_json's `preserve_order` (as in a build with the app), a `Value`
/// keeps the text's order, so sorting it again changes the text when the
/// keys were not sorted.
fn keys_sorted(text: &str) -> bool {
    let value: serde_json::Value = serde_json::from_str(text).unwrap();
    serde_json::to_string_pretty(&und_core::json_order::sorted(value)).unwrap() == text
}

#[test]
fn the_export_is_the_same_text_in_every_build() {
    with_fixture("same-text", "typescript", |store, index, _| {
        let tour = index.tour(store.meta("tour").unwrap().as_deref());
        let graph = index.ua_json("sample", None, &tour);
        let text = serde_json::to_string_pretty(&graph).unwrap();
        assert!(keys_sorted(&text));
        // `und export --format bundle`: its project and lessons.
        let bundle = index.bundle(store, "sample", &|_: &str| None).unwrap();
        assert!(keys_sorted(
            &serde_json::to_string_pretty(&bundle.project).unwrap()
        ));
        for lesson in bundle.lessons.values() {
            assert!(keys_sorted(&serde_json::to_string_pretty(lesson).unwrap()));
        }
    });
}

#[test]
fn the_understand_anything_graph_has_its_required_parts_and_no_loose_ends() {
    for language in ["typescript", "python", "rust", "go"] {
        with_fixture("ua", language, |store, index, _| {
            let tour = index.tour(store.meta("tour").unwrap().as_deref());
            let graph = index.ua_json("sample", None, &tour);
            assert_eq!(graph["version"], "1.0.0");
            assert_eq!(graph["project"]["name"], "sample");
            let nodes = graph["nodes"].as_array().unwrap();
            let edges = graph["edges"].as_array().unwrap();
            assert!(!nodes.is_empty() && !edges.is_empty());
            let mut ids = BTreeSet::new();
            for node in nodes {
                for key in ["id", "type", "name", "summary", "tags", "complexity"] {
                    assert!(
                        !node[key].is_null(),
                        "{language}: a node lacks {key}: {node}"
                    );
                }
                assert!(
                    ids.insert(node["id"].as_str().unwrap()),
                    "{language}: {} is there twice",
                    node["id"]
                );
            }
            for edge in edges {
                for end in ["source", "target"] {
                    assert!(
                        ids.contains(edge[end].as_str().unwrap()),
                        "{language}: an edge leads nowhere: {edge}"
                    );
                }
            }
            // Layers and tour stops only name nodes that exist.
            let named = graph["layers"]
                .as_array()
                .unwrap()
                .iter()
                .chain(graph["tour"].as_array().unwrap())
                .flat_map(|part| part["nodeIds"].as_array().unwrap().iter());
            for id in named {
                assert!(
                    ids.contains(id.as_str().unwrap()),
                    "{language}: {id} is not a node"
                );
            }
        });
    }
}

#[test]
fn the_offline_bundle_holds_every_view_and_never_the_folder_it_came_from() {
    with_fixture("bundle", "rust", |store, index, root| {
        let read = |path: &str| std::fs::read_to_string(root.join(path)).ok();
        let bundle = index.bundle(store, "sample", &read).unwrap();
        // Every box that can be opened leads to a view in the bundle.
        for view in bundle.views.values() {
            for node in &view.nodes {
                if let Some(opens) = &node.opens {
                    assert!(bundle.views.contains_key(opens), "{opens} is missing");
                }
            }
        }
        for question in &bundle.questions {
            assert!(
                bundle.views.contains_key(&question.view)
                    && bundle.nodes.contains_key(&question.node)
            );
        }
        assert!(!bundle.questions.is_empty() && !bundle.tour.steps.is_empty());
        let text = serde_json::to_string(&bundle).unwrap();
        let folder = root.canonicalize().unwrap();
        assert!(
            !text.contains(&*folder.parent().unwrap().to_string_lossy()),
            "the bundle shows where the project is stored"
        );
    });
}
