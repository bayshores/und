//! Following one command of a command-line tool from its sign into the
//! library (board A3, with board A2 for how a follow looks): the tests of
//! the frames, the keys and the panel, and the ignored tests that write
//! the stills and the clip.

use std::path::{Path, PathBuf};

use gpui::Hsla;

use crate::canvas::parts::{PartsPicture, PartsState, WayAt};
use crate::canvas::parts_commands::tests::{folder, picture_of};
use crate::canvas::parts_follow::{Following, StopOn, WaySource};
use crate::canvas::parts_frame::{
    build_frame, ActionKey, DrawOp, Frame, FrameInput, Measure, PartsColors, Target, Thing,
    FIRST_CAMERA,
};
use crate::canvas::parts_svg::{fonts_folder, to_svg, FontMeasure};
use crate::theme::ThemeTokens;

const WINDOW: (f32, f32) = (1424.0, 838.0);

fn colors() -> PartsColors {
    PartsColors::of(&ThemeTokens::static_noir())
}

/// The sample tool `fixtures/cli-rust`, opened in a state, with its
/// folder.
fn opened(picture: PartsPicture, root: &Path) -> PartsState {
    let mut state = PartsState::new();
    state.open(root, Some(picture));
    state
}

/// The frame of what `state` shows now, at time `t`, the picture beside
/// the reading panel while following.
fn frame_now(
    state: &PartsState,
    root: &Path,
    t: f32,
    reduce_motion: bool,
    measure: &dyn Measure,
) -> Frame {
    frame_in(state, root, WINDOW, t, reduce_motion, measure)
}

/// `frame_now` in a window of `window`.
fn frame_in(
    state: &PartsState,
    root: &Path,
    window: (f32, f32),
    t: f32,
    reduce_motion: bool,
    measure: &dyn Measure,
) -> Frame {
    let picture = state.picture(root).unwrap();
    let colors = colors();
    let room = room_in(state, window);
    build_frame(
        &FrameInput {
            scene: &picture.scene,
            words: &picture.words,
            camera: FIRST_CAMERA,
            colors: &colors,
            size: room,
            t,
            reduce_motion,
            pointer: None,
            press: None,
            follow: [None; 3],
            mode: state.mode_now().with(&picture, room.0, reduce_motion),
        },
        measure,
    )
}

/// The picture's room in `window`: all of it, also while following (the
/// code is in the tray, `parts_tray`).
fn room_in(_state: &PartsState, window: (f32, f32)) -> (f32, f32) {
    window
}

/// The step and the walk as if they began long ago: their motion is over.
fn settle(state: &mut PartsState) {
    if let Some(follow) = state.follow.as_mut() {
        let long_ago = crate::clock::now()
            .checked_sub(std::time::Duration::from_secs(30))
            .unwrap();
        follow.step_at = long_ago;
        follow.began = long_ago;
    }
}

/// The words of `what` in `frame`, in drawing order, as one line.
fn said(ops: &[DrawOp], what: Thing) -> String {
    ops.iter()
        .filter_map(|op| match op {
            DrawOp::Text { text, what: w, .. } | DrawOp::StyledLine { text, what: w, .. }
                if *w == what =>
            {
                Some(text.trim().to_string())
            }
            _ => None,
        })
        .collect::<Vec<_>>()
        .join(" ")
        .replace(" ,", ",")
}

/// The keys of the key row, in order.
fn keys(frame: &Frame) -> Vec<ActionKey> {
    frame
        .ops
        .iter()
        .filter_map(|op| match op {
            DrawOp::Button {
                what: Thing::Key(key),
                ..
            } => Some(*key),
            _ => None,
        })
        .collect()
}

/// The fill of flag `n`'s disc, and whether it has a ring.
fn flag_of(frame: &Frame, n: usize) -> Option<(Hsla, bool)> {
    let fill = frame.ops.iter().find_map(|op| match op {
        DrawOp::Ellipse { color, what, .. } if *what == Thing::Flag(n) => Some(*color),
        _ => None,
    })?;
    let ring = frame
        .ops
        .iter()
        .any(|op| matches!(op, DrawOp::Ring { what, .. } if *what == Thing::Flag(n)));
    Some((fill, ring))
}

/// `true` when `text` is written as the app talks: no colon, and no
/// capital outside code names, which are given.
fn in_the_apps_voice(text: &str, code: &[&str]) -> bool {
    let mut rest = text.to_string();
    for name in code {
        rest = rest.replace(name, "");
    }
    !rest.contains(':') && !rest.chars().any(char::is_uppercase)
}

#[test]
fn following_a_command_lights_its_stops_in_order_and_reads_their_code() {
    let root = folder("cli-rust");
    let picture = picture_of(&root, "cli-rust");
    let bridge = picture.first_way().expect("a command can be followed");
    let way = picture.ways[bridge].clone().unwrap();
    assert_eq!(way.source, WaySource::Command(bridge));
    assert!(way.title.starts_with("notes "), "{}", way.title);
    assert!(way.stops.len() >= 2, "the handler and the library");
    let colors = colors();
    let measure = FontMeasure::new(&fonts_folder());
    let mut state = opened(picture, &root);
    assert!(state.start_following(bridge));
    let names: Vec<&str> = way.stops.iter().map(|stop| stop.name.as_str()).collect();
    let mut code_names = names.clone();
    code_names.push(&way.title);
    for at in 0..way.stops.len() {
        settle(&mut state);
        let frame = frame_now(&state, &root, 30.0, true, &measure);
        // The stops light in order: passed ones green, this one white,
        // the ones ahead only outlined.
        for n in 0..way.stops.len() {
            let (fill, ring) = flag_of(&frame, n).expect("every stop has a flag");
            match n.cmp(&at) {
                std::cmp::Ordering::Less => assert_eq!((fill, ring), (colors.success, false)),
                std::cmp::Ordering::Equal => assert_eq!((fill, ring), (colors.white, false)),
                std::cmp::Ordering::Greater => assert!(ring, "flag {n} is ahead at {at}"),
            }
        }
        // The title says the stop in the command's own words, and the tray
        // shows the real line of its file, lit.
        let panel = frame.ops.clone();
        let sentence = said(&panel, Thing::TopLine);
        assert!(sentence.contains(&way.stops[at].name), "{sentence}");
        assert!(!sentence.contains("request"), "{sentence}");
        assert!(!sentence.contains("server"), "{sentence}");
        assert!(in_the_apps_voice(&sentence, &code_names), "{sentence}");
        if at == 0 {
            assert!(
                sentence.starts_with(&format!("this is where {} starts", way.title)),
                "{sentence}"
            );
        }
        if at + 1 == way.stops.len() {
            assert!(sentence.contains("reaches the library"), "{sentence}");
        }
        let stop = &way.stops[at];
        let text = std::fs::read_to_string(root.join(&stop.path)).unwrap();
        let line = text.lines().nth(stop.line as usize - 1).unwrap().trim();
        let lit = crate::canvas::parts_tray::code_lines(&stop.path, &stop.code, stop.line)
            .into_iter()
            .find(|code| code.lit)
            .expect("the stop's line is in the tray");
        let shown = lit.text();
        let shown = shown.trim().trim_end_matches('…');
        assert!(
            line.starts_with(shown),
            "the tray shows line {} of {}: {shown}",
            stop.line,
            stop.path
        );
        let code = said(&panel, Thing::PanelCode).replace(' ', "");
        assert!(code.contains(&shown.replace(' ', "")), "{code}");
        assert!(panel.iter().any(|op| matches!(
            op,
            DrawOp::Rect {
                what: Thing::PanelBand,
                ..
            }
        )));
        assert_eq!(
            said(&panel, Thing::PanelPlace),
            format!("{}:{}", stop.path, stop.line)
        );
        state.step(1);
    }
}

#[test]
fn the_keys_walk_a_command_and_the_last_stop_offers_the_next_one() {
    let root = folder("cli-rust");
    let picture = picture_of(&root, "cli-rust");
    let ways: Vec<usize> = (0..picture.ways.len())
        .filter(|&b| picture.ways[b].is_some())
        .collect();
    assert!(ways.len() > 1, "the sample has more than one command");
    let measure = FontMeasure::new(&fonts_folder());
    let mut state = opened(picture, &root);
    // Before: Enter "see what happens".
    let frame = frame_now(&state, &root, 30.0, true, &measure);
    assert_eq!(keys(&frame)[0], ActionKey::FollowCommand);
    // Enter follows the first command from its first stop.
    assert!(state.start_following(ways[0]));
    assert_eq!(state.follow.unwrap().way, WayAt::Request(ways[0]));
    assert_eq!(state.follow.unwrap().stop, 0);
    let count = state.way().unwrap().stops.len();
    assert_eq!(
        keys(&frame_now(&state, &root, 30.0, true, &measure)),
        [ActionKey::Back, ActionKey::Next]
    );
    // The right arrow walks on, the left one back, neither past the ends.
    assert!(!state.step(-1));
    assert!(state.step(1));
    assert!(state.step(-1));
    while state.step(1) {}
    assert_eq!(state.follow.unwrap().stop, count - 1);
    // The last stop of a non-final command keeps the steady `<` and `>`
    // circular buttons so they never morph or shift; `>` advances seamlessly
    // into the next command, and `<` steps back into the previous command.
    let frame = frame_now(&state, &root, 30.0, true, &measure);
    assert_eq!(keys(&frame), [ActionKey::Back, ActionKey::Next]);
    assert!(frame
        .hits
        .iter()
        .any(|hit| hit.target == Target::Key(ActionKey::Next)));
    assert!(state.step_walk(1));
    assert_eq!(state.follow.unwrap().way, WayAt::Request(ways[1]));
    assert_eq!(
        state.follow.unwrap().stop,
        0,
        "the next command from its start"
    );
    // On stop 0 of the second command, `<` stays active and steps back to
    // the first command's last stop.
    let frame = frame_now(&state, &root, 30.0, true, &measure);
    assert!(
        !frame.cannot.contains(&ActionKey::Back),
        "back stays enabled when a previous command exists"
    );
    assert!(state.step_walk(-1));
    assert_eq!(state.follow.unwrap().way, WayAt::Request(ways[0]));
    assert_eq!(state.follow.unwrap().stop, count - 1);
    assert!(state.step_walk(1));
    assert_eq!(state.follow.unwrap().way, WayAt::Request(ways[1]));
    assert_eq!(state.follow.unwrap().stop, 0);
    // The last command's last stop says done.
    while state.go_to_next_request() {}
    while state.step(1) {}
    assert_eq!(
        keys(&frame_now(&state, &root, 30.0, true, &measure)),
        [ActionKey::Back, ActionKey::Done]
    );
    // Esc leaves: the picture of the commands again, its buttons once the
    // tray has flowed back.
    assert!(state.leave(false));
    assert!(state.follow.is_none());
    std::thread::sleep(std::time::Duration::from_millis(450));
    let frame = frame_now(&state, &root, 30.0, true, &measure);
    assert_eq!(keys(&frame)[0], ActionKey::FollowCommand);
}

#[test]
fn tray_and_walk_buttons_stay_in_place_across_steps_and_commands() {
    let root = folder("cli-rust");
    let picture = picture_of(&root, "cli-rust");
    let ways: Vec<usize> = (0..picture.ways.len())
        .filter(|&b| picture.ways[b].is_some())
        .collect();
    assert!(ways.len() > 1, "the sample has more than one command");
    let measure = FontMeasure::new(&fonts_folder());
    let mut state = opened(picture, &root);
    assert!(state.start_following(ways[0]));

    let button_rect = |frame: &Frame, key: ActionKey| {
        frame
            .ops
            .iter()
            .find_map(|op| match op {
                DrawOp::Button {
                    drawing,
                    what: Thing::Key(k),
                } if *k == key => Some(drawing.ring.bounds),
                _ => None,
            })
            .unwrap_or_else(|| panic!("missing button {key:?}"))
    };

    settle(&mut state);
    let first = frame_now(&state, &root, 30.0, false, &measure);
    let want_tray = first.tray.expect("first frame has tray");
    let want_back = button_rect(&first, ActionKey::Back);
    let want_next = button_rect(&first, ActionKey::Next);

    let mut steps = 0usize;
    loop {
        settle(&mut state);
        let frame = frame_now(&state, &root, 30.0, false, &measure);
        let tray = frame.tray.expect("every stop has tray");
        assert!(
            (tray.origin.x - want_tray.origin.x).abs() < 0.01
                && (tray.origin.y - want_tray.origin.y).abs() < 0.01
                && (tray.size.width - want_tray.size.width).abs() < 0.01
                && (tray.size.height - want_tray.size.height).abs() < 0.01,
            "step {steps}: tray shifted from {want_tray:?} to {tray:?}"
        );
        let back = button_rect(&frame, ActionKey::Back);
        assert!(
            (back.origin.x - want_back.origin.x).abs() < 0.01
                && (back.origin.y - want_back.origin.y).abs() < 0.01
                && (back.size.width - want_back.size.width).abs() < 0.01
                && (back.size.height - want_back.size.height).abs() < 0.01,
            "step {steps}: Back button shifted from {want_back:?} to {back:?}"
        );
        if steps > 0 {
            assert!(
                !frame.cannot.contains(&ActionKey::Back),
                "step {steps}: Back should stay enabled after the very first stop"
            );
        }
        let has_more = state.follow.unwrap().stop + 1 < state.way().unwrap().stops.len()
            || state.next_request().is_some();
        if has_more {
            assert_eq!(keys(&frame), [ActionKey::Back, ActionKey::Next]);
            let next = button_rect(&frame, ActionKey::Next);
            assert!(
                (next.origin.x - want_next.origin.x).abs() < 0.01
                    && (next.origin.y - want_next.origin.y).abs() < 0.01
                    && (next.size.width - want_next.size.width).abs() < 0.01
                    && (next.size.height - want_next.size.height).abs() < 0.01,
                "step {steps}: Next button shifted from {want_next:?} to {next:?}"
            );
            assert!(state.step_walk(1));
            steps += 1;
        } else {
            assert_eq!(keys(&frame), [ActionKey::Back, ActionKey::Done]);
            let done = button_rect(&frame, ActionKey::Done);
            assert!(
                (done.origin.x - want_next.origin.x).abs() < 0.01
                    && (done.origin.y - want_next.origin.y).abs() < 0.01,
                "final stop: Done left/top moved from {want_next:?} to {done:?}"
            );
            break;
        }
    }
    assert!(
        steps >= 3,
        "walked across multiple commands ({steps} steps)"
    );
}

#[test]
fn with_motion_less_a_step_shows_its_end_at_once() {
    let root = folder("cli-rust");
    let picture = picture_of(&root, "cli-rust");
    let bridge = picture.first_way().unwrap();
    let way = picture.ways[bridge].clone().unwrap();
    let colors = colors();
    let measure = FontMeasure::new(&fonts_folder());
    let commands = picture.commands.as_ref().unwrap();
    let frame_at = |since: f32| {
        build_frame(
            &FrameInput {
                scene: &picture.scene,
                words: &picture.words,
                camera: FIRST_CAMERA,
                colors: &colors,
                size: WINDOW,
                t: 30.0,
                reduce_motion: true,
                pointer: None,
                press: None,
                follow: [None; 3],
                mode: crate::canvas::parts_frame::PartsMode {
                    can_follow: true,
                    following: Some(Following {
                        way: &way,
                        stop: 1,
                        since,
                        came_from: Some(0),
                    }),
                    commands: Some(&commands.pages[commands.page].said),
                    tray: crate::canvas::parts_tray::TrayMode {
                        since_begin: Some(30.0),
                        leaving: None,
                        block: None,
                        ..Default::default()
                    },
                    ..Default::default()
                },
            },
            &measure,
        )
    };
    // Only a short crossfade: done after `LESS_FADE`, and the title is the
    // new step's from the first frame on, never two titles at once.
    let settled = format!("{:?}", frame_at(30.0).ops);
    let after = format!("{:?}", frame_at(crate::canvas::parts_tray::LESS_FADE).ops);
    assert_eq!(after, settled);
    let title = said(&frame_at(0.0).ops, Thing::TopLine);
    assert_eq!(title, said(&frame_at(30.0).ops, Thing::TopLine));
    let following = Following {
        way: &way,
        stop: 1,
        since: 0.0,
        came_from: Some(0),
    };
    assert!(following.step_done(true) >= 1.0);
    assert!(following.step_done(false) < 1.0);
}

/// The frame of `state`, as an SVG.
fn svg_now(state: &PartsState, root: &Path, t: f32, reduce_motion: bool) -> String {
    let colors = colors();
    let fonts = fonts_folder();
    let measure = FontMeasure::new(&fonts);
    let frame = frame_now(state, root, t, reduce_motion, &measure);
    to_svg(&frame.ops, WINDOW.0, WINDOW.1, colors.canvas, &fonts)
}

/// Writes a still of each stop of the first command of `fixtures/cli-rust`
/// and of und itself into the folder `UND_FOLLOW_OUT` names.
#[test]
#[ignore]
fn follow_command_writes_the_stills() {
    let Ok(out) = std::env::var("UND_FOLLOW_OUT") else {
        eprintln!("UND_FOLLOW_OUT is not set: nothing to write");
        return;
    };
    let out = PathBuf::from(out);
    std::fs::create_dir_all(&out).unwrap();
    for name in ["cli-rust", "und"] {
        let root = folder(name);
        let picture = picture_of(&root, name);
        let bridge = picture.first_way().unwrap();
        let mut state = opened(picture, &root);
        state.start_following(bridge);
        let mut n = 0;
        loop {
            // Settled: the step's own motion is over.
            if let Some(follow) = state.follow.as_mut() {
                follow.step_at = crate::clock::now()
                    .checked_sub(std::time::Duration::from_secs(30))
                    .unwrap();
            }
            let svg = svg_now(&state, &root, 30.0, true);
            std::fs::write(out.join(format!("{name}-stop{}.svg", n + 1)), svg).unwrap();
            n += 1;
            if !state.step(1) {
                break;
            }
        }
    }
}

/// Writes the frames of the clip `follow-command.mp4` into the folder
/// `UND_FOLLOW_CLIP` names: the picture of `fixtures/cli-rust`, Enter
/// follows the first command, the right arrow walks it, Enter on its last
/// stop follows the next one, Esc leaves. With `UND_FOLLOW_LESS=1`, as
/// with "Motion: Less".
#[test]
#[ignore]
fn follow_command_writes_the_clip() {
    let Ok(out) = std::env::var("UND_FOLLOW_CLIP") else {
        eprintln!("UND_FOLLOW_CLIP is not set: nothing to write");
        return;
    };
    let less = std::env::var("UND_FOLLOW_LESS").is_ok_and(|v| v == "1");
    let out = PathBuf::from(out);
    let _ = std::fs::remove_dir_all(&out);
    std::fs::create_dir_all(&out).unwrap();
    let root = folder("cli-rust");
    let picture = picture_of(&root, "cli-rust");
    let first = picture.first_way().unwrap();
    let mut state = opened(picture, &root);
    const FPS: f32 = 30.0;
    let follow_at = 2.5;
    let step_every = 1.6;
    let mut next_at = follow_at + step_every;
    let mut steps_left_of_next = true;
    let mut esc_at = None;
    let total = 17.0;
    let mut i = 0;
    loop {
        let t = i as f32 / FPS;
        if t >= total {
            break;
        }
        if state.follow.is_none() && esc_at.is_none() && t >= follow_at {
            state.start_following(first);
        }
        if state.follow.is_some() && t >= next_at {
            next_at += step_every;
            if !state.step(1) {
                if steps_left_of_next && state.go_to_next_request() {
                    steps_left_of_next = false;
                } else if esc_at.is_none() {
                    state.leave(false);
                    esc_at = Some(t);
                }
            }
        }
        // The step's own clock, in the clip's time.
        if let Some(follow) = state.follow.as_mut() {
            let since = (t - (next_at - step_every)).max(0.0);
            follow.step_at = crate::clock::now()
                .checked_sub(std::time::Duration::from_secs_f32(since))
                .unwrap();
        }
        let svg = svg_now(&state, &root, t, less);
        std::fs::write(out.join(format!("f{i:04}.svg")), svg).unwrap();
        i += 1;
    }
    eprintln!("wrote {i} frames");
}

/// The boxes of the grounds' names in `frame`.
fn ground_names(frame: &Frame, measure: &dyn Measure) -> Vec<(String, gpui::Bounds<f32>)> {
    frame
        .ops
        .iter()
        .filter_map(|op| match op {
            DrawOp::Text {
                text,
                at,
                size,
                line_height,
                weight,
                mono,
                what: Thing::GroundName(_),
                ..
            } => Some((
                text.clone(),
                gpui::Bounds {
                    origin: *at,
                    size: gpui::size(measure.width(text, *size, *weight, *mono), *line_height),
                },
            )),
            _ => None,
        })
        .collect()
}

#[test]
fn the_ground_names_keep_their_room_from_the_edges_and_the_panel() {
    use crate::canvas::parts_frame::NAME_EDGE;
    let measure = FontMeasure::new(&fonts_folder());
    for name in ["und", "cli-rust"] {
        let root = folder(name);
        let picture = picture_of(&root, name);
        let bridge = picture.first_way().unwrap();
        let count = picture.ways[bridge].as_ref().unwrap().stops.len();
        for window in [(1280.0, 800.0), (1424.0, 838.0)] {
            let mut state = opened(picture.clone(), &root);
            for stop in 0..=count {
                if stop == 1 {
                    assert!(state.start_following(bridge));
                } else if stop > 1 {
                    state.step(1);
                }
                let frame = frame_in(&state, &root, window, 30.0, true, &measure);
                let room = room_in(&state, window);
                let names = ground_names(&frame, &measure);
                assert_eq!(names.len(), 2, "{name} {window:?}");
                for (text, b) in names {
                    let place = format!("{text} of {name} in {window:?}, {stop}: {b:?}");
                    assert!(b.origin.x >= NAME_EDGE - 0.5, "{place}");
                    assert!(b.origin.y >= NAME_EDGE - 0.5, "{place}");
                    assert!(
                        b.origin.x + b.size.width <= room.0 - NAME_EDGE + 0.5,
                        "{place}"
                    );
                    assert!(
                        b.origin.y + b.size.height <= room.1 - NAME_EDGE + 0.5,
                        "{place}"
                    );
                }
            }
        }
    }
}

/// The boxes of the command signs in `frame`.
fn signs(frame: &Frame) -> Vec<gpui::Bounds<f32>> {
    frame
        .ops
        .iter()
        .filter_map(|op| match op {
            DrawOp::Rect {
                bounds,
                what: Thing::Sign(_),
                ..
            } => Some(*bounds),
            _ => None,
        })
        .collect()
}

/// The boxes of the names of blocks, files and grounds in `frame`.
fn names(frame: &Frame, measure: &dyn Measure) -> Vec<(String, gpui::Bounds<f32>)> {
    frame
        .ops
        .iter()
        .filter_map(|op| match op {
            DrawOp::Text {
                text,
                at,
                size,
                line_height,
                weight,
                mono,
                what: Thing::BlockName(_) | Thing::FileName(_) | Thing::GroundName(_),
                ..
            } if !text.trim().is_empty() => Some((
                text.clone(),
                gpui::Bounds {
                    origin: *at,
                    size: gpui::size(measure.width(text, *size, *weight, *mono), *line_height),
                },
            )),
            _ => None,
        })
        .collect()
}

/// The discs of the numbered flags in `frame`.
fn flags(frame: &Frame) -> Vec<gpui::Bounds<f32>> {
    frame
        .ops
        .iter()
        .filter_map(|op| match op {
            DrawOp::Ellipse {
                center,
                rx,
                ry,
                what: Thing::Flag(_),
                ..
            } => Some(gpui::Bounds {
                origin: gpui::point(center.x - rx, center.y - ry),
                size: gpui::size(2.0 * rx, 2.0 * ry),
            }),
            _ => None,
        })
        .collect()
}

fn meet(a: &gpui::Bounds<f32>, b: &gpui::Bounds<f32>) -> bool {
    a.origin.x < b.origin.x + b.size.width - 0.5
        && b.origin.x < a.origin.x + a.size.width - 0.5
        && a.origin.y < b.origin.y + b.size.height - 0.5
        && b.origin.y < a.origin.y + a.size.height - 0.5
}

#[test]
fn while_a_command_is_followed_no_sign_covers_a_sign_or_a_name() {
    let measure = FontMeasure::new(&fonts_folder());
    let root = folder("und");
    let picture = picture_of(&root, "und");
    let bridge = picture.first_way().unwrap();
    let count = picture.ways[bridge].as_ref().unwrap().stops.len();
    for window in [(1280.0, 800.0), (1424.0, 838.0)] {
        let mut state = opened(picture.clone(), &root);
        assert!(state.start_following(bridge));
        for stop in 0..count {
            if stop > 0 {
                state.step(1);
            }
            let frame = frame_in(&state, &root, window, 30.0, true, &measure);
            let signs = signs(&frame);
            assert!(signs.len() > 2, "the signs are drawn while following");
            for (i, a) in signs.iter().enumerate() {
                for b in &signs[i + 1..] {
                    assert!(!meet(a, b), "{window:?} stop {stop}: {a:?} and {b:?}");
                }
                for (text, name) in names(&frame, &measure) {
                    assert!(!meet(a, &name), "{window:?} stop {stop}: a sign on {text}");
                }
                for flag in flags(&frame) {
                    assert!(!meet(a, &flag), "{window:?} stop {stop}: a flag on a sign");
                }
            }
        }
    }
}

#[test]
fn while_a_command_is_followed_every_button_is_where_it_is_drawn_and_covers_no_name_or_sign() {
    use crate::canvas::parts_buttons::button_faults;
    let measure = FontMeasure::new(&fonts_folder());
    let root = folder("und");
    let picture = picture_of(&root, "und");
    let bridge = picture.first_way().unwrap();
    let count = picture.ways[bridge].as_ref().unwrap().stops.len();
    let mut buttons = 0;
    for window in [(1280.0, 800.0), (1424.0, 838.0)] {
        let mut state = opened(picture.clone(), &root);
        for stop in 0..=count {
            if stop == 1 {
                assert!(state.start_following(bridge));
            } else if stop > 1 {
                state.step(1);
            }
            settle(&mut state);
            let frame = frame_in(&state, &root, window, 30.0, true, &measure);
            let room = room_in(&state, window);
            let place = format!("stop {stop} in {window:?}");
            let faults = button_faults(&frame.hits, &frame.ops, room, colors().canvas, &place);
            assert!(faults.is_empty(), "{faults:#?}");
            // The row keeps off every name and sign.
            let covered = signs(&frame)
                .into_iter()
                .chain(names(&frame, &measure).into_iter().map(|(_, b)| b));
            let covered: Vec<gpui::Bounds<f32>> = covered.collect();
            for op in &frame.ops {
                if let DrawOp::Button { drawing, what } = op {
                    buttons += 1;
                    let ring = drawing.ring.bounds;
                    for other in &covered {
                        assert!(!meet(&ring, other), "{place}: {what:?} covers {other:?}");
                    }
                }
            }
        }
    }
    assert!(buttons >= 4, "{buttons} buttons were checked");
}

/// Zooming in makes the picture larger by the zoom, even when a ground's
/// name then leaves the window: the names' room is kept on the picture as
/// framed, not against the reader's zoom.
#[test]
fn zooming_in_is_kept_when_a_ground_name_would_leave_the_window() {
    use crate::canvas::parts_frame::PartsMode;
    use crate::canvas::stack::StackCamera;
    let measure = FontMeasure::new(&fonts_folder());
    let colors = colors();
    let root = folder("und");
    let picture = picture_of(&root, "und");
    let commands = picture.commands.as_ref().unwrap();
    let frame_at = |zoom: f32| {
        build_frame(
            &FrameInput {
                scene: &picture.scene,
                words: &picture.words,
                camera: StackCamera {
                    zoom,
                    ..FIRST_CAMERA
                },
                colors: &colors,
                size: WINDOW,
                t: 30.0,
                reduce_motion: true,
                pointer: None,
                press: None,
                follow: [None; 3],
                mode: PartsMode {
                    can_follow: true,
                    commands: Some(&commands.pages[commands.page].said),
                    ..PartsMode::default()
                },
            },
            &measure,
        )
    };
    // The width of all the blocks drawn together.
    let span = |frame: &Frame| {
        let xs: Vec<f32> = frame
            .ops
            .iter()
            .filter_map(|op| match op {
                DrawOp::Polygon {
                    points,
                    what: Thing::Block(_),
                    ..
                } => Some(points.iter().map(|p| p.x).collect::<Vec<_>>()),
                _ => None,
            })
            .flatten()
            .collect();
        xs.iter().copied().fold(f32::MIN, f32::max) - xs.iter().copied().fold(f32::MAX, f32::min)
    };
    let one = frame_at(1.0);
    let zoomed = frame_at(1.6);
    // At this zoom a ground's name is past the window's left edge.
    let left = ground_names(&zoomed, &measure)
        .iter()
        .map(|(_, b)| b.origin.x)
        .fold(f32::MAX, f32::min);
    assert!(left < 24.0, "a name leaves the room: {left}");
    let grown = span(&zoomed) / span(&one);
    assert!((grown - 1.6).abs() < 0.02, "the picture grew {grown} times");
}

/// As the picture arrives, the line under the headline ("3 more commands
/// aren't drawn here") never shows before the headline's words.
#[test]
fn the_line_under_the_headline_comes_after_it() {
    use crate::canvas::parts_frame::PartsMode;
    let measure = FontMeasure::new(&fonts_folder());
    let colors = colors();
    // Build a multi-page CLI tool (> 18 visible commands) so page 1 always
    // carries a "more commands" subtitle independently of `und`'s own CLI count.
    let root = std::env::temp_dir().join(format!(
        "und-multipage-cli-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&root);
    let mut main_py = String::from("import click\nfrom lib import core\n\n@click.group()\ndef cli():\n    pass\n\n");
    for i in 1..=21 {
        main_py.push_str(&format!(
            "@cli.command(\"cmd{i:02}\")\ndef run_cmd_{i:02}():\n    core.work()\n\n"
        ));
    }
    std::fs::create_dir_all(root.join("tool")).unwrap();
    std::fs::create_dir_all(root.join("lib")).unwrap();
    std::fs::write(root.join("tool/main.py"), main_py).unwrap();
    std::fs::write(root.join("lib/__init__.py"), "").unwrap();
    std::fs::write(root.join("lib/core.py"), "def work():\n    return 1\n").unwrap();
    std::fs::write(
        root.join("pyproject.toml"),
        "[project]\nname = \"bigtool\"\n\n[project.scripts]\nbigtool = \"tool.main:cli\"\n",
    )
    .unwrap();
    let picture = picture_of(&root, "bigtool");
    let _ = std::fs::remove_dir_all(&root);
    let commands = picture.commands.as_ref().unwrap();
    assert!(
        commands.pages.len() > 1,
        "21-command CLI leaves commands for a next page"
    );
    let mut t = 0.0;
    while t < 4.0 {
        let frame = build_frame(
            &FrameInput {
                scene: &picture.scene,
                words: &picture.words,
                camera: FIRST_CAMERA,
                colors: &colors,
                size: WINDOW,
                t,
                reduce_motion: false,
                pointer: None,
                press: None,
                follow: [None; 3],
                mode: PartsMode {
                    can_follow: true,
                    commands: Some(&commands.pages[commands.page].said),
                    ..PartsMode::default()
                },
            },
            &measure,
        );
        let shown = |thing: Thing| {
            frame.ops.iter().any(|op| {
                matches!(op, DrawOp::Text { what, color, .. } if *what == thing && color.a > 0.0)
            })
        };
        if shown(Thing::Mark) {
            assert!(
                shown(Thing::TopLine),
                "at {t:.2} s the line shows before the headline"
            );
        }
        t += 0.05;
    }
}

/// With a block's code open in the tray the picture is smaller: on und
/// itself no sign covers another sign or a name, at every size, and the
/// block's own sign stays.
#[test]
fn with_a_block_s_code_open_no_sign_covers_a_sign_or_a_name() {
    use crate::canvas::parts_frame::PartsMode;
    use crate::canvas::parts_tray::{BlockCode, TrayMode};
    let measure = FontMeasure::new(&fonts_folder());
    let colors = colors();
    let root = folder("und");
    let picture = picture_of(&root, "und");
    let commands = picture.commands.as_ref().unwrap();
    let at = und_core::layout_parts::BlockRef {
        ground: 0,
        slab: 0,
        block: 0,
    };
    let text: String = (1..=60).map(|n| format!("line {n}\n")).collect();
    let code = BlockCode::of(at, "cli/src/main.rs", &text, Some(1), Some(60));
    for window in [(1100.0, 720.0), (1424.0, 838.0), (1920.0, 1080.0)] {
        let frame = build_frame(
            &FrameInput {
                scene: &picture.scene,
                words: &picture.words,
                camera: FIRST_CAMERA,
                colors: &colors,
                size: window,
                t: 30.0,
                reduce_motion: true,
                pointer: None,
                press: None,
                follow: [None; 3],
                mode: PartsMode {
                    can_follow: true,
                    commands: Some(&commands.pages[commands.page].said),
                    tray: TrayMode {
                        since_begin: None,
                        leaving: None,
                        block: Some((&code, 0, 30.0, false)),
                        ..Default::default()
                    },
                    ..PartsMode::default()
                },
            },
            &measure,
        );
        let signs = signs(&frame);
        assert!(signs.len() > 2, "{window:?}: signs are drawn");
        for (i, a) in signs.iter().enumerate() {
            for b in &signs[i + 1..] {
                assert!(!meet(a, b), "{window:?}: {a:?} and {b:?}");
            }
            for (text, name) in names(&frame, &measure) {
                assert!(!meet(a, &name), "{window:?}: a sign on {text}");
            }
        }
    }
}

/// A command-line tool none of whose commands can be followed offers no
/// "See what happens": the button would do nothing.
#[test]
fn with_no_command_to_follow_there_is_no_button_to_follow_one() {
    use crate::canvas::parts_frame::PartsMode;
    let measure = FontMeasure::new(&fonts_folder());
    let colors = colors();
    let root = folder("cli-rust");
    let picture = picture_of(&root, "cli-rust");
    let commands = picture.commands.as_ref().unwrap();
    let keys_with = |can_follow: bool| {
        let frame = build_frame(
            &FrameInput {
                scene: &picture.scene,
                words: &picture.words,
                camera: FIRST_CAMERA,
                colors: &colors,
                size: WINDOW,
                t: 30.0,
                reduce_motion: true,
                pointer: None,
                press: None,
                follow: [None; 3],
                mode: PartsMode {
                    can_follow,
                    commands: Some(&commands.pages[commands.page].said),
                    ..PartsMode::default()
                },
            },
            &measure,
        );
        keys(&frame)
    };
    assert!(keys_with(true).contains(&ActionKey::FollowCommand));
    assert!(!keys_with(false).contains(&ActionKey::FollowCommand));
}

/// On und's own picture the middle stop of "und agents-note" is a function
/// in a file the picture does not draw (#508): every stop of every way of
/// a tool still has its numbered flag, inside the window, and nothing drawn
/// after the flag covers its disc.
#[test]
fn every_stop_of_a_followed_command_has_a_visible_flag() {
    use crate::canvas::parts_frame::op_bounds;
    // `op_bounds` with discs too.
    let bounds_of = |op: &DrawOp, measure: &FontMeasure| match op {
        DrawOp::Ellipse { center, rx, ry, .. } => Some(gpui::Bounds {
            origin: gpui::point(center.x - rx, center.y - ry),
            size: gpui::size(2.0 * rx, 2.0 * ry),
        }),
        _ => op_bounds(op, measure),
    };
    let measure = FontMeasure::new(&fonts_folder());
    let mut missing_place = 0;
    for name in ["und", "cli-rust", "cli-go", "cli-python", "cli-typescript"] {
        let root = folder(name);
        let picture = picture_of(&root, name);
        for (bridge, way) in picture.ways.iter().enumerate() {
            let Some(way) = way else { continue };
            missing_place += way
                .stops
                .iter()
                .filter(|stop| stop.on == StopOn::Nowhere)
                .count();
            let mut state = opened(picture.clone(), &root);
            assert!(state.start_following(bridge));
            for at in 0..way.stops.len() {
                if at > 0 {
                    state.step(1);
                }
                settle(&mut state);
                let frame = frame_now(&state, &root, 30.0, true, &measure);
                for n in 0..way.stops.len() {
                    let disc = frame
                        .ops
                        .iter()
                        .position(|op| {
                            matches!(op, DrawOp::Ellipse { what, .. } if *what == Thing::Flag(n))
                        })
                        .unwrap_or_else(|| {
                            panic!("{name} {:?} at stop {at}: no flag {}", way.title, n + 1)
                        });
                    let bounds = bounds_of(&frame.ops[disc], &measure).unwrap();
                    assert!(
                        bounds.origin.x >= 0.0
                            && bounds.origin.y >= 0.0
                            && bounds.origin.x + bounds.size.width <= WINDOW.0
                            && bounds.origin.y + bounds.size.height <= WINDOW.1,
                        "{name} {:?} at stop {at}: flag {} is off the window",
                        way.title,
                        n + 1
                    );
                    for op in &frame.ops[disc + 1..] {
                        if op.what() == Thing::Flag(n) || matches!(op, DrawOp::Line { .. }) {
                            continue;
                        }
                        if let Some(other) = bounds_of(op, &measure) {
                            assert!(
                                !meet(&bounds, &other),
                                "{name} {:?} at stop {at}: {:?} covers flag {}",
                                way.title,
                                op.what(),
                                n + 1
                            );
                        }
                    }
                }
            }
        }
    }
    // The case of #508 is still among the projects checked.
    assert!(missing_place > 0, "a stop with no place of its own");
}

/// Scans `root` and returns both its `PartsPicture` and `GraphIndex`, using a
/// unique temporary database file cleaned up immediately after loading.
fn scan_picture_and_index(root: &Path, name: &str) -> (PartsPicture, und_core::view::GraphIndex) {
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let db =
        std::env::temp_dir().join(format!("und-cmd-code-{name}-{}-{n}.db", std::process::id()));
    und_core::scan(&und_core::ScanOptions {
        root: root.to_path_buf(),
        db_path: Some(db.clone()),
        force: true,
    })
    .unwrap();
    let store = und_core::store::Store::open(&db).unwrap();
    let index = und_core::view::GraphIndex::new(store.load_graph().unwrap());
    let picture = if name == "und" {
        let requests = und_core::requests::requests_in_store(&index, &store).unwrap_or_default();
        PartsPicture::of_commands(&index, &store, &requests, name, root)
    } else {
        PartsPicture::from_store(&index, &store, name, root)
    }
    .unwrap_or_else(|| panic!("{name} has a picture"));
    drop(store);
    for suffix in ["", "-wal", "-shm"] {
        let _ = std::fs::remove_file(format!("{}{suffix}", db.display()));
    }
    (picture, index)
}

/// Finds the slab of `sign` across all pages of `picture`, returning `(page, BlockRef)`.
fn command_block(picture: &PartsPicture, sign: &str) -> (usize, und_core::layout_parts::BlockRef) {
    let commands = picture.commands.as_ref().expect("a command-line tool");
    for (page_idx, page) in commands.pages.iter().enumerate() {
        if let Some(slab) = page.said.signs.iter().position(|s| s == sign) {
            return (
                page_idx,
                und_core::layout_parts::BlockRef {
                    ground: 0,
                    slab,
                    block: 0,
                },
            );
        }
    }
    let available: Vec<&str> = commands
        .pages
        .iter()
        .flat_map(|page| page.said.signs.iter().map(String::as_str))
        .collect();
    panic!("sign {sign:?} not found; available: {available:?}");
}

/// Opens `sign`'s command block into `state`, renders a settled frame, and
/// returns `(BlockCode, PanelPlace text, PanelCode text)`.
fn open_command_frame(
    picture: &PartsPicture,
    index: &und_core::view::GraphIndex,
    root: &Path,
    sign: &str,
    measure: &dyn Measure,
) -> (crate::canvas::parts_tray::BlockCode, String, String) {
    let (page, block) = command_block(picture, sign);
    let paged = picture.at_commands_page(page).unwrap();
    let mut state = opened(paged.clone(), root);
    let code = state
        .mode_now()
        .block_code(&paged, index, root, block)
        .unwrap_or_else(|| panic!("block code for {sign}"));
    state.open_block_code(code.clone());
    let frame = frame_now(&state, root, 30.0, true, measure);
    let place = said(&frame.ops, Thing::PanelPlace);
    let rendered_code = said(&frame.ops, Thing::PanelCode);
    (code, place, rendered_code)
}

#[test]
fn clicking_distinct_commands_in_cli_rust_opens_each_commands_own_code() {
    let root = folder("cli-rust");
    let (picture, index) = scan_picture_and_index(&root, "cli-rust");
    let measure = FontMeasure::new(&fonts_folder());

    let (remove_code, remove_place, remove_rendered) =
        open_command_frame(&picture, &index, &root, "notes tag remove", &measure);
    let remove_text: String = remove_code
        .code
        .iter()
        .map(|(_, line)| line.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    assert_eq!(remove_code.path, "src/main.rs");
    assert!(
        remove_text.contains("TagCommand::Remove"),
        "notes tag remove should show its own match arm:\n{remove_text}"
    );
    assert!(
        remove_text.contains("store::save"),
        "notes tag remove should include its body:\n{remove_text}"
    );
    assert!(
        !remove_text.contains("Command::Add") && !remove_text.contains("fn main()"),
        "notes tag remove must not open the top of fn main():\n{remove_text}"
    );
    assert!(
        remove_place.starts_with("src/main.rs:46-"),
        "panel place should reflect the match arm lines, got {remove_place}"
    );
    assert!(
        remove_rendered.contains("TagCommand") && !remove_rendered.contains("Command::Add"),
        "rendered code tray should show TagCommand::Remove, got {remove_rendered}"
    );

    let (add_code, _, _) = open_command_frame(&picture, &index, &root, "notes add", &measure);
    let add_text: String = add_code
        .code
        .iter()
        .map(|(_, line)| line.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        add_text.contains("fn add_note") && !add_text.contains("fn main()"),
        "notes add should show add_note:\n{add_text}"
    );

    let (list_code, _, _) = open_command_frame(&picture, &index, &root, "notes list", &measure);
    let list_text: String = list_code
        .code
        .iter()
        .map(|(_, line)| line.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        list_text.contains("fn print_notes") && !list_text.contains("fn add_note"),
        "notes list should show print_notes:\n{list_text}"
    );

    let (reindex_code, _, _) =
        open_command_frame(&picture, &index, &root, "notes reindex", &measure);
    assert_eq!(reindex_code.path, "src/catalog.rs");

    // Library blocks (ground 1) still resolve to their own library file.
    let state = opened(picture.clone(), &root);
    let library_block = und_core::layout_parts::BlockRef {
        ground: 1,
        slab: 0,
        block: 0,
    };
    let lib_code = state
        .mode_now()
        .block_code(&picture, &index, &root, library_block)
        .expect("library block opens");
    assert_ne!(lib_code.path, "src/main.rs");
}

#[test]
fn clicking_distinct_commands_in_und_opens_each_commands_own_code() {
    let root = folder("und");
    let (picture, index) = scan_picture_and_index(&root, "und");
    let measure = FontMeasure::new(&fonts_folder());

    // Internal/hidden hook commands like `und prompt-pack` must be filtered out
    // of user-facing CLI pills.
    let all_signs: Vec<&str> = picture
        .commands
        .as_ref()
        .expect("und commands")
        .pages
        .iter()
        .flat_map(|page| page.said.signs.iter().map(String::as_str))
        .collect();
    assert!(
        !all_signs.contains(&"und prompt-pack"),
        "hidden hook command `und prompt-pack` must not appear in CLI pills: {all_signs:?}"
    );

    let (mcp_code, mcp_place, mcp_rendered) =
        open_command_frame(&picture, &index, &root, "und mcp", &measure);
    let mcp_text: String = mcp_code
        .code
        .iter()
        .map(|(_, line)| line.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    assert_eq!(mcp_code.path, "cli/src/main.rs");
    assert!(
        mcp_text.contains("Command::Mcp")
            && !mcp_text.contains("Command::Scan")
            && !mcp_text.contains("fn command()"),
        "und mcp should show its own match arm:\n{mcp_text}"
    );
    assert!(
        mcp_rendered.contains("Mcp") && !mcp_rendered.contains("Scan"),
        "rendered tray for und mcp ({mcp_place}) should show Mcp: {mcp_rendered}"
    );

    let (diff_code, _, _) = open_command_frame(&picture, &index, &root, "und changes", &measure);
    let diff_text: String = diff_code
        .code
        .iter()
        .map(|(_, line)| line.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        diff_text.contains("fn run_diff") && !diff_text.contains("Command::Scan"),
        "und changes should show run_diff:\n{diff_text}"
    );

    // Inline arms inside a secondary dispatcher (`run_trail`) on later pages
    // also open their own arms rather than the first arm (`TrailCommand::Record`).
    let (show_code, _, _) = open_command_frame(&picture, &index, &root, "und trail show", &measure);
    let show_text: String = show_code
        .code
        .iter()
        .map(|(_, line)| line.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        show_text.contains("TrailCommand::Show") && !show_text.contains("TrailCommand::Record"),
        "und trail show should show its own match arm:\n{show_text}"
    );

    let (clear_code, _, _) =
        open_command_frame(&picture, &index, &root, "und trail clear", &measure);
    let clear_text: String = clear_code
        .code
        .iter()
        .map(|(_, line)| line.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        clear_text.contains("TrailCommand::Clear") && !clear_text.contains("TrailCommand::Record"),
        "und trail clear should show its own match arm:\n{clear_text}"
    );
}

#[test]
fn clicking_inline_commands_in_go_python_and_typescript_opens_their_own_code() {
    let measure = FontMeasure::new(&fonts_folder());

    // cli-go: inline cobra Run closure inside newListCmd()
    let go_root = folder("cli-go");
    let (go_pic, go_idx) = scan_picture_and_index(&go_root, "cli-go");
    let (go_list, _, _) = open_command_frame(&go_pic, &go_idx, &go_root, "notes list", &measure);
    let go_list_text: String = go_list
        .code
        .iter()
        .map(|(_, line)| line.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        go_list_text.contains("store.All()") && !go_list_text.contains("func newListCmd"),
        "cli-go notes list should show its inline closure:\n{go_list_text}"
    );

    // cli-go-files: top-level inline cobra RunE in cmd/done.go
    let go_files_root = folder("cli-go-files");
    let (go_files_pic, go_files_idx) = scan_picture_and_index(&go_files_root, "cli-go-files");
    let (go_done, _, _) = open_command_frame(
        &go_files_pic,
        &go_files_idx,
        &go_files_root,
        "tasks done",
        &measure,
    );
    let go_done_text: String = go_done
        .code
        .iter()
        .map(|(_, line)| line.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        go_done_text.contains("store.Done") && !go_done_text.contains("package cmd"),
        "cli-go-files tasks done should show its inline RunE closure:\n{go_done_text}"
    );

    // cli-python: distinct click and argparse handler functions
    let py_root = folder("cli-python");
    let (py_pic, py_idx) = scan_picture_and_index(&py_root, "cli-python");
    let (py_show, _, _) = open_command_frame(&py_pic, &py_idx, &py_root, "notes show", &measure);
    assert_eq!(py_show.path, "notes/handlers.py");
    let (py_import, _, _) =
        open_command_frame(&py_pic, &py_idx, &py_root, "notes import", &measure);
    let py_import_text: String = py_import
        .code
        .iter()
        .map(|(_, line)| line.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        py_import_text.contains("def import_notes") && !py_import_text.contains("def export_all"),
        "cli-python notes import should show import_notes:\n{py_import_text}"
    );

    // cli-typescript: top-level inline commander and yargs handlers
    let ts_root = folder("cli-typescript");
    let (ts_pic, ts_idx) = scan_picture_and_index(&ts_root, "cli-typescript");
    let (ts_list, _, _) = open_command_frame(&ts_pic, &ts_idx, &ts_root, "notes list", &measure);
    let ts_list_text: String = ts_list
        .code
        .iter()
        .map(|(_, line)| line.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        ts_list_text.contains("allNotes()") && !ts_list_text.contains("new Command()"),
        "cli-typescript notes list should show its inline action:\n{ts_list_text}"
    );
    let (ts_show, _, _) = open_command_frame(&ts_pic, &ts_idx, &ts_root, "notes show", &measure);
    let ts_show_text: String = ts_show
        .code
        .iter()
        .map(|(_, line)| line.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        ts_show_text.contains("argv.id") && !ts_show_text.contains("function countNotes"),
        "cli-typescript notes show should show its inline yargs handler:\n{ts_show_text}"
    );
}

#[test]
fn clicking_unresolved_named_handler_in_dispatcher_starts_at_its_own_line() {
    let root = std::env::temp_dir().join(format!("und-cmd-external-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let files = [
        (
            "Cargo.toml",
            "[package]\nname = \"demo\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
        ),
        (
            "src/main.rs",
            r#"use clap::{Parser, Subcommand};

#[derive(Parser)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    Alpha,
    Beta,
}

fn main() {
    let cli = Cli::parse();
    match cli.command {
        Command::Alpha => external_lib::alpha(),
        Command::Beta => external_lib::beta(),
    }
}
"#,
        ),
    ];
    for (path, text) in files {
        let full = root.join(path);
        std::fs::create_dir_all(full.parent().unwrap()).unwrap();
        std::fs::write(full, text).unwrap();
    }
    let (picture, index) = scan_picture_and_index(&root, "demo");
    let measure = FontMeasure::new(&fonts_folder());
    let (beta_code, _, _) = open_command_frame(&picture, &index, &root, "demo beta", &measure);
    let _ = std::fs::remove_dir_all(&root);
    let first_line = beta_code
        .code
        .first()
        .map(|(_, line)| line.as_str())
        .unwrap_or("");
    assert!(
        first_line.contains("external_lib::beta"),
        "demo beta should start at its own arm, not fn main() / alpha: {beta_code:?}"
    );
}
