//! Live Find search modal triggered by `secondary-k` (`Cmd+K` / `Ctrl+K`) or
//! the toolbar `Find a file` field.
//!
//! Filters files live by both filename/path and plain-English role, supports
//! full keyboard navigation (`Up`, `Down`, `Enter`, `Escape`, `Backspace`),
//! and jumps straight to the matched file on the Territory Map with Code Proof.

mod index;

use std::rc::Rc;

use gpui::prelude::FluentBuilder;
use gpui::{
    div, px, rgb, rgba, svg, AnimationExt, AnyElement, ClickEvent, FocusHandle, FontWeight,
    InteractiveElement, IntoElement, KeyDownEvent, MouseButton, ParentElement, SharedString,
    StatefulInteractiveElement, Styled, Window,
};
use und_core::plain::{disambiguate_labels_with_hints, middle_truncate_path};

use crate::anim::{ease_out_anim, POPOVER_TRANSITION_MS};
use crate::assets::{icon_path_for_file, FONT_MONO_FAMILY, FONT_UI_FAMILY};
use crate::canvas::territory::icon_tint;
use crate::theme::{ThemeMode, ThemeTokens};
use crate::views::glass::{
    glass_modal_backdrop, glass_panel, glass_pill, GlassPillStyle, GlassSurfaceTone,
    PILL_HEIGHT_SWITCH, POPOVER_RADIUS,
};

#[cfg(test)]
#[allow(unused_imports)]
pub use index::search_project_files;
#[allow(unused_imports)]
pub use index::{FindMatch, FindResults, FIND_LIMIT};

pub type ModalAction = Rc<dyn Fn(&mut Window, &mut gpui::App)>;
pub type FilePickAction = Rc<dyn Fn(String, &mut Window, &mut gpui::App)>;
pub type KeyDownAction = Rc<dyn Fn(&KeyDownEvent, &mut Window, &mut gpui::App)>;

/// Callbacks wired from `ShellWindow` into the Find modal.
pub struct SearchModalActions {
    pub on_close: ModalAction,
    pub on_select_file: FilePickAction,
    pub on_key_down: KeyDownAction,
}

/// Props required to render the Find overlay modal.
pub struct SearchModalProps<'a> {
    pub query: &'a str,
    pub matches: &'a [FindMatch],
    pub selected_idx: usize,
    pub caret_visible: bool,
    pub open_gen: u64,
    pub closing: bool,
    pub close_gen: u64,
    pub focus_handle: &'a FocusHandle,
    pub theme: &'a ThemeTokens,
}

/// Renders the centered `Find a file` overlay.
pub fn render_search_modal(props: SearchModalProps<'_>, actions: SearchModalActions) -> AnyElement {
    let theme = props.theme;
    let backdrop = match theme.mode {
        ThemeMode::Dark => rgba(0x0000_0099).into(),
        ThemeMode::Light => rgba(0x1417_1F40).into(),
    };

    let on_close_backdrop = Rc::clone(&actions.on_close);
    let on_close_btn = Rc::clone(&actions.on_close);
    let on_key = Rc::clone(&actions.on_key_down);

    let rows = render_result_rows(&props, &actions);
    let query_display = render_query_display(props.query, props.caret_visible, theme);

    let open_gen = props.open_gen;
    let closing = props.closing;
    let close_gen = props.close_gen;
    let card_anim_id = if closing {
        SharedString::from(format!("search-modal-card-close-{close_gen}"))
    } else {
        SharedString::from(format!("search-modal-card-open-{open_gen}"))
    };
    let backdrop_anim_id = if closing {
        SharedString::from(format!("search-modal-backdrop-close-{close_gen}"))
    } else {
        SharedString::from(format!("search-modal-backdrop-open-{open_gen}"))
    };

    glass_modal_backdrop(
        "search-modal-backdrop",
        backdrop,
        closing,
        move |window, cx| on_close_backdrop(window, cx),
    )
    .items_start()
    .pt(px(44.0))
    .child(
        glass_panel(
            theme,
            theme.popover_bg,
            POPOVER_RADIUS,
            GlassSurfaceTone::Popover,
        )
        .id("search-modal-card")
        .track_focus(props.focus_handle)
        .w(px(600.0))
        .max_h(px(480.0))
        .flex()
        .flex_col()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_scroll_wheel(|_, _, cx| cx.stop_propagation())
        .on_key_down(move |event, window, cx| {
            cx.stop_propagation();
            on_key(event, window, cx);
        })
        .child(
            div()
                .w_full()
                .h(px(56.0))
                .px(px(20.0))
                .border_b_1()
                .border_color(rgba(theme.border_subtle))
                .flex()
                .items_center()
                .gap(px(12.0))
                .child(div().min_w_0().flex_1().child(query_display))
                .child(
                    glass_pill(
                        "search-modal-close-btn",
                        "Close",
                        GlassPillStyle::Quiet,
                        PILL_HEIGHT_SWITCH,
                        theme.popover_bg,
                        theme,
                    )
                    .on_click(move |_: &ClickEvent, window, cx| {
                        on_close_btn(window, cx);
                    }),
                ),
        )
        .child(
            div()
                .id("search-modal-results-scroll")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .p(px(8.0))
                .flex()
                .flex_col()
                .gap(px(1.0))
                .children(rows),
        )
        .with_animation(
            card_anim_id,
            ease_out_anim(if closing { 140 } else { POPOVER_TRANSITION_MS }),
            move |el, t| {
                let p = if closing { 1.0 - t } else { t };
                el.opacity(p).mt(px((1.0 - p) * -12.0))
            },
        ),
    )
    .with_animation(
        backdrop_anim_id,
        ease_out_anim(if closing { 140 } else { POPOVER_TRANSITION_MS }),
        move |el, t| {
            let p = if closing { 1.0 - t } else { t };
            el.opacity(p)
        },
    )
    .into_any_element()
}

fn render_result_rows(
    props: &SearchModalProps<'_>,
    actions: &SearchModalActions,
) -> Vec<AnyElement> {
    let theme = props.theme;
    if props.matches.is_empty() {
        let message = if props.query.is_empty() {
            "there are no files here to find".to_string()
        } else {
            format!("nothing matches \u{201c}{}\u{201d}", props.query)
        };
        return vec![div()
            .h(px(96.0))
            .flex()
            .items_center()
            .justify_center()
            .font_family(FONT_UI_FAMILY)
            .text_size(px(13.5))
            .text_color(rgb(theme.text_muted))
            .child(message)
            .into_any_element()];
    }

    let role_entries: Vec<(&str, &str, Option<&str>)> = props
        .matches
        .iter()
        .map(|item| (item.plain_role.as_str(), item.relative_path.as_str(), None))
        .collect();
    let display_roles = disambiguate_labels_with_hints(&role_entries);

    props
        .matches
        .iter()
        .enumerate()
        .map(|(idx, item)| {
            let selected = idx == props.selected_idx;
            let file_id = item.file_id.clone();
            let on_select = Rc::clone(&actions.on_select_file);
            let icon = icon_path_for_file(&item.relative_path);
            let display_role = display_roles
                .get(idx)
                .cloned()
                .unwrap_or_else(|| item.plain_role.clone());
            let display_path = middle_truncate_path(&item.relative_path, 44);
            // Why this file matched when its name did not, or else the
            // part of the project it is in.
            let aside = item
                .subtitle
                .clone()
                .unwrap_or_else(|| item.part_name.clone());

            div()
                .id(SharedString::from(format!("search-result-{idx}")))
                .debug_selector(move || format!("search-result-{idx}"))
                .w_full()
                .h(px(40.0))
                .rounded(px(9.0))
                .px(px(12.0))
                .cursor_pointer()
                .when(selected, |el| el.bg(rgba(theme.control_hover_bg)))
                .when(!selected, |el| el.hover(|s| s.bg(rgba(theme.control_bg))))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(move |_: &ClickEvent, window, cx| {
                    on_select(file_id.clone(), window, cx);
                })
                .flex()
                .items_center()
                .gap(px(10.0))
                .child(
                    div()
                        .w(px(16.0))
                        .flex_shrink_0()
                        .flex()
                        .justify_center()
                        .children(icon.map(|p| {
                            svg()
                                .path(p)
                                .w(px(15.0))
                                .h(px(15.0))
                                .text_color(rgb(icon_tint(p, theme)))
                        })),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .max_w(px(240.0))
                        .truncate()
                        .font_family(FONT_UI_FAMILY)
                        .text_size(px(13.5))
                        .font_weight(FontWeight::NORMAL)
                        .text_color(rgb(theme.text_primary))
                        .child(display_role),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .font_family(FONT_MONO_FAMILY)
                        .text_size(px(11.5))
                        .text_color(rgb(theme.text_muted))
                        .child(display_path),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .max_w(px(150.0))
                        .truncate()
                        .font_family(FONT_UI_FAMILY)
                        .text_size(px(12.0))
                        .text_color(rgb(theme.text_muted))
                        .child(aside),
                )
                .into_any_element()
        })
        .collect()
}

fn render_query_display(query: &str, caret_visible: bool, theme: &ThemeTokens) -> gpui::Div {
    let caret = div()
        .w(px(2.0))
        .h(px(20.0))
        .ml(px(1.0))
        .rounded(px(1.0))
        .bg(rgb(theme.accent_primary))
        .opacity(if caret_visible { 1.0 } else { 0.0 });
    if query.is_empty() {
        div()
            .flex()
            .items_center()
            .min_w_0()
            .font_family(FONT_UI_FAMILY)
            .text_size(px(17.0))
            .child(caret)
            .child(
                div()
                    .ml(px(2.0))
                    .text_color(rgb(theme.text_muted))
                    .child("find a file by its name or what it does"),
            )
    } else {
        div()
            .flex()
            .items_center()
            .min_w_0()
            .font_family(FONT_UI_FAMILY)
            .text_size(px(17.0))
            .child(
                div()
                    .truncate()
                    .font_weight(FontWeight::NORMAL)
                    .text_color(rgb(theme.text_primary))
                    .child(query.to_string()),
            )
            .child(caret)
    }
}
