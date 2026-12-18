//! `updates` section of the Settings overlay:
//! dedicated Update Manager (current/available status, last-checked time,
//! `Install and restart` / `Check now`, `.deb` copyable command, automatic
//! updates & pre-releases switches) plus collapsible offline + live changelogs.

use gpui::prelude::FluentBuilder;
use gpui::{
    canvas, div, point, px, rgb, rgba, AnyElement, ClickEvent, Context, FontWeight,
    InteractiveElement, IntoElement, ParentElement, PathBuilder, SharedString,
    StatefulInteractiveElement, Styled, Window,
};
use semver::Version;

use crate::assets::FONT_UI_FAMILY;
use crate::theme::{ThemeStore, ThemeTokens};
use crate::updates::center::{Phase, UpdateCenter};
use crate::updates::release::{last_checked_words, ChangelogEntry, ChangelogSection};
use crate::views::glass::{
    AnimatedSwitchOption, GlassPillStyle, SETTING_ROW_MIN_H, SETTING_ROW_PX, SETTING_ROW_PY,
};

use super::{inline_note, render_command_hint, section_header, Pick, SettingsPopover};

pub(super) fn updates_status_sentence(
    phase: &Phase,
    have: &str,
    pending_auto_install: bool,
) -> String {
    match phase {
        Phase::Checking => "looking for updates".to_string(),
        Phase::UpToDate => "you have the newest version".to_string(),
        Phase::Available(release) if pending_auto_install => {
            format!(
                "will install version {} once busy work finishes",
                release.version
            )
        }
        Phase::Available(release) => format!("version {} is ready", release.version),
        Phase::Installing(version) => format!("installing version {version}"),
        Phase::Command(version, _) => format!("version {version} is ready"),
        Phase::Idle | Phase::Failed(_) | Phase::InstallFailed(_) => {
            format!("you have version {have}")
        }
    }
}

fn now_seconds() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

fn version_without_build(version: &Version) -> Version {
    Version {
        build: semver::BuildMetadata::EMPTY,
        ..version.clone()
    }
}

pub(super) fn render_updates_section(
    popover: &mut SettingsPopover,
    theme: &ThemeTokens,
    window: &Window,
    cx: &mut Context<SettingsPopover>,
) -> AnyElement {
    let Some(center) = cx.try_global::<UpdateCenter>() else {
        return div().into_any_element();
    };
    let current = center.current.clone();
    let have = current.to_string();
    let phase = center.phase.clone();
    let working = center.working();
    let by_itself = center.installs_by_itself();
    let pending_auto_install = center.pending_auto_install();

    let (mode, prereleases, last_checked) = {
        let settings = &cx.global::<ThemeStore>().settings;
        let mode: u8 = if !settings.auto_check_updates {
            0
        } else if settings.auto_install_updates && by_itself {
            2
        } else {
            1
        };
        (
            mode,
            settings.include_prereleases,
            settings.last_update_check,
        )
    };
    let entries = center.changelog(prereleases);

    let available_version = match &phase {
        Phase::Available(release) => Some(release.version.clone()),
        _ => None,
    };
    popover.sync_default_expanded_releases(&entries, &current, available_version.as_ref());

    let status_line = updates_status_sentence(&phase, &have, pending_auto_install);
    let checked_line = last_checked_words(last_checked, now_seconds());
    let is_available = matches!(phase, Phase::Available(_));

    let error = match &phase {
        Phase::Failed(said) | Phase::InstallFailed(said) => Some(said.clone()),
        _ => None,
    };
    let command = match &phase {
        Phase::Command(_, command) => Some(command.clone()),
        _ => None,
    };

    let primary_actions = if is_available {
        let install_pill = popover.action_pill(
            "updates-install-now",
            "Install and restart",
            GlassPillStyle::Main,
            Pick::InstallNow,
            false,
            theme.popover_bg,
            theme,
            cx,
        );
        let check_pill = popover.action_pill(
            "updates-check-now",
            "Check",
            GlassPillStyle::Quiet,
            Pick::CheckNow,
            false,
            theme.popover_bg,
            theme,
            cx,
        );
        div()
            .flex_shrink_0()
            .flex()
            .items_center()
            .gap(px(8.0))
            .child(install_pill)
            .child(check_pill)
    } else {
        let check_pill = popover.action_pill(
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
        div()
            .flex_shrink_0()
            .flex()
            .items_center()
            .child(check_pill)
    };

    let status_row = div()
        .debug_selector(|| "settings-row-updates".to_string())
        .flex_shrink_0()
        .w_full()
        .min_h(px(SETTING_ROW_MIN_H))
        .px(px(SETTING_ROW_PX))
        .py(px(SETTING_ROW_PY))
        .flex()
        .items_center()
        .justify_between()
        .gap(px(12.0))
        .child(
            div()
                .min_w_0()
                .flex_1()
                .flex()
                .flex_col()
                .gap(px(2.0))
                .child(
                    div()
                        .id("updates-status-line")
                        .debug_selector(|| "updates-status-line".to_string())
                        .font_family(FONT_UI_FAMILY)
                        .text_size(px(13.0))
                        .font_weight(if is_available {
                            FontWeight::BOLD
                        } else {
                            FontWeight::NORMAL
                        })
                        .text_color(rgb(theme.text_primary))
                        .child(status_line),
                )
                .child(
                    div()
                        .id("updates-last-checked")
                        .debug_selector(|| "updates-last-checked".to_string())
                        .font_family(FONT_UI_FAMILY)
                        .text_size(px(12.0))
                        .text_color(rgb(theme.text_secondary))
                        .child(checked_line),
                ),
        )
        .child(primary_actions);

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

    let copy_label = if popover.update_cmd_copied {
        "Copied"
    } else {
        "Copy"
    };

    let changelog_block = render_changelog_section(popover, &entries, &current, theme, cx);

    div()
        .flex_shrink_0()
        .flex()
        .flex_col()
        .pt(px(4.0))
        .child(status_row)
        .when_some(error, |el, said| {
            el.child(
                inline_note(said, theme.accent_danger, 12.0)
                    .id("updates-error")
                    .debug_selector(|| "updates-error".to_string()),
            )
        })
        .when_some(command, |el, cmd| {
            let copy_pill = popover.action_pill(
                "updates-command-copy",
                copy_label,
                GlassPillStyle::Main,
                Pick::CopyUpdateCommand,
                false,
                theme.popover_bg,
                theme,
                cx,
            );
            el.child(render_command_hint(
                "run this in a terminal to update",
                "updates-command",
                cmd,
                Some(copy_pill.into_any_element()),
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
        .when(mode == 2, |el| {
            el.child(
                inline_note(
                    "downloads and installs new versions when idle",
                    theme.text_secondary,
                    12.0,
                )
                .debug_selector(|| "updates-auto-note".to_string()),
            )
        })
        .child(popover.animated_switch_row(
            "settings-row-prereleases",
            "settings-switch-track-prereleases",
            "pre-releases".to_string(),
            pre_options,
            pre_selected,
            theme,
            window,
        ))
        .child(changelog_block)
        .into_any_element()
}

fn render_changelog_section(
    popover: &SettingsPopover,
    entries: &[ChangelogEntry],
    current: &Version,
    theme: &ThemeTokens,
    cx: &mut Context<SettingsPopover>,
) -> AnyElement {
    let current_cmp = version_without_build(current);
    let rows: Vec<AnyElement> = entries
        .iter()
        .enumerate()
        .map(|(idx, entry)| {
            render_changelog_entry(popover, entry, &current_cmp, idx > 0, theme, cx)
        })
        .collect();

    div()
        .debug_selector(|| "settings-updates-changelog".to_string())
        .flex_shrink_0()
        .w_full()
        .border_t_1()
        .border_color(rgba(theme.border_subtle))
        .flex()
        .flex_col()
        .child(section_header("what's new", div(), theme))
        .when(rows.is_empty(), |el| {
            el.child(inline_note(
                "no release notes loaded yet",
                theme.text_secondary,
                12.5,
            ))
        })
        .children(rows)
        .into_any_element()
}

fn render_changelog_entry(
    popover: &SettingsPopover,
    entry: &ChangelogEntry,
    current_cmp: &Version,
    with_top_hairline: bool,
    theme: &ThemeTokens,
    cx: &mut Context<SettingsPopover>,
) -> AnyElement {
    let version_str = entry.version.to_string();
    let entry_cmp = version_without_build(&entry.version);
    let status_word = if entry_cmp > *current_cmp {
        Some("ready")
    } else if entry_cmp == *current_cmp {
        Some("installed")
    } else {
        None
    };
    let expanded = popover.expanded_releases.contains(&version_str);
    let pick = Pick::ToggleRelease(version_str.clone());
    let header_id = SharedString::from(format!("changelog-release-{version_str}"));
    let selector = format!("settings-changelog-{version_str}");
    let toggle_ver = version_str.clone();

    let header = div()
        .id(header_id)
        .debug_selector(move || selector.clone())
        .w_full()
        .min_h(px(38.0))
        .px(px(SETTING_ROW_PX))
        .py(px(8.0))
        .when(with_top_hairline, |el| {
            el.border_t_1().border_color(rgba(theme.border_subtle))
        })
        .cursor_pointer()
        .hover(|s| s.bg(rgba(theme.control_hover_bg)))
        .active(|s| s.opacity(0.86))
        .shadow(popover.ring(&pick, theme))
        .flex()
        .items_center()
        .justify_between()
        .gap(px(10.0))
        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
            this.pick(Pick::ToggleRelease(toggle_ver.clone()), window, cx);
        }))
        .child(
            div()
                .min_w_0()
                .flex_1()
                .flex()
                .items_baseline()
                .gap(px(8.0))
                .child(
                    div()
                        .font_family(FONT_UI_FAMILY)
                        .text_size(px(13.0))
                        .font_weight(FontWeight::BOLD)
                        .text_color(rgb(theme.text_primary))
                        .child(version_str.clone()),
                )
                .when_some(entry.date.clone(), |el, date| {
                    el.child(
                        div()
                            .font_family(FONT_UI_FAMILY)
                            .text_size(px(12.0))
                            .text_color(rgb(theme.text_secondary))
                            .child(date),
                    )
                })
                .when_some(status_word, |el, word| {
                    el.child(
                        div()
                            .font_family(FONT_UI_FAMILY)
                            .text_size(px(12.0))
                            .font_weight(FontWeight::BOLD)
                            .text_color(rgb(theme.accent_primary))
                            .child(word),
                    )
                }),
        )
        .child(render_disclosure_chevron(expanded, theme.text_muted));

    let body = expanded.then(|| render_changelog_body(entry, &version_str, theme));

    div()
        .flex_shrink_0()
        .w_full()
        .flex()
        .flex_col()
        .child(header)
        .children(body)
        .into_any_element()
}

fn render_changelog_body(
    entry: &ChangelogEntry,
    version_str: &str,
    theme: &ThemeTokens,
) -> AnyElement {
    let body_selector = format!("settings-changelog-body-{version_str}");
    let has_content = entry.summary.is_some()
        || entry
            .sections
            .iter()
            .any(|s| s.heading.is_some() || !s.items.is_empty());

    div()
        .debug_selector(move || body_selector.clone())
        .flex_shrink_0()
        .w_full()
        .px(px(SETTING_ROW_PX))
        .pt(px(2.0))
        .pb(px(12.0))
        .flex()
        .flex_col()
        .gap(px(8.0))
        .when_some(entry.summary.clone(), |el, summary| {
            el.child(
                div()
                    .font_family(FONT_UI_FAMILY)
                    .text_size(px(12.5))
                    .line_height(px(18.0))
                    .text_color(rgb(theme.text_secondary))
                    .child(summary),
            )
        })
        .children(
            entry
                .sections
                .iter()
                .map(|section| render_changelog_section_group(section, theme)),
        )
        .when(!has_content, |el| {
            el.child(
                div()
                    .font_family(FONT_UI_FAMILY)
                    .text_size(px(12.5))
                    .line_height(px(18.0))
                    .text_color(rgb(theme.text_secondary))
                    .child("no release notes written for this version"),
            )
        })
        .into_any_element()
}

fn render_changelog_section_group(section: &ChangelogSection, theme: &ThemeTokens) -> AnyElement {
    div()
        .flex_shrink_0()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(5.0))
        .when_some(section.heading.clone(), |el, heading| {
            el.child(
                div()
                    .pt(px(2.0))
                    .font_family(FONT_UI_FAMILY)
                    .text_size(px(12.5))
                    .font_weight(FontWeight::BOLD)
                    .line_height(px(17.5))
                    .text_color(rgb(theme.text_primary))
                    .child(heading),
            )
        })
        .children(section.items.iter().map(|item| {
            div()
                .w_full()
                .flex()
                .items_start()
                .gap(px(8.0))
                .child(
                    div()
                        .flex_shrink_0()
                        .font_family(FONT_UI_FAMILY)
                        .text_size(px(12.5))
                        .line_height(px(18.0))
                        .text_color(rgb(theme.text_muted))
                        .child("•"),
                )
                .child(
                    div()
                        .min_w_0()
                        .flex_1()
                        .font_family(FONT_UI_FAMILY)
                        .text_size(px(12.5))
                        .line_height(px(18.0))
                        .text_color(rgb(theme.text_secondary))
                        .child(item.clone()),
                )
        }))
        .into_any_element()
}

/// Crisp 2-segment vector chevron (down when expanded, right when collapsed),
/// matching `toolbar.rs`'s stroke style without any stock icon set.
fn render_disclosure_chevron(expanded: bool, color: u32) -> AnyElement {
    canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            let cx = bounds.origin.x + bounds.size.width * 0.5;
            let cy = bounds.origin.y + bounds.size.height * 0.5;
            let mut builder = PathBuilder::stroke(px(1.5));
            if expanded {
                let dx = px(4.0);
                let dy = px(2.0);
                builder.move_to(point(cx - dx, cy - dy));
                builder.line_to(point(cx, cy + dy));
                builder.line_to(point(cx + dx, cy - dy));
            } else {
                let dx = px(2.0);
                let dy = px(4.0);
                builder.move_to(point(cx - dx, cy - dy));
                builder.line_to(point(cx + dx, cy));
                builder.line_to(point(cx - dx, cy + dy));
            }
            if let Ok(path) = builder.build() {
                window.paint_path(path, rgb(color));
            }
        },
    )
    .flex_shrink_0()
    .w(px(12.0))
    .h(px(12.0))
    .into_any_element()
}
