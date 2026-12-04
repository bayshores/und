//! `general` section of the Settings overlay:
//! flat hairline rows for `sounds`, `open code in`, `command line tool`
//! (preserving PR #601's `CliToolCenter`), and `updates` (`UpdateCenter`).

use gpui::prelude::FluentBuilder;
use gpui::{
    div, px, rgb, rgba, AnyElement, ClickEvent, Context, FontWeight, InteractiveElement,
    IntoElement, ParentElement, StatefulInteractiveElement, Styled,
};

use crate::assets::{FONT_MONO_FAMILY, FONT_UI_FAMILY};
use crate::cli_tool::CliToolCenter;
use crate::sound::Loudness;
use crate::theme::{EditorPreference, ThemeStore, ThemeTokens};
use crate::updates::center::{Phase, UpdateCenter};

use super::{Pick, SettingsPopover};

pub(super) fn render_general_section(
    popover: &SettingsPopover,
    theme: &ThemeTokens,
    cx: &mut Context<SettingsPopover>,
) -> AnyElement {
    div()
        .flex()
        .flex_col()
        .child(
            div()
                .px(px(16.0))
                .pt(px(14.0))
                .pb(px(10.0))
                .font_family(FONT_UI_FAMILY)
                .text_size(px(14.5))
                .font_weight(FontWeight::BOLD)
                .text_color(rgb(theme.text_primary))
                .child("general"),
        )
        .child(render_sound_switch(popover, theme, cx))
        .child(render_editor_row(popover, theme, cx))
        .child(render_cli_tool(popover, theme, cx))
        .child(render_updates(popover, theme, cx))
        .into_any_element()
}

fn render_sound_switch(
    popover: &SettingsPopover,
    theme: &ThemeTokens,
    cx: &mut Context<SettingsPopover>,
) -> AnyElement {
    let settings = &cx.global::<ThemeStore>().settings;
    let now = settings.sounds.then_some(settings.sound_loudness);
    let choices = std::iter::once(None).chain(Loudness::ALL.map(Some));
    let buttons = choices
        .map(|choice| {
            let label = choice.map_or("Off", Loudness::word);
            let selected = now == choice;
            SettingsPopover::pill(&format!("sounds-{label}"), label, selected, theme)
                .shadow(popover.ring(&Pick::Sound(choice), theme))
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    this.pick(Pick::Sound(choice), window, cx);
                }))
        })
        .collect();

    SettingsPopover::switch_row("sounds".to_string(), buttons, theme)
        .debug_selector(|| "settings-row-sounds".to_string())
        .into_any_element()
}

fn render_editor_row(
    popover: &SettingsPopover,
    theme: &ThemeTokens,
    cx: &mut Context<SettingsPopover>,
) -> AnyElement {
    let editor_pref = cx.global::<ThemeStore>().settings.editor;
    let buttons = EditorPreference::ALL
        .into_iter()
        .map(|pref| {
            let selected = pref == editor_pref;
            let short = match pref {
                EditorPreference::Auto => "Auto",
                EditorPreference::Cursor => "Cursor",
                EditorPreference::Zed => "Zed",
                EditorPreference::VsCode => "VS Code",
                EditorPreference::SystemDefault => "Default",
            };
            let pill_id = format!("editor-pref-{}", pref.label());
            let selector_id = pill_id.clone();
            SettingsPopover::pill(&pill_id, short, selected, theme)
                .debug_selector(move || selector_id.clone())
                .px(px(8.0))
                .shadow(popover.ring(&Pick::Editor(pref), theme))
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    this.pick(Pick::Editor(pref), window, cx);
                }))
        })
        .collect();

    SettingsPopover::switch_row("open code in".to_string(), buttons, theme)
        .debug_selector(|| "settings-row-editor".to_string())
        .into_any_element()
}

/// "command line tool": preserves PR #601's `CliToolCenter` actions, status
/// strings, copyable PATH/upgrade hints, notes, errors, and `debug_selector`s.
fn render_cli_tool(
    popover: &SettingsPopover,
    theme: &ThemeTokens,
    cx: &mut Context<SettingsPopover>,
) -> AnyElement {
    let Some(cli) = cx.try_global::<CliToolCenter>() else {
        return div().into_any_element();
    };
    let label = cli.status_line();
    let working = cli.working();
    let action = cli.primary_action();
    let hint = cli.command_hint();
    let note = cli.note();
    let error = cli.error.clone();

    let header = if let Some((id, button_label, cli_action)) = action {
        let pick = SettingsPopover::cli_pick(cli_action);
        let pill = SettingsPopover::pill(id, button_label, false, theme)
            .debug_selector(move || id.to_string())
            .shadow(popover.ring(&pick, theme))
            .when(working, |el| el.opacity(0.5).cursor_default())
            .when(!working, |el| {
                el.text_color(rgb(theme.text_primary))
                    .bg(rgba(theme.control_active_bg))
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        this.pick(pick.clone(), window, cx);
                    }))
            });
        div()
            .px(px(16.0))
            .min_h(px(46.0))
            .py(px(7.0))
            .border_t_1()
            .border_color(rgba(theme.border_subtle))
            .flex()
            .items_center()
            .justify_between()
            .gap(px(8.0))
            .child(
                div()
                    .id("cli-tool-status")
                    .debug_selector(|| "cli-tool-status".to_string())
                    .min_w_0()
                    .flex_1()
                    .font_family(FONT_UI_FAMILY)
                    .text_size(px(12.5))
                    .text_color(rgb(theme.text_secondary))
                    .child(label),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .p(px(2.5))
                    .rounded_full()
                    .bg(rgba(theme.control_bg))
                    .border_1()
                    .border_color(rgba(theme.border_subtle))
                    .flex()
                    .items_center()
                    .gap(px(2.0))
                    .child(pill),
            )
    } else {
        div()
            .px(px(16.0))
            .min_h(px(46.0))
            .py(px(7.0))
            .border_t_1()
            .border_color(rgba(theme.border_subtle))
            .flex()
            .items_center()
            .child(
                div()
                    .id("cli-tool-status")
                    .debug_selector(|| "cli-tool-status".to_string())
                    .min_w_0()
                    .flex_1()
                    .font_family(FONT_UI_FAMILY)
                    .text_size(px(12.5))
                    .text_color(rgb(theme.text_secondary))
                    .child(label),
            )
    };

    let copy_label = if popover.cli_copied { "Copied" } else { "Copy" };

    div()
        .id("cli-tool-row")
        .debug_selector(|| "cli-tool-row".to_string())
        .flex()
        .flex_col()
        .child(header)
        .when_some(error, |el, err| {
            el.child(
                div()
                    .id("cli-tool-error")
                    .debug_selector(|| "cli-tool-error".to_string())
                    .px(px(16.0))
                    .pb(px(10.0))
                    .font_family(FONT_UI_FAMILY)
                    .text_size(px(12.0))
                    .text_color(rgb(theme.accent_danger))
                    .child(err),
            )
        })
        .when_some(hint, |el, (instruction, command)| {
            let copy_pill = SettingsPopover::pill("cli-tool-copy", copy_label, false, theme)
                .debug_selector(|| "cli-tool-copy".to_string())
                .shadow(popover.ring(&Pick::CliCopy, theme))
                .text_color(rgb(theme.text_primary))
                .bg(rgba(theme.control_active_bg))
                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                    this.pick(Pick::CliCopy, window, cx);
                }));
            el.child(
                div()
                    .px(px(16.0))
                    .pb(px(10.0))
                    .flex()
                    .flex_col()
                    .gap(px(5.0))
                    .child(
                        div()
                            .font_family(FONT_UI_FAMILY)
                            .text_size(px(12.0))
                            .text_color(rgb(theme.text_secondary))
                            .child(instruction),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .id("cli-tool-command")
                                    .debug_selector(|| "cli-tool-command".to_string())
                                    .min_w_0()
                                    .flex_1()
                                    .font_family(FONT_MONO_FAMILY)
                                    .text_size(px(11.5))
                                    .text_color(rgb(theme.text_primary))
                                    .child(command),
                            )
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .p(px(2.5))
                                    .rounded_full()
                                    .bg(rgba(theme.control_bg))
                                    .border_1()
                                    .border_color(rgba(theme.border_subtle))
                                    .flex()
                                    .items_center()
                                    .child(copy_pill),
                            ),
                    ),
            )
        })
        .when_some(note, |el, text| {
            el.child(
                div()
                    .px(px(16.0))
                    .pb(px(10.0))
                    .font_family(FONT_UI_FAMILY)
                    .text_size(px(12.0))
                    .text_color(rgb(theme.text_secondary))
                    .child(text),
            )
        })
        .into_any_element()
}

fn render_updates(
    popover: &SettingsPopover,
    theme: &ThemeTokens,
    cx: &mut Context<SettingsPopover>,
) -> AnyElement {
    let Some(center) = cx.try_global::<UpdateCenter>() else {
        return div().into_any_element();
    };
    let have = center.current.to_string();
    let label = match &center.phase {
        Phase::Checking => "updates, looking now".to_string(),
        Phase::UpToDate => "updates, up to date".to_string(),
        Phase::Available(release) => format!("updates, {} is ready", release.version),
        Phase::Installing(version) => format!("updates, installing {version}"),
        Phase::Command(version, _) => format!("updates, {version} is ready"),
        Phase::Idle | Phase::Failed(_) | Phase::InstallFailed(_) => {
            format!("updates, v{have}")
        }
    };
    let working = center.working();
    let by_itself = center.installs_by_itself();
    let sentence: Option<(bool, String)> = match &center.phase {
        Phase::Failed(said) | Phase::InstallFailed(said) => Some((true, said.clone())),
        _ => None,
    };
    let command = match &center.phase {
        Phase::Command(_, command) => Some(command.clone()),
        _ => None,
    };
    let settings = &cx.global::<ThemeStore>().settings;
    let mode: u8 = if !settings.auto_check_updates {
        0
    } else if settings.auto_install_updates && by_itself {
        2
    } else {
        1
    };
    let prereleases = settings.include_prereleases;

    let check = SettingsPopover::pill("updates-check-now", "Check now", false, theme)
        .shadow(popover.ring(&Pick::CheckNow, theme))
        .when(working, |el| el.opacity(0.5).cursor_default())
        .when(!working, |el| {
            el.text_color(rgb(theme.text_primary))
                .bg(rgba(theme.control_active_bg))
                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                    this.pick(Pick::CheckNow, window, cx);
                }))
        });

    let mut modes = vec![
        ("updates-auto-off", "Off"),
        ("updates-auto-ask", "Ask first"),
    ];
    if by_itself {
        modes.push(("updates-auto-install", "Auto"));
    }
    let automatic: Vec<_> = modes
        .into_iter()
        .enumerate()
        .map(|(n, (id, label))| {
            let n = n as u8;
            SettingsPopover::pill(id, label, mode == n, theme)
                .shadow(popover.ring(&Pick::Auto(n), theme))
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    this.pick(Pick::Auto(n), window, cx);
                }))
        })
        .collect();

    let pre_pills: Vec<_> = [
        ("updates-pre-skip", "Skip", false),
        ("updates-pre-include", "Include", true),
    ]
    .into_iter()
    .map(|(id, label, on)| {
        SettingsPopover::pill(id, label, prereleases == on, theme)
            .shadow(popover.ring(&Pick::Prereleases(on), theme))
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                this.pick(Pick::Prereleases(on), window, cx);
            }))
    })
    .collect();

    div()
        .flex()
        .flex_col()
        .child(SettingsPopover::switch_row(label, vec![check], theme))
        .when_some(sentence, |el, (bad, said)| {
            el.child(
                div()
                    .px(px(16.0))
                    .pb(px(10.0))
                    .font_family(FONT_UI_FAMILY)
                    .text_size(px(12.0))
                    .text_color(if bad {
                        rgb(theme.accent_danger)
                    } else {
                        rgb(theme.text_secondary)
                    })
                    .child(said),
            )
        })
        .when_some(command, |el, command| {
            el.child(
                div()
                    .px(px(16.0))
                    .pb(px(10.0))
                    .flex()
                    .flex_col()
                    .gap(px(5.0))
                    .child(
                        div()
                            .font_family(FONT_UI_FAMILY)
                            .text_size(px(12.0))
                            .text_color(rgb(theme.text_secondary))
                            .child("run this in a terminal to update"),
                    )
                    .child(
                        div()
                            .id("updates-command")
                            .font_family(FONT_MONO_FAMILY)
                            .text_size(px(11.5))
                            .text_color(rgb(theme.text_primary))
                            .child(command),
                    ),
            )
        })
        .child(SettingsPopover::switch_row(
            "automatic updates".to_string(),
            automatic,
            theme,
        ))
        .child(SettingsPopover::switch_row(
            "pre-releases".to_string(),
            pre_pills,
            theme,
        ))
        .into_any_element()
}
