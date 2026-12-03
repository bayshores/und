//! Following one command of a command-line tool from its sign into the
//! library (board A3, with board A2 for how a follow looks): the tests of
//! the frames, the keys and the panel, and the ignored tests that write
//! the stills and the clip.

use std::path::{Path, PathBuf};

use gpui::Hsla;

use crate::canvas::parts::{PartsPicture, PartsState, WayAt};
use crate::canvas::parts_commands::tests::{folder, picture_of};
use crate::canvas::parts_follow::{build_panel, Following, PanelInput, StopOn, WaySource};
use crate::canvas::parts_frame::{
    build_frame, ActionKey, DrawOp, Frame, FrameInput, Measure, PartsColors, Target, Thing,
    FIRST_CAMERA,
};
use crate::canvas::parts_svg::{fonts_folder, to_svg, FontMeasure};
use crate::theme::ThemeTokens;

/// The reading panel's width and its gap to the picture, as in the app.
const PANEL_WIDTH: f32 = 440.0;
const PANEL_GAP: f32 = 6.0;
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

fn room_of(state: &PartsState) -> (f32, f32) {
    room_in(state, WINDOW)
}

/// The picture's room in `window`: beside the panel while following.
fn room_in(state: &PartsState, window: (f32, f32)) -> (f32, f32) {
    if state.follow.is_some() {
        (window.0 - PANEL_WIDTH - PANEL_GAP, window.1)
    } else {
        window
    }
}

/// The words of `what` in `frame`, in drawing order, as one line.
fn said(ops: &[DrawOp], what: Thing) -> String {
    ops.iter()
        .filter_map(|op| match op {
            DrawOp::Text { text, what: w, .. } if *w == what => Some(text.trim().to_string()),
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

/// The panel of the stop followed now, settled.
fn panel_now(state: &PartsState, root: &Path, measure: &dyn Measure) -> Vec<DrawOp> {
    let picture = state.picture(root).unwrap();
    let follow = state.follow.unwrap();
    let colors = colors();
    build_panel(
        &PanelInput {
            following: Following {
                way: picture.way(follow.way).unwrap(),
                stop: follow.stop,
                since: 30.0,
                came_from: follow.came_from,
            },
            colors: &colors,
            size: (PANEL_WIDTH, WINDOW.1),
            reduce_motion: true,
        },
        measure,
    )
    .0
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
        let frame = frame_now(&state, &root, 30.0, true, &measure);
        // The top line says the command as it is typed.
        let top = said(&frame.ops, Thing::TopLine);
        assert_eq!(top, format!("what happens when you run {}", way.title));
        // The stops light in order: passed ones green, this one white,
        // the ones ahead only outlined.
        for (n, stop) in way.stops.iter().enumerate() {
            let Some((fill, ring)) = flag_of(&frame, n) else {
                assert_eq!(stop.on, StopOn::Nowhere, "stop {n} has a flag");
                continue;
            };
            match n.cmp(&at) {
                std::cmp::Ordering::Less => assert_eq!((fill, ring), (colors.success, false)),
                std::cmp::Ordering::Equal => assert_eq!((fill, ring), (colors.white, false)),
                std::cmp::Ordering::Greater => assert!(ring, "flag {n} is ahead at {at}"),
            }
        }
        // The panel says the stop in the command's own words and shows
        // the real line of its file, lit.
        let panel = panel_now(&state, &root, &measure);
        let sentence = said(&panel, Thing::PanelSentence);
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
        let code = said(&panel, Thing::PanelCode);
        assert!(
            code.contains(line),
            "the panel shows line {} of {}",
            stop.line,
            stop.path
        );
        assert!(panel.iter().any(|op| matches!(
            op,
            DrawOp::Rect {
                what: Thing::PanelBand,
                ..
            }
        )));
        assert_eq!(said(&panel, Thing::PanelPlace), stop.path);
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
    // The last stop: Enter "next command", which is also a
    // place to click.
    let frame = frame_now(&state, &root, 30.0, true, &measure);
    assert_eq!(keys(&frame), [ActionKey::Back, ActionKey::NextCommand]);
    assert_eq!(ActionKey::NextCommand.label(), "Enter");
    assert_eq!(ActionKey::NextCommand.words(), "Next command");
    assert!(frame
        .hits
        .iter()
        .any(|hit| hit.target == Target::Key(ActionKey::NextCommand)));
    assert!(state.go_to_next_request());
    assert_eq!(state.follow.unwrap().way, WayAt::Request(ways[1]));
    assert_eq!(
        state.follow.unwrap().stop,
        0,
        "the next command from its start"
    );
    // The last command's last stop says done.
    while state.go_to_next_request() {}
    while state.step(1) {}
    assert_eq!(
        keys(&frame_now(&state, &root, 30.0, true, &measure)),
        [ActionKey::Back, ActionKey::Done]
    );
    // Esc leaves: the picture of the commands again.
    assert!(state.leave(false));
    assert!(state.follow.is_none());
    let frame = frame_now(&state, &root, 30.0, true, &measure);
    assert_eq!(keys(&frame)[0], ActionKey::FollowCommand);
}

#[test]
fn with_motion_less_a_step_shows_its_end_at_once() {
    let root = folder("cli-rust");
    let picture = picture_of(&root, "cli-rust");
    let bridge = picture.first_way().unwrap();
    let way = picture.ways[bridge].clone().unwrap();
    let colors = colors();
    let measure = FontMeasure::new(&fonts_folder());
    let following = |since: f32| Following {
        way: &way,
        stop: 1,
        since,
        came_from: Some(0),
    };
    let input = |since: f32| PanelInput {
        following: following(since),
        colors: &colors,
        size: (PANEL_WIDTH, WINDOW.1),
        reduce_motion: true,
    };
    let at_once = format!("{:?}", build_panel(&input(0.0), &measure).0);
    let settled = format!("{:?}", build_panel(&input(30.0), &measure).0);
    assert_eq!(at_once, settled);
    assert!(following(0.0).step_done(true) >= 1.0);
    assert!(following(0.0).step_done(false) < 1.0);
}

/// `svg` (the picture) with the panel's commands drawn at `x`.
fn with_panel(svg: String, panel: &[DrawOp], x: f32) -> String {
    let theme = ThemeTokens::static_noir();
    let inner = to_svg(
        panel,
        PANEL_WIDTH,
        WINDOW.1,
        crate::canvas::parts_frame::color(theme.surface_sheet),
        &fonts_folder(),
    )
    .replacen("<svg ", &format!("<svg x=\"{x}\" y=\"0\" "), 1);
    svg.replace("</svg>\n", &format!("{inner}</svg>\n"))
}

/// The frame of `state` with its panel, as an SVG.
fn svg_now(state: &PartsState, root: &Path, t: f32, reduce_motion: bool) -> String {
    let colors = colors();
    let fonts = fonts_folder();
    let measure = FontMeasure::new(&fonts);
    let frame = frame_now(state, root, t, reduce_motion, &measure);
    let svg = to_svg(&frame.ops, WINDOW.0, WINDOW.1, colors.canvas, &fonts);
    match state.follow {
        Some(follow) => {
            let picture = state.picture(root).unwrap();
            let since = follow.step_at.elapsed().as_secs_f32();
            let (panel, _) = build_panel(
                &PanelInput {
                    following: Following {
                        way: picture.way(follow.way).unwrap(),
                        stop: follow.stop,
                        since,
                        came_from: follow.came_from,
                    },
                    colors: &colors,
                    size: (PANEL_WIDTH, WINDOW.1),
                    reduce_motion,
                },
                &measure,
            );
            with_panel(svg, &panel, room_of(state).0 + PANEL_GAP)
        }
        None => svg,
    }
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
                follow.step_at = std::time::Instant::now()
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
            follow.step_at = std::time::Instant::now()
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
