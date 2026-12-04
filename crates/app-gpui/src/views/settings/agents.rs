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
use crate::views::welcome::agent_view;

use super::{Pick, SettingsPopover};

pub(super) fn render_agents_section(
    popover: &SettingsPopover,
    theme: &ThemeTokens,
    window: &mut Window,
    cx: &mut Context<SettingsPopover>,
) -> AnyElement {
    let snapshot = popover.snapshot(cx);
    let settings = cx.global::<ThemeStore>().settings.clone();
    let refreshing = agent_view::agents_refreshing();
    let agent_is_off = matches!(settings.agent, AgentChoice::Off);

    // Pinned top summary bar for the active/connected agent + Check again action.
    let active_logo = render_agent_logo_static(
        snapshot.active_brand,
        snapshot.active_state,
        theme,
        20.0,
        window,
        cx,
    );
    let active_status_color = status_color(snapshot.active_state, theme);

    let check_again_btn = div()
        .id("settings-agents-refresh")
        .debug_selector(|| "settings-agents-refresh".to_string())
        .h(px(26.0))
        .px(px(10.0))
        .rounded_full()
        .flex()
        .items_center()
        .font_family(FONT_UI_FAMILY)
        .text_size(px(12.0))
        .font_weight(FontWeight::NORMAL)
        .shadow(popover.ring(&Pick::AgentRefresh, theme))
        .when(refreshing, |el| {
            el.opacity(0.55)
                .cursor_default()
                .text_color(rgb(theme.text_muted))
                .bg(rgba(theme.control_bg))
                .border_1()
                .border_color(rgba(theme.border_subtle))
        })
        .when(!refreshing, |el| {
            el.cursor_pointer()
                .text_color(rgb(theme.text_primary))
                .bg(rgba(theme.control_bg))
                .border_1()
                .border_color(rgba(theme.border_subtle))
                .hover(|s| s.bg(rgba(theme.control_hover_bg)))
                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                    this.pick(Pick::AgentRefresh, window, cx);
                }))
        })
        .child(if refreshing {
            "Checking…"
        } else {
            "Check again"
        });

    let pinned_header = div()
        .px(px(16.0))
        .pt(px(14.0))
        .pb(px(12.0))
        .flex()
        .items_center()
        .justify_between()
        .gap(px(10.0))
        .child(
            div()
                .min_w_0()
                .flex_1()
                .flex()
                .items_center()
                .gap(px(10.0))
                .child(
                    div()
                        .w(px(30.0))
                        .h(px(30.0))
                        .rounded(px(9.0))
                        .bg(rgba(theme.control_bg))
                        .border_1()
                        .border_color(rgba(theme.border_subtle))
                        .flex()
                        .items_center()
                        .justify_center()
                        .flex_shrink_0()
                        .child(active_logo),
                )
                .child(
                    div()
                        .min_w_0()
                        .flex()
                        .items_baseline()
                        .gap(px(7.0))
                        .child(
                            div()
                                .font_family(FONT_UI_FAMILY)
                                .text_size(px(13.5))
                                .font_weight(FontWeight::BOLD)
                                .text_color(rgb(theme.text_primary))
                                .child(snapshot.active_display_name()),
                        )
                        .child(
                            div()
                                .font_family(FONT_UI_FAMILY)
                                .text_size(px(12.0))
                                .text_color(rgb(active_status_color))
                                .child(snapshot.active_state.status_word()),
                        ),
                ),
        )
        .child(check_again_btn);

    // Single hairline-divided list of Claude Code, Codex, and Antigravity.
    let agent_rows: Vec<AnyElement> = snapshot
        .rows
        .iter()
        .enumerate()
        .map(|(idx, row)| render_brand_row(popover, row, idx > 0, theme, window, cx))
        .collect();

    let grouped_list = div()
        .mx(px(16.0))
        .mb(px(10.0))
        .rounded(px(11.0))
        .border_1()
        .border_color(rgba(theme.border_subtle))
        .bg(rgba(theme.control_bg))
        .overflow_hidden()
        .flex()
        .flex_col()
        .children(agent_rows);

    // Spend limit row.
    let spend_pills: Vec<_> = [
        ("spend-once", "Ask once", SpendRule::AskOncePerProject),
        ("spend-every", "Every time", SpendRule::AskEveryTime),
        ("spend-go", "Go ahead", SpendRule::GoAhead),
    ]
    .into_iter()
    .map(|(id, label, rule)| {
        let selected = !agent_is_off && settings.spend == rule;
        SettingsPopover::pill(id, label, selected, theme)
            .shadow(popover.ring(&Pick::Spend(rule), theme))
            .when(agent_is_off, |el| el.opacity(0.45).cursor_default())
            .when(!agent_is_off, |el| {
                el.on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    this.pick(Pick::Spend(rule), window, cx);
                }))
            })
    })
    .collect();

    // Custom command + Off controls.
    let custom_label = match &settings.agent {
        AgentChoice::Command(words) => words
            .first()
            .map(|p| p.rsplit(['/', '\\']).next().unwrap_or(p).to_string())
            .unwrap_or_else(|| "Custom".to_string()),
        _ => "Choose…".to_string(),
    };
    let custom_selected = matches!(settings.agent, AgentChoice::Command(_));
    let custom_pill =
        SettingsPopover::pill("agent-custom-cmd", &custom_label, custom_selected, theme)
            .debug_selector(|| "agent-custom-cmd".to_string())
            .shadow(popover.ring(&Pick::Agent, theme))
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                this.pick(Pick::Agent, window, cx);
            }));

    let off_pill = SettingsPopover::pill("agent-off-btn", "Off", agent_is_off, theme)
        .debug_selector(|| "agent-off-btn".to_string())
        .shadow(popover.ring(&Pick::AgentOff, theme))
        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
            this.pick(Pick::AgentOff, window, cx);
        }));

    div()
        .flex()
        .flex_col()
        .child(pinned_header)
        .child(grouped_list)
        .when_some(popover.agent_note.as_ref(), |el, note| {
            el.child(
                div()
                    .px(px(16.0))
                    .pb(px(10.0))
                    .font_family(FONT_UI_FAMILY)
                    .text_size(px(11.5))
                    .text_color(rgb(theme.text_secondary))
                    .child(note.clone()),
            )
        })
        .child(SettingsPopover::switch_row(
            "spend limit".to_string(),
            spend_pills,
            theme,
        ))
        .child(SettingsPopover::switch_row(
            "custom command".to_string(),
            vec![custom_pill, off_pill],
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
    let action_id = SharedString::from(format!("agent-brand-action-{}", brand.id()));
    let pill = div()
        .id(action_id)
        .debug_selector(move || format!("agent-brand-action-{}", brand.id()))
        .h(px(26.0))
        .px(px(10.0))
        .rounded_full()
        .flex()
        .items_center()
        .cursor_pointer()
        .font_family(FONT_UI_FAMILY)
        .text_size(px(12.0))
        .font_weight(FontWeight::NORMAL)
        .text_color(rgb(theme.text_primary))
        .shadow(popover.ring(&Pick::AgentBrand(brand), theme))
        .when(highlighted, |el| el.bg(rgba(theme.control_active_bg)))
        .when(!highlighted, |el| {
            el.border_1()
                .border_color(rgba(theme.border_subtle))
                .hover(|s| s.bg(rgba(theme.control_hover_bg)))
        })
        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
            this.pick(Pick::AgentBrand(brand), window, cx);
        }))
        .child(action_label);

    div()
        .id(SharedString::from(format!(
            "agent-brand-row-{}",
            brand.id()
        )))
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
                        .child(row.state.status_word()),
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
