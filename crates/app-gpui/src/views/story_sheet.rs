//! The Story panel: the six stops of the guided story, with the stop you
//! are at told in full.
//!
//! Shows `Step N of 6`, the `Jump to Map` button that leaves the story, the
//! list of stops (a click goes to that stop), the `Back to Step N` banner
//! after the picture was moved away, the key files of the stop, the three
//! lines of "Explain it in 30 seconds" with `Copy summary` at the last stop,
//! and `Next stop` / `Back` at the bottom.

use std::collections::BTreeMap;
use std::rc::Rc;
use std::time::Duration;

use gpui::{
    div, linear_color_stop, linear_gradient, point, px, rgb, rgba, svg, AnimationExt, AnyElement,
    ClickEvent, ClipboardItem, Context, Entity, FontWeight, InteractiveElement, IntoElement,
    ParentElement, Render, ScrollHandle, SharedString, StatefulInteractiveElement, Styled,
    Subscription, Window,
};

use crate::anim::{ease_out_anim, SHEET_TRANSITION_MS};
use crate::assets::FONT_UI_FAMILY;
#[allow(unused_imports)]
pub use crate::canvas::overview::{
    FileOpenCallback, StoryKeyFile, StoryState, StoryStop, StorySummary,
};
use crate::theme::{ThemeStore, ThemeTokens};
use crate::views::frame::{actions_row, idle_pill, main_pill, quiet_pill};

const MAX_KEY_FILE_CHIP_CHARS: usize = 28;

/// Callback invoked when the user clicks `Jump to Map`, `Exit story`, or `Explore the Map`.
pub type JumpToMapCallback = Rc<dyn Fn(&mut Window, &mut gpui::App)>;

/// The Story panel. `frame::workspace` gives it its width and frame.
pub struct StorySheet {
    story: Entity<StoryState>,
    on_jump_to_map: Option<JumpToMapCallback>,
    /// "quiz me", the main button of the last stop.
    on_take_quiz: Option<JumpToMapCallback>,
    on_open_file: Option<FileOpenCallback>,
    scroll_handle: ScrollHandle,
    last_step: usize,
    _story_sub: Subscription,
}

impl StorySheet {
    pub fn new(
        story: Entity<StoryState>,
        on_jump_to_map: Option<JumpToMapCallback>,
        on_take_quiz: Option<JumpToMapCallback>,
        on_open_file: Option<FileOpenCallback>,
        cx: &mut Context<Self>,
    ) -> Self {
        let initial_step = story.read(cx).current_step;
        let story_sub = cx.observe(&story, |_, _, cx| cx.notify());
        Self {
            story,
            on_jump_to_map,
            on_take_quiz,
            on_open_file,
            scroll_handle: ScrollHandle::new(),
            last_step: initial_step,
            _story_sub: story_sub,
        }
    }

    fn copy_summary(&mut self, cx: &mut Context<Self>) {
        let text = self.story.read(cx).format_30s_summary();
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        self.story.update(cx, |state, cx| {
            state.set_copied_feedback(true);
            cx.notify();
        });

        let story_handle = self.story.downgrade();
        cx.spawn(async move |_, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(2000))
                .await;
            let _ = story_handle.update(cx, |state, cx| {
                state.set_copied_feedback(false);
                cx.notify();
            });
        })
        .detach();
    }

    fn render_header(
        &self,
        state: &StoryState,
        theme: &ThemeTokens,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let is_first_step = state.current_step == 0;
        let show_jump = show_header_jump_button(state.current_step, state.total_steps());
        let on_jump = self.on_jump_to_map.clone();

        // Prominent satin-white skip button on Step 1; calm smoked glass on Steps 2..5.
        // Hidden on Step 6 where the footer already offers "Go to the map".
        let jump_btn = show_jump.then(|| {
            let mut btn = div()
                .id("story-jump-to-map-btn")
                .h(px(30.0))
                .px(px(13.0))
                .rounded_full()
                .border_1()
                .cursor_pointer()
                .flex()
                .items_center()
                .justify_center()
                .font_family(FONT_UI_FAMILY)
                .text_size(px(12.5))
                .font_weight(FontWeight::BOLD)
                .on_click(cx.listener(move |_, _: &ClickEvent, window, cx| {
                    if let Some(cb) = &on_jump {
                        cb(window, cx);
                    }
                }))
                .child("Just the map");

            if is_first_step {
                btn = btn
                    .bg(rgb(theme.primary_cta_bg))
                    .border_color(rgba(theme.border_strong))
                    .text_color(rgb(theme.primary_cta_text));
            } else {
                btn = btn
                    .bg(rgba(theme.control_bg))
                    .border_color(rgba(theme.border_subtle))
                    .text_color(rgb(theme.text_primary))
                    .hover(|s| s.bg(rgba(theme.control_hover_bg)));
            }
            btn
        });

        // Fixed 30px height keeps the chapter list steady across all 6 steps even
        // when "Just the map" hides on Step 6.
        div()
            .h(px(30.0))
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_end()
            .children(jump_btn)
            .into_any_element()
    }

    fn render_step_six_summary(
        &self,
        state: &StoryState,
        theme: &ThemeTokens,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let bullet_rows: Vec<AnyElement> = state
            .summary
            .bullets
            .iter()
            .map(|line| {
                div()
                    .w_full()
                    .flex()
                    .items_start()
                    .gap(px(9.0))
                    .child(
                        div()
                            .mt(px(3.0))
                            .w(px(3.0))
                            .h(px(13.0))
                            .flex_shrink_0()
                            .rounded_full()
                            .bg(rgb(theme.accent_outgoing)),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .font_family(FONT_UI_FAMILY)
                            .text_size(px(12.5))
                            .line_height(px(18.0))
                            .text_color(rgb(theme.text_primary))
                            .child(line.clone()),
                    )
                    .into_any_element()
            })
            .collect();

        let copy_label = if state.copied_feedback {
            "Copied"
        } else {
            "Copy this"
        };

        div()
            .w_full()
            .rounded(px(12.0))
            .bg(rgb(theme.surface_primary))
            .border_1()
            .border_color(rgba(theme.border_subtle))
            .p(px(12.0))
            .flex()
            .flex_col()
            .gap(px(9.0))
            .children(bullet_rows)
            .child(
                div().pt(px(2.0)).flex().items_center().justify_end().child(
                    div()
                        .id("story-copy-summary-btn")
                        .h(px(30.0))
                        .px(px(12.0))
                        .rounded(px(8.0))
                        .bg(rgb(theme.surface_elevated))
                        .border_1()
                        .border_color(rgba(theme.border_strong))
                        .cursor_pointer()
                        .flex()
                        .items_center()
                        .justify_center()
                        .font_family(FONT_UI_FAMILY)
                        .text_size(px(12.0))
                        .font_weight(FontWeight::BOLD)
                        .text_color(rgb(theme.text_primary))
                        .hover(|s| s.bg(rgba(theme.control_hover_bg)))
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.copy_summary(cx);
                        }))
                        .child(copy_label),
                ),
            )
            .into_any_element()
    }

    fn render_chapter_list(
        &self,
        state: &StoryState,
        theme: &ThemeTokens,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let rows: Vec<AnyElement> = state
            .stops
            .iter()
            .enumerate()
            .map(|(idx, stop)| {
                let is_active = idx == state.current_step;
                let row_id = SharedString::from(format!("story-stop-row-{idx}"));

                let mut row = div()
                    .id(row_id)
                    // For a test: where this row is drawn.
                    .debug_selector(|| format!("story-stop-row-{idx}"))
                    .w_full()
                    .rounded(px(8.0))
                    .px(px(10.0))
                    .py(px(5.0))
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.story.update(cx, |s, cx| {
                            if s.step_number() != idx + 1 {
                                crate::sound::play(crate::sound::Moment::WalkStep);
                            }
                            s.go_to_step(idx);
                            cx.notify();
                        });
                    }));

                if is_active {
                    row = row.bg(rgba(theme.control_active_bg));
                } else {
                    row = row.hover(|s| s.bg(rgba(theme.control_hover_bg)));
                }

                // Compact single-line rows reclaim ~100px above the fold so Step 6's
                // summary and Copy button fit cleanly, while keeping every row's height
                // constant so nothing jumps when moving between steps.
                row.child(
                    // Crisp left glacier-blue rail on the active stop only.
                    div()
                        .w(px(3.0))
                        .h(px(16.0))
                        .flex_shrink_0()
                        .rounded_full()
                        .bg(if is_active {
                            rgb(theme.accent_outgoing)
                        } else {
                            rgba(0x0000_0000)
                        }),
                )
                .child(
                    div()
                        .min_w_0()
                        .flex_1()
                        .truncate()
                        .font_family(FONT_UI_FAMILY)
                        .text_size(px(13.0))
                        .font_weight(if is_active {
                            FontWeight::BOLD
                        } else {
                            FontWeight::MEDIUM
                        })
                        .text_color(if is_active {
                            rgb(theme.text_primary)
                        } else {
                            rgb(theme.text_secondary)
                        })
                        .child(stop.title.clone()),
                )
                .into_any_element()
            })
            .collect();

        // No heading and no box: the panel is the frame. No width is set
        // here: the list is stretched to the width of what holds it. With
        // a width of 100% it came out 48 pixels narrower on every stop but
        // the first.
        div()
            .flex()
            .flex_col()
            .gap(px(2.0))
            .children(rows)
            .into_any_element()
    }

    fn render_key_files(
        &self,
        files: &[StoryKeyFile],
        theme: &ThemeTokens,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if files.is_empty() {
            return None;
        }
        let visible_files = &files[..files.len().min(3)];
        let labels = story_key_file_labels(visible_files);
        let chips: Vec<AnyElement> = visible_files
            .iter()
            .zip(labels)
            .enumerate()
            .map(|(idx, (file, label))| {
                let file_id = file.id.clone();
                let on_open_file = self.on_open_file.clone();
                let chip_id = SharedString::from(format!("story-key-file-{idx}"));

                div()
                    .id(chip_id)
                    .h(px(28.0))
                    // Room for a disambiguated label ("view · app-gpui"); the row wraps.
                    .max_w(px(230.0))
                    .px(px(9.0))
                    .rounded(px(8.0))
                    .bg(rgb(theme.surface_primary))
                    .border_1()
                    .border_color(rgba(theme.border_subtle))
                    .cursor_pointer()
                    .hover(|s| s.bg(rgb(theme.surface_elevated)))
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .on_click(cx.listener(move |_, _: &ClickEvent, window, cx| {
                        if let Some(cb) = &on_open_file {
                            cb(file_id.clone(), window, cx);
                        }
                    }))
                    .children(file.icon_path.map(|icon| {
                        svg()
                            .path(icon)
                            .w(px(13.0))
                            .h(px(13.0))
                            .flex_shrink_0()
                            .text_color(rgb(theme.accent_outgoing))
                    }))
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .font_family(FONT_UI_FAMILY)
                            .text_size(px(12.5))
                            .font_weight(FontWeight::NORMAL)
                            .text_color(rgb(theme.text_primary))
                            .child(label),
                    )
                    .into_any_element()
            })
            .collect();

        Some(
            div()
                .w_full()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(8.0))
                .child(
                    div()
                        .flex_shrink_0()
                        .font_family(FONT_UI_FAMILY)
                        .text_size(px(12.5))
                        .font_weight(FontWeight::BOLD)
                        .text_color(rgb(theme.text_muted))
                        .child("files to look at"),
                )
                .child(
                    div()
                        .min_w_0()
                        .flex_1()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .justify_end()
                        .gap(px(6.0))
                        .children(chips),
                )
                .into_any_element(),
        )
    }

    fn render_footer(
        &self,
        state: &StoryState,
        theme: &ThemeTokens,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let is_first = state.current_step == 0;
        let is_last = state.current_step + 1 >= state.total_steps();
        let on_jump = self.on_jump_to_map.clone();
        let on_quiz = self.on_take_quiz.clone();

        let buttons =
            story_footer_buttons(is_first, is_last)
                .into_iter()
                .map(|button| match button {
                    StoryFooterButton::BackIdle => idle_pill("story-prev-btn", "Back", theme)
                        .debug_selector(|| "story-prev-btn".to_string())
                        .into_any_element(),
                    StoryFooterButton::Back => quiet_pill("story-prev-btn", "Back", theme)
                        .debug_selector(|| "story-prev-btn".to_string())
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.story.update(cx, |s, cx| {
                                s.prev_step();
                                cx.notify();
                            });
                        }))
                        .into_any_element(),
                    StoryFooterButton::Next | StoryFooterButton::QuizMe => {
                        let on_quiz = on_quiz.clone();
                        let label = if matches!(button, StoryFooterButton::QuizMe) {
                            "Quiz me"
                        } else {
                            "Next"
                        };
                        main_pill("story-next-btn", label, theme)
                            .debug_selector(|| "story-next-btn".to_string())
                            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                if is_last {
                                    if let Some(cb) = &on_quiz {
                                        cb(window, cx);
                                    }
                                } else {
                                    this.story.update(cx, |s, cx| {
                                        s.next_step();
                                        cx.notify();
                                    });
                                }
                            }))
                            .into_any_element()
                    }
                    StoryFooterButton::GoToMap => {
                        let on_jump = on_jump.clone();
                        quiet_pill("story-explore-map-btn", "Go to the map", theme)
                            .debug_selector(|| "story-explore-map-btn".to_string())
                            .on_click(move |_: &ClickEvent, window, cx| {
                                if let Some(cb) = &on_jump {
                                    cb(window, cx);
                                }
                            })
                            .into_any_element()
                    }
                });

        actions_row()
            .flex_shrink_0()
            .pt(px(10.0))
            .border_t_1()
            .border_color(rgba(theme.border_subtle))
            .children(buttons)
            .into_any_element()
    }
}

impl Render for StorySheet {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.global::<ThemeStore>().active.clone();
        let state = self.story.read(cx).clone();
        let stop = state.current_stop().clone();
        let is_step_six = state.current_step + 1 == state.total_steps();

        // Reveal Step 6's summary and Copy button when switching to the last stop
        // in shorter windows; return to the top of the list on earlier steps.
        if state.current_step != self.last_step {
            self.last_step = state.current_step;
            if is_step_six {
                self.scroll_handle.scroll_to_bottom();
            } else {
                self.scroll_handle.set_offset(point(px(0.0), px(0.0)));
            }
        }

        let summary_card = is_step_six.then(|| self.render_step_six_summary(&state, &theme, cx));
        let chapter_list = self.render_chapter_list(&state, &theme, cx);
        let key_files_section = self.render_key_files(&stop.key_files, &theme, cx);

        // The one part of the panel that changes with a step: the full
        // text of the stop you are at, with what belongs to it. It fades
        // in where it stands. The list over it stays as it is.
        let step_num = state.step_number();
        let stop_in_full = div()
            .debug_selector(|| "story-stop-in-full".to_string())
            .w_full()
            .pt(px(12.0))
            .border_t_1()
            .border_color(rgba(theme.border_subtle))
            .flex()
            .flex_col()
            .gap(px(10.0))
            .child(
                div()
                    .font_family(FONT_UI_FAMILY)
                    .text_size(px(13.0))
                    .line_height(px(19.0))
                    .text_color(rgb(theme.text_primary))
                    .child(stop.explanation),
            )
            .children(summary_card)
            .children(key_files_section)
            .with_animation(
                SharedString::from(format!("story-stop-in-full-{step_num}")),
                ease_out_anim(SHEET_TRANSITION_MS),
                |el, t| el.opacity(0.25 + 0.75 * t),
            );

        // As wide as the panel, whatever the text of a stop: without this
        // the list is only as wide as its longest line, and that changes
        // with the stop.
        let body = div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(12.0))
            .child(chapter_list)
            .child(stop_in_full);

        let bottom_fade = div()
            .absolute()
            .left_0()
            .right_0()
            .bottom_0()
            .h(px(18.0))
            .bg(linear_gradient(
                180.0,
                linear_color_stop(rgba(theme.surface_sheet << 8), 0.0),
                linear_color_stop(rgb(theme.surface_sheet), 1.0),
            ));

        div()
            .id("story-sheet-panel")
            .size_full()
            .px(px(22.0))
            .py(px(18.0))
            .flex()
            .flex_col()
            .justify_between()
            .gap(px(8.0))
            .child(self.render_header(&state, &theme, cx))
            .child(
                div()
                    .relative()
                    .w_full()
                    .flex_1()
                    .min_h_0()
                    .overflow_hidden()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .id("story-sheet-scroll-body")
                            .w_full()
                            .flex_1()
                            .min_h_0()
                            .overflow_y_scroll()
                            .track_scroll(&self.scroll_handle)
                            .pr(px(2.0))
                            .pb(px(18.0))
                            .child(body),
                    )
                    .child(bottom_fade),
            )
            .child(self.render_footer(&state, &theme, cx))
    }
}

/// Returns whether the top-right "Just the map" button should show.
/// Hidden on the final stop where the footer already offers "Go to the map".
pub(crate) fn show_header_jump_button(current_step: usize, total_steps: usize) -> bool {
    total_steps == 0 || current_step + 1 < total_steps
}

/// Builds disambiguated, cleanly truncated chip labels for `files to look at`.
///
/// When two files share the same display label (or carry a long raw path suffix
/// from a prior fallback), distinguishes them using the shortest unique parent
/// folder or filename segment (for example `view · app-gpui` vs `view · core`)
/// and truncates long labels cleanly with `…`.
pub(crate) fn story_key_file_labels(files: &[StoryKeyFile]) -> Vec<String> {
    if files.is_empty() {
        return Vec::new();
    }

    let base_roles: Vec<String> = files
        .iter()
        .map(|file| normalize_base_role(&file.plain_role))
        .collect();

    let mut groups: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    for (idx, base) in base_roles.iter().enumerate() {
        groups
            .entry(base.to_ascii_lowercase())
            .or_default()
            .push(idx);
    }

    let mut labels: Vec<String> = base_roles.clone();
    for indices in groups.values() {
        if indices.len() < 2 {
            continue;
        }
        let qualifiers = shortest_unique_file_qualifiers(
            &indices
                .iter()
                .map(|&idx| (files[idx].id.as_str(), files[idx].part_name.as_str()))
                .collect::<Vec<_>>(),
        );
        for (&idx, qualifier) in indices.iter().zip(qualifiers) {
            if qualifier.is_empty() {
                labels[idx] = base_roles[idx].clone();
            } else {
                labels[idx] = format!("{} · {}", base_roles[idx], qualifier);
            }
        }
    }

    labels
        .into_iter()
        .map(|label| truncate_chip_label(&label, MAX_KEY_FILE_CHIP_CHARS))
        .collect()
}

/// Strips a raw slash-containing path suffix (`"view · crates/a/b/view.rs"` -> `"view"`)
/// so the sheet can re-disambiguate with the shortest unique folder instead of clipping
/// a long path prefix.
fn normalize_base_role(plain_role: &str) -> String {
    let trimmed = plain_role.trim();
    if let Some((head, tail)) = trimmed.split_once(" · ") {
        if tail.contains('/') {
            return head.trim().to_string();
        }
    }
    trimmed.to_string()
}

/// Picks the shortest unique human-readable qualifier for each `(file_id, part_name)`
/// in a colliding group.
fn shortest_unique_file_qualifiers(items: &[(&str, &str)]) -> Vec<String> {
    // 1. Distinct non-empty part names if they are short enough to read cleanly.
    let parts: Vec<&str> = items.iter().map(|(_, part)| part.trim()).collect();
    if parts
        .iter()
        .all(|p| !p.is_empty() && p.chars().count() <= 18)
        && all_unique_ci(&parts)
    {
        return parts.into_iter().map(str::to_string).collect();
    }

    // 2. Distinct filenames (e.g. `main.tsx` vs `index.tsx`).
    let file_names: Vec<&str> = items
        .iter()
        .map(|(id, _)| id.rsplit('/').next().unwrap_or(*id))
        .collect();
    if all_unique_ci(&file_names) {
        return file_names.into_iter().map(str::to_string).collect();
    }

    // 3. Shortest differentiating ancestor folder walking right-to-left.
    //    Try meaningful folders first (skipping generic directories like `src` or `lib`)
    //    so `crates/core/src/view.rs` resolves to `core` rather than `src`.
    let segments: Vec<Vec<&str>> = items
        .iter()
        .map(|(id, _)| id.split('/').filter(|s| !s.is_empty()).collect())
        .collect();
    let meaningful_dirs: Vec<Vec<&str>> = segments
        .iter()
        .map(|segs| {
            let dirs = &segs[..segs.len().saturating_sub(1)];
            let filtered: Vec<&str> = dirs
                .iter()
                .copied()
                .filter(|d| !matches!(d.to_ascii_lowercase().as_str(), "src" | "lib"))
                .collect();
            if filtered.is_empty() {
                dirs.to_vec()
            } else {
                filtered
            }
        })
        .collect();
    let max_meaningful = meaningful_dirs.iter().map(|s| s.len()).max().unwrap_or(0);
    for up in 0..max_meaningful {
        let candidates: Vec<&str> = meaningful_dirs
            .iter()
            .map(|dirs| {
                if dirs.len() > up {
                    dirs[dirs.len() - 1 - up]
                } else {
                    dirs.first().copied().unwrap_or("")
                }
            })
            .collect();
        if candidates.iter().all(|c| !c.is_empty()) && all_unique_ci(&candidates) {
            return candidates.into_iter().map(str::to_string).collect();
        }
    }

    let max_depth = segments.iter().map(|s| s.len()).max().unwrap_or(1);

    // Try a single raw parent folder at distance `up` from the filename.
    for up in 1..max_depth {
        let candidates: Vec<&str> = segments
            .iter()
            .map(|segs| {
                if segs.len() > up {
                    segs[segs.len() - 1 - up]
                } else {
                    segs.first().copied().unwrap_or("")
                }
            })
            .collect();
        if candidates.iter().all(|c| !c.is_empty()) && all_unique_ci(&candidates) {
            return candidates.into_iter().map(str::to_string).collect();
        }
    }

    // 4. Shortest unique trailing `parent/file` suffix.
    for take in 2..=max_depth {
        let candidates: Vec<String> = segments
            .iter()
            .map(|segs| {
                let start = segs.len().saturating_sub(take);
                segs[start..].join("/")
            })
            .collect();
        let refs: Vec<&str> = candidates.iter().map(String::as_str).collect();
        if all_unique_ci(&refs) {
            return candidates;
        }
    }

    items.iter().map(|(id, _)| (*id).to_string()).collect()
}

fn all_unique_ci(values: &[&str]) -> bool {
    let mut seen: Vec<String> = values.iter().map(|v| v.to_ascii_lowercase()).collect();
    seen.sort();
    seen.dedup();
    seen.len() == values.len()
}

/// Truncates a long chip label cleanly on char boundaries with a single `…`.
pub(crate) fn truncate_chip_label(label: &str, max_chars: usize) -> String {
    if label.chars().count() <= max_chars {
        return label.to_string();
    }
    let keep = max_chars.saturating_sub(1);
    let cut = label
        .char_indices()
        .nth(keep)
        .map(|(idx, _)| idx)
        .unwrap_or(label.len());
    format!("{}…", label[..cut].trim_end())
}

/// Buttons shown in the Story footer, in left-to-right slot order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum StoryFooterButton {
    BackIdle,
    Back,
    Next,
    QuizMe,
    GoToMap,
}

/// Returns the Story footer buttons in steady left-to-right order:
/// "Back" always holds slot 0 to the left of the forward action ("Next" / "Quiz me")
/// in slot 1, and "Go to the map" appends in slot 2 on the last stop.
pub(crate) fn story_footer_buttons(is_first: bool, is_last: bool) -> Vec<StoryFooterButton> {
    let mut buttons = vec![if is_first {
        StoryFooterButton::BackIdle
    } else {
        StoryFooterButton::Back
    }];
    if is_last {
        buttons.push(StoryFooterButton::QuizMe);
        buttons.push(StoryFooterButton::GoToMap);
    } else {
        buttons.push(StoryFooterButton::Next);
    }
    buttons
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key_file(id: &str, role: &str, part: &str) -> StoryKeyFile {
        StoryKeyFile {
            id: id.to_string(),
            plain_role: role.to_string(),
            file_name: id.rsplit('/').next().unwrap_or(id).to_string(),
            part_name: part.to_string(),
            icon_path: None,
        }
    }

    #[test]
    fn story_footer_keeps_back_in_slot_zero_left_of_forward_action() {
        let first = story_footer_buttons(true, false);
        let middle = story_footer_buttons(false, false);
        let last = story_footer_buttons(false, true);

        assert_eq!(
            first,
            vec![StoryFooterButton::BackIdle, StoryFooterButton::Next]
        );
        assert_eq!(
            middle,
            vec![StoryFooterButton::Back, StoryFooterButton::Next]
        );
        assert_eq!(
            last,
            vec![
                StoryFooterButton::Back,
                StoryFooterButton::QuizMe,
                StoryFooterButton::GoToMap,
            ]
        );
    }

    #[test]
    fn header_jump_button_hides_on_last_step_to_avoid_duplicate_map_exit() {
        assert!(show_header_jump_button(0, 6));
        assert!(show_header_jump_button(4, 6));
        assert!(!show_header_jump_button(5, 6));
    }

    #[test]
    fn disambiguates_duplicate_and_long_key_file_pills() {
        let same_name_diff_crates = vec![
            key_file("crates/app-gpui/src/view.rs", "view", ""),
            key_file("crates/core/src/view.rs", "view", ""),
            key_file("crates/cli/src/main.rs", "command line", ""),
        ];
        assert_eq!(
            story_key_file_labels(&same_name_diff_crates),
            vec!["view · app-gpui", "view · core", "command line"]
        );

        // Long raw path fallback from overview gets rewritten to the shortest unique folder.
        let long_path_collision = vec![
            key_file(
                "target-gemini/tmp/sandbox/view.rs",
                "view · target-gemini/tmp/sandbox/view.rs",
                "Core",
            ),
            key_file(
                "crates/core/src/view.rs",
                "view · crates/core/src/view.rs",
                "Core",
            ),
        ];
        assert_eq!(
            story_key_file_labels(&long_path_collision),
            vec!["view · sandbox", "view · core"]
        );
    }

    #[test]
    fn truncates_long_chip_labels_with_ellipsis() {
        let short = truncate_chip_label("view · app-gpui", 28);
        assert_eq!(short, "view · app-gpui");

        let long = truncate_chip_label("super-long-module-name · another-folder", 20);
        assert!(long.ends_with('…'));
        assert!(long.chars().count() <= 20);
    }
}
