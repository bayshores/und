//! Multi-section Settings overlay replacing the single stuffed Themes dropdown.
//!
//! Compact rounded two-pane layout (`600px` wide, height sized to content up to
//! `500px` max, `140px` left nav rail with gliding pill highlight) split into
//! 3 lowercase sections: `themes`, `ai & agents`, and `general`. Every control
//! applies immediately with no Save/Cancel footer.

mod actions;
mod agents;
mod general;
#[cfg(test)]
mod tests;
mod themes;

use gpui::prelude::FluentBuilder;
use gpui::{
    div, point, px, rgb, rgba, AnimationExt, BoxShadow, ClickEvent, Context, FontWeight,
    InteractiveElement, IntoElement, ParentElement, Render, SharedString, Stateful,
    StatefulInteractiveElement, Styled, Window,
};

use crate::anim::{ease_out_anim, lerp, TAB_PILL_MS};
use crate::assets::FONT_UI_FAMILY;
use crate::cli_tool;
use crate::theme::{ThemeStore, ThemeTokens};
use crate::views::agent_logo::{resolve_agent_snapshot, AgentSnapshot, AgentStatusInputs};
use crate::views::glass::{
    animated_glass_switch, glass_panel, glass_pill, glass_pill_ink, glass_pill_surface,
    setting_row, AnimatedSwitchOption, GlassPillStyle, GlassSurfaceTone, SwitchClickHandler,
    SwitchGlideState, PILL_HEIGHT_SWITCH, POPOVER_RADIUS, SETTING_ROW_PX,
};
use crate::views::welcome::agent_view;

pub use actions::{PanelKey, Pick};

/// Swatches per row in the Themes section grid.
pub(super) const SWATCHES_PER_ROW: usize = 3;
const SETTINGS_CARD_WIDTH: f32 = 600.0;
const NAV_RAIL_WIDTH: f32 = 140.0;
const NAV_ITEM_HEIGHT: f32 = 32.0;
const NAV_ITEM_GAP: f32 = 4.0;
const NAV_RAIL_TOP_PAD: f32 = 10.0;

/// Sections available in the Settings left navigation rail.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum SettingsSection {
    #[default]
    Themes,
    Agents,
    General,
}

impl SettingsSection {
    pub const ALL: [Self; 3] = [Self::Themes, Self::Agents, Self::General];

    pub fn label(self) -> &'static str {
        match self {
            Self::Themes => "themes",
            Self::Agents => "ai & agents",
            Self::General => "general",
        }
    }

    pub fn id(self) -> &'static str {
        match self {
            Self::Themes => "settings-nav-themes",
            Self::Agents => "settings-nav-agents",
            Self::General => "settings-nav-general",
        }
    }

    pub fn index(self) -> usize {
        match self {
            Self::Themes => 0,
            Self::Agents => 1,
            Self::General => 2,
        }
    }

    fn pill_top(self) -> f32 {
        NAV_RAIL_TOP_PAD + self.index() as f32 * (NAV_ITEM_HEIGHT + NAV_ITEM_GAP)
    }
}

/// Floating multi-section Settings overlay (`Themes`, `AI & Agents`, `General`).
pub struct SettingsPopover {
    pub(super) section: SettingsSection,
    prev_section: SettingsSection,
    section_change_gen: u64,
    pub(super) status_message: Option<(bool, String)>,
    /// Concise 1-line inline setup note inside `ai & agents` when user clicks `Set up`.
    pub(super) agent_note: Option<String>,
    /// Latest snapshot pushed from `ShellWindow` (includes live work/trail state).
    pub(super) live_snapshot: Option<AgentSnapshot>,
    /// The choice the keyboard stands on while arrow/Tab keys are in use.
    pub(super) cursor: Option<Pick>,
    /// Where the mouse was last seen over the panel.
    mouse_at: Option<gpui::Point<gpui::Pixels>>,
    /// Brief "Copied" confirmation on the command line tool's Copy button.
    pub(super) cli_copied: bool,
    /// Per-switch gliding indicator state across all 7 Settings segmented switches.
    pub(super) switch_glides: SwitchGlideState,
}

impl SettingsPopover {
    pub fn new() -> Self {
        Self::in_section(SettingsSection::Themes)
    }

    pub fn in_section(section: SettingsSection) -> Self {
        Self {
            section,
            prev_section: section,
            section_change_gen: 0,
            status_message: None,
            agent_note: None,
            live_snapshot: None,
            cursor: None,
            mouse_at: None,
            cli_copied: false,
            switch_glides: SwitchGlideState::default(),
        }
    }

    pub fn active_section(&self) -> SettingsSection {
        self.section
    }

    pub fn set_section(&mut self, section: SettingsSection, cx: &mut Context<Self>) {
        if self.section != section {
            self.prev_section = self.section;
            self.section = section;
            self.section_change_gen = self.section_change_gen.wrapping_add(1);
            self.agent_note = None;
            if section == SettingsSection::Agents {
                agent_view::refresh_agents(cx);
            } else if section == SettingsSection::General {
                cli_tool::refresh(cx);
            }
            cx.notify();
        }
    }

    /// Updates the live agent snapshot from `ShellWindow` so the `ai & agents`
    /// section reflects live in-app work and `AgentTrail` activity.
    pub fn sync_agent_snapshot(&mut self, snapshot: AgentSnapshot) {
        self.live_snapshot = Some(snapshot);
    }

    /// Returns the live snapshot pushed from `ShellWindow`, or resolves a
    /// standalone snapshot directly from globals when rendered on its own.
    pub(super) fn snapshot(&self, cx: &Context<Self>) -> AgentSnapshot {
        if let Some(live) = &self.live_snapshot {
            return live.clone();
        }
        let settings = &cx.global::<ThemeStore>().settings;
        let found = agent_view::found_agents(cx);
        let env = agent_view::agent_environment(cx);
        resolve_agent_snapshot(
            settings,
            &AgentStatusInputs {
                found,
                antigravity_installed: env.antigravity_installed,
                mcp_configured: env.mcp_configured,
                live_sessions: &env.live_sessions,
                ..Default::default()
            },
        )
    }

    /// The choice the keyboard stands on, if the keys are in use.
    #[cfg(test)]
    pub fn cursor(&self) -> Option<&Pick> {
        self.cursor.as_ref()
    }

    /// The keyboard leaves the panel when it closes.
    pub fn forget_cursor(&mut self) {
        self.cursor = None;
        self.cli_copied = false;
        self.agent_note = None;
    }

    /// The focus ring around the choice the keyboard stands on.
    pub(super) fn ring(&self, pick: &Pick, theme: &ThemeTokens) -> Vec<BoxShadow> {
        if self.cursor.as_ref() != Some(pick) {
            return Vec::new();
        }
        vec![BoxShadow {
            color: theme.active_ring_color().into(),
            offset: point(px(0.0), px(0.0)),
            blur_radius: px(0.0),
            spread_radius: px(2.0),
        }]
    }

    /// Builds one segment option for an animated Settings switch with keyboard
    /// focus ring and immediate `Pick` click wiring.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn switch_option(
        &self,
        id: impl Into<SharedString>,
        label: impl Into<SharedString>,
        pick: Pick,
        locked: bool,
        debug_selector: Option<&'static str>,
        theme: &ThemeTokens,
        cx: &mut Context<Self>,
    ) -> AnimatedSwitchOption {
        let focus_ring = self.ring(&pick, theme);
        let on_click = (!locked).then(|| {
            Box::new(cx.listener(move |this, _: &ClickEvent, window, cx| {
                this.pick(pick.clone(), window, cx);
            })) as SwitchClickHandler
        });
        AnimatedSwitchOption {
            id: id.into(),
            label: label.into(),
            locked,
            debug_selector,
            focus_ring,
            on_click,
        }
    }

    /// Builds a compact Settings Liquid Glass action pill with focus ring,
    /// `debug_selector`, and immediate `Pick` dispatch.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn action_pill(
        &self,
        id: impl Into<SharedString>,
        label: impl Into<SharedString>,
        style: GlassPillStyle,
        pick: Pick,
        disabled: bool,
        surface_hex: u32,
        theme: &ThemeTokens,
        cx: &mut Context<Self>,
    ) -> Stateful<gpui::Div> {
        let id = id.into();
        let selector = id.to_string();
        glass_pill(id, label, style, PILL_HEIGHT_SWITCH, surface_hex, theme)
            .debug_selector(move || selector.clone())
            .shadow(self.ring(&pick, theme))
            .when(!disabled, |el| {
                el.on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    this.pick(pick.clone(), window, cx);
                }))
            })
    }

    /// Reusable animated Liquid Glass segmented switch synced with this popover's glide state.
    pub(super) fn animated_switch(
        &mut self,
        track_debug_name: &'static str,
        options: Vec<AnimatedSwitchOption>,
        selected: Option<usize>,
        pad_x: f32,
        theme: &ThemeTokens,
        window: &Window,
    ) -> gpui::Div {
        let (prev_selected, change_gen) = self.switch_glides.sync(track_debug_name, selected);
        animated_glass_switch(
            track_debug_name,
            options,
            selected,
            prev_selected,
            change_gen,
            pad_x,
            theme.popover_bg,
            theme,
            window,
        )
    }

    /// Single-line hairline row: lowercase label on the left, animated Liquid Glass switch on the right.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn animated_switch_row(
        &mut self,
        debug_name: &'static str,
        track_debug_name: &'static str,
        label: String,
        options: Vec<AnimatedSwitchOption>,
        selected: Option<usize>,
        theme: &ThemeTokens,
        window: &Window,
    ) -> gpui::Div {
        let control =
            self.animated_switch(track_debug_name, options, selected, 10.0, theme, window);
        setting_row(debug_name, label, control, theme)
    }

    fn render_nav_rail(&self, theme: &ThemeTokens, cx: &mut Context<Self>) -> gpui::Div {
        let from_y = self.prev_section.pill_top();
        let to_y = self.section.pill_top();
        let pill_anim_id =
            SharedString::from(format!("settings-nav-pill-{}", self.section_change_gen));

        let gliding_pill = div()
            .debug_selector(|| "settings-nav-indicator".to_string())
            .absolute()
            .left(px(10.0))
            .right(px(10.0))
            .top(px(to_y))
            .h(px(NAV_ITEM_HEIGHT))
            .overflow_hidden()
            .rounded_full()
            .child(glass_pill_surface(
                theme.popover_bg,
                GlassPillStyle::Chosen,
                theme,
                false,
            ))
            .with_animation(pill_anim_id, ease_out_anim(TAB_PILL_MS), move |el, t| {
                el.top(px(lerp(from_y, to_y, t)))
            });

        let active_nav_ink = glass_pill_ink(theme.popover_bg, GlassPillStyle::Chosen, theme);
        let nav_items = SettingsSection::ALL.into_iter().map(|section| {
            let selected = section == self.section;
            let id_str = section.id();
            div()
                .id(SharedString::from(id_str))
                .debug_selector(move || id_str.to_string())
                .w_full()
                .h(px(NAV_ITEM_HEIGHT))
                .px(px(12.0))
                .rounded_full()
                .cursor_pointer()
                .flex()
                .items_center()
                .font_family(FONT_UI_FAMILY)
                .text_size(px(12.5))
                .font_weight(if selected {
                    FontWeight::BOLD
                } else {
                    FontWeight::NORMAL
                })
                .text_color(if selected {
                    active_nav_ink
                } else {
                    rgb(theme.text_secondary).into()
                })
                .when(!selected, |el| {
                    el.hover(|s| {
                        s.bg(rgba(theme.control_hover_bg))
                            .text_color(rgb(theme.text_primary))
                    })
                })
                .active(|s| s.opacity(0.86))
                .shadow(self.ring(&Pick::Section(section), theme))
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    this.pick(Pick::Section(section), window, cx);
                }))
                .child(section.label())
        });

        div()
            .relative()
            .w(px(NAV_RAIL_WIDTH))
            .flex_shrink_0()
            .border_r_1()
            .border_color(rgba(theme.border_subtle))
            .p(px(NAV_RAIL_TOP_PAD))
            .flex()
            .flex_col()
            .child(gliding_pill)
            .child(
                div()
                    .relative()
                    .flex()
                    .flex_col()
                    .gap(px(NAV_ITEM_GAP))
                    .children(nav_items),
            )
    }
}

/// Shared Settings section header row (bold lowercase title + right-aligned control).
pub(super) fn section_header(
    title: &'static str,
    trailing: impl IntoElement,
    theme: &ThemeTokens,
) -> gpui::Div {
    div()
        .flex_shrink_0()
        .px(px(SETTING_ROW_PX))
        .pt(px(14.0))
        .pb(px(12.0))
        .flex()
        .items_center()
        .justify_between()
        .gap(px(10.0))
        .child(
            div()
                .font_family(FONT_UI_FAMILY)
                .text_size(px(14.5))
                .font_weight(FontWeight::BOLD)
                .text_color(rgb(theme.text_primary))
                .child(title),
        )
        .child(trailing)
}

/// Shared inline status/error/setup note aligned to `SETTING_ROW_PX`.
pub(super) fn inline_note(
    text: impl Into<SharedString>,
    color_hex: u32,
    text_size: f32,
) -> gpui::Div {
    div()
        .flex_shrink_0()
        .px(px(SETTING_ROW_PX))
        .pb(px(10.0))
        .font_family(FONT_UI_FAMILY)
        .text_size(px(text_size))
        .text_color(rgb(color_hex))
        .child(text.into())
}

impl Default for SettingsPopover {
    fn default() -> Self {
        Self::new()
    }
}

impl Render for SettingsPopover {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let viewport_cap = (window.viewport_size().height - px(68.0)).max(px(240.0));
        let max_height = viewport_cap.min(px(500.0));
        let theme = cx.global::<ThemeStore>().active.clone();

        let content = match self.section {
            SettingsSection::Themes => themes::render_themes_section(self, &theme, window, cx),
            SettingsSection::Agents => agents::render_agents_section(self, &theme, window, cx),
            SettingsSection::General => general::render_general_section(self, &theme, window, cx),
        };

        glass_panel(
            &theme,
            theme.popover_bg,
            POPOVER_RADIUS,
            GlassSurfaceTone::Popover,
        )
        .id("themes-popover-card")
        .debug_selector(|| "settings-card".to_string())
        .w(px(SETTINGS_CARD_WIDTH))
        .max_h(max_height)
        .flex()
        .flex_row()
        .on_mouse_move(cx.listener(|this, event: &gpui::MouseMoveEvent, _, cx| {
            let moved = this.mouse_at.is_none_or(|at| {
                (f32::from(at.x) - f32::from(event.position.x)).abs() > 1.0
                    || (f32::from(at.y) - f32::from(event.position.y)).abs() > 1.0
            });
            this.mouse_at = Some(event.position);
            if moved && this.cursor.is_some() {
                this.cursor = None;
                cx.notify();
            }
        }))
        // Consume clicks and scroll wheel inside the popover so backdrop/canvas never receive them.
        .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| {
            cx.stop_propagation();
        })
        .on_scroll_wheel(|_, _, cx| {
            cx.stop_propagation();
        })
        .child(self.render_nav_rail(&theme, cx))
        .child(
            div()
                .id("settings-content-scroll")
                .debug_selector(|| "settings-content-scroll".to_string())
                .flex_1()
                .min_w_0()
                .max_h(max_height)
                .overflow_y_scroll()
                .flex()
                .flex_col()
                .child(div().w_full().pb(px(10.0)).flex().flex_col().child(content)),
        )
    }
}
