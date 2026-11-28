//! The whole path of an AI description: plan, work list, answer, cache.

use std::fs;
use std::path::{Path, PathBuf};

use und_core::enrich::{apply, Plan};
use und_core::store::Store;
use und_core::view::GraphIndex;
use und_core::{scan, ScanOptions};

fn copy_folder(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_folder(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), target).unwrap();
        }
    }
}

/// Scan the project and plan the descriptions that are still missing.
fn plan(project: &Path, db_path: &Path, budget: Option<usize>) -> Plan {
    scan(&ScanOptions {
        root: project.to_path_buf(),
        db_path: Some(db_path.to_path_buf()),
        force: false,
    })
    .unwrap();
    let store = Store::open(db_path).unwrap();
    let index = GraphIndex::new(store.load_graph().unwrap());
    let hashes = store.file_hashes().unwrap();
    index.enrich_plan(hashes.keys(), budget)
}

#[test]
fn descriptions_are_planned_stored_and_asked_again_only_after_a_change() {
    let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/typescript");
    let work = std::env::temp_dir().join(format!("und-enrich-{}", std::process::id()));
    let _ = fs::remove_dir_all(&work);
    let project = work.join("shop");
    copy_folder(&fixture, &project);
    let db_path = work.join("graph.db");

    // 6 source files. The test file needs no description. `math.ts` has
    // only a comment on its function, which does not describe the file.
    let first = plan(&project, &db_path, None);
    assert_eq!(first.source_files, 6);
    assert_eq!(first.skipped, 1);
    assert_eq!(first.pending, 5);
    assert_eq!(first.batches.len(), 1, "a small project is one AI call");
    assert!(first.input_tokens > 0 && first.output_tokens > 0);

    // The work list names every pending file and shows headers, not code.
    let prompt = first.batches[0].prompt();
    for file in &first.batches[0].files {
        assert!(prompt.contains(&format!("## {}", file.path)));
    }
    assert!(prompt.contains("class Circle extends Shape { constructor, area, show }"));
    assert!(
        !prompt.contains("return add(this.radius"),
        "the code itself is not sent"
    );

    // A small budget keeps the file most others use and leaves the rest.
    let whole = first.input_tokens + first.output_tokens;
    let small = plan(&project, &db_path, Some(whole - 150));
    assert!(small.input_tokens + small.output_tokens <= whole - 150);
    assert!(small.left_out > 0 && small.left_out < small.pending);
    assert_eq!(small.pending, 5);

    // An answer the way an AI gives it: wrapped in a code fence, with one
    // path that does not exist and one description that is too long.
    let mut entries: Vec<String> = first.batches[0]
        .files
        .iter()
        .map(|file| {
            format!(
                "{{\"path\":\"./{}\",\"summary\":\"Describes  {}.\"}}",
                file.path, file.path
            )
        })
        .collect();
    entries.push("{\"path\":\"src/ghost.ts\",\"summary\":\"Not a real file.\"}".to_string());
    let long = "x".repeat(400);
    entries[0] = format!(
        "{{\"path\":\"{}\",\"summary\":\"{long}\"}}",
        first.batches[0].files[0].path
    );
    let answer = format!(
        "Here are the descriptions:\n```json\n{{\"summaries\":[{}]}}\n```",
        entries.join(",")
    );

    let report = apply(&mut Store::open(&db_path).unwrap(), &project, &answer).unwrap();
    assert_eq!(report.stored, 4);
    assert_eq!(report.rejected.len(), 2);

    let second = plan(&project, &db_path, None);
    assert_eq!((second.from_ai, second.pending), (4, 1));

    // The stored description is on the file's node, as one clean line.
    let graph = Store::open(&db_path).unwrap().load_graph().unwrap();
    let described = &first.batches[0].files[1].path;
    let node = graph
        .nodes
        .iter()
        .find(|node| &node.id == described)
        .unwrap();
    assert_eq!(
        node.summary.as_deref(),
        Some(format!("Describes {described}.").as_str())
    );

    // Changing a file makes its description out of date: it is pending again.
    let changed = project.join(described);
    let text = fs::read_to_string(&changed).unwrap();
    fs::write(&changed, format!("{text}\nexport const EXTRA = 1;\n")).unwrap();
    let third = plan(&project, &db_path, None);
    assert_eq!((third.from_ai, third.pending), (3, 2));

    fs::remove_dir_all(&work).unwrap();
}
