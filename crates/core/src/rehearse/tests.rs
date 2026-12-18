use std::collections::BTreeSet;

use super::exact::{filename_gives_away, mentions, symbol_gives_away};
use super::*;
use crate::explain::{Arrangement, Explained, Feature, FeatureBody, FeatureStage, Recipe};
use crate::plain::test_index;

fn reader_for<'a>(sources: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> Option<String> + 'a {
    move |path: &str| {
        sources
            .iter()
            .find(|(p, _)| *p == path)
            .map(|(_, s)| (*s).to_string())
    }
}

fn make_feature(
    key: &str,
    name: &str,
    about: &str,
    fns: &[&str],
    file_list: &[&str],
    stages: Vec<FeatureStage>,
) -> Feature {
    Feature {
        key: key.to_string(),
        name: name.to_string(),
        about: about.to_string(),
        place: 0,
        body: FeatureBody {
            functions: fns.iter().map(|s| (*s).to_string()).collect(),
            requests: Vec::new(),
            way: Vec::new(),
            notes: Vec::new(),
            stages,
        },
        agent: "Claude Code".to_string(),
        made_at: 0,
        run: 1,
        files: file_list.iter().map(|s| (*s).to_string()).collect(),
        stale_files: Vec::new(),
        edited: Vec::new(),
        hidden: false,
        gone: false,
    }
}

fn explained_from(features: Vec<Feature>) -> Explained {
    let order: Vec<String> = features.iter().map(|f| f.key.clone()).collect();
    let lead = order.first().cloned().unwrap_or_default();
    Explained {
        agent: "Claude Code".to_string(),
        summary: "a sample app".to_string(),
        features,
        recipe: Recipe {
            arrangement: Arrangement::Strips,
            order,
            lead,
            home: Default::default(),
            show: Vec::new(),
            ways: Default::default(),
        },
        hidden: Vec::new(),
        gone: Vec::new(),
        recipe_edited: Vec::new(),
    }
}

#[test]
fn names_are_matched_as_whole_words() {
    assert!(mentions("let x = save(1);", "save"));
    assert!(mentions("self.save()", "save"));
    assert!(!mentions("let x = save_all(1);", "save"));
    assert!(!mentions("autosave()", "save"));
}

#[test]
fn the_same_seed_shuffles_the_same_way() {
    let mut a: Vec<u32> = (0..20).collect();
    let mut b = a.clone();
    Rng::new(7).shuffle(&mut a);
    Rng::new(7).shuffle(&mut b);
    assert_eq!(a, b);
    assert_ne!(a, (0..20).collect::<Vec<u32>>());
}

#[test]
fn detects_tautological_filename_giveaways() {
    assert!(filename_gives_away(
        "RehearsePanel",
        "ui/src/RehearsePanel.tsx"
    ));
    assert!(filename_gives_away("Store.save", "src/store.rs"));
    assert!(filename_gives_away(
        "layout_territory",
        "src/layout_territory.rs"
    ));
    assert!(!filename_gives_away("add", "src/math.ts"));
    assert!(!filename_gives_away("Circle.area", "src/shapes.ts"));
}

#[test]
fn distinct_files_mode_maps_every_choice_to_a_unique_file_and_skips_tautologies() {
    let sources = [
        (
            "src/RehearsePanel.tsx",
            "import { fetchQuiz } from './api';\nexport function RehearsePanel() { return fetchQuiz(); }\n",
        ),
        (
            "src/api.ts",
            "import { cleanText } from './format';\nexport function fetchQuiz() { return cleanText('ok'); }\nexport function fetchSummary() { return 's'; }\n",
        ),
        (
            "src/format.ts",
            "export function cleanText(x: string) { return x; }\nexport function padText(x: string) { return x; }\n",
        ),
        (
            "src/theme.ts",
            "export function palette() { return '#fff'; }\n",
        ),
        (
            "src/router.ts",
            "export function navigate() { return '/'; }\n",
        ),
    ];
    let index = test_index(&sources);
    let read = reader_for(&sources);

    let mut total = 0;
    for seed in 1..=10 {
        let qs = index.rehearse_distinct_files(5, seed, &read);
        total += qs.len();
        for q in &qs {
            // Never ask "Which file holds `RehearsePanel`?" when the file is `RehearsePanel.tsx`.
            if q.kind == "defined_in" {
                assert!(
                    !q.prompt.contains("RehearsePanel"),
                    "tautological prompt leaked: {}",
                    q.prompt
                );
            }
            let files_seen: BTreeSet<&str> = q
                .choices
                .iter()
                .map(|c| c.file.as_deref().expect("choice maps to a file"))
                .collect();
            assert_eq!(
                files_seen.len(),
                q.choices.len(),
                "duplicate file choices in {:?}",
                q.choices
            );
        }
    }
    assert!(total > 0);
}

#[test]
fn distractors_prefer_distinct_plain_roles_and_fall_back_when_scarce() {
    // Many colliding `scans.ts` files (all plain role "scans"), plus 3
    // distinct roles (`visual theme`, `route map`, `data store`).
    let rich_sources = [
        (
            "web/scans.ts",
            "import { saveScan } from '../db/store';\nexport function startScan() { return saveScan(); }\n",
        ),
        ("db/store.ts", "export function saveScan() { return 1; }\n"),
        ("api/scans.ts", "export function listScans() { return []; }\n"),
        (
            "worker/scans.ts",
            "export function queueScan() { return 0; }\n",
        ),
        (
            "mobile/scans.ts",
            "export function captureScan() { return 2; }\n",
        ),
        ("cli/scans.ts", "export function printScan() { return 3; }\n"),
        (
            "src/theme.ts",
            "export function palette() { return '#fff'; }\n",
        ),
        (
            "src/router.ts",
            "export function navigate() { return '/'; }\n",
        ),
        (
            "src/config.ts",
            "export function loadSettings() { return {}; }\n",
        ),
    ];
    let index = test_index(&rich_sources);
    let read = reader_for(&rich_sources);

    let mut checked = 0;
    for seed in 1..=20 {
        for q in index.rehearse_distinct_files(5, seed, &read) {
            let roles: BTreeSet<String> = q
                .choices
                .iter()
                .map(|c| {
                    let file = c.file.as_deref().unwrap();
                    let idx = index.node_index(file).unwrap();
                    crate::plain::plain_role_for_file(&index.nodes()[idx]).to_ascii_lowercase()
                })
                .collect();
            assert_eq!(
                roles.len(),
                q.choices.len(),
                "expected distinct plain roles across choices (seed {seed}): {:?} -> {:?}",
                q.choices,
                roles
            );
            checked += 1;
        }
    }
    assert!(checked > 0);

    // Fallback case: fewer than 3 distinct distractor roles exist, so
    // colliding roles are still used rather than dropping the question.
    let scarce_sources = [
        (
            "a/scans.ts",
            "import { runBeta } from '../b/scans';\nexport function runAlpha() { return runBeta(); }\n",
        ),
        ("b/scans.ts", "export function runBeta() { return 1; }\n"),
        ("c/scans.ts", "export function runGamma() { return 2; }\n"),
        ("d/scans.ts", "export function runDelta() { return 3; }\n"),
        (
            "src/router.ts",
            "export function navigate() { return '/'; }\n",
        ),
    ];
    let scarce_index = test_index(&scarce_sources);
    let scarce_read = reader_for(&scarce_sources);
    let qs = scarce_index.rehearse_distinct_files(5, 1, &scarce_read);
    assert!(
        !qs.is_empty(),
        "should fall back to colliding roles when fewer than 3 distinct roles exist"
    );
    assert!(qs.iter().all(|q| q.choices.len() == 4));
}

#[test]
fn rehearse_with_explained_blends_concept_questions_with_four_unique_choices() {
    let sources = [
        (
            "src/upload.ts",
            "import { saveFile } from './storage';\nexport function uploadVideo() { return saveFile('v'); }\n",
        ),
        (
            "src/storage.ts",
            "export function saveFile(name: string) { return name; }\n",
        ),
        (
            "src/history.ts",
            "export function listScans() { return []; }\n",
        ),
        (
            "src/auth.ts",
            "export function checkLogin() { return true; }\n",
        ),
        (
            "src/settings.ts",
            "export function loadTheme() { return 'dark'; }\n",
        ),
        (
            "src/share.ts",
            "export function shareLink() { return 'https://example.com'; }\n",
        ),
    ];
    let index = test_index(&sources);
    let read = reader_for(&sources);

    let explained = explained_from(vec![
        make_feature(
            "uploading-a-video",
            "uploading a video",
            "sends your recorded video to storage",
            &["src/upload.ts#uploadVideo", "src/storage.ts#saveFile"],
            &["src/upload.ts", "src/storage.ts"],
            vec![
                FeatureStage {
                    title: "picking the video".to_string(),
                    summary: "reads the video you chose".to_string(),
                    functions: vec!["src/upload.ts#uploadVideo".to_string()],
                    stop_range: (0, 0),
                },
                FeatureStage {
                    title: "saving the file".to_string(),
                    summary: "writes the video into storage".to_string(),
                    functions: vec!["src/storage.ts#saveFile".to_string()],
                    stop_range: (0, 0),
                },
            ],
        ),
        make_feature(
            "viewing-past-scans",
            "viewing past scans",
            "lists every scan you saved before",
            &["src/history.ts#listScans"],
            &["src/history.ts"],
            vec![],
        ),
        make_feature(
            "signing-in",
            "signing in",
            "checks whether you are allowed in",
            &["src/auth.ts#checkLogin"],
            &["src/auth.ts"],
            vec![],
        ),
        make_feature(
            "picking-a-theme",
            "picking a theme",
            "loads your chosen color theme",
            &["src/settings.ts#loadTheme"],
            &["src/settings.ts"],
            vec![],
        ),
        make_feature(
            "sharing-a-link",
            "sharing a link",
            "creates a public share link",
            &["src/share.ts#shareLink"],
            &["src/share.ts"],
            vec![],
        ),
    ]);

    let qs = index.rehearse_distinct_files_with_explained(Some(&explained), 6, 42, &read);
    assert_eq!(
        qs.len(),
        6,
        "should fill full round without short truncation"
    );
    let kinds: BTreeSet<&str> = qs.iter().map(|q| q.kind).collect();
    assert!(
        kinds.contains("feature_part"),
        "expected feature_part in {kinds:?}"
    );
    assert!(
        kinds.contains("next_stage"),
        "expected next_stage in {kinds:?}"
    );
    assert!(
        kinds.contains("hub_impact"),
        "expected hub_impact in {kinds:?}"
    );

    for q in &qs {
        assert_eq!(
            q.choices.len(),
            4,
            "every question must have 4 choices: {q:?}"
        );
        let unique_ids: BTreeSet<&str> = q.choices.iter().map(|c| c.id.as_str()).collect();
        let unique_labels: BTreeSet<String> =
            q.choices.iter().map(|c| c.label.to_lowercase()).collect();
        let unique_files: BTreeSet<&str> =
            q.choices.iter().filter_map(|c| c.file.as_deref()).collect();
        assert_eq!(unique_ids.len(), 4, "duplicate choice ids in {q:?}");
        assert_eq!(unique_labels.len(), 4, "duplicate choice labels in {q:?}");
        assert_eq!(unique_files.len(), 4, "duplicate choice files in {q:?}");
        assert!(
            index.node_index(&q.node).is_some(),
            "Question::node must be a real GraphIndex node id: {q:?}"
        );
        if q.kind == "feature_part" {
            let right_id = &q.choices[q.answer].id;
            assert_eq!(
                q.explanation.matches(right_id.as_str()).count(),
                1,
                "feature_part explanation must not repeat {right_id}: {}",
                q.explanation
            );
        }
    }

    // None explained falls back cleanly to standard rehearse_distinct_files.
    let fallback = index.rehearse_distinct_files_with_explained(None, 5, 42, &read);
    let plain = index.rehearse_distinct_files(5, 42, &read);
    assert_eq!(fallback, plain);
}

#[test]
fn hub_impact_excludes_transitively_affected_features_from_distractors() {
    // Chain: ui.ts -> service.ts -> db.ts (transitive dependency on db.ts).
    let sources = [
        (
            "src/ui.ts",
            "import { runQuery } from './service';\nexport function showPage() { return runQuery(); }\n",
        ),
        (
            "src/service.ts",
            "import { readRow } from './db';\nexport function runQuery() { return readRow(); }\n",
        ),
        ("src/db.ts", "export function readRow() { return 1; }\n"),
        ("src/auth.ts", "export function login() { return true; }\n"),
        (
            "src/theme.ts",
            "export function colors() { return '#000'; }\n",
        ),
        ("src/share.ts", "export function copy() { return 'ok'; }\n"),
    ];
    let index = test_index(&sources);
    let read = reader_for(&sources);

    let explained = explained_from(vec![
        make_feature(
            "showing-data",
            "showing data",
            "renders rows from the service",
            &["src/ui.ts#showPage"],
            &["src/ui.ts"],
            vec![],
        ),
        make_feature(
            "querying-rows",
            "querying rows",
            "reads database records",
            &["src/service.ts#runQuery", "src/db.ts#readRow"],
            &["src/service.ts", "src/db.ts"],
            vec![],
        ),
        make_feature(
            "signing-in",
            "signing in",
            "checks user login",
            &["src/auth.ts#login"],
            &["src/auth.ts"],
            vec![],
        ),
        make_feature(
            "picking-colors",
            "picking colors",
            "loads color palette",
            &["src/theme.ts#colors"],
            &["src/theme.ts"],
            vec![],
        ),
        make_feature(
            "sharing-links",
            "sharing links",
            "copies a share link",
            &["src/share.ts#copy"],
            &["src/share.ts"],
            vec![],
        ),
    ]);

    for seed in 1..=10 {
        let qs = index.rehearse_distinct_files_with_explained(Some(&explained), 6, seed, &read);
        for q in qs
            .iter()
            .filter(|q| q.kind == "hub_impact" && q.node == "src/db.ts")
        {
            for (idx, choice) in q.choices.iter().enumerate() {
                if idx != q.answer {
                    assert_ne!(
                        choice.label, "showing data",
                        "transitively affected feature must not be a wrong choice: {q:?}"
                    );
                    assert_ne!(
                        choice.label, "querying rows",
                        "directly affected feature must not be a wrong choice: {q:?}"
                    );
                }
            }
        }
    }
}

#[test]
fn rejects_trivially_guessable_symbol_trivia_and_filters_boilerplate_files() {
    // Name-matching giveaways are rejected.
    assert!(symbol_gives_away("GraphIndex.searchEngine", "SearchEngine"));
    assert!(symbol_gives_away("createParser", "Parser"));
    assert!(symbol_gives_away("Store.save", "save_all"));
    assert!(!symbol_gives_away("getScan", "getJson"));
    assert!(!symbol_gives_away("start", "createScan"));

    let sources = [
        ("backend/app/__init__.py", ""),
        ("backend/app/api/__init__.py", ""),
        ("src/lib/index.ts", "export * from './math';\n"),
        (
            "src/graph.ts",
            "import { SearchEngine } from './engine';\nimport { formatNode } from './format';\nexport class GraphIndex {\n  searchEngine() { return SearchEngine(); }\n  renderSummary() { return formatNode('a'); }\n}\n",
        ),
        (
            "src/engine.ts",
            "export function SearchEngine() { return 1; }\n",
        ),
        (
            "src/format.ts",
            "export function formatNode(x: string) { return x; }\n",
        ),
        (
            "src/lib/math.ts",
            "export function add(a: number, b: number) { return a + b; }\n",
        ),
        (
            "src/theme.ts",
            "export function palette() { return '#000'; }\n",
        ),
        (
            "src/router.ts",
            "export function navigate() { return '/'; }\n",
        ),
    ];
    let index = test_index(&sources);
    let read = reader_for(&sources);

    let mut total = 0;
    for seed in 1..=12 {
        for q in index
            .rehearse(10, seed, &read)
            .into_iter()
            .chain(index.rehearse_distinct_files(10, seed, &read))
        {
            total += 1;
            // No boilerplate marker or empty barrel may appear in node or choices.
            for path in std::iter::once(q.node.as_str())
                .chain(q.choices.iter().map(|c| c.id.as_str()))
                .chain(q.choices.iter().filter_map(|c| c.file.as_deref()))
            {
                assert!(
                    !path.ends_with("__init__.py") && !path.ends_with("src/lib/index.ts"),
                    "boilerplate file leaked into quiz question: {q:?}"
                );
            }
            // Never ask trivially guessable `searchEngine -> SearchEngine`.
            if matches!(q.kind, "calls" | "called_by") {
                assert!(
                    !(q.prompt.contains("searchEngine")
                        && q.choices[q.answer].label == "SearchEngine"),
                    "trivially guessable symbol-trivia leaked: {q:?}"
                );
            }
        }
    }
    assert!(total > 0);
}

#[test]
fn zero_ai_quiz_prioritizes_architectural_questions_on_webapp_fixture() {
    let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/webapp");
    let db_path = std::env::temp_dir().join(format!("und-quiz-arch-{}.db", std::process::id()));
    let _ = std::fs::remove_file(&db_path);
    let report = crate::scan(&crate::ScanOptions {
        root: root.clone(),
        db_path: Some(db_path.clone()),
        force: true,
    })
    .unwrap();
    let index = GraphIndex::new(
        crate::store::Store::open(&report.db_path)
            .unwrap()
            .load_graph()
            .unwrap(),
    );
    let read = |path: &str| std::fs::read_to_string(root.join(path)).ok();

    let qs = index.rehearse_distinct_files(6, 1, &read);
    assert!(!qs.is_empty());
    // Must include architectural questions (`part_bridge` or `entry_point`) before AI runs.
    assert!(
        qs.iter()
            .any(|q| matches!(q.kind, "part_bridge" | "entry_point" | "hub_dependents")),
        "expected architectural questions before AI runs: {qs:?}"
    );
    // Zero `__init__.py` or `index.html` choices on webapp!
    for q in &qs {
        for choice in &q.choices {
            let file = choice.file.as_deref().unwrap_or("");
            assert!(
                !file.ends_with("__init__.py") && !file.ends_with("index.html"),
                "unrendered boilerplate file leaked into webapp quiz choice: {q:?}"
            );
        }
    }

    for suffix in ["", "-wal", "-shm"] {
        let _ = std::fs::remove_file(format!("{}{suffix}", db_path.display()));
    }
}
