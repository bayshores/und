//! Headless GPUI and unit tests for the multi-section Settings overlay.

#[cfg(test)]
mod suite {
    use gpui::Modifiers;

    use crate::cli_tool::CliToolCenter;
    use crate::theme::{AppSettings, ThemeMode, ThemeStore};
    use crate::updates::center::{Phase, UpdateCenter};
    use crate::updates::fetch::fake::Fake;
    use crate::updates::install::Platform;
    use crate::updates::release::{Asset, Release};
    use crate::updates::verify::fake::FakeMac;
    use crate::views::settings::{updates, SettingsPopover, SettingsSection};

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
            let line = updates::updates_status_sentence(&phase, "0.8.0", false);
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
            updates::updates_status_sentence(&Phase::UpToDate, "0.8.0", false),
            "you have the newest version"
        );
        let avail = Phase::Available(Release {
            version: semver::Version::new(0, 3, 0),
            tag: "v0.3.0".to_string(),
            prerelease: false,
            notes: String::new(),
            assets: Vec::<Asset>::new(),
            page: String::new(),
        });
        assert_eq!(
            updates::updates_status_sentence(&avail, "0.2.4", false),
            "version 0.3.0 is ready"
        );
        assert_eq!(
            updates::updates_status_sentence(&avail, "0.2.4", true),
            "will install version 0.3.0 once busy work finishes"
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

            // 2. General tab: sounds, stacked editor row with zero right clipping, and CLI tool.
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
            let sounds_track = wcx
                .debug_bounds("settings-switch-track-sounds")
                .expect("settings-switch-track-sounds");

            assert!(
                (f32::from(editor_row.origin.x) - f32::from(sounds_row.origin.x)).abs() <= 0.5,
                "editor row left edge mismatch: {:?} vs {:?}",
                editor_row.origin.x,
                sounds_row.origin.x
            );
            assert!(f32::from(sounds_track.origin.y - sounds_row.origin.y) >= 6.0);
            assert!(f32::from(sounds_row.bottom() - sounds_track.bottom()) >= 6.0);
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

            // 4. Updates tab: aligned status, auto-update switches, and collapsible changelogs.
            popover.update(wcx, |this, cx| {
                this.set_section(SettingsSection::Updates, cx);
            });
            wcx.refresh().unwrap();

            let card = wcx
                .debug_bounds("settings-card")
                .expect("settings-card bounds on updates");
            let updates_row = wcx
                .debug_bounds("settings-row-updates")
                .expect("settings-row-updates");
            let auto_row = wcx
                .debug_bounds("settings-row-auto-updates")
                .expect("settings-row-auto-updates");
            let pre_row = wcx
                .debug_bounds("settings-row-prereleases")
                .expect("settings-row-prereleases");
            let changelog = wcx
                .debug_bounds("settings-updates-changelog")
                .expect("settings-updates-changelog");
            let check_btn = wcx
                .debug_bounds("updates-check-now")
                .expect("updates-check-now");

            for (name, row) in [
                ("auto", auto_row),
                ("pre", pre_row),
                ("changelog", changelog),
            ] {
                assert!(
                    (f32::from(row.origin.x) - f32::from(updates_row.origin.x)).abs() <= 0.5,
                    "{name} row left edge mismatch: {:?} vs {:?}",
                    row.origin.x,
                    updates_row.origin.x
                );
            }
            for (name, row) in [("auto", auto_row), ("pre", pre_row)] {
                let h = f32::from(row.size.height);
                assert!(h >= 48.0, "{name} row compressed below 48px: {h}");
                assert!(
                    (h - f32::from(sounds_row.size.height)).abs() <= 1.0,
                    "{name} row height {h} != sounds row height {:?}",
                    sounds_row.size.height
                );
            }
            assert!(
                f32::from(check_btn.right()) <= f32::from(card.right()) - 12.0,
                "check button clipped right edge: {:?} vs {:?}",
                check_btn.right(),
                card.right()
            );
        }
    }

    #[gpui::test]
    fn updates_section_toggles_changelogs_and_copies_deb_command(cx: &mut gpui::TestAppContext) {
        let release = Release {
            version: semver::Version::new(9, 9, 0),
            tag: "v9.9.0".to_string(),
            prerelease: false,
            notes: "## What's new\n\n- Built-in Update Manager and changelogs\n- Cleaner Liquid Glass notifications\n".to_string(),
            assets: Vec::<Asset>::new(),
            page: String::new(),
        };
        cx.update(|app| {
            let settings = AppSettings {
                mode_override: Some(ThemeMode::Dark),
                ..Default::default()
            };
            app.set_global(ThemeStore::new(settings, ThemeMode::Dark, true));
            let mut center = UpdateCenter::with(
                Platform::Mac {
                    bundle: std::path::PathBuf::from("/Applications/und.app"),
                },
                Fake::with(&[]),
                std::sync::Arc::new(FakeMac::good("TEAM123456")),
                std::sync::Arc::new(|_| Ok(())),
            );
            center.releases = vec![release.clone()];
            center.phase = Phase::Available(release.clone());
            app.set_global(center);
            app.set_global(CliToolCenter::real());
        });

        let (popover, wcx) =
            cx.add_window_view(|_, _| SettingsPopover::in_section(SettingsSection::Updates));
        wcx.refresh().unwrap();

        // Available update shows Install and restart + Check, and auto-expands 9.9.0.
        assert!(wcx.debug_bounds("updates-install-now").is_some());
        assert!(wcx.debug_bounds("updates-check-now").is_some());
        assert!(wcx.debug_bounds("settings-changelog-9.9.0").is_some());
        assert!(wcx.debug_bounds("settings-changelog-body-9.9.0").is_some());
        assert!(popover.read_with(wcx, |p, _| p.expanded_releases.contains("9.9.0")));
        let next_before = wcx
            .debug_bounds("settings-changelog-0.2.4")
            .expect("0.2.4 header");

        // Clicking the 9.9.0 changelog header collapses its body, moving 0.2.4 up.
        let header = wcx
            .debug_bounds("settings-changelog-9.9.0")
            .expect("9.9.0 header");
        wcx.simulate_click(header.center(), Modifiers::none());
        wcx.refresh().unwrap();
        assert!(
            popover.read_with(wcx, |p, _| !p.expanded_releases.contains("9.9.0")),
            "clicking 9.9.0 header collapses it"
        );
        let next_collapsed = wcx
            .debug_bounds("settings-changelog-0.2.4")
            .expect("0.2.4 header after collapse");
        assert!(
            f32::from(next_collapsed.origin.y) < f32::from(next_before.origin.y) - 20.0,
            "collapsing 9.9.0 must shrink its body and move 0.2.4 up: before={:?} after={:?}",
            next_before.origin.y,
            next_collapsed.origin.y
        );

        let header = wcx
            .debug_bounds("settings-changelog-9.9.0")
            .expect("9.9.0 header after collapse");
        wcx.simulate_click(header.center(), Modifiers::none());
        wcx.refresh().unwrap();
        assert!(
            popover.read_with(wcx, |p, _| p.expanded_releases.contains("9.9.0")),
            "clicking 9.9.0 header again expands it"
        );
        let next_expanded = wcx
            .debug_bounds("settings-changelog-0.2.4")
            .expect("0.2.4 header after re-expand");
        assert!(
            (f32::from(next_expanded.origin.y) - f32::from(next_before.origin.y)).abs() <= 1.0,
            "re-expanding 9.9.0 restores 0.2.4 position"
        );

        // Switching to Phase::Command renders the Copy button and copies the command.
        wcx.update(|_, app| {
            app.global_mut::<UpdateCenter>().phase = Phase::Command(
                "9.9.0".to_string(),
                "sudo apt install ./und-linux-x64.deb".to_string(),
            );
            app.refresh_windows();
        });
        popover.update(wcx, |_, cx| cx.notify());
        wcx.refresh().unwrap();
        let copy_btn = wcx
            .debug_bounds("updates-command-copy")
            .expect("updates-command-copy button");
        wcx.simulate_click(copy_btn.center(), Modifiers::none());
        wcx.refresh().unwrap();
        assert_eq!(
            wcx.read_from_clipboard().and_then(|item| item.text()),
            Some("sudo apt install ./und-linux-x64.deb".to_string())
        );
        assert!(popover.read_with(wcx, |p, _| p.update_cmd_copied));
    }
}
