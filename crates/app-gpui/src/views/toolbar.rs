//! Exact 52px cross-platform top titlebar matching the approved Pen.dev Light
//! and Dark boards (`wCzIU.png` and `EFPzU.png`).
//!
//! Uses a solid opaque backing (`theme.window_bg_opaque`) so titlebar glyphs
//! never speckle over translucent window surfaces, and applies
//! `WindowControlArea::Drag` strictly to non-interactive brand/spacer elements.

use gpui::{
    canvas, div, point, px, rgb, rgba, svg, AnimationExt, AnyElement, ClickEvent, FontWeight,
    InteractiveElement, IntoElement, ParentElement, PathBuilder, SharedString,
    StatefulInteractiveElement, Styled, Window, WindowControlArea,
};

use crate::anim::{
    ease_out_anim, lerp, tab_pill_left, TAB_PILL_MS, TOOLBAR_CAPSULE_PAD_X, TOOLBAR_TAB_GAP,
    TOOLBAR_TAB_WIDTH,
};
use crate::assets::{FONT_MONO_FAMILY, FONT_UI_FAMILY, UND_MARK};
use crate::platform;
use crate::state::ActiveTab;
use crate::theme::ThemeTokens;
use crate::views::agent_logo::{render_agent_logo_animated, AgentSnapshot};
use crate::views::glass::{
    glass_pill_ink, glass_pill_surface, glass_surface_layer, GlassPillStyle, GlassSurfaceTone,
    PILL_HEIGHT_TOOLBAR,
};

pub type ToolbarCallback = Box<dyn Fn(&mut Window, &mut gpui::App)>;
pub type ToolbarHoverCallback = Box<dyn Fn(bool, &mut Window, &mut gpui::App)>;
pub type TabSelectCallback = Box<dyn Fn(ActiveTab, &mut Window, &mut gpui::App)>;

/// Duration of the hover slide-out label expansion on the agent logo pill.
const AGENT_PILL_HOVER_MS: u64 = 160;

/// Callbacks wired from `ShellWindow` into the top toolbar.
pub struct ToolbarActions {
    pub on_back: ToolbarCallback,
    pub on_forward: ToolbarCallback,
    pub on_select_tab: TabSelectCallback,
    pub on_open_search: ToolbarCallback,
    pub on_open_projects: ToolbarCallback,
    pub on_toggle_themes: ToolbarCallback,
    pub on_open_agent_settings: ToolbarCallback,
    pub on_agent_hover: ToolbarHoverCallback,
}

/// Snapshot of state required to render the 52px top titlebar.
pub struct ToolbarProps<'a> {
    pub theme: &'a ThemeTokens,
    pub project_name: Option<&'a str>,
    pub folder_subtitle: Option<&'a str>,
    pub active_tab: ActiveTab,
    pub prev_tab: ActiveTab,
    pub tab_change_gen: u64,
    pub can_go_back: bool,
    pub can_go_forward: bool,
    pub themes_open: bool,
    pub projects_open: bool,
    pub agent_settings_open: bool,
    pub search_open: bool,
    pub compact_width: bool,
    pub window_width: f32,
    pub agent_snapshot: &'a AgentSnapshot,
    pub agent_hovered: bool,
    pub agent_hover_gen: u64,
    pub agent_shine_gen: u64,
}

/// Renders the exact 52px cross-platform titlebar.
pub fn render_toolbar(
    props: ToolbarProps<'_>,
    actions: ToolbarActions,
    window: &mut Window,
    cx: &mut gpui::App,
) -> AnyElement {
    let theme = props.theme;
    let leading_inset = platform::leading_titlebar_inset();
    let has_project = props.project_name.is_some();

    let ToolbarActions {
        on_back,
        on_forward,
        on_select_tab,
        on_open_search,
        on_open_projects,
        on_toggle_themes,
        on_open_agent_settings,
        on_agent_hover,
    } = actions;

    // Rex-style back/forward history capsule shown when a project is open.
    let history_capsule = has_project.then(|| {
        let back_color = if props.can_go_back {
            theme.text_primary
        } else {
            theme.text_muted
        };
        let fwd_color = if props.can_go_forward {
            theme.text_primary
        } else {
            theme.text_muted
        };
        let mut back_btn = div()
            .id("toolbar-history-back")
            .w(px(26.0))
            .h(px(26.0))
            .rounded_full()
            .flex()
            .items_center()
            .justify_center()
            .child(render_chevron(true, back_color));
        if props.can_go_back {
            back_btn = back_btn
                .cursor_pointer()
                .hover(|s| s.bg(rgba(theme.control_hover_bg)))
                .active(|s| s.opacity(0.76))
                .on_click(move |_: &ClickEvent, window, cx| on_back(window, cx));
        }

        let mut fwd_btn = div()
            .id("toolbar-history-forward")
            .w(px(26.0))
            .h(px(26.0))
            .rounded_full()
            .flex()
            .items_center()
            .justify_center()
            .child(render_chevron(false, fwd_color));
        if props.can_go_forward {
            fwd_btn = fwd_btn
                .cursor_pointer()
                .hover(|s| s.bg(rgba(theme.control_hover_bg)))
                .active(|s| s.opacity(0.76))
                .on_click(move |_: &ClickEvent, window, cx| on_forward(window, cx));
        }

        div()
            .debug_selector(|| "toolbar-history".to_string())
            .relative()
            .flex_shrink_0()
            .overflow_hidden()
            .h(px(PILL_HEIGHT_TOOLBAR))
            .px(px(3.0))
            .mr(px(10.0))
            .rounded_full()
            .bg(rgba(theme.control_bg))
            .flex()
            .items_center()
            .gap(px(2.0))
            .child(glass_surface_layer(
                999.0,
                theme.mode,
                GlassSurfaceTone::ToolbarCapsule,
            ))
            .child(back_btn)
            .child(fwd_btn)
    });

    // Lone broad-pen `u` mark plus repo name and active folder path (never duplicate "und" text).
    // Generous non-compact budget (`280px`) plus explicit `…` truncation so long repo
    // names never clip abruptly mid-letter.
    let (brand_max_w, max_title_chars, max_sub_chars) = if props.compact_width {
        (px(165.0), 19usize, 22usize)
    } else {
        (px(280.0), 32usize, 36usize)
    };
    let brand_block = match props.project_name {
        Some(name) => {
            let display_name = truncate_with_ellipsis(name, max_title_chars);
            let display_sub = props
                .folder_subtitle
                .map(|sub| truncate_with_ellipsis(sub, max_sub_chars));
            div()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .h_full()
                .pr(px(8.0))
                .flex()
                .items_center()
                .gap(px(12.0))
                .window_control_area(WindowControlArea::Drag)
                .child(und_mark(theme))
                .child(
                    div()
                        .debug_selector(|| "toolbar-brand-text".to_string())
                        .flex_1()
                        .min_w_0()
                        .max_w(brand_max_w)
                        .overflow_hidden()
                        .flex()
                        .flex_col()
                        .justify_center()
                        .child(
                            div()
                                .min_w_0()
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .font_family(FONT_UI_FAMILY)
                                .text_size(px(13.0))
                                .font_weight(FontWeight::BOLD)
                                .line_height(px(16.0))
                                .text_color(rgb(theme.text_primary))
                                .child(display_name),
                        )
                        .children(display_sub.map(|sub| {
                            div()
                                .min_w_0()
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .font_family(FONT_MONO_FAMILY)
                                .text_size(px(11.0))
                                .line_height(px(14.0))
                                .text_color(rgb(theme.text_muted))
                                .child(sub)
                        })),
                )
        }
        None => div()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .items_center()
            .window_control_area(WindowControlArea::Drag)
            .child(und_mark(theme)),
    };

    // Mathematically centered 4-tab capsule: Map | Story | Quiz | Changes.
    // Every tab has a fixed width and a smoothly gliding background pill so
    // switching tabs never shifts a single pixel of the nav bar.
    let on_select_tab = std::rc::Rc::new(on_select_tab);
    let tabs_capsule = has_project.then(|| {
        let from_x = tab_pill_left(props.prev_tab);
        let to_x = tab_pill_left(props.active_tab);
        let pill_anim_id = SharedString::from(format!("toolbar-tab-pill-{}", props.tab_change_gen));
        let gliding_pill = div()
            .absolute()
            .top(px(4.0))
            .left(px(to_x))
            .w(px(TOOLBAR_TAB_WIDTH))
            .h(px(26.0))
            .overflow_hidden()
            .rounded_full()
            .child(glass_pill_surface(
                theme.window_bg_opaque,
                GlassPillStyle::ToolbarActive,
                theme,
                false,
            ))
            .with_animation(pill_anim_id, ease_out_anim(TAB_PILL_MS), move |el, t| {
                el.left(px(lerp(from_x, to_x, t)))
            });

        let active_tab_ink =
            glass_pill_ink(theme.window_bg_opaque, GlassPillStyle::ToolbarActive, theme);
        let tab_items = ActiveTab::ALL
            .into_iter()
            .map(|tab| {
                let selected = tab == props.active_tab;
                let id = SharedString::from(format!("toolbar-tab-{}", tab.label()));
                let callback = std::rc::Rc::clone(&on_select_tab);
                let mut btn = div()
                    .id(id)
                    .w(px(TOOLBAR_TAB_WIDTH))
                    .h(px(26.0))
                    .rounded_full()
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .justify_center()
                    .font_family(FONT_UI_FAMILY)
                    .text_size(px(12.5))
                    .font_weight(if selected {
                        FontWeight::BOLD
                    } else {
                        FontWeight::NORMAL
                    })
                    .text_color(if selected {
                        active_tab_ink
                    } else {
                        rgb(theme.text_secondary).into()
                    })
                    .active(|s| s.opacity(0.78))
                    .on_click(move |_: &ClickEvent, window, cx| callback(tab, window, cx))
                    .child(tab.title());
                if !selected {
                    btn = btn.hover(|s| {
                        s.bg(rgba(theme.control_hover_bg))
                            .text_color(rgb(theme.text_primary))
                    });
                }
                btn
            })
            .collect::<Vec<_>>();

        div()
            .relative()
            .debug_selector(|| "toolbar-tabs-capsule".to_string())
            .overflow_hidden()
            .h(px(34.0))
            .px(px(TOOLBAR_CAPSULE_PAD_X))
            .rounded_full()
            .bg(rgba(theme.control_bg))
            .flex()
            .items_center()
            .child(glass_surface_layer(
                999.0,
                theme.mode,
                GlassSurfaceTone::SwitchTrack,
            ))
            .child(gliding_pill)
            .child(
                div()
                    .relative()
                    .flex()
                    .items_center()
                    .gap(px(TOOLBAR_TAB_GAP))
                    .children(tab_items),
            )
    });

    // Leftmost pill in the right cluster: 1 active Agent Logo Liquid Glass pill.
    // Expands leftward into the drag spacer on hover so Find / Projects / Settings
    // never shift by even a single pixel.
    let agent_pill = render_agent_pill(&props, on_open_agent_settings, on_agent_hover, window, cx);

    // Right-side Find pill trigger. No printed key hint inside the pill.
    let find_btn = has_project.then(|| {
        let label = if props.compact_width {
            "Find"
        } else {
            "Find a file"
        };
        let min_w = if props.compact_width {
            px(64.0)
        } else {
            px(96.0)
        };
        let style = if props.search_open {
            GlassPillStyle::ToolbarActive
        } else {
            GlassPillStyle::ToolbarSubtle
        };
        let ink = if props.search_open {
            glass_pill_ink(theme.window_bg_opaque, style, theme)
        } else {
            rgb(theme.text_secondary).into()
        };
        div()
            .id("toolbar-find-btn")
            .debug_selector(|| "toolbar-find-btn".to_string())
            .relative()
            .overflow_hidden()
            .h(px(PILL_HEIGHT_TOOLBAR))
            .min_w(min_w)
            .px(px(13.0))
            .rounded_full()
            .cursor_pointer()
            .flex()
            .items_center()
            .justify_center()
            .font_family(FONT_UI_FAMILY)
            .text_size(px(12.5))
            .font_weight(FontWeight::NORMAL)
            .text_color(ink)
            .hover(|s| s.text_color(rgb(theme.text_primary)))
            .active(|s| s.opacity(0.78))
            .on_hover(|_, window, _| window.refresh())
            .on_click(move |_: &ClickEvent, window, cx| on_open_search(window, cx))
            .child(glass_pill_surface(
                theme.window_bg_opaque,
                style,
                theme,
                true,
            ))
            .child(div().relative().whitespace_nowrap().child(label))
    });

    let projects_btn = has_project.then(|| {
        let projects_style = if props.projects_open {
            GlassPillStyle::ToolbarActive
        } else {
            GlassPillStyle::ToolbarSubtle
        };
        let projects_ink = if props.projects_open {
            glass_pill_ink(theme.window_bg_opaque, projects_style, theme)
        } else {
            rgb(theme.text_secondary).into()
        };
        div()
            .id("toolbar-projects-btn")
            .debug_selector(|| "toolbar-projects-btn".to_string())
            .relative()
            .overflow_hidden()
            .h(px(PILL_HEIGHT_TOOLBAR))
            .px(px(12.0))
            .rounded_full()
            .cursor_pointer()
            .flex()
            .items_center()
            .justify_center()
            .font_family(FONT_UI_FAMILY)
            .text_size(px(12.5))
            .font_weight(if props.projects_open {
                FontWeight::BOLD
            } else {
                FontWeight::NORMAL
            })
            .text_color(projects_ink)
            .hover(|s| s.text_color(rgb(theme.text_primary)))
            .active(|s| s.opacity(0.78))
            .on_hover(|_, window, _| window.refresh())
            .on_click(move |_: &ClickEvent, window, cx| on_open_projects(window, cx))
            .child(glass_pill_surface(
                theme.window_bg_opaque,
                projects_style,
                theme,
                true,
            ))
            .child(div().relative().whitespace_nowrap().child("Projects"))
    });

    let settings_style = if props.themes_open {
        GlassPillStyle::ToolbarActive
    } else {
        GlassPillStyle::ToolbarSubtle
    };
    let settings_ink = glass_pill_ink(theme.window_bg_opaque, settings_style, theme);
    let settings_btn = div()
        .id("titlebar-settings-btn")
        .debug_selector(|| "titlebar-settings-btn".to_string())
        .relative()
        .overflow_hidden()
        .h(px(PILL_HEIGHT_TOOLBAR))
        .px(px(14.0))
        .rounded_full()
        .cursor_pointer()
        .flex()
        .items_center()
        .justify_center()
        .font_family(FONT_UI_FAMILY)
        .text_size(px(12.5))
        .font_weight(FontWeight::BOLD)
        .text_color(settings_ink)
        .active(|s| s.opacity(0.78))
        .on_hover(|_, window, _| window.refresh())
        .on_click(move |_: &ClickEvent, window, cx| on_toggle_themes(window, cx))
        .child(glass_pill_surface(
            theme.window_bg_opaque,
            settings_style,
            theme,
            true,
        ))
        .child(div().relative().whitespace_nowrap().child("Settings"));

    let custom_controls = platform::uses_custom_window_controls().then(|| {
        div()
            .flex()
            .items_center()
            .gap(px(6.0))
            .ml(px(6.0))
            .child(
                div()
                    .id("win-ctrl-min")
                    .w(px(28.0))
                    .h(px(28.0))
                    .rounded(px(8.0))
                    .cursor_pointer()
                    .window_control_area(WindowControlArea::Min)
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(13.0))
                    .text_color(rgb(theme.text_secondary))
                    .hover(|s| s.bg(rgba(theme.control_hover_bg)))
                    .active(|s| s.opacity(0.76))
                    .on_click(|_, window, _| window.minimize_window())
                    .child("-"),
            )
            .child(
                div()
                    .id("win-ctrl-max")
                    .w(px(28.0))
                    .h(px(28.0))
                    .rounded(px(8.0))
                    .cursor_pointer()
                    .window_control_area(WindowControlArea::Max)
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(13.0))
                    .text_color(rgb(theme.text_secondary))
                    .hover(|s| s.bg(rgba(theme.control_hover_bg)))
                    .active(|s| s.opacity(0.76))
                    .on_click(|_, window, _| window.zoom_window())
                    .child("+"),
            )
            .child(
                div()
                    .id("win-ctrl-close")
                    .w(px(28.0))
                    .h(px(28.0))
                    .rounded(px(8.0))
                    .cursor_pointer()
                    .window_control_area(WindowControlArea::Close)
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(13.0))
                    .text_color(rgb(theme.text_secondary))
                    .hover(|s| s.bg(rgb(theme.accent_danger)).text_color(rgb(0xFFFFFF)))
                    .active(|s| s.opacity(0.76))
                    .on_click(|_, window, _| window.remove_window())
                    .child("x"),
            )
    });

    div()
        .h(px(52.0))
        .w_full()
        .flex_shrink_0()
        .bg(rgb(theme.window_bg_opaque))
        .flex()
        .items_center()
        .child(
            // Left wing: exact 50% share outside the centered nav pill (including
            // the macOS traffic-light inset) so the nav pill sits at the true
            // window center and NEVER shifts across tabs or subtitles.
            div()
                .flex_1()
                .min_w_0()
                .pl(leading_inset)
                .h_full()
                .flex()
                .items_center()
                .children(history_capsule)
                .child(brand_block),
        )
        .child(
            div()
                .flex_shrink_0()
                .flex()
                .items_center()
                .children(tabs_capsule),
        )
        .child(
            // Right wing: symmetric 50% share keeping right controls anchored
            // and the center capsule locked to the mathematical window center.
            div()
                .flex_1()
                .min_w_0()
                .pr(px(16.0))
                .h_full()
                .flex()
                .items_center()
                .justify_end()
                .child(
                    div()
                        .flex_1()
                        .min_w(px(8.0))
                        .h_full()
                        .window_control_area(WindowControlArea::Drag),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .child(agent_pill)
                        .children(find_btn)
                        .children(projects_btn)
                        .child(settings_btn)
                        .children(custom_controls),
                ),
        )
        .into_any_element()
}

/// Renders the hover-expanding Liquid Glass agent logo pill.
fn render_agent_pill(
    props: &ToolbarProps<'_>,
    on_open_agent_settings: ToolbarCallback,
    on_agent_hover: ToolbarHoverCallback,
    window: &mut Window,
    cx: &mut gpui::App,
) -> AnyElement {
    let theme = props.theme;
    let snapshot = props.agent_snapshot;
    let hovered = props.agent_hovered;
    let active_open = props.agent_settings_open;
    let reduce_motion = platform::reduce_motion_enabled();

    let logo = render_agent_logo_animated(
        snapshot.active_brand,
        snapshot.active_state,
        props.agent_shine_gen,
        theme,
        18.0,
        window,
        cx,
    );

    // Only expand inline when the right wing has comfortable breathing room
    // between the centered tab capsule and the right control cluster (accounting
    // for client-side `- + x` window controls on Linux/Windows):
    // - >= full_threshold (or no project open, so no center tabs): full "brand · status"
    // - short_threshold..full_threshold: concise status word ("connected", "working", "ready", "not connected")
    // - < short_threshold: keep compact icon pill so hover never collides with the tabs capsule.
    let has_project = props.project_name.is_some();
    let controls_reserve = if platform::uses_custom_window_controls() {
        110.0
    } else {
        0.0
    };
    let full_threshold = 1440.0 + controls_reserve;
    let short_threshold = 1240.0 + controls_reserve;
    let (label, target_label_w) = if !has_project || props.window_width >= full_threshold {
        let full = snapshot.hover_label();
        let w = (full.chars().count() as f32 * 6.9 + 12.0).ceil();
        (full, w)
    } else if props.window_width >= short_threshold {
        let short = snapshot.active_state.status_word().to_string();
        let w = (short.chars().count() as f32 * 6.3 + 10.0).ceil();
        (short, w)
    } else {
        (String::new(), 0.0)
    };

    let label_el: AnyElement = if reduce_motion || props.agent_hover_gen == 0 {
        let width = if hovered { target_label_w } else { 0.0 };
        let opacity = if hovered { 1.0 } else { 0.0 };
        div()
            .w(px(width))
            .opacity(opacity)
            .overflow_hidden()
            .whitespace_nowrap()
            .flex()
            .items_center()
            .child(
                div()
                    .pl(px(7.0))
                    .pr(px(3.0))
                    .font_family(FONT_UI_FAMILY)
                    .text_size(px(11.5))
                    .text_color(rgb(theme.text_secondary))
                    .child(label),
            )
            .into_any_element()
    } else {
        let (from_w, to_w) = if hovered {
            (0.0, target_label_w)
        } else {
            (target_label_w, 0.0)
        };
        let (from_a, to_a) = if hovered { (0.0, 1.0) } else { (1.0, 0.0) };
        let anim_id = SharedString::from(format!("toolbar-agent-label-{}", props.agent_hover_gen));
        div()
            .w(px(to_w))
            .opacity(to_a)
            .overflow_hidden()
            .whitespace_nowrap()
            .flex()
            .items_center()
            .child(
                div()
                    .pl(px(7.0))
                    .pr(px(3.0))
                    .font_family(FONT_UI_FAMILY)
                    .text_size(px(11.5))
                    .text_color(rgb(theme.text_secondary))
                    .child(label),
            )
            .with_animation(anim_id, ease_out_anim(AGENT_PILL_HOVER_MS), move |el, t| {
                el.w(px(lerp(from_w, to_w, t)))
                    .opacity(lerp(from_a, to_a, t))
            })
            .into_any_element()
    };

    let agent_style = if active_open || hovered {
        GlassPillStyle::ToolbarActive
    } else {
        GlassPillStyle::ToolbarSubtle
    };
    div()
        .id("toolbar-agent-pill")
        .debug_selector(|| "toolbar-agent-pill".to_string())
        .relative()
        .overflow_hidden()
        .h(px(PILL_HEIGHT_TOOLBAR))
        .min_w(px(PILL_HEIGHT_TOOLBAR))
        .px(px(7.0))
        .rounded_full()
        .cursor_pointer()
        .active(|s| s.opacity(0.78))
        .flex()
        .items_center()
        .justify_center()
        .on_hover(move |is_hovered, window, cx| on_agent_hover(*is_hovered, window, cx))
        .on_click(move |_: &ClickEvent, window, cx| on_open_agent_settings(window, cx))
        .child(glass_pill_surface(
            theme.window_bg_opaque,
            agent_style,
            theme,
            false,
        ))
        .child(
            div()
                .relative()
                .flex()
                .items_center()
                .child(logo)
                .child(label_el),
        )
        .into_any_element()
}

/// Truncates long project or folder names with a crisp trailing `…` ellipsis so
/// titlebar labels never clip abruptly mid-letter.
fn truncate_with_ellipsis(text: &str, max_chars: usize) -> String {
    let count = text.chars().count();
    if count <= max_chars || max_chars <= 1 {
        return text.to_string();
    }
    let mut out: String = text.chars().take(max_chars - 1).collect();
    out.push('…');
    out
}

/// Paints a crisp 2-segment vector chevron for back/forward history buttons.
fn render_chevron(pointing_left: bool, color: u32) -> AnyElement {
    canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            let cx = bounds.origin.x + bounds.size.width * 0.5;
            let cy = bounds.origin.y + bounds.size.height * 0.5;
            let dx = px(2.5);
            let dy = px(4.5);
            let mut builder = PathBuilder::stroke(px(1.5));
            if pointing_left {
                builder.move_to(point(cx + dx, cy - dy));
                builder.line_to(point(cx - dx, cy));
                builder.line_to(point(cx + dx, cy + dy));
            } else {
                builder.move_to(point(cx - dx, cy - dy));
                builder.line_to(point(cx + dx, cy));
                builder.line_to(point(cx - dx, cy + dy));
            }
            if let Ok(path) = builder.build() {
                window.paint_path(path, rgb(color));
            }
        },
    )
    .w(px(12.0))
    .h(px(12.0))
    .into_any_element()
}

/// The small und mark: a "u" in JetBrains Mono and a block cursor in the
/// theme's accent, 18 px tall. An SVG draws in one color, so the cursor is a
/// div. Sizes come from the outline in und-mark.svg.
fn und_mark(theme: &ThemeTokens) -> gpui::Div {
    div()
        .debug_selector(|| "toolbar-brand-mark".to_string())
        .w(px(25.0))
        .h(px(18.0))
        .flex_shrink_0()
        .flex()
        .items_end()
        .gap(px(3.9))
        .child(
            svg()
                .path(UND_MARK)
                .flex_shrink_0()
                .w(px(10.5))
                .h(px(12.6))
                .text_color(rgb(theme.text_primary)),
        )
        .child(
            div()
                .flex_shrink_0()
                .w(px(10.6))
                .h(px(17.7))
                .rounded(px(0.5))
                .bg(rgb(theme.accent_primary)),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn truncate_with_ellipsis_keeps_short_names_and_adds_crisp_ellipsis() {
        assert_eq!(truncate_with_ellipsis("und", 32), "und");
        assert_eq!(
            truncate_with_ellipsis("UnderstandAnythingPrototype-work", 32),
            "UnderstandAnythingPrototype-work"
        );
        assert_eq!(
            truncate_with_ellipsis("UnderstandAnythingPrototype-work", 19),
            "UnderstandAnything…"
        );
    }
}
