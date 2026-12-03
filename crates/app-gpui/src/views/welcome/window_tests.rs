//! Tests that open the main window in memory, with no screen, and press
//! keys and click in it (GPUI's `test-support`). They check what a person
//! could before only check by hand: that each tab can be used with the
//! keyboard alone, and that a click on a block does what the hint under
//! the picture says.
//!
//! Nothing is drawn that can be looked at, so these tests check what the
//! window knows after a key or a click, not how it looks.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use gpui::{Entity, Modifiers, TestAppContext, VisualTestContext};

use super::*;
use crate::canvas::ways_in::WayKey;
use crate::config::TestConfigFolder;
use crate::state::QuizSecondTry;
use crate::theme::AppSettings;

/// A small project on disk: eight code files that use each other.
struct SampleProject {
    root: PathBuf,
}

impl SampleProject {
    fn new(name: &str) -> Self {
        let root =
            std::env::temp_dir().join(format!("und-window-test-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let files = [
            ("package.json", "{ \"name\": \"sample\" }\n"),
            (
                "src/main.ts",
                "import { show } from './ui';\nimport { load } from './data';\nexport function start() { show(load()); }\n",
            ),
            (
                "src/ui.ts",
                "import { format } from './format';\nimport { color } from './theme';\nexport function show(rows: string[]) { return rows.map(format).map(color); }\n",
            ),
            (
                "src/data.ts",
                "import { format } from './format';\nimport { read } from './store';\nexport function load() { return [format(read())]; }\n",
            ),
            (
                "src/store.ts",
                "import { parse } from './parse';\nexport function read() { return parse('a'); }\n",
            ),
            (
                "src/parse.ts",
                "export function parse(text: string) { return text.trim(); }\n",
            ),
            (
                "src/format.ts",
                "export function format(text: string) { return text.trim(); }\n",
            ),
            (
                "src/theme.ts",
                "import { names } from './names';\nexport function color(text: string) { return names() + text; }\n",
            ),
            ("src/names.ts", "export function names() { return 'blue'; }\n"),
        ];
        for (path, text) in files {
            let file = root.join(path);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, text).unwrap();
        }
        Self { root }
    }

    /// The same project kept with Git: one commit, then one more function
    /// in `src/format.ts` that is not committed.
    fn with_a_change(name: &str) -> Self {
        let project = Self::new(name);
        let git = |args: &[&str]| {
            let done = Command::new("git")
                .args(["-c", "user.name=Test", "-c", "user.email=test@example.com"])
                .args(args)
                .current_dir(&project.root)
                .output()
                .expect("git is installed");
            assert!(done.status.success(), "git {args:?} failed");
        };
        git(&["init", "-q"]);
        git(&["add", "-A"]);
        git(&["commit", "-q", "-m", "First version"]);
        let file = project.root.join("src/format.ts");
        let mut text = std::fs::read_to_string(&file).unwrap();
        text.push_str(
            "export function shout(text: string) { return format(text).toUpperCase(); }\n",
        );
        std::fs::write(file, text).unwrap();
        project
    }

    /// A copy of `fixtures/webapp`, the project of the canned answers of
    /// `crates/core/tests/explain/`.
    fn fixture_webapp(name: &str) -> Self {
        let root =
            std::env::temp_dir().join(format!("und-window-test-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let repository = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
        crate::canvas::parts::sample::copy_folder(&repository.join("fixtures/webapp"), &root);
        Self { root }
    }

    /// A web app with its own server, as on board A1
    /// (`canvas::parts::sample`).
    fn web_app_and_server(name: &str) -> Self {
        let root =
            std::env::temp_dir().join(format!("und-window-test-{name}-{}", std::process::id()));
        crate::canvas::parts::sample::write(&root);
        Self { root }
    }

    fn path(&self) -> &Path {
        &self.root
    }
}

impl Drop for SampleProject {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

/// Lets the window's own work run: timers, the reading of the project,
/// and a redraw.
fn step(cx: &mut VisualTestContext) {
    cx.update(|window, _| window.refresh());
    cx.executor().advance_clock(Duration::from_millis(40));
    cx.run_until_parked();
}

/// Runs the window until `done` holds. Fails with `what` when it never does.
fn wait_for(
    window: &Entity<ShellWindow>,
    cx: &mut VisualTestContext,
    what: &str,
    done: impl Fn(&ShellWindow) -> bool,
) {
    for _ in 0..400 {
        if window.read_with(cx, |window, _| done(window)) {
            return;
        }
        step(cx);
        // The camera's glide and Git run on the real clock.
        std::thread::sleep(Duration::from_millis(5));
    }
    panic!("never happened: {what}");
}

/// Opens the main window on the project and waits until its map is read.
fn open_window<'a>(
    project: &SampleProject,
    less_motion: bool,
    cx: &'a mut TestAppContext,
) -> (Entity<ShellWindow>, &'a mut VisualTestContext) {
    cx.update(|cx| {
        let _ = crate::assets::load_bundled_fonts(cx);
        let settings = AppSettings {
            less_motion,
            ..AppSettings::default()
        };
        cx.set_global(ThemeStore::new(settings, ThemeMode::Dark, false));
        crate::register_menus(cx);
    });
    let path = project.path().to_path_buf();
    let (window, cx) = cx.add_window_view(|window, cx| {
        ShellWindow::new(Some(path), false, LaunchOverrides::default(), window, cx)
    });
    wait_for(&window, cx, "the project opens", |window| {
        window.project.is_some()
    });
    (window, cx)
}

/// Waits until the building stands still, so that a block is where the
/// last drawing put it.
fn let_the_building_settle(window: &Entity<ShellWindow>, cx: &mut VisualTestContext) {
    step(cx);
    wait_for(window, cx, "the building stands still", |window| {
        window.stack.is_settled() && !window.stack.keeps_moving(true)
    });
    step(cx);
}

fn tab(window: &Entity<ShellWindow>, cx: &mut VisualTestContext) -> ActiveTab {
    window.read_with(cx, |window, _| window.project.as_ref().unwrap().active_tab)
}

/// The file whose code shows: in the tray of the picture, else in the
/// sheet of the building.
fn selected(window: &Entity<ShellWindow>, cx: &mut VisualTestContext) -> Option<String> {
    window.read_with(cx, |window, _| {
        window
            .parts
            .block_code_path()
            .or_else(|| window.project.as_ref().unwrap().selected_file_id.clone())
    })
}

/// Every tab, used with the keyboard alone.
fn use_every_tab_with_the_keyboard(less_motion: bool, cx: &mut TestAppContext) {
    let _config = TestConfigFolder::new();
    let project = SampleProject::with_a_change(if less_motion { "keys-less" } else { "keys" });
    let (window, cx) = open_window(&project, less_motion, cx);
    assert_eq!(
        crate::platform::reduce_motion_enabled(),
        less_motion || crate::platform::system_reduce_motion()
    );

    // Cmd with a number changes the tab (Ctrl on Windows and Linux:
    // "secondary" is the one of the two that the computer uses).
    for (keys, shown) in [
        ("secondary-2", ActiveTab::Story),
        ("secondary-3", ActiveTab::Quiz),
        ("secondary-4", ActiveTab::Changes),
        ("secondary-1", ActiveTab::Map),
    ] {
        cx.simulate_keystrokes(keys);
        assert_eq!(tab(&window, cx), shown, "after {keys}");
    }

    // Map: an arrow key selects a file.
    assert_eq!(selected(&window, cx), None);
    cx.simulate_keystrokes("right");
    let first = selected(&window, cx).expect("an arrow key selects a file");
    // The start file is alone on its floor: Down goes to the floor below.
    cx.simulate_keystrokes("down");
    let second = selected(&window, cx).expect("the next arrow key selects a file");
    assert_ne!(first, second, "the arrow key moves on");

    // Map: Enter opens the selected file in the editor. (In a test no
    // editor is started: `platform::open_in_editor`.)
    cx.simulate_keystrokes("enter");
    let notice = window.read_with(cx, |window, _| {
        window.project.as_ref().unwrap().notice_message.clone()
    });
    assert!(
        notice
            .as_deref()
            .is_some_and(|notice| notice.starts_with(&format!("opened {second}:1"))),
        "{notice:?}"
    );

    // Map: Tab goes to a file that the selected one uses.
    cx.simulate_keystrokes("secondary-1");
    let uses_one = window.read_with(cx, |window, _| {
        let proj = window.project.as_ref().unwrap();
        proj.index
            .node_detail(&second)
            .is_some_and(|detail| detail.uses.iter().any(|used| !used.test))
    });
    cx.simulate_keystrokes("tab");
    let after_tab = selected(&window, cx).expect("a file stays selected");
    assert_eq!(
        after_tab != second,
        uses_one,
        "Tab follows a link when there is one"
    );

    // Map: Escape takes the selection away.
    cx.simulate_keystrokes("escape");
    assert_eq!(selected(&window, cx), None);

    // Map: O gives the arrow keys to the list, and Enter picks its row.
    cx.simulate_keystrokes("o");
    let at = window.read_with(cx, |window, _| {
        assert!(window.list_keys);
        window.stack.cursor.clone()
    });
    assert!(at.is_some(), "the list has a row the keys are at");
    cx.simulate_keystrokes("down");
    let below = window.read_with(cx, |window, _| window.stack.cursor.clone());
    assert_ne!(at, below, "Down moves to the next row");
    cx.simulate_keystrokes("enter");
    assert_eq!(selected(&window, cx), below, "Enter selects the row's file");
    assert!(!window.read_with(cx, |window, _| window.list_keys));

    // Map: F lays the map flat, and F again stands it up.
    cx.simulate_keystrokes("escape");
    cx.simulate_keystrokes("f");
    assert!(window.read_with(cx, |window, _| window.map_flat));
    cx.simulate_keystrokes("f");
    assert!(!window.read_with(cx, |window, _| window.map_flat));

    // Map: R turns the building a quarter.
    let turn = window.read_with(cx, |window, _| window.stack.camera.turn);
    cx.simulate_keystrokes("r");
    assert_ne!(
        window.read_with(cx, |window, _| window.stack.camera.turn),
        turn
    );

    // Story: Right and Space go on, Left goes back.
    cx.simulate_keystrokes("secondary-2");
    let story_step = |window: &Entity<ShellWindow>, cx: &mut VisualTestContext| {
        window.read_with(cx, |window, cx| {
            window
                .story_state
                .as_ref()
                .expect("the Story is there")
                .read(cx)
                .step_number()
        })
    };
    let began = story_step(&window, cx);
    cx.simulate_keystrokes("right");
    assert_eq!(story_step(&window, cx), began + 1);
    cx.simulate_keystrokes("space");
    assert_eq!(story_step(&window, cx), began + 2);
    cx.simulate_keystrokes("left");
    assert_eq!(story_step(&window, cx), began + 1);

    // Quiz: a letter answers, Enter is "Try again" and then "Next".
    cx.simulate_keystrokes("secondary-3");
    step(cx);
    let (answer, choices) = window.read_with(cx, |window, _| {
        let quiz = &window.project.as_ref().unwrap().quiz;
        let question = quiz
            .current_question()
            .expect("the sample project has a quiz");
        (question.answer, question.choices.len())
    });
    let letters = ["a", "b", "c", "d"];
    let wrong = (0..choices).find(|choice| *choice != answer).unwrap();
    cx.simulate_keystrokes(letters[wrong]);
    let offered = window.read_with(cx, |window, _| {
        window.project.as_ref().unwrap().quiz.second_try
    });
    if choices > 2 {
        assert!(
            matches!(offered, Some(QuizSecondTry::Offered(choice)) if choice == wrong),
            "a wrong first answer offers a second try"
        );
        cx.simulate_keystrokes("enter");
        cx.simulate_keystrokes(letters[answer]);
    }
    let answered = |window: &Entity<ShellWindow>, cx: &mut VisualTestContext| {
        window.read_with(cx, |window, _| {
            let quiz = &window.project.as_ref().unwrap().quiz;
            (
                quiz.is_current_answered(),
                quiz.question_index,
                quiz.finished,
            )
        })
    };
    let (is_answered, question, _) = answered(&window, cx);
    assert!(is_answered, "the question is answered");
    cx.simulate_keystrokes("enter");
    let (_, next, finished) = answered(&window, cx);
    assert!(
        next == question + 1 || finished,
        "Enter goes to the next question"
    );

    // Changes: Down opens the first changed file, Escape goes back.
    cx.simulate_keystrokes("secondary-4");
    wait_for(&window, cx, "the changes are read", |window| {
        window.project.as_ref().unwrap().changes.impact.is_some()
    });
    let changed = |window: &Entity<ShellWindow>, cx: &mut VisualTestContext| {
        window.read_with(cx, |window, _| {
            window
                .project
                .as_ref()
                .unwrap()
                .changes
                .selected_file
                .clone()
        })
    };
    assert_eq!(changed(&window, cx), None);
    cx.simulate_keystrokes("down");
    assert_eq!(changed(&window, cx).as_deref(), Some("src/format.ts"));
    cx.simulate_keystrokes("escape");
    assert_eq!(changed(&window, cx), None);
}

#[gpui::test]
fn every_tab_can_be_used_with_the_keyboard_alone(cx: &mut TestAppContext) {
    use_every_tab_with_the_keyboard(false, cx);
}

#[gpui::test]
fn every_tab_can_be_used_with_the_keyboard_alone_with_less_motion(cx: &mut TestAppContext) {
    use_every_tab_with_the_keyboard(true, cx);
}

#[gpui::test]
fn a_click_on_a_lettered_block_answers_the_quiz(cx: &mut TestAppContext) {
    let _config = TestConfigFolder::new();
    let project = SampleProject::new("quiz-click");
    let (window, cx) = open_window(&project, false, cx);

    cx.simulate_keystrokes("secondary-3");
    let_the_building_settle(&window, cx);

    // The first lettered block that can be seen, and where it is drawn.
    let (choice, answer, place) = window.update(cx, |window, _| {
        let proj = window.project.as_ref().unwrap();
        let scene = window.stack.scene_for(&proj.root, &proj.index);
        let answer = proj
            .quiz
            .current_question()
            .expect("the sample project has a quiz")
            .answer;
        quiz_choice_blocks(&proj.quiz, &proj.index, &scene)
            .into_iter()
            .find_map(|(choice, block)| Some((choice, answer, window.stack.place_of(&block)?)))
            .expect("a lettered block is drawn")
    });

    cx.simulate_click(place, Modifiers::none());

    window.read_with(cx, |window, _| {
        let quiz = &window.project.as_ref().unwrap().quiz;
        if choice == answer {
            assert!(
                quiz.is_current_answered(),
                "the right block answers the question"
            );
        } else {
            assert!(
                matches!(quiz.second_try, Some(QuizSecondTry::Offered(wrong)) if wrong == choice)
                    || quiz.is_current_answered(),
                "a wrong block counts as the answer that was picked"
            );
        }
    });
}

#[gpui::test]
fn a_click_on_a_changed_block_shows_its_change(cx: &mut TestAppContext) {
    let _config = TestConfigFolder::new();
    let project = SampleProject::with_a_change("changes-click");
    let (window, cx) = open_window(&project, false, cx);

    cx.simulate_keystrokes("secondary-4");
    wait_for(&window, cx, "the changes are read", |window| {
        window.project.as_ref().unwrap().changes.impact.is_some()
    });
    let_the_building_settle(&window, cx);

    let place = window.update(cx, |window, _| {
        let proj = window.project.as_ref().unwrap();
        assert_eq!(proj.changes.selected_file, None);
        let scene = window.stack.scene_for(&proj.root, &proj.index);
        let block = scene
            .block_id_of("src/format.ts")
            .expect("the changed file has a block");
        window
            .stack
            .place_of(&block)
            .expect("the changed block is drawn")
    });

    cx.simulate_click(place, Modifiers::none());

    let shown = window.read_with(cx, |window, _| {
        window
            .project
            .as_ref()
            .unwrap()
            .changes
            .selected_file
            .clone()
    });
    assert_eq!(shown.as_deref(), Some("src/format.ts"));
}

#[gpui::test]
fn the_rows_of_the_story_stay_where_they_are_from_step_to_step(cx: &mut TestAppContext) {
    let _config = TestConfigFolder::new();
    let project = SampleProject::new("story-rows");
    // With "Motion: Less" the panel is in its place at once. Without it
    // the panel slides in when the tab changes, and a measurement taken
    // during that slide says nothing about the steps.
    let (window, cx) = open_window(&project, true, cx);

    cx.simulate_keystrokes("secondary-2");
    std::thread::sleep(Duration::from_millis(20));
    step(cx);
    step(cx);
    const ROWS: [&str; 6] = [
        "story-stop-row-0",
        "story-stop-row-1",
        "story-stop-row-2",
        "story-stop-row-3",
        "story-stop-row-4",
        "story-stop-row-5",
    ];
    let drawn = |cx: &mut VisualTestContext| {
        let rows: Vec<_> = ROWS
            .iter()
            .map(|row| {
                cx.debug_bounds(row)
                    .unwrap_or_else(|| panic!("{row} is not drawn"))
            })
            .collect();
        let in_full = cx
            .debug_bounds("story-stop-in-full")
            .expect("the full text of the stop is drawn");
        (rows, in_full)
    };

    let (rows_at_first, in_full_at_first) = drawn(cx);
    // The rows stand under each other, and the full text under the last.
    for pair in rows_at_first.windows(2) {
        assert!(pair[1].origin.y >= pair[0].origin.y + pair[0].size.height);
    }
    let last = rows_at_first[5];
    assert!(in_full_at_first.origin.y >= last.origin.y + last.size.height);

    let steps = window.read_with(cx, |window, cx| {
        window.story_state.as_ref().unwrap().read(cx).total_steps()
    });
    assert_eq!(steps, ROWS.len());
    for at in 2..=steps {
        cx.simulate_keystrokes("right");
        std::thread::sleep(Duration::from_millis(20));
        step(cx);
        step(cx);
        let (rows, in_full) = drawn(cx);
        assert_eq!(
            rows, rows_at_first,
            "a row moved or changed its size at step {at}"
        );
        assert_eq!(
            in_full.origin, in_full_at_first.origin,
            "the full text moved at step {at}"
        );
    }
}

/// The question "what did you come for?" shows.
fn asks(window: &Entity<ShellWindow>, cx: &mut VisualTestContext) -> bool {
    window.read_with(cx, |window, _| window.ways_in.is_some())
}

fn shows_parts(window: &Entity<ShellWindow>, cx: &mut VisualTestContext) -> bool {
    window.read_with(cx, |window, _| window.shows_parts())
}

/// A project with a web app and a server opens on the new picture; `B`
/// goes to the building and back, the arrow keys choose a block and Enter
/// opens its code, Enter follows one request stop by stop, and Q goes to
/// the quiz.
fn use_the_parts_picture(less_motion: bool, cx: &mut TestAppContext) {
    let _config = TestConfigFolder::new();
    let project =
        SampleProject::web_app_and_server(if less_motion { "parts-less" } else { "parts" });
    let (window, cx) = open_window(&project, less_motion, cx);
    step(cx);
    assert_eq!(tab(&window, cx), ActiveTab::Map);
    // First the question what the person came for; Esc is "just show
    // me the map".
    assert!(asks(&window, cx), "the map opens on the question");
    cx.simulate_keystrokes("escape");
    wait_for(&window, cx, "Esc shows the map", |window| {
        window.ways_in.is_none()
    });
    assert!(shows_parts(&window, cx), "the map shows the picture");

    // B: the building, and back. With motion the action runs when the
    // key is down.
    cx.simulate_keystrokes("b");
    wait_for(&window, cx, "B shows the building", |window| {
        !window.shows_parts()
    });
    cx.simulate_keystrokes("b");
    wait_for(&window, cx, "B shows the picture again", |window| {
        window.shows_parts()
    });

    // An arrow key chooses the block where the web app starts, not a file
    // of the building behind the picture; Enter shows its code in the tray.
    cx.simulate_keystrokes("right");
    assert_eq!(selected(&window, cx), None);
    assert!(window.read_with(cx, |window, _| window.parts.selected.is_some()));
    cx.simulate_keystrokes("enter");
    wait_for(&window, cx, "Enter opens the chosen block", |window| {
        window.parts.block_code_path().as_deref() == Some("src/main.tsx")
    });
    assert!(shows_parts(&window, cx), "the picture stays");
    cx.simulate_keystrokes("escape");
    assert!(window.read_with(cx, |window, _| window.parts.selected.is_none()));

    // Enter: follow the first request. The arrow key walks its stops, and
    // the reading panel shows each stop's file and line.
    let reading_is = |window: &Entity<ShellWindow>,
                      cx: &mut VisualTestContext,
                      what: &str,
                      want: Option<(&str, u32)>| {
        let want = want.map(|(path, line)| (path.to_string(), line));
        wait_for(window, cx, what, |window| window.parts.reading() == want);
    };
    let stops = [
        ("src/main.tsx", 4),
        ("src/api.ts", 4),
        ("src/client.ts", 7),
        ("backend/app/scans.py", 6),
    ];
    cx.simulate_keystrokes("enter");
    for (k, &(path, line)) in stops.iter().enumerate() {
        if k > 0 {
            cx.simulate_keystrokes("right");
        }
        reading_is(&window, cx, &format!("stop {}", k + 1), Some((path, line)));
    }
    // On the last stop the arrow key goes no further; the left one goes
    // back.
    cx.simulate_keystrokes("right");
    step(cx);
    reading_is(&window, cx, "no stop after the last", Some(stops[3]));
    cx.simulate_keystrokes("left");
    reading_is(&window, cx, "back one stop", Some(stops[2]));
    // Esc leaves, and the picture is as it was.
    cx.simulate_keystrokes("escape");
    reading_is(&window, cx, "Esc stops following", None);
    assert!(shows_parts(&window, cx));
    assert_eq!(tab(&window, cx), ActiveTab::Map, "Esc only stops following");
    // Enter walks too, and on the last stop it is "done".
    cx.simulate_keystrokes("enter");
    reading_is(&window, cx, "Enter follows again", Some(stops[0]));
    for &stop in &stops[1..] {
        cx.simulate_keystrokes("enter");
        reading_is(&window, cx, "Enter goes on", Some(stop));
    }
    cx.simulate_keystrokes("enter");
    reading_is(&window, cx, "Enter on the last stop is done", None);

    // Q: the quiz.
    cx.simulate_keystrokes("q");
    wait_for(&window, cx, "Q opens the quiz", |window| {
        window.project.as_ref().unwrap().active_tab == ActiveTab::Quiz
    });

    // The choice of the building is kept while the app runs.
    cx.simulate_keystrokes("secondary-1");
    cx.simulate_keystrokes("b");
    wait_for(&window, cx, "B shows the building", |window| {
        !window.shows_parts()
    });
    cx.simulate_keystrokes("secondary-2");
    cx.simulate_keystrokes("secondary-1");
    assert!(!shows_parts(&window, cx), "the building is remembered");
}

#[gpui::test]
fn a_web_app_with_a_server_opens_on_the_parts_picture(cx: &mut TestAppContext) {
    use_the_parts_picture(false, cx);
}

#[gpui::test]
fn the_parts_picture_works_with_less_motion(cx: &mut TestAppContext) {
    use_the_parts_picture(true, cx);
}

#[gpui::test]
fn a_project_without_a_server_opens_on_the_building(cx: &mut TestAppContext) {
    let _config = TestConfigFolder::new();
    let project = SampleProject::new("no-server");
    let (window, cx) = open_window(&project, true, cx);
    step(cx);
    // The map opens on the question; way 1 leads to the Story.
    assert_eq!(tab(&window, cx), ActiveTab::Map);
    assert!(asks(&window, cx));
    assert!(!shows_parts(&window, cx));
    cx.simulate_keystrokes("1");
    assert_eq!(tab(&window, cx), ActiveTab::Story);
    cx.simulate_keystrokes("secondary-1");
    assert!(!asks(&window, cx), "the question is asked once");
    assert!(!shows_parts(&window, cx));
    // B does nothing here.
    cx.simulate_keystrokes("b");
    step(cx);
    assert!(!shows_parts(&window, cx));
    // The arrow keys still walk the building.
    cx.simulate_keystrokes("right");
    assert!(selected(&window, cx).is_some());
}

/// Opens the project again in the same window, as from the list of
/// recent projects, and waits for the question.
fn open_again(project: &SampleProject, window: &Entity<ShellWindow>, cx: &mut VisualTestContext) {
    let path = project.path().to_path_buf();
    window.update(cx, |window, cx| {
        window.return_to_welcome(cx);
        window.start_scan(path, cx);
    });
    wait_for(window, cx, "the project opens again", |window| {
        window.project.is_some() && window.ways_in.is_some()
    });
}

/// "what did you come for?": the keys choose and go, each way leads where
/// it says, Esc shows the map, and a switch of tabs does not ask again.
fn use_the_three_ways_in(less_motion: bool, cx: &mut TestAppContext) {
    let _config = TestConfigFolder::new();
    let project = SampleProject::web_app_and_server(if less_motion { "ways-less" } else { "ways" });
    let (window, cx) = open_window(&project, less_motion, cx);
    step(cx);
    assert_eq!(tab(&window, cx), ActiveTab::Map);
    assert!(asks(&window, cx));
    let chosen = |window: &Entity<ShellWindow>, cx: &mut VisualTestContext| {
        window.read_with(cx, |window, _| {
            window.ways_in.as_ref().map(|ways| ways.chosen)
        })
    };
    assert_eq!(chosen(&window, cx), Some(0));
    // The arrow keys move between the ways and stop at the ends.
    cx.simulate_keystrokes("right");
    cx.simulate_keystrokes("right");
    cx.simulate_keystrokes("right");
    assert_eq!(chosen(&window, cx), Some(2));
    cx.simulate_keystrokes("left");
    assert_eq!(chosen(&window, cx), Some(1));
    // Other keys of the map do nothing while the question shows.
    cx.simulate_keystrokes("b");
    step(cx);
    assert!(asks(&window, cx));
    assert!(shows_parts(&window, cx));
    // Enter goes the chosen way: what changed, on the Changes tab.
    cx.simulate_keystrokes("enter");
    wait_for(&window, cx, "way 2 opens the changes", |window| {
        window.project.as_ref().unwrap().active_tab == ActiveTab::Changes
    });
    assert!(!asks(&window, cx));
    // Back on the map the question is not asked again.
    cx.simulate_keystrokes("secondary-1");
    step(cx);
    assert!(!asks(&window, cx));
    assert!(shows_parts(&window, cx));

    // `1`: the picture follows the requests one after the other. Enter
    // walks the stops; on the last stop of a request it goes on to the
    // next request, and after the last one it is done.
    open_again(&project, &window, cx);
    cx.simulate_keystrokes("1");
    wait_for(&window, cx, "way 1 follows a request", |window| {
        window.ways_in.is_none() && window.parts.follow.is_some()
    });
    assert_eq!(tab(&window, cx), ActiveTab::Map);
    let following = |window: &Entity<ShellWindow>, cx: &mut VisualTestContext| {
        window.read_with(cx, |window, _| {
            window.parts.follow.map(|follow| (follow.way, follow.stop))
        })
    };
    let mut bridges = vec![following(&window, cx).unwrap().0];
    for _ in 0..60 {
        let Some(before) = following(&window, cx) else {
            break;
        };
        cx.simulate_keystrokes("enter");
        wait_for(&window, cx, "Enter goes on", |window| {
            window.parts.follow.map(|follow| (follow.way, follow.stop)) != Some(before)
        });
        if let Some((bridge, stop)) = following(&window, cx) {
            if bridge != before.0 {
                assert_eq!(stop, 0, "the next request from its start");
                bridges.push(bridge);
            }
        }
    }
    assert!(following(&window, cx).is_none(), "done after the last");
    let ways = window.read_with(cx, |window, _| {
        let root = window.project.as_ref().unwrap().root.clone();
        let picture = window.parts.picture(&root).unwrap();
        (0..picture.ways.len())
            .filter(|&b| picture.ways[b].is_some())
            .map(crate::canvas::parts::WayAt::Request)
            .collect::<Vec<_>>()
    });
    assert_eq!(bridges, ways, "every request, in order");

    // `3`: the line of way 3 takes the typing; the small picture lights
    // what matches, and Enter shows the places on the picture.
    open_again(&project, &window, cx);
    cx.simulate_keystrokes("3");
    step(cx);
    assert!(asks(&window, cx), "way 3 waits for the words");
    cx.simulate_keystrokes("m a k e space c r e a t e space s c a n");
    let (typed, found) = window.read_with(cx, |window, _| {
        let ways = window.ways_in.as_ref().unwrap();
        (ways.typed.clone(), ways.found.clone())
    });
    assert_eq!(typed, "make create scan");
    assert!(!found.is_empty());
    assert_eq!(found[0].words, ["create", "scan"]);
    cx.simulate_keystrokes("enter");
    wait_for(&window, cx, "Enter shows the found places", |window| {
        window.ways_in.is_none() && window.parts.found.is_some()
    });
    let places = window.read_with(cx, |window, _| {
        let found = window.parts.found.as_ref().unwrap();
        assert_eq!(found.typed, "make create scan");
        assert_eq!(found.chosen, 0);
        found.places.clone()
    });
    assert!(places.len() > 1, "{places:?}");
    assert!(places[0].name.to_lowercase().contains("create"));
    // The arrow keys choose a place; P pins its file and takes it away.
    cx.simulate_keystrokes("right");
    let chosen = |window: &Entity<ShellWindow>, cx: &mut VisualTestContext| {
        window.read_with(cx, |window, _| {
            let found = window.parts.found.as_ref().unwrap();
            (
                found.chosen,
                found.pinned,
                found.places[found.chosen].path.clone(),
            )
        })
    };
    let (at, pinned, path) = chosen(&window, cx);
    assert_eq!((at, pinned), (1, false));
    cx.simulate_keystrokes("p");
    wait_for(&window, cx, "P pins the file", |window| {
        window.pins.contains(&path) && window.parts.found.as_ref().unwrap().pinned
    });
    cx.simulate_keystrokes("p");
    wait_for(&window, cx, "P again takes the pin away", |window| {
        !window.pins.contains(&path) && !window.parts.found.as_ref().unwrap().pinned
    });
    // Esc goes back to the normal picture.
    cx.simulate_keystrokes("escape");
    step(cx);
    assert!(window.read_with(cx, |window, _| window.parts.found.is_none()));
    assert!(shows_parts(&window, cx));

    // Words that match nothing: the screen says so, and Enter stays.
    open_again(&project, &window, cx);
    cx.simulate_keystrokes("3 q z x j");
    assert!(window.read_with(cx, |window, _| {
        window.ways_in.as_ref().unwrap().nothing_found()
    }));
    cx.simulate_keystrokes("enter");
    step(cx);
    assert!(asks(&window, cx), "nothing to show");
    // With the line empty again, Enter shows the map, as Esc.
    cx.simulate_keystrokes("backspace backspace backspace backspace enter");
    wait_for(&window, cx, "way 3 with no words shows the map", |window| {
        window.ways_in.is_none()
    });
    assert!(window.read_with(cx, |window, _| {
        window.parts.follow.is_none() && window.parts.found.is_none()
    }));
    assert_eq!(tab(&window, cx), ActiveTab::Map);

    // A click on a way goes it too.
    open_again(&project, &window, cx);
    // The buttons arrive a moment after the screen; a click needs one.
    wait_for(&window, cx, "the buttons of the screen arrive", |window| {
        window.ways_in.as_ref().is_some_and(|ways| {
            ways.memo
                .borrow()
                .hits
                .iter()
                .any(|hit| hit.key == WayKey::Choice(1))
        })
    });
    let place = window.read_with(cx, |window, _| {
        let memo = window.ways_in.as_ref().unwrap().memo.borrow();
        let origin = memo.origin?;
        let hit = memo.hits.iter().find(|hit| hit.key == WayKey::Choice(1))?;
        Some(gpui::point(
            gpui::px(origin.x + hit.area.origin.x + hit.area.size.width / 2.0),
            gpui::px(origin.y + hit.area.origin.y + hit.area.size.height / 2.0),
        ))
    });
    let place = place.expect("the screen was painted");
    cx.simulate_click(place, Modifiers::none());
    wait_for(
        &window,
        cx,
        "a click on way 2 opens the changes",
        |window| window.project.as_ref().unwrap().active_tab == ActiveTab::Changes,
    );
}

#[gpui::test]
fn a_project_opens_on_the_question_with_three_ways_in(cx: &mut TestAppContext) {
    use_the_three_ways_in(false, cx);
}

#[gpui::test]
fn the_three_ways_in_work_with_less_motion(cx: &mut TestAppContext) {
    use_the_three_ways_in(true, cx);
}

/// Opens the window with no project, with these agents "found", and
/// opens the screen that chooses the agent as the themes panel does.
fn open_agent_screen(
    found: Vec<und_core::agents::Found>,
    less_motion: bool,
    cx: &mut TestAppContext,
) -> (Entity<ShellWindow>, &mut VisualTestContext) {
    cx.update(|cx| {
        let _ = crate::assets::load_bundled_fonts(cx);
        let settings = AppSettings {
            less_motion,
            ..AppSettings::default()
        };
        cx.set_global(ThemeStore::new(settings, ThemeMode::Dark, false));
        crate::register_menus(cx);
        cx.set_global(agent_view::FoundAgents(Some(found)));
    });
    let (window, cx) = cx.add_window_view(|window, cx| {
        ShellWindow::new(None, false, LaunchOverrides::default(), window, cx)
    });
    step(cx);
    cx.update(|window, cx| window.dispatch_action(Box::new(crate::ChooseAgent), cx));
    step(cx);
    (window, cx)
}

fn two_agents() -> Vec<und_core::agents::Found> {
    und_core::agents::KNOWN
        .iter()
        .take(2)
        .map(|agent| und_core::agents::Found {
            agent,
            path: PathBuf::from(format!("/opt/{}", agent.id)),
            version: Some("1.2.3".into()),
        })
        .collect()
}

fn agent_settings(
    cx: &mut VisualTestContext,
) -> (crate::theme::AgentChoice, crate::theme::SpendRule) {
    cx.update(|_, cx| {
        let settings = &cx.global::<ThemeStore>().settings;
        (settings.agent.clone(), settings.spend)
    })
}

fn agent_screen_shows(window: &Entity<ShellWindow>, cx: &mut VisualTestContext) -> bool {
    window.read_with(cx, |window, _| window.agent_screen.is_some())
}

fn choose_the_agent_with_the_keyboard(less_motion: bool, cx: &mut TestAppContext) {
    use crate::theme::{AgentChoice, SpendRule};
    let _config = TestConfigFolder::new();
    let (window, cx) = open_agent_screen(two_agents(), less_motion, cx);
    assert!(agent_screen_shows(&window, cx));
    let second = und_core::agents::KNOWN[1].id.to_string();
    // Number keys choose an agent of the list; a number past it does
    // nothing.
    cx.simulate_keystrokes("2");
    step(cx);
    assert_eq!(agent_settings(cx).0, AgentChoice::Known(second.clone()));
    cx.simulate_keystrokes("7");
    assert_eq!(agent_settings(cx).0, AgentChoice::Known(second));
    // N: no agent.
    cx.simulate_keystrokes("n");
    assert_eq!(agent_settings(cx).0, AgentChoice::Off);
    // Q, W and G change when und may spend tokens.
    cx.simulate_keystrokes("w");
    assert_eq!(agent_settings(cx).1, SpendRule::AskEveryTime);
    cx.simulate_keystrokes("g");
    assert_eq!(agent_settings(cx).1, SpendRule::GoAhead);
    cx.simulate_keystrokes("q");
    assert_eq!(agent_settings(cx).1, SpendRule::AskOncePerProject);
    // O opens the typed line: keys are letters now, not choices.
    cx.simulate_keystrokes("o");
    step(cx);
    cx.simulate_keystrokes("t o o l s / a g e n t space n");
    let typed = |window: &Entity<ShellWindow>, cx: &mut VisualTestContext| {
        window.read_with(cx, |window, _| {
            let line = window.agent_screen.as_ref()?.line.as_ref()?;
            Some((line.text.clone(), line.refused.clone()))
        })
    };
    assert_eq!(typed(&window, cx), Some(("tools/agent n".into(), None)));
    assert_eq!(agent_settings(cx).0, AgentChoice::Off);
    // A program that is not a full path and not found is not kept.
    cx.simulate_keystrokes("enter");
    let (_, refused) = typed(&window, cx).unwrap();
    assert_eq!(
        refused.as_deref(),
        Some(crate::canvas::agent_pick::REFUSED_RELATIVE)
    );
    assert_eq!(agent_settings(cx).0, AgentChoice::Off);
    // Backspace takes letters away; a full path is kept as words.
    for _ in 0.."tools/agent n".len() {
        cx.simulate_keystrokes("backspace");
    }
    cx.simulate_keystrokes("/ b i n / s h space - - j s o n");
    cx.simulate_keystrokes("enter");
    step(cx);
    assert_eq!(typed(&window, cx), None, "the line closes once kept");
    assert_eq!(
        agent_settings(cx).0,
        AgentChoice::Command(vec!["/bin/sh".into(), "--json".into()])
    );
    // Esc closes the line first, then the screen.
    cx.simulate_keystrokes("o");
    assert!(typed(&window, cx).is_some());
    cx.simulate_keystrokes("escape");
    assert_eq!(typed(&window, cx), None);
    assert!(agent_screen_shows(&window, cx));
    cx.simulate_keystrokes("escape");
    step(cx);
    assert!(!agent_screen_shows(&window, cx));
    // The choices were saved.
    let saved =
        AppSettings::load_from(&crate::config::folder().unwrap().join("settings.json")).unwrap();
    assert_eq!(saved.spend, SpendRule::AskOncePerProject);
    assert_eq!(
        saved.agent,
        AgentChoice::Command(vec!["/bin/sh".into(), "--json".into()])
    );
}

#[gpui::test]
fn the_agent_is_chosen_with_the_keyboard_alone(cx: &mut TestAppContext) {
    choose_the_agent_with_the_keyboard(false, cx);
}

#[gpui::test]
fn the_agent_is_chosen_with_less_motion(cx: &mut TestAppContext) {
    choose_the_agent_with_the_keyboard(true, cx);
}

#[gpui::test]
fn with_no_agent_found_the_number_keys_do_nothing(cx: &mut TestAppContext) {
    use crate::theme::AgentChoice;
    let _config = TestConfigFolder::new();
    let (window, cx) = open_agent_screen(Vec::new(), false, cx);
    cx.simulate_keystrokes("1");
    assert_eq!(agent_settings(cx).0, AgentChoice::Auto);
    assert_eq!(
        cx.update(|_, cx| agent_view::agent_said(cx)),
        "no agent found"
    );
    cx.simulate_keystrokes("n");
    assert_eq!(cx.update(|_, cx| agent_view::agent_said(cx)), "no agent");
    cx.simulate_keystrokes("escape");
    assert!(!agent_screen_shows(&window, cx));
}

/// Runs the window until `done` holds, for as long as a real run of the
/// fake agent may take.
fn wait_long(
    window: &Entity<ShellWindow>,
    cx: &mut VisualTestContext,
    what: &str,
    done: impl Fn(&ShellWindow) -> bool,
) {
    for _ in 0..3000 {
        if window.read_with(cx, |window, _| done(window)) {
            return;
        }
        step(cx);
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("never happened: {what}");
}

/// Way 1 on a project no agent explained: the offer, Enter runs the fake
/// agent (an "other command"), the picture by feature at the end; the
/// yes is kept for this project and agent only, so the next visit runs at
/// once and another agent asks again.
#[gpui::test]
fn way_one_offers_the_agent_then_shows_what_the_project_does(cx: &mut TestAppContext) {
    use crate::canvas::parts_explain::{fake, Step};
    use crate::theme::{AgentChoice, SpendRule};
    let _config = TestConfigFolder::new();
    let project = SampleProject::fixture_webapp("explain");
    let folder = project.root.with_extension("agent");
    let _ = std::fs::remove_dir_all(&folder);
    let und_core::agents::AgentCommand::Other(words) =
        fake::agent(&folder, &[fake::Step::Answer], &[])
    else {
        unreachable!()
    };
    let (window, cx) = open_window(&project, true, cx);
    cx.update(|_, cx| {
        cx.set_global(agent_view::FoundAgents(Some(Vec::new())));
        let store = cx.global_mut::<ThemeStore>();
        store.set_agent(AgentChoice::Command(words.clone()));
        store.set_spend(SpendRule::AskOncePerProject);
    });
    step(cx);
    let step_of = |window: &Entity<ShellWindow>, cx: &mut VisualTestContext| {
        window.read_with(cx, |window, _| {
            window.parts.explain.as_ref().map(|run| run.step.clone())
        })
    };
    // Way 1: the offer on the exact picture.
    cx.simulate_keystrokes("1");
    wait_for(&window, cx, "the offer shows", |window| {
        window.ways_in.is_none() && window.parts.explain.is_some()
    });
    assert_eq!(step_of(&window, cx), Some(Step::Offer));
    assert!(!window.read_with(cx, |window, _| window.parts.shows_by_feature()));
    // Enter: the agent runs; at the end, board B3.
    cx.simulate_keystrokes("enter");
    wait_long(&window, cx, "the run ends", |window| {
        window.parts.explain.is_none()
    });
    assert!(window.read_with(cx, |window, _| window.parts.shows_by_feature()));
    let root = window.read_with(cx, |window, _| {
        window.project.as_ref().unwrap().root.clone()
    });
    let (allowed, last) = cx.update(|_, cx| {
        let settings = &cx.global::<ThemeStore>().settings;
        let agent = und_core::agents::AgentCommand::Other(words.clone());
        (
            settings.explain_allowed(&root, &agent),
            settings.last_agent.clone(),
        )
    });
    assert!(allowed, "the yes is kept in the settings");
    assert_eq!(last.as_deref(), Some("command"));

    // A second visit with nothing stored: the run starts at once.
    let db = und_core::store::Store::default_path(&project.root);
    let _ = std::fs::remove_file(&db);
    open_again(&project, &window, cx);
    cx.simulate_keystrokes("1");
    wait_for(&window, cx, "the run starts at once", |window| {
        window.ways_in.is_none() && window.parts.explain.is_some()
    });
    assert_eq!(step_of(&window, cx), Some(Step::Running));
    wait_long(&window, cx, "the second run ends", |window| {
        window.parts.explain.is_none()
    });

    // Another agent asks again.
    let _ = std::fs::remove_file(&db);
    open_again(&project, &window, cx);
    let mut other = words.clone();
    other.push("--again".into());
    cx.update(|_, cx| {
        cx.global_mut::<ThemeStore>()
            .set_agent(AgentChoice::Command(other));
    });
    cx.simulate_keystrokes("1");
    wait_for(&window, cx, "the offer shows again", |window| {
        window.ways_in.is_none() && window.parts.explain.is_some()
    });
    assert_eq!(step_of(&window, cx), Some(Step::Offer));
    // Esc: the exact picture with its usual keys, nothing spent.
    cx.simulate_keystrokes("escape");
    step(cx);
    assert!(window.read_with(cx, |window, _| window.parts.explain.is_none()));
    let _ = std::fs::remove_dir_all(&folder);
}

/// A window that closes stops its own agent (`ShellWindow::stop_explain`,
/// called by the window's close hook in `open_shell_window`): the
/// agent's process ends.
#[cfg(unix)]
#[gpui::test]
fn closing_the_window_stops_its_agent(cx: &mut TestAppContext) {
    use crate::canvas::parts_explain::fake::{self, Step, KEYS};
    use crate::theme::{AgentChoice, SpendRule};
    let _config = TestConfigFolder::new();
    let project = SampleProject::fixture_webapp("close-stops");
    let folder = project.root.with_extension("agent");
    let _ = std::fs::remove_dir_all(&folder);
    let pids = folder.join("pids");
    let hang = vec![Step::RecordPid(pids.clone()), Step::Hang];
    let ways: Vec<(&str, Vec<Step>)> = KEYS.iter().map(|key| (*key, hang.clone())).collect();
    let und_core::agents::AgentCommand::Other(words) = fake::agent(&folder, &[Step::Answer], &ways)
    else {
        unreachable!()
    };
    let (window, cx) = open_window(&project, true, cx);
    cx.update(|_, cx| {
        cx.set_global(agent_view::FoundAgents(Some(Vec::new())));
        let store = cx.global_mut::<ThemeStore>();
        store.set_agent(AgentChoice::Command(words));
        store.set_spend(SpendRule::GoAhead);
    });
    step(cx);
    cx.simulate_keystrokes("1");
    wait_long(&window, cx, "the agent reads a feature", |_| {
        std::fs::read_to_string(&pids).is_ok_and(|text| !text.trim().is_empty())
    });
    let started: Vec<u32> = std::fs::read_to_string(&pids)
        .unwrap()
        .lines()
        .filter_map(|line| line.trim().parse().ok())
        .collect();
    assert!(!started.is_empty());

    window.update(cx, |window, _| window.stop_explain());
    assert!(window.read_with(cx, |window, _| window.parts.explain.is_none()));
    let alive = |pid: &u32| {
        Command::new("kill")
            .args(["-0", &pid.to_string()])
            .stderr(std::process::Stdio::null())
            .status()
            .is_ok_and(|status| status.success())
    };
    let began = std::time::Instant::now();
    while started.iter().any(alive) {
        assert!(
            began.elapsed() < Duration::from_secs(30),
            "the agent outlived its window"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    let _ = std::fs::remove_dir_all(&folder);
}

/// Runs the window a little, so that a key's delayed action is done,
/// and gives the sounds asked for since the last look.
fn heard_after(
    keys: &str,
    heard: &crate::sound::Heard,
    cx: &mut VisualTestContext,
) -> Vec<crate::sound::Moment> {
    cx.simulate_keystrokes(keys);
    for _ in 0..4 {
        step(cx);
    }
    heard.take()
}

/// Each thing a person does on the building asks for its sound once,
/// and nothing plays while they do nothing.
#[gpui::test]
fn each_key_on_the_building_asks_for_its_sound_once(cx: &mut TestAppContext) {
    use crate::sound::{Heard, Moment::*};
    let _config = TestConfigFolder::new();
    let heard = Heard::new();
    let project = SampleProject::with_a_change("sounds-building");
    let (window, cx) = open_window(&project, false, cx);
    step(cx);
    assert_eq!(heard.take(), [Ready], "the building is there at once");
    for _ in 0..10 {
        step(cx);
    }
    assert!(
        heard.take().is_empty(),
        "nothing plays while nothing happens"
    );

    // The question, and "just show me the map".
    assert!(asks(&window, cx));
    assert_eq!(heard_after("escape", &heard, cx), [View]);
    assert!(!asks(&window, cx));
    // Choosing a file, and another view of the building.
    assert_eq!(heard_after("right", &heard, cx), [Select]);
    assert_eq!(heard_after("f", &heard, cx), [View]);
    assert_eq!(heard_after("f", &heard, cx), [View]);
    assert_eq!(heard_after("r", &heard, cx), [View]);
    // Enter opens the file in the editor: an action.
    assert_eq!(heard_after("enter", &heard, cx), [Press]);
    // Another tab.
    assert_eq!(heard_after("secondary-2", &heard, cx), [View]);
    // The Story: a step, back, and back again from the first stop.
    assert_eq!(heard_after("right", &heard, cx), [WalkStep]);
    assert_eq!(heard_after("left", &heard, cx), [WalkStep]);
    assert_eq!(heard_after("left", &heard, cx), [Cannot]);
    // A tab that is already shown changes nothing.
    assert_eq!(heard_after("secondary-2", &heard, cx), []);
    assert_eq!(heard_after("secondary-1", &heard, cx), [View]);
    drop(window);
}

/// Each thing a person does on the picture asks for its sound once: the
/// picture builds itself with taps and "ready", a block is chosen, an
/// action pressed, a request walked to its end.
#[gpui::test]
fn each_key_on_the_picture_asks_for_its_sound_once(cx: &mut TestAppContext) {
    use crate::sound::{Heard, Moment::*, Request};
    let _config = TestConfigFolder::new();
    let heard = Heard::new();
    let project = SampleProject::web_app_and_server("sounds-picture");
    let (window, cx) = open_window(&project, false, cx);
    step(cx);
    assert!(asks(&window, cx));
    assert_eq!(heard_after("escape", &heard, cx), [View]);
    wait_for(&window, cx, "the picture shows", |window| {
        window.shows_parts() && window.parts.has_begun()
    });
    step(cx);
    // The build: taps while the blocks land, "ready" with the last one,
    // asked for once, when the picture first shows.
    let builds: Vec<Vec<_>> = heard
        .take_requests()
        .into_iter()
        .filter_map(|request| match request {
            Request::Later(due) => Some(due.into_iter().map(|due| due.moment).collect()),
            _ => None,
        })
        .collect();
    assert_eq!(builds.len(), 1, "{builds:?}");
    assert_eq!(builds[0].last(), Some(&Ready));
    assert!(builds[0].iter().filter(|m| **m == BuildTap).count() >= 2);

    // A block, and its code opened with Enter (one sound, as the key
    // goes down, not again when the action runs).
    assert_eq!(heard_after("right", &heard, cx), [Select]);
    assert_eq!(heard_after("enter", &heard, cx), [Press]);
    assert_eq!(heard_after("escape", &heard, cx), [Select]);
    // Enter follows the first request; the arrow keys walk it.
    assert_eq!(heard_after("enter", &heard, cx), [View]);
    wait_for(&window, cx, "following", |window| {
        window.parts.reading().is_some()
    });
    for _ in 0..3 {
        assert_eq!(heard_after("right", &heard, cx), [WalkStep]);
    }
    assert_eq!(heard_after("left", &heard, cx), [WalkStep]);
    assert_eq!(heard_after("escape", &heard, cx), [View]);
    drop(window);
}

/// Where, in the window, the button of `key` is drawn now: the middle of
/// its click box in the last painted picture.
fn button_place(
    window: &Entity<ShellWindow>,
    cx: &mut VisualTestContext,
    key: crate::canvas::parts_frame::ActionKey,
) -> gpui::Point<gpui::Pixels> {
    use crate::canvas::parts_frame::Target;
    // The button is there once a frame has drawn it.
    wait_for(window, cx, "the button is drawn", |window| {
        window
            .parts
            .memo
            .borrow()
            .hits
            .iter()
            .any(|hit| hit.target == Target::Key(key))
    });
    window.read_with(cx, |window, _| {
        let memo = window.parts.memo.borrow();
        let origin = memo.origin.expect("the picture was painted");
        let hit = memo
            .hits
            .iter()
            .find(|hit| hit.target == Target::Key(key))
            .unwrap_or_else(|| panic!("the button {key:?} is on the picture"));
        gpui::point(
            gpui::px(origin.x + hit.area.origin.x + hit.area.size.width / 2.0),
            gpui::px(origin.y + hit.area.origin.y + hit.area.size.height / 2.0),
        )
    })
}

/// A click on a button does what its key does, with the same sound: the
/// main button follows the request as Enter does, the next and back
/// buttons walk it as the arrow keys do, and a button that cannot be
/// pressed (back at the first stop) answers "cannot" as its key does.
#[gpui::test]
fn a_click_on_a_button_does_what_its_key_does(cx: &mut TestAppContext) {
    use crate::canvas::parts_frame::ActionKey;
    use crate::sound::{Heard, Moment::*};
    let _config = TestConfigFolder::new();
    let heard = Heard::new();
    let project = SampleProject::web_app_and_server("click-is-key");
    let (window, cx) = open_window(&project, false, cx);
    step(cx);
    cx.simulate_keystrokes("escape");
    wait_for(&window, cx, "the picture shows", |window| {
        window.shows_parts() && window.parts.has_begun()
    });
    // The buttons arrive a moment after the picture; a click needs one.
    wait_for(&window, cx, "the buttons arrive", |window| {
        window.parts.memo.borrow().hits.iter().any(|hit| {
            matches!(
                hit.target,
                crate::canvas::parts_frame::Target::Key(ActionKey::Main)
            )
        })
    });
    heard.take();

    // A click at the middle of each button on the picture lands on that
    // button, which `press_action` then treats as its key.
    let keys: Vec<ActionKey> = window.read_with(cx, |window, _| {
        window
            .parts
            .memo
            .borrow()
            .hits
            .iter()
            .filter_map(|hit| match hit.target {
                crate::canvas::parts_frame::Target::Key(key) => Some(key),
                _ => None,
            })
            .collect()
    });
    assert!(!keys.is_empty(), "the picture has buttons");
    for key in keys {
        let place = button_place(&window, cx, key);
        let found = window.read_with(cx, |window, _| window.parts.target_at(place));
        assert_eq!(found, Some(crate::canvas::parts_frame::Target::Key(key)));
    }

    // Enter follows the first request; so does a click on the main button.
    let follow = button_place(&window, cx, ActionKey::Main);
    cx.simulate_click(follow, Modifiers::none());
    for _ in 0..4 {
        step(cx);
    }
    assert_eq!(heard.take(), [View]);
    wait_for(&window, cx, "following", |window| {
        window.parts.reading().is_some()
    });
    for _ in 0..6 {
        step(cx);
    }
    heard.take();

    // Back at the first stop cannot be done: a click shakes it and says so.
    let back = button_place(&window, cx, ActionKey::Back);
    cx.simulate_click(back, Modifiers::none());
    for _ in 0..4 {
        step(cx);
    }
    assert_eq!(heard.take(), [Cannot]);
    assert!(window.read_with(cx, |w, _| w.parts.reading().is_some()));

    // Next walks one stop, as the right arrow does.
    let stop = |window: &Entity<ShellWindow>, cx: &mut VisualTestContext| {
        window.read_with(cx, |window, _| window.parts.reading())
    };
    let first = stop(&window, cx);
    let next = button_place(&window, cx, ActionKey::Next);
    cx.simulate_click(next, Modifiers::none());
    for _ in 0..4 {
        step(cx);
    }
    assert_eq!(heard.take(), [WalkStep]);
    let second = stop(&window, cx);
    assert_ne!(first, second, "the click went on to the next stop");

    // The same stop by the key, from the first stop.
    let back = button_place(&window, cx, ActionKey::Back);
    cx.simulate_click(back, Modifiers::none());
    for _ in 0..4 {
        step(cx);
    }
    assert_eq!(heard.take(), [WalkStep]);
    assert_eq!(stop(&window, cx), first, "back goes to the stop before");
    cx.simulate_keystrokes("right");
    for _ in 0..4 {
        step(cx);
    }
    assert_eq!(heard.take(), [WalkStep]);
    assert_eq!(stop(&window, cx), second, "the key goes to the same stop");
    drop(window);
}

/// One click does the main thing of what it is on: on a bridge it shows
/// what happens (follows its request), on a block it shows its code, with
/// no second click on a small button, at two window sizes (one test each,
/// so the two run side by side). A chosen thing is not needed first.
#[gpui::test]
fn one_click_does_the_main_thing_of_a_bridge_and_of_a_block(cx: &mut TestAppContext) {
    one_click_does_the_main_thing((1280.0, 800.0), "one-click", cx);
}

#[gpui::test]
fn one_click_does_the_main_thing_in_a_wider_window(cx: &mut TestAppContext) {
    one_click_does_the_main_thing((1424.0, 838.0), "one-click-wide", cx);
}

fn one_click_does_the_main_thing(size: (f32, f32), name: &str, cx: &mut TestAppContext) {
    use crate::canvas::parts_frame::Target;
    use crate::sound::{Heard, Moment::*};
    let _config = TestConfigFolder::new();
    let heard = Heard::new();
    let project = SampleProject::web_app_and_server(name);
    let (window, cx) = open_window(&project, true, cx);
    step(cx);
    cx.simulate_keystrokes("escape");
    wait_for(&window, cx, "the picture shows", |window| {
        window.shows_parts() && window.parts.has_begun()
    });
    {
        let (width, height) = size;
        cx.simulate_resize(gpui::size(gpui::px(width), gpui::px(height)));
        for _ in 0..4 {
            step(cx);
        }
        wait_for(&window, cx, "the buttons arrive", |window| {
            window.parts.memo.borrow().hits.iter().any(|hit| {
                matches!(
                    hit.target,
                    Target::Key(crate::canvas::parts_frame::ActionKey::Main)
                )
            })
        });
        wait_for(&window, cx, "the picture stands still", |window| {
            !window.parts.keeps_moving(true, true)
        });
        // The middle of each bridge's tag, in window coordinates.
        let bridges: Vec<(usize, gpui::Point<gpui::Pixels>)> = window.read_with(cx, |window, _| {
            let memo = window.parts.memo.borrow();
            let origin = memo.origin.expect("painted");
            memo.hits
                .iter()
                .filter_map(|hit| match hit.target {
                    Target::Bridge(b) => Some((
                        b,
                        gpui::point(
                            gpui::px(origin.x + hit.area.origin.x + hit.area.size.width / 2.0),
                            gpui::px(origin.y + hit.area.origin.y + hit.area.size.height / 2.0),
                        ),
                    )),
                    _ => None,
                })
                .collect()
        });
        assert!(bridges.len() >= 4, "{} bridges at {width}", bridges.len());
        for (b, _) in bridges {
            heard.take();
            // The picture may have moved since (a glide back after the last
            // walk): the tag's place now.
            let place = window.read_with(cx, |window, _| {
                let memo = window.parts.memo.borrow();
                let origin = memo.origin.expect("painted");
                memo.hits
                    .iter()
                    .find(|hit| hit.target == Target::Bridge(b))
                    .map(|hit| {
                        gpui::point(
                            gpui::px(origin.x + hit.area.origin.x + hit.area.size.width / 2.0),
                            gpui::px(origin.y + hit.area.origin.y + hit.area.size.height / 2.0),
                        )
                    })
                    .expect("the bridge is still there")
            });
            cx.simulate_click(place, Modifiers::none());
            for _ in 0..4 {
                step(cx);
            }
            assert_eq!(heard.take(), [View], "bridge {b} at {width}");
            assert!(
                window.read_with(cx, |window, _| window.parts.reading().is_some()),
                "one click on bridge {b} follows its request at {width}"
            );
            cx.simulate_keystrokes("escape");
            wait_for(&window, cx, "out of following", |window| {
                window.parts.reading().is_none()
            });
            // The picture glides back as the tray flows to the bridge.
            wait_for(&window, cx, "the picture back in its place", |window| {
                !window.parts.tray_leaving() && !window.parts.keeps_moving(true, true)
            });
            for _ in 0..4 {
                step(cx);
            }
        }
        // Each block that can be pointed at: one click shows its code. The
        // picture may move after a click, so the blocks are found again
        // before each one.
        for n in 0..4 {
            // The first six blocks from the top left, each with the first
            // point found on it. Six are all the test needs, so the search
            // stops there: a search of the whole window took seconds.
            let scan = |window: &ShellWindow| {
                let mut found: Vec<(und_core::layout_parts::BlockRef, gpui::Point<gpui::Pixels>)> =
                    Vec::new();
                for y in (0..height as i32).step_by(6) {
                    for x in (0..width as i32).step_by(6) {
                        let at = gpui::point(gpui::px(x as f32), gpui::px(y as f32));
                        if let Some(Target::Block(b)) = window.parts.target_at(at) {
                            if !found.iter().any(|(seen, _)| *seen == b) {
                                found.push((b, at));
                                if found.len() == 6 {
                                    return found;
                                }
                            }
                        }
                    }
                }
                found
            };
            wait_for(&window, cx, "the picture stands still", |window| {
                !window.parts.keeps_moving(true, true)
            });
            for _ in 0..3 {
                step(cx);
            }
            let blocks = window.read_with(cx, |window, _| scan(window));
            assert!(blocks.len() >= 6, "{} blocks at {width}", blocks.len());
            // Nothing is shown first, so the click is what shows a file.
            window.update(cx, |window, _| {
                window.project.as_mut().unwrap().selected_file_id = None;
                window.parts.clear_block_code();
            });
            // The sheet that shows a file slides in and out and moves the
            // picture: let it finish before the picture is looked at.
            for _ in 0..40 {
                step(cx);
                std::thread::sleep(Duration::from_millis(10));
            }
            let (block, place) = window.read_with(cx, |window, _| scan(window))[n];
            let file = window.read_with(cx, |window, _| {
                let root = window.project.as_ref().unwrap().root.clone();
                let picture = window.parts.picture(&root).unwrap();
                picture.words.file_ids[block.ground][block.slab].clone()
            });
            // The point is on that block, and one click shows a file's code.
            let before = window.read_with(cx, |window, _| window.parts.target_at(place));
            assert_eq!(before, Some(Target::Block(block)), "block {n} at {width}");
            cx.simulate_click(place, Modifiers::none());
            for _ in 0..4 {
                step(cx);
            }
            assert_eq!(
                selected(&window, cx).as_deref(),
                Some(file.as_str()),
                "one click on block {block:?} shows its own file at {width}"
            );
        }
    }
    drop(window);
}

/// Clicks on one block after another, as a person does, with nothing
/// cleared between them: each click shows the file of the block that was
/// clicked, however soon it follows the one before.
#[gpui::test]
fn clicks_on_one_block_after_another_each_show_their_own_file(cx: &mut TestAppContext) {
    use crate::canvas::parts_frame::Target;
    let _config = TestConfigFolder::new();
    let project = SampleProject::web_app_and_server("blocks-in-a-row");
    let (window, cx) = open_window(&project, true, cx);
    step(cx);
    cx.simulate_keystrokes("escape");
    wait_for(&window, cx, "the picture shows", |window| {
        window.shows_parts() && window.parts.has_begun()
    });
    for _ in 0..10 {
        step(cx);
    }
    let scan = |window: &ShellWindow| {
        let mut found: Vec<(und_core::layout_parts::BlockRef, gpui::Point<gpui::Pixels>)> =
            Vec::new();
        for y in (0..800).step_by(6) {
            for x in (0..1280).step_by(6) {
                let at = gpui::point(gpui::px(x as f32), gpui::px(y as f32));
                if let Some(Target::Block(b)) = window.parts.target_at(at) {
                    if !found.iter().any(|(seen, _)| *seen == b) {
                        found.push((b, at));
                    }
                }
            }
        }
        found
    };
    let mut clicked = 0;
    for round in 0..12 {
        // What is where now, as the last frame drew it.
        let blocks = window.read_with(cx, |window, _| scan(window));
        let (block, place) = blocks[round % blocks.len()];
        let file = window.read_with(cx, |window, _| {
            let root = window.project.as_ref().unwrap().root.clone();
            let picture = window.parts.picture(&root).unwrap();
            picture.words.file_ids[block.ground][block.slab].clone()
        });
        if round % 2 == 1 {
            // Pressed, then the sheet that shows a file slides out and moves
            // the picture, then let go: the click is on what was pressed.
            cx.simulate_mouse_down(place, gpui::MouseButton::Left, Modifiers::none());
            window.update(cx, |window, _| {
                window.project.as_mut().unwrap().selected_file_id = None;
                window.parts.clear_block_code();
            });
            for _ in 0..8 {
                step(cx);
            }
            cx.simulate_mouse_up(place, gpui::MouseButton::Left, Modifiers::none());
        } else {
            cx.simulate_click(place, Modifiers::none());
        }
        for _ in 0..2 {
            step(cx);
        }
        let shown = selected(&window, cx);
        assert_eq!(
            shown.as_deref(),
            Some(file.as_str()),
            "click {round} on block {block:?} at {place:?}"
        );
        clicked += 1;
    }
    assert_eq!(clicked, 12);
    drop(window);
}

/// The notice of a newer version and the "updates" rows of the Themes
/// panel draw in every state without trouble, and "Not now" takes the
/// notice away.
#[gpui::test]
fn the_update_notice_and_rows_draw_in_every_state(cx: &mut TestAppContext) {
    use crate::updates::center::{Phase, UpdateCenter};
    use crate::updates::fetch::fake::Fake;
    use crate::updates::install::Platform;
    use crate::updates::release::{Asset, Release};
    use crate::updates::verify::fake::FakeMac;

    let _lock = crate::platform::motion_switch_lock();
    let project = SampleProject::web_app_and_server("update-notice");
    let (window, cx) = open_window(&project, true, cx);
    let release = Release {
        version: semver::Version::new(9, 9, 9),
        tag: "v9.9.9".to_string(),
        prerelease: false,
        notes: "## What is new\n- Updates from settings".to_string(),
        assets: Vec::<Asset>::new(),
        page: String::new(),
    };
    cx.update(|_, cx| {
        cx.set_global(UpdateCenter::with(
            Platform::Windows,
            Fake::with(&[]),
            std::sync::Arc::new(FakeMac::good("T")),
            std::sync::Arc::new(|_| Ok(())),
        ));
    });
    window.update_in(cx, |window, _, cx| window.toggle_themes(cx));
    for phase in [
        Phase::Idle,
        Phase::Checking,
        Phase::UpToDate,
        Phase::Available(release.clone()),
        Phase::Installing("9.9.9".to_string()),
        Phase::Command(
            "9.9.9".to_string(),
            "sudo apt install ./und-gpui_9.9.9_amd64.deb".to_string(),
        ),
        Phase::Failed(
            "und could not reach GitHub, so check your internet and try again.".to_string(),
        ),
        Phase::InstallFailed(
            "the file did not match its checksum, so it was deleted and never opened.".to_string(),
        ),
    ] {
        cx.update(|_, cx| {
            cx.global_mut::<UpdateCenter>().phase = phase;
        });
        step(cx);
    }
    // "Not now" keeps the version out of the notice and remembers it.
    cx.update(|_, cx| {
        cx.global_mut::<UpdateCenter>().phase = Phase::Available(release);
        crate::updates::center::not_now(cx);
    });
    step(cx);
    cx.update(|_, cx| {
        assert!(cx.global::<UpdateCenter>().dismissed);
        assert_eq!(
            cx.global::<ThemeStore>().settings.skipped_update.as_deref(),
            Some("9.9.9")
        );
    });
}

/// No update starts while the app scans: from the moment a scan is asked
/// for, the updates see that something works (`updates::is_busy`).
#[gpui::test]
fn no_update_starts_while_the_app_scans(cx: &mut TestAppContext) {
    let _lock = crate::platform::motion_switch_lock();
    let _config = TestConfigFolder::new();
    let project = SampleProject::new("update-busy");
    let (window, cx) = open_window(&project, true, cx);
    step(cx);
    // The map is scanned again after a change.
    window.update(cx, |window, cx| window.reload_map(true, cx));
    assert!(crate::updates::is_busy(), "a scan again of the map counts");
    wait_for(&window, cx, "the scan ends", |window| !window.map_reloading);
    // A project opened from the welcome screen.
    let path = project.path().to_path_buf();
    let (welcome, cx) = cx.add_window_view(|window, cx| {
        ShellWindow::new(None, false, LaunchOverrides::default(), window, cx)
    });
    welcome.update(cx, |window, cx| window.start_scan(path, cx));
    assert!(crate::updates::is_busy(), "the first scan counts");
    wait_for(&welcome, cx, "the project opens", |window| {
        window.project.is_some()
    });
}

/// Where the keyboard stands in the settings panel.
fn panel_cursor(
    window: &Entity<ShellWindow>,
    cx: &mut VisualTestContext,
) -> Option<crate::views::themes_popover::Pick> {
    window.read_with(cx, |window, cx| {
        window.themes_popover.read(cx).cursor().cloned()
    })
}

/// Presses `key` until the keyboard stands on `goal`. Fails when it
/// never does.
fn press_until(
    key: &str,
    goal: crate::views::themes_popover::Pick,
    window: &Entity<ShellWindow>,
    cx: &mut VisualTestContext,
) {
    for _ in 0..80 {
        if panel_cursor(window, cx).as_ref() == Some(&goal) {
            return;
        }
        cx.simulate_keystrokes(key);
        step(cx);
    }
    panic!(
        "{key} never reached {goal:?}, it stands on {:?}",
        panel_cursor(window, cx)
    );
}

/// Goes down to the row of `goal` with the arrow keys, then sideways to it.
fn reach(
    goal: crate::views::themes_popover::Pick,
    window: &Entity<ShellWindow>,
    cx: &mut VisualTestContext,
) {
    for _ in 0..80 {
        let at = panel_cursor(window, cx);
        if at.as_ref().map(std::mem::discriminant) == Some(std::mem::discriminant(&goal)) {
            break;
        }
        cx.simulate_keystrokes("down");
        step(cx);
    }
    press_until("right", goal, window, cx);
}

fn settings_open(window: &Entity<ShellWindow>, cx: &mut VisualTestContext) -> bool {
    window.read_with(cx, |window, _| window.themes_open && !window.themes_closing)
}

/// The settings panel can be opened with a key, every choice in it can be
/// made with keys alone, and Esc closes it.
#[gpui::test]
fn the_settings_can_be_used_with_the_keyboard_alone(cx: &mut TestAppContext) {
    use crate::sound::Loudness;
    use crate::theme::ThemeId;
    use crate::views::themes_popover::Pick;

    let _lock = crate::platform::motion_switch_lock();
    let _config = TestConfigFolder::new();
    let project = SampleProject::with_a_change("settings-keys");
    let (window, cx) = open_window(&project, false, cx);
    cx.update(|_, cx| cx.set_global(agent_view::FoundAgents(Some(Vec::new()))));
    cx.simulate_keystrokes("escape");
    step(cx);
    assert!(!settings_open(&window, cx));

    // A key opens the panel, and Esc closes it.
    cx.simulate_keystrokes("secondary-,");
    step(cx);
    assert!(settings_open(&window, cx), "a key opens the settings");
    assert_eq!(panel_cursor(&window, cx), None);
    cx.simulate_keystrokes("escape");
    for _ in 0..6 {
        step(cx);
    }
    assert!(
        !window.read_with(cx, |window, _| window.themes_open),
        "Esc closes it"
    );
    cx.simulate_keystrokes("secondary-,");
    step(cx);
    assert!(settings_open(&window, cx));

    // The ring of the keys shows from the first key, stays while keys are
    // used, and goes when the mouse moves over the panel.
    cx.simulate_keystrokes("down");
    step(cx);
    assert!(panel_cursor(&window, cx).is_some());
    step(cx);
    assert!(
        panel_cursor(&window, cx).is_some(),
        "it stays while no mouse moves"
    );
    let size = cx.update(|window, _| window.viewport_size());
    let over_panel = |dx: f32| gpui::point(size.width - gpui::px(200.0 + dx), gpui::px(150.0));
    cx.simulate_mouse_move(over_panel(0.0), None, Modifiers::none());
    step(cx);
    assert_eq!(
        panel_cursor(&window, cx),
        None,
        "a moving mouse takes the ring away"
    );
    cx.simulate_keystrokes("down");
    step(cx);
    assert!(panel_cursor(&window, cx).is_some(), "a key brings it back");
    cx.simulate_mouse_move(over_panel(0.0), None, Modifiers::none());
    assert!(
        panel_cursor(&window, cx).is_some(),
        "the same place is no move"
    );
    cx.simulate_mouse_move(over_panel(30.0), None, Modifiers::none());
    assert_eq!(panel_cursor(&window, cx), None);

    // Motion: Less, then Full again, kept in the settings file.
    reach(Pick::Motion(true), &window, cx);
    cx.simulate_keystrokes("enter");
    step(cx);
    let saved = |_: &mut VisualTestContext| AppSettings::load();
    assert!(saved(cx).less_motion, "less motion is kept in the file");
    assert!(cx.update(|_, cx| cx.global::<ThemeStore>().settings.less_motion));
    press_until("left", Pick::Motion(false), &window, cx);
    cx.simulate_keystrokes("space");
    step(cx);
    assert!(!saved(cx).less_motion, "full motion is kept in the file");

    // Sounds: off, then loud.
    reach(Pick::Sound(None), &window, cx);
    cx.simulate_keystrokes("enter");
    step(cx);
    let now = saved(cx);
    assert!(!now.sounds, "off is kept in the file");
    press_until("right", Pick::Sound(Some(Loudness::Loud)), &window, cx);
    cx.simulate_keystrokes("enter");
    step(cx);
    let now = saved(cx);
    assert!(now.sounds && now.sound_loudness == Loudness::Loud);

    // Updates: look now, how they go by themselves, and pre-releases.
    cx.update(|_, cx| {
        cx.set_global(crate::updates::center::UpdateCenter::with(
            crate::updates::install::Platform::Windows,
            crate::updates::fetch::fake::Fake::with(&[]),
            std::sync::Arc::new(crate::updates::verify::fake::FakeMac::good("TEAM123456")),
            std::sync::Arc::new(|_| Ok(())),
        ));
    });
    step(cx);
    reach(Pick::CheckNow, &window, cx);
    cx.simulate_keystrokes("enter");
    for _ in 0..4 {
        step(cx);
    }
    assert!(saved(cx).last_update_check.is_some(), "Check now looked");
    reach(Pick::Auto(0), &window, cx);
    cx.simulate_keystrokes("enter");
    step(cx);
    assert!(!saved(cx).auto_check_updates, "automatic updates are off");
    cx.simulate_keystrokes("right");
    assert_eq!(panel_cursor(&window, cx), Some(Pick::Auto(1)));
    cx.simulate_keystrokes("enter");
    step(cx);
    let now = saved(cx);
    assert!(
        now.auto_check_updates && !now.auto_install_updates,
        "ask first"
    );
    // Not a Mac: there is no choice to install by itself.
    cx.simulate_keystrokes("right");
    assert!(!matches!(panel_cursor(&window, cx), Some(Pick::Auto(2))));
    reach(Pick::Prereleases(true), &window, cx);
    cx.simulate_keystrokes("space");
    step(cx);
    assert!(saved(cx).include_prereleases);

    // A theme, with Tab, and light or dark.
    press_until("shift-tab", Pick::Mode(Some(ThemeMode::Light)), &window, cx);
    cx.simulate_keystrokes("enter");
    step(cx);
    assert_eq!(saved(cx).mode_override, Some(ThemeMode::Light));
    let first_dark = ThemeId::builtin_dark()[0].clone();
    press_until(
        "tab",
        Pick::Theme(first_dark.clone(), ThemeMode::Dark),
        &window,
        cx,
    );
    cx.simulate_keystrokes("enter");
    step(cx);
    assert_eq!(saved(cx).dark_theme, first_dark);

    // Tab walks through every choice once, and comes round again.
    let start = panel_cursor(&window, cx);
    let mut seen = Vec::new();
    for _ in 0..80 {
        cx.simulate_keystrokes("tab");
        let at = panel_cursor(&window, cx);
        if at == start {
            break;
        }
        seen.push(at);
    }
    assert!(seen.len() > 20, "{} choices", seen.len());
    assert!(seen.contains(&Some(Pick::Import)) && seen.contains(&Some(Pick::Agent)));
    assert!(seen.contains(&Some(Pick::Editor(crate::theme::EditorPreference::ALL[0]))));

    // The last choice opens the screen of the agent.
    reach(Pick::Agent, &window, cx);
    cx.simulate_keystrokes("enter");
    step(cx);
    step(cx);
    assert!(agent_screen_shows(&window, cx));
    // And a key opens that screen without the panel.
    cx.simulate_keystrokes("escape");
    step(cx);
    assert!(!agent_screen_shows(&window, cx));
    cx.simulate_keystrokes("secondary-shift-a");
    step(cx);
    assert!(
        agent_screen_shows(&window, cx),
        "a key opens the agent screen"
    );
}
