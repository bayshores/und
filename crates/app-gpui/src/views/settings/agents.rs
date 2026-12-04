//! `ai & agents` section of the Settings overlay.
//!
//! Follows the Luma / Height / Devin pattern:
//! - Pinned active/connected agent header with real brand logo + `Check again` button.
//! - Single hairline-divided list for Claude Code, Codex, and Antigravity
//!   (real brand logos, live status word, sentence-case action pill).
//! - Hairline rows below for `spend limit` and `custom command`.

use gpui::prelude::FluentBuilder;
use gpui::{
    div, px, rgb, rgba, AnyElement, ClickEvent, Context, FontWeight, InteractiveElement,
    IntoElement, ParentElement, SharedString, StatefulInteractiveElement, Styled, Window,
};

use crate::assets::FONT_UI_FAMILY;
use crate::theme::{AgentChoice, SpendRule, ThemeStore, ThemeTokens};
use crate::views::agent_logo::{render_agent_logo_static, AgentBadgeState, AgentOverviewRow};
use crate::views::glass::{
    glass_card, glass_pill, setting_row, AnimatedSwitchOption, GlassPillStyle, CARD_RADIUS,
    PILL_HEIGHT_SWITCH, SETTING_ROW_PX,
};
use crate::views::welcome::agent_view;

use super::{Pick, SettingsPopover};

pub(super) fn render_agents_section(
    popover: &mut SettingsPopover,
    theme: &ThemeTokens,
    window: &mut Window,
    cx: &mut Context<SettingsPopover>,
) -> AnyElement {
    let snapshot = popover.snapshot(cx);
    let settings = cx.global::<ThemeStore>().settings.clone();
    let refreshing = agent_view::agents_refreshing();
    let agent_is_off = matches!(settings.agent, AgentChoice::Off);

    let check_again_btn = glass_pill(
        "settings-agents-refresh",
        if refreshing {
            "Checking…"
        } else {
            "Check again"
        },
        if refreshing {
            GlassPillStyle::Idle
        } else {
            GlassPillStyle::Quiet
        },
        PILL_HEIGHT_SWITCH,
        theme.popover_bg,
        theme,
    )
    .debug_selector(|| "settings-agents-refresh".to_string())
    .shadow(popover.ring(&Pick::AgentRefresh, theme))
    .when(!refreshing, |el| {
        el.on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
            this.pick(Pick::AgentRefresh, window, cx);
        }))
    });

    // Clean section header matching `themes` and `general` (no repeated brand/status
    // above the hairline brand list immediately below).
    let section_header = div()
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
                .child("coding agents"),
        )
        .child(check_again_btn);

    // Single hairline-divided Liquid Glass card for Claude Code, Codex, and Antigravity.
    let agent_rows: Vec<AnyElement> = snapshot
        .rows
        .iter()
        .enumerate()
        .map(|(idx, row)| render_brand_row(popover, row, idx > 0, theme, window, cx))
        .collect();

    let grouped_list = glass_card(theme, theme.surface_primary, CARD_RADIUS)
        .flex_shrink_0()
        .mx(px(SETTING_ROW_PX))
        .mb(px(10.0))
        .flex()
        .flex_col()
        .children(agent_rows);

    // Spend limit row.
    let spend_choices = [
        ("spend-once", "Ask once", SpendRule::AskOncePerProject),
        ("spend-every", "Every time", SpendRule::AskEveryTime),
        ("spend-go", "Go ahead", SpendRule::GoAhead),
    ];
    let spend_selected = (!agent_is_off)
        .then(|| {
            spend_choices
                .iter()
                .position(|(_, _, rule)| settings.spend == *rule)
        })
        .flatten();
    let spend_options: Vec<AnimatedSwitchOption> = spend_choices
        .into_iter()
        .map(|(id, label, rule)| AnimatedSwitchOption {
            id: SharedString::from(id),
            label: SharedString::from(label),
            locked: agent_is_off,
            debug_selector: None,
            focus_ring: popover.ring(&Pick::Spend(rule), theme),
            on_click: (!agent_is_off).then(|| {
                Box::new(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    this.pick(Pick::Spend(rule), window, cx);
                })) as Box<dyn Fn(&ClickEvent, &mut Window, &mut gpui::App)>
            }),
        })
        .collect();

    // Custom command + Turn AI off controls as two unambiguous standalone
    // Liquid Glass action pills (avoiding an empty 0-of-2 segmented track
    // whenever a built-in coding agent above is active).
    let custom_label = match &settings.agent {
        AgentChoice::Command(words) => words
            .first()
            .map(|p| p.rsplit(['/', '\\']).next().unwrap_or(p).to_string())
            .unwrap_or_else(|| "Custom".to_string()),
        _ => "Choose…".to_string(),
    };
    let custom_selected = matches!(settings.agent, AgentChoice::Command(_));
    let custom_pill = glass_pill(
        "agent-custom-cmd",
        custom_label,
        if custom_selected {
            GlassPillStyle::Chosen
        } else {
            GlassPillStyle::Quiet
        },
        PILL_HEIGHT_SWITCH,
        theme.popover_bg,
        theme,
    )
    .debug_selector(|| "agent-custom-cmd".to_string())
    .shadow(popover.ring(&Pick::Agent, theme))
    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
        this.pick(Pick::Agent, window, cx);
    }));

    let off_label = if agent_is_off {
        "AI is off"
    } else {
        "Turn AI off"
    };
    let off_pill = glass_pill(
        "agent-off-btn",
        off_label,
        if agent_is_off {
            GlassPillStyle::Chosen
        } else {
            GlassPillStyle::Quiet
        },
        PILL_HEIGHT_SWITCH,
        theme.popover_bg,
        theme,
    )
    .debug_selector(|| "agent-off-btn".to_string())
    .shadow(popover.ring(&Pick::AgentOff, theme))
    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
        this.pick(Pick::AgentOff, window, cx);
    }));

    let agent_controls = div()
        .debug_selector(|| "settings-switch-track-agent".to_string())
        .flex_shrink_0()
        .flex()
        .items_center()
        .gap(px(8.0))
        .child(custom_pill)
        .child(off_pill);

    div()
        .flex()
        .flex_col()
        .child(section_header)
        .child(grouped_list)
        .when_some(popover.agent_note.as_ref(), |el, note| {
            el.child(
                div()
                    .flex_shrink_0()
                    .px(px(SETTING_ROW_PX))
                    .pb(px(10.0))
                    .font_family(FONT_UI_FAMILY)
                    .text_size(px(11.5))
                    .text_color(rgb(theme.text_secondary))
                    .child(note.clone()),
            )
        })
        .child(popover.animated_switch_row(
            "settings-row-spend",
            "settings-switch-track-spend",
            "spend limit".to_string(),
            spend_options,
            spend_selected,
            theme,
            window,
        ))
        .child(setting_row(
            "settings-row-agent",
            "custom command",
            agent_controls,
            theme,
        ))
        .into_any_element()
}

fn render_brand_row(
    popover: &SettingsPopover,
    row: &AgentOverviewRow,
    with_top_hairline: bool,
    theme: &ThemeTokens,
    window: &mut Window,
    cx: &mut Context<SettingsPopover>,
) -> AnyElement {
    let brand = row.brand;
    let logo = render_agent_logo_static(brand, row.state, theme, 18.0, window, cx);
    let live_mcp_active = !row.can_run_in_app
        && matches!(
            row.state,
            AgentBadgeState::Connected | AgentBadgeState::Working
        );
    let highlighted = row.is_selected || live_mcp_active;
    let action_label = if highlighted {
        "Active"
    } else if row.installed && row.can_run_in_app {
        "Use"
    } else if !row.can_run_in_app && row.mcp_configured {
        "MCP"
    } else {
        "Set up"
    };
    let status_word = if action_label == "Set up" && row.state == AgentBadgeState::Ready {
        "needs setup"
    } else {
        row.state.status_word()
    };
    let action_id = SharedString::from(format!("agent-brand-action-{}", brand.id()));
    let pill = glass_pill(
        action_id,
        action_label,
        if highlighted {
            GlassPillStyle::Chosen
        } else {
            GlassPillStyle::Quiet
        },
        PILL_HEIGHT_SWITCH,
        theme.surface_primary,
        theme,
    )
    .debug_selector(move || format!("agent-brand-action-{}", brand.id()))
    .shadow(popover.ring(&Pick::AgentBrand(brand), theme))
    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
        this.pick(Pick::AgentBrand(brand), window, cx);
    }));

    div()
        .id(SharedString::from(format!(
            "agent-brand-row-{}",
            brand.id()
        )))
        .debug_selector(move || format!("agent-brand-row-{}", brand.id()))
        .h(px(44.0))
        .px(px(12.0))
        .when(with_top_hairline, |el| {
            el.border_t_1().border_color(rgba(theme.border_subtle))
        })
        .flex()
        .items_center()
        .justify_between()
        .gap(px(8.0))
        .child(
            div()
                .min_w_0()
                .flex_1()
                .flex()
                .items_center()
                .gap(px(9.0))
                .child(logo)
                .child(
                    div()
                        .font_family(FONT_UI_FAMILY)
                        .text_size(px(12.5))
                        .font_weight(if row.is_selected {
                            FontWeight::BOLD
                        } else {
                            FontWeight::NORMAL
                        })
                        .text_color(rgb(theme.text_primary))
                        .child(brand.display_name()),
                )
                .child(
                    div()
                        .font_family(FONT_UI_FAMILY)
                        .text_size(px(11.5))
                        .text_color(rgb(status_color(row.state, theme)))
                        .child(status_word),
                ),
        )
        .child(pill)
        .into_any_element()
}

fn status_color(state: AgentBadgeState, theme: &ThemeTokens) -> u32 {
    match state {
        AgentBadgeState::Connected | AgentBadgeState::Working => theme.accent_success,
        AgentBadgeState::Ready => theme.text_secondary,
        AgentBadgeState::Disconnected => theme.text_muted,
    }
}
