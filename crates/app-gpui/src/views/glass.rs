//! Shared Liquid Glass UI primitives for floating panels, sidebars, inner
//! cards, recessed code wells, pill buttons, segmented switch tracks, and
//! aligned Settings rows.
//!
//! Reuses the exact Liquid Glass geometry and directional lighting from
//! `canvas::draw::button` and `canvas::parts_tray` so every surface across
//! Settings, sidebars, Search, and the top toolbar matches the app's glass
//! walk tray and glass buttons — with zero idle animation loops.

use std::collections::HashMap;

use gpui::prelude::FluentBuilder;
use gpui::{
    canvas, div, hsla, point, px, rgb, rgba, AnimationExt, AnyElement, BoxShadow, ClickEvent, Div,
    FontWeight, Hsla, InteractiveElement, IntoElement, MouseButton, ParentElement, SharedString,
    Stateful, StatefulInteractiveElement, Styled, Window,
};

use crate::anim::button::ButtonBeat;
use crate::anim::{ease_out_anim, lerp, TAB_PILL_MS};
use crate::assets::FONT_UI_FAMILY;
use crate::canvas::draw::button::{
    button_drawing_with_height, paint_button, pill_ink_for, ButtonColors, ButtonLight, ButtonSpec,
};
use crate::canvas::parts_frame::{color, Measure};
use crate::canvas::parts_paint::WindowMeasure;
use crate::canvas::parts_tray::paint_glass_surface_rim;
use crate::platform;
use crate::theme::{ThemeMode, ThemeTokens};

/// Cross-platform top titlebar height (matches `toolbar.rs`).
#[allow(dead_code)] // Consumed in Wave 2 by toolbar, search_modal, visual_lightbox.
pub const TITLEBAR_HEIGHT: f32 = 52.0;
/// Standard sidebar action pill height (matches `frame.rs`).
pub const PILL_HEIGHT_ACTION: f32 = 34.0;
/// Top toolbar pill height (matches `toolbar.rs`).
pub const PILL_HEIGHT_TOOLBAR: f32 = 32.0;
/// Segmented switch / compact inline pill height (matches `toolbar.rs` & `settings`).
pub const PILL_HEIGHT_SWITCH: f32 = 26.0;
/// Outer corner radius for workspace panels (matches `frame.rs` & `parts_tray.rs`).
pub const PANEL_RADIUS: f32 = 12.0;
/// Outer corner radius for floating popovers/modals (matches `settings` & `search_modal`).
pub const POPOVER_RADIUS: f32 = 16.0;
/// Inner card corner radius inside sidebars.
pub const CARD_RADIUS: f32 = 12.0;
/// Recessed code well corner radius (matches `parts_tray.rs`).
pub const CODE_WELL_RADIUS: f32 = 8.0;
/// Standard Settings single-line row dimensions.
pub const SETTING_ROW_MIN_H: f32 = 52.0;
pub const SETTING_ROW_PX: f32 = 18.0;
pub const SETTING_ROW_PY: f32 = 9.0;

/// Strength hierarchy for Liquid Glass containers so floating controls pop,
/// toolbar capsules stay restrained, and large sidebars stay calm.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GlassSurfaceTone {
    /// Large workspace sidebars (`frame.rs`): calm, quiet directional rim & sheen.
    Sidebar,
    /// Floating overlays (`SettingsPopover`, `SearchModal`): full glass depth.
    Popover,
    /// Inner cards inside sidebars (Story summary, Quiz choices/feedback, Changes summary).
    Card,
    /// Top toolbar capsules: restrained hairline glass.
    ToolbarCapsule,
    /// Recessed segmented switch track holding glass choice pills.
    SwitchTrack,
    /// Recessed code proof / diff well matching `parts_tray`'s well.
    CodeWell,
}

impl GlassSurfaceTone {
    fn params(self, mode: ThemeMode) -> (f32, f32, f32) {
        // Returns (rim_strength, top_sheen, bottom_shade).
        match (self, mode) {
            (Self::Sidebar, ThemeMode::Dark) => (0.42, 0.032, 0.04),
            (Self::Sidebar, ThemeMode::Light) => (0.58, 0.22, 0.025),
            (Self::Popover, ThemeMode::Dark) => (0.76, 0.055, 0.06),
            (Self::Popover, ThemeMode::Light) => (0.82, 0.30, 0.03),
            (Self::Card, ThemeMode::Dark) => (0.66, 0.072, 0.055),
            (Self::Card, ThemeMode::Light) => (0.62, 0.24, 0.025),
            (Self::ToolbarCapsule, ThemeMode::Dark) => (0.52, 0.04, 0.035),
            (Self::ToolbarCapsule, ThemeMode::Light) => (0.64, 0.24, 0.025),
            (Self::SwitchTrack, ThemeMode::Dark) => (0.40, 0.018, 0.07),
            (Self::SwitchTrack, ThemeMode::Light) => (0.54, 0.08, 0.04),
            (Self::CodeWell, ThemeMode::Dark) => (0.34, 0.014, 0.08),
            (Self::CodeWell, ThemeMode::Light) => (0.50, 0.06, 0.035),
        }
    }
}

/// Visual role of a Liquid Glass pill button or active segmented choice.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GlassPillStyle {
    /// Primary call-to-action in a sidebar or modal (frosted main glass).
    Main,
    /// Secondary action in a sidebar or modal (clear glass with crisp specular rim).
    Quiet,
    /// Selected choice inside a segmented switch track (bright frosted glass).
    Chosen,
    /// Disabled action (dim glass & muted ink).
    Idle,
    /// Restrained toolbar action capsule (Find, Projects, Settings, Agent).
    ToolbarSubtle,
    /// Restrained active / gliding toolbar pill (active tab, open popover trigger).
    ToolbarActive,
}

impl GlassPillStyle {
    fn is_main(self) -> bool {
        matches!(self, Self::Main | Self::Chosen | Self::ToolbarActive)
    }

    fn is_enabled(self) -> bool {
        !matches!(self, Self::Idle)
    }

    fn rim_scale(self) -> f32 {
        match self {
            Self::Main => 1.0,
            Self::Quiet => 0.92,
            Self::Chosen => 0.96,
            Self::Idle => 0.35,
            Self::ToolbarSubtle => 0.56,
            Self::ToolbarActive => 0.74,
        }
    }

    fn palette(self, surface_hex: u32, theme: &ThemeTokens) -> ButtonColors {
        let mut colors = ButtonColors::of(
            color(surface_hex),
            color(theme.text_primary),
            color(theme.text_secondary),
            theme.mode,
        );
        match (self, theme.mode) {
            (Self::Main, ThemeMode::Dark) => {
                colors.tint_main = 0.27;
            }
            (Self::Main, ThemeMode::Light) => {
                colors.tint_main = 0.72;
            }
            (Self::Quiet, ThemeMode::Dark) => {
                colors.tint_plain = 0.105;
            }
            (Self::Quiet, ThemeMode::Light) => {
                colors.tint_plain = 0.42;
            }
            (Self::Chosen, ThemeMode::Dark) => {
                colors.tint_main = 0.28;
            }
            (Self::Chosen, ThemeMode::Light) => {
                colors.tint_main = 0.76;
            }
            (Self::ToolbarSubtle, ThemeMode::Dark) => {
                colors.tint_plain = 0.065;
            }
            (Self::ToolbarSubtle, ThemeMode::Light) => {
                colors.tint_plain = 0.32;
            }
            (Self::ToolbarActive, ThemeMode::Dark) => {
                colors.tint_main = 0.18;
            }
            (Self::ToolbarActive, ThemeMode::Light) => {
                colors.tint_main = 0.62;
            }
            _ => {}
        }
        colors
    }
}

/// Zero-layout-cost background layer painting the Liquid Glass vertical sheen
/// and directional 1px specular rim inside any `relative().overflow_hidden()` div.
///
/// Pass `radius = 999.0` for full capsules (`rounded_full()`).
pub fn glass_surface_layer(radius: f32, mode: ThemeMode, tone: GlassSurfaceTone) -> AnyElement {
    let (rim_strength, top_sheen, bottom_shade) = tone.params(mode);
    canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            paint_glass_surface_rim(
                window,
                bounds,
                radius,
                mode,
                rim_strength,
                top_sheen,
                bottom_shade,
            );
        },
    )
    .absolute()
    .inset_0()
    .into_any_element()
}

/// Paints the Liquid Glass pill face gradient, directional 1px rim, and top/bottom
/// inner glints inside any `relative().overflow_hidden().rounded_full()` container.
///
/// Works for both clickable pills (where hover lights up on pointer enter) and
/// decorative sliding pills (like the gliding active tab indicator in `toolbar.rs`).
pub fn glass_pill_surface(
    surface_hex: u32,
    style: GlassPillStyle,
    theme: &ThemeTokens,
    reactive_hover: bool,
) -> AnyElement {
    let colors = style.palette(surface_hex, theme);
    let main = style.is_main();
    let can = style.is_enabled();
    let rim_scale = style.rim_scale();
    let mode = theme.mode;
    let reduce_motion = platform::reduce_motion_enabled();
    canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            let w = f32::from(bounds.size.width);
            let h = f32::from(bounds.size.height);
            if w < 2.0 || h < 2.0 {
                return;
            }
            let mouse = window.mouse_position();
            let pointed = reactive_hover && can && bounds.contains(&mouse);
            let light = if pointed && !reduce_motion {
                cursor_button_light(bounds, mouse)
            } else {
                ButtonLight::REST
            };
            // Inset by 0.5px vertically/horizontally so the 1px specular rim stays
            // razor-sharp inside `.overflow_hidden()`.
            let inner_w = (w - 1.0).max(2.0);
            let inner_h = (h - 1.0).max(2.0);
            let spec = ButtonSpec {
                left: 0.5,
                middle: h * 0.5,
                width: inner_w,
                mark: None,
                main,
                can,
                beat: ButtonBeat {
                    lit: if pointed { 1.0 } else { 0.0 },
                    ..ButtonBeat::default()
                },
                reduce_motion,
                opacity: 1.0,
                drop_px: 0.0,
                light,
                stretch: 0.0,
            };
            let drawing = button_drawing_with_height(&spec, inner_h, rim_scale, &colors);
            let origin = point(f32::from(bounds.origin.x), f32::from(bounds.origin.y));
            paint_button(window, origin, &drawing);
            if matches!(mode, ThemeMode::Light) {
                // Crisp subtle dark hairline on light themes so frosted glass pills
                // never dissolve into bright cream/white backgrounds.
                paint_glass_surface_rim(
                    window,
                    bounds,
                    999.0,
                    ThemeMode::Light,
                    rim_scale * 0.75,
                    0.0,
                    0.0,
                );
            }
        },
    )
    .absolute()
    .inset_0()
    .into_any_element()
}

/// Returns the WCAG AA >= 4.5:1 verified text color for a glass pill.
pub fn glass_pill_ink(surface_hex: u32, style: GlassPillStyle, theme: &ThemeTokens) -> Hsla {
    let colors = style.palette(surface_hex, theme);
    pill_ink_for(&colors, style.is_main(), style.is_enabled(), 0.0)
}

/// Liquid Glass outer container for workspace panels (`Sidebar`) or floating
/// overlays (`Popover`). Always uses `.overflow_hidden()` on the outer rounded
/// glass shell; callers place scrollable content in an inner child so GPUI's
/// rectangular scroll clip never corrupts corners or draws double borders.
pub fn glass_panel(theme: &ThemeTokens, bg_hex: u32, radius: f32, tone: GlassSurfaceTone) -> Div {
    let mut el = div()
        .relative()
        .overflow_hidden()
        .rounded(px(radius))
        .bg(rgb(bg_hex))
        .child(glass_surface_layer(radius, theme.mode, tone));
    if matches!(tone, GlassSurfaceTone::Popover) {
        let shadow_color = match theme.mode {
            ThemeMode::Light => hsla(0.6, 0.2, 0.08, 0.16),
            ThemeMode::Dark => hsla(0.0, 0.0, 0.0, 0.55),
        };
        el = el.shadow(vec![BoxShadow {
            color: shadow_color,
            offset: point(px(0.0), px(18.0)),
            blur_radius: px(44.0),
            spread_radius: px(-4.0),
        }]);
    }
    el
}

/// Inner Liquid Glass card for sidebar content blocks (Story 30-second summary,
/// Quiz choice/feedback cards, Changes explanation cards, Agents grouped list).
pub fn glass_card(theme: &ThemeTokens, bg_hex: u32, radius: f32) -> Div {
    div()
        .relative()
        .overflow_hidden()
        .rounded(px(radius))
        .bg(rgb(bg_hex))
        .child(glass_surface_layer(
            radius,
            theme.mode,
            GlassSurfaceTone::Card,
        ))
}

/// Recessed code container matching the walk tray's well (`parts_tray.rs`):
/// `8px` radius, dark `surface_code` backing, subtle recessed glass rim, and an
/// optional `3px` left accent bar.
pub fn glass_code_well(theme: &ThemeTokens, accent_bar: Option<u32>) -> Div {
    div()
        .relative()
        .w_full()
        .overflow_hidden()
        .rounded(px(CODE_WELL_RADIUS))
        .bg(rgb(theme.surface_code))
        .child(glass_surface_layer(
            CODE_WELL_RADIUS,
            theme.mode,
            GlassSurfaceTone::CodeWell,
        ))
        .when_some(accent_bar, |el, color_hex| {
            el.child(
                div()
                    .absolute()
                    .left_0()
                    .top(px(6.0))
                    .bottom(px(6.0))
                    .w(px(3.0))
                    .rounded_full()
                    .bg(rgb(color_hex)),
            )
        })
}

/// Dimmed full-window modal backdrop anchored below [`TITLEBAR_HEIGHT`].
/// Dismisses via `on_close` on left click and swallows scroll wheel events
/// while open (`!closing`).
#[allow(dead_code)] // Consumed in Wave 2 by search_modal and visual_lightbox.
pub fn glass_modal_backdrop(
    id: impl Into<SharedString>,
    scrim: Hsla,
    closing: bool,
    on_close: impl Fn(&mut Window, &mut gpui::App) + 'static,
) -> Stateful<Div> {
    div()
        .id(id.into())
        .absolute()
        .top(px(TITLEBAR_HEIGHT))
        .left_0()
        .right_0()
        .bottom_0()
        .bg(scrim)
        .flex()
        .justify_center()
        .when(!closing, |el| {
            el.on_mouse_down(MouseButton::Left, move |_, window, cx| {
                on_close(window, cx);
            })
            .on_scroll_wheel(|_, _, cx| cx.stop_propagation())
        })
}

/// Floating Liquid Glass sheet container (`surface_sheet` backing, drop shadow,
/// `.occlude()`, and `GlassSurfaceTone::Card` specular rim) shared by Ask bar
/// and bottom Story bar.
pub fn glass_floating_sheet(
    id: impl Into<SharedString>,
    debug_name: &'static str,
    width: f32,
    radius: f32,
    theme: &ThemeTokens,
) -> Stateful<Div> {
    div()
        .id(id.into())
        .debug_selector(move || debug_name.to_string())
        .relative()
        .occlude()
        .w(px(width))
        .max_w_full()
        .rounded(px(radius))
        .overflow_hidden()
        .bg(rgb(theme.surface_sheet))
        .shadow(vec![BoxShadow {
            color: rgba(0x0000_0048).into(),
            offset: point(px(0.0), px(12.0)),
            blur_radius: px(28.0),
            spread_radius: px(-4.0),
        }])
        .child(glass_surface_layer(
            radius,
            theme.mode,
            GlassSurfaceTone::Card,
        ))
}

/// Compact clickable Liquid Glass capsule chip (`ToolbarCapsule` hairline rim),
/// used for Ask anchor/quick chips and Story key-file chips.
pub fn glass_chip(
    id: impl Into<SharedString>,
    height: f32,
    pad_x: f32,
    bg: Hsla,
    hover_bg: Hsla,
    hover_text: Option<u32>,
    theme: &ThemeTokens,
) -> Stateful<Div> {
    div()
        .id(id.into())
        .relative()
        .overflow_hidden()
        .h(px(height))
        .px(px(pad_x))
        .rounded_full()
        .bg(bg)
        .cursor_pointer()
        .hover(move |s| {
            let s = s.bg(hover_bg);
            match hover_text {
                Some(color_hex) => s.text_color(rgb(color_hex)),
                None => s,
            }
        })
        .active(|s| s.opacity(0.85))
        .flex()
        .items_center()
        .child(glass_surface_layer(
            999.0,
            theme.mode,
            GlassSurfaceTone::ToolbarCapsule,
        ))
}

/// Restrained Liquid Glass pill for top toolbar controls (`Find`, `Projects`,
/// `Settings`) sitting on `theme.window_bg_opaque`.
#[allow(dead_code)] // Consumed in Wave 2 by toolbar.rs.
pub fn glass_toolbar_pill(
    id: &'static str,
    label: impl Into<SharedString>,
    active: bool,
    bold: bool,
    emphasize_ink: bool,
    pad_x: f32,
    theme: &ThemeTokens,
) -> Stateful<Div> {
    let style = if active {
        GlassPillStyle::ToolbarActive
    } else {
        GlassPillStyle::ToolbarSubtle
    };
    let ink: Hsla = if active || emphasize_ink {
        glass_pill_ink(theme.window_bg_opaque, style, theme)
    } else {
        rgb(theme.text_secondary).into()
    };
    let weight = if bold {
        FontWeight::BOLD
    } else {
        FontWeight::NORMAL
    };
    let mut el = div()
        .id(id)
        .debug_selector(move || id.to_string())
        .relative()
        .overflow_hidden()
        .h(px(PILL_HEIGHT_TOOLBAR))
        .px(px(pad_x))
        .rounded_full()
        .cursor_pointer()
        .flex()
        .items_center()
        .justify_center()
        .font_family(FONT_UI_FAMILY)
        .text_size(px(12.5))
        .font_weight(weight)
        .text_color(ink)
        .active(|s| s.opacity(0.78))
        .on_hover(|_, window, _| window.refresh())
        .child(glass_pill_surface(
            theme.window_bg_opaque,
            style,
            theme,
            true,
        ))
        .child(div().relative().whitespace_nowrap().child(label.into()));
    if !emphasize_ink {
        el = el.hover(|s| s.text_color(rgb(theme.text_primary)));
    }
    el
}

/// Standalone Liquid Glass pill button (used by `frame.rs` for sidebar actions,
/// `settings/` for single actions, `story_sheet.rs`, `quiz_sheet.rs`, `search_modal.rs`).
pub fn glass_pill(
    id: impl Into<SharedString>,
    label: impl Into<SharedString>,
    style: GlassPillStyle,
    height: f32,
    surface_hex: u32,
    theme: &ThemeTokens,
) -> Stateful<Div> {
    let ink = glass_pill_ink(surface_hex, style, theme);
    let pad_x = if height >= PILL_HEIGHT_ACTION {
        if matches!(style, GlassPillStyle::Main) {
            14.0
        } else {
            12.0
        }
    } else if height >= PILL_HEIGHT_TOOLBAR {
        12.0
    } else {
        10.0
    };
    let text_size = if height <= PILL_HEIGHT_SWITCH {
        12.0
    } else {
        12.5
    };
    let weight = if matches!(style, GlassPillStyle::Main | GlassPillStyle::ToolbarActive) {
        FontWeight::BOLD
    } else {
        FontWeight::NORMAL
    };
    let mut el = div()
        .id(id.into())
        .relative()
        .overflow_hidden()
        .flex_shrink_0()
        .h(px(height))
        .px(px(pad_x))
        .rounded_full()
        .flex()
        .items_center()
        .justify_center()
        .font_family(FONT_UI_FAMILY)
        .text_size(px(text_size))
        .font_weight(weight)
        .text_color(ink)
        .child(glass_pill_surface(
            surface_hex,
            style,
            theme,
            style.is_enabled(),
        ))
        .child(div().relative().whitespace_nowrap().child(label.into()));

    if style.is_enabled() {
        let reduce_motion = platform::reduce_motion_enabled();
        let has_hard_edge = matches!(
            style,
            GlassPillStyle::Main | GlassPillStyle::Quiet | GlassPillStyle::Chosen
        );
        let edge_color: Hsla = match theme.mode {
            ThemeMode::Dark => rgba(0x0000_0058).into(),
            ThemeMode::Light => rgba(0x0000_001e).into(),
        };
        let rest_edge = has_hard_edge.then(|| {
            vec![BoxShadow {
                color: edge_color,
                offset: point(px(0.0), px(2.0)),
                blur_radius: px(0.0),
                spread_radius: px(0.0),
            }]
        });
        let hover_edge = has_hard_edge.then(|| {
            vec![BoxShadow {
                color: edge_color,
                offset: point(px(0.0), px(3.0)),
                blur_radius: px(0.0),
                spread_radius: px(0.0),
            }]
        });
        if let Some(edge) = rest_edge {
            el = el.shadow(edge);
        }
        el = el
            .cursor_pointer()
            .on_hover(|_, window, _| window.refresh());
        if !reduce_motion {
            el = el
                .hover(move |s| {
                    let s = s.top(px(-1.0));
                    if let Some(edge) = hover_edge.clone() {
                        s.shadow(edge)
                    } else {
                        s
                    }
                })
                .active(|s| s.top(px(1.5)).shadow(Vec::new()).opacity(0.92));
        } else {
            el = el.active(|s| s.opacity(0.88));
        }
    }
    el
}

/// Computes cursor-reactive directional Liquid Glass lighting from the pointer's
/// position relative to a pill's bounds (matching canvas `ButtonLight`).
pub(crate) fn cursor_button_light(
    bounds: gpui::Bounds<gpui::Pixels>,
    mouse: gpui::Point<gpui::Pixels>,
) -> ButtonLight {
    let cx = f32::from(bounds.origin.x) + f32::from(bounds.size.width) * 0.5;
    let cy = f32::from(bounds.origin.y) + f32::from(bounds.size.height) * 0.5;
    let dx = f32::from(mouse.x) - cx;
    let dy = f32::from(mouse.y) - cy;
    let len = dx.hypot(dy);
    if len < 1.0 {
        return ButtonLight {
            dir: ButtonLight::REST.dir,
            boost: 1.32,
        };
    }
    let rx = ButtonLight::REST.dir.0 * 0.42 + (dx / len) * 0.58;
    let ry = ButtonLight::REST.dir.1 * 0.42 + (dy / len) * 0.58;
    let rlen = rx.hypot(ry).max(1e-4);
    ButtonLight {
        dir: (rx / rlen, ry / rlen),
        boost: 1.38,
    }
}

/// Tracks previous and current selected index for any number of animated
/// segmented switches inside a view, incrementing `change_gen` only when the
/// selection actually changes so idle switches consume zero animation frames.
#[derive(Debug, Default, Clone)]
pub struct SwitchGlideState {
    slots: HashMap<&'static str, SwitchGlideSlot>,
}

#[derive(Debug, Clone, Copy)]
struct SwitchGlideSlot {
    prev: Option<usize>,
    current: Option<usize>,
    change_gen: u64,
}

impl SwitchGlideState {
    /// Synchronizes `key` with its latest `active` index and returns
    /// `(prev_index, change_gen)` for [`animated_glass_switch`].
    pub fn sync(&mut self, key: &'static str, active: Option<usize>) -> (Option<usize>, u64) {
        match self.slots.get_mut(key) {
            Some(slot) => {
                if slot.current != active {
                    slot.prev = slot.current;
                    slot.current = active;
                    slot.change_gen = slot.change_gen.wrapping_add(1);
                }
                (slot.prev, slot.change_gen)
            }
            None => {
                self.slots.insert(
                    key,
                    SwitchGlideSlot {
                        prev: active,
                        current: active,
                        change_gen: 0,
                    },
                );
                (active, 0)
            }
        }
    }
}

/// Click handler for one segment inside an [`animated_glass_switch`].
pub type SwitchClickHandler = Box<dyn Fn(&ClickEvent, &mut Window, &mut gpui::App)>;

/// One segment inside an [`animated_glass_switch`].
pub struct AnimatedSwitchOption {
    pub id: SharedString,
    pub label: SharedString,
    pub locked: bool,
    pub debug_selector: Option<&'static str>,
    pub focus_ring: Vec<BoxShadow>,
    pub on_click: Option<SwitchClickHandler>,
}

/// Reusable Liquid Glass segmented switch with a single gliding `GlassPillStyle::Chosen`
/// indicator animated via `ease_out_anim(TAB_PILL_MS)` (snapping cleanly under
/// `Motion: Less` and consuming zero idle frames at rest).
#[allow(clippy::too_many_arguments)]
pub fn animated_glass_switch(
    track_debug_name: &'static str,
    options: Vec<AnimatedSwitchOption>,
    selected: Option<usize>,
    prev_selected: Option<usize>,
    change_gen: u64,
    pad_x: f32,
    surface_hex: u32,
    theme: &ThemeTokens,
    window: &Window,
) -> Div {
    const TRACK_PAD: f32 = 3.0;
    const TRACK_GAP: f32 = 2.0;

    let measure = WindowMeasure { window };
    let widths: Vec<f32> = options
        .iter()
        .map(|opt| {
            let text_w = measure.width(&opt.label, 12.0, FontWeight::BOLD, false);
            (text_w + 2.0 * pad_x).ceil().max(32.0)
        })
        .collect();

    let left_of = |index: usize| -> f32 {
        TRACK_PAD + widths.iter().take(index).sum::<f32>() + index as f32 * TRACK_GAP
    };

    let all_locked = !options.is_empty() && options.iter().all(|o| o.locked);
    let gliding_indicator = selected.filter(|&idx| idx < widths.len()).map(|to_idx| {
        let from_idx = prev_selected
            .filter(|&p| p < widths.len())
            .unwrap_or(to_idx);
        let from_x = left_of(from_idx);
        let from_w = widths[from_idx];
        let to_x = left_of(to_idx);
        let to_w = widths[to_idx];
        let indicator_selector = format!("{track_debug_name}-indicator");
        let pill = div()
            .debug_selector(move || indicator_selector.clone())
            .absolute()
            .top(px(TRACK_PAD))
            .left(px(to_x))
            .w(px(to_w))
            .h(px(PILL_HEIGHT_SWITCH))
            .overflow_hidden()
            .rounded_full()
            .when(all_locked, |el| el.opacity(0.45))
            .child(glass_pill_surface(
                surface_hex,
                GlassPillStyle::Chosen,
                theme,
                !all_locked,
            ));
        if change_gen > 0 && from_idx != to_idx {
            let anim_id = SharedString::from(format!("{track_debug_name}-glide-{change_gen}"));
            pill.with_animation(anim_id, ease_out_anim(TAB_PILL_MS), move |el, t| {
                el.left(px(lerp(from_x, to_x, t)))
                    .w(px(lerp(from_w, to_w, t)))
            })
            .into_any_element()
        } else {
            pill.into_any_element()
        }
    });

    let chosen_ink = glass_pill_ink(surface_hex, GlassPillStyle::Chosen, theme);
    let pills: Vec<Stateful<Div>> = options
        .into_iter()
        .enumerate()
        .map(|(idx, opt)| {
            let is_selected = selected == Some(idx);
            let seg_w = widths[idx];
            let mut el = div()
                .id(opt.id)
                .relative()
                .overflow_hidden()
                .flex_shrink_0()
                .w(px(seg_w))
                .h(px(PILL_HEIGHT_SWITCH))
                .rounded_full()
                .flex()
                .items_center()
                .justify_center()
                .font_family(FONT_UI_FAMILY)
                .text_size(px(12.0))
                .font_weight(if is_selected {
                    FontWeight::BOLD
                } else {
                    FontWeight::NORMAL
                })
                .text_color(if is_selected {
                    chosen_ink
                } else {
                    rgb(theme.text_muted).into()
                })
                .shadow(opt.focus_ring)
                .child(div().relative().whitespace_nowrap().child(opt.label));

            if let Some(sel) = opt.debug_selector {
                el = el.debug_selector(move || sel.to_string());
            }

            if !is_selected && !opt.locked {
                el = el.hover(|s| {
                    s.bg(rgba(theme.control_hover_bg))
                        .text_color(rgb(theme.text_primary))
                });
            }

            if opt.locked {
                el = el.cursor_default().opacity(0.45);
            } else {
                el = el.cursor_pointer().active(|s| s.opacity(0.86));
                if is_selected {
                    el = el.on_hover(|_, window, _| window.refresh());
                }
                if let Some(cb) = opt.on_click {
                    el = el.on_click(move |ev: &ClickEvent, window, cx| cb(ev, window, cx));
                }
            }
            el
        })
        .collect();

    div()
        .debug_selector(move || track_debug_name.to_string())
        .relative()
        .flex_shrink_0()
        .overflow_hidden()
        .p(px(TRACK_PAD))
        .rounded_full()
        .bg(rgba(theme.control_bg))
        .flex()
        .items_center()
        .child(glass_surface_layer(
            999.0,
            theme.mode,
            GlassSurfaceTone::SwitchTrack,
        ))
        .children(gliding_indicator)
        .child(
            div()
                .relative()
                .flex()
                .items_center()
                .gap(px(TRACK_GAP))
                .children(pills),
        )
}

/// Canonical single-line Settings row: guaranteed `flex_shrink_0()`, uniform
/// `min_h(52px)`, `px(18px)`, `py(9px)`, hairline top divider, shared left edge,
/// and >= 6px vertical clearance around its pill track.
pub fn setting_row(
    debug_name: &'static str,
    label: impl Into<SharedString>,
    control: impl IntoElement,
    theme: &ThemeTokens,
) -> Div {
    div()
        .debug_selector(move || debug_name.to_string())
        .flex_shrink_0()
        .w_full()
        .min_h(px(SETTING_ROW_MIN_H))
        .px(px(SETTING_ROW_PX))
        .py(px(SETTING_ROW_PY))
        .border_t_1()
        .border_color(rgba(theme.border_subtle))
        .flex()
        .items_center()
        .justify_between()
        .gap(px(12.0))
        .child(
            div()
                .min_w_0()
                .flex_1()
                .font_family(FONT_UI_FAMILY)
                .text_size(px(13.0))
                .text_color(rgb(theme.text_secondary))
                .child(label.into()),
        )
        .child(control)
}

/// Canonical stacked Settings row: label cleanly above a full-width control
/// (e.g. `open code in` above its 5-choice glass pill track so every plain
/// readable label fits comfortably with zero right-edge clipping).
pub fn stacked_setting_row(
    debug_name: &'static str,
    label: impl Into<SharedString>,
    control: impl IntoElement,
    theme: &ThemeTokens,
) -> Div {
    div()
        .debug_selector(move || debug_name.to_string())
        .flex_shrink_0()
        .w_full()
        .px(px(SETTING_ROW_PX))
        .py(px(SETTING_ROW_PY))
        .border_t_1()
        .border_color(rgba(theme.border_subtle))
        .flex()
        .flex_col()
        .items_start()
        .gap(px(8.0))
        .child(
            div()
                .font_family(FONT_UI_FAMILY)
                .text_size(px(13.0))
                .text_color(rgb(theme.text_secondary))
                .child(label.into()),
        )
        .child(control)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::ThemeId;

    #[test]
    fn glass_pill_ink_is_distinct_and_opaque_across_all_builtin_themes() {
        let themes: Vec<ThemeTokens> = ThemeId::builtin_dark()
            .iter()
            .chain(ThemeId::builtin_light().iter())
            .filter_map(ThemeTokens::builtin)
            .collect();
        assert_eq!(themes.len(), 6);
        for theme in themes {
            for style in [
                GlassPillStyle::Main,
                GlassPillStyle::Quiet,
                GlassPillStyle::Chosen,
                GlassPillStyle::ToolbarSubtle,
                GlassPillStyle::ToolbarActive,
            ] {
                let ink = glass_pill_ink(theme.surface_sheet, style, &theme);
                assert!(
                    ink.a > 0.9,
                    "{} {style:?}: expected readable opaque ink, got {:?}",
                    theme.name,
                    ink
                );
            }
        }
    }
}
