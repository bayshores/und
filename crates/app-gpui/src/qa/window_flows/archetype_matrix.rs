//! Gate 5: 4-archetype comprehension matrix (explained webapp + screenshot,
//! CLI/script repos, Jupyter notebook with plots & DataFrames, and a
//! manifest-less colliding-filename repo).

use gpui::{px, Entity, TestAppContext, VisualTestContext};

use super::geometry::{assert_bespoke_canvas, assert_quiz_sync, assert_story_anti_slop};
use crate::config::TestConfigFolder;
use crate::qa::harness::{open_project_window, tick, wait_for_selector, QaFixtureProject};
use crate::views::welcome::ShellWindow;
use crate::{CloseOverlay, TabQuiz, TabStory};

fn assert_story_and_quiz_baseline(
    window: &Entity<ShellWindow>,
    cx: &mut VisualTestContext,
    expect_exact_four_quiz: bool,
    label: &str,
) {
    cx.update(|w, cx| w.dispatch_action(Box::new(TabStory), cx));
    tick(cx);
    assert_bespoke_canvas(cx, &format!("{label} Story"));
    assert!(
        cx.debug_bounds("story-floating-bar").is_some(),
        "{label}: missing story-floating-bar"
    );
    assert_story_anti_slop(window, cx, &format!("{label} Story"));

    cx.update(|w, cx| w.dispatch_action(Box::new(TabQuiz), cx));
    tick(cx);
    assert_quiz_sync(window, cx, expect_exact_four_quiz, &format!("{label} Quiz"));
}

/// Gate 5: Extensive 4-archetype comprehension matrix (zero overfitting):
/// 1. Full-stack web app (`fixtures/webapp` — explained + UI screenshot)
/// 2. CLI / script repo (`fixtures/cli-rust` & `fixtures/python`)
/// 3. Jupyter Notebook / Data Science repo (`fixtures/notebook-ds`)
/// 4. Manifest-less / README-less multi-folder plain repo with colliding filenames
#[gpui::test]
fn gate5_multi_project_comprehension_matrix(cx: &mut TestAppContext) {
    let _config = TestConfigFolder::new();

    // --- Archetype 1: Explained full-stack web app + UI screenshot ---
    {
        let project = QaFixtureProject::explained_webapp("gate5-webapp", true);
        let (window, cx) = open_project_window(project.path(), true, cx);
        assert_bespoke_canvas(cx, "Gate5 webapp Map");

        let visuals = window.read_with(cx, |w, _| w.qa_active_visual_ids());
        assert!(
            !visuals.is_empty(),
            "Gate5 webapp: expected attached UI screenshot standing in 3D"
        );
        assert!(window.update(cx, |w, cx| w.qa_open_visual_lightbox(false, cx)));
        tick(cx);
        assert!(wait_for_selector(cx, "visual-lightbox-panel").size.width > px(200.0));
        assert!(cx.debug_bounds("visual-lightbox-image").is_some());
        window.update(cx, |w, cx| w.qa_close_visual_lightbox(cx));
        tick(cx);

        // Layered How it works: conceptual stages first, then Show code reveals canvas tray.
        assert!(window.update(cx, |w, cx| w.qa_start_feature_walk(cx)));
        tick(cx);
        assert!(wait_for_selector(cx, "walk-stage-card").size.width > px(200.0));
        assert!(
            !window.read_with(cx, |w, _| w.qa_has_walk_tray()),
            "Gate5 webapp: walkthrough must hide bottom code tray until Show code is clicked"
        );
        assert!(
            cx.debug_bounds("walk-stage-code-well").is_none(),
            "Gate5 webapp: must never render a duplicate clipped code well inside walk-stage-card"
        );
        let toggle_code = wait_for_selector(cx, "walk-toggle-code-btn").center();
        cx.simulate_click(toggle_code, gpui::Modifiers::none());
        tick(cx);
        assert!(
            window.read_with(cx, |w, _| w.qa_has_walk_tray()),
            "Gate5 webapp: clicking Show code must reveal the full wrapped bottom code tray"
        );
        assert!(
            cx.debug_bounds("walk-stage-code-well").is_none(),
            "Gate5 webapp: Show code must reveal the canvas tray, never a second code preview"
        );
        window.update(cx, |w, cx| w.qa_stop_walk(cx));
        tick(cx);

        // Ask bar trigger opens Ask card.
        let ask_btn = wait_for_selector(cx, "ask-bar-trigger-btn").center();
        cx.simulate_click(ask_btn, gpui::Modifiers::none());
        tick(cx);
        assert!(window.read_with(cx, |w, _| w.qa_ask_bar_open()));
        assert!(cx.debug_bounds("ask-bar-card").is_some());
        cx.update(|w, cx| w.dispatch_action(Box::new(CloseOverlay), cx));
        tick(cx);

        assert_story_and_quiz_baseline(&window, cx, true, "Gate5 webapp");
    }

    // --- Archetype 2: CLI / script repos (`fixtures/cli-rust` & `fixtures/python`) ---
    for fixture_name in ["cli-rust", "python"] {
        let project = QaFixtureProject::from_fixture(fixture_name, "gate5-cli");
        let (window, cx) = open_project_window(project.path(), true, cx);
        assert_bespoke_canvas(cx, &format!("Gate5 {fixture_name} Map"));

        let ask_btn = wait_for_selector(cx, "ask-bar-trigger-btn").center();
        cx.simulate_click(ask_btn, gpui::Modifiers::none());
        tick(cx);
        assert!(cx.debug_bounds("ask-bar-card").is_some());
        cx.update(|w, cx| w.dispatch_action(Box::new(CloseOverlay), cx));
        tick(cx);

        window.update_in(cx, |w, win, cx| w.open_search(win, cx));
        tick(cx);
        assert!(cx.debug_bounds("search-result-0").is_some());
        window.update_in(cx, |w, win, cx| w.close_search(win, cx));
        tick(cx);

        assert_story_and_quiz_baseline(&window, cx, false, &format!("Gate5 {fixture_name}"));
    }

    // --- Archetype 3: Jupyter Notebook / Data Science repo (`fixtures/notebook-ds`) ---
    {
        let project = QaFixtureProject::from_fixture("notebook-ds", "gate5-nb");
        let (window, cx) = open_project_window(project.path(), true, cx);
        assert_bespoke_canvas(cx, "Gate5 notebook-ds Map");

        let visuals = window.read_with(cx, |w, _| w.qa_active_visual_ids());
        let has_plot = visuals.iter().any(|(_, is_table)| !*is_table);
        let has_table = visuals.iter().any(|(_, is_table)| *is_table);
        assert!(
            has_plot && has_table,
            "Gate5 notebook-ds: expected auto-loaded PNG plot AND native DataFrame table in 3D, got {visuals:?}"
        );

        let table_id = visuals
            .iter()
            .find(|(_, is_table)| *is_table)
            .map(|(id, _)| *id)
            .unwrap();
        let table_hit = window.read_with(cx, |w, _| {
            w.qa_parts_hit_bounds(crate::canvas::parts_frame::Target::Screen(table_id))
        });
        if let Some(bounds) = table_hit {
            cx.simulate_click(bounds.center(), gpui::Modifiers::none());
            tick(cx);
        } else {
            assert!(window.update(cx, |w, cx| w.qa_open_visual_lightbox(true, cx)));
            tick(cx);
        }
        assert!(wait_for_selector(cx, "visual-lightbox-panel").size.width > px(240.0));
        assert!(
            cx.debug_bounds("visual-lightbox-table").is_some(),
            "Gate5 notebook-ds: missing visual-lightbox-table"
        );
        assert!(
            cx.debug_bounds("visual-lightbox-table-header").is_some(),
            "Gate5 notebook-ds: missing visual-lightbox-table-header"
        );
        assert!(
            cx.debug_bounds("visual-lightbox-code").is_some(),
            "Gate5 notebook-ds: missing generating cell code in visual-lightbox-code"
        );

        assert!(window.update(cx, |w, cx| w.qa_open_visual_lightbox(false, cx)));
        tick(cx);
        assert!(cx.debug_bounds("visual-lightbox-image").is_some());
        assert!(cx.debug_bounds("visual-lightbox-code").is_some());
        window.update(cx, |w, cx| w.qa_close_visual_lightbox(cx));
        tick(cx);

        assert_story_and_quiz_baseline(&window, cx, false, "Gate5 notebook-ds");
    }

    // --- Archetype 4: Manifest-less / README-less multi-folder plain repo ---
    {
        let project = QaFixtureProject::manifestless_colliding("gate5-plain");
        let (window, cx) = open_project_window(project.path(), true, cx);
        assert_bespoke_canvas(cx, "Gate5 manifestless Map");

        window.update_in(cx, |w, win, cx| w.open_search(win, cx));
        window.update(cx, |w, cx| w.qa_set_search_query("words.c", cx));
        tick(cx);
        let results = window.read_with(cx, |w, _| w.qa_search_results());
        let paths: Vec<&str> = results.iter().map(|(_, p)| p.as_str()).collect();
        assert!(
            paths.contains(&"alpha/words.c") && paths.contains(&"beta/words.c"),
            "Gate5 manifestless: Find must return both colliding words.c files, got {results:?}"
        );
        window.update_in(cx, |w, win, cx| w.close_search(win, cx));
        tick(cx);

        cx.update(|w, cx| w.dispatch_action(Box::new(TabStory), cx));
        tick(cx);
        let canvas_w = f32::from(wait_for_selector(cx, "canvas-mode-parts").size.width);
        assert!(
            canvas_w >= 1400.0,
            "Gate5 manifestless: Story must be full-canvas"
        );
        assert_story_anti_slop(&window, cx, "Gate5 manifestless");

        cx.update(|w, cx| w.dispatch_action(Box::new(TabQuiz), cx));
        tick(cx);
        assert_quiz_sync(&window, cx, true, "Gate5 manifestless");
    }
}
