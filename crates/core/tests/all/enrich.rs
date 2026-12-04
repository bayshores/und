//! The whole path of an AI description: plan, work list, answer, cache.

use std::fs;
use std::path::{Path, PathBuf};

use rusqlite::Connection;
use serde_json::json;
use und_core::enrich::{apply, apply_lesson, lesson_of, Lesson, Plan, Segment};
use und_core::explain::Refused;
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
    let work = crate::own_file::own_path("enrich");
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

/// Write a project of 26 files: a program and three sets of files that
/// use each other in a ring, too many for one view, so the map groups them.
fn write_rings(project: &Path) {
    let src = project.join("src");
    fs::create_dir_all(&src).unwrap();
    fs::write(
        src.join("main.ts"),
        "import { a0 } from \"./a0\";\nimport { b0 } from \"./b0\";\nimport { c0 } from \"./c0\";\nexport function main() { a0(); b0(); c0(); }\n",
    )
    .unwrap();
    for (set, size) in [("a", 10), ("b", 10), ("c", 5)] {
        for n in 0..size {
            let next = (n + 1) % size;
            fs::write(
                src.join(format!("{set}{n}.ts")),
                format!("import {{ {set}{next} }} from \"./{set}{next}\";\nexport function {set}{n}() {{ {set}{next}(); }}\n"),
            )
            .unwrap();
        }
    }
}

#[test]
fn groups_of_files_get_names_that_are_checked_and_kept() {
    let work = crate::own_file::own_path("groups");
    let _ = fs::remove_dir_all(&work);
    let project = work.join("rings");
    write_rings(&project);
    let db_path = work.join("graph.db");

    let first = plan(&project, &db_path, None);
    assert!(first.groups >= 3, "{} groups", first.groups);
    assert_eq!(first.groups_named, 0);
    assert_eq!(first.group_list.len(), first.groups);
    assert!(first.group_tokens > 0);
    // The work list names every group once, by its key, with its files.
    let prompt = first.group_prompt().unwrap();
    for group in &first.group_list {
        assert_eq!(prompt.matches(&format!("## {}", group.key)).count(), 1);
        assert!(prompt.contains(&group.files[0].0));
    }

    // The project's part comes first; the groups of files after it.
    assert!(first.group_list[0].key.starts_with("part:"));
    let keys: Vec<&str> = first.group_list[1..]
        .iter()
        .map(|g| g.key.as_str())
        .collect();
    let answer = format!(
        r#"{{"groups":[
            {{"key":"{}","name":"Order handling","about":"They pass an order from one step to the next."}},
            {{"key":"{}","name":"Order handling"}},
            {{"key":"{}","name":"transcript.rs"}},
            {{"key":"{}","name":"A name that is far too long to fit on a box"}},
            {{"key":"nothing","name":"Ghosts"}}
        ]}}"#,
        keys[0], keys[1], keys[1], keys[2]
    );
    let mut store = Store::open(&db_path).unwrap();
    let report = apply(&mut store, &project, &answer).unwrap();
    assert_eq!(report.groups, 1);
    let reasons: Vec<&str> = report
        .rejected
        .iter()
        .map(|(_, reason)| reason.as_str())
        .collect();
    assert_eq!(reasons.len(), 4, "{reasons:?}");
    assert!(reasons[0].contains("already called"));
    assert!(reasons[1].contains("file name"));
    assert!(reasons[2].contains("too long"));
    assert!(reasons[3].contains("no group"));

    // A new plan asks only for the groups that still have no name.
    let second = plan(&project, &db_path, None);
    assert_eq!(second.groups_named, 1);
    assert_eq!(second.group_list.len(), first.groups - 1);
    assert!(second.group_list.iter().all(|group| group.key != keys[0]));
    let _ = fs::remove_dir_all(&work);
}

#[test]
fn file_hash_and_lesson_of_verify_disk_content_json_and_ownership() {
    let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/typescript");
    let work = crate::own_file::own_path("lesson-of");
    let _ = fs::remove_dir_all(&work);
    let project = work.join("shop");
    copy_folder(&fixture, &project);
    let db_path = work.join("graph.db");

    scan(&ScanOptions {
        root: project.clone(),
        db_path: Some(db_path.clone()),
        force: false,
    })
    .unwrap();

    let mut store = Store::open(&db_path).unwrap();
    let path = "src/lib/math.ts";
    let disk_bytes = fs::read(project.join(path)).unwrap();
    let expected_hash = blake3::hash(&disk_bytes).to_hex().to_string();
    assert_eq!(store.file_hash(path).unwrap(), Some(expected_hash.clone()));
    assert_eq!(store.file_hash("src/no-such-file.ts").unwrap(), None);

    // No lesson stored yet.
    assert_eq!(lesson_of(&store, &project, path).unwrap(), None);

    // Store a valid lesson through `apply_lesson` and read it back with `lesson_of`.
    let text = String::from_utf8(disk_bytes.clone()).unwrap();
    let line_count = text.lines().count() as u32;
    let answer = json!({
        "lessons": [{
            "path": format!("./{path}"),
            "segments": [
                {"from": 1, "to": 1, "text": "\u{1b}[31mFirst\u{1b}[0m   line."},
                {"from": 2, "to": line_count, "text": "The rest of the math helpers."}
            ]
        }]
    });
    let stored = apply_lesson(&mut store, &project, path, &answer.to_string()).unwrap();
    let expected = Lesson {
        path: path.to_string(),
        parts: vec![
            Segment {
                from: 1,
                to: 1,
                text: "First line.".to_string(),
            },
            Segment {
                from: 2,
                to: line_count,
                text: "The rest of the math helpers.".to_string(),
            },
        ],
        text: text.clone(),
    };
    assert_eq!(stored, expected);
    assert_eq!(
        lesson_of(&store, &project, path).unwrap(),
        Some(expected.clone())
    );

    // Path escaping `root` returns `None` even if rows exist in SQLite.
    let outside = work.join("outside.ts");
    fs::write(&outside, "export const x = 1;\n").unwrap();
    let outside_hash = blake3::hash(b"export const x = 1;\n").to_hex().to_string();
    {
        let conn = Connection::open(&db_path).unwrap();
        conn.execute(
            "INSERT INTO files (path, hash, lang, facts) VALUES (?1, ?2, 'typescript', '{}')",
            ["../outside.ts", outside_hash.as_str()],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO lessons (path, hash, lesson) VALUES (?1, ?2, ?3)",
            [
                "../outside.ts",
                outside_hash.as_str(),
                r#"[{"from":1,"to":1,"text":"Escapes root."}]"#,
            ],
        )
        .unwrap();
    }
    assert_eq!(lesson_of(&store, &project, "../outside.ts").unwrap(), None);

    // Malformed JSON in the `lessons` table reads as `None`.
    store
        .save_lesson(path, &expected_hash, "not valid json")
        .unwrap();
    assert_eq!(lesson_of(&store, &project, path).unwrap(), None);

    // Valid JSON that fails `check_lesson` (overlapping or past EOF) reads as `None`.
    let overlapping = serde_json::to_string(&vec![
        Segment {
            from: 1,
            to: 2,
            text: "First.".to_string(),
        },
        Segment {
            from: 2,
            to: line_count,
            text: "Overlaps.".to_string(),
        },
    ])
    .unwrap();
    store
        .save_lesson(path, &expected_hash, &overlapping)
        .unwrap();
    assert_eq!(lesson_of(&store, &project, path).unwrap(), None);

    let past_eof = serde_json::to_string(&vec![Segment {
        from: 1,
        to: line_count + 5,
        text: "Too far.".to_string(),
    }])
    .unwrap();
    store.save_lesson(path, &expected_hash, &past_eof).unwrap();
    assert_eq!(lesson_of(&store, &project, path).unwrap(), None);

    // Restore a valid lesson, then verify disk hash mismatch and missing file return `None`.
    apply_lesson(&mut store, &project, path, &answer.to_string()).unwrap();
    assert!(lesson_of(&store, &project, path).unwrap().is_some());

    fs::write(project.join(path), format!("{text}\n// changed\n")).unwrap();
    assert_eq!(lesson_of(&store, &project, path).unwrap(), None);

    fs::remove_file(project.join(path)).unwrap();
    assert_eq!(lesson_of(&store, &project, path).unwrap(), None);

    // Non-UTF-8 bytes matching the stored hash still return `None`.
    let bad_utf8: &[u8] = &[0xff, 0xfe, b'\n'];
    let bad_hash = blake3::hash(bad_utf8).to_hex().to_string();
    fs::write(project.join(path), bad_utf8).unwrap();
    Connection::open(&db_path)
        .unwrap()
        .execute(
            "UPDATE files SET hash = ?1 WHERE path = ?2",
            [&bad_hash, path],
        )
        .unwrap();
    store
        .save_lesson(
            path,
            &bad_hash,
            r#"[{"from":1,"to":1,"text":"Cannot decode."}]"#,
        )
        .unwrap();
    assert_eq!(lesson_of(&store, &project, path).unwrap(), None);

    // Restore original file and valid lesson, then verify unowned/foreign store returns `None`.
    fs::write(project.join(path), &disk_bytes).unwrap();
    Connection::open(&db_path)
        .unwrap()
        .execute(
            "UPDATE files SET hash = ?1 WHERE path = ?2",
            [&expected_hash, path],
        )
        .unwrap();
    apply_lesson(&mut store, &project, path, &answer.to_string()).unwrap();
    assert!(lesson_of(&store, &project, path).unwrap().is_some());

    Connection::open(&db_path)
        .unwrap()
        .execute(
            "UPDATE meta SET value = ?1 WHERE key = 'map_seal'",
            [&"ab".repeat(32)],
        )
        .unwrap();
    let foreign = Store::open(&db_path).unwrap();
    assert!(!foreign.is_mine());
    assert_eq!(lesson_of(&foreign, &project, path).unwrap(), None);

    let _ = fs::remove_dir_all(&work);
}

#[test]
fn apply_lesson_stores_only_target_file_and_refuses_bad_answers() {
    let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/typescript");
    let work = crate::own_file::own_path("apply-lesson");
    let _ = fs::remove_dir_all(&work);
    let project = work.join("shop");
    copy_folder(&fixture, &project);
    let db_path = work.join("graph.db");

    scan(&ScanOptions {
        root: project.clone(),
        db_path: Some(db_path.clone()),
        force: false,
    })
    .unwrap();

    let mut store = Store::open(&db_path).unwrap();
    let target = "src/lib/math.ts";
    let other = "src/app.ts";

    // An answer that also carries summaries and another file's lesson stores
    // ONLY the target file's lesson.
    let mixed = format!(
        "Here you go:\n```json\n{}\n```",
        json!({
            "summaries": [{"path": other, "summary": "Should not be stored."}],
            "lessons": [
                {
                    "path": other,
                    "segments": [{"from": 1, "to": 1, "text": "Other file."}]
                },
                {
                    "path": target,
                    "segments": [{"from": 1, "to": 2, "text": "Math helpers."}]
                }
            ]
        })
    );
    let saved = apply_lesson(&mut store, &project, target, &mixed).unwrap();
    assert_eq!(saved.path, target);
    assert_eq!(saved.parts.len(), 1);
    assert_eq!(saved.parts[0].text, "Math helpers.");
    assert!(lesson_of(&store, &project, target).unwrap().is_some());
    assert_eq!(lesson_of(&store, &project, other).unwrap(), None);
    assert!(store.summaries().unwrap().is_empty());

    // Single-file JSON shape (`{"path": ..., "segments": [...]}` or `{"segments": [...]}`) works too.
    let direct = json!({
        "path": target,
        "segments": [{"from": 1, "to": 1, "text": "Direct shape."}]
    });
    let updated = apply_lesson(&mut store, &project, target, &direct.to_string()).unwrap();
    assert_eq!(updated.parts[0].text, "Direct shape.");

    // Refused answers hold `Refused` and leave the stored lesson unchanged.
    for bad in [
        "no json at all".to_string(),
        json!({"lessons": [{"path": other, "segments": [{"from": 1, "to": 1, "text": "Wrong file."}]}]}).to_string(),
        json!({"path": other, "segments": [{"from": 1, "to": 1, "text": "Wrong file."}]}).to_string(),
        json!({"lessons": [{"path": target, "segments": [{"from": 1, "to": 9999, "text": "Past EOF."}]}]}).to_string(),
        json!({"lessons": [{"path": target, "segments": [{"from": 1, "to": 2, "text": "x".repeat(501)}]}]}).to_string(),
        json!({"lessons": [{"path": target, "segments": []}]}).to_string(),
    ] {
        let error = apply_lesson(&mut store, &project, target, &bad).unwrap_err();
        assert!(error.is::<Refused>(), "expected Refused for {bad}, got {error}");
    }
    assert_eq!(
        lesson_of(&store, &project, target).unwrap().unwrap().parts[0].text,
        "Direct shape."
    );

    // Unknown file path is an error.
    assert!(apply_lesson(&mut store, &project, "src/missing.ts", &direct.to_string()).is_err());

    let _ = fs::remove_dir_all(&work);
}
