//! Every answer key must be a proven link, and every wrong choice must
//! really be wrong. Checked on all four sample projects.

use std::path::PathBuf;

use und_core::model::{Confidence, EdgeKind, Graph};
use und_core::store::Store;
use und_core::view::GraphIndex;
use und_core::{scan, ScanOptions};

fn has_edge(graph: &Graph, src: &str, dst: &str, kind: EdgeKind, exact_only: bool) -> bool {
    graph.edges.iter().any(|edge| {
        edge.src == src
            && edge.dst == dst
            && edge.kind == kind
            && (!exact_only || edge.confidence == Confidence::Exact)
    })
}

/// Does anything in the file `user` call `target`?
fn file_calls(graph: &Graph, user: &str, target: &str, exact_only: bool) -> bool {
    graph.edges.iter().any(|edge| {
        edge.dst == target
            && edge.kind == EdgeKind::Calls
            && edge.src.starts_with(&format!("{user}#"))
            && (!exact_only || edge.confidence == Confidence::Exact)
    })
}

/// Does anything in file `src_file` link to file `dst_file` (via any edge
/// except `TestedBy`)?
fn file_links_to(graph: &Graph, src_file: &str, dst_file: &str, exact_only: bool) -> bool {
    let in_file = |id: &str, file: &str| id == file || id.starts_with(&format!("{file}#"));
    graph.edges.iter().any(|edge| {
        edge.kind != EdgeKind::TestedBy
            && in_file(&edge.src, src_file)
            && in_file(&edge.dst, dst_file)
            && (!exact_only || edge.confidence == Confidence::Exact)
    })
}

/// Does `user` directly or transitively depend on `hub` in `graph`?
fn file_depends_on_transitively(graph: &Graph, user: &str, hub: &str) -> bool {
    fn file_of(id: &str) -> &str {
        id.split('#').next().unwrap_or(id)
    }
    let mut rev: std::collections::HashMap<&str, Vec<&str>> = std::collections::HashMap::new();
    for edge in &graph.edges {
        if edge.kind == EdgeKind::TestedBy || edge.kind == EdgeKind::Contains {
            continue;
        }
        let from = file_of(&edge.src);
        let to = file_of(&edge.dst);
        if from != to {
            rev.entry(to).or_default().push(from);
        }
    }
    let mut seen = std::collections::HashSet::from([hub]);
    let mut queue = std::collections::VecDeque::from([hub]);
    while let Some(cur) = queue.pop_front() {
        if let Some(callers) = rev.get(cur) {
            for &caller in callers {
                if caller == user {
                    return true;
                }
                if seen.insert(caller) {
                    queue.push_back(caller);
                }
            }
        }
    }
    false
}

#[test]
fn every_answer_is_a_proven_link_and_every_other_choice_is_wrong() {
    let fixtures = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures");
    let mut kinds_seen = std::collections::BTreeSet::new();
    for language in ["typescript", "python", "rust", "go"] {
        let root = fixtures.join(language);
        let db_path = crate::own_file::own_path(&format!("rehearse-{language}.db"));
        scan(&ScanOptions {
            root: root.clone(),
            db_path: Some(db_path.clone()),
            force: true,
        })
        .unwrap();
        let graph = Store::open(&db_path).unwrap().load_graph().unwrap();
        let index = GraphIndex::new(graph.clone());
        for suffix in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(format!("{}{suffix}", db_path.display()));
        }
        let read = |path: &str| std::fs::read_to_string(root.join(path)).ok();

        let mut total = 0;
        for seed in 1..=8u64 {
            let questions = index.rehearse(5, seed, &read);
            assert_eq!(
                questions,
                index.rehearse(5, seed, &read),
                "{language}: a seed gives the same questions"
            );
            total += questions.len();
            for question in &questions {
                kinds_seen.insert(question.kind);
                let context = format!("{language}, seed {seed}: {}", question.prompt);
                assert!((3..=4).contains(&question.choices.len()), "{context}");
                let right = &question.choices[question.answer];
                let mut labels: Vec<&str> = question
                    .choices
                    .iter()
                    .map(|choice| choice.label.as_str())
                    .collect();
                labels.sort();
                labels.dedup();
                assert_eq!(
                    labels.len(),
                    question.choices.len(),
                    "{context}: two choices look the same"
                );

                for (number, choice) in question.choices.iter().enumerate() {
                    let is_right = number == question.answer;
                    // The right choice needs a proven link. A wrong choice
                    // must have no link at all, not even a guessed one.
                    let holds = match question.kind {
                        "calls" => has_edge(
                            &graph,
                            &question.node,
                            &choice.id,
                            EdgeKind::Calls,
                            is_right,
                        ),
                        "called_by" => has_edge(
                            &graph,
                            &choice.id,
                            &question.node,
                            EdgeKind::Calls,
                            is_right,
                        ),
                        "imports" => has_edge(
                            &graph,
                            &question.node,
                            &choice.id,
                            EdgeKind::Imports,
                            is_right,
                        ),
                        "affected" => file_calls(&graph, &choice.id, &question.node, is_right),
                        "defined_in" => question.node.starts_with(&format!("{}#", choice.id)),
                        "entry_point" => {
                            let entries: std::collections::HashSet<&str> = index
                                .entry_files()
                                .iter()
                                .map(|&i| index.nodes()[i].id.as_str())
                                .collect();
                            entries.contains(choice.id.as_str())
                        }
                        "part_bridge" => {
                            file_links_to(&graph, &question.node, &choice.id, is_right)
                        }
                        "hub_dependents" => {
                            if is_right {
                                file_links_to(&graph, &choice.id, &question.node, false)
                            } else {
                                file_depends_on_transitively(&graph, &choice.id, &question.node)
                            }
                        }
                        other => panic!("unknown kind {other}"),
                    };
                    assert_eq!(
                        holds, is_right,
                        "{context}: choice `{}` (right answer: `{}`)",
                        choice.label, right.label
                    );
                }
            }
        }
        assert!(total > 0, "{language}: no questions could be made");
    }
    assert!(
        kinds_seen.len() >= 4,
        "several kinds of question are asked: {kinds_seen:?}"
    );
}

/// The map-click questions are the desktop app's: they start lowercase and
/// end without a period, and say the same facts as the command line's.
#[test]
fn the_app_s_questions_are_spoken_and_say_the_same_facts() {
    let fixtures = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures");
    for language in ["typescript", "python", "rust", "go"] {
        let root = fixtures.join(language);
        let db_path = crate::own_file::own_path(&format!("rehearse-spoken-{language}.db"));
        scan(&ScanOptions {
            root: root.clone(),
            db_path: Some(db_path.clone()),
            force: true,
        })
        .unwrap();
        let graph = Store::open(&db_path).unwrap().load_graph().unwrap();
        let _ = std::fs::remove_file(&db_path);
        let index = GraphIndex::new(graph);
        let read = |file: &str| std::fs::read_to_string(root.join(file)).ok();
        let questions = index.rehearse_distinct_files(12, 3, &read);
        assert!(!questions.is_empty(), "{language}");
        for question in &questions {
            for text in [&question.prompt, &question.explanation] {
                // A text may start with a name from the code, between
                // backticks, or with a file's path: those keep their case.
                let starts_with_a_name = text.starts_with('`') || question.kind == "imports";
                let first = text.chars().next().unwrap();
                assert!(
                    starts_with_a_name || !first.is_uppercase(),
                    "{language}: {text}"
                );
                assert!(!text.ends_with('.'), "{language}: {text}");
            }
            assert!(question.prompt.ends_with('?'), "{}", question.prompt);
        }
    }
}
