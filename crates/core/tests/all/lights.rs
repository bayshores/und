//! What the person explained, and what is lit because of it: on copies of
//! `fixtures/webapp` with the canned answer `good.json` stored.
//!
//! The person's sentence is their own data. The last tests check that it
//! is in `.und/understood.json` and in no text that an agent reads.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use rusqlite::Connection;
use und_core::catchup::{BadSentence, Understood, FEWEST_WORDS};
use und_core::explain::{
    apply_features, apply_update, apply_way, features_task, recipe_task, update_task, way_task,
    Explained,
};
use und_core::lights::{
    hashes_of, lights, minutes_for, say_out_loud, Lights, Mark, Next, Paragraph, Why,
};
use und_core::requests::{requests_in_store, Requests};
use und_core::store::Store;
use und_core::trail::{NewEvent, Trail, TrailEvent, TrailKind};
use und_core::trust::NotYours;
use und_core::view::GraphIndex;
use und_core::{scan, ScanOptions};

const UPLOAD: &str = "uploading-a-video";
const PAST: &str = "looking-at-past-scans";
const KEEP: &str = "keeping-scans-on-the-server";

/// A word nothing else in the project or in und's own texts has, so that
/// finding it anywhere means the sentence got there.
const MARK: &str = "zebrafruit";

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

fn answer(name: &str) -> String {
    fs::read_to_string(
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("tests/explain")
            .join(name),
    )
    .unwrap()
}

struct Project {
    work: PathBuf,
    root: PathBuf,
}

impl Project {
    fn new(test: &str) -> Project {
        let work = std::env::temp_dir().join(format!("und-lights-{test}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&work);
        let root = work.join("project");
        copy_folder(
            &PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/webapp"),
            &root,
        );
        let project = Project { work, root };
        project.scan();
        apply_features(&mut project.store(), &answer("good.json"), "Claude Code").unwrap();
        project
    }

    fn scan(&self) {
        scan(&ScanOptions {
            root: self.root.clone(),
            db_path: None,
            force: false,
        })
        .unwrap();
    }

    fn store(&self) -> Store {
        Store::open(&Store::default_path(&self.root)).unwrap()
    }

    fn index(&self) -> GraphIndex {
        GraphIndex::new(self.store().load_graph().unwrap())
    }

    fn explained(&self) -> Explained {
        self.store().explained().unwrap().unwrap()
    }

    fn requests(&self) -> Requests {
        requests_in_store(&self.index(), &self.store()).unwrap()
    }

    /// The person explains `key` in `sentence`, at `at_ms`, with the
    /// hashes of its functions as the map has them now.
    fn explain(&self, understood: &mut Understood, key: &str, sentence: &str, at_ms: i64) {
        let explained = self.explained();
        let feature = explained.features.iter().find(|f| f.key == key).unwrap();
        let hashes = hashes_of(&self.index(), feature);
        understood.explain_at(key, sentence, hashes, at_ms).unwrap();
    }

    fn lights(&self, understood: &Understood, trail: &[TrailEvent]) -> Lights {
        lights(
            &self.index(),
            &self.requests(),
            &self.explained(),
            understood,
            trail,
        )
    }

    fn paragraph(&self, understood: &Understood) -> Paragraph {
        let lights = self.lights(understood, &[]);
        say_out_loud(&self.index(), &self.explained(), &lights, understood)
    }

    /// Change the lines of `listScans` and scan again.
    fn change_list_scans(&self) {
        let api = self.root.join("src/api.ts");
        let text = fs::read_to_string(&api).unwrap();
        assert!(text.contains("limit = 10"));
        fs::write(&api, text.replace("limit = 10", "limit = 25")).unwrap();
        self.scan();
    }

    /// Makes the map look like one another person made.
    fn make_foreign(&self) {
        Connection::open(Store::default_path(&self.root))
            .unwrap()
            .execute(
                "UPDATE meta SET value = ?1 WHERE key = 'map_seal'",
                [&"ab".repeat(32)],
            )
            .unwrap();
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.work);
    }
}

fn edit(agent: &str, path: &str, at_ms: i64) -> TrailEvent {
    TrailEvent {
        id: at_ms,
        at_ms,
        session: "s1".to_string(),
        agent: agent.to_string(),
        kind: TrailKind::Edit,
        path: Some(path.to_string()),
        detail: None,
    }
}

fn no_hashes() -> BTreeMap<String, String> {
    BTreeMap::new()
}

#[test]
fn fewer_than_four_words_are_refused_and_nothing_is_kept() {
    let mut understood = Understood::default();
    for (sentence, words) in [
        ("", 0),
        ("   \n ", 0),
        ("it uploads", 2),
        // Signs are not words.
        ("it - - - uploads", 2),
        ("you pick a", 3),
    ] {
        let error = understood
            .explain_at(UPLOAD, sentence, no_hashes(), 1)
            .unwrap_err();
        assert_eq!(
            error.downcast_ref::<BadSentence>(),
            Some(&BadSentence::TooFewWords(words)),
            "{sentence:?}"
        );
    }
    assert!(understood.explanations.is_empty());
    assert_eq!(FEWEST_WORDS, 4);
    // Exactly four words are enough.
    understood
        .explain_at(UPLOAD, "you pick a video", no_hashes(), 1)
        .unwrap();
    assert_eq!(understood.explanations[UPLOAD].sentence, "you pick a video");

    // The words that tell the person why are plain sentences, with no
    // capital start and no colon.
    let said = |words: usize| BadSentence::TooFewWords(words).to_string();
    assert_eq!(said(0), "say at least 4 words about what it does");
    assert_eq!(
        said(1),
        "that is only 1 word, say at least 4 about what it does"
    );
    assert_eq!(
        said(2),
        "that is only 2 words, say at least 4 about what it does"
    );
    assert_eq!(
        BadSentence::TooLong.to_string(),
        "that is longer than 400 characters, say it a bit shorter"
    );
    let long = "word ".repeat(100);
    let error = understood
        .explain_at(PAST, &long, no_hashes(), 1)
        .unwrap_err();
    assert_eq!(
        error.downcast_ref::<BadSentence>(),
        Some(&BadSentence::TooLong)
    );
    assert!(!understood.explanations.contains_key(PAST));
}

#[test]
fn the_sentence_is_cleaned_of_control_signs_and_nothing_else() {
    let mut understood = Understood::default();
    understood
        .explain_at(
            UPLOAD,
            "  you pick\u{1b}[31m a\n\nvideo \u{202e}and it\u{7} goes up  ",
            no_hashes(),
            1,
        )
        .unwrap();
    assert_eq!(
        understood.explanations[UPLOAD].sentence,
        "you pick a video and it goes up"
    );
}

#[test]
fn a_map_that_is_not_the_persons_keeps_nothing() {
    let project = Project::new("foreign");
    let mut understood = Understood::default();
    project.explain(
        &mut understood,
        UPLOAD,
        "you pick a video and it goes up",
        1,
    );
    understood.save(&project.root).unwrap();
    assert_eq!(
        Understood::load(&project.root).unwrap().explanations.len(),
        1
    );

    project.make_foreign();
    let error = understood.save(&project.root).unwrap_err();
    assert!(error.is::<NotYours>(), "{error:#}");
    // What is in the file from before is not read from a map that is not
    // the person's.
    assert_eq!(
        Understood::load(&project.root).unwrap(),
        Understood::default()
    );
}

#[test]
fn an_explained_feature_is_lit_and_a_changed_function_goes_dim() {
    let project = Project::new("dim");
    let mut understood = Understood::default();
    assert_eq!(
        project.lights(&understood, &[]).lit_features,
        Vec::<String>::new()
    );
    project.explain(
        &mut understood,
        PAST,
        "the web app asks for scans and shows them",
        1_000,
    );

    let lit = project.lights(&understood, &[]);
    assert_eq!(lit.lit_features, [PAST]);
    assert!(lit.dim_functions.is_empty());
    for id in [
        "src/api.ts#listScans",
        "src/api.ts#getScan",
        "src/client.ts#getJson",
        "backend/app/api/scans.py#list_scans",
        "backend/app/api/scans.py#get_scan",
    ] {
        assert!(lit.lit_functions.contains(&id.to_string()), "{id} {lit:#?}");
    }
    // Nothing of another feature is lit, except where the two share it.
    assert!(!lit
        .lit_functions
        .contains(&"src/main.tsx#start".to_string()));
    // Its two requests are bridges.
    let bridges: Vec<(String, String)> = lit
        .lit_bridges
        .iter()
        .map(|b| (b.method.clone().unwrap_or_default(), b.path.clone()))
        .collect();
    assert!(!bridges.is_empty(), "{lit:#?}");
    assert!(bridges.iter().all(|(_, path)| path.starts_with("/scans")));

    // One function changes: only that one is dim, with the reason.
    project.change_list_scans();
    let dim = project.lights(&understood, &[]);
    assert_eq!(dim.lit_features, [PAST], "the feature stays explained");
    assert_eq!(dim.dim_functions.len(), 1, "{dim:#?}");
    assert_eq!(dim.dim_functions[0].id, "src/api.ts#listScans");
    assert_eq!(dim.dim_functions[0].feature, PAST);
    assert_eq!(dim.dim_functions[0].why, Why::Changed);
    assert_eq!(
        dim.dim_functions[0].why.words(),
        "changed since you understood it"
    );
    // The other function in the same file stays lit, though the file
    // changed.
    assert!(dim
        .lit_functions
        .contains(&"src/api.ts#getScan".to_string()));
    assert!(!dim
        .lit_functions
        .contains(&"src/api.ts#listScans".to_string()));
    // A bridge that starts in the dim function is not lit any more.
    assert!(dim.lit_bridges.len() < lit.lit_bridges.len(), "{dim:#?}");
    assert!(dim
        .lit_bridges
        .iter()
        .all(|b| b.from != "src/api.ts#listScans"));
}

#[test]
fn the_reason_names_the_agent_that_wrote_the_file_after_the_explanation() {
    let project = Project::new("agent");
    let mut understood = Understood::default();
    project.explain(
        &mut understood,
        PAST,
        "the web app asks for scans and shows them",
        1_000,
    );
    project.change_list_scans();

    let dim = |trail: &[TrailEvent]| project.lights(&understood, trail).dim_functions;
    // An edit of the file after the explanation names the agent.
    let named = dim(&[edit("claude-code", "src/api.ts", 2_000)]);
    assert_eq!(named.len(), 1);
    assert_eq!(named[0].why, Why::ChangedByAgent("Claude Code".to_string()));
    assert_eq!(
        named[0].why.words(),
        "Claude Code changed this since you understood it"
    );
    // The newest edit names the agent.
    let two = dim(&[
        edit("codex", "src/api.ts", 2_000),
        edit("claude-code", "src/api.ts", 3_000),
    ]);
    assert_eq!(two[0].why, Why::ChangedByAgent("Claude Code".to_string()));
    // An edit before the explanation, an edit of another file, and a read
    // of this file say nothing about who changed it.
    assert_eq!(
        dim(&[edit("claude-code", "src/api.ts", 900)])[0].why,
        Why::Changed
    );
    assert_eq!(
        dim(&[edit("claude-code", "src/client.ts", 2_000)])[0].why,
        Why::Changed
    );
    let mut read = edit("claude-code", "src/api.ts", 2_000);
    read.kind = TrailKind::Read;
    assert_eq!(dim(&[read])[0].why, Why::Changed);
    // The agent's name is shown as the person knows it.
    let other = dim(&[edit("my\u{1b}[31m  editor", "src/api.ts", 2_000)]);
    assert_eq!(
        other[0].why.words(),
        "my editor changed this since you understood it"
    );
}

#[test]
fn the_trail_gives_the_edits_after_a_time() {
    let project = Project::new("trail");
    let trail = Trail::of_project(&project.root).unwrap().unwrap();
    let event = |kind, path: &str| NewEvent {
        session: "s1".to_string(),
        agent: "claude-code".to_string(),
        kind,
        path: Some(path.to_string()),
        detail: None,
    };
    trail
        .record_at(&event(TrailKind::Edit, "src/old.ts"), 500)
        .unwrap();
    trail
        .record_at(&event(TrailKind::Read, "src/api.ts"), 2_000)
        .unwrap();
    trail
        .record_at(&event(TrailKind::Edit, "src/api.ts"), 2_500)
        .unwrap();
    let edits = trail.edits_since(1_000).unwrap();
    assert_eq!(edits.len(), 1);
    assert_eq!(edits[0].path.as_deref(), Some("src/api.ts"));

    // And they make the reason of a dim function.
    let mut understood = Understood::default();
    project.explain(
        &mut understood,
        PAST,
        "the web app asks for scans and shows them",
        1_000,
    );
    project.change_list_scans();
    let dim = project.lights(&understood, &edits).dim_functions;
    assert_eq!(dim[0].why, Why::ChangedByAgent("Claude Code".to_string()));
}

#[test]
fn an_unknown_hash_never_counts_as_changed() {
    let project = Project::new("unknown");
    // Explained when no function had a hash (a map from an older und).
    let mut understood = Understood::default();
    understood
        .explain_at(
            PAST,
            "the web app asks for scans and shows them",
            no_hashes(),
            1_000,
        )
        .unwrap();
    project.change_list_scans();
    let after = project.lights(&understood, &[edit("claude-code", "src/api.ts", 2_000)]);
    assert!(after.dim_functions.is_empty(), "{after:#?}");
    assert!(after
        .lit_functions
        .contains(&"src/api.ts#listScans".to_string()));

    // Explained with a hash for one function only: the others are never
    // changed, that one is.
    let mut understood = Understood::default();
    let mut hashes = no_hashes();
    hashes.insert("src/api.ts#listScans".to_string(), "0".repeat(32));
    understood
        .explain_at(
            PAST,
            "the web app asks for scans and shows them",
            hashes,
            1_000,
        )
        .unwrap();
    let after = project.lights(&understood, &[]);
    assert_eq!(after.dim_functions.len(), 1);
    assert_eq!(after.dim_functions[0].id, "src/api.ts#listScans");

    // A hash that the map has no more (an older map file): not changed.
    let mut understood = Understood::default();
    let mut hashes = no_hashes();
    hashes.insert("src/api.ts#listScans".to_string(), "0".repeat(32));
    understood
        .explain_at(
            PAST,
            "the web app asks for scans and shows them",
            hashes,
            1_000,
        )
        .unwrap();
    let store = project.store();
    drop(store);
    Connection::open(Store::default_path(&project.root))
        .unwrap()
        .execute("UPDATE nodes SET body_hash = NULL", [])
        .unwrap();
    let old_map = project.lights(&understood, &[]);
    assert!(old_map.dim_functions.is_empty(), "{old_map:#?}");
    assert!(!old_map.lit_functions.is_empty());
}

#[test]
fn a_hidden_or_gone_feature_is_neither_lit_nor_named() {
    let project = Project::new("hidden");
    let mut understood = Understood::default();
    project.explain(
        &mut understood,
        UPLOAD,
        &format!("you pick a {MARK} video"),
        1_000,
    );
    project.explain(
        &mut understood,
        KEEP,
        "the server keeps each scan for a while",
        1_000,
    );
    assert_eq!(
        project.lights(&understood, &[]).lit_features,
        [UPLOAD, KEEP]
    );

    // Hidden: not lit, not in the paragraph, not in its dim end. What the
    // person said stays in the file, for when they show it again.
    project.store().hide_feature(UPLOAD, true).unwrap();
    let hidden = project.lights(&understood, &[]);
    assert_eq!(hidden.lit_features, [KEEP]);
    assert_eq!(hidden.next.as_ref().map(|n| n.key.as_str()), Some(PAST));
    let text = project.paragraph(&understood).text();
    assert!(!text.contains(MARK), "{text}");
    assert!(!text.contains("uploading a video"), "{text}");
    assert!(understood.explanations.contains_key(UPLOAD));

    // Shown again: lit again.
    project.store().hide_feature(UPLOAD, false).unwrap();
    assert_eq!(
        project.lights(&understood, &[]).lit_features,
        [UPLOAD, KEEP]
    );

    // Gone from the map: the same. Its functions are not in the map.
    let explained = project.explained();
    let gone = Explained {
        features: explained
            .features
            .iter()
            .filter(|f| f.key != UPLOAD)
            .cloned()
            .collect(),
        gone: explained
            .features
            .iter()
            .filter(|f| f.key == UPLOAD)
            .cloned()
            .collect(),
        ..explained
    };
    let index = project.index();
    let lit = lights(&index, &project.requests(), &gone, &understood, &[]);
    assert_eq!(lit.lit_features, [KEEP]);
    let text = say_out_loud(&index, &gone, &lit, &understood).text();
    assert!(
        !text.contains(MARK) && !text.contains("uploading"),
        "{text}"
    );
}

#[test]
fn the_paragraph_for_none_one_and_two_lit_features() {
    let project = Project::new("paragraph");
    let mut understood = Understood::default();

    // None lit: und's sentence, then the dim end.
    let none = project.paragraph(&understood);
    assert_eq!(
        none.text(),
        "it has a web app made with React and a server made with FastAPI. \
         uploading a video, looking at past scans and keeping scans on the server aren't lit yet"
    );
    // The pieces are marked for the frame.
    let marks: Vec<(String, Mark)> = none
        .pieces
        .iter()
        .map(|p| (p.text.clone(), p.mark))
        .collect();
    assert!(
        marks
            .iter()
            .any(|(t, m)| t == "web app" && matches!(m, Mark::Part(_))),
        "{marks:?}"
    );
    assert!(marks
        .iter()
        .any(|(t, m)| t == "server" && matches!(m, Mark::Part(_))));
    assert!(marks.iter().any(|(t, m)| t == "React" && *m == Mark::Code));
    assert!(marks
        .iter()
        .any(|(t, m)| t == "FastAPI" && *m == Mark::Code));
    assert_eq!(
        none.pieces.last().map(|p| p.mark),
        Some(Mark::Dim),
        "the end is dim"
    );
    // und's own sentence is the one the overview says in the same voice.
    assert_eq!(
        none.pieces
            .iter()
            .take_while(|p| p.mark != Mark::Dim)
            .map(|p| p.text.as_str())
            .collect::<String>(),
        format!(
            "{}. ",
            project.index().summary_in(und_core::voice::Voice::Spoken)
        )
    );

    // One lit.
    project.explain(
        &mut understood,
        PAST,
        "the web app asks for scans and shows them",
        1,
    );
    let one = project.paragraph(&understood);
    assert_eq!(
        one.text(),
        "it has a web app made with React and a server made with FastAPI. \
         the web app asks for scans and shows them. \
         uploading a video and keeping scans on the server aren't lit yet"
    );
    assert!(one
        .pieces
        .iter()
        .any(|p| p.mark == Mark::Lit && p.text == "the web app asks for scans and shows them"));

    // Two lit: in the order of the recipe, not of the explaining. The
    // person's own full stop is not doubled.
    project.explain(
        &mut understood,
        UPLOAD,
        "you pick a video and the server keeps it.",
        2,
    );
    let two = project.paragraph(&understood);
    assert_eq!(
        two.text(),
        "it has a web app made with React and a server made with FastAPI. \
         you pick a video and the server keeps it. \
         the web app asks for scans and shows them. \
         keeping scans on the server isn't lit yet"
    );

    // All lit: no dim end, and the last sentence is as the person wrote it.
    project.explain(
        &mut understood,
        KEEP,
        "the server hands out a number for each scan.",
        3,
    );
    let all = project.paragraph(&understood);
    assert!(
        all.text()
            .ends_with("the server hands out a number for each scan."),
        "{}",
        all.text()
    );
    assert!(all.pieces.iter().all(|p| p.mark != Mark::Dim));
}

#[test]
fn the_person_is_asked_to_light_the_lead_first_and_the_walk_takes_whole_minutes() {
    let project = Project::new("next");
    let mut understood = Understood::default();
    // No way is stored yet: one minute.
    assert_eq!(
        project.lights(&understood, &[]).next,
        Some(Next {
            key: UPLOAD.to_string(),
            minutes: 1
        })
    );

    // The lead has a way of 3 stops: 45 seconds, rounded to 1 minute.
    apply_way(
        &mut project.store(),
        UPLOAD,
        &answer("way-uploading-a-video.json"),
    )
    .unwrap();
    assert_eq!(project.lights(&understood, &[]).next.unwrap().minutes, 1);

    // The lead lit: the first feature in the recipe that is not.
    project.explain(
        &mut understood,
        UPLOAD,
        "you pick a video and the server keeps it",
        1,
    );
    assert_eq!(
        project.lights(&understood, &[]).next,
        Some(Next {
            key: PAST.to_string(),
            minutes: 1
        })
    );
    project.explain(
        &mut understood,
        PAST,
        "the web app asks for scans and shows them",
        2,
    );
    project.explain(
        &mut understood,
        KEEP,
        "the server hands out a number for each scan",
        3,
    );
    assert_eq!(project.lights(&understood, &[]).next, None);

    // 15 seconds a stop, to whole minutes, at least 1.
    assert_eq!(minutes_for(0), 1);
    assert_eq!(minutes_for(6), 2);
    assert_eq!(minutes_for(8), 2);
    assert_eq!(minutes_for(10), 3);
}

/// Every text an agent is given or `und pack` prints, for a project where
/// the person's sentence is stored, must be free of it. The check looks
/// for a word that only the sentence has, so that a changed or a cut copy
/// of the sentence is found too.
#[test]
fn the_sentence_is_in_no_task_for_an_agent() {
    let project = Project::new("tasks");
    let sentence = format!("you pick a {MARK} video and the server keeps it");
    let mut understood = Understood::default();
    project.explain(&mut understood, UPLOAD, &sentence, 1);
    project.explain(
        &mut understood,
        PAST,
        &format!("the {MARK} web app asks for scans"),
        2,
    );
    understood.save(&project.root).unwrap();

    // The test is not empty: the sentence is where it belongs.
    let kept = fs::read_to_string(project.root.join(".und/understood.json")).unwrap();
    assert!(kept.contains(MARK), "{kept}");
    assert_eq!(
        Understood::load(&project.root).unwrap().explanations[UPLOAD].sentence,
        sentence
    );

    let no_mark = |what: &str, text: &str| {
        assert!(
            !text.to_lowercase().contains(MARK),
            "the person's sentence is in the {what}"
        );
        assert!(!text.contains(&sentence), "{what}");
    };
    let index = project.index();
    let store = project.store();
    let requests = project.requests();
    no_mark(
        "features task",
        &features_task(&index, &requests, &store).unwrap().text,
    );
    for key in [UPLOAD, PAST, KEEP] {
        no_mark(
            "way task",
            &way_task(&index, &store, &project.root, key).unwrap().text,
        );
    }
    // The update task is for a feature whose file changed.
    project.change_list_scans();
    let (index, store) = (project.index(), project.store());
    let stale = update_task(&index, &store, &project.root, PAST).unwrap();
    assert!(
        stale.text.contains("listScans"),
        "the update task is a real one"
    );
    no_mark("update task", &stale.text);
    no_mark(
        "recipe task",
        &recipe_task(&store, "draw it like a subway map")
            .unwrap()
            .text,
    );
    // Nor in what an answer is stored from: the stored features hold
    // nothing the person said.
    let json: String = store
        .features()
        .unwrap()
        .iter()
        .map(|f| format!("{} {} {:?}", f.name, f.about, f.body))
        .collect();
    no_mark("stored features", &json);
    // An update stores an answer and leaves the sentence where it is.
    apply_update(
        &mut project.store(),
        PAST,
        &answer("update-looking-at-past-scans.json"),
    )
    .unwrap();
    assert_eq!(
        Understood::load(&project.root).unwrap().explanations.len(),
        2,
        "storing an answer does not touch what the person said"
    );
}

#[test]
fn an_old_file_keeps_its_marks_and_a_new_one_is_ignored_by_an_older_und() {
    let project = Project::new("old");
    let root = &project.root;
    let file = root.join(".und/understood.json");

    // A file as an und without explanations writes it.
    let mut old = Understood::default();
    old.know("src/a.ts", "h1");
    old.caught_up(42, Some("abc".to_string()));
    old.save(root).unwrap();
    let text = fs::read_to_string(&file).unwrap();
    assert!(!text.contains("explanations"), "{text}");
    let read = Understood::load(root).unwrap();
    assert!(read.explanations.is_empty());
    assert_eq!(read.known["src/a.ts"], "h1");
    assert_eq!(read.seen_event, 42);

    // The marks stay when an explanation is added, and the new field is
    // the only difference to the old file.
    let mut understood = read;
    project.explain(
        &mut understood,
        UPLOAD,
        "you pick a video and the server keeps it",
        7,
    );
    understood.save(root).unwrap();
    let new = fs::read_to_string(&file).unwrap();
    let value: serde_json::Value = serde_json::from_str(&new).unwrap();
    let mut without = value.clone();
    without.as_object_mut().unwrap().remove("explanations");
    let before: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!(without, before, "only the new field was added");
    let again = Understood::load(root).unwrap();
    assert_eq!(again, understood);
    assert_eq!(again.known["src/a.ts"], "h1");
    assert_eq!(again.seen_event, 42);

    // An older und reads the file with a struct that has the old fields
    // only. Its derive has no `deny_unknown_fields`, so the new field is
    // skipped; this is the same shape, written out.
    #[derive(Debug, serde::Deserialize)]
    struct OlderUnderstood {
        #[serde(default)]
        seen_event: i64,
        #[serde(default)]
        seen_commit: Option<String>,
        #[serde(default)]
        known: BTreeMap<String, String>,
        #[serde(default)]
        map: Option<String>,
    }
    let older: OlderUnderstood = serde_json::from_str(&new).unwrap();
    assert_eq!(older.seen_event, 42);
    assert_eq!(older.seen_commit.as_deref(), Some("abc"));
    assert_eq!(older.known["src/a.ts"], "h1");
    assert!(older.map.is_some());
}
