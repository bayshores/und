//! `general` section of the Settings overlay:
//! Liquid Glass rows for `sounds`, `open code in` (stacked above its 5-choice
//! pill track), `command line tool` (preserving PR #601's `CliToolCenter`),
//! and `updates` (`UpdateCenter`) in plain everyday sentences.

use gpui::prelude::FluentBuilder;
use gpui::{
    div, px, rgb, rgba, AnyElement, Context, InteractiveElement, IntoElement, ParentElement,
    SharedString, Styled, Window,
};

use crate::assets::{FONT_MONO_FAMILY, FONT_UI_FAMILY};
use crate::cli_tool::CliToolCenter;
use crate::sound::Loudness;
use crate::theme::{EditorPreference, ThemeStore, ThemeTokens};
use crate::updates::center::{Phase, UpdateCenter};
use crate::views::glass::{
    setting_row, stacked_setting_row, AnimatedSwitchOption, GlassPillStyle, SETTING_ROW_MIN_H,
    SETTING_ROW_PX, SETTING_ROW_PY,
};

use super::{inline_note, Pick, SettingsPopover};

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
            popover.switch_option(
                format!("sounds-{label}"),
                label,
                Pick::Sound(choice),
                false,
                None,
                theme,
                cx,
            )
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
            popover.switch_option(
                format!("editor-pref-{label}"),
                label,
                Pick::Editor(pref),
                false,
                (idx == last_idx).then_some("settings-editor-last-pill"),
                theme,
                cx,
            )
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

    let pill = action.map(|(id, button_label, cli_action)| {
        let pick = SettingsPopover::cli_pick(cli_action);
        let style = if working {
            GlassPillStyle::Idle
        } else {
            GlassPillStyle::Main
        };
        popover.action_pill(
            id,
            button_label,
            style,
            pick,
            working,
            theme.popover_bg,
            theme,
            cx,
        )
    });

    let header = div()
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
        .children(pill);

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
                inline_note(err, theme.accent_danger, 12.0)
                    .id("cli-tool-error")
                    .debug_selector(|| "cli-tool-error".to_string()),
            )
        })
        .when_some(hint, |el, (instruction, command)| {
            let copy_pill = popover.action_pill(
                "cli-tool-copy",
                copy_label,
                GlassPillStyle::Main,
                Pick::CliCopy,
                false,
                theme.popover_bg,
                theme,
                cx,
            );
            el.child(render_command_hint(
                instruction,
                "cli-tool-command",
                command,
                Some(copy_pill.into_any_element()),
                theme,
            ))
        })
        .when_some(note, |el, text| {
            el.child(inline_note(text, theme.text_secondary, 12.0))
        })
        .into_any_element()
}

fn render_command_hint(
    instruction: impl Into<SharedString>,
    cmd_id: &'static str,
    command: impl Into<SharedString>,
    trailing: Option<AnyElement>,
    theme: &ThemeTokens,
) -> gpui::Div {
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
                .child(instruction.into()),
        )
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(8.0))
                .child(
                    div()
                        .id(cmd_id)
                        .debug_selector(move || cmd_id.to_string())
                        .min_w_0()
                        .flex_1()
                        .font_family(FONT_MONO_FAMILY)
                        .text_size(px(11.5))
                        .text_color(rgb(theme.text_primary))
                        .child(command.into()),
                )
                .children(trailing),
        )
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

    let check = popover.action_pill(
        "updates-check-now",
        "Check now",
        if working {
            GlassPillStyle::Idle
        } else {
            GlassPillStyle::Main
        },
        Pick::CheckNow,
        working,
        theme.popover_bg,
        theme,
        cx,
    );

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
            popover.switch_option(id, label, Pick::Auto(n as u8), false, None, theme, cx)
        })
        .collect();

    let pre_choices = [
        ("updates-pre-skip", "Skip", false),
        ("updates-pre-include", "Include", true),
    ];
    let pre_selected = pre_choices.iter().position(|(_, _, on)| prereleases == *on);
    let pre_options: Vec<AnimatedSwitchOption> = pre_choices
        .into_iter()
        .map(|(id, label, on)| {
            popover.switch_option(id, label, Pick::Prereleases(on), false, None, theme, cx)
        })
        .collect();

    div()
        .flex_shrink_0()
        .flex()
        .flex_col()
        .child(setting_row("settings-row-updates", label, check, theme))
        .when_some(sentence, |el, (bad, said)| {
            let color_hex = if bad {
                theme.accent_danger
            } else {
                theme.text_secondary
            };
            el.child(inline_note(said, color_hex, 12.0))
        })
        .when_some(command, |el, command| {
            el.child(render_command_hint(
                "run this in a terminal to update",
                "updates-command",
                command,
                None,
                theme,
            ))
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
