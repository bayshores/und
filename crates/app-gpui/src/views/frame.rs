//! The frame every tab shares: the picture at the left and the panel at
//! the right, each in its own rounded area, with the same gap and the
//! same corners on every tab.

use gpui::{
    div, px, rgb, rgba, AnyElement, Div, FontWeight, InteractiveElement, IntoElement,
    ParentElement, SharedString, Stateful, StatefulInteractiveElement, Styled,
};

use crate::assets::FONT_UI_FAMILY;
use crate::theme::ThemeTokens;

/// From the edge of the window to a framed area.
pub const FRAME_MARGIN: f32 = 8.0;
/// Between the picture and the panel.
pub const FRAME_GAP: f32 = 6.0;
pub const FRAME_RADIUS: f32 = 12.0;
/// How wide the panel at the right is.
pub const PANEL_WIDTH: f32 = 440.0;

/// The area under the title bar: the picture, and the panel when the tab
/// has one to show.
///
/// A child must not paint a background of its own over the corners: the
/// frame gives the background, and GPUI clips to a box, not to a curve.
pub fn workspace(
    theme: &ThemeTokens,
    picture: impl IntoElement,
    panel: Option<AnyElement>,
) -> AnyElement {
    div()
        .flex_1()
        .w_full()
        .min_h_0()
        .px(px(FRAME_MARGIN))
        .pb(px(FRAME_MARGIN))
        .flex()
        .gap(px(FRAME_GAP))
        .child(
            framed(theme, theme.canvas_bg)
                .flex_1()
                .min_w_0()
                .flex()
                .child(picture),
        )
        .children(panel.map(|panel| {
            framed(theme, theme.surface_sheet)
                .w(px(PANEL_WIDTH))
                .flex_shrink_0()
                .child(panel)
        }))
        .into_any_element()
}

fn framed(theme: &ThemeTokens, background: u32) -> Div {
    div()
        .h_full()
        .overflow_hidden()
        .rounded(px(FRAME_RADIUS))
        .bg(rgb(background))
        .border_1()
        .border_color(rgba(theme.border_subtle))
}

/// The row of actions at the bottom of a panel: the main one first.
pub fn actions_row() -> Div {
    div().flex().flex_wrap().items_center().gap(px(6.0))
}

/// The one main action of a panel.
pub fn main_pill(
    id: &'static str,
    label: impl Into<SharedString>,
    theme: &ThemeTokens,
) -> Stateful<Div> {
    pill(id, label)
        .px(px(14.0))
        .bg(rgb(theme.primary_cta_bg))
        .font_weight(FontWeight::BOLD)
        .text_color(rgb(theme.primary_cta_text))
        .cursor_pointer()
        .active(|s| s.opacity(0.78))
}

/// Every other action of a panel.
pub fn quiet_pill(id: &'static str, label: &'static str, theme: &ThemeTokens) -> Stateful<Div> {
    pill(id, label)
        .px(px(12.0))
        .bg(rgba(theme.control_bg))
        .border_1()
        .border_color(rgba(theme.border_subtle))
        .font_weight(FontWeight::NORMAL)
        .text_color(rgb(theme.text_primary))
        .cursor_pointer()
        .hover(|s| s.bg(rgba(theme.control_hover_bg)))
        .active(|s| s.opacity(0.78))
}

/// An action that cannot be used now, for example "Back" at the first stop.
pub fn idle_pill(id: &'static str, label: &'static str, theme: &ThemeTokens) -> Stateful<Div> {
    pill(id, label)
        .px(px(12.0))
        .bg(rgba(theme.control_bg))
        .border_1()
        .border_color(rgba(theme.border_subtle))
        .font_weight(FontWeight::NORMAL)
        .text_color(rgb(theme.text_muted))
}

fn pill(id: &'static str, label: impl Into<SharedString>) -> Stateful<Div> {
    div()
        .id(id)
        .h(px(34.0))
        .rounded_full()
        .flex()
        .items_center()
        .justify_center()
        .font_family(FONT_UI_FAMILY)
        .text_size(px(12.5))
        .child(label.into())
}
