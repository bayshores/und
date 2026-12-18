//! Headless QA test and macOS `--qa-capture` inspection hooks on `ShellWindow`.
//!
//! Kept strictly out of production builds via `#[cfg(any(test, all(target_os = "macos", feature = "qa-capture")))]`.

use super::*;

#[cfg(all(target_os = "macos", feature = "qa-capture"))]
impl ShellWindow {
    /// Starts the async git-diff scan once the project finishes scanning, and
    /// returns `true` once `proj.changes.loaded` has settled.
    pub(crate) fn ensure_project_changes_loaded(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(proj) = self.project.as_ref() else {
            return false;
        };
        if proj.changes.loaded {
            return true;
        }
        if !proj.changes.loading {
            self.refresh_changes(None, cx);
        }
        false
    }

    /// QA harness helper: opens the floating Ask bar with an optional seeded query.
    pub(crate) fn qa_open_ask_bar(
        &mut self,
        seed: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_ask_bar(seed, window, cx);
    }

    /// QA harness helper: closes the floating Ask bar.
    pub(crate) fn qa_close_ask_bar(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_ask_bar(window, cx);
    }

    /// QA harness helper: toggles the layered `Show code` / `Hide code` state
    /// during a feature walkthrough.
    pub(crate) fn qa_set_walk_code(&mut self, show: bool, cx: &mut Context<Self>) {
        self.walk_hud.show_code = show;
        cx.notify();
    }

    /// QA harness helper: returns `true` once `expected_root` has finished
    /// scanning and is the active loaded project (never fooled by a prior open project).
    pub(crate) fn qa_project_ready(&self, expected_root: &Path) -> bool {
        if self.scanning.is_some() {
            return false;
        }
        let Some(proj) = self.project.as_ref() else {
            return false;
        };
        if proj.root == expected_root {
            return true;
        }
        match (proj.root.canonicalize(), expected_root.canonicalize()) {
            (Ok(a), Ok(b)) => a == b,
            _ => false,
        }
    }
}

#[cfg(any(test, all(target_os = "macos", feature = "qa-capture")))]
impl ShellWindow {
    /// QA harness helper: opens the Visual Inspector Lightbox on the first active
    /// 3D visual matching `want_table` (table card vs image/plot card).
    pub(crate) fn qa_open_visual_lightbox(
        &mut self,
        want_table: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(proj) = self.project.as_ref() else {
            return false;
        };
        let Some(picture) = self.parts.picture(&proj.root) else {
            return false;
        };
        let (scene, _) = self.parts.active_scene_and_words(&picture);
        let active = crate::canvas::screens::active_screens(scene, &picture.screens);
        let picked = active
            .iter()
            .find(|(s, _)| s.table.is_some() == want_table)
            .map(|(s, _)| s.id);
        let Some(id) = picked else {
            return false;
        };
        self.parts.selected = Some(crate::canvas::parts_frame::Target::Screen(id));
        cx.notify();
        true
    }

    /// QA harness helper: closes any open Visual Inspector Lightbox.
    pub(crate) fn qa_close_visual_lightbox(&mut self, cx: &mut Context<Self>) {
        if self.parts.selected_screen_id().is_some() {
            self.parts.selected = None;
            cx.notify();
        }
    }

    /// QA harness helper: enters by-feature mode (when needed) and starts walking
    /// the lead explained feature on the Map tab.
    pub(crate) fn qa_start_feature_walk(&mut self, cx: &mut Context<Self>) -> bool {
        use crate::canvas::parts_frame::ActionKey;
        if !self.parts.shows_by_feature() {
            let _ = self.parts.show_by_feature();
        }
        let started = self.parts.run_feature_action(ActionKey::Walk);
        if started {
            self.walk_hud.show_code = false;
            cx.notify();
        }
        started
    }

    /// QA harness helper: exits an active walkthrough cleanly.
    pub(crate) fn qa_stop_walk(&mut self, cx: &mut Context<Self>) {
        self.parts.leave(false);
        self.walk_hud.show_code = false;
        self.parts.hide_walk_tray = false;
        cx.notify();
    }
}

#[cfg(test)]
impl ShellWindow {
    /// Returns `(search_open, search_closing, projects_open, projects_closing,
    /// themes_open, themes_closing, agent_settings_open)` for overlay switching QA.
    pub(crate) fn qa_overlay_flags(&self, cx: &App) -> (bool, bool, bool, bool, bool, bool, bool) {
        let search_open = self.project.is_some() && self.overlays.search.is_visible();
        let agent_settings_open = self.overlays.themes.is_active()
            && self.themes_popover.read(cx).active_section() == SettingsSection::Agents;
        (
            search_open,
            self.overlays.search.is_closing(),
            self.overlays.projects.is_visible(),
            self.overlays.projects.is_closing(),
            self.overlays.themes.is_visible(),
            self.overlays.themes.is_closing(),
            agent_settings_open,
        )
    }

    /// Returns `(sheet_choice_labels, focus_3d_labels)` for the active Quiz question.
    pub(crate) fn qa_quiz_labels_and_focus(&self) -> (Vec<String>, Vec<String>) {
        const LETTERS: [&str; 4] = ["A", "B", "C", "D"];
        let sheet_labels = self
            .project
            .as_ref()
            .and_then(|p| p.quiz.current_question())
            .map(|q| {
                (0..q.choices.len())
                    .map(|idx| LETTERS.get(idx).copied().unwrap_or("?").to_string())
                    .collect()
            })
            .unwrap_or_default();
        let focus_labels = match self.parts.tab_focus.as_deref() {
            Some(crate::canvas::parts::TabFocus::Quiz(q)) => {
                q.choices.iter().map(|c| c.letter.to_string()).collect()
            }
            _ => Vec::new(),
        };
        (sheet_labels, focus_labels)
    }

    /// Returns all Story titles, subtitles, explanations, and summary bullets.
    pub(crate) fn qa_story_texts(&self, cx: &App) -> Vec<String> {
        let Some(state) = self.story_state.as_ref() else {
            return Vec::new();
        };
        let s = state.read(cx);
        let mut out = vec![s.what_it_is.clone()];
        for stop in &s.stops {
            out.push(stop.title.clone());
            out.push(stop.short_subtitle.clone());
            out.push(stop.explanation.clone());
        }
        out.extend(s.summary.bullets.iter().cloned());
        out
    }

    /// Returns window-coordinate bounds of a 3D canvas hit target, if painted.
    pub(crate) fn qa_parts_hit_bounds(
        &self,
        target: crate::canvas::parts_frame::Target,
    ) -> Option<gpui::Bounds<Pixels>> {
        let memo = self.parts.memo.borrow();
        let origin = memo.origin?;
        let hit = memo.hits.iter().find(|h| h.target == target)?;
        Some(gpui::Bounds {
            origin: point(
                px(origin.x + hit.area.origin.x),
                px(origin.y + hit.area.origin.y),
            ),
            size: gpui::size(px(hit.area.size.width), px(hit.area.size.height)),
        })
    }

    /// True when the active walkthrough sits on the final stop (inline explain prompt).
    pub(crate) fn qa_at_feature_last_stop(&self) -> bool {
        self.parts.at_feature_last_stop()
    }

    /// True when the inline walkthrough explanation input has a refusal notice.
    pub(crate) fn qa_walk_explain_refused(&self) -> Option<String> {
        self.parts.walk_explain.refused.clone()
    }

    /// True when at least one feature has been lit up by the user's own words.
    pub(crate) fn qa_walk_has_lit(&self) -> bool {
        self.parts.has_lit()
    }

    /// Returns `(id, is_table)` for every active 3D visual anchored in the scene.
    pub(crate) fn qa_active_visual_ids(&self) -> Vec<(i64, bool)> {
        let Some(proj) = self.project.as_ref() else {
            return Vec::new();
        };
        let Some(picture) = self.parts.picture(&proj.root) else {
            return Vec::new();
        };
        let (scene, _) = self.parts.active_scene_and_words(&picture);
        crate::canvas::screens::active_screens(scene, &picture.screens)
            .into_iter()
            .map(|(s, _)| (s.id, s.table.is_some()))
            .collect()
    }

    /// Sets the live Find search query for headless QA testing.
    pub(crate) fn qa_set_search_query(&mut self, query: &str, cx: &mut Context<Self>) {
        if let Some(proj) = self.project.as_mut() {
            proj.search_query = query.to_string();
            proj.search_selected_idx = 0;
            cx.notify();
        }
    }

    /// Returns `(plain_role, relative_path)` pairs for the current Find query.
    pub(crate) fn qa_search_results(&self) -> Vec<(String, String)> {
        let Some(proj) = self.project.as_ref() else {
            return Vec::new();
        };
        crate::views::search_modal::search_project_files(&proj.index, &proj.search_query, 12)
            .into_iter()
            .map(|m| (m.plain_role, m.relative_path))
            .collect()
    }

    /// Returns `true` when the floating Ask bar is currently open.
    pub(crate) fn qa_ask_bar_open(&self) -> bool {
        self.overlays.ask.is_active()
    }

    /// Returns the current text inside the floating Ask input.
    pub(crate) fn qa_ask_bar_query(&self) -> String {
        self.ask_bar.query.clone()
    }

    /// Returns the number of Story beats in the active project.
    pub(crate) fn qa_story_step_count(&self, cx: &App) -> usize {
        self.story_state
            .as_ref()
            .map_or(0, |s| s.read(cx).total_steps())
    }

    /// Jumps directly to a 0-based Story beat for headless QA verification.
    pub(crate) fn qa_story_go_to_step(&mut self, idx: usize, cx: &mut Context<Self>) {
        if let Some(story) = self.story_state.as_ref() {
            story.update(cx, |s, cx| {
                s.go_to_step(idx);
                cx.notify();
            });
        }
    }

    /// Returns `true` when the bottom 3D canvas code tray is currently drawn.
    pub(crate) fn qa_has_walk_tray(&self) -> bool {
        let Some(proj) = self.project.as_ref() else {
            return false;
        };
        let frame = crate::canvas::parts_explain::tests_frame_for_window(&self.parts, &proj.root);
        frame.ops.iter().any(|op| {
            matches!(
                op,
                crate::canvas::parts_frame::DrawOp::Rect {
                    what: crate::canvas::parts_frame::Thing::Tray,
                    ..
                }
            )
        })
    }

    /// Returns whether a 3D frame draw op dims `key` as disabled (`cannot`).
    /// `button_ink` dims disabled labels toward `colors.canvas` (reducing
    /// lightness contrast well below enabled ink on both dark and light themes).
    pub(crate) fn qa_action_is_dimmed(&self, key: crate::canvas::parts_frame::ActionKey) -> bool {
        let Some(proj) = self.project.as_ref() else {
            return false;
        };
        let frame = crate::canvas::parts_explain::tests_frame_for_window(&self.parts, &proj.root);
        let canvas_l = crate::canvas::parts_frame::PartsColors::of(
            &crate::theme::ThemeTokens::builtin(&crate::theme::ThemeId::StaticNoir).unwrap(),
        )
        .canvas
        .l;
        frame
            .ops
            .iter()
            .find_map(|op| match op {
                crate::canvas::parts_frame::DrawOp::Text { color, what, .. }
                    if *what == crate::canvas::parts_frame::Thing::KeyWords(key) =>
                {
                    Some((color.l - canvas_l).abs() < 0.45 || color.a < 0.7)
                }
                _ => None,
            })
            .unwrap_or(false)
    }
}
