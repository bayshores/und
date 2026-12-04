//! `general` section of the Settings overlay:
//! Liquid Glass rows for `sounds`, `open code in` (stacked above its 5-choice
//! pill track), `command line tool` (preserving PR #601's `CliToolCenter`),
//! and `updates` (`UpdateCenter`) in plain everyday sentences.

use gpui::prelude::FluentBuilder;
use gpui::{
    div, px, rgb, rgba, AnyElement, ClickEvent, Context, InteractiveElement, IntoElement,
    ParentElement, SharedString, StatefulInteractiveElement, Styled, Window,
};

use crate::assets::{FONT_MONO_FAMILY, FONT_UI_FAMILY};
use crate::cli_tool::CliToolCenter;
use crate::sound::Loudness;
use crate::theme::{EditorPreference, ThemeStore, ThemeTokens};
use crate::updates::center::{Phase, UpdateCenter};
use crate::views::glass::{
    glass_pill, setting_row, stacked_setting_row, AnimatedSwitchOption, GlassPillStyle,
    PILL_HEIGHT_SWITCH, SETTING_ROW_MIN_H, SETTING_ROW_PX, SETTING_ROW_PY,
};

use super::{Pick, SettingsPopover};

pub(super) fn render_general_section(
    popover: &mut SettingsPopover,
    theme: &ThemeTokens,
    window: &Window,
    cx: &mut Context<SettingsPopover>,
) -> AnyElement {
    div()
        .flex()
        .flex_col()
        .pt(px(4.0))
        .child(render_sound_switch(popover, theme, window, cx))
        .child(render_editor_row(popover, theme, window, cx))
        .child(render_cli_tool(popover, theme, cx))
        .child(render_updates(popover, theme, window, cx))
        .into_any_element()
}

fn render_sound_switch(
    popover: &mut SettingsPopover,
    theme: &ThemeTokens,
    window: &Window,
    cx: &mut Context<SettingsPopover>,
) -> AnyElement {
    let settings = &cx.global::<ThemeStore>().settings;
    let now = settings.sounds.then_some(settings.sound_loudness);
    let choices: Vec<Option<Loudness>> = std::iter::once(None)
        .chain(Loudness::ALL.map(Some))
        .collect();
    let selected = choices.iter().position(|c| *c == now);
    let options = choices
        .into_iter()
        .map(|choice| {
            let label = choice.map_or("Off", Loudness::word);
            AnimatedSwitchOption {
                id: SharedString::from(format!("sounds-{label}")),
                label: SharedString::from(label),
                locked: false,
                debug_selector: None,
                focus_ring: popover.ring(&Pick::Sound(choice), theme),
                on_click: Some(Box::new(cx.listener(
                    move |this, _: &ClickEvent, window, cx| {
                        this.pick(Pick::Sound(choice), window, cx);
                    },
                ))),
            }
        })
        .collect();

    popover
        .animated_switch_row(
            "settings-row-sounds",
            "settings-switch-track-sounds",
            "sounds".to_string(),
            options,
            selected,
            theme,
            window,
        )
        .border_t_0()
        .into_any_element()
}

fn render_editor_row(
    popover: &mut SettingsPopover,
    theme: &ThemeTokens,
    window: &Window,
    cx: &mut Context<SettingsPopover>,
) -> AnyElement {
    let editor_pref = cx.global::<ThemeStore>().settings.editor;
    let last_idx = EditorPreference::ALL.len().saturating_sub(1);
    let selected = EditorPreference::ALL
        .iter()
        .position(|pref| *pref == editor_pref);
    let options = EditorPreference::ALL
        .into_iter()
        .enumerate()
        .map(|(idx, pref)| {
            let label = pref.label();
            AnimatedSwitchOption {
                id: SharedString::from(format!("editor-pref-{label}")),
                label: SharedString::from(label),
                locked: false,
                debug_selector: (idx == last_idx).then_some("settings-editor-last-pill"),
                focus_ring: popover.ring(&Pick::Editor(pref), theme),
                on_click: Some(Box::new(cx.listener(
                    move |this, _: &ClickEvent, window, cx| {
                        this.pick(Pick::Editor(pref), window, cx);
                    },
                ))),
            }
        })
        .collect();

    let track = popover.animated_switch(
        "settings-switch-track-editor",
        options,
        selected,
        8.0,
        theme,
        window,
    );
    stacked_setting_row("settings-row-editor", "open code in", track, theme).into_any_element()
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
        let style = if working {
            GlassPillStyle::Idle
        } else {
            GlassPillStyle::Main
        };
        let pill = glass_pill(
            id,
            button_label,
            style,
            PILL_HEIGHT_SWITCH,
            theme.popover_bg,
            theme,
        )
        .debug_selector(move || id.to_string())
        .shadow(popover.ring(&pick, theme))
        .when(!working, |el| {
            el.on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                this.pick(pick.clone(), window, cx);
            }))
        });
        div()
            .debug_selector(|| "settings-row-cli".to_string())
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
                    .id("cli-tool-status")
                    .debug_selector(|| "cli-tool-status".to_string())
                    .min_w_0()
                    .flex_1()
                    .font_family(FONT_UI_FAMILY)
                    .text_size(px(13.0))
                    .text_color(rgb(theme.text_secondary))
                    .child(label),
            )
            .child(pill)
    } else {
        div()
            .debug_selector(|| "settings-row-cli".to_string())
            .flex_shrink_0()
            .w_full()
            .min_h(px(SETTING_ROW_MIN_H))
            .px(px(SETTING_ROW_PX))
            .py(px(SETTING_ROW_PY))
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
                    .text_size(px(13.0))
                    .text_color(rgb(theme.text_secondary))
                    .child(label),
            )
    };

    let copy_label = if popover.cli_copied { "Copied" } else { "Copy" };

    div()
        .id("cli-tool-row")
        .debug_selector(|| "cli-tool-row".to_string())
        .flex_shrink_0()
        .flex()
        .flex_col()
        .child(header)
        .when_some(error, |el, err| {
            el.child(
                div()
                    .id("cli-tool-error")
                    .debug_selector(|| "cli-tool-error".to_string())
                    .px(px(SETTING_ROW_PX))
                    .pb(px(10.0))
                    .font_family(FONT_UI_FAMILY)
                    .text_size(px(12.0))
                    .text_color(rgb(theme.accent_danger))
                    .child(err),
            )
        })
        .when_some(hint, |el, (instruction, command)| {
            let copy_pill = glass_pill(
                "cli-tool-copy",
                copy_label,
                GlassPillStyle::Main,
                PILL_HEIGHT_SWITCH,
                theme.popover_bg,
                theme,
            )
            .debug_selector(|| "cli-tool-copy".to_string())
            .shadow(popover.ring(&Pick::CliCopy, theme))
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                this.pick(Pick::CliCopy, window, cx);
            }));
            el.child(
                div()
                    .px(px(SETTING_ROW_PX))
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
                            .child(copy_pill),
                    ),
            )
        })
        .when_some(note, |el, text| {
            el.child(
                div()
                    .px(px(SETTING_ROW_PX))
                    .pb(px(10.0))
                    .font_family(FONT_UI_FAMILY)
                    .text_size(px(12.0))
                    .text_color(rgb(theme.text_secondary))
                    .child(text),
            )
        })
        .into_any_element()
}

pub(super) fn updates_status_sentence(phase: &Phase, have: &str) -> String {
    match phase {
        Phase::Checking => "looking for updates".to_string(),
        Phase::UpToDate => "you have the newest version".to_string(),
        Phase::Available(release) => format!("version {} is ready", release.version),
        Phase::Installing(version) => format!("installing version {version}"),
        Phase::Command(version, _) => format!("version {version} is ready"),
        Phase::Idle | Phase::Failed(_) | Phase::InstallFailed(_) => {
            format!("you have version {have}")
        }
    }
}

fn render_updates(
    popover: &mut SettingsPopover,
    theme: &ThemeTokens,
    window: &Window,
    cx: &mut Context<SettingsPopover>,
) -> AnyElement {
    let Some(center) = cx.try_global::<UpdateCenter>() else {
        return div().into_any_element();
    };
    let have = center.current.to_string();
    let label = updates_status_sentence(&center.phase, &have);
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

    let check = glass_pill(
        "updates-check-now",
        "Check now",
        if working {
            GlassPillStyle::Idle
        } else {
            GlassPillStyle::Main
        },
        PILL_HEIGHT_SWITCH,
        theme.popover_bg,
        theme,
    )
    .shadow(popover.ring(&Pick::CheckNow, theme))
    .when(!working, |el| {
        el.on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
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
    let auto_selected = Some(usize::from(mode));
    let automatic: Vec<AnimatedSwitchOption> = modes
        .into_iter()
        .enumerate()
        .map(|(n, (id, label))| {
            let n = n as u8;
            AnimatedSwitchOption {
                id: SharedString::from(id),
                label: SharedString::from(label),
                locked: false,
                debug_selector: None,
                focus_ring: popover.ring(&Pick::Auto(n), theme),
                on_click: Some(Box::new(cx.listener(
                    move |this, _: &ClickEvent, window, cx| {
                        this.pick(Pick::Auto(n), window, cx);
                    },
                ))),
            }
        })
        .collect();

    let pre_choices = [
        ("updates-pre-skip", "Skip", false),
        ("updates-pre-include", "Include", true),
    ];
    let pre_selected = pre_choices.iter().position(|(_, _, on)| prereleases == *on);
    let pre_options: Vec<AnimatedSwitchOption> = pre_choices
        .into_iter()
        .map(|(id, label, on)| AnimatedSwitchOption {
            id: SharedString::from(id),
            label: SharedString::from(label),
            locked: false,
            debug_selector: None,
            focus_ring: popover.ring(&Pick::Prereleases(on), theme),
            on_click: Some(Box::new(cx.listener(
                move |this, _: &ClickEvent, window, cx| {
                    this.pick(Pick::Prereleases(on), window, cx);
                },
            ))),
        })
        .collect();

    div()
        .flex_shrink_0()
        .flex()
        .flex_col()
        .child(setting_row("settings-row-updates", label, check, theme))
        .when_some(sentence, |el, (bad, said)| {
            el.child(
                div()
                    .px(px(SETTING_ROW_PX))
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
                    .px(px(SETTING_ROW_PX))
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
        .child(popover.animated_switch_row(
            "settings-row-auto-updates",
            "settings-switch-track-auto-updates",
            "automatic updates".to_string(),
            automatic,
            auto_selected,
            theme,
            window,
        ))
        .child(popover.animated_switch_row(
            "settings-row-prereleases",
            "settings-switch-track-prereleases",
            "pre-releases".to_string(),
            pre_options,
            pre_selected,
            theme,
            window,
        ))
        .into_any_element()
}
