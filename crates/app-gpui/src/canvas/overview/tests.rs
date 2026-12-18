use und_core::extract::extract;
use und_core::lang::{classify, FileClass};
use und_core::resolve::{build_graph, ProjectFile};
use und_core::view::GraphIndex;

use super::graph::tell_same_names_apart;
use super::prose::{clean_story_bullet, link_words, split_clean_sentences, strip_trailing_parens};
use super::{OverviewPartCard, StoryBeatKind, StoryKeyFile, StoryState, STORY_STOP_COUNT};

fn sample_story_state() -> StoryState {
    let sources = [
        (
            "ui/package.json",
            r#"{"name":"web-ui","dependencies":{"react":"19.0.0","vite":"6.0.0"}}"#,
        ),
        (
            "ui/src/main.tsx",
            "import { App } from './App';\nexport function start() { return <App />; }\n",
        ),
        (
            "ui/src/App.tsx",
            "import { loadMap } from './api';\nexport function App() { return loadMap(); }\n",
        ),
        (
            "ui/src/api.ts",
            "export async function loadMap() { return fetch('/api/map'); }\n",
        ),
        (
            "backend/pyproject.toml",
            "[project]\nname = \"scanner\"\ndependencies = [\"fastapi\"]\n",
        ),
        (
            "backend/app/main.py",
            "from fastapi import FastAPI\nfrom .scanner import scan_repo\napp = FastAPI()\n@app.get('/api/map')\ndef get_map():\n    return scan_repo()\n",
        ),
        (
            "backend/app/scanner.py",
            "def scan_repo():\n    return {'files': 6}\n",
        ),
        (
            "README.md",
            "UnderstandAnything maps real code connections so newcomers can explore any folder.\n",
        ),
    ];

    let files: Vec<ProjectFile> = sources
        .iter()
        .map(|(path, src)| {
            let class = classify(path).unwrap_or(FileClass::Document);
            let facts = match class {
                FileClass::Code(_, g) => Some(extract(g, src).unwrap()),
                _ => None,
            };
            ProjectFile {
                path: path.to_string(),
                class,
                facts,
                loc: Some(src.lines().count() as u32),
            }
        })
        .collect();

    let graph = build_graph(std::path::Path::new("/sample"), &files).graph;
    let index = GraphIndex::new(graph);
    let overview = index.overview();
    StoryState::from_project("UnderstandAnything", &index, &overview, 70)
}

#[test]
fn builds_six_stops_with_explicit_code_files_and_clean_copy() {
    let state = sample_story_state();
    assert_eq!(state.total_steps(), STORY_STOP_COUNT);
    assert_eq!(state.step_number(), 1);

    // Ensure zero banned glyphs exist across all titles, subtitles, explanations, and summary.
    let banned = [
        '\u{2014}', '\u{00B7}', '\u{25CF}', '\u{25A1}', '\u{2190}', '\u{2192}', '\u{21B5}',
    ];
    for stop in &state.stops {
        for ch in banned {
            assert!(
                !stop.title.contains(ch),
                "banned char in title: {}",
                stop.title
            );
            assert!(
                !stop.short_subtitle.contains(ch),
                "banned char in subtitle: {}",
                stop.short_subtitle
            );
            assert!(
                !stop.explanation.contains(ch),
                "banned char in explanation: {}",
                stop.explanation
            );
        }
        assert!(!stop.title.contains("01"));
        assert!(!stop.title.contains("->"));
        assert!(!stop.title.contains("<-"));
    }
}

#[test]
fn the_stop_about_the_parts_counts_the_code_and_the_other_files() {
    let state = sample_story_state();
    let parts = &state.stops[1].explanation;
    // The sample has 5 files of code, 2 settings files and a README.
    // The rest is named once, at the end of what the stop says.
    assert!(
        parts.ends_with(". there are 8 files in all, 5 of them code and 3 documents or settings"),
        "{parts}"
    );
    assert_eq!(parts.matches("of them code").count(), 1, "{parts}");
}

#[test]
fn two_key_files_with_the_same_plain_name_are_told_apart() {
    let file = |id: &str, role: &str, part: &str| StoryKeyFile {
        id: id.to_string(),
        plain_role: role.to_string(),
        file_name: id.rsplit('/').next().unwrap().to_string(),
        part_name: part.to_string(),
        icon_path: None,
    };
    let names = |mut files: Vec<StoryKeyFile>| -> Vec<String> {
        tell_same_names_apart(&mut files);
        files.into_iter().map(|file| file.plain_role).collect()
    };
    // In two parts: the part says which is which. The name that is
    // there once stays as it is.
    assert_eq!(
        names(vec![
            file("ui/src/main.tsx", "App Entry", "Web app"),
            file("ui/src/view.ts", "View", "Web app"),
            file("cli/src/main.rs", "App Entry", "Command line"),
        ]),
        ["App Entry · Web app", "View", "App Entry · Command line"]
    );
    // In one part: the file's name does.
    assert_eq!(
        names(vec![
            file("ui/src/main.tsx", "App Entry", "Web app"),
            file("ui/src/index.tsx", "App Entry", "Web app"),
        ]),
        ["App Entry · main.tsx", "App Entry · index.tsx"]
    );
    // The same file name in one part: the path does.
    assert_eq!(
        names(vec![
            file("ui/a/main.tsx", "App Entry", "Web app"),
            file("ui/b/main.tsx", "App Entry", "Web app"),
        ]),
        ["App Entry · ui/a/main.tsx", "App Entry · ui/b/main.tsx"]
    );
}

#[test]
fn the_line_of_a_link_says_how_two_parts_are_linked_and_holds_no_timing() {
    assert_eq!(link_words(true, 4), "they talk with web requests");
    assert_eq!(link_words(false, 1), "1 place in the code connects them");
    assert_eq!(link_words(false, 12), "12 places in the code connect them");
}

#[test]
fn no_stop_of_a_story_lists_the_same_key_file_name_twice() {
    let state = sample_story_state();
    for stop in &state.stops {
        let mut names: Vec<&str> = stop
            .key_files
            .iter()
            .map(|file| file.plain_role.as_str())
            .collect();
        let all = names.len();
        names.sort();
        names.dedup();
        assert_eq!(names.len(), all, "{}: {:?}", stop.title, stop.key_files);
    }
}

#[test]
fn story_step_navigation_clamps_cleanly() {
    let mut state = sample_story_state();
    assert!(!state.prev_step());
    assert_eq!(state.step_number(), 1);

    assert!(state.next_step());
    assert_eq!(state.step_number(), 2);

    state.go_to_step(5);
    assert_eq!(state.step_number(), 6);
    assert!(!state.next_step());
    assert_eq!(state.step_number(), 6);

    state.go_to_step(99);
    assert_eq!(state.step_number(), 6);

    assert!(state.prev_step());
    assert_eq!(state.step_number(), 5);
}

#[test]
fn step_6_thirty_second_summary_formats_three_clean_bullets() {
    let state = sample_story_state();
    assert_eq!(state.summary.bullets.len(), 3);
    for bullet in &state.summary.bullets {
        assert!(!bullet.trim().is_empty());
        assert!(!bullet.contains('`'));
        assert!(!bullet.contains('\u{2014}'));
        assert!(!bullet.contains('\u{00B7}'));
    }
    let formatted = state.format_30s_summary();
    assert!(formatted.starts_with("UnderstandAnything in 30 seconds\n- "));
    assert_eq!(formatted.matches("\n- ").count(), 3);
}

#[test]
fn strips_parenthetical_tags() {
    assert_eq!(
        strip_trailing_parens("Desktop app (crates/app-gpui)"),
        "Desktop app"
    );
    assert_eq!(strip_trailing_parens("Code Scanner"), "Code Scanner");
}

#[test]
fn sentence_splitter_preserves_filenames_and_decimals() {
    let sentences = split_clean_sentences(
        "When it runs, main.rs reads the graph in 0.07s. Then App.tsx renders the screen.",
    );
    assert_eq!(sentences.len(), 2);
    assert_eq!(
        sentences[0],
        "When it runs, main.rs reads the graph in 0.07s."
    );
    assert_eq!(sentences[1], "Then App.tsx renders the screen.");
}

#[test]
fn cleans_robotic_notebook_and_folder_boilerplate_into_plain_lowercase_copy() {
    let parts = vec![
        OverviewPartCard {
            id: "layer:notebook".to_string(),
            name: "notebook".to_string(),
            preview_files: Vec::new(),
        },
        OverviewPartCard {
            id: "layer:modules".to_string(),
            name: "modules/".to_string(),
            preview_files: Vec::new(),
        },
    ];

    assert_eq!(
        clean_story_bullet(
            "This is your group repo for your final project for COGS108.",
            "Group036_FA26",
            &parts
        ),
        "this is your group repo for your final project for COGS108"
    );
    let b2 = clean_story_bullet(
        "It has a notebook made with Jupyter and code in modules/.",
        "Group036_FA26",
        &parts,
    );
    assert!(
        !b2.contains("code in modules/"),
        "must strip robotic `code in modules/` phrasing: {b2:?}"
    );
    assert!(
        b2.starts_with("it "),
        "must lowercase sentence start: {b2:?}"
    );

    let b3 = clean_story_bullet(
        "modules/ starts in modules/superstar_moves.py.",
        "Group036_FA26",
        &parts,
    );
    assert_eq!(b3, "the modules code starts in superstar_moves.py");

    // Regression: multiple inline `"code in X/"` phrases and earlier
    // non-folder `"code in ..."` text must all be rewritten cleanly.
    let b4 = clean_story_bullet(
        "It explains code in plain English, code in modules/, and code in scripts/.",
        "Group036_FA26",
        &parts,
    );
    assert_eq!(
        b4,
        "it explains code in plain English, supporting code in modules, and supporting code in scripts"
    );
}

#[test]
fn offline_story_beats_have_expected_typed_beat_kinds() {
    let state = sample_story_state();
    assert_eq!(
        state.stops.first().unwrap().beat_kind,
        StoryBeatKind::Overview
    );
    assert_eq!(
        state.stops.last().unwrap().beat_kind,
        StoryBeatKind::Summary
    );
    for middle in &state.stops[1..state.stops.len() - 1] {
        assert_eq!(middle.beat_kind, StoryBeatKind::Structural);
    }
}
