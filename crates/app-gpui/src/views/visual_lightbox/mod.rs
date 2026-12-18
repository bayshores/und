//! Liquid Glass Visual Inspector Lightbox for inspecting any 3D visual anchor
//! (website screenshots, notebook plots, native DataFrame tables, and diagrams).
//!
//! Opens when a person clicks a 3D visual card on Map, Story, Walkthroughs, or
//! Quiz. Left/main pane shows the full-resolution image or a scrollable native
//! DataFrame table with sticky column headers; right companion pane stays
//! compact and content-sized with plain lowercase caption, provenance,
//! syntax-highlighted generating code or notebook cell, and clickable Liquid
//! Glass actions (`Prev`, `Next`, `Jump to code`, `Remove`, `Close`).

mod snippet;
mod table;
#[cfg(test)]
mod tests;

use std::path::Path;
use std::rc::Rc;

use gpui::{
    canvas, div, fill, hsla, point, px, rgb, size, AnimationExt, AnyElement, Bounds, ClickEvent,
    Corners, ElementId, FontWeight, InteractiveElement, IntoElement, MouseButton, ParentElement,
    StatefulInteractiveElement, Styled, Window,
};
use und_core::screens::ArtifactKind;

use crate::anim::{ease_out_anim, POPOVER_TRANSITION_MS};
use crate::assets::{FONT_MONO_FAMILY, FONT_UI_FAMILY};
use crate::canvas::screens::{LoadedScreen, ScreenImage};
use crate::theme::{ThemeMode, ThemeTokens};
use crate::views::glass::{
    glass_code_well, glass_modal_backdrop, glass_panel, glass_pill, GlassPillStyle,
    GlassSurfaceTone, CODE_WELL_RADIUS, PILL_HEIGHT_ACTION, POPOVER_RADIUS,
};

use snippet::render_code_snippet_well;
pub use snippet::{extract_code_snippet, CodeSnippet};
use table::render_table_pane;

/// Complete immutable snapshot rendered by [`render_visual_lightbox`].
#[derive(Clone, Debug)]
pub struct VisualLightboxState {
    pub screen: LoadedScreen,
    /// 0-based index in the active navigation list (stack siblings first, then
    /// remaining active visuals in the scene).
    pub position: usize,
    /// Total navigable visuals in the current context.
    pub total_count: usize,
    /// True when the user can delete this visual (non-foreign map & user/agent/project source).
    pub can_remove: bool,
    /// Exact generating code or notebook cell snippet, if readable from disk.
    pub snippet: Option<CodeSnippet>,
}

impl VisualLightboxState {
    /// Builds a lightbox state for `screen`, reading and syntax-highlighting
    /// its generating code or notebook cell from `project_root`.
    pub fn build(
        project_root: &Path,
        screen: &LoadedScreen,
        position: usize,
        total_count: usize,
        foreign: bool,
    ) -> Self {
        let snippet = extract_code_snippet(project_root, screen);
        Self {
            screen: screen.clone(),
            position,
            total_count: total_count.max(1),
            can_remove: !foreign && screen.can_remove(),
            snippet,
        }
    }
}

/// Callback type for Lightbox button actions.
pub type LightboxAction = Rc<dyn Fn(&mut Window, &mut gpui::App)>;

/// Clickable actions wired by `ShellWindow::render_visual_lightbox`.
pub struct VisualLightboxActions {
    pub on_prev: LightboxAction,
    pub on_next: LightboxAction,
    pub on_jump_to_code: LightboxAction,
    pub on_remove: Option<LightboxAction>,
    pub on_close: LightboxAction,
}

/// Renders the Liquid Glass Visual Inspector Lightbox overlay.
pub fn render_visual_lightbox(
    state: &VisualLightboxState,
    actions: VisualLightboxActions,
    theme: &ThemeTokens,
) -> AnyElement {
    let scrim = match theme.mode {
        ThemeMode::Dark => hsla(0.0, 0.0, 0.0, 0.62),
        ThemeMode::Light => hsla(0.6, 0.15, 0.08, 0.34),
    };

    let backdrop_close = Rc::clone(&actions.on_close);
    let screen_anim_key = state.screen.id as u64;
    let main_pane = if let Some(table) = state
        .screen
        .table
        .as_ref()
        .filter(|_| state.screen.is_table())
    {
        render_table_pane(table, theme)
    } else if let Some(image) = state.screen.image.as_ref() {
        render_image_pane(image, state.screen.kind, theme)
    } else {
        render_empty_visual_fallback(theme)
    };
    let animated_main_pane = div().flex_shrink_0().child(main_pane).with_animation(
        ElementId::NamedInteger("visual-lightbox-main-step".into(), screen_anim_key),
        ease_out_anim(140),
        |el, t| el.opacity(0.3 + 0.7 * t).mt(px((1.0 - t) * 5.0)),
    );

    let companion_pane = render_companion_pane(state, &actions, theme);

    glass_modal_backdrop(
        "visual-lightbox-backdrop",
        scrim,
        false,
        move |window, cx| backdrop_close(window, cx),
    )
    .debug_selector(|| "visual-lightbox-backdrop".to_string())
    .items_center()
    .p(px(28.0))
    .child(
        glass_panel(
            theme,
            theme.popover_bg,
            POPOVER_RADIUS,
            GlassSurfaceTone::Popover,
        )
        .id("visual-lightbox-panel")
        .debug_selector(|| "visual-lightbox-panel".to_string())
        .max_w(px(1040.0))
        .max_h(px(640.0))
        .p(px(20.0))
        .flex()
        .flex_row()
        .items_start()
        .gap(px(20.0))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_scroll_wheel(|_, _, cx| cx.stop_propagation())
        .child(animated_main_pane)
        .child(companion_pane)
        .with_animation(
            ElementId::Name("visual-lightbox-panel-in".into()),
            ease_out_anim(POPOVER_TRANSITION_MS),
            |el, t| el.opacity(t).mt(px((1.0 - t) * 8.0)),
        ),
    )
    .with_animation(
        ElementId::Name("visual-lightbox-backdrop-in".into()),
        ease_out_anim(POPOVER_TRANSITION_MS),
        |el, t| el.opacity(t),
    )
    .into_any_element()
}

fn render_image_pane(image: &ScreenImage, kind: ArtifactKind, theme: &ThemeTokens) -> AnyElement {
    let (iw, ih) = image.dimensions();
    let aspect = (iw.max(1) as f32) / (ih.max(1) as f32);
    // Size the viewport closely to the image's natural aspect ratio so there is
    // never a huge empty box around a wide or tall visual.
    let (box_w, box_h) = if aspect >= 1.0 {
        let w = (aspect * 380.0).clamp(420.0, 620.0);
        let h = (w / aspect).clamp(240.0, 460.0);
        (w, h)
    } else {
        let h = 460.0_f32;
        let w = (h * aspect).clamp(320.0, 560.0);
        (w, h)
    };
    let render_img = image.render_image();
    let needs_paper_matte =
        image.has_transparency() && matches!(kind, ArtifactKind::Plot | ArtifactKind::Diagram);

    glass_code_well(theme, None)
        .id("visual-lightbox-image")
        .debug_selector(|| "visual-lightbox-image".to_string())
        .flex_shrink_0()
        .w(px(box_w))
        .h(px(box_h))
        .child(
            canvas(
                |_, _, _| (),
                move |bounds, _, window, _| {
                    let pad = 10.0_f32;
                    let avail_w = (f32::from(bounds.size.width) - 2.0 * pad).max(1.0);
                    let avail_h = (f32::from(bounds.size.height) - 2.0 * pad).max(1.0);
                    let scale = (avail_w / iw.max(1) as f32).min(avail_h / ih.max(1) as f32);
                    let draw_w = (iw as f32 * scale).max(1.0);
                    let draw_h = (ih as f32 * scale).max(1.0);
                    let ox = f32::from(bounds.origin.x) + pad + (avail_w - draw_w) * 0.5;
                    let oy = f32::from(bounds.origin.y) + pad + (avail_h - draw_h) * 0.5;
                    let target = Bounds {
                        origin: point(px(ox), px(oy)),
                        size: size(px(draw_w), px(draw_h)),
                    };
                    if needs_paper_matte {
                        window.paint_quad(
                            fill(target, hsla(0.6, 0.10, 0.96, 0.98)).corner_radii(px(6.0)),
                        );
                    }
                    let _ = window.paint_image(
                        target,
                        Corners::all(px(6.0)),
                        render_img.clone(),
                        0,
                        false,
                    );
                },
            )
            .size_full(),
        )
        .into_any_element()
}

fn render_empty_visual_fallback(theme: &ThemeTokens) -> AnyElement {
    div()
        .w(px(420.0))
        .h(px(260.0))
        .rounded(px(CODE_WELL_RADIUS))
        .bg(rgb(theme.surface_code))
        .flex()
        .items_center()
        .justify_center()
        .font_family(FONT_UI_FAMILY)
        .text_size(px(13.0))
        .text_color(rgb(theme.text_muted))
        .child("this visual could not be loaded")
        .into_any_element()
}

fn lightbox_pill(
    id: &'static str,
    label: &'static str,
    style: GlassPillStyle,
    theme: &ThemeTokens,
    action: &LightboxAction,
) -> AnyElement {
    let on_click = Rc::clone(action);
    glass_pill(
        id,
        label,
        style,
        PILL_HEIGHT_ACTION,
        theme.popover_bg,
        theme,
    )
    .debug_selector(move || id.to_string())
    .on_click(move |_: &ClickEvent, window, cx| on_click(window, cx))
    .into_any_element()
}

fn render_companion_pane(
    state: &VisualLightboxState,
    actions: &VisualLightboxActions,
    theme: &ThemeTokens,
) -> AnyElement {
    let screen = &state.screen;
    let caption = screen.display_caption();
    let provenance = screen.source_phrase();

    // Top content block: plain lowercase caption, provenance, optional stale
    // warning, and syntax-highlighted generating code or notebook cell.
    let mut top = div().flex().flex_col().gap(px(10.0)).child(
        div()
            .flex()
            .flex_col()
            .gap(px(4.0))
            .child(
                div()
                    .font_family(FONT_UI_FAMILY)
                    .text_size(px(17.0))
                    .font_weight(FontWeight::NORMAL)
                    .line_height(px(23.0))
                    .text_color(rgb(theme.text_primary))
                    .child(caption),
            )
            .child(
                div()
                    .font_family(FONT_UI_FAMILY)
                    .text_size(px(13.0))
                    .text_color(rgb(theme.text_secondary))
                    .child(provenance),
            ),
    );

    if screen.out_of_date {
        top = top.child(
            div()
                .font_family(FONT_UI_FAMILY)
                .text_size(px(12.5))
                .text_color(rgb(theme.accent_warning))
                .child("this visual is older than the code, it may be out of date"),
        );
    }

    top = top.child(render_code_snippet_well(
        &screen.place,
        state.snippet.as_ref(),
        theme,
    ));

    // Bottom action controls: stacked nav row (if multiple visuals exist) +
    // primary action pills (`Jump to code`, optional `Remove`, `Close`).
    let mut footer = div().flex().flex_col().gap(px(10.0));

    if state.total_count > 1 {
        let counter = format!("{} of {}", state.position + 1, state.total_count);
        footer = footer.child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(px(8.0))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(8.0))
                        .child(lightbox_pill(
                            "visual-lightbox-prev",
                            "Prev",
                            GlassPillStyle::Quiet,
                            theme,
                            &actions.on_prev,
                        ))
                        .child(lightbox_pill(
                            "visual-lightbox-next",
                            "Next",
                            GlassPillStyle::Quiet,
                            theme,
                            &actions.on_next,
                        )),
                )
                .child(
                    div()
                        .font_family(FONT_MONO_FAMILY)
                        .text_size(px(12.0))
                        .text_color(rgb(theme.text_muted))
                        .child(counter),
                ),
        );
    }

    let mut action_row = div()
        .flex()
        .flex_row()
        .items_center()
        .flex_wrap()
        .gap(px(8.0))
        .child(lightbox_pill(
            "visual-lightbox-jump",
            "Jump to code",
            GlassPillStyle::Main,
            theme,
            &actions.on_jump_to_code,
        ));

    if state.can_remove {
        if let Some(on_remove) = actions.on_remove.as_ref() {
            action_row = action_row.child(lightbox_pill(
                "visual-lightbox-remove",
                "Remove",
                GlassPillStyle::Quiet,
                theme,
                on_remove,
            ));
        }
    }

    action_row = action_row.child(lightbox_pill(
        "visual-lightbox-close",
        "Close",
        GlassPillStyle::Quiet,
        theme,
        &actions.on_close,
    ));

    footer = footer.child(action_row);
    let animated_top = top.with_animation(
        ElementId::NamedInteger("visual-lightbox-meta-step".into(), screen.id as u64),
        ease_out_anim(140),
        |el, t| el.opacity(0.35 + 0.65 * t).mt(px((1.0 - t) * 4.0)),
    );

    div()
        .id("visual-lightbox-companion")
        .debug_selector(|| "visual-lightbox-companion".to_string())
        .relative()
        .w(px(336.0))
        .flex_shrink_0()
        .flex()
        .flex_col()
        .justify_between()
        .gap(px(14.0))
        .child(animated_top)
        .child(footer)
        .into_any_element()
}
