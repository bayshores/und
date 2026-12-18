//! Gate 4 (anti-slop full-canvas Story), Gate 6 (zero-button-shift Story footer
//! and smart Ask prefill + canvas-click persistence), Gate 7 (gliding Story pill
//! reveal & zero idle ticks), plus Story 3D block popover & Ask no-agent fallback.

use std::time::Duration;

use gpui::{px, Pixels, TestAppContext};
use und_core::layout_parts::BlockRef;

use super::geometry::{
    assert_no_horizontal_overlap, assert_no_right_overflow, assert_story_anti_slop,
};
use crate::canvas::parts_frame::Target;
use crate::config::TestConfigFolder;
use crate::qa::harness::{
    assert_zero_idle_for_2s, open_project_window, simulate_text, tick, tick_ms, wait_for_selector,
    QaFixtureProject,
};
use crate::TabStory;

/// Gate 4: Anti-slop Story assertion on both unexplained and explained repos:
/// NEVER emits `"it has code in "` filler and always renders full-canvas (zero 440px sidebar).
#[gpui::test]
fn gate4_anti_slop_full_canvas_story(cx: &mut TestAppContext) {
    let _config = TestConfigFolder::new();

    for (label, explained) in [("unexplained", false), ("explained", true)] {
        let project = if explained {
            QaFixtureProject::explained_webapp("gate4-exp", false)
        } else {
            QaFixtureProject::from_fixture("webapp", "gate4-unexp")
        };
        let (window, cx) = open_project_window(project.path(), true, cx);
        cx.update(|window, cx| window.dispatch_action(Box::new(TabStory), cx));
        tick(cx);

        let canvas_bounds = wait_for_selector(cx, "canvas-mode-parts");
        assert!(
            f32::from(canvas_bounds.size.width) >= 1400.0,
            "Gate4 {label}: Story canvas width ({:.1}px) shrunk — must be full-canvas with no 440px sidebar",
            f32::from(canvas_bounds.size.width)
        );
        assert!(
            cx.debug_bounds("story-floating-bar").is_some(),
            "Gate4 {label}: missing story-floating-bar"
        );
        assert!(
            cx.debug_bounds("story-canvas-headline").is_some(),
            "Gate4 {label}: missing story-canvas-headline"
        );
        assert_story_anti_slop(&window, cx, &format!("Gate4 {label}"));
    }
}

/// Gate 6: Zero-button-shift Story footer + smart Ask prefill & canvas-click
/// persistence across BOTH unexplained (notebook) and explained repos.
#[gpui::test]
fn gate6_story_zero_button_shift_and_smart_ask_prefill(cx: &mut TestAppContext) {
    let _config = TestConfigFolder::new();

    for (label, explained) in [("unexplained-notebook", false), ("explained-webapp", true)] {
        let project = if explained {
            QaFixtureProject::explained_webapp("gate6-exp", false)
        } else {
            QaFixtureProject::from_fixture("notebook-ds", "gate6-nb")
        };
        let (window, cx) = open_project_window(project.path(), true, cx);

        cx.update(|w, cx| w.dispatch_action(Box::new(TabStory), cx));
        tick(cx);
        tick(cx);

        let total_steps = window.read_with(cx, |w, cx| w.qa_story_step_count(cx));
        assert!(
            total_steps >= 3,
            "Gate6 {label}: expected >= 3 Story beats, got {total_steps}"
        );

        let back_0 = wait_for_selector(cx, "story-prev-btn");
        let next_0 = wait_for_selector(cx, "story-next-btn");
        assert!(
            cx.debug_bounds("story-copy-summary-btn").is_none()
                && cx.debug_bounds("story-explore-map-btn").is_none(),
            "Gate6 {label}: final-beat buttons must not appear on beat 0"
        );
        assert!(
            (f32::from(back_0.size.width) - crate::views::story_sheet::STORY_BACK_BTN_W).abs()
                <= 1.0,
            "Gate6 {label}: Back button width must be fixed at 76px, got {back_0:?}"
        );
        assert!(
            (f32::from(next_0.size.width) - crate::views::story_sheet::STORY_NEXT_BTN_W).abs()
                <= 1.0,
            "Gate6 {label}: Next/Quiz button width must be fixed at 92px, got {next_0:?}"
        );

        let mut last_ask_center: Option<gpui::Point<Pixels>> = None;

        for step_idx in 0..total_steps {
            window.update(cx, |w, cx| w.qa_story_go_to_step(step_idx, cx));
            tick(cx);
            tick(cx);

            let back_now = wait_for_selector(cx, "story-prev-btn");
            let next_now = wait_for_selector(cx, "story-next-btn");
            assert!(
                (f32::from(back_now.origin.x) - f32::from(back_0.origin.x)).abs() <= 1.0
                    && (f32::from(back_now.origin.y) - f32::from(back_0.origin.y)).abs() <= 1.0
                    && (f32::from(back_now.size.width) - f32::from(back_0.size.width)).abs() <= 1.0,
                "Gate6 {label} beat {step_idx}: Back shifted from {back_0:?} to {back_now:?}"
            );
            assert!(
                (f32::from(next_now.origin.x) - f32::from(next_0.origin.x)).abs() <= 1.0
                    && (f32::from(next_now.origin.y) - f32::from(next_0.origin.y)).abs() <= 1.0
                    && (f32::from(next_now.size.width) - f32::from(next_0.size.width)).abs() <= 1.0,
                "Gate6 {label} beat {step_idx}: Next/Quiz shifted from {next_0:?} to {next_now:?}"
            );

            let is_last = step_idx + 1 == total_steps;
            let right_slots = crate::views::story_sheet::story_right_footer_buttons(
                is_last, explained, explained, true, true, true, true,
            );
            assert!(
                right_slots.len() <= 2,
                "Gate6 {label} beat {step_idx}: expected <= 2 right footer buttons, got {right_slots:?}"
            );

            if is_last {
                let copy_btn = wait_for_selector(cx, "story-copy-summary-btn");
                let explore_btn = wait_for_selector(cx, "story-explore-map-btn");
                let bar = wait_for_selector(cx, "story-floating-bar");
                assert_no_horizontal_overlap(
                    next_now,
                    copy_btn,
                    "Gate6 final beat Quiz me / Copy summary",
                );
                assert_no_horizontal_overlap(
                    copy_btn,
                    explore_btn,
                    "Gate6 final beat Copy summary / Explore map",
                );
                assert_no_right_overflow(
                    bar,
                    explore_btn,
                    12.0,
                    "Gate6 final beat Explore map inside bar",
                );
                assert!(
                    (f32::from(copy_btn.origin.y) - f32::from(back_now.origin.y)).abs() <= 1.0
                        && (f32::from(explore_btn.origin.y) - f32::from(back_now.origin.y)).abs()
                            <= 1.0,
                    "Gate6 {label} final beat: Copy summary and Explore map must sit on the single footer row"
                );
                if let Some(old_ask_pt) = last_ask_center {
                    if !explore_btn.contains(&old_ask_pt) {
                        cx.simulate_click(old_ask_pt, gpui::Modifiers::none());
                        tick(cx);
                        assert!(
                            !window.read_with(cx, |w, _| w.qa_ask_bar_open()),
                            "Gate6 {label} final beat: old story-ask-btn slot must not open Ask"
                        );
                    }
                }

                let ask_trigger = wait_for_selector(cx, "ask-bar-trigger-btn").center();
                cx.simulate_click(ask_trigger, gpui::Modifiers::none());
                tick(cx);
                let query = window.read_with(cx, |w, _| w.qa_ask_bar_query());
                let q_lower = query.to_ascii_lowercase();
                assert!(
                    query.is_empty(),
                    "Gate6 {label} final beat: Ask must open empty, got {query:?}"
                );
                assert!(
                    !q_lower.contains("how does explain it in 30 seconds")
                        && !q_lower.contains("how does what this project is"),
                    "Gate6 {label} final beat: nonsense Ask prefill {query:?}"
                );
                assert!(
                    cx.debug_bounds("ask-quick-chip-0").is_some()
                        && cx.debug_bounds("ask-quick-chip-1").is_some(),
                    "Gate6 {label} final beat: expected clickable quick-question chips"
                );
                let close_btn = wait_for_selector(cx, "ask-bar-close-btn").center();
                cx.simulate_click(close_btn, gpui::Modifiers::none());
                tick(cx);
                assert!(!window.read_with(cx, |w, _| w.qa_ask_bar_open()));
            } else {
                let ask_btn = wait_for_selector(cx, "story-ask-btn").center();
                last_ask_center = Some(ask_btn);
                cx.simulate_click(ask_btn, gpui::Modifiers::none());
                tick(cx);
                assert!(
                    window.read_with(cx, |w, _| w.qa_ask_bar_open()),
                    "Gate6 {label} beat {step_idx}: clicking story-ask-btn must open Ask"
                );
                let query = window.read_with(cx, |w, _| w.qa_ask_bar_query());
                let q_lower = query.to_ascii_lowercase();
                assert!(
                    !q_lower.contains("how does explain it in 30 seconds")
                        && !q_lower.contains("how does what this project is")
                        && !q_lower.contains("how does what it's made of"),
                    "Gate6 {label} beat {step_idx}: nonsense Ask prefill {query:?}"
                );
                if step_idx == 0 || !explained {
                    assert!(
                        query.is_empty(),
                        "Gate6 {label} beat {step_idx}: overview/structural beat must open Ask empty, got {query:?}"
                    );
                    assert!(
                        cx.debug_bounds("ask-quick-chip-0").is_some()
                            && cx.debug_bounds("ask-quick-chip-1").is_some(),
                        "Gate6 {label} beat {step_idx}: expected quick-question chips on empty Ask"
                    );
                } else if step_idx == 1 {
                    assert!(
                        q_lower.starts_with("how does ") && q_lower.ends_with(" work?"),
                        "Gate6 {label} beat {step_idx}: real explained feature chapter must pre-fill contextual question, got {query:?}"
                    );
                }

                if step_idx == 0 {
                    let canvas = wait_for_selector(cx, "canvas-mode-parts");
                    let scene_pt =
                        gpui::point(canvas.origin.x + px(260.0), canvas.origin.y + px(240.0));
                    cx.simulate_mouse_move(scene_pt, None, gpui::Modifiers::none());
                    tick(cx);
                    cx.simulate_click(scene_pt, gpui::Modifiers::none());
                    tick(cx);
                    assert!(
                        window.read_with(cx, |w, _| w.qa_ask_bar_open()),
                        "Gate6 {label}: moving/clicking on the 3D scene must NOT auto-dismiss Ask"
                    );
                }

                let close_btn = wait_for_selector(cx, "ask-bar-close-btn").center();
                cx.simulate_click(close_btn, gpui::Modifiers::none());
                tick(cx);
                assert!(!window.read_with(cx, |w, _| w.qa_ask_bar_open()));
            }
        }
    }
}

/// Gate 7: Story gliding Liquid Glass beat pill + content reveal under Full
/// motion (`less_motion: false`), plus zero idle frame ticks at rest.
#[gpui::test]
fn gate7_story_gliding_pill_reveal_and_zero_idle_ticks(cx: &mut TestAppContext) {
    let _config = TestConfigFolder::new();
    let project = QaFixtureProject::from_fixture("webapp", "gate7-story-glide");
    let (window, cx) = open_project_window(project.path(), false, cx);

    cx.update(|w, cx| w.dispatch_action(Box::new(TabStory), cx));
    std::thread::sleep(Duration::from_millis(220));
    for _ in 0..6 {
        tick_ms(cx, 40);
    }

    let _track = wait_for_selector(cx, "story-beat-switch");
    let ind_0 = wait_for_selector(cx, "story-beat-switch-indicator");
    let x0 = f32::from(ind_0.origin.x);
    let back_before = wait_for_selector(cx, "story-prev-btn");
    let next_before = wait_for_selector(cx, "story-next-btn");

    let target_pill = wait_for_selector(cx, "story-stop-row-4").center();
    cx.simulate_click(target_pill, gpui::Modifiers::none());

    std::thread::sleep(Duration::from_millis(35));
    tick_ms(cx, 35);
    let x_mid = f32::from(
        wait_for_selector(cx, "story-beat-switch-indicator")
            .origin
            .x,
    );

    std::thread::sleep(Duration::from_millis(260));
    for _ in 0..6 {
        tick_ms(cx, 50);
    }
    let x_end = f32::from(
        wait_for_selector(cx, "story-beat-switch-indicator")
            .origin
            .x,
    );
    assert!(
        (x_end - x0).abs() > 60.0,
        "Gate7: Story beat indicator failed to move from beat 1 to beat 5 (x0={x0:.1}, x_end={x_end:.1})"
    );
    if !crate::platform::system_reduce_motion() {
        assert!(
            x_mid >= x0 - 0.5 && x_mid <= x_end + 0.5 && (x_mid - x0).abs() > 0.5,
            "Gate7: Story beat indicator must glide smoothly under Full motion (x0={x0:.1}, x_mid={x_mid:.1}, x_end={x_end:.1})"
        );
    }

    let back_after = wait_for_selector(cx, "story-prev-btn");
    let next_after = wait_for_selector(cx, "story-next-btn");
    assert!(
        (f32::from(back_after.origin.x) - f32::from(back_before.origin.x)).abs() <= 1.0
            && (f32::from(back_after.origin.y) - f32::from(back_before.origin.y)).abs() <= 1.0,
        "Gate7: Back shifted during Full-motion reveal ({back_before:?} -> {back_after:?})"
    );
    assert!(
        (f32::from(next_after.origin.x) - f32::from(next_before.origin.x)).abs() <= 1.0
            && (f32::from(next_after.origin.y) - f32::from(next_before.origin.y)).abs() <= 1.0,
        "Gate7: Next shifted during Full-motion reveal ({next_before:?} -> {next_after:?})"
    );

    assert_zero_idle_for_2s(cx, "Gate7 Story at rest");
    let _ = window;
}

/// Verifies Ask bar friendly no-agent fallback notice on submit and clicking a
/// 3D block while in Story mode opens the inline Liquid Glass popover.
#[gpui::test]
fn story_block_popover_and_ask_no_agent_fallback(cx: &mut TestAppContext) {
    let _config = TestConfigFolder::new();
    let project = QaFixtureProject::from_fixture("webapp", "story-popover-ask");
    let (window, cx) = open_project_window(project.path(), true, cx);

    // 1. Submitting an Ask question without a configured agent shows the friendly fallback.
    let ask_trigger = wait_for_selector(cx, "ask-bar-trigger-btn").center();
    cx.simulate_click(ask_trigger, gpui::Modifiers::none());
    tick(cx);
    assert!(cx.debug_bounds("ask-bar-card").is_some());
    assert!(cx.debug_bounds("ask-bar-input").is_some());
    simulate_text(cx, "how does upload work");
    cx.simulate_keystrokes("enter");
    tick(cx);
    assert!(
        cx.debug_bounds("ask-bar-no-agent").is_some(),
        "submitting Ask without an agent must show ask-bar-no-agent fallback"
    );
    assert!(
        cx.debug_bounds("ask-bar-open-settings-btn").is_some(),
        "ask-bar-no-agent fallback must expose ask-bar-open-settings-btn"
    );
    let close_btn = wait_for_selector(cx, "ask-bar-close-btn").center();
    cx.simulate_click(close_btn, gpui::Modifiers::none());
    tick(cx);
    assert!(!window.read_with(cx, |w, _| w.qa_ask_bar_open()));

    // 2. Clicking a 3D block while in Story opens the inline Liquid Glass popover.
    cx.update(|w, cx| w.dispatch_action(Box::new(TabStory), cx));
    tick(cx);
    tick(cx);
    let mut block_bounds = None;
    'find_block: for ground in 0..3 {
        for slab in 0..4 {
            for block in 0..4 {
                if let Some(b) = window.read_with(cx, |w, _| {
                    w.qa_parts_hit_bounds(Target::Block(BlockRef {
                        ground,
                        slab,
                        block,
                    }))
                }) {
                    block_bounds = Some(b);
                    break 'find_block;
                }
            }
        }
    }
    if let Some(bounds) = block_bounds {
        cx.simulate_click(bounds.center(), gpui::Modifiers::none());
        tick(cx);
        assert!(
            cx.debug_bounds("story-block-popover").is_some(),
            "clicking a 3D block in Story must open the inline Liquid Glass popover"
        );
    }
}
