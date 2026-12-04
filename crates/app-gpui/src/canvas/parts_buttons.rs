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
    button_drawing, hit_box, ButtonColors, ButtonLight, ButtonSpec, EDGE, HEIGHT, WORDS_PAD,
    WORDS_SIZE,
};
use crate::canvas::draw::lens::lens_ops;
use crate::canvas::draw::marks::MarkId;
use crate::canvas::draw::shape::Pt;
use crate::canvas::parts::PRESS_DOWN;
use crate::canvas::parts_frame::{mix, ActionKey, DrawOp, Hit, Measure, Target, Thing};

/// How the pointer moves the glass, smoothed by the picture's state
/// (`PartsState::glass_now`): where the light sits, and the parallax.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Glass {
    /// The pointer as the light follows it (it trails the pointer by about
    /// 120 ms), in the picture's own coordinates.
    pub at: Pt,
    /// 1 while the pointer is on the picture, 0 when it is away (the light
    /// goes back to its place at the top left).
    pub presence: f32,
    /// The pointer's place in the window from -1 to 1 on each side, turned
    /// round and smoothed over 200 ms: the foreground moves by this times
    /// `BUTTON_PARALLAX` or `TEXT_PARALLAX`. Zero with Motion: Less.
    pub parallax: Pt,
}

/// How far the glass and the words of the foreground move, at most.
pub const BUTTON_PARALLAX: f32 = 4.0;
pub const TEXT_PARALLAX: f32 = 2.0;
/// The light on a button falls off over this distance from the pointer.
pub const LIGHT_REACH: f32 = 300.0;

impl Glass {
    /// How far the glass of buttons is moved.
    pub fn button_shift(&self) -> Pt {
        point(
            self.parallax.x * BUTTON_PARALLAX,
            self.parallax.y * BUTTON_PARALLAX,
        )
    }

    /// How far the foreground words are moved.
    pub fn text_shift(&self) -> Pt {
        point(
            self.parallax.x * TEXT_PARALLAX,
            self.parallax.y * TEXT_PARALLAX,
        )
    }

    /// The light on a button whose middle is `center`: from the top left
    /// at rest, turned toward the pointer by how near it is.
    pub fn light_on(&self, center: Pt) -> ButtonLight {
        let rest = ButtonLight::REST;
        let (dx, dy) = (self.at.x - center.x, self.at.y - center.y);
        let d = (dx * dx + dy * dy).sqrt();
        let near = (1.0 - d / LIGHT_REACH).clamp(0.0, 1.0);
        let w = self.presence.clamp(0.0, 1.0) * near * near * (3.0 - 2.0 * near);
        if w <= 0.0 || d < 1.0 {
            return rest;
        }
        let (tx, ty) = (dx / d, dy / d);
        let (x, y) = (
            rest.dir.0 * (1.0 - w) + tx * w,
            rest.dir.1 * (1.0 - w) + ty * w,
        );
        let len = (x * x + y * y).sqrt().max(1e-3);
        ButtonLight {
            dir: (x / len, y / len),
            boost: 1.0 + 0.45 * w,
        }
    }
}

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
    /// The light and the parallax (`Glass::default()` is none).
    pub glass: Glass,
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
    pub light: ButtonLight,
    pub stretch: f32,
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
            light: look.light,
            stretch: look.stretch,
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
    if look.mark.is_none() && !look.words.is_empty() {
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

/// A blob of plain glass `width` wide with nothing in it, the drop the
/// buttons of a hovered feature grow out of and merge back into. It is no
/// button: it takes no clicks and is not counted as one.
#[allow(clippy::too_many_arguments, reason = "what one blob needs")]
pub fn blob_ops(
    ops: &mut Vec<DrawOp>,
    key: ActionKey,
    width: f32,
    left: f32,
    middle: f32,
    opacity: f32,
    now: &ButtonsNow,
    measure: &dyn Measure,
) {
    let shift = if now.reduce_motion {
        point(0.0, 0.0)
    } else {
        now.glass.button_shift()
    };
    let (left, middle) = (left + shift.x, middle + shift.y);
    let light = if now.reduce_motion {
        ButtonLight::REST
    } else {
        now.glass.light_on(point(left + width / 2.0, middle))
    };
    let look = ButtonLook {
        label: "",
        words: "",
        words_width: 0.0,
        mark: None,
        width,
        main: false,
        can: true,
        beat: ButtonBeat::default(),
        reduce_motion: now.reduce_motion,
        colors: now.colors,
        what: Thing::KeyLens(key),
        words_what: Thing::KeyLens(key),
        hint_what: Thing::KeyLens(key),
        lens_what: Thing::KeyLens(key),
        light,
        stretch: 0.0,
    };
    button_commands(ops, None, &look, left, middle, (opacity, 0.0), measure);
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
    // The glass floats over the picture: it moves with the pointer's place
    // in the window, a few pixels, and the light on it turns toward the
    // pointer. With Motion: Less it stays and the light stays at rest.
    let shift = if now.reduce_motion {
        point(0.0, 0.0)
    } else {
        now.glass.button_shift()
    };
    let (left, middle) = (left + shift.x, middle + shift.y);
    let light = if now.reduce_motion {
        ButtonLight::REST
    } else {
        now.glass.light_on(point(left + plan.width / 2.0, middle))
    };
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
        light,
        // "How it works" leads a little when it is pressed.
        stretch: if key == ActionKey::WalkThis {
            0.08
        } else {
            0.0
        },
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
                glass: Glass::default(),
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
            assert!(words.split(' ').count() <= 4, "{words:?}");
        }
        for words in [
            crate::canvas::ways_in::WAY_ONE_SAVED,
            crate::canvas::ways_in::WAY_ONE_CONTINUE,
            crate::canvas::ways_in::GO_WORDS,
            crate::canvas::ways_in::MAP_WORDS,
            crate::views::welcome::FOLDER_GONE_BACK,
        ] {
            assert!(starts_properly(words), "{words:?}");
            assert!(words.split(' ').count() <= 4, "{words:?}");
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
    fn the_light_turns_toward_a_near_pointer_and_rests_far_from_it() {
        let center = gpui::point(500.0, 400.0);
        let rest = ButtonLight::REST;
        let glass = |x: f32, y: f32, presence: f32| Glass {
            at: gpui::point(x, y),
            presence,
            parallax: gpui::point(0.0, 0.0),
        };
        // Away from the picture, or too far: at rest.
        assert_eq!(glass(520.0, 410.0, 0.0).light_on(center), rest);
        assert_eq!(glass(900.0, 400.0, 1.0).light_on(center), rest);
        // Close on the right: the light comes from the right, and stronger.
        let near = glass(560.0, 400.0, 1.0).light_on(center);
        assert!(near.dir.0 > 0.5, "{near:?}");
        assert!(near.boost > rest.boost);
        // Halfway, it is between the two.
        let half = glass(650.0, 400.0, 1.0).light_on(center);
        assert!(
            half.dir.0 > rest.dir.0 && half.dir.0 < near.dir.0,
            "{half:?}"
        );
        // A unit direction always.
        for light in [near, half] {
            let len = (light.dir.0.powi(2) + light.dir.1.powi(2)).sqrt();
            assert!((len - 1.0).abs() < 1e-4);
        }
        // The foreground moves at most 4 px for glass and 2 px for words.
        let far = Glass {
            parallax: gpui::point(1.0, -1.0),
            ..Glass::default()
        };
        assert_eq!(far.button_shift(), gpui::point(4.0, -4.0));
        assert_eq!(far.text_shift(), gpui::point(2.0, -2.0));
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
