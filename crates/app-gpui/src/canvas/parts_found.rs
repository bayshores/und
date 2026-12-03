//! The picture with the places that match a person's own words (the
//! third way in, board C1): where each place stands, how the boxes look,
//! the numbered flags, the top line that repeats what was typed, and the
//! notes on the best three.
//!
//! Like `parts_frame.rs`, everything here is worked out without a window,
//! as drawing commands. The matching itself is `und_core::find_words`.

use gpui::{point, size, Bounds, FontWeight};
use und_core::find_words::Found;
use und_core::layout_parts::{BlockRef, PartsScene, SlabRef};
use und_core::view::GraphIndex;

use crate::canvas::draw::shape::Pt;
use crate::canvas::parts_follow::{Look, StopOn};
use crate::canvas::parts_frame::{DrawOp, Measure, PartsColors, Piece, Thing};

/// The most places shown on the picture, numbered 1 to 9.
pub const MOST_SHOWN: usize = 9;
/// The places with a note that says why they match.
pub const NOTED: usize = 3;

/// One place that matches, where it stands on the picture.
#[derive(Clone, Debug, PartialEq)]
pub struct FoundPlace {
    pub on: StopOn,
    /// The name that matched, as the code writes it.
    pub name: String,
    /// The file's path in the project, and the line.
    pub path: String,
    pub line: u32,
    /// The typed words it matched.
    pub words: Vec<String>,
}

/// The places found for what was typed.
#[derive(Clone, Debug, PartialEq)]
pub struct FoundState {
    pub typed: String,
    /// The best first, each box once.
    pub places: Vec<FoundPlace>,
    /// The place Enter opens and P pins.
    pub chosen: usize,
    /// The chosen place's file is pinned for the agent.
    pub pinned: bool,
}

impl FoundState {
    pub fn chosen_place(&self) -> Option<&FoundPlace> {
        self.places.get(self.chosen)
    }

    /// The number of the place on `on`, from 0.
    fn number_on(&self, on: StopOn) -> Option<usize> {
        self.places.iter().position(|place| place.on == on)
    }
}

/// Where node `node` stands on the picture: its own block, else its
/// file's slab.
pub fn place_on(scene: &PartsScene, index: &GraphIndex, node: usize) -> StopOn {
    let file = index.file_of(node).unwrap_or(node);
    let mut on = StopOn::Nowhere;
    for (g, ground) in scene.grounds.iter().enumerate() {
        for (s, slab) in ground.slabs.iter().enumerate() {
            if let Some(b) = slab.blocks.iter().position(|block| block.node == node) {
                return StopOn::Block(BlockRef {
                    ground: g,
                    slab: s,
                    block: b,
                });
            }
            if slab.file == file && on == StopOn::Nowhere {
                on = StopOn::Slab(SlabRef { ground: g, slab: s });
            }
        }
    }
    on
}

/// The places of `found` that stand on the picture, each box once, at
/// most `MOST_SHOWN`.
pub fn places_of(scene: &PartsScene, index: &GraphIndex, found: &[Found]) -> Vec<FoundPlace> {
    let mut places: Vec<FoundPlace> = Vec::new();
    for found in found {
        let on = place_on(scene, index, found.node);
        if on == StopOn::Nowhere || places.iter().any(|place| place.on == on) {
            continue;
        }
        places.push(FoundPlace {
            on,
            name: found.name.clone(),
            path: found.path.clone(),
            line: found.line,
            words: found.words.clone(),
        });
        if places.len() == MOST_SHOWN {
            break;
        }
    }
    places
}

/// The top line: what was typed, its matched words in the accent color,
/// and how many places match.
pub fn top_line_pieces(found: &FoundState, colors: &PartsColors, size: f32) -> Vec<Piece> {
    let matched = |word: &str| {
        let word = word.to_lowercase();
        found.places.iter().any(|place| place.words.contains(&word))
    };
    let mut pieces: Vec<Piece> = found
        .typed
        .split_whitespace()
        .map(|word| {
            let bare: String = word.chars().filter(|ch| ch.is_alphanumeric()).collect();
            if matched(&bare) {
                Piece::plain(word, colors.accent, size).bold()
            } else {
                Piece::plain(word, colors.text, size).bold()
            }
        })
        .collect();
    let count = found.places.len();
    let rest = if count == 1 {
        "place in the code matches"
    } else {
        "places in the code match"
    };
    pieces.push(
        Piece::plain(&count.to_string(), colors.text, size * 0.62)
            .bold()
            .on_new_row(),
    );
    pieces.push(Piece::plain(rest, colors.text, size * 0.62));
    pieces
}

impl FoundState {
    /// How the box on `on` looks, in the looks of following a request:
    /// the chosen place as the stop the reader is at, the other places
    /// as stops passed, the rest dim.
    pub fn look(&self, on: StopOn) -> Look {
        match self.number_on(on) {
            Some(n) if n == self.chosen => Look::Now,
            Some(_) => Look::Done,
            None => Look::Dim,
        }
    }
}

/// The sentence of the note on place `place`: its name and the words it
/// matched, and where it is.
pub fn note_pieces(
    place: &FoundPlace,
    colors: &PartsColors,
    size: f32,
    place_size: f32,
) -> Vec<Piece> {
    let mut pieces = vec![
        Piece::plain(&place.name, colors.text, size)
            .bold()
            .mono()
            .whole(),
        Piece::plain("matches", colors.text, size),
    ];
    for (k, word) in place.words.iter().enumerate() {
        if k > 0 {
            pieces.push(Piece::plain("and", colors.text, size));
        }
        pieces.push(Piece::plain(word, colors.accent, size).bold());
    }
    pieces.push(
        Piece::plain(
            &format!("{}:{}", place.path, place.line),
            colors.accent,
            place_size,
        )
        .mono()
        .on_new_row(),
    );
    pieces
}

const FLAG_POLE: f32 = 20.0;
const FLAG_RADIUS: f32 = 10.0;
const FLAG_NUMBER_SIZE: f32 = 12.0;

/// Where the flag standing on `roof` is, pole included.
pub fn flag_bounds(roof: Pt) -> Bounds<f32> {
    Bounds {
        origin: point(roof.x - FLAG_RADIUS, roof.y - FLAG_POLE - 2.0 * FLAG_RADIUS),
        size: size(2.0 * FLAG_RADIUS, FLAG_POLE + 2.0 * FLAG_RADIUS),
    }
}

/// The numbered flag of place `number` on its roof: filled for the
/// chosen place, a ring for the others.
pub fn flag_ops(
    ops: &mut Vec<DrawOp>,
    found: &FoundState,
    number: usize,
    roof: Pt,
    colors: &PartsColors,
    measure: &dyn Measure,
) {
    let what = Thing::Flag(number);
    let center = point(roof.x, roof.y - FLAG_POLE - FLAG_RADIUS);
    ops.push(DrawOp::Line {
        from: roof,
        to: point(center.x, center.y + FLAG_RADIUS),
        width: 1.0,
        color: colors.text.opacity(0.6),
        what,
    });
    let chosen = number == found.chosen;
    ops.push(DrawOp::Ellipse {
        center,
        rx: FLAG_RADIUS,
        ry: FLAG_RADIUS,
        color: if chosen {
            colors.accent
        } else {
            colors.canvas.opacity(0.85)
        },
        what,
    });
    if !chosen {
        ops.push(DrawOp::Ring {
            points: crate::canvas::parts_paint::ellipse_points(center, FLAG_RADIUS, FLAG_RADIUS),
            width: 1.2,
            color: colors.accent.opacity(0.9),
            what,
        });
    }
    let label = (number + 1).to_string();
    let width = measure.width(&label, FLAG_NUMBER_SIZE, FontWeight::BOLD, false);
    ops.push(DrawOp::Text {
        text: label,
        at: point(center.x - width / 2.0, center.y - 9.0),
        size: FLAG_NUMBER_SIZE,
        line_height: 18.0,
        color: if chosen { colors.canvas } else { colors.text },
        weight: FontWeight::BOLD,
        mono: false,
        halo: None,
        what,
    });
}

#[cfg(test)]
mod tests {
    use und_core::find_words::find;
    use und_core::view::GraphIndex;

    use super::*;
    use crate::canvas::parts::{sample, ModeNow, PartsPicture};
    use crate::canvas::parts_frame::{
        build_frame, ActionKey, Frame, FrameInput, NoteKind, FIRST_CAMERA,
    };
    use crate::canvas::parts_svg::{fonts_folder, FontMeasure};
    use crate::theme::ThemeTokens;

    const TYPED: &str = "make delete really delete";

    fn found_in(name: &str, typed: &str) -> (PartsPicture, GraphIndex, FoundState) {
        let (_, picture, index) = sample::picture_and_index(name, &[sample::FILES]);
        let found = find(&index, &picture.requests, typed);
        let places = places_of(&picture.scene, &index, &found);
        let state = FoundState {
            typed: typed.to_string(),
            places,
            chosen: 0,
            pinned: false,
        };
        (picture, index, state)
    }

    fn frame(picture: &PartsPicture, found: &FoundState) -> Frame {
        let colors = PartsColors::of(&ThemeTokens::static_noir());
        let now = ModeNow {
            found: Some(std::rc::Rc::new(found.clone())),
            ..ModeNow::default()
        };
        build_frame(
            &FrameInput {
                scene: &picture.scene,
                words: &picture.words,
                camera: FIRST_CAMERA,
                colors: &colors,
                size: (1424.0, 838.0),
                t: 30.0,
                reduce_motion: true,
                pointer: None,
                press: None,
                follow: [None; 3],
                mode: now.with(picture, 1424.0, true),
            },
            &FontMeasure::new(&fonts_folder()),
        )
    }

    fn texts(frame: &Frame, what: impl Fn(Thing) -> bool) -> String {
        frame
            .ops
            .iter()
            .filter_map(|op| match op {
                DrawOp::Text { text, what: w, .. } if what(*w) => Some(text.as_str()),
                _ => None,
            })
            .collect::<Vec<_>>()
            .join(" ")
    }

    #[test]
    fn no_note_dot_covers_a_name() {
        let (picture, _, found) = found_in("found-dots", TYPED);
        let frame = frame(&picture, &found);
        let measure = FontMeasure::new(&fonts_folder());
        assert_eq!(
            crate::canvas::parts_frame::dots_on_names(&frame, &measure),
            Vec::<String>::new()
        );
    }

    #[test]
    fn delete_lights_the_function_that_deletes_first() {
        let (picture, _, found) = found_in("found-delete", TYPED);
        let best = &found.places[0];
        assert_eq!(best.name, "deleteScan");
        assert_eq!(best.path, "src/api.ts");
        assert_eq!(best.words, ["delete"]);
        assert!(matches!(best.on, StopOn::Block(_)));
        // Each box once.
        for (k, place) in found.places.iter().enumerate() {
            assert!(!found.places[..k].iter().any(|other| other.on == place.on));
        }
        assert!(found.places.len() <= MOST_SHOWN);
        let _ = picture;
    }

    #[test]
    fn the_found_picture_repeats_the_words_numbers_the_places_and_notes_three() {
        let (picture, _, found) = found_in("found-frame", "create or list scans");
        assert!(found.places.len() > NOTED, "{:?}", found.places);
        let frame = frame(&picture, &found);
        // The top line: what was typed, and how many places match.
        let line = texts(&frame, |what| what == Thing::TopLine);
        assert!(line.starts_with("create or list scans"), "{line}");
        assert!(
            line.ends_with(&format!("{} places in the code match", found.places.len())),
            "{line}"
        );
        // A numbered flag on each place.
        let flags: Vec<String> = (0..found.places.len())
            .map(|n| texts(&frame, |what| what == Thing::Flag(n)))
            .collect();
        let numbers: Vec<String> = (1..=found.places.len()).map(|n| n.to_string()).collect();
        assert_eq!(flags, numbers);
        // Notes on the best three: the name, the words, the file and line.
        for (n, place) in found.places.iter().enumerate() {
            let note = texts(&frame, |what| what == Thing::Note(NoteKind::Match(n as u8)));
            if n < NOTED {
                assert!(note.starts_with(&place.name), "{note}");
                assert!(note.contains(&place.words[0]), "{note}");
                assert!(
                    note.ends_with(&format!("{}:{}", place.path, place.line)),
                    "{note}"
                );
            } else {
                assert!(note.is_empty());
            }
        }
        for kind in NoteKind::ALL {
            assert!(texts(&frame, |what| what == Thing::Note(kind)).is_empty());
        }
        // The keys: open the code, pin it.
        let keys = |frame: &Frame| -> Vec<ActionKey> {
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
        };
        assert_eq!(keys(&frame), [ActionKey::OpenFound, ActionKey::Pin]);
        let pinned = FoundState {
            pinned: true,
            ..found.clone()
        };
        assert_eq!(
            keys(&self::frame(&picture, &pinned)),
            [ActionKey::OpenFound, ActionKey::Unpin]
        );
    }

    #[test]
    fn the_found_places_take_the_looks_of_following() {
        let (_, _, found) = found_in("found-looks", "create or list scans");
        assert_eq!(found.look(found.places[0].on), Look::Now);
        assert_eq!(found.look(found.places[1].on), Look::Done);
        assert_eq!(found.look(StopOn::Nowhere), Look::Dim);
    }
}
