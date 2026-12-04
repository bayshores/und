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

pub type ToolbarCallback = Box<dyn Fn(&mut Window, &mut gpui::App)>;
pub type TabSelectCallback = Box<dyn Fn(ActiveTab, &mut Window, &mut gpui::App)>;

/// Callbacks wired from `ShellWindow` into the top toolbar.
pub struct ToolbarActions {
    pub on_back: ToolbarCallback,
    pub on_forward: ToolbarCallback,
    pub on_select_tab: TabSelectCallback,
    pub on_open_search: ToolbarCallback,
    pub on_open_projects: ToolbarCallback,
    pub on_toggle_themes: ToolbarCallback,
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
    pub search_open: bool,
    pub compact_width: bool,
}

/// Renders the exact 52px cross-platform titlebar.
pub fn render_toolbar(props: ToolbarProps<'_>, actions: ToolbarActions) -> AnyElement {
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
            .h(px(32.0))
            .px(px(3.0))
            .mr(px(10.0))
            .rounded_full()
            .bg(rgba(theme.control_bg))
            .border_1()
            .border_color(rgba(theme.border_subtle))
            .flex()
            .items_center()
            .gap(px(2.0))
            .child(back_btn)
            .child(fwd_btn)
    });

    // Lone broad-pen `u` mark plus repo name and active folder path (never duplicate "und" text).
    let brand_max_w = if props.compact_width {
        px(150.0)
    } else {
        px(230.0)
    };
    let brand_block = match props.project_name {
        Some(name) => div()
            .h_full()
            .flex()
            .items_center()
            .gap(px(9.0))
            .window_control_area(WindowControlArea::Drag)
            .child(und_mark(theme))
            .child(
                div()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .justify_center()
                    .child(
                        div()
                            .max_w(brand_max_w)
                            .truncate()
                            .font_family(FONT_UI_FAMILY)
                            .text_size(px(13.0))
                            .font_weight(FontWeight::BOLD)
                            .line_height(px(16.0))
                            .text_color(rgb(theme.text_primary))
                            .child(name.to_string()),
                    )
                    .children(props.folder_subtitle.map(|sub| {
                        div()
                            .max_w(brand_max_w)
                            .truncate()
                            .font_family(FONT_MONO_FAMILY)
                            .text_size(px(11.0))
                            .line_height(px(14.0))
                            .text_color(rgb(theme.text_muted))
                            .child(sub.to_string())
                    })),
            ),
        None => div()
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
        let pill_bg = rgba(theme.control_active_bg);
        let pill_border = rgba(theme.border_strong);

        let gliding_pill = div()
            .absolute()
            .top(px(3.0))
            .left(px(to_x))
            .w(px(TOOLBAR_TAB_WIDTH))
            .h(px(26.0))
            .rounded_full()
            .bg(pill_bg)
            .border_1()
            .border_color(pill_border)
            .with_animation(pill_anim_id, ease_out_anim(TAB_PILL_MS), move |el, t| {
                el.left(px(lerp(from_x, to_x, t)))
            });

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
                        rgb(theme.text_primary)
                    } else {
                        rgb(theme.text_secondary)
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
            .h(px(34.0))
            .px(px(TOOLBAR_CAPSULE_PAD_X))
            .rounded_full()
            .bg(rgba(theme.control_bg))
            .border_1()
            .border_color(rgba(theme.border_subtle))
            .flex()
            .items_center()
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

    // Right-side Find pill trigger matching `wCzIU.png` and `EFPzU.png`.
    let find_btn = has_project.then(|| {
        let label = if props.compact_width {
            "Find"
        } else {
            "Find a file"
        };
        // The key that opens it, at the right end of the field.
        let key = (!props.compact_width).then(|| {
            div()
                .font_family(FONT_MONO_FAMILY)
                .text_size(px(11.0))
                .text_color(rgb(theme.text_muted))
                .child(if cfg!(target_os = "macos") {
                    "\u{2318}K"
                } else {
                    "Ctrl K"
                })
        });
        let min_w = if props.compact_width {
            px(64.0)
        } else {
            px(164.0)
        };
        let mut btn = div()
            .id("toolbar-find-btn")
            .h(px(32.0))
            .min_w(min_w)
            .px(px(13.0))
            .rounded_full()
            .cursor_pointer()
            .border_1()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(10.0))
            .font_family(FONT_UI_FAMILY)
            .text_size(px(12.5))
            .font_weight(FontWeight::NORMAL)
            .text_color(rgb(theme.text_secondary))
            .hover(|s| {
                s.bg(rgba(theme.control_hover_bg))
                    .text_color(rgb(theme.text_primary))
            })
            .active(|s| s.opacity(0.78))
            .on_click(move |_: &ClickEvent, window, cx| on_open_search(window, cx))
            .child(label)
            .children(key);
        if props.search_open {
            btn = btn
                .bg(rgba(theme.control_hover_bg))
                .border_color(rgba(theme.border_strong))
                .text_color(rgb(theme.text_primary));
        } else {
            btn = btn
                .bg(rgba(theme.control_bg))
                .border_color(rgba(theme.border_subtle));
        }
        btn
    });

    let projects_btn = has_project.then(|| {
        div()
            .id("toolbar-projects-btn")
            .h(px(32.0))
            .px(px(12.0))
            .rounded_full()
            .bg(rgba(theme.control_bg))
            .border_1()
            .border_color(rgba(theme.border_subtle))
            .cursor_pointer()
            .flex()
            .items_center()
            .justify_center()
            .font_family(FONT_UI_FAMILY)
            .text_size(px(12.5))
            .font_weight(FontWeight::NORMAL)
            .text_color(rgb(theme.text_secondary))
            .hover(|s| {
                s.bg(rgba(theme.control_hover_bg))
                    .text_color(rgb(theme.text_primary))
            })
            .active(|s| s.opacity(0.78))
            .on_click(move |_: &ClickEvent, window, cx| on_open_projects(window, cx))
            .child("Projects")
    });

    let mut themes_btn = div()
        .id("titlebar-themes-btn")
        .h(px(32.0))
        .px(px(14.0))
        .rounded_full()
        .cursor_pointer()
        .flex()
        .items_center()
        .justify_center()
        .font_family(FONT_UI_FAMILY)
        .text_size(px(12.5))
        .font_weight(FontWeight::BOLD)
        .text_color(rgb(theme.text_primary))
        .border_1()
        .hover(|s| s.bg(rgba(theme.control_hover_bg)))
        .active(|s| s.opacity(0.78))
        .on_click(move |_: &ClickEvent, window, cx| on_toggle_themes(window, cx))
        .child("Themes");

    if props.themes_open {
        themes_btn = themes_btn
            .bg(rgba(theme.control_hover_bg))
            .border_color(rgba(theme.border_strong));
    } else {
        themes_btn = themes_btn
            .bg(rgba(theme.control_bg))
            .border_color(rgba(theme.border_subtle));
    }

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
                .child(brand_block)
                .child(
                    div()
                        .flex_1()
                        .min_w(px(8.0))
                        .h_full()
                        .window_control_area(WindowControlArea::Drag),
                ),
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
                        .children(find_btn)
                        .children(projects_btn)
                        .child(themes_btn)
                        .children(custom_controls),
                ),
        )
        .into_any_element()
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
        .flex()
        .items_end()
        .gap(px(3.9))
        .flex_shrink_0()
        .child(
            svg()
                .path(UND_MARK)
                .w(px(10.5))
                .h(px(12.6))
                .text_color(rgb(theme.text_primary)),
        )
        .child(
            div()
                .w(px(10.6))
                .h(px(17.7))
                .rounded(px(0.5))
                .bg(rgb(theme.accent_primary)),
        )
}
