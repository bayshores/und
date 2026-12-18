//! `ai & agents` section of the Settings overlay.
//!
//! Follows the Luma / Height / Devin pattern:
//! - Clean section header with `Check again` button.
//! - Single hairline-divided list for Claude Code, Codex, and Antigravity
//!   (real brand logos, live status word, sentence-case action pill).
//! - Hairline rows below for `spend limit` and `custom command`.

use gpui::prelude::FluentBuilder;
use gpui::{
    div, px, rgb, rgba, AnyElement, Context, FontWeight, InteractiveElement, IntoElement,
    ParentElement, SharedString, Styled, Window,
};

use crate::assets::FONT_UI_FAMILY;
use crate::theme::{AgentChoice, SpendRule, ThemeStore, ThemeTokens};
use crate::views::agent_logo::{render_agent_logo_static, AgentBadgeState, AgentOverviewRow};
use crate::views::glass::{
    glass_card, setting_row, AnimatedSwitchOption, GlassPillStyle, CARD_RADIUS, SETTING_ROW_PX,
};
use crate::views::welcome::agent_view;

use super::{inline_note, section_header, Pick, SettingsPopover};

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

    let check_again_btn = popover.action_pill(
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
        Pick::AgentRefresh,
        refreshing,
        theme.popover_bg,
        theme,
        cx,
    );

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
        .map(|(id, label, rule)| {
            popover.switch_option(id, label, Pick::Spend(rule), agent_is_off, None, theme, cx)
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
    let custom_pill = popover.action_pill(
        "agent-custom-cmd",
        custom_label,
        if custom_selected {
            GlassPillStyle::Chosen
        } else {
            GlassPillStyle::Quiet
        },
        Pick::Agent,
        false,
        theme.popover_bg,
        theme,
        cx,
    );

    let off_label = if agent_is_off {
        "AI is off"
    } else {
        "Turn AI off"
    };
    let off_pill = popover.action_pill(
        "agent-off-btn",
        off_label,
        if agent_is_off {
            GlassPillStyle::Chosen
        } else {
            GlassPillStyle::Quiet
        },
        Pick::AgentOff,
        false,
        theme.popover_bg,
        theme,
        cx,
    );

    let agent_controls = div()
        .debug_selector(|| "settings-switch-track-agent".to_string())
        .flex_shrink_0()
        .flex()
        .items_center()
        .gap(px(8.0))
        .child(custom_pill)
        .child(off_pill);

    let agent_note = popover
        .agent_note
        .as_ref()
        .map(|note| inline_note(note.clone(), theme.text_secondary, 11.5));

    div()
        .flex()
        .flex_col()
        .child(section_header("coding agents", check_again_btn, theme))
        .child(grouped_list)
        .children(agent_note)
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
    let pill = popover.action_pill(
        format!("agent-brand-action-{}", brand.id()),
        action_label,
        if highlighted {
            GlassPillStyle::Chosen
        } else {
            GlassPillStyle::Quiet
        },
        Pick::AgentBrand(brand),
        false,
        theme.surface_primary,
        theme,
        cx,
    );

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
