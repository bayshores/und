//! Full-canvas Story mode shell controller for `ShellWindow`: Story beat
//! construction & lazy store refresh, 3D scene focus computation, clicked
//! block/feature inspection popover, and full-canvas workspace rendering.

use super::*;
use crate::anim::lerp;
use crate::canvas::overview::StoryStop;
use crate::canvas::parts::StoryFocus;
use crate::views::glass::glass_surface_layer;
use crate::views::story_sheet::StoryExtraActions;

/// Inline Liquid Glass popover shown when a user clicks a 3D block or
/// feature directly inside full-canvas Story mode.
#[derive(Debug, Clone)]
pub(super) struct StoryBlockPopover {
    pub(super) title: String,
    pub(super) about: String,
    pub(super) file_path: Option<String>,
    pub(super) feature_key: Option<String>,
}

impl ShellWindow {
    /// Loads stored `ProjectStory`, `Explained`, and user own-words sentences
    /// for `project` to build a rich full-canvas Story state, reusing an
    /// already-opened `store` handle when available.
    fn build_story_state_with_store(
        &self,
        project: &ProjectState,
        store: Option<&Store>,
    ) -> StoryState {
        let pic = self.parts.picture(&project.root);
        let explained = pic.as_deref().and_then(explained_of);
        let stored_story = store
            .and_then(|store| und_core::explain::project_story_of(store).ok().flatten())
            .or_else(|| explained.map(und_core::explain::Explained::synthesize_story));
        let own_words: Vec<(String, String)> = explained
            .map(|ex| {
                ex.features
                    .iter()
                    .filter(|f| !f.hidden && !f.gone)
                    .filter_map(|f| {
                        let said = self.understood.explanations.get(&f.key)?;
                        if said.sentence.trim().is_empty() {
                            None
                        } else {
                            Some((f.name.to_lowercase(), said.sentence.clone()))
                        }
                    })
                    .collect()
            })
            .unwrap_or_default();
        StoryState::from_project_with_story(
            &project.name,
            &project.index,
            &project.overview,
            stored_story.as_ref(),
            explained,
            &own_words,
            project.elapsed_ms,
        )
    }

    /// Rebuilds the active Story beats from the latest stored `ProjectStory`
    /// and `Explained` data (called when an Explain run completes or when
    /// entering Story after deferred intermediate Explain updates).
    pub(super) fn refresh_story_from_store(&mut self, cx: &mut Context<Self>) {
        self.story_dirty = false;
        let Some(proj) = self.project.as_ref() else {
            return;
        };
        let store = Store::open_for_project(&proj.root).ok();
        let mut next_state = self.build_story_state_with_store(proj, store.as_ref());
        if let Some(story_entity) = self.story_state.as_ref() {
            let prev_step = story_entity.read(cx).current_step;
            next_state.go_to_step(prev_step);
            story_entity.update(cx, |s, cx| {
                *s = next_state;
                cx.notify();
            });
        }
        let found = agent_view::found_agents(cx).unwrap_or(&[]);
        let agent_label = crate::theme::chosen_agent(&cx.global::<ThemeStore>().settings, found)
            .map(|a| a.name());
        if let Some(sheet) = self.story_sheet.as_ref() {
            sheet.update(cx, |s, cx| {
                s.set_explain_agent_label(agent_label);
                cx.notify();
            });
        }
    }

    /// Flushes a deferred Story refresh if an Explain run stored new data while
    /// another tab was active.
    pub(super) fn refresh_story_if_dirty(&mut self, cx: &mut Context<Self>) {
        if self.story_dirty {
            self.refresh_story_from_store(cx);
        }
    }

    pub(super) fn attach_story_views(&mut self, project: &ProjectState, cx: &mut Context<Self>) {
        let store = Store::open_for_project(&project.root).ok();
        let mut initial_state = self.build_story_state_with_store(project, store.as_ref());
        if let Ok(step_str) = std::env::var("UND_STORY_STEP") {
            if let Ok(step_num) = step_str.trim().parse::<usize>() {
                if step_num >= 1 {
                    initial_state.go_to_step(step_num.saturating_sub(1));
                }
            }
        }
        let ask_history = store
            .as_ref()
            .and_then(|store| und_core::explain::ask_answers_of(store).ok())
            .unwrap_or_default();
        self.ask_bar.reset_for_project(ask_history);
        self.close_ask_bar_now();
        self.story_dirty = false;
        self.story_enter_gen = self.story_enter_gen.wrapping_add(1);
        self.story_picked_block = None;
        self.walk_hud.reset();

        let story = cx.new(|_| initial_state);
        let story_sub = cx.observe(&story, |this, _, cx| {
            this.story_picked_block = None;
            cx.notify();
        });

        let shell_for_sheet_file = cx.entity().downgrade();
        let on_sheet_file = Rc::new(move |file_id: String, window: &mut Window, cx: &mut App| {
            let _ = shell_for_sheet_file.update(cx, |this, cx| {
                this.jump_to_file(file_id.clone(), window, cx);
            });
        });

        let shell_for_jump = cx.entity().downgrade();
        let on_jump_to_map = Rc::new(move |window: &mut Window, cx: &mut App| {
            let _ = shell_for_jump.update(cx, |this, cx| {
                this.select_tab(ActiveTab::Map, cx);
                window.focus(&this.root_focus);
            });
        });

        let shell_for_quiz = cx.entity().downgrade();
        let on_take_quiz = Rc::new(move |window: &mut Window, cx: &mut App| {
            let _ = shell_for_quiz.update(cx, |this, cx| {
                this.select_tab(ActiveTab::Quiz, cx);
                window.focus(&this.root_focus);
            });
        });

        let shell_for_walk = cx.entity().downgrade();
        let on_walk_feature = Rc::new(
            move |feature_key: String, window: &mut Window, cx: &mut App| {
                let _ = shell_for_walk.update(cx, |this, cx| {
                    this.walk_feature_by_key(&feature_key, window, cx);
                });
            },
        );

        let shell_for_ask = cx.entity().downgrade();
        let on_ask_about = Rc::new(move |prompt: String, window: &mut Window, cx: &mut App| {
            let _ = shell_for_ask.update(cx, |this, cx| {
                let seed = (!prompt.trim().is_empty()).then_some(prompt.as_str());
                if this.overlays.ask.is_active() {
                    if let Some(p) = seed {
                        if this.ask_bar.query.trim() != p.trim() {
                            this.open_ask_bar(Some(p), window, cx);
                            return;
                        }
                    }
                    this.close_ask_bar(window, cx);
                } else {
                    this.open_ask_bar(seed, window, cx);
                }
            });
        });

        let shell_for_explain = cx.entity().downgrade();
        let on_explain_project = Rc::new(move |window: &mut Window, cx: &mut App| {
            let _ = shell_for_explain.update(cx, |this, cx| {
                this.select_tab(ActiveTab::Map, cx);
                if !this.begin_explain(cx) {
                    this.open_settings(SettingsSection::Agents, cx);
                }
                window.focus(&this.root_focus);
            });
        });

        let found = agent_view::found_agents(cx).unwrap_or(&[]);
        let explain_agent_label =
            crate::theme::chosen_agent(&cx.global::<ThemeStore>().settings, found)
                .map(|a| a.name());

        let story_sheet = cx.new(|cx| {
            StorySheet::new_with_actions(
                story.clone(),
                Some(on_jump_to_map),
                Some(on_take_quiz),
                Some(on_sheet_file),
                StoryExtraActions {
                    on_walk_feature: Some(on_walk_feature),
                    on_ask_about: Some(on_ask_about),
                    on_explain_project: Some(on_explain_project),
                    explain_agent_label,
                },
                cx,
            )
        });

        self.story_state = Some(story);
        self.story_sheet = Some(story_sheet);
        self._story_sub = Some(story_sub);
    }

    /// Populates the inline Liquid Glass Story block popover when the user clicks
    /// a 3D block or feature directly inside full-canvas Story mode.
    pub(super) fn inspect_story_target(
        &mut self,
        target: Option<crate::canvas::parts_frame::Target>,
        cx: &mut Context<Self>,
    ) {
        let Some(proj) = self.project.as_ref() else {
            return;
        };
        let Some(picture) = self.parts.picture(&proj.root) else {
            return;
        };
        let (scene, words) = self.parts.active_scene_and_words(&picture);
        let explained = explained_of(&picture);

        let popover = match target {
            Some(crate::canvas::parts_frame::Target::Block(block)) => {
                let name = words
                    .blocks
                    .get(block.ground)
                    .and_then(|g| g.get(block.slab))
                    .and_then(|s| s.get(block.block))
                    .cloned()
                    .unwrap_or_else(|| "code block".to_string());
                let file_path = scene
                    .grounds
                    .get(block.ground)
                    .and_then(|g| g.slabs.get(block.slab))
                    .and_then(|slab| {
                        proj.index
                            .nodes()
                            .get(slab.file)
                            .map(|n| n.path.clone().unwrap_or_else(|| n.id.clone()))
                    });
                let feature = scene
                    .grounds
                    .get(block.ground)
                    .and_then(|g| g.feature)
                    .and_then(|fi| explained.and_then(|e| e.features.get(fi)));
                let about = feature
                    .map(|f| f.about.clone())
                    .filter(|s| !s.trim().is_empty())
                    .or_else(|| {
                        file_path.as_deref().and_then(|fp| {
                            let idx = proj.index.node_index(fp)?;
                            Some(und_core::plain::plain_role_for_file(
                                &proj.index.nodes()[idx],
                            ))
                        })
                    })
                    .unwrap_or_else(|| "part of this codebase".to_string());
                Some(StoryBlockPopover {
                    title: name,
                    about,
                    file_path,
                    feature_key: feature.map(|f| f.key.clone()),
                })
            }
            Some(crate::canvas::parts_frame::Target::Feature(g)) => {
                let feature = scene
                    .grounds
                    .get(g)
                    .and_then(|ground| ground.feature)
                    .and_then(|fi| explained.and_then(|e| e.features.get(fi)));
                let title = feature
                    .map(|f| f.name.to_lowercase())
                    .or_else(|| words.grounds.get(g).cloned())
                    .unwrap_or_else(|| "part".to_string());
                let about = feature
                    .map(|f| f.about.clone())
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or_else(|| "part of this codebase".to_string());
                let file_path = scene
                    .grounds
                    .get(g)
                    .and_then(|ground| ground.slabs.first())
                    .and_then(|slab| {
                        proj.index
                            .nodes()
                            .get(slab.file)
                            .map(|n| n.path.clone().unwrap_or_else(|| n.id.clone()))
                    });
                Some(StoryBlockPopover {
                    title,
                    about,
                    file_path,
                    feature_key: feature.map(|f| f.key.clone()),
                })
            }
            _ => None,
        };

        self.story_picked_block = popover;
        sound::play(if self.story_picked_block.is_some() {
            Moment::Select
        } else {
            Moment::View
        });
        cx.notify();
    }

    /// Builds the Story focus overlay for `stop` on the active bespoke 3D scene.
    fn build_story_focus(
        &self,
        stop: &StoryStop,
        proj: &ProjectState,
        cx: &Context<Self>,
    ) -> StoryFocus {
        let mut focus = StoryFocus {
            step: stop.index,
            ..StoryFocus::default()
        };
        let Some(picture) = self.parts.picture(&proj.root) else {
            return focus;
        };
        let (scene, words) = self.parts.active_scene_and_words(&picture);
        let push_target = |target: FocusTarget, focus: &mut StoryFocus| match target {
            FocusTarget::Block(b) => {
                if !focus.blocks.contains(&b) {
                    focus.blocks.push(b);
                }
            }
            FocusTarget::Slab(s) => {
                if !focus.slabs.contains(&s) {
                    focus.slabs.push(s);
                }
            }
            FocusTarget::Ground(g) => {
                if !focus.grounds.contains(&g) {
                    focus.grounds.push(g);
                }
            }
        };
        let total_steps = self
            .story_state
            .as_ref()
            .map_or(6, |s| s.read(cx).total_steps());
        let is_last = total_steps > 0 && stop.index + 1 >= total_steps;
        if stop.is_explained {
            if stop.index > 0 && !is_last {
                // Highlight explained chapter features & files and pulse their bridges.
                if let Some(features) = picture.features.as_ref() {
                    for key in &stop.feature_keys {
                        if let Some(feat_idx) = features
                            .said
                            .explained
                            .features
                            .iter()
                            .position(|f| f.key == *key)
                        {
                            for (g, ground) in scene.grounds.iter().enumerate() {
                                if ground.feature == Some(feat_idx) {
                                    push_target(FocusTarget::Ground(g), &mut focus);
                                }
                            }
                        }
                    }
                }
                for file in &stop.highlighted_files {
                    if let Some(target) = focus_target_for_file(scene, words, &proj.index, file) {
                        push_target(target, &mut focus);
                    }
                }
                let mut touched_grounds: Vec<usize> = focus.grounds.clone();
                for b in &focus.blocks {
                    if !touched_grounds.contains(&b.ground) {
                        touched_grounds.push(b.ground);
                    }
                }
                for s in &focus.slabs {
                    if !touched_grounds.contains(&s.ground) {
                        touched_grounds.push(s.ground);
                    }
                }
                for (idx, bridge) in scene.bridges.iter().enumerate() {
                    let from_g = bridge.from_slab.ground;
                    let to_g = bridge.to_block.ground;
                    if touched_grounds.contains(&from_g) || touched_grounds.contains(&to_g) {
                        focus.bridges.push(idx);
                    }
                }
                focus.frame_targets = !focus.blocks.is_empty()
                    || !focus.slabs.is_empty()
                    || !focus.grounds.is_empty()
                    || !focus.bridges.is_empty();
            }
            return focus;
        }
        match stop.index {
            // Stop 1 ("what this project is") & final beat ("explain it in 30 seconds"):
            // full bespoke 3D picture cleanly framed.
            0 => {}
            _ if is_last => {}
            // Stop 2 ("what it's made of"): illuminate every ground's rim cleanly.
            1 => {
                focus.highlight_all_grounds = true;
            }
            // Stop 3 ("where each part starts"): highlight entry blocks/slabs.
            2 => {
                for file in &stop.highlighted_files {
                    if let Some(target) = focus_target_for_file(scene, words, &proj.index, file) {
                        push_target(target, &mut focus);
                    }
                }
                for (g, ground) in scene.grounds.iter().enumerate() {
                    for (s, slab) in ground.slabs.iter().enumerate() {
                        for (b, block) in slab.blocks.iter().enumerate() {
                            if block.starts {
                                push_target(
                                    FocusTarget::Block(und_core::layout_parts::BlockRef {
                                        ground: g,
                                        slab: s,
                                        block: b,
                                    }),
                                    &mut focus,
                                );
                            }
                        }
                    }
                }
                focus.frame_targets = !focus.blocks.is_empty()
                    || !focus.slabs.is_empty()
                    || !focus.grounds.is_empty();
            }
            // Stop 4 ("how X talks to Y"): light up the connected grounds & bridges.
            3 => {
                let files: Vec<&str> = if !stop.highlighted_files.is_empty() {
                    stop.highlighted_files.iter().map(String::as_str).collect()
                } else {
                    stop.key_files.iter().map(|f| f.id.as_str()).collect()
                };
                for file in files {
                    if let Some(target) = focus_target_for_file(scene, words, &proj.index, file) {
                        push_target(target, &mut focus);
                    }
                }
                let mut touched_grounds: Vec<usize> = focus.grounds.clone();
                for b in &focus.blocks {
                    if !touched_grounds.contains(&b.ground) {
                        touched_grounds.push(b.ground);
                    }
                }
                for s in &focus.slabs {
                    if !touched_grounds.contains(&s.ground) {
                        touched_grounds.push(s.ground);
                    }
                }
                for (idx, bridge) in scene.bridges.iter().enumerate() {
                    let from_g = bridge.from_slab.ground;
                    let to_g = bridge.to_block.ground;
                    if touched_grounds.is_empty()
                        || touched_grounds.contains(&from_g)
                        || touched_grounds.contains(&to_g)
                    {
                        focus.bridges.push(idx);
                        if !focus.grounds.contains(&from_g) {
                            focus.grounds.push(from_g);
                        }
                        if !focus.grounds.contains(&to_g) {
                            focus.grounds.push(to_g);
                        }
                    }
                }
                if focus.bridges.is_empty() && !scene.bridges.is_empty() {
                    focus.bridges.extend(0..scene.bridges.len());
                }
                focus.frame_targets = !focus.bridges.is_empty()
                    || !focus.blocks.is_empty()
                    || !focus.grounds.is_empty();
            }
            // Stop 5 ("what most of the code uses"): highlight hub files/grounds.
            _ => {
                for file in &stop.highlighted_files {
                    if let Some(target) = focus_target_for_file(scene, words, &proj.index, file) {
                        push_target(target, &mut focus);
                    }
                }
                focus.frame_targets = !focus.blocks.is_empty()
                    || !focus.slabs.is_empty()
                    || !focus.grounds.is_empty();
            }
        }
        focus
    }

    pub(super) fn render_story_workspace(
        &mut self,
        theme: &ThemeTokens,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.refresh_story_if_dirty(cx);
        let (Some(story), Some(sheet), Some(proj)) =
            (&self.story_state, &self.story_sheet, &self.project)
        else {
            return div().flex_1().into_any_element();
        };
        let (stop, is_last_step) = {
            let state = story.read(cx);
            let is_last =
                state.total_steps() == 0 || state.current_step + 1 >= state.total_steps();
            (state.current_stop().clone(), is_last)
        };
        let sheet = sheet.clone();
        let focus = self.build_story_focus(&stop, proj, cx);
        let focus_key = 10_000 + stop.index as u64;
        let picture = self
            .parts_focus_element(theme, focus_key, TabFocus::Story(focus), window, cx)
            .unwrap_or_else(|| {
                div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .bg(rgb(theme.canvas_bg))
                    .into_any_element()
            });

        // Top-left full-canvas conversational headline over the 3D scene.
        // Keep it a crisp single-line beat title so it never overlaps the 3D
        // blocks or repeats the prose inside the floating Story bar below.
        let headline_inner = div()
            .debug_selector(|| "story-canvas-headline".to_string())
            .relative()
            .max_w(px(520.0))
            .flex()
            .flex_col()
            .gap(px(2.0))
            .child(
                div()
                    .font_family(FONT_UI_FAMILY)
                    .text_size(px(20.0))
                    .font_weight(FontWeight::NORMAL)
                    .line_height(px(26.0))
                    .text_color(rgb(theme.text_primary))
                    .child(stop.title.clone()),
            )
            .children((!stop.short_subtitle.is_empty()).then(|| {
                div()
                    .font_family(FONT_UI_FAMILY)
                    .text_size(px(13.0))
                    .text_color(rgb(theme.text_secondary))
                    .child(stop.short_subtitle.clone())
            }));

        let top_headline_body = if platform::reduce_motion_enabled() {
            headline_inner.into_any_element()
        } else {
            let headline_id = SharedString::from(format!(
                "story-headline-{}-{}",
                self.story_enter_gen, stop.index
            ));
            headline_inner
                .with_animation(headline_id, ease_out_anim(160), |el, t| {
                    el.top(px(lerp(4.0, 0.0, t))).opacity(0.25 + 0.75 * t)
                })
                .into_any_element()
        };

        let top_headline = div()
            .absolute()
            .top(px(18.0))
            .left(px(24.0))
            .child(top_headline_body);

        // Interactive 3D block popover when the user clicks a block/feature in Story.
        let picked_card = self.story_picked_block.as_ref().map(|picked| {
            let weak_close = cx.weak_entity();
            let weak_walk = cx.weak_entity();
            let weak_open = cx.weak_entity();
            let feat_key = picked.feature_key.clone();
            let file_path = picked.file_path.clone();

            let walk_btn = feat_key.map(|key| {
                glass_pill(
                    "story-block-walk-btn",
                    "How it works",
                    GlassPillStyle::Chosen,
                    28.0,
                    theme.surface_sheet,
                    theme,
                )
                .px(px(10.0))
                .font_weight(FontWeight::MEDIUM)
                .on_click(move |_: &ClickEvent, window, cx| {
                    let _ = weak_walk.update(cx, |this, cx| {
                        this.story_picked_block = None;
                        this.walk_feature_by_key(&key, window, cx);
                    });
                })
            });
            let open_btn = file_path.map(|path| {
                glass_pill(
                    "story-block-open-btn",
                    "Open code",
                    GlassPillStyle::Quiet,
                    28.0,
                    theme.surface_sheet,
                    theme,
                )
                .px(px(10.0))
                .on_click(move |_: &ClickEvent, window, cx| {
                    let _ = weak_open.update(cx, |this, cx| {
                        this.story_picked_block = None;
                        this.jump_to_file(path.clone(), window, cx);
                    });
                })
            });
            let close_btn = glass_pill(
                "story-block-close-btn",
                "Close",
                GlassPillStyle::Quiet,
                28.0,
                theme.surface_sheet,
                theme,
            )
            .px(px(9.0))
            .on_click(move |_: &ClickEvent, _window, cx| {
                let _ = weak_close.update(cx, |this, cx| {
                    this.story_picked_block = None;
                    cx.notify();
                });
            });

            div()
                .id("story-block-popover")
                .debug_selector(|| "story-block-popover".to_string())
                .relative()
                .w(px(310.0))
                .rounded(px(14.0))
                .overflow_hidden()
                .bg(rgb(theme.surface_sheet))
                .shadow(vec![BoxShadow {
                    color: rgba(0x0000_0040).into(),
                    offset: point(px(0.0), px(8.0)),
                    blur_radius: px(20.0),
                    spread_radius: px(-4.0),
                }])
                .occlude()
                .child(glass_surface_layer(
                    14.0,
                    theme.mode,
                    GlassSurfaceTone::Card,
                ))
                .child(
                    div()
                        .relative()
                        .p(px(12.0))
                        .flex()
                        .flex_col()
                        .gap(px(6.0))
                        .child(
                            div()
                                .font_family(FONT_UI_FAMILY)
                                .text_size(px(13.5))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(rgb(theme.text_primary))
                                .child(picked.title.clone()),
                        )
                        .child(
                            div()
                                .font_family(FONT_UI_FAMILY)
                                .text_size(px(12.0))
                                .line_height(px(17.5))
                                .text_color(rgb(theme.text_secondary))
                                .child(picked.about.clone()),
                        )
                        .child(
                            div()
                                .pt(px(4.0))
                                .flex()
                                .items_center()
                                .gap(px(6.0))
                                .children(walk_btn)
                                .children(open_btn)
                                .child(close_btn),
                        ),
                )
        });

        // Non-final Story beats already expose the contextual `Ask` button inside
        // the bottom Story bar (`story-ask-btn`), so only show the top-right
        // floating Ask overlay when Ask is open or on the final summary beat
        // (where the bottom bar shows `Copy summary` + `Explore map` instead).
        let show_top_ask = self.overlays.ask.is_visible() || is_last_step;
        let ask_overlay = show_top_ask
            .then(|| self.render_ask_overlay(theme, cx))
            .flatten();
        let top_right = (ask_overlay.is_some() || picked_card.is_some()).then(|| {
            div()
                .absolute()
                .top(px(14.0))
                .right(px(16.0))
                .flex()
                .flex_col()
                .items_end()
                .gap(px(8.0))
                .children(ask_overlay)
                .children(picked_card)
        });

        let sheet_box = div().relative().w_full().max_w(px(760.0)).child(sheet);
        let sheet_el = if platform::reduce_motion_enabled() {
            sheet_box.into_any_element()
        } else {
            let enter_id = SharedString::from(format!("story-bar-enter-{}", self.story_enter_gen));
            sheet_box
                .with_animation(enter_id, ease_out_anim(SHEET_TRANSITION_MS), |el, t| {
                    el.top(px(lerp(10.0, 0.0, t))).opacity(t)
                })
                .into_any_element()
        };

        let bottom_bar = div()
            .flex_shrink_0()
            .w_full()
            .px(px(20.0))
            .pt(px(4.0))
            .pb(px(14.0))
            .flex()
            .justify_center()
            .child(sheet_el);

        // Full-canvas bespoke 3D scene framed cleanly above the Liquid Glass
        // Story bar (no 440px side panel, and the bar never overlaps bottom
        // ground labels like `server`).
        workspace(
            theme,
            div()
                .relative()
                .flex_1()
                .size_full()
                .overflow_hidden()
                .bg(rgb(theme.canvas_bg))
                .flex()
                .flex_col()
                .child(
                    div()
                        .relative()
                        .flex_1()
                        .min_h_0()
                        .w_full()
                        .overflow_hidden()
                        .child(picture)
                        .child(top_headline)
                        .children(top_right),
                )
                .child(bottom_bar)
                .into_any_element(),
            None,
        )
    }
}

#[cfg(test)]
mod tests {
    use gpui::TestAppContext;

    use crate::config::TestConfigFolder;
    use crate::qa::harness::{open_project_window, tick, wait_for_selector, QaFixtureProject};
    use crate::TabStory;

    #[gpui::test]
    fn story_renders_single_ask_button_and_keeps_3d_canvas_above_bottom_bar(
        cx: &mut TestAppContext,
    ) {
        let _config = TestConfigFolder::new();
        let project = QaFixtureProject::explained_webapp("story-single-ask-no-overlap", false);
        let (window, cx) = open_project_window(project.path(), true, cx);

        // Capture the top-right `Ask` trigger position on Map before switching to Story.
        let top_right_ask_pt = wait_for_selector(cx, "ask-bar-trigger-btn").center();

        cx.update(|w, cx| w.dispatch_action(Box::new(TabStory), cx));
        tick(cx);
        tick(cx);

        // Beat 0 (non-final): only the bottom-bar `story-ask-btn` is mounted
        // (clicking the old top-right Map `Ask` location must NOT open Ask).
        let bottom_ask_bounds = wait_for_selector(cx, "story-ask-btn");
        cx.simulate_click(top_right_ask_pt, gpui::Modifiers::none());
        tick(cx);
        assert!(
            !window.read_with(cx, |w, _| w.qa_ask_bar_open()),
            "non-final Story beat must NOT render a duplicate top-right ask-bar-trigger-btn"
        );

        // The 3D canvas ends above the floating Story bar so ground labels (`server`) are never covered.
        let canvas = wait_for_selector(cx, "canvas-mode-parts");
        let bar = wait_for_selector(cx, "story-floating-bar");
        let canvas_bottom = f32::from(canvas.origin.y + canvas.size.height);
        let bar_top = f32::from(bar.origin.y);
        assert!(
            canvas_bottom <= bar_top + 1.0,
            "3D canvas bottom ({canvas_bottom:.1}px) must sit above Story bar top ({bar_top:.1}px)"
        );

        // Final beat: bottom bar switches to Copy summary + Explore map, so top-right Ask takes over.
        let total = window.read_with(cx, |w, cx| w.qa_story_step_count(cx));
        window.update(cx, |w, cx| {
            w.qa_story_go_to_step(total.saturating_sub(1), cx)
        });
        tick(cx);
        tick(cx);

        let explore_btn = wait_for_selector(cx, "story-explore-map-btn");
        if !explore_btn.contains(&bottom_ask_bounds.center()) {
            cx.simulate_click(bottom_ask_bounds.center(), gpui::Modifiers::none());
            tick(cx);
            assert!(
                !window.read_with(cx, |w, _| w.qa_ask_bar_open()),
                "final Story beat must not expose story-ask-btn"
            );
        }
        cx.simulate_click(top_right_ask_pt, gpui::Modifiers::none());
        tick(cx);
        assert!(
            window.read_with(cx, |w, _| w.qa_ask_bar_open()),
            "final Story beat must expose the single top-right ask-bar-trigger-btn"
        );
    }
}
