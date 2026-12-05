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

    /// A copy of `fixtures/cli-rust`, a multi-command Rust CLI project.
    fn fixture_cli_rust(name: &str) -> Self {
        let root =
            std::env::temp_dir().join(format!("und-window-test-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let repository = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
        crate::canvas::parts::sample::copy_folder(&repository.join("fixtures/cli-rust"), &root);
        Self { root }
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

    /// A copy of `fixtures/typescript`, a building-only TypeScript project
    /// (`PartsPicture::from_store` returns `None`).
    fn fixture_typescript(name: &str) -> Self {
        let root =
            std::env::temp_dir().join(format!("und-window-test-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let repository = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
        crate::canvas::parts::sample::copy_folder(&repository.join("fixtures/typescript"), &root);
        Self { root }
    }

    /// `fixture_webapp`, scanned, with the canned features of `good.json`
    /// stored as if an agent explained it: way 1 shows the picture by
    /// feature with its three features at once.
    fn explained_webapp(name: &str) -> Self {
        let project = Self::fixture_webapp(name);
        let report = und_core::scan(&und_core::ScanOptions {
            root: project.root.clone(),
            db_path: None,
            force: true,
        })
        .expect("the fixture scans");
        let mut store = und_core::store::Store::open(&report.db_path).unwrap();
        let repository = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
        let answer =
            std::fs::read_to_string(repository.join("crates/core/tests/explain/good.json"))
                .unwrap();
        und_core::explain::apply_features(&mut store, &answer, "Claude Code")
            .expect("the answer is stored");
        project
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
/// and a redraw. GPUI's clock and the picture's (`crate::clock`) move on
/// by one frame together.
fn step(cx: &mut VisualTestContext) {
    cx.update(|window, _| window.refresh());
    cx.executor().advance_clock(Duration::from_millis(40));
    crate::clock::advance(Duration::from_millis(40));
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
        // Git and the reading of the project run on their own threads, on
        // the real clock; the picture's motion does not wait for it.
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

    // Map: an arrow key chooses a block on the bespoke 3D picture, Enter opens
    // its code tray, and Escape closes it.
    assert!(
        shows_parts(&window, cx),
        "plain library opens on bespoke 3D picture"
    );
    assert_eq!(window.read_with(cx, |w, _| w.parts.selected), None);
    cx.simulate_keystrokes("right");
    let first = window
        .read_with(cx, |w, _| w.parts.selected)
        .expect("an arrow key selects a block on the bespoke 3D map");
    cx.simulate_keystrokes("down");
    let second = window
        .read_with(cx, |w, _| w.parts.selected)
        .expect("the next arrow key selects a block");
    assert_ne!(first, second, "the arrow key moves on");

    // Map: Enter shows the chosen block's code in the tray, Escape closes it.
    cx.simulate_keystrokes("enter");
    wait_for(
        &window,
        cx,
        "Enter opens the chosen block's code",
        |window| window.parts.block_code_path().is_some(),
    );
    cx.simulate_keystrokes("escape");
    assert!(window.read_with(cx, |w, _| w.parts.selected.is_none()));

    // Map: R turns the bespoke 3D picture a quarter.
    let turn = window.read_with(cx, |window, _| window.parts.camera.turn);
    cx.simulate_keystrokes("r");
    assert_ne!(
        window.read_with(cx, |window, _| window.parts.camera.turn),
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
    let (window, cx) = open_window(&project, true, cx);

    cx.simulate_keystrokes("secondary-3");
    step(cx);
    assert!(cx.debug_bounds("canvas-mode-parts").is_some());
    assert!(cx.debug_bounds("canvas-mode-stack").is_none());

    // Click the first A/B/C/D choice badge directly on the bespoke 3D picture.
    let answer = window.read_with(cx, |window, _| {
        window
            .project
            .as_ref()
            .unwrap()
            .quiz
            .current_question()
            .expect("the sample project has a quiz")
            .answer
    });
    let choice = 0usize;
    let place = target_place(
        &window,
        cx,
        crate::canvas::parts_frame::Target::QuizChoice(choice),
    );

    cx.simulate_click(place, Modifiers::none());

    window.read_with(cx, |window, _| {
        let quiz = &window.project.as_ref().unwrap().quiz;
        if choice == answer {
            assert!(
                quiz.is_current_answered(),
                "the right badge answers the question"
            );
        } else {
            assert!(
                matches!(quiz.second_try, Some(QuizSecondTry::Offered(wrong)) if wrong == choice)
                    || quiz.is_current_answered(),
                "a wrong badge counts as the answer that was picked"
            );
        }
    });
}

#[gpui::test]
fn a_click_on_a_changed_block_shows_its_change(cx: &mut TestAppContext) {
    let _config = TestConfigFolder::new();
    let project = SampleProject::with_a_change("changes-click");
    let (window, cx) = open_window(&project, true, cx);

    cx.simulate_keystrokes("secondary-4");
    wait_for(&window, cx, "the changes are read", |window| {
        window.project.as_ref().unwrap().changes.impact.is_some()
    });
    step(cx);
    assert!(cx.debug_bounds("canvas-mode-parts").is_some());
    assert!(cx.debug_bounds("canvas-mode-stack").is_none());

    let place = window.read_with(cx, |window, _| {
        let proj = window.project.as_ref().unwrap();
        assert_eq!(proj.changes.selected_file, None);
        let root = &proj.root;
        let pic = window.parts.picture(root).expect("bespoke 3D picture");
        let (scene, words) = window.parts.active_scene_and_words(&pic);
        let target =
            crate::canvas::parts::focus_target_for_file(scene, words, &proj.index, "src/format.ts")
                .expect("changed file maps onto bespoke 3D scene");
        let memo = window.parts.memo.borrow();
        let origin = memo.origin.expect("the picture was painted");
        let view = memo.view.expect("frame view is set");
        let area = match target {
            crate::canvas::parts::FocusTarget::Block(b) => scene.block(b).area,
            crate::canvas::parts::FocusTarget::Slab(s) => scene.slab(s).area,
            crate::canvas::parts::FocusTarget::Ground(g) => scene.grounds[g].area,
        };
        let p = view.at(
            area.x + area.width * 0.5,
            area.y + area.height * 0.5,
            area.z + area.depth * 0.5,
        );
        gpui::point(gpui::px(origin.x + p.x), gpui::px(origin.y + p.y))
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
    // Beat pills sit left-to-right on a single baseline above the full explanation.
    let first_y = f32::from(rows_at_first[0].origin.y);
    let first_h = f32::from(rows_at_first[0].size.height);
    for pair in rows_at_first.windows(2) {
        assert!(
            pair[1].origin.x >= pair[0].origin.x + pair[0].size.width,
            "beat pills must not overlap horizontally: {:?} vs {:?}",
            pair[0],
            pair[1]
        );
    }
    for row in &rows_at_first {
        assert!((f32::from(row.origin.y) - first_y).abs() <= 0.5);
        assert!((f32::from(row.size.height) - first_h).abs() <= 1.0);
    }
    assert!(in_full_at_first.origin.y >= rows_at_first[0].origin.y + rows_at_first[0].size.height);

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
        for pair in rows.windows(2) {
            assert!(pair[1].origin.x >= pair[0].origin.x + pair[0].size.width);
        }
        assert!(
            in_full.origin.y >= rows[0].origin.y + rows[0].size.height,
            "full text overlaps beat strip at step {at}"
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

    // B is retired: pressing B never drops back to the old building.
    cx.simulate_keystrokes("b");
    step(cx);
    assert!(shows_parts(&window, cx), "bespoke 3D picture stays active");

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

    // Switching tabs keeps the bespoke 3D picture active across every tab.
    cx.simulate_keystrokes("secondary-2");
    step(cx);
    assert!(shows_parts(&window, cx));
    cx.simulate_keystrokes("secondary-1");
    step(cx);
    assert!(
        shows_parts(&window, cx),
        "bespoke 3D picture persists across tabs"
    );
}

#[gpui::test]
fn a_web_app_with_a_server_opens_on_the_parts_picture(cx: &mut TestAppContext) {
    use_the_parts_picture(false, cx);
}

#[gpui::test]
fn the_parts_picture_works_with_less_motion(cx: &mut TestAppContext) {
    use_the_parts_picture(true, cx);
}

/// Writes `text` into the project's file `path` and waits until the map
/// is read again, as after a save in an editor.
fn save_and_read_again(
    project: &SampleProject,
    path: &str,
    text: &str,
    window: &Entity<ShellWindow>,
    cx: &mut VisualTestContext,
) {
    std::fs::write(project.path().join(path), text).unwrap();
    let before = window.read_with(cx, |window, _| window.map_print.clone());
    wait_for(window, cx, "no other reading of the map", |window| {
        !window.map_reloading
    });
    window.update(cx, |window, cx| window.reload_map(true, cx));
    wait_for(window, cx, "the map is read again", |window| {
        !window.map_reloading && window.map_print != before
    });
    step(cx);
}

/// A saved file that leaves the followed request as it was keeps the
/// walk at its stop, and the chosen block; a save that changes the
/// request's stops starts the walk again from the stop still there, and
/// says so (#410).
#[gpui::test]
fn a_saved_file_keeps_the_walk_and_the_chosen_block(cx: &mut TestAppContext) {
    let _config = TestConfigFolder::new();
    let project = SampleProject::web_app_and_server("keep-walk");
    let (window, cx) = open_window(&project, true, cx);
    step(cx);
    cx.simulate_keystrokes("escape");
    wait_for(&window, cx, "Esc shows the map", |window| {
        window.ways_in.is_none()
    });
    let reading = |window: &Entity<ShellWindow>, cx: &mut VisualTestContext| {
        window.read_with(cx, |window, _| window.parts.reading())
    };
    let changed = |window: &Entity<ShellWindow>, cx: &mut VisualTestContext| {
        window.read_with(cx, |window, _| window.parts.mode_now().walk_changed)
    };
    cx.simulate_keystrokes("enter");
    cx.simulate_keystrokes("right");
    wait_for(&window, cx, "the second stop", |window| {
        window.parts.reading() == Some(("src/api.ts".to_string(), 4))
    });

    // A comment in a server file that is not on the walk.
    let main = "from fastapi import FastAPI\n\nfrom .scans import router\n\n# The app.\napp = FastAPI()\napp.include_router(router)\n";
    save_and_read_again(&project, "backend/app/main.py", main, &window, cx);
    assert_eq!(
        reading(&window, cx),
        Some(("src/api.ts".to_string(), 4)),
        "the walk stays at its stop"
    );
    assert_eq!(changed(&window, cx), None, "nothing to say");

    // The request no longer goes through the helper: the walk starts
    // again from the stop that is still there, and says so.
    let api = crate::canvas::parts::sample::FILES
        .iter()
        .find(|(path, _)| *path == "src/api.ts")
        .unwrap()
        .1
        .replace(
            "return postJson('/scans');",
            "return fetch('/scans', { method: 'POST' });",
        );
    save_and_read_again(&project, "src/api.ts", &api, &window, cx);
    assert_eq!(reading(&window, cx), Some(("src/api.ts".to_string(), 4)));
    assert_eq!(
        changed(&window, cx),
        Some(crate::canvas::parts::WALK_CHANGED_FROM_HERE),
        "the walk says it changed"
    );
    // The next step goes on along the new way, and the sentence goes.
    cx.simulate_keystrokes("right");
    wait_for(&window, cx, "the server's stop", |window| {
        window.parts.reading() == Some(("backend/app/scans.py".to_string(), 6))
    });
    assert_eq!(changed(&window, cx), None);

    // A chosen block stays chosen.
    cx.simulate_keystrokes("escape");
    wait_for(&window, cx, "Esc stops following", |window| {
        window.parts.reading().is_none()
    });
    cx.simulate_keystrokes("right");
    let chosen = window.read_with(cx, |window, _| window.parts.selected);
    assert!(chosen.is_some());
    let main = format!("{main}# More.\n");
    save_and_read_again(&project, "backend/app/main.py", &main, &window, cx);
    assert_eq!(
        window.read_with(cx, |window, _| window.parts.selected),
        chosen,
        "the chosen block stays"
    );
}

/// Esc on the picture with nothing left to leave there does nothing and
/// plays no sound.
#[gpui::test]
fn esc_on_the_picture_leaves_the_building_behind_it_alone(cx: &mut TestAppContext) {
    use crate::sound::Heard;
    let _config = TestConfigFolder::new();
    let heard = Heard::new();
    let project = SampleProject::web_app_and_server("esc-building");
    let (window, cx) = open_window(&project, true, cx);
    step(cx);
    cx.simulate_keystrokes("escape");
    wait_for(&window, cx, "the picture shows", |window| {
        window.ways_in.is_none() && window.shows_parts()
    });
    for _ in 0..4 {
        step(cx);
    }
    heard.take();

    cx.simulate_keystrokes("escape");
    for _ in 0..4 {
        step(cx);
    }
    assert_eq!(heard.take(), [], "nothing to leave, nothing heard");
    assert!(shows_parts(&window, cx));
}

#[gpui::test]
fn a_project_without_a_server_opens_on_the_building(cx: &mut TestAppContext) {
    let _config = TestConfigFolder::new();
    let project = SampleProject::new("no-server");
    let (window, cx) = open_window(&project, true, cx);
    step(cx);
    // The map opens on Ways In with a bespoke 3D picture ready; way 1 leads
    // to Story (with bespoke 3D canvas active) when no agent is configured.
    assert_eq!(tab(&window, cx), ActiveTab::Map);
    assert!(asks(&window, cx));
    assert!(shows_parts(&window, cx));
    cx.simulate_keystrokes("1");
    assert_eq!(tab(&window, cx), ActiveTab::Story);
    step(cx);
    assert!(cx.debug_bounds("canvas-mode-parts").is_some());
    assert!(cx.debug_bounds("canvas-mode-stack").is_none());
    cx.simulate_keystrokes("secondary-1");
    assert!(!asks(&window, cx), "the question is asked once");
    assert!(shows_parts(&window, cx));
    // B does nothing here (no old building fallback).
    cx.simulate_keystrokes("b");
    step(cx);
    assert!(shows_parts(&window, cx));
    // Arrow keys walk the bespoke 3D picture's blocks.
    cx.simulate_keystrokes("right");
    assert!(window.read_with(cx, |w, _| w.parts.selected.is_some()));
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

    // `3`: highlights way 3; Enter focuses its line so it takes typing, the
    // small picture lights what matches, and Enter shows the places on the
    // picture.
    open_again(&project, &window, cx);
    cx.simulate_keystrokes("3");
    step(cx);
    assert!(asks(&window, cx), "way 3 waits to be focused");
    assert!(window.read_with(cx, |window, _| {
        let ways = window.ways_in.as_ref().unwrap();
        ways.chosen == 2 && !ways.typing
    }));
    cx.simulate_keystrokes("enter");
    step(cx);
    assert!(window.read_with(cx, |window, _| { window.ways_in.as_ref().unwrap().typing }));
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
    cx.simulate_keystrokes("3 enter q z x j");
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

/// Selecting way 3 does not hijack 1, 2 or /; Enter or a click on way 3's
/// line focuses typing (so 1, 2 and / go into the line), first Esc exits
/// and clears typing, second Esc leaves for the map, and Enter submits (#406).
#[gpui::test]
fn way_three_typing_requires_enter_or_click_and_escape_steps_back(cx: &mut TestAppContext) {
    let _config = TestConfigFolder::new();
    let project = SampleProject::web_app_and_server("way3-typing-keys");
    let (window, cx) = open_window(&project, true, cx);
    step(cx);
    assert!(asks(&window, cx));

    let way_state = |window: &Entity<ShellWindow>, cx: &mut VisualTestContext| {
        window.read_with(cx, |window, _| {
            window.ways_in.as_ref().map(|ways| {
                (
                    ways.chosen,
                    ways.typing,
                    ways.typed.clone(),
                    ways.found.len(),
                )
            })
        })
    };
    let search_open = |window: &Entity<ShellWindow>, cx: &mut VisualTestContext| {
        window.read_with(cx, |window, _| window.project.as_ref().unwrap().search_open)
    };

    // 1. Selecting way 3 via arrow keys does not focus typing: letters do
    // not enter the line, and /, 1 and 2 keep working as shortcuts.
    cx.simulate_keystrokes("right right");
    assert_eq!(way_state(&window, cx), Some((2, false, String::new(), 0)));
    cx.simulate_keystrokes("a b");
    assert_eq!(way_state(&window, cx), Some((2, false, String::new(), 0)));
    cx.simulate_keystrokes("/");
    step(cx);
    assert!(
        search_open(&window, cx),
        "/ opens search while way 3 is not typing"
    );
    cx.simulate_keystrokes("escape");
    wait_for(&window, cx, "Esc closes search", |window| {
        !window.project.as_ref().unwrap().search_open
    });
    assert!(
        asks(&window, cx),
        "closing search stays on the first screen"
    );
    cx.simulate_keystrokes("1");
    wait_for(&window, cx, "1 still goes way 1", |window| {
        window.ways_in.is_none() && window.parts.follow.is_some()
    });

    // Selecting way 3 via `3` also keeps `2` working.
    open_again(&project, &window, cx);
    cx.simulate_keystrokes("3");
    assert_eq!(way_state(&window, cx), Some((2, false, String::new(), 0)));
    cx.simulate_keystrokes("2");
    wait_for(&window, cx, "2 still goes way 2", |window| {
        window.ways_in.is_none()
            && window.project.as_ref().unwrap().active_tab == ActiveTab::Changes
    });

    // 2. Pressing Enter on way 3 focuses typing: 1, 2, / and letters enter
    // the line instead of triggering shortcuts.
    open_again(&project, &window, cx);
    cx.simulate_keystrokes("3 enter");
    assert_eq!(way_state(&window, cx), Some((2, true, String::new(), 0)));
    cx.simulate_keystrokes("1 2 / s c a n");
    assert!(asks(&window, cx));
    assert!(!search_open(&window, cx), "/ is typed while focused");
    assert_eq!(tab(&window, cx), ActiveTab::Map);
    assert_eq!(
        way_state(&window, cx).map(|(c, t, text, _)| (c, t, text)),
        Some((2, true, "12/scan".to_string()))
    );
    cx.simulate_keystrokes("backspace");
    assert_eq!(
        way_state(&window, cx).map(|(c, t, text, _)| (c, t, text)),
        Some((2, true, "12/sca".to_string()))
    );

    // 3. First Esc exits and clears typing while staying on the first
    // screen; shortcuts work again, and second Esc leaves for the map.
    cx.simulate_keystrokes("escape");
    step(cx);
    assert!(asks(&window, cx), "first Esc stays on the first screen");
    assert_eq!(way_state(&window, cx), Some((2, false, String::new(), 0)));
    cx.simulate_keystrokes("/");
    step(cx);
    assert!(search_open(&window, cx), "/ works again after first Esc");
    cx.simulate_keystrokes("escape");
    wait_for(&window, cx, "Esc closes search again", |window| {
        !window.project.as_ref().unwrap().search_open
    });
    cx.simulate_keystrokes("escape");
    wait_for(&window, cx, "second Esc leaves for the map", |window| {
        window.ways_in.is_none()
    });
    assert!(shows_parts(&window, cx));

    // 4. Clicking way 3's typing line focuses typing (even from way 1),
    // accepts 1/2//, and submitting typed text with Enter opens found places.
    open_again(&project, &window, cx);
    assert_eq!(way_state(&window, cx), Some((0, false, String::new(), 0)));
    wait_for(&window, cx, "way 3's typing area is painted", |window| {
        window
            .ways_in
            .as_ref()
            .is_some_and(|ways| ways.memo.borrow().typing_area.is_some())
    });
    let typing_point = window.read_with(cx, |window, _| {
        let memo = window.ways_in.as_ref().unwrap().memo.borrow();
        let origin = memo.origin?;
        let area = memo.typing_area?;
        Some(gpui::point(
            gpui::px(origin.x + area.origin.x + area.size.width / 2.0),
            gpui::px(origin.y + area.origin.y + area.size.height / 2.0),
        ))
    });
    cx.simulate_click(
        typing_point.expect("typing area painted"),
        Modifiers::none(),
    );
    step(cx);
    assert_eq!(way_state(&window, cx), Some((2, true, String::new(), 0)));
    cx.simulate_keystrokes("1 2 /");
    assert!(!search_open(&window, cx));
    assert_eq!(
        way_state(&window, cx).map(|(c, t, text, _)| (c, t, text)),
        Some((2, true, "12/".to_string()))
    );
    // Clear with Esc, click the typing line again, type a real query, and
    // submit with Enter.
    cx.simulate_keystrokes("escape");
    step(cx);
    assert_eq!(way_state(&window, cx), Some((2, false, String::new(), 0)));
    cx.simulate_click(typing_point.unwrap(), Modifiers::none());
    step(cx);
    cx.simulate_keystrokes("c r e a t e space s c a n");
    assert!(window.read_with(cx, |window, _| {
        let ways = window.ways_in.as_ref().unwrap();
        ways.typing && ways.typed == "create scan" && !ways.found.is_empty()
    }));
    cx.simulate_keystrokes("enter");
    wait_for(&window, cx, "Enter submits typed text", |window| {
        window.ways_in.is_none() && window.parts.found.is_some()
    });
    let found_typed = window.read_with(cx, |window, _| {
        window.parts.found.as_ref().unwrap().typed.clone()
    });
    assert_eq!(found_typed, "create scan");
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
    // Q, W and G change when und may spend tokens while an agent is chosen.
    cx.simulate_keystrokes("w");
    assert_eq!(agent_settings(cx).1, SpendRule::AskEveryTime);
    cx.simulate_keystrokes("g");
    assert_eq!(agent_settings(cx).1, SpendRule::GoAhead);
    cx.simulate_keystrokes("q");
    assert_eq!(agent_settings(cx).1, SpendRule::AskOncePerProject);
    // N: no agent. While "No agent" is chosen, spend rules are disabled.
    cx.simulate_keystrokes("n");
    assert_eq!(agent_settings(cx).0, AgentChoice::Off);
    cx.simulate_keystrokes("w");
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
        "No agent found"
    );
    cx.simulate_keystrokes("n");
    assert_eq!(cx.update(|_, cx| agent_view::agent_said(cx)), "No agent");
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

/// Each thing a person does on a plain library's bespoke 3D picture asks for
/// its sound once, and nothing plays while they do nothing.
#[gpui::test]
fn each_key_on_the_building_asks_for_its_sound_once(cx: &mut TestAppContext) {
    use crate::sound::{Heard, Moment::*};
    let _config = TestConfigFolder::new();
    let heard = Heard::new();
    let project = SampleProject::with_a_change("sounds-building");
    let (window, cx) = open_window(&project, false, cx);
    step(cx);
    assert!(asks(&window, cx));
    assert_eq!(heard_after("escape", &heard, cx), [View]);
    assert!(!asks(&window, cx));
    wait_for(&window, cx, "the bespoke picture starts", |window| {
        window.shows_parts() && window.parts.has_begun()
    });
    step(cx);
    heard.take();
    for _ in 0..10 {
        step(cx);
    }
    assert!(
        heard.take().is_empty(),
        "nothing plays while nothing happens"
    );

    // Choosing a block, rotating, opening its code tray, and stepping Story.
    assert_eq!(heard_after("right", &heard, cx), [Select]);
    assert_eq!(heard_after("r", &heard, cx), [View]);
    assert_eq!(heard_after("enter", &heard, cx), [Press]);
    assert_eq!(heard_after("escape", &heard, cx), [Select]);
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
            // The tray that shows a file slides out and moves the picture:
            // let it finish before the picture is looked at.
            step(cx);
            wait_for(&window, cx, "the picture stands still again", |window| {
                !window.parts.keeps_moving(true, true) && !window.parts.tray_leaving()
            });
            for _ in 0..3 {
                step(cx);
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
            "sudo apt install ./und-linux-x64.deb".to_string(),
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

/// Seals the project's map with another key, as if someone else had made
/// it (#401).
fn make_foreign(project: &SampleProject) {
    let store =
        und_core::store::Store::open(&und_core::store::Store::default_path(&project.root)).unwrap();
    store.set_meta("map_seal", "00").unwrap();
}

/// How many maps were moved aside in the project's `.und` folder.
fn set_aside(project: &SampleProject) -> usize {
    std::fs::read_dir(project.root.join(".und"))
        .unwrap()
        .flatten()
        .filter(|entry| {
            let name = entry.file_name().to_string_lossy().to_string();
            name.starts_with("graph.db.from-someone-")
                && !name.ends_with("-wal")
                && !name.ends_with("-shm")
        })
        .count()
}

fn map_is_mine(project: &SampleProject) -> bool {
    und_core::store::Store::open(&und_core::store::Store::default_path(&project.root))
        .unwrap()
        .is_mine()
}

/// A project whose map someone else made (#401): the exact picture shows
/// as for any project, one sentence says why the other person's words are
/// left out, and its button and F start fresh with a map of one's own,
/// each only after a yes, moving the old map aside.
#[gpui::test]
fn a_map_someone_else_made_shows_the_picture_and_starts_fresh(cx: &mut TestAppContext) {
    use crate::canvas::parts_frame::ActionKey;
    let _config = TestConfigFolder::new();
    let project = SampleProject::fixture_webapp("someone-elses-map");
    und_core::scan(&und_core::ScanOptions {
        root: project.root.clone(),
        db_path: None,
        force: false,
    })
    .unwrap();
    make_foreign(&project);
    assert!(!map_is_mine(&project));

    let (window, cx) = open_window(&project, true, cx);
    step(cx);
    assert!(asks(&window, cx));
    assert!(
        cx.debug_bounds("foreign-map-banner").is_none(),
        "the banner waits until the ways-in screen leaves"
    );
    cx.simulate_keystrokes("escape");
    wait_for(&window, cx, "the exact picture shows", |window| {
        window.shows_parts() && window.parts.has_begun()
    });
    let foreign = |window: &Entity<ShellWindow>, cx: &mut VisualTestContext| {
        window.read_with(cx, |window, _| {
            let root = window.project.as_ref().unwrap().root.clone();
            window
                .parts
                .picture(&root)
                .is_some_and(|picture| picture.foreign)
        })
    };
    assert!(foreign(&window, cx), "the picture knows whose map it is");

    // A click on "Start fresh" only asks; the yes moves the map aside.
    let button = button_place(&window, cx, ActionKey::StartFresh);
    cx.simulate_click(button, Modifiers::none());
    let yes = button_place(&window, cx, ActionKey::SureFresh);
    assert!(!map_is_mine(&project), "one click changes nothing");
    assert_eq!(set_aside(&project), 0);
    cx.simulate_click(yes, Modifiers::none());
    wait_for(&window, cx, "the map is one's own", |_| {
        map_is_mine(&project)
    });
    assert_eq!(set_aside(&project), 1, "the old map is kept aside");
    wait_for(&window, cx, "the picture is read again", |window| {
        let root = window.project.as_ref().unwrap().root.clone();
        window
            .parts
            .picture(&root)
            .is_some_and(|picture| !picture.foreign)
    });
    assert!(shows_parts(&window, cx));
    step(cx);
    let has_button =
        |window: &ShellWindow| {
            window.parts.memo.borrow().hits.iter().any(|hit| {
                hit.target == crate::canvas::parts_frame::Target::Key(ActionKey::StartFresh)
            })
        };
    wait_for(&window, cx, "the button is gone", |window| {
        !has_button(window)
    });

    // Someone else's again; this time F starts fresh.
    make_foreign(&project);
    open_again(&project, &window, cx);
    cx.simulate_keystrokes("escape");
    wait_for(&window, cx, "the exact picture shows again", |window| {
        window.shows_parts() && window.parts.has_begun()
    });
    assert!(foreign(&window, cx));
    cx.simulate_keystrokes("f");
    for _ in 0..10 {
        step(cx);
    }
    assert!(!map_is_mine(&project), "one F changes nothing");
    // Esc keeps the map; then F asks again and a second F is the yes.
    cx.simulate_keystrokes("escape");
    step(cx);
    assert!(window.read_with(cx, |window, _| !window.parts.fresh_asked));
    cx.simulate_keystrokes("f");
    wait_for(&window, cx, "F asks", |window| window.parts.fresh_asked);
    cx.simulate_keystrokes("f");
    wait_for(&window, cx, "F starts fresh", |_| map_is_mine(&project));
    assert_eq!(set_aside(&project), 2);
    wait_for(&window, cx, "the picture is read again after F", |window| {
        let root = window.project.as_ref().unwrap().root.clone();
        window
            .parts
            .picture(&root)
            .is_some_and(|picture| !picture.foreign)
    });
}

/// A `.und` folder copied from one of the person's projects into another
/// (#398): the second opens on its own exact picture, way 1 shows none of
/// the first one's features, one sentence names the folder the map was
/// made for, and "Start fresh here" asks once, then keeps the old map
/// aside and makes a map of this folder's own.
#[gpui::test]
fn a_map_copied_from_another_project_shows_none_of_it(cx: &mut TestAppContext) {
    use crate::canvas::parts_frame::ActionKey;
    let _config = TestConfigFolder::new();
    // The first project, explained with the canned answer.
    let first = SampleProject::fixture_webapp("copied-map-first");
    und_core::scan(&und_core::ScanOptions {
        root: first.root.clone(),
        db_path: None,
        force: false,
    })
    .unwrap();
    let answer = std::fs::read_to_string(
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../core/tests/explain/good.json"),
    )
    .unwrap();
    let db = und_core::store::Store::default_path(&first.root);
    let mut store = und_core::store::Store::open(&db).unwrap();
    und_core::explain::apply_features(&mut store, &answer, "Claude Code").unwrap();
    drop(store);

    // Another web app with a server, with the first one's `.und` folder.
    let second = SampleProject {
        root: std::env::temp_dir().join(format!(
            "und-window-test-copied-map-second-{}",
            std::process::id()
        )),
    };
    crate::canvas::parts::sample::write_files(
        &second.root,
        crate::canvas::parts::sample::FETCH_FILES,
    );
    crate::canvas::parts::sample::copy_folder(&first.root.join(".und"), &second.root.join(".und"));

    let (window, cx) = open_window(&second, true, cx);
    step(cx);
    assert!(asks(&window, cx));
    cx.simulate_keystrokes("1");
    wait_for(&window, cx, "way 1 leaves the question", |window| {
        window.ways_in.is_none()
    });
    step(cx);
    assert!(shows_parts(&window, cx), "the exact picture of the second");
    assert!(!window.read_with(cx, |window, _| window.parts.shows_by_feature()));
    let from = window.read_with(cx, |window, _| {
        let root = window.project.as_ref().unwrap().root.clone();
        window
            .parts
            .picture(&root)
            .and_then(|picture| picture.from_folder.clone())
    });
    let first_path = first.root.canonicalize().unwrap();
    assert_eq!(
        from.as_deref(),
        first_path.to_str(),
        "the sentence names it"
    );

    // One click only asks; the yes keeps the old map aside.
    cx.simulate_keystrokes("escape");
    step(cx);
    let button = button_place(&window, cx, ActionKey::StartFresh);
    cx.simulate_click(button, Modifiers::none());
    let yes = button_place(&window, cx, ActionKey::SureFresh);
    assert!(!map_is_mine(&second), "one click changes nothing");
    cx.simulate_click(yes, Modifiers::none());
    wait_for(&window, cx, "the map is this folder's own", |_| {
        map_is_mine(&second)
    });
    assert_eq!(set_aside(&second), 1, "the old map is kept aside");
    // The first project keeps everything.
    let store = und_core::store::Store::open(&db).unwrap();
    assert!(store.is_mine());
    assert_eq!(store.features().unwrap().len(), 3);
}

/// A plain library project (`fixtures/typescript`, using the general bespoke
/// 3D layout) whose map someone else made (#226): the bespoke 3D picture marks
/// it foreign with "Start fresh", confirming moves the old map aside, reseals
/// the new map, and clears the foreign state.
#[gpui::test]
fn a_building_only_foreign_map_shows_the_banner_and_starts_fresh(cx: &mut TestAppContext) {
    use crate::canvas::parts_frame::{ActionKey, Target};
    let _config = TestConfigFolder::new();
    let project = SampleProject::fixture_typescript("building-foreign-map");
    und_core::scan(&und_core::ScanOptions {
        root: project.root.clone(),
        db_path: None,
        force: false,
    })
    .unwrap();
    make_foreign(&project);
    assert!(!map_is_mine(&project));

    let (window, cx) = open_window(&project, true, cx);
    step(cx);
    assert!(asks(&window, cx));
    cx.simulate_keystrokes("escape");
    wait_for(&window, cx, "the bespoke picture shows", |window| {
        window.ways_in.is_none() && window.shows_parts()
    });
    window.read_with(cx, |window, _| {
        let proj = window.project.as_ref().unwrap();
        assert!(proj.foreign, "ProjectState knows the map is foreign");
        assert!(proj.from_folder.is_none());
        let pic = window.parts.picture(&proj.root).unwrap();
        assert!(pic.foreign, "PartsPicture carries foreign state");
    });

    // Pressing F ("Start fresh") only asks; nothing changes yet.
    let start_pt = target_place(&window, cx, Target::Key(ActionKey::StartFresh));
    cx.simulate_click(start_pt, Modifiers::none());
    step(cx);
    assert!(!map_is_mine(&project), "one click changes nothing");
    assert_eq!(set_aside(&project), 0);
    assert!(window.read_with(cx, |window, _| window.parts.fresh_asked));

    // Clicking "Keep this map" cancels confirmation.
    let keep_pt = target_place(&window, cx, Target::Key(ActionKey::KeepMap));
    cx.simulate_click(keep_pt, Modifiers::none());
    step(cx);
    assert!(window.read_with(cx, |window, _| !window.parts.fresh_asked));
    assert!(!map_is_mine(&project));
    assert_eq!(set_aside(&project), 0);

    // Escape also cancels confirmation.
    cx.simulate_keystrokes("f");
    step(cx);
    assert!(window.read_with(cx, |window, _| window.parts.fresh_asked));
    cx.simulate_keystrokes("escape");
    step(cx);
    assert!(window.read_with(cx, |window, _| !window.parts.fresh_asked));
    assert!(!map_is_mine(&project));

    // Confirming reseals the map, moves the old one aside, and clears foreign.
    cx.simulate_keystrokes("f");
    let confirm_pt = target_place(&window, cx, Target::Key(ActionKey::SureFresh));
    cx.simulate_click(confirm_pt, Modifiers::none());
    wait_for(&window, cx, "the map is one's own", |_| {
        map_is_mine(&project)
    });
    assert_eq!(set_aside(&project), 1, "the old map is kept aside");
    wait_for(&window, cx, "ProjectState clears foreign", |window| {
        window.project.as_ref().is_some_and(|proj| !proj.foreign)
    });
}

/// A plain library project with a `.und` folder copied from another of the
/// person's projects (#226 / #398): names the original folder, offers
/// "Start fresh here" on the bespoke 3D picture, and reseals cleanly on
/// confirmation.
#[gpui::test]
fn a_building_only_copied_map_names_its_folder_and_starts_fresh(cx: &mut TestAppContext) {
    use crate::canvas::parts_frame::{ActionKey, Target};
    let _config = TestConfigFolder::new();
    let first = SampleProject::fixture_typescript("building-copied-first");
    und_core::scan(&und_core::ScanOptions {
        root: first.root.clone(),
        db_path: None,
        force: false,
    })
    .unwrap();

    let second = SampleProject::new("building-copied-second");
    crate::canvas::parts::sample::copy_folder(&first.root.join(".und"), &second.root.join(".und"));

    let (window, cx) = open_window(&second, true, cx);
    step(cx);
    assert!(asks(&window, cx));
    cx.simulate_keystrokes("escape");
    wait_for(&window, cx, "the bespoke picture shows", |window| {
        window.ways_in.is_none() && window.shows_parts()
    });

    let first_path = first.root.canonicalize().unwrap();
    window.read_with(cx, |window, _| {
        let proj = window.project.as_ref().unwrap();
        assert!(proj.foreign);
        assert_eq!(proj.from_folder.as_deref(), first_path.to_str());
        let pic = window.parts.picture(&proj.root).unwrap();
        assert!(pic.foreign);
        assert_eq!(pic.from_folder.as_deref(), first_path.to_str());
    });

    let start_pt = target_place(&window, cx, Target::Key(ActionKey::StartFresh));
    cx.simulate_click(start_pt, Modifiers::none());
    assert!(!map_is_mine(&second), "one click changes nothing");
    let confirm_pt = target_place(&window, cx, Target::Key(ActionKey::SureFresh));
    cx.simulate_click(confirm_pt, Modifiers::none());
    wait_for(&window, cx, "the map is this folder's own", |_| {
        map_is_mine(&second)
    });
    assert_eq!(set_aside(&second), 1, "the old map is kept aside");
    wait_for(
        &window,
        cx,
        "ProjectState clears foreign and from_folder",
        |window| {
            window
                .project
                .as_ref()
                .is_some_and(|proj| !proj.foreign && proj.from_folder.is_none())
        },
    );
}

/// Serializes window tests that touch `UND_CACHE_DIR` (including tests that
/// expect no private cache folder to be configured).
#[cfg(unix)]
static CACHE_DIR_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// RAII guard for `UND_CACHE_DIR` in window tests: restores the prior value
/// and deletes any temp cache folder on drop.
#[cfg(unix)]
struct CacheDirGuard {
    _lock: std::sync::MutexGuard<'static, ()>,
    prev: Option<std::ffi::OsString>,
    dir: Option<PathBuf>,
}

#[cfg(unix)]
impl CacheDirGuard {
    fn unset() -> Self {
        let lock = CACHE_DIR_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let prev = std::env::var_os(und_core::work_lock::CACHE_DIR_ENV);
        std::env::remove_var(und_core::work_lock::CACHE_DIR_ENV);
        Self {
            _lock: lock,
            prev,
            dir: None,
        }
    }

    fn temp(name: &str) -> Self {
        let lock = CACHE_DIR_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let dir =
            std::env::temp_dir().join(format!("und-window-cache-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let prev = std::env::var_os(und_core::work_lock::CACHE_DIR_ENV);
        std::env::set_var(und_core::work_lock::CACHE_DIR_ENV, &dir);
        Self {
            _lock: lock,
            prev,
            dir: Some(dir),
        }
    }
}

#[cfg(unix)]
impl Drop for CacheDirGuard {
    fn drop(&mut self) {
        match &self.prev {
            Some(val) => std::env::set_var(und_core::work_lock::CACHE_DIR_ENV, val),
            None => std::env::remove_var(und_core::work_lock::CACHE_DIR_ENV),
        }
        if let Some(dir) = &self.dir {
            let _ = std::fs::remove_dir_all(dir);
        }
    }
}

/// RAII guard that chmods a folder to `0o555` and always restores its prior
/// permissions on drop (even on panic), so temp project cleanup never fails.
#[cfg(unix)]
struct ReadOnlyDirGuard {
    path: PathBuf,
    restore_mode: u32,
}

#[cfg(unix)]
impl ReadOnlyDirGuard {
    fn new(path: PathBuf) -> Self {
        use std::os::unix::fs::PermissionsExt;
        let restore_mode = std::fs::metadata(&path)
            .map(|m| m.permissions().mode() & 0o777)
            .unwrap_or(0o755);
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o555)).unwrap();
        Self { path, restore_mode }
    }
}

#[cfg(unix)]
impl Drop for ReadOnlyDirGuard {
    fn drop(&mut self) {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(
            &self.path,
            std::fs::Permissions::from_mode(self.restore_mode),
        );
    }
}

/// A project whose `.und` folder is read-only says so in one sentence,
/// with no SQLite words. Unix only: there a folder can be made read-only
/// for its owner.
#[cfg(unix)]
#[gpui::test]
fn a_read_only_map_folder_is_said_plainly(cx: &mut TestAppContext) {
    let _config = TestConfigFolder::new();
    let _cache = CacheDirGuard::unset();
    cx.update(|cx| {
        let _ = crate::assets::load_bundled_fonts(cx);
        cx.set_global(ThemeStore::new(
            AppSettings::default(),
            ThemeMode::Dark,
            false,
        ));
        crate::register_menus(cx);
    });
    let project = SampleProject::new("read-only-und");
    und_core::scan(&und_core::ScanOptions {
        root: project.path().to_path_buf(),
        db_path: None,
        force: false,
    })
    .unwrap();
    let _ro = ReadOnlyDirGuard::new(project.path().join(".und"));
    let path = project.path().to_path_buf();
    let (window, cx) = cx.add_window_view(|window, cx| {
        ShellWindow::new(Some(path), false, LaunchOverrides::default(), window, cx)
    });
    wait_for(&window, cx, "the error shows", |window| {
        window.error_message.is_some()
    });
    drop(_ro);
    // The scan names the folder by its real path (`/private/var` on macOS).
    let db = und_core::store::Store::default_path(&project.path().canonicalize().unwrap());
    window.read_with(cx, |window, _| {
        assert_eq!(
            window.error_message.as_deref(),
            Some(und_core::trust::ReadOnlyMap::at(&db).to_string().as_str())
        );
        assert!(window.project.is_none());
    });
}

/// A read-only project with a private cache folder opens cleanly via the
/// cache, shows the one-time notice once (not on second open), dismisses
/// cleanly, and refuses pinning without writing into the project (#315).
#[cfg(unix)]
#[gpui::test]
fn a_read_only_project_opens_in_cache_shows_notice_once_and_dismisses_cleanly(
    cx: &mut TestAppContext,
) {
    use crate::canvas::draw::button::HEIGHT;
    let _config = TestConfigFolder::new();
    let _cache = CacheDirGuard::temp("ro-open-once");
    let project = SampleProject::new("ro-cache-open");
    // Read-only project root with no `.und` folder yet (Case D).
    let _ro = ReadOnlyDirGuard::new(project.path().to_path_buf());

    {
        let (window, cx) = open_window(&project, true, cx);
        window.read_with(cx, |window, _| {
            assert_eq!(window.error_message, None);
            let proj = window.project.as_ref().expect("project opened via cache");
            assert!(proj.cached_map, "ProjectState knows the map is in cache");
            assert_eq!(
                proj.cache_notice.as_deref(),
                Some(und_core::trust::CACHED_MAP_NOTICE),
                "first open shows the one-time cache notice"
            );
            assert!(window.pins.is_empty(), "pins start empty in cache mode");
        });
        assert!(
            !project.path().join(".und").exists(),
            "nothing was written into the read-only project folder"
        );
        let cache_db = und_core::und_folder::cache_map_path_for(project.path())
            .unwrap()
            .expect("cache map path resolves");
        assert!(cache_db.is_file(), "map was stored in und's private cache");

        // The notice strip and its glass "Got it" button are drawn and aligned.
        wait_until_drawn(&window, cx, "cache-notice-banner");
        let dismiss_bounds = wait_until_drawn(&window, cx, "cache-notice-dismiss-btn");
        assert_eq!(f32::from(dismiss_bounds.size.height), HEIGHT);
        ends_the_strip(cx, "cache-notice-dismiss-btn", "cache-notice-banner");

        // Clicking "Got it" dismisses the notice cleanly. (The test window keeps
        // the bounds of everything it ever drew, so removal is checked in state.)
        click_on(cx, "cache-notice-dismiss-btn");
        step(cx);
        window.read_with(cx, |window, _| {
            let proj = window.project.as_ref().unwrap();
            assert!(proj.cached_map, "cached_map stays true after dismissal");
            assert_eq!(proj.cache_notice, None, "cache_notice is cleared");
            assert!(!window.shows_cache_notice_banner());
        });

        // Dismiss ways-in, open a file's Code Proof sheet, and click Pin:
        // nothing crashes, nothing is written, and the plain read-only notice shows.
        cx.simulate_keystrokes("escape");
        wait_for(&window, cx, "ways-in closes", |window| {
            window.ways_in.is_none()
        });
        window.update(cx, |window, cx| {
            window.select_on_map("src/main.ts", cx);
        });
        wait_until_drawn(&window, cx, "code-sheet-pin-btn");
        click_on(cx, "code-sheet-pin-btn");
        step(cx);
        window.read_with(cx, |window, _| {
            let proj = window.project.as_ref().unwrap();
            assert!(window.pins.is_empty(), "pin was not added in cache mode");
            assert_eq!(
                proj.notice_message.as_deref(),
                Some(und_core::trust::PINS_OFF_READ_ONLY)
            );
        });
        assert!(
            !project.path().join(".und").exists(),
            "clicking Pin wrote nothing to the read-only project"
        );
    }

    // Reopening the same read-only project in a fresh window does not show the
    // one-time notice again.
    let (window, cx) = open_window(&project, true, cx);
    step(cx);
    cx.update(|window, cx| window.draw(cx).clear());
    window.read_with(cx, |window, _| {
        let proj = window.project.as_ref().unwrap();
        assert!(proj.cached_map, "still recognized as cached map");
        assert_eq!(
            proj.cache_notice, None,
            "one-time notice is not shown on second open"
        );
        assert!(!window.shows_cache_notice_banner());
    });
    assert!(
        cx.debug_bounds("cache-notice-banner").is_none(),
        "banner does not reappear on second open"
    );
}

/// A project whose existing `.und` folder is read-only (Case B) opens via
/// und's private cache and reloads cleanly without failing (#315).
#[cfg(unix)]
#[gpui::test]
fn a_read_only_und_folder_opens_in_cache_and_reloads_cleanly(cx: &mut TestAppContext) {
    let _config = TestConfigFolder::new();
    let _cache = CacheDirGuard::temp("ro-und-reload");
    let project = SampleProject::new("ro-und-cache");
    und_core::scan(&und_core::ScanOptions {
        root: project.path().to_path_buf(),
        db_path: None,
        force: false,
    })
    .unwrap();
    let _ro = ReadOnlyDirGuard::new(project.path().join(".und"));

    let (window, cx) = open_window(&project, true, cx);
    window.read_with(cx, |window, _| {
        let proj = window.project.as_ref().expect("opened via cache");
        assert!(proj.cached_map);
        assert_eq!(
            proj.cache_notice.as_deref(),
            Some(und_core::trust::CACHED_MAP_NOTICE)
        );
    });

    // Reloading without a scan (Store::open_for_project) and with a rescan
    // both succeed and preserve cached_map.
    window.update(cx, |window, cx| {
        window.map_print.clear();
        window.reload_map(false, cx);
    });
    wait_for(&window, cx, "cached map reloads", |window| {
        !window.map_reloading && !window.map_print.is_empty()
    });
    window.read_with(cx, |window, _| {
        let proj = window.project.as_ref().unwrap();
        assert!(proj.cached_map);
        assert_eq!(window.error_message, None);
    });
}

/// Opens the explained `project` on the picture by feature (way 1).
fn open_by_feature<'a>(
    project: &SampleProject,
    less_motion: bool,
    cx: &'a mut TestAppContext,
) -> (Entity<ShellWindow>, &'a mut VisualTestContext) {
    let (window, cx) = open_window(project, less_motion, cx);
    step(cx);
    cx.simulate_keystrokes("1");
    wait_for(&window, cx, "the picture by feature shows", |window| {
        window.ways_in.is_none() && window.parts.shows_by_feature()
    });
    (window, cx)
}

/// The keys of the features on the picture by feature, in `Tab` order.
fn shown_features(window: &Entity<ShellWindow>, cx: &mut VisualTestContext) -> Vec<String> {
    window.read_with(cx, |window, _| {
        window.parts.features().map_or_else(Vec::new, |features| {
            crate::canvas::parts_edit::shown(&features.scene, &features.said)
                .into_iter()
                .map(|shown| shown.key)
                .collect()
        })
    })
}

/// Right after `H` hides a feature, a line says so and `U` or its button
/// shows it again; the last feature on the picture cannot be hidden, so
/// the picture is never empty (#426).
fn hide_and_show_again(less_motion: bool, cx: &mut TestAppContext) {
    use crate::canvas::parts_explain::fake::KEYS;
    use crate::canvas::parts_frame::ActionKey;
    use crate::sound::{Heard, Moment};
    let _config = TestConfigFolder::new();
    let heard = Heard::new();
    let project = SampleProject::explained_webapp(if less_motion {
        "show-again-less"
    } else {
        "show-again"
    });
    let (window, cx) = open_by_feature(&project, less_motion, cx);
    assert_eq!(shown_features(&window, cx), KEYS);
    let hid = |window: &Entity<ShellWindow>, cx: &mut VisualTestContext| {
        window.read_with(cx, |window, _| window.parts.mode_now().hid)
    };
    assert_eq!(hid(&window, cx), None);

    // H hides the first feature; the line names it.
    cx.simulate_keystrokes("tab");
    cx.simulate_keystrokes("h");
    wait_for(&window, cx, "the feature is hidden", |window| {
        window.parts.hid.is_some()
    });
    assert_eq!(shown_features(&window, cx), KEYS[1..]);
    assert_eq!(hid(&window, cx).as_deref(), Some("uploading a video"));
    // U shows it again, selected.
    button_place(&window, cx, ActionKey::ShowAgain);
    cx.simulate_keystrokes("u");
    wait_for(&window, cx, "U shows it again", |window| {
        window.parts.hid.is_none()
    });
    assert_eq!(shown_features(&window, cx), KEYS);
    assert_eq!(
        window.read_with(cx, |window, _| window.parts.edit.selected.clone()),
        Some(KEYS[0].to_string())
    );
    assert_eq!(hid(&window, cx), None);

    // Its button does the same.
    cx.simulate_keystrokes("h");
    wait_for(&window, cx, "the feature is hidden again", |window| {
        window.parts.hid.is_some()
    });
    for _ in 0..10 {
        step(cx);
    }
    let show = button_place(&window, cx, ActionKey::ShowAgain);
    cx.simulate_click(show, Modifiers::none());
    wait_for(&window, cx, "the button shows it again", |window| {
        window.parts.hid.is_none()
    });
    assert_eq!(shown_features(&window, cx), KEYS);

    // Hiding them all: the last one stays, and says why.
    cx.simulate_keystrokes("escape");
    cx.simulate_keystrokes("tab");
    for left in [2, 1] {
        cx.simulate_keystrokes("h");
        wait_for(&window, cx, "one feature less", |window| {
            window.parts.features().is_some_and(|features| {
                crate::canvas::parts_edit::shown(&features.scene, &features.said).len() == left
            })
        });
        for _ in 0..4 {
            step(cx);
        }
    }
    let last = shown_features(&window, cx);
    assert_eq!(last.len(), 1);
    heard.take();
    cx.simulate_keystrokes("h");
    for _ in 0..20 {
        step(cx);
    }
    assert_eq!(shown_features(&window, cx), last, "the last feature stays");
    assert!(heard.take().contains(&Moment::Error));
    window.read_with(cx, |window, _| {
        assert_eq!(window.parts.edit.selected.as_ref(), last.first());
        assert_eq!(
            window.parts.edit.refused.as_deref(),
            Some(crate::canvas::parts_edit::LAST_FEATURE)
        );
    });
}

#[gpui::test]
fn a_hidden_feature_shows_again_and_the_last_one_stays(cx: &mut TestAppContext) {
    hide_and_show_again(false, cx);
}

#[gpui::test]
fn a_hidden_feature_shows_again_with_less_motion(cx: &mut TestAppContext) {
    hide_and_show_again(true, cx);
}

/// A store that refuses (here a map that is no longer the person's own):
/// a refused hide plays the error sound, the feature stays where it was,
/// selected, and the store's sentence shows next to its name; a refused
/// move puts the block back and shows the sentence next to it (#444).
fn refused_hide_and_move(less_motion: bool, cx: &mut TestAppContext) {
    use crate::canvas::parts_explain::fake::KEYS;
    use crate::sound::{Heard, Moment};
    let _config = TestConfigFolder::new();
    let heard = Heard::new();
    let project = SampleProject::explained_webapp(if less_motion {
        "refused-less"
    } else {
        "refused"
    });
    let (window, cx) = open_by_feature(&project, less_motion, cx);
    let db = und_core::store::Store::default_path(&project.root);
    und_core::store::Store::open(&db)
        .unwrap()
        .set_meta("map_seal", "broken")
        .unwrap();
    let refused = |window: &Entity<ShellWindow>, cx: &mut VisualTestContext| {
        window.read_with(cx, |window, _| window.parts.edit.refused.clone())
    };

    // H: refused.
    cx.simulate_keystrokes("tab");
    heard.take();
    cx.simulate_keystrokes("h");
    wait_for(&window, cx, "the hide is refused", |window| {
        window.parts.edit.refused.is_some()
    });
    for _ in 0..20 {
        step(cx);
    }
    assert!(heard.take().contains(&Moment::Error));
    assert_eq!(shown_features(&window, cx), KEYS, "nothing is hidden");
    window.read_with(cx, |window, _| {
        let now = window.parts.mode_now();
        assert_eq!(now.hiding, None, "the feature does not stay sunk");
        assert_eq!(window.parts.edit.selected.as_deref(), Some(KEYS[0]));
        assert_eq!(window.parts.hid, None);
        let edit = now.edit.expect("the feature stays selected");
        assert!(edit.refused.is_some_and(|said| !said.is_empty()));
    });

    // Moving a block: refused too, and said next to the block.
    cx.simulate_keystrokes("escape");
    cx.simulate_keystrokes("tab");
    cx.simulate_keystrokes("right");
    let block = window.read_with(cx, |window, _| window.parts.edit.block.clone());
    assert!(block.is_some(), "a block is selected");
    cx.simulate_keystrokes("space");
    cx.simulate_keystrokes("down");
    for _ in 0..10 {
        step(cx);
    }
    heard.take();
    cx.simulate_keystrokes("enter");
    wait_for(&window, cx, "the move is refused", |window| {
        window.parts.edit.refused.is_some()
    });
    for _ in 0..20 {
        step(cx);
    }
    assert!(heard.take().contains(&Moment::Error));
    assert!(refused(&window, cx).is_some_and(|said| !said.is_empty()));
    window.read_with(cx, |window, _| {
        assert!(!window.parts.edit.carrying());
        assert_eq!(window.parts.edit.selected.as_deref(), Some(KEYS[0]));
        assert_eq!(window.parts.edit.block, block, "the block stays selected");
    });
    assert_eq!(shown_features(&window, cx), KEYS);
}

#[gpui::test]
fn a_refused_hide_or_move_says_why(cx: &mut TestAppContext) {
    refused_hide_and_move(false, cx);
}

#[gpui::test]
fn a_refused_hide_or_move_says_why_with_less_motion(cx: &mut TestAppContext) {
    refused_hide_and_move(true, cx);
}

/// A map that cannot be read as a map (a file that is not a database, and
/// one cut short) is said in plain words, with a button that makes a new
/// map; the project then opens.
#[gpui::test]
fn a_broken_map_is_said_plainly_and_a_new_one_opens(cx: &mut TestAppContext) {
    let _config = TestConfigFolder::new();
    cx.update(|cx| {
        let _ = crate::assets::load_bundled_fonts(cx);
        cx.set_global(ThemeStore::new(
            AppSettings::default(),
            ThemeMode::Dark,
            false,
        ));
        crate::register_menus(cx);
    });
    for (name, cut_short) in [("broken-not-db", false), ("broken-cut", true)] {
        let project = SampleProject::new(name);
        let db = und_core::store::Store::default_path(project.path());
        und_core::scan(&und_core::ScanOptions {
            root: project.path().to_path_buf(),
            db_path: None,
            force: false,
        })
        .unwrap();
        if cut_short {
            let bytes = std::fs::read(&db).unwrap();
            std::fs::write(&db, &bytes[..bytes.len() / 3]).unwrap();
        } else {
            std::fs::write(&db, "these are not the bytes of a map").unwrap();
        }
        let path = project.path().to_path_buf();
        let (window, cx) = cx.add_window_view(|window, cx| {
            ShellWindow::new(Some(path), false, LaunchOverrides::default(), window, cx)
        });
        wait_for(&window, cx, "the broken map is said", |window| {
            window.broken_map.is_some()
        });
        window.read_with(cx, |window, _| {
            assert_eq!(
                window.error_message.as_deref(),
                Some(BROKEN_MAP_TEXT),
                "{name}"
            );
            assert!(window.project.is_none());
        });
        window.update(cx, |window, cx| window.make_new_map(cx));
        wait_for(&window, cx, "the project opens with a new map", |window| {
            window.project.is_some()
        });
        window.read_with(cx, |window, _| {
            assert!(window.broken_map.is_none() && window.error_message.is_none());
        });
    }
}

/// Another project opened over an open one (from the Projects list, with
/// Open Folder, or by a drop): while it is read, a strip above the open
/// project says which project is being read and how far along it is.
#[gpui::test]
fn another_project_read_over_an_open_one_shows_its_progress(cx: &mut TestAppContext) {
    let _config = TestConfigFolder::new();
    let first = SampleProject::new("over-first");
    let second = SampleProject::new("over-second");
    let (window, cx) = open_window(&first, true, cx);
    step(cx);
    assert!(cx.debug_bounds("scan-over-project").is_none());

    let path = second.path().to_path_buf();
    window.update(cx, |window, cx| window.start_scan(path, cx));
    // Drawn at once, before the reading has begun.
    let shown = window.read_with(cx, |window, _| {
        window
            .scanning
            .as_ref()
            .map(|scan| scan.folder_name.clone())
    });
    assert_eq!(
        shown.as_deref(),
        second.path().file_name().and_then(|name| name.to_str())
    );
    assert!(
        cx.debug_bounds("scan-over-project").is_some(),
        "the strip with the progress is drawn over the open project"
    );
    assert_eq!(
        window.read_with(cx, |window, _| window
            .project
            .as_ref()
            .unwrap()
            .root
            .clone()),
        first.path().canonicalize().unwrap(),
        "the open project stays while the other one is read"
    );

    let second_root = second.path().canonicalize().unwrap();
    wait_for(&window, cx, "the second project opens", |window| {
        window
            .project
            .as_ref()
            .is_some_and(|proj| proj.root == second_root)
    });
    // (The test window keeps the place of everything it ever drew, so
    // what is gone is checked in the window's own state.)
    assert!(window.read_with(cx, |window, _| {
        window.scanning.is_none() && window.error_message.is_none()
    }));
}

/// Another project that cannot be read: the open project stays, and a
/// sentence the person can see says which project could not be read and
/// why. Esc takes the sentence away.
#[gpui::test]
fn another_project_that_cannot_be_read_says_why_over_the_open_one(cx: &mut TestAppContext) {
    let _config = TestConfigFolder::new();
    let first = SampleProject::new("broken-first");
    let second = SampleProject::new("broken-second");
    let db = und_core::store::Store::default_path(second.path());
    std::fs::create_dir_all(db.parent().unwrap()).unwrap();
    std::fs::write(&db, "these few words are not a database\n").unwrap();
    let (window, cx) = open_window(&first, true, cx);
    step(cx);
    let first_root = first.path().canonicalize().unwrap();

    let path = second.path().to_path_buf();
    window.update(cx, |window, cx| window.start_scan(path, cx));
    wait_for(&window, cx, "the reading ends", |window| {
        window.scanning.is_none()
    });
    step(cx);
    let (root, message) = window.read_with(cx, |window, _| {
        (
            window.project.as_ref().map(|proj| proj.root.clone()),
            window.error_message.clone(),
        )
    });
    assert_eq!(root, Some(first_root), "the open project stays");
    let name = second.path().file_name().unwrap().to_str().unwrap();
    let message = message.expect("the window keeps a sentence");
    assert!(
        message.starts_with(&format!("couldn't read {name}. ")),
        "{message}"
    );
    assert!(
        cx.debug_bounds("scan-error-over-project").is_some(),
        "the sentence is drawn over the open project"
    );

    cx.simulate_keystrokes("escape");
    step(cx);
    assert!(window.read_with(cx, |window, _| window.error_message.is_none()));
    assert!(window.read_with(cx, |window, _| window.project.is_some()));
}

/// Runs the window until the element `selector` has been drawn.
fn wait_until_drawn(
    window: &Entity<ShellWindow>,
    cx: &mut VisualTestContext,
    selector: &'static str,
) -> gpui::Bounds<gpui::Pixels> {
    for _ in 0..400 {
        if let Some(bounds) = cx.debug_bounds(selector) {
            return bounds;
        }
        step(cx);
        std::thread::sleep(Duration::from_millis(5));
    }
    let _ = window;
    panic!("never drawn: {selector}");
}

/// What the Changes tab shows once its reading is done.
fn changes_kind(
    window: &Entity<ShellWindow>,
    cx: &mut VisualTestContext,
) -> crate::views::changes::ChangesViewKind {
    cx.simulate_keystrokes("secondary-4");
    wait_for(window, cx, "the changes are read", |window| {
        let changes = &window.project.as_ref().unwrap().changes;
        !changes.loading && (changes.impact.is_some() || changes.error.is_some())
    });
    window.read_with(cx, |window, _| {
        crate::views::changes::classify_changes_state(&window.project.as_ref().unwrap().changes)
    })
}

/// The folder of the open project is renamed: the window says so, Enter
/// on a file does not claim to open it, the Changes tab does not ask for
/// `git init`, and the button leads back to the projects.
#[gpui::test]
fn a_renamed_project_folder_is_said_and_the_button_leads_back(cx: &mut TestAppContext) {
    let _config = TestConfigFolder::new();
    let project = SampleProject::with_a_change("folder-renamed");
    let moved = project.root.with_extension("moved");
    let _ = std::fs::remove_dir_all(&moved);
    let (window, cx) = open_window(&project, true, cx);
    step(cx);
    // The question away, and a block on the bespoke 3D map selected.
    cx.simulate_keystrokes("escape");
    cx.simulate_keystrokes("right");
    assert!(window.read_with(cx, |w, _| w.parts.selected.is_some()));

    std::fs::rename(&project.root, &moved).unwrap();
    wait_until_drawn(&window, cx, "folder-gone-over-project");

    // Enter on the file: no "opened" for a file that is not there.
    cx.simulate_keystrokes("enter");
    let notice = window.read_with(cx, |window, _| {
        window.project.as_ref().unwrap().notice_message.clone()
    });
    let notice = notice.expect("Enter says something");
    assert!(!notice.starts_with("opened"), "{notice}");
    assert!(notice.contains("moved or deleted"), "{notice}");

    assert_eq!(
        changes_kind(&window, cx),
        crate::views::changes::ChangesViewKind::FolderGone
    );

    // A click on "Back to projects".
    cx.simulate_keystrokes("secondary-1");
    let button = wait_until_drawn(&window, cx, "folder-gone-back-btn");
    cx.simulate_click(button.center(), Modifiers::none());
    step(cx);
    assert!(window.read_with(cx, |window, _| window.project.is_none()));
    let _ = std::fs::remove_dir_all(&moved);
}

/// The folder of the open project is deleted: the window says so, the
/// Changes tab does not ask for `git init`, and Esc goes back to the
/// projects.
#[gpui::test]
fn a_deleted_project_folder_is_said_and_esc_leads_back(cx: &mut TestAppContext) {
    let _config = TestConfigFolder::new();
    let project = SampleProject::new("folder-deleted");
    let (window, cx) = open_window(&project, true, cx);
    step(cx);
    cx.simulate_keystrokes("escape");
    step(cx);

    std::fs::remove_dir_all(&project.root).unwrap();
    wait_until_drawn(&window, cx, "folder-gone-over-project");
    assert_eq!(
        changes_kind(&window, cx),
        crate::views::changes::ChangesViewKind::FolderGone
    );

    cx.simulate_keystrokes("escape");
    step(cx);
    assert!(window.read_with(cx, |window, _| window.project.is_none()));
}

/// While a block is carried, a click on "put it back" and on "put it
/// here" does what `Esc` and `Enter` do.
#[gpui::test]
fn a_click_on_the_buttons_of_a_carried_block_puts_it_down(cx: &mut TestAppContext) {
    use crate::canvas::parts_explain::fake;
    use crate::canvas::parts_frame::ActionKey;
    use crate::theme::{AgentChoice, SpendRule};
    let _config = TestConfigFolder::new();
    let project = SampleProject::fixture_webapp("carry-clicks");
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
        store.set_agent(AgentChoice::Command(words));
        store.set_spend(SpendRule::GoAhead);
    });
    step(cx);
    cx.simulate_keystrokes("1");
    wait_long(&window, cx, "the picture by feature shows", |window| {
        window.parts.explain.is_none() && window.parts.shows_by_feature()
    });
    let edit = |window: &Entity<ShellWindow>, cx: &mut VisualTestContext| {
        window.read_with(cx, |window, _| window.parts.edit.clone())
    };
    // The first block of the first feature, lifted and carried over the
    // next feature.
    cx.simulate_keystrokes("tab right space down");
    step(cx);
    let lifted = edit(&window, cx);
    let (from, block) = (lifted.selected.clone().unwrap(), lifted.block.clone());
    let over = lifted.carry.clone().expect("the block is carried");
    assert_ne!(over, from, "the block hovers over the next feature");

    // "put it back": the block stands where it stood, still selected.
    let back = button_place(&window, cx, ActionKey::PutBack);
    cx.simulate_click(back, Modifiers::none());
    wait_for(&window, cx, "a click puts the block back", |window| {
        !window.parts.edit.carrying()
    });
    let after = edit(&window, cx);
    assert_eq!(after.selected.as_deref(), Some(from.as_str()));
    assert_eq!(after.block, block);

    // "put it here": the function moves to the feature it hovers over.
    cx.simulate_keystrokes("space down");
    step(cx);
    assert_eq!(edit(&window, cx).carry.as_deref(), Some(over.as_str()));
    let here = button_place(&window, cx, ActionKey::PutHere);
    cx.simulate_click(here, Modifiers::none());
    wait_for(&window, cx, "a click puts the block here", |window| {
        !window.parts.edit.carrying()
    });
    let moved = edit(&window, cx);
    assert_eq!(moved.selected.as_deref(), Some(over.as_str()));
    let in_new_feature = window.read_with(cx, |window, _| {
        let features = window.parts.features().unwrap();
        let shown = crate::canvas::parts_edit::shown(&features.scene, &features.said);
        let block = block.clone().unwrap();
        shown
            .iter()
            .find(|feature| feature.key == over)
            .is_some_and(|feature| feature.blocks.contains(&block))
    });
    assert!(in_new_feature, "the function stands in the new feature");
    let _ = std::fs::remove_dir_all(&folder);
}

/// Opens the code of the first block chosen with the right arrow key, on
/// the picture of a project that was just opened.
fn open_first_block_code(window: &Entity<ShellWindow>, cx: &mut VisualTestContext) -> String {
    cx.simulate_keystrokes("escape");
    wait_for(window, cx, "the picture shows", |window| {
        window.shows_parts()
    });
    cx.simulate_keystrokes("right");
    cx.simulate_keystrokes("enter");
    wait_for(window, cx, "the block's code shows", |window| {
        window.parts.block_code_path().is_some()
    });
    window
        .read_with(cx, |window, _| window.parts.block_code_path())
        .unwrap()
}

/// A block's code shows in the tray, and another project is opened in
/// the same window, as from the Projects list: the new project's
/// picture opens with no code in its tray.
#[gpui::test]
fn another_project_opens_with_an_empty_tray(cx: &mut TestAppContext) {
    let _config = TestConfigFolder::new();
    let first = SampleProject::web_app_and_server("tray-first");
    let (window, cx) = open_window(&first, true, cx);
    step(cx);
    open_first_block_code(&window, cx);

    let second = SampleProject::web_app_and_server("tray-second");
    let path = second.path().to_path_buf();
    window.update(cx, |window, cx| window.start_scan(path, cx));
    let name = second.path().file_name().unwrap().to_owned();
    wait_for(&window, cx, "the second project opens", |window| {
        window
            .project
            .as_ref()
            .is_some_and(|proj| proj.root.file_name() == Some(name.as_os_str()))
    });
    step(cx);
    assert_eq!(
        window.read_with(cx, |window, _| window.parts.block_code_path()),
        None,
        "the code of the project before stays in the tray"
    );
}

/// The file whose code shows in the tray is deleted: once the map is read
/// again, the tray closes, since its block is gone.
#[gpui::test]
fn the_tray_closes_when_its_file_is_deleted(cx: &mut TestAppContext) {
    let _config = TestConfigFolder::new();
    let project = SampleProject::web_app_and_server("tray-deleted");
    let (window, cx) = open_window(&project, true, cx);
    step(cx);
    let shown = open_first_block_code(&window, cx);

    let print = window.read_with(cx, |window, _| window.map_print.clone());
    std::fs::remove_file(project.path().join(&shown)).unwrap();
    wait_long(&window, cx, "the map is read again", |window| {
        window.map_print != print
    });
    step(cx);
    assert_eq!(
        window.read_with(cx, |window, _| window.parts.block_code_path()),
        None,
        "the tray still shows {shown}, which is gone"
    );
}

/// A file is saved that the code in the tray does not come from: the map
/// is read again, and the tray stays as it is.
#[gpui::test]
fn the_tray_stays_when_another_file_is_saved(cx: &mut TestAppContext) {
    let _config = TestConfigFolder::new();
    let project = SampleProject::web_app_and_server("tray-other-save");
    let (window, cx) = open_window(&project, true, cx);
    step(cx);
    let shown = open_first_block_code(&window, cx);
    let other = "backend/app/main.py";
    assert_ne!(shown, other);

    let print = window.read_with(cx, |window, _| window.map_print.clone());
    let file = project.path().join(other);
    let mut text = std::fs::read_to_string(&file).unwrap();
    text.push_str("\n# a note\n");
    std::fs::write(&file, text).unwrap();
    wait_long(&window, cx, "the map is read again", |window| {
        window.map_print != print
    });
    step(cx);
    assert_eq!(
        window.read_with(cx, |window, _| window.parts.block_code_path()),
        Some(shown)
    );
}

/// The wheel over a block's code in the tray scrolls it as GPUI's own
/// lists scroll: a negative delta (down, toward the end) shows later
/// lines, a positive one earlier lines.
#[gpui::test]
fn the_wheel_scrolls_a_block_s_code_like_any_other_list(cx: &mut TestAppContext) {
    let _config = TestConfigFolder::new();
    let project = SampleProject::web_app_and_server("tray-wheel");
    // A function longer than the tray.
    let file = project.path().join("src/main.tsx");
    let text = std::fs::read_to_string(&file).unwrap().replacen(
        "{\n",
        &format!("{{\n{}", "  console.log('step');\n".repeat(60)),
        1,
    );
    std::fs::write(&file, text).unwrap();
    let (window, cx) = open_window(&project, true, cx);
    step(cx);
    cx.simulate_keystrokes("escape");
    wait_for(&window, cx, "the picture shows", |window| {
        window.shows_parts() && window.parts.has_begun()
    });
    // The block where the web app starts, and its code.
    cx.simulate_keystrokes("right enter");
    wait_for(&window, cx, "the code shows in the tray", |window| {
        window.parts.block_code_path().as_deref() == Some("src/main.tsx")
            && window.parts.memo.borrow().tray.is_some()
    });
    let on_tray = window.read_with(cx, |window, _| {
        let memo = window.parts.memo.borrow();
        let (origin, tray) = (memo.origin.unwrap(), memo.tray.unwrap());
        gpui::point(
            gpui::px(origin.x + tray.origin.x + tray.size.width / 2.0),
            gpui::px(origin.y + tray.origin.y + tray.size.height / 2.0),
        )
    });
    cx.simulate_mouse_move(on_tray, None, Modifiers::none());
    step(cx);
    let wheel = |lines: f32, cx: &mut VisualTestContext| {
        cx.simulate_event(gpui::ScrollWheelEvent {
            position: on_tray,
            delta: gpui::ScrollDelta::Lines(gpui::point(0.0, lines)),
            modifiers: Modifiers::none(),
            touch_phase: gpui::TouchPhase::Moved,
        });
        step(cx);
    };
    let scroll = |cx: &mut VisualTestContext| {
        window.read_with(cx, |window, _| window.parts.block_code_scroll())
    };
    assert_eq!(scroll(cx), Some(0));
    wheel(-3.0, cx);
    assert_eq!(scroll(cx), Some(1), "down shows later lines");
    wheel(-3.0, cx);
    assert_eq!(scroll(cx), Some(2));
    wheel(3.0, cx);
    assert_eq!(scroll(cx), Some(1), "up shows earlier lines");
}

/// A click on a block's code in the tray leaves it open; a click on empty
/// canvas outside the tray closes it.
#[gpui::test]
fn a_click_on_the_tray_keeps_a_block_s_code_open(cx: &mut TestAppContext) {
    let _config = TestConfigFolder::new();
    let project = SampleProject::web_app_and_server("tray-click");
    let (window, cx) = open_window(&project, true, cx);
    step(cx);
    cx.simulate_keystrokes("escape");
    wait_for(&window, cx, "the picture shows", |window| {
        window.shows_parts() && window.parts.has_begun()
    });
    cx.simulate_keystrokes("right enter");
    wait_for(&window, cx, "the code shows in the tray", |window| {
        window.parts.block_code_path().as_deref() == Some("src/main.tsx")
            && window.parts.memo.borrow().tray.is_some()
    });
    for _ in 0..4 {
        step(cx);
    }
    let (on_tray, empty) = window.read_with(cx, |window, _| {
        let memo = window.parts.memo.borrow();
        let (origin, tray) = (memo.origin.unwrap(), memo.tray.unwrap());
        let on_tray = gpui::point(
            gpui::px(origin.x + tray.origin.x + tray.size.width * 0.3),
            gpui::px(origin.y + tray.origin.y + tray.size.height * 0.6),
        );
        // A place on the canvas with nothing on it, outside the tray.
        let empty = (0..40)
            .flat_map(|row| (0..60).map(move |col| (col, row)))
            .map(|(col, row)| {
                gpui::point(
                    gpui::px(origin.x + 10.0 + col as f32 * 20.0),
                    gpui::px(origin.y + 10.0 + row as f32 * 20.0),
                )
            })
            .find(|&at| window.parts.target_at(at).is_none() && !window.parts.over_tray(at))
            .expect("some empty canvas");
        (on_tray, empty)
    });
    assert_eq!(
        window.read_with(cx, |window, _| window.parts.target_at(on_tray)),
        None,
        "nothing else is under the tray's code"
    );
    cx.simulate_click(on_tray, Modifiers::none());
    step(cx);
    assert_eq!(
        selected(&window, cx).as_deref(),
        Some("src/main.tsx"),
        "a click on the code leaves it open"
    );
    cx.simulate_click(empty, Modifiers::none());
    step(cx);
    assert_eq!(
        selected(&window, cx),
        None,
        "a click on empty canvas closes it"
    );
}

/// After a failed run, the agent chosen since is the one offered and run,
/// not the one that failed; "no agent" takes the failed run away.
#[gpui::test]
fn after_a_failed_run_the_agent_chosen_since_is_the_one_run(cx: &mut TestAppContext) {
    use crate::canvas::parts_explain::{fake, Step};
    use crate::theme::{AgentChoice, SpendRule};
    let _config = TestConfigFolder::new();
    let project = SampleProject::fixture_webapp("retry-new-agent");
    let fails = project.root.with_extension("fails");
    let answers = project.root.with_extension("answers");
    let command = |folder: &Path, does: fake::Step| {
        let _ = std::fs::remove_dir_all(folder);
        match fake::agent(folder, &[does], &[]) {
            und_core::agents::AgentCommand::Other(words) => words,
            _ => unreachable!(),
        }
    };
    let (failing, answering) = (
        command(&fails, fake::Step::Fail),
        command(&answers, fake::Step::Answer),
    );
    let (window, cx) = open_window(&project, true, cx);
    cx.update(|_, cx| {
        cx.set_global(agent_view::FoundAgents(Some(Vec::new())));
        let store = cx.global_mut::<ThemeStore>();
        store.set_agent(AgentChoice::Command(failing));
        store.set_spend(SpendRule::GoAhead);
    });
    step(cx);
    let step_of = |window: &Entity<ShellWindow>, cx: &mut VisualTestContext| {
        window.read_with(cx, |window, _| {
            window.parts.explain.as_ref().map(|run| run.step.clone())
        })
    };
    cx.simulate_keystrokes("1");
    wait_long(&window, cx, "the first agent fails", |window| {
        matches!(
            window.parts.explain.as_ref().map(|run| &run.step),
            Some(Step::Failed(_))
        )
    });

    // Another agent, chosen on the agent screen: the failed row makes
    // room for the offer of the new one, and Enter runs it.
    cx.update(|window, cx| window.dispatch_action(Box::new(crate::ChooseAgent), cx));
    step(cx);
    cx.update(|_, cx| {
        cx.global_mut::<ThemeStore>()
            .set_agent(AgentChoice::Command(answering.clone()));
    });
    cx.simulate_keystrokes("escape");
    step(cx);
    assert_eq!(step_of(&window, cx), Some(Step::Offer));
    let agent = window.read_with(cx, |window, _| {
        window.parts.explain.as_ref().map(|run| run.agent.clone())
    });
    assert!(
        matches!(agent, Some(und_core::agents::AgentCommand::Other(words)) if words == answering),
        "the offer is for the agent chosen since"
    );
    cx.simulate_keystrokes("enter");
    wait_long(
        &window,
        cx,
        "the new agent explains the project",
        |window| window.parts.explain.is_none() && window.parts.shows_by_feature(),
    );

    // "no agent" after a failed run: the failed row goes away.
    let _ = std::fs::remove_file(und_core::store::Store::default_path(&project.root));
    open_again(&project, &window, cx);
    cx.update(|_, cx| {
        cx.global_mut::<ThemeStore>()
            .set_agent(AgentChoice::Command(command(&fails, fake::Step::Fail)));
    });
    cx.simulate_keystrokes("1");
    wait_long(&window, cx, "the agent fails again", |window| {
        matches!(
            window.parts.explain.as_ref().map(|run| &run.step),
            Some(Step::Failed(_))
        )
    });
    cx.update(|_, cx| {
        cx.global_mut::<ThemeStore>().set_agent(AgentChoice::Off);
    });
    step(cx);
    assert_eq!(step_of(&window, cx), None, "no failed run with no agent");
    let _ = std::fs::remove_dir_all(&fails);
    let _ = std::fs::remove_dir_all(&answers);
}

/// A kept "other command" whose program is in a folder with an
/// apostrophe: `O` shows it so that `Enter`, with no change, keeps the
/// same words. (Unix: the program is a shell script.)
#[cfg(unix)]
#[gpui::test]
fn a_command_with_an_apostrophe_is_kept_as_it_was(cx: &mut TestAppContext) {
    use crate::theme::AgentChoice;
    let _config = TestConfigFolder::new();
    let folder = std::env::temp_dir().join(format!(
        "und-window-test-Bob's tools-{}",
        std::process::id()
    ));
    std::fs::create_dir_all(&folder).unwrap();
    let program = folder.join("agent");
    std::fs::write(&program, "#!/bin/sh\n").unwrap();
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let words = vec![program.to_string_lossy().into_owned(), "--json".to_string()];
    let (window, cx) = open_agent_screen(Vec::new(), true, cx);
    cx.update(|_, cx| {
        cx.global_mut::<ThemeStore>()
            .set_agent(AgentChoice::Command(words.clone()));
    });
    cx.simulate_keystrokes("o");
    step(cx);
    assert!(window.read_with(cx, |window, _| {
        window.agent_screen.as_ref().unwrap().line.is_some()
    }));
    cx.simulate_keystrokes("enter");
    step(cx);
    let refused = window.read_with(cx, |window, _| {
        let line = window.agent_screen.as_ref()?.line.as_ref()?;
        Some((line.text.clone(), line.refused.clone()))
    });
    assert_eq!(refused, None, "the line closes once kept");
    assert_eq!(agent_settings(cx).0, AgentChoice::Command(words));
    let _ = std::fs::remove_dir_all(&folder);
}

/// While the settings panel or the agent screen is open, letters do not
/// go into a typed line hidden behind it: way 3's line and the agent
/// screen's "other command" line keep what they had.
#[gpui::test]
fn keys_typed_over_the_settings_panel_go_nowhere(cx: &mut TestAppContext) {
    let _config = TestConfigFolder::new();
    let project = SampleProject::web_app_and_server("keys-over-settings");
    let (window, cx) = open_window(&project, true, cx);
    step(cx);
    let themes_open = |window: &Entity<ShellWindow>, cx: &mut VisualTestContext| {
        window.read_with(cx, |window, _| window.themes_open)
    };

    // Way 3's line.
    cx.simulate_keystrokes("3 enter m a");
    let typed = |window: &Entity<ShellWindow>, cx: &mut VisualTestContext| {
        window.read_with(cx, |window, _| {
            window.ways_in.as_ref().map(|ways| ways.typed.clone())
        })
    };
    assert_eq!(typed(&window, cx).as_deref(), Some("ma"));
    window.update(cx, |window, cx| window.toggle_themes(cx));
    step(cx);
    assert!(themes_open(&window, cx));
    cx.simulate_keystrokes("k e");
    assert_eq!(typed(&window, cx).as_deref(), Some("ma"), "way 3's line");
    cx.simulate_keystrokes("escape");
    wait_for(&window, cx, "Esc closes the panel", |window| {
        !window.themes_open
    });
    assert!(asks(&window, cx), "Esc closed only the panel");
    cx.simulate_keystrokes("k e");
    assert_eq!(typed(&window, cx).as_deref(), Some("make"));

    // The agent screen covers way 3's line: its keys are its own, and
    // the line behind it keeps what it had.
    cx.update(|_, cx| cx.set_global(agent_view::FoundAgents(Some(Vec::new()))));
    cx.update(|window, cx| window.dispatch_action(Box::new(crate::ChooseAgent), cx));
    step(cx);
    cx.simulate_keystrokes("o");
    let line = |window: &Entity<ShellWindow>, cx: &mut VisualTestContext| {
        window.read_with(cx, |window, _| {
            Some(window.agent_screen.as_ref()?.line.as_ref()?.text.clone())
        })
    };
    assert_eq!(line(&window, cx).as_deref(), Some(""), "O opens the line");
    assert_eq!(typed(&window, cx).as_deref(), Some("make"), "behind it");

    // The settings panel over the agent screen's line.
    window.update(cx, |window, cx| window.toggle_themes(cx));
    step(cx);
    cx.simulate_keystrokes("a b c enter");
    assert_eq!(line(&window, cx).as_deref(), Some(""), "the agent's line");
}

/// Once a chosen block's code shows, its "Show code" button goes: a press
/// there would change nothing. Enter on it says so. When the code flows
/// back, the button is there again (#400).
#[gpui::test]
fn once_a_block_s_code_shows_its_show_code_button_goes(cx: &mut TestAppContext) {
    use crate::canvas::parts_frame::{ActionKey, Target};
    use crate::sound::{Heard, Moment::*};
    let _config = TestConfigFolder::new();
    let heard = Heard::new();
    let project = SampleProject::web_app_and_server("open-once");
    let (window, cx) = open_window(&project, true, cx);
    step(cx);
    cx.simulate_keystrokes("escape");
    wait_for(&window, cx, "the picture shows", |window| {
        window.shows_parts() && window.parts.has_begun()
    });
    let has_button = |window: &ShellWindow, key: ActionKey| {
        window
            .parts
            .memo
            .borrow()
            .hits
            .iter()
            .any(|hit| hit.target == Target::Key(key))
    };
    cx.simulate_keystrokes("right");
    wait_for(&window, cx, "a block is chosen", |window| {
        matches!(window.parts.selected, Some(Target::Block(_)))
    });
    wait_for(&window, cx, "Show code is offered", |window| {
        has_button(window, ActionKey::Open)
    });
    let open = button_place(&window, cx, ActionKey::Open);
    cx.simulate_click(open, Modifiers::none());
    wait_for(&window, cx, "the code shows", |window| {
        window.parts.block_code_at().is_some()
    });
    wait_for(&window, cx, "Show code goes", |window| {
        !has_button(window, ActionKey::Open)
    });
    for _ in 0..10 {
        step(cx);
    }
    assert!(window.read_with(cx, |window, _| !has_button(window, ActionKey::Open)));
    heard.take();
    cx.simulate_keystrokes("enter");
    step(cx);
    assert_eq!(heard.take(), [Cannot], "Enter says it has nothing to do");
    assert!(window.read_with(cx, |window, _| window.parts.block_code_at().is_some()));

    // Esc puts the code back; a chosen block offers it again.
    cx.simulate_keystrokes("escape");
    wait_for(&window, cx, "the code goes back", |window| {
        window.parts.block_code_at().is_none() && !window.parts.tray_leaving()
    });
    if window.read_with(cx, |window, _| {
        !matches!(window.parts.selected, Some(Target::Block(_)))
    }) {
        cx.simulate_keystrokes("right");
    }
    wait_for(&window, cx, "Show code is offered again", |window| {
        matches!(window.parts.selected, Some(Target::Block(_)))
            && has_button(window, ActionKey::Open)
    });
}

/// Clicks the middle of the element drawn with `selector`.
fn click_on(cx: &mut VisualTestContext, selector: &'static str) {
    cx.update(|window, cx| window.draw(cx).clear());
    let bounds = cx
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} is drawn"));
    cx.simulate_click(bounds.center(), Modifiers::none());
}

/// While a project is read the welcome screen offers one thing, "Stop":
/// a recent project's row does nothing and does not look pressable, and
/// "Stop" or Esc ends the reading and brings the welcome screen back as
/// it was (#408).
#[gpui::test]
fn while_a_project_is_read_only_stop_can_be_pressed(cx: &mut TestAppContext) {
    let _config = TestConfigFolder::new();
    let project = SampleProject::web_app_and_server("stop-reading");
    let other = SampleProject::new("stop-reading-other");
    cx.update(|cx| {
        let _ = crate::assets::load_bundled_fonts(cx);
        let mut store = ThemeStore::new(AppSettings::default(), ThemeMode::Dark, false);
        store.settings.recent_projects = vec![RecentProject {
            path: other.path().to_path_buf(),
            name: "other".into(),
            summary: String::new(),
            file_count: 8,
            code_file_count: 8,
            opened_at: None,
            explain_progress: ExplainProgress::None,
        }];
        cx.set_global(store);
        crate::register_menus(cx);
    });
    let (window, cx) = cx.add_window_view(|window, cx| {
        ShellWindow::new(None, false, LaunchOverrides::default(), window, cx)
    });
    step(cx);
    let reading = |window: &Entity<ShellWindow>, cx: &mut VisualTestContext| {
        window.read_with(cx, |window, _| {
            window
                .scanning
                .as_ref()
                .map(|scan| (scan.id, scan.folder_name.clone()))
        })
    };
    let back_as_it_was = |window: &Entity<ShellWindow>, cx: &mut VisualTestContext| {
        for _ in 0..20 {
            step(cx);
        }
        window.read_with(cx, |window, _| {
            assert!(window.scanning.is_none(), "the reading is over");
            assert!(window.project.is_none(), "no project opened");
            assert_eq!(window.error_message, None, "a stop is not an error");
        });
    };

    // By "Stop". The reading waits while the clicks are made.
    let hold = window.read_with(cx, |window, _| Arc::clone(&window.hold_scans));
    hold.store(true, Ordering::Relaxed);
    let path = project.path().to_path_buf();
    window.update(cx, |window, cx| window.start_scan(path.clone(), cx));
    let first = reading(&window, cx).expect("the project is read");
    // The other project's row does nothing while this one is read.
    click_on(cx, "recent-project-0");
    assert_eq!(reading(&window, cx), Some(first.clone()));
    click_on(cx, "stop-reading-btn");
    assert_eq!(reading(&window, cx), None, "Stop ends the reading");
    hold.store(false, Ordering::Relaxed);
    back_as_it_was(&window, cx);

    // By Esc.
    window.update(cx, |window, cx| window.start_scan(path.clone(), cx));
    assert!(reading(&window, cx).is_some());
    cx.simulate_keystrokes("escape");
    back_as_it_was(&window, cx);

    // Not stopped, the project opens.
    window.update(cx, |window, cx| window.start_scan(path, cx));
    wait_for(&window, cx, "the project opens", |window| {
        window.project.is_some()
    });
}

/// Another project read over an open one can be stopped by a click on
/// the strip's "Stop", not only by Esc: the reading ends, nothing is
/// said as an error, and the open project stays (#494).
#[gpui::test]
fn stop_on_the_strip_over_an_open_project_ends_the_reading(cx: &mut TestAppContext) {
    let _config = TestConfigFolder::new();
    let first = SampleProject::new("stop-over-first");
    let second = SampleProject::new("stop-over-second");
    let (window, cx) = open_window(&first, true, cx);
    step(cx);
    let first_root = first.path().canonicalize().unwrap();

    // The reading waits while the click is made.
    let hold = window.read_with(cx, |window, _| Arc::clone(&window.hold_scans));
    hold.store(true, Ordering::Relaxed);
    let path = second.path().to_path_buf();
    window.update(cx, |window, cx| window.start_scan(path, cx));
    assert!(window.read_with(cx, |window, _| window.scanning.is_some()));
    click_on(cx, "stop-reading-over-project-btn");
    assert!(
        window.read_with(cx, |window, _| window.scanning.is_none()),
        "Stop ends the reading"
    );
    hold.store(false, Ordering::Relaxed);
    for _ in 0..20 {
        step(cx);
    }
    window.read_with(cx, |window, _| {
        assert!(window.scanning.is_none(), "the reading stays stopped");
        assert_eq!(window.error_message, None, "a stop is not an error");
        assert_eq!(
            window.project.as_ref().map(|proj| proj.root.clone()),
            Some(first_root.clone()),
            "the open project stays"
        );
    });
}

/// The right edge of the element drawn with `selector`, and of the strip
/// it stands in, less the strip's padding: equal when nothing is drawn
/// after the button (no key printed next to it, #496).
fn ends_the_strip(cx: &mut VisualTestContext, button: &'static str, strip: &'static str) {
    cx.update(|window, cx| window.draw(cx).clear());
    let button = cx
        .debug_bounds(button)
        .unwrap_or_else(|| panic!("{button} is drawn"));
    let strip = cx
        .debug_bounds(strip)
        .unwrap_or_else(|| panic!("{strip} is drawn"));
    let gap = f32::from(strip.right() - button.right());
    assert!(
        (gap - 20.0).abs() < 1.0,
        "{gap} px after the button: something is printed next to it"
    );
}

/// The buttons of the strips above an open project print no key next to
/// them (the key shows on point), and the strip's Stop still stops.
#[gpui::test]
fn the_strips_over_an_open_project_print_no_key_beside_their_buttons(cx: &mut TestAppContext) {
    let _config = TestConfigFolder::new();
    let first = SampleProject::new("no-key-first");
    let second = SampleProject::new("no-key-second");
    let (window, cx) = open_window(&first, true, cx);
    step(cx);

    let hold = window.read_with(cx, |window, _| Arc::clone(&window.hold_scans));
    hold.store(true, Ordering::Relaxed);
    let path = second.path().to_path_buf();
    window.update(cx, |window, cx| window.start_scan(path, cx));
    ends_the_strip(cx, "stop-reading-over-project-btn", "scan-over-project");
    click_on(cx, "stop-reading-over-project-btn");
    assert!(window.read_with(cx, |window, _| window.scanning.is_none()));
    hold.store(false, Ordering::Relaxed);

    std::fs::remove_dir_all(&first.root).unwrap();
    wait_until_drawn(&window, cx, "folder-gone-over-project");
    ends_the_strip(cx, "folder-gone-back-btn", "folder-gone-over-project");
}

/// The welcome screen's buttons are glass buttons (as tall as the glass,
/// not the old pills), with no key printed on them, and Stop still stops
/// (#496).
#[gpui::test]
fn the_welcome_screen_s_open_and_stop_are_glass_buttons(cx: &mut TestAppContext) {
    use crate::canvas::draw::button::HEIGHT;
    let _config = TestConfigFolder::new();
    let project = SampleProject::new("glass-welcome");
    cx.update(|cx| {
        let _ = crate::assets::load_bundled_fonts(cx);
        cx.set_global(ThemeStore::new(
            AppSettings::default(),
            ThemeMode::Dark,
            false,
        ));
        crate::register_menus(cx);
    });
    let (window, cx) = cx.add_window_view(|window, cx| {
        ShellWindow::new(None, false, LaunchOverrides::default(), window, cx)
    });
    step(cx);
    let height = |cx: &mut VisualTestContext, selector: &'static str| {
        cx.update(|window, cx| window.draw(cx).clear());
        f32::from(
            cx.debug_bounds(selector)
                .unwrap_or_else(|| panic!("{selector} is drawn"))
                .size
                .height,
        )
    };
    assert_eq!(height(cx, "open-project-folder-btn"), HEIGHT);

    let hold = window.read_with(cx, |window, _| Arc::clone(&window.hold_scans));
    hold.store(true, Ordering::Relaxed);
    let path = project.path().to_path_buf();
    window.update(cx, |window, cx| window.start_scan(path, cx));
    assert_eq!(height(cx, "stop-reading-btn"), HEIGHT);
    click_on(cx, "stop-reading-btn");
    assert!(
        window.read_with(cx, |window, _| window.scanning.is_none()),
        "Stop ends the reading"
    );
    hold.store(false, Ordering::Relaxed);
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
    use crate::views::themes_popover::{Pick, SettingsSection};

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

    // Motion: Less, then Full again, kept in the settings file (in Themes section).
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

    // A theme, with Tab, and light or dark (still in Themes section).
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

    // Tab walks through every choice in Themes once, including Import, and wraps.
    let start = panel_cursor(&window, cx);
    let mut seen_themes = Vec::new();
    for _ in 0..40 {
        cx.simulate_keystrokes("tab");
        let at = panel_cursor(&window, cx);
        if at == start {
            break;
        }
        seen_themes.push(at);
    }
    assert!(seen_themes.contains(&Some(Pick::Import)));
    assert!(seen_themes.contains(&Some(Pick::Section(SettingsSection::General))));

    // Switch to the General section with keyboard alone.
    reach(Pick::Section(SettingsSection::General), &window, cx);
    cx.simulate_keystrokes("enter");
    step(cx);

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

    // Tab walks through General choices including editors.
    let gen_start = panel_cursor(&window, cx);
    let mut seen_general = Vec::new();
    for _ in 0..40 {
        cx.simulate_keystrokes("tab");
        let at = panel_cursor(&window, cx);
        if at == gen_start {
            break;
        }
        seen_general.push(at);
    }
    assert!(seen_general.contains(&Some(Pick::Editor(crate::theme::EditorPreference::ALL[0]))));

    // Switch to the AI & Agents section and open the full agent screen.
    reach(Pick::Section(SettingsSection::Agents), &window, cx);
    cx.simulate_keystrokes("enter");
    step(cx);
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

/// The code in the tray of a block can be read with the keyboard: the arrow
/// keys, Page Up, Page Down, Space, Home and End scroll it, and the arrow
/// keys never choose another block while the tray shows this one's code.
#[gpui::test]
fn the_keyboard_reads_the_code_in_the_tray(cx: &mut TestAppContext) {
    use crate::canvas::parts_tray::BlockCode;

    let _config = TestConfigFolder::new();
    let project = SampleProject::web_app_and_server("tray-keys");
    let (window, cx) = open_window(&project, true, cx);
    step(cx);
    cx.simulate_keystrokes("escape");
    wait_for(&window, cx, "Esc shows the map", |window| {
        window.ways_in.is_none()
    });
    cx.simulate_keystrokes("right");
    cx.simulate_keystrokes("enter");
    wait_for(&window, cx, "Enter opens the chosen block", |window| {
        window.parts.block_code_path().is_some()
    });
    // A block with a long code, so that there is something to scroll.
    let text: String = (1..=150).map(|n| format!("let line{n} = {n};\n")).collect();
    window.update(cx, |window, _| {
        let at = window.parts.block_code_at().expect("the tray shows");
        window
            .parts
            .open_block_code(BlockCode::of(at, "src/main.tsx", &text, None, None));
    });
    step(cx);
    let chosen = |window: &Entity<ShellWindow>, cx: &mut VisualTestContext| {
        window.read_with(cx, |window, _| {
            (
                window.parts.selected,
                window.parts.block_code_at(),
                window.parts.block_code_path(),
            )
        })
    };
    let scrolled = |window: &Entity<ShellWindow>, cx: &mut VisualTestContext| {
        window.read_with(cx, |window, _| window.parts.block_code_scroll().unwrap())
    };
    let before = chosen(&window, cx);
    assert!(before.1.is_some());
    assert_eq!(scrolled(&window, cx), 0);

    // Down and up move the code a row.
    cx.simulate_keystrokes("down");
    assert_eq!(scrolled(&window, cx), 1);
    cx.simulate_keystrokes("down");
    cx.simulate_keystrokes("up");
    assert_eq!(scrolled(&window, cx), 1);
    // Page Down and Space move it a page, Page Up and Shift-Space back.
    cx.simulate_keystrokes("pagedown");
    let page = scrolled(&window, cx) - 1;
    assert!(page >= 2, "a page is more than a row: {page}");
    cx.simulate_keystrokes("space");
    assert_eq!(scrolled(&window, cx), 1 + 2 * page);
    cx.simulate_keystrokes("pageup");
    assert_eq!(scrolled(&window, cx), 1 + page);
    cx.simulate_keystrokes("shift-space");
    assert_eq!(scrolled(&window, cx), 1);
    // End and Home go to the last and the first row.
    cx.simulate_keystrokes("end");
    let last = scrolled(&window, cx);
    assert!(last > 100, "{last}");
    cx.simulate_keystrokes("down");
    assert_eq!(scrolled(&window, cx), last, "never past the end");
    cx.simulate_keystrokes("home");
    assert_eq!(scrolled(&window, cx), 0);
    cx.simulate_keystrokes("up");
    assert_eq!(scrolled(&window, cx), 0, "never before the start");

    // The mouse does the same, and more plainly: the wheel over the tray,
    // and the bar on its right edge, which is taken and dragged or
    // pressed on at a place.
    let (thumb, track_bottom) = window
        .read_with(cx, |window, _| window.parts.tray_thumb_for_tests())
        .expect("code longer than the tray has a bar");
    cx.simulate_mouse_move(thumb, None, Modifiers::none());
    cx.simulate_event(gpui::ScrollWheelEvent {
        position: thumb,
        // As in GPUI's own lists, a negative delta goes on toward the end.
        delta: gpui::ScrollDelta::Pixels(gpui::point(gpui::px(0.0), gpui::px(-40.0))),
        modifiers: Modifiers::none(),
        touch_phase: gpui::TouchPhase::Moved,
    });
    step(cx);
    assert_eq!(scrolled(&window, cx), 1, "the wheel scrolls the code");
    // Drag the thumb down: the code follows, to the end at the end.
    cx.simulate_mouse_down(thumb, gpui::MouseButton::Left, Modifiers::none());
    let halfway = gpui::point(thumb.x, thumb.y + gpui::px(40.0));
    cx.simulate_mouse_move(halfway, Some(gpui::MouseButton::Left), Modifiers::none());
    let part = scrolled(&window, cx);
    assert!(part > 1, "dragging the thumb down scrolls down: {part}");
    let bottom = gpui::point(thumb.x, gpui::px(track_bottom + 60.0));
    cx.simulate_mouse_move(bottom, Some(gpui::MouseButton::Left), Modifiers::none());
    let end = scrolled(&window, cx);
    assert!(end > part && end > 100, "to the end: {end}");
    let above = gpui::point(thumb.x, thumb.y - gpui::px(20.0));
    cx.simulate_mouse_move(above, Some(gpui::MouseButton::Left), Modifiers::none());
    assert_eq!(scrolled(&window, cx), 0, "up to the start");
    cx.simulate_mouse_up(above, gpui::MouseButton::Left, Modifiers::none());
    step(cx);
    let now = chosen(&window, cx);
    assert_eq!(now.0, before.0, "dragging the bar chose nothing");
    assert!(now.1.is_some(), "and the tray stayed");
    // Pressing the track away from the thumb takes the thumb there.
    let (thumb, track_bottom) = window
        .read_with(cx, |window, _| window.parts.tray_thumb_for_tests())
        .unwrap();
    let near_end = gpui::point(thumb.x, gpui::px(track_bottom - 4.0));
    cx.simulate_mouse_down(near_end, gpui::MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_up(near_end, gpui::MouseButton::Left, Modifiers::none());
    assert!(
        scrolled(&window, cx) > 100,
        "a press far down on the track goes far down"
    );
    cx.simulate_keystrokes("home");

    // The other keys do not choose another block: what is chosen and the
    // code in the tray stay the same.
    for key in ["left", "right", "tab", "shift-tab", "down", "up"] {
        cx.simulate_keystrokes(key);
        step(cx);
        let now = chosen(&window, cx);
        assert_eq!(now.0, before.0, "{key} left the chosen block");
        assert_eq!(now.2, before.2, "{key} changed the code in the tray");
    }
    // Esc closes the tray; then the arrow keys choose blocks again.
    cx.simulate_keystrokes("escape");
    step(cx);
    wait_for(&window, cx, "the tray closes", |window| {
        window.parts.block_code_at().is_none()
    });
}

/// The line under way 2 says what the Changes tab will show, on the very
/// first open, and that tab then shows it (issue #405): here one file
/// changed since the last commit, not "nothing changed since you last
/// looked".
#[gpui::test]
fn way_two_tells_what_changed_since_the_last_commit_on_a_first_open(cx: &mut TestAppContext) {
    use crate::canvas::ways_in::WayTwo;
    let _config = TestConfigFolder::new();
    let project = SampleProject::with_a_change("way-two-git");
    let (window, cx) = open_window(&project, true, cx);
    assert!(asks(&window, cx));
    wait_for(&window, cx, "way 2 knows what changed", |window| {
        window.ways_changed().is_some()
    });
    let (way, files) = window.read_with(cx, |window, _| window.ways_changed().unwrap());
    assert_eq!(
        way,
        WayTwo::Changed {
            files: 1,
            since_last_commit: true
        }
    );
    assert_eq!(files, ["src/format.ts"]);
    cx.simulate_keystrokes("2");
    wait_for(&window, cx, "way 2 opens the changes", |window| {
        window.project.as_ref().unwrap().active_tab == ActiveTab::Changes
    });
    let listed = window.read_with(cx, |window, _| {
        let changes = &window.project.as_ref().unwrap().changes;
        changes.impact.as_ref().map(|impact| {
            impact
                .changed
                .iter()
                .map(|f| f.path.clone())
                .collect::<Vec<_>>()
        })
    });
    assert_eq!(listed, Some(vec!["src/format.ts".to_string()]));
}

/// In a folder that does not use Git, the line under way 2 says so in
/// one plain sentence, and the Changes tab shows the same state, not a
/// count of changes.
#[gpui::test]
fn way_two_says_a_folder_without_git_has_no_changes_to_show(cx: &mut TestAppContext) {
    use crate::canvas::ways_in::WayTwo;
    use crate::views::changes::{classify_changes_state, ChangesViewKind};
    let _config = TestConfigFolder::new();
    let project = SampleProject::new("way-two-no-git");
    let (window, cx) = open_window(&project, true, cx);
    assert!(asks(&window, cx));
    wait_for(&window, cx, "way 2 knows what changed", |window| {
        window.ways_changed().is_some()
    });
    let way = window.read_with(cx, |window, _| window.ways_changed().unwrap().0);
    assert_eq!(way, WayTwo::NoGit);
    cx.simulate_keystrokes("2");
    wait_for(&window, cx, "way 2 opens the changes", |window| {
        window.project.as_ref().unwrap().active_tab == ActiveTab::Changes
    });
    let kind = window.read_with(cx, |window, _| {
        classify_changes_state(&window.project.as_ref().unwrap().changes)
    });
    assert_eq!(kind, ChangesViewKind::NotGitRepo);
}

/// After "not now", the exact picture keeps a way back to the person's
/// agent where its other buttons are: "What it does", by a click or by
/// its key, brings the offer back in the same visit (issue #427). With no
/// agent chosen, there is no such button.
#[gpui::test]
fn not_now_keeps_a_way_back_to_the_agent(cx: &mut TestAppContext) {
    use crate::canvas::parts_explain::{fake, Step};
    use crate::canvas::parts_frame::{ActionKey, Target};
    use crate::theme::{AgentChoice, SpendRule};
    let _config = TestConfigFolder::new();
    let project = SampleProject::fixture_webapp("offer-again");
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
        store.set_spend(SpendRule::AskEveryTime);
    });
    step(cx);
    let offered = |window: &Entity<ShellWindow>, cx: &mut VisualTestContext| {
        window.read_with(cx, |window, _| {
            window.parts.explain.as_ref().map(|run| run.step.clone()) == Some(Step::Offer)
        })
    };
    // The button of "What it does", in window coordinates, once drawn.
    let way_back = |window: &Entity<ShellWindow>, cx: &mut VisualTestContext| {
        window.read_with(cx, |window, _| {
            let memo = window.parts.memo.borrow();
            let origin = memo.origin?;
            memo.hits
                .iter()
                .find(|hit| hit.target == Target::Key(ActionKey::ByFeature))
                .map(|hit| {
                    gpui::point(
                        gpui::px(origin.x + hit.area.origin.x + hit.area.size.width / 2.0),
                        gpui::px(origin.y + hit.area.origin.y + hit.area.size.height / 2.0),
                    )
                })
        })
    };
    cx.simulate_keystrokes("1");
    wait_for(&window, cx, "the offer shows", |window| {
        window.ways_in.is_none() && window.parts.explain.is_some()
    });
    assert!(offered(&window, cx));

    // "Not now": the exact picture, with "What it does" among its buttons.
    cx.simulate_keystrokes("escape");
    wait_for(&window, cx, "the way back is drawn", |window| {
        window.parts.explain.is_none()
            && window
                .parts
                .memo
                .borrow()
                .hits
                .iter()
                .any(|hit| hit.target == Target::Key(ActionKey::ByFeature))
    });
    let place = way_back(&window, cx).expect("the button is drawn");
    cx.simulate_click(place, Modifiers::none());
    wait_for(&window, cx, "a click brings the offer back", |window| {
        window.parts.explain.is_some()
    });
    assert!(offered(&window, cx));

    // Its key does the same.
    cx.simulate_keystrokes("escape");
    wait_for(&window, cx, "not now again", |window| {
        window.parts.explain.is_none()
    });
    cx.simulate_keystrokes("e");
    wait_for(&window, cx, "the key brings the offer back", |window| {
        window.parts.explain.is_some()
    });
    assert!(offered(&window, cx));

    // With no agent chosen there is nothing to offer, and no button.
    cx.simulate_keystrokes("escape");
    cx.update(|_, cx| {
        cx.global_mut::<ThemeStore>().set_agent(AgentChoice::Off);
    });
    for _ in 0..4 {
        step(cx);
    }
    assert_eq!(way_back(&window, cx), None);
    cx.simulate_keystrokes("e");
    step(cx);
    assert!(window.read_with(cx, |window, _| window.parts.explain.is_none()));
    let _ = std::fs::remove_dir_all(&folder);
}

/// Everything on the picture that a click does something to answers the
/// pointer: the hand shows and it lights up. A word lights the thing it
/// names but shows no hand, and a block whose code already shows (a click
/// on it does nothing) gets neither. At two sizes of the window (#313).
#[gpui::test]
fn what_a_click_does_something_to_shows_the_hand_and_lights_up(cx: &mut TestAppContext) {
    use crate::canvas::parts_frame::Target;
    use und_core::layout_parts::{BlockRef, PartsItem};
    let _config = TestConfigFolder::new();
    let project = SampleProject::web_app_and_server("hand");
    let (window, cx) = open_window(&project, true, cx);
    step(cx);
    cx.simulate_keystrokes("escape");
    wait_for(&window, cx, "the picture shows", |window| {
        window.shows_parts() && window.parts.has_begun()
    });
    for _ in 0..20 {
        step(cx);
    }
    // Points at `at` (inside the picture) and lets a frame be drawn.
    let point_at = |cx: &mut VisualTestContext, at: gpui::Point<gpui::Pixels>| {
        cx.simulate_mouse_move(at, None, Modifiers::none());
        for _ in 0..3 {
            step(cx);
        }
    };
    // Where each thing can be pointed at: the middle of each hit, and the
    // middle of each block's roof and each bridge.
    let places = |window: &Entity<ShellWindow>, cx: &mut VisualTestContext| {
        window.read_with(cx, |window, _| {
            let memo = window.parts.memo.borrow();
            let origin = memo.origin.expect("painted");
            let to_window =
                |x: f32, y: f32| gpui::point(gpui::px(origin.x + x), gpui::px(origin.y + y));
            let mut places: Vec<gpui::Point<gpui::Pixels>> = memo
                .hits
                .iter()
                .map(|hit| {
                    to_window(
                        hit.area.origin.x + hit.area.size.width / 2.0,
                        hit.area.origin.y + hit.area.size.height / 2.0,
                    )
                })
                .collect();
            let view = memo.view.expect("a view");
            let picture = window
                .parts
                .picture(&window.project.as_ref().unwrap().root)
                .unwrap();
            let scene = &picture.scene;
            let mut items: Vec<PartsItem> = Vec::new();
            for (g, ground) in scene.grounds.iter().enumerate() {
                for (s, slab) in ground.slabs.iter().enumerate() {
                    for b in 0..slab.blocks.len() {
                        items.push(PartsItem::Block(BlockRef {
                            ground: g,
                            slab: s,
                            block: b,
                        }));
                    }
                }
            }
            items.extend((0..scene.bridges.len()).map(PartsItem::Bridge));
            for item in items {
                let a = scene.area(item);
                let p = view.at(a.x + a.width / 2.0, a.y + a.height, a.z + a.depth / 2.0);
                places.push(to_window(p.x, p.y));
            }
            places
        })
    };
    let expect = |target: Target| match target {
        Target::Word(_) => (false, true),
        _ => (true, true),
    };
    for size in [(1100.0, 720.0), (1600.0, 960.0)] {
        cx.simulate_resize(gpui::size(gpui::px(size.0), gpui::px(size.1)));
        for _ in 0..10 {
            step(cx);
        }
        let mut seen: Vec<Target> = Vec::new();
        for at in places(&window, cx) {
            point_at(cx, at);
            let (target, hand, lit) = window.read_with(cx, |window, _| {
                (
                    window.parts.target_at(at),
                    window.parts.over_button(),
                    window.parts.memo.borrow().pointed,
                )
            });
            let Some(target) = target else {
                continue;
            };
            if seen.contains(&target) {
                continue;
            }
            seen.push(target);
            let (wants_hand, wants_light) = expect(target);
            assert_eq!(hand, wants_hand, "{size:?}: the hand over {target:?}");
            assert_eq!(
                lit == Some(target),
                wants_light,
                "{size:?}: the light on {target:?} (lit {lit:?})"
            );
        }
        for kind in ["block", "bridge", "key"] {
            assert!(
                seen.iter().any(|t| match kind {
                    "block" => matches!(t, Target::Block(_)),
                    "bridge" => matches!(t, Target::Bridge(_)),
                    _ => matches!(t, Target::Key(_)),
                }),
                "{size:?}: some {kind} was pointed at: {seen:?}"
            );
        }
    }

    // A block whose code shows: a click there does nothing, so it gets
    // no hand and no light; empty canvas gets no hand.
    let block = window.read_with(cx, |window, _| {
        let picture = window
            .parts
            .picture(&window.project.as_ref().unwrap().root)
            .unwrap();
        let scene = &picture.scene;
        (0..scene.grounds.len())
            .flat_map(|g| {
                (0..scene.grounds[g].slabs.len()).flat_map(move |s| {
                    (0..scene.grounds[g].slabs[s].blocks.len()).map(move |b| BlockRef {
                        ground: g,
                        slab: s,
                        block: b,
                    })
                })
            })
            .collect::<Vec<_>>()
    });
    let mut checked = false;
    for at in block {
        window.update(cx, |window, cx| window.open_parts_block(at, cx));
        wait_for(&window, cx, "the code shows", |window| {
            window.parts.block_code_at() == Some(at)
        });
        for _ in 0..20 {
            step(cx);
        }
        let place = window.read_with(cx, |window, _| {
            let memo = window.parts.memo.borrow();
            let origin = memo.origin.unwrap();
            let view = memo.view.unwrap();
            let picture = window
                .parts
                .picture(&window.project.as_ref().unwrap().root)
                .unwrap();
            let scene = &picture.scene;
            let a = scene.area(PartsItem::Block(at));
            let p = view.at(a.x + a.width / 2.0, a.y + a.height, a.z + a.depth / 2.0);
            gpui::point(gpui::px(origin.x + p.x), gpui::px(origin.y + p.y))
        });
        point_at(cx, place);
        let (target, hand, lit) = window.read_with(cx, |window, _| {
            (
                window.parts.target_at(place),
                window.parts.over_button(),
                window.parts.memo.borrow().pointed,
            )
        });
        if target != Some(Target::Block(at)) {
            continue;
        }
        assert!(!hand, "no hand over the block whose code shows");
        assert_ne!(lit, Some(Target::Block(at)), "it does not light up");
        checked = true;
        break;
    }
    assert!(checked, "a block with its code showing was pointed at");
    point_at(cx, gpui::point(gpui::px(4.0), gpui::px(300.0)));
    assert!(window.read_with(cx, |window, _| !window.parts.over_button()));
}

/// Writes a fake agent for `fixtures/typescript` into `folder`, returning
/// the command words for `AgentChoice::Command`. When `fail` is true, it
/// fails on stderr instead of answering.
fn fake_typescript_agent(folder: &Path, fail: bool) -> Vec<String> {
    std::fs::create_dir_all(folder).unwrap();
    let answers = Path::new(env!("CARGO_MANIFEST_DIR")).join("../core/tests/explain");
    let text = |p: &Path| p.to_str().unwrap().to_string();
    let keep_way = folder.join("way-keep.json");
    std::fs::write(
        &keep_way,
        r#"{
  "key": "keeping-shapes-in-a-list",
  "way": [
    {"at": "src/app.ts#main", "line": 8, "text": "main makes a store for the shapes"},
    {"at": "src/store.ts#Store.keep", "line": 7, "text": "keep adds the circle to the list"},
    {"at": "src/store.ts#Store.report", "line": 12, "text": "report asks the newest shape to show itself"}
  ],
  "notes": []
}"#,
    )
    .unwrap();
    let area_way = folder.join("way-area.json");
    std::fs::write(
        &area_way,
        r#"{
  "key": "working-out-an-area",
  "way": [
    {"at": "src/lib/shapes.ts#Shape.area", "line": 4, "text": "a base shape starts with area zero"},
    {"at": "src/lib/shapes.ts#Circle.area", "line": 18, "text": "a circle works out its own area"}
  ],
  "notes": []
}"#,
    )
    .unwrap();
    let task_a = answers.join("typescript-areas.json");
    let ways = [
        ("printing-a-circle", answers.join("typescript-way.json")),
        ("keeping-shapes-in-a-list", keep_way),
        ("working-out-an-area", area_way),
    ];
    if cfg!(windows) {
        let script = if fail {
            "@echo off\r\necho the model is not available 1>&2\r\nexit /b 3\r\n".to_string()
        } else {
            let mut s = String::from("@echo off\r\n");
            for (key, way) in &ways {
                s.push_str(&format!(
                    "findstr /C:\"key: {key}\" \"%~1\" >nul && (type \"{}\" & exit /b 0)\r\n",
                    text(way)
                ));
            }
            s.push_str(&format!("type \"{}\"\r\nexit /b 0\r\n", text(&task_a)));
            s
        };
        let path = folder.join(if fail { "fail.cmd" } else { "fake.cmd" });
        std::fs::write(&path, script).unwrap();
        vec![text(&path), "{task_file}".into()]
    } else {
        let script = if fail {
            "cat >/dev/null\necho 'the model is not available' >&2\nexit 3\n".to_string()
        } else {
            let mut s = String::from("task=$(cat)\ncase \"$task\" in\n");
            for (key, way) in &ways {
                s.push_str(&format!("  *\"key: {key}\"*) cat '{}' ;;\n", text(way)));
            }
            s.push_str(&format!("  *) cat '{}' ;;\nesac\n", text(&task_a)));
            s
        };
        let path = folder.join(if fail { "fail.sh" } else { "fake.sh" });
        std::fs::write(&path, script).unwrap();
        vec!["sh".into(), text(&path)]
    }
}

/// Way 1 on a project with no server (`fixtures/typescript`, issue #206):
/// with no agent it still leads to Story; with an agent chosen and nothing
/// stored it shows the B1 offer over the building, runs the fake agent,
/// switches smoothly into B3 feature areas once features are stored,
/// remembers the yes for the same project and agent, asks again for another
/// agent, and handles failure and refresh on the building.
#[gpui::test]
fn way_one_on_a_project_without_a_server_offers_then_shows_feature_areas(cx: &mut TestAppContext) {
    use crate::canvas::parts_explain::Step;
    use crate::theme::{AgentChoice, SpendRule};
    let _config = TestConfigFolder::new();
    let project = SampleProject::fixture_typescript("explain-no-server");
    let folder = project.root.with_extension("agent");
    let _ = std::fs::remove_dir_all(&folder);
    let words = fake_typescript_agent(&folder, false);
    let failing = fake_typescript_agent(&folder, true);

    let (window, cx) = open_window(&project, true, cx);
    cx.update(|_, cx| {
        cx.set_global(agent_view::FoundAgents(Some(Vec::new())));
        cx.global_mut::<ThemeStore>().set_agent(AgentChoice::Off);
    });
    step(cx);

    let step_of = |window: &Entity<ShellWindow>, cx: &mut VisualTestContext| {
        window.read_with(cx, |window, _| {
            window.parts.explain.as_ref().map(|run| run.step.clone())
        })
    };

    // 1. No agent chosen: way 1 still leads to the Story tab (on bespoke 3D).
    assert!(shows_parts(&window, cx));
    cx.simulate_keystrokes("1");
    wait_for(&window, cx, "way 1 opens Story with no agent", |window| {
        window.ways_in.is_none()
            && window
                .project
                .as_ref()
                .is_some_and(|p| p.active_tab == ActiveTab::Story)
    });
    assert!(shows_parts(&window, cx));
    assert_eq!(step_of(&window, cx), None);

    // 2. Agent chosen and nothing stored: way 1 shows B1 offer on the bespoke
    // 3D picture.
    open_again(&project, &window, cx);
    cx.update(|_, cx| {
        let store = cx.global_mut::<ThemeStore>();
        store.set_agent(AgentChoice::Command(words.clone()));
        store.set_spend(SpendRule::AskOncePerProject);
    });
    step(cx);
    cx.simulate_keystrokes("1");
    wait_for(
        &window,
        cx,
        "the offer shows on the bespoke picture",
        |window| window.ways_in.is_none() && window.parts.explain.is_some(),
    );
    assert_eq!(tab(&window, cx), ActiveTab::Map);
    assert!(shows_parts(&window, cx));
    assert_eq!(step_of(&window, cx), Some(Step::Offer));
    step(cx);
    let click_at = target_place(
        &window,
        cx,
        crate::canvas::parts_frame::Target::Key(crate::canvas::parts_frame::ActionKey::Explain),
    );
    let _ = target_place(
        &window,
        cx,
        crate::canvas::parts_frame::Target::Key(crate::canvas::parts_frame::ActionKey::NotNow),
    );
    let _ = target_place(
        &window,
        cx,
        crate::canvas::parts_frame::Target::Key(crate::canvas::parts_frame::ActionKey::OtherAgent),
    );

    // Clicking "Explain it" runs the fake agent and transitions into B3 feature areas.
    cx.simulate_click(click_at, Modifiers::none());
    wait_long(&window, cx, "the run ends on feature areas", |window| {
        window.parts.explain.is_none()
    });
    assert!(shows_parts(&window, cx));
    assert!(window.read_with(cx, |window, _| window.parts.shows_by_feature()));
    let (has_exact, feature_count) = window.read_with(cx, |window, _| {
        let root = &window.project.as_ref().unwrap().root;
        let pic = window.parts.picture(root).unwrap();
        (
            pic.has_exact(),
            pic.features.as_ref().unwrap().said.explained.features.len(),
        )
    });
    assert!(!has_exact, "no-server project has feature areas only");
    assert_eq!(feature_count, 3);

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

    // Enter on B3 walks the lead feature (`printing-a-circle`).
    cx.simulate_keystrokes("enter");
    wait_for(&window, cx, "walk starts on feature areas", |window| {
        window.parts.reading().is_some()
    });
    assert_eq!(
        window
            .read_with(cx, |window, _| window.parts.reading())
            .map(|(path, _)| path),
        Some("src/app.ts".to_string())
    );
    cx.simulate_keystrokes("escape");
    wait_for(&window, cx, "Esc leaves walk", |window| {
        window.parts.reading().is_none()
    });

    // 3. Re-opening with features already stored: way 1 goes straight to B3.
    open_again(&project, &window, cx);
    assert!(shows_parts(&window, cx));
    cx.simulate_keystrokes("1");
    wait_for(
        &window,
        cx,
        "stored features open directly on B3",
        |window| window.ways_in.is_none() && window.parts.shows_by_feature(),
    );
    assert_eq!(step_of(&window, cx), None);

    // 4. Second visit with nothing stored: starts running at once on the bespoke picture.
    let db = und_core::store::Store::default_path(&project.root);
    let _ = std::fs::remove_file(&db);
    open_again(&project, &window, cx);
    assert!(shows_parts(&window, cx));
    cx.simulate_keystrokes("1");
    wait_for(&window, cx, "the run starts at once", |window| {
        window.ways_in.is_none() && window.parts.explain.is_some()
    });
    assert_eq!(step_of(&window, cx), Some(Step::Running));
    wait_long(&window, cx, "the second run ends on B3", |window| {
        window.parts.explain.is_none() && window.parts.shows_by_feature()
    });
    assert!(shows_parts(&window, cx));

    // 5. Another agent asks again on the bespoke picture; Esc dismisses without spending.
    let _ = std::fs::remove_file(&db);
    open_again(&project, &window, cx);
    let mut other = words.clone();
    other.push("--again".into());
    cx.update(|_, cx| {
        cx.global_mut::<ThemeStore>()
            .set_agent(AgentChoice::Command(other));
    });
    cx.simulate_keystrokes("1");
    wait_for(
        &window,
        cx,
        "the offer shows again on bespoke picture",
        |window| window.ways_in.is_none() && window.parts.explain.is_some(),
    );
    assert_eq!(step_of(&window, cx), Some(Step::Offer));
    assert!(shows_parts(&window, cx));
    cx.simulate_keystrokes("escape");
    step(cx);
    assert_eq!(step_of(&window, cx), None);
    assert!(shows_parts(&window, cx));
    assert_eq!(tab(&window, cx), ActiveTab::Map);

    // 6. Failure shows the retry/dismiss buttons on the bespoke picture;
    // switching agent refreshes to an offer and Esc dismisses cleanly.
    open_again(&project, &window, cx);
    cx.update(|_, cx| {
        let store = cx.global_mut::<ThemeStore>();
        store.set_agent(AgentChoice::Command(failing));
        store.set_spend(SpendRule::GoAhead);
    });
    cx.simulate_keystrokes("1");
    wait_long(
        &window,
        cx,
        "failing agent shows error on bespoke picture",
        |window| {
            matches!(
                window.parts.explain.as_ref().map(|run| &run.step),
                Some(Step::Failed(_))
            )
        },
    );
    assert!(shows_parts(&window, cx));
    step(cx);
    let _ = target_place(
        &window,
        cx,
        crate::canvas::parts_frame::Target::Key(crate::canvas::parts_frame::ActionKey::TryAgain),
    );
    let _ = target_place(
        &window,
        cx,
        crate::canvas::parts_frame::Target::Key(crate::canvas::parts_frame::ActionKey::ShowExact),
    );
    cx.update(|_, cx| {
        cx.global_mut::<ThemeStore>()
            .set_agent(AgentChoice::Command(words));
    });
    step(cx);
    assert_eq!(step_of(&window, cx), Some(Step::Offer));
    cx.simulate_keystrokes("escape");
    step(cx);
    assert_eq!(step_of(&window, cx), None);

    // 7. Stopping mid-run after Task A has stored features keeps the
    // feature-only picture in by-feature mode (never clearing `by_feature`).
    let _ = std::fs::remove_file(&db);
    let hang_way_script = if cfg!(windows) {
        let path = folder.join("hang-way.cmd");
        let task_a = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../core/tests/explain/typescript-areas.json");
        std::fs::write(
            &path,
            format!(
                "@echo off\r\n\
                 findstr /C:\"key: printing-a-circle\" \"%~1\" >nul && (ping -n 30 127.0.0.1 >nul & exit /b 0)\r\n\
                 findstr /C:\"key: keeping-shapes-in-a-list\" \"%~1\" >nul && (ping -n 30 127.0.0.1 >nul & exit /b 0)\r\n\
                 findstr /C:\"key: working-out-an-area\" \"%~1\" >nul && (ping -n 30 127.0.0.1 >nul & exit /b 0)\r\n\
                 type \"{}\"\r\nexit /b 0\r\n",
                task_a.display()
            ),
        )
        .unwrap();
        vec![path.to_str().unwrap().to_string(), "{task_file}".into()]
    } else {
        let path = folder.join("hang-way.sh");
        let task_a = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../core/tests/explain/typescript-areas.json");
        std::fs::write(
            &path,
            format!(
                "task=$(cat)\ncase \"$task\" in\n  *\"key: printing-a-circle\"*|*\"key: keeping-shapes-in-a-list\"*|*\"key: working-out-an-area\"*) sleep 30 ;;\n  *) cat '{}' ;;\nesac\n",
                task_a.display()
            ),
        )
        .unwrap();
        vec!["sh".into(), path.to_str().unwrap().to_string()]
    };
    open_again(&project, &window, cx);
    cx.update(|_, cx| {
        let store = cx.global_mut::<ThemeStore>();
        store.set_agent(AgentChoice::Command(hang_way_script));
        store.set_spend(SpendRule::GoAhead);
    });
    cx.simulate_keystrokes("1");
    wait_long(
        &window,
        cx,
        "Task A stores features and Task B starts",
        |window| {
            window.shows_parts()
                && window.parts.shows_by_feature()
                && window.parts.explain.is_some()
        },
    );
    cx.simulate_keystrokes("escape");
    wait_long(&window, cx, "Stop ends run cleanly", |window| {
        window.parts.explain.is_none()
    });
    assert!(shows_parts(&window, cx));
    assert!(
        window.read_with(cx, |window, _| window.parts.shows_by_feature()),
        "stopping after features are stored keeps feature-only picture in by-feature mode"
    );

    let _ = std::fs::remove_dir_all(&folder);
}

/// Copies `fixtures/webapp`, scans it, and stores `good.json` together with
/// every feature's canned way (`way-*.json`), for board B6 update tests (#242).
fn explained_webapp_with_ways(name: &str) -> SampleProject {
    use crate::canvas::parts_explain::fake::KEYS;
    let project = SampleProject::explained_webapp(name);
    let repository = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let db = und_core::store::Store::default_path(&project.root);
    let mut store = und_core::store::Store::open(&db).unwrap();
    for key in KEYS {
        let way = std::fs::read_to_string(
            repository.join(format!("crates/core/tests/explain/way-{key}.json")),
        )
        .unwrap();
        und_core::explain::apply_way(&mut store, key, &way).expect("canned way is stored");
    }
    project
}

/// Appends `searchScans` to `src/api.ts`, keeping earlier line numbers intact
/// so all canned `update-*.json` answers remain valid.
fn edit_webapp_api(root: &Path) {
    let api = root.join("src/api.ts");
    let text = std::fs::read_to_string(&api).unwrap();
    std::fs::write(
        &api,
        format!(
            "{text}\nexport function searchScans(text: string) {{\n  return getJson(`/scans?q=${{text}}`);\n}}\n"
        ),
    )
    .unwrap();
}

/// Appends a comment to `src/main.tsx` (used only by `uploading-a-video`).
fn edit_webapp_main(root: &Path, tag: &str) {
    let main = root.join("src/main.tsx");
    let text = std::fs::read_to_string(&main).unwrap();
    std::fs::write(&main, format!("{text}\n// {tag}\n")).unwrap();
}

fn fake_command_words(
    folder: &Path,
    ways: &[(&str, Vec<crate::canvas::parts_explain::fake::Step>)],
) -> Vec<String> {
    let _ = std::fs::remove_dir_all(folder);
    match crate::canvas::parts_explain::fake::agent(folder, &[], ways) {
        und_core::agents::AgentCommand::Other(words) => words,
        _ => unreachable!(),
    }
}

fn read_log_lines(log: &Path) -> Vec<String> {
    std::fs::read_to_string(log)
        .unwrap_or_default()
        .lines()
        .map(|line| line.trim().to_string())
        .filter(|line| !line.is_empty())
        .collect()
}

/// Board B6 update flow (#242): changing a file used by one feature shows B6
/// only on that feature; `Enter` asks the fake agent only about that feature,
/// shows progress states in order (`Updating` -> `Reading` -> `Done` with
/// headline `"your command is reading what changed"` while unchanged features
/// stay normal), and ends on B3 with no gold edge. Clicking `"Update it"` also
/// updates after `src/api.ts` changes.
#[gpui::test]
fn out_of_date_feature_updates_only_stale_feature_and_clears_gold_edge(cx: &mut TestAppContext) {
    use crate::canvas::parts_explain::fake::{Step as Does, KEYS};
    use crate::canvas::parts_features::Progress;
    use crate::canvas::parts_frame::{ActionKey, DrawOp, Thing};
    use crate::theme::{AgentChoice, SpendRule};

    let _config = TestConfigFolder::new();
    let project = explained_webapp_with_ways("b6-flow");
    let folder = project.root.with_extension("agent");
    let log = folder.join("log.txt");
    let gate = folder.join("go-upload");
    let ways: Vec<(&str, Vec<Does>)> = KEYS
        .iter()
        .map(|key| {
            let mut steps = vec![Does::Log(log.clone())];
            if *key == KEYS[0] {
                steps.push(Does::WaitFor(gate.clone()));
            }
            steps.push(Does::Update);
            (*key, steps)
        })
        .collect();
    let words = fake_command_words(&folder, &ways);

    let (window, cx) = open_by_feature(&project, true, cx);
    cx.update(|_, cx| {
        cx.set_global(agent_view::FoundAgents(Some(Vec::new())));
        let store = cx.global_mut::<ThemeStore>();
        store.set_agent(AgentChoice::Command(words));
        store.set_spend(SpendRule::AskOncePerProject);
    });
    step(cx);
    assert!(window.read_with(cx, |w, _| w.parts.active_out_of_date().is_none()));

    // Edit `src/main.tsx` (used only by `uploading-a-video`) and reload.
    edit_webapp_main(&project.root, "changed");
    window.update(cx, |window, cx| window.reload_map(true, cx));
    wait_for(&window, cx, "B6 shows on stale feature", |window| {
        window.parts.active_out_of_date().is_some()
    });
    let out = window.read_with(cx, |w, _| w.parts.active_out_of_date().cloned().unwrap());
    assert_eq!(out.features.len(), 1);
    assert_eq!(out.features[0].0, KEYS[0]);
    assert_eq!(out.features[0].1, vec!["src/main.tsx".to_string()]);
    assert!(out.estimate > 0, "estimate is computed from store");

    // B6 draws Update it / Later buttons and a gold edge on the stale ground only.
    step(cx);
    let _ = button_place(&window, cx, ActionKey::Update);
    let _ = button_place(&window, cx, ActionKey::Later);
    let frame = window.read_with(cx, |w, _| {
        let root = &w.project.as_ref().unwrap().root;
        crate::canvas::parts_explain::tests_frame_for_window(&w.parts, root)
    });
    let edges: Vec<usize> = frame
        .ops
        .iter()
        .filter_map(|op| match op.what() {
            Thing::Edge(g) => Some(g),
            _ => None,
        })
        .collect();
    assert!(!edges.is_empty(), "gold edge drawn on B6");

    // B6 never shows on the exact picture.
    cx.simulate_keystrokes("e");
    step(cx);
    assert!(window.read_with(cx, |w, _| !w.parts.shows_by_feature()));
    assert!(window.read_with(cx, |w, _| w.parts.active_out_of_date().is_none()));
    cx.simulate_keystrokes("e");
    step(cx);
    assert!(window.read_with(cx, |w, _| w.parts.shows_by_feature()));
    assert!(window.read_with(cx, |w, _| w.parts.active_out_of_date().is_some()));

    // Enter starts Job::update for ONLY the stale feature; B6 hides while running.
    cx.simulate_keystrokes("enter");
    wait_long(
        &window,
        cx,
        "update is reading the stale feature",
        |window| {
            window.parts.active_out_of_date().is_none()
                && window
                    .parts
                    .mode_now()
                    .run
                    .is_some_and(|run| run.is_update && run.reading.as_deref() == Some(KEYS[0]))
        },
    );
    let running_frame = window.read_with(cx, |w, _| {
        let root = &w.project.as_ref().unwrap().root;
        let mode = w.parts.mode_now();
        let run = mode.run.as_ref().unwrap();
        assert_eq!(
            run.progress(),
            Some(Progress::Updating {
                updating: &[KEYS[0].to_string()],
                reading: Some(KEYS[0]),
                done: &[],
            })
        );
        crate::canvas::parts_explain::tests_frame_for_window(&w.parts, root)
    });
    let top_line: String = running_frame
        .ops
        .iter()
        .filter(|op| op.what() == Thing::TopLine)
        .filter_map(|op| match op {
            DrawOp::Text { text, .. } => Some(text.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join(" ");
    assert_eq!(top_line, "your command is reading what changed");

    // Release gate: update finishes on B3 with no gold edge, and fake agent got only KEYS[0].
    std::fs::write(&gate, "").unwrap();
    wait_long(&window, cx, "update finishes on B3", |window| {
        window.parts.explain.is_none() && window.parts.shows_by_feature()
    });
    assert!(window.read_with(cx, |w, _| w.parts.active_out_of_date().is_none()));
    assert_eq!(read_log_lines(&log), vec![KEYS[0].to_string()]);
    let done_frame = window.read_with(cx, |w, _| {
        let root = &w.project.as_ref().unwrap().root;
        crate::canvas::parts_explain::tests_frame_for_window(&w.parts, root)
    });
    assert!(
        !done_frame
            .ops
            .iter()
            .any(|op| matches!(op.what(), Thing::Edge(_))),
        "no gold edge on B3 after update"
    );

    // Now edit `src/api.ts` (all 3 features use it), reload, and click the "Update it" glass button.
    let _ = std::fs::remove_file(&log);
    edit_webapp_api(&project.root);
    window.update(cx, |window, cx| window.reload_map(true, cx));
    wait_for(&window, cx, "B6 shows after api.ts edit", |window| {
        window.parts.active_out_of_date().is_some()
    });
    step(cx);
    let btn = button_place(&window, cx, ActionKey::Update);
    cx.simulate_click(btn, Modifiers::none());
    wait_long(&window, cx, "click Update it finishes on B3", |window| {
        window.parts.explain.is_none() && window.parts.active_out_of_date().is_none()
    });
    let mut called = read_log_lines(&log);
    called.sort();
    let mut expected: Vec<String> = KEYS.iter().map(|k| k.to_string()).collect();
    expected.sort();
    assert_eq!(called, expected);

    let _ = std::fs::remove_dir_all(&folder);
}

/// Board B6 update (#242): user renames, hidden features, moved functions and
/// chosen look stay the same after updating out-of-date features.
#[gpui::test]
fn update_keeps_renames_hidden_features_moves_and_chosen_look(cx: &mut TestAppContext) {
    use crate::canvas::parts_explain::fake::{Step as Does, KEYS};
    use crate::theme::{AgentChoice, SpendRule};
    use und_core::explain::{Arrangement, RecipeEdits};

    let _config = TestConfigFolder::new();
    let project = explained_webapp_with_ways("b6-preserve");
    let folder = project.root.with_extension("agent");
    let log = folder.join("log.txt");
    let ways: Vec<(&str, Vec<Does>)> = KEYS
        .iter()
        .map(|key| (*key, vec![Does::Log(log.clone()), Does::Update]))
        .collect();
    let words = fake_command_words(&folder, &ways);

    // Apply rename, hide, function move, and look choice before opening.
    {
        let store =
            und_core::store::Store::open(&und_core::store::Store::default_path(&project.root))
                .unwrap();
        store.rename_feature(KEYS[0], Some("send a clip")).unwrap();
        store.hide_feature(KEYS[2], true).unwrap();
        store
            .move_function("src/api.ts#uploadVideo", KEYS[1])
            .unwrap();
        store
            .set_recipe_edits(&RecipeEdits {
                arrangement: Some(Arrangement::Islands),
                ..RecipeEdits::default()
            })
            .unwrap();
    }

    let (window, cx) = open_by_feature(&project, true, cx);
    cx.update(|_, cx| {
        cx.set_global(agent_view::FoundAgents(Some(Vec::new())));
        let store = cx.global_mut::<ThemeStore>();
        store.set_agent(AgentChoice::Command(words));
        store.set_spend(SpendRule::AskOncePerProject);
    });
    step(cx);

    // Edit `src/api.ts` and reload: only the two shown features appear on B6.
    edit_webapp_api(&project.root);
    window.update(cx, |window, cx| window.reload_map(true, cx));
    wait_for(&window, cx, "B6 shows for shown stale features", |window| {
        window.parts.active_out_of_date().is_some()
    });
    let stale_keys: Vec<String> = window.read_with(cx, |w, _| {
        w.parts
            .active_out_of_date()
            .unwrap()
            .features
            .iter()
            .map(|(k, _)| k.clone())
            .collect()
    });
    assert_eq!(stale_keys, vec![KEYS[0].to_string(), KEYS[1].to_string()]);

    cx.simulate_keystrokes("enter");
    wait_long(&window, cx, "update finishes on B3", |window| {
        window.parts.explain.is_none() && window.parts.active_out_of_date().is_none()
    });

    // Hidden feature was never sent to the agent.
    let mut called = read_log_lines(&log);
    called.sort();
    assert_eq!(called, vec![KEYS[1].to_string(), KEYS[0].to_string()]);

    // Verify rename, hidden feature, moved function, and look all stayed.
    window.read_with(cx, |w, _| {
        let features = w.parts.features().expect("picture by feature");
        assert_eq!(features.look, Arrangement::Islands, "chosen look stayed");
        let explained = &features.said.explained;
        let upload = explained
            .features
            .iter()
            .find(|f| f.key == KEYS[0])
            .expect("upload feature shown");
        assert_eq!(upload.name, "send a clip", "rename stayed");
        let past = explained
            .features
            .iter()
            .find(|f| f.key == KEYS[1])
            .expect("past scans feature shown");
        assert!(
            past.body
                .functions
                .iter()
                .any(|id| id == "src/api.ts#uploadVideo"),
            "moved function stayed in destination feature"
        );
        assert!(
            explained.hidden.iter().any(|f| f.key == KEYS[2]),
            "hidden feature stayed hidden"
        );
        assert!(
            !explained.features.iter().any(|f| f.key == KEYS[2]),
            "hidden feature not shown"
        );
    });

    let _ = std::fs::remove_dir_all(&folder);
}

/// Board B6 (#242): `Esc` "Later" hides B6 until another file changes, and
/// clicking the `"Later"` glass button does the same.
#[gpui::test]
fn esc_later_hides_b6_until_another_file_changes(cx: &mut TestAppContext) {
    use crate::canvas::parts_frame::ActionKey;

    let _config = TestConfigFolder::new();
    let project = explained_webapp_with_ways("b6-later");
    let (window, cx) = open_by_feature(&project, true, cx);

    edit_webapp_main(&project.root, "first edit");
    window.update(cx, |window, cx| window.reload_map(true, cx));
    wait_for(&window, cx, "B6 shows after first edit", |window| {
        window.parts.active_out_of_date().is_some()
    });

    // Esc hides B6; switching to exact and back keeps it hidden.
    cx.simulate_keystrokes("escape");
    step(cx);
    assert!(window.read_with(cx, |w, _| w.parts.active_out_of_date().is_none()));
    assert!(window.read_with(cx, |w, _| w.parts.dismissed_stale.is_some()));
    cx.simulate_keystrokes("e");
    step(cx);
    cx.simulate_keystrokes("e");
    step(cx);
    assert!(window.read_with(cx, |w, _| w.parts.active_out_of_date().is_none()));

    // Another file change brings B6 back.
    edit_webapp_api(&project.root);
    window.update(cx, |window, cx| window.reload_map(true, cx));
    wait_for(
        &window,
        cx,
        "B6 reappears after another file edit",
        |window| window.parts.active_out_of_date().is_some(),
    );

    // Clicking the "Later" glass button hides B6 again.
    step(cx);
    let later = button_place(&window, cx, ActionKey::Later);
    cx.simulate_click(later, Modifiers::none());
    step(cx);
    assert!(window.read_with(cx, |w, _| w.parts.active_out_of_date().is_none()));
}

/// Board B6 (#242): `Esc` during an update stops the fake agent (process gone)
/// and keeps features that already finished updated.
#[gpui::test]
fn esc_mid_update_stops_fake_agent_and_keeps_finished_features(cx: &mut TestAppContext) {
    use crate::canvas::parts_explain::fake::{Step as Does, KEYS};
    use crate::theme::{AgentChoice, SpendRule};

    let _config = TestConfigFolder::new();
    let project = explained_webapp_with_ways("b6-stop");
    let folder = project.root.with_extension("agent");
    #[cfg(unix)]
    let pids = folder.join("pids");
    let hang = vec![
        #[cfg(unix)]
        Does::RecordPid(pids.clone()),
        Does::Hang,
    ];
    let ways: Vec<(&str, Vec<Does>)> = vec![
        (KEYS[0], vec![Does::Update]),
        (KEYS[1], hang.clone()),
        (KEYS[2], hang),
    ];
    let words = fake_command_words(&folder, &ways);

    let (window, cx) = open_by_feature(&project, true, cx);
    cx.update(|_, cx| {
        cx.set_global(agent_view::FoundAgents(Some(Vec::new())));
        let store = cx.global_mut::<ThemeStore>();
        store.set_agent(AgentChoice::Command(words));
        store.set_spend(SpendRule::AskOncePerProject);
    });
    step(cx);

    // Edit `src/api.ts` so all 3 features are stale.
    edit_webapp_api(&project.root);
    window.update(cx, |window, cx| window.reload_map(true, cx));
    wait_for(&window, cx, "B6 shows on all 3 features", |window| {
        window
            .parts
            .active_out_of_date()
            .is_some_and(|out| out.features.len() == 3)
    });

    // Start update; wait until KEYS[0] finished and another feature's process started.
    cx.simulate_keystrokes("enter");
    wait_long(
        &window,
        cx,
        "first feature updated while next agent hangs",
        |window| {
            let done_first = window
                .parts
                .explain
                .as_ref()
                .is_some_and(|run| run.done.iter().any(|k| k == KEYS[0]));
            #[cfg(unix)]
            let pid_recorded = std::fs::read_to_string(&pids)
                .map(|t| !t.trim().is_empty())
                .unwrap_or(false);
            #[cfg(not(unix))]
            let pid_recorded = true;
            done_first && pid_recorded
        },
    );
    #[cfg(unix)]
    let started: Vec<u32> = std::fs::read_to_string(&pids)
        .unwrap_or_default()
        .lines()
        .filter_map(|line| line.trim().parse().ok())
        .collect();

    // Esc mid-update stops the running agent cleanly.
    cx.simulate_keystrokes("escape");
    wait_long(&window, cx, "Esc stops update run", |window| {
        window.parts.explain.is_none()
    });
    assert!(window.read_with(cx, |w, _| w.parts.shows_by_feature()));

    // Every hanging fake agent process is gone.
    #[cfg(unix)]
    for pid in started {
        let alive = std::process::Command::new("kill")
            .args(["-0", &pid.to_string()])
            .stderr(std::process::Stdio::null())
            .status()
            .unwrap()
            .success();
        assert!(!alive, "fake agent {pid} should be stopped");
    }

    // KEYS[0] stayed updated (not stale, new `about` stored), while unfinished features stay stale.
    let store =
        und_core::store::Store::open(&und_core::store::Store::default_path(&project.root)).unwrap();
    let features = store.features().unwrap();
    let upload = features.iter().find(|f| f.key == KEYS[0]).unwrap();
    assert!(!upload.is_stale(), "finished feature stayed updated");
    assert!(
        upload.about.contains("asks the server for a new scan"),
        "updated about text stayed: {}",
        upload.about
    );
    assert!(
        features
            .iter()
            .find(|f| f.key == KEYS[1])
            .unwrap()
            .is_stale(),
        "stopped feature remains stale"
    );

    let _ = std::fs::remove_dir_all(&folder);
}

/// Board B6 (#242): under `SpendRule::GoAhead`, opening the picture by feature
/// starts the update automatically when the last save is older than 60s and
/// does not when it is newer (injected clock, zero real waiting).
#[gpui::test]
fn go_ahead_auto_updates_only_after_60s_quiet_on_open(cx: &mut TestAppContext) {
    use crate::canvas::parts_explain::fake::{Step as Does, KEYS};
    use crate::theme::{AgentChoice, SpendRule};

    let _config = TestConfigFolder::new();
    let project = explained_webapp_with_ways("b6-go-ahead");
    let folder = project.root.with_extension("agent");
    let log = folder.join("log.txt");
    let ways: Vec<(&str, Vec<Does>)> = KEYS
        .iter()
        .map(|key| (*key, vec![Does::Log(log.clone()), Does::Update]))
        .collect();
    let words = fake_command_words(&folder, &ways);

    // Edit `src/main.tsx` and rescan so `uploading-a-video` is already stale on open.
    edit_webapp_main(&project.root, "quiet test");
    und_core::scan(&und_core::ScanOptions {
        root: project.root.clone(),
        db_path: None,
        force: false,
    })
    .unwrap();

    let (window, cx) = open_window(&project, true, cx);
    let now = 2_000_000_i64;
    cx.update(|_, cx| {
        cx.set_global(agent_view::FoundAgents(Some(Vec::new())));
        let store = cx.global_mut::<ThemeStore>();
        store.set_agent(AgentChoice::Command(words));
        store.set_spend(SpendRule::GoAhead);
    });
    // Last save 30s ago (< 60s): opening picture by feature shows B6 without starting.
    window.update(cx, |w, _| {
        w.test_now_ms = Some(now);
        w.last_save_ms = Some(now - 30_000);
    });
    step(cx);
    cx.simulate_keystrokes("1");
    wait_for(&window, cx, "picture by feature opens", |window| {
        window.ways_in.is_none() && window.parts.shows_by_feature()
    });
    step(cx);
    assert!(
        window.read_with(cx, |w, _| w.parts.explain.is_none()
            && w.parts.active_out_of_date().is_some()),
        "recent save must not auto-start update"
    );
    assert!(!log.exists(), "no agent called while files recently saved");

    // Under AskOncePerProject even an old save (120s) never auto-starts.
    cx.simulate_keystrokes("e");
    step(cx);
    cx.update(|_, cx| {
        cx.global_mut::<ThemeStore>()
            .set_spend(SpendRule::AskOncePerProject);
    });
    window.update(cx, |w, _| {
        w.test_now_ms = Some(now);
        w.last_save_ms = Some(now - 120_000);
    });
    cx.simulate_keystrokes("e");
    step(cx);
    assert!(
        window.read_with(cx, |w, _| w.parts.explain.is_none()
            && w.parts.active_out_of_date().is_some()),
        "AskOncePerProject must wait for Enter"
    );
    assert!(!log.exists());

    // Under GoAhead with last save 61s ago (> 60s): entering picture by feature auto-starts!
    cx.simulate_keystrokes("e");
    step(cx);
    cx.update(|_, cx| {
        cx.global_mut::<ThemeStore>().set_spend(SpendRule::GoAhead);
    });
    window.update(cx, |w, _| {
        w.test_now_ms = Some(now);
        w.last_save_ms = Some(now - 61_000);
    });
    cx.simulate_keystrokes("e");
    wait_long(
        &window,
        cx,
        "GoAhead auto-update finishes on B3",
        |window| {
            window.parts.shows_by_feature()
                && window.parts.explain.is_none()
                && window.parts.active_out_of_date().is_none()
        },
    );
    assert_eq!(read_log_lines(&log), vec![KEYS[0].to_string()]);

    let _ = std::fs::remove_dir_all(&folder);
}

/// Board B6 (#242): a feature whose code is gone is removed from the picture
/// with zero agent calls.
#[gpui::test]
fn gone_feature_is_removed_with_zero_agent_calls(cx: &mut TestAppContext) {
    use crate::canvas::parts_explain::fake::{Step as Does, KEYS};
    use crate::theme::{AgentChoice, SpendRule};

    let _config = TestConfigFolder::new();
    let project = SampleProject::fixture_webapp("b6-gone");
    let extra_file = project.root.join("src/extra.ts");
    std::fs::write(&extra_file, "export function cleanup() {\n  return 1;\n}\n").unwrap();
    let report = und_core::scan(&und_core::ScanOptions {
        root: project.root.clone(),
        db_path: None,
        force: true,
    })
    .unwrap();
    let mut store = und_core::store::Store::open(&report.db_path).unwrap();
    let repository = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut good: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(repository.join("crates/core/tests/explain/good.json")).unwrap(),
    )
    .unwrap();
    good["features"]
        .as_array_mut()
        .unwrap()
        .push(serde_json::json!({
            "name": "cleaning up",
            "about": "removes old temporary files",
            "functions": ["src/extra.ts#cleanup"]
        }));
    good["recipe"]["order"]
        .as_array_mut()
        .unwrap()
        .push(serde_json::json!("cleaning-up"));
    und_core::explain::apply_features(&mut store, &good.to_string(), "Claude Code")
        .expect("four features stored");
    for key in KEYS {
        let way = std::fs::read_to_string(
            repository.join(format!("crates/core/tests/explain/way-{key}.json")),
        )
        .unwrap();
        und_core::explain::apply_way(&mut store, key, &way).unwrap();
    }
    drop(store);

    let folder = project.root.with_extension("agent");
    let log = folder.join("log.txt");
    let ways: Vec<(&str, Vec<Does>)> = KEYS
        .iter()
        .map(|key| (*key, vec![Does::Log(log.clone()), Does::Update]))
        .collect();
    let words = fake_command_words(&folder, &ways);

    let (window, cx) = open_by_feature(&project, true, cx);
    cx.update(|_, cx| {
        cx.set_global(agent_view::FoundAgents(Some(Vec::new())));
        let store = cx.global_mut::<ThemeStore>();
        store.set_agent(AgentChoice::Command(words));
        store.set_spend(SpendRule::AskOncePerProject);
    });
    step(cx);
    assert_eq!(shown_features(&window, cx).len(), 4);

    // Delete `src/extra.ts` and reload: only `cleaning-up` is gone, none are stale.
    std::fs::remove_file(&extra_file).unwrap();
    window.update(cx, |window, cx| window.reload_map(true, cx));
    wait_for(&window, cx, "B6 shows gone feature", |window| {
        window
            .parts
            .active_out_of_date()
            .is_some_and(|out| out.gone == ["cleaning-up"] && out.features.is_empty())
    });
    assert_eq!(
        window.read_with(cx, |w, _| w.parts.active_out_of_date().unwrap().estimate),
        0
    );

    // Enter runs Job::update -> handles JobEvent::Gone with zero agent calls!
    cx.simulate_keystrokes("enter");
    wait_long(
        &window,
        cx,
        "gone feature update finishes on B3",
        |window| window.parts.explain.is_none() && window.parts.active_out_of_date().is_none(),
    );
    assert_eq!(shown_features(&window, cx), KEYS);
    assert!(!log.exists(), "zero agent calls for a gone feature");

    let _ = std::fs::remove_dir_all(&folder);
}

fn fake_command_words_full(
    folder: &Path,
    task_a: &[crate::canvas::parts_explain::fake::Step],
    ways: &[(&str, Vec<crate::canvas::parts_explain::fake::Step>)],
) -> Vec<String> {
    let _ = std::fs::remove_dir_all(folder);
    match crate::canvas::parts_explain::fake::agent(folder, task_a, ways) {
        und_core::agents::AgentCommand::Other(words) => words,
        _ => unreachable!(),
    }
}

/// Board B5 (#238): `M` opens B5, `2` stores `Islands`, `Esc` shows `Islands`
/// on B3, and reopening the project keeps `Islands`.
#[gpui::test]
fn make_yours_look_persists_across_project_reopen(cx: &mut TestAppContext) {
    use crate::canvas::parts_frame::{ActionKey, Thing};
    use und_core::explain::{Arrangement, ShownBy};

    let _config = TestConfigFolder::new();
    let project = SampleProject::explained_webapp("b5-look");
    let (window, cx) = open_by_feature(&project, true, cx);

    // Board B3 shows the "Make it yours" button (`M`).
    let frame = window.read_with(cx, |w, _| {
        let root = &w.project.as_ref().unwrap().root;
        crate::canvas::parts_explain::tests_frame_for_window(&w.parts, root)
    });
    assert!(
        frame
            .ops
            .iter()
            .any(|op| op.what() == Thing::Key(ActionKey::MakeYours)),
        "B3 action row includes MakeYours"
    );

    // M opens B5 on Strips.
    cx.simulate_keystrokes("m");
    wait_for(&window, cx, "M opens B5", |w| w.make_yours.is_some());
    assert_eq!(
        window.read_with(cx, |w, _| w.make_yours.as_ref().unwrap().screen.look),
        Arrangement::Strips
    );

    // 2 stores Islands in recipe_edits and resets grouping to WhatItDoes.
    cx.simulate_keystrokes("2");
    step(cx);
    assert_eq!(
        window.read_with(cx, |w, _| w.make_yours.as_ref().unwrap().screen.look),
        Arrangement::Islands
    );
    let store =
        und_core::store::Store::open(&und_core::store::Store::default_path(&project.root)).unwrap();
    assert_eq!(
        store.recipe_edits().unwrap().arrangement,
        Some(Arrangement::Islands)
    );
    assert_eq!(store.shown_by().unwrap(), ShownBy::WhatItDoes);
    drop(store);

    // Esc returns to B3 showing Islands.
    cx.simulate_keystrokes("escape");
    wait_for(&window, cx, "Esc closes B5", |w| w.make_yours.is_none());
    let look_after_esc = window.read_with(cx, |w, _| {
        let root = &w.project.as_ref().unwrap().root;
        w.parts
            .picture(root)
            .unwrap()
            .features
            .as_ref()
            .unwrap()
            .said
            .explained
            .recipe
            .arrangement
    });
    assert_eq!(look_after_esc, Arrangement::Islands);

    // Reopening the project in a fresh window keeps Islands.
    let (window2, cx2) = open_by_feature(&project, true, cx);
    let look_after_reopen = window2.read_with(cx2, |w, _| {
        let root = &w.project.as_ref().unwrap().root;
        w.parts
            .picture(root)
            .unwrap()
            .features
            .as_ref()
            .unwrap()
            .said
            .explained
            .recipe
            .arrangement
    });
    assert_eq!(look_after_reopen, Arrangement::Islands);
}

/// Board B5 (#238): `Tab` to "plain words", `Space`, `Enter` runs
/// `Job::update_all` with the fake agent for every shown feature, and the
/// "ask again" sentence end goes away when done.
#[gpui::test]
fn make_yours_words_change_runs_update_all_with_fake_agent(cx: &mut TestAppContext) {
    use crate::canvas::parts_explain::fake::{Step as Does, KEYS};
    use crate::theme::{AgentChoice, SpendRule};
    use und_core::explain::Words;

    let _config = TestConfigFolder::new();
    let project = explained_webapp_with_ways("b5-words");
    let folder = project.root.with_extension("agent");
    let log = folder.join("log.txt");
    let ways: Vec<(&str, Vec<Does>)> = KEYS
        .iter()
        .map(|key| (*key, vec![Does::Log(log.clone()), Does::Update]))
        .collect();
    let words = fake_command_words(&folder, &ways);

    let (window, cx) = open_by_feature(&project, true, cx);
    cx.update(|_, cx| {
        cx.set_global(agent_view::FoundAgents(Some(Vec::new())));
        let store = cx.global_mut::<ThemeStore>();
        store.set_agent(AgentChoice::Command(words));
        store.set_spend(SpendRule::AskOncePerProject);
    });
    step(cx);

    cx.simulate_keystrokes("m");
    wait_for(&window, cx, "M opens B5", |w| w.make_yours.is_some());

    // Tab to "plain words" (stop 1), Space switches to programmer words and sets ask_again.
    cx.simulate_keystrokes("tab space");
    step(cx);
    assert!(window.read_with(cx, |w, _| {
        let my = w.make_yours.as_ref().unwrap();
        my.screen.at == 1 && my.screen.ask_again.is_some()
    }));
    let store =
        und_core::store::Store::open(&und_core::store::Store::default_path(&project.root)).unwrap();
    assert_eq!(store.words().unwrap(), Words::Programmer);
    drop(store);

    // Enter starts Job::update_all across every shown feature.
    cx.simulate_keystrokes("enter");
    wait_long(&window, cx, "Job::update_all finishes on B3", |w| {
        w.make_yours.is_none() && w.parts.explain.is_none() && w.parts.shows_by_feature()
    });

    let mut asked = read_log_lines(&log);
    asked.sort();
    let mut expected: Vec<String> = KEYS.iter().map(|k| k.to_string()).collect();
    expected.sort();
    assert_eq!(
        asked, expected,
        "every shown feature received an update task"
    );

    // Reopening B5 has no ask_again sentence end.
    cx.simulate_keystrokes("m");
    wait_for(&window, cx, "B5 reopens clean", |w| w.make_yours.is_some());
    assert!(window.read_with(cx, |w, _| {
        w.make_yours.as_ref().unwrap().screen.ask_again.is_none()
    }));

    let _ = std::fs::remove_dir_all(&folder);
}

/// Board B5 (#238): typing "draw it like a subway map" and pressing `Enter`
/// runs `Job::recipe`; the fake agent answers `recipe-subway.json`, storing
/// `ways: lines` on the picture and showing und's `SaidRecipe` sentence.
#[gpui::test]
fn make_yours_typed_subway_map_runs_recipe_and_shows_said_sentence(cx: &mut TestAppContext) {
    use crate::canvas::parts_explain::fake::Step as Does;
    use crate::theme::{AgentChoice, SpendRule};
    use und_core::explain::Ways;

    let _config = TestConfigFolder::new();
    let project = explained_webapp_with_ways("b5-subway");
    let folder = project.root.with_extension("agent");
    let words = fake_command_words_full(&folder, &[Does::Recipe("recipe-subway.json")], &[]);

    let (window, cx) = open_by_feature(&project, true, cx);
    cx.update(|_, cx| {
        cx.set_global(agent_view::FoundAgents(Some(Vec::new())));
        let store = cx.global_mut::<ThemeStore>();
        store.set_agent(AgentChoice::Command(words));
        store.set_spend(SpendRule::AskEveryTime);
    });
    step(cx);

    cx.simulate_keystrokes("m");
    wait_for(&window, cx, "M opens B5", |w| w.make_yours.is_some());

    // Tab 4 times to reach the typed line, type the wish, press Enter.
    cx.simulate_keystrokes("tab tab tab tab");
    step(cx);
    assert!(window.read_with(cx, |w, _| w.make_yours.as_ref().unwrap().screen.typing()));
    cx.simulate_keystrokes("d r a w space i t space l i k e space a space s u b w a y space m a p");
    step(cx);
    assert_eq!(
        window.read_with(cx, |w, _| w
            .make_yours
            .as_ref()
            .unwrap()
            .screen
            .typed
            .clone()),
        "draw it like a subway map"
    );

    cx.simulate_keystrokes("enter");
    wait_long(
        &window,
        cx,
        "Job::recipe finishes and shows SaidRecipe sentence",
        |w| {
            w.parts.explain.is_none()
                && w.make_yours
                    .as_ref()
                    .is_some_and(|my| !my.screen.running_recipe && my.screen.said_recipe.is_some())
        },
    );

    let said = window.read_with(cx, |w, _| {
        w.make_yours
            .as_ref()
            .unwrap()
            .screen
            .said_recipe
            .clone()
            .unwrap()
    });
    assert_eq!(said, "strips, with each feature's way drawn as a line");

    let store =
        und_core::store::Store::open(&und_core::store::Store::default_path(&project.root)).unwrap();
    assert_eq!(store.explained().unwrap().unwrap().recipe.ways, Ways::Lines);
    drop(store);

    let picture_ways = window.read_with(cx, |w, _| {
        let root = &w.project.as_ref().unwrap().root;
        w.parts
            .picture(root)
            .unwrap()
            .features
            .as_ref()
            .unwrap()
            .said
            .explained
            .recipe
            .ways
    });
    assert_eq!(picture_ways, Ways::Lines);

    let _ = std::fs::remove_dir_all(&folder);
}

/// Board B5 (#238): while a run is active on the project, B5 shows
/// `"und is already asking {agent} about this project"` in place of the cost
/// and refuses to start a second concurrent run.
#[gpui::test]
fn make_yours_refuses_concurrent_run_with_sentence(cx: &mut TestAppContext) {
    use crate::canvas::parts_explain::fake::{Step as Does, KEYS};
    use crate::canvas::parts_explain::Step;
    use crate::theme::{AgentChoice, SpendRule};

    let _config = TestConfigFolder::new();
    let project = explained_webapp_with_ways("b5-concurrent");
    let folder = project.root.with_extension("agent");
    let gate = folder.join("go-update");
    let recipe_log = folder.join("recipe.log");
    let ways: Vec<(&str, Vec<Does>)> = KEYS
        .iter()
        .map(|key| {
            let mut steps = Vec::new();
            if *key == KEYS[0] {
                steps.push(Does::WaitFor(gate.clone()));
            }
            steps.push(Does::Update);
            (*key, steps)
        })
        .collect();
    let words = fake_command_words_full(
        &folder,
        &[
            Does::Log(recipe_log.clone()),
            Does::Recipe("recipe-subway.json"),
        ],
        &ways,
    );

    let (window, cx) = open_by_feature(&project, true, cx);
    cx.update(|_, cx| {
        cx.set_global(agent_view::FoundAgents(Some(Vec::new())));
        let store = cx.global_mut::<ThemeStore>();
        store.set_agent(AgentChoice::Command(words));
        store.set_spend(SpendRule::AskOncePerProject);
    });
    step(cx);

    // Make one feature stale and start its update run (blocked on `gate`).
    edit_webapp_main(&project.root, "busy");
    window.update(cx, |w, cx| w.reload_map(true, cx));
    wait_for(&window, cx, "B6 shows stale feature", |w| {
        w.parts.active_out_of_date().is_some()
    });
    cx.simulate_keystrokes("enter");
    wait_for(&window, cx, "update run is active", |w| {
        w.parts
            .explain
            .as_ref()
            .is_some_and(|run| run.step == Step::Running)
    });

    // Open B5 while the update run is active.
    window.update(cx, |w, cx| w.open_make_yours(cx));
    step(cx);
    assert_eq!(
        window.read_with(cx, |w, _| {
            w.make_yours
                .as_ref()
                .unwrap()
                .screen
                .already_running
                .clone()
        }),
        Some("your command".to_string())
    );

    // Type a recipe wish and press Enter: refused, no second run starts.
    cx.simulate_keystrokes("tab tab tab tab i s l a n d s enter");
    step(cx);
    assert!(window.read_with(cx, |w, _| {
        let my = w.make_yours.as_ref().unwrap();
        !my.screen.running_recipe
            && my.screen.already_running.as_deref() == Some("your command")
            && w.parts
                .explain
                .as_ref()
                .is_some_and(|run| !run.is_recipe() && run.step == Step::Running)
    }));
    assert!(!recipe_log.exists(), "second run must not start");

    // Release the gate and let the first run finish cleanly.
    std::fs::write(&gate, "go").unwrap();
    wait_long(&window, cx, "first run finishes", |w| {
        w.parts.explain.is_none()
    });
    assert!(window.read_with(cx, |w, _| {
        w.make_yours
            .as_ref()
            .unwrap()
            .screen
            .already_running
            .is_none()
    }));

    let _ = std::fs::remove_dir_all(&folder);
}

/// Board B5 (#238): with "no agent", the typed line says "choose an agent
/// first", `Space` opens the agent screen, and closing the agent screen
/// returns straight to B5 with the newly chosen agent.
#[gpui::test]
fn make_yours_with_no_agent_says_choose_an_agent_first_and_returns_from_agent_screen(
    cx: &mut TestAppContext,
) {
    use crate::theme::AgentChoice;

    let _config = TestConfigFolder::new();
    let project = SampleProject::explained_webapp("b5-no-agent");
    let (window, cx) = open_by_feature(&project, true, cx);
    let claude = und_core::agents::Found {
        agent: und_core::agents::known("claude").unwrap(),
        path: PathBuf::from("/usr/local/bin/claude"),
        version: Some("2.0.14 (Claude Code)".to_string()),
    };
    cx.update(|_, cx| {
        cx.set_global(agent_view::FoundAgents(Some(vec![claude])));
        cx.global_mut::<ThemeStore>().set_agent(AgentChoice::Off);
    });
    step(cx);

    cx.simulate_keystrokes("m");
    wait_for(&window, cx, "M opens B5 with no agent", |w| {
        w.make_yours.is_some()
    });
    assert!(window.read_with(cx, |w, _| {
        let my = w.make_yours.as_ref().unwrap();
        my.screen.no_agent && my.screen.agent == "no agent"
    }));

    // Tab to typed line and press Space: opens the agent screen over B5.
    cx.simulate_keystrokes("tab tab tab tab space");
    wait_for(&window, cx, "Space on typed line opens agent screen", |w| {
        w.agent_screen.is_some() && w.make_yours.is_some()
    });

    // Pick Claude Code (1) and Esc: returns to B5 with updated agent name.
    cx.simulate_keystrokes("1 escape");
    wait_for(
        &window,
        cx,
        "Esc on agent screen returns to B5 with Claude Code",
        |w| w.agent_screen.is_none() && w.make_yours.is_some(),
    );
    assert!(window.read_with(cx, |w, _| {
        let my = w.make_yours.as_ref().unwrap();
        !my.screen.no_agent && my.screen.agent == "Claude Code"
    }));
}

/// Board B5 (#238): hidden features appear on B5 and unhiding via `Space` or
/// a mouse click restores them on B3.
#[gpui::test]
fn make_yours_unhides_hidden_feature_with_space_or_click(cx: &mut TestAppContext) {
    use crate::canvas::make_yours::MakeYoursTarget;
    use crate::canvas::parts_explain::fake::KEYS;

    let _config = TestConfigFolder::new();
    let project = SampleProject::explained_webapp("b5-hidden");
    {
        let store =
            und_core::store::Store::open(&und_core::store::Store::default_path(&project.root))
                .unwrap();
        store.hide_feature(KEYS[1], true).unwrap();
        store.hide_feature(KEYS[2], true).unwrap();
    }

    let (window, cx) = open_by_feature(&project, true, cx);
    assert_eq!(shown_features(&window, cx), vec![KEYS[0].to_string()]);

    cx.simulate_keystrokes("m");
    wait_for(&window, cx, "M opens B5 with two hidden features", |w| {
        w.make_yours
            .as_ref()
            .is_some_and(|my| my.screen.hidden.len() == 2)
    });

    // 1. Space on the first hidden feature (stop 4) restores it.
    cx.simulate_keystrokes("tab tab tab tab space");
    step(cx);
    assert_eq!(
        window.read_with(cx, |w, _| w
            .make_yours
            .as_ref()
            .unwrap()
            .screen
            .hidden
            .len()),
        1
    );

    // 2. Click on the remaining hidden feature word (stop 4) restores it too.
    wait_for(&window, cx, "B5 painted hidden word hit box", |w| {
        w.make_yours.as_ref().is_some_and(|my| {
            my.memo
                .borrow()
                .hits
                .iter()
                .any(|h| h.target == MakeYoursTarget::Word(4))
        })
    });
    let click_at = window
        .read_with(cx, |w, _| {
            let memo = w.make_yours.as_ref()?.memo.borrow();
            let origin = memo.origin?;
            let hit = memo
                .hits
                .iter()
                .find(|h| h.target == MakeYoursTarget::Word(4))?;
            Some(gpui::point(
                gpui::px(origin.x + hit.area.origin.x + hit.area.size.width / 2.0),
                gpui::px(origin.y + hit.area.origin.y + hit.area.size.height / 2.0),
            ))
        })
        .expect("hidden word hit box exists");
    cx.simulate_click(click_at, Modifiers::none());
    step(cx);
    assert!(window.read_with(cx, |w, _| {
        w.make_yours.as_ref().unwrap().screen.hidden.is_empty()
    }));

    // Esc returns to B3 with all 3 features visible again.
    cx.simulate_keystrokes("escape");
    wait_for(&window, cx, "Esc closes B5", |w| w.make_yours.is_none());
    assert_eq!(shown_features(&window, cx), KEYS);
}

/// Helper: types an ASCII string (letters, digits, spaces) via simulated keystrokes.
fn simulate_phrase(cx: &mut VisualTestContext, text: &str) {
    let keys: Vec<String> = text
        .chars()
        .map(|ch| {
            if ch == ' ' {
                "space".to_string()
            } else {
                ch.to_string()
            }
        })
        .collect();
    cx.simulate_keystrokes(&keys.join(" "));
}

/// Board C2 (#282): keyboard-only flow on a temporary copy of `fixtures/webapp`
/// with canned features — `L`, `Enter`, walk to the end, too-few-words refusal
/// (`BadSentence`), backspace + valid sentence, `Enter` saves to `understood.json`
/// and lights up the feature with `sound::lights_come_on`, `C` copies the plain
/// paragraph to clipboard, and `L` returns to B3 where the 4th button
/// `"Show what I understand"` now appears.
#[gpui::test]
fn lights_on_keyboard_flow_refusal_save_and_clipboard(cx: &mut TestAppContext) {
    use crate::canvas::parts_follow::WALK_EXPLAIN_PROMPT;
    use crate::canvas::parts_frame::{ActionKey, DrawOp, Target, Thing};
    use crate::sound::{Heard, Moment, Request};

    let _config = TestConfigFolder::new();
    let heard = Heard::new();
    let project = explained_webapp_with_ways("c2-keyboard");
    let (window, cx) = open_by_feature(&project, true, cx);

    // Before anything is lit, B3 does not show the 4th button `ActionKey::Lights`.
    step(cx);
    assert!(window.read_with(cx, |w, _| {
        !w.parts
            .memo
            .borrow()
            .hits
            .iter()
            .any(|hit| hit.target == Target::Key(ActionKey::Lights))
    }));

    // `L` always works and opens board C2 ("lights on"), offering `LightUp`
    // and hiding `CopySaid` while nothing is lit yet.
    cx.simulate_keystrokes("l");
    wait_for(&window, cx, "L opens lights-on view", |w| {
        w.parts.shows_lights()
    });
    button_place(&window, cx, ActionKey::LightUp);
    assert!(window.read_with(cx, |w, _| {
        !w.parts
            .memo
            .borrow()
            .hits
            .iter()
            .any(|hit| hit.target == Target::Key(ActionKey::CopySaid))
    }));

    // `Enter` walks the next unlit feature (the lead: `uploading-a-video`).
    cx.simulate_keystrokes("enter");
    wait_for(&window, cx, "Enter starts walking the lead feature", |w| {
        w.parts.walked_feature_key().as_deref() == Some("uploading-a-video")
    });

    // Step through to the last stop using only the keyboard.
    for _ in 0..12 {
        if window.read_with(cx, |w, _| w.parts.at_feature_last_stop()) {
            break;
        }
        cx.simulate_keystrokes("right");
        step(cx);
    }
    assert!(window.read_with(cx, |w, _| w.parts.at_feature_last_stop()));

    // Verify the last stop renders the inline prompt and `Keep` button.
    let frame_ops = window.read_with(cx, |w, _| {
        let root = &w.project.as_ref().unwrap().root;
        crate::canvas::parts_explain::tests_frame_for_window(&w.parts, root).ops
    });
    assert!(frame_ops.iter().any(|op| matches!(
        op,
        DrawOp::Text { text, what: Thing::WalkExplain, .. } if text == WALK_EXPLAIN_PROMPT
    )));
    button_place(&window, cx, ActionKey::KeepSaid);

    // Too few words: refused inline (`BadSentence`), stays open, nothing saved.
    let _ = heard.take_requests();
    simulate_phrase(cx, "too few");
    cx.simulate_keystrokes("enter");
    step(cx);
    assert!(window.read_with(cx, |w, _| w.parts.at_feature_last_stop()));
    let refused = window.read_with(cx, |w, _| w.parts.walk_explain.refused.clone());
    assert!(
        refused
            .as_deref()
            .is_some_and(|msg| msg.contains("2 words") && msg.contains("4")),
        "expected BadSentence refusal, got {refused:?}"
    );
    assert!(heard.take().contains(&Moment::Error));
    assert!(und_core::catchup::Understood::load(&project.root)
        .unwrap()
        .explanations
        .is_empty());

    // Backspace the too-short text, type a valid sentence, and press `Enter`.
    for _ in 0.."too few".len() {
        cx.simulate_keystrokes("backspace");
    }
    let sentence = "you pick a video to upload";
    simulate_phrase(cx, sentence);
    let _ = heard.take_requests();
    cx.simulate_keystrokes("enter");
    wait_for(
        &window,
        cx,
        "feature lights up and returns to board C2",
        |w| w.parts.shows_lights() && w.parts.has_lit(),
    );

    // `understood.json` holds the sentence, and the feature is lit.
    let saved = und_core::catchup::Understood::load(&project.root).unwrap();
    assert_eq!(
        saved
            .explanations
            .get("uploading-a-video")
            .map(|e| e.sentence.as_str()),
        Some(sentence)
    );
    assert!(window.read_with(cx, |w, _| {
        let lights = w.parts.lights.as_ref().unwrap();
        lights
            .lights
            .lit_features
            .contains(&"uploading-a-video".to_string())
            && !lights.view.lit.is_empty()
    }));

    // `sound::lights_come_on` scheduled `Moment::LightUp`.
    let requests = heard.take_requests();
    assert!(
        requests.iter().any(|req| matches!(
            req,
            Request::Later(due) if due.iter().any(|d| d.moment == Moment::LightUp)
        )),
        "expected LightUp sound from lights_come_on, got {requests:?}"
    );

    // `C` copies the plain paragraph text to the app's clipboard.
    let expected_paragraph = window
        .read_with(cx, |w, _| w.parts.lights_said_text())
        .expect("paragraph text exists once a feature is lit");
    assert!(expected_paragraph.contains(sentence));
    cx.simulate_keystrokes("c");
    step(cx);
    let copied = cx
        .update(|_, cx| cx.read_from_clipboard())
        .and_then(|item| item.text());
    assert_eq!(copied.as_deref(), Some(expected_paragraph.as_str()));

    // `L` returns to B3. On a web app with no screenshot yet, the changing 4th
    // button is `ActionKey::AddScreen` (`S`); once a screenshot exists it flips
    // to `ActionKey::Lights` (`L`, "Show what I understand"). Both keys always work.
    cx.simulate_keystrokes("l");
    wait_for(&window, cx, "L returns to B3", |w| !w.parts.shows_lights());
    button_place(&window, cx, ActionKey::AddScreen);
    let png = sample_png_bytes([140, 192, 250]);
    window.update(cx, |w, cx| {
        assert!(w.begin_add_screenshot_bytes(png, cx));
    });
    cx.simulate_keystrokes("enter");
    wait_for(&window, cx, "screenshot saved", |w| {
        let root = &w.project.as_ref().unwrap().root;
        w.parts.picture(root).is_some_and(|p| p.screens.len() == 1)
    });
    button_place(&window, cx, ActionKey::Lights);

    // `L` re-opens lights-on and `Esc` returns to B3.
    cx.simulate_keystrokes("l");
    wait_for(&window, cx, "L opens C2 again", |w| w.parts.shows_lights());
    cx.simulate_keystrokes("escape");
    wait_for(&window, cx, "Esc leaves C2", |w| !w.parts.shows_lights());
}

/// Board C2 (#282): clickable glass button path — clicking `LightUp`, `Next`,
/// `Keep`, `CopySaid`, `HideLights`, and B3's `"Show what I understand"`
/// (`Lights`) performs the exact same flow as the keyboard.
#[gpui::test]
fn lights_on_clickable_buttons_match_keyboard_flow(cx: &mut TestAppContext) {
    use crate::canvas::parts_frame::ActionKey;

    let _config = TestConfigFolder::new();
    let project = explained_webapp_with_ways("c2-clicks");
    let (window, cx) = open_by_feature(&project, true, cx);

    // Enter C2 with `L`, then click `LightUp`.
    cx.simulate_keystrokes("l");
    wait_for(&window, cx, "C2 opens", |w| w.parts.shows_lights());
    let light_up_btn = button_place(&window, cx, ActionKey::LightUp);
    cx.simulate_click(light_up_btn, Modifiers::none());
    wait_for(&window, cx, "click LightUp starts walk", |w| {
        w.parts.walked_feature_key().as_deref() == Some("uploading-a-video")
    });

    // Click `Next` to reach the last stop.
    for _ in 0..12 {
        if window.read_with(cx, |w, _| w.parts.at_feature_last_stop()) {
            break;
        }
        let next_btn = button_place(&window, cx, ActionKey::Next);
        cx.simulate_click(next_btn, Modifiers::none());
        step(cx);
    }
    assert!(window.read_with(cx, |w, _| w.parts.at_feature_last_stop()));

    // Click `Keep` with empty input: refused inline and stays on last stop.
    let keep_btn = button_place(&window, cx, ActionKey::KeepSaid);
    cx.simulate_click(keep_btn, Modifiers::none());
    step(cx);
    assert!(window.read_with(cx, |w, _| {
        w.parts.at_feature_last_stop() && w.parts.walk_explain.refused.is_some()
    }));

    // Type a valid sentence and click `Keep`.
    let sentence = "clicking keep lights up this feature";
    simulate_phrase(cx, sentence);
    step(cx);
    let keep_btn = button_place(&window, cx, ActionKey::KeepSaid);
    cx.simulate_click(keep_btn, Modifiers::none());
    wait_for(&window, cx, "click Keep saves and returns to C2", |w| {
        w.parts.shows_lights() && w.parts.has_lit()
    });

    // Click `CopySaid` and verify clipboard text.
    let expected = window
        .read_with(cx, |w, _| w.parts.lights_said_text())
        .unwrap();
    let copy_btn = button_place(&window, cx, ActionKey::CopySaid);
    cx.simulate_click(copy_btn, Modifiers::none());
    step(cx);
    let copied = cx
        .update(|_, cx| cx.read_from_clipboard())
        .and_then(|item| item.text());
    assert_eq!(copied.as_deref(), Some(expected.as_str()));

    // Click `HideLights` to return to B3. Once a screenshot exists on this web
    // app, B3's changing 4th button flips from `AddScreen` to `Lights`
    // ("Show what I understand"), and clicking it returns to C2.
    let hide_btn = button_place(&window, cx, ActionKey::HideLights);
    cx.simulate_click(hide_btn, Modifiers::none());
    wait_for(&window, cx, "click HideLights returns to B3", |w| {
        !w.parts.shows_lights()
    });
    button_place(&window, cx, ActionKey::AddScreen);
    let png = sample_png_bytes([166, 180, 220]);
    window.update(cx, |w, cx| {
        assert!(w.begin_add_screenshot_bytes(png, cx));
    });
    let keep_screen_btn = button_place(&window, cx, ActionKey::KeepScreen);
    cx.simulate_click(keep_screen_btn, Modifiers::none());
    wait_for(&window, cx, "screenshot saved", |w| {
        let root = &w.project.as_ref().unwrap().root;
        w.parts.picture(root).is_some_and(|p| p.screens.len() == 1)
    });
    let lights_btn = button_place(&window, cx, ActionKey::Lights);
    cx.simulate_click(lights_btn, Modifiers::none());
    wait_for(&window, cx, "click Lights returns to C2", |w| {
        w.parts.shows_lights()
    });
}

/// Board C2 (#282): mutating a lit feature's function and rescanning dims that
/// function with its `"changed since you understood it"` note (and `GoDim`
/// sound), and neither `features_task` nor `update_task` ever contains the
/// person's written sentence.
#[gpui::test]
fn lights_on_dims_after_code_change_and_keeps_sentence_out_of_agent_tasks(cx: &mut TestAppContext) {
    use crate::canvas::parts_frame::{DrawOp, NoteKind, Thing};
    use crate::sound::{Heard, Moment, Request};

    let _config = TestConfigFolder::new();
    let heard = Heard::new();
    let project = explained_webapp_with_ways("c2-dim-privacy");
    let (window, cx) = open_by_feature(&project, true, cx);

    // Light up `uploading-a-video` with a unique sentinel sentence.
    cx.simulate_keystrokes("l");
    wait_for(&window, cx, "C2 opens", |w| w.parts.shows_lights());
    cx.simulate_keystrokes("enter");
    wait_for(&window, cx, "walk starts", |w| {
        w.parts.walked_feature_key().as_deref() == Some("uploading-a-video")
    });
    for _ in 0..12 {
        if window.read_with(cx, |w, _| w.parts.at_feature_last_stop()) {
            break;
        }
        cx.simulate_keystrokes("right");
        step(cx);
    }
    let sentinel = "private zebra explanation for uploading video";
    simulate_phrase(cx, sentinel);
    cx.simulate_keystrokes("enter");
    wait_for(&window, cx, "feature is lit", |w| {
        w.parts.shows_lights() && w.parts.has_lit()
    });
    assert!(window.read_with(cx, |w, _| w
        .parts
        .lights
        .as_ref()
        .unwrap()
        .view
        .dim
        .is_empty()));

    // Check `features_task` never contains the person's sentence.
    let db = und_core::store::Store::default_path(&project.root);
    {
        let store = und_core::store::Store::open(&db).unwrap();
        let index = window.read_with(cx, |w, _| Arc::clone(&w.project.as_ref().unwrap().index));
        let requests = und_core::requests::requests_in_store(&index, &store).unwrap();
        let task = und_core::explain::features_task(&index, &requests, &store).unwrap();
        assert!(!task.text.contains("zebra"));
        assert!(!task.text.contains(sentinel));
    }

    // Mutate `start` inside `src/main.tsx` (used by `uploading-a-video`) and rescan.
    let _ = heard.take_requests();
    let mutated = "import { createScan, uploadVideo } from \"./api\";\n\n\
                   export async function start(video: Blob) {\n  \
                     const id = await createScan();\n  \
                     console.log(id);\n  \
                     await uploadVideo(id, video);\n\
                   }\n";
    save_and_read_again(&project, "src/main.tsx", mutated, &window, cx);

    // Check `update_task` never contains the person's sentence either.
    {
        let store = und_core::store::Store::open(&db).unwrap();
        let index = window.read_with(cx, |w, _| Arc::clone(&w.project.as_ref().unwrap().index));
        let task =
            und_core::explain::update_task(&index, &store, &project.root, "uploading-a-video")
                .unwrap();
        assert!(!task.text.contains("zebra"));
        assert!(!task.text.contains(sentinel));
    }

    // Board C2 stays active and `start` is now dim with its note and `GoDim` sound.
    assert!(window.read_with(cx, |w, _| w.parts.shows_lights()));
    let dims = window.read_with(cx, |w, _| w.parts.lights.as_ref().unwrap().view.dim.clone());
    assert!(
        dims.iter()
            .any(|d| d.words == "changed since you understood it"
                && d.place.starts_with("line ")
                && d.place.ends_with(" of src/main.tsx")),
        "expected dim entry for mutated start(), got {dims:?}"
    );
    let requests = heard.take_requests();
    assert!(
        requests.iter().any(|req| matches!(
            req,
            Request::Later(due) if due.iter().any(|d| d.moment == Moment::GoDim)
        )),
        "expected GoDim sound after rescan, got {requests:?}"
    );

    // The frame built from the window's live state draws both the gold dim ring
    // and the dimmed note.
    let frame_ops = window.read_with(cx, |w, _| {
        let root = &w.project.as_ref().unwrap().root;
        crate::canvas::parts_explain::tests_frame_for_window(&w.parts, root).ops
    });
    assert!(frame_ops
        .iter()
        .any(|op| matches!(op.what(), Thing::Dimmed(_))));
    let note_text: String = frame_ops
        .iter()
        .filter_map(|op| match op {
            DrawOp::Text {
                text,
                what: Thing::Note(NoteKind::Dimmed(0)),
                ..
            } => Some(text.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join(" ");
    assert!(
        note_text.contains("changed since you understood it"),
        "expected dimmed note text, got {note_text:?}"
    );
}

/// Synthesizes valid PNG bytes for headless screenshot tests (#285).
fn sample_png_bytes(accent: [u8; 3]) -> Vec<u8> {
    let (w, h) = (96u32, 64u32);
    let mut rgba = vec![0u8; (w * h * 4) as usize];
    for y in 0..h {
        for x in 0..w {
            let color = if y < 12 {
                [28, 31, 40, 255]
            } else if y > 40 && x > 56 && x < 86 && y < 56 {
                [accent[0], accent[1], accent[2], 255]
            } else {
                [230, 234, 240, 255]
            };
            let i = ((y * w + x) * 4) as usize;
            rgba[i..i + 4].copy_from_slice(&color);
        }
    }
    crate::canvas::screens::ScreenImage::from_rgba(w, h, rgba)
        .expect("synthesized PNG decodes")
        .png_bytes()
        .to_vec()
}

/// Window coordinates of a `Target` hit from the last painted picture.
fn target_place(
    window: &Entity<ShellWindow>,
    cx: &mut VisualTestContext,
    target: crate::canvas::parts_frame::Target,
) -> gpui::Point<gpui::Pixels> {
    wait_for(window, cx, "target hit is drawn", |w| {
        w.parts
            .memo
            .borrow()
            .hits
            .iter()
            .any(|hit| hit.target == target)
    });
    window.read_with(cx, |w, _| {
        let memo = w.parts.memo.borrow();
        let origin = memo.origin.expect("the picture was painted");
        let hit = memo
            .hits
            .iter()
            .find(|hit| hit.target == target)
            .unwrap_or_else(|| panic!("target {target:?} not in hits"));
        gpui::point(
            gpui::px(origin.x + hit.area.origin.x + hit.area.size.width / 2.0),
            gpui::px(origin.y + hit.area.origin.y + hit.area.size.height / 2.0),
        )
    })
}

/// Finds a clickable screen point inside a block on the painted picture.
fn block_point(
    window: &Entity<ShellWindow>,
    cx: &mut VisualTestContext,
    block: und_core::layout_parts::BlockRef,
) -> gpui::Point<gpui::Pixels> {
    use crate::canvas::parts_frame::Target;
    let found = window.read_with(cx, |w, _| {
        let memo = w.parts.memo.borrow();
        let origin = memo.origin?;
        let (width, height) = memo.room?;
        for y in (0..height as i32).step_by(6) {
            for x in (0..width as i32).step_by(6) {
                let pt = gpui::point(gpui::px(origin.x + x as f32), gpui::px(origin.y + y as f32));
                if w.parts.target_at(pt) == Some(Target::Block(block)) {
                    return Some(pt);
                }
            }
        }
        None
    });
    found.unwrap_or_else(|| panic!("block {block:?} not clickable on canvas"))
}

/// Board B7 (#285): chosen file path (injected without opening an OS dialog) ->
/// suggested block highlighted -> arrows and block click move the suggestion ->
/// Enter keeps and stores the screenshot (`Source::Person`), renders it on the
/// picture, and updates B3's changing 4th button. Also verifies exact-picture
/// suggestion (`words.start`).
#[gpui::test]
fn add_screenshot_choose_path_arrows_click_keep_and_exact_suggestion(cx: &mut TestAppContext) {
    use crate::canvas::parts_frame::{ActionKey, DrawOp, Target, Thing};

    let _config = TestConfigFolder::new();
    let project = explained_webapp_with_ways("b7-choose");
    let (window, cx) = open_by_feature(&project, true, cx);

    let img_path = project.root.join("chosen.png");
    std::fs::write(&img_path, sample_png_bytes([140, 192, 250])).unwrap();

    // B3 starts with "Add a screenshot" (`S`) as its changing 4th button.
    let add_btn = button_place(&window, cx, ActionKey::AddScreen);
    window.update(cx, |w, _| {
        w.next_screenshot_path = Some(img_path.clone());
    });
    cx.simulate_click(add_btn, Modifiers::none());
    wait_for(&window, cx, "point-at-code mode starts", |w| {
        w.parts.pending_screen.is_some()
    });

    // Suggested block is the first web-app stop of the lead feature (`start`).
    let first_fn = window.read_with(cx, |w, _| {
        w.parts
            .pending_screen
            .as_ref()
            .unwrap()
            .current()
            .unwrap()
            .function_name
            .clone()
    });
    assert_eq!(first_fn, "start");
    button_place(&window, cx, ActionKey::KeepScreen);
    button_place(&window, cx, ActionKey::CancelScreen);

    // Arrow keys move the suggestion away and back.
    cx.simulate_keystrokes("right");
    step(cx);
    let second_fn = window.read_with(cx, |w, _| {
        w.parts
            .pending_screen
            .as_ref()
            .unwrap()
            .current()
            .unwrap()
            .function_name
            .clone()
    });
    assert_ne!(
        second_fn, first_fn,
        "right arrow must move to another block"
    );
    cx.simulate_keystrokes("left");
    step(cx);
    let back_fn = window.read_with(cx, |w, _| {
        w.parts
            .pending_screen
            .as_ref()
            .unwrap()
            .current()
            .unwrap()
            .function_name
            .clone()
    });
    assert_eq!(back_fn, first_fn, "left arrow returns to first suggestion");

    // Clicking another candidate block moves the suggestion directly to it.
    let target_cand = window.read_with(cx, |w, _| {
        let pending = w.parts.pending_screen.as_ref().unwrap();
        pending
            .candidates
            .iter()
            .find(|c| c.function_name != "start")
            .cloned()
            .expect("second candidate block")
    });
    let pt = block_point(&window, cx, target_cand.block);
    cx.simulate_click(pt, Modifiers::none());
    step(cx);
    let clicked_fn = window.read_with(cx, |w, _| {
        w.parts
            .pending_screen
            .as_ref()
            .unwrap()
            .current()
            .unwrap()
            .function_id
            .clone()
    });
    assert_eq!(clicked_fn, target_cand.function_id);

    // Pressing Enter stores the screenshot via #275 and renders it on the picture.
    cx.simulate_keystrokes("enter");
    wait_for(&window, cx, "screenshot stored and rendered", |w| {
        let root = &w.project.as_ref().unwrap().root;
        w.parts.pending_screen.is_none()
            && w.parts.picture(root).is_some_and(|p| p.screens.len() == 1)
    });
    let shelf = crate::canvas::screens::app_shelf().expect("test shelf");
    let store =
        und_core::store::Store::open(&und_core::store::Store::default_path(&project.root)).unwrap();
    let stored = und_core::screens::list(&store, &shelf).unwrap();
    assert_eq!(stored.len(), 1);
    assert_eq!(stored[0].function, target_cand.function_id);
    assert_eq!(stored[0].source, und_core::screens::Source::Person);

    let screen_id = stored[0].id;
    let frame_ops = window.read_with(cx, |w, _| {
        let root = &w.project.as_ref().unwrap().root;
        crate::canvas::parts_explain::tests_frame_for_window(&w.parts, root).ops
    });
    assert!(frame_ops.iter().any(|op| matches!(
        op,
        DrawOp::Image {
            what: Thing::Screen(id),
            ..
        } if *id == screen_id
    )));
    // "Add visual" stays discoverable on non-foreign projects even after adding a visual.
    step(cx);
    assert!(window.read_with(cx, |w, _| {
        w.parts
            .memo
            .borrow()
            .hits
            .iter()
            .any(|h| h.target == Target::Key(ActionKey::AddScreen))
    }));

    // Switch to the exact picture (`E`), press `S` with an injected path ->
    // suggests the exact picture's starting block (`start`).
    cx.simulate_keystrokes("e");
    wait_for(&window, cx, "exact picture shows", |w| {
        !w.parts.shows_by_feature()
    });
    window.update(cx, |w, _| {
        w.next_screenshot_path = Some(img_path.clone());
    });
    cx.simulate_keystrokes("s");
    wait_for(&window, cx, "S opens point-at-code on exact picture", |w| {
        w.parts.pending_screen.is_some()
    });
    let exact_fn = window.read_with(cx, |w, _| {
        w.parts
            .pending_screen
            .as_ref()
            .unwrap()
            .current()
            .unwrap()
            .function_name
            .clone()
    });
    assert_eq!(exact_fn, "start");
    cx.simulate_keystrokes("escape");
    wait_for(&window, cx, "Esc cancels exact pending", |w| {
        w.parts.pending_screen.is_none()
    });
}

/// Board B7 (#285): Cmd/Ctrl-V pastes clipboard image bytes into point-at-code
/// mode, and clicking the glass `Keep` button stores and renders it.
#[gpui::test]
fn add_screenshot_paste_image_bytes_and_keep(cx: &mut TestAppContext) {
    use crate::canvas::parts_frame::{ActionKey, DrawOp, Thing};

    let _config = TestConfigFolder::new();
    let project = explained_webapp_with_ways("b7-paste");
    let (window, cx) = open_by_feature(&project, true, cx);

    let png = sample_png_bytes([125, 207, 232]);
    let img = gpui::Image::from_bytes(gpui::ImageFormat::Png, png);
    cx.update(|_, cx| {
        cx.write_to_clipboard(gpui::ClipboardItem::new_image(&img));
    });
    cx.simulate_keystrokes("secondary-v");
    wait_for(&window, cx, "paste enters point-at-code mode", |w| {
        w.parts.pending_screen.is_some()
    });

    let keep_btn = button_place(&window, cx, ActionKey::KeepScreen);
    cx.simulate_click(keep_btn, Modifiers::none());
    wait_for(&window, cx, "pasted screenshot kept and rendered", |w| {
        let root = &w.project.as_ref().unwrap().root;
        w.parts.pending_screen.is_none()
            && w.parts.picture(root).is_some_and(|p| p.screens.len() == 1)
    });

    let shelf = crate::canvas::screens::app_shelf().expect("test shelf");
    let store =
        und_core::store::Store::open(&und_core::store::Store::default_path(&project.root)).unwrap();
    let stored = und_core::screens::list(&store, &shelf).unwrap();
    assert_eq!(stored.len(), 1);
    assert_eq!(stored[0].source, und_core::screens::Source::Person);

    let frame_ops = window.read_with(cx, |w, _| {
        let root = &w.project.as_ref().unwrap().root;
        crate::canvas::parts_explain::tests_frame_for_window(&w.parts, root).ops
    });
    assert!(frame_ops.iter().any(|op| matches!(
        op,
        DrawOp::Image {
            what: Thing::Screen(_),
            ..
        }
    )));
}

/// Board B7 (#285): dropping an image file onto an open project enters
/// point-at-code mode and stores the screenshot on Keep, while dropping a
/// folder still scans that folder instead.
#[gpui::test]
fn add_screenshot_drop_image_stores_while_drop_folder_scans(cx: &mut TestAppContext) {
    let _config = TestConfigFolder::new();
    let project = explained_webapp_with_ways("b7-drop");
    let other = SampleProject::web_app_and_server("b7-drop-other");
    let (window, cx) = open_by_feature(&project, true, cx);

    let dropped_png = project.root.join("dropped.png");
    std::fs::write(&dropped_png, sample_png_bytes([92, 196, 138])).unwrap();

    window.update(cx, |w, cx| {
        w.handle_dropped_path(dropped_png.clone(), cx);
    });
    wait_for(&window, cx, "dropped image enters point-at-code", |w| {
        w.parts.pending_screen.is_some() && w.scanning.is_none()
    });
    cx.simulate_keystrokes("enter");
    wait_for(&window, cx, "dropped image stored", |w| {
        let root = &w.project.as_ref().unwrap().root;
        w.parts.pending_screen.is_none()
            && w.parts.picture(root).is_some_and(|p| p.screens.len() == 1)
    });

    // Dropping a folder still opens and scans that project folder.
    let other_root = other.root.canonicalize().unwrap_or(other.root.clone());
    window.update(cx, |w, cx| {
        w.handle_dropped_path(other.root.clone(), cx);
    });
    wait_for(&window, cx, "dropped folder opens new project", |w| {
        w.project.as_ref().is_some_and(|p| p.root == other_root) && w.parts.pending_screen.is_none()
    });
}

/// Board B7 (#285): Esc and clicking `Cancel` discard the pending screenshot
/// without storing anything in the database or on the shelf.
#[gpui::test]
fn add_screenshot_escape_and_cancel_store_nothing(cx: &mut TestAppContext) {
    use crate::canvas::parts_frame::ActionKey;

    let _config = TestConfigFolder::new();
    let project = explained_webapp_with_ways("b7-cancel");
    let (window, cx) = open_by_feature(&project, true, cx);

    let img_path = project.root.join("discard.png");
    std::fs::write(&img_path, sample_png_bytes([217, 186, 146])).unwrap();

    // Esc discards without writing.
    window.update(cx, |w, cx| {
        assert!(w.begin_add_screenshot_path(img_path.clone(), cx));
    });
    wait_for(&window, cx, "pending active", |w| {
        w.parts.pending_screen.is_some()
    });
    cx.simulate_keystrokes("escape");
    wait_for(&window, cx, "Esc cancels pending", |w| {
        w.parts.pending_screen.is_none()
    });

    // Clicking glass `Cancel` discards without writing.
    let bytes = sample_png_bytes([217, 186, 146]);
    window.update(cx, |w, cx| {
        assert!(w.begin_add_screenshot_bytes(bytes, cx));
    });
    let cancel_btn = button_place(&window, cx, ActionKey::CancelScreen);
    cx.simulate_click(cancel_btn, Modifiers::none());
    wait_for(&window, cx, "Cancel discards pending", |w| {
        w.parts.pending_screen.is_none()
    });

    let shelf = crate::canvas::screens::app_shelf().expect("test shelf");
    let store =
        und_core::store::Store::open(&und_core::store::Store::default_path(&project.root)).unwrap();
    assert!(und_core::screens::list(&store, &shelf).unwrap().is_empty());
    assert!(window.read_with(cx, |w, _| {
        let root = &w.project.as_ref().unwrap().root;
        w.parts.picture(root).is_some_and(|p| p.screens.is_empty())
    }));
}

/// Board B7 (#285): refused images (corrupt bytes, SVG file) show #275's
/// `NotAdded.sentence` in warning color next to the row without storing, and
/// foreign maps refuse cleanly and hide the add-screenshot button.
#[gpui::test]
fn add_screenshot_refused_images_and_foreign_map_show_warning(cx: &mut TestAppContext) {
    use crate::canvas::parts_frame::{ActionKey, DrawOp, PartsColors, Target, Thing};

    let _config = TestConfigFolder::new();
    let project = explained_webapp_with_ways("b7-refused");
    let (window, cx) = open_by_feature(&project, true, cx);

    // 1. Corrupt PNG bytes -> Keep refuses with NotAdded.sentence in warning color.
    window.update(cx, |w, cx| {
        assert!(w.begin_add_screenshot_bytes(b"\x89PNG\r\n\x1a\nnot-valid-png".to_vec(), cx));
    });
    cx.simulate_keystrokes("enter");
    wait_for(&window, cx, "corrupt image shows warning", |w| {
        w.parts.pending_screen.is_none() && w.parts.screen_warning.is_some()
    });
    let warning_msg = window.read_with(cx, |w, _| w.parts.screen_warning.clone().unwrap());
    assert!(
        warning_msg.contains("could not read the image"),
        "expected NotAdded sentence, got {warning_msg:?}"
    );
    let colors = PartsColors::of(&ThemeTokens::static_noir());
    let frame_ops = window.read_with(cx, |w, _| {
        let root = &w.project.as_ref().unwrap().root;
        crate::canvas::parts_explain::tests_frame_for_window(&w.parts, root).ops
    });
    let warn_texts: Vec<_> = frame_ops
        .iter()
        .filter_map(|op| match op {
            DrawOp::Text {
                text,
                color,
                what: Thing::ScreenWarning,
                ..
            } => Some((text.as_str(), *color)),
            _ => None,
        })
        .collect();
    assert!(!warn_texts.is_empty());
    for (_, color) in &warn_texts {
        assert_eq!(gpui::Hsla { a: 1.0, ..*color }, colors.warning);
    }

    // 2. SVG file -> Keep refuses with NotAdded.sentence without storing.
    let svg_path = project.root.join("diagram.svg");
    std::fs::write(
        &svg_path,
        "<svg xmlns=\"http://www.w3.org/2000/svg\"></svg>",
    )
    .unwrap();
    window.update(cx, |w, cx| {
        assert!(w.begin_add_screenshot_path(svg_path.clone(), cx));
    });
    cx.simulate_keystrokes("enter");
    wait_for(&window, cx, "SVG file shows warning", |w| {
        w.parts.pending_screen.is_none()
            && w.parts
                .screen_warning
                .as_deref()
                .is_some_and(|s| s.contains("not a PNG, JPEG or WebP"))
    });

    let shelf = crate::canvas::screens::app_shelf().expect("test shelf");
    let store =
        und_core::store::Store::open(&und_core::store::Store::default_path(&project.root)).unwrap();
    assert!(und_core::screens::list(&store, &shelf).unwrap().is_empty());

    // 3. Foreign map hides the AddScreen button and refuses cleanly.
    window.update(cx, |w, cx| {
        w.parts.screen_warning = None;
        let root = w.project.as_ref().unwrap().root.clone();
        if let Some(proj) = w.project.as_mut() {
            proj.foreign = true;
        }
        if let Some(pic) = w.parts.picture(&root) {
            let mut foreign_pic = (*pic).clone();
            foreign_pic.foreign = true;
            w.parts.features_changed(&root, Some(foreign_pic), false);
        }
        cx.notify();
    });
    step(cx);
    assert!(window.read_with(cx, |w, _| {
        !w.parts
            .memo
            .borrow()
            .hits
            .iter()
            .any(|h| h.target == Target::Key(ActionKey::AddScreen))
    }));
    cx.simulate_keystrokes("s");
    step(cx);
    assert!(window.read_with(cx, |w, _| {
        w.parts.pending_screen.is_none() && w.parts.screen_warning.is_some()
    }));
}

/// Board B7 (#285): selecting an existing screenshot (by click or keyboard) and
/// clicking glass `Remove` or pressing `Delete` removes it from store & picture.
#[gpui::test]
fn select_screenshot_and_remove_by_button_and_delete_key(cx: &mut TestAppContext) {
    use crate::canvas::parts_frame::{ActionKey, Target};

    let _config = TestConfigFolder::new();
    let project = explained_webapp_with_ways("b7-remove");
    let (window, cx) = open_by_feature(&project, true, cx);

    // Add two screenshots on two different blocks.
    let png1 = sample_png_bytes([140, 192, 250]);
    window.update(cx, |w, cx| {
        assert!(w.begin_add_screenshot_bytes(png1, cx));
    });
    cx.simulate_keystrokes("enter");
    wait_for(&window, cx, "first screenshot added", |w| {
        let root = &w.project.as_ref().unwrap().root;
        w.parts.picture(root).is_some_and(|p| p.screens.len() == 1)
    });

    let png2 = sample_png_bytes([92, 196, 138]);
    window.update(cx, |w, cx| {
        assert!(w.begin_add_screenshot_bytes(png2, cx));
    });
    cx.simulate_keystrokes("right enter");
    wait_for(&window, cx, "second screenshot added", |w| {
        let root = &w.project.as_ref().unwrap().root;
        w.parts.picture(root).is_some_and(|p| p.screens.len() == 2)
    });

    let (id1, id2) = window.read_with(cx, |w, _| {
        let root = &w.project.as_ref().unwrap().root;
        let pic = w.parts.picture(root).unwrap();
        (pic.screens[0].id, pic.screens[1].id)
    });

    // 1. Click screenshot 1 -> Liquid Glass Lightbox opens with `Remove` button -> click `Remove`.
    let screen1_pt = target_place(&window, cx, Target::Screen(id1));
    cx.simulate_click(screen1_pt, Modifiers::none());
    wait_for(&window, cx, "screenshot 1 selected", |w| {
        w.parts.selected_screen_id() == Some(id1)
    });
    cx.update(|w, _| w.refresh());
    step(cx);
    assert!(
        cx.debug_bounds("visual-lightbox-panel").is_some(),
        "clicking a 3D screenshot should mount the Liquid Glass Lightbox"
    );
    let remove_bounds = cx
        .debug_bounds("visual-lightbox-remove")
        .expect("user-added screenshot should expose Remove inside the lightbox");
    cx.simulate_click(remove_bounds.center(), Modifiers::none());
    wait_for(&window, cx, "screenshot 1 removed", |w| {
        let root = &w.project.as_ref().unwrap().root;
        w.parts
            .picture(root)
            .is_some_and(|p| p.screens.len() == 1 && p.screens[0].id == id2)
    });

    // 2. Select screenshot 2 with keyboard alone (`right`) and press `Delete`.
    cx.simulate_keystrokes("right");
    wait_for(&window, cx, "screenshot 2 selected by keyboard", |w| {
        w.parts.selected_screen_id() == Some(id2)
    });
    cx.simulate_keystrokes("delete");
    wait_for(&window, cx, "screenshot 2 removed by Delete key", |w| {
        let root = &w.project.as_ref().unwrap().root;
        w.parts.picture(root).is_some_and(|p| p.screens.is_empty())
    });

    let shelf = crate::canvas::screens::app_shelf().expect("test shelf");
    let store =
        und_core::store::Store::open(&und_core::store::Store::default_path(&project.root)).unwrap();
    assert!(und_core::screens::list(&store, &shelf).unwrap().is_empty());
    // With 0 screenshots again, B3's changing 4th button returns to "Add a screenshot".
    button_place(&window, cx, ActionKey::AddScreen);
}

/// Board B7 (#286): project with `docs/screenshot.png`, a README image, and an
/// ignored `node_modules/pkg/screen.png` decoy shows `"found in your project"`
/// on `S` (never opening the OS file chooser), lists only the first two, and
/// selecting via click or keyboard enters `#285`'s point-at-code step and saves
/// with `Source::Project`.
#[gpui::test]
fn project_screenshot_candidates_click_and_keyboard_save_with_project_source(
    cx: &mut TestAppContext,
) {
    use crate::canvas::parts_frame::{ActionKey, DrawOp, Target, Thing};

    let _config = TestConfigFolder::new();
    let project = explained_webapp_with_ways("b7-cands-select");
    std::fs::create_dir_all(project.root.join("docs")).unwrap();
    std::fs::create_dir_all(project.root.join("assets")).unwrap();
    std::fs::create_dir_all(project.root.join("node_modules/pkg")).unwrap();
    std::fs::write(
        project.root.join("docs/screenshot.png"),
        sample_png_bytes([140, 192, 250]),
    )
    .unwrap();
    std::fs::write(
        project.root.join("assets/preview.png"),
        sample_png_bytes([92, 196, 138]),
    )
    .unwrap();
    std::fs::write(
        project.root.join("node_modules/pkg/screen.png"),
        sample_png_bytes([226, 112, 92]),
    )
    .unwrap();
    std::fs::write(
        project.root.join("README.md"),
        "# Sample\n\n![App preview](assets/preview.png)\n",
    )
    .unwrap();

    let (window, cx) = open_by_feature(&project, true, cx);

    // Clicking "Add a screenshot" opens "found in your project" without opening OS chooser.
    let add_btn = button_place(&window, cx, ActionKey::AddScreen);
    cx.simulate_click(add_btn, Modifiers::none());
    wait_for(&window, cx, "candidate picker opens", |w| {
        w.parts.candidate_picker.is_some()
    });
    assert_eq!(
        window.read_with(cx, |w, _| w.screenshot_file_chooser_opened),
        0,
        "OS file chooser must not open when project candidates exist"
    );

    let listed: Vec<String> = window.read_with(cx, |w, _| {
        w.parts
            .candidate_picker
            .as_ref()
            .unwrap()
            .candidates
            .iter()
            .map(|c| c.display.clone())
            .collect()
    });
    assert_eq!(listed, vec!["assets/preview.png", "docs/screenshot.png"]);

    // Frame headline says "found in your project" and "Choose another file" button is present.
    let frame_ops = window.read_with(cx, |w, _| {
        let root = &w.project.as_ref().unwrap().root;
        crate::canvas::parts_explain::tests_frame_for_window(&w.parts, root).ops
    });
    let headline: String = frame_ops
        .iter()
        .filter_map(|op| match op {
            DrawOp::Text {
                text,
                what: Thing::TopLine,
                ..
            } => Some(text.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join(" ");
    assert_eq!(headline, crate::canvas::screens::CANDIDATES_HEADLINE);
    button_place(&window, cx, ActionKey::ChooseScreenFile);
    button_place(&window, cx, ActionKey::PickScreenCandidate);
    button_place(&window, cx, ActionKey::CancelScreen);

    // 1. Select first candidate via click -> enters #285's point-at-code step -> Keep saves Source::Project.
    let cand0_pt = target_place(&window, cx, Target::ScreenCandidate(0));
    cx.simulate_click(cand0_pt, Modifiers::none());
    wait_for(&window, cx, "click candidate enters point-at-code", |w| {
        w.parts.candidate_picker.is_none() && w.parts.pending_screen.is_some()
    });
    cx.simulate_keystrokes("enter");
    wait_for(&window, cx, "first project candidate saved", |w| {
        let root = &w.project.as_ref().unwrap().root;
        w.parts.pending_screen.is_none()
            && w.parts.picture(root).is_some_and(|p| p.screens.len() == 1)
    });

    // 2. Press S again -> select second candidate via keyboard (down + enter) -> save on next block.
    cx.simulate_keystrokes("s");
    wait_for(&window, cx, "candidate picker reopens via S", |w| {
        w.parts.candidate_picker.is_some()
    });
    assert_eq!(
        window.read_with(cx, |w, _| w.screenshot_file_chooser_opened),
        0
    );
    cx.simulate_keystrokes("down");
    step(cx);
    assert_eq!(
        window.read_with(cx, |w, _| w.parts.candidate_picker.as_ref().unwrap().chosen),
        1
    );
    cx.simulate_keystrokes("enter");
    wait_for(&window, cx, "keyboard Enter enters point-at-code", |w| {
        w.parts.candidate_picker.is_none() && w.parts.pending_screen.is_some()
    });
    cx.simulate_keystrokes("right enter");
    wait_for(&window, cx, "second project candidate saved", |w| {
        let root = &w.project.as_ref().unwrap().root;
        w.parts.pending_screen.is_none()
            && w.parts.picture(root).is_some_and(|p| p.screens.len() == 2)
    });

    let shelf = crate::canvas::screens::app_shelf().expect("test shelf");
    let store =
        und_core::store::Store::open(&und_core::store::Store::default_path(&project.root)).unwrap();
    let stored = und_core::screens::list(&store, &shelf).unwrap();
    assert_eq!(stored.len(), 2);
    assert!(
        stored
            .iter()
            .all(|s| s.source == und_core::screens::Source::Project),
        "candidates picked from project must save with Source::Project, got {stored:?}"
    );
}

/// Board B7 (#286): a fake-bytes `.png` candidate in the project is listed by
/// name without opening/decoding it, enters point-at-code cleanly, and is
/// refused with `NotAdded.sentence` in warning color only when confirmed.
#[gpui::test]
fn project_screenshot_fake_bytes_candidate_refused_only_on_confirm(cx: &mut TestAppContext) {
    let _config = TestConfigFolder::new();
    let project = explained_webapp_with_ways("b7-cands-fake");
    std::fs::create_dir_all(project.root.join("docs")).unwrap();
    std::fs::write(
        project.root.join("docs/fake-screenshot.png"),
        b"not a real png image at all",
    )
    .unwrap();

    let (window, cx) = open_by_feature(&project, true, cx);

    cx.simulate_keystrokes("s");
    wait_for(&window, cx, "fake-bytes candidate listed", |w| {
        w.parts.candidate_picker.is_some()
    });
    let listed: Vec<String> = window.read_with(cx, |w, _| {
        w.parts
            .candidate_picker
            .as_ref()
            .unwrap()
            .candidates
            .iter()
            .map(|c| c.display.clone())
            .collect()
    });
    assert_eq!(listed, vec!["docs/fake-screenshot.png"]);
    assert!(window.read_with(cx, |w, _| w.parts.screen_warning.is_none()));

    // Selecting it enters point-at-code without opening or refusing yet.
    cx.simulate_keystrokes("enter");
    wait_for(&window, cx, "enters point-at-code without decoding", |w| {
        w.parts.candidate_picker.is_none() && w.parts.pending_screen.is_some()
    });
    assert!(window.read_with(cx, |w, _| w.parts.screen_warning.is_none()));

    // Confirming via Enter decodes through #275 and shows NotAdded.sentence warning.
    cx.simulate_keystrokes("enter");
    wait_for(&window, cx, "refused only on confirm", |w| {
        w.parts.pending_screen.is_none() && w.parts.screen_warning.is_some()
    });
    let warning = window.read_with(cx, |w, _| w.parts.screen_warning.clone().unwrap());
    assert!(
        warning.contains("not a PNG, JPEG or WebP"),
        "expected NotAdded.sentence refusal, got {warning:?}"
    );

    let shelf = crate::canvas::screens::app_shelf().expect("test shelf");
    let store =
        und_core::store::Store::open(&und_core::store::Store::default_path(&project.root)).unwrap();
    assert!(und_core::screens::list(&store, &shelf).unwrap().is_empty());
}

/// Board B7 (#286): Esc / Cancel closes the candidate picker cleanly; clicking
/// `"Choose another file"` opens `#285`'s file chooser (`Source::Person`); and
/// a project with 0 candidates goes straight to `#285`'s file chooser.
#[gpui::test]
fn project_screenshot_choose_another_file_cancel_and_zero_candidates_flow(cx: &mut TestAppContext) {
    use crate::canvas::parts_frame::ActionKey;

    let _config = TestConfigFolder::new();
    let project = explained_webapp_with_ways("b7-cands-fallback");
    std::fs::create_dir_all(project.root.join("docs")).unwrap();
    let candidate_path = project.root.join("docs/screenshot.png");
    std::fs::write(&candidate_path, sample_png_bytes([140, 192, 250])).unwrap();

    // Non-candidate file (not in README, name does not contain "screen").
    let other_path = project.root.join("chosen-photo.png");
    std::fs::write(&other_path, sample_png_bytes([125, 207, 232])).unwrap();

    let (window, cx) = open_by_feature(&project, true, cx);

    // 1. Esc closes picker without opening chooser or adding anything.
    cx.simulate_keystrokes("s");
    wait_for(&window, cx, "picker opens", |w| {
        w.parts.candidate_picker.is_some()
    });
    cx.simulate_keystrokes("escape");
    wait_for(&window, cx, "Esc closes picker", |w| {
        w.parts.candidate_picker.is_none() && w.parts.pending_screen.is_none()
    });
    assert_eq!(
        window.read_with(cx, |w, _| w.screenshot_file_chooser_opened),
        0
    );

    // 2. Clicking glass Cancel closes picker cleanly.
    cx.simulate_keystrokes("s");
    wait_for(&window, cx, "picker opens again", |w| {
        w.parts.candidate_picker.is_some()
    });
    let cancel_btn = button_place(&window, cx, ActionKey::CancelScreen);
    cx.simulate_click(cancel_btn, Modifiers::none());
    wait_for(&window, cx, "Cancel closes picker", |w| {
        w.parts.candidate_picker.is_none() && w.parts.pending_screen.is_none()
    });

    // 3. Clicking glass "Choose another file" invokes #285's file chooser (Source::Person).
    cx.simulate_keystrokes("s");
    wait_for(&window, cx, "picker opens third time", |w| {
        w.parts.candidate_picker.is_some()
    });
    let choose_btn = button_place(&window, cx, ActionKey::ChooseScreenFile);
    window.update(cx, |w, _| {
        w.next_screenshot_path = Some(other_path.clone());
    });
    cx.simulate_click(choose_btn, Modifiers::none());
    wait_for(
        &window,
        cx,
        "Choose another file enters point-at-code",
        |w| w.parts.candidate_picker.is_none() && w.parts.pending_screen.is_some(),
    );
    assert_eq!(
        window.read_with(cx, |w, _| w.screenshot_file_chooser_opened),
        1
    );
    cx.simulate_keystrokes("enter");
    wait_for(&window, cx, "chosen file saved", |w| {
        let root = &w.project.as_ref().unwrap().root;
        w.parts.pending_screen.is_none()
            && w.parts.picture(root).is_some_and(|p| p.screens.len() == 1)
    });

    let shelf = crate::canvas::screens::app_shelf().expect("test shelf");
    let store =
        und_core::store::Store::open(&und_core::store::Store::default_path(&project.root)).unwrap();
    let stored = und_core::screens::list(&store, &shelf).unwrap();
    assert_eq!(stored.len(), 1);
    assert_eq!(stored[0].source, und_core::screens::Source::Person);

    // 4. With 0 candidates in the project, pressing S goes straight to #285's file chooser.
    std::fs::remove_file(&candidate_path).unwrap();
    window.update(cx, |w, _| {
        w.next_screenshot_path = Some(other_path.clone());
    });
    cx.simulate_keystrokes("s");
    wait_for(
        &window,
        cx,
        "0 candidates goes straight to file chooser",
        |w| w.parts.candidate_picker.is_none() && w.parts.pending_screen.is_some(),
    );
    assert_eq!(
        window.read_with(cx, |w, _| w.screenshot_file_chooser_opened),
        2
    );
    cx.simulate_keystrokes("escape");
    wait_for(&window, cx, "Esc cancels pending", |w| {
        w.parts.pending_screen.is_none()
    });
}

/// Issue #427 (Box 2): stopping an explain run after Task A + 1 feature way
/// shows a plain lowercase stopped-early notice and clickable glass `Continue`
/// button on the feature picture, survives reload and project reopen, resumes
/// ONLY the missing features via `Job::continue_ways` (never re-running Task A
/// or already-explained features), handles `Esc` mid-continue cleanly, and
/// clears the notice once all missing ways finish.
#[gpui::test]
fn stopped_run_shows_notice_and_continue_resumes_only_missing_ways(cx: &mut TestAppContext) {
    use crate::canvas::parts_explain::fake::{Step as Does, KEYS};
    use crate::canvas::parts_features::Progress;
    use crate::canvas::parts_frame::{ActionKey, DrawOp, Target, Thing};
    use crate::theme::{AgentChoice, SpendRule};

    let _config = TestConfigFolder::new();
    let project = SampleProject::fixture_webapp("stop-resume-427");
    let folder = project.root.with_extension("agent");
    let log = folder.join("log.txt");
    let gate1 = folder.join("go-past");
    let gate2 = folder.join("go-keep");
    let words = fake_command_words_full(
        &folder,
        &[Does::Log(log.clone()), Does::Answer],
        &[
            (KEYS[0], vec![Does::Log(log.clone()), Does::Answer]),
            (
                KEYS[1],
                vec![
                    Does::WaitFor(gate1.clone()),
                    Does::Log(log.clone()),
                    Does::Answer,
                ],
            ),
            (
                KEYS[2],
                vec![
                    Does::WaitFor(gate2.clone()),
                    Does::Log(log.clone()),
                    Does::Answer,
                ],
            ),
        ],
    );

    let mark_text = |window: &Entity<ShellWindow>, cx: &mut VisualTestContext| -> String {
        window.read_with(cx, |w, _| {
            let root = &w.project.as_ref().unwrap().root;
            let frame = crate::canvas::parts_explain::tests_frame_for_window(&w.parts, root);
            frame
                .ops
                .iter()
                .filter(|op| op.what() == Thing::Mark)
                .filter_map(|op| match op {
                    DrawOp::Text { text, .. } => Some(text.as_str()),
                    _ => None,
                })
                .collect::<Vec<_>>()
                .join(" ")
        })
    };
    let has_continue_button = |window: &Entity<ShellWindow>, cx: &mut VisualTestContext| -> bool {
        window.read_with(cx, |w, _| {
            let root = &w.project.as_ref().unwrap().root;
            let frame = crate::canvas::parts_explain::tests_frame_for_window(&w.parts, root);
            frame
                .ops
                .iter()
                .any(|op| op.what() == Thing::Key(ActionKey::Continue))
        })
    };

    let (window, cx) = open_window(&project, true, cx);
    cx.update(|_, cx| {
        cx.set_global(agent_view::FoundAgents(Some(Vec::new())));
        let store = cx.global_mut::<ThemeStore>();
        store.set_agent(AgentChoice::Command(words.clone()));
        store.set_spend(SpendRule::AskEveryTime);
    });
    step(cx);

    // Way 1 offers the agent; Enter starts the explain run.
    cx.simulate_keystrokes("1");
    wait_for(&window, cx, "explain offer shows", |w| {
        w.ways_in.is_none() && w.parts.explain.is_some()
    });
    cx.simulate_keystrokes("enter");

    // Wait until Task A + KEYS[0] way are stored, while KEYS[1] and KEYS[2] wait.
    wait_long(&window, cx, "first feature way stored", |w| {
        w.parts.shows_by_feature()
            && w.parts
                .mode_now()
                .run
                .is_some_and(|run| run.done.contains(&KEYS[0].to_string()))
    });

    // Esc stops the run cleanly after Task A + 1 feature way.
    cx.simulate_keystrokes("escape");
    wait_long(&window, cx, "stopped explain run lands on B3", |w| {
        w.parts.explain.is_none() && w.parts.shows_by_feature()
    });

    assert_eq!(
        window.read_with(cx, |w, _| w.parts.stopped_missing_ways().to_vec()),
        vec![KEYS[1].to_string(), KEYS[2].to_string()]
    );
    assert_eq!(
        mark_text(&window, cx),
        "stopped early, 1 saved, 2 features left to read"
    );
    assert!(has_continue_button(&window, cx));

    // Reloading the map keeps the stopped-early notice and Continue button.
    window.update(cx, |w, cx| {
        w.map_print.clear();
        w.reload_map(true, cx);
    });
    wait_for(&window, cx, "reload finishes", |w| !w.map_reloading);
    assert_eq!(
        mark_text(&window, cx),
        "stopped early, 1 saved, 2 features left to read"
    );
    assert!(has_continue_button(&window, cx));

    // Reopening the project in a fresh window persists the notice and Continue button.
    let (window2, cx2) = open_by_feature(&project, true, cx);
    cx2.update(|_, cx| {
        cx.set_global(agent_view::FoundAgents(Some(Vec::new())));
        let store = cx.global_mut::<ThemeStore>();
        store.set_agent(AgentChoice::Command(words.clone()));
        store.set_spend(SpendRule::AskEveryTime);
    });
    step(cx2);
    assert_eq!(
        window2.read_with(cx2, |w, _| w.parts.stopped_missing_ways().to_vec()),
        vec![KEYS[1].to_string(), KEYS[2].to_string()]
    );
    assert_eq!(
        mark_text(&window2, cx2),
        "stopped early, 1 saved, 2 features left to read"
    );
    assert!(has_continue_button(&window2, cx2));

    // Clear the log before clicking Continue so we verify ONLY remaining ways run.
    let _ = std::fs::remove_file(&log);
    // Allow KEYS[1] to finish, keep KEYS[2] gated so we can verify Progress::Continuing
    // and mid-continue Esc stop.
    std::fs::write(&gate1, "").unwrap();

    let continue_btn = button_place(&window2, cx2, ActionKey::Continue);
    cx2.simulate_click(continue_btn, Modifiers::none());

    wait_long(
        &window2,
        cx2,
        "continue finishes KEYS[1] while reading KEYS[2]",
        |w| {
            w.parts.mode_now().run.is_some_and(|run| {
                run.is_continue
                    && run.done.contains(&KEYS[1].to_string())
                    && run.reading.as_deref() == Some(KEYS[2])
            })
        },
    );

    // While continuing: Progress::Continuing targets ONLY KEYS[1] & KEYS[2],
    // leaving KEYS[0] untouched, and concurrent start_continue is rejected.
    window2.update(cx2, |w, cx| {
        let mode = w.parts.mode_now();
        let run = mode.run.as_ref().expect("continue run active");
        assert_eq!(
            run.progress(),
            Some(Progress::Continuing {
                missing: &[KEYS[1].to_string(), KEYS[2].to_string()],
                reading: Some(KEYS[2]),
                done: &[KEYS[1].to_string()],
            })
        );
        assert!(
            !w.start_continue(cx),
            "concurrent run guard rejects overlapping continue"
        );
    });

    // Pressing Esc mid-continue keeps KEYS[1]'s newly stored way and still shows
    // the notice for the 1 remaining feature (KEYS[2]).
    cx2.simulate_keystrokes("escape");
    wait_long(&window2, cx2, "mid-continue stop settles on B3", |w| {
        w.parts.explain.is_none() && w.parts.shows_by_feature()
    });
    assert_eq!(
        window2.read_with(cx2, |w, _| w.parts.stopped_missing_ways().to_vec()),
        vec![KEYS[2].to_string()]
    );
    assert_eq!(
        mark_text(&window2, cx2),
        "stopped early, 2 saved, 1 feature left to read"
    );
    assert!(has_continue_button(&window2, cx2));

    // Release gate2 and click Continue to finish the last remaining feature.
    std::fs::write(&gate2, "").unwrap();
    let continue_btn = button_place(&window2, cx2, ActionKey::Continue);
    cx2.simulate_click(continue_btn, Modifiers::none());
    wait_long(
        &window2,
        cx2,
        "continue finishes final way and clears notice",
        |w| {
            w.parts.explain.is_none()
                && w.parts.shows_by_feature()
                && w.parts.stopped_missing_ways().is_empty()
        },
    );

    // Stopped notice and Continue button disappear; quiet just-saved confirmation shows.
    assert_eq!(mark_text(&window2, cx2), "saved in this project");
    assert!(!has_continue_button(&window2, cx2));
    assert!(window2.read_with(cx2, |w, _| {
        !w.parts
            .memo
            .borrow()
            .hits
            .iter()
            .any(|hit| hit.target == Target::Key(ActionKey::Continue))
    }));

    // Fake agent was NEVER asked for Task A or KEYS[0] during Continue — only KEYS[1] and KEYS[2].
    let called = read_log_lines(&log);
    assert_eq!(called, vec![KEYS[1].to_string(), KEYS[2].to_string()]);

    // Every shown feature now has its way stored in the database.
    let store =
        und_core::store::Store::open(&und_core::store::Store::default_path(&project.root)).unwrap();
    let features = store.features().unwrap();
    assert_eq!(features.len(), 3);
    assert!(
        features.iter().all(|f| !f.body.way.is_empty()),
        "all 3 features have stored ways"
    );
    assert!(und_core::explain::stopped_missing_ways(&store)
        .unwrap()
        .is_empty());

    let _ = std::fs::remove_dir_all(&folder);
}

/// Issue #427 (Box 2): `Continue` respects `no_agent` (`AgentChoice::Off`) and
/// foreign maps cleanly without showing a clickable Continue button or running
/// any agent.
#[gpui::test]
fn stopped_run_continue_respects_no_agent_and_foreign_map(cx: &mut TestAppContext) {
    use crate::canvas::parts_explain::fake::{Step as Does, KEYS};
    use crate::canvas::parts_frame::{ActionKey, DrawOp, Thing};
    use crate::theme::{AgentChoice, SpendRule};

    let _config = TestConfigFolder::new();
    let project = SampleProject::fixture_webapp("stop-guards-427");
    let folder = project.root.with_extension("agent");
    let gate = folder.join("never-released");
    let words = fake_command_words_full(
        &folder,
        &[Does::Answer],
        &[
            (KEYS[0], vec![Does::Answer]),
            (KEYS[1], vec![Does::WaitFor(gate.clone()), Does::Answer]),
            (KEYS[2], vec![Does::WaitFor(gate.clone()), Does::Answer]),
        ],
    );

    let (window, cx) = open_window(&project, true, cx);
    cx.update(|_, cx| {
        cx.set_global(agent_view::FoundAgents(Some(Vec::new())));
        let store = cx.global_mut::<ThemeStore>();
        store.set_agent(AgentChoice::Command(words.clone()));
        store.set_spend(SpendRule::AskEveryTime);
    });
    step(cx);

    // Produce a real stopped partial run (Task A + KEYS[0] stored, 2 missing).
    cx.simulate_keystrokes("1");
    wait_for(&window, cx, "offer shows", |w| w.parts.explain.is_some());
    cx.simulate_keystrokes("enter");
    wait_long(&window, cx, "first way stored", |w| {
        w.parts
            .mode_now()
            .run
            .is_some_and(|run| run.done.contains(&KEYS[0].to_string()))
    });
    cx.simulate_keystrokes("escape");
    wait_long(&window, cx, "stopped on B3", |w| {
        w.parts.explain.is_none() && w.parts.shows_by_feature()
    });

    // Switch to no_agent: notice stays truthful, but Continue button disappears
    // and pressing `c` or calling `start_continue` does nothing.
    cx.update(|_, cx| {
        cx.global_mut::<ThemeStore>().set_agent(AgentChoice::Off);
    });
    for _ in 0..4 {
        step(cx);
    }
    let no_agent_frame = window.read_with(cx, |w, _| {
        let root = &w.project.as_ref().unwrap().root;
        crate::canvas::parts_explain::tests_frame_for_window(&w.parts, root)
    });
    assert!(
        !no_agent_frame
            .ops
            .iter()
            .any(|op| op.what() == Thing::Key(ActionKey::Continue)),
        "Continue button hidden with no_agent"
    );
    cx.simulate_keystrokes("c");
    step(cx);
    assert!(window.read_with(cx, |w, _| w.parts.explain.is_none()));
    assert!(!window.update(cx, |w, cx| w.start_continue(cx)));

    // Restore agent, seal the map as foreign, and reopen: neither stopped notice
    // nor Continue button appears, and start_continue refuses cleanly.
    make_foreign(&project);
    let (window2, cx2) = open_window(&project, true, cx);
    cx2.update(|_, cx| {
        cx.set_global(agent_view::FoundAgents(Some(Vec::new())));
        let store = cx.global_mut::<ThemeStore>();
        store.set_agent(AgentChoice::Command(words));
        store.set_spend(SpendRule::AskEveryTime);
    });
    step(cx2);
    cx2.simulate_keystrokes("escape");
    wait_for(&window2, cx2, "foreign picture shows", |w| {
        w.ways_in.is_none() && w.shows_parts() && w.parts.has_begun()
    });
    assert!(window2.read_with(cx2, |w, _| w.project.as_ref().unwrap().foreign));
    assert!(window2.read_with(cx2, |w, _| w.parts.stopped_missing_ways().is_empty()));
    let foreign_frame = window2.read_with(cx2, |w, _| {
        let root = &w.project.as_ref().unwrap().root;
        crate::canvas::parts_explain::tests_frame_for_window(&w.parts, root)
    });
    let foreign_mark: String = foreign_frame
        .ops
        .iter()
        .filter(|op| op.what() == Thing::Mark)
        .filter_map(|op| match op {
            DrawOp::Text { text, .. } => Some(text.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join(" ");
    assert!(
        !foreign_mark.contains("stopped early"),
        "foreign map shows foreign notice, not stopped-early notice: {foreign_mark:?}"
    );
    assert!(
        !foreign_frame
            .ops
            .iter()
            .any(|op| op.what() == Thing::Key(ActionKey::Continue)),
        "foreign map hides Continue button"
    );
    assert!(!window2.update(cx2, |w, cx| w.start_continue(cx)));

    let _ = std::fs::remove_dir_all(&folder);
}

/// Clicking a feature that has no walk must never be a silent dead click:
/// it answers with `Moment::Cannot` and shakes/dims the feature name (and
/// still dims + plays `Moment::Cannot` under Motion: Less) (#313).
#[gpui::test]
fn walkless_feature_click_answers_with_cannot_shake_and_sound(cx: &mut TestAppContext) {
    use crate::canvas::parts_frame::Target;
    use crate::sound::{Heard, Moment};
    let _config = TestConfigFolder::new();
    let heard = Heard::new();
    let project = SampleProject::fixture_webapp("walkless-click");
    let answers = Path::new(env!("CARGO_MANIFEST_DIR")).join("../core/tests/explain");
    let features_json = std::fs::read_to_string(answers.join("good.json")).unwrap();
    {
        let report = und_core::scan(&und_core::ScanOptions {
            root: project.root.clone(),
            db_path: None,
            force: true,
        })
        .unwrap();
        let mut store = und_core::store::Store::open(&report.db_path).unwrap();
        let stored = und_core::explain::apply_features(&mut store, &features_json, "Claude Code")
            .expect("features stored");
        let way_json = crate::canvas::parts::sample::UPLOAD_WAY;
        und_core::explain::apply_way(&mut store, &stored.stored[0], way_json).unwrap();
    }

    let (window, cx) = open_window(&project, false, cx);
    step(cx);
    // Way 1 opens the picture by feature.
    cx.simulate_keystrokes("1");
    wait_for(&window, cx, "picture by feature shows", |w| {
        w.ways_in.is_none() && w.shows_parts() && w.parts.shows_by_feature()
    });
    // Remove stops from the second feature's walk so clicking it exercises
    // the walkless-feature path on screen.
    window.update(cx, |w, cx| {
        let root = w.project.as_ref().unwrap().root.clone();
        let mut pic = (*w.parts.picture(&root).unwrap()).clone();
        pic.features.as_mut().unwrap().walks[1].stops.clear();
        w.parts.read_again(&root, Some(pic));
        cx.notify();
    });
    // Settle the initial picture build without waiting in real time.
    crate::clock::advance(Duration::from_secs(6));
    for _ in 0..4 {
        step(cx);
    }

    // Find a feature ground whose feature has NO walk.
    let (walkless_ground, click_pos) = window.read_with(cx, |w, _| {
        let memo = w.parts.memo.borrow();
        let origin = memo.origin.expect("painted");
        let features = w.parts.features().expect("features");
        let (g, hit) = memo
            .hits
            .iter()
            .filter_map(|hit| match hit.target {
                Target::Feature(g) => Some((g, hit)),
                _ => None,
            })
            .find(|(g, _)| {
                features
                    .scene
                    .grounds
                    .get(*g)
                    .and_then(|gr| gr.feature)
                    .is_some_and(|f| !w.parts.feature_has_walk(f))
            })
            .expect("a walkless feature hit on screen");
        let pos = gpui::point(
            gpui::px(origin.x + hit.area.origin.x + hit.area.size.width / 2.0),
            gpui::px(origin.y + hit.area.origin.y + hit.area.size.height / 2.0),
        );
        (g, pos)
    });

    // Click the walkless feature name under Full Motion.
    crate::platform::set_less_motion(false);
    let _ = heard.take();
    cx.simulate_mouse_move(click_pos, None, Modifiers::none());
    step(cx);
    cx.simulate_mouse_down(click_pos, MouseButton::Left, Modifiers::none());
    step(cx);
    cx.simulate_mouse_up(click_pos, MouseButton::Left, Modifiers::none());
    step(cx);
    let sounds = heard.take();
    assert!(
        sounds.contains(&Moment::Cannot),
        "walkless feature click must play Moment::Cannot: {sounds:?}"
    );
    window.read_with(cx, |w, _| {
        assert!(w.parts.follow.is_none(), "no walk started");
        assert!(
            w.parts
                .item_beat(Target::Feature(walkless_ground))
                .cannot_since
                .is_some(),
            "walkless feature triggers cannot shake/dim beat"
        );
    });

    // Also verify under Motion: Less (color-only dip + Moment::Cannot, zero shake).
    crate::platform::set_less_motion(true);
    let _ = heard.take();
    cx.simulate_mouse_down(click_pos, MouseButton::Left, Modifiers::none());
    step(cx);
    cx.simulate_mouse_up(click_pos, MouseButton::Left, Modifiers::none());
    step(cx);
    let sounds_less = heard.take();
    assert!(
        sounds_less.contains(&Moment::Cannot),
        "Motion: Less walkless feature click still plays Moment::Cannot: {sounds_less:?}"
    );
    window.read_with(cx, |w, _| {
        let beat = w.parts.item_beat(Target::Feature(walkless_ground));
        assert!(beat.cannot_since.is_some());
        assert_eq!(
            crate::anim::button::cannot_shake_dx(beat.cannot_since.unwrap(), true),
            0.0,
            "Motion: Less produces zero shake displacement"
        );
    });
    crate::platform::set_less_motion(false);
}

/// Switching between exact and by-feature views starts a smooth matching-node
/// transition under Full Motion and snaps immediately under Motion: Less;
/// hovering and pressing a block drives the shared `ItemTracker` beat (#313).
#[gpui::test]
fn look_and_view_switches_and_canvas_items_answer_smoothly_and_snap_with_less_motion(
    cx: &mut TestAppContext,
) {
    use crate::canvas::parts_frame::Target;
    use und_core::layout_parts::{BlockRef, PartsItem};
    let _config = TestConfigFolder::new();
    let project = SampleProject::fixture_webapp("view-transition-items");
    let answers = Path::new(env!("CARGO_MANIFEST_DIR")).join("../core/tests/explain");
    let features_json = std::fs::read_to_string(answers.join("good.json")).unwrap();
    {
        let report = und_core::scan(&und_core::ScanOptions {
            root: project.root.clone(),
            db_path: None,
            force: true,
        })
        .unwrap();
        let mut store = und_core::store::Store::open(&report.db_path).unwrap();
        und_core::explain::apply_features(&mut store, &features_json, "Claude Code")
            .expect("features stored");
    }

    crate::platform::set_less_motion(false);
    let (window, cx) = open_window(&project, false, cx);
    step(cx);
    cx.simulate_keystrokes("1");
    wait_for(&window, cx, "picture by feature shows", |w| {
        w.ways_in.is_none() && w.shows_parts() && w.parts.shows_by_feature()
    });
    crate::clock::advance(Duration::from_secs(6));
    for _ in 0..4 {
        step(cx);
    }

    // Switch by-feature -> exact: smooth transition starts.
    assert!(window.update(cx, |w, cx| {
        let switched = w.parts.switch_exact();
        cx.notify();
        switched
    }));
    window.read_with(cx, |w, _| {
        assert_eq!(w.parts.by_feature, Some(false));
        assert!(
            w.parts.transition_share(false).is_some(),
            "exact <-> by-feature switch starts smooth transition"
        );
        assert!(w.parts.keeps_moving(false, true));
    });
    step(cx);

    // Switch back exact -> by-feature under Motion: Less: snaps immediately.
    crate::platform::set_less_motion(true);
    assert!(window.update(cx, |w, cx| {
        let switched = w.parts.switch_exact();
        cx.notify();
        switched
    }));
    window.read_with(cx, |w, _| {
        assert_eq!(w.parts.by_feature, Some(true));
        assert!(
            w.parts.transition_share(true).is_none(),
            "Motion: Less snaps view switches with no transition"
        );
    });
    step(cx);

    // Switch to exact (settled) and hover + press a block under Full Motion vs Motion: Less.
    assert!(window.update(cx, |w, cx| {
        let switched = w.parts.switch_exact();
        cx.notify();
        switched
    }));
    step(cx);
    let (block_ref, block_pos) = window.read_with(cx, |w, _| {
        let memo = w.parts.memo.borrow();
        let origin = memo.origin.expect("painted");
        let view = memo.view.expect("view");
        let picture = w
            .parts
            .picture(&w.project.as_ref().unwrap().root)
            .expect("picture");
        let at = BlockRef {
            ground: 0,
            slab: 0,
            block: 0,
        };
        let a = picture.scene.area(PartsItem::Block(at));
        let p = view.at(a.x + a.width / 2.0, a.y + a.height, a.z + a.depth / 2.0);
        (
            at,
            gpui::point(gpui::px(origin.x + p.x), gpui::px(origin.y + p.y)),
        )
    });

    // Motion: Less: instant color-only hover, zero sink on press.
    cx.simulate_mouse_move(block_pos, None, Modifiers::none());
    step(cx);
    cx.simulate_mouse_down(block_pos, MouseButton::Left, Modifiers::none());
    step(cx);
    window.read_with(cx, |w, _| {
        let beat = w.parts.item_beat(Target::Block(block_ref));
        assert_eq!(beat.lit, 1.0, "Motion: Less lights block immediately");
        assert_eq!(beat.sink, 0.0, "Motion: Less does not sink block on press");
    });
    cx.simulate_mouse_up(block_pos, MouseButton::Left, Modifiers::none());
    step(cx);

    // Full Motion: settle tray close and verify smooth hover-in and press-sink.
    crate::platform::set_less_motion(false);
    // Close block code tray so the block is interactive again.
    cx.simulate_keystrokes("escape");
    crate::clock::advance(Duration::from_secs(2));
    for _ in 0..4 {
        step(cx);
    }
    cx.simulate_mouse_move(
        gpui::point(gpui::px(4.0), gpui::px(4.0)),
        None,
        Modifiers::none(),
    );
    step(cx);
    let block_pos = window.read_with(cx, |w, _| {
        let memo = w.parts.memo.borrow();
        let origin = memo.origin.expect("painted");
        let view = memo.view.expect("view");
        let picture = w
            .parts
            .picture(&w.project.as_ref().unwrap().root)
            .expect("picture");
        let a = picture.scene.area(PartsItem::Block(block_ref));
        let p = view.at(a.x + a.width / 2.0, a.y + a.height, a.z + a.depth / 2.0);
        gpui::point(gpui::px(origin.x + p.x), gpui::px(origin.y + p.y))
    });
    window.read_with(cx, |w, _| {
        w.parts.freeze_clock();
        w.parts.advance_clock(500.0);
    });
    cx.simulate_mouse_move(block_pos, None, Modifiers::none());
    step(cx);
    window.read_with(cx, |w, _| {
        w.parts.advance_clock(40.0);
        let beat = w.parts.item_beat(Target::Block(block_ref));
        assert!(
            beat.lit > 0.5 && beat.lit < 1.0,
            "hover eases in smoothly at 40ms: {beat:?}"
        );
    });
    cx.simulate_mouse_down(block_pos, MouseButton::Left, Modifiers::none());
    step(cx);
    window.read_with(cx, |w, _| {
        w.parts.advance_clock(f64::from(crate::anim::SINK_IN_MS));
        let beat = w.parts.item_beat(Target::Block(block_ref));
        assert!(beat.sink > 0.99, "block sinks smoothly on press: {beat:?}");
    });
}

/// Regression test for #557: keep the mouse cursor at one stationary (x, y)
/// point and click repeatedly through a multi-command walk. Both `<` and `>`
/// must stay at the exact same screen coordinates, keep advancing across
/// commands (and stepping back across commands), and preserve the pointing
/// hand hover state without moving the mouse.
#[gpui::test]
fn stationary_mouse_clicks_through_commands_without_button_shift_or_hover_drop(
    cx: &mut TestAppContext,
) {
    use crate::canvas::parts_frame::{ActionKey, Target};

    let _config = TestConfigFolder::new();
    let project = SampleProject::fixture_cli_rust("stationary-walk");
    let (window, cx) = open_window(&project, false, cx);
    step(cx);
    cx.simulate_keystrokes("escape");
    wait_for(&window, cx, "the CLI picture shows", |window| {
        window.shows_parts() && window.parts.has_begun()
    });
    wait_for(&window, cx, "FollowCommand button arrives", |window| {
        window
            .parts
            .memo
            .borrow()
            .hits
            .iter()
            .any(|hit| hit.target == Target::Key(ActionKey::FollowCommand))
    });

    // Enter the command walk.
    let start_btn = button_place(&window, cx, ActionKey::FollowCommand);
    cx.simulate_click(start_btn, Modifiers::none());
    wait_for(&window, cx, "command walk opens", |window| {
        window.parts.reading().is_some()
            && window
                .parts
                .memo
                .borrow()
                .hits
                .iter()
                .any(|hit| hit.target == Target::Key(ActionKey::Next))
    });
    for _ in 0..8 {
        step(cx);
    }

    // Record the `<` and `>` button coordinates ONCE. Never re-query them
    // while clicking: a real user keeps their mouse stationary.
    let next_pos = button_place(&window, cx, ActionKey::Next);
    let back_pos = button_place(&window, cx, ActionKey::Back);
    let first_way = window.read_with(cx, |window, _| window.parts.follow.unwrap().way);

    // Hover over `>` once and verify the pointing hand shows.
    cx.simulate_mouse_move(next_pos, None, Modifiers::none());
    step(cx);
    assert!(
        window.read_with(cx, |window, _| window.parts.over_button()),
        "hovering Next shows pointing hand"
    );

    // Click at the exact same `next_pos` repeatedly until we cross into a
    // second command (and advance at least once inside it).
    let mut visited = vec![window.read_with(cx, |window, _| {
        let f = window.parts.follow.unwrap();
        (f.way, f.stop)
    })];
    let mut crossed_command = false;
    for click in 0..10 {
        let before = *visited.last().unwrap();
        cx.simulate_click(next_pos, Modifiers::none());
        for _ in 0..4 {
            step(cx);
        }
        let (after, still_hand, next_now, back_now, can_back) =
            window.read_with(cx, |window, _| {
                let f = window.parts.follow.unwrap();
                let memo = window.parts.memo.borrow();
                let origin = memo.origin.unwrap();
                let hit_center = |key: ActionKey| {
                    memo.hits.iter().find_map(|hit| match hit.target {
                        Target::Key(k) if k == key => Some(gpui::point(
                            gpui::px(origin.x + hit.area.origin.x + hit.area.size.width / 2.0),
                            gpui::px(origin.y + hit.area.origin.y + hit.area.size.height / 2.0),
                        )),
                        _ => None,
                    })
                };
                (
                    (f.way, f.stop),
                    window.parts.over_button(),
                    hit_center(ActionKey::Next),
                    hit_center(ActionKey::Back),
                    window.parts.can_press(ActionKey::Back),
                )
            });
        assert_ne!(
            after, before,
            "click {click} at stationary next_pos advanced"
        );
        assert!(
            still_hand,
            "click {click}: pointing hand stayed active without moving the mouse"
        );
        assert!(
            can_back,
            "click {click}: Back stays enabled after leaving the very first stop"
        );
        let back_now = back_now.expect("Back button still exists");
        assert!(
            (f32::from(back_now.x) - f32::from(back_pos.x)).abs() < 0.5
                && (f32::from(back_now.y) - f32::from(back_pos.y)).abs() < 0.5,
            "click {click}: Back button shifted from {back_pos:?} to {back_now:?}"
        );
        visited.push(after);
        if after.0 != first_way {
            crossed_command = true;
            if let Some(next_now) = next_now {
                assert!(
                    (f32::from(next_now.x) - f32::from(next_pos.x)).abs() < 0.5
                        && (f32::from(next_now.y) - f32::from(next_pos.y)).abs() < 0.5,
                    "click {click}: Next button shifted from {next_pos:?} to {next_now:?}"
                );
            }
            if after.1 > 0 || next_now.is_none() {
                break;
            }
        } else {
            let next_now = next_now.expect("Next stays a circle before the final command's end");
            assert!(
                (f32::from(next_now.x) - f32::from(next_pos.x)).abs() < 0.5
                    && (f32::from(next_now.y) - f32::from(next_pos.y)).abs() < 0.5,
                "click {click}: Next button shifted from {next_pos:?} to {next_now:?}"
            );
        }
    }
    assert!(
        crossed_command,
        "stationary clicks on Next rolled seamlessly into the next command: {visited:?}"
    );

    // Now hover `<` once and click at the stationary `back_pos` all the way
    // back across the command boundary to the very first stop.
    cx.simulate_mouse_move(back_pos, None, Modifiers::none());
    step(cx);
    assert!(window.read_with(cx, |window, _| window.parts.over_button()));

    for expected in visited.iter().rev().skip(1) {
        cx.simulate_click(back_pos, Modifiers::none());
        for _ in 0..4 {
            step(cx);
        }
        let (now, still_hand) = window.read_with(cx, |window, _| {
            let f = window.parts.follow.unwrap();
            ((f.way, f.stop), window.parts.over_button())
        });
        assert_eq!(now, *expected, "stationary Back walked cleanly back");
        assert!(still_hand, "Back kept pointing hand without mouse move");
    }
    drop(window);
}

#[gpui::test]
fn find_while_ways_in_is_open_dismisses_overlay_and_shows_file(cx: &mut TestAppContext) {
    let _config = TestConfigFolder::new();
    let project = SampleProject::fixture_webapp("find-from-ways-in");
    let (window, cx) = open_window(&project, true, cx);
    step(cx);
    assert!(asks(&window, cx), "project opens on the ways-in screen");

    // Open Find while the ways-in overlay is showing.
    cx.simulate_keystrokes("/");
    step(cx);
    assert!(
        window.read_with(cx, |window, _| window.project.as_ref().unwrap().search_open),
        "Find opens over the ways-in screen"
    );
    assert!(
        asks(&window, cx),
        "opening Find alone keeps ways-in underneath until a file is chosen"
    );

    // Search for a file and press Enter to jump to it.
    cx.simulate_keystrokes("s c a n s");
    step(cx);
    cx.simulate_keystrokes("enter");
    wait_for(
        &window,
        cx,
        "jumping from Find dismisses ways-in and opens the file",
        |window| {
            let proj = window.project.as_ref().unwrap();
            window.ways_in.is_none()
                && !proj.search_open
                && proj.active_tab == ActiveTab::Map
                && proj.selected_file_id.is_some()
                && window.cached_proof.is_some()
        },
    );

    let selected = window.read_with(cx, |window, _| {
        window
            .project
            .as_ref()
            .unwrap()
            .selected_file_id
            .clone()
            .unwrap()
    });
    assert!(
        selected.contains("scans"),
        "expected a file matching 'scans', got {selected}"
    );
    drop(window);
}

#[gpui::test]
fn quiz_try_again_keeps_show_answer_and_new_round_steady(cx: &mut TestAppContext) {
    let _config = TestConfigFolder::new();
    let project = SampleProject::new("quiz-steady-buttons");
    let (window, cx) = open_window(&project, true, cx);

    cx.simulate_keystrokes("secondary-3");
    std::thread::sleep(Duration::from_millis(20));
    step(cx);
    step(cx);

    let wrong_key = window.read_with(cx, |window, _| {
        let q = window
            .project
            .as_ref()
            .unwrap()
            .quiz
            .current_question()
            .expect("quiz has a question");
        let wrong_idx = (0..q.choices.len()).find(|&i| i != q.answer).unwrap();
        format!("{}", wrong_idx + 1)
    });
    let right_key = window.read_with(cx, |window, _| {
        let q = window
            .project
            .as_ref()
            .unwrap()
            .quiz
            .current_question()
            .expect("quiz has a question");
        format!("{}", q.answer + 1)
    });

    // Asking state: Skip on row 1, 5 new questions on row 2.
    let _skip_bounds = cx
        .debug_bounds("quiz-skip-btn")
        .expect("Skip button is drawn");
    let new_round_asking = cx
        .debug_bounds("quiz-new-round-btn")
        .expect("5 new questions is drawn");

    // Pick a wrong answer -> Offered state.
    cx.simulate_keystrokes(&wrong_key);
    step(cx);
    step(cx);
    assert!(window.read_with(cx, |window, _| {
        matches!(
            window.project.as_ref().unwrap().quiz.second_try,
            Some(QuizSecondTry::Offered(_))
        )
    }));

    let show_offered = cx
        .debug_bounds("quiz-show-answer-btn")
        .expect("Show me the answer is drawn");
    let try_again = cx
        .debug_bounds("quiz-try-again-btn")
        .expect("Try again is drawn");
    let new_round_offered = cx
        .debug_bounds("quiz-new-round-btn")
        .expect("5 new questions is drawn");

    assert!(
        try_again.origin.x >= show_offered.origin.x + show_offered.size.width,
        "Try again ({try_again:?}) must sit to the right of Show me the answer ({show_offered:?})"
    );
    assert!(
        (f32::from(try_again.origin.y) - f32::from(show_offered.origin.y)).abs() < 0.5,
        "Show me the answer and Try again stay on the same row"
    );
    assert_eq!(
        new_round_offered, new_round_asking,
        "5 new questions must not shift when entering Offered state"
    );

    // Click Try again once -> Trying state.
    let try_again_center = try_again.center();
    cx.simulate_click(try_again_center, Modifiers::none());
    step(cx);
    step(cx);
    assert!(window.read_with(cx, |window, _| {
        matches!(
            window.project.as_ref().unwrap().quiz.second_try,
            Some(QuizSecondTry::Trying(_))
        )
    }));

    let show_trying = cx
        .debug_bounds("quiz-show-answer-btn")
        .expect("Show me the answer stays drawn");
    let new_round_trying = cx
        .debug_bounds("quiz-new-round-btn")
        .expect("5 new questions stays drawn");
    assert_eq!(
        show_trying, show_offered,
        "Show me the answer must not slide after clicking Try again"
    );
    assert_eq!(
        new_round_trying, new_round_offered,
        "5 new questions must not slide after clicking Try again"
    );

    // A quick second click at Try again's old spot hits empty space and must
    // NOT reveal the answer or restart the round.
    cx.simulate_click(try_again_center, Modifiers::none());
    step(cx);
    step(cx);
    let (answered_after_double_click, second_try_now, question_idx) =
        window.read_with(cx, |window, _| {
            let quiz = &window.project.as_ref().unwrap().quiz;
            (
                quiz.is_current_answered(),
                quiz.second_try,
                quiz.question_index,
            )
        });
    assert!(
        !answered_after_double_click,
        "double-clicking Try again must not reveal the answer"
    );
    assert!(matches!(second_try_now, Some(QuizSecondTry::Trying(_))));
    assert_eq!(question_idx, 0);

    // Answering correctly keeps 5 new questions in the exact same spot.
    cx.simulate_keystrokes(&right_key);
    step(cx);
    step(cx);
    let next_btn = cx
        .debug_bounds("quiz-next-question-btn")
        .expect("Next question is drawn");
    let open_map_btn = cx
        .debug_bounds("quiz-open-map-btn")
        .expect("Show it on the map is drawn");
    let new_round_answered = cx
        .debug_bounds("quiz-new-round-btn")
        .expect("5 new questions stays drawn when answered");
    assert!(
        open_map_btn.origin.x >= next_btn.origin.x + next_btn.size.width,
        "Show it on the map sits to the right of Next question"
    );
    assert_eq!(
        new_round_answered, new_round_asking,
        "5 new questions stays in the exact same position across all states"
    );
    drop(window);
}

#[gpui::test]
fn story_back_button_stays_left_of_next_and_steady_across_all_stops(cx: &mut TestAppContext) {
    let _config = TestConfigFolder::new();
    let project = SampleProject::new("story-steady-back");
    let (window, cx) = open_window(&project, true, cx);

    cx.simulate_keystrokes("secondary-2");
    std::thread::sleep(Duration::from_millis(20));
    step(cx);
    step(cx);

    let total_steps = window.read_with(cx, |window, cx| {
        window.story_state.as_ref().unwrap().read(cx).total_steps()
    });
    assert!(total_steps >= 3, "need first, middle, and last stops");

    let back_first = cx
        .debug_bounds("story-prev-btn")
        .expect("Back is drawn on the first stop");
    let next_first = cx
        .debug_bounds("story-next-btn")
        .expect("Next is drawn on the first stop");
    assert!(
        back_first.origin.x + back_first.size.width <= next_first.origin.x,
        "Back ({back_first:?}) must be to the left of Next ({next_first:?}) on stop 1"
    );
    assert!(
        (f32::from(back_first.origin.y) - f32::from(next_first.origin.y)).abs() < 0.5,
        "Back and Next sit on the same row on stop 1"
    );
    assert!(cx.debug_bounds("story-explore-map-btn").is_none());

    // Step through every middle stop and onto the last stop.
    for stop_idx in 1..total_steps {
        cx.simulate_keystrokes("right");
        std::thread::sleep(Duration::from_millis(20));
        step(cx);
        step(cx);

        let back_now = cx
            .debug_bounds("story-prev-btn")
            .unwrap_or_else(|| panic!("Back is drawn on stop {}", stop_idx + 1));
        let next_now = cx
            .debug_bounds("story-next-btn")
            .unwrap_or_else(|| panic!("Forward button is drawn on stop {}", stop_idx + 1));

        assert_eq!(
            back_now,
            back_first,
            "Back moved or resized on stop {}",
            stop_idx + 1
        );
        assert!(
            back_now.origin.x + back_now.size.width <= next_now.origin.x,
            "Back must stay to the left of the forward button on stop {}",
            stop_idx + 1
        );
        assert_eq!(
            next_now.origin,
            next_first.origin,
            "Forward button origin shifted on stop {}",
            stop_idx + 1
        );

        if stop_idx + 1 == total_steps {
            let explore = cx
                .debug_bounds("story-explore-map-btn")
                .expect("Go to the map is drawn on the last stop");
            assert!(
                explore.origin.x >= next_now.origin.x + next_now.size.width,
                "Go to the map ({explore:?}) sits to the right of Quiz me ({next_now:?})"
            );
            assert!(
                (f32::from(explore.origin.y) - f32::from(back_now.origin.y)).abs() < 0.5,
                "All three footer buttons stay on one row on the last stop"
            );
        }
    }

    // Clicking Back at its steady first-stop coordinates walks back one stop.
    cx.simulate_click(back_first.center(), Modifiers::none());
    step(cx);
    step(cx);
    let step_after_back = window.read_with(cx, |window, cx| {
        window.story_state.as_ref().unwrap().read(cx).current_step
    });
    assert_eq!(step_after_back, total_steps - 2);
    drop(window);
}

#[gpui::test]
fn walking_a_file_lesson_from_its_code_tray_with_keys_and_esc(cx: &mut TestAppContext) {
    use crate::canvas::parts::{FileLesson, WayAt};
    use crate::canvas::parts_frame::{ActionKey, Target};
    use und_core::layout_parts::BlockRef;

    let _config = TestConfigFolder::new();
    let project = SampleProject::web_app_and_server("walk-file-lesson");
    let (window, cx) = open_window(&project, true, cx);
    step(cx);
    cx.simulate_keystrokes("escape");
    wait_for(&window, cx, "the picture shows", |window| {
        window.shows_parts() && window.parts.has_begun()
    });

    // Store a valid 3-part lesson for src/api.ts in the project's SQLite map.
    let db = und_core::store::Store::default_path(project.path());
    let mut store = und_core::store::Store::open(&db).expect("open store");
    let answer = r#"{"lessons":[{"path":"src/api.ts","segments":[
        {"from":1,"to":1,"text":"Imports getJson and postJson from the shared client."},
        {"from":3,"to":8,"text":"createScan and uploadVideo post new scans and video files."},
        {"from":10,"to":17,"text":"getScan, listScans, and deleteScan read or remove scans."}
    ]}]}"#;
    und_core::enrich::apply_lesson(&mut store, project.path(), "src/api.ts", answer)
        .expect("store lesson");
    drop(store);

    let block_for = |cx: &mut VisualTestContext, path: &str| -> BlockRef {
        window.read_with(cx, |window, _| {
            let root = &window.project.as_ref().expect("project").root;
            let picture = window.parts.picture(root).expect("picture");
            picture
                .words
                .file_ids
                .iter()
                .enumerate()
                .find_map(|(g, slabs)| {
                    slabs.iter().enumerate().find_map(|(s, id)| {
                        (id == path && !picture.scene.grounds[g].slabs[s].blocks.is_empty())
                            .then_some(BlockRef {
                                ground: g,
                                slab: s,
                                block: 0,
                            })
                    })
                })
                .unwrap_or_else(|| panic!("block for {path}"))
        })
    };
    let has_button = |window: &ShellWindow, key: ActionKey| {
        window
            .parts
            .memo
            .borrow()
            .hits
            .iter()
            .any(|hit| hit.target == Target::Key(key))
    };

    let api_block = block_for(cx, "src/api.ts");
    let client_block = block_for(cx, "src/client.ts");
    window.update(cx, |window, cx| window.open_parts_block(api_block, cx));
    wait_for(&window, cx, "Walk this file button appears", |window| {
        window.parts.block_code_at() == Some(api_block)
            && window.parts.file_key() == Some(ActionKey::WalkFile)
            && has_button(window, ActionKey::WalkFile)
    });

    // WalkFile is the leftmost button in the key row.
    let leftmost_key = window.read_with(cx, |window, _| {
        window
            .parts
            .memo
            .borrow()
            .hits
            .iter()
            .filter_map(|hit| match hit.target {
                Target::Key(key) => Some((key, hit.area.origin.x)),
                _ => None,
            })
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(key, _)| key)
    });
    assert_eq!(leftmost_key, Some(ActionKey::WalkFile));

    // Press W to start walking the file's lesson.
    cx.simulate_keystrokes("w");
    wait_for(&window, cx, "lesson walk starts at stop 0", |window| {
        window
            .parts
            .follow
            .is_some_and(|f| f.way == WayAt::Lesson && f.stop == 0)
    });

    // Right moves to stop 1, Left goes back to stop 0.
    cx.simulate_keystrokes("right");
    wait_for(&window, cx, "lesson walk moves to stop 1", |window| {
        window
            .parts
            .follow
            .is_some_and(|f| f.way == WayAt::Lesson && f.stop == 1)
    });
    cx.simulate_keystrokes("left");
    wait_for(&window, cx, "lesson walk moves back to stop 0", |window| {
        window
            .parts
            .follow
            .is_some_and(|f| f.way == WayAt::Lesson && f.stop == 0)
    });

    // Step to the last stop (stop 2): Done is offered, never GotIt.
    cx.simulate_keystrokes("right");
    step(cx);
    cx.simulate_keystrokes("right");
    wait_for(
        &window,
        cx,
        "lesson walk reaches last stop with Done",
        |window| {
            window
                .parts
                .follow
                .is_some_and(|f| f.way == WayAt::Lesson && f.stop == 2)
                && has_button(window, ActionKey::Done)
                && !has_button(window, ActionKey::GotIt)
        },
    );

    // Enter (Done) returns to the file's code tray.
    cx.simulate_keystrokes("enter");
    wait_for(&window, cx, "Done returns to code tray", |window| {
        window.parts.follow.is_none() && window.parts.block_code_at() == Some(api_block)
    });

    // Re-enter by clicking the "Walk this file" button directly, first Esc
    // returns to code tray, second Esc closes it.
    wait_for(&window, cx, "Walk this file button is back", |window| {
        has_button(window, ActionKey::WalkFile)
    });
    let walk_file_btn = button_place(&window, cx, ActionKey::WalkFile);
    cx.simulate_click(walk_file_btn, Modifiers::none());
    wait_for(&window, cx, "lesson walk restarts on click", |window| {
        window
            .parts
            .follow
            .is_some_and(|f| f.way == WayAt::Lesson && f.stop == 0)
    });
    cx.simulate_keystrokes("escape");
    wait_for(&window, cx, "first Esc returns to code tray", |window| {
        window.parts.follow.is_none() && window.parts.block_code_at() == Some(api_block)
    });
    cx.simulate_keystrokes("escape");
    wait_for(&window, cx, "second Esc closes code tray", |window| {
        window.parts.block_code_at().is_none()
    });

    // Opening a file without a stored lesson omits WalkFile and ignores W.
    window.update(cx, |window, cx| window.open_parts_block(client_block, cx));
    wait_for(&window, cx, "lookup finishes with no lesson", |window| {
        window.parts.block_code_at() == Some(client_block)
            && matches!(
                &window.parts.file_lesson,
                Some(FileLesson::Ready {
                    path,
                    lesson: None,
                }) if path == "src/client.ts"
            )
    });
    step(cx);
    assert!(window.read_with(cx, |window, _| !has_button(window, ActionKey::WalkFile)));
    cx.simulate_keystrokes("w");
    step(cx);
    assert!(window.read_with(cx, |window, _| window.parts.follow.is_none()));
    drop(window);
}

#[gpui::test]
fn explaining_a_file_from_its_code_tray_saves_lesson_and_auto_starts_walk(cx: &mut TestAppContext) {
    use crate::canvas::parts::{FileLesson, WayAt};
    use crate::canvas::parts_explain::{fake, Step};
    use crate::canvas::parts_frame::{ActionKey, Target};
    use crate::theme::{AgentChoice, SpendRule};
    use und_core::layout_parts::BlockRef;

    let _config = TestConfigFolder::new();
    let project = SampleProject::web_app_and_server("explain-file-lesson");
    let folder = project.root.with_extension("agent");
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir_all(&folder).unwrap();
    let answer_path = folder.join("lesson-api.json");
    let answer = r#"{"lessons":[{"path":"src/api.ts","segments":[
        {"from":1,"to":1,"text":"Imports getJson and postJson from the shared client."},
        {"from":3,"to":8,"text":"createScan and uploadVideo post new scans and video files."},
        {"from":10,"to":17,"text":"getScan, listScans, and deleteScan read or remove scans."}
    ]}]}"#;
    std::fs::write(&answer_path, answer).unwrap();
    let und_core::agents::AgentCommand::Other(words) =
        fake::agent(&folder, &[fake::Step::Print(answer_path)], &[])
    else {
        unreachable!()
    };

    let (window, cx) = open_window(&project, true, cx);
    cx.update(|_, cx| {
        cx.set_global(agent_view::FoundAgents(Some(Vec::new())));
        let store = cx.global_mut::<ThemeStore>();
        store.set_agent(AgentChoice::Command(words));
        store.set_spend(SpendRule::AskOncePerProject);
    });
    step(cx);
    cx.simulate_keystrokes("escape");
    wait_for(&window, cx, "the picture shows", |window| {
        window.shows_parts() && window.parts.has_begun()
    });

    let api_block = window.read_with(cx, |window, _| {
        let root = &window.project.as_ref().expect("project").root;
        let picture = window.parts.picture(root).expect("picture");
        picture
            .words
            .file_ids
            .iter()
            .enumerate()
            .find_map(|(g, slabs)| {
                slabs.iter().enumerate().find_map(|(s, id)| {
                    (id == "src/api.ts" && !picture.scene.grounds[g].slabs[s].blocks.is_empty())
                        .then_some(BlockRef {
                            ground: g,
                            slab: s,
                            block: 0,
                        })
                })
            })
            .expect("block for src/api.ts")
    });
    let has_button = |window: &ShellWindow, key: ActionKey| {
        window
            .parts
            .memo
            .borrow()
            .hits
            .iter()
            .any(|hit| hit.target == Target::Key(key))
    };

    // Open src/api.ts with no stored lesson: ExplainFile appears leftmost.
    window.update(cx, |window, cx| window.open_parts_block(api_block, cx));
    wait_for(&window, cx, "Explain this file button appears", |window| {
        window.parts.block_code_at() == Some(api_block)
            && matches!(
                &window.parts.file_lesson,
                Some(FileLesson::Ready {
                    path,
                    lesson: None,
                }) if path == "src/api.ts"
            )
            && window.parts.file_key() == Some(ActionKey::ExplainFile)
            && has_button(window, ActionKey::ExplainFile)
    });
    let leftmost_key = window.read_with(cx, |window, _| {
        window
            .parts
            .memo
            .borrow()
            .hits
            .iter()
            .filter_map(|hit| match hit.target {
                Target::Key(key) => Some((key, hit.area.origin.x)),
                _ => None,
            })
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(key, _)| key)
    });
    assert_eq!(leftmost_key, Some(ActionKey::ExplainFile));

    // Press W -> offer appears; Esc -> dismisses offer without closing code tray.
    cx.simulate_keystrokes("w");
    wait_for(&window, cx, "lesson offer shows", |window| {
        window
            .parts
            .lesson_run
            .as_ref()
            .is_some_and(|run| run.step == Step::Offer)
            && window.parts.explain.is_none()
            && window.parts.block_code_at() == Some(api_block)
    });
    cx.simulate_keystrokes("escape");
    wait_for(&window, cx, "Esc dismisses lesson offer", |window| {
        window.parts.lesson_run.is_none()
            && window.parts.block_code_at() == Some(api_block)
            && has_button(window, ActionKey::ExplainFile)
    });

    // Click "Explain this file" -> offer appears -> Enter runs fake agent ->
    // lesson is saved in SQLite and walk starts automatically.
    let explain_btn = button_place(&window, cx, ActionKey::ExplainFile);
    cx.simulate_click(explain_btn, Modifiers::none());
    wait_for(&window, cx, "lesson offer shows on click", |window| {
        window
            .parts
            .lesson_run
            .as_ref()
            .is_some_and(|run| run.step == Step::Offer)
    });
    cx.simulate_keystrokes("enter");
    wait_long(
        &window,
        cx,
        "lesson finishes and auto-starts walk",
        |window| {
            window.parts.lesson_run.is_none()
                && window
                    .parts
                    .follow
                    .is_some_and(|f| f.way == WayAt::Lesson && f.stop == 0)
        },
    );

    // Verify the lesson was persisted in SQLite.
    let db = und_core::store::Store::default_path(project.path());
    let store = und_core::store::Store::open(&db).expect("open store");
    let stored = und_core::enrich::lesson_of(&store, project.path(), "src/api.ts")
        .expect("read lesson")
        .expect("lesson saved in SQLite");
    assert_eq!(stored.parts.len(), 3);
    drop(store);

    // Esc returns to the code tray, which now offers "Walk this file".
    cx.simulate_keystrokes("escape");
    wait_for(
        &window,
        cx,
        "Esc returns to code tray with Walk this file",
        |window| {
            window.parts.follow.is_none()
                && window.parts.block_code_at() == Some(api_block)
                && window.parts.file_key() == Some(ActionKey::WalkFile)
                && has_button(window, ActionKey::WalkFile)
        },
    );

    // Turning agent off hides ExplainFile on a file with no stored lesson.
    cx.update(|_, cx| {
        cx.global_mut::<ThemeStore>().set_agent(AgentChoice::Off);
    });
    let client_block = window.read_with(cx, |window, _| {
        let root = &window.project.as_ref().expect("project").root;
        let picture = window.parts.picture(root).expect("picture");
        picture
            .words
            .file_ids
            .iter()
            .enumerate()
            .find_map(|(g, slabs)| {
                slabs.iter().enumerate().find_map(|(s, id)| {
                    (id == "src/client.ts" && !picture.scene.grounds[g].slabs[s].blocks.is_empty())
                        .then_some(BlockRef {
                            ground: g,
                            slab: s,
                            block: 0,
                        })
                })
            })
            .expect("block for src/client.ts")
    });
    window.update(cx, |window, cx| window.open_parts_block(client_block, cx));
    wait_for(&window, cx, "client lookup finishes", |window| {
        window.parts.block_code_at() == Some(client_block)
            && matches!(
                &window.parts.file_lesson,
                Some(FileLesson::Ready {
                    path,
                    lesson: None,
                }) if path == "src/client.ts"
            )
    });
    step(cx);
    assert!(window.read_with(cx, |window, _| {
        window.parts.file_key().is_none() && !has_button(window, ActionKey::ExplainFile)
    }));

    drop(window);
    let _ = std::fs::remove_dir_all(&folder);
}

#[gpui::test]
fn walking_a_change_from_changes_tab_steps_on_map_and_returns_to_changes(cx: &mut TestAppContext) {
    use crate::canvas::parts::WayAt;
    use crate::canvas::parts_frame::{ActionKey, Target};

    let has_button = |window: &ShellWindow, key: ActionKey| {
        window
            .parts
            .memo
            .borrow()
            .hits
            .iter()
            .any(|hit| hit.target == Target::Key(key))
    };

    let _config = TestConfigFolder::new();
    let project = SampleProject::web_app_and_server("walk-change-tab");

    // Put the project in git with one initial commit, then edit two files so
    // the change walk has two stops.
    let git = |args: &[&str]| {
        let done = Command::new("git")
            .args([
                "-c",
                "user.name=Test",
                "-c",
                "user.email=test@example.com",
                "-c",
                "commit.gpgsign=false",
            ])
            .args(args)
            .current_dir(project.path())
            .output()
            .expect("git is installed");
        assert!(
            done.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&done.stderr)
        );
    };
    git(&["init", "-q"]);
    git(&["add", "-A"]);
    git(&["commit", "-q", "-m", "Initial commit"]);

    let api_file = project.path().join("src/api.ts");
    let api_before = std::fs::read_to_string(&api_file).expect("read src/api.ts");
    std::fs::write(
        &api_file,
        format!("{api_before}\nexport const apiRev = 2;\n"),
    )
    .expect("edit src/api.ts");

    let client_file = project.path().join("src/client.ts");
    let client_before = std::fs::read_to_string(&client_file).expect("read src/client.ts");
    std::fs::write(
        &client_file,
        format!("{client_before}\nexport const clientRev = 2;\n"),
    )
    .expect("edit src/client.ts");

    let (window, cx) = open_window(&project, true, cx);
    window.update(cx, |window, cx| {
        window.select_tab(ActiveTab::Changes, cx);
    });
    wait_for(&window, cx, "changes loaded with 2 files", |window| {
        window.project.as_ref().is_some_and(|proj| {
            proj.active_tab == ActiveTab::Changes
                && proj
                    .changes
                    .impact
                    .as_ref()
                    .is_some_and(|impact| impact.changed.len() >= 2)
        })
    });
    step(cx);
    cx.update(|window, cx| window.draw(cx).clear());
    assert!(shows_parts(&window, cx));
    assert!(cx.debug_bounds("canvas-mode-parts").is_some());
    assert!(cx.debug_bounds("canvas-mode-stack").is_none());
    let walk_bounds = cx
        .debug_bounds("changes-walk-btn")
        .expect("Walk this change pill appears when bespoke 3D parts picture shows");

    // Click "Walk this change" -> switches to Map tab and starts WayAt::Change at stop 0.
    cx.simulate_click(walk_bounds.center(), Modifiers::none());
    wait_for(&window, cx, "change walk starts on Map tab", |window| {
        window
            .project
            .as_ref()
            .is_some_and(|proj| proj.active_tab == ActiveTab::Map)
            && window
                .parts
                .follow
                .is_some_and(|f| f.way == WayAt::Change && f.stop == 0)
    });

    // Right steps to stop 1 (last stop), where Done is offered.
    cx.simulate_keystrokes("right");
    wait_for(
        &window,
        cx,
        "change walk reaches last stop with Done",
        |window| {
            window
                .parts
                .follow
                .is_some_and(|f| f.way == WayAt::Change && f.stop == 1)
                && has_button(window, ActionKey::Done)
        },
    );

    // Enter (Done) ends the change walk and returns to the Changes tab.
    cx.simulate_keystrokes("enter");
    wait_for(&window, cx, "Done returns to Changes tab", |window| {
        window.parts.follow.is_none()
            && window.parts.change.is_none()
            && window
                .project
                .as_ref()
                .is_some_and(|proj| proj.active_tab == ActiveTab::Changes)
    });

    // Clicking "Walk this change" again and pressing Esc also returns to Changes.
    step(cx);
    cx.update(|window, cx| window.draw(cx).clear());
    let walk_bounds = cx
        .debug_bounds("changes-walk-btn")
        .expect("Walk this change pill returns on Changes tab");
    cx.simulate_click(walk_bounds.center(), Modifiers::none());
    wait_for(&window, cx, "change walk restarts", |window| {
        window
            .project
            .as_ref()
            .is_some_and(|proj| proj.active_tab == ActiveTab::Map)
            && window
                .parts
                .follow
                .is_some_and(|f| f.way == WayAt::Change && f.stop == 0)
    });
    cx.simulate_keystrokes("escape");
    wait_for(&window, cx, "Esc returns to Changes tab", |window| {
        window.parts.follow.is_none()
            && window.parts.change.is_none()
            && window
                .project
                .as_ref()
                .is_some_and(|proj| proj.active_tab == ActiveTab::Changes)
    });

    drop(window);
}

#[gpui::test]
fn explaining_a_change_from_changes_tab_shows_summary_and_feeds_walk(cx: &mut TestAppContext) {
    use crate::canvas::parts::WayAt;
    use crate::canvas::parts_explain::{fake, Step};
    use crate::theme::{AgentChoice, SpendRule};

    let _config = TestConfigFolder::new();
    let project = SampleProject::web_app_and_server("explain-change-tab");
    let git = |args: &[&str]| {
        let done = Command::new("git")
            .args([
                "-c",
                "user.name=Test",
                "-c",
                "user.email=test@example.com",
                "-c",
                "commit.gpgsign=false",
            ])
            .args(args)
            .current_dir(project.path())
            .output()
            .expect("git is installed");
        assert!(
            done.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&done.stderr)
        );
    };
    git(&["init", "-q"]);
    git(&["add", "-A"]);
    git(&["commit", "-q", "-m", "Initial commit"]);

    let api_file = project.path().join("src/api.ts");
    let api_before = std::fs::read_to_string(&api_file).expect("read src/api.ts");
    std::fs::write(
        &api_file,
        format!("{api_before}\nexport const apiRev = 2;\n"),
    )
    .expect("edit src/api.ts");

    let client_file = project.path().join("src/client.ts");
    let client_before = std::fs::read_to_string(&client_file).expect("read src/client.ts");
    std::fs::write(
        &client_file,
        format!("{client_before}\nexport const clientRev = 2;\n"),
    )
    .expect("edit src/client.ts");

    let folder = project.root.with_extension("agent");
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir_all(&folder).unwrap();
    let answer_path = folder.join("change-answer.json");
    let summary_text = "Adds revision markers to both the API helpers and HTTP client.";
    let part1_text = "Exports apiRev at the bottom of the API file so callers can read it.";
    let answer = serde_json::json!({
        "summary": summary_text,
        "parts": [
            {"part": 1, "text": part1_text}
        ]
    })
    .to_string();
    std::fs::write(&answer_path, answer).unwrap();
    let und_core::agents::AgentCommand::Other(words) =
        fake::agent(&folder, &[fake::Step::Print(answer_path)], &[])
    else {
        unreachable!()
    };

    let (window, cx) = open_window(&project, true, cx);
    cx.update(|_, cx| {
        cx.set_global(agent_view::FoundAgents(Some(Vec::new())));
        let store = cx.global_mut::<ThemeStore>();
        store.set_agent(AgentChoice::Command(words));
        store.set_spend(SpendRule::AskOncePerProject);
    });
    step(cx);
    cx.simulate_keystrokes("escape");
    wait_for(&window, cx, "the picture shows", |window| {
        window.shows_parts() && window.parts.has_begun()
    });

    // Switch to the Changes tab and wait for the diff to load.
    window.update(cx, |window, cx| {
        window.select_tab(ActiveTab::Changes, cx);
    });
    wait_for(&window, cx, "changes loaded with 2 files", |window| {
        window.project.as_ref().is_some_and(|proj| {
            proj.active_tab == ActiveTab::Changes
                && proj
                    .changes
                    .impact
                    .as_ref()
                    .is_some_and(|impact| impact.changed.len() >= 2)
        })
    });
    step(cx);
    cx.update(|window, cx| window.draw(cx).clear());
    assert!(cx.debug_bounds("changes-walk-btn").is_some());
    assert!(cx.debug_bounds("changes-explain-row").is_none());
    assert!(cx.debug_bounds("changes-explain-summary").is_none());
    let explain_bounds = cx
        .debug_bounds("changes-explain-btn")
        .expect("Explain this change pill appears on owned map with agent");

    // Click "Explain this change" -> offer row shows; "Not now" dismisses it.
    cx.simulate_click(explain_bounds.center(), Modifiers::none());
    wait_for(&window, cx, "change offer shows", |window| {
        window
            .change_run
            .as_ref()
            .is_some_and(|run| run.step == Step::Offer)
    });
    step(cx);
    cx.update(|window, cx| window.draw(cx).clear());
    assert!(cx.debug_bounds("changes-explain-row").is_some());
    let dismiss_bounds = cx
        .debug_bounds("changes-explain-dismiss-btn")
        .expect("Not now button shows on offer row");
    cx.simulate_click(dismiss_bounds.center(), Modifiers::none());
    wait_for(&window, cx, "Not now dismisses change offer", |window| {
        window.change_run.is_none()
    });

    // Click "Explain this change" again -> click "Explain it" -> poll to completion.
    step(cx);
    cx.update(|window, cx| window.draw(cx).clear());
    let explain_bounds = cx
        .debug_bounds("changes-explain-btn")
        .expect("Explain this change pill reappears after Not now");
    cx.simulate_click(explain_bounds.center(), Modifiers::none());
    wait_for(&window, cx, "change offer shows again", |window| {
        window
            .change_run
            .as_ref()
            .is_some_and(|run| run.step == Step::Offer)
    });
    step(cx);
    cx.update(|window, cx| window.draw(cx).clear());
    let confirm_bounds = cx
        .debug_bounds("changes-explain-confirm-btn")
        .expect("Explain it button shows on offer row");
    cx.simulate_click(confirm_bounds.center(), Modifiers::none());
    wait_long(
        &window,
        cx,
        "change explanation finishes and stores summary",
        |window| {
            window.change_run.is_none()
                && window.project.as_ref().is_some_and(|proj| {
                    proj.changes
                        .explanation
                        .as_ref()
                        .is_some_and(|e| e.summary == summary_text)
                })
        },
    );

    // Summary block shows on top of Changes list and re-explaining is refused
    // while the cached explanation matches this diff.
    step(cx);
    cx.update(|window, cx| window.draw(cx).clear());
    assert!(
        cx.debug_bounds("changes-explain-summary").is_some(),
        "summary block renders on Changes tab"
    );
    assert!(
        !window.update(cx, |window, cx| window.begin_change_explain(cx)),
        "Explain this change is disabled once an explanation is stored for this diff"
    );

    // Click "Walk this change" -> stop 0 shows the agent's `said` sentence,
    // stop 1 falls back to und's plain sentence (`said == None`).
    let walk_bounds = cx
        .debug_bounds("changes-walk-btn")
        .expect("Walk this change pill stays available");
    cx.simulate_click(walk_bounds.center(), Modifiers::none());
    wait_for(
        &window,
        cx,
        "change walk starts with agent sentence on stop 0",
        |window| {
            window
                .project
                .as_ref()
                .is_some_and(|proj| proj.active_tab == ActiveTab::Map)
                && window
                    .parts
                    .follow
                    .is_some_and(|f| f.way == WayAt::Change && f.stop == 0)
        },
    );
    window.read_with(cx, |window, _| {
        let way = window.parts.change.as_ref().expect("change way active");
        assert_eq!(way.stops.len(), 2);
        assert_eq!(way.stops[0].said.as_deref(), Some(part1_text));
        assert_eq!(way.stops[1].said, None);
    });

    // Esc returns to Changes tab; editing a file and refreshing drops the stale summary.
    cx.simulate_keystrokes("escape");
    wait_for(&window, cx, "Esc returns to Changes tab", |window| {
        window.parts.follow.is_none()
            && window.parts.change.is_none()
            && window
                .project
                .as_ref()
                .is_some_and(|proj| proj.active_tab == ActiveTab::Changes)
    });
    std::fs::write(
        &api_file,
        format!("{api_before}\nexport const apiRev = 3;\n"),
    )
    .expect("re-edit src/api.ts");
    window.update(cx, |window, cx| window.refresh_changes(None, cx));
    wait_for(&window, cx, "stale summary drops after edit", |window| {
        window
            .project
            .as_ref()
            .is_some_and(|proj| !proj.changes.loading && proj.changes.explanation.is_none())
    });
    step(cx);
    cx.update(|window, cx| window.draw(cx).clear());
    // Clicking Explain this change now works again because the diff changed.
    let explain_bounds = cx
        .debug_bounds("changes-explain-btn")
        .expect("Explain this change pill is available again after diff edit");
    cx.simulate_click(explain_bounds.center(), Modifiers::none());
    wait_for(
        &window,
        cx,
        "change run starts after edit invalidates cache",
        |window| {
            window.change_run.is_some()
                || window.project.as_ref().is_some_and(|proj| {
                    proj.changes
                        .explanation
                        .as_ref()
                        .is_some_and(|e| e.summary == summary_text)
                })
        },
    );
    window.update(cx, |window, _| window.stop_explain());

    drop(window);
    let _ = std::fs::remove_dir_all(&folder);
}

/// Keys inside the Find modal stay in the modal: Enter selects the file without
/// launching the external editor or starting a request walk, jumping from the
/// first screen dismisses it, Esc closes the opened code sheet over the parts
/// picture, and typing in Find does not leak into feature renaming (#517).
#[gpui::test]
fn find_keys_stay_in_modal_and_esc_closes_jumped_code_sheet(cx: &mut TestAppContext) {
    let _config = TestConfigFolder::new();

    // Building map: `/` then Enter picks the file without launching the editor.
    let building = SampleProject::new("find-bubble-building");
    let (window, cx) = open_window(&building, true, cx);
    step(cx);
    cx.simulate_keystrokes("escape");
    wait_for(&window, cx, "ways_in closes", |w| w.ways_in.is_none());
    cx.simulate_keystrokes("/");
    step(cx);
    assert!(window.read_with(cx, |w, _| w.project.as_ref().unwrap().search_open));
    cx.simulate_keystrokes("enter");
    step(cx);
    window.read_with(cx, |w, _| {
        let proj = w.project.as_ref().unwrap();
        assert!(!proj.search_open, "Find closed");
        assert!(
            proj.selected_file_id.is_some(),
            "the matched file is selected"
        );
        assert_eq!(
            proj.notice_message, None,
            "Enter in Find must not bubble and launch the editor"
        );
    });

    // Web app + server on `ways_in`: `/` then Enter dismisses `ways_in`, opens
    // the code sheet, and does NOT bubble Enter into Way 1 walk.
    let web = SampleProject::web_app_and_server("find-bubble-web");
    window.update(cx, |w, cx| w.start_scan(web.path().to_path_buf(), cx));
    wait_for(&window, cx, "web project opens", |w| {
        w.project
            .as_ref()
            .is_some_and(|p| p.root == web.path().canonicalize().unwrap())
    });
    step(cx);
    assert!(asks(&window, cx));
    cx.simulate_keystrokes("/");
    step(cx);
    cx.simulate_keystrokes("enter");
    step(cx);
    window.read_with(cx, |w, _| {
        assert!(w.ways_in.is_none(), "jumping to a file dismisses ways_in");
        assert!(
            w.parts.follow.is_none(),
            "Enter in Find must not bubble into ways_in or parts walk"
        );
        assert!(w.project.as_ref().unwrap().selected_file_id.is_some());
        assert!(w.parts_code_sheet);
    });

    // Esc closes the code sheet opened over the parts picture.
    cx.simulate_keystrokes("escape");
    step(cx);
    window.read_with(cx, |w, _| {
        assert_eq!(w.project.as_ref().unwrap().selected_file_id, None);
        assert!(!w.parts_code_sheet);
    });

    // Clicking a result from `ways_in` also dismisses `ways_in`.
    window.update(cx, |w, cx| {
        w.ways_in = Some(ways_view::WaysIn::new());
        cx.notify();
    });
    step(cx);
    cx.simulate_keystrokes("/");
    step(cx);
    window.update_in(cx, |w, window, cx| {
        let first_id = {
            let p = w.project.as_mut().unwrap();
            p.search_results.get(&p.index, &p.search_query)[0]
                .file_id
                .clone()
        };
        w.jump_to_file(first_id, window, cx);
    });
    step(cx);
    assert!(
        !asks(&window, cx),
        "clicking a Find result dismisses ways_in"
    );
    cx.simulate_keystrokes("escape");
    step(cx);
    assert_eq!(
        window.read_with(cx, |w, _| w
            .project
            .as_ref()
            .unwrap()
            .selected_file_id
            .clone()),
        None,
        "Esc closes the code sheet"
    );

    // On parts picture directly: `/` then Enter does not start a request walk.
    cx.simulate_keystrokes("/");
    step(cx);
    cx.simulate_keystrokes("enter");
    step(cx);
    assert!(
        window.read_with(cx, |w, _| w.parts.follow.is_none()),
        "Enter in Find on parts does not start following a request"
    );

    // Typing in Find while renaming a feature does not leak into the rename buffer.
    let explained = SampleProject::explained_webapp("find-rename-guard");
    window.update(cx, |w, cx| w.start_scan(explained.path().to_path_buf(), cx));
    wait_for(&window, cx, "explained opens", |w| {
        w.project
            .as_ref()
            .is_some_and(|p| p.root == explained.path().canonicalize().unwrap())
    });
    cx.simulate_keystrokes("1");
    wait_for(&window, cx, "by_feature shows", |w| {
        w.parts.shows_by_feature()
    });
    cx.simulate_keystrokes("tab");
    step(cx);
    cx.simulate_keystrokes("r");
    step(cx);
    let before = window.read_with(cx, |w, _| w.parts.edit.typing.clone());
    assert!(before.is_some());
    cx.simulate_keystrokes("secondary-k");
    step(cx);
    cx.simulate_keystrokes("xyz");
    step(cx);
    assert_eq!(
        window.read_with(cx, |w, _| w.parts.edit.typing.clone()),
        before,
        "typing in Find must not alter the feature rename text behind it"
    );
    assert_eq!(
        window.read_with(cx, |w, _| w.project.as_ref().unwrap().search_query.clone()),
        "xyz"
    );
}

/// Keys typed while the Projects popover is open do not act on the map or
/// switch tabs behind it; Esc still closes the popover (#517).
#[gpui::test]
fn keys_typed_over_the_projects_popover_go_nowhere(cx: &mut TestAppContext) {
    let _config = TestConfigFolder::new();
    let project = SampleProject::web_app_and_server("projects-popover-keys");
    let (window, cx) = open_window(&project, true, cx);
    step(cx);
    cx.simulate_keystrokes("escape");
    wait_for(&window, cx, "parts shows", |w| {
        w.shows_parts() && w.ways_in.is_none()
    });

    window.update(cx, |w, cx| w.toggle_projects(cx));
    step(cx);
    assert!(window.read_with(cx, |w, _| w.projects_open));
    let turn_before = window.read_with(cx, |w, _| w.parts.camera.turn);

    for key in ["r", "b", "q", "right", "enter", "/"] {
        cx.simulate_keystrokes(key);
        step(cx);
    }
    window.read_with(cx, |w, _| {
        assert!(w.projects_open, "popover stays open");
        assert_eq!(w.parts.camera.turn, turn_before, "map did not rotate");
        assert!(w.shows_parts(), "map did not switch to building");
        assert_eq!(w.project.as_ref().unwrap().active_tab, ActiveTab::Map);
        assert!(!w.project.as_ref().unwrap().search_open);
        assert!(w.parts.follow.is_none());
    });

    cx.simulate_keystrokes("escape");
    wait_for(&window, cx, "Esc closes projects popover", |w| {
        !w.projects_open
    });
}

/// Switching tabs, returning to Start screen, starting a scan, or jumping to a
/// file from Find all close the Choose Agent screen instead of leaving it
/// stuck over the window (#521).
#[gpui::test]
fn agent_screen_closes_on_navigation(cx: &mut TestAppContext) {
    let _config = TestConfigFolder::new();
    let project = SampleProject::web_app_and_server("agent-nav");
    let other = SampleProject::new("agent-nav-other");
    let (window, cx) = open_window(&project, true, cx);
    step(cx);

    // Tab switch closes agent_screen.
    cx.simulate_keystrokes("secondary-shift-a");
    step(cx);
    assert!(agent_screen_shows(&window, cx));
    cx.simulate_keystrokes("secondary-2");
    step(cx);
    assert!(
        !agent_screen_shows(&window, cx),
        "Cmd+2 closes agent_screen"
    );
    assert_eq!(tab(&window, cx), ActiveTab::Story);

    // Jump to file closes agent_screen.
    cx.simulate_keystrokes("secondary-shift-a");
    step(cx);
    assert!(agent_screen_shows(&window, cx));
    window.update_in(cx, |w, window, cx| {
        w.jump_to_file("src/main.tsx".to_string(), window, cx);
    });
    step(cx);
    assert!(
        !agent_screen_shows(&window, cx),
        "jump_to_file closes agent_screen"
    );

    // Starting a scan for another project closes agent_screen.
    cx.simulate_keystrokes("secondary-shift-a");
    step(cx);
    assert!(agent_screen_shows(&window, cx));
    window.update(cx, |w, cx| w.start_scan(other.path().to_path_buf(), cx));
    wait_for(&window, cx, "other project opens", |w| {
        w.project
            .as_ref()
            .is_some_and(|p| p.root == other.path().canonicalize().unwrap())
    });
    assert!(
        !agent_screen_shows(&window, cx),
        "start_scan closes agent_screen"
    );

    // Returning to Start screen closes agent_screen.
    cx.simulate_keystrokes("secondary-shift-a");
    step(cx);
    assert!(agent_screen_shows(&window, cx));
    window.update(cx, |w, cx| w.return_to_welcome(cx));
    step(cx);
    assert!(
        !agent_screen_shows(&window, cx),
        "return_to_welcome closes agent_screen"
    );
    assert!(window.read_with(cx, |w, _| w.project.is_none()));
}

/// A mouse-only user can save an "Other command" by clicking the inline
/// "Use command" button or by clicking "Done" (which keeps the screen open with
/// an error if the typed command is refused instead of silently discarding it)
/// (#521).
#[gpui::test]
fn other_command_is_confirmable_by_click_or_done(cx: &mut TestAppContext) {
    use crate::canvas::agent_pick::AgentKey;
    use crate::theme::AgentChoice;

    let _config = TestConfigFolder::new();
    let (window, cx) = open_agent_screen(two_agents(), true, cx);
    let button_center =
        |window: &Entity<ShellWindow>, cx: &mut VisualTestContext, key: AgentKey| {
            window.read_with(cx, |w, _| {
                let memo = w.agent_screen.as_ref().unwrap().memo.borrow();
                let origin = memo.origin.unwrap();
                let hit = memo
                    .hits
                    .iter()
                    .find(|h| h.key == key)
                    .unwrap_or_else(|| panic!("no hit for {key:?}"));
                gpui::point(
                    gpui::px(origin.x + hit.area.origin.x + hit.area.size.width / 2.0),
                    gpui::px(origin.y + hit.area.origin.y + hit.area.size.height / 2.0),
                )
            })
        };

    // Open Other command, type a valid path, click inline "Use command".
    cx.simulate_keystrokes("o");
    step(cx);
    cx.simulate_keystrokes("/ b i n / s h");
    step(cx);
    let keep_pt = button_center(&window, cx, AgentKey::KeepCommand);
    cx.simulate_click(keep_pt, Modifiers::none());
    step(cx);
    assert_eq!(
        agent_settings(cx).0,
        AgentChoice::Command(vec!["/bin/sh".into()]),
        "clicking Use command saves the command"
    );
    assert!(
        window.read_with(cx, |w, _| w.agent_screen.as_ref().unwrap().line.is_none()),
        "the typed line closes after saving"
    );

    // Open Other command again, type an invalid relative path, click Done:
    // screen stays open and shows the refusal instead of discarding silently.
    cx.simulate_keystrokes("o");
    step(cx);
    for _ in 0.."/bin/sh".len() {
        cx.simulate_keystrokes("backspace");
    }
    cx.simulate_keystrokes("n o t / f o u n d / c m d");
    step(cx);
    let done_pt = button_center(&window, cx, AgentKey::Done);
    cx.simulate_click(done_pt, Modifiers::none());
    step(cx);
    assert!(
        agent_screen_shows(&window, cx),
        "Done keeps screen open when typed command is refused"
    );
    assert!(
        window.read_with(cx, |w, _| w
            .agent_screen
            .as_ref()
            .unwrap()
            .line
            .as_ref()
            .unwrap()
            .refused
            .is_some()),
        "refusal sentence is shown"
    );

    // Fix it to a valid command and click Done: saves and closes.
    for _ in 0.."not/found/cmd".len() {
        cx.simulate_keystrokes("backspace");
    }
    cx.simulate_keystrokes("/ b i n / s h space - c");
    step(cx);
    let done_pt = button_center(&window, cx, AgentKey::Done);
    cx.simulate_click(done_pt, Modifiers::none());
    step(cx);
    assert!(
        !agent_screen_shows(&window, cx),
        "Done closes screen once the typed command is saved"
    );
    assert_eq!(
        agent_settings(cx).0,
        AgentChoice::Command(vec!["/bin/sh".into(), "-c".into()]),
        "Done saved the typed command"
    );
}

/// The error strip over an open project has a clickable Dismiss button, and
/// dismissing it (by click, Esc, or returning to Welcome) clears `broken_map`
/// so no orphaned "Make a new map" button leaks onto the Welcome screen (#522).
#[gpui::test]
fn error_strip_dismiss_and_esc_clear_broken_map(cx: &mut TestAppContext) {
    let _config = TestConfigFolder::new();
    let good = SampleProject::new("strip-good");
    let broken = SampleProject::new("strip-broken");
    let db = und_core::store::Store::default_path(broken.path());
    std::fs::create_dir_all(db.parent().unwrap()).unwrap();
    std::fs::write(&db, b"not a sqlite file").unwrap();

    let (window, cx) = open_window(&good, true, cx);
    step(cx);

    let trigger_broken = |window: &Entity<ShellWindow>, cx: &mut VisualTestContext| {
        window.update(cx, |w, cx| w.start_scan(broken.path().to_path_buf(), cx));
        wait_for(window, cx, "broken map error shows", |w| {
            w.error_message.is_some() && w.broken_map.is_some()
        });
        step(cx);
    };

    // 1. Clicking the Dismiss button clears both error_message and broken_map.
    trigger_broken(&window, cx);
    let dismiss_bounds = cx
        .debug_bounds("dismiss-scan-error-btn")
        .expect("Dismiss button is drawn on scan-error-over-project");
    let center = gpui::point(
        dismiss_bounds.origin.x + dismiss_bounds.size.width * 0.5,
        dismiss_bounds.origin.y + dismiss_bounds.size.height * 0.5,
    );
    cx.simulate_click(center, Modifiers::none());
    step(cx);
    window.read_with(cx, |w, _| {
        assert_eq!(w.error_message, None, "Dismiss clears error_message");
        assert_eq!(w.broken_map, None, "Dismiss clears broken_map");
    });

    // 2. Pressing Esc also clears broken_map.
    trigger_broken(&window, cx);
    cx.simulate_keystrokes("escape");
    step(cx);
    window.read_with(cx, |w, _| {
        assert_eq!(w.error_message, None, "Esc clears error_message");
        assert_eq!(w.broken_map, None, "Esc clears broken_map");
    });

    // 3. Returning to Welcome also clears broken_map.
    trigger_broken(&window, cx);
    window.update(cx, |w, cx| w.return_to_welcome(cx));
    step(cx);
    window.read_with(cx, |w, _| {
        assert!(w.project.is_none());
        assert_eq!(w.broken_map, None, "Welcome has no orphaned broken_map");
    });
}

/// Esc closes the Changes tab commit picker, clean-tree headings match
/// non-HEAD comparisons, and sound/agent labels use sentence case (#522).
#[gpui::test]
fn changes_commit_picker_esc_and_sentence_case_labels(cx: &mut TestAppContext) {
    let _config = TestConfigFolder::new();
    let project = SampleProject::with_a_change("changes-picker-esc");
    let (window, cx) = open_window(&project, true, cx);

    cx.simulate_keystrokes("secondary-4");
    wait_for(&window, cx, "changes loaded", |w| {
        w.project.as_ref().unwrap().changes.impact.is_some()
    });
    window.update(cx, |w, cx| {
        w.project.as_mut().unwrap().changes.commit_picker_open = true;
        cx.notify();
    });
    step(cx);
    cx.simulate_keystrokes("escape");
    step(cx);
    assert!(
        !window.read_with(cx, |w, _| w
            .project
            .as_ref()
            .unwrap()
            .changes
            .commit_picker_open),
        "Esc closes the commit picker"
    );

    // Clean-tree heading matches the comparison base.
    assert_eq!(
        crate::views::changes::clean_tree_title("HEAD"),
        "nothing changed since your last commit"
    );
    assert_eq!(
        crate::views::changes::clean_tree_title("HEAD~1"),
        "nothing changed since the commit before"
    );
    assert_eq!(
        crate::views::changes::clean_tree_title("abc1234"),
        "nothing changed since abc1234"
    );

    // Sound loudness words use sentence case.
    assert_eq!(crate::sound::Loudness::Quiet.word(), "Quiet");
    assert_eq!(crate::sound::Loudness::Medium.word(), "Medium");
    assert_eq!(crate::sound::Loudness::Loud.word(), "Loud");
}

/// Renders every CLI manager state inside `ThemesPopover` and verifies real
/// mouse clicks on Install, Copy, Remove, Update, Homebrew/Cargo hints,
/// foreign binary protection, and disk-image refusal in isolated temp folders.
#[cfg(unix)]
#[gpui::test]
fn themes_popover_cli_tool_states_and_clicks(cx: &mut TestAppContext) {
    use crate::cli_tool::{
        self, test_support::FakeCliEnv, AppInstall, CliState, CliToolCenter, LOCAL_BIN_PATH_COMMAND,
    };
    use crate::views::themes_popover::ThemesPopover;
    use semver::Version;
    use std::sync::Arc;

    let _lock = crate::platform::motion_switch_lock();
    let _config = TestConfigFolder::new();

    let root = std::env::temp_dir().join(format!("und-popover-cli-ui-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let bundle = root.join("Applications/und.app");
    let bundled_cli = bundle.join("Contents/MacOS/und");
    std::fs::create_dir_all(bundled_cli.parent().unwrap()).unwrap();
    std::fs::write(&bundled_cli, "und 0.2.2\n").unwrap();

    let install = AppInstall::MacApp {
        bundle,
        bundled_cli: bundled_cli.clone(),
    };
    let current = Version::new(0, 2, 2);

    let env = Arc::new(FakeCliEnv::new("macos", &root));
    cx.update(|cx| {
        let _ = crate::assets::load_bundled_fonts(cx);
        cx.set_global(ThemeStore::new(
            AppSettings {
                less_motion: true,
                ..AppSettings::default()
            },
            ThemeMode::Dark,
            false,
        ));
        cx.set_global(CliToolCenter::with(
            install.clone(),
            env.clone(),
            current.clone(),
        ));
        cli_tool::refresh(cx);
    });
    cx.run_until_parked();

    let (_popover, cx) = cx.add_window_view(|_window, _cx| ThemesPopover::new());
    cx.simulate_resize(gpui::size(gpui::px(600.0), gpui::px(600.0)));
    step(cx);

    let click_id = |id: &'static str, cx: &mut VisualTestContext| {
        let bounds = cx
            .debug_bounds(id)
            .unwrap_or_else(|| panic!("expected {id} to be rendered"));
        cx.simulate_click(bounds.center(), Modifiers::none());
        step(cx);
        cx.run_until_parked();
        step(cx);
    };

    // Switch to the General section where the command line tool row lives.
    click_id("settings-nav-general", cx);

    // 1. NotInstalled -> renders status + Install button; clicking Install creates symlink.
    cx.update(|_, cx| {
        let cli = cx.global::<CliToolCenter>();
        assert_eq!(cli.status_line(), "the command line tool is not installed");
        assert!(matches!(
            cli.state,
            CliState::NotInstalled { can_install: true }
        ));
    });
    assert!(cx.debug_bounds("cli-tool-install").is_some());
    assert!(cx.debug_bounds("cli-tool-copy").is_none());
    click_id("cli-tool-install", cx);

    // 2. UpToDate (AppManaged, missing PATH) -> renders Remove + PATH hint + Copy.
    let dest = env.home.join(".local/bin/und");
    assert_eq!(std::fs::read_link(&dest).unwrap(), bundled_cli);
    cx.update(|_, cx| {
        let cli = cx.global::<CliToolCenter>();
        assert_eq!(cli.status_line(), "the command line tool is up to date");
        assert!(matches!(
            cli.state,
            CliState::UpToDate {
                can_remove: true,
                ..
            }
        ));
        assert!(cx.global::<ThemeStore>().settings.cli_managed_by_app);
    });
    assert!(cx.debug_bounds("cli-tool-remove").is_some());
    assert!(cx.debug_bounds("cli-tool-copy").is_some());
    click_id("cli-tool-copy", cx);
    assert_eq!(
        cx.read_from_clipboard().and_then(|item| item.text()),
        Some(LOCAL_BIN_PATH_COMMAND.to_string())
    );

    // 3. Clicking Remove deletes the app-managed symlink and flips back to NotInstalled.
    click_id("cli-tool-remove", cx);
    assert!(std::fs::symlink_metadata(&dest).is_err());
    cx.update(|_, cx| {
        assert!(matches!(
            cx.global::<CliToolCenter>().state,
            CliState::NotInstalled { can_install: true }
        ));
        assert!(!cx.global::<ThemeStore>().settings.cli_managed_by_app);
    });

    // 4. OutOfDate (Standalone in ~/.local/bin) -> renders Update button and replaces on click.
    std::fs::create_dir_all(dest.parent().unwrap()).unwrap();
    std::fs::write(&dest, "und 0.2.1\n").unwrap();
    cx.update(|_, cx| cli_tool::refresh(cx));
    cx.run_until_parked();
    step(cx);
    cx.update(|_, cx| {
        let cli = cx.global::<CliToolCenter>();
        assert_eq!(
            cli.status_line(),
            "the command line tool is 0.2.1 and 0.2.2 is ready"
        );
        assert!(matches!(
            cli.state,
            CliState::OutOfDate {
                can_update: true,
                ..
            }
        ));
    });
    assert!(cx.debug_bounds("cli-tool-update").is_some());
    click_id("cli-tool-update", cx);
    assert_eq!(std::fs::read_link(&dest).unwrap(), bundled_cli);
    cx.update(|_, cx| {
        assert_eq!(
            cx.global::<CliToolCenter>().status_line(),
            "the command line tool is up to date"
        );
    });
    let _ = std::fs::remove_file(&dest);
    let _ = std::fs::remove_dir_all(&root);
}

/// Renders read-only / protected CLI states (Homebrew, Cargo, foreign binary,
/// and macOS disk-image refusal) in fresh `ThemesPopover` windows so we verify
/// forbidden action buttons are never rendered and Copy/Error flows work.
#[cfg(unix)]
#[gpui::test]
fn themes_popover_cli_tool_protected_states_and_copy(cx: &mut TestAppContext) {
    use crate::cli_tool::{
        self, test_support::FakeCliEnv, AppInstall, CliOwner, CliState, CliToolCenter,
        CARGO_UPGRADE_COMMAND, HOMEBREW_UPGRADE_COMMAND,
    };
    use crate::views::themes_popover::{SettingsSection, ThemesPopover};
    use semver::Version;
    use std::sync::Arc;

    let _lock = crate::platform::motion_switch_lock();
    let _config = TestConfigFolder::new();

    let root = std::env::temp_dir().join(format!("und-popover-cli-prot-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let bundle = root.join("Applications/und.app");
    let bundled_cli = bundle.join("Contents/MacOS/und");
    std::fs::create_dir_all(bundled_cli.parent().unwrap()).unwrap();
    std::fs::write(&bundled_cli, "und 0.2.2\n").unwrap();

    let install = AppInstall::MacApp {
        bundle,
        bundled_cli,
    };
    let current = Version::new(0, 2, 2);

    cx.update(|cx| {
        let _ = crate::assets::load_bundled_fonts(cx);
        cx.set_global(ThemeStore::new(
            AppSettings {
                less_motion: true,
                ..AppSettings::default()
            },
            ThemeMode::Dark,
            false,
        ));
    });

    // 1. OutOfDate (Homebrew) -> NO Update button, renders brew upgrade und + Copy.
    let brew_dir = root.join("opt/homebrew/bin");
    std::fs::create_dir_all(&brew_dir).unwrap();
    std::fs::write(brew_dir.join("und"), "und 0.2.1\n").unwrap();
    let mut brew_env = FakeCliEnv::new("macos", &root.join("brew-case"));
    brew_env.path_dirs.push(brew_dir);
    cx.update(|cx| {
        cx.set_global(CliToolCenter::with(
            install.clone(),
            Arc::new(brew_env),
            current.clone(),
        ));
        cli_tool::refresh(cx);
    });
    cx.run_until_parked();
    let (_win1, wcx) =
        cx.add_window_view(|_, _| ThemesPopover::in_section(SettingsSection::General));
    wcx.simulate_resize(gpui::size(gpui::px(600.0), gpui::px(600.0)));
    step(wcx);
    wcx.update(|_, cx| {
        let cli = cx.global::<CliToolCenter>();
        assert_eq!(
            cli.status_line(),
            "the command line tool is 0.2.1 and 0.2.2 is ready"
        );
        assert!(matches!(
            cli.state,
            CliState::OutOfDate {
                found: cli_tool::FoundCli {
                    owner: CliOwner::Homebrew,
                    ..
                },
                can_update: false,
                ..
            }
        ));
    });
    assert!(wcx.debug_bounds("cli-tool-update").is_none());
    let copy_bounds = wcx.debug_bounds("cli-tool-copy").expect("Copy button");
    wcx.simulate_click(copy_bounds.center(), Modifiers::none());
    step(wcx);
    assert_eq!(
        wcx.read_from_clipboard().and_then(|item| item.text()),
        Some(HOMEBREW_UPGRADE_COMMAND.to_string())
    );

    // 2. OutOfDate (Cargo) -> NO Update button, renders cargo install und-cli + Copy.
    let cargo_env = FakeCliEnv::new("macos", &root.join("cargo-case"));
    let cargo_bin = cargo_env.cargo_home.join("bin/und");
    std::fs::create_dir_all(cargo_bin.parent().unwrap()).unwrap();
    std::fs::write(&cargo_bin, "und 0.2.1\n").unwrap();
    cx.update(|cx| {
        cx.set_global(CliToolCenter::with(
            install.clone(),
            Arc::new(cargo_env),
            current.clone(),
        ));
        cli_tool::refresh(cx);
    });
    cx.run_until_parked();
    let (_win2, wcx) =
        cx.add_window_view(|_, _| ThemesPopover::in_section(SettingsSection::General));
    wcx.simulate_resize(gpui::size(gpui::px(600.0), gpui::px(600.0)));
    step(wcx);
    assert!(wcx.debug_bounds("cli-tool-update").is_none());
    let copy_bounds = wcx.debug_bounds("cli-tool-copy").expect("Copy button");
    wcx.simulate_click(copy_bounds.center(), Modifiers::none());
    step(wcx);
    assert_eq!(
        wcx.read_from_clipboard().and_then(|item| item.text()),
        Some(CARGO_UPGRADE_COMMAND.to_string())
    );

    // 3. OtherBinary -> no Install/Update/Remove button, never touched.
    let other_env = FakeCliEnv::new("macos", &root.join("other-case"));
    let other_bin = other_env.home.join(".local/bin/und");
    std::fs::create_dir_all(other_bin.parent().unwrap()).unwrap();
    std::fs::write(&other_bin, "something-else 1.0\n").unwrap();
    cx.update(|cx| {
        cx.set_global(CliToolCenter::with(
            install.clone(),
            Arc::new(other_env),
            current.clone(),
        ));
        cli_tool::refresh(cx);
    });
    cx.run_until_parked();
    let (_win3, wcx) =
        cx.add_window_view(|_, _| ThemesPopover::in_section(SettingsSection::General));
    wcx.simulate_resize(gpui::size(gpui::px(600.0), gpui::px(600.0)));
    step(wcx);
    wcx.update(|_, cx| {
        assert_eq!(
            cx.global::<CliToolCenter>().status_line(),
            "another program on your computer is already named und"
        );
    });
    assert!(wcx.debug_bounds("cli-tool-install").is_none());
    assert!(wcx.debug_bounds("cli-tool-update").is_none());
    assert!(wcx.debug_bounds("cli-tool-remove").is_none());

    // 4. DMG / AppTranslocation refusal shows cli-tool-error on click.
    let mut dmg_env = FakeCliEnv::new("macos", &root.join("dmg-case"));
    dmg_env.force_dmg_or_translocated = true;
    cx.update(|cx| {
        cx.set_global(CliToolCenter::with(install, Arc::new(dmg_env), current));
        cli_tool::refresh(cx);
    });
    cx.run_until_parked();
    let (_win4, wcx) =
        cx.add_window_view(|_, _| ThemesPopover::in_section(SettingsSection::General));
    wcx.simulate_resize(gpui::size(gpui::px(600.0), gpui::px(600.0)));
    step(wcx);
    let install_bounds = wcx
        .debug_bounds("cli-tool-install")
        .expect("Install button");
    wcx.simulate_click(install_bounds.center(), Modifiers::none());
    step(wcx);
    wcx.run_until_parked();
    step(wcx);
    assert!(wcx.debug_bounds("cli-tool-error").is_some());
    wcx.update(|_, cx| {
        let err = cx.global::<CliToolCenter>().error.as_deref().unwrap_or("");
        assert!(err.contains("move und to Applications"), "{err}");
    });

    let _ = std::fs::remove_dir_all(&root);
}

/// Opening Settings refreshes CLI status and every CLI button is reachable
/// with keyboard navigation in `ShellWindow`.
#[cfg(unix)]
#[gpui::test]
fn settings_keyboard_navigates_cli_tool_and_refreshes_on_open(cx: &mut TestAppContext) {
    use crate::cli_tool::{
        test_support::FakeCliEnv, AppInstall, CliState, CliToolCenter, LOCAL_BIN_PATH_COMMAND,
    };
    use crate::views::themes_popover::{Pick, SettingsSection};
    use semver::Version;
    use std::sync::Arc;

    let _lock = crate::platform::motion_switch_lock();
    let _config = TestConfigFolder::new();
    let project = SampleProject::with_a_change("cli-keys");
    let (window, cx) = open_window(&project, true, cx);

    let root = std::env::temp_dir().join(format!("und-shell-cli-keys-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let bundle = root.join("Applications/und.app");
    let bundled_cli = bundle.join("Contents/MacOS/und");
    std::fs::create_dir_all(bundled_cli.parent().unwrap()).unwrap();
    std::fs::write(&bundled_cli, "und 0.2.2\n").unwrap();

    let env = Arc::new(FakeCliEnv::new("macos", &root));
    cx.update(|_, cx| {
        cx.set_global(agent_view::FoundAgents(Some(Vec::new())));
        cx.set_global(CliToolCenter::with(
            AppInstall::MacApp {
                bundle,
                bundled_cli: bundled_cli.clone(),
            },
            env.clone(),
            Version::new(0, 2, 2),
        ));
    });

    // Opening Settings triggers refresh from Checking -> NotInstalled.
    cx.simulate_keystrokes("secondary-,");
    step(cx);
    cx.run_until_parked();
    step(cx);
    assert!(settings_open(&window, cx));
    cx.update(|_, cx| {
        assert!(matches!(
            cx.global::<CliToolCenter>().state,
            CliState::NotInstalled { can_install: true }
        ));
    });

    // Switch to the General section, then navigate with arrow keys to Install and press Enter.
    reach(Pick::Section(SettingsSection::General), &window, cx);
    cx.simulate_keystrokes("enter");
    step(cx);
    reach(Pick::CliInstall, &window, cx);
    cx.simulate_keystrokes("enter");
    step(cx);
    cx.run_until_parked();
    step(cx);
    assert_eq!(
        std::fs::read_link(env.home.join(".local/bin/und")).unwrap(),
        bundled_cli
    );

    // Navigate to Copy and press Enter -> copies PATH export command.
    reach(Pick::CliCopy, &window, cx);
    cx.simulate_keystrokes("enter");
    step(cx);
    assert_eq!(
        cx.read_from_clipboard().and_then(|item| item.text()),
        Some(LOCAL_BIN_PATH_COMMAND.to_string())
    );

    // Navigate to Remove and press Space -> removes symlink.
    reach(Pick::CliRemove, &window, cx);
    cx.simulate_keystrokes("space");
    step(cx);
    cx.run_until_parked();
    step(cx);
    assert!(std::fs::symlink_metadata(env.home.join(".local/bin/und")).is_err());

    let _ = std::fs::remove_dir_all(&root);
}

/// Issue #598: Ways In Way 1 reflects saved / stopped-early / out-of-date
/// states (opening B3/B6 cleanly without burning tokens on 1 click), and
/// `RecentProject.explain_progress` stays in sync across stop-early,
/// continue finish, and start-fresh.
#[gpui::test]
fn ways_in_and_recent_progress_track_saved_paused_out_of_date_and_fresh(cx: &mut TestAppContext) {
    use crate::canvas::parts_explain::fake::{self, Step as Does, KEYS};
    use crate::canvas::ways_in::WayOne;
    use crate::theme::{AgentChoice, SpendRule};

    let _config = TestConfigFolder::new();
    let project = SampleProject::fixture_webapp("ways-in-saved-progress");
    let agent_dir = project.root.with_extension("agent-598");
    let _ = std::fs::remove_dir_all(&agent_dir);
    std::fs::create_dir_all(&agent_dir).unwrap();
    let gate1 = agent_dir.join("go-1");
    let gate2 = agent_dir.join("go-2");
    let fake_cmd = fake::agent(
        &agent_dir,
        &[Does::Answer],
        &[
            (KEYS[0], vec![Does::Answer]),
            (KEYS[1], vec![Does::WaitFor(gate1.clone()), Does::Answer]),
            (KEYS[2], vec![Does::WaitFor(gate2.clone()), Does::Answer]),
        ],
    );
    let und_core::agents::AgentCommand::Other(words) = fake_cmd else {
        panic!("expected custom command");
    };

    let (window, cx) = open_window(&project, true, cx);
    cx.update(|_, cx| {
        cx.set_global(agent_view::FoundAgents(Some(Vec::new())));
        let store = cx.global_mut::<ThemeStore>();
        store.set_agent(AgentChoice::Command(words.clone()));
        store.set_spend(SpendRule::GoAhead);
    });
    step(cx);

    let root = window.read_with(cx, |w, _| w.project.as_ref().unwrap().root.clone());
    let recent_progress = |cx: &mut VisualTestContext| {
        cx.update(|_, cx| {
            cx.global::<ThemeStore>()
                .settings
                .recent_projects
                .iter()
                .find(|item| item.path == root)
                .map(|item| item.explain_progress)
        })
    };

    // 1. Unexplained project starts as WayOne::Unexplained and ExplainProgress::None.
    assert!(matches!(
        window.read_with(cx, |w, cx| w.way_one_now(cx)),
        WayOne::Unexplained { .. }
    ));
    assert_eq!(recent_progress(cx), Some(ExplainProgress::None));

    // Start explain and stop early after feature 0 is saved.
    cx.simulate_keystrokes("1");
    wait_long(&window, cx, "first feature stored", |w| {
        w.parts.shows_by_feature()
            && w.parts
                .mode_now()
                .run
                .is_some_and(|run| run.done.contains(&KEYS[0].to_string()))
    });
    cx.simulate_keystrokes("escape");
    wait_long(&window, cx, "stopped run lands on B3", |w| {
        w.parts.explain.is_none() && w.parts.shows_by_feature()
    });
    assert_eq!(recent_progress(cx), Some(ExplainProgress::Paused));

    // 2. Reopening shows WayOne::StoppedEarly with Finish explaining; pressing 1 opens B3
    //    without starting an agent run (never burns tokens on 1 click).
    window.update(cx, |w, cx| w.start_scan(project.path().to_path_buf(), cx));
    wait_for(&window, cx, "reopened on ways_in", |w| w.ways_in.is_some());
    step(cx);
    assert_eq!(
        window.read_with(cx, |w, cx| w.way_one_now(cx)),
        WayOne::StoppedEarly {
            done: 1,
            missing: 2,
            can_continue: true,
        }
    );
    // Turning the agent off falls back to can_continue: false ("Open saved map").
    cx.update(|_, cx| {
        cx.global_mut::<ThemeStore>().set_agent(AgentChoice::Off);
    });
    step(cx);
    assert_eq!(
        window.read_with(cx, |w, cx| w.way_one_now(cx)),
        WayOne::StoppedEarly {
            done: 1,
            missing: 2,
            can_continue: false,
        }
    );
    cx.update(|_, cx| {
        cx.global_mut::<ThemeStore>()
            .set_agent(AgentChoice::Command(words.clone()));
    });
    step(cx);
    cx.simulate_keystrokes("1");
    wait_for(&window, cx, "way 1 opens saved B3", |w| {
        w.ways_in.is_none() && w.parts.shows_by_feature()
    });
    assert!(
        window.read_with(cx, |w, _| w.parts.explain.is_none()),
        "Finish explaining on ways_in opens B3 instead of burning tokens immediately"
    );

    // 3. Finishing the missing ways updates recent progress to Saved and shows "saved in this project".
    std::fs::write(&gate1, "").unwrap();
    std::fs::write(&gate2, "").unwrap();
    window.update(cx, |w, cx| assert!(w.start_continue(cx)));
    wait_long(&window, cx, "continue finishes cleanly", |w| {
        w.parts.explain.is_none()
            && w.parts.shows_by_feature()
            && w.parts.stopped_missing_ways().is_empty()
    });
    assert_eq!(recent_progress(cx), Some(ExplainProgress::Saved));
    assert!(window.read_with(cx, |w, _| w.parts.just_saved));

    // Reopening shows WayOne::Saved and does not repeat "saved in this project".
    window.update(cx, |w, cx| w.start_scan(project.path().to_path_buf(), cx));
    wait_for(&window, cx, "reopened after complete explain", |w| {
        w.ways_in.is_some()
    });
    step(cx);
    assert_eq!(
        window.read_with(cx, |w, cx| w.way_one_now(cx)),
        WayOne::Saved { features: 3 }
    );
    assert!(!window.read_with(cx, |w, _| w.parts.just_saved));

    // 4. Editing a source file makes features stale: ways_in shows WayOne::OutOfDate
    //    and pressing 1 opens B6.
    cx.update(|_, cx| {
        cx.global_mut::<ThemeStore>()
            .set_spend(SpendRule::AskEveryTime);
    });
    let api_file = project.root.join("src/api.ts");
    let mut contents = std::fs::read_to_string(&api_file).unwrap();
    contents.push_str("\nexport const touchedFor598 = true;\n");
    std::fs::write(&api_file, contents).unwrap();
    window.update(cx, |w, cx| w.start_scan(project.path().to_path_buf(), cx));
    wait_for(&window, cx, "reopened with stale file", |w| {
        w.ways_in.is_some() && w.parts.pending_out_of_date().is_some()
    });
    step(cx);
    assert!(matches!(
        window.read_with(cx, |w, cx| w.way_one_now(cx)),
        WayOne::OutOfDate { count } if count >= 1
    ));
    cx.simulate_keystrokes("1");
    wait_for(&window, cx, "way 1 opens B6 out-of-date", |w| {
        w.ways_in.is_none() && w.parts.shows_by_feature() && w.parts.active_out_of_date().is_some()
    });

    // 5. Starting fresh clears ExplainProgress back to None.
    window.update(cx, |w, cx| w.start_fresh_map(&root, cx));
    wait_for(&window, cx, "start_fresh reload completes", |w| {
        !w.map_reloading
    });
    assert_eq!(recent_progress(cx), Some(ExplainProgress::None));

    let _ = std::fs::remove_dir_all(&agent_dir);
}

/// Issue #598: While an agent runs over the building view (no server yet),
/// the building headline includes the quiet save-progress sub-line.
#[gpui::test]
fn building_explain_running_shows_save_progress_subline(cx: &mut TestAppContext) {
    use crate::canvas::parts_explain::fake::{self, Step as Does};
    use crate::theme::{AgentChoice, SpendRule};

    let _config = TestConfigFolder::new();
    let project = SampleProject::new("building-running-subline");
    let agent_dir = project.root.with_extension("agent-building-598");
    let _ = std::fs::remove_dir_all(&agent_dir);
    std::fs::create_dir_all(&agent_dir).unwrap();
    let gate = agent_dir.join("go-task-a");
    let fake_cmd = fake::agent(
        &agent_dir,
        &[Does::WaitFor(gate.clone()), Does::Answer],
        &[],
    );
    let und_core::agents::AgentCommand::Other(words) = fake_cmd else {
        panic!("expected custom command");
    };

    let (window, cx) = open_window(&project, true, cx);
    cx.update(|_, cx| {
        cx.set_global(agent_view::FoundAgents(Some(Vec::new())));
        let store = cx.global_mut::<ThemeStore>();
        store.set_agent(AgentChoice::Command(words));
        store.set_spend(SpendRule::AskEveryTime);
    });
    step(cx);

    // Way 1 opens the B1 offer on the bespoke 3D picture: no running sub-line yet.
    cx.simulate_keystrokes("1");
    wait_for(&window, cx, "offer shows on bespoke picture", |w| {
        w.ways_in.is_none() && w.parts.explain.is_some()
    });
    step(cx);
    assert!(shows_parts(&window, cx));
    assert!(window.read_with(cx, |w, _| w
        .parts
        .explain
        .as_ref()
        .is_some_and(|r| r.step == crate::canvas::parts_explain::Step::Offer)));

    // Confirming starts Step::Running on the bespoke 3D picture.
    cx.simulate_keystrokes("enter");
    wait_for(&window, cx, "explain run is active", |w| {
        w.parts
            .explain
            .as_ref()
            .is_some_and(|run| run.step == crate::canvas::parts_explain::Step::Running)
    });
    step(cx);
    assert!(cx.debug_bounds("canvas-mode-parts").is_some());
    assert!(cx.debug_bounds("canvas-mode-stack").is_none());

    // Stop cleanly before dropping.
    cx.simulate_keystrokes("escape");
    wait_long(&window, cx, "explain run stops cleanly", |w| {
        w.parts.explain.is_none()
    });
    let _ = std::fs::remove_dir_all(&agent_dir);
}

#[gpui::test]
fn agent_logo_pill_opens_agents_section_and_glints_on_hover(cx: &mut TestAppContext) {
    use crate::views::themes_popover::SettingsSection;

    let _lock = crate::platform::motion_switch_lock();
    let _config = TestConfigFolder::new();
    let project = SampleProject::with_a_change("agent-pill-click");
    let (window, cx) = open_window(&project, false, cx);

    let claude = und_core::agents::Found {
        agent: und_core::agents::known("claude").unwrap(),
        path: PathBuf::from("/usr/local/bin/claude"),
        version: Some("1.0.0".to_string()),
    };
    cx.update(|_, cx| {
        cx.set_global(agent_view::FoundAgents(Some(vec![claude])));
        cx.update_global::<ThemeStore, _>(|store, _| store.set_less_motion(false));
    });
    step(cx);

    // Clicking the top-bar Agent Logo pill opens Settings directly to `ai & agents`.
    let pill_bounds = cx
        .debug_bounds("toolbar-agent-pill")
        .expect("agent logo pill should be rendered in toolbar");
    cx.simulate_click(pill_bounds.center(), Modifiers::none());
    step(cx);
    assert!(settings_open(&window, cx));
    assert_eq!(
        window.read_with(cx, |w, cx| w.themes_popover.read(cx).active_section()),
        SettingsSection::Agents
    );
    assert!(cx.debug_bounds("settings-agents-refresh").is_some());

    // Clicking the pill again closes Settings.
    cx.simulate_click(pill_bounds.center(), Modifiers::none());
    wait_for(&window, cx, "clicking pill again closes settings", |w| {
        !w.themes_open
    });

    // Hovering a colored (Ready) logo triggers a one-shot metallic glint when motion is enabled.
    let before_gen = window.read_with(cx, |w, _| w.agent_shine_gen);
    window.update(cx, |w, cx| w.on_agent_pill_hover(true, cx));
    step(cx);
    let after_gen = window.read_with(cx, |w, _| w.agent_shine_gen);
    assert!(
        after_gen > before_gen,
        "hovering colored agent pill should trigger metallic glint"
    );
    assert!(window.read_with(cx, |w, _| w.agent_pill_hovered));

    // Under less_motion, hovering never bumps shine_gen.
    window.update(cx, |w, cx| {
        w.on_agent_pill_hover(false, cx);
        w.agent_last_hover_glint = None;
    });
    cx.update(|_, cx| {
        cx.update_global::<ThemeStore, _>(|store, _| store.set_less_motion(true));
    });
    step(cx);
    let rm_before = window.read_with(cx, |w, _| w.agent_shine_gen);
    window.update(cx, |w, cx| w.on_agent_pill_hover(true, cx));
    step(cx);
    assert_eq!(
        window.read_with(cx, |w, _| w.agent_shine_gen),
        rm_before,
        "reduce_motion must never trigger shine animations"
    );
}

#[gpui::test]
fn jump_to_file_sets_clear_notice_when_missing_on_disk_or_map(cx: &mut TestAppContext) {
    let _lock = crate::platform::motion_switch_lock();
    let _config = TestConfigFolder::new();
    let project = SampleProject::with_a_change("jump-missing-notice");
    let (window, cx) = open_window(&project, false, cx);

    // 1. Missing from the graph entirely -> switches to Map and sets notice instead of silence.
    window.update_in(cx, |w, window, cx| {
        w.select_tab(ActiveTab::Story, cx);
        w.jump_to_file("does/not/exist.rs".to_string(), window, cx);
    });
    step(cx);
    window.read_with(cx, |w, _| {
        let proj = w.project.as_ref().unwrap();
        assert_eq!(proj.active_tab, ActiveTab::Map);
        let notice = proj.notice_message.as_deref().unwrap_or("");
        assert!(
            notice.contains("does/not/exist.rs"),
            "expected notice naming missing file, got {notice:?}"
        );
    });

    // 2. Present in graph but deleted from disk -> selects it and sets notice instead of silence.
    let victim = window.read_with(cx, |w, _| {
        w.project
            .as_ref()
            .unwrap()
            .index
            .nodes()
            .iter()
            .find(|n| n.kind == und_core::model::NodeKind::File)
            .map(|n| n.id.clone())
            .expect("at least one file node")
    });
    let _ = std::fs::remove_file(project.root.join(&victim));
    window.update_in(cx, |w, window, cx| {
        w.cached_proof = None;
        w.jump_to_file(victim.clone(), window, cx);
    });
    step(cx);
    window.read_with(cx, |w, _| {
        let proj = w.project.as_ref().unwrap();
        assert_eq!(proj.selected_file_id.as_deref(), Some(victim.as_str()));
        let notice = proj.notice_message.as_deref().unwrap_or("");
        assert!(
            notice.contains(&victim),
            "expected notice when file missing on disk, got {notice:?}"
        );
    });
}

#[gpui::test]
fn quiz_marks_highlights_correct_answer_block_not_wrong_guess(cx: &mut TestAppContext) {
    let _lock = crate::platform::motion_switch_lock();
    let _config = TestConfigFolder::new();
    let project = SampleProject::with_a_change("quiz-correct-highlight");
    let (window, cx) = open_window(&project, false, cx);

    window.update(cx, |w, cx| {
        w.select_tab(ActiveTab::Quiz, cx);
    });
    step(cx);

    let (wrong_idx, correct_file) = window.read_with(cx, |w, _| {
        let proj = w.project.as_ref().unwrap();
        let q = proj.quiz.current_question().expect("quiz question");
        let wrong = (0..q.choices.len())
            .find(|&i| i != q.answer)
            .expect("wrong choice");
        let right_choice = &q.choices[q.answer];
        let right_file = right_choice
            .file
            .clone()
            .or_else(|| crate::state::resolve_node_file_id(&proj.index, &right_choice.id))
            .expect("right file");
        (wrong, right_file)
    });

    // Pick wrong choice, then show answer -> StackMarks.selected must be the RIGHT block!
    window.update(cx, |w, cx| {
        let proj = w.project.as_mut().unwrap();
        assert!(proj.quiz.pick_choice(&proj.index, wrong_idx));
        assert!(proj.quiz.show_answer(&proj.index));
        cx.notify();
    });
    step(cx);

    window.read_with(cx, |w, _| {
        let proj = w.project.as_ref().unwrap();
        let scene = und_core::layout_stack::build_stack(&proj.index, None, 40);
        let marks = quiz_marks(&proj.quiz, &proj.index, &scene);
        let expected_right_block = block_of(&scene, &proj.index, &correct_file);
        assert_eq!(
            marks.selected, expected_right_block,
            "answered quiz must highlight the correct answer block, not the wrong guess"
        );
    });
}

#[gpui::test]
fn live_mcp_session_and_antigravity_env_update_top_bar_and_settings(cx: &mut TestAppContext) {
    let _lock = crate::platform::motion_switch_lock();
    let _config = TestConfigFolder::new();
    let project = SampleProject::with_a_change("mcp-live-bridge");
    let (window, cx) = open_window(&project, false, cx);

    // 1. Antigravity CLI + MCP config present -> Ready even with no Claude/Codex.
    cx.update(|_, cx| {
        cx.set_global(agent_view::FoundAgents(Some(Vec::new())));
        cx.set_global(agent_view::AgentEnvironment {
            antigravity_installed: true,
            mcp_configured: und_core::agent_status::McpConfigured {
                claude: false,
                codex: false,
                antigravity: true,
            },
            live_sessions: Vec::new(),
            project_root: Some(project.root.clone()),
        });
    });
    step(cx);
    let snap = window.read_with(cx, |w, cx| w.agent_snapshot(cx));
    assert_eq!(
        snap.active_brand,
        crate::views::agent_logo::AgentBrand::Antigravity
    );
    assert_eq!(snap.active_state, AgentBadgeState::Ready);

    // 2. Live MCP session for this project transitions to Connected, then Working.
    let mut live = und_core::agent_status::LiveMcpSession {
        session: und_core::agent_status::McpSession {
            pid: std::process::id(),
            started_ms: 1_000,
            last_seen_ms: 1_000,
            client_name: "antigravity".to_string(),
            project_root: project.root.to_string_lossy().into_owned(),
        },
        brand: und_core::agent_status::AgentBrand::Antigravity,
        project_match: true,
        working_now: false,
    };
    window.update(cx, |w, cx| {
        w.live_mcp_sessions = vec![live.clone()];
        cx.notify();
    });
    step(cx);
    let snap = window.read_with(cx, |w, cx| w.agent_snapshot(cx));
    assert_eq!(snap.active_state, AgentBadgeState::Connected);
    assert_eq!(snap.hover_label(), "antigravity · connected");

    live.working_now = true;
    window.update(cx, |w, cx| {
        w.live_mcp_sessions = vec![live];
        w.open_settings(SettingsSection::Agents, cx);
    });
    step(cx);
    let snap = window.read_with(cx, |w, cx| w.agent_snapshot(cx));
    assert_eq!(snap.active_state, AgentBadgeState::Working);
    assert_eq!(snap.hover_label(), "antigravity · working");
    assert!(
        cx.debug_bounds("agent-brand-action-antigravity").is_some(),
        "Antigravity row should render in Settings ai & agents"
    );
}

#[gpui::test]
fn jump_to_file_on_parts_project_focuses_block_and_opens_code_sheet(cx: &mut TestAppContext) {
    let _lock = crate::platform::motion_switch_lock();
    let _config = TestConfigFolder::new();
    let project = SampleProject::fixture_webapp("jump-parts-focus");
    let (window, cx) = open_window(&project, false, cx);

    let file_id = window.read_with(cx, |w, _| {
        assert!(w.shows_parts(), "webapp fixture should show Parts map");
        let root = &w.project.as_ref().unwrap().root;
        let pic = w.parts.picture(root).expect("parts picture");
        pic.words
            .file_ids
            .iter()
            .flatten()
            .find(|id| !id.is_empty())
            .cloned()
            .expect("at least one file in parts picture")
    });

    window.update_in(cx, |w, window, cx| {
        w.select_tab(ActiveTab::Story, cx);
        w.jump_to_file(file_id.clone(), window, cx);
    });
    step(cx);

    window.read_with(cx, |w, _| {
        let proj = w.project.as_ref().unwrap();
        assert_eq!(proj.active_tab, ActiveTab::Map);
        assert_eq!(proj.selected_file_id.as_deref(), Some(file_id.as_str()));
        assert!(
            w.parts_code_sheet,
            "code sheet should open over Parts map after Story file jump"
        );
        assert!(
            matches!(
                w.parts.selected,
                Some(crate::canvas::parts_frame::Target::Block(_))
            ) || w.parts.edit.block.is_some(),
            "Parts 3D map should focus the jumped-to file's block"
        );
    });
}

#[gpui::test]
fn ux_overhaul_layout_geometry_invariants(cx: &mut TestAppContext) {
    let _lock = crate::platform::motion_switch_lock();
    let _config = TestConfigFolder::new();
    let project = SampleProject::with_a_change("ux-layout-audit");
    let (window, cx) = open_window(&project, false, cx);
    cx.simulate_resize(gpui::size(px(1280.0), px(800.0)));
    step(cx);

    let claude = und_core::agents::Found {
        agent: und_core::agents::known("claude").unwrap(),
        path: PathBuf::from("/usr/local/bin/claude"),
        version: Some("1.0.0".to_string()),
    };
    cx.update(|_, cx| {
        cx.set_global(agent_view::FoundAgents(Some(vec![claude])));
        cx.set_global(agent_view::AgentEnvironment {
            antigravity_installed: true,
            mcp_configured: und_core::agent_status::McpConfigured {
                claude: true,
                codex: false,
                antigravity: true,
            },
            live_sessions: Vec::new(),
            project_root: Some(project.root.clone()),
        });
    });
    step(cx);

    // 1. Topbar geometry: resting vs hovered Agent Logo pill at 1280x800.
    let tabs_rest = cx.debug_bounds("toolbar-tabs-capsule").expect("tabs");
    let pill_rest = cx.debug_bounds("toolbar-agent-pill").expect("agent pill");
    let find_rest = cx.debug_bounds("toolbar-find-btn").expect("find");
    let proj_rest = cx.debug_bounds("toolbar-projects-btn").expect("projects");
    let set_rest = cx.debug_bounds("titlebar-settings-btn").expect("settings");

    eprintln!(
        "TOPBAR 1280 REST: tabs={tabs_rest:?} pill={pill_rest:?} find={find_rest:?} proj={proj_rest:?} settings={set_rest:?}"
    );
    assert!((f32::from(pill_rest.size.height) - 32.0).abs() <= 0.5);
    assert!((f32::from(find_rest.size.height) - 32.0).abs() <= 0.5);
    assert!((f32::from(proj_rest.size.height) - 32.0).abs() <= 0.5);
    assert!((f32::from(set_rest.size.height) - 32.0).abs() <= 0.5);
    assert!((f32::from(pill_rest.origin.y) - f32::from(set_rest.origin.y)).abs() <= 0.5);

    // Hover agent pill (under reduce_motion so width snaps immediately to full hovered width).
    cx.update(|_, cx| {
        cx.update_global::<ThemeStore, _>(|store, _| store.set_less_motion(true));
    });
    window.update(cx, |w, cx| w.on_agent_pill_hover(true, cx));
    step(cx);
    let tabs_hov = cx.debug_bounds("toolbar-tabs-capsule").expect("tabs hov");
    let pill_hov = cx.debug_bounds("toolbar-agent-pill").expect("pill hov");
    let find_hov = cx.debug_bounds("toolbar-find-btn").expect("find hov");
    let proj_hov = cx.debug_bounds("toolbar-projects-btn").expect("proj hov");
    let set_hov = cx.debug_bounds("titlebar-settings-btn").expect("set hov");
    eprintln!(
        "TOPBAR 1280 HOV:  tabs={tabs_hov:?} pill={pill_hov:?} find={find_hov:?} proj={proj_hov:?} settings={set_hov:?}"
    );
    if !platform::uses_custom_window_controls() {
        assert!(
            f32::from(pill_hov.size.width) > f32::from(pill_rest.size.width) + 30.0,
            "hovered pill should expand at 1280px on macOS"
        );
    }
    assert!(
        (f32::from(find_hov.origin.x) - f32::from(find_rest.origin.x)).abs() <= 0.5,
        "Find button must not shift on agent pill hover"
    );
    assert!(
        (f32::from(proj_hov.origin.x) - f32::from(proj_rest.origin.x)).abs() <= 0.5,
        "Projects button must not shift on agent pill hover"
    );
    assert!(
        (f32::from(set_hov.origin.x) - f32::from(set_rest.origin.x)).abs() <= 0.5,
        "Settings button must not shift on agent pill hover"
    );
    let tabs_right = f32::from(tabs_hov.origin.x) + f32::from(tabs_hov.size.width);
    assert!(
        f32::from(pill_hov.origin.x) >= tabs_right + 4.0,
        "hovered agent pill must not touch center tabs capsule: pill.x={:?}, tabs.right={tabs_right}",
        pill_hov.origin.x
    );
    assert!(
        (f32::from(tabs_hov.origin.x) - f32::from(tabs_rest.origin.x)).abs() <= 0.5,
        "Center tabs capsule must not shift on agent pill hover (rest={:?}, hov={:?})",
        tabs_rest.origin.x,
        tabs_hov.origin.x
    );

    // At 1560px wide, every platform (including Linux/Windows custom controls)
    // expands the full hover status label cleanly without touching the tabs.
    cx.simulate_resize(gpui::size(px(1560.0), px(800.0)));
    step(cx);
    let tabs_wide = cx.debug_bounds("toolbar-tabs-capsule").expect("tabs wide");
    let pill_wide = cx.debug_bounds("toolbar-agent-pill").expect("pill wide");
    assert!(
        f32::from(pill_wide.size.width) > f32::from(pill_rest.size.width) + 80.0,
        "hovered pill should expand full label at 1560px"
    );
    assert!(
        f32::from(pill_wide.origin.x)
            >= f32::from(tabs_wide.origin.x) + f32::from(tabs_wide.size.width) + 4.0,
        "wide hovered pill must stay clear of center tabs"
    );
    cx.simulate_resize(gpui::size(px(1280.0), px(800.0)));
    window.update(cx, |w, cx| w.on_agent_pill_hover(false, cx));

    // 2. Settings: ai & agents row heights and alignment inside Settings card.
    window.update(cx, |w, cx| w.open_settings(SettingsSection::Agents, cx));
    step(cx);
    let card = cx.debug_bounds("settings-card").expect("card");
    let r_claude = cx
        .debug_bounds("agent-brand-row-claude")
        .expect("claude row");
    let r_codex = cx.debug_bounds("agent-brand-row-codex").expect("codex row");
    let r_agy = cx
        .debug_bounds("agent-brand-row-antigravity")
        .expect("agy row");
    eprintln!("SETTINGS AGENTS: card={card:?} claude={r_claude:?} codex={r_codex:?} agy={r_agy:?}");
    assert!((f32::from(r_claude.size.height) - f32::from(r_codex.size.height)).abs() <= 0.5);
    assert!((f32::from(r_codex.size.height) - f32::from(r_agy.size.height)).abs() <= 0.5);
    assert!((f32::from(r_claude.origin.x) - f32::from(r_codex.origin.x)).abs() <= 0.5);
    assert!((f32::from(r_codex.origin.x) - f32::from(r_agy.origin.x)).abs() <= 0.5);

    // 3. Settings: themes (`motion`) & general (`sounds` + stacked `open code in`) alignment.
    window.update(cx, |w, cx| w.open_settings(SettingsSection::Themes, cx));
    step(cx);
    let row_motion = cx.debug_bounds("settings-row-motion").expect("motion row");

    window.update(cx, |w, cx| w.open_settings(SettingsSection::General, cx));
    step(cx);
    let card_g = cx.debug_bounds("settings-card").expect("card general");
    let row_sounds = cx.debug_bounds("settings-row-sounds").expect("sounds row");
    let row_editor = cx.debug_bounds("settings-row-editor").expect("editor row");
    let last_editor = cx
        .debug_bounds("settings-editor-last-pill")
        .expect("last editor pill");
    eprintln!(
        "SETTINGS GENERAL: card={card_g:?} motion={row_motion:?} sounds={row_sounds:?} editor={row_editor:?} last_editor={last_editor:?}"
    );
    let card_right = f32::from(card_g.origin.x) + f32::from(card_g.size.width);
    let last_pill_right = f32::from(last_editor.origin.x) + f32::from(last_editor.size.width);
    assert!(
        last_pill_right <= card_right - 12.0,
        "editor pills overflowed Settings card: pill right={last_pill_right}, card right={card_right}"
    );
    assert!(
        (f32::from(row_motion.size.height) - f32::from(row_sounds.size.height)).abs() <= 1.0,
        "motion row ({:?}) and sounds row ({:?}) must have equal height",
        row_motion.size.height,
        row_sounds.size.height
    );
    assert!(
        (f32::from(row_sounds.origin.x) - f32::from(row_editor.origin.x)).abs() <= 0.5,
        "sounds and editor rows must share a left edge"
    );
}

#[gpui::test]
fn bespoke_3d_parts_renders_across_all_tabs_for_webapp_and_plain_library(cx: &mut TestAppContext) {
    let _config = TestConfigFolder::new();
    for (label, project) in [
        (
            "webapp",
            SampleProject::web_app_and_server("bespoke-all-webapp"),
        ),
        (
            "plain-library",
            SampleProject::with_a_change("bespoke-all-lib"),
        ),
    ] {
        let (window, cx) = open_window(&project, true, cx);
        cx.simulate_keystrokes("escape");
        wait_for(&window, cx, "ways-in dismissed", |w| w.ways_in.is_none());

        // Map tab renders bespoke Parts, never Stack.
        step(cx);
        assert!(
            cx.debug_bounds("canvas-mode-parts").is_some(),
            "{label}: Map tab must render canvas-mode-parts"
        );
        assert!(
            cx.debug_bounds("canvas-mode-stack").is_none(),
            "{label}: Map tab must never render canvas-mode-stack"
        );

        // Story tab (all 6 stops) renders bespoke Parts, never Stack.
        cx.simulate_keystrokes("secondary-2");
        for stop_idx in 0..6 {
            step(cx);
            assert!(
                cx.debug_bounds("canvas-mode-parts").is_some(),
                "{label}: Story stop {stop_idx} must render canvas-mode-parts"
            );
            assert!(
                cx.debug_bounds("canvas-mode-stack").is_none(),
                "{label}: Story stop {stop_idx} must never render canvas-mode-stack"
            );
            if stop_idx < 5 {
                cx.simulate_keystrokes("right");
            }
        }

        // Quiz tab renders bespoke Parts with clickable A/B/C/D badges, never Stack.
        cx.simulate_keystrokes("secondary-3");
        step(cx);
        assert!(
            cx.debug_bounds("canvas-mode-parts").is_some(),
            "{label}: Quiz tab must render canvas-mode-parts"
        );
        assert!(
            cx.debug_bounds("canvas-mode-stack").is_none(),
            "{label}: Quiz tab must never render canvas-mode-stack"
        );
        assert!(
            window.read_with(cx, |w, _| {
                w.parts
                    .memo
                    .borrow()
                    .hits
                    .iter()
                    .any(|h| matches!(h.target, crate::canvas::parts_frame::Target::QuizChoice(_)))
            }),
            "{label}: Quiz tab draws clickable A/B/C/D badges on the bespoke 3D picture"
        );

        // Changes tab renders bespoke Parts, never Stack.
        cx.simulate_keystrokes("secondary-4");
        wait_for(&window, cx, "changes loaded", |w| {
            w.project.as_ref().is_some_and(|p| p.changes.loaded)
        });
        step(cx);
        assert!(
            cx.debug_bounds("canvas-mode-parts").is_some(),
            "{label}: Changes tab must render canvas-mode-parts"
        );
        assert!(
            cx.debug_bounds("canvas-mode-stack").is_none(),
            "{label}: Changes tab must never render canvas-mode-stack"
        );
    }
}

#[gpui::test]
fn track1_toolbar_overlay_switches_and_quiz_invariants(cx: &mut TestAppContext) {
    let _config = TestConfigFolder::new();
    let project = SampleProject::web_app_and_server("track1-ui-invariants");
    let (window, cx) = open_window(&project, true, cx);
    cx.simulate_keystrokes("escape");
    wait_for(&window, cx, "ways-in dismissed", |w| w.ways_in.is_none());
    step(cx);

    // 1. Top-left brand mark and project title must not overlap or collapse.
    let mark = cx
        .debug_bounds("toolbar-brand-mark")
        .expect("toolbar-brand-mark bounds");
    let text = cx
        .debug_bounds("toolbar-brand-text")
        .expect("toolbar-brand-text bounds");
    let tabs = cx
        .debug_bounds("toolbar-tabs-capsule")
        .expect("toolbar-tabs-capsule bounds");
    let mark_right = f32::from(mark.origin.x) + f32::from(mark.size.width);
    let text_left = f32::from(text.origin.x);
    let text_width = f32::from(text.size.width);
    let text_right = text_left + text_width;
    let tabs_left = f32::from(tabs.origin.x);
    assert!(
        mark_right + 8.0 <= text_left,
        "brand mark ({mark:?}) collides with project title ({text:?})"
    );
    assert!(
        text_width >= 40.0,
        "project title collapsed to {text_width:.1}px ({text:?})"
    );
    assert!(
        text_right <= tabs_left,
        "project title ({text:?}) collides with tabs capsule ({tabs:?})"
    );

    // 2. Unified 1-click toolbar overlay switching & active toggle.
    let search_btn = cx
        .debug_bounds("toolbar-find-btn")
        .expect("toolbar-find-btn")
        .center();
    let projects_btn = cx
        .debug_bounds("toolbar-projects-btn")
        .expect("toolbar-projects-btn")
        .center();
    let settings_btn = cx
        .debug_bounds("titlebar-settings-btn")
        .expect("titlebar-settings-btn")
        .center();

    // Open Find, switch directly to Projects in 1 click, then Settings in 1 click, then toggle Settings closed.
    cx.simulate_click(search_btn, Modifiers::none());
    step(cx);
    assert!(window.read_with(cx, |w, _| {
        w.project.as_ref().is_some_and(|p| p.search_open) && !w.search_closing
    }));

    cx.simulate_click(projects_btn, Modifiers::none());
    step(cx);
    assert!(window.read_with(cx, |w, _| w.projects_open && !w.projects_closing));
    assert!(window.read_with(cx, |w, _| {
        !w.project.as_ref().is_some_and(|p| p.search_open) || w.search_closing
    }));

    cx.simulate_click(settings_btn, Modifiers::none());
    step(cx);
    assert!(window.read_with(cx, |w, _| w.themes_open && !w.themes_closing));
    assert!(window.read_with(cx, |w, _| !w.projects_open || w.projects_closing));

    // 3. Settings unified Liquid Glass gliding indicators render cleanly.
    for sel in [
        "settings-nav-indicator",
        "settings-switch-track-mode-indicator",
        "settings-switch-track-motion-indicator",
    ] {
        let bounds = cx
            .debug_bounds(sel)
            .unwrap_or_else(|| panic!("missing {sel}"));
        assert!(
            f32::from(bounds.size.width) > 20.0 && f32::from(bounds.size.height) > 16.0,
            "{sel} has invalid bounds: {bounds:?}"
        );
    }

    // Clicking active Settings trigger toggles it closed.
    cx.simulate_click(settings_btn, Modifiers::none());
    step(cx);
    assert!(window.read_with(cx, |w, _| !w.themes_open || w.themes_closing));

    // 4. Quiz tab renders every choice badge cleanly and keeps 3D markers synced 1-to-1.
    cx.simulate_keystrokes("secondary-3");
    step(cx);
    let choice_count = window.read_with(cx, |w, _| {
        w.project
            .as_ref()
            .and_then(|p| p.quiz.current_question())
            .map_or(0, |q| q.choices.len())
    });
    assert!(
        choice_count >= 2,
        "expected quiz choices, got {choice_count}"
    );
    let sels = [
        "quiz-choice-letter-0",
        "quiz-choice-letter-1",
        "quiz-choice-letter-2",
        "quiz-choice-letter-3",
    ];
    for sel in &sels[..choice_count.min(4)] {
        let bounds = cx
            .debug_bounds(sel)
            .unwrap_or_else(|| panic!("missing {sel}"));
        assert!(
            f32::from(bounds.size.width) >= 24.0 && f32::from(bounds.size.height) >= 24.0,
            "{sel} has invalid bounds: {bounds:?}"
        );
    }
    let focus_choices = window.read_with(cx, |w, _| match w.parts.tab_focus.as_deref() {
        Some(crate::canvas::parts::TabFocus::Quiz(q)) => q.choices.len(),
        _ => 0,
    });
    assert_eq!(
        focus_choices, choice_count,
        "3D Quiz markers must stay synced 1-to-1 with sheet choices"
    );
}

#[gpui::test]
fn track2_full_canvas_story_ask_bar_and_concept_quiz(cx: &mut TestAppContext) {
    let _config = TestConfigFolder::new();
    let project = SampleProject::web_app_and_server("track2-story-ask");
    let (window, cx) = open_window(&project, true, cx);
    cx.simulate_keystrokes("escape");
    wait_for(&window, cx, "ways-in dismissed", |w| w.ways_in.is_none());
    step(cx);

    // 1. Ask trigger pill is visible on Map; clicking opens the floating Ask bar.
    let ask_trigger = cx
        .debug_bounds("ask-bar-trigger-btn")
        .expect("ask-bar-trigger-btn on Map")
        .center();
    cx.simulate_click(ask_trigger, Modifiers::none());
    step(cx);
    assert!(cx.debug_bounds("ask-bar-card").is_some());
    assert!(cx.debug_bounds("ask-bar-input").is_some());

    // Typing a question and clicking Ask without an agent shows a friendly fallback.
    window.update(cx, |w, cx| {
        w.ask_bar.query = "how does upload work?".to_string();
        w.submit_ask_question(cx);
    });
    step(cx);
    assert!(cx.debug_bounds("ask-bar-no-agent").is_some());
    assert!(cx.debug_bounds("ask-bar-open-settings-btn").is_some());

    // Clicking Close dismisses Ask cleanly.
    let close_bounds = cx
        .debug_bounds("ask-bar-close-btn")
        .expect("ask-bar-close-btn");
    let card_bounds = cx.debug_bounds("ask-bar-card").expect("ask-bar-card");
    cx.simulate_click(close_bounds.center(), Modifiers::none());
    cx.update(|w, _| w.refresh());
    step(cx);
    let still_open = window.read_with(cx, |w, _| w.ask_bar.open);
    assert!(
        !still_open && cx.debug_bounds("ask-bar-trigger-btn").is_some(),
        "still_open={still_open}, card={card_bounds:?}, close={close_bounds:?}"
    );

    // 2. Full-canvas 3D Story mode renders floating bar + top headline (NO 440px sidebar).
    cx.simulate_keystrokes("secondary-2");
    step(cx);
    step(cx);
    assert!(cx.debug_bounds("story-floating-bar").is_some());
    assert!(cx.debug_bounds("story-canvas-headline").is_some());
    assert!(cx.debug_bounds("story-ask-btn").is_some());
    assert!(cx.debug_bounds("story-explain-btn").is_some());
    let canvas_bounds = cx
        .debug_bounds("canvas-mode-parts")
        .expect("full-canvas 3D parts in Story");
    assert!(
        f32::from(canvas_bounds.size.width) > 900.0,
        "Story 3D canvas must be full-width, not squeezed by a 440px sidebar: {canvas_bounds:?}"
    );

    // 3. Interactive 3D in Story: clicking a 3D block opens the inline Liquid Glass popover.
    let block_center = window.read_with(cx, |w, _| {
        let origin = w.parts.memo.borrow().origin.expect("parts painted origin");
        w.parts
            .memo
            .borrow()
            .hits
            .iter()
            .find(|h| matches!(h.target, crate::canvas::parts_frame::Target::Block(_)))
            .map(|h| {
                point(
                    px(origin.x + h.area.origin.x + h.area.size.width / 2.0),
                    px(origin.y + h.area.origin.y + h.area.size.height / 2.0),
                )
            })
    });
    if let Some(pt) = block_center {
        cx.simulate_click(pt, Modifiers::none());
        step(cx);
        assert!(
            cx.debug_bounds("story-block-popover").is_some(),
            "clicking a 3D block in Story must open the inline Liquid Glass popover"
        );
    }

    // 4. Concept-aware Quiz works smoothly and keeps 3D badges synced.
    cx.simulate_keystrokes("secondary-3");
    step(cx);
    assert!(cx.debug_bounds("quiz-choice-letter-0").is_some());
    assert!(cx.debug_bounds("quiz-choice-letter-1").is_some());
}
