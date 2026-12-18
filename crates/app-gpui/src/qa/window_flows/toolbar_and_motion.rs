//! Gate 1 (toolbar non-overlap + 1-click overlay switching + mid-close recovery)
//! and Gate 3 (runtime Settings switch glide vs reduce-motion snap parity).

use std::time::Duration;

use gpui::{px, BorrowAppContext, Entity, TestAppContext, VisualTestContext};

use super::geometry::{assert_toolbar_left_wing_clean, right};
use crate::config::TestConfigFolder;
use crate::qa::harness::{
    open_project_window, set_theme_and_size, tick, tick_ms, wait_for_selector, QaFixtureProject,
};
use crate::theme::{ThemeId, ThemeStore};
use crate::views::settings::SettingsSection;
use crate::views::welcome::ShellWindow;

/// Gate 1: Toolbar left-wing non-overlap at 1100x720 & 1424x838 (macOS 88px &
/// Linux 16px inset parity) + exhaustive 1-click overlay switching across
/// Find, Projects, Settings, and Agent + double-click toggle + mid-close recovery.
#[gpui::test]
fn gate1_toolbar_non_overlap_and_one_click_overlay_contract(cx: &mut TestAppContext) {
    let _config = TestConfigFolder::new();
    let project = QaFixtureProject::from_fixture("webapp", "gate1");
    let (window, cx) = open_project_window(project.path(), true, cx);

    // 1. Non-overlap across both resolutions + both themes.
    for &(w, h) in &[(1100.0_f32, 720.0_f32), (1424.0_f32, 838.0_f32)] {
        for theme_id in [ThemeId::StaticNoir, ThemeId::CoastalLinen] {
            set_theme_and_size(cx, theme_id.clone(), w, h);
            assert_toolbar_left_wing_clean(cx, w, &format!("Gate1 {theme_id:?} {w}x{h}"));
        }
    }

    // Simulate tighter macOS 88px margin on non-macOS CI by shrinking width by 2*(88-16)=144px.
    if !cfg!(target_os = "macos") {
        set_theme_and_size(cx, ThemeId::StaticNoir, 956.0, 720.0);
        let mark = wait_for_selector(cx, "toolbar-brand-mark");
        let text = wait_for_selector(cx, "toolbar-brand-text");
        let tabs = wait_for_selector(cx, "toolbar-tabs-capsule");
        assert!(right(mark) + 8.0 <= f32::from(text.origin.x) + 0.5);
        assert!(right(text) + 8.0 <= f32::from(tabs.origin.x) + 0.5);
    }

    set_theme_and_size(cx, ThemeId::StaticNoir, 1424.0, 838.0);

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum Trigger {
        Find,
        Projects,
        Settings,
        Agent,
    }
    impl Trigger {
        const ALL: [Self; 4] = [Self::Find, Self::Projects, Self::Settings, Self::Agent];
        fn selector(self) -> &'static str {
            match self {
                Self::Find => "toolbar-find-btn",
                Self::Projects => "toolbar-projects-btn",
                Self::Settings => "titlebar-settings-btn",
                Self::Agent => "toolbar-agent-pill",
            }
        }
    }

    let click_trigger = |cx: &mut VisualTestContext, trigger: Trigger| {
        let pt = wait_for_selector(cx, trigger.selector()).center();
        cx.simulate_click(pt, gpui::Modifiers::none());
        tick(cx);
    };

    let assert_active = |window: &Entity<ShellWindow>,
                         cx: &mut VisualTestContext,
                         expected: Option<Trigger>,
                         ctx: &str| {
        let (
            search_open,
            search_closing,
            proj_open,
            proj_closing,
            themes_open,
            themes_closing,
            agent_open,
        ) = window.read_with(cx, |w, cx| w.qa_overlay_flags(cx));
        let find_on = search_open && !search_closing;
        let proj_on = proj_open && !proj_closing;
        let settings_on = themes_open && !themes_closing;
        match expected {
            None => assert!(
                !find_on && !proj_on && !settings_on && !agent_open,
                "{ctx}: expected all overlays closed, got find={find_on} proj={proj_on} settings={settings_on} agent={agent_open}"
            ),
            Some(Trigger::Find) => assert!(
                find_on && !proj_on && !settings_on && !agent_open,
                "{ctx}: expected Find active, got find={find_on} proj={proj_on} settings={settings_on} agent={agent_open}"
            ),
            Some(Trigger::Projects) => assert!(
                !find_on && proj_on && !settings_on && !agent_open,
                "{ctx}: expected Projects active, got find={find_on} proj={proj_on} settings={settings_on} agent={agent_open}"
            ),
            Some(Trigger::Settings) => assert!(
                !find_on && !proj_on && settings_on && !agent_open,
                "{ctx}: expected Settings(Themes) active, got find={find_on} proj={proj_on} settings={settings_on} agent={agent_open}"
            ),
            Some(Trigger::Agent) => assert!(
                !find_on && !proj_on && settings_on && agent_open,
                "{ctx}: expected Settings(Agents) active, got find={find_on} proj={proj_on} settings={settings_on} agent={agent_open}"
            ),
        }
    };

    // 2. Double-click open -> close toggle on every trigger.
    for trigger in Trigger::ALL {
        click_trigger(cx, trigger);
        assert_active(&window, cx, Some(trigger), &format!("open {trigger:?}"));
        click_trigger(cx, trigger);
        assert_active(&window, cx, None, &format!("toggle close {trigger:?}"));
    }

    // 3. Exhaustive 1-click switching across ALL directed pairs (no eaten clicks!).
    for &from in &Trigger::ALL {
        for &to in &Trigger::ALL {
            if from == to {
                continue;
            }
            click_trigger(cx, from);
            assert_active(&window, cx, Some(from), &format!("start {from:?}->{to:?}"));
            click_trigger(cx, to);
            if from == Trigger::Agent && to == Trigger::Settings {
                assert_active(
                    &window,
                    cx,
                    None,
                    "Agent -> Settings button closes Settings",
                );
            } else {
                assert_active(
                    &window,
                    cx,
                    Some(to),
                    &format!("1-click switch {from:?} -> {to:?}"),
                );
                click_trigger(cx, to);
                assert_active(&window, cx, None, &format!("close {to:?}"));
            }
        }
    }

    // 4. Mid-close-animation click recovery under Full motion (`less_motion: false`).
    crate::platform::set_less_motion(false);
    cx.update(|_, cx| {
        cx.update_global::<ThemeStore, _>(|store, _| {
            store.settings.less_motion = false;
        });
    });
    tick(cx);

    for trigger in [Trigger::Find, Trigger::Projects, Trigger::Settings] {
        click_trigger(cx, trigger);
        assert_active(
            &window,
            cx,
            Some(trigger),
            &format!("mid-close open {trigger:?}"),
        );
        click_trigger(cx, trigger);
        tick_ms(cx, 40);
        click_trigger(cx, trigger);
        assert_active(
            &window,
            cx,
            Some(trigger),
            &format!("mid-close reopen {trigger:?}"),
        );
        tick_ms(cx, 200);
        assert_active(
            &window,
            cx,
            Some(trigger),
            &format!("mid-close stays open after stale timer {trigger:?}"),
        );
        click_trigger(cx, trigger);
        tick_ms(cx, 200);
        assert_active(
            &window,
            cx,
            None,
            &format!("mid-close final close {trigger:?}"),
        );
    }
}

/// Gate 3: Runtime animation & motion parity test with `less_motion: false` (Full)
/// vs `less_motion: true` (Less) across Settings segmented switches (`appearance`,
/// `motion`, `spend limit`, `sounds`).
#[gpui::test]
fn gate3_settings_switch_animation_and_motion_parity(cx: &mut TestAppContext) {
    let _config = TestConfigFolder::new();
    let project = QaFixtureProject::from_fixture("webapp", "gate3");
    let (window, cx) = open_project_window(project.path(), false, cx);

    let full_motion_active = !crate::platform::system_reduce_motion();

    let exercise_switch = |cx: &mut VisualTestContext,
                           track_sel: &'static str,
                           indicator_sel: &'static str,
                           target_frac: f32,
                           expect_glide: bool,
                           label: &str| {
        let track = wait_for_selector(cx, track_sel);
        let ind_before = wait_for_selector(cx, indicator_sel);
        let x0 = f32::from(ind_before.origin.x);

        let click_pt = gpui::point(
            track.origin.x + px(f32::from(track.size.width) * target_frac),
            track.center().y,
        );
        cx.simulate_click(click_pt, gpui::Modifiers::none());
        cx.update(|window, _| window.refresh());

        if expect_glide && full_motion_active {
            std::thread::sleep(Duration::from_millis(45));
            tick_ms(cx, 45);
            let ind_mid = wait_for_selector(cx, indicator_sel);
            let x_mid = f32::from(ind_mid.origin.x);

            std::thread::sleep(Duration::from_millis(240));
            tick_ms(cx, 240);
            let ind_end = wait_for_selector(cx, indicator_sel);
            let x_end = f32::from(ind_end.origin.x);

            assert!(
                (x_end - x0).abs() > 12.0,
                "{label}: indicator failed to move (x0={x0:.1}, x_end={x_end:.1})"
            );
            let min_x = x0.min(x_end);
            let max_x = x0.max(x_end);
            assert!(
                x_mid >= min_x - 0.5 && x_mid <= max_x + 0.5,
                "{label}: mid-glide indicator out of range (x0={x0:.1}, x_mid={x_mid:.1}, x_end={x_end:.1})"
            );
            assert!(
                (x_mid - x0).abs() > 0.5,
                "{label}: indicator did not start gliding under Full motion (x0={x0:.1}, x_mid={x_mid:.1}, x_end={x_end:.1})"
            );
        } else {
            std::thread::sleep(Duration::from_millis(12));
            tick_ms(cx, 20);
            let ind_after = wait_for_selector(cx, indicator_sel);
            let x_after = f32::from(ind_after.origin.x);
            std::thread::sleep(Duration::from_millis(80));
            tick_ms(cx, 80);
            let ind_settled = wait_for_selector(cx, indicator_sel);
            let x_settled = f32::from(ind_settled.origin.x);
            assert!(
                (x_settled - x0).abs() > 12.0,
                "{label} (Less): indicator failed to move (x0={x0:.1}, x_settled={x_settled:.1})"
            );
            assert!(
                (x_after - x_settled).abs() <= 1.0,
                "{label} (Less): indicator failed to snap immediately (x_after={x_after:.1}, x_settled={x_settled:.1})"
            );
        }
    };

    // 1. Appearance (Themes section) under Full motion: click Light (left).
    window.update(cx, |w, cx| w.open_settings(SettingsSection::Themes, cx));
    tick(cx);
    exercise_switch(
        cx,
        "settings-switch-track-mode",
        "settings-switch-track-mode-indicator",
        0.15,
        true,
        "appearance -> Light",
    );

    // 2. Spend limit (Agents section) under Full motion: Ask once -> Go ahead (right).
    window.update(cx, |w, cx| w.open_settings(SettingsSection::Agents, cx));
    tick(cx);
    exercise_switch(
        cx,
        "settings-switch-track-spend",
        "settings-switch-track-spend-indicator",
        0.85,
        true,
        "spend -> Go ahead",
    );

    // 3. Sounds (General section) under Full motion: Off -> Loud (right).
    window.update(cx, |w, cx| w.open_settings(SettingsSection::General, cx));
    tick(cx);
    exercise_switch(
        cx,
        "settings-switch-track-sounds",
        "settings-switch-track-sounds-indicator",
        0.85,
        true,
        "sounds -> Loud",
    );

    // 4. Motion switch (Themes section): toggle Full -> Less and verify snap parity!
    window.update(cx, |w, cx| w.open_settings(SettingsSection::Themes, cx));
    tick(cx);
    exercise_switch(
        cx,
        "settings-switch-track-motion",
        "settings-switch-track-motion-indicator",
        0.80,
        false,
        "motion -> Less",
    );
    assert!(
        crate::platform::reduce_motion_enabled(),
        "clicking Less must enable reduce_motion"
    );

    // With Less motion now active, switching Appearance -> System must snap immediately.
    exercise_switch(
        cx,
        "settings-switch-track-mode",
        "settings-switch-track-mode-indicator",
        0.85,
        false,
        "appearance -> System under Less motion",
    );
}
