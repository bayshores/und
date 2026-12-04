//! `themes` section of the Settings overlay:
//! Light | Dark | System 3-up segmented switch, compact 3-column theme swatch
//! grid + Import theme tile, and Motion (`Full` / `Less`).

use gpui::prelude::FluentBuilder;
use gpui::{
    div, px, rgb, rgba, AnyElement, ClickEvent, Context, FontWeight, InteractiveElement,
    IntoElement, ParentElement, SharedString, StatefulInteractiveElement, Styled, Window,
};

use crate::assets::{FONT_MONO_FAMILY, FONT_UI_FAMILY};
use crate::theme::{ThemeId, ThemeMode, ThemeStore, ThemeTokens};
use crate::views::glass::{
    glass_surface_layer, AnimatedSwitchOption, GlassSurfaceTone, SETTING_ROW_PX,
};

use super::{Pick, SettingsPopover, SWATCHES_PER_ROW};

pub(super) fn render_themes_section(
    popover: &mut SettingsPopover,
    theme: &ThemeTokens,
    window: &Window,
    cx: &mut Context<SettingsPopover>,
) -> AnyElement {
    let store = cx.global::<ThemeStore>();
    let follows_system = store.settings.mode_override.is_none();
    let imported_themes = store.settings.imported_themes.clone();

    let light_swatches: Vec<ThemeTokens> = ThemeId::builtin_light()
        .iter()
        .filter_map(ThemeTokens::builtin)
        .collect();
    let dark_swatches: Vec<ThemeTokens> = ThemeId::builtin_dark()
        .iter()
        .filter_map(ThemeTokens::builtin)
        .collect();

    let mut tiles: Vec<AnyElement> = light_swatches
        .iter()
        .chain(dark_swatches.iter())
        .chain(imported_themes.iter())
        .map(|swatch| render_swatch(popover, swatch, swatch.id == theme.id, theme, cx))
        .collect();
    tiles.push(render_import_tile(popover, theme, cx));

    let mut rows: Vec<AnyElement> = Vec::new();
    let mut iter = tiles.into_iter().peekable();
    while iter.peek().is_some() {
        let row: Vec<AnyElement> = iter.by_ref().take(SWATCHES_PER_ROW).collect();
        rows.push(
            div()
                .flex()
                .items_start()
                .gap(px(14.0))
                .children(row)
                .into_any_element(),
        );
    }

    div()
        .flex()
        .flex_col()
        .child(
            div()
                .flex_shrink_0()
                .px(px(SETTING_ROW_PX))
                .pt(px(14.0))
                .pb(px(12.0))
                .flex()
                .items_center()
                .justify_between()
                .gap(px(8.0))
                .child(
                    div()
                        .font_family(FONT_UI_FAMILY)
                        .text_size(px(14.5))
                        .font_weight(FontWeight::BOLD)
                        .text_color(rgb(theme.text_primary))
                        .child("appearance"),
                )
                .child(render_mode_switch(
                    popover,
                    theme,
                    follows_system,
                    window,
                    cx,
                )),
        )
        .child(
            div()
                .flex_shrink_0()
                .px(px(SETTING_ROW_PX))
                .pb(px(14.0))
                .flex()
                .flex_col()
                .gap(px(10.0))
                .children(rows),
        )
        .children(popover.status_message.as_ref().map(|(is_err, msg)| {
            div()
                .flex_shrink_0()
                .px(px(SETTING_ROW_PX))
                .pb(px(10.0))
                .font_family(FONT_UI_FAMILY)
                .text_size(px(12.0))
                .text_color(if *is_err {
                    rgb(theme.accent_danger)
                } else {
                    rgb(theme.accent_success)
                })
                .child(msg.clone())
        }))
        .child(render_motion_switch(popover, theme, window, cx))
        .into_any_element()
}

fn render_mode_switch(
    popover: &mut SettingsPopover,
    theme: &ThemeTokens,
    follows_system: bool,
    window: &Window,
    cx: &mut Context<SettingsPopover>,
) -> AnyElement {
    let choices: [(&'static str, Option<ThemeMode>); 3] = [
        ("Light", Some(ThemeMode::Light)),
        ("Dark", Some(ThemeMode::Dark)),
        ("System", None),
    ];
    let selected = choices.iter().position(|(_, mode)| match mode {
        None => follows_system,
        Some(mode) => !follows_system && theme.mode == *mode,
    });
    let options = choices
        .into_iter()
        .map(|(label, mode)| AnimatedSwitchOption {
            id: SharedString::from(format!("theme-mode-{label}")),
            label: SharedString::from(label),
            locked: false,
            debug_selector: None,
            focus_ring: popover.ring(&Pick::Mode(mode), theme),
            on_click: Some(Box::new(cx.listener(
                move |this, _: &ClickEvent, window, cx| {
                    this.pick(Pick::Mode(mode), window, cx);
                },
            ))),
        })
        .collect();
    popover
        .animated_switch(
            "settings-switch-track-mode",
            options,
            selected,
            10.0,
            theme,
            window,
        )
        .into_any_element()
}

fn render_swatch(
    popover: &SettingsPopover,
    swatch: &ThemeTokens,
    is_active: bool,
    active_theme: &ThemeTokens,
    cx: &mut Context<SettingsPopover>,
) -> AnyElement {
    let swatch_id = swatch.id.clone();
    let swatch_mode = swatch.mode;
    let card_element_id = SharedString::from(format!("theme-swatch-{}", swatch.name));
    let keyed = popover.cursor == Some(Pick::Theme(swatch.id.clone(), swatch.mode));
    let ring_color = if is_active || keyed {
        active_theme.active_ring_color()
    } else {
        rgba(0x0000_0000)
    };
    let label_color = if is_active {
        rgb(active_theme.text_primary)
    } else {
        rgb(active_theme.text_muted)
    };
    let label_weight = if is_active {
        FontWeight::BOLD
    } else {
        FontWeight::NORMAL
    };

    let dots = swatch
        .palette_dots
        .iter()
        .enumerate()
        .map(|(idx, &hex)| {
            let mut dot = div().w(px(13.0)).h(px(13.0)).rounded_full().bg(rgb(hex));
            if idx > 0 {
                dot = dot.ml(px(-3.0));
            }
            dot
        })
        .collect::<Vec<_>>();

    div()
        .id(card_element_id)
        .flex()
        .flex_col()
        .items_center()
        .gap(px(5.0))
        .cursor_pointer()
        .group(SharedString::from(format!("swatch-{}", swatch.name)))
        .active(|s| s.opacity(0.78))
        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
            this.pick(Pick::Theme(swatch_id.clone(), swatch_mode), window, cx);
        }))
        .child(
            div()
                .w(px(126.0))
                .h(px(76.0))
                .rounded(px(13.0))
                .border_2()
                .border_color(ring_color)
                .when(!is_active, |el| {
                    el.group_hover(format!("swatch-{}", swatch.name), |s| {
                        s.border_color(rgba(active_theme.border_strong))
                    })
                })
                .p(px(2.0))
                .flex()
                .items_center()
                .justify_center()
                .child(
                    div()
                        .relative()
                        .overflow_hidden()
                        .w(px(118.0))
                        .h(px(68.0))
                        .rounded(px(10.0))
                        .bg(rgb(swatch.swatch_bg))
                        .px(px(8.0))
                        .py(px(8.0))
                        .flex()
                        .flex_col()
                        .justify_between()
                        .child(glass_surface_layer(
                            10.0,
                            swatch.mode,
                            GlassSurfaceTone::Card,
                        ))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .child(
                                    div()
                                        .font_family(FONT_UI_FAMILY)
                                        .text_size(px(15.5))
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(rgb(swatch.swatch_fg))
                                        .child("Aa"),
                                )
                                .child(
                                    div()
                                        .w(px(30.0))
                                        .h(px(20.0))
                                        .rounded(px(5.0))
                                        .bg(rgb(swatch.swatch_chip_bg))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .font_family(FONT_MONO_FAMILY)
                                        .text_size(px(10.0))
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(rgb(swatch.swatch_fg))
                                        .child("~/"),
                                )
                                .child(
                                    div()
                                        .w(px(16.0))
                                        .h(px(20.0))
                                        .rounded(px(4.5))
                                        .bg(rgb(swatch.swatch_bar_bg))
                                        .pb(px(3.5))
                                        .flex()
                                        .items_end()
                                        .justify_center()
                                        .child(
                                            div()
                                                .w(px(7.0))
                                                .h(px(2.0))
                                                .rounded(px(1.0))
                                                .bg(rgba(0xFFFF_FFBB)),
                                        ),
                                ),
                        )
                        .child(div().flex().items_center().children(dots)),
                ),
        )
        .child(
            div()
                .font_family(FONT_UI_FAMILY)
                .text_size(px(11.0))
                .font_weight(label_weight)
                .text_color(label_color)
                .child(swatch.name.clone()),
        )
        .into_any_element()
}

fn render_import_tile(
    popover: &SettingsPopover,
    theme: &ThemeTokens,
    cx: &mut Context<SettingsPopover>,
) -> AnyElement {
    div()
        .id("import-theme-btn")
        .flex()
        .flex_col()
        .items_center()
        .gap(px(5.0))
        .cursor_pointer()
        .group("import-tile")
        .rounded(px(13.0))
        .shadow(popover.ring(&Pick::Import, theme))
        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
            this.pick(Pick::Import, window, cx);
        }))
        .child(
            div().w(px(126.0)).h(px(76.0)).p(px(4.0)).child(
                div()
                    .relative()
                    .overflow_hidden()
                    .size_full()
                    .rounded(px(10.0))
                    .bg(rgba(theme.control_bg))
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap(px(2.0))
                    .group_hover("import-tile", |s| s.bg(rgba(theme.control_hover_bg)))
                    .child(glass_surface_layer(
                        10.0,
                        theme.mode,
                        GlassSurfaceTone::Card,
                    ))
                    .child(
                        div()
                            .font_family(FONT_UI_FAMILY)
                            .text_size(px(20.0))
                            .line_height(px(22.0))
                            .text_color(rgb(theme.text_secondary))
                            .child("+"),
                    )
                    .child(
                        div()
                            .font_family(FONT_UI_FAMILY)
                            .text_size(px(10.0))
                            .text_color(rgb(theme.text_muted))
                            .child("Ghostty, Zed, iTerm"),
                    ),
            ),
        )
        .child(
            div()
                .font_family(FONT_UI_FAMILY)
                .text_size(px(11.0))
                .font_weight(FontWeight::NORMAL)
                .text_color(rgb(theme.text_muted))
                .group_hover("import-tile", |s| s.text_color(rgb(theme.text_primary)))
                .child("Import theme"),
        )
        .into_any_element()
}

fn render_motion_switch(
    popover: &mut SettingsPopover,
    theme: &ThemeTokens,
    window: &Window,
    cx: &mut Context<SettingsPopover>,
) -> AnyElement {
    let by_system = crate::platform::system_reduce_motion();
    let less = by_system || cx.global::<ThemeStore>().settings.less_motion;
    let choices = [("Full", false), ("Less", true)];
    let selected = choices
        .iter()
        .position(|(_, wants_less)| less == *wants_less);
    let options = choices
        .into_iter()
        .map(|(label, wants_less)| {
            let locked = by_system && !wants_less;
            AnimatedSwitchOption {
                id: SharedString::from(format!("motion-{label}")),
                label: SharedString::from(label),
                locked,
                debug_selector: None,
                focus_ring: popover.ring(&Pick::Motion(wants_less), theme),
                on_click: (!locked).then(|| {
                    Box::new(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        this.pick(Pick::Motion(wants_less), window, cx);
                    })) as Box<dyn Fn(&ClickEvent, &mut Window, &mut gpui::App)>
                }),
            }
        })
        .collect();

    let label = if by_system {
        "less motion, set by your computer".to_string()
    } else {
        "motion".to_string()
    };

    popover
        .animated_switch_row(
            "settings-row-motion",
            "settings-switch-track-motion",
            label,
            options,
            selected,
            theme,
            window,
        )
        .into_any_element()
}
