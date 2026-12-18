//! Headless GPUI and unit tests for the multi-section Settings overlay.

#[cfg(test)]
mod suite {
    use crate::cli_tool::CliToolCenter;
    use crate::theme::{AppSettings, ThemeMode, ThemeStore};
    use crate::updates::center::{Phase, UpdateCenter};
    use crate::views::settings::{general, SettingsPopover, SettingsSection};

    #[test]
    fn updates_status_uses_plain_sentences_without_label_comma() {
        for phase in [
            Phase::Idle,
            Phase::Checking,
            Phase::UpToDate,
            Phase::Installing("0.9.0".to_string()),
            Phase::Command("0.9.0".to_string(), "sudo apt upgrade und".to_string()),
            Phase::Failed("could not reach github".to_string()),
        ] {
            let line = general::updates_status_sentence(&phase, "0.8.0");
            assert!(
                !line.starts_with("updates,"),
                "unexpected label-comma prefix in {line:?}"
            );
            assert!(
                line.chars().next().is_some_and(char::is_lowercase),
                "expected lowercase sentence outside button: {line:?}"
            );
        }
        assert_eq!(
            general::updates_status_sentence(&Phase::UpToDate, "0.8.0"),
            "you have the newest version"
        );
    }

    #[gpui::test]
    fn settings_popover_rows_align_without_clipping_in_dark_and_light(
        cx: &mut gpui::TestAppContext,
    ) {
        for mode in [ThemeMode::Dark, ThemeMode::Light] {
            cx.update(|app| {
                let settings = AppSettings {
                    mode_override: Some(mode),
                    ..Default::default()
                };
                app.set_global(ThemeStore::new(settings, mode, true));
                app.set_global(UpdateCenter::real());
                app.set_global(CliToolCenter::real());
            });

            let (popover, wcx) = cx.add_window_view(|_, _| SettingsPopover::new());
            wcx.refresh().unwrap();

            // 1. Themes tab: motion row & switch track breathing room inside card.
            let card = wcx
                .debug_bounds("settings-card")
                .expect("settings-card bounds");
            let motion_row = wcx
                .debug_bounds("settings-row-motion")
                .expect("settings-row-motion bounds");
            let motion_track = wcx
                .debug_bounds("settings-switch-track-motion")
                .expect("settings-switch-track-motion bounds");
            assert!(
                f32::from(motion_row.right()) <= f32::from(card.right()) + 0.5,
                "motion row overflows settings-card right edge"
            );
            assert!(
                f32::from(motion_row.size.height) >= 48.0,
                "motion row height too small: {:?}",
                motion_row.size.height
            );
            assert!(
                f32::from(motion_track.origin.y - motion_row.origin.y) >= 6.0,
                "motion track too close to top divider"
            );
            assert!(
                f32::from(motion_row.bottom() - motion_track.bottom()) >= 6.0,
                "motion track too close to bottom edge"
            );

            // 2. General tab: equal row heights, shared left edge, stacked editor row with zero right clipping.
            popover.update(wcx, |this, cx| {
                this.set_section(SettingsSection::General, cx);
            });
            wcx.refresh().unwrap();

            let card = wcx
                .debug_bounds("settings-card")
                .expect("settings-card bounds on general");
            let sounds_row = wcx
                .debug_bounds("settings-row-sounds")
                .expect("settings-row-sounds");
            let editor_row = wcx
                .debug_bounds("settings-row-editor")
                .expect("settings-row-editor");
            let last_editor_pill = wcx
                .debug_bounds("settings-editor-last-pill")
                .expect("settings-editor-last-pill");
            let updates_row = wcx
                .debug_bounds("settings-row-updates")
                .expect("settings-row-updates");
            let auto_row = wcx
                .debug_bounds("settings-row-auto-updates")
                .expect("settings-row-auto-updates");
            let pre_row = wcx
                .debug_bounds("settings-row-prereleases")
                .expect("settings-row-prereleases");
            let sounds_track = wcx
                .debug_bounds("settings-switch-track-sounds")
                .expect("settings-switch-track-sounds");

            // Shared left edge across all rows.
            for (name, row) in [
                ("editor", editor_row),
                ("updates", updates_row),
                ("auto", auto_row),
                ("pre", pre_row),
            ] {
                assert!(
                    (f32::from(row.origin.x) - f32::from(sounds_row.origin.x)).abs() <= 0.5,
                    "{name} row left edge mismatch: {:?} vs {:?}",
                    row.origin.x,
                    sounds_row.origin.x
                );
            }
            // Equal heights for single-line switch rows (>= 48px, delta <= 1px).
            for (name, row) in [("auto", auto_row), ("pre", pre_row)] {
                let h = f32::from(row.size.height);
                assert!(h >= 48.0, "{name} row compressed below 48px: {h}");
                assert!(
                    (h - f32::from(sounds_row.size.height)).abs() <= 1.0,
                    "{name} row height {h} != sounds row height {:?}",
                    sounds_row.size.height
                );
            }
            // Breathing room between sounds pill switch and dividers.
            assert!(f32::from(sounds_track.origin.y - sounds_row.origin.y) >= 6.0);
            assert!(f32::from(sounds_row.bottom() - sounds_track.bottom()) >= 6.0);
            // Rightmost editor pill fits strictly inside the card with zero right-edge clipping.
            assert!(
                f32::from(last_editor_pill.right()) <= f32::from(card.right()) - 12.0,
                "editor last pill clipped right edge: pill_right={:?} card_right={:?}",
                last_editor_pill.right(),
                card.right()
            );

            // 3. Agents tab: spend & custom command rows share left edge and min height.
            popover.update(wcx, |this, cx| {
                this.set_section(SettingsSection::Agents, cx);
            });
            wcx.refresh().unwrap();

            let spend_row = wcx
                .debug_bounds("settings-row-spend")
                .expect("settings-row-spend");
            let agent_row = wcx
                .debug_bounds("settings-row-agent")
                .expect("settings-row-agent");
            assert!(f32::from(spend_row.size.height) >= 48.0);
            assert!(f32::from(agent_row.size.height) >= 48.0);
            assert!((f32::from(spend_row.origin.x) - f32::from(agent_row.origin.x)).abs() <= 0.5);
        }
    }
}
