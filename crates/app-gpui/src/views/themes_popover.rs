//! Rex-style Themes popover matching the approved Pen.dev Light/Dark theme
//! gallery: Light Mode and Dark Mode recessed Built-in trays, 8 overlapping
//! palette circles per swatch, offset cobalt active ring, Ghostty / Zed / iTerm
//! file importer, and external editor preference selector.

use gpui::prelude::FluentBuilder;
use gpui::{
    div, hsla, point, px, rgb, rgba, AnyElement, BorrowAppContext, BoxShadow, ClickEvent, Context,
    FontWeight, InteractiveElement, IntoElement, ParentElement, PathPromptOptions, Render,
    SharedString, StatefulInteractiveElement, Styled, Window,
};

use crate::assets::{FONT_MONO_FAMILY, FONT_UI_FAMILY};
use crate::theme::{EditorPreference, ThemeId, ThemeMode, ThemeStore, ThemeTokens};
use crate::theme_import;

/// Floating popover allowing live built-in theme switching, theme file import,
/// and external editor preference selection.
pub struct ThemesPopover {
    status_message: Option<(bool, String)>,
}

impl ThemesPopover {
    pub fn new() -> Self {
        Self {
            status_message: None,
        }
    }

    fn select_theme(&mut self, id: ThemeId, mode: ThemeMode, cx: &mut Context<Self>) {
        self.status_message = None;
        cx.update_global::<ThemeStore, _>(|store, _| {
            store.select_theme(id, mode);
        });
        cx.refresh_windows();
        cx.notify();
    }

    fn follow_system(&mut self, cx: &mut Context<Self>) {
        self.status_message = None;
        cx.update_global::<ThemeStore, _>(|store, _| {
            store.follow_system_appearance();
        });
        cx.refresh_windows();
        cx.notify();
    }

    fn select_editor(&mut self, pref: EditorPreference, cx: &mut Context<Self>) {
        cx.update_global::<ThemeStore, _>(|store, _| {
            store.set_editor(pref);
        });
        cx.refresh_windows();
        cx.notify();
    }

    fn prompt_import_theme(&mut self, cx: &mut Context<Self>) {
        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Choose a Ghostty, Zed JSON, or iTerm theme file".into()),
        });

        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = receiver.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            let result = theme_import::import_theme_file(&path);
            let _ = this.update(cx, |view, cx| {
                match result {
                    Ok(theme) => {
                        let imported_name = theme.name.clone();
                        cx.update_global::<ThemeStore, _>(|store, _| {
                            store.import_theme(theme);
                        });
                        view.status_message = Some((false, format!("Applied {imported_name}")));
                        cx.refresh_windows();
                    }
                    Err(err) => {
                        view.status_message =
                            Some((true, format!("Could not import theme: {err}")));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn render_swatch(
        &self,
        swatch: &ThemeTokens,
        is_active: bool,
        active_theme: &ThemeTokens,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let swatch_id = swatch.id.clone();
        let swatch_mode = swatch.mode;
        let card_element_id = SharedString::from(format!("theme-swatch-{}", swatch.name));
        let ring_color = if is_active {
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
            FontWeight::MEDIUM
        };

        let dots = swatch
            .palette_dots
            .iter()
            .enumerate()
            .map(|(idx, &hex)| {
                let mut dot = div().w(px(15.0)).h(px(15.0)).rounded_full().bg(rgb(hex));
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
            .gap(px(6.0))
            .cursor_pointer()
            .hover(|s| s.opacity(0.92))
            .active(|s| s.opacity(0.78))
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                this.select_theme(swatch_id.clone(), swatch_mode, cx);
            }))
            .child(
                // Offset cobalt active ring (2px border + 2px outer gap around the 118x76 card).
                div()
                    .w(px(126.0))
                    .h(px(84.0))
                    .rounded(px(15.0))
                    .border_2()
                    .border_color(ring_color)
                    .p(px(2.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        div()
                            .w(px(118.0))
                            .h(px(76.0))
                            .rounded(px(11.0))
                            .bg(rgb(swatch.swatch_bg))
                            .border_1()
                            .border_color(rgba(active_theme.border_subtle))
                            .px(px(9.0))
                            .py(px(10.0))
                            .flex()
                            .flex_col()
                            .justify_between()
                            .child(
                                // Top row: Aa sample, ~/ path chip, and accent bar preview.
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .child(
                                        div()
                                            .font_family(FONT_UI_FAMILY)
                                            .text_size(px(17.0))
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(rgb(swatch.swatch_fg))
                                            .child("Aa"),
                                    )
                                    .child(
                                        div()
                                            .w(px(32.0))
                                            .h(px(22.0))
                                            .rounded(px(6.0))
                                            .bg(rgb(swatch.swatch_chip_bg))
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .font_family(FONT_MONO_FAMILY)
                                            .text_size(px(10.5))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(rgb(swatch.swatch_fg))
                                            .child("~/"),
                                    )
                                    .child(
                                        div()
                                            .w(px(18.0))
                                            .h(px(22.0))
                                            .rounded(px(5.0))
                                            .bg(rgb(swatch.swatch_bar_bg))
                                            .pb(px(4.0))
                                            .flex()
                                            .items_end()
                                            .justify_center()
                                            .child(
                                                div()
                                                    .w(px(8.0))
                                                    .h(px(2.0))
                                                    .rounded(px(1.0))
                                                    .bg(rgba(0xFFFF_FFBB)),
                                            ),
                                    ),
                            )
                            .child(
                                // Bottom row: 8 overlapping circular palette dots.
                                div().flex().items_center().children(dots),
                            ),
                    ),
            )
            .child(
                div()
                    .font_family(FONT_UI_FAMILY)
                    .text_size(px(11.5))
                    .font_weight(label_weight)
                    .text_color(label_color)
                    .child(swatch.name.clone()),
            )
            .into_any_element()
    }

    fn render_mode_section(
        &self,
        title: &'static str,
        mode: ThemeMode,
        swatches: &[ThemeTokens],
        active_theme: &ThemeTokens,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let is_active_mode = active_theme.mode == mode;
        let cards = swatches
            .iter()
            .map(|swatch| {
                self.render_swatch(swatch, swatch.id == active_theme.id, active_theme, cx)
            })
            .collect::<Vec<_>>();

        div()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .child(
                div()
                    .flex()
                    .items_baseline()
                    .gap(px(10.0))
                    .child(
                        div()
                            .font_family(FONT_UI_FAMILY)
                            .text_size(px(13.0))
                            .font_weight(FontWeight::BOLD)
                            .text_color(rgb(active_theme.text_primary))
                            .child(title),
                    )
                    .when(is_active_mode, |row| {
                        row.child(
                            div()
                                .font_family(FONT_UI_FAMILY)
                                .text_size(px(12.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(active_theme.text_muted))
                                .child("Active"),
                        )
                    }),
            )
            .child(
                div()
                    .rounded(px(14.0))
                    .bg(rgb(active_theme.surface_tray))
                    .border_1()
                    .border_color(rgba(active_theme.border_subtle))
                    .px(px(12.0))
                    .py(px(12.0))
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
                    .child(
                        div()
                            .px(px(2.0))
                            .font_family(FONT_UI_FAMILY)
                            .text_size(px(11.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(active_theme.text_muted))
                            .child("Built-in"),
                    )
                    .child(
                        div()
                            .flex()
                            .items_start()
                            .justify_between()
                            .gap(px(4.0))
                            .children(cards),
                    ),
            )
            .into_any_element()
    }
}

impl Default for ThemesPopover {
    fn default() -> Self {
        Self::new()
    }
}

impl Render for ThemesPopover {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let store = cx.global::<ThemeStore>();
        let theme = store.active.clone();
        let mode_is_overridden = store.settings.mode_override.is_some();
        let editor_pref = store.settings.editor;
        let imported_themes = store.settings.imported_themes.clone();

        let light_swatches: Vec<ThemeTokens> = ThemeId::builtin_light()
            .iter()
            .filter_map(ThemeTokens::builtin)
            .collect();
        let dark_swatches: Vec<ThemeTokens> = ThemeId::builtin_dark()
            .iter()
            .filter_map(ThemeTokens::builtin)
            .collect();

        let shadow_color = match theme.mode {
            ThemeMode::Light => hsla(0.6, 0.2, 0.08, 0.14),
            ThemeMode::Dark => hsla(0.0, 0.0, 0.0, 0.48),
        };

        let editor_buttons = EditorPreference::ALL
            .into_iter()
            .map(|pref| {
                let selected = pref == editor_pref;
                let id = SharedString::from(format!("editor-pref-{}", pref.label()));
                div()
                    .id(id)
                    .px(px(9.0))
                    .py(px(5.0))
                    .rounded(px(8.0))
                    .cursor_pointer()
                    .font_family(FONT_UI_FAMILY)
                    .text_size(px(12.5))
                    .font_weight(if selected {
                        FontWeight::SEMIBOLD
                    } else {
                        FontWeight::MEDIUM
                    })
                    .text_color(if selected {
                        rgb(theme.text_primary)
                    } else {
                        rgb(theme.text_muted)
                    })
                    .when(selected, |el| {
                        el.bg(rgb(theme.surface_primary))
                            .border_1()
                            .border_color(rgba(theme.border_subtle))
                    })
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.select_editor(pref, cx);
                    }))
                    .child(pref.label())
            })
            .collect::<Vec<_>>();

        let imported_section = if imported_themes.is_empty() {
            None
        } else {
            let cards = imported_themes
                .iter()
                .take(3)
                .map(|swatch| self.render_swatch(swatch, swatch.id == theme.id, &theme, cx))
                .collect::<Vec<_>>();
            Some(
                div()
                    .rounded(px(14.0))
                    .bg(rgb(theme.surface_tray))
                    .border_1()
                    .border_color(rgba(theme.border_subtle))
                    .px(px(12.0))
                    .py(px(12.0))
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
                    .child(
                        div()
                            .px(px(2.0))
                            .font_family(FONT_UI_FAMILY)
                            .text_size(px(11.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(theme.text_muted))
                            .child("Imported"),
                    )
                    .child(div().flex().items_start().gap(px(6.0)).children(cards)),
            )
        };

        div()
            .id("themes-popover-card")
            .w(px(446.0))
            .rounded(px(18.0))
            .bg(rgb(theme.popover_bg))
            .border_1()
            .border_color(rgba(theme.border_subtle))
            .shadow(vec![BoxShadow {
                color: shadow_color,
                offset: point(px(0.0), px(14.0)),
                blur_radius: px(32.0),
                spread_radius: px(0.0),
            }])
            .p(px(18.0))
            .flex()
            .flex_col()
            .gap(px(12.0))
            // Consume clicks inside the popover so backdrop clicks do not dismiss it.
            .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| {
                cx.stop_propagation();
            })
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
                            .text_color(rgb(theme.text_primary))
                            .child("Themes"),
                    )
                    .when(mode_is_overridden, |row| {
                        row.child(
                            div()
                                .id("follow-system-theme-btn")
                                .px(px(10.0))
                                .py(px(4.0))
                                .rounded_full()
                                .border_1()
                                .border_color(rgba(theme.border_subtle))
                                .cursor_pointer()
                                .font_family(FONT_UI_FAMILY)
                                .text_size(px(12.5))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(rgb(theme.text_secondary))
                                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                    this.follow_system(cx);
                                }))
                                .child("Match system"),
                        )
                    }),
            )
            .child(self.render_mode_section(
                "Light Mode",
                ThemeMode::Light,
                &light_swatches,
                &theme,
                cx,
            ))
            .child(self.render_mode_section(
                "Dark Mode",
                ThemeMode::Dark,
                &dark_swatches,
                &theme,
                cx,
            ))
            .children(imported_section)
            .child(
                // Import Theme card matching EFPzU.png.
                div()
                    .rounded(px(14.0))
                    .bg(rgb(theme.surface_tray))
                    .border_1()
                    .border_color(rgba(theme.border_subtle))
                    .px(px(14.0))
                    .py(px(12.0))
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(12.0))
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(2.0))
                                    .child(
                                        div()
                                            .font_family(FONT_UI_FAMILY)
                                            .text_size(px(12.5))
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(rgb(theme.text_primary))
                                            .child("Import Theme"),
                                    )
                                    .child(
                                        div()
                                            .font_family(FONT_UI_FAMILY)
                                            .text_size(px(11.5))
                                            .text_color(rgb(theme.text_muted))
                                            .child("Ghostty, Zed, or iTerm theme file"),
                                    ),
                            )
                            .child(
                                div()
                                    .id("import-theme-btn")
                                    .w(px(74.0))
                                    .h(px(32.0))
                                    .rounded(px(9.0))
                                    .bg(rgb(theme.surface_primary))
                                    .border_1()
                                    .border_color(rgba(theme.border_strong))
                                    .cursor_pointer()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .font_family(FONT_UI_FAMILY)
                                    .text_size(px(12.5))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(theme.text_primary))
                                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                        this.prompt_import_theme(cx);
                                    }))
                                    .child("Import"),
                            ),
                    )
                    .children(self.status_message.as_ref().map(|(is_err, msg)| {
                        div()
                            .font_family(FONT_UI_FAMILY)
                            .text_size(px(11.5))
                            .text_color(if *is_err {
                                rgb(theme.accent_danger)
                            } else {
                                rgb(theme.accent_success)
                            })
                            .child(msg.clone())
                    })),
            )
            .child(
                // Subtle external editor preference row.
                div()
                    .rounded(px(14.0))
                    .bg(rgb(theme.surface_tray))
                    .border_1()
                    .border_color(rgba(theme.border_subtle))
                    .px(px(14.0))
                    .py(px(10.0))
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
                    .child(
                        div()
                            .font_family(FONT_UI_FAMILY)
                            .text_size(px(11.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(theme.text_muted))
                            .child("Open code files in"),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(4.0))
                            .children(editor_buttons),
                    ),
            )
    }
}
