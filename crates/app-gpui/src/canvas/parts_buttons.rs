//! The buttons of the picture's screens: what each action looks like (a
//! mark or a short word), how wide its button is, and the drawing
//! commands and the hit box of one button.
//!
//! One place for every screen, so a button looks and reacts the same
//! wherever it stands. The look itself is `canvas::draw::button`, the
//! timing is `anim::button`, and a click on a button runs the same code as
//! its key (`PartsState::press_action`).

use gpui::{point, size, Bounds, FontWeight, Hsla};

use crate::anim::button::{sink, ButtonBeat};
use crate::canvas::draw::button::{
    button_drawing, hit_box, ButtonColors, ButtonSpec, EDGE, HEIGHT, WORDS_PAD, WORDS_SIZE,
};
use crate::canvas::draw::lens::lens_ops;
use crate::canvas::draw::marks::MarkId;
use crate::canvas::parts::PRESS_DOWN;
use crate::canvas::parts_frame::{mix, ActionKey, DrawOp, Hit, Measure, Target, Thing};

/// The line box of the words on a button.
pub const WORDS_LINE: f32 = 20.0;
/// The key shown above a pointed button: its size, its line box, and how
/// far above the button it stands.
const HINT_SIZE: f32 = 11.0;
const HINT_LINE: f32 = 14.0;
const HINT_RISE: f32 = 6.0;
/// The room a row of buttons keeps above its middle for the key that shows
/// on a pointed button, and below it for the edge.
pub const ROW_ABOVE: f32 = HEIGHT / 2.0 + HINT_RISE + HINT_LINE;
pub const ROW_BELOW: f32 = HEIGHT / 2.0 + EDGE;
/// The gap between two buttons of a row.
pub use crate::canvas::draw::button::GAP;

/// The mark an action wears instead of words, if it has one: rename,
/// hide, next and back. Every other action keeps a short plain word.
pub fn mark_of(key: ActionKey) -> Option<MarkId> {
    match key {
        ActionKey::Rename => Some(MarkId::Rename),
        ActionKey::Hide => Some(MarkId::Hide),
        ActionKey::Next => Some(MarkId::Next),
        ActionKey::Back => Some(MarkId::Back),
        _ => None,
    }
}

/// One button before it is placed: its action, its words (shown when it
/// has no mark) and its width.
#[derive(Clone, Debug)]
pub struct ButtonPlan {
    pub key: ActionKey,
    pub words: String,
    pub mark: Option<MarkId>,
    pub width: f32,
    words_width: f32,
}

impl ButtonPlan {
    /// The button of `key` with `words` on it, measured.
    pub fn new(key: ActionKey, words: String, measure: &dyn Measure) -> Self {
        let mark = mark_of(key);
        let words_width = measure.width(&words, WORDS_SIZE, FontWeight::NORMAL, false);
        let width = match mark {
            Some(_) => HEIGHT,
            None => (words_width + 2.0 * WORDS_PAD).max(HEIGHT),
        };
        ButtonPlan {
            key,
            words,
            mark,
            width,
            words_width,
        }
    }

    /// The button of `key` with the plain words of its action.
    pub fn plain(key: ActionKey, measure: &dyn Measure) -> Self {
        Self::new(key, key.words().to_string(), measure)
    }

    /// Where a click counts when the button's left edge is at `left` and
    /// its middle on the line `middle`.
    pub fn hit(&self, left: f32, middle: f32) -> Hit {
        Hit {
            target: Target::Key(self.key),
            area: hit_box(left, middle, self.width),
            group: 0,
        }
    }

    /// The box the button covers at rest, its edge included.
    pub fn bounds(&self, left: f32, middle: f32) -> Bounds<f32> {
        Bounds {
            origin: point(left, middle - HEIGHT / 2.0),
            size: size(self.width, HEIGHT + EDGE),
        }
    }
}

/// How a button looks while its key is down: it goes down at once, stays
/// until the action runs (`PRESS_DOWN`) and comes back up. `seconds` is
/// the time since the key went down.
pub fn key_press_beat(seconds: f32, reduce_motion: bool) -> ButtonBeat {
    let down_ms = PRESS_DOWN.as_secs_f32() * 1000.0;
    let ms = seconds * 1000.0;
    let held = ms < down_ms;
    let pressed = sink(held, ms, Some(ms - down_ms), reduce_motion);
    let lit = if held || pressed > 0.0 { 0.6 } else { 0.0 };
    ButtonBeat {
        lit,
        sink: pressed,
        cannot_since: None,
    }
}

/// What the buttons of a frame are doing: the pointer's and the keys' beats
/// and the actions that cannot be done now.
#[derive(Clone, Copy)]
pub struct ButtonsNow<'a> {
    pub colors: &'a ButtonColors,
    /// The beats of the buttons the pointer is doing something with
    /// (`anim::button::ButtonTracker`).
    pub beats: &'a [(ActionKey, ButtonBeat)],
    /// The actions that cannot be done now.
    pub cannot: &'a [ActionKey],
    /// A key going down: which, and seconds since.
    pub press: Option<(ActionKey, f32)>,
    pub reduce_motion: bool,
}

impl ButtonsNow<'_> {
    /// How `key`'s button looks and moves: the pointer's beat, and a key
    /// press sinking it as a click does.
    pub fn beat_of(&self, key: ActionKey) -> ButtonBeat {
        let mut beat = self
            .beats
            .iter()
            .find(|(of, _)| *of == key)
            .map(|(_, beat)| *beat)
            .unwrap_or_default();
        if let Some((down, seconds)) = self.press {
            if down == key {
                let pressed = key_press_beat(seconds, self.reduce_motion);
                beat.sink = beat.sink.max(pressed.sink);
                beat.lit = beat.lit.max(pressed.lit);
            }
        }
        beat
    }

    pub fn can(&self, key: ActionKey) -> bool {
        !self.cannot.contains(&key)
    }
}

/// What a button is, where it is and what it is doing, for
/// `button_commands`. The things name the commands for the tests.
pub struct ButtonLook<'a> {
    /// The key that does the same, shown above the button on point.
    pub label: &'static str,
    pub words: &'a str,
    pub words_width: f32,
    pub mark: Option<MarkId>,
    pub width: f32,
    pub main: bool,
    pub can: bool,
    pub beat: ButtonBeat,
    pub reduce_motion: bool,
    pub colors: &'a ButtonColors,
    pub what: Thing,
    pub words_what: Thing,
    pub hint_what: Thing,
    pub lens_what: Thing,
}

/// The drawing commands of one button: the glass first (the picture in
/// `under`, else in `ops`, drawn again inside the button's shape), its
/// shapes, the words on it when it has no mark, and above it the key that
/// does the same, while it is pointed at. `left` and `middle` are its place at rest; `opacity` and
/// `drop_px` are for the way it arrives.
pub fn button_commands(
    ops: &mut Vec<DrawOp>,
    under: Option<&[DrawOp]>,
    look: &ButtonLook,
    left: f32,
    middle: f32,
    (opacity, drop_px): (f32, f32),
    measure: &dyn Measure,
) {
    let drawing = button_drawing(
        &ButtonSpec {
            left,
            middle,
            width: look.width,
            mark: look.mark,
            main: look.main,
            can: look.can,
            beat: look.beat,
            reduce_motion: look.reduce_motion,
            opacity,
            drop_px,
        },
        look.colors,
    );
    let center = drawing.center;
    let ink: Hsla = drawing.ink;
    let top = drawing.ring.bounds.origin.y;
    // A soft, diffuse shadow under the glass: layers of dark, each larger
    // and fainter, a little lower than the button. It shows over the
    // picture and hardly at all over empty canvas.
    let face = drawing.ring.bounds;
    for i in 0..5 {
        let grow = 1.5 * i as f32;
        ops.push(DrawOp::Rect {
            bounds: gpui::Bounds {
                origin: point(face.origin.x - grow, face.origin.y + 3.0 - grow),
                size: gpui::size(face.size.width + 2.0 * grow, face.size.height + 2.0 * grow),
            },
            radius: face.size.height / 2.0 + grow,
            fill: Hsla {
                a: 0.075 * (1.0 - i as f32 / 5.0) * opacity,
                ..look.colors.shadow
            },
            border: None,
            what: look.lens_what,
        });
    }
    // The glass first: the picture under the button, drawn again inside
    // its shape a little larger and brighter.
    let lens = lens_ops(
        under.unwrap_or(ops),
        &drawing.outline,
        center,
        look.colors.canvas,
        look.colors.light,
        opacity,
        look.lens_what,
    );
    ops.extend(lens);
    ops.push(DrawOp::Button {
        drawing: Box::new(drawing),
        what: look.what,
    });
    if look.mark.is_none() {
        ops.push(DrawOp::Text {
            text: look.words.to_string(),
            at: point(
                center.x - look.words_width / 2.0,
                center.y - WORDS_LINE / 2.0,
            ),
            size: WORDS_SIZE,
            line_height: WORDS_LINE,
            color: ink,
            weight: FontWeight::NORMAL,
            mono: false,
            halo: None,
            what: look.words_what,
        });
    }
    // A key that only repeats what the button shows is not shown: the
    // arrow keys over the arrow marks of next and back.
    let repeats = matches!(look.mark, Some(MarkId::Next | MarkId::Back));
    if look.can && look.beat.lit > 0.02 && !repeats {
        let width = measure.width(look.label, HINT_SIZE, FontWeight::NORMAL, true);
        let color = mix(look.colors.ink, look.colors.light, 0.4);
        ops.push(DrawOp::Text {
            text: look.label.to_string(),
            at: point(center.x - width / 2.0, top - HINT_RISE - HINT_LINE),
            size: HINT_SIZE,
            line_height: HINT_LINE,
            color: Hsla {
                a: color.a * look.beat.lit * opacity,
                ..color
            },
            weight: FontWeight::NORMAL,
            mono: true,
            halo: None,
            what: look.hint_what,
        });
    }
}

/// The drawing commands of the button of an action: `button_commands`
/// with what the frame knows about it.
pub fn button_ops(
    ops: &mut Vec<DrawOp>,
    plan: &ButtonPlan,
    left: f32,
    middle: f32,
    arrival: (f32, f32),
    now: &ButtonsNow,
    measure: &dyn Measure,
) {
    let key = plan.key;
    let look = ButtonLook {
        label: key.label(),
        words: &plan.words,
        words_width: plan.words_width,
        mark: plan.mark,
        width: plan.width,
        main: key.is_main(),
        can: now.can(key),
        beat: now.beat_of(key),
        reduce_motion: now.reduce_motion,
        colors: now.colors,
        what: Thing::Key(key),
        words_what: Thing::KeyWords(key),
        hint_what: Thing::KeyHint(key),
        lens_what: Thing::KeyLens(key),
    };
    button_commands(ops, None, &look, left, middle, arrival, measure);
}

/// How far some part of a button (its face or its border) stands out from
/// the `canvas` color, as it lies on it: the biggest step of any color
/// channel, 0 to 1. A button under 0.05 cannot be told from the screen.
#[cfg(test)]
pub(crate) fn stands_out(
    drawing: &crate::canvas::draw::button::ButtonDrawing,
    canvas: Hsla,
) -> f32 {
    let step = |color: Hsla| {
        let (c, g) = (gpui::Rgba::from(color), gpui::Rgba::from(canvas));
        [(c.r, g.r), (c.g, g.g), (c.b, g.b)]
            .into_iter()
            .map(|(c, g)| ((c - g) * gpui::Rgba::from(color).a).abs())
            .fold(0.0_f32, f32::max)
    };
    [drawing.face.top, drawing.face.bottom]
        .into_iter()
        .chain(drawing.rim.iter().map(|(_, color)| *color))
        .map(step)
        .fold(0.0_f32, f32::max)
}

/// What is wrong with the buttons of a frame, for the tests of every
/// screen: a hit box that is not its drawn shape plus at most `HIT_REACH`
/// above and below, a button without a hit box (or a hit box without a
/// button), two buttons that overlap, and a button outside the room. `what`
/// names the frame in each line.
#[cfg(test)]
pub(crate) fn button_faults(
    hits: &[Hit],
    ops: &[DrawOp],
    room: (f32, f32),
    canvas: Hsla,
    what: &str,
) -> Vec<String> {
    use crate::canvas::draw::button::HIT_REACH;

    let edges = |b: &Bounds<f32>| {
        (
            b.origin.x,
            b.origin.y,
            b.origin.x + b.size.width,
            b.origin.y + b.size.height,
        )
    };
    let crosses = |a: (f32, f32, f32, f32), b: (f32, f32, f32, f32)| {
        a.0 < b.2 && b.0 < a.2 && a.1 < b.3 && b.1 < a.3
    };
    let mut faults = Vec::new();
    let mut shapes: Vec<(ActionKey, (f32, f32, f32, f32))> = Vec::new();
    for op in ops {
        let DrawOp::Button { drawing, what: of } = op else {
            continue;
        };
        let Thing::Key(key) = of else { continue };
        let seen = stands_out(drawing, canvas);
        if seen < 0.05 {
            faults.push(format!(
                "{what}: {key:?} cannot be told from the canvas (step {seen:.3})"
            ));
        }
        let ring = edges(&drawing.ring.bounds);
        let shape = (ring.0, ring.1, ring.2, ring.3 + EDGE);
        let matching: Vec<&Hit> = hits
            .iter()
            .filter(|hit| hit.target == Target::Key(*key) && hit.group == 0)
            .collect();
        let Some(hit) = matching.first() else {
            faults.push(format!("{what}: {key:?} has no hit box"));
            continue;
        };
        if matching.len() > 1 {
            faults.push(format!("{what}: {key:?} has {} hit boxes", matching.len()));
        }
        let area = edges(&hit.area);
        // The box starts and ends with the shape across, and reaches at
        // most `HIT_REACH` past it above and below; a button nudged
        // down 2 px (pressed, or shaking) stays inside it.
        let across = (area.0 - shape.0).abs() <= 3.0 && (area.2 - shape.2).abs() <= 3.0;
        let above = shape.1 - area.1;
        let below = area.3 - shape.3;
        if !across
            || above > HIT_REACH + 0.01
            || below > HIT_REACH + 0.01
            || above < -0.01
            || below < -0.01
        {
            faults.push(format!(
                "{what}: {key:?} hit {area:?} is not its shape {shape:?} plus {HIT_REACH} px"
            ));
        }
        if shape.0 < 0.0 || shape.1 < 0.0 || shape.2 > room.0 || shape.3 > room.1 {
            faults.push(format!(
                "{what}: {key:?} {shape:?} is outside the room {room:?}"
            ));
        }
        shapes.push((*key, shape));
    }
    for (n, (a, shape_a)) in shapes.iter().enumerate() {
        for (b, shape_b) in &shapes[n + 1..] {
            if crosses(*shape_a, *shape_b) {
                faults.push(format!("{what}: the buttons {a:?} and {b:?} overlap"));
            }
        }
    }
    for hit in hits {
        if let Target::Key(key) = hit.target {
            if !shapes.iter().any(|(of, _)| *of == key) {
                faults.push(format!("{what}: {key:?} has a hit box but no button"));
            }
        }
    }
    faults
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fixed;

    impl Measure for Fixed {
        fn width(&self, text: &str, size: f32, _weight: FontWeight, mono: bool) -> f32 {
            text.chars().count() as f32 * size * if mono { 0.6 } else { 0.5 }
        }
    }

    #[test]
    fn only_rename_hide_next_and_back_wear_a_mark() {
        let with_mark: Vec<ActionKey> = ActionKey::ALL
            .into_iter()
            .filter(|key| mark_of(*key).is_some())
            .collect();
        assert_eq!(
            with_mark,
            [
                ActionKey::Next,
                ActionKey::Back,
                ActionKey::Rename,
                ActionKey::Hide
            ]
        );
    }

    #[test]
    fn a_mark_button_is_a_circle_and_a_word_button_a_capsule_of_the_same_height() {
        let next = ButtonPlan::plain(ActionKey::Next, &Fixed);
        assert_eq!(next.width, HEIGHT);
        let follow = ButtonPlan::plain(ActionKey::Main, &Fixed);
        assert_eq!(
            follow.width,
            (ActionKey::Main.words().chars().count() as f32 * WORDS_SIZE * 0.5) + 2.0 * WORDS_PAD
        );
        assert!(follow.width > HEIGHT);
    }

    #[test]
    fn a_pointed_button_never_shows_a_key_that_repeats_what_it_shows() {
        use crate::canvas::draw::button::ButtonColors;
        use crate::theme::ThemeMode;
        let colors = ButtonColors::of(
            gpui::hsla(0.66, 0.2, 0.05, 1.0),
            gpui::hsla(0.0, 0.0, 0.9, 1.0),
            gpui::hsla(0.0, 0.0, 0.6, 1.0),
            ThemeMode::Dark,
        );
        let lit = ButtonBeat {
            lit: 1.0,
            sink: 0.0,
            cannot_since: None,
        };
        let mut hinted = Vec::new();
        for key in ActionKey::ALL {
            let beats = [(key, lit)];
            let now = ButtonsNow {
                colors: &colors,
                beats: &beats,
                cannot: &[],
                press: None,
                reduce_motion: false,
            };
            let mut ops = Vec::new();
            button_ops(
                &mut ops,
                &ButtonPlan::plain(key, &Fixed),
                100.0,
                300.0,
                (1.0, 0.0),
                &now,
                &Fixed,
            );
            let hint = ops.iter().any(|op| {
                matches!(
                    op,
                    DrawOp::Text {
                        what: Thing::KeyHint(_),
                        ..
                    }
                )
            });
            if hint {
                hinted.push(key);
            }
            // The arrow keys over the arrow marks of next and back: no
            // hint at all.
            if matches!(key, ActionKey::Next | ActionKey::Back) {
                assert!(!hint, "{key:?} shows an arrow over an arrow");
            }
        }
        // Every other action shows its key (Enter over a word is fine).
        assert!(hinted.contains(&ActionKey::Main));
        assert!(hinted.contains(&ActionKey::Rename));
        assert!(!hinted.contains(&ActionKey::Next) && !hinted.contains(&ActionKey::Back));
        assert_eq!(hinted.len(), ActionKey::ALL.len() - 2);
    }

    /// A label starts with a capital letter, or with a name written as
    /// the code writes it.
    fn starts_properly(label: &str) -> bool {
        label.chars().next().is_some_and(char::is_uppercase)
    }

    #[test]
    fn every_button_label_starts_with_a_capital_letter() {
        for key in ActionKey::ALL {
            let words = key.words();
            assert!(starts_properly(words), "{key:?}: {words:?}");
            // A label is a few plain words, not a sentence.
            assert!(words.split(' ').count() <= 4, "{key:?}: {words:?}");
        }
        // The first screen's buttons, and the commands picture's paging.
        for words in crate::canvas::ways_in::CHOICES {
            assert!(starts_properly(words), "{words:?}");
        }
        for words in [
            crate::canvas::ways_in::GO_WORDS,
            crate::canvas::ways_in::MAP_WORDS,
        ] {
            assert!(starts_properly(words), "{words:?}");
        }
        for (page, pages) in [(0, 2), (1, 2)] {
            let said = crate::canvas::parts_commands::CommandWords {
                program: "und".to_string(),
                signs: Vec::new(),
                left_out: 3,
                page,
                pages,
                next_count: 3,
                shared: None,
                odd: None,
            };
            assert!(starts_properly(&said.next_words()), "{}", said.next_words());
        }
    }

    #[test]
    fn the_hit_box_of_a_plan_is_its_shape_plus_four_pixels() {
        let plan = ButtonPlan::plain(ActionKey::Walk, &Fixed);
        let hit = plan.hit(100.0, 300.0);
        let shape = plan.bounds(100.0, 300.0);
        assert_eq!(hit.target, Target::Key(ActionKey::Walk));
        assert_eq!(hit.area.origin.x, shape.origin.x);
        assert_eq!(hit.area.size.width, shape.size.width);
        assert!((shape.origin.y - hit.area.origin.y - 4.0).abs() < 1e-4);
        let (hit_bottom, shape_bottom) = (
            hit.area.origin.y + hit.area.size.height,
            shape.origin.y + shape.size.height,
        );
        assert!((hit_bottom - shape_bottom - 4.0).abs() < 1e-4);
    }
}
