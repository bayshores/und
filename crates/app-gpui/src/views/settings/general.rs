//! `general` section of the Settings overlay:
//! Liquid Glass rows for `sounds`, `open code in` (stacked above its 5-choice
//! pill track), and `command line tool` (preserving PR #601's `CliToolCenter`).

use gpui::prelude::FluentBuilder;
use gpui::{
    div, px, rgb, rgba, AnyElement, Context, InteractiveElement, IntoElement, ParentElement,
    Styled, Window,
};

use crate::assets::FONT_UI_FAMILY;
use crate::cli_tool::CliToolCenter;
use crate::sound::Loudness;
use crate::theme::{EditorPreference, ThemeStore, ThemeTokens};
use crate::views::glass::{
    stacked_setting_row, GlassPillStyle, SETTING_ROW_MIN_H, SETTING_ROW_PX, SETTING_ROW_PY,
};

use super::{inline_note, render_command_hint, Pick, SettingsPopover};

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
