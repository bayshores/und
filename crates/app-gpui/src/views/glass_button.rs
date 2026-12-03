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
use crate::canvas::parts_frame::{color, Measure, Thing};
use crate::canvas::parts_paint::{paint_ops, WindowMeasure};
use crate::platform;
use crate::theme::ThemeTokens;

/// Room above and below the glass for its soft shadow.
const SHADOW_ROOM: f32 = 6.0;

/// A glass button with `words` on it (sentence case, a few words), as wide
/// as its words. `main` gives it the lighter tint of the main action.
pub fn glass_button(
    id: &'static str,
    words: &'static str,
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
            let look = ButtonLook {
                label: "",
                words,
                words_width,
                mark: None,
                width,
                main,
                can: true,
                beat: ButtonBeat::default(),
                reduce_motion,
                colors: &colors,
                what: Thing::TopLine,
                words_what: Thing::TopLine,
                hint_what: Thing::TopLine,
                lens_what: Thing::TopLine,
                light: ButtonLight::REST,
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
        .on_click(on_click)
        .child(glass)
}
