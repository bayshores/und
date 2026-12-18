//! Layered `How it works` Walkthrough Stage HUD and Map feature hover-card
//! state + rendering for `ShellWindow`.

use super::*;
use crate::anim::lerp;
use crate::views::glass::{
    animated_glass_switch, glass_surface_layer, AnimatedSwitchOption, SwitchGlideState,
};

/// Bundles all animation and `Show code` toggle state for the layered
/// feature walkthrough stage HUD on the Map tab.
#[derive(Debug)]
pub(super) struct WalkStageHudState {
    /// Starts `false` (conceptual stages first) and reveals verified code on
    /// demand via `"Show code"`.
    pub(super) show_code: bool,
    card_enter_gen: u64,
    stage_switch: SwitchGlideState,
    stage_glide_prev: Option<usize>,
    stage_glide_gen: u64,
    last_stage: Option<(String, usize)>,
    stage_gen: u64,
    stage_slide_dir: f32,
}

impl Default for WalkStageHudState {
    fn default() -> Self {
        Self {
            show_code: false,
            card_enter_gen: 0,
            stage_switch: SwitchGlideState::default(),
            stage_glide_prev: None,
            stage_glide_gen: 0,
            last_stage: None,
            stage_gen: 0,
            stage_slide_dir: 1.0,
        }
    }
}

impl WalkStageHudState {
    /// Resets per-project walkthrough HUD state when switching projects or
    /// returning to the Welcome screen.
    pub(super) fn reset(&mut self) {
        self.show_code = false;
        self.last_stage = None;
    }
}

impl ShellWindow {
    /// Switches to the Map tab and starts walking `feature_key` in layered
    /// conceptual stage mode (`show_code = false`).
    pub(super) fn walk_feature_by_key(
        &mut self,
        feature_key: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(root) = self.project.as_ref().map(|p| p.root.clone()) else {
            return;
        };
        let feat_idx = self.parts.picture(&root).and_then(|pic| {
            pic.features
                .as_ref()?
                .said
                .explained
                .features
                .iter()
                .position(|feat| feat.key == feature_key)
        });
        self.select_tab(ActiveTab::Map, cx);
        self.parts.show_by_feature();
        self.walk_hud.show_code = false;
        if let Some(idx) = feat_idx {
            if self.parts.start_walk(idx) {
                sound::play(Moment::View);
            }
        }
        window.focus(&self.root_focus);
        cx.notify();
    }

    /// Synchronizes Walkthrough stage card entrance and gliding stage switch
    /// animation state before `render_map_workspace` borrows `self.project`.
    pub(super) fn sync_walk_stage_anim(&mut self) {
        if let (Some(way), Some(follow)) = (self.parts.way(), self.parts.follow) {
            if let crate::canvas::parts_follow::WaySource::Feature(feat_id) = &way.source {
                if way.has_stages() {
                    if let Some((stage_idx, _)) = way.stage_for_stop(follow.stop) {
                        match self.walk_hud.last_stage.as_ref() {
                            None => {
                                self.walk_hud.card_enter_gen =
                                    self.walk_hud.card_enter_gen.wrapping_add(1);
                                self.walk_hud.stage_gen = 0;
                                self.walk_hud.last_stage = Some((feat_id.clone(), stage_idx));
                            }
                            Some((prev_feat, _)) if prev_feat != feat_id => {
                                self.walk_hud.card_enter_gen =
                                    self.walk_hud.card_enter_gen.wrapping_add(1);
                                self.walk_hud.stage_gen = 0;
                                self.walk_hud.last_stage = Some((feat_id.clone(), stage_idx));
                            }
                            Some((_, prev_stage)) if *prev_stage != stage_idx => {
                                self.walk_hud.stage_slide_dir =
                                    if stage_idx > *prev_stage { 1.0 } else { -1.0 };
                                self.walk_hud.stage_gen = self.walk_hud.stage_gen.wrapping_add(1);
                                self.walk_hud.last_stage = Some((feat_id.clone(), stage_idx));
                            }
                            _ => {}
                        }
                        let (prev_idx, change_gen) = self
                            .walk_hud
                            .stage_switch
                            .sync("walk-stage-switch", Some(stage_idx));
                        self.walk_hud.stage_glide_prev = prev_idx;
                        self.walk_hud.stage_glide_gen = change_gen;
                        return;
                    }
                }
            }
        }
        self.walk_hud.last_stage = None;
    }

    /// Renders the layered `How it works` conceptual Stage HUD + `Show code` toggle
    /// when walking a feature, or a compact `feature.about` hover card on Map.
    pub(super) fn render_walk_stage_or_about_hud(
        &self,
        theme: &ThemeTokens,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        const WALK_STAGE_SELECTORS: [&str; 8] = [
            "walk-stage-pill-0",
            "walk-stage-pill-1",
            "walk-stage-pill-2",
            "walk-stage-pill-3",
            "walk-stage-pill-4",
            "walk-stage-pill-5",
            "walk-stage-pill-6",
            "walk-stage-pill-7",
        ];

        let proj = self.project.as_ref()?;
        let picture = self.parts.picture(&proj.root)?;

        // 1. Active feature walk: layered Conceptual Stages first -> Show code on demand.
        if let (Some(way), Some(follow)) = (self.parts.way(), self.parts.follow) {
            if matches!(
                way.source,
                crate::canvas::parts_follow::WaySource::Feature(_)
            ) && way.has_stages()
            {
                let (stage_idx, stage) = way.stage_for_stop(follow.stop)?;
                let total_stages = way.stages.len();

                let show_code = self.walk_hud.show_code;
                let weak_toggle = cx.weak_entity();
                let active_stop = way.stops.get(follow.stop);
                let top_headline = active_stop
                    .and_then(|s| s.said.as_deref())
                    .map(str::trim)
                    .unwrap_or("");
                let show_stage_title = !stage.title.trim().is_empty()
                    && !stage.title.trim().eq_ignore_ascii_case(top_headline);
                let show_stage_summary = !stage.summary.trim().is_empty()
                    && !stage.summary.trim().eq_ignore_ascii_case(top_headline)
                    && !stage
                        .summary
                        .trim()
                        .eq_ignore_ascii_case(stage.title.trim());

                let prev_stage_idx = self.walk_hud.stage_glide_prev;
                let stage_switch_gen = self.walk_hud.stage_glide_gen;
                let stage_options: Vec<AnimatedSwitchOption> = way
                    .stages
                    .iter()
                    .enumerate()
                    .map(|(idx, st)| {
                        let target_stop = st.stop_range.0;
                        let weak_jump = cx.weak_entity();
                        AnimatedSwitchOption {
                            id: SharedString::from(format!("walk-stage-pill-{idx}")),
                            label: SharedString::from(format!("{}", idx + 1)),
                            locked: false,
                            debug_selector: WALK_STAGE_SELECTORS.get(idx).copied(),
                            focus_ring: Vec::new(),
                            on_click: Some(Box::new(move |_: &ClickEvent, _window, cx| {
                                let _ = weak_jump.update(cx, |this, cx| {
                                    if let Some(cur) = this.parts.follow.map(|f| f.stop) {
                                        let delta = target_stop as isize - cur as isize;
                                        if delta != 0 {
                                            this.parts.step(delta);
                                            sound::play(Moment::WalkStep);
                                            cx.notify();
                                        }
                                    }
                                });
                            })),
                        }
                    })
                    .collect();
                let stage_switch = animated_glass_switch(
                    "walk-stage-switch",
                    stage_options,
                    Some(stage_idx),
                    prev_stage_idx,
                    stage_switch_gen,
                    9.0,
                    theme.surface_sheet,
                    theme,
                    window,
                );

                let toggle_label = if show_code { "Hide code" } else { "Show code" };
                let toggle_btn = glass_pill(
                    "walk-toggle-code-btn",
                    toggle_label,
                    GlassPillStyle::Quiet,
                    28.0,
                    theme.surface_sheet,
                    theme,
                )
                .debug_selector(|| "walk-toggle-code-btn".to_string())
                .px(px(11.0))
                .font_weight(FontWeight::MEDIUM)
                .on_click(move |_: &ClickEvent, _window, cx| {
                    let _ = weak_toggle.update(cx, |this, cx| {
                        this.walk_hud.show_code = !this.walk_hud.show_code;
                        sound::play(Moment::Select);
                        cx.notify();
                    });
                });

                let stage_copy = div()
                    .relative()
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap(px(5.0))
                    .children(show_stage_title.then(|| {
                        div()
                            .font_family(FONT_UI_FAMILY)
                            .text_size(px(13.5))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(theme.text_primary))
                            .child(stage.title.clone())
                    }))
                    .children(show_stage_summary.then(|| {
                        div()
                            .font_family(FONT_UI_FAMILY)
                            .text_size(px(12.0))
                            .line_height(px(17.5))
                            .text_color(rgb(theme.text_secondary))
                            .child(stage.summary.clone())
                    }))
                    .children((follow.stop == 0).then(|| way.about.clone()).flatten().map(
                        |about| {
                            div()
                                .font_family(FONT_UI_FAMILY)
                                .text_size(px(12.0))
                                .line_height(px(17.5))
                                .text_color(rgb(theme.text_secondary))
                                .child(about)
                        },
                    ));

                let stage_copy_el =
                    if self.walk_hud.stage_gen > 0 && !platform::reduce_motion_enabled() {
                        let slide_x = self.walk_hud.stage_slide_dir * 5.0;
                        let anim_id = SharedString::from(format!(
                            "walk-stage-reveal-{}",
                            self.walk_hud.stage_gen
                        ));
                        stage_copy
                            .with_animation(anim_id, ease_out_anim(160), move |el, t| {
                                el.left(px(lerp(slide_x, 0.0, t))).opacity(0.25 + 0.75 * t)
                            })
                            .into_any_element()
                    } else {
                        stage_copy.into_any_element()
                    };

                let card = div()
                    .id("walk-stage-card")
                    .debug_selector(|| "walk-stage-card".to_string())
                    .relative()
                    .occlude()
                    .w(px(340.0))
                    .rounded(px(14.0))
                    .overflow_hidden()
                    .bg(rgb(theme.surface_sheet))
                    .shadow(vec![BoxShadow {
                        color: rgba(0x0000_0038).into(),
                        offset: point(px(0.0), px(8.0)),
                        blur_radius: px(20.0),
                        spread_radius: px(-4.0),
                    }])
                    .child(glass_surface_layer(
                        14.0,
                        theme.mode,
                        GlassSurfaceTone::Card,
                    ))
                    .child(
                        div()
                            .relative()
                            .w_full()
                            .p(px(12.0))
                            .flex()
                            .flex_col()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .w_full()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(6.0))
                                    .child(
                                        div()
                                            .font_family(FONT_UI_FAMILY)
                                            .text_size(px(11.5))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(rgb(theme.accent_outgoing))
                                            .child(format!(
                                                "stage {} of {total_stages}",
                                                stage_idx + 1
                                            )),
                                    )
                                    .child(stage_switch),
                            )
                            .child(stage_copy_el)
                            .child(
                                div()
                                    .pt(px(2.0))
                                    .flex()
                                    .items_center()
                                    .gap(px(6.0))
                                    .child(toggle_btn),
                            ),
                    );

                if platform::reduce_motion_enabled() {
                    return Some(card.into_any_element());
                }
                let enter_id = SharedString::from(format!(
                    "walk-stage-enter-{}",
                    self.walk_hud.card_enter_gen
                ));
                return Some(
                    card.with_animation(enter_id, ease_out_anim(SHEET_TRANSITION_MS), |el, t| {
                        el.top(px(lerp(10.0, 0.0, t))).opacity(t)
                    })
                    .into_any_element(),
                );
            }
        }

        // 2. Map feature hover/selection: show verified `feature.about` in a crisp floating pill.
        if self.parts.follow.is_none()
            && self.parts.shows_by_feature()
            && !self.overlays.ask.is_visible()
        {
            let ground_idx = self.parts.hover_feature.or_else(|| {
                self.parts.edit.selected.as_ref().and_then(|key| {
                    picture
                        .features
                        .as_ref()?
                        .scene
                        .grounds
                        .iter()
                        .position(|g| {
                            g.feature
                                .and_then(|fi| {
                                    picture.features.as_ref()?.said.explained.features.get(fi)
                                })
                                .is_some_and(|f| f.key == *key)
                        })
                })
            });
            if let Some(g) = ground_idx {
                if let Some(feat) = picture
                    .features
                    .as_ref()
                    .and_then(|f| {
                        let fi = f.scene.grounds.get(g)?.feature?;
                        f.said.explained.features.get(fi)
                    })
                    .filter(|f| !f.about.trim().is_empty())
                {
                    return Some(
                        div()
                            .debug_selector(|| "map-feature-about-card".to_string())
                            .relative()
                            .max_w(px(330.0))
                            .rounded(px(12.0))
                            .overflow_hidden()
                            .bg(rgb(theme.surface_sheet))
                            .child(glass_surface_layer(
                                12.0,
                                theme.mode,
                                GlassSurfaceTone::Card,
                            ))
                            .child(
                                div()
                                    .relative()
                                    .px(px(12.0))
                                    .py(px(9.0))
                                    .flex()
                                    .flex_col()
                                    .gap(px(3.0))
                                    .child(
                                        div()
                                            .font_family(FONT_UI_FAMILY)
                                            .text_size(px(12.5))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(rgb(theme.text_primary))
                                            .child(feat.name.to_lowercase()),
                                    )
                                    .child(
                                        div()
                                            .font_family(FONT_UI_FAMILY)
                                            .text_size(px(12.0))
                                            .line_height(px(17.0))
                                            .text_color(rgb(theme.text_secondary))
                                            .child(feat.about.clone()),
                                    ),
                            )
                            .into_any_element(),
                    );
                }
            }
        }
        None
    }
}
