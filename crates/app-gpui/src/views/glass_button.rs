//! One glass button of the picture's screens (`canvas::parts_buttons`),
//! standing among the window's other elements: the same glass and the same
//! short words on it, and a click on it runs `on_click`.

use gpui::{
    canvas, div, point, px, App, ClickEvent, Div, FontWeight, InteractiveElement, ParentElement,
    Stateful, StatefulInteractiveElement, Styled, Window,
};

use crate::anim::button::ButtonBeat;
use crate::canvas::draw::button::{ButtonColors, ButtonLight, HEIGHT, WORDS_PAD, WORDS_SIZE};
use crate::canvas::parts_buttons::{button_commands, ButtonLook};
use crate::canvas::parts_frame::{color, DrawOp, Measure, Thing};
use crate::canvas::parts_paint::{paint_ops, WindowMeasure};
use crate::platform;
use crate::theme::ThemeTokens;
use crate::views::glass::cursor_button_light;

/// Room above and below the glass for its soft shadow.
const SHADOW_ROOM: f32 = 6.0;

/// A glass button with `words` on it (sentence case, a few words), as wide
/// as its words. `main` gives it the lighter tint of the main action.
/// `key` is the key that does the same ("Esc", "⌘O"), shown above the
/// button only while the pointer is on it; never printed next to it.
pub fn glass_button(
    id: &'static str,
    words: &'static str,
    key: &'static str,
    main: bool,
    theme: &ThemeTokens,
    window: &Window,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let words_width = WindowMeasure { window }.width(words, WORDS_SIZE, FontWeight::NORMAL, false);
    let width = (words_width + 2.0 * WORDS_PAD).max(HEIGHT);
    let colors = ButtonColors::of(
        color(theme.canvas_bg),
        color(theme.text_primary),
        color(theme.text_secondary),
        theme.mode,
    );
    let reduce_motion = platform::reduce_motion_enabled();
    let glass = canvas(
        |_, _, _| (),
        move |bounds, _, window, cx| {
            let mouse = window.mouse_position();
            let pointed = bounds.contains(&mouse);
            let light = if pointed && !reduce_motion {
                cursor_button_light(bounds, mouse)
            } else {
                ButtonLight::REST
            };
            let ops = glass_ops(
                &GlassSpec {
                    words,
                    words_width,
                    key,
                    width,
                    main,
                    pointed,
                    reduce_motion,
                    light,
                },
                &colors,
                &WindowMeasure { window },
            );
            let origin = point(f32::from(bounds.origin.x), f32::from(bounds.origin.y));
            paint_ops(&ops, origin, window, cx);
        },
    )
    .w(px(width))
    .h(px(HEIGHT));
    div()
        .id(id)
        .debug_selector(move || id.to_string())
        .flex_shrink_0()
        .w(px(width))
        .h(px(HEIGHT))
        .my(px(SHADOW_ROOM / 2.0))
        .cursor_pointer()
        .active(|style| style.opacity(0.8))
        // The key above the button comes and goes with the pointer.
        .on_hover(|_, window, _| window.refresh())
        .on_click(on_click)
        .child(glass)
}

/// What one glass button shows at one moment.
struct GlassSpec {
    words: &'static str,
    words_width: f32,
    key: &'static str,
    width: f32,
    main: bool,
    /// The pointer is on the button: it lights, and its key shows.
    pointed: bool,
    reduce_motion: bool,
    light: ButtonLight,
}

/// The drawing commands of one glass button, from its top left corner.
fn glass_ops(spec: &GlassSpec, colors: &ButtonColors, measure: &dyn Measure) -> Vec<DrawOp> {
    let look = ButtonLook {
        label: spec.key,
        words: spec.words,
        words_width: spec.words_width,
        mark: None,
        width: spec.width,
        main: spec.main,
        can: true,
        beat: ButtonBeat {
            lit: if spec.pointed { 1.0 } else { 0.0 },
            ..ButtonBeat::default()
        },
        reduce_motion: spec.reduce_motion,
        colors,
        what: Thing::TopLine,
        words_what: Thing::TopLine,
        hint_what: Thing::TopLine,
        lens_what: Thing::TopLine,
        light: spec.light,
        stretch: 0.0,
    };
    let mut ops = Vec::new();
    button_commands(
        &mut ops,
        None,
        &look,
        0.0,
        HEIGHT / 2.0,
        (1.0, 0.0),
        measure,
    );
    ops
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Widths from the number of characters.
    struct CharMeasure;

    impl Measure for CharMeasure {
        fn width(&self, text: &str, size: f32, _: FontWeight, _: bool) -> f32 {
            text.chars().count() as f32 * size * 0.55
        }
    }

    fn texts(pointed: bool) -> Vec<String> {
        let colors = ButtonColors::of(
            color(0x101010),
            color(0xf0f0f0),
            color(0xa0a0a0),
            crate::theme::ThemeMode::Dark,
        );
        glass_ops(
            &GlassSpec {
                words: "Stop",
                words_width: 30.0,
                key: "Esc",
                width: 62.0,
                main: true,
                pointed,
                reduce_motion: true,
                light: ButtonLight::REST,
            },
            &colors,
            &CharMeasure,
        )
        .into_iter()
        .filter_map(|op| match op {
            DrawOp::Text { text, .. } => Some(text),
            _ => None,
        })
        .collect()
    }

    #[test]
    fn the_key_shows_only_while_the_pointer_is_on_the_button() {
        assert_eq!(texts(false), ["Stop"]);
        assert_eq!(texts(true), ["Stop", "Esc"]);
    }
}
