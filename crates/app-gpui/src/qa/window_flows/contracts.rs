//! Gate 2 behavioral UI contracts: Quiz A/B/C/D 1-to-1 3D sync, Walkthrough
//! clickable input & KeepSaid guard, Code tray 120-char line wrapping, and
//! Projects popover / temporary-path hygiene.

use std::path::{Path, PathBuf};

use gpui::{BorrowAppContext, TestAppContext};

use super::geometry::{assert_quiz_sync, bottom};
use crate::canvas::parts_follow::{Way, WaySource, WayStop};
use crate::canvas::parts_frame::{ActionKey, DrawOp, PartsColors, Target, Thing};
use crate::canvas::parts_tray;
use crate::config::TestConfigFolder;
use crate::qa::harness::{
    open_project_window, simulate_text, tick, wait_for_selector, QaFixtureProject,
};
use crate::qa::perf_fixtures::CountingMeasure;
use crate::theme::{ThemeId, ThemeStore, ThemeTokens};
use crate::{TabMap, TabQuiz};

/// Gate 2: Quiz unique A/B/C/D synced 1-to-1 with 3D markers, Walkthrough final
/// step clickable input & KeepSaid guard, Code tray 120-char line wrapping with
/// zero truncation, and Projects popover / config path hygiene.
#[gpui::test]
fn gate2_behavioral_ui_contracts(cx: &mut TestAppContext) {
    let _config = TestConfigFolder::new();
    let project = QaFixtureProject::explained_webapp("gate2", false);
    let (window, cx) = open_project_window(project.path(), true, cx);

    // 1. Quiz: 4 strictly unique ordered labels ["A", "B", "C", "D"] synced 1-to-1 with 3D QuizFocus.
    cx.update(|window, cx| window.dispatch_action(Box::new(TabQuiz), cx));
    tick(cx);
    assert_quiz_sync(&window, cx, true, "Gate2 Quiz");
    let mut prev_bottom = 0.0f32;
    let choice_sels = [
        ("quiz-choice-btn-0", "quiz-choice-letter-0"),
        ("quiz-choice-btn-1", "quiz-choice-letter-1"),
        ("quiz-choice-btn-2", "quiz-choice-letter-2"),
        ("quiz-choice-btn-3", "quiz-choice-letter-3"),
    ];
    for (idx, (btn_sel, badge_sel)) in choice_sels.into_iter().enumerate() {
        let btn = wait_for_selector(cx, btn_sel);
        let badge = wait_for_selector(cx, badge_sel);
        assert!(f32::from(badge.size.width) >= 24.0 && f32::from(badge.size.height) >= 24.0);
        assert!(
            f32::from(btn.origin.y) >= prev_bottom - 0.5,
            "Quiz choice {idx} overlaps previous choice"
        );
        prev_bottom = bottom(btn);
    }

    // 2. Walkthrough final step: clickable Target::WalkExplainInput bounds exist;
    //    ActionKey::KeepSaid stays dimmed/refused while empty and enables cleanly on valid input.
    cx.update(|window, cx| window.dispatch_action(Box::new(TabMap), cx));
    tick(cx);
    assert!(
        window.update(cx, |w, cx| w.qa_start_feature_walk(cx)),
        "explained webapp must start feature walkthrough"
    );
    tick(cx);
    for _ in 0..16 {
        if window.read_with(cx, |w, _| w.qa_at_feature_last_stop()) {
            break;
        }
        cx.simulate_keystrokes("right");
        tick(cx);
    }
    assert!(
        window.read_with(cx, |w, _| w.qa_at_feature_last_stop()),
        "walkthrough must reach final stop"
    );

    let input_bounds = window
        .read_with(cx, |w, _| w.qa_parts_hit_bounds(Target::WalkExplainInput))
        .expect("final walkthrough stop must paint clickable Target::WalkExplainInput bounds");
    assert!(
        f32::from(input_bounds.size.width) >= 120.0 && f32::from(input_bounds.size.height) >= 24.0,
        "WalkExplainInput bounds too small: {input_bounds:?}"
    );
    assert!(
        window.read_with(cx, |w, _| w.qa_action_is_dimmed(ActionKey::KeepSaid)),
        "KeepSaid must be visually dimmed while input is empty"
    );
    let keep_bounds = window
        .read_with(cx, |w, _| {
            w.qa_parts_hit_bounds(Target::Key(ActionKey::KeepSaid))
        })
        .expect("KeepSaid button must have clickable hit bounds");
    cx.simulate_click(keep_bounds.center(), gpui::Modifiers::none());
    tick(cx);
    assert!(
        window.read_with(cx, |w, _| w.qa_at_feature_last_stop()
            && w.qa_walk_explain_refused().is_some()),
        "clicking KeepSaid while empty must refuse inline and stay on final stop"
    );

    // Click the input field, type a valid explanation, verify KeepSaid enables and saves!
    cx.simulate_click(input_bounds.center(), gpui::Modifiers::none());
    tick(cx);
    simulate_text(cx, "you pick a video and send it to the server");
    assert!(
        !window.read_with(cx, |w, _| w.qa_action_is_dimmed(ActionKey::KeepSaid)),
        "KeepSaid must become visually enabled once valid input is typed"
    );
    let keep_bounds = window
        .read_with(cx, |w, _| {
            w.qa_parts_hit_bounds(Target::Key(ActionKey::KeepSaid))
        })
        .expect("KeepSaid hit bounds after typing");
    cx.simulate_click(keep_bounds.center(), gpui::Modifiers::none());
    tick(cx);
    assert!(
        window.read_with(cx, |w, _| w.qa_walk_has_lit()),
        "clicking enabled KeepSaid must save explanation and light up the feature"
    );

    // 3. Code tray: 120-char real code line wraps cleanly with zero silent truncation.
    let long_line = "export async function uploadVideoStreamWithRetry(scanId: string, payload: Blob, attemptLimit: number): Promise<Response> {";
    assert!(
        long_line.chars().count() >= 120,
        "test line must be >= 120 chars (got {})",
        long_line.chars().count()
    );
    let way = Way {
        source: WaySource::Feature("uploading-a-video".to_string()),
        title: "uploading a video".to_string(),
        about: None,
        from_start: true,
        stages: Vec::new(),
        stops: vec![WayStop {
            node: 0,
            name: "uploadVideoStreamWithRetry".to_string(),
            path: "src/api.ts".to_string(),
            line: 12,
            last: 12,
            leads: und_core::request_chain::Leads::Sends,
            side: None,
            on: crate::canvas::parts_follow::StopOn::Nowhere,
            code: vec![
                (11, "// upload helper".to_string()),
                (12, long_line.to_string()),
                (13, "  return fetch('/scans');".to_string()),
            ],
            diff_kinds: Vec::new(),
            change: None,
            said: Some("uploads the selected video".to_string()),
            notes: Vec::new(),
        }],
        agent: None,
    };
    let tokens = ThemeTokens::builtin(&ThemeId::StaticNoir).expect("StaticNoir theme");
    let colors = PartsColors::of(&tokens);
    let measure = CountingMeasure::new();
    let content = parts_tray::content(&way, 0, 120.0, &colors, &measure);
    let tray_bounds = gpui::Bounds {
        origin: gpui::point(0.0_f32, 0.0_f32),
        size: gpui::size(content.width, content.height),
    };
    let ops = parts_tray::inside_ops(
        tray_bounds,
        120.0,
        &content,
        1.0,
        &colors,
        &colors.code,
        &measure,
    );
    let mut wrapped_rows: Vec<(f32, String)> = Vec::new();
    for op in &ops {
        if let DrawOp::StyledLine {
            text,
            at,
            what: Thing::PanelCode,
            ..
        } = op
        {
            if !text.starts_with("// upload") && !text.contains("fetch('/scans')") {
                assert!(
                    !text.contains('…'),
                    "120-char code line was truncated instead of wrapped: {text:?}"
                );
                wrapped_rows.push((at.y, text.clone()));
            }
        }
    }
    let unique_y: std::collections::BTreeSet<i32> = wrapped_rows
        .iter()
        .map(|(y, _)| (*y * 10.0).round() as i32)
        .collect();
    assert!(
        unique_y.len() >= 2,
        "expected 120-char line to wrap across >=2 rows, got {wrapped_rows:?}"
    );
    let joined: String = wrapped_rows
        .iter()
        .map(|(_, s)| s.as_str())
        .collect::<Vec<_>>()
        .join("");
    for token in [
        "uploadVideoStreamWithRetry",
        "scanId: string",
        "payload: Blob",
        "attemptLimit: number",
        "Promise<Response>",
    ] {
        assert!(
            joined.contains(token),
            "wrapped 120-char line silently dropped `{token}`; got {joined:?}"
        );
    }

    // 4. Projects popover & config path hygiene: zero temp paths survive load/prune or show in Projects popover.
    assert!(crate::theme::is_temporary_project_path(Path::new(
        "/private/var/folders/ab/cd/T/und-qa-capture/webapp"
    )));
    assert!(crate::theme::is_temporary_project_path(Path::new(
        "/var/folders/ab/cd/T/scratch"
    )));
    assert!(crate::theme::is_temporary_project_path(Path::new(
        "/tmp/ephemeral-repo"
    )));
    assert!(crate::theme::is_temporary_project_path(project.path()));
    assert!(!crate::theme::is_temporary_project_path(Path::new(
        "/Users/example/Code/my-real-app"
    )));

    cx.update(|_, cx| {
        cx.update_global::<ThemeStore, _>(|store, _| {
            store
                .settings
                .record_recent_project(crate::theme::RecentProject {
                    path: PathBuf::from("/private/var/folders/ab/cd/T/und-qa-capture/webapp"),
                    name: "webapp".to_string(),
                    summary: "temp scratch".to_string(),
                    file_count: 10,
                    code_file_count: 8,
                    opened_at: Some(1_700_000_000),
                    explain_progress: crate::theme::ExplainProgress::None,
                });
            store.settings.prune_recent_projects();
        });
    });
    window.update(cx, |w, cx| w.toggle_projects(cx));
    tick(cx);
    assert!(cx.debug_bounds("projects-popover-card").is_some());
    let recorded = cx.update(|_, cx| cx.global::<ThemeStore>().settings.recent_projects.clone());
    assert!(
        recorded.iter().all(|r| {
            let s = r.path.to_string_lossy().to_ascii_lowercase();
            !s.contains("/private/var/folders/")
                && !s.contains("/var/folders/")
                && !crate::theme::is_temporary_project_path(&r.path)
        }),
        "temporary paths leaked into recent_projects: {recorded:?}"
    );
}
