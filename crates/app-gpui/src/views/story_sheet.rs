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
    div, px, rgb, rgba, svg, AnimationExt, AnyElement, BoxShadow, ClickEvent, ClipboardItem,
    Context, Entity, FontWeight, InteractiveElement, IntoElement, ParentElement, Render,
    SharedString, StatefulInteractiveElement, Styled, Subscription, Window,
};

use crate::anim::{ease_out_anim, lerp};
use crate::assets::FONT_UI_FAMILY;
#[allow(unused_imports)]
pub use crate::canvas::overview::{
    FileOpenCallback, StoryKeyFile, StoryState, StoryStop, StorySummary,
};
use crate::platform;
use crate::theme::{ThemeStore, ThemeTokens};
use crate::views::ask_bar::smart_story_ask_seed;
use crate::views::frame::{idle_pill, main_pill, quiet_pill};
use crate::views::glass::{
    animated_glass_switch, glass_pill, glass_surface_layer, AnimatedSwitchOption, GlassPillStyle,
    GlassSurfaceTone, SwitchGlideState, PILL_HEIGHT_ACTION,
};

const MAX_KEY_FILE_CHIP_CHARS: usize = 28;
/// Fixed width of the Story `Back` button across every beat (zero shift).
pub const STORY_BACK_BTN_W: f32 = 76.0;
/// Fixed width of the Story `Next` / `Quiz me` button across every beat (zero shift).
pub const STORY_NEXT_BTN_W: f32 = 92.0;

const STORY_STOP_ROW_SELECTORS: [&str; 8] = [
    "story-stop-row-0",
    "story-stop-row-1",
    "story-stop-row-2",
    "story-stop-row-3",
    "story-stop-row-4",
    "story-stop-row-5",
    "story-stop-row-6",
    "story-stop-row-7",
];

fn story_stop_row_selector(idx: usize) -> Option<&'static str> {
    STORY_STOP_ROW_SELECTORS.get(idx).copied()
}

/// Callback invoked when the user clicks `Jump to Map`, `Exit story`, or `Explore map`.
pub type JumpToMapCallback = Rc<dyn Fn(&mut Window, &mut gpui::App)>;
/// Callback invoked with a feature key or prompt string (for `"See how it works"` or `"Ask about this"`).
pub type StoryActionCallback = Rc<dyn Fn(String, &mut Window, &mut gpui::App)>;

/// Optional Story bar actions connecting beats directly to feature walks,
/// freeform Ask, and agent-powered Explain.
#[derive(Default)]
pub struct StoryExtraActions {
    pub on_walk_feature: Option<StoryActionCallback>,
    pub on_ask_about: Option<StoryActionCallback>,
    pub on_explain_project: Option<JumpToMapCallback>,
    pub explain_agent_label: Option<String>,
}

/// Floating full-canvas Liquid Glass Story bar anchored at the bottom of the
/// bespoke 3D scene (no 440px side panel).
pub struct StorySheet {
    story: Entity<StoryState>,
    on_jump_to_map: Option<JumpToMapCallback>,
    /// "Quiz me", the main button of the last stop.
    on_take_quiz: Option<JumpToMapCallback>,
    on_open_file: Option<FileOpenCallback>,
    on_walk_feature: Option<StoryActionCallback>,
    on_ask_about: Option<StoryActionCallback>,
    on_explain_project: Option<JumpToMapCallback>,
    explain_agent_label: Option<String>,
    switch_glide: SwitchGlideState,
    last_step: usize,
    story_step_gen: u64,
    step_slide_dir: f32,
    _story_sub: Subscription,
}

impl StorySheet {
    #[allow(dead_code)]
    pub fn new(
        story: Entity<StoryState>,
        on_jump_to_map: Option<JumpToMapCallback>,
        on_take_quiz: Option<JumpToMapCallback>,
        on_open_file: Option<FileOpenCallback>,
        cx: &mut Context<Self>,
    ) -> Self {
        Self::new_with_actions(
            story,
            on_jump_to_map,
            on_take_quiz,
            on_open_file,
            StoryExtraActions::default(),
            cx,
        )
    }

    pub fn new_with_actions(
        story: Entity<StoryState>,
        on_jump_to_map: Option<JumpToMapCallback>,
        on_take_quiz: Option<JumpToMapCallback>,
        on_open_file: Option<FileOpenCallback>,
        extra: StoryExtraActions,
        cx: &mut Context<Self>,
    ) -> Self {
        let initial_step = story.read(cx).current_step;
        let story_sub = cx.observe(&story, |_, _, cx| cx.notify());
        Self {
            story,
            on_jump_to_map,
            on_take_quiz,
            on_open_file,
            on_walk_feature: extra.on_walk_feature,
            on_ask_about: extra.on_ask_about,
            on_explain_project: extra.on_explain_project,
            explain_agent_label: extra.explain_agent_label,
            switch_glide: SwitchGlideState::default(),
            last_step: initial_step,
            story_step_gen: 0,
            step_slide_dir: 1.0,
            _story_sub: story_sub,
        }
    }

    pub fn set_explain_agent_label(&mut self, label: Option<String>) {
        self.explain_agent_label = label;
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

    fn render_beat_strip(
        &mut self,
        state: &StoryState,
        theme: &ThemeTokens,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let show_jump = show_header_jump_button(state.current_step, state.total_steps());
        let on_jump = self.on_jump_to_map.clone();

        let (prev_idx, change_gen) = self
            .switch_glide
            .sync("story-beats", Some(state.current_step));

        let options: Vec<AnimatedSwitchOption> = (0..state.stops.len())
            .map(|idx| {
                let story_handle = self.story.clone();
                AnimatedSwitchOption {
                    id: SharedString::from(format!("story-stop-row-{idx}")),
                    label: SharedString::from(format!("{}", idx + 1)),
                    locked: false,
                    debug_selector: story_stop_row_selector(idx),
                    focus_ring: Vec::new(),
                    on_click: Some(Box::new(move |_: &ClickEvent, _window, cx| {
                        story_handle.update(cx, |s, cx| {
                            if s.step_number() != idx + 1 {
                                crate::sound::play(crate::sound::Moment::WalkStep);
                            }
                            s.go_to_step(idx);
                            cx.notify();
                        });
                    })),
                }
            })
            .collect();

        let beat_switch = animated_glass_switch(
            "story-beat-switch",
            options,
            Some(state.current_step),
            prev_idx,
            change_gen,
            11.0,
            theme.surface_sheet,
            theme,
            window,
        );

        let jump_btn = show_jump.then(|| {
            glass_pill(
                "story-jump-to-map-btn",
                "Just the map",
                GlassPillStyle::Quiet,
                28.0,
                theme.surface_sheet,
                theme,
            )
            .px(px(12.0))
            .on_click(cx.listener(move |_, _: &ClickEvent, window, cx| {
                if let Some(cb) = &on_jump {
                    cb(window, cx);
                }
            }))
        });

        div()
            .w_full()
            .h(px(32.0))
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(8.0))
            .child(beat_switch)
            .children(jump_btn)
            .into_any_element()
    }

    fn render_step_six_summary(&self, state: &StoryState, theme: &ThemeTokens) -> AnyElement {
        let bullet_rows: Vec<AnyElement> = state
            .summary
            .bullets
            .iter()
            .enumerate()
            .map(|(idx, line)| {
                div()
                    .debug_selector(move || format!("story-summary-row-{idx}"))
                    .relative()
                    .w_full()
                    .rounded(px(9.0))
                    .overflow_hidden()
                    .bg(rgba(theme.control_bg))
                    .px(px(12.0))
                    .py(px(7.0))
                    .child(glass_surface_layer(
                        9.0,
                        theme.mode,
                        GlassSurfaceTone::ToolbarCapsule,
                    ))
                    .child(
                        div()
                            .relative()
                            .w_full()
                            .font_family(FONT_UI_FAMILY)
                            .text_size(px(12.5))
                            .line_height(px(18.0))
                            .text_color(rgb(theme.text_primary))
                            .child(line.clone()),
                    )
                    .into_any_element()
            })
            .collect();

        div()
            .debug_selector(|| "story-summary-list".to_string())
            .w_full()
            .flex()
            .flex_col()
            .gap(px(5.0))
            .children(bullet_rows)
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
                    .relative()
                    .overflow_hidden()
                    .h(px(26.0))
                    .max_w(px(230.0))
                    .px(px(9.0))
                    .rounded_full()
                    .bg(rgb(theme.surface_primary))
                    .cursor_pointer()
                    .hover(|s| s.bg(rgb(theme.surface_elevated)))
                    .active(|s| s.opacity(0.84))
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .on_click(cx.listener(move |_, _: &ClickEvent, window, cx| {
                        if let Some(cb) = &on_open_file {
                            cb(file_id.clone(), window, cx);
                        }
                    }))
                    .child(glass_surface_layer(
                        999.0,
                        theme.mode,
                        GlassSurfaceTone::ToolbarCapsule,
                    ))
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
                            .text_size(px(12.0))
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
                .flex_wrap()
                .items_center()
                .justify_start()
                .gap(px(6.0))
                .children(chips)
                .into_any_element(),
        )
    }

    fn render_footer(
        &self,
        state: &StoryState,
        stop: &StoryStop,
        theme: &ThemeTokens,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let is_first = state.current_step == 0;
        let is_last = state.current_step + 1 >= state.total_steps();
        let on_jump = self.on_jump_to_map.clone();
        let on_quiz = self.on_take_quiz.clone();

        // Fixed-width left navigation pair: Back (76px) + Next/Quiz me (92px)
        // never shift horizontally or vertically across any beat.
        let left_buttons = story_footer_buttons(is_first, is_last)
            .into_iter()
            .map(|button| match button {
                StoryFooterButton::BackIdle => idle_pill("story-prev-btn", "Back", theme)
                    .debug_selector(|| "story-prev-btn".to_string())
                    .w(px(STORY_BACK_BTN_W))
                    .px(px(0.0))
                    .into_any_element(),
                StoryFooterButton::Back => quiet_pill("story-prev-btn", "Back", theme)
                    .debug_selector(|| "story-prev-btn".to_string())
                    .w(px(STORY_BACK_BTN_W))
                    .px(px(0.0))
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
                        .w(px(STORY_NEXT_BTN_W))
                        .px(px(0.0))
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
            });

        // Right action pair: at most 2 clean buttons, balanced across every beat.
        // Beats 1..N-1: (`See how it works` OR `Explain with <agent>`) + `Ask`
        // Final beat:   `Copy summary` + `Explore map`
        let right_slots = story_right_footer_buttons(
            is_last,
            state.is_explained,
            !stop.feature_keys.is_empty(),
            self.on_walk_feature.is_some(),
            self.on_explain_project.is_some(),
            self.on_ask_about.is_some(),
            on_jump.is_some(),
        );
        let right_buttons: Vec<AnyElement> = right_slots
            .into_iter()
            .filter_map(|slot| match slot {
                StoryRightFooterButton::CopySummary => {
                    let copy_label = if state.copied_feedback {
                        "Copied"
                    } else {
                        "Copy summary"
                    };
                    Some(
                        quiet_pill("story-copy-summary-btn", copy_label, theme)
                            .debug_selector(|| "story-copy-summary-btn".to_string())
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.copy_summary(cx);
                            }))
                            .into_any_element(),
                    )
                }
                StoryRightFooterButton::ExploreMap => {
                    let on_jump = on_jump.clone()?;
                    Some(
                        quiet_pill("story-explore-map-btn", "Explore map", theme)
                            .debug_selector(|| "story-explore-map-btn".to_string())
                            .on_click(move |_: &ClickEvent, window, cx| {
                                on_jump(window, cx);
                            })
                            .into_any_element(),
                    )
                }
                StoryRightFooterButton::WalkFeature => {
                    let feature_key = stop.feature_keys.first()?.clone();
                    let on_walk = self.on_walk_feature.clone()?;
                    Some(
                        quiet_pill("story-walk-feature-btn", "See how it works", theme)
                            .debug_selector(|| "story-walk-feature-btn".to_string())
                            .on_click(move |_: &ClickEvent, window, cx| {
                                on_walk(feature_key.clone(), window, cx);
                            })
                            .into_any_element(),
                    )
                }
                StoryRightFooterButton::ExplainProject => {
                    let on_explain = self.on_explain_project.clone()?;
                    let label = match self.explain_agent_label.as_deref() {
                        Some(name) if !name.is_empty() => format!("Explain with {name}"),
                        _ => "Explain this project".to_string(),
                    };
                    Some(
                        glass_pill(
                            "story-explain-btn",
                            label,
                            GlassPillStyle::Chosen,
                            PILL_HEIGHT_ACTION,
                            theme.surface_sheet,
                            theme,
                        )
                        .debug_selector(|| "story-explain-btn".to_string())
                        .px(px(13.0))
                        .font_weight(FontWeight::MEDIUM)
                        .on_click(move |_: &ClickEvent, window, cx| {
                            on_explain(window, cx);
                        })
                        .into_any_element(),
                    )
                }
                StoryRightFooterButton::Ask => {
                    let on_ask = self.on_ask_about.clone()?;
                    let prompt = smart_story_ask_seed(stop, is_last).unwrap_or_default();
                    Some(
                        quiet_pill("story-ask-btn", "Ask", theme)
                            .debug_selector(|| "story-ask-btn".to_string())
                            .on_click(move |_: &ClickEvent, window, cx| {
                                on_ask(prompt.clone(), window, cx);
                            })
                            .into_any_element(),
                    )
                }
            })
            .collect();

        div()
            .w_full()
            .h(px(PILL_HEIGHT_ACTION + 8.0))
            .flex_shrink_0()
            .pt(px(8.0))
            .border_t_1()
            .border_color(rgba(theme.border_subtle))
            .flex()
            .items_center()
            .justify_between()
            .gap(px(8.0))
            .child(
                div()
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .children(left_buttons),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .children(right_buttons),
            )
            .into_any_element()
    }
}

impl Render for StorySheet {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.global::<ThemeStore>().active.clone();
        let state = self.story.read(cx).clone();
        let stop = state.current_stop().clone();
        let is_last_step = state.current_step + 1 == state.total_steps();

        if state.current_step != self.last_step {
            self.step_slide_dir = if state.current_step > self.last_step {
                1.0
            } else {
                -1.0
            };
            self.last_step = state.current_step;
            self.story_step_gen = self.story_step_gen.wrapping_add(1);
        }

        let summary_card = is_last_step.then(|| self.render_step_six_summary(&state, &theme));
        let key_files_section = self.render_key_files(&stop.key_files, &theme, cx);
        let beat_strip = self.render_beat_strip(&state, &theme, window, cx);

        let stop_body = div()
            .debug_selector(|| "story-stop-in-full".to_string())
            .relative()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .child(
                div()
                    .font_family(FONT_UI_FAMILY)
                    .text_size(px(13.5))
                    .line_height(px(19.5))
                    .text_color(rgb(theme.text_primary))
                    .child(stop.explanation.clone()),
            )
            .children(summary_card)
            .children(key_files_section);

        let stop_in_full = if self.story_step_gen > 0 && !platform::reduce_motion_enabled() {
            let slide_x = self.step_slide_dir * 6.0;
            let anim_id = SharedString::from(format!("story-stop-reveal-{}", self.story_step_gen));
            stop_body
                .with_animation(anim_id, ease_out_anim(160), move |el, t| {
                    el.left(px(lerp(slide_x, 0.0, t))).opacity(0.25 + 0.75 * t)
                })
                .into_any_element()
        } else {
            stop_body.into_any_element()
        };

        div()
            .id("story-sheet-panel")
            .debug_selector(|| "story-floating-bar".to_string())
            .relative()
            .occlude()
            .w(px(760.0))
            .max_w_full()
            .rounded(px(16.0))
            .overflow_hidden()
            .bg(rgb(theme.surface_sheet))
            .shadow(vec![BoxShadow {
                color: rgba(0x0000_0048).into(),
                offset: gpui::point(px(0.0), px(12.0)),
                blur_radius: px(28.0),
                spread_radius: px(-4.0),
            }])
            .child(glass_surface_layer(
                16.0,
                theme.mode,
                GlassSurfaceTone::Card,
            ))
            .child(
                div()
                    .relative()
                    .w_full()
                    .px(px(18.0))
                    .py(px(14.0))
                    .flex()
                    .flex_col()
                    .gap(px(10.0))
                    .child(beat_strip)
                    .child(stop_in_full)
                    .child(self.render_footer(&state, &stop, &theme, cx)),
            )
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

/// Left navigation buttons shown in the Story footer, in fixed left-to-right slot order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum StoryFooterButton {
    BackIdle,
    Back,
    Next,
    QuizMe,
}

/// Returns the fixed 2-slot left Story navigation pair:
/// Slot 0 is always `Back` (`76px`), Slot 1 is always `Next` / `Quiz me` (`92px`),
/// so primary navigation buttons NEVER shift across beats.
pub(crate) fn story_footer_buttons(is_first: bool, is_last: bool) -> [StoryFooterButton; 2] {
    let back = if is_first {
        StoryFooterButton::BackIdle
    } else {
        StoryFooterButton::Back
    };
    let forward = if is_last {
        StoryFooterButton::QuizMe
    } else {
        StoryFooterButton::Next
    };
    [back, forward]
}

/// Right-side action buttons in the Story footer (strictly `<= 2` buttons per beat).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum StoryRightFooterButton {
    WalkFeature,
    ExplainProject,
    Ask,
    CopySummary,
    ExploreMap,
}

/// Computes the right-side Story footer action slots (always `<= 2` buttons):
/// - Non-final beats: (`See how it works` OR `Explain with <agent>`) + `Ask`
/// - Final beat: `Copy summary` + `Explore map`
pub(crate) fn story_right_footer_buttons(
    is_last: bool,
    is_explained: bool,
    has_feature_key: bool,
    has_walk_cb: bool,
    has_explain_cb: bool,
    has_ask_cb: bool,
    has_jump_cb: bool,
) -> Vec<StoryRightFooterButton> {
    let mut out = Vec::with_capacity(2);
    if is_last {
        out.push(StoryRightFooterButton::CopySummary);
        if has_jump_cb {
            out.push(StoryRightFooterButton::ExploreMap);
        }
    } else {
        if has_feature_key && has_walk_cb {
            out.push(StoryRightFooterButton::WalkFeature);
        } else if !is_explained && has_explain_cb {
            out.push(StoryRightFooterButton::ExplainProject);
        }
        if has_ask_cb {
            out.push(StoryRightFooterButton::Ask);
        }
    }
    out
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
            [StoryFooterButton::BackIdle, StoryFooterButton::Next]
        );
        assert_eq!(middle, [StoryFooterButton::Back, StoryFooterButton::Next]);
        assert_eq!(last, [StoryFooterButton::Back, StoryFooterButton::QuizMe]);

        // Right footer slots stay strictly <= 2 on every beat combination.
        assert_eq!(
            story_right_footer_buttons(false, false, false, true, true, true, true),
            vec![
                StoryRightFooterButton::ExplainProject,
                StoryRightFooterButton::Ask,
            ]
        );
        assert_eq!(
            story_right_footer_buttons(false, true, true, true, true, true, true),
            vec![
                StoryRightFooterButton::WalkFeature,
                StoryRightFooterButton::Ask,
            ]
        );
        assert_eq!(
            story_right_footer_buttons(true, false, true, true, true, true, true),
            vec![
                StoryRightFooterButton::CopySummary,
                StoryRightFooterButton::ExploreMap,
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
